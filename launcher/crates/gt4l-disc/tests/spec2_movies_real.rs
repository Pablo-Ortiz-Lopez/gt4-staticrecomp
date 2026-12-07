//! The course movies overlay made from real disc images (ignored unless both are given):
//! `GT4_SPEC2_ISO=<Spec II 1.10 image> GT4_NTSC_ISO=<GT4 NTSC image> cargo test -p gt4l-disc --test spec2_movies_real -- --ignored`

use std::path::PathBuf;

use gt4l_disc::spec2_movies;

#[test]
#[ignore]
fn the_overlay_gives_every_course_a_movie_from_the_gt4_image() {
    let (Some(spec2), Some(gt4)) = (std::env::var_os("GT4_SPEC2_ISO"), std::env::var_os("GT4_NTSC_ISO")) else {
        panic!("give GT4_SPEC2_ISO and GT4_NTSC_ISO");
    };
    let (bytes, summary) = spec2_movies::overlay_bytes(&PathBuf::from(&spec2), &PathBuf::from(&gt4)).unwrap();
    println!("{summary:?}, overlay {} bytes", bytes.len());
    assert_eq!(&bytes[..8], b"GT4DOVL2");
    assert!(summary.new_records > 40, "most Spec II courses get a movie");
    assert!(summary.movies <= summary.new_records);
    let folder = std::env::temp_dir().join(format!("gt4-movies-test-{}", std::process::id()));
    let out = spec2_movies::ensure_overlay(&PathBuf::from(&spec2), &PathBuf::from(&gt4), &folder).unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), bytes, "the written overlay is the one made");
    let again = spec2_movies::ensure_overlay(&PathBuf::from(&spec2), &PathBuf::from(&gt4), &folder).unwrap();
    assert_eq!(again, out);
    std::fs::remove_dir_all(&folder).unwrap();
}
