# Fork: Save editor tab in the launcher

The launcher's **Save editor** tab edits the active save of the selected game (GT4 or Spec II) in place: money, days,
profile, options, events, garage, the current car, presents, used cars, and a copy converted to another region. It is
the sections of Nenkai's GT4SaveEditor (MIT), driven from the launcher instead of exporting and importing saves by hand.

## Pieces

- **The editor**: `gt4save-cli.exe`, a command-line front end added to a fork of GT4SaveEditor/PDTools (MIT, .NET),
  with two save corruption fixes in `PDTools.SaveFile`. It is a separate program the launcher runs; nothing of it is
  linked into the launcher. The launcher looks for it in `<install>\save-editor\gt4save-cli.exe` (`GT4_SAVE_EDITOR`
  overrides it for development); without it the tab says the editor is not installed.
- **`gt4saves::edit`** (`launcher/crates/gt4saves/src/edit.rs`): the editor works on a copy of the active save, never on
  the save itself. The result is accepted only if every file keeps its size, only the game data and the garage changed,
  the editor re-read its own output and reported `"ok": true`, and the active save still has the fingerprint it had
  before (nothing played or harvested meanwhile). Then it is swapped in with the library's own staging and rename, read
  back and compared.
- **The runtime card**: Play keeps the save being played in a runtime memory card. An edit first harvests that card into
  the library (so the edit starts from the latest progress) and then parks it in the backups
  (`*-before-save-edit.ps2`), so the next Play builds a new card from the edited save instead of the old one.
- **The page** (`ui/js/pages/save-editor.js`, `src/save_editor.rs`): refused while a game is running.

## Checks

- `cargo test -p gt4saves` (edit rules on synthetic saves) and `tests/edit_real.rs` (skipped unless `GT4SAVE_CLI` and `GT4SAVE_LIBRARY`, a copy of a real library, are given).
- In game (2026-12-06): edited credits show after Play.

## Open points

- Packaging: a self-contained `gt4save-cli` is about 140 MB (the .NET runtime inside). A trimmed single-file build, or a
  download of the editor on first use of the tab, would keep it out of the installer.
- The editor's source: [`Pablo-Ortiz-Lopez/GT4SaveEditor`, branch `gt4save-cli`](https://github.com/Pablo-Ortiz-Lopez/GT4SaveEditor/tree/gt4save-cli)
  (MIT; its `PDTools` submodule is [`Pablo-Ortiz-Lopez/PDTools`, branch `gt4save-cli`](https://github.com/Pablo-Ortiz-Lopez/PDTools/tree/gt4save-cli)
  with the two save fixes). Build: `dotnet publish GT4SaveCli -c Release` after `git submodule update --init --recursive`.
