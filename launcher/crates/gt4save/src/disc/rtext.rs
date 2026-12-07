//! The game's text resources (`rtext.rt2`, "RT03"): pages of key → text, such as `EventName` (`am_sunday` → "Sunday
//! Cup") or `CourseName`. The header lists the pages (name, entry count, entries); each entry points to its key and text.

use std::collections::HashMap;

type Result<T> = std::result::Result<T, String>;

pub type Pages = HashMap<String, HashMap<String, String>>;

pub fn pages(data: &[u8]) -> Result<Pages> {
    let damaged = || "a game text file is damaged".to_string();
    if data.get(..4) != Some(b"RT03") {
        return Err(damaged());
    }
    let u32_at = |at: usize| -> Result<usize> {
        Ok(u32::from_le_bytes(data.get(at..at + 4).ok_or_else(damaged)?.try_into().unwrap()) as usize)
    };
    let text_at = |at: usize| -> Result<String> {
        let rest = data.get(at..).ok_or_else(damaged)?;
        let end = rest.iter().position(|&b| b == 0).ok_or_else(damaged)?;
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    };
    let count = u32_at(12)?;
    let mut out = Pages::new();
    for i in 0..count {
        let at = 16 + i * 16;
        let (name, entries, table) = (text_at(u32_at(at)?)?, u32_at(at + 4)?, u32_at(at + 8)?);
        let mut page = HashMap::new();
        for j in 0..entries {
            page.insert(text_at(u32_at(table + j * 8)?)?, text_at(u32_at(table + j * 8 + 4)?)?.trim().to_string());
        }
        out.insert(name, page);
    }
    Ok(out)
}
