//! The changes `apply` takes (the JSON the launcher sends) and the region conversion. Every change writes only the bytes
//! of the fields it names; an unknown key or an out-of-range value refuses the whole set before anything is written.

use serde_json::{Map, Value};

use crate::date;
use crate::db::Databases;
use crate::layout::{self, Layout, OptionKind, SheetKind};
use crate::save::{Save, SaveType};

type Result<T> = std::result::Result<T, String>;

/// Which `info` keys each change may alter; every other key must read back as before.
pub const TOUCHES: &[(&str, &[&str])] = &[
    ("money", &["money"]),
    ("day", &["day", "date", "date_raw"]),
    ("profile", &["profile", "user_name", "total_prize_money", "total_prize_cars", "aspec_distance_m", "bspec_distance_m"]),
    ("options", &["options"]),
    ("events", &["events"]),
    ("presents", &["presents"]),
    ("used_car", &["used_car"]),
    ("garage", &["garage", "cars", "riding_car_index", "current_car"]),
    ("current_car", &["current_car"]),
];

pub fn touched(key: &str) -> Option<&'static [&'static str]> {
    TOUCHES.iter().find(|(k, _)| *k == key).map(|(_, t)| *t)
}

fn int(v: &Value, min: i64, max: i64, what: &str) -> Result<i64> {
    let n = v.as_i64().ok_or_else(|| format!("{what} must be a whole number"))?;
    if n < min || n > max {
        return Err(format!("{what} must be {min}..{max}"));
    }
    Ok(n)
}

fn boolean(v: &Value, what: &str) -> Result<bool> {
    v.as_bool().ok_or_else(|| format!("{what} must be true or false"))
}

fn object<'a>(v: &'a Value, what: &str) -> Result<&'a Map<String, Value>> {
    v.as_object().ok_or_else(|| format!("{what} must be an object"))
}

fn array<'a>(v: &'a Value, what: &str) -> Result<&'a Vec<Value>> {
    v.as_array().ok_or_else(|| format!("{what} must be a list"))
}

fn text<'a>(v: &'a Value, what: &str) -> Result<&'a str> {
    v.as_str().ok_or_else(|| format!("{what} must be text"))
}

/// The value of an enum name (names as `info` lists them).
fn choice(names: &[&str], v: &Value, what: &str) -> Result<i64> {
    let name = text(v, what)?;
    names.iter().position(|n| *n == name).map(|i| i as i64).ok_or_else(|| format!("'{name}' is not a {what}"))
}

pub fn apply(save: &mut Save, changes: &Map<String, Value>, db: &Databases) -> Result<()> {
    if let Some(key) = changes.keys().find(|k| touched(k).is_none()) {
        return Err(format!("unknown change '{key}'"));
    }
    for (key, value) in changes {
        match key.as_str() {
            "money" => save.set_money(int(value, 0, 999_999_999, "money")? as u64),
            "day" => {
                let day = int(value, 0, layout::CALENDAR_DAYS as i64 - 1, "day")?;
                let at = save.layout.calendar_date;
                save.put(at, &date::raw_for_day(day).to_le_bytes());
            }
            "profile" => profile(save, object(value, key)?)?,
            "options" => options(save, object(value, key)?)?,
            "events" => events(save, array(value, key)?)?,
            "presents" => presents(save, object(value, key)?, db)?,
            "used_car" => used_car(save, object(value, key)?, db)?,
            "garage" => garage(save, object(value, key)?, db)?,
            "current_car" => current_car(save, object(value, key)?)?,
            _ => unreachable!(),
        }
    }
    Ok(())
}

fn profile(save: &mut Save, changes: &Map<String, Value>) -> Result<()> {
    let l = &save.layout;
    let (name_at, money_at, cars_at, aspec_at, bspec_at, gt3_at, gt4p_at) = (
        l.user_name,
        l.total_prize_money,
        l.total_prize_cars,
        l.aspec_distance,
        l.bspec_distance,
        l.withdrawn_gt3,
        l.withdrawn_gt4p,
    );
    for (key, v) in changes {
        match key.as_str() {
            "user_name" => {
                let name = text(v, key)?;
                let max = layout::USER_NAME_LENGTH - 1;
                if name.is_empty() || name.len() > max || name.bytes().any(|c| !(0x20..=0x7e).contains(&c)) {
                    return Err(format!("user_name must be 1..{max} plain ASCII characters"));
                }
                let mut field = [0u8; layout::USER_NAME_LENGTH];
                field[..name.len()].copy_from_slice(name.as_bytes());
                save.put(name_at, &field);
            }
            "total_prize_money" => save.put(money_at, &int(v, 0, 999_999_999_999, key)?.to_le_bytes()),
            "total_prize_cars" => save.put(cars_at, &(int(v, 0, 100_000, key)? as i32).to_le_bytes()),
            "aspec_distance_m" => save.put(aspec_at, &int(v, 0, 1_000_000_000_000, key)?.to_le_bytes()),
            "bspec_distance_m" => save.put(bspec_at, &int(v, 0, 1_000_000_000_000, key)?.to_le_bytes()),
            "withdrawn_gt3" => save.put(gt3_at, &i32::from(boolean(v, key)?).to_le_bytes()),
            "withdrawn_gt4p" => save.put(gt4p_at, &i32::from(boolean(v, key)?).to_le_bytes()),
            _ => return Err(format!("unknown profile field '{key}'")),
        }
    }
    Ok(())
}

