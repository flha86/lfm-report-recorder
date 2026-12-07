#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#![allow(dead_code)]

mod acc;
mod config;
mod hotkey;
mod keys;
mod lfm;
mod lock;
mod naming;
mod obs;
mod preflight;
mod recorder;
mod theme;

use acc::{AccClient, AccConfig, AccState};
use config::{Config, RecordMode, ReplayMode, split_cam};
use eframe::egui::{self, FontId, RichText};
use theme::{ACCENT, MUTED, TEXT, DANGER, WARN, Pulse};
use lfm::{LfmDriver, LfmSession};

use recorder::{Job, Plan, Segment, View, fmt_time};
use config::ReportEntry;
use std::sync::mpsc::{Receiver, channel};
use std::collections::HashMap;
use std::sync::Arc;
use lock::LockExt;
use std::time::{Duration, Instant};

const MAX_VIDEO_S: f32 = 180.0;

fn main() -> eframe::Result<()> {
    #[allow(unused_mut)]
    let mut size = [1040.0, 880.0];
    #[cfg(debug_assertions)]
    if let Some(h) = std::env::var("LFMRR_H").ok().and_then(|h| h.parse().ok()) {
        size[1] = h; // nur für Screenshots im Debug-Build
    }
    #[cfg(debug_assertions)]
    if let Some(w) = std::env::var("LFMRR_W").ok().and_then(|w| w.parse().ok()) {
        size[0] = w;
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(concat!("LFM Report Recorder (ACC) – v", env!("CARGO_PKG_VERSION")))
            .with_inner_size(size)
            .with_min_inner_size([720.0, 560.0])
            .with_icon(egui::IconData {
                rgba: include_bytes!("../assets/icon_256.rgba").to_vec(),
                width: 256,
                height: 256,
            }),
        ..Default::default()
    };
    eframe::run_native(
        "LFM Report Recorder",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Record,
    Settings,
    Guideline,
    Changelog,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    None,
    Extra,
}

struct App {
    cfg: Config,
    acc: Option<Arc<AccClient>>,
    acc_info: String,

    race_id_input: String,
    split: i64,
    session: Option<LfmSession>,
    lfm_status: String,
    lfm_rx: Option<Receiver<Result<LfmSession, String>>>,
    /// Fahrzeugliste aus ACC angefordert – wird nach kurzer Wartezeit übernommen
    acc_list_pending: Option<Instant>,
    acc_list_last_request: Instant,
    /// Manuelle Zuordnung Startnummer -> ACC-Fahrzeugindex (über den Fokus in ACC)
    manual_map: HashMap<i32, u16>,
    /// Wartet auf einen Tastendruck für die Play/Pause-Belegung
    capturing_key: bool,
    /// Ergebnis des letzten Replay-Tests (Diagnose)
    test_result: Arc<std::sync::Mutex<String>>,
    test_focus_idx: i32,

    me: Option<i32>,
    reported: Option<i32>,
    third_party: bool,
    involved_other: Option<i32>,
    /// Fahrernamen für den Dateinamen: [ich, gemeldet, zweiter Beteiligter]
    /// (mit LFM aus der Entrylist gewählt, sonst von Hand eingegeben)
    names: [String; 3],
    extra: Vec<(i32, Role)>,
    cockpit_views: bool,
    top_view: bool,

    obs_status: String,
    obs_rx: Option<Receiver<Result<ObsInfo, String>>>,
    obs_scenes: Vec<String>,
    obs_current_scene: String,
    obs_dir: String,
    /// Startcheck ohne Aufnahme (Knopf „Startcheck“)
    check_rx: Option<Receiver<Vec<preflight::CheckItem>>>,
    check_result: Option<Vec<preflight::CheckItem>>,

    /// Mehrere Vorfälle: Replay-Zeitpunkte (ms)
    markers: Vec<f32>,
    /// Blaue Flagge: Start/Ende der Runde (ms)
    blue_start: Option<f32>,
    blue_end: Option<f32>,
    f9_rx: Option<Receiver<()>>,
    f9_status: String,
    f9_pending: u32,
    /// Rückmeldung zu F9/Markierungen: Zeitpunkt, Text, Erfolg, per Tastenkürzel ausgelöst
    f9_flash: Option<(Instant, String, bool, bool)>,
    history: Vec<ReportEntry>,
    /// Wird nach erfolgreicher Aufnahme in die Historie übernommen
    pending_report: Option<ReportEntry>,

    job: Option<Job>,
    /// Ende des aktuellen Jobs schon gemeldet (Ton/Einblendung „Aufnahme beendet“)
    job_notified: bool,
    tab: Tab,
    logo: egui::TextureHandle,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        theme::install(&cc.egui_ctx);
        let logo = cc.egui_ctx.load_texture(
            "lfm-logo",
            egui::ColorImage::from_rgba_unmultiplied([165, 64], include_bytes!("../assets/lfm_logo_h64.rgba")),
            egui::TextureOptions::LINEAR,
        );
        let cfg = Config::load();
        let mut app = App {
            race_id_input: cfg.last_race_id.clone(),
            split: cfg.last_split.max(1),
            cfg,
            acc: None,
            acc_info: String::new(),
            session: None,
            lfm_status: String::new(),
            lfm_rx: None,
            acc_list_pending: None,
            acc_list_last_request: Instant::now(),
            manual_map: HashMap::new(),
            capturing_key: false,
            test_result: Arc::new(std::sync::Mutex::new(String::new())),
            test_focus_idx: -1,
            me: None,
            reported: None,
            third_party: false,
            involved_other: None,
            names: Default::default(),
            extra: Vec::new(),
            cockpit_views: false,
            top_view: false,
            obs_status: String::new(),
            obs_rx: None,
            obs_scenes: Vec::new(),
            obs_current_scene: String::new(),
            obs_dir: String::new(),
            check_rx: None,
            check_result: None,
            markers: Vec::new(),
            blue_start: None,
            blue_end: None,
            f9_rx: None,
            f9_status: String::new(),
            f9_pending: 0,
            f9_flash: None,
            history: config::load_history(),
            pending_report: None,
            job: None,
            job_notified: false,
            tab: Tab::Record,
            logo,
        };
        // Nur für Screenshots im Debug-Build: Beispieldaten und Start-Reiter per Umgebungsvariable
        #[cfg(debug_assertions)]
        if std::env::var("LFMRR_DEMO").is_ok() {
            let mut sess = LfmSession { event_name: "Demo".into(), split: 1, split_count: 1, ..Default::default() };
            for (rn, f, l) in [(17, "Florian", "Hammerl"), (44, "Max", "Mustermann"), (9, "Erika", "Beispiel")] {
                sess.drivers.push(LfmDriver { race_number: rn, first_name: f.into(), last_name: l.into(), car_class: "GT3".into(), ..Default::default() });
            }
            app.manual_map.insert(17, 7);
            app.manual_map.insert(44, 4);
            app.me = Some(17);
            app.reported = Some(44);
            app.cockpit_views = true;
            app.session = Some(sess);
            if let Ok(m) = std::env::var("LFMRR_MODE") {
                app.cfg.record_mode = RecordMode::from(m);
                app.markers = vec![312_400.0, 845_900.0, 1_402_100.0];
                app.blue_start = Some(1_200_000.0);
                app.blue_end = Some(1_302_500.0);
            }
        }
        #[cfg(debug_assertions)]
        if std::env::var("LFMRR_PROMPT").is_ok() {
            app.job = Some(Job {
                progress: Arc::new(std::sync::Mutex::new(recorder::Progress {
                    running: true,
                    prompt: Some(recorder::F7_PROMPT.into()),
                    ..Default::default()
                })),
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            });
        }
        #[cfg(debug_assertions)]
        if std::env::var("LFMRR_TOAST").is_ok() {
            app.f9_flash = Some((Instant::now() + Duration::from_secs(30), "Vorfall 2 markiert · 14:05.9".into(), true, true));
        }
        #[cfg(debug_assertions)]
        if let Ok(t) = std::env::var("LFMRR_TAB") {
            app.tab = match t.as_str() {
                "settings" => Tab::Settings,
                "guideline" => Tab::Guideline,
                "changelog" => Tab::Changelog,
                _ => Tab::Record,
            };
        }
        app.connect_acc();
        if app.cfg.hotkey_f9 {
            let ctx = cc.egui_ctx.clone();
            let (rx, st) = hotkey::spawn_f9(move || ctx.request_repaint());
            match st {
                Ok(()) => app.f9_rx = Some(rx),
                Err(e) => app.f9_status = e,
            }
        }
        app.test_obs();
        app
    }

    fn connect_acc(&mut self) {
        if let Some(old) = self.acc.take() {
            old.disconnect();
        }
        let cfg = AccConfig {
            host: self.cfg.acc_host.clone(),
            port: self.cfg.acc_port,
            connection_password: self.cfg.acc_connection_password.clone(),
            command_password: self.cfg.acc_command_password.clone(),
        };
        match AccClient::connect(&cfg) {
            Ok(c) => {
                self.acc = Some(c);
                self.acc_info = "Warte auf ACC …".into();
            }
            Err(e) => self.acc_info = e,
        }
    }

    fn acc_state(&self) -> AccState {
        self.acc.as_ref().map(|a| a.snapshot()).unwrap_or_default()
    }

    fn load_entrylist(&mut self) {
        let Some(id) = parse_race_id(&self.race_id_input) else {
            self.lfm_status = "Bitte eine gültige Session-ID eingeben".into();
            return;
        };
        self.cfg.last_race_id = self.race_id_input.clone();
        self.cfg.last_split = self.split;
        self.cfg.save();
        let split = self.split;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(lfm::fetch_session(id, split));
        });
        self.lfm_rx = Some(rx);
        self.lfm_status = format!("Lade Session {id}, Split {split} …");
    }

    fn driver(&self, rn: i32) -> Option<&LfmDriver> {
        self.session
            .as_ref()
            .and_then(|s| s.drivers.iter().find(|d| d.race_number == rn))
    }

    fn driver_name(&self, rn: i32) -> String {
        self.driver(rn)
            .map(|d| format!("{} {}", d.first_name, d.last_name))
            .unwrap_or_else(|| format!("#{rn}"))
    }

    /// Sichten in Guideline-Reihenfolge zusammenstellen: (Beschriftung, Startnummer, Kamera)
    fn planned_views(&self) -> Vec<(String, i32, String)> {
        let mut v = Vec::new();
        let chase = self.cfg.cam_chase.clone();
        let mut involved: Vec<(String, i32)> = Vec::new();
        if self.third_party {
            if let Some(r) = self.reported {
                involved.push(("Verursacher".into(), r));
            }
            if let Some(o) = self.involved_other {
                involved.push(("Betroffener".into(), o));
            }
            for (label, rn) in &involved {
                v.push((format!("{label}: {} – Far Chase", self.driver_name(*rn)), *rn, chase.clone()));
            }
            if let Some(me) = self.me {
                v.push((format!("Ich (Drittpartei): {} – Far Chase", self.driver_name(me)), me, chase.clone()));
            }
        } else {
            if let Some(me) = self.me {
                involved.push(("Ich".into(), me));
            }
            if let Some(r) = self.reported {
                involved.push(("Gemeldet".into(), r));
            }
            for (label, rn) in &involved {
                v.push((format!("{label}: {} – Far Chase", self.driver_name(*rn)), *rn, chase.clone()));
            }
        }
        for (rn, role) in &self.extra {
            if *role == Role::Extra {
                v.push((format!("Zusatz: {} – Far Chase", self.driver_name(*rn)), *rn, chase.clone()));
            }
        }
        if self.cockpit_views {
            for (label, rn) in &involved {
                v.push((format!("{label}: {} – Cockpit", self.driver_name(*rn)), *rn, self.cfg.cam_cockpit.clone()));
            }
        }
        if self.top_view {
            if let Some(r) = self.reported {
                let cam = if self.cfg.top_f7 { "F7".to_string() } else { self.cfg.cam_top.clone() };
                v.push((format!("Verursacher: {} – von oben (optional)", self.driver_name(r)), r, cam));
            }
        }
        // Doppelte Sichten entfernen
        let mut seen = std::collections::HashSet::new();
        v.retain(|(_, rn, cam)| seen.insert((*rn, cam.clone())));
        v
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.lfm_rx {
            if let Ok(res) = rx.try_recv() {
                self.lfm_rx = None;
                match res {
                    Ok(s) => {
                        self.lfm_status = format!(
                            "LFM: {} · {} · {} · Split {}/{} · {} Fahrer",
                            s.event_name, s.track_name, s.race_date, s.split, s.split_count, s.drivers.len()
                        );
                        let sid = self.cfg.my_steam_id.trim().trim_start_matches('S').to_string();
                        let me = if sid.is_empty() {
                            None
                        } else {
                            s.drivers.iter().find(|d| d.steam_id == sid).map(|d| d.race_number)
                        };
                        self.apply_session(s, me);
                    }
                    Err(e) => {
                        self.lfm_status = e;
                        self.session = None;
                    }
                }
            }
        }
        if let Some(t) = self.acc_list_pending {
            // Warten, bis ACC Fahrzeugdaten geschickt hat (max. 6 s). Danach noch kurz,
            // damit auch die restlichen Fahrzeuge der Liste ankommen.
            let st = self.acc_state();
            let known = st.known_cars();
            let ready = known > 0 && known == st.cars.len() && t.elapsed() > Duration::from_millis(800);
            if !ready && t.elapsed() < Duration::from_secs(6) {
                // alle 1,5 s erneut nachfragen
                if self.acc_list_last_request.elapsed() > Duration::from_millis(1500) {
                    if let Some(a) = &self.acc {
                        let _ = a.request_entry_list();
                    }
                    self.acc_list_last_request = Instant::now();
                }
            } else {
                self.acc_list_pending = None;
                match session_from_acc(&st) {
                    Some(s) => {
                        self.lfm_status = format!(
                            "Fahrzeugliste aus dem ACC-Replay · {} · {} Fahrzeuge (ohne LFM)",
                            if s.track_name.is_empty() { "–" } else { &s.track_name },
                            s.drivers.len()
                        );
                        self.apply_session(s, None);
                    }
                    None => {
                        self.lfm_status = format!(
                            "ACC hat keine Fahrzeuge gemeldet (Entry-List-Pakete: {}, Fahrzeugdaten: {}, Car-Updates: {}{}). Bei gespeicherten Replays liefert ACC keine Fahrzeugliste – Fahrzeuge dann unten über „Fokus übernehmen“ zuordnen.",
                            st.packet_counts[4],
                            st.packet_counts[6],
                            st.packet_counts[3],
                            st.last_parse_error.as_ref().map(|e| format!(", Fehler: {e}")).unwrap_or_default()
                        );
                    }
                }
            }
        }
        if let Some(rx) = &self.obs_rx {
            if let Ok(res) = rx.try_recv() {
                self.obs_rx = None;
                self.obs_status = match res {
                    Ok(info) => {
                        self.obs_scenes = info.scenes;
                        self.obs_current_scene = info.current;
                        self.obs_dir = info.dir;
                        info.status
                    }
                    Err(e) => e,
                };
            }
        }
        if let Some(rx) = &self.check_rx {
            if let Ok(items) = rx.try_recv() {
                self.check_rx = None;
                self.check_result = Some(items);
            }
        }
        if let Some(rx) = &self.f9_rx {
            while rx.try_recv().is_ok() {
                self.f9_pending += 1;
            }
        }
        // Ende einer Aufnahme melden – erst wenn der Ablauf ganz fertig ist (inkl. Zurückstellen von
        // Tempo, Mausrad und Anhalten des Replays), gleiche Einblendung wie bei F9
        if let (Some(j), false) = (&self.job, self.job_notified) {
            let g = j.progress.lock_ok();
            if !g.running {
                let cancelled = j.cancel.load(std::sync::atomic::Ordering::SeqCst);
                let (msg, ok) = if cancelled {
                    ("Aufnahme abgebrochen".to_string(), false)
                } else if g.output_path.is_some() {
                    (if g.dry_run { "Probelauf beendet" } else { "Aufnahme beendet" }.to_string(), true)
                } else if let Some(e) = g.error.as_ref().filter(|e| e.starts_with("Startcheck")) {
                    (format!("Nicht gestartet – {e}"), false)
                } else {
                    ("Aufnahme fehlgeschlagen – Protokoll prüfen".to_string(), false)
                };
                drop(g);
                self.job_notified = true;
                self.f9_feedback(msg, ok, true);
            }
        }
        // Fertige Aufnahme in den Report-Zähler übernehmen
        if let (Some(j), true) = (&self.job, self.pending_report.is_some()) {
            let g = j.progress.lock_ok();
            if !g.running {
                let done = g.output_path.clone();
                drop(g);
                let mut e = self.pending_report.take().unwrap();
                if let Some(path) = done {
                    e.file = path;
                    self.history.push(e);
                    config::save_history(&self.history);
                }
            }
        }
    }

    /// Anzahl bereits aufgenommener Reports für das aktuelle Rennen (LFM-Session)
    fn reports_this_race(&self) -> Vec<&ReportEntry> {
        let Some(s) = &self.session else { return Vec::new() };
        if s.race_id == 0 {
            return Vec::new();
        }
        let id = s.race_id.to_string();
        self.history.iter().filter(|e| e.race_id == id).collect()
    }

    /// Aufzunehmende Ausschnitte je nach Modus
    fn segments(&self, acc: &AccState) -> Vec<Segment> {
        let (b, a) = (self.cfg.before_s * 1000.0, self.cfg.after_s * 1000.0);
        match self.cfg.record_mode {
            RecordMode::Multi => {
                let mut m = self.markers.clone();
                m.sort_by(|x, y| x.partial_cmp(y).unwrap());
                // Überlappende oder sehr dicht folgende Vorfälle zu einem Ausschnitt zusammenfassen
                let gap = self.cfg.preroll_s.max(1.0) * 1000.0 + 3000.0;
                let mut out: Vec<Segment> = Vec::new();
                for t in m {
                    let (st, en) = ((t - b).max(0.0), t + a);
                    match out.last_mut() {
                        Some(last) if st <= last.end_ms + gap => last.end_ms = last.end_ms.max(en),
                        _ => out.push(Segment { start_ms: st, end_ms: en, label: String::new() }),
                    }
                }
                for (i, sg) in out.iter_mut().enumerate() {
                    sg.label = format!("Vorfall {}", i + 1);
                }
                out
            }
            RecordMode::Blue => match (self.blue_start, self.blue_end) {
                (Some(s), Some(e)) if e > s => vec![Segment { start_ms: s, end_ms: e, label: "Blaue Flagge".into() }],
                _ => Vec::new(),
            },
            _ => {
                let t = acc.realtime.current_time_ms();
                vec![Segment { start_ms: (t - b).max(0.0), end_ms: t + a, label: String::new() }]
            }
        }
    }

    /// Wiedergabe-Faktor: ACC erhöht pro „Speed >“ um ×1 (×1 … ×8)
    fn speed_factor(&self) -> f32 {
        if self.cfg.record_mode == RecordMode::Blue { 1.0 + self.cfg.blue_speed_steps.min(7) as f32 } else { 1.0 }
    }

    /// Angaben für Dateiname und Event-Ordner
    fn name_info(&self, segs: &[Segment], acc: &AccState) -> naming::NameInfo {
        let s = self.session.as_ref();
        let lfm = s.is_some_and(|s| s.race_id != 0);
        let typed = |k: usize| Some(self.names[k].trim().to_string()).filter(|n| !n.is_empty());
        let drv = |rn: Option<i32>, k: usize| -> Option<(i32, String)> {
            // Eingetragener Name: mit LFM-Entrylist samt Startnummer, ohne nur der Name
            if let Some(n) = typed(k) {
                return Some((if lfm { rn.filter(|r| *r > 0).unwrap_or(0) } else { 0 }, n));
            }
            rn.map(|r| {
                // LFM: Nachname · Fahrzeugliste aus ACC: Nachname des ersten Fahrers aus „Vorname Nachname / …“
                let name = self
                    .driver(r)
                    .map(|d| {
                        if !d.last_name.is_empty() {
                            d.last_name.clone()
                        } else {
                            let first = d.first_name.split(" / ").next().unwrap_or("");
                            first.split_whitespace().last().unwrap_or("").to_string()
                        }
                    })
                    .unwrap_or_default();
                // Ohne LFM-Entrylist nur der Name, ohne Autonummer
                if !lfm && r > 0 && !name.is_empty() { (0, name) } else { (r, name) }
            })
        };
        let other = if self.third_party { (self.involved_other, 2) } else { (self.me, 0) };
        let t = match self.cfg.record_mode {
            RecordMode::Single => segs.first().map(|s| s.start_ms + self.cfg.before_s * 1000.0),
            _ => segs.first().map(|s| s.start_ms),
        };
        let race_date = s.map(|s| s.race_date.chars().take(10).collect::<String>()).unwrap_or_default();
        naming::NameInfo {
            race_id: s.map(|s| s.race_id).filter(|r| *r != 0),
            split: s.filter(|s| s.race_id != 0).map(|s| s.split),
            // Ohne LFM ist der Event-Name nur ein internes Kürzel („ACC-Replay“, „ACC-Fokus“)
            event: s.filter(|s| s.race_id != 0).map(|s| s.event_name.clone()).unwrap_or_default(),
            track: s.map(|s| s.track_name.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| acc.track_name.clone()),
            date: if race_date.len() == 10 { race_date } else { naming::today() },
            reported: drv(self.reported, 1),
            me: drv(self.me, 0),
            other: drv(other.0, other.1),
            mode: self.cfg.record_mode,
            incidents: segs.len(),
            time_s: t.map(|t| (t / 1000.0).max(0.0) as u64),
        }
    }

    /// Dateiname (ohne Endung) und Event-Ordner der fertigen Aufnahme
    fn file_names(&self, segs: &[Segment], acc: &AccState) -> (String, Option<String>) {
        let info = self.name_info(segs, acc);
        let tpl = if self.cfg.file_template.trim().is_empty() { naming::DEFAULT_FILE_TEMPLATE } else { self.cfg.file_template.as_str() };
        let mut stem = naming::render(tpl, &info);
        if stem.is_empty() {
            stem = "Report".into();
        }
        let folder = naming::render(&self.cfg.folder_template, &info);
        (stem, (!folder.is_empty()).then_some(folder))
    }

    fn apply_session(&mut self, s: LfmSession, me: Option<i32>) {
        self.manual_map.clear();
        self.me = me;
        self.reported = None;
        self.involved_other = None;
        self.names = Default::default();
        self.extra = s.drivers.iter().map(|d| (d.race_number, Role::None)).collect();
        self.session = Some(s);
    }

    /// Fallback ohne LFM: Fahrzeugliste direkt aus ACC anfordern
    fn load_from_acc(&mut self) {
        let Some(a) = &self.acc else {
            self.lfm_status = "Nicht mit ACC verbunden".into();
            return;
        };
        if !a.snapshot().connected {
            self.lfm_status = "Nicht mit ACC verbunden – Replay in ACC öffnen und Verbindung prüfen".into();
            return;
        }
        let _ = a.request_entry_list();
        let _ = a.request_track_data();
        self.acc_list_pending = Some(Instant::now());
        self.acc_list_last_request = Instant::now();
        self.lfm_status = "Lese Fahrzeugliste aus ACC …".into();
    }

    /// Führt einen Replay-Test im Hintergrund aus: ACC in den Vordergrund, Aktion, Vorher/Nachher vergleichen.
    fn run_replay_test(&self, name: &'static str, action: impl FnOnce(&AccClient) -> String + Send + 'static) {
        let Some(acc) = self.acc.clone() else { return };
        let out = self.test_result.clone();
        *out.lock_ok() = format!("{name}: läuft …");
        std::thread::spawn(move || {
            keys::focus_acc();
            std::thread::sleep(Duration::from_millis(400));
            let before = acc.snapshot().realtime;
            let msg = action(&acc);
            std::thread::sleep(Duration::from_millis(800));
            let after = acc.snapshot().realtime;
            *out.lock_ok() = format!(
                "{name}: {msg}\nZeit {} → {}  ·  Fokus {} → {}  ·  Replay-Zeit {:.0} ms / Session-Zeit {:.0} ms",
                fmt_time(before.current_time_ms()),
                fmt_time(after.current_time_ms()),
                before.focused_car_index,
                after.focused_car_index,
                after.replay_session_time_ms,
                after.session_time_ms
            );
        });
    }

    fn test_obs(&mut self) {
        let (h, p, pw) = (self.cfg.obs_host.clone(), self.cfg.obs_port, self.cfg.obs_password.clone());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = obs::Obs::connect(&h, p, &pw).and_then(|mut o| {
                let (active, paused) = o.record_status()?;
                let (scenes, current, dir) = o.info().unwrap_or_default();
                Ok(ObsInfo {
                    status: format!(
                        "✔ OBS verbunden · Aufnahme {}{}",
                        if active { if paused { "pausiert" } else { "läuft" } } else { "bereit" },
                        if current.is_empty() { String::new() } else { format!(" · Szene „{current}“") }
                    ),
                    scenes,
                    current,
                    dir,
                })
            });
            let _ = tx.send(r);
        });
        self.obs_rx = Some(rx);
        self.obs_status = "Teste OBS …".into();
    }

    fn build_plan(&self, acc_state: &AccState, dry_run: bool) -> Plan {
        let mut views = Vec::new();
        for (label, rn, cam) in self.planned_views() {
            let Some(idx) = resolve_car(acc_state, &self.manual_map, rn) else { continue };
            let (set, c) = split_cam(&cam);
            let is_own = self.me == Some(rn);
            let f7 = cam == "F7";
            views.push(View { label, car_index: idx, camera_set: set, camera: c, is_own, f7 });
        }
        let segments = self.segments(acc_state);
        let blue = self.cfg.record_mode == RecordMode::Blue;
        let (stem, folder) = self.file_names(&segments, acc_state);
        let rename = self.cfg.rename_files && !dry_run;
        Plan {
            rename_stem: rename.then_some(stem),
            rename_folder: if rename { folder } else { None },
            segments,
            speed_steps: if blue { self.cfg.blue_speed_steps } else { 0 },
            dry_run,
            obs_scene: self.cfg.obs_scene.clone(),
            views,
            preroll_s: self.cfg.preroll_s.max(1.0),
            pause_between_views: self.cfg.pause_between_views,
            standings_tab_s: self.cfg.standings_tab_s,
            standings_toggle: self.cfg.standings_toggle,
            free_click_y: self.cfg.free_click_y,
            f7_mouse_px: self.cfg.f7_mouse_px,
            f7_yaw_px: self.cfg.f7_yaw_px,
            f7_back_ms: self.cfg.f7_back_ms,
            f7_wheel: self.cfg.f7_wheel,
            f7_manual: self.cfg.f7_manual,
            nav_camera: split_cam(&self.cfg.cam_chase),
            focus_acc: self.cfg.focus_acc,
            hud_page: if self.cfg.hud_page.is_empty() { None } else { Some(self.cfg.hud_page.clone()) },
            obs_host: self.cfg.obs_host.clone(),
            obs_port: self.cfg.obs_port,
            obs_password: self.cfg.obs_password.clone(),
            key_play_pause: self.cfg.key_play_pause.clone(),
            use_bar: self.cfg.use_replay_bar,
            bar_gap_ms: self.cfg.bar_gap_ms,
            keyboard_only: match self.cfg.replay_mode {
                ReplayMode::Keys => true,
                ReplayMode::Api => false,
                // Gespeichertes Replay: ACC meldet keine Fahrzeuge → direkte Befehle wirken nicht
                ReplayMode::Auto => acc_state.realtime.replay_playing && acc_state.known_cars() == 0,
            },
        }
    }

    fn start_job(&mut self, acc_state: &AccState, dry_run: bool) {
        let Some(acc) = self.acc.clone() else { return };
        if !dry_run {
            let s = self.session.as_ref();
            self.pending_report = Some(ReportEntry {
                race_id: s.filter(|s| s.race_id != 0).map(|s| s.race_id.to_string()).unwrap_or_default(),
                split: s.map(|s| s.split).unwrap_or(0),
                event: s.map(|s| s.event_name.clone()).unwrap_or_default(),
                reported: match (self.reported, self.names[1].trim()) {
                    (Some(r), n) if !n.is_empty() && r > 0 => format!("#{r} {n}"),
                    (_, n) if !n.is_empty() => n.to_string(),
                    (r, _) => r.map(|r| format!("#{r} {}", self.driver_name(r))).unwrap_or_default(),
                },
                file: String::new(),
                created: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
            });
        } else {
            self.pending_report = None;
        }
        let plan = self.build_plan(acc_state, dry_run);
        self.cfg.save();
        self.check_result = None;
        self.job = Some(Job::start(plan, acc));
        self.job_notified = false;
    }

    /// Startcheck ohne Aufnahme im Hintergrund (OBS-Verbindung kann ein paar Sekunden dauern)
    fn run_startcheck(&mut self, acc_state: &AccState) {
        let Some(acc) = self.acc.clone() else { return };
        let plan = self.build_plan(acc_state, false);
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let (items, _) = preflight::run(&plan, &acc, false);
            let _ = tx.send(items);
        });
        self.check_rx = Some(rx);
        self.check_result = None;
    }
}

