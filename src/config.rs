use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Last error while loading/saving the settings or the report counter (shown in the UI)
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

/// Reads a JSON file. If it is missing, the defaults are used. If it is unreadable or corrupt,
/// it is backed up as `*.broken` (so it is not lost on the next save)
/// and a warning is set.
fn load_json<T: serde::de::DeserializeOwned + Default>(path: Option<PathBuf>) -> T {
    let Some(p) = path else { return T::default() };
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(e) => {
            set_warning(format!("Could not read {}: {e}", p.display()));
            return T::default();
        }
    };
    match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            let backup = p.with_extension("json.broken");
            let saved = std::fs::copy(&p, &backup).is_ok();
            set_warning(format!(
                "{} is corrupt ({e}) – loaded the defaults.{}",
                p.display(),
                if saved { format!(" The old file was saved as {}.", backup.display()) } else { String::new() }
            ));
            T::default()
        }
    }
}

/// Writes to a temporary file first and then replaces the original, so an interruption
/// in the middle of writing does not leave a half-written file.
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
        set_warning("Settings folder (%APPDATA%) not found – nothing saved".into());
        return;
    };
    let result = serde_json::to_string_pretty(value)
        .map_err(|e| e.to_string())
        .and_then(|s| write_atomic(&p, s.as_bytes()).map_err(|e| e.to_string()));
    if let Err(e) = result {
        set_warning(format!("Could not save {}: {e}", p.display()));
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

    /// Camera for the mandatory views ("camera set/camera"), per the guideline Far Chase (3 × F1)
    pub cam_chase: String,
    /// Cockpit with a visible steering wheel
    pub cam_cockpit: String,
    /// Optional top view
    pub cam_top: String,

    pub pause_between_views: bool,
    pub standings_tab_s: f32,
    /// TAB toggles the standings (instead of holding)
    pub standings_toggle: bool,
    /// Click into the free picture area to hide the replay bar: height as a share of the window height
    pub free_click_y: f32,
    /// Top view with the free camera (F7) instead of cam_top
    pub top_f7: bool,
    pub f7_mouse_px: i32,
    /// Sideways rotation of the F7 camera before tilting (px, positive = right)
    pub f7_yaw_px: i32,
    pub f7_back_ms: u64,
    /// Mouse wheel notches up before moving up (faster F7 camera)
    pub f7_wheel: i32,
    /// Adjust the F7 camera by hand (prompt window) instead of automatically
    pub f7_manual: bool,
    pub focus_acc: bool,
    pub hud_page: String,
    /// Play/Pause in the replay (the only replay key in ACC)
    pub key_play_pause: crate::keys::KeyCombo,
    /// Fallback for saved replays: operate the replay bar with arrow keys + Enter
    pub use_replay_bar: bool,
    /// Pause between key presses on the bar (ms)
    pub bar_gap_ms: u64,
    pub replay_mode: ReplayMode,

    pub record_mode: RecordMode,
    /// Blue flag: how often to press "Speed >" in the replay bar
    pub blue_speed_steps: u32,
    /// Rename the finished recording automatically
    pub rename_files: bool,
    /// Template for the file name (placeholders see naming.rs)
    pub file_template: String,
    /// Template for the subfolder per event (empty = no subfolder)
    pub folder_template: String,
    /// OBS scene activated before recording (empty = don't change)
    pub obs_scene: String,
    /// Global F9 hotkey
    pub hotkey_f9: bool,
    /// Confirmation sound on F9
    pub f9_sound: bool,
    /// Volume of the confirmation sound in percent
    pub f9_volume: u8,
    /// Overlay on top of ACC on F9
    pub f9_toast: bool,
}

/// Recording mode. Stored as text in config.json ("single" | "multi" | "blue");
/// unknown values become `Single` so an old or hand-edited file stays readable.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(from = "String", into = "String")]
pub enum RecordMode {
    #[default]
    Single,
    Multi,
    Blue,
}

impl From<String> for RecordMode {
    fn from(s: String) -> Self {
        match s.as_str() {
            "multi" => RecordMode::Multi,
            "blue" => RecordMode::Blue,
            _ => RecordMode::Single,
        }
    }
}

impl From<RecordMode> for String {
    fn from(m: RecordMode) -> String {
        match m {
            RecordMode::Single => "single",
            RecordMode::Multi => "multi",
            RecordMode::Blue => "blue",
        }
        .into()
    }
}

/// Replay control. Stored as text in config.json ("auto" | "keys" | "api").
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(from = "String", into = "String")]
pub enum ReplayMode {
    /// Detect a saved replay and use the keyboard then, otherwise direct commands
    #[default]
    Auto,
    /// Keyboard and replay bar only
    Keys,
    /// Direct commands via the broadcasting API only
    Api,
}

impl From<String> for ReplayMode {
    fn from(s: String) -> Self {
        match s.as_str() {
            "keys" => ReplayMode::Keys,
            "api" => ReplayMode::Api,
            _ => ReplayMode::Auto,
        }
    }
}

