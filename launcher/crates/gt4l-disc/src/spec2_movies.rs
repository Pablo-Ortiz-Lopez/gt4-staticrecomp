//! Fork: Spec II's course movies, read from the player's own Gran Turismo 4 disc through a disc overlay
//! (`native/disc_overlay.hpp`, version 2). No image is written or copied.
//!
//! Spec II's Course Select asks for `mpeg/main/<course code>.pss` as GT4 does, but the Spec II disc carries only five
//! movies, so the course preview stays still. GT4 NTSC keeps one movie per course in the `GT4.VOL` of its second layer.
//! The overlay adds those movies after the end of the Spec II image (extents read straight from the GT4 image) and
//! rewrites Spec II's catalogue so `mpeg/main` lists them: the leaf holding `mpeg/main` is split into as many leaves as
//! the new records need, and its parent index page (split too when full, the root then gets the new separator) points
//! to the new leaves. Every new record is then looked up through the index as the game does, and every movie must start
//! with an MPEG pack header.
//!
//! The catalogue ("ToC", version 3): a 64-byte header (magic, version, stored size, physical pages, page bytes, logical
//! pages), a table of `logical + 1` page offsets each XORed with `(index + 1) * 0x14AC327A`, then each 2048-byte page as
//! raw DEFLATE of the page XORed with 0x55. A record's key is the parent directory id (big-endian u32) plus the name; a
//! file's metadata is `u8 kind (1), u32 data page, u32 modified, u32 size`, the data page counting 2 KiB pages from the
//! volume's data start (the catalogue's offset plus its physical pages); a directory's is `u8 kind (0), u32 id, ...`.
//!
//! Leaf page (kind 0): `u16 kind, u16 count (2 * entries + 1), i32 next leaf, i32 previous leaf`; from byte 12 each
//! entry's key then its metadata, each 4-byte aligned; the entry table grows down from the page end (8 bytes per entry:
//! key offset, key size, metadata offset, metadata size); right below it a u32 whose high half is the aligned end of the
//! data. Index page (kind 1): the same header; keys only; a table entry is (key offset, key size, child page as two u16);
//! the u32 below the table is the rightmost child. Child i holds the keys below separator i.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use flate2::write::DeflateEncoder;
use flate2::{Compression, Decompress, FlushDecompress};

/// The overlay file the launcher writes next to the prepared files.
pub const OVERLAY_FILE: &str = "course-movies.overlay";
/// What the overlay was made from (paths, sizes and times of both images); a change rebuilds it.
const KEY_FILE: &str = "course-movies.key";

const SECTOR: u64 = 2048;
const PAGE: usize = 2048;
/// Spec II 1.10's `GT4.VOL` (the standard and the European-music images).
const SPEC2_VOL_LBA: u64 = 107_609;
const CATALOGUE_MAGIC: [u8; 8] = [0xAD, 0x90, 0xB9, 0xAC, 0x01, 0x00, 0x03, 0x00];
const MPEG_PACK: [u8; 4] = [0x00, 0x00, 0x01, 0xBA];

/// Courses Spec II has and GT4 has no movie for: the movie of the same place.
const ALIASES: &[(&str, &str)] = &[
    ("fisco_slalom", "fisco"),
    ("sarthe24", "sarthe"),
    ("sarthe_old24", "sarthe_old"),
    ("ss_grandcanyon", "grandcanyon"),
    ("gymkhana_free", "gymkhana"),
    ("gymkhana_maze", "gymkhana"),
    ("gymkhana_spiral_r", "gymkhana"),
    ("gymkhana_spral", "gymkhana"),
    ("gymkhana_super", "gymkhana"),
    ("testcourse_100m", "testcourse"),
    ("testcourse_200m", "testcourse"),
    ("testcourse_500m", "testcourse"),
    ("testcourse_1000m", "testcourse"),
];

/// The movie names a Spec II course may take, in order: its own code, then without the `r_` (reverse) or `tt_` (a course
/// from Tourist Trophy: `tt_valencia` is the Tourist Trophy disc's `valencia`) prefix, then its alias (`ALIASES`).
fn movie_names(code: &str) -> Vec<String> {
    let mut names = vec![code.to_string()];
    for prefix in ["r_", "tt_"] {
        if let Some(stripped) = code.strip_prefix(prefix) {
            names.push(stripped.to_string());
        }
    }
    if let Some((_, alias)) = ALIASES.iter().find(|(course, _)| *course == code) {
        names.push(alias.to_string());
    }
    names
}

/// The courses of a Spec II image (`crs`) and the movies its `mpeg/main` already has (`<name>.pss`).
fn spec2_courses(spec2: &Path) -> Result<(BTreeSet<String>, BTreeSet<String>), String> {
    let mut image = File::open(spec2).map_err(|error| format!("{}: {error}", spec2.display()))?;
    let catalogue = find_catalogue(&mut image, SPEC2_VOL_LBA * SECTOR, 256 << 20).map_err(|error| format!("Spec II: {error}"))?;
    let recs = records(&catalogue.pages)?;
    let dirs = folders(&recs)?;
    let find_dir = |name: &str, parent_name: Option<&str>| -> Result<[u8; 4], String> {
        let hits: Vec<u32> = dirs
            .iter()
            .filter(|(_, (parent, n))| n == name && parent_name.map_or(true, |p| dirs.get(parent).map(|(_, pn)| pn.as_str()) == Some(p)))
            .map(|(id, _)| *id)
            .collect();
        match hits.as_slice() {
            [id] => Ok(id.to_be_bytes()),
            _ => Err(format!("Spec II: the folder {name} is not where it should be")),
        }
    };
    let (main_key, crs_key) = (find_dir("main", Some("mpeg"))?, find_dir("crs", None)?);
    let (mut courses, mut present) = (BTreeSet::new(), BTreeSet::new());
    for (key, _, _) in &recs {
        if key.len() < 4 {
            continue;
        }
        let name = String::from_utf8_lossy(&key[4..]).into_owned();
        if key[..4] == main_key {
            present.insert(name);
        } else if key[..4] == crs_key && !name.contains('.') {
            courses.insert(name);
        }
    }
    Ok((courses, present))
}

/// The movies an asset disc gives the games, given the sources ahead of it (`before`, in the overlays' order): each thing comes
/// from the first source that has it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiscGives {
    /// The PAL opening (both games, with "PAL opening and music").
    pub opening: bool,
    /// The course movies Spec II takes from it (`None` without a Spec II image to compare with).
    pub courses: Option<BTreeSet<String>>,
}

impl DiscGives {
    /// The movies of the disc that are used: the course movies and the opening. Those of a PAL disc are converted
    /// (`pal_movies::convert`); the rest of its movies are left alone.
    pub fn movies(&self) -> BTreeSet<String> {
        let mut movies = self.courses.clone().unwrap_or_default();
        if self.opening {
            movies.insert(INTRO_MOVIE.to_string());
        }
        movies
    }
}

/// What `disc` gives (see [`DiscGives`]). A Tourist Trophy disc after a Gran Turismo 4 gives Spec II only `valencia`;
/// alone with Spec II, all its course movies.
pub fn disc_gives(spec2: Option<&Path>, before: &[PathBuf], disc: &Path) -> Result<DiscGives, String> {
    let earlier: Vec<SourceDisc> = before.iter().filter_map(|path| SourceDisc::open(path).ok()).collect();
    let this = SourceDisc::open(disc)?;
    let has = |name: &str| this.movies.contains_key(name) || this.other.contains_key(name);
    let opening = has(INTRO_MOVIE) && !earlier.iter().any(|source| source.movies.contains_key(INTRO_MOVIE));
    let courses = match spec2 {
        None => None,
        Some(spec2) => {
            let (courses, present) = spec2_courses(spec2)?;
            let mut needed = BTreeSet::new();
            for code in courses.iter().filter(|code| !present.contains(&format!("{code}.pss"))) {
                let names = movie_names(code);
                if earlier.iter().any(|source| names.iter().any(|name| source.movies.contains_key(name))) {
                    continue;
                }
                if let Some(name) = names.iter().find(|name| has(name)) {
                    needed.insert(name.clone());
                }
            }
            Some(needed)
        }
    };
    Ok(DiscGives { opening, courses })
}

/// What an overlay adds: the courses that get a movie and the GT4 movies read for them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Summary {
    /// Whether the opening is the PAL one (`Wants::intro` and a source has it).
    pub intro: bool,
    /// PAL tracks given to Spec II's track slots (`Wants::music`), 0 without them.
    pub music_tracks: usize,
    pub courses: usize,
    pub new_records: usize,
    pub movies: usize,
    pub movie_bytes: u64,
    /// Courses that take their movie from each source disc, in the order given.
    pub from_each: Vec<usize>,
    /// Source discs that could not be used, with why.
    pub refused: Vec<String>,
    /// Course movies of the sources left out because Spec II cannot play their picture size (PAL discs).
    pub other_format: usize,
}