/// Baut eine Fahrerliste aus der Entry-List, die ACC über die Broadcasting-API meldet.
fn session_from_acc(st: &AccState) -> Option<LfmSession> {
    let mut drivers: Vec<LfmDriver> = st
        .cars
        .values()
        .filter(|c| c.race_number > 0 || !c.drivers.is_empty())
        .map(|c| {
            let names: Vec<&str> = c.drivers.iter().map(|d| d.as_str()).filter(|d| !d.is_empty()).collect();
            let name = if names.is_empty() {
                if c.team_name.is_empty() { "Unbekannt".to_string() } else { c.team_name.clone() }
            } else {
                names.join(" / ")
            };
            LfmDriver {
                race_number: c.race_number,
                first_name: name,
                team_name: c.team_name.clone(),
                split: 1,
                car_model: c.car_model as i64,
                ..Default::default()
            }
        })
        .collect();
    if drivers.is_empty() {
        return None;
    }
    drivers.sort_by_key(|d| d.race_number);
    Some(LfmSession {
        race_id: 0,
        event_name: "ACC-Replay".into(),
        track_name: st.track_name.clone(),
        race_date: String::new(),
        split_count: 1,
        split: 1,
        drivers,
    })
}

/// ACC-Fahrzeugindex zu einer Startnummer. Negative Nummern stehen für Fahrzeuge, die nur über den
/// ACC-Fokus bekannt sind (Index = -rn - 1). Sonst: ACC-Entry-List, danach manuelle Zuordnung.
fn resolve_car(acc: &AccState, map: &HashMap<i32, u16>, rn: i32) -> Option<u16> {
    if rn < 0 {
        return Some((-rn - 1) as u16);
    }
    acc.car_index_for_race_number(rn).or_else(|| map.get(&rn).copied())
}

