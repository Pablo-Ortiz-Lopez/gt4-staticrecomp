//! Fork (online): the Spec II LAN menus as a disc overlay (`native/disc_overlay.hpp`), written from the player's own disc.
//!
//! Spec II 1.10 keeps the LAN race (Arcade, "Multi-LAN Race") hidden, and the network project cannot open its connection
//! page from there. Two Adhoc script files of `GT4.VOL` change; the image itself is never written:
//!
//! - `projects/arcade/arcade.adc` (GameRoot onInitialize) sets `LANBattle.visible = 0` and `LANBattleBG.visible = 0`;
//!   both constants become 1.
//! - `projects/network/network.adc` (project start) does
//!   `if (main::game.major_menu_page == "") startPage(ConnectRoot) else startPage(NetworkProject[major_menu_page])`,
//!   but Arcade sets `major_menu_page = "MatchingRoot"` (an Arcade page) first, so `NetworkProject["MatchingRoot"]` is nil
//!   and `startPage(nil)` jumps to address 0. The test becomes `major_menu_page != "EntryRoot"` (the only network page a
//!   caller puts there, the online restart path): same instruction count, and Adhoc jumps are instruction indices, so the
//!   longer string constant moves no target.
//!
//! Each file is a slot of `GT4.VOL`: `C5 EE F7 FF`, the negated inflated size (i32), raw deflate, zero padding. The patched
//! file is compressed again at the best level and must fit its slot. The slots' places are those of the Spec II 1.10 disc;
//! every site is checked (magic, inflated size, each pattern exactly once), so another build or a translation that moves
//! them is refused with a reason instead of being changed.
//!
//! **Confirmed** in game (2026-12-07): with these two changes two consoles pair in Multi-LAN Race and race.

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;

use crate::iso::{Iso, SECTOR_BYTES};

/// The overlay file the launcher writes next to the prepared Spec II files.
pub const OVERLAY_FILE: &str = "lan-menus.overlay";

const VOL_FILE: &str = "GT4.VOL;1";
const SLOT_MAGIC: [u8; 4] = [0xC5, 0xEE, 0xF7, 0xFF];
const MAX_INFLATED: usize = 4 * 1024 * 1024;

/// One file of `GT4.VOL` to change: its slot (offset from the VOL's first sector, size) and the change.
struct VolFile {
    name: &'static str,
    offset: u64,
    slot_bytes: usize,
    /// Changes the file; `Ok(false)` when it already has the LAN menus (an image changed before), so nothing is laid over.
    patch: fn(&mut Vec<u8>) -> Result<bool, String>,
}

const FILES: [VolFile; 2] = [
    VolFile { name: "projects/arcade/arcade.adc", offset: 0xB243_B000, slot_bytes: 0x16AA3, patch: show_lan_battle },
    VolFile { name: "projects/network/network.adc", offset: 0x050E_F800, slot_bytes: 0x12ED7, patch: lan_enters_connect_root },
];

/// `LANBattle.visible = 0` and `LANBattleBG.visible = 0`: the INT_CONST after each site becomes 1.
const LAN_BATTLE_SITES: [&[u8]; 2] = [
    b"LANBattle\x07\x00\x00\x00y\x00\x00\x00\x03\x01\x00\x00\x00\x07\x00visibley\x00\x00\x00\x0c",
    b"LANBattleBG\x08\x00\x00\x00z\x00\x00\x00\x03\x01\x00\x00\x00\x07\x00visiblez\x00\x00\x00\x0c",
];

const MENU_PAGE_TEST: &[u8] = b"major_menu_page\xa4\x00\x00\x00\x1d\x00\x00\xa4\x00\x00\x00\x05\x02\x00==";
const MENU_PAGE_TEST_LAN: &[u8] = b"major_menu_page\xa4\x00\x00\x00\x1d\x09\x00EntryRoot\xa4\x00\x00\x00\x05\x02\x00!=";

fn find_once(data: &[u8], pattern: &[u8]) -> Result<usize, String> {
    let mut found = data.windows(pattern.len()).enumerate().filter(|(_, window)| *window == pattern).map(|(at, _)| at);
    match (found.next(), found.next()) {
        (Some(at), None) => Ok(at),
        (None, _) => Err("a site is missing".into()),
        (Some(_), Some(_)) => Err("a site is there more than once".into()),
    }
}