fn options(save: &mut Save, changes: &Map<String, Value>) -> Result<()> {
    for (key, v) in changes {
        let field = *save.layout.options.iter().find(|o| o.name == key).ok_or_else(|| format!("unknown option '{key}'"))?;
        let Some(at) = field.at else {
            return Err(format!("a {} save has no option '{key}'", save.kind.name()));
        };
        match field.kind {
            OptionKind::Int => save.put(at, &(int(v, i32::MIN.into(), i32::MAX.into(), key)? as i32).to_le_bytes()),
            OptionKind::Bool8 => save.put(at, &[u8::from(boolean(v, key)?)]),
            OptionKind::Bool32 => save.put(at, &i32::from(boolean(v, key)?).to_le_bytes()),
            OptionKind::Enum8(names) => {
                let value = choice(names, v, key).map_err(|_| format!("option '{key}' has no choice {v}"))?;
                save.put(at, &[value as u8]);
            }
            OptionKind::Enum32(names) => {
                let value = choice(names, v, key).map_err(|_| format!("option '{key}' has no choice {v}"))?;
                save.put(at, &(value as i32).to_le_bytes());
            }
        }
    }
    Ok(())
}

fn events(save: &mut Save, changes: &[Value]) -> Result<()> {
    for change in changes {
        let change = object(change, "an event change")?;
        let index = int(change.get("index").unwrap_or(&Value::Null), 0, layout::RACE_RECORDS as i64 - 1, "event index")?;
        let at = save.race_record(index as usize);
        let mut bits = save.u16(at);
        let mut set = |shift: u32, value: i64| bits = bits & !(0xf << shift) | ((value as u16 & 0xf) << shift);
        for (key, v) in change {
            match key.as_str() {
                "index" => {}
                "type" => set(0, choice(layout::EVENT_TYPE, v, "EventType")?),
                "result" => set(4, choice(layout::RESULT, v, "Result")?),
                "license" => set(8, choice(layout::RESULT, v, "Result")?),
                "current" => set(12, choice(layout::RESULT, v, "Result")?),
                "score" => {
                    let score = int(v, 0, 255, "score")? as u8;
                    save.put(at + 2, &[score]);
                }
                _ => return Err(format!("unknown event field '{key}'")),
            }
        }
        save.put(at, &bits.to_le_bytes());
    }
    Ok(())
}

fn presents(save: &mut Save, changes: &Map<String, Value>, db: &Databases) -> Result<()> {
    let at = save.layout.presents;
    for (key, v) in changes {
        let index = key
            .parse::<usize>()
            .ok()
            .filter(|i| db.present_cars.iter().chain(&db.present_courses).any(|p| p.index == *i))
            .ok_or_else(|| format!("unknown present '{key}'"))?;
        save.set_bit(at, index, boolean(v, key)?);
    }
    Ok(())
}

fn used_car(save: &mut Save, changes: &Map<String, Value>, db: &Databases) -> Result<()> {
    for (key, v) in changes {
        match key.as_str() {
            "week" => {
                let week = int(v, 0, db.used_cars.len() as i64 - 1, "week")? as i32;
                let at = save.layout.used_car_week;
                save.put(at, &week.to_le_bytes());
            }
            "soldout" => {
                let at = save.layout.used_car_bits;
                for (idx, sold) in object(v, key)? {
                    let index = idx
                        .parse::<usize>()
                        .ok()
                        .filter(|&i| i < layout::USED_CAR_BYTES * 8)
                        .ok_or_else(|| format!("unknown used car '{idx}'"))?;
                    save.set_bit(at, index, boolean(sold, idx)?);
                }
            }
            _ => return Err(format!("unknown used_car field '{key}'")),
        }
    }
    Ok(())
}

