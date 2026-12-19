//! Portable domain model. No dependency on ACC sockets, OBS or the window toolkit.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Signal {
    pub key: (u16, u16, u8),
    pub ms: i32,
    pub car: i32,
    pub number: Option<i32>,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    #[default]
    Review,
    Planned,
    Recorded,
    Submitted,
    Dismissed,
}
pub const STATES: [Status; 5] = [
    Status::Review,
    Status::Planned,
    Status::Recorded,
    Status::Submitted,
    Status::Dismissed,
];

#[derive(Default, Serialize, Deserialize)]
pub struct Archive {
    #[serde(default)]
    pub disable_replay_detection: bool,
    #[serde(default)]
    pub replay_folder: String,
    #[serde(default)]
    pub automatic: bool,
    pub races: Vec<Race>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Race {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pit_scan_done: bool,
    #[serde(default)]
    pub entry: crate::driver_link::EntryList,
    #[serde(default)]
    pub car_ids: BTreeMap<i32, u16>,
    #[serde(default)]
    pub replay_file: Option<String>,
    pub title: String,
    pub me: i32,
    pub offset_ms: i32,
    pub names: BTreeMap<i32, String>,
    pub items: Vec<Incident>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Incident {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pit_lane: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub suspected_ghost: bool,
    #[serde(default)]
    pub replay: bool,
    pub ms: i32,
    pub source: Option<(i32, i32)>,
    pub message: String,
    pub cars: [i32; 2],
    pub lap: u32,
    pub status: Status,
    pub video: String,
    pub note: String,
}

impl Race {
    // Upgrade cached scans without resurrecting deleted rows or replacing edits.
    pub fn refresh_pit_flags(&mut self, fresh: &Race) {
        for old in self.items.iter_mut().filter(|i| i.replay) {
            if let Some(new) = fresh
                .items
                .iter()
                .find(|i| i.ms == old.ms && i.cars == old.cars)
            {
                old.pit_lane = new.pit_lane;
                old.suspected_ghost = new.suspected_ghost;
            }
        }
        self.pit_scan_done = fresh.pit_scan_done;
    }
    pub fn ingest(&mut self, s: Signal) {
        let id = Some((s.ms, s.car));
        if self.items.iter().any(|i| i.source == id) {
            return;
        }
        self.items.push(Incident {
            ms: s.ms,
            source: id,
            message: s.message,
            cars: [s.number.unwrap_or(0), 0],
            ..Default::default()
        });
    }
    pub fn mark(&mut self, ms: i32) {
        self.items.push(Incident {
            ms,
            cars: [self.me, 0],
            ..Default::default()
        });
    }
    pub fn groups(&self, f: &Filter) -> BTreeMap<i32, Vec<usize>> {
        let mut groups = BTreeMap::<i32, Vec<usize>>::new();
        for (index, i) in self.items.iter().enumerate() {
            if f.hides_pit(i)
                || f.mine && (self.me == 0 || !i.cars.contains(&self.me))
                || f.driver > 0 && !i.cars.contains(&f.driver)
                || f.manual && (i.replay || i.source.is_some())
                || f.lap > 0 && f.lap != i.lap
                || f.status.is_some_and(|s| s != i.status)
            {
                continue;
            }
            let [a, b] = i.cars;
            if f.group && (a > 0 || b > 0) {
                if a > 0 {
                    groups.entry(a).or_default().push(index)
                }
                if b > 0 && b != a {
                    groups.entry(b).or_default().push(index)
                }
            } else {
                groups.entry(0).or_default().push(index)
            }
        }
        for ids in groups.values_mut() {
            ids.sort_by_key(|&n| self.items[n].ms)
        }
        groups
    }
}
#[derive(Default)]
pub struct Filter {
    pub show_pits: bool,
    pub include_ghosts: bool,
    pub mine: bool,
    pub manual: bool,
    pub group: bool,
    pub driver: i32,
    pub lap: u32,
    pub status: Option<Status>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_incident_survives_reload() {
        let mut r = Race {
            me: 86,
            ..Default::default()
        };
        let s = Signal {
            key: (1, 1, 2),
            ms: 500,
            car: 3,
            number: Some(23),
            message: String::new(),
        };
        r.ingest(s.clone());
        r.items[0].cars[1] = 86;
        r.ingest(s);
        r.mark(200);
        let r: Race = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        let mut f = Filter {
            mine: true,
            group: true,
            ..Default::default()
        };
        let g = r.groups(&f);
        assert_eq!(g[&86], [1, 0]);
        assert_eq!(g[&23], [0]);
        f.manual = true;
        assert!(!r.groups(&f).contains_key(&23));
        f.driver = 23;
        assert!(r.groups(&f).is_empty());
    }
}

impl Race {
    /// A report covers one pair, in either order. The user chooses whom to report.
    pub fn plan(&self, ids: &[usize]) -> Option<([i32; 2], Vec<f32>)> {
        let pair = self.items.get(*ids.first()?)?.cars;
        if self.me <= 0 || pair[0] == pair[1] || pair.iter().any(|n| *n <= 0) {
            return None;
        }
        let mut times = Vec::new();
        for id in ids {
            let item = self.items.get(*id)?;
            if item.cars != pair && item.cars != [pair[1], pair[0]] {
                return None;
            }
            let time = item.ms.checked_add(self.offset_ms)?;
            if time < 0 {
                return None;
            }
            times.push(time as f32);
        }
        Some((pair, times))
    }
}
#[test]
fn report_requires_one_known_pair_and_valid_times() {
    let mut r = Race {
        me: 86,
        ..Default::default()
    };
    r.mark(100);
    r.mark(200);
    assert!(r.plan(&[0]).is_none());
    r.items[0].cars = [86, 17];
    r.items[1].cars = [17, 86];
    r.offset_ms = -50;
    assert_eq!(r.plan(&[0, 1]).unwrap().1, [50., 150.]);
    r.items[1].cars[0] = 23;
    assert!(r.plan(&[0, 1]).is_none());
    r.offset_ms = -101;
    assert!(r.plan(&[0]).is_none());
}

impl Filter {
    pub fn hides_pit(&self, i: &Incident) -> bool {
        i.replay && i.pit_lane && !self.show_pits && !(self.include_ghosts && i.suspected_ghost)
    }
}

#[test]
fn pit_filters_preserve_edits_and_indices() {
    let mut r = Race::default();
    r.mark(10);
    r.items.push(Incident {
        ms: 20,
        replay: true,
        note: "keep".into(),
        ..Default::default()
    });
    let fresh = Race {
        pit_scan_done: true,
        items: vec![
            Incident {
                ms: 20,
                replay: true,
                pit_lane: true,
                suspected_ghost: true,
                ..Default::default()
            },
            Incident::default(),
        ],
        ..Default::default()
    };
    r.refresh_pit_flags(&fresh);
    assert_eq!(r.items.len(), 2);
    assert_eq!(r.items[1].note, "keep");
    let mut f = Filter::default();
    assert_eq!(r.groups(&f)[&0], vec![0]);
    f.include_ghosts = true;
    assert_eq!(r.groups(&f)[&0], vec![0, 1]);
    f.include_ghosts = false;
    f.show_pits = true;
    assert_eq!(r.groups(&f)[&0], vec![0, 1]);
}
