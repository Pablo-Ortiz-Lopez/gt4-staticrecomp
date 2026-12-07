//! Fork: media packs. What the launcher takes from asset discs (the PAL opening, the PAL music and the course movies
//! converted for Spec II) packed in one zip, so another player can use it with only their own game disc: no PAL disc,
//! no Tourist Trophy, no ffmpeg.
//!
//! A pack holds `media.json` (the manifest), `movies/<course>.pss` (movies Spec II can play, the PAL opening as
//! `opening.pss`) and `music/<file>` (the `bgm/uk` files of a PAL Gran Turismo 4 disc, `ads.inf` among them, byte for
//! byte). An imported pack is unpacked into its own folder under the media folder, and the overlays read that folder
//! like any other source (`spec2_movies`): movies by course name, the music when it has `ads.inf`.
//!
//! The pack carries content of the player's own discs: it is made on the player's PC and never shipped with the
//! launcher.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::spec2_movies::{SourceDisc, INTRO_MOVIE};

/// The manifest's file name, at the root of a pack and of an unpacked pack folder.
pub const MANIFEST: &str = "media.json";
/// What every manifest says it is.
const KIND: &str = "gt4recomp-media";
const FORMAT: u32 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Manifest {
    pub kind: String,
    pub format: u32,
    /// The courses with a movie (`movies/<course>.pss`), the opening included.
    pub movies: Vec<String>,
    /// The music files (`music/<file>`) with the modification time their disc record carries.
    pub music: BTreeMap<String, u32>,
    /// The sources it was made from (disc image or folder names, no paths).
    pub from: Vec<String>,
}

/// A pack or an unpacked pack folder as the launcher lists it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PackView {
    pub path: String,
    pub name: String,
    pub movies: usize,
    pub has_opening: bool,
    pub music: usize,
    pub size_bytes: u64,
}

/// The modification times a media folder's manifest gives its music (empty when it has none).
pub fn music_times(folder: &Path) -> BTreeMap<String, u32> {
    read_manifest(folder).map(|manifest| manifest.music).unwrap_or_default()
}

fn read_manifest(folder: &Path) -> Option<Manifest> {
    let text = fs::read_to_string(folder.join(MANIFEST)).ok()?;
    serde_json::from_str::<Manifest>(&text).ok().filter(|manifest| manifest.kind == KIND)
}

/// A name a pack may carry as one path part: letters, digits, `_`, `-` and `.`, not starting with a dot.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// One file the pack copies: where it is read from and how many bytes.
struct Piece {
    entry: String,
    source: usize,
    file: usize,
    offset: u64,
    size: u64,
}

/// What an export wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exported {
    pub movies: usize,
    pub music: usize,
    pub bytes: u64,
}

/// The music files the overlays take from a PAL disc's music: its list and the tracks the game's own list
/// (`own_game`'s `bgm/us`, the list GT4 and Spec II share) does not have. None (all of them) when either list cannot be
/// read.
fn needed_music(own_game: Option<&Path>, disc: &mut SourceDisc) -> Option<BTreeSet<String>> {
    let own = crate::mads::tracks(&crate::spec2_movies::us_music_list(own_game?)?).ok()?;
    let list = disc.sounds["ads.inf"];
    let file = &mut disc.files[list.file].file;
    let mut bytes = vec![0; list.size as usize];
    file.seek(SeekFrom::Start(list.offset)).and_then(|_| file.read_exact(&mut bytes)).ok()?;
    let own: BTreeSet<String> = own.into_iter().map(|track| track.file).collect();
    let mut needed: BTreeSet<String> =
        crate::mads::tracks(&bytes).ok()?.into_iter().map(|track| track.file).filter(|file| !own.contains(file)).collect();
    needed.insert("ads.inf".into());
    Some(needed)
}

