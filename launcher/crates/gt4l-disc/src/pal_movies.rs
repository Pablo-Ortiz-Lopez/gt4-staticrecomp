//! Fork: course movies of a PAL disc converted for Spec II. A PAL disc's course movies are 640x512 at 25 fps, which
//! Spec II's movie player cannot play (docs/fork/COURSE-MOVIES.md); this re-encodes each one to 640x448 at 29.97 fps
//! with an ffmpeg the player has (never bundled: ffmpeg is a separate program, run as its own process) and lays it out
//! like the disc's movies (`pss`). The converted movies go to a folder, one `<course>.pss` per course, which
//! `spec2_movies` reads as a source. The disc image is only read.
//!
//! The encode is a constant rate of 9 Mbit/s (the rate of the disc's movies), closed groups of 18 pictures with two
//! B pictures: with a variable rate the PS2's picture decoder shows black or stalls (**Confirmed** with the PAL intro).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::pss;
use crate::spec2_movies::SourceDisc;

/// The ffmpeg arguments that turn a movie's video (an MPEG-2 elementary stream on standard input) into Spec II's
/// format (an MPEG-2 elementary stream on standard output).
pub fn encode_arguments() -> Vec<&'static str> {
    vec![
        "-hide_banner", "-loglevel", "error", "-f", "mpegvideo", "-i", "pipe:0", "-an",
        "-vf", "scale=640:448:flags=lanczos,fps=30000/1001",
        "-c:v", "mpeg2video", "-profile:v", "main", "-level:v", "main", "-g", "18", "-bf", "2", "-flags", "+cgop",
        "-sc_threshold", "1000000000", "-b:v", "9000k", "-minrate", "9000k", "-maxrate", "9000k", "-bufsize", "1835k",
        "-f", "mpeg2video", "pipe:1",
    ]
}

/// The folder the converted movies of a disc image go to: `<folder>/<image name>`.
pub fn folder_for(converted: &Path, image: &Path) -> PathBuf {
    let name = image.file_stem().and_then(|stem| stem.to_str()).unwrap_or("disc");
    converted.join(name)
}

/// What a conversion did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Converted {
    pub converted: usize,
    pub already_there: usize,
    pub failed: Vec<String>,
}

fn encode(ffmpeg: &Path, video: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = Command::new(ffmpeg)
        .args(encode_arguments())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("ffmpeg did not start: {error}"))?;
    let mut stdin = child.stdin.take().ok_or("no ffmpeg input")?;
    let input = video.to_vec();
    let writer = std::thread::spawn(move || {
        use std::io::Write;
        let _ = stdin.write_all(&input);
    });
    let output = child.wait_with_output().map_err(|error| error.to_string())?;
    let _ = writer.join();
    if !output.status.success() || output.stdout.is_empty() {
        let message = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg failed: {}", message.lines().last().unwrap_or("no output")));
    }
    Ok(output.stdout)
}

/// Converts every course movie of `image` that Spec II cannot play into `folder` (one `<course>.pss` each; a movie
/// already there is kept). `progress` gets (done, total) after each movie. A movie is written under a temporary name
/// and renamed when whole, so a stopped conversion never leaves a broken movie.
pub fn convert(image: &Path, ffmpeg: &Path, folder: &Path, mut progress: impl FnMut(usize, usize)) -> Result<Converted, String> {
    let mut disc = SourceDisc::open(image)?;
    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let total = disc.other.len();
    let mut result = Converted::default();
    let others: Vec<_> = disc.other.iter().map(|(course, movie)| (course.clone(), *movie)).collect();
    for (done, (course, movie)) in others.into_iter().enumerate() {
        let target = folder.join(format!("{course}.pss"));
        if target.exists() {
            result.already_there += 1;
            progress(done + 1, total);
            continue;
        }
        let file = &mut disc.files[movie.file].file;
        let mut bytes = vec![0; movie.size as usize];
        file.seek(SeekFrom::Start(movie.offset)).and_then(|_| file.read_exact(&mut bytes)).map_err(|error| error.to_string())?;
        let made = pss::video_of(&bytes)
            .and_then(|original| encode(ffmpeg, &original.stream).map(|stream| pss::mux_video(&pss::tidy_video(&stream), &original)));
        match made {
            Ok(movie) => {
                let partial = folder.join(format!("{course}.pss.part"));
                fs::write(&partial, &movie).and_then(|_| fs::rename(&partial, &target)).map_err(|error| error.to_string())?;
                result.converted += 1;
            }
            Err(error) => result.failed.push(format!("{course}: {error}")),
        }
        progress(done + 1, total);
    }
    Ok(result)
}

