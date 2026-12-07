//! The save ciphers, as the game's own executable runs them: the cipher of the game data file and the one of the garage
//! file's header.
//!
//! Addresses are in GT4's US executable (SCUS_973.28) unless they say Spec II's (SCUS_974.36). The game does its float
//! steps on the PS2's FPU, which truncates instead of rounding; every place where that matters says how it is matched.

/// The game's random generator, a Mersenne Twister (MT19937): seeded at 0x00579420, drawn at 0x005794C0.
pub struct MtRandom {
    state: [u32; 624],
    index: usize,
}

impl MtRandom {
    pub fn new(seed: u32) -> Self {
        let mut state = [0u32; 624];
        state[0] = seed;
        for i in 1..624 {
            let previous = state[i - 1];
            state[i] = 0x6c07_8965u32.wrapping_mul(previous ^ previous >> 30).wrapping_add(i as u32);
        }
        Self { state, index: 624 }
    }

    pub fn next_u32(&mut self) -> u32 {
        if self.index == 624 {
            self.refill();
        }
        let mut y = self.state[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= y << 7 & 0x9d2c_5680;
        y ^= y << 15 & 0xefc6_0000;
        y ^ y >> 18
    }

    /// A draw in 0..1 (0x00579548): the word converted to a single, which truncates it to its top 24 significant bits,
    /// times 2^-32. Returned as a double, where it is exact.
    fn next_unit(&mut self) -> f64 {
        let word = self.next_u32();
        let dropped = word.checked_ilog2().map_or(0, |top| top.saturating_sub(23));
        f64::from(word >> dropped << dropped) / 4_294_967_296.0
    }

    fn refill(&mut self) {
        for k in 0..624 {
            let y = self.state[k] & 0x8000_0000 | self.state[(k + 1) % 624] & 0x7fff_ffff;
            let twist = if y & 1 == 0 { 0 } else { 0x9908_b0df };
            self.state[k] = self.state[(k + 397) % 624] ^ y >> 1 ^ twist;
        }
        self.index = 0;
    }
}

/// The game's checksum (0x00572C90): CRC-32 with the reflected polynomial 0xEDB88320.
pub fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |mut crc, &byte| {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = crc >> 1 ^ if crc & 1 == 0 { 0 } else { 0xedb8_8320 };
        }
        crc
    })
}

/// Which key step a file uses: GT4's, or GT4 Online's (Spec II).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Retail,
    Online,
}

/// The key step: moves `state` on and returns the key word for it. Both games move the state the same way
/// (`17·v + 17`); GT4 returns `v ^ rotl(v, 16)` (0x00579330), Spec II first reverses the bits of each byte of `v` in place
/// (a 256-byte table) and mixes it again (0x0052E318 in SCUS_974.36).
pub fn key_step(state: &mut u32, stream: Stream) -> u32 {
    let v = state.wrapping_mul(17).wrapping_add(17);
    *state = v;
    match stream {
        Stream::Retail => v ^ v.rotate_left(16),
        Stream::Online => {
            let w = v.reverse_bits().swap_bytes();
            w ^ w.wrapping_mul(257).wrapping_add(257).rotate_left(16)
        }
    }
}

/// The two places the game data file swaps its head words with, as the singles its callers pass (0x001CE1B8): about
/// 0.13579 for the inner swap and 0.65486 for the outer one. They are one unit in the last place below the singles
/// nearest those decimals.
const INNER_PLACE: f32 = f32::from_bits(0x3e0b_0c88);
const OUTER_PLACE: f32 = f32::from_bits(0x3f27_a4e7);

/// Swaps the first four bytes of `data` with the four at `place · (len - 4)` (0x001D4CA8). The game multiplies in
/// single precision, truncating, and truncates to an integer; for any length under 2^24 that is the floor of the exact
/// product, which a double holds.
fn swap_head(data: &mut [u8], place: f32) {
    let at = (f64::from(place) * (data.len() - 4) as f64) as usize;
    for i in 0..4 {
        data.swap(i, at + i);
    }
}

fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn put_u32(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// The header of the packed save inside the file (written at 0x0043AB48, checked at 0x0043AA68): this magic, the length
/// negated, the CRC of the save, and a zero word.
const PACK_MAGIC: u32 = 0xff60_bad3;
const PACK_HEADER: usize = 0x10;

/// The game data file's two head words, unswapped: the free word the game drew for it, and the CRC of the rest.
fn head_words(file: &[u8]) -> (Vec<u8>, u32, u32) {
    let mut buffer = file.to_vec();
    swap_head(&mut buffer, OUTER_PLACE);
    swap_head(&mut buffer[4..], INNER_PLACE);
    let (salt, check) = (u32_at(&buffer, 0), u32_at(&buffer, 4));
    (buffer, salt, check)
}

/// The word stream over the file after its head words. The game encrypts each word as `(w ^ draw) - key` (0x005D2680),
/// the generator seeded with `check + salt` and the key state starting at `check ^ salt`; a tail shorter than a word goes
/// byte by byte the same way.
fn run_stream(data: &mut [u8], salt: u32, check: u32, stream: Stream, encrypt: bool) {
    let mut random = MtRandom::new(check.wrapping_add(salt));
    let mut state = check ^ salt;
    let mut step = |value: u32| {
        let (draw, key) = (random.next_u32(), key_step(&mut state, stream));
        if encrypt { (value ^ draw).wrapping_sub(key) } else { value.wrapping_add(key) ^ draw }
    };
    let mut words = data.chunks_exact_mut(4);
    for word in &mut words {
        let value = step(u32::from_le_bytes((&*word).try_into().unwrap()));
        word.copy_from_slice(&value.to_le_bytes());
    }
    for byte in words.into_remainder() {
        *byte = step(u32::from(*byte)) as u8;
    }
}

/// The game data file decrypted (0x001D4E60): its plain save bytes and the key step it used. None if neither step gives
/// a valid file (the file's CRC, the pack header and the save's CRC must all match).
pub fn decrypt_game_data(file: &[u8]) -> Option<(Vec<u8>, Stream)> {
    if file.len() < 8 + PACK_HEADER {
        return None;
    }
    for stream in [Stream::Retail, Stream::Online] {
        let (mut buffer, salt, check) = head_words(file);
        run_stream(&mut buffer[8..], salt, check, stream, false);
        let pack = &buffer[8..];
        if crc32(pack) != check || u32_at(pack, 0) != PACK_MAGIC {
            continue;
        }
        let length = u32_at(pack, 4).wrapping_neg() as usize;
        let Some(plain) = pack.get(PACK_HEADER..PACK_HEADER.saturating_add(length)) else { continue };
        if crc32(plain) == u32_at(pack, 8) {
            return Some((plain.to_vec(), stream));
        }
    }
    None
}

/// The free word a game data file was made with (see [`encrypt_game_data`]): with it the file is made again byte for
/// byte.
pub fn game_data_salt(file: &[u8]) -> Option<u32> {
    (file.len() >= 8).then(|| head_words(file).1)
}

/// The game data file for plain save bytes (0x001D4D10): the pack header and the save, padded to a multiple of 0x40,
/// behind the free word `salt` and the CRC, then the stream and the two head swaps. The game draws `salt` at random; any
/// value decrypts the same.
pub fn encrypt_game_data(plain: &[u8], stream: Stream, salt: u32) -> Vec<u8> {
    let mut buffer = vec![0u8; (8 + PACK_HEADER + plain.len()).div_ceil(0x40) * 0x40];
    put_u32(&mut buffer, 8, PACK_MAGIC);
    put_u32(&mut buffer, 12, (plain.len() as u32).wrapping_neg());
    put_u32(&mut buffer, 16, crc32(plain));
    buffer[8 + PACK_HEADER..][..plain.len()].copy_from_slice(plain);

    let check = crc32(&buffer[8..]);
    put_u32(&mut buffer, 0, salt);
    put_u32(&mut buffer, 4, check);
    run_stream(&mut buffer[8..], salt, check, stream, true);
    swap_head(&mut buffer[4..], INNER_PLACE);
    swap_head(&mut buffer, OUTER_PLACE);
    buffer
}

/// Swaps bit `a` and bit `b` of `data`, bit n being bit n % 8 of byte n / 8 (0x001D4AC8).
fn swap_bit(data: &mut [u8], a: usize, b: usize) {
    let (bit_a, bit_b) = (data[a / 8] >> (a % 8) & 1, data[b / 8] >> (b % 8) & 1);
    data[a / 8] = data[a / 8] & !(1 << (a % 8)) | bit_b << (a % 8);
    data[b / 8] = data[b / 8] & !(1 << (b % 8)) | bit_a << (b % 8);
}

/// The partner of each bit the shuffle visits, from the last bit down to bit 1: a draw times `bit + 1`, truncated. The
/// game multiplies in single precision, truncating; the floor of the exact product, which a double holds, is the same.
fn shuffle_partners(bits: usize, random: &mut MtRandom) -> Vec<(usize, usize)> {
    (1..bits).rev().map(|bit| (bit, (random.next_unit() * (bit + 1) as f64) as usize)).collect()
}

/// The game's bit shuffle of a whole buffer (0x001D4B78, looping at 0x005D2818).
pub fn shuffle_bits(data: &mut [u8], random: &mut MtRandom) {
    for (bit, partner) in shuffle_partners(data.len() * 8, random) {
        swap_bit(data, bit, partner);
    }
}

/// Undoes [`shuffle_bits`] for a generator seeded the same (0x001D4BA0, looping at 0x005D2900): the same swaps, last
/// first.
pub fn unshuffle_bits(data: &mut [u8], random: &mut MtRandom) {
    for (bit, partner) in shuffle_partners(data.len() * 8, random).into_iter().rev() {
        swap_bit(data, bit, partner);
    }
}

pub const GARAGE_HEADER: usize = 0x40;

/// Decrypts the garage file's 0x40-byte header in place (0x001CB9B8); `key` is the garage's id from the game data. Two
/// key steps from `key`: the second seeds the bit unshuffle of the whole header, the first unmasks its last word; then
/// the first 0x3C bytes take off the low byte of each draw of a generator seeded with `key` plus that last word.
pub fn decrypt_garage_header(header: &mut [u8], key: u32, stream: Stream) {
    let mut state = key;
    let first = key_step(&mut state, stream);
    let second = key_step(&mut state, stream);
    unshuffle_bits(header, &mut MtRandom::new(second));
    let last = u32_at(header, 0x3c) ^ first;
    put_u32(header, 0x3c, last);
    let mut random = MtRandom::new(key.wrapping_add(last));
    for byte in &mut header[..0x3c] {
        *byte ^= random.next_u32() as u8;
    }
}

/// Encrypts a garage header in place (0x001CB900), the reverse of [`decrypt_garage_header`]; the key is the header's own
/// word at 0x38, the garage's id.
pub fn encrypt_garage_header(header: &mut [u8], stream: Stream) {
    let key = u32_at(header, 0x38);
    let mut random = MtRandom::new(key.wrapping_add(u32_at(header, 0x3c)));
    for byte in &mut header[..0x3c] {
        *byte ^= random.next_u32() as u8;
    }
    let mut state = key;
    let first = key_step(&mut state, stream);
    let second = key_step(&mut state, stream);
    put_u32(header, 0x3c, u32_at(header, 0x3c) ^ first);
    shuffle_bits(header, &mut MtRandom::new(second));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generator_is_mt19937() {
        // MT19937's well-known first output for the seed 5489.
        assert_eq!(MtRandom::new(5489).next_u32(), 3_499_211_612);
    }

    #[test]
    fn the_checksum_is_crc32() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn a_draw_keeps_24_significant_bits() {
        let mut random = MtRandom::new(1);
        for _ in 0..10_000 {
            let unit = random.next_unit();
            assert!((0.0..1.0).contains(&unit));
            assert_eq!(unit, f64::from(unit as f32));
        }
    }

    #[test]
    fn game_data_round_trips_with_both_steps() {
        let plain: Vec<u8> = (0..1001u32).map(|i| (i * 7) as u8).collect();
        for stream in [Stream::Retail, Stream::Online] {
            let file = encrypt_game_data(&plain, stream, 0x1234_5678);
            assert_eq!(file.len() % 0x40, 0);
            assert_eq!(game_data_salt(&file), Some(0x1234_5678));
            assert_eq!(decrypt_game_data(&file), Some((plain.clone(), stream)));
        }
    }

    #[test]
    fn the_bit_shuffle_undoes_itself() {
        let original: Vec<u8> = (0..0x40u8).map(|i| i.wrapping_mul(37)).collect();
        let mut data = original.clone();
        shuffle_bits(&mut data, &mut MtRandom::new(99));
        assert_ne!(data, original);
        unshuffle_bits(&mut data, &mut MtRandom::new(99));
        assert_eq!(data, original);
    }

    #[test]
    fn garage_headers_round_trip_with_both_steps() {
        let original: Vec<u8> = (0..0x40u8).map(|i| i.wrapping_mul(91) ^ 0x5a).collect();
        let key = u32_at(&original, 0x38);
        for stream in [Stream::Retail, Stream::Online] {
            let mut header = original.clone();
            encrypt_garage_header(&mut header, stream);
            assert_ne!(header, original);
            decrypt_garage_header(&mut header, key, stream);
            assert_eq!(header, original);
        }
    }
}
