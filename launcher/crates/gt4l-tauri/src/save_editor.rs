//! Fork: the save editor page's commands. The editor (`gt4save-cli.exe`, built from GT4SaveEditor/PDTools) ships in
//! `<install>\save-editor\`; `gt4saves::edit` runs it on a copy of the active save and swaps the result in.
//!
//! - `save_editor_info({game})`: the active save as the editor reads it (money, day, cars...), plus `available` (the
//!   editor is installed) and `locked` (a game is running, so nothing may be written).
//! - `save_editor_apply({game, changes})`: applies `changes` (`{"money": n}`, `{"day": n}`) to the active save. Refused
//!   while a game runs.
//! - `save_editor_export_region({game, target})`: writes a copy of the active save converted to another region (`target`,
//!   one of `gt4saves::edit::REGIONS`) into a folder the player picks. The active save is only read. `None` = cancelled.

use crate::saves;
use crate::state::{self, lock, AppState, Shared};
use gt4l_core::games::{self, Game};
use gt4l_core::messages;
use gt4saves::edit::{self, CliEditor, EditError};
use serde_json::{json, Value};
use std::path::PathBuf;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

/// Where the editor is looked for: `GT4_SAVE_EDITOR` (development), else `<install>\save-editor\gt4save-cli.exe`.
pub fn editor_exe(state: &AppState) -> PathBuf {
    if let Some(path) = std::env::var_os("GT4_SAVE_EDITOR") {
        return PathBuf::from(path);
    }
    state.install_dir.join("save-editor").join("gt4save-cli.exe")
}

fn page_game(game: Option<&str>, state: &AppState) -> &'static Game {
    game.and_then(games::by_id).unwrap_or(state.selected)
}

/// The editor's temporary folders: beside the game's library, so the work stays on the same drive.
fn work_dir(state: &AppState, game: &'static Game) -> PathBuf {
    state.library_of(game).active_dir().parent().map(|saves| saves.join(".edit-work")).unwrap_or_else(std::env::temp_dir)
}

fn error_text(error: EditError) -> String {
    error.to_string()
}

#[tauri::command]
pub fn save_editor_info(game: Option<String>, shared: State<'_, Shared>) -> Result<Value, String> {
    save_editor_info_of(game, shared.inner())
}

pub fn save_editor_info_of(game: Option<String>, shared: &Shared) -> Result<Value, String> {
    let state = lock(shared);
    let game = page_game(game.as_deref(), &state);
    let exe = editor_exe(&state);
    let locked = state.game_child.is_some();
    let base = json!({ "game": game.id, "game_name": game.display_name, "available": exe.is_file(), "locked": locked });
    if !exe.is_file() {
        return Ok(base);
    }
    let editor = CliEditor { exe };
    let info = match edit::active_info(state.library_of(game), &editor, &work_dir(&state, game)) {
        Ok(info) => info,
        Err(EditError::NoActiveSave) => Value::Null,
        Err(error) => return Err(error_text(error)),
    };
    let mut answer = base;
    answer["save"] = info;
    Ok(answer)
}

#[tauri::command]
pub fn save_editor_apply(game: Option<String>, changes: Value, shared: State<'_, Shared>) -> Result<Value, String> {
    save_editor_apply_of(game, changes, shared.inner())
}

pub fn save_editor_apply_of(game: Option<String>, changes: Value, shared: &Shared) -> Result<Value, String> {
    {
        let state = lock(shared);
        if state.game_child.is_some() {
            return Err(messages::text("editor.game_running", state::language_of(&state)).to_string());
        }
        let game = page_game(game.as_deref(), &state);
        let editor = CliEditor { exe: editor_exe(&state) };
        let library = state.library_of(game);
        let runtime_card = state.game_dirs(game).runtime_card();
        // What the last run left on the card goes into the library first, so the edit starts from the newest save...
        saves::harvest_card(library, &runtime_card)?;
        // The state stays locked while the save is written, so Play cannot start meanwhile.
        edit::edit_active(library, &editor, &changes, &work_dir(&state, game)).map_err(error_text)?;
        // ...and that card is then parked in `backups`: Play harvests a card it finds, which would put the save from before
        // the edit back. Without it, Play builds a new card from the edited save.
        saves::park_runtime_card(library, &runtime_card, "-before-save-edit.ps2")?;
        state::log(&state.dirs, &format!("save editor: {} changed {changes}", game.id));
    }
    save_editor_info_of(game, shared)
}

#[tauri::command]
pub async fn save_editor_export_region(
    game: Option<String>,
    target: String,
    app: AppHandle,
    shared: State<'_, Shared>,
) -> Result<Option<Value>, String> {
    let shared = shared.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (language, start) = {
            let state = lock(&shared);
            let start = gt4l_platform::known_folder::documents()
                .or_else(gt4l_platform::known_folder::desktop)
                .unwrap_or_else(|| state.dirs.root().to_path_buf());
            (state::language_of(&state), start)
        };
        let picked = app
            .dialog()
            .file()
            .set_title(messages::text("editor.export_title", language))
            .set_directory(&start)
            .blocking_pick_folder();
        let Some(picked) = picked else {
            return Ok(None);
        };
        let folder = picked.into_path().map_err(|error| error.to_string())?;
        let state = lock(&shared);
        let game = page_game(game.as_deref(), &state);
        let editor = CliEditor { exe: editor_exe(&state) };
        let answer = edit::export_active_converted(state.library_of(game), &editor, &target, &folder, &work_dir(&state, game))
            .map_err(error_text)?;
        state::log(&state.dirs, &format!("save editor: {} exported as {target} to {}", game.id, folder.display()));
        Ok(Some(answer))
    })
    .await
    .map_err(|error| error.to_string())?
}
