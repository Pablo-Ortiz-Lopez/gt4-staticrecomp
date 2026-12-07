//! The game's disc: an ISO 9660 image holding `GT4.VOL`, the volume every game file lives in.
//!
//! The volume's file catalogue is a B-tree of 2 KiB pages, each page stored deflated and XOR-masked, with the table of
//! page offsets masked too. Its leaves name every file by parent directory and name, with where its data starts and
//! whether it is stored as is or deflated (with an 8-byte header: a magic word and the size's complement).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

type Result<T> = std::result::Result<T, String>;

const SECTOR: u64 = 2048;
const PAGE: usize = 2048;
const CATALOGUE_MAGIC: u32 = 0xacb9_90ad;
const CATALOGUE_VERSION: u32 = 0x0003_0001;
const PAGE_OFFSET_KEY: u32 = 0x14ac_327a;
const PAGE_MASK: u8 = 0x55;
const DEFLATED_MAGIC: u32 = 0xfff7_eec5;
/// How far into the volume the catalogue is looked for (it sits after the boot files, some 17 MB in).
const CATALOGUE_SEARCH: u64 = 64 << 20;
/// No file the editor reads comes near this; anything larger is a damaged catalogue.
const FILE_LIMIT: usize = 64 << 20;

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

/// A raw deflate stream inflated to exactly `size` bytes (the catalogue's pages end without a final block).
fn inflate(data: &[u8], size: usize) -> Result<Vec<u8>> {
    use miniz_oxide::inflate::TINFLStatus;
    use miniz_oxide::inflate::core::{DecompressorOxide, decompress, inflate_flags};
    let mut out = vec![0u8; size];
    let mut state = DecompressorOxide::new();
    let flags = inflate_flags::TINFL_FLAG_USING_NON_WRAPPING_OUTPUT_BUF;
    let (status, _, written) = decompress(&mut state, data, &mut out, 0, flags);
    // A stream without a final block stops when its input runs out: that is fine once every byte is there.
    let ended = matches!(status, TINFLStatus::Done | TINFLStatus::NeedsMoreInput | TINFLStatus::FailedCannotMakeProgress);
    if !ended || written != size {
        return Err(format!("a deflated block does not inflate to {size} bytes ({status:?}, {written})"));
    }
    Ok(out)
}

struct Entry {
    name: String,
    lba: u32,
    size: u32,
    directory: bool,
}

/// The entries of an ISO 9660 directory.
fn iso_directory(file: &mut File, lba: u32, size: u32) -> Result<Vec<Entry>> {
    let mut data = vec![0u8; size as usize];
    file.seek(SeekFrom::Start(u64::from(lba) * SECTOR)).map_err(|e| e.to_string())?;
    file.read_exact(&mut data).map_err(|e| format!("the disc image is cut short: {e}"))?;
    let mut entries = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let length = data[at] as usize;
        if length == 0 {
            at = (at / SECTOR as usize + 1) * SECTOR as usize;
            continue;
        }
        if at + length > data.len() || length < 34 {
            return Err("the disc image has a damaged directory".into());
        }
        let record = &data[at..at + length];
        let name_length = record[32] as usize;
        let name = &record[33..(33 + name_length).min(length)];
        if name != [0] && name != [1] {
            let name = String::from_utf8_lossy(name);
            let name = name.split(';').next().unwrap_or_default().to_string();
            entries.push(Entry { name, lba: u32_at(record, 2), size: u32_at(record, 10), directory: record[25] & 2 != 0 });
        }
        at += length;
    }
    Ok(entries)
}

#[derive(Clone, Copy)]
struct Stored {
    offset: u64,
    stored: usize,
    size: usize,
    deflated: bool,
}

/// `GT4.VOL` inside a disc image, with its catalogue read.
pub struct Volume {
    file: File,
    files: HashMap<String, Stored>,
    /// The disc's boot executable's name (`SCUS_973.28`), which tells the game's region and edition.
    pub boot: String,
}

impl Volume {
    pub fn open(iso: &Path) -> Result<Volume> {
        let mut file = File::open(iso).map_err(|e| format!("{}: {e}", iso.display()))?;
        let mut descriptor = vec![0u8; SECTOR as usize];
        file.seek(SeekFrom::Start(16 * SECTOR)).map_err(|e| e.to_string())?;
        file.read_exact(&mut descriptor).map_err(|_| format!("{} is not a disc image", iso.display()))?;
        if &descriptor[1..6] != b"CD001" {
            return Err(format!("{} is not a disc image", iso.display()));
        }
        let root = &descriptor[156..190];
        let entries = iso_directory(&mut file, u32_at(root, 2), u32_at(root, 10))?;
        let volume = entries
            .iter()
            .find(|e| !e.directory && e.name == "GT4.VOL")
            .ok_or_else(|| format!("{} is not a Gran Turismo 4 disc (it has no GT4.VOL)", iso.display()))?;
        let boot = entries
            .iter()
            .find(|e| !e.directory && e.name.len() == 11 && e.name.as_bytes()[4] == b'_' && e.name.as_bytes()[8] == b'.')
            .map(|e| e.name.clone())
            .ok_or("the disc has no boot executable")?;
        let base = u64::from(volume.lba) * SECTOR;
        // The game reads the volume by sector, not through its ISO 9660 record: some rebuilt images (with other music)
        // declare a GT4.VOL far smaller than the data its catalogue points at, which follows it in the image. So the
        // volume is taken to run to the end of the image, or its declared size if that is larger.
        let image_size = file.metadata().map_err(|e| e.to_string())?.len();
        let volume_size = u64::from(volume.size).max(image_size.saturating_sub(base));
        let mut vol = Volume { file, files: HashMap::new(), boot };
        let toc = vol.find_catalogue(base, volume_size)?;
        vol.files = vol.read_catalogue(base, toc, volume_size)?;
        Ok(vol)
    }

    fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>> {
        let mut data = vec![0u8; length];
        self.file.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
        self.file.read_exact(&mut data).map_err(|e| format!("the disc image is cut short: {e}"))?;
        Ok(data)
    }

    /// The catalogue's offset in the volume: the first sector that starts with its header.
    fn find_catalogue(&mut self, base: u64, volume_size: u64) -> Result<u64> {
        let chunk = 1u64 << 20;
        let mut at = 0;
        while at < CATALOGUE_SEARCH.min(volume_size) {
            let data = self.read_at(base + at, chunk.min(volume_size - at) as usize)?;
            for sector in data.chunks(SECTOR as usize) {
                if sector.len() >= 8 && u32_at(sector, 0) == CATALOGUE_MAGIC && u32_at(sector, 4) == CATALOGUE_VERSION {
                    return Ok(at);
                }
                at += SECTOR;
            }
        }
        Err("the disc's GT4.VOL has no file catalogue".into())
    }

    fn read_catalogue(&mut self, base: u64, toc: u64, volume_size: u64) -> Result<HashMap<String, Stored>> {
        let damaged = || "the disc's file catalogue is damaged".to_string();
        let header = self.read_at(base + toc, 64)?;
        let stored_size = u32_at(&header, 8) as usize;
        let physical_pages = u64::from(u32_at(&header, 12));
        let page_bytes = u16_at(&header, 16) as usize;
        let pages = u16_at(&header, 18) as usize;
        if page_bytes != PAGE || !(64..=4 << 20).contains(&stored_size) || pages == 0 {
            return Err(damaged());
        }
        let stored = self.read_at(base + toc, stored_size)?;
        let data_start = toc + physical_pages * SECTOR;
        let offsets: Vec<usize> = (0..=pages)
            .map(|i| (u32_at(&stored, 64 + i * 4) ^ ((i as u32 + 1).wrapping_mul(PAGE_OFFSET_KEY))) as usize)
            .collect();

        // Directories by id (parent, name) and files (parent, name, data).
        let mut directories: HashMap<u32, (u32, String)> = HashMap::new();
        let mut leaves: Vec<(u32, String, Stored)> = Vec::new();
        for pair in offsets.windows(2) {
            let (from, to) = (pair[0], pair[1]);
            if from >= to || to > stored.len() {
                return Err(damaged());
            }
            let mut page = inflate(&stored[from..to], PAGE)?;
            page.iter_mut().for_each(|b| *b ^= PAGE_MASK);
            let (kind, count) = (u16_at(&page, 0), u16_at(&page, 2) as usize);
            if kind != 0 {
                continue; // an index page: its keys only route lookups
            }
            for i in 0..count / 2 {
                let slot = PAGE - (i + 1) * 8;
                let (key_at, key_len) = (u16_at(&page, slot) as usize, u16_at(&page, slot + 2) as usize);
                let (meta_at, meta_len) = (u16_at(&page, slot + 4) as usize, u16_at(&page, slot + 6) as usize);
                if key_len < 5 || key_at + key_len > PAGE || meta_len == 0 || meta_at + meta_len > PAGE {
                    return Err(damaged());
                }
                let key = &page[key_at..key_at + key_len];
                let parent = u32::from_be_bytes(key[..4].try_into().unwrap());
                let name = String::from_utf8_lossy(&key[4..]).into_owned();
                let meta = &page[meta_at..meta_at + meta_len];
                match (meta[0], meta_len) {
                    (0, 5) => {
                        directories.insert(u32_at(meta, 1), (parent, name));
                    }
                    (1, 13) | (2, 17) => {
                        let deflated = meta[0] == 2;
                        let stored_len = u32_at(meta, 9) as usize;
                        let size = if deflated { u32_at(meta, 13) as usize } else { stored_len };
                        let offset = data_start + u64::from(u32_at(meta, 1)) * SECTOR;
                        if offset + stored_len as u64 > volume_size {
                            continue; // stored past the end of the image (Spec II's movies): not readable from here
                        }
                        leaves.push((parent, name, Stored { offset: base + offset, stored: stored_len, size, deflated }));
                    }
                    _ => return Err(damaged()),
                }
            }
        }
        let path_of = |mut id: u32| -> Result<String> {
            let mut parts = Vec::new();
            for _ in 0..64 {
                let Some((parent, name)) = directories.get(&id) else { return Err(damaged()) };
                if *parent == 0 {
                    parts.reverse();
                    return Ok(parts.join("/"));
                }
                parts.push(name.as_str());
                id = *parent;
            }
            Err(damaged())
        };
        let mut files = HashMap::new();
        for (parent, name, stored) in leaves {
            let dir = path_of(parent)?;
            files.insert(if dir.is_empty() { name } else { format!("{dir}/{name}") }, stored);
        }
        Ok(files)
    }

    /// Every file's path (`specdb/GT4_US2560/RACE.dbt`...).
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    pub fn exists(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    /// A file's contents, inflated if it is stored deflated.
    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        let s = *self.files.get(path).ok_or_else(|| format!("the disc has no {path}"))?;
        if s.stored > FILE_LIMIT || s.size > FILE_LIMIT {
            return Err(format!("{path} is too large"));
        }
        let data = self.read_at(s.offset, s.stored)?;
        if !s.deflated {
            return Ok(data);
        }
        if data.len() < 8 || u32_at(&data, 0) != DEFLATED_MAGIC || u32_at(&data, 4).wrapping_add(s.size as u32) != 0 {
            return Err(format!("{path} is damaged"));
        }
        inflate(&data[8..], s.size)
    }
}