impl From<ReplayMode> for String {
    fn from(m: ReplayMode) -> String {
        match m {
            ReplayMode::Auto => "auto",
            ReplayMode::Keys => "keys",
            ReplayMode::Api => "api",
        }
        .into()
    }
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
            preroll_s: 7.0,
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
            f7_back_ms: 6000,
            f7_wheel: 6,
            f7_manual: false,
            focus_acc: true,
            hud_page: String::new(),
            key_play_pause: crate::keys::KeyCombo::default(),
            use_replay_bar: true,
            bar_gap_ms: 80,
            replay_mode: ReplayMode::Auto,
            record_mode: RecordMode::Single,
            blue_speed_steps: 1,
            rename_files: true,
            file_template: crate::naming::DEFAULT_FILE_TEMPLATE.into(),
            folder_template: crate::naming::DEFAULT_FOLDER_TEMPLATE.into(),
            obs_scene: String::new(),
            hotkey_f9: true,
            f9_sound: true,
            f9_volume: 30,
            f9_toast: true,
        }
    }
}

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("LFM Report Recorder").join("config.json"))
}

impl Config {
    pub fn load() -> Config {
        let mut c: Config = load_json(path());
        c.migrate_templates();
        c
    }

    /// Up to 0.10 the default templates used German placeholder names. Unchanged default templates
    /// are switched to the new English defaults; customised templates are kept (the German names
    /// still work there).
    fn migrate_templates(&mut self) {
        if self.file_template == "Report_{rennen}_{split}_{beteiligte}_{modus}_{zeit}" {
            self.file_template = crate::naming::DEFAULT_FILE_TEMPLATE.into();
        }
        if self.folder_template == "{datum}_{event}_{strecke}" {
            self.folder_template = crate::naming::DEFAULT_FOLDER_TEMPLATE.into();
        }
    }

    pub fn save(&self) {
        save_json(path(), self)
    }
}

/// Split "set/camera"
pub fn split_cam(s: &str) -> (String, String) {
    match s.split_once('/') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (String::new(), s.to_string()),
    }
}

fn history_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("LFM Report Recorder").join("reports.json"))
}

/// A finished recording (for the report counter)
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ReportEntry {
    pub race_id: String,
    pub split: i64,
    pub event: String,
    pub reported: String,
    pub file: String,
    /// Unix time (s)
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
    fn preroll_defaults_and_saved_settings() {
        let missing: Config = serde_json::from_str("{}").unwrap();
        let saved: Config = serde_json::from_str(r#"{"preroll_s":2.0}"#).unwrap();
        assert_eq!(missing.preroll_s, 7.0);
        assert_eq!(saved.preroll_s, 2.0);
    }

    #[test]
    fn broken_file_is_backed_up_and_atomic_write_works() {
        let dir = std::env::temp_dir().join(format!("lfmrr_cfg_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("config.json");

        // missing: defaults, no warning
        clear_warning();
        let c: Config = load_json(Some(p.clone()));
        assert_eq!(c.obs_port, 4455);
        assert!(warning().is_none());

        // saved and read back
        let mut c = Config::default();
        c.obs_port = 1234;
        save_json(Some(p.clone()), &c);
        let c2: Config = load_json(Some(p.clone()));
        assert_eq!(c2.obs_port, 1234);
        assert!(!dir.join("config.json.tmp").exists());

        // modes stay stored as text and unknown values don't break loading
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("\"record_mode\": \"single\"") && text.contains("\"replay_mode\": \"auto\""));
        let c4: Config = serde_json::from_str(r#"{"record_mode": "blue", "replay_mode": "nonsense"}"#).unwrap();
        assert_eq!(c4.record_mode, RecordMode::Blue);
        assert_eq!(c4.replay_mode, ReplayMode::Auto);
        // an older config.json without name templates gets the default templates
        let c5: Config = serde_json::from_str(r#"{"rename_files": false, "obs_port": 4444}"#).unwrap();
        assert!(!c5.rename_files);
        assert_eq!(c5.file_template, crate::naming::DEFAULT_FILE_TEMPLATE);
        assert_eq!(c5.folder_template, crate::naming::DEFAULT_FOLDER_TEMPLATE);
        // unchanged German default templates are migrated, customised ones are kept
        let mut c6: Config = serde_json::from_str(r#"{"file_template": "Report_{rennen}_{split}_{beteiligte}_{modus}_{zeit}", "folder_template": "{event}"}"#).unwrap();
        c6.migrate_templates();
        assert_eq!(c6.file_template, crate::naming::DEFAULT_FILE_TEMPLATE);
        assert_eq!(c6.folder_template, "{event}");

        // corrupt: defaults, backup, warning
        std::fs::write(&p, "{ broken").unwrap();
        let c3: Config = load_json(Some(p.clone()));
        assert_eq!(c3.obs_port, 4455);
        assert_eq!(std::fs::read_to_string(dir.join("config.json.broken")).unwrap(), "{ broken");
        assert!(warning().unwrap().contains("corrupt"));
        clear_warning();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

pub fn load_incidents() -> crate::incidents::Archive {
    load_json(path().map(|p| p.with_file_name("incidents.json")))
}

pub fn save_incidents(data: &crate::incidents::Archive) {
    save_json(path().map(|p| p.with_file_name("incidents.json")), data)
}