fn focus_label(acc: &AccState, idx: i32) -> String {
    if idx < 0 {
        return "–".into();
    }
    match acc.cars.get(&(idx as u16)) {
        Some(c) if c.race_number > 0 => format!("#{}", c.race_number),
        _ => format!("Index {idx}"),
    }
}

/// Übernimmt das in ACC fokussierte Fahrzeug für eine Rolle (gespeicherte Replays liefern keine Entry-List).
/// - ACC kennt die Startnummer und sie steht in der Liste → Fahrer direkt auswählen
/// - Rolle hat schon einen Fahrer aus der LFM-Liste, der in ACC fehlt → diesen Fahrer mit dem Fahrzeug verknüpfen
/// - sonst → Fahrzeug als „ACC-Index n“ anlegen und auswählen
fn take_focus(
    slot: &mut Option<i32>,
    acc: &AccState,
    session: &mut Option<LfmSession>,
    map: &mut HashMap<i32, u16>,
    extra: &mut Vec<(i32, Role)>,
) {
    let idx = acc.realtime.focused_car_index;
    if idx < 0 {
        return;
    }
    let idx = idx as u16;
    if let Some(c) = acc.cars.get(&idx) {
        if c.race_number > 0
            && session.as_ref().map(|s| s.drivers.iter().any(|d| d.race_number == c.race_number)).unwrap_or(false)
        {
            *slot = Some(c.race_number);
            return;
        }
    }
    if let Some(rn) = *slot {
        if rn > 0 && acc.car_index_for_race_number(rn).is_none() {
            // Andere Fahrer, die schon auf dieses Fahrzeug zeigen, lösen
            map.retain(|k, v| *k == rn || *v != idx);
            map.insert(rn, idx);
            return;
        }
    }
    let rn = -(idx as i32) - 1;
    let s = session.get_or_insert_with(|| LfmSession {
        event_name: "ACC-Fokus".into(),
        split: 1,
        split_count: 1,
        ..Default::default()
    });
    if !s.drivers.iter().any(|d| d.race_number == rn) {
        s.drivers.push(LfmDriver {
            race_number: rn,
            first_name: format!("Fahrzeug ACC-Index {idx}"),
            split: 1,
            ..Default::default()
        });
        extra.push((rn, Role::None));
    }
    *slot = Some(rn);
}

/// ACC meldet die Replay-Zeit erst, wenn das Replay nach dem Laden bzw. Verbinden einmal gelaufen ist.
fn replay_time_unknown(acc: &AccState) -> bool {
    acc.realtime.replay_playing && acc.realtime.current_time_ms() <= 0.0
}

fn parse_race_id(s: &str) -> Option<u64> {
    // Akzeptiert reine ID oder einen LFM-Link – nimmt die längste Ziffernfolge
    s.split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .max_by_key(|p| p.len())
        .and_then(|p| p.parse().ok())
}

fn driver_combo(
    ui: &mut egui::Ui,
    id: &str,
    value: &mut Option<i32>,
    drivers: &[LfmDriver],
    acc: &AccState,
    map: &HashMap<i32, u16>,
    exclude: &[Option<i32>],
    width: f32,
) {
    let text = value
        .and_then(|rn| drivers.iter().find(|d| d.race_number == rn))
        .map(|d| match map.get(&d.race_number) {
            Some(i) if acc.car_index_for_race_number(d.race_number).is_none() => format!("{}  → ACC-Index {i}", d.display()),
            _ => d.display(),
        })
        .unwrap_or_else(|| "– auswählen –".into());
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .truncate()
        .selected_text(text)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "– keiner –");
            for d in drivers {
                if exclude.contains(&Some(d.race_number)) && *value != Some(d.race_number) {
                    continue;
                }
                let mut label = d.display();
                if d.race_number > 0 {
                    if let Some(i) = map.get(&d.race_number).filter(|_| acc.car_index_for_race_number(d.race_number).is_none()) {
                        label.push_str(&format!("  → ACC-Index {i}"));
                    } else if acc.connected && acc.car_index_for_race_number(d.race_number).is_none() {
                        label.push_str("  (nicht zugeordnet)");
                    }
                }
                ui.selectable_value(value, Some(d.race_number), label);
            }
        });
}

/// „Vorname Nachname“ eines Fahrers
fn full_name(d: &LfmDriver) -> String {
    format!("{} {}", d.first_name.trim(), d.last_name.trim()).trim().to_string()
}

/// Namensfeld hinter „Fokus übernehmen“: frei eintippen, mit LFM-Entrylist zusätzlich aus der Liste wählen
/// (die Auswahl setzt auch das Auto)
fn name_field(ui: &mut egui::Ui, id: &str, name: &mut String, slot: &mut Option<i32>, drivers: &[LfmDriver]) {
    // Restbreite der Zeile nutzen (Platz für das Pfeilmenü lassen)
    let w = (ui.available_width() - if drivers.is_empty() { 8.0 } else { 52.0 }).clamp(170.0, 460.0);
    ui.add(text_field(name).hint_text("Fahrername").desired_width(w))
        .on_hover_text("Name für den Dateinamen. Mit LFM-Entrylist: Startnummer und Name, ohne: nur der Name");
    if drivers.is_empty() {
        return;
    }
    egui::ComboBox::from_id_salt(format!("{id}_name"))
        .width(24.0)
        .selected_text("")
        .show_ui(ui, |ui| {
            let mut list: Vec<&LfmDriver> = drivers.iter().filter(|d| d.race_number > 0).collect();
            // Fahrer des gewählten Autos zuerst (Teams mit mehreren Fahrern)
            list.sort_by_key(|d| (Some(d.race_number) != *slot, d.race_number));
            for d in list {
                let n = full_name(d);
                if ui.selectable_label(*name == n && *slot == Some(d.race_number), format!("#{} {n}", d.race_number)).clicked() {
                    *name = n;
                    *slot = Some(d.race_number);
                }
            }
        });
}

fn camera_combo(ui: &mut egui::Ui, id: &str, value: &mut String, acc: &AccState) {
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt(id)
            .width(220.0)
            .truncate()
            .selected_text(value.clone())
            .show_ui(ui, |ui| {
                if acc.camera_sets.is_empty() {
                    ui.label("Kameras werden geladen, sobald ACC verbunden ist");
                }
                for (set, cams) in &acc.camera_sets {
                    for c in cams {
                        let v = format!("{set}/{c}");
                        ui.selectable_value(value, v.clone(), v);
                    }
                }
            });
        ui.add(text_field(value).desired_width(170.0));
    });
}

/// Reiter in der Kopfzeile: fette Großbuchstaben, aktiver Reiter grün unterstrichen.
fn tab_button(ui: &mut egui::Ui, current: &mut Tab, tab: Tab, text: &str) {
    let selected = *current == tab;
    let color = if selected { ACCENT } else { MUTED };
    let r = ui.add(
        egui::Label::new(RichText::new(text).font(FontId::new(15.0, theme::bold())).color(color))
            .sense(egui::Sense::click()),
    );
    let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
    if selected || r.hovered() {
        let y = r.rect.bottom() + 4.0;
        ui.painter().line_segment(
            [egui::pos2(r.rect.left(), y), egui::pos2(r.rect.right(), y)],
            egui::Stroke::new(2.5_f32, if selected { ACCENT } else { theme::LINE }),
        );
    }
    if r.clicked() {
        *current = tab;
    }
}

/// Einzeiliges Textfeld mit gleicher Höhe wie die Knöpfe.
fn text_field(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).margin(egui::Margin::symmetric(8, 7))
}

/// Kleiner Umriss-Knopf für Nebenaktionen.
fn small_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).size(13.5)).min_size(egui::vec2(0.0, 26.0))).pulse()
}

