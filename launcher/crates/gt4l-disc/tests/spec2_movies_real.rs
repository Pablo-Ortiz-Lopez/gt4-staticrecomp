//! The course movies overlay made from real disc images (ignored unless given):
//! `GT4_SPEC2_ISO=<Spec II 1.10 image> GT4_MOVIE_SOURCES=<image>;<image>... cargo test -p gt4l-disc --test spec2_movies_real -- --ignored`
//! (sources in order: Gran Turismo 4 NTSC or PAL, Tourist Trophy, folders of converted movies); with `GT4_PAL_INTRO=1`
//! the opening too; with `GT4_PAL_MUSIC=1` the PAL music.

use std::path::PathBuf;

use gt4l_disc::spec2_movies;

#[test]
#[ignore]
fn the_overlay_gives_the_courses_movies_from_the_source_discs() {
    let (Some(spec2), Some(sources)) = (std::env::var_os("GT4_SPEC2_ISO"), std::env::var("GT4_MOVIE_SOURCES").ok()) else {
        panic!("give GT4_SPEC2_ISO and GT4_MOVIE_SOURCES");
    };
    let spec2 = PathBuf::from(spec2);
    let sources: Vec<PathBuf> = sources.split(';').map(PathBuf::from).collect();
    let wants = spec2_movies::Wants {
        courses: true,
        intro: std::env::var_os("GT4_PAL_INTRO").is_some(),
        music: std::env::var_os("GT4_PAL_MUSIC").is_some(),
    };
    let folder = std::env::temp_dir().join(format!("gt4-movies-test-{}", std::process::id()));
    let (bytes, summary) = spec2_movies::overlay_bytes(&spec2, &sources, wants, &folder).unwrap();
    assert_eq!(summary.intro, wants.intro, "the PAL opening is used when asked (a converted PAL disc among the sources)");
    println!("{summary:?}, overlay {} bytes", bytes.len());
    assert_eq!(summary.music_tracks > 0, wants.music, "the PAL music is used when asked (a PAL GT4 disc among the sources)");
    assert_eq!(&bytes[..8], b"GT4DOVL2");
    assert!(summary.new_records > 0, "some Spec II course gets a movie");
    assert_eq!(summary.from_each.iter().sum::<usize>(), summary.new_records);
    let out = spec2_movies::ensure_overlay(&spec2, &sources, &folder, wants).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), bytes, "the written overlay is the one made");
    assert_eq!(spec2_movies::ensure_overlay(&spec2, &sources, &folder, wants).unwrap(), out);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Gran Turismo 4 (v2.00, NTSC) with the PAL opening and music:
/// `GT4_NTSC_ISO=<GT4 NTSC image> GT4_MOVIE_SOURCES=<PAL GT4 image>;<its converted movies> cargo test -p gt4l-disc --test spec2_movies_real -- --ignored`
#[test]
#[ignore]
fn gt4_gets_the_pal_opening_and_music() {
    let (Some(gt4), Some(sources)) = (std::env::var_os("GT4_NTSC_ISO"), std::env::var("GT4_MOVIE_SOURCES").ok()) else {
        panic!("give GT4_NTSC_ISO and GT4_MOVIE_SOURCES");
    };
    let gt4 = PathBuf::from(gt4);
    let sources: Vec<PathBuf> = sources.split(';').map(PathBuf::from).collect();
    let wants = spec2_movies::Wants { courses: false, intro: true, music: true };
    let folder = std::env::temp_dir().join(format!("gt4-pal-test-{}", std::process::id()));
    let (bytes, summary) = spec2_movies::gt4_overlay_bytes(&gt4, &sources, wants, &folder).unwrap();
    println!("{summary:?}, overlay {} bytes", bytes.len());
    assert_eq!(&bytes[..8], b"GT4DOVL2");
    assert!(summary.music_tracks > 0, "a PAL GT4 disc among the sources gives its music");
    let out = spec2_movies::ensure_gt4_overlay(&gt4, &sources, &folder, wants).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), bytes, "the written overlay is the one made");
    std::fs::remove_dir_all(&folder).unwrap();
}
