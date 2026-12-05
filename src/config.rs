use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub acc_host: String,
    pub acc_port: u16,
    pub acc_connection_password: String,
    pub acc_command_password: String,

    pub obs_host: String,
    pub obs_port: u16,
    pub obs_password: String,

    pub before_s: f32,
    pub after_s: f32,
    pub preroll_s: f32,

    pub my_steam_id: String,
    pub last_race_id: String,
    pub last_split: i64,

    /// Kamera für die Pflichtsichten ("Kameraset/Kamera"), laut Guideline Far Chase (3 × F1)
    pub cam_chase: String,
    /// Cockpit mit sichtbarem Lenkrad
    pub cam_cockpit: String,
    /// Optionale Sicht von oben
    pub cam_top: String,

    pub pause_between_views: bool,
    pub standings_tab_s: f32,
    /// TAB schaltet die Standings um (statt halten)
    pub standings_toggle: bool,
    /// Klick ins freie Bild zum Ausblenden der Replay-Leiste: Höhe als Anteil der Fensterhöhe
    pub free_click_y: f32,
    /// Sicht von oben mit der freien Kamera (F7) statt cam_top
    pub top_f7: bool,
    pub f7_mouse_px: i32,
    /// Seitliche Drehung der F7-Kamera vor dem Neigen (px, positiv = rechts)
    pub f7_yaw_px: i32,
    pub f7_back_ms: u64,
    /// F7-Kamera von Hand einstellen (Hinweisfenster) statt automatisch
    pub f7_manual: bool,
    pub focus_acc: bool,
    pub hud_page: String,
    /// Play/Pause im Replay (einzige Replay-Taste in ACC)
    pub key_play_pause: crate::keys::KeyCombo,
    /// Fallback für gespeicherte Replays: Replay-Leiste per Pfeiltasten + Enter bedienen
    pub use_replay_bar: bool,
    /// Pause zwischen den Tastendrücken auf der Leiste (ms)
    pub bar_gap_ms: u64,
    /// "auto" | "keys" | "api"
    pub replay_mode: String,

    /// "single" | "multi" | "blue"
    pub record_mode: String,
    /// Blaue Flagge: so oft „Speed >“ in der Replay-Leiste
    pub blue_speed_steps: u32,
    /// Fertige Aufnahme automatisch umbenennen
    pub rename_files: bool,
    /// OBS-Szene, die vor der Aufnahme aktiviert wird (leer = nicht ändern)
    pub obs_scene: String,
    /// Globales Tastenkürzel F9
    pub hotkey_f9: bool,
    /// Bestätigungston bei F9
    pub f9_sound: bool,
    /// Einblendung über ACC bei F9
    pub f9_toast: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            acc_host: "127.0.0.1".into(),
            acc_port: 9000,
            acc_connection_password: "asd".into(),
            acc_command_password: String::new(),
            obs_host: "127.0.0.1".into(),
            obs_port: 4455,
            obs_password: String::new(),
            before_s: 10.0,
            after_s: 10.0,
            preroll_s: 3.0,
            my_steam_id: String::new(),
            last_race_id: String::new(),
            last_split: 1,
            cam_chase: "Drivable/FarChase".into(),
            cam_cockpit: "Drivable/Cockpit".into(),
            cam_top: "Helicam/Helicam".into(),
            pause_between_views: true,
            standings_tab_s: 3.0,
            standings_toggle: false,
            free_click_y: 0.35,
            top_f7: true,
            f7_mouse_px: 4000,
            f7_yaw_px: 650,
            f7_back_ms: 3000,
            f7_manual: false,
            focus_acc: true,
            hud_page: String::new(),
            key_play_pause: crate::keys::KeyCombo::default(),
            use_replay_bar: true,
            bar_gap_ms: 80,
            replay_mode: "auto".into(),
            record_mode: "single".into(),
            blue_speed_steps: 1,
            rename_files: true,
            obs_scene: String::new(),
            hotkey_f9: true,
            f9_sound: true,
            f9_toast: true,
        }
    }
}

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("LFM Report Recorder").join("config.json"))
}

impl Config {
    pub fn load() -> Config {
        path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = path() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, serde_json::to_string_pretty(self).unwrap());
        }
    }
}

/// "Set/Kamera" aufteilen
pub fn split_cam(s: &str) -> (String, String) {
    match s.split_once('/') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (String::new(), s.to_string()),
    }
}

fn history_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("LFM Report Recorder").join("reports.json"))
}

/// Eine fertige Aufnahme (für den Report-Zähler)
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ReportEntry {
    pub race_id: String,
    pub split: i64,
    pub event: String,
    pub reported: String,
    pub file: String,
    /// Unix-Zeit (s)
    pub created: u64,
}

pub fn load_history() -> Vec<ReportEntry> {
    history_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_history(h: &[ReportEntry]) {
    if let Some(p) = history_path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, serde_json::to_string_pretty(h).unwrap());
    }
}