/// Knopf mit grüner Kontur (sekundäre Hauptaktion).
fn outline_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).color(if enabled { ACCENT } else { MUTED }))
            .fill(theme::CARD)
            .stroke(egui::Stroke::new(1.5_f32, if enabled { ACCENT } else { theme::LINE })),
    )
    .pulse()
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.capturing_key {
            let pressed = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
                    _ => None,
                })
            });
            if let Some((key, m)) = pressed {
                self.capturing_key = false;
                if key != egui::Key::Escape {
                    self.cfg.key_play_pause = keys::KeyCombo { ctrl: m.ctrl, shift: m.shift, alt: m.alt, key: key.name().to_string() };
                    self.cfg.save();
                }
            }
        }
        let acc = self.acc_state();
        if self.f9_pending > 0 {
            self.tab = Tab::Record;
        }

        // ------------------------------------------------------------ Kopfzeile
        egui::TopBottomPanel::top("top")
            .frame(egui::Frame::new().fill(theme::BG_DEEP).inner_margin(egui::Margin { left: 20, right: 20, top: 14, bottom: 12 }))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Image::new(&self.logo).fit_to_exact_size(egui::vec2(77.0, 30.0)));
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new("REPORT RECORDER").font(FontId::new(22.0, theme::bold())).color(TEXT));
                        ui.label(RichText::new(concat!("Reportvideos für Assetto Corsa Competizione · v", env!("CARGO_PKG_VERSION"))).size(12.5).color(MUTED));
                    });
                    ui.add_space(24.0);
                    ui.spacing_mut().item_spacing.x = 22.0;
                    tab_button(ui, &mut self.tab, Tab::Record, "AUFNAHME");
                    tab_button(ui, &mut self.tab, Tab::Settings, "EINSTELLUNGEN");
                    tab_button(ui, &mut self.tab, Tab::Guideline, "GUIDELINE");
                    tab_button(ui, &mut self.tab, Tab::Changelog, "CHANGELOG");
                });
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    let acc_text = if acc.connected {
                        format!(
                            "ACC · {} · {}",
                            if acc.track_name.is_empty() { "verbunden" } else { &acc.track_name },
                            if acc.realtime.replay_playing { "Replay" } else { "Session" }
                        )
                    } else {
                        "ACC nicht verbunden".to_string()
                    };
                    let r = theme::status_pill(ui, acc.connected && !acc.readonly, &acc_text);
                    if !acc.connected {
                        if let Some(e) = acc.error.clone().or_else(|| (!self.acc_info.is_empty()).then(|| self.acc_info.clone())) {
                            r.on_hover_text(e);
                        }
                    }
                    let obs_ok = self.obs_status.starts_with('✔');
                    let obs_text = if self.obs_rx.is_some() {
                        "OBS wird getestet …".to_string()
                    } else if obs_ok {
                        "OBS verbunden".to_string()
                    } else if self.obs_status.is_empty() {
                        "OBS nicht getestet".to_string()
                    } else {
                        "OBS nicht erreichbar".to_string()
                    };
                    let r = theme::status_pill(ui, obs_ok, &obs_text);
                    if !self.obs_status.is_empty() {
                        r.on_hover_text(self.obs_status.trim_start_matches("✔ ").to_string());
                    }
                    ui.add_space(6.0);
                    if small_button(ui, "ACC neu verbinden").clicked() {
                        self.connect_acc();
                    }
                    if acc.connected && small_button(ui, "Fahrzeuge/Kameras neu laden").clicked() {
                        if let Some(a) = &self.acc {
                            let _ = a.request_entry_list();
                            let _ = a.request_track_data();
                        }
                    }
                    if small_button(ui, "OBS testen").clicked() {
                        self.test_obs();
                    }
                });
                if let Some(w) = config::warning() {
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        theme::note(ui, WARN, format!("⚠ {w}"));
                        if small_button(ui, "OK").clicked() {
                            config::clear_warning();
                        }
                    });
                }
            });

        self.prompt_window(ctx);
        self.f9_toast(ctx);

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin { left: 20, right: 20, top: 18, bottom: 24 })
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 14.0;
                            match self.tab {
                                Tab::Record => self.record_ui(ui, &acc),
                                Tab::Settings => self.settings_ui(ui, &acc),
                                Tab::Guideline => guideline_ui(ui),
                                Tab::Changelog => changelog_ui(ui),
                            }
                        });
                });
            });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Falls ein Hinweisfenster offen ist: als Abbruch werten
        if let Some(j) = &self.job {
            j.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        self.cfg.save();
        if let Some(a) = &self.acc {
            a.disconnect();
        }
    }
}

/// Position des Hinweisfensters: links oben, seitlich versetzt (im Debug-Build per LFMRR_PX änderbar)
fn prompt_pos() -> [f32; 2] {
    #[cfg(debug_assertions)]
    if let Some(x) = std::env::var("LFMRR_PX").ok().and_then(|v| v.parse().ok()) {
        return [x, 60.0];
    }
    [40.0, 140.0]
}

impl App {
    /// Hinweisfenster während der Aufnahme (immer im Vordergrund, seitlich versetzt), z. B. für die F7-Kamera.
    /// Rückmeldung zu F9: Hinweis im Tool, bei Auslösung per Tastenkürzel zusätzlich Ton und Einblendung über ACC.
    fn f9_feedback(&mut self, msg: String, ok: bool, from_key: bool) {
        if from_key && self.cfg.f9_sound {
            hotkey::beep(ok, self.cfg.f9_volume);
        }
        self.f9_flash = Some((Instant::now(), msg, ok, from_key && self.cfg.f9_toast));
    }

    /// Kleine Einblendung oben am Bildschirm (immer im Vordergrund, nimmt ACC nicht den Fokus).
    fn f9_toast(&mut self, ctx: &egui::Context) {
        let Some((t, msg, ok, toast)) = self.f9_flash.clone() else { return };
        if !toast || t.elapsed() > Duration::from_millis(2500) {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let (w, h) = (420.0, 64.0);
        let mon = ctx.input(|i| i.viewport().monitor_size).unwrap_or(egui::vec2(1920.0, 1080.0));
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("lfmrr_toast"),
            egui::ViewportBuilder::default()
                .with_title("LFM Report Recorder – F9")
                .with_decorations(false)
                .with_always_on_top()
                .with_active(false)
                .with_taskbar(false)
                .with_mouse_passthrough(true)
                .with_resizable(false)
                .with_inner_size([w, h])
                .with_position([((mon.x - w) / 2.0).max(0.0), 36.0]),
            |ctx, _class| {
                let color = if ok { ACCENT } else { DANGER };
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG_DEEP).stroke(egui::Stroke::new(2.0_f32, color)).inner_margin(egui::Margin::symmetric(16, 10)))
                    .show(ctx, |ui| {
                        ui.horizontal_centered(|ui| {
                            ui.label(RichText::new(if ok { "✔" } else { "✖" }).font(FontId::new(26.0, theme::bold())).color(color));
                            ui.add_space(6.0);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.label(RichText::new("REPORT RECORDER · F9").font(FontId::new(11.0, theme::bold())).color(MUTED));
                                ui.add(egui::Label::new(RichText::new(&msg).size(16.0).color(TEXT)).truncate());
                            });
                        });
                    });
            },
        );
    }

    fn prompt_window(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let progress = job.progress.clone();
        let text = progress.lock_ok().prompt.clone();
        let Some(text) = text else { return };
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("lfmrr_prompt"),
            egui::ViewportBuilder::default()
                .with_title("LFM Report Recorder – Bitte einstellen")
                .with_always_on_top()
                .with_inner_size([440.0, 300.0])
                .with_resizable(false)
                .with_position(prompt_pos()),
            |ctx, _class| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::CARD).inner_margin(egui::Margin::same(20)))
                    .show(ctx, |ui| {
                        theme::tag(ui, "", "Freie Kamera einstellen");
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(RichText::new(&text).color(TEXT)).wrap());
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if theme::primary_button(ui, "OK – weiter", true).clicked() {
                                progress.lock_ok().prompt_answer = Some(true);
                            }
                            if ui.button("Abbrechen").pulse().clicked() {
                                progress.lock_ok().prompt_answer = Some(false);
                            }
                        });
                    });
                if ctx.input(|i| i.viewport().close_requested()) {
                    // Schließen über das X: wie Abbrechen
                    progress.lock_ok().prompt_answer = Some(false);
                }
            },
        );
    }
}

const CHANGELOG: &str = include_str!("../CHANGELOG.md");
/// Offizielle ACC Reporting-Guideline (verlinkt in der LFM-FAQ)
const GUIDELINE_URL: &str = "https://drive.google.com/file/d/13kz8WVGOGjbKvZv7in6232_IgYrWa41U/view";
const LFM_FAQ_URL: &str = "https://lowfuelmotorsport.com/faq?tab=faq";

/// Zeigt CHANGELOG.md an: „## Version“ wird zur Karte, „- “ zu Aufzählungspunkten.
fn changelog_ui(ui: &mut egui::Ui) {
    let mut sections: Vec<(String, Vec<String>)> = Vec::new();
    let mut intro = Vec::new();
    for line in CHANGELOG.lines() {
        let l = line.trim();
        if let Some(h) = l.strip_prefix("## ") {
            sections.push((h.to_string(), Vec::new()));
        } else if let Some(item) = l.strip_prefix("- ") {
            if let Some(s) = sections.last_mut() {
                s.1.push(item.to_string());
            }
        } else if !l.is_empty() && !l.starts_with('#') && sections.is_empty() {
            intro.push(l.to_string());
        }
    }
    if !intro.is_empty() {
        theme::hint(ui, intro.join(" "));
    }
    for (i, (head, items)) in sections.iter().enumerate() {
        let title = if i == 0 { format!("{head}  ·  aktuell") } else { head.clone() };
        theme::section(ui, "", &title, |ui| {
            for t in items {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new("›").font(FontId::new(17.0, theme::bold())).color(ACCENT));
                    ui.add(egui::Label::new(t.as_str()).wrap());
                });
            }
        });
    }
}

fn guideline_ui(ui: &mut egui::Ui) {
    theme::section(ui, "", "LFM Reporting-Guideline (ACC)", |ui| {
        theme::hint(ui, "Die wichtigsten Punkte für einen gültigen Report. Das Tool kümmert sich um Sichten, Standings, Länge und Wiedergabe x1 – Upload und Formular bleiben bei dir.");
        ui.horizontal_wrapped(|ui| {
            if outline_button(ui, "ACC Reporting-Guideline öffnen (PDF)", true).on_hover_text(GUIDELINE_URL).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(GUIDELINE_URL));
            }
            if small_button(ui, "LFM-FAQ zu Reports").on_hover_text(LFM_FAQ_URL).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(LFM_FAQ_URL));
            }
        });
        theme::hint(ui, "Maßgeblich ist immer die offizielle Guideline von LFM – die Punkte unten sind eine Kurzfassung.");
        for t in [
            "Nur ein Vorfall pro Report, ein einziges Video.",
            "Standings-Übersicht sichtbar oder am Anfang kurz eingeblendet (TAB).",
            "HUD mit Gas-/Bremspedal-Anzeige durchgehend sichtbar und lesbar.",
            "Beide Fahrersichten mit Far Chase (3 × F1); als Drittpartei beide Beteiligten + eigene Sicht.",
            "Bei Absicht oder entscheidenden Lenkeingaben zusätzlich Cockpit mit sichtbarem Lenkrad.",
            "Max. 3 Minuten, Wiedergabe x1 (Ausnahme Blue Flag: ganze Runde, darf beschleunigt sein).",
            "Upload z. B. YouTube „nicht gelistet“ oder Streamable, ohne Login abrufbar, keine Werbung, mind. 14 Tage verfügbar.",
            "Max. 2 Reports pro Rennen, bis 48 h (Patrons 72 h) nach Sessionstart.",
        ] {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("›").font(FontId::new(17.0, theme::bold())).color(ACCENT));
                ui.add(egui::Label::new(t).wrap());
            });
        }
    });
}