/// Packs the media of `sources` (asset disc images and converted movie folders, in the order the overlays use them)
/// into the zip `out`. A course `own_game` (the exporter's Gran Turismo 4 image) already has a movie for is left out:
/// the player who gets the pack has that disc too. The opening always goes in, and the music of the first source that
/// has a PAL music list: the list and the tracks `own_game`'s list lacks (all of them without `own_game`). `progress` gets (bytes written, bytes in all). The zip is written under a temporary name and
/// renamed when whole.
pub fn export(own_game: Option<&Path>, sources: &[PathBuf], out: &Path, mut progress: impl FnMut(u64, u64)) -> Result<Exported, String> {
    let owned: BTreeSet<String> =
        own_game.and_then(|game| SourceDisc::open(game).ok()).map(|disc| disc.movies.into_keys().collect()).unwrap_or_default();
    let mut opened: Vec<SourceDisc> = Vec::new();
    for source in sources {
        if own_game.is_some_and(|game| game == source.as_path()) {
            continue;
        }
        if let Ok(disc) = SourceDisc::open(source) {
            opened.push(disc);
        }
    }

    let mut manifest = Manifest { kind: KIND.into(), format: FORMAT, ..Manifest::default() };
    let mut pieces = Vec::new();
    for (index, disc) in opened.iter().enumerate() {
        for (course, movie) in &disc.movies {
            let wanted = course == INTRO_MOVIE || !owned.contains(course);
            if wanted && plain_name(course) && !manifest.movies.contains(course) {
                manifest.movies.push(course.clone());
                pieces.push(Piece { entry: format!("movies/{course}.pss"), source: index, file: movie.file, offset: movie.offset, size: u64::from(movie.size) });
            }
        }
    }
    if let Some(index) = opened.iter().position(|disc| disc.sounds.contains_key("ads.inf")) {
        let needed = needed_music(own_game, &mut opened[index]);
        for (name, sound) in &opened[index].sounds {
            if plain_name(name) && needed.as_ref().is_none_or(|needed| needed.contains(name)) {
                manifest.music.insert(name.clone(), sound.modified);
                pieces.push(Piece { entry: format!("music/{name}"), source: index, file: sound.file, offset: sound.offset, size: u64::from(sound.size) });
            }
        }
    }
    if pieces.is_empty() {
        return Err("there is nothing to pack: link a PAL disc, or convert its movies first".into());
    }
    manifest.from = opened
        .iter()
        .map(|disc| disc.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
        .collect();

    let total: u64 = pieces.iter().map(|piece| piece.size).sum();
    let partial = out.with_extension("zip.part");
    let written = (|| -> Result<(), String> {
        let mut writer = zip::ZipWriter::new(File::create(&partial).map_err(|error| error.to_string())?);
        // The movies and the music are compressed already: stored as they are.
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).large_file(true);
        writer.start_file(MANIFEST, options).map_err(|error| error.to_string())?;
        writer.write_all(serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?.as_bytes()).map_err(|error| error.to_string())?;
        let mut done = 0;
        for piece in &pieces {
            writer.start_file(piece.entry.as_str(), options).map_err(|error| error.to_string())?;
            let file = &mut opened[piece.source].files[piece.file].file;
            file.seek(SeekFrom::Start(piece.offset)).map_err(|error| error.to_string())?;
            let copied = io::copy(&mut file.take(piece.size), &mut writer).map_err(|error| error.to_string())?;
            if copied != piece.size {
                return Err(format!("{}: the source ended early", piece.entry));
            }
            done += piece.size;
            progress(done, total);
        }
        writer.finish().map_err(|error| error.to_string())?;
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&partial);
        return Err(error);
    }
    fs::rename(&partial, out).map_err(|error| error.to_string())?;
    Ok(Exported { movies: manifest.movies.len(), music: manifest.music.len(), bytes: total })
}