/// What the overlay gives Spec II: the course movies, and the PAL opening (the `opening` movie of a source, in practice
/// a PAL Gran Turismo 4 disc's converted by `pal_movies`, sound included) in place of the disc's `opening_us.pss`.
///
/// And the PAL music (`music`): Spec II keeps its 65 track ids and file names (`sound_gt/ads/us`), and they are filled
/// in order with the tracks a PAL Gran Turismo 4 disc has and Spec II lacks (`bgm/uk`, 32 on the PAL disc), again
/// from the first when they run out; the music list (`ads.inf`) gets their titles (`mads`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wants {
    pub courses: bool,
    pub intro: bool,
    pub music: bool,
}

/// The music list a Spec II with the PAL music reads, written next to the overlay (an overlay record cannot lie past
/// the disc's end, so it is read from this file like a source).
pub const MUSIC_LIST_FILE: &str = "spec2-music.inf";

/// The movie a source gives for the opening.
pub const INTRO_MOVIE: &str = "opening";
/// Spec II's own opening, in mpeg/main.
const SPEC2_INTRO: &str = "opening_us.pss";

fn read_at(file: &mut File, offset: u64, length: usize) -> Result<Vec<u8>, String> {
    let mut bytes = vec![0u8; length];
    file.seek(SeekFrom::Start(offset)).map_err(|error| error.to_string())?;
    file.read_exact(&mut bytes).map_err(|error| format!("reading {length} bytes at {offset}: {error}"))?;
    Ok(bytes)
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16, String> {
    bytes.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| "a catalogue page is cut short".to_string())
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| "a catalogue page is cut short".to_string())
}

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

/// A `GT4.VOL` catalogue: where it is (absolute byte offset), its stored bytes, its physical pages, page offsets and
/// pages (inflated, unmasked).
struct Catalogue {
    at: u64,
    stored: Vec<u8>,
    physical: u32,
    offsets: Vec<u32>,
    pages: Vec<Vec<u8>>,
}

impl Catalogue {
    /// The absolute offset of data page 0.
    fn data_start(&self) -> u64 {
        self.at + u64::from(self.physical) * SECTOR
    }
}

/// Finds the catalogue at a sector start in `window` bytes from `start`, and reads it.
fn find_catalogue(file: &mut File, start: u64, window: u64) -> Result<Catalogue, String> {
    const CHUNK: u64 = 8 << 20;
    let mut base = start;
    while base < start + window {
        let length = CHUNK.min(start + window - base) as usize;
        let chunk = match read_at(file, base, length) {
            Ok(chunk) => chunk,
            Err(_) => break,
        };
        for at in (0..chunk.len()).step_by(PAGE) {
            if chunk[at..].starts_with(&CATALOGUE_MAGIC) {
                let absolute = base + at as u64;
                let header = read_at(file, absolute, 64)?;
                let size = u32_at(&header, 8)? as usize;
                let stored = read_at(file, absolute, size)?;
                let (physical, offsets, pages) = pages_of(&stored)?;
                return Ok(Catalogue { at: absolute, stored, physical, offsets, pages });
            }
        }
        base += CHUNK;
    }
    Err("no GT4.VOL catalogue where this disc should have it".into())
}

fn page_key(index: usize) -> u32 {
    ((index as u64 + 1) * 0x14AC_327A) as u32
}

fn pages_of(stored: &[u8]) -> Result<(u32, Vec<u32>, Vec<Vec<u8>>), String> {
    let size = u32_at(stored, 8)? as usize;
    let physical = u32_at(stored, 12)?;
    let page_bytes = u16_at(stored, 16)?;
    let logical = u16_at(stored, 18)? as usize;
    if size != stored.len() || page_bytes as usize != PAGE {
        return Err("the catalogue header is not the expected one".into());
    }
    let offsets: Vec<u32> = (0..=logical).map(|i| u32_at(stored, 64 + i * 4).map(|v| v ^ page_key(i))).collect::<Result<_, _>>()?;
    let mut pages = Vec::with_capacity(logical);
    for pair in offsets.windows(2) {
        let (left, right) = (pair[0] as usize, pair[1] as usize);
        let blob = stored.get(left..right).ok_or("a catalogue page lies outside the catalogue")?;
        // Raw DEFLATE; some discs' pages end without a final block, so the page is complete once 2048 bytes came out.
        let mut page = Vec::with_capacity(PAGE);
        Decompress::new(false)
            .decompress_vec(blob, &mut page, FlushDecompress::Sync)
            .map_err(|error| format!("a catalogue page does not inflate: {error}"))?;
        if page.len() != PAGE {
            return Err("a catalogue page has the wrong size".into());
        }
        pages.push(page.iter().map(|b| b ^ 0x55).collect());
    }
    Ok((physical, offsets, pages))
}

/// A page read into its entries. Leaf: `leaf` holds (key, metadata). Index: `index` holds (separator, child) and
/// `tail` is the rightmost child.
#[derive(Debug, Clone, Default)]
struct PageData {
    kind: u16,
    next: i32,
    previous: i32,
    leaf: Vec<(Vec<u8>, Vec<u8>)>,
    index: Vec<(Vec<u8>, u32)>,
    tail: u32,
}

fn read_page(page: &[u8]) -> Result<PageData, String> {
    let kind = u16_at(page, 0)?;
    let entries = (u16_at(page, 2)? / 2) as usize;
    let next = u32_at(page, 4)? as i32;
    let previous = u32_at(page, 8)? as i32;
    if entries * 8 + 4 > PAGE {
        return Err("a catalogue page has too many entries".into());
    }
    let table_start = PAGE - entries * 8 - 4;
    let mut data = PageData { kind, next, previous, tail: u32_at(page, table_start)?, ..PageData::default() };
    for e in 0..entries {
        let at = PAGE - (e + 1) * 8;
        let (ko, ks, mo, ms) =
            (u16_at(page, at)? as usize, u16_at(page, at + 2)? as usize, u16_at(page, at + 4)? as usize, u16_at(page, at + 6)? as usize);
        let key = page.get(ko..ko + ks).ok_or("a catalogue key lies outside its page")?.to_vec();
        if kind == 0 {
            data.leaf.push((key, page.get(mo..mo + ms).ok_or("catalogue metadata lies outside its page")?.to_vec()));
        } else {
            data.index.push((key, (mo | ms << 16) as u32));
        }
    }
    Ok(data)
}

fn leaf_fits(items: &[(Vec<u8>, Vec<u8>)]) -> bool {
    let mut end = 12;
    for (key, meta) in items {
        end = align4(end) + key.len();
        end = align4(end) + meta.len();
    }
    align4(end) + items.len() * 8 + 4 <= PAGE
}

fn index_fits(items: &[(Vec<u8>, u32)]) -> bool {
    let mut end = 12;
    for (key, _) in items {
        end = align4(end) + key.len();
    }
    align4(end) + items.len() * 8 + 4 <= PAGE
}

fn header(page: &mut [u8], kind: u16, entries: usize, next: i32, previous: i32) {
    page[0..2].copy_from_slice(&kind.to_le_bytes());
    page[2..4].copy_from_slice(&((2 * entries + 1) as u16).to_le_bytes());
    page[4..8].copy_from_slice(&next.to_le_bytes());
    page[8..12].copy_from_slice(&previous.to_le_bytes());
}

fn table_entry(page: &mut [u8], e: usize, a: usize, b: usize, c: usize, d: usize) {
    let at = PAGE - (e + 1) * 8;
    for (i, value) in [a, b, c, d].into_iter().enumerate() {
        page[at + i * 2..at + i * 2 + 2].copy_from_slice(&(value as u16).to_le_bytes());
    }
}

fn write_leaf(items: &[(Vec<u8>, Vec<u8>)], next: i32, previous: i32) -> Result<Vec<u8>, String> {
    if !leaf_fits(items) {
        return Err("a catalogue leaf overflows".into());
    }
    let mut page = vec![0u8; PAGE];
    header(&mut page, 0, items.len(), next, previous);
    let mut end = 12;
    for (e, (key, meta)) in items.iter().enumerate() {
        let ko = align4(end);
        page[ko..ko + key.len()].copy_from_slice(key);
        let mo = align4(ko + key.len());
        page[mo..mo + meta.len()].copy_from_slice(meta);
        end = mo + meta.len();
        table_entry(&mut page, e, ko, key.len(), mo, meta.len());
    }
    let table_start = PAGE - items.len() * 8 - 4;
    page[table_start + 2..table_start + 4].copy_from_slice(&(align4(end) as u16).to_le_bytes());
    Ok(page)
}