impl App {
    fn record_ui(&mut self, ui: &mut egui::Ui, acc: &AccState) {
        let running = self.job.as_ref().map(|j| j.progress.lock_ok().running).unwrap_or(false);

        // -------------------------------------------------------- 1 Fahrerliste
        theme::section(ui, "1", "Fahrerliste", |ui| {
            theme::field_label(ui, "LFM-Session-ID oder Link · Split");
            ui.horizontal_wrapped(|ui| {
                let w = (ui.available_width() - 260.0).clamp(160.0, 360.0);
                let r = ui.add(text_field(&mut self.race_id_input).hint_text("z. B. 352579").desired_width(w));
                ui.add(egui::DragValue::new(&mut self.split).range(1..=15).prefix("Split "));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if outline_button(ui, "Entrylist laden", self.lfm_rx.is_none()).clicked() || enter {
                    self.load_entrylist();
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Ohne LFM:").color(MUTED));
                let busy = self.acc_list_pending.is_some();
                if ui
                    .add_enabled(acc.connected && !busy, egui::Button::new("Fahrzeugliste aus ACC-Replay laden"))
                    .on_hover_text("Liest Startnummern und Fahrernamen direkt aus ACC. In gespeicherten Replays liefert ACC keine Liste – dann unten über „Fokus übernehmen“ zuordnen.")
                    .on_disabled_hover_text("Erst mit ACC verbinden und ein Replay laden")
                    .clicked()
                {
                    self.load_from_acc();
                }
            });
            if !self.lfm_status.is_empty() {
                theme::hint(ui, self.lfm_status.clone());
            }
        });

        // -------------------------------------------------------- 2 Fahrer
        theme::section(ui, "2", "Beteiligte Fahrer", |ui| {
            let drivers = self.session.as_ref().map(|s| s.drivers.clone()).unwrap_or_default();
            let focus_idx = acc.realtime.focused_car_index;
            let can_focus = acc.connected && focus_idx >= 0;
            let focus_btn_text = format!("◎ Fokus übernehmen · {}", focus_label(acc, focus_idx));
            let focus_tip = "Übernimmt das Auto, das in ACC gerade im Fokus ist. Bei gespeicherten Replays: in ACC auf das Auto schalten und hier klicken. Ist ein LFM-Fahrer ausgewählt, wird er mit diesem Auto verknüpft.";
            if drivers.is_empty() {
                theme::hint(ui, "Fahrer aus der Liste wählen oder – bei gespeicherten Replays – in ACC auf das Auto schalten und „Fokus übernehmen“ klicken.");
            }
            {
                let App { me, reported, involved_other, third_party, session, manual_map, extra, names, .. } = self;
                let [name_me, name_rep, name_other] = names;
                let row = |ui: &mut egui::Ui, label: &str, id: &str, slot: &mut Option<i32>, name: &mut String, ex: [Option<i32>; 2],
                           session: &mut Option<LfmSession>, map: &mut HashMap<i32, u16>, extra: &mut Vec<(i32, Role)>| {
                    theme::field_label(ui, label);
                    let before = *slot;
                    ui.horizontal_wrapped(|ui| {
                        let w = (ui.available_width() * 0.3).clamp(170.0, 280.0);
                        driver_combo(ui, id, slot, &drivers, acc, map, &ex, w);
                        if ui.add_enabled(can_focus, egui::Button::new(&focus_btn_text)).on_hover_text(focus_tip).clicked() {
                            take_focus(slot, acc, session, map, extra);
                        }
                        let lfm = session.as_ref().is_some_and(|s| s.race_id != 0);
                        name_field(ui, id, name, slot, if lfm { &drivers } else { &[] });
                    });
                    // Mit LFM-Entrylist: Name des gewählten Fahrers übernehmen
                    if *slot != before && session.as_ref().is_some_and(|s| s.race_id != 0) {
                        *name = slot.and_then(|rn| drivers.iter().find(|d| d.race_number == rn)).map(full_name).unwrap_or_default();
                    }
                };
                row(ui, "Ich (meldender Fahrer)", "me", me, name_me, [*reported, *involved_other], session, manual_map, extra);
                row(ui, "Gemeldeter Fahrer (Verursacher)", "reported", reported, name_rep, [*me, *involved_other], session, manual_map, extra);
                ui.checkbox(third_party, "Ich bin Drittpartei (nicht direkt beteiligt)");
                if *third_party {
                    row(ui, "Zweiter direkt Beteiligter", "other", involved_other, name_other, [*me, *reported], session, manual_map, extra);
                }
            }
            let drivers = self.session.as_ref().map(|s| s.drivers.clone()).unwrap_or_default();
            if self.third_party {
                egui::CollapsingHeader::new(RichText::new("Zusätzliche Fahrersichten").color(TEXT))
                    .id_salt("extras_header")
                    .show(ui, |ui| {
                        theme::hint(ui, "Weitere Fahrzeuge, die im Video zu sehen sein sollen (Far Chase).");
                        if ui
                            .add_enabled(can_focus, egui::Button::new(format!("+ Fokus-Fahrzeug hinzufügen · {}", focus_label(acc, focus_idx))))
                            .clicked()
                        {
                            let mut slot = None;
                            let App { session, manual_map, extra, .. } = self;
                            take_focus(&mut slot, acc, session, manual_map, extra);
                            if let Some(rn) = slot {
                                if let Some(e) = self.extra.iter_mut().find(|(r, _)| *r == rn) {
                                    e.1 = Role::Extra;
                                }
                            }
                        }
                        let fixed = [self.me, self.reported, self.involved_other];
                        ui.horizontal_wrapped(|ui| {
                            for (rn, role) in self.extra.iter_mut() {
                                if fixed.contains(&Some(*rn)) {
                                    *role = Role::None;
                                    continue;
                                }
                                let label = drivers.iter().find(|d| d.race_number == *rn).map(|d| d.display()).unwrap_or_default();
                                let mut on = *role == Role::Extra;
                                if ui.checkbox(&mut on, label).changed() {
                                    *role = if on { Role::Extra } else { Role::None };
                                }
                            }
                        });
                    });
            } else {
                for (_, role) in self.extra.iter_mut() {
                    *role = Role::None;
                }
            }
            ui.add_space(2.0);
            theme::subhead(ui, "Zusätzliche Sichten");
            ui.checkbox(&mut self.cockpit_views, "Cockpit mit Lenkrad (bei Absicht oder entscheidenden Lenkeingaben)");
            ui.checkbox(&mut self.top_view, "Sicht von oben auf den Verursacher (optional)");
        });

        // -------------------------------------------------------- 3 Zeit
        let now_ms = acc.realtime.current_time_ms();
        let time_ok = acc.connected && !replay_time_unknown(acc);
        theme::section(ui, "3", "Zeitfenster", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (key, text) in [(RecordMode::Single, "Einzelner Vorfall"), (RecordMode::Multi, "Mehrere Vorfälle"), (RecordMode::Blue, "Blaue Flagge")] {
                    let sel = self.cfg.record_mode == key;
                    if ui.add_enabled(!running, egui::Button::new(RichText::new(text).color(if sel { theme::BG } else { TEXT })).fill(if sel { ACCENT } else { theme::FIELD })).clicked() {
                        self.cfg.record_mode = key;
                        self.cfg.save();
                    }
                }
            });
            ui.add_space(2.0);
            let rt = &acc.realtime;
            ui.horizontal_wrapped(|ui| {
                egui::Frame::new()
                    .fill(theme::BG_DEEP)
                    .corner_radius(egui::CornerRadius::same(4))
                    .inner_margin(egui::Margin { left: 16, right: 20, top: 10, bottom: 10 })
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            theme::subhead(ui, if rt.replay_playing { "Replay-Position" } else { "Session-Zeit" });
                            ui.label(RichText::new(fmt_time(now_ms)).font(FontId::new(32.0, theme::bold())).color(TEXT));
                            ui.label(
                                RichText::new(format!("Fokus {} · {}", focus_label(acc, rt.focused_car_index), if rt.camera.is_empty() { "–" } else { &rt.camera }))
                                    .size(12.5)
                                    .color(MUTED),
                            );
                        });
                    });
                ui.add_space(12.0);
                if self.cfg.record_mode != RecordMode::Blue {
                    ui.vertical(|ui| {
                        theme::field_label(ui, "Sekunden davor");
                        ui.add(egui::DragValue::new(&mut self.cfg.before_s).range(1.0..=120.0).speed(0.5).suffix(" s"));
                    });
                    ui.vertical(|ui| {
                        theme::field_label(ui, "Sekunden danach");
                        ui.add(egui::DragValue::new(&mut self.cfg.after_s).range(1.0..=120.0).speed(0.5).suffix(" s"));
                    });
                } else {
                    ui.vertical(|ui| {
                        theme::field_label(ui, "Wiedergabe-Tempo");
                        let mut factor = self.cfg.blue_speed_steps.min(7) + 1;
                        if ui.add(egui::DragValue::new(&mut factor).range(1..=8).prefix("×")).changed() {
                            self.cfg.blue_speed_steps = factor.clamp(1, 8) - 1;
                        }
                    });
                }
            });

            // F9 und Markierungen
            let mut f9 = std::mem::take(&mut self.f9_pending);
            let from_key = f9 > 0;
            if from_key && running {
                // F9 während der Aufnahme: abbrechen (z. B. nach einem Fehler beim Start)
                if let Some(j) = &self.job {
                    if !j.cancel.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        self.f9_feedback("Aufnahme wird abgebrochen".into(), false, true);
                    }
                }
            }
            match self.cfg.record_mode {
                RecordMode::Multi => {
                    ui.horizontal_wrapped(|ui| {
                        if outline_button(ui, "+ Vorfall markieren (F9)", time_ok && !running).clicked() {
                            f9 += 1;
                        }
                        if !self.markers.is_empty() && small_button(ui, "Alle löschen").clicked() {
                            self.markers.clear();
                        }
                    });
                    if f9 > 0 && !running {
                        if time_ok {
                            self.markers.push(now_ms);
                            self.f9_feedback(format!("Vorfall {} markiert · {}", self.markers.len(), fmt_time(now_ms)), true, from_key);
                        } else {
                            self.f9_feedback("Keine Replay-Zeit – Markierung nicht möglich".into(), false, from_key);
                        }
                        f9 = 0;
                    }
                    let mut sorted: Vec<(usize, f32)> = self.markers.iter().copied().enumerate().collect();
                    sorted.sort_by(|x, y| x.1.partial_cmp(&y.1).unwrap());
                    let mut remove = None;
                    for (n, (i, t)) in sorted.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{}.", n + 1)).color(ACCENT).strong());
                            ui.label(RichText::new(fmt_time(*t)).monospace().color(TEXT));
                            ui.label(
                                RichText::new(format!("({} – {})", fmt_time((t - self.cfg.before_s * 1000.0).max(0.0)), fmt_time(t + self.cfg.after_s * 1000.0)))
                                    .size(12.5)
                                    .color(MUTED),
                            );
                            if !running && small_button(ui, "✖").on_hover_text("Markierung entfernen").clicked() {
                                remove = Some(*i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        self.markers.remove(i);
                    }
                    if self.markers.is_empty() {
                        theme::hint(ui, "Replay zu jedem Vorfall spulen und mit F9 (auch direkt in ACC) markieren. Alle Vorfälle landen nacheinander in einem Video – für wiederholtes Fehlverhalten.");
                    }
                }
                RecordMode::Blue => {
                    ui.horizontal_wrapped(|ui| {
                        if outline_button(ui, "Rundenstart setzen", time_ok && !running).clicked() {
                            self.blue_start = Some(now_ms);
                            self.blue_end = None;
                        }
                        if outline_button(ui, "Rundenende setzen", time_ok && !running && self.blue_start.is_some()).clicked() {
                            self.blue_end = Some(now_ms);
                        }
                        if (self.blue_start.is_some() || self.blue_end.is_some()) && small_button(ui, "Zurücksetzen").clicked() {
                            self.blue_start = None;
                            self.blue_end = None;
                        }
                    });
                    if f9 > 0 && !running {
                        if !time_ok {
                            self.f9_feedback("Keine Replay-Zeit – Markierung nicht möglich".into(), false, true);
                        } else if self.blue_start.is_none() || self.blue_end.is_some() {
                            self.blue_start = Some(now_ms);
                            self.blue_end = None;
                            self.f9_feedback(format!("Rundenstart gesetzt · {}", fmt_time(now_ms)), true, true);
                        } else {
                            self.blue_end = Some(now_ms);
                            let ok = now_ms > self.blue_start.unwrap_or(0.0);
                            self.f9_feedback(
                                if ok { format!("Rundenende gesetzt · {}", fmt_time(now_ms)) } else { "Rundenende liegt vor dem Start – bitte neu setzen".into() },
                                ok,
                                true,
                            );
                        }
                        f9 = 0;
                    }
                    let fmt_opt = |t: Option<f32>| t.map(fmt_time).unwrap_or_else(|| "–".into());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Start").color(MUTED));
                        ui.label(RichText::new(fmt_opt(self.blue_start)).monospace().color(TEXT));
                        ui.label(RichText::new("· Ende").color(MUTED));
                        ui.label(RichText::new(fmt_opt(self.blue_end)).monospace().color(TEXT));
                        if let (Some(a), Some(b)) = (self.blue_start, self.blue_end) {
                            let col = if b > a { ACCENT } else { DANGER };
                            ui.label(RichText::new(format!("· Runde {:.0} s", (b - a) / 1000.0)).color(col));
                        }
                    });
                    theme::hint(ui, "F9 setzt abwechselnd Start und Ende. Laut Guideline wird die ganze Runde gezeigt; schnellere Wiedergabe ist erlaubt und das Video darf länger als 3 Minuten sein.");
                }
                _ => {
                    theme::hint(ui, "Replay in ACC zum Vorfall spulen und „Aufnahme starten“ klicken (oder F9 direkt in ACC) – diese Position ist der Bezugspunkt. F9 während der Aufnahme bricht sie ab.");
                }
            }
            self.f9_pending = f9;
            if let Some((t, msg, ok, _)) = &self.f9_flash {
                if t.elapsed() < Duration::from_secs(4) {
                    theme::note(ui, if *ok { ACCENT } else { DANGER }, format!("{} {msg}", if *ok { "✔" } else { "✖" }));
                }
            }
            if !self.f9_status.is_empty() {
                theme::note(ui, WARN, format!("⚠ Tastenkürzel F9: {}", self.f9_status));
            }
            if acc.connected && replay_time_unknown(acc) {
                theme::note(
                    ui,
                    WARN,
                    "⚠ ACC meldet noch keine Replay-Zeit. Nach dem Laden des Replays (oder nach dem Start des Tools) das Replay in ACC erst ein paar Sekunden abspielen – erst dann kennt ACC die Zeit.",
                );
            }
        });

        // -------------------------------------------------------- 4 Plan
        let views = self.planned_views();
        let segs = self.segments(acc);
        let blue = self.cfg.record_mode == RecordMode::Blue;
        let clip = segs.iter().map(|s| (s.end_ms - s.start_ms) / 1000.0).sum::<f32>() / self.speed_factor();
        let total = clip * views.len() as f32 + if views.is_empty() { 0.0 } else { self.cfg.standings_tab_s };
        let missing: Vec<String> = views
            .iter()
            .filter(|(_, rn, _)| resolve_car(acc, &self.manual_map, *rn).is_none())
            .map(|(_, rn, _)| format!("#{rn}"))
            .collect();
        let mut problems = Vec::new();
        if !acc.connected {
            problems.push("ACC ist nicht verbunden".to_string());
        } else if acc.readonly {
            problems.push("ACC-Verbindung ist nur lesend (commandPassword prüfen)".into());
        } else if replay_time_unknown(acc) {
            problems.push("ACC meldet noch keine Replay-Zeit – Replay in ACC ein paar Sekunden abspielen, dann zum Vorfall spulen".into());
        }
        if self.me.is_none() {
            problems.push("Eigenes Fahrzeug fehlt".into());
        }
        if self.reported.is_none() {
            problems.push("Gemeldeter Fahrer fehlt".into());
        }
        if self.third_party && self.involved_other.is_none() {
            problems.push("Als Drittpartei beide direkt Beteiligten auswählen".into());
        }
        if segs.is_empty() {
            problems.push(if blue { "Rundenstart und -ende setzen (Ende nach dem Start)".to_string() } else { "Mindestens einen Vorfall markieren".to_string() });
        }
        if acc.connected && !missing.is_empty() {
            problems.push(format!("Im ACC-Replay nicht zugeordnet: {} – mit „Fokus übernehmen“ zuordnen", missing.join(", ")));
        }

        theme::section(ui, "4", "Aufnahme", |ui| {
            if views.is_empty() {
                theme::hint(ui, "Sobald die Fahrer gewählt sind, erscheint hier die Reihenfolge der Sichten.");
            } else {
                if self.cfg.standings_tab_s > 0.0 {
                    plan_row(ui, "0", "Standings (TAB)", "Übersicht", self.cfg.standings_tab_s, true);
                }
                for (i, (label, rn, cam)) in views.iter().enumerate() {
                    let ok = !acc.connected || resolve_car(acc, &self.manual_map, *rn).is_some();
                    let cam_short = cam.rsplit('/').next().unwrap_or(cam);
                    let short = label.rsplit_once(" – ").map(|(a, _)| a).unwrap_or(label);
                    plan_row(ui, &(i + 1).to_string(), short, cam_short, clip, ok);
                    let _ = i;
                }
            }
            ui.add_space(2.0);
            if segs.len() > 1 && !views.is_empty() {
                theme::hint(ui, format!("Jede Sicht zeigt {} Vorfälle nacheinander.", segs.len()));
            }
            let len_color = if total > MAX_VIDEO_S && !blue { WARN } else { ACCENT };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("VIDEOLÄNGE").font(FontId::new(13.0, theme::bold())).color(MUTED));
                ui.label(RichText::new(format!("ca. {:.0} s", total)).font(FontId::new(17.0, theme::bold())).color(len_color));
                ui.label(
                    RichText::new(if blue { "· Blaue Flagge: darf länger als 3 min sein" } else { "· max. 3 min laut Guideline" })
                        .size(13.0)
                        .color(MUTED),
                );
            });
            if total > MAX_VIDEO_S && !blue {
                theme::note(ui, WARN, "Zeitfenster verkürzen oder optionale Sichten abwählen – nur Blue-Flag-Fälle dürfen länger sein.");
            }
            let done = self.reports_this_race();
            if !done.is_empty() {
                let c = if done.len() >= 2 { WARN } else { MUTED };
                let names: Vec<String> = done.iter().map(|e| e.reported.clone()).collect();
                theme::note(ui, c, format!("{}Für dieses Rennen bereits {} Report(s) aufgenommen: {}", if done.len() >= 2 { "⚠ " } else { "" }, done.len(), names.join(", ")));
                if done.len() >= 2 {
                    theme::hint(ui, "Laut Guideline sind pro Rennen höchstens 2 Reports erlaubt (Ausnahme: Langstreckenrennen).");
                }
            }
            if !self.cfg.obs_scene.is_empty() && !self.obs_scenes.is_empty() && !self.obs_scenes.contains(&self.cfg.obs_scene) {
                theme::note(ui, WARN, format!("⚠ OBS-Szene „{}“ gibt es in OBS nicht (Einstellungen prüfen)", self.cfg.obs_scene));
            }
            for p in &problems {
                theme::note(ui, DANGER, format!("✖ {p}"));
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if running {
                    if theme::danger_button(ui, "Abbrechen (F9)").clicked() {
                        if let Some(j) = &self.job {
                            j.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    if let Some(j) = &self.job {
                        let g = j.progress.lock_ok();
                        ui.spinner();
                        if j.cancel.load(std::sync::atomic::Ordering::SeqCst) {
                            ui.label(RichText::new("Wird abgebrochen … OBS wird beendet, Replay angehalten").color(WARN));
                        } else {
                            ui.label(RichText::new(format!("{}Schritt {}/{} · {}", if g.dry_run { "Probelauf · " } else { "" }, g.step, g.steps, g.current)).color(TEXT));
                        }
                    }
                    self.f9_pending = 0;
                } else {
                    let can = problems.is_empty() && !views.is_empty();
                    let mut start = theme::primary_button(ui, "Aufnahme starten", can).clicked();
                    if self.f9_pending > 0 {
                        self.f9_pending = 0;
                        if can {
                            start = true;
                            self.f9_feedback("Aufnahme wird gestartet".into(), true, true);
                        } else {
                            self.f9_feedback("Aufnahme nicht möglich – Hinweise im Tool prüfen".into(), false, true);
                        }
                    }
                    if start {
                        self.start_job(acc, false);
                    }
                    if outline_button(ui, "Probelauf", can).on_hover_text("Ablauf in ACC komplett durchspielen, ohne dass OBS aufnimmt").clicked() {
                        self.start_job(acc, true);
                    }
                    let checking = self.check_rx.is_some();
                    if outline_button(ui, "Startcheck", self.acc.is_some() && !checking)
                        .on_hover_text("Prüft ACC, ACC-Fenster, OBS, Szene, Aufnahmeordner und Speicherplatz, ohne aufzunehmen. Läuft auch automatisch vor jeder Aufnahme.")
                        .clicked()
                    {
                        self.run_startcheck(acc);
                    }
                    if checking {
                        ui.spinner();
                    }
                }
            });
            if !running {
                if let Some(items) = &self.check_result {
                    ui.add_space(2.0);
                    theme::subhead(ui, "Startcheck");
                    for it in items {
                        let c = match it.level {
                            preflight::Level::Ok => ACCENT,
                            preflight::Level::Warn => WARN,
                            preflight::Level::Fail => DANGER,
                        };
                        theme::note(ui, c, format!("{} {}", it.symbol(), it.text));
                    }
                }
                if self.cfg.rename_files && !views.is_empty() {
                    let (stem, folder) = self.file_names(&segs, acc);
                    theme::hint(ui, format!("Dateiname: {}{stem}", folder.map(|f| format!("{f}\\")).unwrap_or_default()));
                }
            }
        });

        // -------------------------------------------------------- Protokoll
        if let Some(j) = &self.job {
            let g = j.progress.lock_ok();
            theme::section(ui, "", "Protokoll", |ui| {
                ui.horizontal_wrapped(|ui| {
                    if small_button(ui, "Protokoll kopieren").clicked() {
                        ui.ctx().copy_text(g.log.join("\n"));
                    }
                    if let Some(path) = g.output_path.as_ref().filter(|p| !p.is_empty() && !g.running) {
                        let name = std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                        ui.label(RichText::new(name).color(ACCENT));
                        if small_button(ui, "Ordner öffnen").clicked() {
                            show_in_folder(path);
                        }
                    }
                });
                egui::Frame::new()
                    .fill(theme::BG_DEEP)
                    .corner_radius(egui::CornerRadius::same(4))
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        egui::ScrollArea::vertical().id_salt("log").max_height(320.0).stick_to_bottom(true).show(ui, |ui| {
                            for l in &g.log {
                                let color = if l.contains('✖') || l.contains("Abgebrochen") {
                                    DANGER
                                } else if l.contains('⚠') {
                                    WARN
                                } else if l.contains('✔') || l.starts_with("  REC") {
                                    ACCENT
                                } else {
                                    theme::MUTED
                                };
                                ui.add(egui::Label::new(RichText::new(l).monospace().color(color)).wrap());
                            }
                        });
                    });
            });
        }
    }
}

