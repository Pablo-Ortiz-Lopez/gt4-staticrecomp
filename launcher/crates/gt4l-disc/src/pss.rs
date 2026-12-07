//! Fork: the movie files of the GT4 discs (`.pss`, an MPEG-2 program stream), for the movies a PAL disc carries in
//! another picture size (`pal_movies`): the course movies (video only) and the opening (video and Sony's ADPCM sound in
//! private stream 1, substreams `ff a1 00 01` and `ff a1 00 02`, copied byte for byte).
//!
//! The disc's layout, kept by [`mux_video`]: 16 KiB packs, each a 14-byte pack header and four PES packets of 4 KiB (the
//! last one 14 bytes shorter; the first pack also carries the system header), every PES header with a 10-byte header data
//! field (a PTS and 5 stuffing bytes, or 10 stuffing bytes). A packet where a picture starts carries that picture's PTS.

const BLOCK: usize = 4096;
const PACK: usize = 16384;
const HEADER_DATA: usize = 10;
const PES_OVERHEAD: usize = 6 + 3 + HEADER_DATA;
/// 29.97 frames per second in 90 kHz ticks.
const FRAME_90K: u64 = 3003;
/// The two sound substreams of a movie (private stream 1), in the order they go out.
pub const AUDIO_SUBSTREAMS: [[u8; 4]; 2] = [[0xFF, 0xA1, 0x00, 0x01], [0xFF, 0xA1, 0x00, 0x02]];
/// Bytes of one sound substream per second: 48 kHz stereo SPU ADPCM, 16 bytes per 28 samples.
const AUDIO_BYTES_PER_SECOND: f64 = 48000.0 * 2.0 * 16.0 / 28.0;

/// What a movie's video is made of: its elementary stream, its first pack header, its system header and the PTS of its
/// first picture.
pub struct VideoMovie {
    pub stream: Vec<u8>,
    pub pack_header: Vec<u8>,
    pub system_header: Vec<u8>,
    pub first_pts: u64,
}

fn pts_of(bytes: &[u8]) -> u64 {
    (u64::from(bytes[0] >> 1) & 7) << 30
        | u64::from(bytes[1]) << 22
        | u64::from(bytes[2] >> 1) << 15
        | u64::from(bytes[3]) << 7
        | u64::from(bytes[4] >> 1)
}

/// The video of a movie file: the payloads of its video PES packets (stream 0xE0) in order.
pub fn video_of(pss: &[u8]) -> Result<VideoMovie, String> {
    let mut movie = VideoMovie { stream: Vec::new(), pack_header: Vec::new(), system_header: Vec::new(), first_pts: u64::MAX };
    let mut at = 0;
    while at + 6 <= pss.len() {
        if pss[at..at + 3] != [0, 0, 1] {
            return Err(format!("the movie is not a program stream at byte {at}"));
        }
        let id = pss[at + 3];
        match id {
            0xBA => {
                let length = 14 + usize::from(pss.get(at + 13).copied().unwrap_or(0) & 7);
                if movie.pack_header.is_empty() {
                    movie.pack_header = pss.get(at..at + 14).ok_or("a pack header is cut short")?.to_vec();
                }
                at += length;
            }
            0xB9 => break,
            _ => {
                let length = 6 + usize::from(u16::from_be_bytes([pss[at + 4], pss[at + 5]]));
                let packet = pss.get(at..at + length).ok_or("a packet is cut short")?;
                if id == 0xBB && movie.system_header.is_empty() {
                    movie.system_header = packet.to_vec();
                } else if id == 0xE0 {
                    let header = 9 + usize::from(packet[8]);
                    if packet[7] & 0x80 != 0 {
                        movie.first_pts = movie.first_pts.min(pts_of(&packet[9..14]));
                    }
                    movie.stream.extend_from_slice(packet.get(header..).ok_or("a video packet is cut short")?);
                }
                at += length;
            }
        }
    }
    if movie.stream.is_empty() || movie.pack_header.len() != 14 {
        return Err("the movie has no video".into());
    }
    if movie.first_pts == u64::MAX {
        movie.first_pts = 0;
    }
    Ok(movie)
}