fn write_index(items: &[(Vec<u8>, u32)], rightmost: u32, next: i32, previous: i32) -> Result<Vec<u8>, String> {
    if !index_fits(items) {
        return Err("a catalogue index page overflows".into());
    }
    let mut page = vec![0u8; PAGE];
    header(&mut page, 1, items.len(), next, previous);
    let mut end = 12;
    for (e, (key, child)) in items.iter().enumerate() {
        let ko = align4(end);
        page[ko..ko + key.len()].copy_from_slice(key);
        end = ko + key.len();
        table_entry(&mut page, e, ko, key.len(), (*child & 0xFFFF) as usize, (*child >> 16) as usize);
    }
    let table_start = PAGE - items.len() * 8 - 4;
    page[table_start..table_start + 4].copy_from_slice(&rightmost.to_le_bytes());
    Ok(page)
}

/// Every leaf record: (key, metadata, page index).
fn records(pages: &[Vec<u8>]) -> Result<Vec<(Vec<u8>, Vec<u8>, usize)>, String> {
    let mut out = Vec::new();
    for (index, page) in pages.iter().enumerate() {
        let data = read_page(page)?;
        if data.kind == 0 {
            out.extend(data.leaf.into_iter().map(|(key, meta)| (key, meta, index)));
        }
    }
    Ok(out)
}

/// The one index page no other index page points to.
fn root_page(pages: &[Vec<u8>]) -> Result<usize, String> {
    let mut children = BTreeSet::new();
    let mut indices = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        let data = read_page(page)?;
        if data.kind == 1 {
            indices.push(i);
            children.extend(data.index.iter().map(|(_, child)| *child as usize));
            children.insert(data.tail as usize);
        }
    }
    let roots: Vec<usize> = indices.into_iter().filter(|i| !children.contains(i)).collect();
    match roots.as_slice() {
        [root] => Ok(*root),
        _ => Err("the catalogue has no single root page".into()),
    }
}

/// A key's metadata, looked up through the index from the root as the game does.
fn lookup(pages: &[Vec<u8>], root: usize, key: &[u8]) -> Result<Option<Vec<u8>>, String> {
    let mut page = root;
    for _ in 0..16 {
        let data = read_page(pages.get(page).ok_or("an index points outside the catalogue")?)?;
        if data.kind == 0 {
            return Ok(data.leaf.into_iter().find(|(k, _)| k.as_slice() == key).map(|(_, meta)| meta));
        }
        page = data.index.iter().find(|(separator, _)| key < separator.as_slice()).map_or(data.tail, |(_, child)| *child) as usize;
    }
    Err("the catalogue index is too deep".into())
}

/// The stored catalogue with the changed and new pages compressed again and the others kept byte for byte.
fn rebuild(catalogue: &Catalogue, pages: &[Vec<u8>], changed: &BTreeSet<usize>) -> Result<Vec<u8>, String> {
    let original_count = catalogue.pages.len();
    let mut blobs = Vec::with_capacity(pages.len());
    for (index, page) in pages.iter().enumerate() {
        if changed.contains(&index) || index >= original_count {
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
            let masked: Vec<u8> = page.iter().map(|b| b ^ 0x55).collect();
            encoder.write_all(&masked).map_err(|error| error.to_string())?;
            blobs.push(encoder.finish().map_err(|error| error.to_string())?);
        } else {
            let (left, right) = (catalogue.offsets[index] as usize, catalogue.offsets[index + 1] as usize);
            blobs.push(catalogue.stored[left..right].to_vec());
        }
    }
    let table_end = 64 + 4 * (pages.len() + 1);
    let mut offsets = vec![table_end as u32];
    for blob in &blobs {
        offsets.push(offsets.last().unwrap() + blob.len() as u32);
    }
    let mut out = catalogue.stored[..64].to_vec();
    out[8..12].copy_from_slice(&offsets.last().unwrap().to_le_bytes());
    out[18..20].copy_from_slice(&(pages.len() as u16).to_le_bytes());
    for (i, value) in offsets.iter().enumerate() {
        out.extend_from_slice(&(value ^ page_key(i)).to_le_bytes());
    }
    for blob in blobs {
        out.extend_from_slice(&blob);
    }
    if out.len() as u64 > u64::from(catalogue.physical) * SECTOR {
        return Err("the catalogue with the new movies outgrows its pages".into());
    }
    Ok(out)
}

/// The shortest prefix of the right leaf's first key above the left leaf's last key (as the disc's own separators).
fn separator(left_last: &[u8], right_first: &[u8]) -> Vec<u8> {
    (5..=right_first.len()).map(|n| &right_first[..n]).find(|prefix| *prefix > left_last).unwrap_or(right_first).to_vec()
}

fn file_meta(data_page: u32, modified: u32, size: u32) -> Vec<u8> {
    let mut meta = vec![1u8];
    for value in [data_page, modified, size] {
        meta.extend_from_slice(&value.to_le_bytes());
    }
    meta
}

/// (data page, modified, size) of a file record's metadata.
fn file_fields(meta: &[u8]) -> Result<(u32, u32, u32), String> {
    if meta.len() < 13 || meta[0] != 1 {
        return Err("a movie record is not a file".into());
    }
    Ok((u32_at(meta, 1)?, u32_at(meta, 5)?, u32_at(meta, 9)?))
}

fn fnv1a64(data: &[u8]) -> u64 {
    data.iter().fold(0xCBF2_9CE4_8422_2325u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0000_0100_0000_01B3))
}

/// The picture size of Spec II's own movies (NTSC, 29.97 frames per second).
const SPEC2_PICTURE: (u16, u16) = (640, 448);

/// The picture size in the first MPEG sequence header of the movie at `offset` (in its first 256 KiB).
fn picture_size(file: &mut File, offset: u64) -> Option<(u16, u16)> {
    let head = read_at(file, offset, 256 << 10).ok()?;
    let at = head.windows(4).position(|w| w == [0x00, 0x00, 0x01, 0xB3])?;
    let bytes = head.get(at + 4..at + 7)?;
    Some((u16::from(bytes[0]) << 4 | u16::from(bytes[1]) >> 4, u16::from(bytes[1] & 15) << 8 | u16::from(bytes[2])))
}

struct Extent {
    offset: u64,
    length: u64,
    /// (source disc, file of that disc).
    source: (usize, usize),
    source_offset: u64,
}

/// A movie in a source: which of its files, where, its size and the modification time its record carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MovieRef {
    pub(crate) file: usize,
    pub(crate) offset: u64,
    pub(crate) size: u32,
    pub(crate) modified: u32,
}

pub(crate) struct SourceFile {
    pub(crate) path: PathBuf,
    pub(crate) file: File,
    pub(crate) size: u64,
}

/// A source of course movies: a disc image (Gran Turismo 4, whose movies are in the `GT4.VOL` of its second layer, or
/// Tourist Trophy, one layer, movies named `tt_<course>`), or a folder of converted movies (`<course>.pss`, made by
/// `pal_movies` from a PAL disc). `movies` maps a course name to a movie Spec II can play; `other` to one it cannot (a
/// PAL disc's 640x512 at 25 fps), kept for the conversion.
pub(crate) struct SourceDisc {
    pub(crate) path: PathBuf,
    pub(crate) files: Vec<SourceFile>,
    pub(crate) movies: BTreeMap<String, MovieRef>,
    pub(crate) other: BTreeMap<String, MovieRef>,
    /// The music of a Gran Turismo 4 disc (`bgm/uk`, the PAL one's): file name -> where it is.
    pub(crate) sounds: BTreeMap<String, MovieRef>,
}

/// Folder id -> (parent id, name), from a catalogue's directory records.
fn folders(recs: &[(Vec<u8>, Vec<u8>, usize)]) -> Result<BTreeMap<u32, (u32, String)>, String> {
    let mut dirs = BTreeMap::new();
    for (key, meta, _) in recs {
        if meta.first() == Some(&0) && meta.len() >= 5 && key.len() >= 4 {
            let parent = u32::from_be_bytes([key[0], key[1], key[2], key[3]]);
            dirs.insert(u32_at(meta, 1)?, (parent, String::from_utf8_lossy(&key[4..]).into_owned()));
        }
    }
    Ok(dirs)
}

/// The first sector of a file in an image's ISO 9660 root folder (`pvd` is the primary volume descriptor), if it is
/// there.
fn root_file_sector(file: &mut File, pvd: &[u8], name: &str) -> Result<Option<u64>, String> {
    let (lba, size) = (u64::from(u32_at(pvd, 156 + 2)?), u32_at(pvd, 156 + 10)? as usize);
    let folder = read_at(file, lba * SECTOR, size.min(64 * PAGE))?;
    let wanted = format!("{name};1");
    let mut at = 0;
    while at < folder.len() {
        let length = usize::from(folder[at]);
        if length == 0 {
            at = (at / PAGE + 1) * PAGE;
            continue;
        }
        let record = folder.get(at..at + length).ok_or("the image's root folder is cut short")?;
        let name_length = usize::from(*record.get(32).unwrap_or(&0));
        if record.get(33..33 + name_length) == Some(wanted.as_bytes()) {
            return Ok(Some(u64::from(u32_at(record, 2)?)));
        }
        at += length;
    }
    Ok(None)
}

