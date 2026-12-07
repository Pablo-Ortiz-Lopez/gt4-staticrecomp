//! A save folder: the game data file (`<prefix><serial>GAMEDATA`) and `garage`, kept as their plain bytes. Reading
//! decodes fields at their offsets ([`crate::layout`]); editing writes only those bytes; saving encrypts the result again.
//! The cars stored in `garage` stay as they are (their own cipher is never undone), so they cannot be damaged.

use std::fs;
use std::path::{Path, PathBuf};

use crate::crypto::{self, Stream};
use crate::layout::{self, Layout};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveType {
    Gt4Eu,
    Gt4Us,
    Gt4Jp,
    Gt4Kr,
    Gt4oUs,
    Gt4oJp,
}

pub const ALL_TYPES: [SaveType; 6] =
    [SaveType::Gt4Eu, SaveType::Gt4Us, SaveType::Gt4Jp, SaveType::Gt4Kr, SaveType::Gt4oUs, SaveType::Gt4oJp];

impl SaveType {
    /// The name the editor's commands use for this kind of save.
    pub fn name(self) -> &'static str {
        match self {
            SaveType::Gt4Eu => "GT4_EU",
            SaveType::Gt4Us => "GT4_US",
            SaveType::Gt4Jp => "GT4_JP",
            SaveType::Gt4Kr => "GT4_KR",
            SaveType::Gt4oUs => "GT4O_US",
            SaveType::Gt4oJp => "GT4O_JP",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        ALL_TYPES.into_iter().find(|t| t.name() == name)
    }

    /// The game data file's name in the folder.
    pub fn game_data_name(self) -> &'static str {
        match self {
            SaveType::Gt4Eu => "BESCES-51719GAMEDATA",
            SaveType::Gt4Us => "BASCUS-97328GAMEDATA",
            SaveType::Gt4Jp => "BISCPS-17001GAMEDATA",
            SaveType::Gt4Kr => "BKSCKA-30001GAMEDATA",
            SaveType::Gt4oUs => "BASCUS-97436GAMEDATA",
            SaveType::Gt4oJp => "BIPAPX-90523GAMEDATA",
        }
    }

    /// GT4 Online (the US one is Spec II's base) has a longer save and its own key stream.
    pub fn online(self) -> bool {
        matches!(self, SaveType::Gt4oUs | SaveType::Gt4oJp)
    }

    pub fn stream(self) -> Stream {
        if self.online() { Stream::Online } else { Stream::Retail }
    }

    /// A garage car slot's size in `garage`.
    pub fn garage_car_size(self) -> usize {
        if self.online() { 0x540 } else { 0x500 }
    }

    /// The game zone and language the game expects for the type.
    pub fn zone_and_language(self) -> (i32, i32) {
        // GameZoneType: JP 1, US 2, UK 3, EU 4, KR 5. Locale: JP 0, US 1, GB 2, KR 8.
        match self {
            SaveType::Gt4Eu => (4, 2),
            SaveType::Gt4Us | SaveType::Gt4oUs => (2, 1),
            SaveType::Gt4Jp | SaveType::Gt4oJp => (1, 0),
            SaveType::Gt4Kr => (5, 8),
        }
    }
}

pub struct Save {
    pub kind: SaveType,
    pub layout: Layout,
    /// The plain game data.
    pub data: Vec<u8>,
    /// The key stream the game data file used (kept when writing).
    pub stream: Stream,
    /// The garage file with its 0x40-byte header decrypted; the car slots after it stay encrypted.
    pub garage: Vec<u8>,
}

pub type Result<T> = std::result::Result<T, String>;

impl Save {
    /// The type of the save in `folder`, from its game data file's name.
    pub fn detect(folder: &Path) -> Option<SaveType> {
        ALL_TYPES.into_iter().find(|t| folder.join(t.game_data_name()).is_file())
    }

    pub fn load(folder: &Path) -> Result<Save> {
        let kind = Save::detect(folder).ok_or("Main save file is missing from directory.")?;
        let read = |path: PathBuf| {
            fs::read(&path).map_err(|e| format!("{}: {e} (is another program, such as PCSX2, using it?)", path.display()))
        };
        let file = read(folder.join(kind.game_data_name()))?;
        let (data, stream) = crypto::decrypt_game_data(&file).ok_or("Failed to decrypt the GT4 save.")?;
        let layout = Layout::new(kind.online());
        if data.len() != layout.length {
            return Err(format!(
                "the game data is {:#x} bytes; a {} save has {:#x}",
                data.len(),
                kind.name(),
                layout.length
            ));
        }
        let garage_path = folder.join("garage");
        if !garage_path.is_file() {
            return Err("Garage file is missing from directory.".into());
        }
        let mut garage = read(garage_path)?;
        let expected = crypto::GARAGE_HEADER + layout::MAX_CARS * kind.garage_car_size();
        if garage.len() != expected {
            return Err(format!("the garage file is {} bytes; a {} save has {expected}", garage.len(), kind.name()));
        }
        let mut save = Save { kind, layout, data, stream, garage: Vec::new() };
        let key = save.garage_unique_id();
        crypto::decrypt_garage_header(&mut garage[..crypto::GARAGE_HEADER], key, stream);
        save.garage = garage;
        if save.garage_header_u32(0x38) != key {
            return Err("the garage does not belong to this save (its key does not match)".into());
        }
        Ok(save)
    }