/// The sound of a movie file: the data of each substream of [`AUDIO_SUBSTREAMS`] that it carries, in that order
/// (empty when the movie has none).
pub fn audio_of(pss: &[u8]) -> Vec<([u8; 4], Vec<u8>)> {
    let mut found: Vec<([u8; 4], Vec<u8>)> = AUDIO_SUBSTREAMS.iter().map(|id| (*id, Vec::new())).collect();
    let mut at = 0;
    while at + 6 <= pss.len() && pss[at..at + 3] == [0, 0, 1] {
        let id = pss[at + 3];
        if id == 0xBA {
            at += 14 + usize::from(pss.get(at + 13).copied().unwrap_or(0) & 7);
            continue;
        }
        if id == 0xB9 {
            break;
        }
        let length = 6 + usize::from(u16::from_be_bytes([pss[at + 4], pss[at + 5]]));
        let Some(packet) = pss.get(at..at + length) else { break };
        if id == 0xBD && packet.len() > 9 {
            let payload = &packet[(9 + usize::from(packet[8])).min(packet.len())..];
            if payload.len() >= 4 {
                if let Some((_, data)) = found.iter_mut().find(|(sub, _)| payload[..4] == *sub) {
                    data.extend_from_slice(&payload[4..]);
                }
            }
        }
        at += length;
    }
    found.retain(|(_, data)| !data.is_empty());
    found
}

/// The start codes of an elementary stream: (offset, code byte).
fn start_codes(stream: &[u8]) -> Vec<(usize, u8)> {
    let mut codes = Vec::new();
    let mut at = 0;
    while at + 3 < stream.len() {
        if stream[at] == 0 && stream[at + 1] == 0 && stream[at + 2] == 1 {
            codes.push((at, stream[at + 3]));
            at += 3;
        } else {
            at += 1;
        }
    }
    codes
}

/// An ffmpeg MPEG-2 stream laid out like the disc's movies: the sequence header and its extensions only at the start
/// (ffmpeg repeats them before every group of pictures), and the display extension's video format NTSC (2).
pub fn tidy_video(stream: &[u8]) -> Vec<u8> {
    let codes = start_codes(stream);
    let mut out = Vec::with_capacity(stream.len());
    let (mut seen_sequence, mut dropping) = (false, false);
    for (n, (start, code)) in codes.iter().enumerate() {
        let end = codes.get(n + 1).map_or(stream.len(), |(next, _)| *next);
        let mut unit = stream[*start..end].to_vec();
        let extension = if *code == 0xB5 { unit.get(4).map(|b| b >> 4) } else { None };
        if *code == 0xB3 {
            dropping = seen_sequence;
            seen_sequence = true;
        } else if !(dropping && matches!(extension, Some(1) | Some(2))) {
            dropping = false;
        }
        if extension == Some(2) {
            unit[4] = (unit[4] & 0xF1) | (2 << 1);
        }
        if !dropping {
            out.extend_from_slice(&unit);
        }
    }
    out
}

/// Each picture's offset in the stream and its PTS (from the group of pictures and the temporal reference).
fn pictures(stream: &[u8], first_pts: u64) -> Vec<(usize, u64)> {
    let mut out = Vec::new();
    let (mut gop_base, mut max_reference) = (0u64, -1i64);
    for (at, code) in start_codes(stream) {
        if code == 0xB8 {
            gop_base = (gop_base as i64 + max_reference + 1) as u64;
            max_reference = -1;
        } else if code == 0x00 && at + 5 < stream.len() {
            let reference = i64::from(stream[at + 4]) << 2 | i64::from(stream[at + 5] >> 6);
            max_reference = max_reference.max(reference);
            out.push((at, first_pts + (gop_base + reference as u64) * FRAME_90K));
        }
    }
    out
}

fn pts_bytes(value: u64) -> [u8; 5] {
    [
        0x21 | ((value >> 29) & 0x0E) as u8,
        (value >> 22) as u8,
        ((value >> 14) & 0xFE) as u8 | 1,
        (value >> 7) as u8,
        ((value << 1) & 0xFE) as u8 | 1,
    ]
}

fn packet(id: u8, payload: &[u8], pts: Option<u64>) -> Vec<u8> {
    let mut body = vec![0x83, if pts.is_some() { 0x80 } else { 0x00 }, HEADER_DATA as u8];
    match pts {
        Some(pts) => {
            body.extend_from_slice(&pts_bytes(pts));
            body.extend_from_slice(&[0xFF; HEADER_DATA - 5]);
        }
        None => body.extend_from_slice(&[0xFF; HEADER_DATA]),
    }
    body.extend_from_slice(payload);
    let mut packet = vec![0, 0, 1, id];
    packet.extend_from_slice(&(body.len() as u16).to_be_bytes());
    packet.extend_from_slice(&body);
    packet
}

/// The pack header with its system clock reference rewritten (MPEG-2: 33-bit base, extension 0).
fn pack_header(template: &[u8], scr: u64) -> Vec<u8> {
    let mut header = template[..14].to_vec();
    header[4] = 0x44 | ((scr >> 27) & 0x38) as u8 | ((scr >> 28) & 0x03) as u8;
    header[5] = (scr >> 20) as u8;
    header[6] = (((scr >> 12) & 0xF8) as u8) | 0x04 | ((scr >> 13) & 0x03) as u8;
    header[7] = (scr >> 5) as u8;
    header[8] = ((scr << 3) & 0xF8) as u8 | 0x04;
    header[9] = 0x01;
    header[13] &= 0xF8;
    header
}