fn set_slot(save: &mut Save, slot: usize, code: i64, variation: u64) {
    // A new unit: the car's code in the GENERIC_CAR table, taken, its variation; no data in `garage` yet.
    let mut unit = [0u8; layout::GARAGE_UNIT_SIZE];
    unit[0..4].copy_from_slice(&(code as i32).to_le_bytes());
    unit[8..16].copy_from_slice(&(1 | (variation & 0x7f) << 2).to_le_bytes());
    let at = save.garage_unit(slot);
    save.put(at, &unit);
}

fn set_taken(save: &mut Save, slot: usize, taken: bool) {
    let at = save.garage_unit(slot) + 8;
    let flags = save.u64(at) & !1 | u64::from(taken);
    save.put(at, &flags.to_le_bytes());
}

fn free_slot(save: &Save) -> Option<usize> {
    (0..layout::MAX_CARS).find(|&s| !save.slot_taken(s))
}

fn garage(save: &mut Save, changes: &Map<String, Value>, db: &Databases) -> Result<()> {
    if let Some(key) = changes.keys().find(|k| !["wipe", "remove", "add", "add_all_missing"].contains(&k.as_str())) {
        return Err(format!("unknown garage field '{key}'"));
    }
    let riding_at = save.layout.riding_car;
    // Order: wipe, remove, add, add_all_missing (the steps the editor's buttons take).
    if let Some(v) = changes.get("wipe") {
        if boolean(v, "wipe")? {
            for slot in 0..layout::MAX_CARS {
                set_taken(save, slot, false);
            }
            save.put(riding_at, &(-1i32).to_le_bytes());
        }
    }
    if let Some(v) = changes.get("remove") {
        for n in array(v, "remove")? {
            let slot = int(n, 0, layout::MAX_CARS as i64 - 1, "slot")? as usize;
            if !save.slot_taken(slot) {
                return Err(format!("slot {slot} is empty"));
            }
            if save.riding_car() == slot as i32 {
                save.put(riding_at, &(-1i32).to_le_bytes());
            }
            set_taken(save, slot, false);
        }
    }
    if let Some(v) = changes.get("add") {
        for n in array(v, "add")? {
            let car = object(n, "a car to add")?;
            let code = int(car.get("code").unwrap_or(&Value::Null), i32::MIN.into(), i32::MAX.into(), "code")?;
            if !db.car_codes.contains(&code) {
                return Err(format!("unknown car {code}"));
            }
            let variation = match car.get("variation") {
                Some(v) => int(v, 0, 127, "variation")?,
                None => 0,
            };
            let slot = free_slot(save).ok_or("the garage is full")?;
            set_slot(save, slot, code, variation as u64);
        }
    }
    if let Some(v) = changes.get("add_all_missing") {
        if boolean(v, "add_all_missing")? {
            for &code in &db.car_codes {
                let owned = (0..layout::MAX_CARS).any(|s| save.slot_taken(s) && i64::from(save.slot_code(s)) == code);
                if owned {
                    continue;
                }
                let Some(slot) = free_slot(save) else { break };
                set_slot(save, slot, code, 0);
            }
        }
    }
    Ok(())
}

fn fraction(v: &Value, what: &str) -> Result<f32> {
    let n = v.as_f64().ok_or_else(|| format!("{what} must be a number"))?;
    if !(0.0..=1e9).contains(&n) {
        return Err(format!("{what} out of range"));
    }
    Ok(n as f32)
}

