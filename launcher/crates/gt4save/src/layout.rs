//! Where each field lies in the plain game data, for retail GT4 and for GT4 Online (Spec II).
//!
//! The offsets come from walking the format block by block in the order the game reads it, checked against real saves of
//! each kind, so a field the editor does not know is never touched: an edit writes only the bytes of the fields it
//! changes.

/// One option: its name (as the editor lists it), where it is, and how it is stored.
#[derive(Clone, Copy, Debug)]
pub struct OptionField {
    pub name: &'static str,
    pub at: Option<usize>,
    pub kind: OptionKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionKind {
    /// i32.
    Int,
    /// A byte, 0 or not.
    Bool8,
    /// An i32, 0 or not.
    Bool32,
    /// An enum stored in a byte.
    Enum8(&'static [&'static str]),
    /// An enum stored in an i32.
    Enum32(&'static [&'static str]),
}

/// One field of a car setting sheet.
#[derive(Clone, Copy, Debug)]
pub struct SheetField {
    pub name: &'static str,
    /// From the sheet's start.
    pub at: usize,
    pub kind: SheetKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SheetKind {
    /// A database code: i32 code then i32 table id; the editor shows and edits the code.
    Code,
    U8,
    U16,
    I16,
}

#[derive(Debug)]
pub struct Layout {
    pub online: bool,
    pub user_name: usize,
    pub total_prize_money: usize,
    pub total_prize_cars: usize,
    pub aspec_distance: usize,
    pub bspec_distance: usize,
    pub withdrawn_gt3: usize,
    pub withdrawn_gt4p: usize,
    pub calendar_date: usize,
    /// GarageScratch: 1000 units of 32 bytes.
    pub garage_units: usize,
    pub riding_car: usize,
    pub garage_unique_id: usize,
    pub current_car: usize,
    pub sheet_size: usize,
    pub car_status: usize,
    pub race_records: usize,
    pub presents: usize,
    pub used_car_bits: usize,
    pub used_car_week: usize,
    pub options: Vec<OptionField>,
    pub game_zone: usize,
    pub language: usize,
    /// GT4 Online's server address (64 bytes) and port.
    pub entrance_addr: Option<usize>,
    /// The options block's size field and the size it holds (GT4 Online's block is longer).
    pub option_size: usize,
    pub option_size_value: u32,
    pub spans: Vec<Span>,
    pub length: usize,
}

pub const ENTRANCE_ADDR_SIZE: usize = 64;

pub const USER_NAME_LENGTH: usize = 32;
pub const MAX_CARS: usize = 1000;
pub const GARAGE_UNIT_SIZE: usize = 32;
pub const RACE_RECORDS: usize = 768;
pub const CALENDAR_DAYS: usize = 2922;
pub const PRESENT_BYTES: usize = 0x74;
/// The courses given by week have their bits from here (the game's `present.setByTime`).
pub const PRESENT_COURSE_START: usize = 868;
pub const USED_CAR_BYTES: usize = 0x20;
pub const SHEETS: usize = 3;
/// A car setting sheet's size; GT4 Online adds 0x18 bytes after it.
pub const SHEET_SIZE: usize = 0x178;

/// A stretch of the game data in walk order. Retail and online saves have the same stretches in the same order, except
/// the online-only ones; padding is a stretch too (its length may differ between the two).
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub at: usize,
    pub len: usize,
    pub online_only: bool,
}

struct Walk {
    at: usize,
    online: bool,
    spans: Vec<Span>,
}

impl Walk {
    fn take(&mut self, size: usize) -> usize {
        let at = self.at;
        self.spans.push(Span { at, len: size, online_only: false });
        self.at += size;
        at
    }
    /// A stretch only GT4 Online saves have: taken there, absent from retail saves.
    fn extra(&mut self, size: usize) -> Option<usize> {
        if !self.online {
            return None;
        }
        let at = self.at;
        self.spans.push(Span { at, len: size, online_only: true });
        self.at += size;
        Some(at)
    }
    fn align(&mut self) {
        let at = self.at;
        self.at = self.at.div_ceil(0x10) * 0x10;
        self.spans.push(Span { at, len: self.at - at, online_only: false });
    }
}