/// The music of a Gran Turismo 4 image: the `bgm/uk` files of its `GT4.VOL` (the volume of the first layer; the movies
/// are in another one on the second).
fn music_of(file: &mut File, pvd: &[u8]) -> Result<BTreeMap<String, MovieRef>, String> {
    music_in(file, pvd, "uk")
}

/// The music list (`bgm/us/ads.inf`) of a Gran Turismo 4 NTSC image, the one GT4 and Spec II play from; None when the
/// image has none.
pub(crate) fn us_music_list(path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let pvd = read_at(&mut file, 16 * SECTOR, PAGE).ok()?;
    let list = *music_in(&mut file, &pvd, "us").ok()?.get("ads.inf")?;
    read_at(&mut file, list.offset, list.size as usize).ok()
}

/// The files of `bgm/<region>` in an image's first-layer `GT4.VOL`.
fn music_in(file: &mut File, pvd: &[u8], region: &str) -> Result<BTreeMap<String, MovieRef>, String> {
    let mut sounds = BTreeMap::new();
    let Some(volume) = root_file_sector(file, pvd, "GT4.VOL")? else { return Ok(sounds) };
    let catalogue = find_catalogue(file, volume * SECTOR, 256 << 20)?;
    let data_start = catalogue.data_start();
    let recs = records(&catalogue.pages)?;
    let Some(music) = folder_id(&folders(&recs)?, region, "bgm").map(u32::to_be_bytes) else { return Ok(sounds) };
    for (key, meta, _) in recs {
        if key.len() > 4 && key[..4] == music && meta.first() == Some(&1) {
            let (page, modified, size) = file_fields(&meta)?;
            let name = String::from_utf8_lossy(&key[4..]).into_owned();
            sounds.insert(name, MovieRef { file: 0, offset: data_start + u64::from(page) * SECTOR, size, modified });
        }
    }
    Ok(sounds)
}

/// The id of the folder `name` whose parent is `parent`, when there is exactly one.
fn folder_id(dirs: &BTreeMap<u32, (u32, String)>, name: &str, parent: &str) -> Option<u32> {
    let hits: Vec<u32> = dirs
        .iter()
        .filter(|(_, (up, n))| n == name && dirs.get(up).map(|(_, pn)| pn.as_str()) == Some(parent))
        .map(|(id, _)| *id)
        .collect();
    match hits.as_slice() {
        [id] => Some(*id),
        _ => None,
    }
}

impl SourceDisc {
    pub(crate) fn open(path: &Path) -> Result<SourceDisc, String> {
        if path.is_dir() {
            return SourceDisc::open_folder(path);
        }
        let mut file = File::open(path).map_err(|error| error.to_string())?;
        let size = file.metadata().map_err(|error| error.to_string())?.len();
        let pvd = read_at(&mut file, 16 * SECTOR, PAGE)?;
        if &pvd[..6] != b"\x01CD001" {
            return Err("not a disc image".into());
        }
        let volume = String::from_utf8_lossy(&pvd[40..72]).trim().to_string();
        let layer1 = second_layer(&mut file, &pvd)?;
        let (start, prefix) = match (volume.as_str(), layer1) {
            ("TOURISTTROPHY", _) => (0, "tt_"),
            (_, Some(layer1)) if volume.starts_with("GRANTURISMO4") || volume.starts_with("GT4") => (layer1, ""),
            _ => return Err(format!("not Gran Turismo 4 or Tourist Trophy (volume {volume})")),
        };
        let catalogue = find_catalogue(&mut file, start * SECTOR, 1 << 30)?;
        let data_start = catalogue.data_start();
        let (mut movies, mut other) = (BTreeMap::new(), BTreeMap::new());
        // A Gran Turismo 4 disc's music; a disc whose music cannot be read still gives its movies.
        let sounds = if prefix.is_empty() { music_of(&mut file, &pvd).unwrap_or_default() } else { BTreeMap::new() };
        for (key, meta, _) in records(&catalogue.pages)? {
            if key.len() > 8 && key.ends_with(b".pss") && meta.first() == Some(&1) {
                let name = String::from_utf8_lossy(&key[4..key.len() - 4]).into_owned();
                if let Some(course) = name.strip_prefix(prefix) {
                    let (page, modified, size) = file_fields(&meta)?;
                    let movie = MovieRef { file: 0, offset: data_start + u64::from(page) * SECTOR, size, modified };
                    if picture_size(&mut file, movie.offset) == Some(SPEC2_PICTURE) {
                        movies.insert(course.to_string(), movie);
                    } else {
                        other.insert(course.to_string(), movie);
                    }
                }
            }
        }
        Ok(SourceDisc { path: path.to_path_buf(), files: vec![SourceFile { path: path.to_path_buf(), file, size }], movies, other, sounds })
    }

    /// A folder of movies and music: every `<course>.pss` in it or in its `movies` folder (converted by `pal_movies`, or
    /// from a media pack), and the files of its `music` folder (a media pack's PAL music, `ads.inf` among them), each its
    /// own file. A media pack's `media.json` gives the music's modification times.
    fn open_folder(path: &Path) -> Result<SourceDisc, String> {
        let listed = |folder: &Path| -> Vec<PathBuf> {
            let mut files: Vec<PathBuf> = fs::read_dir(folder)
                .map(|entries| entries.filter_map(|entry| entry.ok().map(|entry| entry.path())).filter(|file| file.is_file()).collect())
                .unwrap_or_default();
            files.sort();
            files
        };
        let mut disc =
            SourceDisc { path: path.to_path_buf(), files: Vec::new(), movies: BTreeMap::new(), other: BTreeMap::new(), sounds: BTreeMap::new() };
        let movies = [listed(path), listed(&path.join("movies"))].concat();
        for name in movies.into_iter().filter(|file| file.extension().and_then(|e| e.to_str()) == Some("pss")) {
            let course = name.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            let mut file = File::open(&name).map_err(|error| error.to_string())?;
            let size = file.metadata().map_err(|error| error.to_string())?.len();
            let Ok(size32) = u32::try_from(size) else { continue };
            let movie = MovieRef { file: disc.files.len(), offset: 0, size: size32, modified: 0 };
            let fits = picture_size(&mut file, 0) == Some(SPEC2_PICTURE);
            disc.files.push(SourceFile { path: name, file, size });
            if fits {
                disc.movies.insert(course, movie);
            } else {
                disc.other.insert(course, movie);
            }
        }
        let modified = crate::media_pack::music_times(path);
        for name in listed(&path.join("music")) {
            let Some(file_name) = name.file_name().and_then(|n| n.to_str()).map(str::to_string) else { continue };
            let file = File::open(&name).map_err(|error| error.to_string())?;
            let size = file.metadata().map_err(|error| error.to_string())?.len();
            let Ok(size32) = u32::try_from(size) else { continue };
            let sound = MovieRef { file: disc.files.len(), offset: 0, size: size32, modified: modified.get(&file_name).copied().unwrap_or(0) };
            disc.files.push(SourceFile { path: name, file, size });
            disc.sounds.insert(file_name, sound);
        }
        if disc.files.is_empty() {
            return Err("no movies or music in this folder".into());
        }
        Ok(disc)
    }
}