/// Eine Zeile im Aufnahmeplan: Nummer, Beschreibung, Kamera, Dauer.
fn plan_row(ui: &mut egui::Ui, num: &str, label: &str, cam: &str, secs: f32, ok: bool) {
    egui::Frame::new()
        .fill(theme::FIELD)
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(egui::Margin { left: 10, right: 12, top: 6, bottom: 6 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, egui::CornerRadius::same(3), if ok { ACCENT } else { DANGER });
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, num, FontId::new(14.0, theme::bold()), theme::BG);
                let w = (ui.available_width() - 170.0).max(80.0);
                ui.allocate_ui_with_layout(egui::vec2(w, 24.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_width(w);
                    ui.add(egui::Label::new(RichText::new(label).color(if ok { TEXT } else { DANGER })).truncate());
                });
                ui.label(RichText::new(cam).size(13.0).color(ACCENT));
                ui.label(RichText::new(format!("{secs:.0} s")).color(MUTED));
            });
        });
}

impl App {
    fn settings_ui(&mut self, ui: &mut egui::Ui, acc: &AccState) {
        // -------------------------------------------------------- ACC
        theme::section(ui, "", "ACC Broadcasting", |ui| {
            theme::hint(ui, "Verbindung zur Broadcasting-Schnittstelle von ACC (Dokumente\\Assetto Corsa Competizione\\Config\\broadcasting.json).");
            egui::Grid::new("accs").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                theme::field_label(ui, "Host");
                ui.add(text_field(&mut self.cfg.acc_host));
                ui.end_row();
                theme::field_label(ui, "Port");
                ui.add(egui::DragValue::new(&mut self.cfg.acc_port));
                ui.end_row();
                theme::field_label(ui, "connectionPassword");
                ui.add(text_field(&mut self.cfg.acc_connection_password).password(true));
                ui.end_row();
                theme::field_label(ui, "commandPassword");
                ui.add(text_field(&mut self.cfg.acc_command_password).password(true));
                ui.end_row();
            });
            ui.horizontal_wrapped(|ui| {
                if outline_button(ui, "Verbinden", true).clicked() {
                    self.cfg.save();
                    self.connect_acc();
                }
                if ui.button("Aus broadcasting.json lesen").pulse().clicked() {
                    match acc::read_broadcasting_json() {
                        Ok(b) => {
                            if b.port == 0 {
                                self.acc_info = "broadcasting.json: Port ist 0 – Broadcasting deaktiviert".into();
                            } else {
                                self.cfg.acc_port = b.port;
                                self.cfg.acc_connection_password = b.connection_password;
                                self.cfg.acc_command_password = b.command_password;
                                self.cfg.save();
                                self.connect_acc();
                            }
                        }
                        Err(e) => self.acc_info = e,
                    }
                }
                if ui
                    .button("broadcasting.json schreiben")
                    .on_hover_text("Schreibt Port und Passwörter von oben in die ACC-Konfiguration (Backup wird angelegt). ACC danach neu starten.")
                    .clicked()
                {
                    let b = acc::BroadcastingJson {
                        port: self.cfg.acc_port,
                        connection_password: self.cfg.acc_connection_password.clone(),
                        command_password: self.cfg.acc_command_password.clone(),
                    };
                    self.acc_info = match acc::write_broadcasting_json(&b) {
                        Ok(p) => format!("Geschrieben: {} – ACC neu starten", p.display()),
                        Err(e) => e,
                    };
                }
            });
            let status = acc.error.clone().unwrap_or_else(|| self.acc_info.clone());
            if !status.is_empty() {
                theme::hint(ui, status);
            }
        });

        // -------------------------------------------------------- OBS
        theme::section(ui, "", "OBS WebSocket", |ui| {
            theme::hint(ui, "OBS 28 oder neuer: Werkzeuge → WebSocket-Server-Einstellungen → aktivieren.");
            egui::Grid::new("obss").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                theme::field_label(ui, "Host");
                ui.add(text_field(&mut self.cfg.obs_host));
                ui.end_row();
                theme::field_label(ui, "Port");
                ui.add(egui::DragValue::new(&mut self.cfg.obs_port));
                ui.end_row();
                theme::field_label(ui, "Passwort");
                ui.add(text_field(&mut self.cfg.obs_password).password(true));
                ui.end_row();
            });
            ui.horizontal_wrapped(|ui| {
                if outline_button(ui, "Verbindung testen", self.obs_rx.is_none()).clicked() {
                    self.cfg.save();
                    self.test_obs();
                }
                if !self.obs_status.is_empty() {
                    let ok = self.obs_status.starts_with('✔');
                    theme::note(ui, if ok { ACCENT } else { DANGER }, self.obs_status.clone());
                }
            });
            ui.add_space(4.0);
            theme::field_label(ui, "Szene für Reports (wird vor der Aufnahme aktiviert)");
            ui.horizontal_wrapped(|ui| {
                let shown = if self.cfg.obs_scene.is_empty() { "(nicht ändern)".to_string() } else { self.cfg.obs_scene.clone() };
                egui::ComboBox::from_id_salt("obs_scene").selected_text(shown).width(260.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.cfg.obs_scene, String::new(), "(nicht ändern)");
                    for sc in &self.obs_scenes {
                        ui.selectable_value(&mut self.cfg.obs_scene, sc.clone(), sc);
                    }
                });
                if self.obs_scenes.is_empty() {
                    ui.label(RichText::new("Szenen erscheinen nach „Verbindung testen“").size(12.5).color(MUTED));
                } else if !self.obs_current_scene.is_empty() {
                    ui.label(RichText::new(format!("aktiv: {}", self.obs_current_scene)).size(12.5).color(MUTED));
                }
            });
            if !self.obs_dir.is_empty() {
                theme::hint(ui, format!("Aufnahmeordner: {}", self.obs_dir));
            }
            theme::hint(ui, "Pausieren zwischen den Sichten geht nur, wenn die Aufnahme in OBS einen eigenen Encoder nutzt (nicht „Gleich wie Stream“). Sonst „Pause zwischen den Sichten“ abschalten.");
        });

        // -------------------------------------------------------- Dateien & Tastenkürzel
        theme::section(ui, "", "Dateien & Tastenkürzel", |ui| {
            ui.checkbox(&mut self.cfg.rename_files, "Fertige Aufnahme automatisch umbenennen und in einen Ordner pro Event verschieben");
            if self.cfg.rename_files {
                egui::Grid::new("names").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                    theme::field_label(ui, "Dateiname");
                    ui.add(text_field(&mut self.cfg.file_template).desired_width(420.0));
                    ui.end_row();
                    theme::field_label(ui, "Ordner pro Event");
                    ui.add(text_field(&mut self.cfg.folder_template).desired_width(420.0).hint_text("leer = kein Unterordner"));
                    ui.end_row();
                });
                ui.horizontal_wrapped(|ui| {
                    if small_button(ui, "Standard").on_hover_text("Beide Vorlagen auf den Standard zurücksetzen").clicked() {
                        self.cfg.file_template = naming::DEFAULT_FILE_TEMPLATE.into();
                        self.cfg.folder_template = naming::DEFAULT_FOLDER_TEMPLATE.into();
                    }
                    let ex = naming::NameInfo::example();
                    let tpl = if self.cfg.file_template.trim().is_empty() { naming::DEFAULT_FILE_TEMPLATE } else { self.cfg.file_template.as_str() };
                    let folder = naming::render(&self.cfg.folder_template, &ex);
                    ui.label(
                        RichText::new(format!("Beispiel: {}{}.mkv", if folder.is_empty() { String::new() } else { format!("{folder}\\") }, naming::render(tpl, &ex)))
                            .size(12.5)
                            .color(MUTED),
                    );
                });
                let list: Vec<String> = naming::PLACEHOLDERS.iter().map(|(k, d)| format!("{k} {d}")).collect();
                theme::hint(ui, format!("Platzhalter: {}. Fehlt ein Wert (z. B. ohne LFM-Session), fällt der Platzhalter weg. Unzulässige Zeichen werden ersetzt, vorhandene Dateien nie überschrieben (_2, _3 …). Der Ordner liegt im OBS-Aufnahmeordner.", list.join(" · ")));
            }
            ui.checkbox(&mut self.cfg.hotkey_f9, "Globales Tastenkürzel F9 (auch direkt in ACC)");
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.cfg.f9_sound, "Bestätigungston bei F9 und am Ende einer Aufnahme");
                ui.checkbox(&mut self.cfg.f9_toast, "Einblendung über ACC bei F9 und am Ende einer Aufnahme");
                if small_button(ui, "Testen").clicked() {
                    self.f9_feedback("Vorfall 1 markiert · 05:12.4 (Test)".into(), true, true);
                }
            });
            if self.cfg.f9_sound {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Lautstärke").color(MUTED));
                    let r = ui.add(egui::Slider::new(&mut self.cfg.f9_volume, 1..=100).suffix(" %"));
                    // Beim Loslassen kurz vorspielen
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        hotkey::beep(true, self.cfg.f9_volume);
                    }
                });
            }
            theme::hint(ui, "F9: Einzelner Vorfall → Aufnahme starten · Mehrere Vorfälle → Vorfall markieren · Blaue Flagge → Rundenstart/-ende setzen. Änderung wirkt nach Neustart des Tools.");
            if !self.f9_status.is_empty() {
                theme::note(ui, WARN, format!("⚠ {}", self.f9_status));
            } else if self.f9_rx.is_some() {
                theme::note(ui, ACCENT, "✔ F9 ist aktiv");
            }
            if !self.history.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{} Report(s) im Zähler gespeichert", self.history.len())).color(MUTED));
                    if small_button(ui, "Zähler leeren").clicked() {
                        self.history.clear();
                        config::save_history(&self.history);
                    }
                });
            }
        });

        // -------------------------------------------------------- Fahrer & Kameras
        theme::section(ui, "", "Fahrer & Kameras", |ui| {
            theme::field_label(ui, "Meine Steam-ID (wählt dein Auto nach dem Laden der LFM-Entrylist automatisch aus)");
            ui.add(text_field(&mut self.cfg.my_steam_id).hint_text("7656119…").desired_width(260.0));
            ui.add_space(4.0);
            theme::hint(ui, "Kameras werden aus ACC gelesen, sobald die Verbindung steht.");
            theme::field_label(ui, "Pflichtsicht (Far Chase)");
            camera_combo(ui, "cam_chase", &mut self.cfg.cam_chase, acc);
            theme::field_label(ui, "Cockpit (Lenkrad sichtbar)");
            camera_combo(ui, "cam_cockpit", &mut self.cfg.cam_cockpit, acc);
            theme::field_label(ui, "Von oben (optional)");
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut self.cfg.top_f7, true, "F7 – freie Kamera senkrecht von oben");
                ui.radio_value(&mut self.cfg.top_f7, false, "ACC-Kamera");
            });
            if self.cfg.top_f7 {
                ui.horizontal_wrapped(|ui| {
                    ui.radio_value(&mut self.cfg.f7_manual, false, "Automatisch einrichten");
                    ui.radio_value(&mut self.cfg.f7_manual, true, "Selbst einstellen (Hinweisfenster)");
                });
            }
            if self.cfg.top_f7 && self.cfg.f7_manual {
                theme::hint(ui, "Vor der Sicht von oben hält das Tool das Replay an und zeigt ein Fenster, das immer im Vordergrund bleibt. Du stellst die freie Kamera in ACC selbst ein und bestätigst mit OK – danach läuft die Aufnahme weiter.");
            }
            if self.cfg.top_f7 && !self.cfg.f7_manual {
                theme::hint(ui, "Das Tool drückt F7, neigt die Kamera mit gehaltener linker Maustaste ganz nach unten, stellt sie mit dem Mausrad schneller und fährt sie mit gehaltenem Pfeil runter aus dem Auto nach oben. Die Haltedauer bestimmt die Höhe.");
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Höhe: Pfeil runter halten").color(MUTED));
                    ui.add(egui::DragValue::new(&mut self.cfg.f7_back_ms).range(0..=10000).speed(20).suffix(" ms"));
                    ui.label(RichText::new("Tempo: Mausrad hoch").color(MUTED));
                    ui.add(egui::DragValue::new(&mut self.cfg.f7_wheel).range(0..=20).suffix(" Rasten"))
                        .on_hover_text("Mausrad-Rasten nach oben vor dem Hochfahren. Jede Raste macht die F7-Kamera schneller – die Haltedauer für die Höhe dann ggf. kürzer stellen.");
                    ui.label(RichText::new("Maus nach unten").color(MUTED));
                    ui.add(egui::DragValue::new(&mut self.cfg.f7_mouse_px).range(200..=20000).speed(50).suffix(" px"));
                    ui.label(RichText::new("Drehung seitlich").color(MUTED));
                    ui.add(egui::DragValue::new(&mut self.cfg.f7_yaw_px).range(-5000..=5000).speed(10).suffix(" px"))
                        .on_hover_text("Dreht die Kamera vor dem Neigen. Positiv = nach rechts, negativ = nach links. So einstellen, dass das Auto im Bild senkrecht steht.");
                    let (px, yaw, ms, wheel, click_y) = (self.cfg.f7_mouse_px, self.cfg.f7_yaw_px, self.cfg.f7_back_ms, self.cfg.f7_wheel, self.cfg.free_click_y);
                    if ui.button("Test").pulse().on_hover_text("Holt ACC nach vorn und richtet die F7-Kamera auf das Auto im Fokus ein").clicked() {
                        self.run_replay_test("F7-Kamera", move |_| {
                            keys::click_free_area(click_y);
                            std::thread::sleep(Duration::from_millis(300));
                            recorder::setup_f7_camera(px, yaw, ms, wheel, click_y);
                            // Kameratempo gleich wieder zurück (wie nach einer Aufnahme), sonst wird es bei jedem Test schneller
                            std::thread::sleep(Duration::from_millis(1500));
                            recorder::f7_wheel_back(click_y, wheel);
                            "F7 + Maus + Pfeil runter gesendet – passt die Höhe?".into()
                        });
                    }
                });
                self.test_result_ui(ui);
            } else {
                camera_combo(ui, "cam_top", &mut self.cfg.cam_top, acc);
            }
        });

        // -------------------------------------------------------- Ablauf
        theme::section(ui, "", "Ablauf & Standings", |ui| {
            egui::Grid::new("ablauf").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                theme::field_label(ui, "Vorlauf vor jeder Sicht");
                ui.add(egui::DragValue::new(&mut self.cfg.preroll_s).range(1.0..=10.0).speed(0.1).suffix(" s"));
                ui.end_row();
                theme::field_label(ui, "Standings (TAB) vor der ersten Sicht");
                ui.add(egui::DragValue::new(&mut self.cfg.standings_tab_s).range(0.0..=10.0).speed(0.1).suffix(" s"));
                ui.end_row();
                theme::field_label(ui, "Klick ins Bild (blendet Leiste aus)");
                ui.add(egui::Slider::new(&mut self.cfg.free_click_y, 0.1..=0.8).custom_formatter(|v, _| format!("{:.0} % Höhe", v * 100.0)))
                    .on_hover_text("Anteil der Fensterhöhe von oben, horizontal immer Bildmitte. Die Stelle sollte frei von HUD-Elementen sein.");
                ui.end_row();
                theme::field_label(ui, "HUD-Seite setzen");
                egui::ComboBox::from_id_salt("hud")
                    .selected_text(if self.cfg.hud_page.is_empty() { "nicht ändern".to_string() } else { self.cfg.hud_page.clone() })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.cfg.hud_page, String::new(), "nicht ändern");
                        for p in &acc.hud_pages {
                            ui.selectable_value(&mut self.cfg.hud_page, p.clone(), p);
                        }
                    });
                ui.end_row();
            });
            theme::hint(ui, "Standings werden als eigener Abschnitt vor der ersten Sicht gezeigt. 0 = aus.");
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut self.cfg.standings_toggle, false, "TAB halten");
                ui.radio_value(&mut self.cfg.standings_toggle, true, "TAB an/aus (einmal drücken)");
            });
            ui.checkbox(&mut self.cfg.pause_between_views, "Aufnahme zwischen den Sichten pausieren (saubere Schnitte)");
            ui.checkbox(&mut self.cfg.focus_acc, "ACC-Fenster vor dem Start in den Vordergrund holen");
            let toggle = self.cfg.standings_toggle;
            let secs = self.cfg.standings_tab_s.max(1.0);
            let gap = self.cfg.bar_gap_ms;
            let click_y = self.cfg.free_click_y;
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Standings testen:").color(MUTED));
                if ui.button("TAB").pulse().on_hover_text("Holt ACC nach vorn und blendet die Standings ein und wieder aus").clicked() {
                    self.run_replay_test("Standings (TAB)", move |_| {
                        send_tab(toggle, secs);
                        "TAB gesendet – waren die Standings zu sehen?".into()
                    });
                }
                if ui
                    .button("Wie bei Aufnahme")
                    .on_hover_text("Pause/Play in der Leiste (2× Enter), Klick ins Bild, kurz warten, erneut Klick, dann TAB")
                    .clicked()
                {
                    self.run_replay_test("Standings nach Leiste", move |_| {
                        recorder::bar::goto(recorder::bar::PAUSE, gap, click_y);
                        recorder::bar::enter(gap);
                        std::thread::sleep(Duration::from_millis(400));
                        recorder::bar::enter(gap);
                        keys::click_free_area(click_y);
                        std::thread::sleep(Duration::from_millis(1500));
                        keys::click_free_area(click_y);
                        std::thread::sleep(Duration::from_millis(400));
                        send_tab(toggle, secs);
                        "Leiste + TAB gesendet – waren die Standings zu sehen?".into()
                    });
                }
            });
            self.test_result_ui(ui);
        });

        // -------------------------------------------------------- Replay-Steuerung
        self.replay_control_ui(ui, acc);

        // -------------------------------------------------------- Diagnose
        theme::section(ui, "", "Diagnose", |ui| {
            let c = &acc.packet_counts;
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "Registrierung {} · Realtime {} · Car-Updates {}\nEntry-List {} · Fahrzeugdaten {} · Track {}\nEntry-List angefordert: {}× · Fahrzeuge: {}/{} bekannt",
                        c[1], c[2], c[3], c[4], c[6], c[5], acc.entry_list_requests, acc.known_cars(), acc.cars.len()
                    ))
                    .monospace()
                    .color(MUTED),
                )
                .wrap(),
            );
            if let Some(e) = &acc.last_parse_error {
                theme::note(ui, DANGER, format!("Letzter Paketfehler: {e}"));
            }
        });

        ui.horizontal_wrapped(|ui| {
            if theme::primary_button(ui, "Einstellungen speichern", true).clicked() {
                self.cfg.save();
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("lfmrr_saved"), Instant::now()));
            }
            let saved = ui.ctx().data(|d| d.get_temp::<Instant>(egui::Id::new("lfmrr_saved")));
            if saved.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
                theme::note(ui, ACCENT, "✔ Gespeichert");
            } else {
                theme::hint(ui, "Wird auch beim Schließen automatisch gespeichert.");
            }
        });
    }

    fn test_result_ui(&self, ui: &mut egui::Ui) {
        let r = self.test_result.lock_ok().clone();
        if !r.is_empty() {
            egui::Frame::new()
                .fill(theme::BG_DEEP)
                .corner_radius(egui::CornerRadius::same(4))
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(RichText::new(r).monospace().color(TEXT)).wrap());
                });
        }
    }

    fn replay_control_ui(&mut self, ui: &mut egui::Ui, acc: &AccState) {
        theme::section(ui, "", "Replay-Steuerung", |ui| {
            theme::hint(ui, "Gespeicherte Replays nehmen keine direkten ACC-Befehle an. Dann bedient das Tool die Replay-Leiste über die Tastatur. Bei jedem Test wird ACC kurz in den Vordergrund geholt.");
            egui::Grid::new("replay").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                theme::field_label(ui, "Modus");
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("replay_mode")
                        .selected_text(match self.cfg.replay_mode {
                            ReplayMode::Keys => "Nur Tastatur",
                            ReplayMode::Api => "Nur direkte ACC-Befehle",
                            ReplayMode::Auto => "Automatisch",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.cfg.replay_mode, ReplayMode::Auto, "Automatisch")
                                .on_hover_text("Gespeichertes Replay (keine Fahrzeugliste von ACC) → Tastatur, sonst direkte Befehle");
                            ui.selectable_value(&mut self.cfg.replay_mode, ReplayMode::Keys, "Nur Tastatur");
                            ui.selectable_value(&mut self.cfg.replay_mode, ReplayMode::Api, "Nur direkte ACC-Befehle");
                        });
                    if self.cfg.replay_mode == ReplayMode::Auto && acc.connected {
                        let detected = acc.realtime.replay_playing && acc.known_cars() == 0;
                        ui.label(RichText::new(if detected { "→ gespeichertes Replay: Tastatur" } else { "→ Session: direkte Befehle" }).size(13.0).color(MUTED));
                    }
                });
                ui.end_row();
                theme::field_label(ui, "Play/Pause-Taste");
                ui.horizontal_wrapped(|ui| {
                    let txt = if self.capturing_key { "Taste drücken … (Esc = Abbruch)".to_string() } else { self.cfg.key_play_pause.label() };
                    if ui.button(txt).pulse().on_hover_text("Optional. Klicken und die Taste drücken, die in ACC Play/Pause ist. Leer = Pause über die Leiste.").clicked() {
                        self.capturing_key = true;
                    }
                    if ui.add_enabled(!self.cfg.key_play_pause.is_empty(), egui::Button::new("Test")).clicked() {
                        let k = self.cfg.key_play_pause.clone();
                        self.run_replay_test("Play/Pause", move |_| {
                            k.tap(60);
                            "Taste gesendet".into()
                        });
                    }
                });
                ui.end_row();
                theme::field_label(ui, "Pause zwischen Tastendrücken");
                ui.add(egui::DragValue::new(&mut self.cfg.bar_gap_ms).range(30..=500).suffix(" ms"));
                ui.end_row();
            });
            ui.checkbox(&mut self.cfg.use_replay_bar, "Replay-Leiste nutzen (Pfeile + Enter für −5 s und Play, Shift + Pfeile für den Autowechsel)");

            theme::subhead(ui, "Leiste testen");
            let gap = self.cfg.bar_gap_ms;
            let click_y = self.cfg.free_click_y;
            ui.horizontal_wrapped(|ui| {
                if ui.button("−5 Seconds").pulse().clicked() {
                    self.run_replay_test("Leiste −5 s", move |_| {
                        recorder::bar::goto(recorder::bar::MINUS5, gap, click_y);
                        recorder::bar::enter(gap);
                        "Pfeile + Enter gesendet".into()
                    });
                }
                if ui.button("Pause/Play").pulse().clicked() {
                    self.run_replay_test("Leiste Pause", move |_| {
                        recorder::bar::goto(recorder::bar::PAUSE, gap, click_y);
                        recorder::bar::enter(gap);
                        "Pfeile + Enter gesendet".into()
                    });
                }
                if ui.button("Nächstes Auto (Shift+Rechts)").pulse().clicked() {
                    self.run_replay_test("Nächstes Auto", move |_| {
                        recorder::bar::next_car(gap);
                        "Shift+Pfeil rechts gesendet".into()
                    });
                }
                if ui.button("Eigenes Auto (Shift+Hoch)").pulse().clicked() {
                    self.run_replay_test("Eigenes Auto", move |_| {
                        recorder::bar::own_car(gap);
                        "Shift+Pfeil hoch gesendet".into()
                    });
                }
            });

            theme::subhead(ui, "Direkte ACC-Befehle testen");
            if self.test_focus_idx < 0 {
                self.test_focus_idx = acc.realtime.focused_car_index.max(0);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Fokus auf Index").color(MUTED));
                ui.add(egui::DragValue::new(&mut self.test_focus_idx).range(0..=2000));
                if ui.add_enabled(acc.connected, egui::Button::new("Test")).on_hover_text("Probiert den Index so und ±1000").clicked() {
                    let idx = self.test_focus_idx as u16;
                    self.run_replay_test("Fokus", move |a| {
                        let c = std::sync::atomic::AtomicBool::new(false);
                        match recorder::focus_car(a, idx, None, &c) {
                            Ok(Some(v)) => format!("✔ ACC hat gewechselt (akzeptiert Index {v})"),
                            Ok(None) => "✖ kein Wechsel".into(),
                            Err(e) => e,
                        }
                    });
                }
                ui.add_space(12.0);
                if ui
                    .add_enabled(acc.connected, egui::Button::new("Replay-Sprung 15 s zurück"))
                    .on_hover_text("Probiert Replay-Zeit und Session-Zeit als Basis")
                    .clicked()
                {
                    self.run_replay_test("Replay-Sprung", move |a| {
                        let c = std::sync::atomic::AtomicBool::new(false);
                        let rt = a.snapshot().realtime;
                        let target = rt.current_time_ms() - 15000.0;
                        let cam = (rt.camera_set.clone(), rt.camera.clone());
                        match recorder::seek_replay(a, target, 20000.0, rt.focused_car_index.max(0), (&cam.0, &cam.1), None, &c) {
                            Ok(Some(b)) => format!("✔ Sprung funktioniert ({b:?}-Zeit)"),
                            Ok(None) => "✖ kein Sprung".into(),
                            Err(e) => e,
                        }
                    });
                }
            });
            self.test_result_ui(ui);
        });
    }
}