const LOCALE: &[&str] = &["JP", "US", "GB", "FR", "DE", "IT", "ES", "PT", "KR", "CN", "TW", "DB"];
const UNIT_VELOCITY: &[&str] = &["KMPH", "MPH"];
const UNIT_POWER: &[&str] = &["PS", "HP", "BHP", "CH", "KW", "CV", "PF"];
const UNIT_TORQUE: &[&str] = &["KGFM", "FTLB", "NM"];
const DTV: &[&str] = &["normal", "_480p", "_1080i", "_480i_frame"];
const SOUND: &[&str] = &["MONOPHONIC", "STEREO", "PROLOGIC2"];
const AUTOMATIC_GEAR: &[&str] = &["MT", "AT"];
const DIFFICULTY: &[&str] = &["EASY", "NORMAL", "HARD", "SUPER"];
const PROFESSIONAL: &[&str] = &["control_NORMAL", "PRO", "SEMIPRO"];
const PENALTY: &[&str] = &["NONE", "SPEED_LIMITATION", "PASSING_PITLANE"];
const VIEW: &[&str] = &["SUBJECTIVE", "BONNET", "OVERLOOK"];
const PHOTO_QUALITY: &[&str] = &["STANDARD", "FINE", "SUPER_FINE"];
const PHOTO_ASPECT: &[&str] = &["_4x3", "_16x9", "_3x2", "_1x1"];
const SHUTTER: &[&str] = &[
    "TYPE_A", "TYPE_B", "TYPE_C", "TYPE_D", "TYPE_E", "TYPE_F", "TYPE_G", "TYPE_H", "TYPE_I", "TYPE_J", "TYPE_K", "TYPE_L",
    "TYPE_M", "TYPE_N", "TYPE_O", "TYPE_P", "TYPE_Q", "TYPE_R", "TYPE_S",
];
const REPLAY_MODE: &[&str] = &["NORMAL", "DIVE"];
const MACHINE_ROLE: &[&str] = &["normal", "scoreboard", "submonitor"];

/// The race record's event type and result names (4-bit fields).
pub const EVENT_TYPE: &[&str] = &["None", "License", "Event", "Mission"];
pub const RESULT: &[&str] = &[
    "_1", "_2", "_3", "_4", "_5", "_6", "_7", "_8", "abandon", "gold", "silver", "bronze", "red", "failed", "view", "none",
];
pub const GAME_ZONE: &[&str] = &["UNDEF", "JP", "US", "UK", "EU", "KR", "CN"];

/// The option names in the order the editor lists them (the order of the old editor's JSON), with their kinds.
const OPTION_ORDER: &[(&str, OptionKind)] = {
    use OptionKind::*;
    &[
        ("language", Enum32(LOCALE)),
        ("wide_mode", Bool8),
        ("unit_velocity", Enum8(UNIT_VELOCITY)),
        ("unit_power", Enum8(UNIT_POWER)),
        ("unit_torque", Enum8(UNIT_TORQUE)),
        ("race_display_mode", Enum32(DTV)),
        ("screen_adjust_h", Int),
        ("screen_adjust_v", Int),
        ("sharpness", Int),
        ("unk1", Int),
        ("unk2", Int),
        ("unk3", Int),
        ("menu_bgm", Int),
        ("menu_bgm_volume", Int),
        ("menu_se", Int),
        ("menu_se_volume", Int),
        ("race_bgm", Int),
        ("race_bgm_volume", Int),
        ("race_se", Int),
        ("race_se_volume", Int),
        ("replay_bgm", Int),
        ("replay_bgm_volume", Int),
        ("replay_se", Int),
        ("replay_se_volume", Int),
        ("slide_bgm_volume", Int),
        ("sound_type", Enum32(SOUND)),
        ("narration", Bool32),
        ("enableAC3", Bool32),
        ("auto_save", Bool32),
        ("race_laps", Int),
        ("tire_damage", Int),
        ("automatic_gear", Enum32(AUTOMATIC_GEAR)),
        ("automatic_ghost", Int),
        ("assist_asm", Int),
        ("assist_tcs", Int),
        ("difficulty", Enum32(DIFFICULTY)),
        ("professional_control_1p", Enum32(PROFESSIONAL)),
        ("professional_control_2p", Enum32(PROFESSIONAL)),
        ("penalty_type", Enum32(PENALTY)),
        ("limit_favorite_car_only", Int),
        ("limit_favorite_course_only", Int),
        ("limit_enemies_to_favorite_car_only", Int),
        ("view_type", Enum32(VIEW)),
        ("view_type_2p", Enum32(VIEW)),
        ("strict_judgment", Int),
        ("display_license_bestline", Int),
        ("split_race_laps", Int),
        ("split_tire_damage", Int),
        ("split_handicap", Int),
        ("split_boost_level", Int),
        ("photo_quality", Enum32(PHOTO_QUALITY)),
        ("photo_manual_focus", Int),
        ("photo_aspect", Enum32(PHOTO_ASPECT)),
        ("photo_shutter", Enum32(SHUTTER)),
        ("photo_professional", Int),
        ("photo_saturation", Int),
        ("photo_save_slot", Int),
        ("photo_save_method", Int),
        ("steering_assist_1p", Int),
        ("steering_assist_2p", Int),
        ("active_steering_1p", Int),
        ("active_steering_2p", Int),
        ("replay_mode", Enum32(REPLAY_MODE)),
        ("replay_display_enable_flags", Int),
        ("replay_2p_split", Int),
        ("replay_memory_card_slot", Int),
        ("unk", Int),
        ("timeout_count_to_autodemo", Int),
        ("timeout_count_to_topmenu", Int),
        ("machine_role", Enum32(MACHINE_ROLE)),
        ("special_arcade_tuner", Int),
        ("arcade_skip_to_favorite", Int),
        ("opening_after_autoload", Int),
        ("can_watch_ending", Int),
        ("demo_movie_interval", Int),
        ("album_slide_effect", Int),
        ("album_slide_play_time", Int),
        ("album_memory_card_slot", Int),
        ("ustorage_photo_quality", Int),
        ("album_slide_transition_time", Int),
        ("entrance_port", Int),
        ("use_upnp", Int),
        ("udp_bind_port_setting", Int),
        ("udp_bind_port", Int),
    ]
};

