//! The Tourist Trophy view of the textures folder: left-out files are missing, everything else reads the same, the source
//! is untouched and an old view is replaced without touching what its links point at.

use std::fs;
use std::path::PathBuf;

use gt4l_core::texture_view::{build_view, ViewOutcome};

fn scratch(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("gt4l-texture-view-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn write(path: &PathBuf, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn files_under(root: &PathBuf) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(folder) = stack.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push(path.strip_prefix(root).unwrap().display().to_string().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn the_view_leaves_out_the_named_files_and_shows_the_rest() {
    let base = scratch("build");
    let source = base.join("Textures");
    write(&source.join("pack/tracks/laguna/SKY-1.png"), "sky");
    write(&source.join("pack/tracks/laguna/road-1.png"), "road");
    write(&source.join("pack/tracks/suzuka/sky-2.png"), "other");
    write(&source.join("pack/cars/a/car.png"), "car");
    write(&source.join("hud/menu.png"), "menu");
    let before = files_under(&source);

    let view = base.join("view");
    let outcome = build_view(&source, &view, &["sky-1"]).unwrap();
    let ViewOutcome::Built { folder, left_out } = outcome else { panic!("a view is needed") };
    assert_eq!(folder, view);
    assert_eq!(left_out.len(), 1);
    assert_eq!(
        files_under(&view),
        ["hud/menu.png", "pack/cars/a/car.png", "pack/tracks/laguna/road-1.png", "pack/tracks/suzuka/sky-2.png"]
    );
    assert_eq!(fs::read_to_string(view.join("pack/cars/a/car.png")).unwrap(), "car");
    assert_eq!(files_under(&source), before, "the source is untouched");

    // A second build replaces the old view through its links without removing anything in the source.
    build_view(&source, &view, &["sky-1"]).unwrap();
    assert_eq!(files_under(&source), before);
    assert_eq!(files_under(&view).len(), 4);
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn no_left_out_file_means_no_view() {
    let base = scratch("none");
    let source = base.join("Textures");
    write(&source.join("pack/a.png"), "a");
    let view = base.join("view");
    write(&view.join("stale/old.png"), "old");
    assert_eq!(build_view(&source, &view, &["sky-1"]).unwrap(), ViewOutcome::NotNeeded);
    assert!(!view.exists(), "an old view is removed");
    assert_eq!(files_under(&source), ["pack/a.png"]);
    let _ = fs::remove_dir_all(&base);
}
