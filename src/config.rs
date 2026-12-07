use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Letzter Fehler beim Laden/Speichern von Einstellungen oder Report-Zähler (wird in der Oberfläche angezeigt)
static WARNING: Mutex<Option<String>> = Mutex::new(None);

pub fn warning() -> Option<String> {
    WARNING.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn clear_warning() {
    *WARNING.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn set_warning(msg: String) {
    *WARNING.lock().unwrap_or_else(|e| e.into_inner()) = Some(msg);
}

/// Liest eine JSON-Datei. Fehlt sie, gibt es die Standardwerte. Ist sie unlesbar oder beschädigt,
/// wird sie als `*.defekt` gesichert (damit sie beim nächsten Speichern nicht verloren geht)
/// und eine Warnung gesetzt.
fn load_json<T: serde::de::DeserializeOwned + Default>(path: Option<PathBuf>) -> T {
    let Some(p) = path else { return T::default() };
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(e) => {
            set_warning(format!("{} konnte nicht gelesen werden: {e}", p.display()));
            return T::default();
        }
    };
    match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            let backup = p.with_extension("json.defekt");
            let saved = std::fs::copy(&p, &backup).is_ok();
            set_warning(format!(
                "{} ist beschädigt ({e}) – Standardwerte geladen.{}",
                p.display(),
                if saved { format!(" Die alte Datei liegt unter {}.", backup.display()) } else { String::new() }
            ));
            T::default()
        }
    }
}

/// Schreibt erst in eine temporäre Datei und ersetzt dann das Original, damit ein Abbruch
/// mitten im Schreiben keine halbe Datei hinterlässt.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

fn save_json<T: Serialize + ?Sized>(path: Option<PathBuf>, value: &T) {
    let Some(p) = path else {
        set_warning("Einstellungsordner (%APPDATA%) nicht gefunden – nichts gespeichert".into());
        return;
    };
    let result = serde_json::to_string_pretty(value)
        .map_err(|e| e.to_string())
        .and_then(|s| write_atomic(&p, s.as_bytes()).map_err(|e| e.to_string()));
    if let Err(e) = result {
        set_warning(format!("{} konnte nicht gespeichert werden: {e}", p.display()));
    }
}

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
        load_json(path())
    }

    pub fn save(&self) {
        save_json(path(), self)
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
    load_json(history_path())
}

pub fn save_history(h: &[ReportEntry]) {
    save_json(history_path(), h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_file_is_backed_up_and_atomic_write_works() {
        let dir = std::env::temp_dir().join(format!("lfmrr_cfg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.json");

        // fehlt: Standardwerte, keine Warnung
        clear_warning();
        let c: Config = load_json(Some(p.clone()));
        assert_eq!(c.obs_port, 4455);
        assert!(warning().is_none());

        // gespeichert und wieder gelesen
        let mut c = Config::default();
        c.obs_port = 1234;
        save_json(Some(p.clone()), &c);
        let c2: Config = load_json(Some(p.clone()));
        assert_eq!(c2.obs_port, 1234);
        assert!(!dir.join("config.json.tmp").exists());

        // beschädigt: Standardwerte, Sicherung, Warnung
        std::fs::write(&p, "{ kaputt").unwrap();
        let c3: Config = load_json(Some(p.clone()));
        assert_eq!(c3.obs_port, 4455);
        assert_eq!(std::fs::read_to_string(dir.join("config.json.defekt")).unwrap(), "{ kaputt");
        assert!(warning().unwrap().contains("beschädigt"));
        clear_warning();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
