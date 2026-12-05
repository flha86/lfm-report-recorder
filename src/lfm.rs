//! Abfrage der Entrylist einer Low-Fuel-Motorsport-Session.
//!
//! Endpunkt: GET https://api3.lowfuelmotorsport.com/api/race/{race_id}
//! Die Teilnehmer pro Split stehen in `splits.participants[split - 1].entries`.

use serde_json::Value;

pub const API_BASE: &str = "https://api3.lowfuelmotorsport.com/api";

#[derive(Clone, Debug, Default)]
pub struct LfmDriver {
    pub race_number: i32,
    pub first_name: String,
    pub last_name: String,
    pub steam_id: String,
    pub car_class: String,
    pub car_model: i64,
    pub team_name: String,
    pub split: i64,
}

impl LfmDriver {
    pub fn display(&self) -> String {
        if self.race_number < 0 {
            // Nur über den ACC-Fokus bekanntes Fahrzeug
            return self.first_name.clone();
        }
        let mut s = format!("#{} {} {}", self.race_number, self.first_name, self.last_name)
            .trim_end()
            .to_string();
        if !self.car_class.is_empty() {
            s.push_str(&format!(" [{}]", self.car_class));
        }
        s
    }
}

#[derive(Clone, Debug, Default)]
pub struct LfmSession {
    pub race_id: u64,
    pub event_name: String,
    pub track_name: String,
    pub race_date: String,
    pub split_count: i64,
    pub split: i64,
    pub drivers: Vec<LfmDriver>,
}

pub fn fetch_session(race_id: u64, split: i64) -> Result<LfmSession, String> {
    let url = format!("{API_BASE}/race/{race_id}");
    let body = ureq::get(&url)
        .set("Accept", "application/json")
        .set("User-Agent", "LFM-Report-Recorder/0.1")
        .timeout(std::time::Duration::from_secs(15))
        .call()
        .map_err(|e| format!("LFM-Abfrage fehlgeschlagen: {e}"))?
        .into_string()
        .map_err(|e| e.to_string())?;
    if body.trim().is_empty() {
        return Err(format!("Session {race_id} nicht gefunden"));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| format!("Antwort ungültig: {e}"))?;
    parse_session(&v, race_id, split)
}

fn as_i64(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn parse_driver(e: &Value) -> Option<LfmDriver> {
    Some(LfmDriver {
        race_number: as_i64(&e["raceNumber"])? as i32,
        first_name: e["vorname"].as_str().unwrap_or("").trim().to_string(),
        last_name: e["nachname"].as_str().unwrap_or("").trim().to_string(),
        steam_id: e["steam_id"]
            .as_str()
            .map(|s| s.to_string())
            .or_else(|| e["steam_id"].as_u64().map(|n| n.to_string()))
            .unwrap_or_default(),
        car_class: e["car_class"].as_str().unwrap_or("").to_string(),
        car_model: as_i64(&e["car_model"]).unwrap_or(-1),
        team_name: e["team_name"].as_str().unwrap_or("").to_string(),
        split: as_i64(&e["split"]).unwrap_or(0),
    })
}

fn entries_of(v: &Value) -> Vec<LfmDriver> {
    v["entries"]
        .as_array()
        .map(|a| a.iter().filter_map(parse_driver).collect())
        .unwrap_or_default()
}

pub fn parse_session(v: &Value, race_id: u64, split: i64) -> Result<LfmSession, String> {
    let split = split.max(1);
    let split_count = v["split_data"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .and_then(|d| as_i64(&d["splits"]))
        .or_else(|| as_i64(&v["splits"]["splits"]))
        .unwrap_or(1);

    // 1. bevorzugt: splits.participants (Array pro Split oder Objekt mit Split-Schlüssel)
    let sp = &v["splits"]["participants"];
    let mut drivers = match sp {
        Value::Array(a) => a
            .get((split - 1) as usize)
            .map(entries_of)
            .unwrap_or_default(),
        Value::Object(o) => o
            .get(&split.to_string())
            .or_else(|| o.get(&(split - 1).to_string()))
            .map(entries_of)
            .unwrap_or_default(),
        _ => Vec::new(),
    };

    // 2. Fallback: participants.entries, nach Split gefiltert
    if drivers.is_empty() {
        let all = entries_of(&v["participants"]);
        drivers = all
            .into_iter()
            .filter(|d| d.split == split || (d.split == 0 && split == 1))
            .collect();
    }

    if drivers.is_empty() {
        return Err(if split > split_count {
            format!("Split {split} existiert nicht (Session hat {split_count} Split(s))")
        } else {
            "Keine Teilnehmer gefunden".to_string()
        });
    }
    drivers.sort_by_key(|d| d.race_number);

    Ok(LfmSession {
        race_id,
        event_name: v["event"]["event_name"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        track_name: v["track"]["track_name"].as_str().unwrap_or("").to_string(),
        race_date: v["race_date"].as_str().unwrap_or("").to_string(),
        split_count,
        split,
        drivers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_array() {
        let v = serde_json::json!({
            "race_date": "2026-11-28 17:25:00",
            "track": {"track_name": "Spa"},
            "event": {"event_name": "GT3 Series"},
            "split_data": "{\"splits\":2,\"divers_per_split\":21,\"driver_count\":40}",
            "participants": {"entries": []},
            "splits": {"splits": 2, "participants": [
                {"entries": [{"raceNumber": 5, "vorname": "A", "nachname": "B", "steam_id": "1", "split": 1, "car_class": "GT3"}]},
                {"entries": [{"raceNumber": 9, "vorname": "C", "nachname": "D", "steam_id": "2", "split": 2, "car_class": "GT3"},
                             {"raceNumber": 3, "vorname": "E", "nachname": "F", "steam_id": "3", "split": 2, "car_class": "GT3"}]}
            ]}
        });
        let s = parse_session(&v, 1, 2).unwrap();
        assert_eq!(s.split_count, 2);
        assert_eq!(s.drivers.len(), 2);
        assert_eq!(s.drivers[0].race_number, 3);
        assert_eq!(s.drivers[1].display(), "#9 C D [GT3]");
        assert!(parse_session(&v, 1, 3).is_err());
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn live_fetch() {
        for split in 1..=3 {
            let s = super::fetch_session(352386, split).unwrap();
            println!("{} | {} | {} | split {}/{} | {} drivers | first {}", s.event_name, s.track_name, s.race_date, s.split, s.split_count, s.drivers.len(), s.drivers[0].display());
        }
        println!("{:?}", super::fetch_session(352386, 4).err());
    }
}
