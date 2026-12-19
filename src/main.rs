#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#![allow(dead_code)]

mod acc;
mod incidents;
mod incident_ui;
mod driver_link;
mod link_ui;
mod replay_files;
mod server;
mod scan;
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
        size[1] = h; // only for screenshots in the debug build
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
    Incidents,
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
    manager: incident_ui::Manager,
    cfg: Config,
    acc: Option<Arc<AccClient>>,
    acc_info: String,

    race_id_input: String,
    split: i64,
    session: Option<LfmSession>,
    lfm_status: String,
    lfm_rx: Option<Receiver<Result<LfmSession, String>>>,
    /// Car list requested from ACC – taken over after a short wait
    acc_list_pending: Option<Instant>,
    acc_list_last_request: Instant,
    /// Manual mapping race number -> ACC car index (via the focus in ACC)
    manual_map: HashMap<i32, u16>,
    /// Waiting for a key press to bind Play/Pause
    capturing_key: bool,
    /// Result of the last replay test (diagnostics)
    test_result: Arc<std::sync::Mutex<String>>,
    test_focus_idx: i32,

    me: Option<i32>,
    reported: Option<i32>,
    third_party: bool,
    involved_other: Option<i32>,
    /// Driver names for the file name: [me, reported, second involved driver]
    /// (picked from the entry list with LFM, otherwise typed in by hand)
    names: [String; 3],
    extra: Vec<(i32, Role)>,
    cockpit_views: bool,
    top_view: bool,

    obs_status: String,
    obs_rx: Option<Receiver<Result<ObsInfo, String>>>,
    obs_scenes: Vec<String>,
    obs_current_scene: String,
    obs_dir: String,
    /// Start check without recording ("Start check" button)
    check_rx: Option<Receiver<Vec<preflight::CheckItem>>>,
    check_result: Option<Vec<preflight::CheckItem>>,

    /// Multiple incidents: replay timestamps (ms)
    markers: Vec<f32>,
    /// Blue flag: start/end of the lap (ms)
    blue_start: Option<f32>,
    blue_end: Option<f32>,
    f9_rx: Option<Receiver<()>>,
    f9_status: String,
    f9_pending: u32,
    /// Feedback for F9/markers: time, text, success, triggered by hotkey
    f9_flash: Option<(Instant, String, bool, bool)>,
    history: Vec<ReportEntry>,
    /// Added to the history after a successful recording
    pending_report: Option<ReportEntry>,

    job: Option<Job>,
    /// End of the current job already announced (sound/overlay "Recording finished")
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
            manager: incident_ui::Manager::load(),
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
        // Only for screenshots in the debug build: sample data and start tab via environment variables
        #[cfg(debug_assertions)]
        if std::env::var("LFMRR_DEMO").is_ok() {
            let mut sess = LfmSession { race_id: 352579, event_name: "GT3 Sprint Series".into(), track_name: "Monza".into(), race_date: "2026-12-07 19:00:00".into(), split: 1, split_count: 1, ..Default::default() };
            for (rn, f, l) in [(17, "Alex", "Rider"), (44, "John", "Doe"), (9, "Jane", "Example")] {
                sess.drivers.push(LfmDriver { race_number: rn, first_name: f.into(), last_name: l.into(), car_class: "GT3".into(), ..Default::default() });
            }
            app.manual_map.insert(17, 7);
            app.manual_map.insert(44, 4);
            app.names = ["Alex Rider".into(), "John Doe".into(), String::new()];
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
            app.f9_flash = Some((Instant::now() + Duration::from_secs(30), "Incident 2 marked · 14:05.9".into(), true, true));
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
        // Screenshots in the debug build: no "hotkeys only on Windows" warning
        #[cfg(debug_assertions)]
        if std::env::var("LFMRR_DEMO").is_ok() {
            app.f9_status.clear();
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
                self.acc_info = "Waiting for ACC …".into();
            }
            Err(e) => self.acc_info = e,
        }
    }

    fn acc_state(&self) -> AccState {
        self.acc.as_ref().map(|a| a.snapshot()).unwrap_or_default()
    }

    fn load_entrylist(&mut self) {
        let Some(id) = parse_race_id(&self.race_id_input) else {
            self.lfm_status = "Please enter a valid session ID".into();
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
        self.lfm_status = format!("Loading session {id}, split {split} …");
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

    /// Assemble the views in guideline order: (label, race number, camera)
    fn planned_views(&self) -> Vec<(String, i32, String)> {
        let mut v = Vec::new();
        let chase = self.cfg.cam_chase.clone();
        let mut involved: Vec<(String, i32)> = Vec::new();
        if self.third_party {
            if let Some(r) = self.reported {
                involved.push(("At fault".into(), r));
            }
            if let Some(o) = self.involved_other {
                involved.push(("Affected".into(), o));
            }
            for (label, rn) in &involved {
                v.push((format!("{label}: {} – Far Chase", self.driver_name(*rn)), *rn, chase.clone()));
            }
            if let Some(me) = self.me {
                v.push((format!("Me (third party): {} – Far Chase", self.driver_name(me)), me, chase.clone()));
            }
        } else {
            if let Some(me) = self.me {
                involved.push(("Me".into(), me));
            }
            if let Some(r) = self.reported {
                involved.push(("Reported".into(), r));
            }
            for (label, rn) in &involved {
                v.push((format!("{label}: {} – Far Chase", self.driver_name(*rn)), *rn, chase.clone()));
            }
        }
        for (rn, role) in &self.extra {
            if *role == Role::Extra {
                v.push((format!("Extra: {} – Far Chase", self.driver_name(*rn)), *rn, chase.clone()));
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
                v.push((format!("At fault: {} – top view (optional)", self.driver_name(r)), r, cam));
            }
        }
        // Remove duplicate views
        let mut seen = std::collections::HashSet::new();
        v.retain(|(_, rn, cam)| seen.insert((*rn, cam.clone())));
        v
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.poll_incidents(ctx);
        if let Some(rx) = &self.lfm_rx {
            if let Ok(res) = rx.try_recv() {
                self.lfm_rx = None;
                match res {
                    Ok(s) => {
                        self.lfm_status = format!(
                            "LFM: {} · {} · {} · split {}/{} · {} drivers",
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
            // Wait until ACC has sent car data (max. 6 s), then a little longer
            // so the remaining cars of the list arrive as well.
            let st = self.acc_state();
            let known = st.known_cars();
            let ready = known > 0 && known == st.cars.len() && t.elapsed() > Duration::from_millis(800);
            if !ready && t.elapsed() < Duration::from_secs(6) {
                // ask again every 1.5 s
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
                            "Car list from the ACC replay · {} · {} cars (without LFM)",
                            if s.track_name.is_empty() { "–" } else { &s.track_name },
                            s.drivers.len()
                        );
                        self.apply_session(s, None);
                    }
                    None => {
                        self.lfm_status = format!(
                            "ACC reported no cars (entry list packets: {}, car data: {}, car updates: {}{}). For saved replays ACC sends no car list – assign the cars below with \"Take focus\" instead.",
                            st.packet_counts[4],
                            st.packet_counts[6],
                            st.packet_counts[3],
                            st.last_parse_error.as_ref().map(|e| format!(", error: {e}")).unwrap_or_default()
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
        // Announce the end of a recording – only once the sequence is completely done (including resetting
        // speed and mouse wheel and pausing the replay), same overlay as for F9
        if let (Some(j), false) = (&self.job, self.job_notified) {
            let g = j.progress.lock_ok();
            if !g.running {
                let cancelled = j.cancel.load(std::sync::atomic::Ordering::SeqCst);
                let (msg, ok) = if cancelled {
                    ("Recording cancelled".to_string(), false)
                } else if g.output_path.is_some() {
                    (if g.dry_run { "Dry run finished" } else { "Recording finished" }.to_string(), true)
                } else if let Some(e) = g.error.as_ref().filter(|e| e.starts_with("Start check")) {
                    (format!("Not started – {e}"), false)
                } else {
                    ("Recording failed – check the log".to_string(), false)
                };
                drop(g);
                self.job_notified = true;
                self.f9_feedback(msg, ok, true);
            }
        }
        // Add the finished recording to the report counter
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

    /// Reports already recorded for the current race (LFM session)
    fn reports_this_race(&self) -> Vec<&ReportEntry> {
        let Some(s) = &self.session else { return Vec::new() };
        if s.race_id == 0 {
            return Vec::new();
        }
        let id = s.race_id.to_string();
        self.history.iter().filter(|e| e.race_id == id).collect()
    }

    /// Clips to record, depending on the mode
    fn segments(&self, acc: &AccState) -> Vec<Segment> {
        let (b, a) = (self.cfg.before_s * 1000.0, self.cfg.after_s * 1000.0);
        match self.cfg.record_mode {
            RecordMode::Multi => {
                let mut m = self.markers.clone();
                m.sort_by(|x, y| x.partial_cmp(y).unwrap());
                // Merge overlapping or closely following incidents into one clip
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
                    sg.label = format!("Incident {}", i + 1);
                }
                out
            }
            RecordMode::Blue => match (self.blue_start, self.blue_end) {
                (Some(s), Some(e)) if e > s => vec![Segment { start_ms: s, end_ms: e, label: "Blue flag".into() }],
                _ => Vec::new(),
            },
            _ => {
                let t = acc.realtime.current_time_ms();
                vec![Segment { start_ms: (t - b).max(0.0), end_ms: t + a, label: String::new() }]
            }
        }
    }

    /// Playback factor: each "Speed >" raises it by ×1 in ACC (×1 … ×8)
    fn speed_factor(&self) -> f32 {
        if self.cfg.record_mode == RecordMode::Blue { 1.0 + self.cfg.blue_speed_steps.min(7) as f32 } else { 1.0 }
    }

    /// Data for the file name and event folder
    fn name_info(&self, segs: &[Segment], acc: &AccState) -> naming::NameInfo {
        let s = self.session.as_ref();
        let lfm = s.is_some_and(|s| s.race_id != 0);
        let typed = |k: usize| Some(self.names[k].trim().to_string()).filter(|n| !n.is_empty());
        let drv = |rn: Option<i32>, k: usize| -> Option<(i32, String)> {
            // Typed name: with an LFM entry list including the race number, without it just the name
            if let Some(n) = typed(k) {
                return Some((if lfm { rn.filter(|r| *r > 0).unwrap_or(0) } else { 0 }, n));
            }
            rn.map(|r| {
                // LFM: last name · car list from ACC: last name of the first driver from "First Last / …"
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
                // Without an LFM entry list just the name, without the car number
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
            // Without LFM the event name is only an internal tag ("ACC replay", "ACC focus")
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

    /// File name (without extension) and event folder of the finished recording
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

    /// Fallback without LFM: request the car list directly from ACC
    fn load_from_acc(&mut self) {
        let Some(a) = &self.acc else {
            self.lfm_status = "Not connected to ACC".into();
            return;
        };
        if !a.snapshot().connected {
            self.lfm_status = "Not connected to ACC – open the replay in ACC and check the connection".into();
            return;
        }
        let _ = a.request_entry_list();
        let _ = a.request_track_data();
        self.acc_list_pending = Some(Instant::now());
        self.acc_list_last_request = Instant::now();
        self.lfm_status = "Reading car list from ACC …".into();
    }

    /// Runs a replay test in the background: bring ACC to the front, run the action, compare before/after.
    fn run_replay_test(&self, name: &'static str, action: impl FnOnce(&AccClient) -> String + Send + 'static) {
        let Some(acc) = self.acc.clone() else { return };
        let out = self.test_result.clone();
        *out.lock_ok() = format!("{name}: running …");
        std::thread::spawn(move || {
            keys::focus_acc();
            std::thread::sleep(Duration::from_millis(400));
            let before = acc.snapshot().realtime;
            let msg = action(&acc);
            std::thread::sleep(Duration::from_millis(800));
            let after = acc.snapshot().realtime;
            *out.lock_ok() = format!(
                "{name}: {msg}\nTime {} → {}  ·  Focus {} → {}  ·  Replay time {:.0} ms / session time {:.0} ms",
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
                        "✔ OBS connected · recording {}{}",
                        if active { if paused { "paused" } else { "running" } } else { "ready" },
                        if current.is_empty() { String::new() } else { format!(" · scene \"{current}\"") }
                    ),
                    scenes,
                    current,
                    dir,
                })
            });
            let _ = tx.send(r);
        });
        self.obs_rx = Some(rx);
        self.obs_status = "Testing OBS …".into();
    }

    fn assigned_car(&self, acc: &AccState, rn: i32) -> Option<u16> {
        let original = self.manager.replay_number(self.session.as_ref(), rn);
        let direct = if original != rn {
            acc.car_index_for_race_number(original).or_else(|| self.manual_map.get(&rn).copied())
        } else {
            resolve_car(acc, &self.manual_map, rn)
        };
        direct.or_else(|| {
            if !acc.realtime.replay_playing { return None; }
            let id = self.manager.mapped_car(original)?;
            if acc.cars.get(&id).is_some_and(|c| c.race_number > 0 && c.race_number != original) {
                return None;
            }
            Some(id)
        })
    }

    fn build_plan(&self, acc_state: &AccState, dry_run: bool) -> Plan {
        let mut views = Vec::new();
        for (label, rn, cam) in self.planned_views() {
            let Some(idx) = self.assigned_car(acc_state, rn) else { continue };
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
            keyboard_only: recorder::jump::keyboard(self.cfg.replay_mode, acc_state),
        }
    }

    fn recording_problems(&self, acc: &AccState, views: &[(String, i32, String)], segs: &[Segment]) -> Vec<String> {
        let blue = self.cfg.record_mode == RecordMode::Blue;
        let missing: Vec<String> = views
            .iter()
            .filter(|(_, rn, _)| self.assigned_car(acc, *rn).is_none())
            .map(|(_, rn, _)| format!("#{rn}"))
            .collect();
        let mut problems = Vec::new();
        if self.manager.number_conflict(self.session.as_ref()) {
            problems.push("Duplicate LFM number. Check Driver mapping in Incidents.".into());
        }
        if !acc.connected {
            problems.push("ACC is not connected".to_string());
        } else if acc.readonly {
            problems.push("ACC connection is read-only (check commandPassword)".into());
        } else if replay_time_unknown(acc) {
            problems.push("ACC does not report a replay time yet – play the replay in ACC for a few seconds, then scrub to the incident".into());
        }
        if self.me.is_none() {
            problems.push("Your own car is missing".into());
        }
        if self.reported.is_none() {
            problems.push("Reported driver is missing".into());
        }
        if self.third_party && self.involved_other.is_none() {
            problems.push("As a third party, select both directly involved drivers".into());
        }
        if segs.is_empty() {
            problems.push(if blue { "Set lap start and end (end after the start)".to_string() } else { "Mark at least one incident".to_string() });
        }
        if acc.connected && !missing.is_empty() {
            problems.push(format!("Not assigned in the ACC replay: {} – assign with \"Take focus\"", missing.join(", ")));
        }

        problems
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
        self.f9_flash = None;
        self.job = Some(Job::start(plan, acc));
        self.job_notified = false;
    }

    /// Start check without recording, in the background (connecting to OBS can take a few seconds)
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

/// Builds a driver list from the entry list that ACC reports via the broadcasting API.
fn session_from_acc(st: &AccState) -> Option<LfmSession> {
    let mut drivers: Vec<LfmDriver> = st
        .cars
        .values()
        .filter(|c| c.race_number > 0 || !c.drivers.is_empty())
        .map(|c| {
            let names: Vec<&str> = c.drivers.iter().map(|d| d.as_str()).filter(|d| !d.is_empty()).collect();
            let name = if names.is_empty() {
                if c.team_name.is_empty() { "Unknown".to_string() } else { c.team_name.clone() }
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
        event_name: "ACC replay".into(),
        track_name: st.track_name.clone(),
        race_date: String::new(),
        split_count: 1,
        split: 1,
        drivers,
    })
}

/// ACC car index for a race number. Negative numbers stand for cars that are only known via the
/// ACC focus (index = -rn - 1). Otherwise: ACC entry list, then the manual mapping.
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

/// Takes the car focused in ACC for a role (saved replays send no entry list).
/// - ACC knows the race number and it is in the list → select that driver directly
/// - the role already has a driver from the LFM list who is missing in ACC → link that driver to the car
/// - otherwise → add the car as "ACC index n" and select it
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
            // Unlink other drivers that already point to this car
            map.retain(|k, v| *k == rn || *v != idx);
            map.insert(rn, idx);
            return;
        }
    }
    let rn = -(idx as i32) - 1;
    let s = session.get_or_insert_with(|| LfmSession {
        event_name: "ACC focus".into(),
        split: 1,
        split_count: 1,
        ..Default::default()
    });
    if !s.drivers.iter().any(|d| d.race_number == rn) {
        s.drivers.push(LfmDriver {
            race_number: rn,
            first_name: format!("Car ACC index {idx}"),
            split: 1,
            ..Default::default()
        });
        extra.push((rn, Role::None));
    }
    *slot = Some(rn);
}

/// ACC only reports the replay time once the replay has played after loading or connecting.
fn replay_time_unknown(acc: &AccState) -> bool {
    acc.realtime.replay_playing && acc.realtime.current_time_ms() <= 0.0
        && !acc.realtime.file_duration_ms.is_some_and(|d| acc.realtime.file_position(d).is_some())
}

fn parse_race_id(s: &str) -> Option<u64> {
    // Accepts a plain ID or an LFM link – takes the longest run of digits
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
    labels: &HashMap<i32, String>,
    exclude: &[Option<i32>],
    width: f32,
) {
    let text = value.map(|rn| labels.get(&rn).cloned().unwrap_or_else(|| format!("#{rn}"))).unwrap_or_else(|| "– select –".into());
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .truncate()
        .selected_text(text)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "– none –");
            for d in drivers {
                if exclude.contains(&Some(d.race_number)) && *value != Some(d.race_number) {
                    continue;
                }
                let label = labels.get(&d.race_number).cloned().unwrap_or_else(|| d.display());
                ui.selectable_value(value, Some(d.race_number), label);
            }
        });
}

/// "First Last" of a driver
fn full_name(d: &LfmDriver) -> String {
    format!("{} {}", d.first_name.trim(), d.last_name.trim()).trim().to_string()
}

/// Name field next to "Take focus": type freely; with an LFM entry list also pick from the list
/// (picking also sets the car)
fn name_field(ui: &mut egui::Ui, id: &str, name: &mut String, slot: &mut Option<i32>, drivers: &[LfmDriver]) {
    // Use the rest of the row (leave room for the arrow menu; the text field adds its 2 × 8 px margin)
    // Measured against the visible area: available_width() grows with content that overflowed in an
    // earlier frame, so the row would otherwise stay too wide
    let avail = (ui.clip_rect().right() - 40.0 - ui.cursor().left()).min(ui.available_width());
    let w = (avail - if drivers.is_empty() { 24.0 } else { 72.0 }).clamp(170.0, 460.0);
    ui.add(text_field(name).hint_text("Driver name").desired_width(w))
        .on_hover_text("Name for the file name. With an LFM entry list: race number and name, without: just the name");
    if drivers.is_empty() {
        return;
    }
    egui::ComboBox::from_id_salt(format!("{id}_name"))
        .width(24.0)
        .selected_text("")
        .show_ui(ui, |ui| {
            let mut list: Vec<&LfmDriver> = drivers.iter().filter(|d| d.race_number > 0).collect();
            // Drivers of the selected car first (teams with several drivers)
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
                    ui.label("Cameras are loaded once ACC is connected");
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

/// Tab in the header: bold capitals, active tab underlined in green.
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

/// Single-line text field with the same height as the buttons.
fn text_field(text: &mut String) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(text).margin(egui::Margin::symmetric(8, 7))
}

/// Small outline button for secondary actions.
fn small_button(ui: &mut egui::Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).size(13.5)).min_size(egui::vec2(0.0, 26.0))).pulse()
}

/// Button with a green outline (secondary main action).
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
        self.poll(ctx);
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.manager.jump_panel(ctx, self.f9_pending > 0) {
            self.f9_pending = 0;
            return;
        }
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

        // ------------------------------------------------------------ Header
        egui::TopBottomPanel::top("top")
            .frame(egui::Frame::new().fill(theme::BG_DEEP).inner_margin(egui::Margin { left: 20, right: 20, top: 14, bottom: 12 }))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add(egui::Image::new(&self.logo).fit_to_exact_size(egui::vec2(77.0, 30.0)));
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(RichText::new("REPORT RECORDER").font(FontId::new(22.0, theme::bold())).color(TEXT));
                        ui.label(RichText::new(concat!("Report videos for Assetto Corsa Competizione · v", env!("CARGO_PKG_VERSION"))).size(12.5).color(MUTED));
                    });
                    ui.add_space(24.0);
                    ui.spacing_mut().item_spacing.x = 22.0;
                    tab_button(ui, &mut self.tab, Tab::Record, "RECORD");
                    tab_button(ui, &mut self.tab, Tab::Incidents, "INCIDENTS");
                    tab_button(ui, &mut self.tab, Tab::Settings, "SETTINGS");
                    tab_button(ui, &mut self.tab, Tab::Guideline, "GUIDELINE");
                    tab_button(ui, &mut self.tab, Tab::Changelog, "CHANGELOG");
                });
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    let acc_text = if acc.connected {
                        format!(
                            "ACC · {} · {}",
                            if acc.track_name.is_empty() { "connected" } else { &acc.track_name },
                            if acc.realtime.replay_playing { "Replay" } else { "Session" }
                        )
                    } else {
                        "ACC not connected".to_string()
                    };
                    let r = theme::status_pill(ui, acc.connected && !acc.readonly, &acc_text);
                    if !acc.connected {
                        if let Some(e) = acc.error.clone().or_else(|| (!self.acc_info.is_empty()).then(|| self.acc_info.clone())) {
                            r.on_hover_text(e);
                        }
                    }
                    let obs_ok = self.obs_status.starts_with('✔');
                    let obs_text = if self.obs_rx.is_some() {
                        "Testing OBS …".to_string()
                    } else if obs_ok {
                        "OBS connected".to_string()
                    } else if self.obs_status.is_empty() {
                        "OBS not tested".to_string()
                    } else {
                        "OBS not reachable".to_string()
                    };
                    let r = theme::status_pill(ui, obs_ok, &obs_text);
                    if !self.obs_status.is_empty() {
                        r.on_hover_text(self.obs_status.trim_start_matches("✔ ").to_string());
                    }
                    ui.add_space(6.0);
                    if small_button(ui, "Reconnect ACC").clicked() {
                        self.connect_acc();
                    }
                    if acc.connected && small_button(ui, "Reload cars/cameras").clicked() {
                        if let Some(a) = &self.acc {
                            let _ = a.request_entry_list();
                            let _ = a.request_track_data();
                        }
                    }
                    if small_button(ui, "Test OBS").clicked() {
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
                egui::ScrollArea::vertical().id_salt(self.tab as u8).auto_shrink([false, false]).show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin { left: 20, right: 20, top: 18, bottom: 24 })
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 14.0;
                            match self.tab {
                                Tab::Incidents => self.incidents_ui(ui, &acc),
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
        self.manager.cancel_jump();
        // If a prompt window is open: treat it as cancel
        if let Some(j) = &self.job {
            j.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        self.cfg.save();
        if let Some(a) = &self.acc {
            a.disconnect();
        }
    }
}