/// The overlay (version 2) that gives Spec II's Course Select the course movies of the source discs (Gran Turismo 4
/// NTSC or PAL, Tourist Trophy; each one gives the courses the ones before it have no movie for), and what it adds.
/// Every image is only read; a source that is not one of those discs is left out and named in the summary.
///
/// With `Wants::music`, the music list it makes is written to [`MUSIC_LIST_FILE`] in `folder` (the overlay reads it).
pub fn overlay_bytes(spec2: &Path, sources: &[PathBuf], wants: Wants, folder: &Path) -> Result<(Vec<u8>, Summary), String> {
    let mut image = File::open(spec2).map_err(|error| format!("{}: {error}", spec2.display()))?;
    let disc_size = image.metadata().map_err(|error| error.to_string())?.len();
    if disc_size % SECTOR != 0 {
        return Err("the Spec II image is not a whole number of sectors".into());
    }
    let catalogue = find_catalogue(&mut image, SPEC2_VOL_LBA * SECTOR, 256 << 20).map_err(|error| format!("Spec II: {error}"))?;
    let data_start = catalogue.data_start();
    let recs = records(&catalogue.pages)?;

    // Directories: id -> (parent id, name).
    let mut dirs: BTreeMap<u32, (u32, String)> = BTreeMap::new();
    for (key, meta, _) in &recs {
        if meta.first() == Some(&0) && meta.len() >= 5 && key.len() >= 4 {
            let parent = u32::from_be_bytes([key[0], key[1], key[2], key[3]]);
            dirs.insert(u32_at(meta, 1)?, (parent, String::from_utf8_lossy(&key[4..]).into_owned()));
        }
    }
    let find_dir = |name: &str, parent_name: Option<&str>| -> Result<u32, String> {
        let hits: Vec<u32> = dirs
            .iter()
            .filter(|(_, (parent, n))| n == name && parent_name.map_or(true, |p| dirs.get(parent).map(|(_, pn)| pn.as_str()) == Some(p)))
            .map(|(id, _)| *id)
            .collect();
        match hits.as_slice() {
            [id] => Ok(*id),
            _ => Err(format!("Spec II: the folder {name} is not where it should be")),
        }
    };
    let main_key = find_dir("main", Some("mpeg"))?.to_be_bytes();
    let crs_key = find_dir("crs", None)?.to_be_bytes();
    let mut present: BTreeMap<String, (Vec<u8>, usize)> = BTreeMap::new();
    let mut courses = BTreeSet::new();
    for (key, meta, page) in &recs {
        if key.len() < 4 {
            continue;
        }
        let name = String::from_utf8_lossy(&key[4..]).into_owned();
        if key[..4] == main_key {
            present.insert(name, (meta.clone(), *page));
        } else if key[..4] == crs_key && !name.contains('.') {
            courses.insert(name);
        }
    }

    // The source discs, in order: each gives the courses the ones before it have no movie for.
    let mut opened: Vec<SourceDisc> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for path in sources {
        match SourceDisc::open(path) {
            Ok(disc) => opened.push(disc),
            Err(error) => refused.push(format!("{}: {error}", path.display())),
        }
    }

    // Spec II movie name -> (source index, movie key in that source).
    let mut wanted: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for code in courses.iter().filter(|_| wants.courses) {
        if present.contains_key(&format!("{code}.pss")) {
            continue;
        }
        let names = movie_names(code);
        'search: for (index, disc) in opened.iter().enumerate() {
            for name in &names {
                if disc.movies.contains_key(name) {
                    wanted.insert(code.clone(), (index, name.clone()));
                    break 'search;
                }
            }
        }
    }
    // The opening: the first source that has one Spec II can play.
    let intro: Option<(usize, String)> = if wants.intro {
        opened.iter().position(|disc| disc.movies.contains_key(INTRO_MOVIE)).map(|index| (index, INTRO_MOVIE.to_string()))
    } else {
        None
    };
    if intro.is_some() && !present.contains_key(SPEC2_INTRO) {
        return Err(format!("Spec II: mpeg/main has no {SPEC2_INTRO}"));
    }
    // The PAL music: Spec II's track slots (sound_gt/ads/us) given the PAL tracks it lacks.
    let us_key = if wants.music { Some(find_dir("us", Some("ads"))?.to_be_bytes()) } else { None };
    let mut music: Option<(MusicPlan, u32)> = None;
    if let Some(us_key) = us_key {
        let list_key = [us_key.as_slice(), b"ads.inf"].concat();
        let list_meta = recs.iter().find(|(key, _, _)| *key == list_key).map(|(_, meta, _)| meta.clone());
        let (page, list_modified, size) = file_fields(&list_meta.ok_or("Spec II: sound_gt/ads/us has no ads.inf")?)?;
        let spec2_list = read_at(&mut image, data_start + u64::from(page) * SECTOR, size as usize)?;
        if let Some(plan) = music_plan(&spec2_list, &mut opened)? {
            check_slots(&plan, &us_key, &recs)?;
            music = Some((plan, list_modified));
        }
    }
    let music_tracks = music.as_ref().map_or(0, |(plan, _)| plan.tracks);
    if wanted.is_empty() && intro.is_none() && music.is_none() {
        let why = if refused.is_empty() { String::new() } else { format!(" ({})", refused.join("; ")) };
        let pal = opened.iter().map(|disc| disc.other.len()).sum::<usize>();
        let pal = if pal > 0 { format!("; {pal} movies are in another picture size (PAL) that Spec II cannot play") } else { String::new() };
        let what = if wants.courses {
            "a course movie"
        } else if wants.intro {
            "an opening"
        } else {
            "music (a PAL Gran Turismo 4 disc)"
        };
        return Err(format!("none of the discs given has {what} Spec II can play{pal}{why}"));
    }

    // The movies, one after another from the Spec II image's end, each on a sector start.
    let used: BTreeSet<&(usize, String)> = wanted.values().chain(intro.iter()).collect();
    let mut extents = Vec::new();
    let mut placed: BTreeMap<&(usize, String), (u32, u32, u32)> = BTreeMap::new();
    let mut cursor = disc_size;
    for movie in &used {
        let (index, name) = movie;
        let disc = &mut opened[*index];
        let MovieRef { file, offset: source_offset, size, modified } = disc.movies[name];
        if read_at(&mut disc.files[file].file, source_offset, 4)? != MPEG_PACK {
            return Err(format!("{}: the movie {name} does not start as a movie", disc.path.display()));
        }
        let data_page = u32::try_from((cursor - data_start) / SECTOR).map_err(|_| "the movies lie too far for the catalogue")?;
        extents.push(Extent { offset: cursor, length: u64::from(size), source: (*index, file), source_offset });
        placed.insert(*movie, (data_page, modified, size));
        cursor += u64::from(size).div_ceil(SECTOR) * SECTOR;
    }
    // The PAL tracks, each once (several slots may share one), then the music list.
    let mut music_meta: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
    match (&music, us_key) {
        (Some((plan, modified)), Some(us_key)) => {
            for (name, meta) in place_music(plan, *modified, &mut opened, &mut extents, &mut cursor, data_start, folder)? {
                music_meta.insert([us_key.as_slice(), name.as_bytes()].concat(), meta);
            }
        }
        _ => drop_music_list(folder),
    }

    let new_items: Vec<(Vec<u8>, Vec<u8>)> = wanted
        .iter()
        .map(|(code, movie)| {
            let (data_page, modified, size) = placed[&movie];
            ([main_key.as_slice(), format!("{code}.pss").as_bytes()].concat(), file_meta(data_page, modified, size))
        })
        .collect();

    // The leaf holding mpeg/main, split into as many leaves as the new records need.
    let mut pages = catalogue.pages.clone();
    let mut changed = BTreeSet::new();
    // The music records keep their place and size; only their data moves.
    repoint(&mut pages, &mut changed, &recs, &music_meta)?;
    let leaves: BTreeSet<usize> = present.values().map(|(_, page)| *page).collect();
    let leaf = match leaves.iter().collect::<Vec<_>>().as_slice() {
        [leaf] => **leaf,
        _ => return Err("Spec II: mpeg/main spans more than one catalogue leaf".into()),
    };
    let old = read_page(&pages[leaf])?;
    let mut items = old.leaf.clone();
    if let Some(movie) = &intro {
        let (data_page, modified, size) = placed[&movie];
        let key = [main_key.as_slice(), SPEC2_INTRO.as_bytes()].concat();
        let record = items.iter_mut().find(|(k, _)| *k == key).ok_or("Spec II: the opening is not in the mpeg/main leaf")?;
        record.1 = file_meta(data_page, modified, size);
    }
    items.extend(new_items.iter().cloned());
    items.sort();
    if items.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err("a course movie record would be listed twice".into());
    }
    let mut groups: Vec<Vec<(Vec<u8>, Vec<u8>)>> = vec![Vec::new()];
    for item in items {
        let current = groups.last_mut().unwrap();
        let mut candidate = current.clone();
        candidate.push(item.clone());
        if !current.is_empty() && !leaf_fits(&candidate) {
            groups.push(vec![item]);
        } else {
            current.push(item);
        }
    }
    let original_count = pages.len();
    let indices: Vec<usize> = std::iter::once(leaf).chain(original_count..original_count + groups.len() - 1).collect();
    pages.resize(original_count + groups.len() - 1, Vec::new());
    for (n, (index, group)) in indices.iter().zip(&groups).enumerate() {
        let next = if n + 1 < indices.len() { indices[n + 1] as i32 } else { old.next };
        let previous = if n > 0 { indices[n - 1] as i32 } else { old.previous };
        pages[*index] = write_leaf(group, next, previous)?;
    }
    changed.insert(leaf);
    if old.next != -1 {
        let next = old.next as usize;
        let data = read_page(&pages[next])?;
        pages[next] = write_leaf(&data.leaf, data.next, *indices.last().unwrap() as i32)?;
        changed.insert(next);
    }

    // The parent index: child `leaf` becomes the chain of new leaves, each separated by its first key.
    let mut parents = Vec::new();
    for (i, page) in pages[..original_count].iter().enumerate() {
        let data = read_page(page)?;
        if data.kind == 1 && (data.tail as usize == leaf || data.index.iter().any(|(_, child)| *child as usize == leaf)) {
            parents.push(i);
        }
    }
    let parent = match parents.as_slice() {
        [parent] => *parent,
        _ => return Err("Spec II: the mpeg/main leaf has no single parent".into()),
    };
    let parent_data = read_page(&pages[parent])?;
    let separators: Vec<Vec<u8>> =
        groups.windows(2).map(|pair| separator(&pair[0].last().unwrap().0, &pair[1][0].0)).collect();
    let mut new_index = Vec::new();
    let mut tail = parent_data.tail;
    for (sep, child) in &parent_data.index {
        if *child as usize == leaf {
            new_index.extend(separators.iter().zip(&indices).map(|(s, i)| (s.clone(), *i as u32)));
            new_index.push((sep.clone(), *indices.last().unwrap() as u32));
        } else {
            new_index.push((sep.clone(), *child));
        }
    }
    if tail as usize == leaf {
        new_index.extend(separators.iter().zip(&indices).map(|(s, i)| (s.clone(), *i as u32)));
        tail = *indices.last().unwrap() as u32;
    }
    changed.insert(parent);
    if index_fits(&new_index) {
        pages[parent] = write_index(&new_index, tail, parent_data.next, parent_data.previous)?;
    } else {
        // Split the index page: the left keeps the first half and takes the middle child as its rightmost one; the
        // middle separator moves up to the root.
        let m = new_index.len() / 2;
        let (promoted, middle_child) = new_index[m].clone();
        let right = pages.len();
        pages.push(Vec::new());
        pages[parent] = write_index(&new_index[..m], middle_child, right as i32, parent_data.previous)?;
        pages[right] = write_index(&new_index[m + 1..], tail, parent_data.next, parent as i32)?;
        if parent_data.next != -1 {
            let next = parent_data.next as usize;
            let data = read_page(&pages[next])?;
            pages[next] = write_index(&data.index, data.tail, data.next, right as i32)?;
            changed.insert(next);
        }
        let root = root_page(&catalogue.pages)?;
        let root_data = read_page(&pages[root])?;
        let mut root_items = Vec::new();
        let mut root_tail = root_data.tail;
        for (sep, child) in &root_data.index {
            if *child as usize == parent {
                root_items.push((promoted.clone(), parent as u32));
                root_items.push((sep.clone(), right as u32));
            } else {
                root_items.push((sep.clone(), *child));
            }
        }
        if root_tail as usize == parent {
            root_items.push((promoted, parent as u32));
            root_tail = right as u32;
        }
        pages[root] = write_index(&root_items, root_tail, root_data.next, root_data.previous)?;
        changed.insert(root);
    }
    let stored = rebuild(&catalogue, &pages, &changed)?;

    // Check: the written catalogue read back, every movie record looked up through the index, each extent in place.
    let (_, _, check_pages) = pages_of(&stored)?;
    let root = root_page(&check_pages)?;
    let check_records = records(&check_pages)?;
    let keys: BTreeSet<&Vec<u8>> = check_records.iter().map(|(key, _, _)| key).collect();
    if keys.len() != check_records.len() || check_records.len() != recs.len() + wanted.len() {
        return Err("the rebuilt catalogue does not hold every record once".into());
    }
    let disc_end = cursor;
    for (key, meta) in &music_meta {
        if lookup(&check_pages, root, key)?.as_ref() != Some(meta) {
            return Err(format!("a music record is not found through the index ({})", String::from_utf8_lossy(&key[4..])));
        }
    }
    for name in wanted.keys().map(|code| format!("{code}.pss")).chain(present.keys().filter(|n| n.ends_with(".pss")).cloned()) {
        let key = [main_key.as_slice(), name.as_bytes()].concat();
        let meta = lookup(&check_pages, root, &key)?.ok_or_else(|| format!("{name} is not found through the index"))?;
        let (page, _, size) = file_fields(&meta)?;
        let start = data_start + u64::from(page) * SECTOR;
        if start + u64::from(size) > disc_end {
            return Err(format!("{name} would lie outside the disc"));
        }
    }

    let out = write_overlay(&mut image, disc_size, &[(catalogue.at, stored)], &mut opened, &extents)?;
    let summary = Summary {
        intro: intro.is_some(),
        music_tracks,
        courses: courses.len(),
        new_records: wanted.len(),
        movies: extents.len(),
        movie_bytes: extents.iter().map(|extent| extent.length).sum(),
        from_each: opened.iter().take(sources.len()).enumerate().map(|(index, _)| wanted.values().filter(|(i, _)| *i == index).count()).collect(),
        other_format: opened.iter().map(|disc| disc.other.len()).sum(),
        refused,
    };
    Ok((out, summary))
}

