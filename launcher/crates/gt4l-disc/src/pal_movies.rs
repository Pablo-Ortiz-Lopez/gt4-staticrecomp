//! Fork: course movies of a PAL disc converted for Spec II. A PAL disc's course movies are 640x512 at 25 fps, which
//! Spec II's movie player cannot play (docs/fork/COURSE-MOVIES.md); this re-encodes each one to 640x448 at 29.97 fps
//! with an ffmpeg the player has (never bundled: ffmpeg is a separate program, run as its own process) and lays it out
//! like the disc's movies (`pss`). The converted movies go to a folder, one `<course>.pss` per course, which
//! `spec2_movies` reads as a source. The disc image is only read.
//!
//! ffmpeg is found as [`find_ffmpeg`] says. Like the PCSX2 GS (decision 0070), it is a GPL program the launcher never
//! bundles: when the player asks, [`download_ffmpeg`] fetches one pinned build (gyan.dev's essentials build, published on
//! GitHub by GyanD/codexffmpeg), checks its SHA-256 and keeps only `ffmpeg.exe`, in the launcher's tools folder.
//!
//! The encode is a constant rate of 9 Mbit/s (the rate of the disc's movies), closed groups of 18 pictures with two
//! B pictures: with a variable rate the PS2's picture decoder shows black or stalls (**Confirmed** with the PAL intro).

use std::collections::BTreeSet;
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