/// Unpacks the pack `zip` into its own new folder under `media_root` (named after the zip) and returns that folder.
/// Only the manifest, `movies/<course>.pss` and `music/<file>` are taken, with plain names; the pack must say it is a
/// media pack. It is unpacked into a temporary folder and renamed when whole.
pub fn import(zip: &Path, media_root: &Path) -> Result<PathBuf, String> {
    let mut archive = zip::ZipArchive::new(File::open(zip).map_err(|error| error.to_string())?).map_err(|error| format!("not a zip: {error}"))?;
    let manifest: Manifest = {
        let mut entry = archive.by_name(MANIFEST).map_err(|_| "not a media pack (no media.json)".to_string())?;
        let mut text = String::new();
        entry.read_to_string(&mut text).map_err(|error| error.to_string())?;
        serde_json::from_str(&text).map_err(|error| format!("media.json: {error}"))?
    };
    if manifest.kind != KIND || manifest.format != FORMAT {
        return Err("not a media pack this launcher knows".into());
    }

    let stem: String = zip
        .file_stem()
        .map(|s| s.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') { c } else { '-' }).collect())
        .unwrap_or_default();
    let stem = if stem.trim_matches('-').is_empty() { "media".to_string() } else { stem };
    fs::create_dir_all(media_root).map_err(|error| error.to_string())?;
    let mut target = media_root.join(&stem);
    let mut n = 1;
    while target.exists() {
        n += 1;
        target = media_root.join(format!("{stem}-{n}"));
    }
    let staging = media_root.join(format!(".{}.part", target.file_name().unwrap().to_string_lossy()));
    let _ = fs::remove_dir_all(&staging);

    let unpacked = (|| -> Result<(), String> {
        for folder in ["movies", "music"] {
            fs::create_dir_all(staging.join(folder)).map_err(|error| error.to_string())?;
        }
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).map_err(|error| error.to_string())?;
            let name = entry.name().to_string();
            let path = match name.split_once('/') {
                None if name == MANIFEST => staging.join(MANIFEST),
                Some(("movies", file)) if plain_name(file) && file.ends_with(".pss") => staging.join("movies").join(file),
                Some(("music", file)) if plain_name(file) => staging.join("music").join(file),
                _ => continue,
            };
            let mut out = File::create(&path).map_err(|error| error.to_string())?;
            io::copy(&mut entry, &mut out).map_err(|error| format!("{name}: {error}"))?;
        }
        Ok(())
    })();
    if let Err(error) = unpacked {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    fs::rename(&staging, &target).map_err(|error| error.to_string())?;
    Ok(target)
}

/// The unpacked packs under `media_root`, by name.
pub fn packs(media_root: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = fs::read_dir(media_root)
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.is_dir() && path.join(MANIFEST).is_file())
                .collect()
        })
        .unwrap_or_default();
    folders.sort();
    folders
}

/// What an unpacked pack holds.
pub fn describe(folder: &Path) -> PackView {
    let count = |sub: &str, ext: Option<&str>| -> (usize, u64) {
        fs::read_dir(folder.join(sub))
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .filter(|entry| ext.is_none_or(|ext| entry.path().extension().and_then(|e| e.to_str()) == Some(ext)))
                    .fold((0, 0), |(n, bytes), entry| (n + 1, bytes + entry.metadata().map(|m| m.len()).unwrap_or(0)))
            })
            .unwrap_or((0, 0))
    };
    let (movies, movie_bytes) = count("movies", Some("pss"));
    let (music, music_bytes) = count("music", None);
    PackView {
        path: folder.display().to_string(),
        name: folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        movies,
        has_opening: folder.join("movies").join(format!("{INTRO_MOVIE}.pss")).is_file(),
        music,
        size_bytes: movie_bytes + music_bytes,
    }
}