/// The first sector of an image's second layer, if it has one: its volume descriptor is in the 64 sectors after those
/// the first layer's counts, as the runtime finds it, and the layer starts 16 sectors before it.
fn second_layer(file: &mut File, pvd: &[u8]) -> Result<Option<u64>, String> {
    let layer0 = u64::from(u32_at(pvd, 80)?);
    Ok((layer0..layer0 + 64).find(|sector| read_at(file, sector * SECTOR, 6).is_ok_and(|bytes| bytes == b"\x01CD001")).map(|sector| sector - 16))
}

/// The PAL music for a disc whose own music list is `own_list` (see [`Wants`]): per track slot, (its file, the source,
/// the PAL file), the list with the PAL titles, and how many PAL tracks there are. None without a PAL Gran Turismo 4
/// disc among the sources.
struct MusicPlan {
    slots: Vec<(String, usize, String)>,
    list: Vec<u8>,
    tracks: usize,
}

fn music_plan(own_list: &[u8], opened: &mut [SourceDisc]) -> Result<Option<MusicPlan>, String> {
    let slots = crate::mads::tracks(own_list).map_err(|error| format!("the game's music list: {error}"))?;
    let Some(index) = opened.iter().position(|disc| disc.sounds.contains_key("ads.inf")) else { return Ok(None) };
    let disc = &mut opened[index];
    let list = disc.sounds["ads.inf"];
    let pal_list = read_at(&mut disc.files[list.file].file, list.offset, list.size as usize)?;
    let own: BTreeSet<&str> = slots.iter().map(|track| track.file.as_str()).collect();
    let extra: Vec<crate::mads::Track> = crate::mads::tracks(&pal_list)
        .map_err(|error| format!("{}: {error}", disc.path.display()))?
        .into_iter()
        .filter(|track| !own.contains(track.file.as_str()) && disc.sounds.contains_key(&track.file))
        .collect();
    if extra.is_empty() {
        return Ok(None);
    }
    let mut plan = MusicPlan { slots: Vec::new(), list: Vec::new(), tracks: extra.len() };
    let mut texts = Vec::new();
    for (n, slot) in slots.iter().enumerate() {
        let track = &extra[n % extra.len()];
        plan.slots.push((slot.file.clone(), index, track.file.clone()));
        texts.push((track.title.clone(), track.artist.clone(), track.genre.clone()));
    }
    plan.list = crate::mads::retitle(own_list, &texts)?;
    Ok(Some(plan))
}

/// Every slot of the plan must be a file of the music folder (`folder_key`) in the catalogue.
fn check_slots(plan: &MusicPlan, folder_key: &[u8; 4], recs: &[(Vec<u8>, Vec<u8>, usize)]) -> Result<(), String> {
    for (slot, _, _) in &plan.slots {
        let key = [folder_key.as_slice(), slot.as_bytes()].concat();
        if !recs.iter().any(|(k, meta, _)| *k == key && meta.first() == Some(&1)) {
            return Err(format!("the music list names {slot} but the disc has no such file"));
        }
    }
    Ok(())
}

/// Lays the plan's PAL tracks (each once) and then its music list from `cursor` on, the list written to
/// [`MUSIC_LIST_FILE`] in `folder` and read as a source; the answer is the new metadata of each slot's file and of
/// `ads.inf`, by file name, with data pages counted from `data_start`.
fn place_music(
    plan: &MusicPlan,
    list_modified: u32,
    opened: &mut Vec<SourceDisc>,
    extents: &mut Vec<Extent>,
    cursor: &mut u64,
    data_start: u64,
    folder: &Path,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let page_of = |cursor: u64| u32::try_from((cursor - data_start) / SECTOR).map_err(|_| "the music lies too far for the catalogue".to_string());
    let mut placed: BTreeMap<(usize, String), Vec<u8>> = BTreeMap::new();
    let mut metas = BTreeMap::new();
    for (slot, index, name) in &plan.slots {
        if !placed.contains_key(&(*index, name.clone())) {
            let sound = opened[*index].sounds[name];
            extents.push(Extent { offset: *cursor, length: u64::from(sound.size), source: (*index, sound.file), source_offset: sound.offset });
            placed.insert((*index, name.clone()), file_meta(page_of(*cursor)?, sound.modified, sound.size));
            *cursor += u64::from(sound.size).div_ceil(SECTOR) * SECTOR;
        }
        metas.insert(slot.clone(), placed[&(*index, name.clone())].clone());
    }
    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let list_path = folder.join(MUSIC_LIST_FILE);
    let staging = folder.join(format!("{MUSIC_LIST_FILE}.new"));
    fs::write(&staging, &plan.list).and_then(|_| fs::rename(&staging, &list_path)).map_err(|error| error.to_string())?;
    let file = File::open(&list_path).map_err(|error| error.to_string())?;
    let size = plan.list.len() as u64;
    opened.push(SourceDisc {
        path: list_path.clone(),
        files: vec![SourceFile { path: list_path, file, size }],
        movies: BTreeMap::new(),
        other: BTreeMap::new(),
        sounds: BTreeMap::new(),
    });
    extents.push(Extent { offset: *cursor, length: size, source: (opened.len() - 1, 0), source_offset: 0 });
    metas.insert("ads.inf".to_string(), file_meta(page_of(*cursor)?, list_modified, size as u32));
    *cursor += size.div_ceil(SECTOR) * SECTOR;
    Ok(metas)
}