/// The sheet fields in the editor's order (the order of the old editor's JSON) with their kinds.
const SHEET_ORDER: &[(&str, SheetKind)] = {
    use SheetKind::*;
    &[
        ("CarCode", Code), ("TunedCarCode", Code), ("Variation", Code), ("VariationOrder", U8),
        ("Brake", Code), ("BrakeController", Code), ("Chassis", Code), ("Engine", Code), ("Drivetrain", Code),
        ("Gear", Code), ("Suspension", Code), ("LSD", Code), ("FrontTire", Code), ("RearTire", Code), ("Steer", Code),
        ("Lightweight", Code), ("RacingModify", Code), ("Portpolish", Code), ("EngineBalance", Code),
        ("Displacement", Code), ("Computer", Code), ("Natune", Code), ("TurbineKit", Code), ("Flywheel", Code),
        ("Clutch", Code), ("PropellerShaft", Code), ("Muffler", Code), ("Intercooler", Code), ("ASCC", Code),
        ("TCSC", Code), ("Wheel", Code), ("NOS", Code), ("Wing", Code), ("SuperCharger", Code),
        ("GearReverse", U16), ("GearRatio1", U16), ("GearRatio2", U16), ("GearRatio3", U16), ("GearRatio4", U16),
        ("GearRatio5", U16), ("GearRatio6", U16), ("GearRatio7", U16), ("GearRatio8", U16), ("GearRatio9", U16),
        ("GearRatio10", U16), ("GearRatio11", U16), ("FinalGearRatio", U16), ("MaxSpeed", U16),
        ("LastFinalGearRatio", U16), ("Param4WD", U8), ("ABSLevelF", U8), ("ABSLevelR", U8), ("SettingClF", U8),
        ("SettingClR", U8), ("Turbo_Boost1", U8), ("Turbo_PeakRPM1", U8), ("Turbo_Response1", U8),
        ("Turbo_Boost2", U8), ("Turbo_PeakRPM2", U8), ("Turbo_Response2", U8), ("Susp_FrontCamber", U8),
        ("Susp_RearCamber", U8), ("field_138", U8), ("Susp_RideHeightF", I16), ("Susp_RideHeightR", I16),
        ("Susp_FrontToe", U8), ("Susp_RearToe", U8), ("Susp_FrontSpringRate", U8), ("Susp_RearSpringRate", U8),
        ("leverRatioF", U8), ("leverRatioR", U8), ("Susp_FrontDamperF1B", U8), ("Susp_FrontDamperF2B", U8),
        ("Susp_FrontDamperF1R", U8), ("Susp_FrontDamperF2R", U8), ("Susp_RearDamperF1B", U8),
        ("Susp_RearDamperF2B", U8), ("Susp_RearDamperF1R", U8), ("Susp_RearDamperF2R", U8),
        ("Susp_FrontStabilizer", U8), ("Susp_RearStabilizer", U8), ("LSDParam_FrontTorque", U8),
        ("LSDParam_RearTorque", U8), ("LSDParam_FrontAccel", U8), ("LSDParam_RearAccel", U8),
        ("LSDParam_FrontDecel", U8), ("LSDParam_RearDecel", U8), ("TCSC_Value", U8), ("ASCC_VSC1", U8),
        ("ASCC_VSC2", U8), ("ASCC_VUC1", U8), ("ASCC_VUC2", U8), ("BallastWeight", U8), ("BallastPosition", U8),
        ("unk1", U8), ("unk2", U8), ("unk3", U8), ("unk4", U8), ("unk5", U8), ("WeightMultiplier", U8),
        ("PowerMultiplier", U8), ("UnkTunedCarValue", U16), ("IsStrange", U8), ("NOSTorqueVolume", U8),
        ("TireSize_StiffnessCategory", U8), ("byte163", U8), ("Gear_WeightRoller", U8),
        ("Susp_FrontPreLoadLevel", U8), ("Susp_RearPreLoadLevel", U8), ("Susp_FrontSpringRateLevel", U8),
        ("Susp_RearSpringRateLevel", U8), ("byte169", U8),
    ]
};

