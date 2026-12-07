//! `info`: the save as JSON, in the shape gt4save-cli gave it (the launcher's save editor page reads it).

use serde_json::{Map, Value, json};

use crate::date;
use crate::db::{Databases, color_text};
use crate::layout::{self, OptionKind, SheetKind};
use crate::save::Save;

/// A single-precision value as the shortest decimal that reads back as it (as .NET prints a float).
pub fn float_value(value: f32) -> Value {
    value.to_string().parse::<f64>().map(Value::from).unwrap_or(Value::Null)
}

/// An enum's name, or its number when the value has no name (as .NET's `ToString` does).
pub fn enum_name(names: &[&str], value: i64) -> String {
    usize::try_from(value).ok().and_then(|i| names.get(i)).map_or_else(|| value.to_string(), |n| n.to_string())
}

/// The calendar day as the old editor showed it: the date (never before the game's first day) and the day number.
pub fn day_of(save: &Save) -> (i64, String) {
    let (year, month, day) = date::from_raw(save.date_raw());
    let days = date::days_since_origin(year, month, day).max(0);
    let (y, m, d) = date::origin_plus(days);
    (days, format!("{y:04}-{m:02}-{d:02}"))
}

pub fn info(save: &Save, db: &Databases) -> Value {
    let l = &save.layout;
    let (day, date_text) = day_of(save);
    let mut out = Map::new();
    out.insert("type".into(), save.kind.name().into());
    out.insert("game_data_name".into(), save.kind.game_data_name().into());
    out.insert("old_crypto".into(), (save.stream == crate::crypto::Stream::Retail).into());
    out.insert("user_name".into(), save.user_name().into());
    out.insert("money".into(), save.money().into());
    out.insert("day".into(), day.into());
    out.insert("date".into(), date_text.into());
    out.insert("date_raw".into(), save.date_raw().into());
    out.insert("cars".into(), save.car_count().into());
    out.insert("riding_car_index".into(), save.riding_car().into());
    out.insert("total_prize_money".into(), save.i64(l.total_prize_money).into());
    out.insert("total_prize_cars".into(), save.i32(l.total_prize_cars).into());
    out.insert("aspec_distance_m".into(), save.i64(l.aspec_distance).into());
    out.insert("bspec_distance_m".into(), save.i64(l.bspec_distance).into());
    out.insert("profile".into(), profile(save));
    out.insert("options".into(), options(save));
    out.insert("events".into(), events(save, db));
    out.insert("garage".into(), garage(save, db));
    out.insert("current_car".into(), current_car(save, db));
    out.insert("presents".into(), presents(save, db));
    out.insert("used_car".into(), used_car(save, db));
    out.insert("catalog".into(), catalog(db));
    out.insert("enums".into(), json!({ "event_type": layout::EVENT_TYPE, "result": layout::RESULT }));
    Value::Object(out)
}

pub fn profile(save: &Save) -> Value {
    let l = &save.layout;
    json!({
        "user_name": save.user_name(),
        "total_prize_money": save.i64(l.total_prize_money),
        "total_prize_cars": save.i32(l.total_prize_cars),
        "aspec_distance_m": save.i64(l.aspec_distance),
        "bspec_distance_m": save.i64(l.bspec_distance),
        "withdrawn_gt3": save.i32(l.withdrawn_gt3) != 0,
        "withdrawn_gt4p": save.i32(l.withdrawn_gt4p) != 0,
    })
}

fn options(save: &Save) -> Value {
    let list: Vec<Value> = save
        .layout
        .options
        .iter()
        .map(|field| {
            // An option the save type does not have reads as 0, as the old editor listed it.
            let raw = |size: usize| match (field.at, size) {
                (None, _) => 0i64,
                (Some(at), 1) => i64::from(save.u8(at)),
                (Some(at), _) => i64::from(save.i32(at)),
            };
            match field.kind {
                OptionKind::Int => json!({ "name": field.name, "kind": "int", "value": raw(4) }),
                OptionKind::Bool8 => json!({ "name": field.name, "kind": "bool", "value": raw(1) != 0 }),
                OptionKind::Bool32 => json!({ "name": field.name, "kind": "bool", "value": raw(4) != 0 }),
                OptionKind::Enum8(names) | OptionKind::Enum32(names) => {
                    let size = if matches!(field.kind, OptionKind::Enum8(_)) { 1 } else { 4 };
                    json!({ "name": field.name, "kind": "enum", "value": enum_name(names, raw(size)), "choices": names })
                }
            }
        })
        .collect();
    Value::Array(list)
}

/// A race record's four 4-bit fields: type, permanent result, license or mission result, current result.
pub fn record_fields(bits: u16) -> [i64; 4] {
    [0, 4, 8, 12].map(|shift| i64::from((bits >> shift) & 0xf))
}