/// Removes a music list an earlier overlay wrote, when this one has none.
fn drop_music_list(folder: &Path) {
    let _ = fs::remove_file(folder.join(MUSIC_LIST_FILE));
}

/// Gives records new metadata in place (same size, so every page keeps its records): the pages holding them are
/// written again and marked changed.
fn repoint(
    pages: &mut [Vec<u8>],
    changed: &mut BTreeSet<usize>,
    recs: &[(Vec<u8>, Vec<u8>, usize)],
    edits: &BTreeMap<Vec<u8>, Vec<u8>>,
) -> Result<(), String> {
    let touched: BTreeSet<usize> = recs.iter().filter(|(key, _, _)| edits.contains_key(key)).map(|(_, _, page)| *page).collect();
    if recs.iter().filter(|(key, _, _)| edits.contains_key(key)).count() != edits.len() {
        return Err("a record to change is not in the catalogue".into());
    }
    for page in touched {
        let data = read_page(&pages[page])?;
        let items: Vec<(Vec<u8>, Vec<u8>)> =
            data.leaf.iter().map(|(key, meta)| (key.clone(), edits.get(key).cloned().unwrap_or_else(|| meta.clone()))).collect();
        pages[page] = write_leaf(&items, data.next, data.previous)?;
        changed.insert(page);
    }
    Ok(())
}

