//! Entry-list data supplied by the host.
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
            // Car only known via the ACC focus
            return self.first_name.clone();
        }
        let mut s = format!(
            "#{} {} {}",
            self.race_number, self.first_name, self.last_name
        )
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

/// "First Last" of a driver
pub fn full_name(d: &LfmDriver) -> String {
    format!("{} {}", d.first_name.trim(), d.last_name.trim())
        .trim()
        .to_string()
}