fn show_lan_battle(data: &mut Vec<u8>) -> Result<bool, String> {
    let mut values = Vec::new();
    for site in LAN_BATTLE_SITES {
        let value = find_once(data, site)? + site.len();
        values.push(value);
    }
    let constants: Vec<Option<&[u8]>> = values.iter().map(|&value| data.get(value..value + 4)).collect();
    if constants.iter().all(|constant| *constant == Some(&[1, 0, 0, 0][..])) {
        return Ok(false);
    }
    if !constants.iter().all(|constant| *constant == Some(&[0, 0, 0, 0][..])) {
        return Err("the visible constants are neither 0 nor 1".into());
    }
    for value in values {
        data[value] = 1;
    }
    Ok(true)
}

fn lan_enters_connect_root(data: &mut Vec<u8>) -> Result<bool, String> {
    if find_once(data, MENU_PAGE_TEST_LAN).is_ok() && find_once(data, MENU_PAGE_TEST).is_err() {
        return Ok(false);
    }
    let at = find_once(data, MENU_PAGE_TEST)?;
    data.splice(at..at + MENU_PAGE_TEST.len(), MENU_PAGE_TEST_LAN.iter().copied());
    Ok(true)
}

/// Inflates one VOL slot: the file's bytes, checked against the slot header's size.
pub fn unpack_slot(slot: &[u8]) -> Result<Vec<u8>, String> {
    if slot.len() < 8 || slot[..4] != SLOT_MAGIC {
        return Err("not a compressed VOL file".into());
    }
    let size = -i32::from_le_bytes([slot[4], slot[5], slot[6], slot[7]]) as i64;
    if size <= 0 || size as usize > MAX_INFLATED {
        return Err(format!("inflated size {size} is out of range"));
    }
    let mut data = Vec::with_capacity(size as usize);
    DeflateDecoder::new(&slot[8..]).take(MAX_INFLATED as u64 + 1).read_to_end(&mut data).map_err(|error| error.to_string())?;
    if data.len() != size as usize {
        return Err(format!("inflated to {} bytes, the header says {size}", data.len()));
    }
    Ok(data)
}

/// Packs a file into a slot of `slot_bytes`: header, raw deflate at the best level, zero padding.
pub fn pack_slot(data: &[u8], slot_bytes: usize) -> Result<Vec<u8>, String> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(data).map_err(|error| error.to_string())?;
    let packed = encoder.finish().map_err(|error| error.to_string())?;
    if packed.len() + 8 > slot_bytes {
        return Err(format!("{} bytes compressed do not fit the slot's {}", packed.len(), slot_bytes - 8));
    }
    let mut slot = Vec::with_capacity(slot_bytes);
    slot.extend_from_slice(&SLOT_MAGIC);
    slot.extend_from_slice(&(-(data.len() as i32)).to_le_bytes());
    slot.extend_from_slice(&packed);
    slot.resize(slot_bytes, 0);
    Ok(slot)
}

/// FNV-1a 64, as `native/disc_overlay.hpp` checks each record's original bytes.
pub fn fnv1a64(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325u64, |hash, byte| (hash ^ *byte as u64).wrapping_mul(0x0000_0100_0000_01B3))
}

/// One range of the overlay: the image's byte offset, its original bytes' hash and the new bytes.
pub struct OverlayRecord {
    pub offset: u64,
    pub original_hash: u64,
    pub bytes: Vec<u8>,
}

