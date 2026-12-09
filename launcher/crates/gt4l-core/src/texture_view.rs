//! A per-game view of the custom texture folder that leaves some replacements out (owner 2026-12-09).
//!
//! gt4-gs reads one Textures folder for every game, recursively, and a replacement is matched by the hash of the game's
//! own texture. Tourist Trophy uploads some textures that hash the same as Gran Turismo 4's, yet draws them in another
//! way: the HD sky of Laguna Seca from a GT4 pack shows a straight cut across the sky in TT, and the original sky does
//! not. So a TT session reads a view of the folder without those replacements.
//!
//! The rules of [`build_view`]:
//! - Nothing in the source folder is written, moved or removed.
//! - Only the folders on the way to a left-out file are real folders in the view. Every other folder is a junction to
//!   the source folder, and every other file of a real folder is a hard link, so the view costs no copy.
//! - A source folder that is itself a junction or link is not searched; the view points at it as it is.
//! - When no left-out file is found, no view is made and the source folder is read as it is.
//! - The old view is removed first, without following its junctions (only the links go, never what they point at).
//! - Any error stops the build; the caller then reads the source folder as it is.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The replacements a Tourist Trophy session leaves out, by file name without extension (PCSX2 replacement names, so
/// any pack's file for the same game texture). Laguna Seca sky: the two halves of the panorama and the wide cloud
/// texture of the Retexture Mod 3.0.4 track pack.
pub const TOURIST_TROPHY_LEFT_OUT: &[&str] = &[
    "9b8cfd2d8877f904-d4e6cd421cde0a68-00006653",
    "6da7cf9a28df0aaf-f8831cf1d3b457f6-00006653",
    "f67c842750bc19ec-951b899f717bb644-00005a14",
];

/// Name of the view folder inside the game's data folder.
pub const VIEW_FOLDER_NAME: &str = "textures-view";

/// What [`build_view`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum ViewOutcome {
    /// No left-out file is in the source folder: read it as it is.
    NotNeeded,
    /// The view is ready at `folder`; `left_out` are the source files it does not show.
    Built { folder: PathBuf, left_out: Vec<PathBuf> },
}

/// Builds at `view` a copy of `source` made of junctions and hard links, without the files named in `left_out`
/// (compared without extension, ignoring case).
pub fn build_view(source: &Path, view: &Path, left_out: &[&str]) -> io::Result<ViewOutcome> {
    let names: BTreeSet<String> = left_out.iter().map(|name| name.to_ascii_lowercase()).collect();
    let source = std::path::absolute(source)?;
    let mut found = Vec::new();
    find_left_out(&source, &names, &mut found)?;
    if view.exists() || fs::symlink_metadata(view).is_ok() {
        remove_view(view)?;
    }
    if found.is_empty() {
        return Ok(ViewOutcome::NotNeeded);
    }
    let marked: BTreeSet<PathBuf> = found.iter().flat_map(|file| file.ancestors().skip(1).map(Path::to_path_buf)).collect();
    mirror(&source, view, &names, &marked)?;
    Ok(ViewOutcome::Built { folder: view.to_path_buf(), left_out: found })
}

fn is_left_out(path: &Path, names: &BTreeSet<String>) -> bool {
    path.file_stem().and_then(|stem| stem.to_str()).is_some_and(|stem| names.contains(&stem.to_ascii_lowercase()))
}

fn find_left_out(folder: &Path, names: &BTreeSet<String>, found: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let path = entry.path();
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.is_dir() && !is_link(&metadata) {
            find_left_out(&path, names, found)?;
        } else if metadata.is_file() && is_left_out(&path, names) {
            found.push(path);
        }
    }
    Ok(())
}

fn mirror(source: &Path, view: &Path, names: &BTreeSet<String>, marked: &BTreeSet<PathBuf>) -> io::Result<()> {
    fs::create_dir_all(view)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let from = entry.path();
        let to = view.join(entry.file_name());
        let metadata = fs::symlink_metadata(&from)?;
        if metadata.is_dir() && !is_link(&metadata) && marked.contains(&from) {
            mirror(&from, &to, names, marked)?;
        } else if metadata.is_dir() || (is_link(&metadata) && from.is_dir()) {
            make_junction(&to, &from)?;
        } else if !is_left_out(&from, names) {
            fs::hard_link(&from, &to)?;
        }
    }
    Ok(())
}

