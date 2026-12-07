//! Fork: editing the active game save in place, through temporary files (no export/import by hand).
//!
//! The save editor itself (`gt4save-cli`, built from GT4SaveEditor/PDTools) works on a plain save folder. This module
//! gives it a copy of the active save, checks what comes back and puts it in place with the library's own swap
//! ([`crate::folder::export_item`]: staging folder, the old copy to `Active/.replaced`, rename):
//!
//! 1. the active save is read (`import_item`) and fingerprinted;
//! 2. its files are written to `<work>/edit-<time>/in` and the editor writes the result to `.../out` (never in place);
//! 3. the result is accepted only if every file keeps its size, only the game data and the garage changed, and the
//!    editor reported `"ok": true` (it re-reads its own output and compares every value);
//! 4. the active save must still have the fingerprint of step 1 (nothing played or harvested meanwhile);
//! 5. the item is exported over the active one, read back and compared.
//!
//! The caller makes sure the game and the launcher's Play are not running (the runtime card is not in use).

use crate::card::Node;
use crate::folder;
use crate::library::Library;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// The files of a game save the editor may change. Anything else (icons, `icon.sys`) must come back unchanged.
const EDITABLE: [&str; 1] = ["garage"];

#[derive(Debug)]
pub enum EditError {
    /// There is no active game save to edit.
    NoActiveSave,
    /// The editor refused or failed; the text is its message.
    Editor(String),
    /// The editor's result breaks a rule of this module (size, unexpected file).
    Rejected(String),
    /// The active save changed while it was being edited (the game saved, or a harvest ran).
    ChangedMeanwhile,
    Io(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::NoActiveSave => write!(f, "there is no active game save"),
            EditError::Editor(text) => write!(f, "the save editor failed: {text}"),
            EditError::Rejected(text) => write!(f, "the edited save was not accepted: {text}"),
            EditError::ChangedMeanwhile => write!(f, "the active save changed while it was being edited; nothing was written"),
            EditError::Io(text) => write!(f, "{text}"),
        }
    }
}

impl std::error::Error for EditError {}

fn io<E: fmt::Display>(what: &Path) -> impl FnOnce(E) -> EditError + '_ {
    move |error| EditError::Io(format!("{}: {error}", what.display()))
}

/// What runs the editor: `info(folder)` and `apply(folder, changes, out)`. [`CliEditor`] runs `gt4save-cli`; tests use a
/// stand-in.
pub trait SaveEditor {
    fn info(&self, folder: &Path) -> Result<Value, String>;
    fn apply(&self, folder: &Path, changes: &Value, out: &Path) -> Result<Value, String>;
    /// Writes the save converted to another region (`target`, e.g. `GT4_US`) as `<out>/<its game data name>`.
    fn convert(&self, _folder: &Path, _target: &str, _out: &Path) -> Result<Value, String> {
        Err("this editor cannot convert saves".to_string())
    }
}

/// `gt4save-cli.exe` (stdout is one JSON object; exit 0 is success).
pub struct CliEditor {
    pub exe: PathBuf,
}

impl CliEditor {
    fn run(&self, args: &[&std::ffi::OsStr]) -> Result<Value, String> {
        let mut command = std::process::Command::new(&self.exe);
        command.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let output = command.output().map_err(|e| format!("{}: {e}", self.exe.display()))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let value: Value = serde_json::from_str(text.trim())
            .map_err(|_| format!("unreadable answer (exit {:?}): {}", output.status.code(), text.trim()))?;
        if let Some(error) = value.get("error").and_then(Value::as_str) {
            return Err(error.to_string());
        }
        if !output.status.success() {
            return Err(format!("exit {:?}", output.status.code()));
        }
        Ok(value)
    }
}

impl SaveEditor for CliEditor {
    fn info(&self, folder: &Path) -> Result<Value, String> {
        self.run(&["info".as_ref(), folder.as_os_str()])
    }

    fn apply(&self, folder: &Path, changes: &Value, out: &Path) -> Result<Value, String> {
        let changes_file = folder.with_extension("changes.json");
        fs::write(&changes_file, changes.to_string()).map_err(|e| format!("{}: {e}", changes_file.display()))?;
        let result = self.run(&["apply".as_ref(), folder.as_os_str(), changes_file.as_os_str(), out.as_os_str()]);
        let _ = fs::remove_file(&changes_file);
        result
    }

