//! Fork: a media pack made from real discs gives the overlays what the discs give (ignored unless given):
//! `GT4_NTSC_ISO=<GT4 NTSC image> GT4_SPEC2_ISO=<Spec II 1.10 image> GT4_MOVIE_SOURCES=<PAL GT4 image>;<its converted
//! movies>;... cargo test -p gt4l-disc --test media_pack_real -- --ignored --nocapture`

use std::path::PathBuf;

use gt4l_disc::{media_pack, spec2_movies};

#[test]
#[ignore]
fn a_pack_stands_in_for_the_asset_discs() {
    let (Some(gt4), Some(spec2), Some(sources)) =
        (std::env::var_os("GT4_NTSC_ISO"), std::env::var_os("GT4_SPEC2_ISO"), std::env::var("GT4_MOVIE_SOURCES").ok())
    else {
        panic!("give GT4_NTSC_ISO, GT4_SPEC2_ISO and GT4_MOVIE_SOURCES");
    };
    let (gt4, spec2) = (PathBuf::from(gt4), PathBuf::from(spec2));
    let assets: Vec<PathBuf> = sources.split(';').map(PathBuf::from).collect();
    let root = std::env::temp_dir().join(format!("gt4-media-real-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let wants = spec2_movies::Wants { courses: true, intro: true, music: true };
    let gt4_wants = spec2_movies::Wants { courses: false, intro: true, music: true };

    // What the discs give: Spec II reads GT4 then the asset discs; GT4 reads the asset discs.
    let with_gt4: Vec<PathBuf> = std::iter::once(gt4.clone()).chain(assets.iter().cloned()).collect();
    let (_, from_discs) = spec2_movies::overlay_bytes(&spec2, &with_gt4, wants, &root.join("discs-spec2")).unwrap();
    let (_, gt4_from_discs) = spec2_movies::gt4_overlay_bytes(&gt4, &assets, gt4_wants, &root.join("discs-gt4")).unwrap();

    // The pack, made as the launcher makes it, then unpacked.
    let zip = root.join("pack.zip");
    std::fs::create_dir_all(&root).unwrap();
    let exported = media_pack::export(Some(&gt4), &with_gt4, &zip, |_, _| {}).unwrap();
    let pack = media_pack::import(&zip, &root.join("media")).unwrap();
    println!("{exported:?}, zip {} bytes, {:?}", std::fs::metadata(&zip).unwrap().len(), media_pack::describe(&pack));

    let (_, from_pack) = spec2_movies::overlay_bytes(&spec2, &[gt4.clone(), pack.clone()], wants, &root.join("pack-spec2")).unwrap();
    let (_, gt4_from_pack) = spec2_movies::gt4_overlay_bytes(&gt4, std::slice::from_ref(&pack), gt4_wants, &root.join("pack-gt4")).unwrap();
    println!("discs: {from_discs:?}\npack:  {from_pack:?}");
    for (discs, pack) in [(&from_discs, &from_pack), (&gt4_from_discs, &gt4_from_pack)] {
        assert_eq!((pack.intro, pack.music_tracks), (discs.intro, discs.music_tracks));
        assert_eq!((pack.courses, pack.new_records, pack.movies), (discs.courses, discs.new_records, discs.movies));
    }
    // A player with only Spec II and the pack gets every course movie the exporter's discs give (owner, 2026-12-08: the
    // course movies of the exporter's own Gran Turismo 4 go in the pack too).
    let (_, pack_only) = spec2_movies::overlay_bytes(&spec2, std::slice::from_ref(&pack), wants, &root.join("pack-only")).unwrap();
    println!("pack only: {pack_only:?}");
    assert_eq!((pack_only.courses, pack_only.new_records), (from_discs.courses, from_discs.new_records), "Spec II alone");
    let list = |folder: &str| std::fs::read(root.join(folder).join(spec2_movies::MUSIC_LIST_FILE)).unwrap();
    assert_eq!(list("pack-spec2"), list("discs-spec2"), "the same music list");
    assert_eq!(list("pack-gt4"), list("discs-gt4"), "the same music list");
    std::fs::remove_dir_all(&root).unwrap();
}
