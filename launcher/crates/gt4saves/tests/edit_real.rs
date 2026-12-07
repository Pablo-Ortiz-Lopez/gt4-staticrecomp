//! Fork: the save edit against a copy of a real library. Skipped unless both are given: `GT4SAVE_ISO` = the Spec II disc
//! image (read only, for the game data), `GT4SAVE_LIBRARY` = a COPY of a game's library root (holds `Saves/Active/...`).
use gt4saves::edit::{active_info, edit_active, export_active_converted, LibEditor};
use gt4saves::{Library, SaveNames};
use std::path::{Path, PathBuf};

/// Each test edits its own copy of `<given>/Saves` (the tests run in parallel), made fresh in `<given>/run-<name>`.
fn own_copy(given: &Path, name: &str) -> PathBuf {
    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let root = given.join(format!("run-{name}"));
    let _ = std::fs::remove_dir_all(&root);
    copy_dir(&given.join("Saves"), &root.join("Saves"));
    root
}

#[test]
fn money_edit_on_a_real_spec2_save() {
    let (Some(iso), Some(root)) = (std::env::var_os("GT4SAVE_ISO"), std::env::var_os("GT4SAVE_LIBRARY")) else {
        eprintln!("skipped: GT4SAVE_ISO / GT4SAVE_LIBRARY not set");
        return;
    };
    let root = own_copy(&PathBuf::from(root), "money");
    let library = Library::open(&root, SaveNames::new("BASCUS-97436GAMEDATA", "BASCUS-97436")).unwrap();
    let editor = LibEditor { data_dir: root.join("game-data"), disc: Some(PathBuf::from(iso)) };
    let work = root.join("work");
    let before = active_info(&library, &editor, &work).unwrap();
    let target = before["money"].as_u64().unwrap() + 12_345;
    let after = edit_active(&library, &editor, &serde_json::json!({ "money": target }), &work).unwrap();
    assert_eq!(after["money"].as_u64(), Some(target));
    let reread = active_info(&library, &editor, &work).unwrap();
    for key in ["money", "day", "cars", "user_name", "total_prize_money"] {
        let expected = if key == "money" { serde_json::json!(target) } else { before[key].clone() };
        assert_eq!(reread[key], expected, "{key}");
    }
    // The launcher can still build its Play card from the edited library, and the card reads back with the edit.
    let card = library.build_card(&[]).unwrap();
    let root_nodes = gt4saves::Card::from_image(&card).unwrap().root().unwrap();
    let save = root_nodes.iter().find(|n| n.name() == "BASCUS-97436GAMEDATA").expect("the save is on the card");
    let active = library.active_dir().join("BASCUS-97436GAMEDATA");
    for child in save.children.iter().filter(|c| !c.entry.is_dir()) {
        assert_eq!(child.data, std::fs::read(active.join(child.name())).unwrap(), "{} on the card", child.name());
    }
    eprintln!("before {before}\nafter {reread}\ncard {} bytes", card.len());
}

/// Every section the launcher edits, on the same kind of copy: each change reads back, and nothing else moves.
#[test]
fn every_section_on_a_real_spec2_save() {
    let (Some(iso), Some(root)) = (std::env::var_os("GT4SAVE_ISO"), std::env::var_os("GT4SAVE_LIBRARY")) else {
        eprintln!("skipped: GT4SAVE_ISO / GT4SAVE_LIBRARY not set");
        return;
    };
    let root = own_copy(&PathBuf::from(root), "sections");
    let library = Library::open(&root, SaveNames::new("BASCUS-97436GAMEDATA", "BASCUS-97436")).unwrap();
    let editor = LibEditor { data_dir: root.join("game-data"), disc: Some(PathBuf::from(iso)) };
    let work = root.join("work");
    let before = active_info(&library, &editor, &work).unwrap();
    let first_event = before["events"][0]["events"][0]["index"].clone();
    let first_present = before["presents"]["cars"][0]["index"].as_u64().unwrap().to_string();
    let wide = !before["options"].as_array().unwrap().iter().find(|o| o["name"] == "wide_mode").unwrap()["value"].as_bool().unwrap();
    let changes = serde_json::json!({
        "profile": { "total_prize_money": 777 },
        "options": { "wide_mode": wide },
        "events": [{ "index": first_event, "type": "License", "result": "gold", "license": "gold", "current": "none" }],
        "presents": { first_present.clone(): true },
        "used_car": { "week": 4 },
        "garage": { "add": [{ "code": before["catalog"][0]["code"], "variation": 0 }] },
    });
    let after = edit_active(&library, &editor, &changes, &work).unwrap();
    assert_eq!(after["profile"]["total_prize_money"], 777);
    assert_eq!(after["options"].as_array().unwrap().iter().find(|o| o["name"] == "wide_mode").unwrap()["value"], wide);
    assert_eq!(after["events"][0]["events"][0]["result"], "gold");
    assert_eq!(after["presents"]["cars"][0]["unlocked"], true);
    assert_eq!(after["used_car"]["week"], 4);
    assert_eq!(after["cars"].as_u64(), Some(before["cars"].as_u64().unwrap() + 1));
    for key in ["money", "day", "current_car"] {
        assert_eq!(after[key], before[key], "{key}");
    }
    // A converted copy goes to a new folder; the active save is not touched by it.
    let dest = root.join("converted");
    let answer = export_active_converted(&library, &editor, "GT4_US", &dest, &work).unwrap();
    assert_eq!(answer["type"], "GT4_US");
    assert!(dest.join("BASCUS-97328GAMEDATA").join("BASCUS-97328GAMEDATA").is_file());
    let mut expected = after.clone();
    expected.as_object_mut().unwrap().remove("ok"); // apply's confirmation, not part of the save
    assert!(active_info(&library, &editor, &work).unwrap() == expected, "the export changed the active save");
}
