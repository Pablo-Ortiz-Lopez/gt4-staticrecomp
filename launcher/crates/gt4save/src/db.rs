//! Lookups over the game data of one save type ([`crate::gamedata`]): car names, labels and colours, the add-car
//! catalogue, events, presents and used car lineups.

use std::collections::HashMap;

pub use crate::gamedata::{Category, Event, Lineup, Present};
use crate::gamedata::{Car, GameData};
use crate::save::SaveType;

pub struct CatalogCar {
    pub code: i64,
    pub label: String,
    pub name: String,
    pub variations: Vec<(String, u32)>,
}

pub struct Databases {
    /// Every car code, in the database's order.
    pub car_codes: Vec<i64>,
    cars: HashMap<i64, Car>,
    names_by_label: HashMap<String, String>,
    /// The cars with a name, by name.
    pub catalog: Vec<CatalogCar>,
    pub events: Vec<Category>,
    pub present_cars: Vec<Present>,
    pub present_courses: Vec<Present>,
    pub used_cars: Vec<Lineup>,
}

/// The variation colour as `#rrggbb` (the game keeps it as 0xBBGGRR).
pub fn color_text(rgb: u32) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb & 0xff, (rgb >> 8) & 0xff, (rgb >> 16) & 0xff)
}

impl Databases {
    pub fn for_type(kind: SaveType) -> Result<Databases, String> {
        Ok(Databases::new(GameData::load(kind)?))
    }

    /// The lists for `kind` from the game data folder `dir`.
    pub fn for_type_in(dir: &std::path::Path, kind: SaveType) -> Result<Databases, String> {
        Ok(Databases::new(GameData::load_from(dir, kind)?))
    }

    pub fn new(data: GameData) -> Databases {
        let car_codes = data.cars.iter().map(|c| i64::from(c.code)).collect();
        let mut names_by_label = HashMap::new();
        let mut catalog = Vec::new();
        for car in &data.cars {
            if let Some(name) = &car.name {
                names_by_label.entry(car.label.clone()).or_insert_with(|| name.clone());
                catalog.push(CatalogCar {
                    code: car.code.into(),
                    label: car.label.clone(),
                    name: name.clone(),
                    variations: car.variations.iter().map(|v| (v.name.clone(), v.color)).collect(),
                });
            }
        }
        catalog.sort_by(|a, b| a.name.cmp(&b.name).then(a.code.cmp(&b.code)));
        let mut cars = HashMap::new();
        for car in data.cars {
            cars.entry(i64::from(car.code)).or_insert(car);
        }
        Databases {
            car_codes,
            cars,
            names_by_label,
            catalog,
            events: data.events,
            present_cars: data.present_cars,
            present_courses: data.present_courses,
            used_cars: data.used_cars,
        }
    }

    /// The car's name, `None` when the game has a code without a name, or "Unknown car n".
    pub fn car_name(&self, code: i64) -> Option<String> {
        match self.cars.get(&code) {
            Some(car) => car.name.clone(),
            None => Some(format!("Unknown car {code}")),
        }
    }

    pub fn car_label(&self, code: i64) -> String {
        self.cars.get(&code).map_or_else(|| format!("Unknown car {code}"), |car| car.label.clone())
    }

    pub fn name_by_label(&self, label: &str) -> String {
        self.names_by_label.get(label).cloned().unwrap_or_else(|| label.to_string())
    }

    /// A garage car's colour chip (`variation` counts from 0).
    pub fn color(&self, code: i64, variation: i64) -> Option<String> {
        let car = self.cars.get(&code)?;
        let v = car.variations.get(usize::try_from(variation).ok()?)?;
        Some(color_text(v.color))
    }
}
