//! Whole save folders, as the command line and a host application use them: `info`, `apply` (with its read-back),
//! `convert` and reading the game data from a disc. Every answer is the JSON the command line prints.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::db::Databases;
use crate::edit;
use crate::gamedata::{self, GameData};
use crate::info::info as info_of;
use crate::save::{ALL_TYPES, Save, SaveType};

/// Why a command failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The input could not be read or the output written, or the request was not valid.
    Error(String),
    /// `apply` wrote the result, but a value did not read back as expected. The out folder must not be used.
    Mismatch(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Error(text) | Failure::Mismatch(text) => f.write_str(text),
        }
    }
}

impl From<String> for Failure {
    fn from(text: String) -> Failure {
        Failure::Error(text)
    }
}

impl From<&str> for Failure {
    fn from(text: &str) -> Failure {
        Failure::Error(text.to_string())
    }
}

type Result<T> = std::result::Result<T, Failure>;

fn same_folder(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Copies the folder's other files (icon.sys, icons...) unchanged, then writes the save's two files.
fn write_folder(save: &Save, from: &Path, to: &Path, salt: u32) -> Result<()> {
    fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let entries = fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let is_save_file = ALL_TYPES.iter().any(|t| name == t.game_data_name()) || name == "garage";
        if entry.path().is_file() && !is_save_file {
            fs::copy(entry.path(), to.join(&name)).map_err(|e| format!("{}: {e}", to.join(&name).display()))?;
        }
    }
    let (game_data, garage) = save.files(salt);
    let write = |name: &str, bytes: &[u8]| fs::write(to.join(name), bytes).map_err(|e| format!("{}: {e}", to.join(name).display()));
    write(save.kind.game_data_name(), &game_data)?;
    write("garage", &garage)?;
    Ok(())
}

/// The salt the input file used, so an unchanged save is written back byte for byte.
fn salt_of(folder: &Path, kind: SaveType) -> u32 {
    fs::read(folder.join(kind.game_data_name())).ok().and_then(|f| crate::crypto::game_data_salt(&f)).unwrap_or(0)
}

/// The save in `folder` as JSON, named with the game data in `data_dir`.
pub fn info(folder: &Path, data_dir: &Path) -> Result<Value> {
    let save = Save::load(folder)?;
    let db = Databases::for_type_in(data_dir, save.kind)?;
    Ok(info_of(&save, &db))
}

/// Applies `changes` to the save in `folder` and writes the result to `out` (never the same folder), then reads it
/// back: every value must read as written, and every value the changes do not touch as before. The answer is the new
/// save's `info` with `"ok": true`.
pub fn apply(folder: &Path, changes: &Value, out: &Path, data_dir: &Path) -> Result<Value> {
    let Value::Object(changes) = changes else {
        return Err("the changes must be a JSON object".into());
    };
    if let Some(key) = changes.keys().find(|k| edit::touched(k).is_none()) {
        return Err(format!("unknown change '{key}'").into());
    }
    if same_folder(folder, out) {
        return Err("the out folder must not be the save folder".into());
    }
    let mut save = Save::load(folder)?;
    let db = Databases::for_type_in(data_dir, save.kind)?;
    let before = info_of(&save, &db);
    edit::apply(&mut save, changes, &db)?;
    let expected = info_of(&save, &db);
    write_folder(&save, folder, out, salt_of(folder, save.kind))?;

    let Value::Object(mut reread) = info_of(&Save::load(out)?, &db) else { unreachable!("info is an object") };
    let allowed: HashSet<&str> = changes.keys().flat_map(|k| edit::touched(k).unwrap().iter().copied()).collect();
    for (key, now) in &reread {
        if Some(now) != expected.get(key) {
            return Err(Failure::Mismatch(format!("'{key}' does not read back as written")));
        }
        if !allowed.contains(key.as_str()) && Some(now) != before.get(key) {
            return Err(Failure::Mismatch(format!("'{key}' changed although it was not asked")));
        }
    }
    reread.insert("ok".into(), true.into());
    Ok(Value::Object(reread))
}

/// Writes the save in `folder` as another type (`GT4_US`, `GT4O_JP`...) in `out/<that type's game data name>`, which
/// must not hold anything yet.
pub fn convert(folder: &Path, type_name: &str, out: &Path) -> Result<Value> {
    let kind = SaveType::from_name(type_name).ok_or_else(|| format!("unknown save type '{type_name}'"))?;
    let save = Save::load(folder)?;
    if kind == save.kind {
        return Err("the save is already of that type".into());
    }
    let converted = edit::convert(&save, kind);
    let dir = out.join(kind.game_data_name());
    if dir.is_dir() && fs::read_dir(&dir).map(|mut d| d.next().is_some()).unwrap_or(false) {
        return Err(format!("{} already exists; choose another folder", dir.display()).into());
    }
    write_folder(&converted, folder, &dir, salt_of(folder, save.kind))?;
    let reread = Save::load(&dir)?;
    Ok(json!({
        "ok": true,
        "folder": dir.display().to_string(),
        "type": reread.kind.name(),
        "game_data_name": reread.kind.game_data_name(),
        "money": reread.money(),
        "cars": reread.car_count(),
    }))
}

/// Reads the game data from the disc image `iso` into `out` and says what it found.
pub fn extract_game_data(iso: &Path, out: &Path) -> Result<Value> {
    let data = GameData::from_disc(iso)?;
    let file = data.save(out)?;
    Ok(json!({
        "ok": true,
        "type": data.kind,
        "disc": data.disc,
        "file": file.display().to_string(),
        "cars": data.cars.len(),
        "events": data.events.iter().map(|c| c.events.len()).sum::<usize>(),
        "presents": data.present_cars.len() + data.present_courses.len(),
        "used_car_weeks": data.used_cars.len(),
    }))
}

/// The file in `data_dir` that the save in `folder` needs, if its type can be told.
pub fn game_data_file(folder: &Path, data_dir: &Path) -> Option<PathBuf> {
    Save::detect(folder).map(|kind| data_dir.join(gamedata::file_name(kind)))
}

/// The changes object of a `changes.json` text.
pub fn parse_changes(text: &str) -> Result<Value> {
    match serde_json::from_str::<Value>(text) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err("the changes must be a JSON object".into()),
        Err(e) => Err(e.to_string().into()),
    }
}