/// Deletes an unpacked pack: only a folder right under `media_root` that holds a manifest.
pub fn remove(media_root: &Path, folder: &Path) -> Result<(), String> {
    let inside = folder.parent().zip(fs::canonicalize(media_root).ok()).is_some_and(|(parent, root)| fs::canonicalize(parent).ok() == Some(root));
    if !inside || !folder.join(MANIFEST).is_file() {
        return Err("not a media pack of this launcher".into());
    }
    fs::remove_dir_all(folder).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gt4l-media-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An MPEG pack header then a sequence header of 640x448, as Spec II's movies start.
    fn ntsc_movie(tag: u8) -> Vec<u8> {
        let mut bytes = vec![0x00, 0x00, 0x01, 0xBA];
        bytes.extend([0u8; 10]);
        bytes.extend([0x00, 0x00, 0x01, 0xB3, 0x28, 0x01, 0xC0, 0x13]);
        bytes.resize(256 << 10, tag); // the picture size is read from the first 256 KiB
        bytes
    }

    #[test]
    fn a_pack_goes_from_converted_folders_to_a_folder_the_overlays_read() {
        let root = temp("roundtrip");
        let converted = root.join("converted");
        fs::create_dir_all(&converted).unwrap();
        fs::write(converted.join("opening.pss"), ntsc_movie(1)).unwrap();
        fs::write(converted.join("tsukuba.pss"), ntsc_movie(2)).unwrap();
        fs::write(converted.join("fisco.pss.part"), b"half").unwrap();
        let music = root.join("music-source");
        fs::create_dir_all(music.join("music")).unwrap();
        fs::write(music.join("music").join("ads.inf"), b"list").unwrap();
        fs::write(music.join("music").join("track01.ads"), b"sound").unwrap();
        fs::write(music.join(MANIFEST), r#"{"kind":"gt4recomp-media","format":1,"movies":[],"music":{"ads.inf":7,"track01.ads":9},"from":[]}"#).unwrap();

        let zip = root.join("My media pack.zip");
        let exported = export(None, &[converted.clone(), music.clone()], &zip, |_, _| {}).unwrap();
        assert_eq!((exported.movies, exported.music), (2, 2));
        assert!(!root.join("My media pack.zip.part").exists());

        let media = root.join("media");
        let folder = import(&zip, &media).unwrap();
        assert_eq!(folder, media.join("My-media-pack"));
        assert_eq!(fs::read(folder.join("movies").join("tsukuba.pss")).unwrap(), ntsc_movie(2));
        assert_eq!(packs(&media), vec![folder.clone()]);
        let view = describe(&folder);
        assert_eq!((view.movies, view.has_opening, view.music), (2, true, 2));

        // The overlays read it as a source: the movies by course, the music with its times.
        let disc = SourceDisc::open(&folder).unwrap();
        assert!(disc.movies.contains_key("opening") && disc.movies.contains_key("tsukuba"));
        assert_eq!(disc.sounds["track01.ads"].modified, 9);

        // A second import gets its own folder; removing takes only a pack folder.
        assert_eq!(import(&zip, &media).unwrap(), media.join("My-media-pack-2"));
        assert!(remove(&media, &converted).is_err());
        remove(&media, &folder).unwrap();
        assert!(!folder.exists());
    }

    #[test]
    fn a_zip_that_is_not_a_media_pack_is_refused() {
        let root = temp("refused");
        let zip = root.join("other.zip");
        let mut writer = zip::ZipWriter::new(File::create(&zip).unwrap());
        writer.start_file("readme.txt", zip::write::SimpleFileOptions::default()).unwrap();
        writer.write_all(b"hello").unwrap();
        writer.finish().unwrap();
        assert!(import(&zip, &root.join("media")).unwrap_err().contains("not a media pack"));
        assert!(packs(&root.join("media")).is_empty());
    }

    #[test]
    fn names_that_climb_out_of_the_pack_are_skipped() {
        let root = temp("names");
        let zip = root.join("p.zip");
        let mut writer = zip::ZipWriter::new(File::create(&zip).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        writer.start_file(MANIFEST, options).unwrap();
        writer.write_all(br#"{"kind":"gt4recomp-media","format":1,"movies":[],"music":{},"from":[]}"#).unwrap();
        for name in ["music/../evil.txt", "movies/..pss", "other/x.pss", "music/ok.ads"] {
            writer.start_file(name, options).unwrap();
            writer.write_all(b"x").unwrap();
        }
        writer.finish().unwrap();
        let folder = import(&zip, &root.join("media")).unwrap();
        assert!(folder.join("music").join("ok.ads").is_file());
        assert!(!root.join("media").join("evil.txt").exists() && !folder.join("evil.txt").exists());
        assert_eq!(describe(&folder).music, 1);
    }
}