fn kind_size(kind: SheetKind) -> usize {
    match kind {
        SheetKind::Code => 8,
        SheetKind::U8 => 1,
        SheetKind::U16 | SheetKind::I16 => 2,
    }
}

/// The sheet fields with their offsets: in order, except 7 empty bytes after VariationOrder.
pub fn sheet_fields() -> Vec<SheetField> {
    let mut at = 0;
    let mut fields = Vec::new();
    for &(name, kind) in SHEET_ORDER {
        fields.push(SheetField { name, at, kind });
        at += kind_size(kind);
        if name == "VariationOrder" {
            at += 7;
        }
    }
    fields
}

impl Layout {
    pub fn new(online: bool) -> Self {
        let mut w = Walk { at: 0, online, spans: Vec::new() };
        // UserProfileGT4.
        let user_name = w.take(USER_NAME_LENGTH);
        w.take(8 + 16); // password, last entry name
        w.take(8); // score
        let total_prize_money = w.take(8);
        let total_prize_cars = w.take(4);
        w.take(7 * 4); // rank counts
        let aspec_distance = w.take(8);
        let bspec_distance = w.take(8);
        let withdrawn_gt3 = w.take(4);
        let withdrawn_gt4p = w.take(4);
        w.take(4 + 0x10); // met type, reserved
        w.extra(0x40);
        w.take(0x180); // B-spec data
        w.align();
        // Calendar: day count, one 16-byte event per day, the packed date.
        w.take(4 + CALENDAR_DAYS * 16);
        let calendar_date = w.take(4);
        w.align();
        // GarageScratch.
        let garage_units = w.take(MAX_CARS * GARAGE_UNIT_SIZE);
        let riding_car = w.take(4);
        let garage_unique_id = w.take(4);
        w.take(0x14);
        let sheet_size = SHEET_SIZE + if online { 0x18 } else { 0 };
        let current_car = w.at;
        for _ in 0..SHEETS {
            w.take(SHEET_SIZE);
            w.extra(0x18);
        }
        w.take(0x20 + 4 + 0x0c);
        let car_status = w.take(0x20);
        w.align();
        let race_records = w.take(RACE_RECORDS * 4);
        w.align();
        // Course records (128, then 4) and license records (125): fixed-size units.
        for count in [128, 4] {
            w.take(count * 568);
            w.align();
        }
        w.take(125 * 504);
        w.align();
        // Available cars and courses, favourite courses and cars.
        w.take((1024 + 128) * 8 + 1);
        w.align();
        for _ in 0..2 {
            w.take(8 + 32 * 8);
            w.align();
        }
        let presents = w.take(PRESENT_BYTES);
        w.align();
        w.take(0x88); // championship
        w.align();
        let used_car_bits = w.take(USED_CAR_BYTES);
        let used_car_week = w.take(4);
        w.align();

        // The options block.
        let mut at: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        let option_size = w.take(4);
        let mut put = |w: &mut Walk, name: &'static str, size: usize| {
            at.insert(name, w.take(size));
        };
        put(&mut w, "language", 4);
        for name in ["unit_velocity", "unit_power", "unit_torque", "wide_mode"] {
            put(&mut w, name, 1);
        }
        for name in ["race_display_mode", "screen_adjust_h", "screen_adjust_v", "sharpness"] {
            put(&mut w, name, 4);
        }
        w.take(11 * 4); // monitor size
        for name in [
            "unk1", "unk2", "unk3", "menu_bgm", "menu_bgm_volume", "menu_se", "menu_se_volume", "race_bgm",
            "race_bgm_volume", "race_se", "race_se_volume", "replay_bgm", "replay_bgm_volume", "replay_se",
            "replay_se_volume", "slide_bgm_volume",
        ] {
            put(&mut w, name, 4);
        }
        w.take(2 * (16 + 128 * 16)); // BGM and slide playlists
        for name in [
            "sound_type", "narration", "enableAC3", "auto_save", "race_laps", "tire_damage", "automatic_gear",
            "automatic_ghost", "assist_asm", "assist_tcs", "difficulty", "professional_control_1p",
            "professional_control_2p", "penalty_type", "limit_favorite_car_only", "limit_favorite_course_only",
            "limit_enemies_to_favorite_car_only", "view_type", "view_type_2p",
        ] {
            put(&mut w, name, 4);
        }
        // GT4 Online only: strict_judgment, display_license_bestline.
        let online_options = w.extra(8);
        for name in [
            "split_race_laps", "split_tire_damage", "split_handicap", "split_boost_level", "photo_quality",
            "photo_manual_focus", "photo_aspect", "photo_shutter", "photo_professional", "photo_saturation",
            "photo_save_slot", "photo_save_method", "steering_assist_1p", "steering_assist_2p", "active_steering_1p",
            "active_steering_2p", "replay_mode", "replay_display_enable_flags", "replay_2p_split",
            "replay_memory_card_slot", "unk", "timeout_count_to_autodemo", "timeout_count_to_topmenu", "machine_role",
            "special_arcade_tuner", "arcade_skip_to_favorite", "opening_after_autoload", "can_watch_ending",
            "demo_movie_interval", "album_slide_effect", "album_slide_play_time", "album_memory_card_slot",
            "ustorage_photo_quality", "album_slide_transition_time",
        ] {
            put(&mut w, name, 4);
        }
        w.take(2 * 16); // race and replay colour correction
        // GT4 Online only: entrance address, port, UPnP, UDP port setting and port, UDP data.
        let entrance_addr = w.extra(ENTRANCE_ADDR_SIZE + 4 * 4 + 0x10);
        if let Some(base) = entrance_addr {
            for (i, name) in ["entrance_port", "use_upnp", "udp_bind_port_setting", "udp_bind_port"].into_iter().enumerate() {
                at.insert(name, base + ENTRANCE_ADDR_SIZE + 4 * i);
            }
        }
        if let Some(base) = online_options {
            at.insert("strict_judgment", base);
            at.insert("display_license_bestline", base + 4);
        }
        w.take(0x24);
        let option_size_value = (w.at - option_size) as u32; // the field counts itself
        w.align();
        let game_zone = w.take(4);
        w.align();
        w.take(4 + 0xb8); // controller
        w.take(4 + 0x40 + 4 + 0x40 + 4 + 0x24); // LAN battle
        w.take(0x258 + 8); // network configuration
        w.take(0x50); // event
        w.take(5); // logger
        w.align();
        // ContextGT4.
        w.take(32 + 32 + 4 + 0x100);
        w.align();

        let options = OPTION_ORDER
            .iter()
            .map(|&(name, kind)| OptionField { name, at: at.get(name).copied(), kind })
            .collect();
        Layout {
            online,
            user_name,
            total_prize_money,
            total_prize_cars,
            aspec_distance,
            bspec_distance,
            withdrawn_gt3,
            withdrawn_gt4p,
            calendar_date,
            garage_units,
            riding_car,
            garage_unique_id,
            current_car,
            sheet_size,
            car_status,
            race_records,
            presents,
            used_car_bits,
            used_car_week,
            language: at["language"],
            options,
            game_zone,
            entrance_addr,
            option_size,
            option_size_value,
            spans: w.spans,
            length: w.at,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_walk_ends_at_each_kind_of_save_length() {
        assert_eq!(Layout::new(false).length, 0x3a070);
        assert_eq!(Layout::new(true).length, 0x3a160);
    }

    #[test]
    fn a_sheet_is_0x178_bytes_before_the_online_tail() {
        let last = *sheet_fields().last().unwrap();
        assert_eq!(last.at + 1 + 8, 0x178);
    }
}