    fn convert(&self, folder: &Path, target: &str, out: &Path) -> Result<Value, String> {
        self.run(&["convert".as_ref(), folder.as_os_str(), target.as_ref(), out.as_os_str()])
    }
}

fn active_folder(library: &Library) -> Result<PathBuf, EditError> {
    let name = library.active_save().map_err(|e| EditError::Io(e.to_string()))?.ok_or(EditError::NoActiveSave)?;
    Ok(library.active_dir().join(name))
}

/// SHA-256 over the names and contents of the item's files, in order.
fn fingerprint(item: &Node) -> String {
    let mut hash = Sha256::new();
    for child in item.children.iter().filter(|c| !c.entry.is_dir()) {
        hash.update(child.name().as_bytes());
        hash.update([0]);
        hash.update((child.data.len() as u64).to_le_bytes());
        hash.update(&child.data);
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn read_item(folder: &Path) -> Result<Node, EditError> {
    folder::import_item(folder).map_err(|e| EditError::Io(format!("{}: {e}", folder.display())))
}

/// Writes the item's files as a plain folder (what the editor reads).
fn write_plain(item: &Node, folder: &Path) -> Result<(), EditError> {
    fs::create_dir_all(folder).map_err(io(folder))?;
    for child in item.children.iter().filter(|c| !c.entry.is_dir()) {
        let path = folder.join(child.name());
        fs::write(&path, &child.data).map_err(io(&path))?;
    }
    Ok(())
}

/// A work folder of its own under `work`, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(work: &Path) -> Result<Scratch, EditError> {
        let mut path = work.join(format!("edit-{}", crate::timestamp()));
        let mut n = 1;
        while path.exists() {
            n += 1;
            path = work.join(format!("edit-{}-{n}", crate::timestamp()));
        }
        fs::create_dir_all(&path).map_err(io(&path))?;
        Ok(Scratch(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The editor's view of the active save (money, day, cars...).
pub fn active_info(library: &Library, editor: &dyn SaveEditor, work: &Path) -> Result<Value, EditError> {
    let item = read_item(&active_folder(library)?)?;
    let scratch = Scratch::new(work)?;
    let plain = scratch.0.join(item.name());
    write_plain(&item, &plain)?;
    editor.info(&plain).map_err(EditError::Editor)
}

/// The save types a save can be converted to (the editor's "Save to another region").
pub const REGIONS: [&str; 6] = ["GT4_US", "GT4_EU", "GT4_JP", "GT4_KR", "GT4O_US", "GT4O_JP"];

/// Writes a copy of the active save converted to `target` (one of [`REGIONS`]) into `dest` (a new folder named after the
/// target's game data). The active save is only read. Returns the editor's answer (`folder`, `type`...).
pub fn export_active_converted(library: &Library, editor: &dyn SaveEditor, target: &str, dest: &Path, work: &Path) -> Result<Value, EditError> {
    if !REGIONS.contains(&target) {
        return Err(EditError::Editor(format!("unknown region {target}")));
    }
    let item = read_item(&active_folder(library)?)?;
    let scratch = Scratch::new(work)?;
    let plain = scratch.0.join(item.name());
    write_plain(&item, &plain)?;
    let answer = editor.convert(&plain, target, dest).map_err(EditError::Editor)?;
    if answer.get("ok") != Some(&Value::Bool(true)) {
        return Err(EditError::Editor(format!("no confirmation in its answer: {answer}")));
    }
    Ok(answer)
}

/// Applies `changes` (the editor's JSON, e.g. `{"money": 1000000}`) to the active save. Returns the editor's view of
/// the new save and the folder where the previous copy was put aside.
pub fn edit_active(library: &Library, editor: &dyn SaveEditor, changes: &Value, work: &Path) -> Result<Value, EditError> {
    let folder = active_folder(library)?;
    let item = read_item(&folder)?;
    let before = fingerprint(&item);
    let game_data = library.names().game_save.to_string();

    let scratch = Scratch::new(work)?;
    let input = scratch.0.join("in").join(item.name());
    let output = scratch.0.join("out").join(item.name());
    write_plain(&item, &input)?;
    let answer = editor.apply(&input, changes, &output).map_err(EditError::Editor)?;
    if answer.get("ok") != Some(&Value::Bool(true)) {
        return Err(EditError::Editor(format!("no confirmation in its answer: {answer}")));
    }

    let mut edited = item.clone();
    for child in edited.children.iter_mut().filter(|c| !c.entry.is_dir()) {
        let name = child.name();
        let path = output.join(&name);
        let data = fs::read(&path).map_err(|e| EditError::Rejected(format!("{name} missing from the result: {e}")))?;
        if data.len() != child.data.len() {
            return Err(EditError::Rejected(format!("{name} changed size ({} instead of {} bytes)", data.len(), child.data.len())));
        }
        if data != child.data && name != game_data && !EDITABLE.contains(&name.as_str()) {
            return Err(EditError::Rejected(format!("{name} changed although the editor does not own it")));
        }
        child.data = data;
    }

    // Nothing may have touched the active save since it was read.
    if fingerprint(&read_item(&folder)?) != before {
        return Err(EditError::ChangedMeanwhile);
    }
    let parent = folder.parent().ok_or_else(|| EditError::Io("the active save has no parent folder".into()))?;
    folder::export_item(parent, &edited).map_err(|e| EditError::Io(e.to_string()))?;
    let written = read_item(&folder)?;
    if fingerprint(&written) != fingerprint(&edited) {
        return Err(EditError::Io("the written save does not read back as edited (the previous copy is in Active/.replaced)".into()));
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::{DirEntry, MODE_DIR_DEFAULT, MODE_FILE_DEFAULT};
    use crate::names::SaveNames;
    use std::cell::Cell;

    const GAME: &str = "BASCUS-97436GAMEDATA";

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("gt4saves-edit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(name: &str, data: &[u8]) -> Node {
        Node::file(DirEntry::new(name, MODE_FILE_DEFAULT, [0; 8], [0; 8]).unwrap(), data.to_vec())
    }

    /// A library whose active save holds the game data, the garage and an icon.
    fn library_with_save(root: &Path) -> Library {
        let names = SaveNames::new(GAME, "BASCUS-97436");
        let library = Library::open(root, names).unwrap();
        let save = Node {
            entry: DirEntry::new(GAME, MODE_DIR_DEFAULT, [0; 8], [0; 8]).unwrap(),
            children: vec![file(GAME, b"gamedata-0000"), file("garage", b"garage-0000"), file("icon.sys", b"icon")],
            data: Vec::new(),
        };
        fs::create_dir_all(library.active_dir()).unwrap();
        folder::export_item(&library.active_dir(), &save).unwrap();
        library
    }

    /// Stand-in editor: copies the folder, then lets the test change files in the copy.
    struct Fake<F: Fn(&Path)> {
        change: F,
        ok: bool,
        calls: Cell<u32>,
    }

    impl<F: Fn(&Path)> SaveEditor for Fake<F> {
        fn info(&self, _folder: &Path) -> Result<Value, String> {
            Ok(serde_json::json!({"money": 1}))
        }
        fn apply(&self, folder: &Path, _changes: &Value, out: &Path) -> Result<Value, String> {
            self.calls.set(self.calls.get() + 1);
            fs::create_dir_all(out).unwrap();
            for entry in fs::read_dir(folder).unwrap() {
                let entry = entry.unwrap();
                fs::copy(entry.path(), out.join(entry.file_name())).unwrap();
            }
            (self.change)(out);
            Ok(serde_json::json!({ "ok": self.ok }))
        }
    }

    fn fake<F: Fn(&Path)>(change: F) -> Fake<F> {
        Fake { change, ok: true, calls: Cell::new(0) }
    }

    fn active_file(library: &Library, name: &str) -> Vec<u8> {
        fs::read(library.active_dir().join(GAME).join(name)).unwrap()
    }

    #[test]
    fn an_edit_replaces_the_active_save_and_keeps_the_old_copy_aside() {
        let root = temp("ok");
        let library = library_with_save(&root);
        let editor = fake(|out: &Path| {
            fs::write(out.join(GAME), b"gamedata-1111").unwrap();
            fs::write(out.join("garage"), b"garage-1111").unwrap();
        });
        edit_active(&library, &editor, &serde_json::json!({"money": 5}), &root.join("work")).unwrap();
        assert_eq!(active_file(&library, GAME), b"gamedata-1111");
        assert_eq!(active_file(&library, "garage"), b"garage-1111");
        assert_eq!(active_file(&library, "icon.sys"), b"icon");
        let aside: Vec<_> = fs::read_dir(library.active_dir().join(".replaced")).unwrap().collect();
        assert_eq!(aside.len(), 1, "the previous copy is kept");
        assert!(fs::read_dir(root.join("work")).unwrap().next().is_none(), "the temporary files are removed");
        // The library still reads the save as a card item.
        folder::import_item(&library.active_dir().join(GAME)).unwrap();
    }

    #[test]
    fn a_size_change_or_a_foreign_file_change_is_refused_and_nothing_is_written() {
        for (what, change) in [
            ("size", Box::new(|out: &Path| fs::write(out.join(GAME), b"longer-gamedata-0000").unwrap()) as Box<dyn Fn(&Path)>),
            ("icon", Box::new(|out: &Path| fs::write(out.join("icon.sys"), b"ICON").unwrap())),
        ] {
            let root = temp(what);
            let library = library_with_save(&root);
            let editor = fake(change);
            let error = edit_active(&library, &editor, &serde_json::json!({}), &root.join("work")).unwrap_err();
            assert!(matches!(error, EditError::Rejected(_)), "{what}: {error}");
            assert_eq!(active_file(&library, GAME), b"gamedata-0000", "{what}");
            assert_eq!(active_file(&library, "icon.sys"), b"icon", "{what}");
            assert!(!library.active_dir().join(".replaced").exists(), "{what}");
        }
    }

    #[test]
    fn an_unconfirmed_answer_is_refused() {
        let root = temp("unconfirmed");
        let library = library_with_save(&root);
        let mut editor = fake(|out: &Path| fs::write(out.join(GAME), b"gamedata-1111").unwrap());
        editor.ok = false;
        assert!(matches!(edit_active(&library, &editor, &serde_json::json!({}), &root.join("work")), Err(EditError::Editor(_))));
        assert_eq!(active_file(&library, GAME), b"gamedata-0000");
    }

    #[test]
    fn a_save_that_changes_meanwhile_is_not_overwritten() {
        let root = temp("meanwhile");
        let library = library_with_save(&root);
        let live = library.active_dir().join(GAME).join(GAME);
        let editor = fake(move |out: &Path| {
            fs::write(out.join(GAME), b"gamedata-1111").unwrap();
            fs::write(&live, b"gamedata-2222").unwrap(); // the game saved while the editor ran
        });
        let error = edit_active(&library, &editor, &serde_json::json!({}), &root.join("work")).unwrap_err();
        assert!(matches!(error, EditError::ChangedMeanwhile), "{error}");
        assert_eq!(active_file(&library, GAME), b"gamedata-2222", "the newer save stays");
    }

    #[test]
    fn a_region_export_only_reads_the_active_save() {
        let root = temp("convert");
        let library = library_with_save(&root);
        let editor = fake(|_: &Path| {});
        // The stand-in cannot convert: the error comes back and the active save is untouched.
        let error = export_active_converted(&library, &editor, "GT4_US", &root.join("dest"), &root.join("work")).unwrap_err();
        assert!(matches!(error, EditError::Editor(_)), "{error}");
        let error = export_active_converted(&library, &editor, "GT9", &root.join("dest"), &root.join("work")).unwrap_err();
        assert!(error.to_string().contains("unknown region"), "{error}");
        assert_eq!(active_file(&library, GAME), b"gamedata-0000");
        assert!(!library.active_dir().join(".replaced").exists());
        assert!(fs::read_dir(root.join("work")).unwrap().next().is_none(), "the temporary files are removed");
    }

    #[test]
    fn no_active_save_is_reported() {
        let root = temp("none");
        let library = Library::open(&root, SaveNames::new(GAME, "BASCUS-97436")).unwrap();
        let editor = fake(|_: &Path| {});
        assert!(matches!(edit_active(&library, &editor, &serde_json::json!({}), &root.join("work")), Err(EditError::NoActiveSave)));
        assert_eq!(editor.calls.get(), 0);
    }
}