fn current_car(save: &mut Save, changes: &Map<String, Value>) -> Result<()> {
    let riding = save.riding_car();
    if riding < 0 || riding as usize >= layout::MAX_CARS {
        return Err("no car is being driven".into());
    }
    let status = save.layout.car_status;
    for (key, v) in changes {
        match key.as_str() {
            "status" => {
                for (field, n) in object(v, key)? {
                    match field.as_str() {
                        "odometer" => save.put(status, &(int(n, 0, u32::MAX.into(), field)? as u32).to_le_bytes()),
                        "engine_life" => save.put(status + 4, &fraction(n, field)?.to_le_bytes()),
                        "oil_life" => save.put(status + 8, &fraction(n, field)?.to_le_bytes()),
                        "dirtiness" => save.put(status + 12, &fraction(n, field)?.to_le_bytes()),
                        "body_life" => save.put(status + 16, &fraction(n, field)?.to_le_bytes()),
                        "everlasting" => save.put(status + 20, &[int(n, 0, 255, field)? as u8]),
                        _ => return Err(format!("unknown status field '{field}'")),
                    }
                }
            }
            "sheets" => {
                let sheets = array(v, key)?;
                if sheets.len() > layout::SHEETS {
                    return Err("too many sheets".into());
                }
                let fields = layout::sheet_fields();
                for (i, sheet) in sheets.iter().enumerate() {
                    let Some(sheet) = sheet.as_object() else { continue };
                    let base = save.sheet(i);
                    for (name, n) in sheet {
                        let f = fields.iter().find(|f| f.name == name).ok_or_else(|| format!("unknown sheet field '{name}'"))?;
                        let at = base + f.at;
                        match f.kind {
                            SheetKind::Code => save.put(at, &(int(n, -1, i32::MAX.into(), name)? as i32).to_le_bytes()),
                            SheetKind::U8 => save.put(at, &[int(n, 0, 255, name)? as u8]),
                            SheetKind::U16 => save.put(at, &(int(n, 0, u16::MAX.into(), name)? as u16).to_le_bytes()),
                            SheetKind::I16 => {
                                save.put(at, &(int(n, i16::MIN.into(), i16::MAX.into(), name)? as i16).to_le_bytes())
                            }
                        }
                    }
                }
            }
            _ => return Err(format!("unknown current_car field '{key}'")),
        }
    }
    Ok(())
}

/// The save as another type. Between retail and GT4 Online the game data is rebuilt stretch by stretch (the online-only
/// stretches start empty or dropped); the garage's stored cars are cleared then, as their size and cipher differ.
pub fn convert(save: &Save, kind: SaveType) -> Save {
    let layout = Layout::new(kind.online());
    let mut data = vec![0u8; layout.length];
    let common = |l: &Layout| l.spans.iter().filter(|s| !s.online_only).copied().collect::<Vec<_>>();
    let (from, to) = (common(&save.layout), common(&layout));
    assert_eq!(from.len(), to.len(), "the two layouts walk different stretches");
    for (a, b) in from.iter().zip(&to) {
        let len = a.len.min(b.len);
        data[b.at..b.at + len].copy_from_slice(&save.data[a.at..a.at + len]);
    }
    let same_family = save.kind.online() == kind.online();
    if same_family {
        // Online-only stretches carry over too.
        let extras = |l: &Layout| l.spans.iter().filter(|s| s.online_only).copied().collect::<Vec<_>>();
        for (a, b) in extras(&save.layout).iter().zip(&extras(&layout)) {
            data[b.at..b.at + b.len].copy_from_slice(&save.data[a.at..a.at + a.len]);
        }
    }
    let mut garage = save.garage.clone();
    if !same_family {
        garage = save.garage[..crate::crypto::GARAGE_HEADER].to_vec();
        garage.resize(crate::crypto::GARAGE_HEADER + layout::MAX_CARS * kind.garage_car_size(), 0);
    }
    let mut out = Save { kind, layout, data, stream: kind.stream(), garage };
    if !same_family {
        // The stored cars are gone: no unit has data in `garage`.
        for slot in 0..layout::MAX_CARS {
            let at = out.garage_unit(slot) + 8;
            let flags = out.u64(at) & !2;
            out.put(at, &flags.to_le_bytes());
        }
    }
    let (size_at, size) = (out.layout.option_size, out.layout.option_size_value);
    out.put(size_at, &size.to_le_bytes());
    let (zone, language) = kind.zone_and_language();
    let (zone_at, language_at) = (out.layout.game_zone, out.layout.language);
    out.put(zone_at, &zone.to_le_bytes());
    out.put(language_at, &language.to_le_bytes());
    if kind.online() {
        // The region's server and port, empty UDP data and empty online sheet tails, as the old editor converted.
        let host: &[u8] = match kind {
            SaveType::Gt4oJp => b"gt4online-muis.scej-online.jp",
            _ => b"gt4-pubeta.muis.pdonline.scea.com",
        };
        let at = out.layout.entrance_addr.expect("an online layout has the entrance address");
        out.put(at, &[0; layout::ENTRANCE_ADDR_SIZE]);
        out.put(at, host);
        out.put(at + layout::ENTRANCE_ADDR_SIZE, &10071i32.to_le_bytes());
        out.put(at + layout::ENTRANCE_ADDR_SIZE + 16, &[0; 0x10]);
        for i in 0..layout::SHEETS {
            let tail = out.sheet(i) + layout::SHEET_SIZE;
            out.put(tail, &[0; 0x18]);
        }
        let bestline = out.layout.options.iter().find(|o| o.name == "display_license_bestline").and_then(|o| o.at).unwrap();
        out.put(bestline, &1i32.to_le_bytes());
    }
    out
}