/// The overlay file (`native/disc_overlay.hpp`, version 2): the records (new bytes at an offset of the image, each
/// checked against the image's own bytes there), only the sources an extent reads, numbered in that order, then the
/// extents.
fn write_overlay(image: &mut File, disc_size: u64, records: &[(u64, Vec<u8>)], opened: &mut [SourceDisc], extents: &[Extent]) -> Result<Vec<u8>, String> {
    let used_sources: Vec<(usize, usize)> = extents.iter().map(|extent| extent.source).collect::<BTreeSet<_>>().into_iter().collect();
    let mut out = b"GT4DOVL2".to_vec();
    out.extend_from_slice(&disc_size.to_le_bytes());
    out.extend_from_slice(&(records.len() as u32).to_le_bytes());
    for (offset, bytes) in records {
        let original = read_at(image, *offset, bytes.len())?;
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&fnv1a64(&original).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    out.extend_from_slice(&(used_sources.len() as u32).to_le_bytes());
    for (disc, file) in &used_sources {
        let source = &mut opened[*disc].files[*file];
        let path = source.path.to_str().ok_or("a source path is not valid text")?.to_string();
        // The checked range: a disc image's first volume descriptor sector, a small file's first bytes.
        let (check_offset, check_length) = if source.size > 17 * SECTOR { (16 * SECTOR, PAGE) } else { (0, PAGE.min(source.size as usize)) };
        let check_range = read_at(&mut source.file, check_offset, check_length)?;
        out.extend_from_slice(&(path.len() as u16).to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&source.size.to_le_bytes());
        out.extend_from_slice(&check_offset.to_le_bytes());
        out.extend_from_slice(&(check_length as u32).to_le_bytes());
        out.extend_from_slice(&fnv1a64(&check_range).to_le_bytes());
    }
    out.extend_from_slice(&(extents.len() as u32).to_le_bytes());
    for extent in extents {
        let source = used_sources.iter().position(|used| *used == extent.source).unwrap_or_default() as u32;
        out.extend_from_slice(&extent.offset.to_le_bytes());
        out.extend_from_slice(&extent.length.to_le_bytes());
        out.extend_from_slice(&source.to_le_bytes());
        out.extend_from_slice(&extent.source_offset.to_le_bytes());
    }
    Ok(out)
}

/// The PAL opening and music for Gran Turismo 4 (v2.00, NTSC), as [`overlay_bytes`] gives them to Spec II (`Wants::intro`
/// and `Wants::music`; `courses` does not apply: GT4 has its course movies). GT4 keeps its music in `bgm/us` of the
/// `GT4.VOL` of its first layer (the same 65-track list as Spec II) and its movies, `opening_us.pss` among them, in the
/// volume of its second layer; both catalogues get their records repointed in place, and the data goes after the
/// image's end. The music list is written to [`MUSIC_LIST_FILE`] in `folder`.
pub fn gt4_overlay_bytes(gt4: &Path, sources: &[PathBuf], wants: Wants, folder: &Path) -> Result<(Vec<u8>, Summary), String> {
    let mut image = File::open(gt4).map_err(|error| format!("{}: {error}", gt4.display()))?;
    let disc_size = image.metadata().map_err(|error| error.to_string())?.len();
    if disc_size % SECTOR != 0 {
        return Err("the Gran Turismo 4 image is not a whole number of sectors".into());
    }
    let pvd = read_at(&mut image, 16 * SECTOR, PAGE)?;
    if &pvd[..6] != b"\x01CD001" {
        return Err("Gran Turismo 4: not a disc image".into());
    }
    let volume = root_file_sector(&mut image, &pvd, "GT4.VOL")?.ok_or("Gran Turismo 4: the image has no GT4.VOL")?;
    let main = find_catalogue(&mut image, volume * SECTOR, 256 << 20).map_err(|error| format!("Gran Turismo 4: {error}"))?;
    let layer1 = second_layer(&mut image, &pvd)?.ok_or("Gran Turismo 4: the image has one layer")?;
    let movies = find_catalogue(&mut image, layer1 * SECTOR, 1 << 30).map_err(|error| format!("Gran Turismo 4: {error}"))?;

    let mut opened: Vec<SourceDisc> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for path in sources {
        match SourceDisc::open(path) {
            Ok(disc) => opened.push(disc),
            Err(error) => refused.push(format!("{}: {error}", path.display())),
        }
    }
    let mut extents = Vec::new();
    let mut cursor = disc_size;

    // The opening, in the second layer's mpeg/main.
    let mut movie_edits: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
    if let Some(index) = opened.iter().position(|disc| disc.movies.contains_key(INTRO_MOVIE)).filter(|_| wants.intro) {
        let movie_recs = records(&movies.pages)?;
        let main_dir = folder_id(&folders(&movie_recs)?, "main", "mpeg").ok_or("Gran Turismo 4: no mpeg/main in the second layer")?;
        let key = [main_dir.to_be_bytes().as_slice(), SPEC2_INTRO.as_bytes()].concat();
        if !movie_recs.iter().any(|(k, _, _)| *k == key) {
            return Err(format!("Gran Turismo 4: mpeg/main has no {SPEC2_INTRO}"));
        }
        let disc = &mut opened[index];
        let MovieRef { file, offset, size, modified } = disc.movies[INTRO_MOVIE];
        if read_at(&mut disc.files[file].file, offset, 4)? != MPEG_PACK {
            return Err(format!("{}: the opening does not start as a movie", disc.path.display()));
        }
        let data_page = u32::try_from((cursor - movies.data_start()) / SECTOR).map_err(|_| "the opening lies too far for the catalogue")?;
        extents.push(Extent { offset: cursor, length: u64::from(size), source: (index, file), source_offset: offset });
        movie_edits.insert(key, file_meta(data_page, modified, size));
        cursor += u64::from(size).div_ceil(SECTOR) * SECTOR;
    }

    // The music, in the first layer's bgm/us.
    let mut music_edits: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
    let mut music_tracks = 0;
    if wants.music {
        let main_recs = records(&main.pages)?;
        let us = folder_id(&folders(&main_recs)?, "us", "bgm").ok_or("Gran Turismo 4: no bgm/us")?.to_be_bytes();
        let list_key = [us.as_slice(), b"ads.inf"].concat();
        let list_meta = main_recs.iter().find(|(key, _, _)| *key == list_key).map(|(_, meta, _)| meta.clone());
        let (page, list_modified, size) = file_fields(&list_meta.ok_or("Gran Turismo 4: bgm/us has no ads.inf")?)?;
        let own_list = read_at(&mut image, main.data_start() + u64::from(page) * SECTOR, size as usize)?;
        if let Some(plan) = music_plan(&own_list, &mut opened)? {
            check_slots(&plan, &us, &main_recs)?;
            for (name, meta) in place_music(&plan, list_modified, &mut opened, &mut extents, &mut cursor, main.data_start(), folder)? {
                music_edits.insert([us.as_slice(), name.as_bytes()].concat(), meta);
            }
            music_tracks = plan.tracks;
        }
    }
    if music_edits.is_empty() {
        drop_music_list(folder);
    }
    if movie_edits.is_empty() && music_edits.is_empty() {
        let why = if refused.is_empty() { String::new() } else { format!(" ({})", refused.join("; ")) };
        return Err(format!("none of the discs given has a PAL opening (a converted PAL disc) or PAL music (a PAL disc){why}"));
    }

    // Each catalogue with its records repointed, then every changed record looked up through the index.
    let mut changed_records = Vec::new();
    for (catalogue, edits) in [(&main, &music_edits), (&movies, &movie_edits)] {
        if edits.is_empty() {
            continue;
        }
        let recs = records(&catalogue.pages)?;
        let mut pages = catalogue.pages.clone();
        let mut changed = BTreeSet::new();
        repoint(&mut pages, &mut changed, &recs, edits)?;
        let stored = rebuild(catalogue, &pages, &changed)?;
        let (_, _, check_pages) = pages_of(&stored)?;
        let root = root_page(&check_pages)?;
        for (key, meta) in edits {
            if lookup(&check_pages, root, key)?.as_ref() != Some(meta) {
                return Err(format!("{} is not found through the index", String::from_utf8_lossy(&key[4..])));
            }
        }
        changed_records.push((catalogue.at, stored));
    }
    let out = write_overlay(&mut image, disc_size, &changed_records, &mut opened, &extents)?;
    let summary = Summary {
        intro: !movie_edits.is_empty(),
        music_tracks,
        courses: 0,
        new_records: 0,
        movies: extents.len(),
        movie_bytes: extents.iter().map(|extent| extent.length).sum(),
        from_each: vec![0; sources.len()],
        other_format: 0,
        refused,
    };
    Ok((out, summary))
}

/// The course movies of a source disc (Gran Turismo 4 or Tourist Trophy): (those Spec II can play, those in another
/// picture size, as on the PAL discs); an error when the disc is neither.
pub fn course_movie_count(path: &Path) -> Result<(usize, usize), String> {
    SourceDisc::open(path).map(|disc| (disc.movies.len(), disc.other.len()))
}

/// The revision of the rules that choose what an overlay holds (raise it when they change, as when `tt_` courses began
/// to take their movie: 2): a kept overlay made under other rules is made again.
const OVERLAY_RULES: u32 = 2;

/// What the overlay is made from: the rules, and each image's path, size and modification time.
fn key_of(spec2: &Path, sources: &[PathBuf], wants: Wants) -> String {
    let describe = |path: &Path| {
        let metadata = fs::metadata(path).ok();
        let size = metadata.as_ref().map_or(0, |m| m.len());
        let modified = metadata
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        format!("{}|{size}|{modified}\n", path.display())
    };
    let images: String = std::iter::once(spec2).chain(sources.iter().map(PathBuf::as_path)).map(describe).collect();
    format!("rules={OVERLAY_RULES} courses={} intro={} music={}\n{images}", wants.courses, wants.intro, wants.music)
}

/// The overlay in `folder`, written again when any image changed since it was made.
pub fn ensure_overlay(spec2: &Path, sources: &[PathBuf], folder: &Path, wants: Wants) -> Result<PathBuf, String> {
    ensure_with(spec2, sources, folder, wants, overlay_bytes)
}

/// Gran Turismo 4's overlay (the PAL opening and music, [`gt4_overlay_bytes`]) in `folder`, made again when any image
/// changed since.
pub fn ensure_gt4_overlay(gt4: &Path, sources: &[PathBuf], folder: &Path, wants: Wants) -> Result<PathBuf, String> {
    ensure_with(gt4, sources, folder, wants, gt4_overlay_bytes)
}

type MakeOverlay = fn(&Path, &[PathBuf], Wants, &Path) -> Result<(Vec<u8>, Summary), String>;

fn ensure_with(image: &Path, sources: &[PathBuf], folder: &Path, wants: Wants, make: MakeOverlay) -> Result<PathBuf, String> {
    let out = folder.join(OVERLAY_FILE);
    let key_path = folder.join(KEY_FILE);
    let key = key_of(image, sources, wants);
    if out.is_file() && fs::read_to_string(&key_path).ok().as_deref() == Some(key.as_str()) {
        return Ok(out);
    }
    let (bytes, _) = make(image, sources, wants, folder)?;
    fs::create_dir_all(folder).map_err(|error| error.to_string())?;
    let staging = folder.join(format!("{OVERLAY_FILE}.new"));
    fs::write(&staging, &bytes).map_err(|error| error.to_string())?;
    fs::rename(&staging, &out).map_err(|error| error.to_string())?;
    fs::write(&key_path, key).map_err(|error| error.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_course_takes_its_own_movie_then_without_its_prefix_then_its_alias() {
        assert_eq!(movie_names("laguna"), ["laguna"]);
        assert_eq!(movie_names("r_capri"), ["r_capri", "capri"]);
        assert_eq!(movie_names("tt_valencia"), ["tt_valencia", "valencia"], "Tourist Trophy's Valencia");
        assert_eq!(movie_names("sarthe24"), ["sarthe24", "sarthe"]);
    }

    #[test]
    fn a_leaf_and_an_index_page_read_back_as_written() {
        let items = vec![(b"\0\0\0\x05alpha.pss".to_vec(), file_meta(10, 20, 30)), (b"\0\0\0\x05beta.pss".to_vec(), file_meta(11, 21, 31))];
        let page = write_leaf(&items, 7, -1).unwrap();
        let data = read_page(&page).unwrap();
        assert_eq!((data.kind, data.next, data.previous), (0, 7, -1));
        assert_eq!(data.leaf, items);
        assert_eq!(file_fields(&data.leaf[1].1).unwrap(), (11, 21, 31));
        let index = vec![(b"\0\0\0\x05b".to_vec(), 3u32), (b"\0\0\0\x06".to_vec(), 70_000u32)];
        let page = write_index(&index, 9, -1, 4).unwrap();
        let data = read_page(&page).unwrap();
        assert_eq!((data.kind, data.tail, data.previous), (1, 9, 4));
        assert_eq!(data.index, index);
    }

    #[test]
    fn a_full_leaf_is_refused_and_separators_are_shortest_prefixes() {
        let big: Vec<(Vec<u8>, Vec<u8>)> = (0..200).map(|i| (format!("\0\0\0\x05movie{i:04}.pss").into_bytes(), file_meta(i, 0, 0))).collect();
        assert!(!leaf_fits(&big));
        assert!(write_leaf(&big, -1, -1).is_err());
        assert_eq!(separator(b"\0\0\0\x05fuji.pss", b"\0\0\0\x05grandcanyon.pss"), b"\0\0\0\x05g".to_vec());
        assert_eq!(separator(b"\0\0\0\x05suzuka.pss", b"\0\0\0\x05suzuka_east.pss"), b"\0\0\0\x05suzuka_".to_vec());
    }

    #[test]
    fn lookup_follows_separators_to_the_leaf() {
        let left = write_leaf(&[(b"\0\0\0\x01a".to_vec(), file_meta(1, 0, 0))], 2, -1).unwrap();
        let right = write_leaf(&[(b"\0\0\0\x01m".to_vec(), file_meta(2, 0, 0))], -1, 1).unwrap();
        let root = write_index(&[(b"\0\0\0\x01m".to_vec(), 1)], 2, -1, -1).unwrap();
        let pages = vec![root, left, right];
        assert_eq!(root_page(&pages).unwrap(), 0);
        assert_eq!(lookup(&pages, 0, b"\0\0\0\x01a").unwrap().map(|m| file_fields(&m).unwrap().0), Some(1));
        assert_eq!(lookup(&pages, 0, b"\0\0\0\x01m").unwrap().map(|m| file_fields(&m).unwrap().0), Some(2));
        assert_eq!(lookup(&pages, 0, b"\0\0\0\x01z").unwrap(), None);
    }

    #[test]
    fn pages_survive_a_rebuild_of_the_stored_catalogue() {
        let pages = vec![write_leaf(&[(b"\0\0\0\x01a".to_vec(), file_meta(1, 2, 3))], -1, -1).unwrap()];
        let mut stored = vec![0u8; 64];
        stored[..8].copy_from_slice(&CATALOGUE_MAGIC);
        stored[12..16].copy_from_slice(&4u32.to_le_bytes());
        stored[16..18].copy_from_slice(&(PAGE as u16).to_le_bytes());
        let catalogue = Catalogue { at: 0, stored, physical: 4, offsets: vec![0, 0], pages: Vec::new() };
        let rebuilt = rebuild(&catalogue, &pages, &BTreeSet::new()).unwrap();
        let (physical, _, read) = pages_of(&rebuilt).unwrap();
        assert_eq!(physical, 4);
        assert_eq!(read, pages);
    }
}