/// Removes a view: junctions and links are removed as links, real folders are emptied first.
pub fn remove_view(view: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(view)?;
    if is_link(&metadata) {
        return if is_folder_link(&metadata) { fs::remove_dir(view) } else { fs::remove_file(view) };
    }
    if !metadata.is_dir() {
        return fs::remove_file(view);
    }
    for entry in fs::read_dir(view)? {
        remove_view(&entry?.path())?;
    }
    fs::remove_dir(view)
}

#[cfg(windows)]
fn is_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// A link to a folder (a junction or directory symbolic link), which is removed with `remove_dir`. Rust reports such a
/// link as a symlink, not a folder, so the Windows attribute decides.
#[cfg(windows)]
fn is_folder_link(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0
}

#[cfg(not(windows))]
fn is_folder_link(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(not(windows))]
fn is_link(metadata: &fs::Metadata) -> bool {
    metadata.file_type().is_symlink()
}

#[cfg(not(windows))]
fn make_junction(link: &Path, target: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// A directory junction (mount point reparse point) at `link` to the absolute folder `target`. Junctions need no
/// privilege, unlike directory symbolic links.
#[cfg(windows)]
fn make_junction(link: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    type Handle = *mut core::ffi::c_void;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(name: *const u16, access: u32, share: u32, security: *const core::ffi::c_void, disposition: u32, flags: u32, template: Handle) -> Handle;
        fn DeviceIoControl(device: Handle, code: u32, input: *const core::ffi::c_void, input_size: u32, output: *mut core::ffi::c_void, output_size: u32, returned: *mut u32, overlapped: *mut core::ffi::c_void) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    let target = target.to_str().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "junction target is not Unicode"))?;
    let plain = target.strip_prefix(r"\\?\").unwrap_or(target);
    let substitute: Vec<u16> = format!(r"\??\{plain}").encode_utf16().collect();
    let print: Vec<u16> = plain.encode_utf16().collect();
    let substitute_bytes = substitute.len() * 2;
    let print_bytes = print.len() * 2;
    // Mount point buffer: tag, data length, reserved, four name offsets/lengths, then both names, each ending in NUL.
    let data_length = 8 + substitute_bytes + 2 + print_bytes + 2;
    if data_length > u16::MAX as usize {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "junction target too long"));
    }
    let mut buffer: Vec<u8> = Vec::with_capacity(8 + data_length);
    buffer.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer.extend_from_slice(&(data_length as u16).to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&0u16.to_le_bytes());
    buffer.extend_from_slice(&(substitute_bytes as u16).to_le_bytes());
    buffer.extend_from_slice(&((substitute_bytes + 2) as u16).to_le_bytes());
    buffer.extend_from_slice(&(print_bytes as u16).to_le_bytes());
    for unit in substitute.iter().chain([0u16].iter()).chain(print.iter()).chain([0u16].iter()) {
        buffer.extend_from_slice(&unit.to_le_bytes());
    }

    fs::create_dir(link)?;
    let name: Vec<u16> = link.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: plain Win32 calls with buffers that outlive them; the handle is closed on every path.
    let result = unsafe {
        let handle = CreateFileW(name.as_ptr(), GENERIC_WRITE, 0, null(), OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS, null_mut());
        if handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            let mut returned = 0u32;
            let ok = DeviceIoControl(handle, FSCTL_SET_REPARSE_POINT, buffer.as_ptr().cast(), buffer.len() as u32, null_mut(), 0, &mut returned, null_mut());
            let error = if ok == 0 { Some(io::Error::last_os_error()) } else { None };
            CloseHandle(handle);
            error.map_or(Ok(()), Err)
        }
    };
    if result.is_err() {
        let _ = fs::remove_dir(link);
    }
    result
}