/// Position of the prompt window: top left, offset to the side (can be changed via LFMRR_PX in the debug build)
fn prompt_pos() -> [f32; 2] {
    #[cfg(debug_assertions)]
    if let Some(x) = std::env::var("LFMRR_PX").ok().and_then(|v| v.parse().ok()) {
        return [x, 60.0];
    }
    [40.0, 140.0]
}

impl App {
    /// Feedback for F9: note in the tool; when triggered by the hotkey also a sound and an overlay on top of ACC.
    fn f9_feedback(&mut self, msg: String, ok: bool, from_key: bool) {
        if from_key && self.cfg.f9_sound {
            hotkey::beep(ok, self.cfg.f9_volume);
        }
        self.f9_flash = Some((Instant::now(), msg, ok, from_key && self.cfg.f9_toast));
    }

    /// Small overlay at the top of the screen (always on top, does not take the focus from ACC).
    fn f9_toast(&mut self, ctx: &egui::Context) {
        let starting = self.cfg.f9_toast && self.job.as_ref().is_some_and(|job| {
            !job.cancel.load(std::sync::atomic::Ordering::SeqCst)
                && job.progress.lock_ok().show_start_notice(Instant::now())
        });
        let (msg, ok) = if starting {
            (String::new(), true)
        } else {
            let Some((t, msg, ok, true)) = self.f9_flash.clone() else { return };
            if t.elapsed() > Duration::from_millis(2500) { return; }
            (msg, ok)
        };
        ctx.request_repaint_after(Duration::from_millis(100));
        let (w, h) = if starting { (580.0, 110.0) } else { (420.0, 64.0) };
        let mon = ctx.input(|i| i.viewport().monitor_size).unwrap_or(egui::vec2(1920.0, 1080.0));
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of(("lfmrr_toast", starting)),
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
                let color = if starting { WARN } else if ok { ACCENT } else { DANGER };
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BG_DEEP).stroke(egui::Stroke::new(2.0_f32, color)).inner_margin(egui::Margin::symmetric(16, 10)))
                    .show(ctx, |ui| {
                        if starting {
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new("Recording sequence started").font(FontId::new(19.0, theme::bold())).color(WARN));
                                ui.add_space(4.0);
                                ui.label(RichText::new("Keep ACC in the foreground. Do not use the mouse or keyboard until you see “Recording finished”.").size(17.0).color(TEXT));
                            });
                            return;
                        }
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

    /// Prompt window during the recording (always on top, offset to the side), e.g. for the F7 camera.
    fn prompt_window(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.job else { return };
        let progress = job.progress.clone();
        let text = progress.lock_ok().prompt.clone();
        let Some(text) = text else { return };
        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("lfmrr_prompt"),
            egui::ViewportBuilder::default()
                .with_title("LFM Report Recorder – Please adjust")
                .with_always_on_top()
                .with_inner_size([440.0, 300.0])
                .with_resizable(false)
                .with_position(prompt_pos()),
            |ctx, _class| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::CARD).inner_margin(egui::Margin::same(20)))
                    .show(ctx, |ui| {
                        theme::tag(ui, "", "Set up the free camera");
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(RichText::new(&text).color(TEXT)).wrap());
                        ui.add_space(12.0);
                        ui.horizontal(|ui| {
                            if theme::primary_button(ui, "OK – continue", true).clicked() {
                                progress.lock_ok().prompt_answer = Some(true);
                            }
                            if ui.button("Cancel").pulse().clicked() {
                                progress.lock_ok().prompt_answer = Some(false);
                            }
                        });
                    });
                if ctx.input(|i| i.viewport().close_requested()) {
                    // Closing via the X: same as cancel
                    progress.lock_ok().prompt_answer = Some(false);
                }
            },
        );
    }
}