/// The file that keeps the ffmpeg the player chose, next to `settings.toml`.
const CHOSEN_FFMPEG: &str = "ffmpeg-path.txt";

/// Whether `path` runs as ffmpeg (`-version` answers "ffmpeg version ...").
pub fn is_ffmpeg(path: &Path) -> bool {
    Command::new(path)
        .arg("-version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout.starts_with(b"ffmpeg version"))
}

/// The ffmpeg to convert with: the one the player chose (kept in `ffmpeg-path.txt` in `config`) while it is still
/// there, else an `ffmpeg.exe` (`ffmpeg` off Windows) in a folder of `PATH`. None when there is none.
pub fn find_ffmpeg(config: &Path) -> Option<PathBuf> {
    let chosen = fs::read_to_string(config.join(CHOSEN_FFMPEG)).ok().map(|text| PathBuf::from(text.trim()));
    if let Some(chosen) = chosen.filter(|path| path.is_file()) {
        return Some(chosen);
    }
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).map(|folder| folder.join(name)).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .find(|path| path.is_file())
}

/// Keeps `path` as the ffmpeg to convert with, when it is one.
pub fn choose_ffmpeg(config: &Path, path: &Path) -> Result<(), String> {
    if !is_ffmpeg(path) {
        return Err(format!("{} is not ffmpeg", path.display()));
    }
    fs::create_dir_all(config).map_err(|error| error.to_string())?;
    fs::write(config.join(CHOSEN_FFMPEG), path.display().to_string()).map_err(|error| error.to_string())
}

/// How many converted movies `folder` holds (whole ones: a `.pss.part` left by a stopped conversion does not count).
pub fn converted_count(folder: &Path) -> usize {
    fs::read_dir(folder)
        .map(|entries| entries.filter_map(Result::ok).filter(|entry| entry.path().extension().and_then(|e| e.to_str()) == Some("pss")).count())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_encode_is_constant_rate_ntsc_640x448() {
        let arguments = encode_arguments().join(" ");
        assert!(arguments.contains("scale=640:448"));
        assert!(arguments.contains("fps=30000/1001"));
        assert!(arguments.contains("-b:v 9000k -minrate 9000k -maxrate 9000k"), "constant rate");
        assert!(arguments.contains("-flags +cgop"));
    }

    #[test]
    fn only_whole_movies_count_and_a_missing_chosen_ffmpeg_is_ignored() {
        let folder = std::env::temp_dir().join(format!("gt4l-pal-movies-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("fisco.pss"), b"x").unwrap();
        fs::write(folder.join("tsukuba.pss.part"), b"x").unwrap();
        assert_eq!(converted_count(&folder), 1);
        fs::write(folder.join(CHOSEN_FFMPEG), folder.join("no-such-ffmpeg.exe").display().to_string()).unwrap();
        assert_ne!(find_ffmpeg(&folder), Some(folder.join("no-such-ffmpeg.exe")));
        assert!(choose_ffmpeg(&folder, &folder.join("fisco.pss")).is_err(), "a file that is not ffmpeg is refused");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn each_image_gets_its_own_folder() {
        assert_eq!(folder_for(Path::new("C:/x/converted"), Path::new("D:/iso/Gran Turismo 4.iso")), Path::new("C:/x/converted/Gran Turismo 4"));
    }
}