/// A command for ffmpeg that opens no console window: the launcher has none, so Windows would open one per run.
fn ffmpeg_command(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

fn encode(ffmpeg: &Path, video: &[u8]) -> Result<Vec<u8>, String> {
    let mut child = ffmpeg_command(ffmpeg)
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

/// Converts the course movies of `image` that Spec II cannot play into `folder` (one `<course>.pss` each; a movie
/// already there is kept): all of them, or with `only` those it names (`spec2_movies::DiscGives::movies`). `progress` gets (done, total) after each movie. A movie is written under a temporary name
/// and renamed when whole, so a stopped conversion never leaves a broken movie.
pub fn convert(
    image: &Path,
    ffmpeg: &Path,
    folder: &Path,
    only: Option<&BTreeSet<String>>,
    mut progress: impl FnMut(usize, usize),
) -> Result<Converted, String> {
    let mut disc = SourceDisc::open(image)?;
    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let mut result = Converted::default();
    let others: Vec<_> = disc
        .other
        .iter()
        .filter(|(course, _)| only.map_or(true, |names| names.contains(*course)))
        .map(|(course, movie)| (course.clone(), *movie))
        .collect();
    let total = others.len();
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
        // The sound, if any (the opening's), goes back in byte for byte.
        let made = pss::video_of(&bytes).and_then(|original| {
            encode(ffmpeg, &original.stream).map(|stream| pss::mux(&pss::tidy_video(&stream), &pss::audio_of(&bytes), &original))
        });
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

/// The ffmpeg build [`download_ffmpeg`] fetches: a release with a version tag (never replaced), its size and SHA-256 as
/// GitHub lists them.
pub const FFMPEG_URL: &str = "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip";
pub const FFMPEG_SHA256: &str = "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd";
pub const FFMPEG_BYTES: u64 = 119_467_219;
/// The program inside the archive.
const FFMPEG_ENTRY: &str = "ffmpeg-9.1-essentials_build/bin/ffmpeg.exe";

/// Where a downloaded ffmpeg is kept: `<tools>/ffmpeg.exe`.
pub fn downloaded_ffmpeg(tools: &Path) -> PathBuf {
    tools.join("ffmpeg.exe")
}

/// Downloads the pinned ffmpeg build into `tools` and keeps only `ffmpeg.exe` (see the module comment). The archive is
/// refused unless its SHA-256 is the pinned one; it is deleted afterwards. The program is written under a temporary name
/// and renamed when whole.
pub fn download_ffmpeg(tools: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(tools).map_err(|error| format!("{}: {error}", tools.display()))?;
    let archive = tools.join("ffmpeg-download.zip");
    let result = (|| {
        let sha256 = gt4l_core::releases::download_to_file(FFMPEG_URL, &archive, FFMPEG_BYTES + 1024 * 1024)?;
        if sha256 != FFMPEG_SHA256 {
            return Err("the ffmpeg download does not match its SHA-256 (corrupt or changed download)".to_string());
        }
        extract_ffmpeg(&archive, tools)
    })();
    let _ = fs::remove_file(&archive);
    result
}

/// Takes `ffmpeg.exe` out of the archive into `tools`.
fn extract_ffmpeg(archive: &Path, tools: &Path) -> Result<PathBuf, String> {
    let file = fs::File::open(archive).map_err(|error| error.to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|error| format!("the ffmpeg archive: {error}"))?;
    let mut entry = zip.by_name(FFMPEG_ENTRY).map_err(|_| format!("the ffmpeg archive has no {FFMPEG_ENTRY}"))?;
    let target = downloaded_ffmpeg(tools);
    let partial = tools.join("ffmpeg.exe.part");
    let mut out = fs::File::create(&partial).map_err(|error| error.to_string())?;
    std::io::copy(&mut entry, &mut out).map_err(|error| error.to_string())?;
    drop(out);
    fs::rename(&partial, &target).map_err(|error| error.to_string())?;
    Ok(target)
}

/// Whether `path` runs as ffmpeg (`-version` answers "ffmpeg version ...").
pub fn is_ffmpeg(path: &Path) -> bool {
    ffmpeg_command(path)
        .arg("-version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|output| output.status.success() && output.stdout.starts_with(b"ffmpeg version"))
}

/// The ffmpeg to convert with: the one the player chose (kept in `ffmpeg-path.txt` in `config`) while it is still
/// there, else the one downloaded into `tools`, else an `ffmpeg.exe` (`ffmpeg` off Windows) in a folder of `PATH`. None
/// when there is none.
pub fn find_ffmpeg(config: &Path, tools: &Path) -> Option<PathBuf> {
    let chosen = fs::read_to_string(config.join(CHOSEN_FFMPEG)).ok().map(|text| PathBuf::from(text.trim()));
    if let Some(chosen) = chosen.filter(|path| path.is_file()) {
        return Some(chosen);
    }
    if downloaded_ffmpeg(tools).is_file() {
        return Some(downloaded_ffmpeg(tools));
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
        assert_ne!(find_ffmpeg(&folder, &folder.join("tools")), Some(folder.join("no-such-ffmpeg.exe")));
        fs::create_dir_all(folder.join("tools")).unwrap();
        fs::write(downloaded_ffmpeg(&folder.join("tools")), b"x").unwrap();
        assert_eq!(find_ffmpeg(&folder, &folder.join("tools")), Some(downloaded_ffmpeg(&folder.join("tools"))), "the downloaded one before PATH");
        assert!(choose_ffmpeg(&folder, &folder.join("fisco.pss")).is_err(), "a file that is not ffmpeg is refused");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_archive_gives_only_ffmpeg_exe() {
        use std::io::Write;
        let folder = std::env::temp_dir().join(format!("gt4l-ffmpeg-zip-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let archive = folder.join("a.zip");
        let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("ffmpeg-9.1-essentials_build/bin/ffprobe.exe", options).unwrap();
        zip.write_all(b"probe").unwrap();
        zip.start_file(FFMPEG_ENTRY, options).unwrap();
        zip.write_all(b"the program").unwrap();
        zip.finish().unwrap();
        let program = extract_ffmpeg(&archive, &folder).unwrap();
        assert_eq!(fs::read(&program).unwrap(), b"the program");
        assert!(!folder.join("ffprobe.exe").exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_pinned_build_is_a_versioned_release() {
        assert!(FFMPEG_URL.starts_with("https://github.com/GyanD/codexffmpeg/releases/download/9.1/"));
        assert_eq!(FFMPEG_SHA256.len(), 64);
        assert!(FFMPEG_URL.ends_with("/ffmpeg-9.1-essentials_build.zip"));
        assert!(FFMPEG_ENTRY.starts_with("ffmpeg-9.1-essentials_build/"), "the program is in the archive's own folder");
    }

    #[test]
    fn each_image_gets_its_own_folder() {
        assert_eq!(folder_for(Path::new("C:/x/converted"), Path::new("D:/iso/Gran Turismo 4.iso")), Path::new("C:/x/converted/Gran Turismo 4"));
    }
}