fn send_tab(toggle: bool, secs: f32) {
    if toggle {
        keys::tap(keys::SCAN_TAB);
        std::thread::sleep(Duration::from_secs_f32(secs));
        keys::tap(keys::SCAN_TAB);
    } else {
        keys::key_down(keys::SCAN_TAB);
        std::thread::sleep(Duration::from_secs_f32(secs));
        keys::key_up(keys::SCAN_TAB);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn race_id_from_link() {
        assert_eq!(super::parse_race_id("352386"), Some(352386));
        assert_eq!(super::parse_race_id("https://lowfuelmotorsport.com/events/1138/race/352386"), Some(352386));
    }
}

#[cfg(test)]
mod acc_list_tests {
    use crate::acc::{AccCar, AccState};

    #[test]
    fn builds_list_from_acc() {
        let mut st = AccState::default();
        st.track_name = "spa".into();
        st.cars.insert(0, AccCar { car_index: 0, race_number: 22, car_model: 1, team_name: "T".into(), drivers: vec!["Max Muster".into(), "Eva Beispiel".into()] });
        st.cars.insert(1, AccCar { car_index: 1, race_number: 7, car_model: 1, team_name: "Team X".into(), drivers: vec![] });
        let s = super::session_from_acc(&st).unwrap();
        assert_eq!(s.drivers[0].display(), "#7 Team X");
        assert_eq!(s.drivers[1].display(), "#22 Max Muster / Eva Beispiel");
        assert!(super::session_from_acc(&AccState::default()).is_none());
    }
}

#[cfg(test)]
mod focus_tests {
    use super::*;
    use crate::acc::AccState;

    #[test]
    fn take_focus_without_entry_list() {
        let mut acc = AccState::default();
        acc.connected = true;
        let (mut session, mut map, mut extra) = (None, HashMap::new(), Vec::new());

        // Ohne Liste: Fahrzeug wird als ACC-Index angelegt
        acc.realtime.focused_car_index = 7;
        let mut me = None;
        take_focus(&mut me, &acc, &mut session, &mut map, &mut extra);
        assert_eq!(me, Some(-8));
        assert_eq!(resolve_car(&acc, &map, -8), Some(7));
        assert_eq!(session.as_ref().unwrap().drivers[0].display(), "Fahrzeug ACC-Index 7");

        // Mit LFM-Fahrer, der in ACC fehlt: Verknüpfung
        session.as_mut().unwrap().drivers.push(LfmDriver { race_number: 44, first_name: "A".into(), last_name: "B".into(), ..Default::default() });
        acc.realtime.focused_car_index = 3;
        let mut reported = Some(44);
        take_focus(&mut reported, &acc, &mut session, &mut map, &mut extra);
        assert_eq!(reported, Some(44));
        assert_eq!(resolve_car(&acc, &map, 44), Some(3));

        // Umverknüpfen auf ein anderes Fahrzeug
        acc.realtime.focused_car_index = 5;
        take_focus(&mut reported, &acc, &mut session, &mut map, &mut extra);
        assert_eq!(resolve_car(&acc, &map, 44), Some(5));
    }
}

/// Ergebnis des OBS-Checks
#[derive(Default)]
struct ObsInfo {
    status: String,
    scenes: Vec<String>,
    current: String,
    dir: String,
}

/// Öffnet den Explorer mit markierter Datei.
fn show_in_folder(path: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let win = path.replace('/', "\\");
        let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{win}\"")).spawn();
    }
    #[cfg(not(windows))]
    {
        if let Some(d) = std::path::Path::new(path).parent() {
            let _ = std::process::Command::new("xdg-open").arg(d).spawn();
        }
    }
}