fn events(save: &Save, db: &Databases) -> Value {
    let categories: Vec<Value> = db
        .events
        .iter()
        .map(|category| {
            let list: Vec<Value> = category
                .events
                .iter()
                .filter(|e| e.index < layout::RACE_RECORDS)
                .map(|e| {
                    let at = save.race_record(e.index);
                    let [kind, result, license, current] = record_fields(save.u16(at));
                    json!({
                        "index": e.index,
                        "label": e.label,
                        "name": e.name,
                        "course": e.course,
                        "type": enum_name(layout::EVENT_TYPE, kind),
                        "result": enum_name(layout::RESULT, result),
                        "current": enum_name(layout::RESULT, current),
                        "license": enum_name(layout::RESULT, license),
                        "score": save.u8(at + 2),
                    })
                })
                .collect();
            json!({ "name": category.name, "events": list })
        })
        .collect();
    Value::Array(categories)
}

fn garage(save: &Save, db: &Databases) -> Value {
    let cars: Vec<Value> = (0..layout::MAX_CARS)
        .filter(|&slot| save.slot_taken(slot))
        .map(|slot| {
            let code = i64::from(save.slot_code(slot));
            let flags = save.slot_flags(slot);
            let variation = ((flags >> 2) & 0x7f) as i64;
            json!({
                "slot": slot,
                "code": code,
                "label": db.car_label(code),
                "name": db.car_name(code),
                "variation": variation,
                "color": db.color(code, variation),
                "odometer": save.i32(save.garage_unit(slot) + 20),
                "has_data": flags >> 1 & 1 != 0,
            })
        })
        .collect();
    json!({ "count": save.car_count(), "max": layout::MAX_CARS, "riding": save.riding_car(), "cars": cars })
}

pub fn sheet_values(save: &Save, index: usize) -> Map<String, Value> {
    let base = save.sheet(index);
    layout::sheet_fields()
        .into_iter()
        .map(|f| {
            let at = base + f.at;
            let value: i64 = match f.kind {
                SheetKind::Code => save.i32(at).into(),
                SheetKind::U8 => save.u8(at).into(),
                SheetKind::U16 => save.u16(at).into(),
                SheetKind::I16 => save.i16(at).into(),
            };
            (f.name.to_string(), value.into())
        })
        .collect()
}

fn current_car(save: &Save, db: &Databases) -> Value {
    let riding = save.riding_car();
    if riding < 0 || riding as usize >= layout::MAX_CARS {
        return Value::Null;
    }
    let status = save.layout.car_status;
    let sheets: Vec<Value> = (0..layout::SHEETS).map(|i| Value::Object(sheet_values(save, i))).collect();
    json!({
        "slot": riding,
        "name": db.car_name(i64::from(save.i32(save.sheet(0)))),
        "status": {
            "odometer": save.u32(status),
            "engine_life": float_value(save.f32(status + 4)),
            "oil_life": float_value(save.f32(status + 8)),
            "dirtiness": float_value(save.f32(status + 12)),
            "body_life": float_value(save.f32(status + 16)),
            "everlasting": save.u8(status + 20),
        },
        "sheets": sheets,
        // The fields of a sheet in the save's order (a JSON object need not keep it).
        "sheet_fields": layout::sheet_fields().iter().map(|f| f.name).collect::<Vec<_>>(),
    })
}

fn presents(save: &Save, db: &Databases) -> Value {
    let list = |presents: &[crate::db::Present]| -> Vec<Value> {
        presents
            .iter()
            .map(|p| json!({ "index": p.index, "name": p.name, "label": p.label, "unlocked": save.present_unlocked(p.index) }))
            .collect()
    };
    json!({ "cars": list(&db.present_cars), "courses": list(&db.present_courses) })
}

pub const USED_CAR_GROUPS: [(&str, usize); 3] = [("eighties", 0), ("early_nineties", 80), ("late_nineties", 160)];

fn used_car(save: &Save, db: &Databases) -> Value {
    let week = save.i32(save.layout.used_car_week);
    let mut out = Map::new();
    out.insert("week".into(), week.into());
    out.insert("weeks".into(), db.used_cars.len().into());
    let Some(lineup) = usize::try_from(week).ok().and_then(|w| db.used_cars.get(w)) else {
        return Value::Object(out);
    };
    for ((key, start), labels) in USED_CAR_GROUPS.iter().zip([&lineup.eighties, &lineup.early_nineties, &lineup.late_nineties]) {
        let list: Vec<Value> = labels
            .iter()
            .enumerate()
            .map(|(i, label)| {
                json!({
                    "index": start + i,
                    "label": label,
                    "name": db.name_by_label(label),
                    "soldout": save.used_car_soldout(start + i),
                })
            })
            .collect();
        out.insert((*key).into(), Value::Array(list));
    }
    Value::Object(out)
}

fn catalog(db: &Databases) -> Value {
    let list: Vec<Value> = db
        .catalog
        .iter()
        .map(|car| {
            let variations: Vec<Value> =
                car.variations.iter().map(|(name, rgb)| json!({ "name": name, "color": color_text(*rgb) })).collect();
            json!({ "code": car.code, "label": car.label, "name": car.name, "variations": variations })
        })
        .collect();
    Value::Array(list)
}
