//! The LAN menus overlay from the owner's Spec II 1.10 image (ignored: needs the disc). Run with
//! `GT4_SPEC2_DISC=<image> cargo test -p gt4l-disc --test spec2_lan_real -- --ignored`.

use std::io::{Read, Seek, SeekFrom};

use gt4l_disc::spec2_lan;

#[test]
#[ignore = "needs the owner's Spec II disc image in GT4_SPEC2_DISC"]
fn the_overlay_from_the_real_disc_unpacks_to_the_lan_menus() {
    let disc = std::path::PathBuf::from(std::env::var("GT4_SPEC2_DISC").expect("GT4_SPEC2_DISC"));
    let folder = std::env::temp_dir().join(format!("gt4l-spec2-lan-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let out = folder.join(spec2_lan::OVERLAY_FILE);
    spec2_lan::write_overlay(&disc, &out).unwrap();
    let file = std::fs::read(&out).unwrap();
    assert_eq!(&file[..8], b"GT4DOVL1");
    let disc_size = u64::from_le_bytes(file[8..16].try_into().unwrap());
    assert_eq!(disc_size, std::fs::metadata(&disc).unwrap().len());
    let count = u32::from_le_bytes(file[16..20].try_into().unwrap());
    assert_eq!(count, 2);
    let mut at = 20;
    let mut image = std::fs::File::open(&disc).unwrap();
    for _ in 0..count {
        let offset = u64::from_le_bytes(file[at..at + 8].try_into().unwrap());
        let length = u32::from_le_bytes(file[at + 8..at + 12].try_into().unwrap()) as usize;
        let hash = u64::from_le_bytes(file[at + 12..at + 20].try_into().unwrap());
        let bytes = &file[at + 20..at + 20 + length];
        at += 20 + length;
        let mut original = vec![0u8; length];
        image.seek(SeekFrom::Start(offset)).unwrap();
        image.read_exact(&mut original).unwrap();
        assert_eq!(spec2_lan::fnv1a64(&original), hash);
        let before = spec2_lan::unpack_slot(&original).unwrap();
        let after = spec2_lan::unpack_slot(bytes).unwrap();
        assert_ne!(before, after);
        println!("record at {offset}: {length} bytes, {} -> {} inflated", before.len(), after.len());
    }
    assert_eq!(at, file.len());
    std::fs::remove_dir_all(&folder).ok();
}