const CHANGELOG: &str = include_str!("../CHANGELOG.md");
/// Official ACC reporting guideline (linked in the LFM FAQ)
const GUIDELINE_URL: &str = "https://drive.google.com/file/d/13kz8WVGOGjbKvZv7in6232_IgYrWa41U/view";
const LFM_FAQ_URL: &str = "https://lowfuelmotorsport.com/faq?tab=faq";

/// Shows CHANGELOG.md: "## Version" becomes a card, "- " becomes a bullet point.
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
        let title = if i == 0 { format!("{head}  ·  current") } else { head.clone() };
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
    theme::section(ui, "", "LFM reporting guideline (ACC)", |ui| {
        theme::hint(ui, "The key points for a valid report. The tool takes care of views, standings, length and x1 playback – uploading and the form are up to you.");
        ui.horizontal_wrapped(|ui| {
            if outline_button(ui, "Open ACC reporting guideline (PDF)", true).on_hover_text(GUIDELINE_URL).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(GUIDELINE_URL));
            }
            if small_button(ui, "LFM FAQ on reports").on_hover_text(LFM_FAQ_URL).clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(LFM_FAQ_URL));
            }
        });
        theme::hint(ui, "The official LFM guideline always takes precedence – the points below are a summary.");
        for t in [
            "Only one incident per report, a single video.",
            "Standings overview visible or briefly shown at the start (TAB).",
            "HUD with throttle/brake pedal display visible and readable throughout.",
            "Both driver views with Far Chase (3 × F1); as a third party both involved drivers + your own view.",
            "For intent or decisive steering inputs also the cockpit with a visible steering wheel.",
            "Max. 3 minutes, x1 playback (exception blue flag: whole lap, may be sped up).",
            "Upload e.g. to YouTube \"unlisted\" or Streamable, viewable without login, no ads, available for at least 14 days.",
            "Max. 2 reports per race, up to 48 h (patrons 72 h) after the session start.",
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

        if !running && self.cfg.record_mode == RecordMode::Multi && !self.markers.is_empty() {
            let times = self.markers.iter().map(|t| fmt_time(*t)).collect::<Vec<_>>().join(", ");
            theme::note(ui, ACCENT, format!("Review markers · {times} · Check drivers and cameras, then choose Start recording."));
        }

        // -------------------------------------------------------- 1 Driver list
        theme::section(ui, "1", "Driver list", |ui| {
            ui.add_enabled_ui(!running, |ui| self.record_replay(ui, acc));
            ui.separator();
            theme::field_label(ui, "LFM session ID or link · split");
            ui.horizontal_wrapped(|ui| {
                let w = (ui.available_width() - 260.0).clamp(160.0, 360.0);
                let r = ui.add(text_field(&mut self.race_id_input).hint_text("e.g. 352579").desired_width(w));
                ui.add(egui::DragValue::new(&mut self.split).range(1..=15).prefix("Split "));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if outline_button(ui, "Load entry list", self.lfm_rx.is_none()).clicked() || enter {
                    self.load_entrylist();
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Without LFM:").color(MUTED));
                let busy = self.acc_list_pending.is_some();
                if ui
                    .add_enabled(acc.connected && !busy, egui::Button::new("Load car list from ACC replay"))
                    .on_hover_text("Reads race numbers and driver names directly from ACC. For saved replays use the file scanner above or \"Take focus\" instead.")
                    .on_disabled_hover_text("Connect to ACC and load a replay first")
                    .clicked()
                {
                    self.load_from_acc();
                }
            });
            if !self.lfm_status.is_empty() {
                theme::hint(ui, self.lfm_status.clone());
            }
        });

        // -------------------------------------------------------- 2 Drivers
        theme::section(ui, "2", "Involved drivers", |ui| {
            let drivers = self.session.as_ref().map(|s| s.drivers.clone()).unwrap_or_default();
            let labels: HashMap<_,_> = drivers.iter().map(|d| {
                let n = d.race_number;
                let original = self.manager.replay_number(self.session.as_ref(), n);
                let mut label = d.display();
                if original != n { label.push_str(&format!(" → Replay #{original}")); }
                if n > 0 && acc.car_index_for_race_number(original).is_none() {
                    if let Some(index) = self.assigned_car(acc,n) {
                        label.push_str(&format!(" → ACC index {index}"));
                    } else if acc.connected { label.push_str(" (not assigned)"); }
                }
                (n,label)
            }).collect();
            let focus_idx = acc.realtime.focused_car_index;
            let can_focus = acc.connected && focus_idx >= 0;
            let focus_btn_text = format!("◎ Take focus · {}", focus_label(acc, focus_idx));
            let focus_tip = "Takes the car that is currently in focus in ACC. For saved replays: switch to the car in ACC and click here. If an LFM driver is selected, they are linked to this car.";
            if drivers.is_empty() {
                theme::hint(ui, "Pick drivers from the list or – for saved replays – switch to the car in ACC and click \"Take focus\".");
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
                        driver_combo(ui, id, slot, &drivers, &labels, &ex, w);
                        if ui.add_enabled(can_focus, egui::Button::new(&focus_btn_text)).on_hover_text(focus_tip).clicked() {
                            take_focus(slot, acc, session, map, extra);
                        }
                        let lfm = session.as_ref().is_some_and(|s| s.race_id != 0);
                        name_field(ui, id, name, slot, if lfm { &drivers } else { &[] });
                    });
                    // With an LFM entry list: take the name of the selected driver
                    if *slot != before && session.as_ref().is_some_and(|s| s.race_id != 0) {
                        *name = slot.and_then(|rn| drivers.iter().find(|d| d.race_number == rn)).map(full_name).unwrap_or_default();
                    }
                };
                row(ui, "Me (reporting driver)", "me", me, name_me, [*reported, *involved_other], session, manual_map, extra);
                row(ui, "Reported driver (at fault)", "reported", reported, name_rep, [*me, *involved_other], session, manual_map, extra);
                ui.checkbox(third_party, "I am a third party (not directly involved)");
                if *third_party {
                    row(ui, "Second directly involved driver", "other", involved_other, name_other, [*me, *reported], session, manual_map, extra);
                }
            }
            let drivers = self.session.as_ref().map(|s| s.drivers.clone()).unwrap_or_default();
            if self.third_party {
                egui::CollapsingHeader::new(RichText::new("Additional driver views").color(TEXT))
                    .id_salt("extras_header")
                    .show(ui, |ui| {
                        theme::hint(ui, "Further cars that should be shown in the video (Far Chase).");
                        if ui
                            .add_enabled(can_focus, egui::Button::new(format!("+ Add focused car · {}", focus_label(acc, focus_idx))))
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
            theme::subhead(ui, "Additional views");
            ui.checkbox(&mut self.cockpit_views, "Cockpit with steering wheel (for intent or decisive steering inputs)");
            ui.checkbox(&mut self.top_view, "Top view of the driver at fault (optional)");
        });

        // -------------------------------------------------------- 3 Time
        let now_ms = acc.realtime.current_time_ms();
        let time_ok = acc.connected && !replay_time_unknown(acc);
        theme::section(ui, "3", "Time window", |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (key, text) in [(RecordMode::Single, "Single incident"), (RecordMode::Multi, "Multiple incidents"), (RecordMode::Blue, "Blue flag")] {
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
                            theme::subhead(ui, if rt.file_duration_ms.is_some() { "Replay position · file" } else if rt.replay_playing { "ACC time · unverified" } else { "Session time" });
                            ui.label(RichText::new(fmt_time(now_ms)).font(FontId::new(32.0, theme::bold())).color(TEXT));
                            ui.label(
                                RichText::new(format!("Focus {} · {}", focus_label(acc, rt.focused_car_index), if rt.camera.is_empty() { "–" } else { &rt.camera }))
                                    .size(12.5)
                                    .color(MUTED),
                            );
                        });
                    });
                ui.add_space(12.0);
                if self.cfg.record_mode != RecordMode::Blue {
                    ui.vertical(|ui| {
                        theme::field_label(ui, "Seconds before");
                        ui.add(egui::DragValue::new(&mut self.cfg.before_s).range(1.0..=120.0).speed(0.5).suffix(" s"));
                    });
                    ui.vertical(|ui| {
                        theme::field_label(ui, "Seconds after");
                        ui.add(egui::DragValue::new(&mut self.cfg.after_s).range(1.0..=120.0).speed(0.5).suffix(" s"));
                    });
                } else {
                    ui.vertical(|ui| {
                        theme::field_label(ui, "Playback speed");
                        let mut factor = self.cfg.blue_speed_steps.min(7) + 1;
                        if ui.add(egui::DragValue::new(&mut factor).range(1..=8).prefix("×")).changed() {
                            self.cfg.blue_speed_steps = factor.clamp(1, 8) - 1;
                        }
                    });
                }
            });

            // F9 and markers
            let mut f9 = std::mem::take(&mut self.f9_pending);
            let from_key = f9 > 0;
            if from_key && running {
                // F9 during the recording: cancel (e.g. after an error at the start)
                if let Some(j) = &self.job {
                    if !j.cancel.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        self.f9_feedback("Cancelling recording".into(), false, true);
                    }
                }
            }
            match self.cfg.record_mode {
                RecordMode::Multi => {
                    ui.horizontal_wrapped(|ui| {
                        if outline_button(ui, "+ Mark incident (F9)", time_ok && !running).clicked() {
                            f9 += 1;
                        }
                        if !self.markers.is_empty() && small_button(ui, "Clear all").clicked() {
                            self.markers.clear();
                        }
                    });
                    if f9 > 0 && !running {
                        if time_ok {
                            self.markers.push(now_ms);
                            self.f9_feedback(format!("Incident {} marked · {}", self.markers.len(), fmt_time(now_ms)), true, from_key);
                        } else {
                            self.f9_feedback("No replay time – cannot set a marker".into(), false, from_key);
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
                            if !running && small_button(ui, "✖").on_hover_text("Remove marker").clicked() {
                                remove = Some(*i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        self.markers.remove(i);
                    }
                    if self.markers.is_empty() {
                        theme::hint(ui, "Scrub the replay to each incident and mark it with F9 (works directly in ACC too). All incidents end up one after another in a single video – for repeated misconduct.");
                    }
                }
                RecordMode::Blue => {
                    ui.horizontal_wrapped(|ui| {
                        if outline_button(ui, "Set lap start", time_ok && !running).clicked() {
                            self.blue_start = Some(now_ms);
                            self.blue_end = None;
                        }
                        if outline_button(ui, "Set lap end", time_ok && !running && self.blue_start.is_some()).clicked() {
                            self.blue_end = Some(now_ms);
                        }
                        if (self.blue_start.is_some() || self.blue_end.is_some()) && small_button(ui, "Reset").clicked() {
                            self.blue_start = None;
                            self.blue_end = None;
                        }
                    });
                    if f9 > 0 && !running {
                        if !time_ok {
                            self.f9_feedback("No replay time – cannot set a marker".into(), false, true);
                        } else if self.blue_start.is_none() || self.blue_end.is_some() {
                            self.blue_start = Some(now_ms);
                            self.blue_end = None;
                            self.f9_feedback(format!("Lap start set · {}", fmt_time(now_ms)), true, true);
                        } else {
                            self.blue_end = Some(now_ms);
                            let ok = now_ms > self.blue_start.unwrap_or(0.0);
                            self.f9_feedback(
                                if ok { format!("Lap end set · {}", fmt_time(now_ms)) } else { "Lap end is before the start – please set it again".into() },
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
                        ui.label(RichText::new("· End").color(MUTED));
                        ui.label(RichText::new(fmt_opt(self.blue_end)).monospace().color(TEXT));
                        if let (Some(a), Some(b)) = (self.blue_start, self.blue_end) {
                            let col = if b > a { ACCENT } else { DANGER };
                            ui.label(RichText::new(format!("· Lap {:.0} s", (b - a) / 1000.0)).color(col));
                        }
                    });
                    theme::hint(ui, "F9 alternately sets start and end. Per the guideline the whole lap is shown; faster playback is allowed and the video may be longer than 3 minutes.");
                }
                _ => {
                    theme::hint(ui, "Scrub the replay in ACC to the incident and click \"Start recording\" (or press F9 directly in ACC) – this position is the reference point. F9 during the recording cancels it.");
                }
            }
            self.f9_pending = f9;
            if let Some((t, msg, ok, _)) = &self.f9_flash {
                if t.elapsed() < Duration::from_secs(4) {
                    theme::note(ui, if *ok { ACCENT } else { DANGER }, format!("{} {msg}", if *ok { "✔" } else { "✖" }));
                }
            }
            if !self.f9_status.is_empty() {
                theme::note(ui, WARN, format!("⚠ F9 hotkey: {}", self.f9_status));
            }
            if acc.connected && replay_time_unknown(acc) {
                theme::note(
                    ui,
                    WARN,
                    "⚠ ACC does not report a replay time yet. After loading the replay (or after starting the tool), play the replay in ACC for a few seconds first – only then does ACC know the time.",
                );
            }
        });

        // -------------------------------------------------------- 4 Plan
        let views = self.planned_views();
        let segs = self.segments(acc);
        let blue = self.cfg.record_mode == RecordMode::Blue;
        let clip = segs.iter().map(|s| (s.end_ms - s.start_ms) / 1000.0).sum::<f32>() / self.speed_factor();
        let total = clip * views.len() as f32 + if views.is_empty() { 0.0 } else { self.cfg.standings_tab_s };
        let problems = self.recording_problems(acc, &views, &segs);

        theme::section(ui, "4", "Recording", |ui| {
            if views.is_empty() {
                theme::hint(ui, "Once the drivers are selected, the order of the views appears here.");
            } else {
                if self.cfg.standings_tab_s > 0.0 {
                    plan_row(ui, "0", "Standings (TAB)", "Overview", self.cfg.standings_tab_s, true);
                }
                for (i, (label, rn, cam)) in views.iter().enumerate() {
                    let ok = !acc.connected || self.assigned_car(acc, *rn).is_some();
                    let cam_short = cam.rsplit('/').next().unwrap_or(cam);
                    let short = label.rsplit_once(" – ").map(|(a, _)| a).unwrap_or(label);
                    plan_row(ui, &(i + 1).to_string(), short, cam_short, clip, ok);
                    let _ = i;
                }
            }
            ui.add_space(2.0);
            if segs.len() > 1 && !views.is_empty() {
                theme::hint(ui, format!("Each view shows {} incidents one after another.", segs.len()));
            }
            let len_color = if total > MAX_VIDEO_S && !blue { WARN } else { ACCENT };
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("VIDEO LENGTH").font(FontId::new(13.0, theme::bold())).color(MUTED));
                ui.label(RichText::new(format!("approx. {:.0} s", total)).font(FontId::new(17.0, theme::bold())).color(len_color));
                ui.label(
                    RichText::new(if blue { "· Blue flag: may be longer than 3 min" } else { "· max. 3 min per guideline" })
                        .size(13.0)
                        .color(MUTED),
                );
            });
            if total > MAX_VIDEO_S && !blue {
                theme::note(ui, WARN, "Shorten the time window or deselect optional views – only blue flag cases may be longer.");
            }
            let done = self.reports_this_race();
            if !done.is_empty() {
                let c = if done.len() >= 2 { WARN } else { MUTED };
                let names: Vec<String> = done.iter().map(|e| e.reported.clone()).collect();
                theme::note(ui, c, format!("{}Already recorded {} report(s) for this race: {}", if done.len() >= 2 { "⚠ " } else { "" }, done.len(), names.join(", ")));
                if done.len() >= 2 {
                    theme::hint(ui, "Per the guideline at most 2 reports are allowed per race (exception: endurance races).");
                }
            }
            if !self.cfg.obs_scene.is_empty() && !self.obs_scenes.is_empty() && !self.obs_scenes.contains(&self.cfg.obs_scene) {
                theme::note(ui, WARN, format!("⚠ OBS scene \"{}\" does not exist in OBS (check the settings)", self.cfg.obs_scene));
            }
            for p in &problems {
                theme::note(ui, DANGER, format!("✖ {p}"));
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if running {
                    if theme::danger_button(ui, "Cancel (F9)").clicked() {
                        if let Some(j) = &self.job {
                            j.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    if let Some(j) = &self.job {
                        let g = j.progress.lock_ok();
                        ui.spinner();
                        if j.cancel.load(std::sync::atomic::Ordering::SeqCst) {
                            ui.label(RichText::new("Cancelling … stopping OBS, pausing the replay").color(WARN));
                        } else {
                            ui.label(RichText::new(format!("{}Step {}/{} · {}", if g.dry_run { "Dry run · " } else { "" }, g.step, g.steps, g.current)).color(TEXT));
                        }
                    }
                    self.f9_pending = 0;
                } else {
                    let can = problems.is_empty() && !views.is_empty();
                    let mut start = theme::primary_button(ui, "Start recording", can).clicked();
                    if self.f9_pending > 0 {
                        self.f9_pending = 0;
                        if can {
                            start = true;
                            if self.cfg.f9_sound { hotkey::beep(true, self.cfg.f9_volume); }
                        } else {
                            self.f9_feedback("Cannot record – check the notes in the tool".into(), false, true);
                        }
                    }
                    if start {
                        self.start_job(acc, false);
                    }
                    if outline_button(ui, "Dry run", can).on_hover_text("Play through the whole sequence in ACC without OBS recording").clicked() {
                        self.start_job(acc, true);
                    }
                    let checking = self.check_rx.is_some();
                    if outline_button(ui, "Start check", self.acc.is_some() && !checking)
                        .on_hover_text("Checks ACC, the ACC window, OBS, scene, recording folder and disk space without recording. Also runs automatically before every recording.")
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
                    theme::subhead(ui, "Start check");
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
                    theme::hint(ui, format!("File name: {}{stem}", folder.map(|f| format!("{f}\\")).unwrap_or_default()));
                }
            }
        });

        // -------------------------------------------------------- Log
        if let Some(j) = &self.job {
            let g = j.progress.lock_ok();
            theme::section(ui, "", "Log", |ui| {
                ui.horizontal_wrapped(|ui| {
                    if small_button(ui, "Copy log").clicked() {
                        ui.ctx().copy_text(g.log.join("\n"));
                    }
                    if let Some(path) = g.output_path.as_ref().filter(|p| !p.is_empty() && !g.running) {
                        let name = std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                        ui.label(RichText::new(name).color(ACCENT));
                        if small_button(ui, "Open folder").clicked() {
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
                                let color = if l.contains('✖') || l.contains("Aborted") {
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

/// One row of the recording plan: number, description, camera, duration.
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
            theme::hint(ui, "Connection to the ACC broadcasting interface (Documents\\Assetto Corsa Competizione\\Config\\broadcasting.json).");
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
                if outline_button(ui, "Connect", true).clicked() {
                    self.cfg.save();
                    self.connect_acc();
                }
                if ui.button("Read from broadcasting.json").pulse().clicked() {
                    match acc::read_broadcasting_json() {
                        Ok(b) => {
                            if b.port == 0 {
                                self.acc_info = "broadcasting.json: port is 0 – broadcasting disabled".into();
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
                    .button("Write broadcasting.json")
                    .on_hover_text("Writes the port and passwords above into the ACC configuration (a backup is created). Restart ACC afterwards.")
                    .clicked()
                {
                    let b = acc::BroadcastingJson {
                        port: self.cfg.acc_port,
                        connection_password: self.cfg.acc_connection_password.clone(),
                        command_password: self.cfg.acc_command_password.clone(),
                    };
                    self.acc_info = match acc::write_broadcasting_json(&b) {
                        Ok(p) => format!("Written: {} – restart ACC", p.display()),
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
            theme::hint(ui, "OBS 28 or newer: Tools → WebSocket Server Settings → enable.");
            egui::Grid::new("obss").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                theme::field_label(ui, "Host");
                ui.add(text_field(&mut self.cfg.obs_host));
                ui.end_row();
                theme::field_label(ui, "Port");
                ui.add(egui::DragValue::new(&mut self.cfg.obs_port));
                ui.end_row();
                theme::field_label(ui, "Password");
                ui.add(text_field(&mut self.cfg.obs_password).password(true));
                ui.end_row();
            });
            ui.horizontal_wrapped(|ui| {
                if outline_button(ui, "Test connection", self.obs_rx.is_none()).clicked() {
                    self.cfg.save();
                    self.test_obs();
                }
                if !self.obs_status.is_empty() {
                    let ok = self.obs_status.starts_with('✔');
                    theme::note(ui, if ok { ACCENT } else { DANGER }, self.obs_status.clone());
                }
            });
            ui.add_space(4.0);
            theme::field_label(ui, "Scene for reports (activated before recording)");
            ui.horizontal_wrapped(|ui| {
                let shown = if self.cfg.obs_scene.is_empty() { "(don't change)".to_string() } else { self.cfg.obs_scene.clone() };
                egui::ComboBox::from_id_salt("obs_scene").selected_text(shown).width(260.0).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.cfg.obs_scene, String::new(), "(don't change)");
                    for sc in &self.obs_scenes {
                        ui.selectable_value(&mut self.cfg.obs_scene, sc.clone(), sc);
                    }
                });
                if self.obs_scenes.is_empty() {
                    ui.label(RichText::new("Scenes appear after \"Test connection\"").size(12.5).color(MUTED));
                } else if !self.obs_current_scene.is_empty() {
                    ui.label(RichText::new(format!("active: {}", self.obs_current_scene)).size(12.5).color(MUTED));
                }
            });
            if !self.obs_dir.is_empty() {
                theme::hint(ui, format!("Recording folder: {}", self.obs_dir));
            }
            theme::hint(ui, "Pausing between views only works if the recording in OBS uses its own encoder (not \"Same as stream\"). Otherwise turn off \"Pause between views\".");
        });

        // -------------------------------------------------------- Files & hotkeys
        theme::section(ui, "", "Files & hotkeys", |ui| {
            ui.checkbox(&mut self.cfg.rename_files, "Automatically rename the finished recording and move it into a folder per event");
            if self.cfg.rename_files {
                egui::Grid::new("names").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                    theme::field_label(ui, "File name");
                    ui.add(text_field(&mut self.cfg.file_template).desired_width(420.0));
                    ui.end_row();
                    theme::field_label(ui, "Folder per event");
                    ui.add(text_field(&mut self.cfg.folder_template).desired_width(420.0).hint_text("empty = no subfolder"));
                    ui.end_row();
                });
                ui.horizontal_wrapped(|ui| {
                    if small_button(ui, "Default").on_hover_text("Reset both templates to the default").clicked() {
                        self.cfg.file_template = naming::DEFAULT_FILE_TEMPLATE.into();
                        self.cfg.folder_template = naming::DEFAULT_FOLDER_TEMPLATE.into();
                    }
                    let ex = naming::NameInfo::example();
                    let tpl = if self.cfg.file_template.trim().is_empty() { naming::DEFAULT_FILE_TEMPLATE } else { self.cfg.file_template.as_str() };
                    let folder = naming::render(&self.cfg.folder_template, &ex);
                    ui.label(
                        RichText::new(format!("Example: {}{}.mkv", if folder.is_empty() { String::new() } else { format!("{folder}\\") }, naming::render(tpl, &ex)))
                            .size(12.5)
                            .color(MUTED),
                    );
                });
                let list: Vec<String> = naming::PLACEHOLDERS.iter().map(|(k, d)| format!("{k} {d}")).collect();
                theme::hint(ui, format!("Placeholders: {}. If a value is missing (e.g. without an LFM session), the placeholder is dropped. Invalid characters are replaced, existing files are never overwritten (_2, _3 …). The folder is created inside the OBS recording folder.", list.join(" · ")));
            }
            ui.checkbox(&mut self.cfg.hotkey_f9, "Global F9 hotkey (works directly in ACC too)");
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.cfg.f9_sound, "Confirmation sound on F9 and at the end of a recording");
                ui.checkbox(&mut self.cfg.f9_toast, "Show overlays in ACC for F9, recording start and completion");
                if small_button(ui, "Test").clicked() {
                    self.f9_feedback("Incident 1 marked · 05:12.4 (test)".into(), true, true);
                }
            });
            if self.cfg.f9_sound {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Volume").color(MUTED));
                    let r = ui.add(egui::Slider::new(&mut self.cfg.f9_volume, 1..=100).suffix(" %"));
                    // Play a short preview on release
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        hotkey::beep(true, self.cfg.f9_volume);
                    }
                });
            }
            theme::hint(ui, "F9: single incident → start recording · multiple incidents → mark incident · blue flag → set lap start/end. Changes take effect after restarting the tool.");
            if !self.f9_status.is_empty() {
                theme::note(ui, WARN, format!("⚠ {}", self.f9_status));
            } else if self.f9_rx.is_some() {
                theme::note(ui, ACCENT, "✔ F9 is active");
            }
            if !self.history.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{} report(s) stored in the counter", self.history.len())).color(MUTED));
                    if small_button(ui, "Clear counter").clicked() {
                        self.history.clear();
                        config::save_history(&self.history);
                    }
                });
            }
        });

        // -------------------------------------------------------- Drivers & cameras
        theme::section(ui, "", "Drivers & cameras", |ui| {
            theme::field_label(ui, "My Steam ID (selects your car automatically after loading the LFM entry list)");
            ui.add(text_field(&mut self.cfg.my_steam_id).hint_text("7656119…").desired_width(260.0));
            ui.add_space(4.0);
            theme::hint(ui, "Cameras are read from ACC once the connection is up.");
            theme::field_label(ui, "Mandatory view (Far Chase)");
            camera_combo(ui, "cam_chase", &mut self.cfg.cam_chase, acc);
            theme::field_label(ui, "Cockpit (steering wheel visible)");
            camera_combo(ui, "cam_cockpit", &mut self.cfg.cam_cockpit, acc);
            theme::field_label(ui, "Top view (optional)");
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut self.cfg.top_f7, true, "F7 – free camera straight from above");
                ui.radio_value(&mut self.cfg.top_f7, false, "ACC camera");
            });
            if self.cfg.top_f7 {
                ui.horizontal_wrapped(|ui| {
                    ui.radio_value(&mut self.cfg.f7_manual, false, "Set up automatically");
                    ui.radio_value(&mut self.cfg.f7_manual, true, "Adjust myself (prompt window)");
                });
            }
            if self.cfg.top_f7 && self.cfg.f7_manual {
                theme::hint(ui, "Before the top view the tool pauses the replay and shows a window that stays on top. You set up the free camera in ACC yourself and confirm with OK – then the recording continues.");
            }
            if self.cfg.top_f7 && !self.cfg.f7_manual {
                theme::hint(ui, "The tool presses F7, tilts the camera all the way down while holding the left mouse button, speeds it up with the mouse wheel and moves it up out of the car by holding arrow down. The hold time sets the height.");
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Height: hold arrow down").color(MUTED));
                    ui.add(egui::DragValue::new(&mut self.cfg.f7_back_ms).range(0..=10000).speed(20).suffix(" ms"));
                    ui.label(RichText::new("Speed: mouse wheel up").color(MUTED));
                    ui.add(egui::DragValue::new(&mut self.cfg.f7_wheel).range(0..=20).suffix(" notches"))
                        .on_hover_text("Mouse wheel notches up before moving up. Each notch makes the F7 camera faster – shorten the hold time for the height if needed.");
                    ui.label(RichText::new("Mouse down").color(MUTED));
                    ui.add(egui::DragValue::new(&mut self.cfg.f7_mouse_px).range(200..=20000).speed(50).suffix(" px"));
                    ui.label(RichText::new("Sideways rotation").color(MUTED));
                    ui.add(egui::DragValue::new(&mut self.cfg.f7_yaw_px).range(-5000..=5000).speed(10).suffix(" px"))
                        .on_hover_text("Rotates the camera before tilting. Positive = right, negative = left. Adjust so the car is vertical in the picture.");
                    let (px, yaw, ms, wheel, click_y) = (self.cfg.f7_mouse_px, self.cfg.f7_yaw_px, self.cfg.f7_back_ms, self.cfg.f7_wheel, self.cfg.free_click_y);
                    if ui.button("Test").pulse().on_hover_text("Brings ACC to the front and sets up the F7 camera on the focused car").clicked() {
                        self.run_replay_test("F7 camera", move |_| {
                            keys::click_free_area(click_y);
                            std::thread::sleep(Duration::from_millis(300));
                            recorder::setup_f7_camera(px, yaw, ms, wheel, click_y);
                            // Reset the camera speed right away (like after a recording), otherwise it gets faster with every test
                            std::thread::sleep(Duration::from_millis(1500));
                            recorder::f7_wheel_back(click_y, wheel);
                            "F7 + mouse + arrow down sent – is the height right?".into()
                        });
                    }
                });
                self.test_result_ui(ui);
            } else {
                camera_combo(ui, "cam_top", &mut self.cfg.cam_top, acc);
            }
        });

        // -------------------------------------------------------- Sequence
        theme::section(ui, "", "Sequence & standings", |ui| {
            egui::Grid::new("ablauf").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                theme::field_label(ui, "Pre-roll before each view");
                ui.add(egui::DragValue::new(&mut self.cfg.preroll_s).range(1.0..=10.0).speed(0.1).suffix(" s"));
                ui.end_row();
                theme::field_label(ui, "Standings (TAB) before the first view");
                ui.add(egui::DragValue::new(&mut self.cfg.standings_tab_s).range(0.0..=10.0).speed(0.1).suffix(" s"));
                ui.end_row();
                theme::field_label(ui, "Click into the picture (hides the bar)");
                ui.add(egui::Slider::new(&mut self.cfg.free_click_y, 0.1..=0.8).custom_formatter(|v, _| format!("{:.0} % height", v * 100.0)))
                    .on_hover_text("Share of the window height from the top, horizontally always the center. The spot should be free of HUD elements.");
                ui.end_row();
                theme::field_label(ui, "Set HUD page");
                egui::ComboBox::from_id_salt("hud")
                    .selected_text(if self.cfg.hud_page.is_empty() { "don't change".to_string() } else { self.cfg.hud_page.clone() })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.cfg.hud_page, String::new(), "don't change");
                        for p in &acc.hud_pages {
                            ui.selectable_value(&mut self.cfg.hud_page, p.clone(), p);
                        }
                    });
                ui.end_row();
            });
            theme::hint(ui, "Standings are shown as a separate section before the first view. 0 = off.");
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut self.cfg.standings_toggle, false, "Hold TAB");
                ui.radio_value(&mut self.cfg.standings_toggle, true, "TAB on/off (press once)");
            });
            ui.checkbox(&mut self.cfg.pause_between_views, "Pause the recording between views (clean cuts)");
            ui.checkbox(&mut self.cfg.focus_acc, "Bring the ACC window to the front before starting");
            let toggle = self.cfg.standings_toggle;
            let secs = self.cfg.standings_tab_s.max(1.0);
            let gap = self.cfg.bar_gap_ms;
            let click_y = self.cfg.free_click_y;
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Test standings:").color(MUTED));
                if ui.button("TAB").pulse().on_hover_text("Brings ACC to the front and shows and hides the standings").clicked() {
                    self.run_replay_test("Standings (TAB)", move |_| {
                        send_tab(toggle, secs);
                        "TAB sent – were the standings visible?".into()
                    });
                }
                if ui
                    .button("As in recording")
                    .on_hover_text("Pause/Play in the bar (2× Enter), click into the picture, wait briefly, click again, then TAB")
                    .clicked()
                {
                    self.run_replay_test("Standings after bar", move |_| {
                        recorder::bar::goto(recorder::bar::PAUSE, gap, click_y);
                        recorder::bar::enter(gap);
                        std::thread::sleep(Duration::from_millis(400));
                        recorder::bar::enter(gap);
                        keys::click_free_area(click_y);
                        std::thread::sleep(Duration::from_millis(1500));
                        keys::click_free_area(click_y);
                        std::thread::sleep(Duration::from_millis(400));
                        send_tab(toggle, secs);
                        "Bar + TAB sent – were the standings visible?".into()
                    });
                }
            });
            self.test_result_ui(ui);
        });

        // -------------------------------------------------------- Replay control
        self.replay_control_ui(ui, acc);

        // -------------------------------------------------------- Diagnostics
        theme::section(ui, "", "Diagnostics", |ui| {
            let c = &acc.packet_counts;
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "Registration {} · realtime {} · car updates {}\nEntry list {} · car data {} · track {}\nEntry list requested: {}× · cars: {}/{} known",
                        c[1], c[2], c[3], c[4], c[6], c[5], acc.entry_list_requests, acc.known_cars(), acc.cars.len()
                    ))
                    .monospace()
                    .color(MUTED),
                )
                .wrap(),
            );
            if let Some(e) = &acc.last_parse_error {
                theme::note(ui, DANGER, format!("Last packet error: {e}"));
            }
        });

        ui.horizontal_wrapped(|ui| {
            if theme::primary_button(ui, "Save settings", true).clicked() {
                self.cfg.save();
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("lfmrr_saved"), Instant::now()));
            }
            let saved = ui.ctx().data(|d| d.get_temp::<Instant>(egui::Id::new("lfmrr_saved")));
            if saved.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) {
                theme::note(ui, ACCENT, "✔ Saved");
            } else {
                theme::hint(ui, "Also saved automatically on close.");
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
        theme::section(ui, "", "Replay control", |ui| {
            theme::hint(ui, "Saved replays do not accept direct ACC commands. In that case the tool operates the replay bar via the keyboard. Each test briefly brings ACC to the front.");
            egui::Grid::new("replay").num_columns(2).spacing([16.0, 10.0]).show(ui, |ui| {
                theme::field_label(ui, "Mode");
                ui.horizontal_wrapped(|ui| {
                    egui::ComboBox::from_id_salt("replay_mode")
                        .selected_text(match self.cfg.replay_mode {
                            ReplayMode::Keys => "Keyboard only",
                            ReplayMode::Api => "Direct ACC commands only",
                            ReplayMode::Auto => "Automatic",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.cfg.replay_mode, ReplayMode::Auto, "Automatic")
                                .on_hover_text("Saved replay (no car list from ACC) → keyboard, otherwise direct commands");
                            ui.selectable_value(&mut self.cfg.replay_mode, ReplayMode::Keys, "Keyboard only");
                            ui.selectable_value(&mut self.cfg.replay_mode, ReplayMode::Api, "Direct ACC commands only");
                        });
                    if self.cfg.replay_mode == ReplayMode::Auto && acc.connected {
                        let detected = recorder::jump::keyboard(self.cfg.replay_mode, acc);
                        ui.label(RichText::new(if detected { "→ saved replay: keyboard" } else { "→ session: direct commands" }).size(13.0).color(MUTED));
                    }
                });
                ui.end_row();
                theme::field_label(ui, "Play/Pause key");
                ui.horizontal_wrapped(|ui| {
                    let txt = if self.capturing_key { "Press a key … (Esc = cancel)".to_string() } else { self.cfg.key_play_pause.label() };
                    if ui.button(txt).pulse().on_hover_text("Optional. Click and press the key that is Play/Pause in ACC. Empty = pause via the bar.").clicked() {
                        self.capturing_key = true;
                    }
                    if ui.add_enabled(!self.cfg.key_play_pause.is_empty(), egui::Button::new("Test")).clicked() {
                        let k = self.cfg.key_play_pause.clone();
                        self.run_replay_test("Play/Pause", move |_| {
                            k.tap(60);
                            "Key sent".into()
                        });
                    }
                });
                ui.end_row();
                theme::field_label(ui, "Pause between key presses");
                ui.add(egui::DragValue::new(&mut self.cfg.bar_gap_ms).range(30..=500).suffix(" ms"));
                ui.end_row();
            });
            ui.checkbox(&mut self.cfg.use_replay_bar, "Use the replay bar (arrows + Enter for −5 s and Play, Shift + arrows to switch cars)");

            theme::subhead(ui, "Test the bar");
            let gap = self.cfg.bar_gap_ms;
            let click_y = self.cfg.free_click_y;
            ui.horizontal_wrapped(|ui| {
                if ui.button("−5 Seconds").pulse().clicked() {
                    self.run_replay_test("Bar −5 s", move |_| {
                        recorder::bar::goto(recorder::bar::MINUS5, gap, click_y);
                        recorder::bar::enter(gap);
                        "Arrows + Enter sent".into()
                    });
                }
                if ui.button("Pause/Play").pulse().clicked() {
                    self.run_replay_test("Bar pause", move |_| {
                        recorder::bar::goto(recorder::bar::PAUSE, gap, click_y);
                        recorder::bar::enter(gap);
                        "Arrows + Enter sent".into()
                    });
                }
                if ui.button("Next car (Shift+Right)").pulse().clicked() {
                    self.run_replay_test("Next car", move |_| {
                        recorder::bar::next_car(gap);
                        "Shift+arrow right sent".into()
                    });
                }
                if ui.button("Own car (Shift+Up)").pulse().clicked() {
                    self.run_replay_test("Own car", move |_| {
                        recorder::bar::own_car(gap);
                        "Shift+arrow up sent".into()
                    });
                }
            });

            theme::subhead(ui, "Test direct ACC commands");
            if self.test_focus_idx < 0 {
                self.test_focus_idx = acc.realtime.focused_car_index.max(0);
            }
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Focus on index").color(MUTED));
                ui.add(egui::DragValue::new(&mut self.test_focus_idx).range(0..=2000));
                if ui.add_enabled(acc.connected, egui::Button::new("Test")).on_hover_text("Tries the index as is and ±1000").clicked() {
                    let idx = self.test_focus_idx as u16;
                    self.run_replay_test("Focus", move |a| {
                        let c = std::sync::atomic::AtomicBool::new(false);
                        match recorder::focus_car(a, idx, None, &c) {
                            Ok(Some(v)) => format!("✔ ACC switched (accepts index {v})"),
                            Ok(None) => "✖ no switch".into(),
                            Err(e) => e,
                        }
                    });
                }
                ui.add_space(12.0);
                if ui
                    .add_enabled(acc.connected, egui::Button::new("Replay jump 15 s back"))
                    .on_hover_text("Tries replay time and session time as the base")
                    .clicked()
                {
                    self.run_replay_test("Replay jump", move |a| {
                        let c = std::sync::atomic::AtomicBool::new(false);
                        let rt = a.snapshot().realtime;
                        let target = rt.current_time_ms() - 15000.0;
                        let cam = (rt.camera_set.clone(), rt.camera.clone());
                        match recorder::seek_replay(a, target, 20000.0, rt.focused_car_index.max(0), (&cam.0, &cam.1), None, &c) {
                            Ok(Some(b)) => format!("✔ Jump works ({b:?} time)"),
                            Ok(None) => "✖ no jump".into(),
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
        st.cars.insert(0, AccCar { car_index: 0, race_number: 22, car_model: 1, team_name: "T".into(), drivers: vec!["John Doe".into(), "Jane Example".into()] });
        st.cars.insert(1, AccCar { car_index: 1, race_number: 7, car_model: 1, team_name: "Team X".into(), drivers: vec![] });
        let s = super::session_from_acc(&st).unwrap();
        assert_eq!(s.drivers[0].display(), "#7 Team X");
        assert_eq!(s.drivers[1].display(), "#22 John Doe / Jane Example");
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

        // Without a list: the car is added as an ACC index
        acc.realtime.focused_car_index = 7;
        let mut me = None;
        take_focus(&mut me, &acc, &mut session, &mut map, &mut extra);
        assert_eq!(me, Some(-8));
        assert_eq!(resolve_car(&acc, &map, -8), Some(7));
        assert_eq!(session.as_ref().unwrap().drivers[0].display(), "Car ACC index 7");

        // With an LFM driver missing in ACC: link
        session.as_mut().unwrap().drivers.push(LfmDriver { race_number: 44, first_name: "A".into(), last_name: "B".into(), ..Default::default() });
        acc.realtime.focused_car_index = 3;
        let mut reported = Some(44);
        take_focus(&mut reported, &acc, &mut session, &mut map, &mut extra);
        assert_eq!(reported, Some(44));
        assert_eq!(resolve_car(&acc, &map, 44), Some(3));

        // Relink to another car
        acc.realtime.focused_car_index = 5;
        take_focus(&mut reported, &acc, &mut session, &mut map, &mut extra);
        assert_eq!(resolve_car(&acc, &map, 44), Some(5));
    }
}

/// Result of the OBS check
#[derive(Default)]
struct ObsInfo {
    status: String,
    scenes: Vec<String>,
    current: String,
    dir: String,
}

/// Opens Explorer with the file selected.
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
