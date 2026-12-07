//! Fork: the music list of the GT4 discs (`ads.inf`, magic `MADS`), for the PAL music in Spec II (`spec2_movies`).
//!
//! Layout (read from Spec II 1.10, GT4 NTSC and GT4 PAL): `MADS`, u32 version 2, u32 0, u32 group count, then a (u32,
//! u32) pair per group. The race and photo tracks are a table at the offset of pair 2, as many entries as the count of
//! pair 3 says, which starts where the table ends. Each entry is six u32: offsets into the file of the id (`race_07`),
//! the file name (`race_07.ads`), the title, the artist and the genre (zero-ended text), then a sixth word (0 on Spec
//! II and GT4 NTSC; on GT4 PAL the offset of a jingle id, left as it is). The other groups (menu
//! music, jingles) point into the same text the same way. Spec II lists 65 tracks, GT4 PAL 97.

/// One track of the table: the text of each field, and where its entry is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    pub entry: usize,
    pub id: String,
    pub file: String,
    pub title: String,
    pub artist: String,
    pub genre: String,
}

const ENTRY: usize = 24;

fn u32_at(bytes: &[u8], at: usize) -> Result<u32, String> {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| "the music list is cut short".to_string())
}

fn text_at(bytes: &[u8], at: usize) -> Result<String, String> {
    let rest = bytes.get(at..).filter(|_| at > 0).ok_or("a music list text lies outside the file")?;
    let end = rest.iter().position(|b| *b == 0).ok_or("a music list text has no end")?;
    Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
}

/// The race and photo tracks of a music list, in order.
pub fn tracks(inf: &[u8]) -> Result<Vec<Track>, String> {
    if inf.get(..4) != Some(b"MADS") || u32_at(inf, 4)? != 2 {
        return Err("not a GT4 music list (MADS version 2)".into());
    }
    if u32_at(inf, 12)? < 4 {
        return Err("the music list has too few groups".into());
    }
    let start = u32_at(inf, 16 + 2 * 8 + 4)? as usize;
    let (count, end) = (u32_at(inf, 16 + 3 * 8)? as usize, u32_at(inf, 16 + 3 * 8 + 4)? as usize);
    if start + count * ENTRY != end || end > inf.len() {
        return Err("the music list's track table is not where its header says".into());
    }
    (0..count)
        .map(|n| {
            let entry = start + n * ENTRY;
            let field = |k: usize| u32_at(inf, entry + 4 * k).and_then(|at| text_at(inf, at as usize));
            let track = Track { entry, id: field(0)?, file: field(1)?, title: field(2)?, artist: field(3)?, genre: field(4)? };
            if track.file != format!("{}.ads", track.id) {
                return Err(format!("the music list's track {n} is not a track entry"));
            }
            Ok(track)
        })
        .collect()
}

/// The music list with the title, artist and genre of the table's tracks replaced, in order (`texts[n]` for track n;
/// tracks past the end keep theirs). The new texts are added at the end of the file; everything else stays as it is.
pub fn retitle(inf: &[u8], texts: &[(String, String, String)]) -> Result<Vec<u8>, String> {
    let list = tracks(inf)?;
    let mut out = inf.to_vec();
    for (track, (title, artist, genre)) in list.iter().zip(texts) {
        for (k, text) in [(2usize, title), (3, artist), (4, genre)] {
            let at = u32::try_from(out.len()).map_err(|_| "the music list grows too big")?;
            out.extend_from_slice(text.as_bytes());
            out.push(0);
            out[track.entry + 4 * k..track.entry + 4 * k + 4].copy_from_slice(&at.to_le_bytes());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list with four groups: two empty, the track table, and the group after it.
    fn sample(entries: &[(&str, &str, &str, &str)]) -> Vec<u8> {
        let table = 16 + 4 * 8;
        let texts_at = table + entries.len() * ENTRY;
        let mut out = b"MADS".to_vec();
        for v in [2u32, 0, 4, 0, 0, 0, 0, 1, table as u32, entries.len() as u32, texts_at as u32] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let mut texts = Vec::new();
        let mut table_bytes = Vec::new();
        for (id, title, artist, genre) in entries {
            for text in [id.to_string(), format!("{id}.ads"), title.to_string(), artist.to_string(), genre.to_string()] {
                table_bytes.extend_from_slice(&((texts_at + texts.len()) as u32).to_le_bytes());
                texts.extend_from_slice(text.as_bytes());
                texts.push(0);
            }
            table_bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        out.extend_from_slice(&table_bytes);
        out.extend_from_slice(&texts);
        out
    }

    #[test]
    fn the_track_table_reads_back() {
        let inf = sample(&[("photo_01", "Reverie", "Debussy", "Classical"), ("race_35", "Car Crash", "Dirty Americans", "Rock")]);
        let list = tracks(&inf).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!((list[1].id.as_str(), list[1].file.as_str(), list[1].title.as_str()), ("race_35", "race_35.ads", "Car Crash"));
        assert!(tracks(b"MADX").is_err());
    }

    #[test]
    fn retitle_keeps_ids_and_files_and_adds_text_at_the_end() {
        let inf = sample(&[("photo_01", "Reverie", "Debussy", "Classical"), ("race_35", "Car Crash", "Dirty Americans", "Rock")]);
        let texts = vec![("Wow".to_string(), "Snow Patrol".to_string(), "Rock".to_string())];
        let out = retitle(&inf, &texts).unwrap();
        assert!(out.len() > inf.len());
        assert_eq!(&out[..16], &inf[..16]);
        let list = tracks(&out).unwrap();
        assert_eq!((list[0].id.as_str(), list[0].file.as_str()), ("photo_01", "photo_01.ads"));
        assert_eq!((list[0].title.as_str(), list[0].artist.as_str(), list[0].genre.as_str()), ("Wow", "Snow Patrol", "Rock"));
        assert_eq!(list[1].title, "Car Crash", "a track past the texts keeps its own");
    }
}