/// The overlay file's bytes (layout in `native/disc_overlay.hpp`).
pub fn overlay_bytes(disc_size: u64, records: &[OverlayRecord]) -> Vec<u8> {
    let mut out = b"GT4DOVL1".to_vec();
    out.extend_from_slice(&disc_size.to_le_bytes());
    out.extend_from_slice(&(records.len() as u32).to_le_bytes());
    for record in records {
        out.extend_from_slice(&record.offset.to_le_bytes());
        out.extend_from_slice(&(record.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&record.original_hash.to_le_bytes());
        out.extend_from_slice(&record.bytes);
    }
    out
}

/// Patches one slot: unpack, change, pack again into the same size. `None` when the file already has the LAN menus.
fn patched_slot(file: &VolFile, slot: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut data = unpack_slot(slot)?;
    if !(file.patch)(&mut data)? {
        return Ok(None);
    }
    pack_slot(&data, file.slot_bytes).map(Some)
}

/// Writes the LAN menus overlay for the Spec II disc at `disc` to `out`. The disc is only read. A file the image already
/// has in its LAN form gets no record (an overlay with no records changes nothing).
pub fn write_overlay(disc: &Path, out: &Path) -> Result<(), String> {
    let mut iso = Iso::open(disc).map_err(|error| error.to_string())?;
    let vol = iso.find(VOL_FILE).map_err(|error| error.to_string())?;
    let vol_start = vol.extent_sector * SECTOR_BYTES;
    let disc_size = iso.length_bytes();
    let mut image = fs::File::open(disc).map_err(|error| error.to_string())?;
    let mut records = Vec::new();
    for file in &FILES {
        let offset = vol_start + file.offset;
        let mut slot = vec![0u8; file.slot_bytes];
        std::io::Seek::seek(&mut image, std::io::SeekFrom::Start(offset)).map_err(|error| error.to_string())?;
        image.read_exact(&mut slot).map_err(|error| format!("{}: {error}", file.name))?;
        if let Some(bytes) = patched_slot(file, &slot).map_err(|error| format!("{}: {error}", file.name))? {
            records.push(OverlayRecord { offset, original_hash: fnv1a64(&slot), bytes });
        }
    }
    let staging = out.with_extension("overlay.new");
    fs::write(&staging, overlay_bytes(disc_size, &records)).map_err(|error| error.to_string())?;
    fs::rename(&staging, out).map_err(|error| error.to_string())
}

/// Writes the overlay unless one newer than the disc image is already there. Returns its path.
pub fn ensure_overlay(disc: &Path, folder: &Path) -> Result<std::path::PathBuf, String> {
    let out = folder.join(OVERLAY_FILE);
    let modified = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
    if let (Some(overlay), Some(image)) = (modified(&out), modified(disc)) {
        if overlay >= image {
            return Ok(out);
        }
    }
    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    write_overlay(disc, &out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arcade_like() -> Vec<u8> {
        let mut data = b"head ".to_vec();
        for site in LAN_BATTLE_SITES {
            data.extend_from_slice(site);
            data.extend_from_slice(&[0, 0, 0, 0]);
            data.extend_from_slice(b" filler ");
        }
        data
    }

    #[test]
    fn fnv1a64_matches_the_native_reference() {
        assert_eq!(fnv1a64(b""), 0xCBF2_9CE4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xAF63_DC4C_8601_EC8C);
    }

    #[test]
    fn slots_round_trip() {
        let data = arcade_like().repeat(20);
        let slot = pack_slot(&data, 4096).unwrap();
        assert_eq!(slot.len(), 4096);
        assert_eq!(unpack_slot(&slot).unwrap(), data);
    }

    #[test]
    fn a_file_that_does_not_fit_its_slot_is_refused() {
        let data: Vec<u8> = (0..4000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        assert!(pack_slot(&data, 64).is_err());
    }

    #[test]
    fn lan_battle_becomes_visible() {
        let mut data = arcade_like();
        assert_eq!(show_lan_battle(&mut data), Ok(true));
        for site in LAN_BATTLE_SITES {
            let at = find_once(&data, site).unwrap() + site.len();
            assert_eq!(&data[at..at + 4], &[1, 0, 0, 0]);
        }
        // Already changed (an image patched before): nothing to lay over.
        let before = data.clone();
        assert_eq!(show_lan_battle(&mut data), Ok(false));
        assert_eq!(data, before);
        // Another value: refused.
        let at = find_once(&data, LAN_BATTLE_SITES[0]).unwrap() + LAN_BATTLE_SITES[0].len();
        data[at] = 7;
        assert!(show_lan_battle(&mut data).is_err());
    }

    #[test]
    fn the_menu_page_test_changes_once() {
        let mut data = [b"x".as_slice(), MENU_PAGE_TEST, b"y"].concat();
        assert_eq!(lan_enters_connect_root(&mut data), Ok(true));
        assert_eq!(data, [b"x".as_slice(), MENU_PAGE_TEST_LAN, b"y"].concat());
        assert_eq!(lan_enters_connect_root(&mut data), Ok(false));
        let mut neither = b"nothing here".to_vec();
        assert!(lan_enters_connect_root(&mut neither).is_err());
        let mut twice = [MENU_PAGE_TEST, MENU_PAGE_TEST].concat();
        assert!(lan_enters_connect_root(&mut twice).is_err());
    }

    #[test]
    fn the_overlay_layout_matches_the_native_reader() {
        let bytes = overlay_bytes(100, &[OverlayRecord { offset: 10, original_hash: 5, bytes: vec![1, 2] }]);
        let mut expected = b"GT4DOVL1".to_vec();
        expected.extend_from_slice(&100u64.to_le_bytes());
        expected.extend_from_slice(&1u32.to_le_bytes());
        expected.extend_from_slice(&10u64.to_le_bytes());
        expected.extend_from_slice(&2u32.to_le_bytes());
        expected.extend_from_slice(&5u64.to_le_bytes());
        expected.extend_from_slice(&[1, 2]);
        assert_eq!(bytes, expected);
    }
}
