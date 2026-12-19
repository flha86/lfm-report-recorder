//! Keep identity for the report separate from the car used by ACC.
use crate::{
    incidents::Race,
    lfm::{LfmSession, full_name},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct EntryList {
    pub key: Option<(u64, i64)>,
    pub names: BTreeMap<i32, String>,
    pub corrections: BTreeMap<i32, i32>,
}

impl EntryList {
    pub fn matches(&self, s: &LfmSession) -> bool {
        self.key == Some((s.race_id, s.split)) && s.race_id != 0
    }
    pub fn report(&self, car: i32) -> i32 {
        self.corrections.get(&car).copied().unwrap_or(car)
    }
    pub fn name(&self, car: i32) -> Option<&str> {
        self.names.get(&self.report(car)).map(String::as_str)
    }
    pub fn set(&mut self, car: i32, report: i32) {
        if car == report {
            self.corrections.remove(&car);
        } else {
            self.corrections.insert(car, report);
        }
    }
    pub fn update(&mut self, s: &LfmSession) -> bool {
        if !self.matches(s) {
            return false;
        }
        let mut names = BTreeMap::<i32, String>::new();
        for d in &s.drivers {
            let name = full_name(d);
            if d.race_number <= 0 || name.is_empty() {
                continue;
            }
            let slot = names.entry(d.race_number).or_default();
            if !slot.is_empty() {
                slot.push_str(" / ")
            }
            slot.push_str(&name);
        }
        if self.names == names {
            return false;
        }
        self.names = names;
        true
    }
}

impl Race {
    pub fn connect_list(&mut self, s: &LfmSession, explicit: bool) -> bool {
        if s.race_id == 0 {
            return false;
        }
        if !self.entry.matches(s) {
            let mut parts = self.title.split(" · ");
            let race = parts
                .next()
                .and_then(|v| v.strip_prefix("LFM "))
                .and_then(|v| v.parse::<u64>().ok());
            let split = parts
                .next()
                .and_then(|v| v.strip_prefix("Split "))
                .and_then(|v| v.parse::<i64>().ok());
            if !explicit
                && (self.entry.key.is_some()
                    || race != Some(s.race_id)
                    || !(split == Some(s.split) || split.is_none() && s.split_count == 1))
            {
                return false;
            }
            self.entry = EntryList {
                key: Some((s.race_id, s.split)),
                ..Default::default()
            };
            self.entry.update(s);
            return true;
        }
        self.entry.update(s)
    }
    pub fn car_numbers(&self) -> BTreeSet<i32> {
        self.names
            .keys()
            .copied()
            .chain(self.car_ids.keys().copied())
            .chain(self.items.iter().flat_map(|i| i.cars))
            .chain([self.me])
            .filter(|&n| n > 0)
            .collect()
    }
    pub fn conflict(&self) -> bool {
        let mut used = BTreeSet::new();
        self.car_numbers()
            .iter()
            .any(|&n| !used.insert(self.entry.report(n)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lfm::LfmDriver;
    fn session() -> LfmSession {
        LfmSession {
            race_id: 353459,
            split: 2,
            split_count: 3,
            drivers: [(90, "Casey"), (27, "Robin")]
                .into_iter()
                .map(|(race_number, name)| LfmDriver {
                    race_number,
                    first_name: name.into(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }
    #[test]
    fn same_number_then_override() {
        let mut r = Race {
            title: "LFM 353459 · Split 2 · Qualifying".into(),
            ..Default::default()
        };
        r.names.insert(90, "ACC name".into());
        r.car_ids.insert(90, 1001);
        let s = session();
        assert!(r.connect_list(&s, false));
        assert_eq!(r.entry.name(90), Some("Casey"));
        r.entry.set(90, 27);
        let mut r: Race = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert!(!r.connect_list(&s, false));
        assert_eq!(r.entry.name(90), Some("Robin"));
        assert_eq!(r.car_ids[&90], 1001);
        r.names.insert(27, "Another".into());
        assert!(r.conflict());
        r.entry.set(90, 90);
        assert!(!r.conflict());
        assert_eq!(r.entry.name(90), Some("Casey"));
    }
    #[test]
    fn require_matching_session_and_split() {
        let mut r = Race::default();
        let s = session();
        for title in [
            "Offline",
            "LFM 353459",
            "LFM 353459 · Split 1",
            "LFM 123456 · Split 2",
        ] {
            r.title = title.into();
            assert!(!r.connect_list(&s, false));
        }
        assert!(r.connect_list(&s, true));
        let mut other = s.clone();
        other.split = 3;
        assert!(!r.connect_list(&other, false));
        assert!(r.entry.matches(&s));
    }
}

impl Race {
    pub fn shifted(&self, from: i32, by: i32) -> Result<BTreeMap<i32, i32>, String> {
        let mut used = BTreeSet::new();
        let mut out = self.entry.corrections.clone();
        let mut changed = false;
        for car in self.car_numbers() {
            let report = if car >= from {
                let value = car.checked_add(by).ok_or("Number outside range")?;
                if value <= 0 || !self.entry.names.contains_key(&value) {
                    return Err(format!(
                        "No LFM entry for #{value} (replay #{car}). Use individual correction."
                    ));
                }
                out.insert(car, value);
                changed = true;
                value
            } else {
                self.entry.report(car)
            };
            if !used.insert(report) {
                return Err(format!("LFM #{report} would be assigned twice."));
            }
        }
        if !changed {
            return Err("No cars in this range.".into());
        }
        Ok(out)
    }
}
#[test]
fn shift_suffix_and_guard_duplicates() {
    let mut r = Race::default();
    for n in [1, 3, 4] {
        r.names.insert(n, String::new());
    }
    for n in 1..=5 {
        r.entry.names.insert(n, String::new());
    }
    let down = r.shifted(3, -1).unwrap();
    assert_eq!(down[&3], 2);
    assert_eq!(down[&4], 3);
    assert!(!down.contains_key(&1));
    assert_eq!(r.shifted(3, 1).unwrap()[&4], 5);
    assert!(r.shifted(4, -1).is_err());
    r.entry.names.remove(&5);
    assert!(r.shifted(3, 1).is_err());
    assert!(r.entry.corrections.is_empty());
}
