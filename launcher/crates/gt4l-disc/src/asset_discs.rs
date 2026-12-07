//! Fork: asset discs. Disc images the player links in Settings > Games only so the launcher can read assets from them
//! (today the course movies of `spec2_movies`). They are not playable and never set up as a game: the launcher reads
//! them where they are, never copies or changes them, and keeps only their paths (`asset-discs.json` next to
//! `settings.toml`).
//!
//! An image is accepted when it is Gran Turismo 4 (any region; the course movies are in its second layer) or Tourist
//! Trophy, and its catalogue lists course movies. A PAL disc's movies (640x512 at 25 fps) are counted apart: Spec II
//! (NTSC) cannot play them as they are, so today they give no course movie.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::iso::Iso;

/// The file that keeps the list, in the launcher's config folder.
pub const LIST_FILE: &str = "asset-discs.json";

/// What an asset disc is, as the launcher shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AssetDisc {
    /// `gt4` or `tourist_trophy`.
    pub kind: &'static str,
    /// `Gran Turismo 4` or `Tourist Trophy`.
    pub name: &'static str,
    /// `NTSC-U`, `PAL`, `NTSC-J` or empty when the serial does not say.
    pub region: &'static str,
    /// The boot serial, for example `SCES-51719`.
    pub serial: String,
    /// Course movies Spec II can play (by course name).
    pub course_movies: usize,
    /// Course movies in another picture size (PAL, 640x512 at 25 fps): kept for later, not used by the course movies.
    pub other_format_movies: usize,
    pub size_bytes: u64,
}

/// The region a PlayStation 2 serial prefix stands for.
fn region_of(serial: &str) -> &'static str {
    match serial.get(..4).unwrap_or("") {
        "SCUS" | "SLUS" => "NTSC-U",
        "SCES" | "SLES" => "PAL",
        "SCPS" | "SLPS" | "SCAJ" | "SLPM" | "SCKA" => "NTSC-J",
        _ => "",
    }
}

/// Identifies a disc image as an asset disc; an error says why it is not one.
pub fn identify(path: &Path) -> Result<AssetDisc, String> {
    let mut iso = Iso::open(path).map_err(|error| format!("not a disc image ({error})"))?;
    let volume = iso.volume_identifier().trim().to_string();
    let size_bytes = iso.length_bytes();
    let (kind, name) = if volume.starts_with("GRANTURISMO4") || volume.starts_with("GT4") {
        ("gt4", "Gran Turismo 4")
    } else if volume.starts_with("TOURISTTROPHY") {
        ("tourist_trophy", "Tourist Trophy")
    } else {
        return Err(format!("not Gran Turismo 4 or Tourist Trophy (volume {volume})"));
    };
    let serial = iso
        .find("SYSTEM.CNF;1")
        .and_then(|entry| iso.read(&entry, 4096))
        .ok()
        .and_then(|bytes| crate::cnf::parse(&bytes).ok())
        .map(|config| config.serial)
        .unwrap_or_default();
    let (course_movies, other_format_movies) = crate::spec2_movies::course_movie_count(path)?;
    if course_movies + other_format_movies == 0 {
        return Err("this disc has no course movies".into());
    }
    Ok(AssetDisc { kind, name, region: region_of(&serial), serial, course_movies, other_format_movies, size_bytes })
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ListFile {
    discs: Vec<PathBuf>,
}

/// The linked asset discs, in the order they were added. A missing or unreadable file is an empty list.
pub fn load(config_dir: &Path) -> Vec<PathBuf> {
    fs::read_to_string(config_dir.join(LIST_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<ListFile>(&text).ok())
        .map(|list| list.discs)
        .unwrap_or_default()
}

fn save(config_dir: &Path, discs: &[PathBuf]) -> Result<(), String> {
    fs::create_dir_all(config_dir).map_err(|error| error.to_string())?;
    let text = serde_json::to_string_pretty(&ListFile { discs: discs.to_vec() }).map_err(|error| error.to_string())?;
    let staging = config_dir.join(format!("{LIST_FILE}.new"));
    fs::write(&staging, text).map_err(|error| error.to_string())?;
    fs::rename(&staging, config_dir.join(LIST_FILE)).map_err(|error| error.to_string())
}

/// Links a disc after identifying it (an image already linked is kept once, in its place).
pub fn add(config_dir: &Path, path: &Path) -> Result<AssetDisc, String> {
    let disc = identify(path)?;
    let mut discs = load(config_dir);
    if !discs.iter().any(|linked| linked == path) {
        discs.push(path.to_path_buf());
        save(config_dir, &discs)?;
    }
    Ok(disc)
}

/// Unlinks a disc (the image itself is not touched).
pub fn remove(config_dir: &Path, path: &Path) -> Result<(), String> {
    let mut discs = load(config_dir);
    discs.retain(|linked| linked != path);
    save(config_dir, &discs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_come_from_the_serial_prefix() {
        assert_eq!(region_of("SCUS-97328"), "NTSC-U");
        assert_eq!(region_of("SCES-51719"), "PAL");
        assert_eq!(region_of("SCPS-17001"), "NTSC-J");
        assert_eq!(region_of(""), "");
    }

    #[test]
    fn the_list_keeps_order_and_each_path_once() {
        let folder = std::env::temp_dir().join(format!("gt4-asset-discs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        assert!(load(&folder).is_empty(), "no file is an empty list");
        let (a, b) = (PathBuf::from("D:/a.iso"), PathBuf::from("D:/b.iso"));
        save(&folder, &[a.clone(), b.clone()]).unwrap();
        assert_eq!(load(&folder), vec![a.clone(), b.clone()]);
        remove(&folder, &a).unwrap();
        assert_eq!(load(&folder), vec![b.clone()]);
        assert!(add(&folder, Path::new("D:/not-there.iso")).is_err(), "a disc that cannot be read is not linked");
        assert_eq!(load(&folder), vec![b]);
        fs::remove_dir_all(&folder).unwrap();
    }
}
