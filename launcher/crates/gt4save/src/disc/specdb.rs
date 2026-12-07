//! The game's spec database (`specdb/<name>/`): per table a label index (`.idi`) and rows (`.dbt`), plus the string
//! tables (`.sdb`) that text columns point into.
//!
//! A row set may be Huffman coded: each row is a symbol count and a bit stream. A byte-wide lookup gives the symbols
//! of codes up to 8 bits; longer codes are listed apart. The first decoded byte says how the row is built: as one of
//! the table's template rows, as the bytes that follow, or as a template with the bytes a bit mask marks replaced.

use std::collections::HashMap;

type Result<T> = std::result::Result<T, String>;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn i32_at(b: &[u8], at: usize) -> Option<i32> {
    u32_at(b, at).map(|v| v as i32)
}

/// A label index: every row's label and id, in the file's order.
pub fn labels(data: &[u8]) -> Result<Vec<(String, i32)>> {
    let damaged = || "a spec database label index is damaged".to_string();
    if data.get(..4) != Some(b"GTID") {
        return Err(damaged());
    }
    let count = u32_at(data, 4).ok_or_else(damaged)? as usize;
    let names = 0x10 + count * 8;
    (0..count)
        .map(|i| {
            let at = names + u32_at(data, 0x10 + i * 8).ok_or_else(damaged)? as usize;
            let id = i32_at(data, 0x14 + i * 8).ok_or_else(damaged)?;
            let len = u16::from_le_bytes(data.get(at..at + 2).ok_or_else(damaged)?.try_into().unwrap()) as usize;
            let bytes = data.get(at + 2..at + 2 + len).ok_or_else(damaged)?;
            let end = bytes.iter().position(|&b| b == 0).unwrap_or(len);
            Ok((String::from_utf8_lossy(&bytes[..end]).into_owned(), id))
        })
        .collect()
}

/// A string table.
pub fn strings(data: &[u8]) -> Result<Vec<String>> {
    let damaged = || "a spec database string table is damaged".to_string();
    if data.get(..4) != Some(b"GTST") {
        return Err(damaged());
    }
    let count = u32_at(data, 4).ok_or_else(damaged)? as usize;
    let base = 0x10 + count * 4;
    (0..count)
        .map(|i| {
            let at = base + u32_at(data, 0x10 + i * 4).ok_or_else(damaged)? as usize + 2;
            let rest = data.get(at..).ok_or_else(damaged)?;
            let end = rest.iter().position(|&b| b == 0).ok_or_else(damaged)?;
            let bytes = &rest[..end];
            Ok(match std::str::from_utf8(bytes) {
                Ok(text) => text.to_string(),
                Err(_) => bytes.iter().map(|&b| b as char).collect(),
            })
        })
        .collect()
}

/// A table's rows: (id, bytes) in the file's order. A row's position in this order is its index.
pub fn rows(data: &[u8]) -> Result<Vec<(i32, Vec<u8>)>> {
    let damaged = || "a spec database table is damaged".to_string();
    if data.get(..4) != Some(b"GTDB") {
        return Err(damaged());
    }
    let coded = u16::from_le_bytes(data[4..6].try_into().unwrap()) & 1 != 0;
    let count = u32_at(data, 8).ok_or_else(damaged)? as usize;
    let size = u32_at(data, 12).ok_or_else(damaged)? as usize;
    let codebook = 0x10 + count * 8;
    let entries = (0..count).map(|i| {
        let id = i32_at(data, 0x10 + i * 8).ok_or_else(damaged)?;
        let offset = u32_at(data, 0x14 + i * 8).ok_or_else(damaged)? as usize;
        Ok((id, offset))
    });
    if !coded {
        return entries
            .map(|e: Result<(i32, usize)>| {
                let (id, offset) = e?;
                let at = codebook + offset;
                Ok((id, data.get(at..at + size).ok_or_else(damaged)?.to_vec()))
            })
            .collect();
    }
    let decoder = Decoder::new(data, codebook, size).ok_or_else(damaged)?;
    entries
        .map(|e: Result<(i32, usize)>| {
            let (id, offset) = e?;
            Ok((id, decoder.row(decoder.rows + offset).ok_or_else(damaged)?))
        })
        .collect()
}

struct Decoder<'a> {
    data: &'a [u8],
    size: usize,
    /// For each byte value: (symbol, code length), length 0 when the code is longer than 8 bits.
    short: usize,
    /// (length, code) → symbol, for the codes longer than 8 bits.
    long: HashMap<(u8, u32), u8>,
    templates: usize,
    rows: usize,
}

impl<'a> Decoder<'a> {
    fn new(data: &'a [u8], codebook: usize, size: usize) -> Option<Self> {
        let long_count = u32_at(data, codebook + 4)? as usize;
        let mut long = HashMap::new();
        for i in 0..long_count {
            let at = codebook + 0x208 + i * 8;
            long.insert((*data.get(at)?, u32_at(data, at + 4)?), *data.get(at + 1)?);
        }
        let templates_info = codebook + i32_at(data, codebook)? as usize;
        let rows = templates_info + i32_at(data, templates_info)? as usize;
        Some(Decoder { data, size, short: codebook + 8, long, templates: templates_info + 8, rows })
    }

    fn template(&self, index: usize) -> Option<Vec<u8>> {
        let at = self.templates + index * self.size;
        Some(self.data.get(at..at + self.size)?.to_vec())
    }

    fn row(&self, at: usize) -> Option<Vec<u8>> {
        let symbols = *self.data.get(at)? as usize;
        let stream = at + 1;
        let mut bit = 0usize;
        let mut out = Vec::with_capacity(symbols);
        for _ in 0..symbols {
            let byte = stream + bit / 8;
            let mut word = [0u8; 4];
            for (i, w) in word.iter_mut().enumerate() {
                *w = self.data.get(byte + i).copied().unwrap_or(0);
            }
            let bits = u32::from_le_bytes(word) >> (bit % 8);
            let entry = self.short + (bits & 0xff) as usize * 2;
            let (symbol, length) = (*self.data.get(entry)?, *self.data.get(entry + 1)?);
            if length != 0 {
                out.push(symbol);
                bit += length as usize;
            } else {
                let (length, symbol) =
                    (9u8..32).find_map(|len| self.long.get(&(len, bits & ((1 << len) - 1))).map(|&s| (len, s)))?;
                out.push(symbol);
                bit += length as usize;
            }
        }
        let (&head, body) = out.split_first()?;
        let template = (head & 0x3f) as usize;
        match head >> 6 {
            0 => self.template(template),
            1 => Some(body.get(..self.size)?.to_vec()),
            2 => {
                let mut row = self.template(template)?;
                let mask_len = self.size.div_ceil(8);
                let mut next = 1 + mask_len;
                for (i, byte) in row.iter_mut().enumerate() {
                    if body.get(i / 8)? >> (i % 8) & 1 != 0 && next < out.len() {
                        *byte = out[next];
                        next += 1;
                    }
                }
                Some(row)
            }
            _ => None,
        }
    }
}
