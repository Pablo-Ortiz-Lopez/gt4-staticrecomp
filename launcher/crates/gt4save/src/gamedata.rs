//! What the editor knows about the game: its cars and their colours, its events, the presents and the used car
//! lineups. It is read from the player's own disc image ([`GameData::from_disc`]) and kept as a JSON file per save type
//! ([`GameData::load`]), so the disc is read once.
//!
//! Where each part comes from on the disc:
//! - cars: `specdb/<db>/GENERIC_CAR` (code and label), `CAR_NAME_<language>` (name), `CAR_VARIATION_<language>` and
//!   `VARIATION<language>` (colours, in their order);
//! - events: `RACE` (a race record's index is its row's position) and `COURSE`, named by `projects/gtmode/<region>/
//!   rtext.rt2` (`EventName`, `LicenseName`, `CourseName`);
//! - presents: `projects/gtmode/<region>_carlist.adc` (`PresentData`, one bit each from 0; `PresentTimeData`, the
//!   courses given by week, from bit 868);
//! - used cars: `usedcar/<region>_used<week>.adc`.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::disc::adc::{self, Value};
use crate::disc::{rtext, specdb, vol::Volume};
use crate::layout::PRESENT_COURSE_START;
use crate::save::SaveType;

type Result<T> = std::result::Result<T, String>;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Variation {
    pub name: String,
    /// 0xBBGGRR, as the game keeps it.
    pub color: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Car {
    pub code: i32,
    pub label: String,
    pub name: Option<String>,
    pub variations: Vec<Variation>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Event {
    /// The race record's index in the save.
    pub index: usize,
    pub label: String,
    pub name: Option<String>,
    pub course: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Category {
    pub name: String,
    pub events: Vec<Event>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Present {
    /// Its bit in the save's present flags.
    pub index: usize,
    pub name: String,
    /// The car's or the course's label, "-" for a license.
    pub label: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Lineup {
    pub eighties: Vec<String>,
    pub early_nineties: Vec<String>,
    pub late_nineties: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GameData {
    /// The save type this disc writes (`GT4_US`...).
    #[serde(rename = "type")]
    pub kind: String,
    /// The disc's boot executable (`SCUS_973.28`...).
    pub disc: String,
    /// In the database's order.
    pub cars: Vec<Car>,
    pub events: Vec<Category>,
    pub present_cars: Vec<Present>,
    pub present_courses: Vec<Present>,
    /// One per week.
    pub used_cars: Vec<Lineup>,
}

/// The save type a disc writes, from its boot executable.
pub fn type_of_disc(boot: &str) -> Option<SaveType> {
    Some(match boot {
        "SCUS_973.28" => SaveType::Gt4Us,
        "SCES_517.19" => SaveType::Gt4Eu,
        "SCPS_170.01" => SaveType::Gt4Jp,
        "SCKA_300.01" => SaveType::Gt4Kr,
        "SCUS_974.36" => SaveType::Gt4oUs,
        "PAPX_905.23" => SaveType::Gt4oJp,
        _ => return None,
    })
}

/// The folder the game data files are kept in: `GT4SAVE_DATA`, or `gamedata` beside the executable.
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("GT4SAVE_DATA") {
        return dir.into();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().unwrap_or(Path::new(".")).join("gamedata")
}

pub fn file_name(kind: SaveType) -> String {
    format!("{}.json", kind.name())
}

/// The license and mission families (their race labels carry the region in front: `usl0b0001`).
const REGIONAL: [&str; 7] = ["l0b", "l0a", "lib", "lia", "l0s", "l0c", "l0m"];

impl GameData {
    /// The game data for `kind` from [`data_dir`].
    pub fn load(kind: SaveType) -> Result<GameData> {
        GameData::load_from(&data_dir(), kind)
    }

    /// The game data for `kind` from `dir`, where [`GameData::save`] wrote it.
    pub fn load_from(dir: &Path, kind: SaveType) -> Result<GameData> {
        let path = dir.join(file_name(kind));
        let text = std::fs::read_to_string(&path).map_err(|_| {
            format!("no game data for {} saves: run `gt4save-cli gamedata <the game's disc image>` ({} missing)", kind.name(), path.display())
        })?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn save(&self, dir: &Path) -> Result<PathBuf> {
        let kind = SaveType::from_name(&self.kind).ok_or("unknown save type")?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let path = dir.join(file_name(kind));
        let text = serde_json::to_string(self).unwrap();
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path)
    }

    pub fn from_disc(iso: &Path) -> Result<GameData> {
        let mut vol = Volume::open(iso)?;
        let kind = type_of_disc(&vol.boot).ok_or_else(|| format!("{} is not a Gran Turismo 4 disc this editor knows", vol.boot))?;

        // The spec database and its language.
        let db = vol
            .paths()
            .filter_map(|p| p.strip_prefix("specdb/")?.split_once('/').map(|(d, _)| d.to_string()))
            .min()
            .ok_or("the disc has no spec database")?;
        let has = |vol: &Volume, name: &str| vol.exists(&format!("specdb/{db}/{name}"));
        let language = ["american", "british", "japanese"]
            .into_iter()
            .find(|l| has(&vol, &format!("CAR_NAME_{l}.dbt")))
            .ok_or("the spec database has no car names")?;
        let mut read = |name: &str| vol.read(&format!("specdb/{db}/{name}"));
        let strings = specdb::strings(&read(&format!("{language}_StrDB.sdb"))?)?;
        let text = |index: i32| usize::try_from(index).ok().and_then(|i| strings.get(i)).cloned();
        let i32_at = |row: &[u8], at: usize| row.get(at..at + 4).map(|b| i32::from_le_bytes(b.try_into().unwrap()));

        let car_labels: HashMap<i32, String> = specdb::labels(&read("GENERIC_CAR.idi")?)?.into_iter().map(|(l, id)| (id, l)).collect();
        let names: HashMap<i32, String> = specdb::rows(&read(&format!("CAR_NAME_{language}.dbt"))?)?
            .into_iter()
            .filter_map(|(id, row)| Some((id, text(i32_at(&row, 0)?)?)))
            .collect();
        let variation_ids: HashMap<i32, i32> = specdb::rows(&read(&format!("CAR_VARIATION_{language}.dbt"))?)?
            .into_iter()
            .filter_map(|(id, row)| Some((id, i32_at(&row, 0)?)))
            .collect();
        let mut variations: HashMap<i32, Vec<(u32, Variation)>> = HashMap::new();
        for (id, row) in specdb::rows(&read(&format!("VARIATION{language}.dbt"))?)? {
            let (Some(order), Some(name), Some(color)) = (i32_at(&row, 4), i32_at(&row, 12), i32_at(&row, 36)) else { continue };
            let name = text(name).unwrap_or_default();
            variations.entry(id).or_default().push((order as u32, Variation { name, color: color as u32 }));
        }
        let cars: Vec<Car> = specdb::rows(&read("GENERIC_CAR.dbt")?)?
            .into_iter()
            .map(|(code, _)| {
                let mut list = variation_ids.get(&code).and_then(|v| variations.get(v)).cloned().unwrap_or_default();
                list.sort_by_key(|(order, _)| *order);
                Car {
                    code,
                    label: car_labels.get(&code).cloned().unwrap_or_default(),
                    name: names.get(&code).cloned(),
                    variations: list.into_iter().map(|(_, v)| v).collect(),
                }
            })
            .collect();

        let race_labels: HashMap<i32, String> = specdb::labels(&read("RACE.idi")?)?.into_iter().map(|(l, id)| (id, l)).collect();
        let course_labels: HashMap<i32, String> = specdb::labels(&read("COURSE.idi")?)?.into_iter().map(|(l, id)| (id, l)).collect();
        let races: Vec<(usize, String, String)> = specdb::rows(&read("RACE.dbt")?)?
            .into_iter()
            .enumerate()
            .map(|(index, (id, row))| {
                let course = i32_at(&row, 0).and_then(|c| course_labels.get(&c).cloned()).unwrap_or_default();
                (index, race_labels.get(&id).cloned().unwrap_or_default(), course)
            })
            .collect();

        // The region's scripts and texts.
        let region = vol
            .paths()
            .filter_map(|p| p.strip_prefix("projects/gtmode/")?.strip_suffix("_carlist.adc").map(str::to_string))
            .min()
            .ok_or("the disc has no car lists")?;
        let text_region = [region.as_str(), "GB", "UK", "US"]
            .into_iter()
            .find(|r| vol.exists(&format!("projects/gtmode/{r}/rtext.rt2")))
            .ok_or("the disc has no texts")?
            .to_string();
        let texts = rtext::pages(&vol.read(&format!("projects/gtmode/{text_region}/rtext.rt2"))?)?;
        let page = |name: &str| texts.get(name).cloned().unwrap_or_default();
        let (event_names, license_names, course_names) = (page("EventName"), page("LicenseName"), page("CourseName"));

        let events = categories(&races, &event_names, &license_names);

        let lists = adc::constants(&vol.read(&format!("projects/gtmode/{region}_carlist.adc"))?)?;
        let column = |module: &str, name: &str| lists.get(&format!("{module}::{name}_carlist")).map(Value::texts).unwrap_or_default();
        let (condition, detail, content) =
            (column("PresentData", "condition"), column("PresentData", "detail"), column("PresentData", "content"));
        let kinds = column("PresentData", "type");
        let present_cars = (0..condition.len())
            .map(|i| {
                let detail = detail.get(i).cloned().unwrap_or_default();
                let license = || license_names.get(&format!("{detail}0000")).cloned().unwrap_or_else(|| detail.clone());
                let name = match condition[i].as_str() {
                    "win" => event_names.get(&family(&detail)).cloned().unwrap_or_else(|| detail.clone()),
                    "license" if kinds.get(i).map(String::as_str) == Some("paper") => license(),
                    "license" => format!("{}: all bronze", license()),
                    "all_silver" => format!("{}: all silver", license()),
                    "all_gold" => format!("{}: all gold", license()),
                    "mission_1st" => format!("Missions {}: 1st", detail.replace(',', "-")),
                    "achievement" => format!("{detail}% completion"),
                    other => format!("{other} {detail}"),
                };
                Present { index: i, name, label: content.get(i).cloned().unwrap_or_else(|| "-".into()) }
            })
            .collect();
        let present_courses = column("PresentTimeData", "content")
            .into_iter()
            .enumerate()
            .map(|(i, label)| Present {
                index: PRESENT_COURSE_START + i,
                name: course_names.get(&label).cloned().unwrap_or_else(|| label.clone()),
                label,
            })
            .collect();

        let mut weeks: Vec<String> = vol
            .paths()
            .filter(|p| p.strip_prefix("usedcar/").and_then(|f| f.strip_prefix(&format!("{region}_used"))).is_some_and(|f| f.ends_with(".adc")))
            .map(str::to_string)
            .collect();
        weeks.sort();
        let mut used_cars = Vec::new();
        for path in weeks {
            let week = adc::constants(&vol.read(&path)?)?;
            let list = |n: u32| week.get(&format!("UsedCarData::usedcar_{n:02}_carlist")).map(Value::texts).unwrap_or_default();
            used_cars.push(Lineup { eighties: list(0), early_nineties: list(1), late_nineties: list(2) });
        }

        Ok(GameData {
            kind: kind.name().into(),
            disc: vol.boot.clone(),
            cars,
            events,
            present_cars,
            present_courses,
            used_cars,
        })
    }
}

/// A race label's family: `am_sunday_0001` → `am_sunday`, `usl0b0001` → `l0b`.
fn family(label: &str) -> String {
    let stem = label.trim_end_matches(|c: char| c.is_ascii_digit());
    let stem = if label.len() - stem.len() == 4 { stem.trim_end_matches('_') } else { label };
    let unregioned = stem.get(2..).filter(|rest| REGIONAL.contains(rest));
    unregioned.unwrap_or(stem).to_string()
}

/// The events grouped by family, named by the game's texts; families without a name (test races) are left out.
/// Licenses come first in the game's order, then coffee breaks and missions, then the events in database order.
fn categories(races: &[(usize, String, String)], event_names: &HashMap<String, String>, license_names: &HashMap<String, String>) -> Vec<Category> {
    let mut families: BTreeMap<(usize, usize), (String, Vec<Event>)> = BTreeMap::new();
    let mut first: HashMap<String, usize> = HashMap::new();
    for (index, label, course) in races {
        let fam = family(label);
        let regional = REGIONAL.iter().position(|r| *r == fam);
        let name = match regional {
            Some(_) => license_names.get(&format!("{fam}0000")),
            None => event_names.get(&fam),
        };
        let Some(name) = name else { continue };
        let order = *first.entry(fam.clone()).or_insert(*index);
        let key = (regional.unwrap_or(REGIONAL.len()), order);
        let display = label.get(2..).filter(|_| regional.is_some()).unwrap_or(label).to_string();
        let event_name = regional.and_then(|_| license_names.get(&display).cloned());
        let entry = families.entry(key).or_insert_with(|| (name.clone(), Vec::new()));
        entry.1.push(Event { index: *index, label: display, name: event_name, course: course.clone() });
    }
    families.into_values().map(|(name, events)| Category { name, events }).collect()
}

#[cfg(test)]
mod tests {
    use super::family;

    #[test]
    fn families_drop_the_number_and_the_region() {
        assert_eq!(family("am_sunday_0001"), "am_sunday");
        assert_eq!(family("usl0b0001"), "l0b");
        assert_eq!(family("jpl0m0034"), "l0m");
        assert_eq!(family("freerun"), "freerun");
        assert_eq!(family("preview_entry_6"), "preview_entry_6");
    }
}