/// A video movie file laid out like the disc's (see the module comment), from an MPEG-2 elementary stream at 29.97
/// frames per second; `like` gives the pack header, the system header and the first PTS.
pub fn mux_video(stream: &[u8], like: &VideoMovie) -> Vec<u8> {
    mux(stream, &[], like)
}

/// A movie file laid out like the disc's, with sound: `audio` as [`audio_of`] gives it. As on the disc, the movie starts
/// with video, and a pair of sound packets (one of each substream) goes out once the pictures packed in full cover the
/// time where the pair starts; each sound packet carries the time of its first byte.
pub fn mux(stream: &[u8], audio: &[([u8; 4], Vec<u8>)], like: &VideoMovie) -> Vec<u8> {
    let pictures = pictures(stream, like.first_pts);
    let mut out = Vec::with_capacity(stream.len() + audio.iter().map(|(_, data)| data.len()).sum::<usize>() * 21 / 20 + PACK);
    let (mut at, mut picture, mut pack_number) = (0usize, 0usize, 0usize);
    let mut audio_at = vec![0usize; audio.len()];
    let mut pending: Vec<usize> = Vec::new();
    // The time the pictures packed in full cover (one picture each, in stream order); negative before the second one.
    let video_time = |picture: usize| -> f64 { picture as f64 * FRAME_90K as f64 / 90000.0 - FRAME_90K as f64 / 90000.0 - if picture < 2 { 1.0 } else { 0.0 } };
    let audio_left = |audio_at: &[usize]| audio.iter().zip(audio_at).any(|((_, data), at)| *at < data.len());
    while at < stream.len() || audio_left(&audio_at) || !pending.is_empty() {
        let first = pack_number == 0;
        let scr = (video_time(picture).max(0.0) * 90000.0) as u64;
        let mut pack = pack_header(&like.pack_header, scr);
        if first {
            pack.extend_from_slice(&like.system_header);
        }
        for slot in 0..4 {
            let mut room = if slot < 3 { BLOCK } else { BLOCK - 14 };
            if first && slot == 3 {
                room -= like.system_header.len();
            }
            let payload_room = room - PES_OVERHEAD;
            if pending.is_empty() && audio_left(&audio_at) {
                let audio_time = audio_at[0] as f64 / AUDIO_BYTES_PER_SECOND;
                if at >= stream.len() || audio_time < video_time(picture) {
                    pending = (0..audio.len()).collect();
                }
            }
            let next = if !pending.is_empty() {
                let which = pending.remove(0);
                let (id, data) = &audio[which];
                let start = audio_at[which].min(data.len());
                let chunk = &data[start..(start + payload_room - 4).min(data.len())];
                let pts = like.first_pts + (start as f64 / AUDIO_BYTES_PER_SECOND * 90000.0) as u64;
                audio_at[which] = start + chunk.len();
                packet(0xBD, &[id.as_slice(), chunk].concat(), Some(pts))
            } else if at < stream.len() {
                let chunk = &stream[at..(at + payload_room).min(stream.len())];
                let mut pts = None;
                while picture < pictures.len() && pictures[picture].0 < at + chunk.len() {
                    if pts.is_none() && pictures[picture].0 >= at {
                        pts = Some(pictures[picture].1);
                    }
                    picture += 1;
                }
                at += chunk.len();
                packet(0xE0, chunk, pts)
            } else {
                break;
            };
            let left = room - next.len();
            pack.extend_from_slice(&next);
            // A short last packet: a padding stream fills the slot (only at the end of the movie).
            if left >= 6 {
                pack.extend_from_slice(&[0, 0, 1, 0xBE]);
                pack.extend_from_slice(&((left - 6) as u16).to_be_bytes());
                pack.extend(std::iter::repeat(0xFF).take(left - 6));
            } else {
                pack.extend(std::iter::repeat(0xFF).take(left));
            }
        }
        out.extend_from_slice(&pack);
        pack_number += 1;
    }
    out.extend_from_slice(&[0, 0, 1, 0xB9]);
    out.resize(out.len().div_ceil(2048) * 2048, 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny elementary stream: a sequence header with its extension and display extension, a group, two pictures; then
    /// a repeated sequence header (as ffmpeg writes before each group) and one more picture.
    fn sample_stream() -> Vec<u8> {
        let mut es = Vec::new();
        es.extend_from_slice(&[0, 0, 1, 0xB3, 0x28, 0x01, 0xC0, 0x34, 0xFF, 0xFF, 0xE0, 0x18]);
        es.extend_from_slice(&[0, 0, 1, 0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00]);
        es.extend_from_slice(&[0, 0, 1, 0xB5, 0x2A, 0x02, 0x02, 0x02, 0x14, 0x00, 0x01, 0xC0]);
        es.extend_from_slice(&[0, 0, 1, 0xB8, 0x00, 0x08, 0x00, 0x00]);
        es.extend_from_slice(&[0, 0, 1, 0x00, 0x00, 0x0F, 0xFF, 0xF8]);
        es.extend(std::iter::repeat(0x55).take(9000));
        es.extend_from_slice(&[0, 0, 1, 0x00, 0x00, 0x57, 0xFF, 0xF8]);
        es.extend(std::iter::repeat(0x66).take(5000));
        es.extend_from_slice(&[0, 0, 1, 0xB3, 0x28, 0x01, 0xC0, 0x34, 0xFF, 0xFF, 0xE0, 0x18]);
        es.extend_from_slice(&[0, 0, 1, 0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00]);
        es.extend_from_slice(&[0, 0, 1, 0xB8, 0x00, 0x08, 0x40, 0x00]);
        es.extend_from_slice(&[0, 0, 1, 0x00, 0x00, 0x0F, 0xFF, 0xF8]);
        es.extend(std::iter::repeat(0x77).take(7000));
        es
    }

    fn like() -> VideoMovie {
        let mut system_header = vec![0, 0, 1, 0xBB, 0, 9];
        system_header.extend_from_slice(&[0x80, 0x00, 0x01, 0x04, 0xE1, 0xFF, 0xE0, 0xE0, 0xE8]);
        VideoMovie { stream: Vec::new(), pack_header: vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 0x01, 0x89, 0xC3, 0xF8], system_header, first_pts: 4255 }
    }

    #[test]
    fn sound_goes_out_in_pairs_and_reads_back_byte_for_byte() {
        let stream = tidy_video(&sample_stream());
        let left: Vec<u8> = (0..30_000u32).map(|i| (i % 251) as u8).collect();
        let right: Vec<u8> = (0..30_000u32).map(|i| (i % 241) as u8).collect();
        let audio = vec![(AUDIO_SUBSTREAMS[0], left.clone()), (AUDIO_SUBSTREAMS[1], right.clone())];
        let movie = mux(&stream, &audio, &like());
        assert_eq!(video_of(&movie).unwrap().stream, stream, "the pictures come back");
        assert_eq!(audio_of(&movie), audio, "both substreams come back byte for byte, in order");
        // The movie starts with video: the first packet after the headers is a video packet.
        let first = 14 + like().system_header.len();
        assert_eq!(movie[first..first + 4], [0, 0, 1, 0xE0]);
        assert!(audio_of(&mux_video(&stream, &like())).is_empty(), "a video movie has no sound");
    }

    #[test]
    fn tidy_keeps_one_sequence_header_and_marks_ntsc() {
        let tidy = tidy_video(&sample_stream());
        assert_eq!(start_codes(&tidy).iter().filter(|(_, code)| *code == 0xB3).count(), 1);
        assert_eq!(start_codes(&tidy).iter().filter(|(_, code)| *code == 0xB5).count(), 2, "the repeated extension goes too");
        assert_eq!(start_codes(&tidy).iter().filter(|(_, code)| *code == 0x00).count(), 3, "every picture stays");
        let display = start_codes(&tidy).into_iter().find(|(at, code)| *code == 0xB5 && tidy[at + 4] >> 4 == 2).unwrap().0;
        assert_eq!((tidy[display + 4] >> 1) & 7, 2, "video format NTSC");
    }

    #[test]
    fn a_muxed_movie_reads_back_to_the_same_stream_in_16_kib_packs() {
        let stream = tidy_video(&sample_stream());
        let movie = mux_video(&stream, &like());
        assert_eq!(movie.len() % 2048, 0);
        let back = video_of(&movie).unwrap();
        assert_eq!(back.stream, stream, "the elementary stream comes back byte for byte");
        assert_eq!(back.first_pts, 4255, "the first picture keeps the first PTS");
        assert_eq!(back.system_header, like().system_header);
        // Every pack but the end code is 16 KiB: the next pack header sits 16 KiB after the previous one.
        let packs: Vec<usize> = (0..movie.len() - 4).filter(|i| movie[*i..*i + 4] == [0, 0, 1, 0xBA]).collect();
        assert!(packs.windows(2).all(|pair| pair[1] - pair[0] == PACK));
        let pictures = pictures(&stream, 4255);
        assert_eq!(pictures.iter().map(|(_, pts)| *pts).collect::<Vec<_>>(), vec![4255, 4255 + 3003, 4255 + 2 * 3003]);
    }
}
