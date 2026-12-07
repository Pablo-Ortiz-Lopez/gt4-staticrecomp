# Fork: the save editor in the Saves tab

Below the list of saves, the **Saves** tab edits the active save of the shown game (GT4 or Spec II) in place: money,
days, profile, options, events, garage, the current car, presents, used cars, and a copy converted to another region.
Nothing is exported or imported by hand.

## Pieces

- **The editor**: the `gt4save` crate (`launcher/crates/gt4save`, MIT), part of the launcher; no separate program.
  It reads and writes the game data file and `garage` of a save folder. Its ciphers (the save's word stream, its
  Mersenne Twister and the unit and garage shuffles) were rewritten from the game's own executable (addresses in
  `src/crypto.rs`).
- **The game data**: the names of cars, events, presents and used cars come from the game's own disc image, read once
  (`gt4save::folder::extract_game_data`) into `<game folder>\save-editor\<save type>.json` the first time a save of that
  type is opened. Without a set-up game, the editor asks for one. Nothing of the game is shipped.
- **`gt4saves::edit`** (`launcher/crates/gt4saves/src/edit.rs`): the editor works on a copy of the active save, never on
  the save itself. The result is accepted only if every file keeps its size, only the game data and the garage changed,
  the editor re-read its own output and reported `"ok": true` (every value as written, every other value as before), and
  the active save still has the fingerprint it had before (nothing played or harvested meanwhile). Then it is swapped
  in with the library's own staging and rename, read back and compared.
- **The runtime card**: Play keeps the save being played in a runtime memory card. An edit first harvests that card into
  the library (so the edit starts from the latest progress) and then parks it in the backups
  (`*-before-save-edit.ps2`), so the next Play builds a new card from the edited save instead of the old one.
- **The page** (`ui/js/pages/save-editor.js`, mounted by `library.js` below the Saves list; `src/save_editor.rs`):
  refused while a game is running; it reads the active save again when another one is marked.

## Disc images

Some rebuilt Spec II images (with other music) declare a `GT4.VOL` far smaller than the data its catalogue points at,
which follows it in the image (the game reads by sector). The volume reader takes the volume to run to the end of the
image, so those images give the same game data as the original disc (**Confirmed** 2026-12-07: Spec II v1.10, two
rebuilt images with European music and a third rebuild give identical `GT4O_US.json`).

## Checks

- `cargo test -p gt4save` (ciphers against values traced from the game, round trips) and `cargo test -p gt4saves` (edit
  rules on synthetic saves).
- `crates/gt4saves/tests/edit_real.rs`, skipped unless `GT4SAVE_ISO` (a Spec II disc image, only read) and
  `GT4SAVE_LIBRARY` (a copy of a game's library root) are given: a money edit and every section on a real Spec II save,
  and the Play card built from the edited library (**Confirmed** 2026-12-07).
- In game (2026-12-06, with the earlier command-line build of the same edit rules): edited credits show after Play.