    /// The two files as the game reads them. `salt` is the game data cipher's free word (the game draws it at random).
    pub fn files(&self, salt: u32) -> (Vec<u8>, Vec<u8>) {
        let game_data = crypto::encrypt_game_data(&self.data, self.stream, salt);
        let mut garage = self.garage.clone();
        crypto::encrypt_garage_header(&mut garage[..crypto::GARAGE_HEADER], self.stream);
        (game_data, garage)
    }

    // Plain little-endian access to the game data.

    pub fn u8(&self, at: usize) -> u8 {
        self.data[at]
    }
    pub fn i16(&self, at: usize) -> i16 {
        i16::from_le_bytes(self.data[at..at + 2].try_into().unwrap())
    }
    pub fn u16(&self, at: usize) -> u16 {
        u16::from_le_bytes(self.data[at..at + 2].try_into().unwrap())
    }
    pub fn i32(&self, at: usize) -> i32 {
        i32::from_le_bytes(self.data[at..at + 4].try_into().unwrap())
    }
    pub fn u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.data[at..at + 4].try_into().unwrap())
    }
    pub fn i64(&self, at: usize) -> i64 {
        i64::from_le_bytes(self.data[at..at + 8].try_into().unwrap())
    }
    pub fn u64(&self, at: usize) -> u64 {
        u64::from_le_bytes(self.data[at..at + 8].try_into().unwrap())
    }
    pub fn f32(&self, at: usize) -> f32 {
        f32::from_le_bytes(self.data[at..at + 4].try_into().unwrap())
    }
    pub fn put(&mut self, at: usize, bytes: &[u8]) {
        self.data[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// A zero-terminated string field (ASCII as stored).
    pub fn text(&self, at: usize, size: usize) -> String {
        let field = &self.data[at..at + size];
        let end = field.iter().position(|&b| b == 0).unwrap_or(size);
        field[..end].iter().map(|&b| b as char).collect()
    }

    fn garage_header_u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.garage[at..at + 4].try_into().unwrap())
    }

    // The fields.

    pub fn garage_unique_id(&self) -> u32 {
        self.u32(self.layout.garage_unique_id)
    }

    /// The money, kept in the garage header as two big-word-first halves.
    pub fn money(&self) -> u64 {
        u64::from(self.garage_header_u32(0)) << 32 | u64::from(self.garage_header_u32(4))
    }
    pub fn set_money(&mut self, money: u64) {
        self.garage[0..4].copy_from_slice(&((money >> 32) as u32).to_le_bytes());
        self.garage[4..8].copy_from_slice(&(money as u32).to_le_bytes());
    }

    pub fn user_name(&self) -> String {
        self.text(self.layout.user_name, layout::USER_NAME_LENGTH)
    }

    pub fn date_raw(&self) -> i32 {
        self.i32(self.layout.calendar_date)
    }

    pub fn garage_unit(&self, slot: usize) -> usize {
        self.layout.garage_units + slot * layout::GARAGE_UNIT_SIZE
    }
    pub fn slot_flags(&self, slot: usize) -> u64 {
        self.u64(self.garage_unit(slot) + 8)
    }
    pub fn slot_taken(&self, slot: usize) -> bool {
        self.slot_flags(slot) & 1 != 0
    }
    pub fn slot_code(&self, slot: usize) -> i32 {
        self.i32(self.garage_unit(slot))
    }
    pub fn car_count(&self) -> usize {
        (0..layout::MAX_CARS).filter(|&s| self.slot_taken(s)).count()
    }
    pub fn riding_car(&self) -> i32 {
        self.i32(self.layout.riding_car)
    }
    pub fn sheet(&self, index: usize) -> usize {
        self.layout.current_car + index * self.layout.sheet_size
    }

    pub fn race_record(&self, index: usize) -> usize {
        self.layout.race_records + index * 4
    }

    pub fn present_unlocked(&self, index: usize) -> bool {
        self.data[self.layout.presents + index / 8] >> (index % 8) & 1 != 0
    }
    pub fn used_car_soldout(&self, index: usize) -> bool {
        self.data[self.layout.used_car_bits + index / 8] >> (index % 8) & 1 != 0
    }
    pub fn set_bit(&mut self, at: usize, index: usize, on: bool) {
        let byte = &mut self.data[at + index / 8];
        if on {
            *byte |= 1 << (index % 8);
        } else {
            *byte &= !(1 << (index % 8));
        }
    }
}
