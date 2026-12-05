#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#![allow(dead_code)]

mod acc;
mod config;
mod keys;
mod lfm;
mod obs;
mod recorder;

use acc::{AccClient, AccConfig, AccState};
use config::{Config, split_cam};
use eframe::egui::{self, Color32, RichText};
use lfm::{LfmDriver, LfmSession};
use recorder::{Job, Plan, View, fmt_time};
use std::sync::mpsc::{Receiver, channel};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_VIDEO_S: f32 = 180.0;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LFM Report Recorder (ACC)")
            .with_inner_size([980.0, 820.0])
            .with_min_inner_size([760.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "LFM Report Recorder",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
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

    me: Option<i32>,
    reported: Option<i32>,
    third_party: bool,
    involved_other: Option<i32>,
    extra: Vec<(i32, Role)>,
    cockpit_views: bool,
    top_view: bool,

    obs_status: String,
    obs_rx: Option<Receiver<Result<String, String>>>,

    job: Option<Job>,
    show_settings: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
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
            me: None,
            reported: None,
            third_party: false,
            involved_other: None,
            extra: Vec::new(),
            cockpit_views: false,
            top_view: false,
            obs_status: String::new(),
            obs_rx: None,
            job: None,
            show_settings: false,
        };
        app.connect_acc();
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
                v.push((format!("Verursacher: {} – von oben (optional)", self.driver_name(r)), r, self.cfg.cam_top.clone()));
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
                            "ACC hat keine Fahrzeuge gemeldet (Entry-List-Pakete: {}, Fahrzeugdaten: {}, Car-Updates: {}{}). Replay einmal kurz abspielen und erneut versuchen.",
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
                    Ok(s) => s,
                    Err(e) => e,
                };
            }
        }
    }

    fn apply_session(&mut self, s: LfmSession, me: Option<i32>) {
        self.me = me;
        self.reported = None;
        self.involved_other = None;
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

    fn test_obs(&mut self) {
        let (h, p, pw) = (self.cfg.obs_host.clone(), self.cfg.obs_port, self.cfg.obs_password.clone());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let r = obs::Obs::connect(&h, p, &pw).and_then(|mut o| {
                let (active, paused) = o.record_status()?;
                Ok(format!(
                    "✔ OBS verbunden · Aufnahme {}",
                    if active { if paused { "pausiert" } else { "läuft" } } else { "bereit" }
                ))
            });
            let _ = tx.send(r);
        });
        self.obs_rx = Some(rx);
        self.obs_status = "Teste OBS …".into();
    }

    fn start_job(&mut self, acc_state: &AccState) {
        let Some(acc) = self.acc.clone() else { return };
        let mut views = Vec::new();
        for (label, rn, cam) in self.planned_views() {
            let Some(idx) = acc_state.car_index_for_race_number(rn) else { continue };
            let (set, c) = split_cam(&cam);
            views.push(View { label, car_index: idx, camera_set: set, camera: c });
        }
        let plan = Plan {
            incident_ms: acc_state.realtime.current_time_ms(),
            before_s: self.cfg.before_s,
            after_s: self.cfg.after_s,
            views,
            preroll_s: self.cfg.preroll_s.max(1.0),
            pause_between_views: self.cfg.pause_between_views,
            standings_tab_s: self.cfg.standings_tab_s,
            focus_acc: self.cfg.focus_acc,
            hud_page: if self.cfg.hud_page.is_empty() { None } else { Some(self.cfg.hud_page.clone()) },
            obs_host: self.cfg.obs_host.clone(),
            obs_port: self.cfg.obs_port,
            obs_password: self.cfg.obs_password.clone(),
        };
        self.cfg.save();
        self.job = Some(Job::start(plan, acc));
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
    exclude: &[Option<i32>],
) {
    let text = value
        .and_then(|rn| drivers.iter().find(|d| d.race_number == rn))
        .map(|d| d.display())
        .unwrap_or_else(|| "– auswählen –".into());
    egui::ComboBox::from_id_salt(id)
        .width(360.0)
        .selected_text(text)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "– keiner –");
            for d in drivers {
                if exclude.contains(&Some(d.race_number)) && *value != Some(d.race_number) {
                    continue;
                }
                let in_acc = acc.car_index_for_race_number(d.race_number).is_some();
                let mut label = d.display();
                if acc.connected && !in_acc {
                    label.push_str("  (nicht im Replay)");
                }
                ui.selectable_value(value, Some(d.race_number), label);
            }
        });
}

fn camera_combo(ui: &mut egui::Ui, id: &str, value: &mut String, acc: &AccState) {
    egui::ComboBox::from_id_salt(id)
        .width(220.0)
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
    ui.add(egui::TextEdit::singleline(value).desired_width(160.0));
}

fn status_dot(ui: &mut egui::Ui, ok: bool, text: &str) {
    let c = if ok { Color32::from_rgb(80, 200, 120) } else { Color32::from_rgb(220, 90, 80) };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.0, c);
    ui.label(text);
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        ctx.request_repaint_after(Duration::from_millis(100));
        let acc = self.acc_state();
        let running = self.job.as_ref().map(|j| j.progress.lock().unwrap().running).unwrap_or(false);

        // ------------------------------------------------------------ Statusleiste
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("LFM Report Recorder");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.toggle_value(&mut self.show_settings, "⚙ Einstellungen");
                });
            });
            ui.horizontal(|ui| {
                let acc_text = if acc.connected {
                    format!(
                        "ACC verbunden · {} · {} Fahrzeuge · {}",
                        if acc.track_name.is_empty() { "–" } else { &acc.track_name },
                        acc.known_cars(),
                        if acc.realtime.replay_playing { "Replay läuft" } else { "kein Replay aktiv" }
                    )
                } else {
                    acc.error.clone().unwrap_or_else(|| self.acc_info.clone())
                };
                status_dot(ui, acc.connected && !acc.readonly, &acc_text);
                if ui.small_button("neu verbinden").clicked() {
                    self.connect_acc();
                }
                if acc.connected && ui.small_button("Fahrzeuge/Kameras neu laden").clicked() {
                    if let Some(a) = &self.acc {
                        let _ = a.request_entry_list();
                        let _ = a.request_track_data();
                    }
                }
                ui.separator();
                status_dot(ui, self.obs_status.starts_with('✔'), if self.obs_status.is_empty() { "OBS nicht getestet" } else { &self.obs_status });
                if ui.small_button("OBS testen").clicked() {
                    self.test_obs();
                }
            });
            ui.add_space(4.0);
        });

        if self.show_settings {
            egui::SidePanel::right("settings").min_width(330.0).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.settings_ui(ui, &acc));
            });
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                // -------------------------------------------------------- Session
                ui.group(|ui| {
                    ui.set_min_width(ui.available_width());
                    ui.strong("1 · Fahrerliste");
                    ui.horizontal(|ui| {
                        ui.label("Session-ID / Link:");
                        let r = ui.add(egui::TextEdit::singleline(&mut self.race_id_input).desired_width(260.0));
                        ui.label("Split:");
                        ui.add(egui::DragValue::new(&mut self.split).range(1..=15));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if ui.add_enabled(self.lfm_rx.is_none(), egui::Button::new("Entrylist laden")).clicked() || enter {
                            self.load_entrylist();
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("oder ohne LFM:").weak());
                        let busy = self.acc_list_pending.is_some();
                        if ui
                            .add_enabled(acc.connected && !busy, egui::Button::new("Fahrzeugliste aus ACC-Replay laden"))
                            .on_hover_text("Liest Startnummern und Fahrernamen direkt aus dem geladenen Replay. Dafür wird keine LFM-Session gebraucht.")
                            .on_disabled_hover_text("Erst mit ACC verbinden und ein Replay laden")
                            .clicked()
                        {
                            self.load_from_acc();
                        }
                    });
                    if !self.lfm_status.is_empty() {
                        ui.label(RichText::new(&self.lfm_status).weak());
                    }
                });

                // -------------------------------------------------------- Fahrer
                ui.group(|ui| {
                    ui.set_min_width(ui.available_width());
                    ui.strong("2 · Beteiligte Fahrer");
                    let drivers = self.session.as_ref().map(|s| s.drivers.clone()).unwrap_or_default();
                    if drivers.is_empty() {
                        ui.label("Erst die LFM-Entrylist oder die Fahrzeugliste aus dem ACC-Replay laden.");
                    } else {
                        egui::Grid::new("roles").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                            ui.label("Ich (meldender Fahrer):");
                            ui.horizontal(|ui| {
                                driver_combo(ui, "me", &mut self.me, &drivers, &acc, &[self.reported, self.involved_other]);
                                let focused = acc
                                    .cars
                                    .get(&(acc.realtime.focused_car_index.max(0) as u16))
                                    .map(|c| c.race_number)
                                    .filter(|rn| drivers.iter().any(|d| d.race_number == *rn));
                                if ui
                                    .add_enabled(focused.is_some(), egui::Button::new("= fokussiertes Fahrzeug"))
                                    .on_hover_text("Übernimmt das Fahrzeug, das in ACC gerade im Fokus ist (im eigenen Replay meist dein Auto).")
                                    .clicked()
                                {
                                    self.me = focused;
                                }
                            });
                            ui.end_row();
                            ui.label("Gemeldeter Fahrer:");
                            driver_combo(ui, "reported", &mut self.reported, &drivers, &acc, &[self.me, self.involved_other]);
                            ui.end_row();
                            ui.label("");
                            ui.checkbox(&mut self.third_party, "Ich bin Drittpartei (nicht direkt beteiligt)");
                            ui.end_row();
                            if self.third_party {
                                ui.label("Zweiter direkt Beteiligter:");
                                driver_combo(ui, "other", &mut self.involved_other, &drivers, &acc, &[self.me, self.reported]);
                                ui.end_row();
                            }
                        });

                        if self.third_party {
                            ui.collapsing("Zusätzliche Fahrersichten", |ui| {
                                ui.label(RichText::new("Weitere Fahrzeuge, die im Video zu sehen sein sollen (Far Chase).").weak());
                                let fixed = [self.me, self.reported, self.involved_other];
                                egui::Grid::new("extras").num_columns(3).show(ui, |ui| {
                                    let mut col = 0;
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
                                        col += 1;
                                        if col % 3 == 0 {
                                            ui.end_row();
                                        }
                                    }
                                });
                            });
                        } else {
                            for (_, role) in self.extra.iter_mut() {
                                *role = Role::None;
                            }
                        }
                        ui.checkbox(&mut self.cockpit_views, "Cockpit-Sichten mit Lenkrad ergänzen (bei Absicht / wenn Lenkeingaben entscheidend)");
                        ui.checkbox(&mut self.top_view, "Optional: Sicht von oben auf den Verursacher");
                    }
                });

                // -------------------------------------------------------- Zeit
                ui.group(|ui| {
                    ui.set_min_width(ui.available_width());
                    ui.strong("3 · Zeitfenster um die aktuelle Replay-Position");
                    ui.horizontal(|ui| {
                        ui.label("Sekunden davor:");
                        ui.add(egui::DragValue::new(&mut self.cfg.before_s).range(1.0..=120.0).speed(0.5).suffix(" s"));
                        ui.label("Sekunden danach:");
                        ui.add(egui::DragValue::new(&mut self.cfg.after_s).range(1.0..=120.0).speed(0.5).suffix(" s"));
                    });
                    let rt = &acc.realtime;
                    ui.label(format!(
                        "Aktuelle Position: {}{}  ·  Fokus: Fahrzeug {}  ·  Kamera: {}/{}",
                        fmt_time(rt.current_time_ms()),
                        if rt.replay_playing { " (Replay)" } else { " (Session)" },
                        acc.cars.get(&(rt.focused_car_index.max(0) as u16)).map(|c| format!("#{}", c.race_number)).unwrap_or("–".into()),
                        rt.camera_set,
                        rt.camera
                    ));
                    ui.label(RichText::new("Spule das Replay in ACC zum Vorfall und klicke dann auf „Aufnahme starten“. Diese Position ist der Bezugspunkt.").weak());
                });

                // -------------------------------------------------------- Plan
                let views = self.planned_views();
                let clip = self.cfg.before_s + self.cfg.after_s;
                let total = clip * views.len() as f32;
                let missing: Vec<String> = views
                    .iter()
                    .filter(|(_, rn, _)| acc.car_index_for_race_number(*rn).is_none())
                    .map(|(_, rn, _)| format!("#{rn}"))
                    .collect();
                let mut problems = Vec::new();
                if !acc.connected {
                    problems.push("ACC ist nicht verbunden".to_string());
                } else if acc.readonly {
                    problems.push("ACC-Verbindung ist nur lesend (commandPassword)".into());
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
                if acc.connected && !missing.is_empty() {
                    problems.push(format!("Im ACC-Replay nicht gefunden: {}", missing.join(", ")));
                }

                ui.group(|ui| {
                    ui.set_min_width(ui.available_width());
                    ui.strong("4 · Aufnahmeplan");
                    for (i, (label, rn, cam)) in views.iter().enumerate() {
                        let ok = acc.car_index_for_race_number(*rn).is_some();
                        ui.horizontal(|ui| {
                            ui.label(format!("{}.", i + 1));
                            ui.label(RichText::new(label).color(if ok || !acc.connected { Color32::LIGHT_GRAY } else { Color32::from_rgb(220, 120, 90) }));
                            ui.label(RichText::new(format!("[{cam}] · {clip:.0} s")).weak());
                        });
                    }
                    let col = if total > MAX_VIDEO_S { Color32::from_rgb(230, 160, 60) } else { Color32::LIGHT_GREEN };
                    ui.label(RichText::new(format!("Videolänge: ca. {:.0} s (Guideline: max. 3 min)", total)).color(col));
                    if total > MAX_VIDEO_S {
                        ui.label(RichText::new("⚠ Zeitfenster verkürzen oder optionale Sichten abwählen – nur Blue-Flag-Fälle dürfen länger sein.").color(col));
                    }
                    for p in &problems {
                        ui.label(RichText::new(format!("• {p}")).color(Color32::from_rgb(220, 120, 90)));
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if running {
                            if ui.button(RichText::new("Abbrechen").size(18.0)).clicked() {
                                if let Some(j) = &self.job {
                                    j.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
                                }
                            }
                            if let Some(j) = &self.job {
                                let g = j.progress.lock().unwrap();
                                ui.spinner();
                                ui.label(format!("Sicht {}/{}: {}", g.step, g.steps, g.current));
                            }
                        } else {
                            let can = problems.is_empty() && !views.is_empty();
                            if ui.add_enabled(can, egui::Button::new(RichText::new("Aufnahme starten").size(18.0))).clicked() {
                                self.start_job(&acc);
                            }
                        }
                    });
                });

                // -------------------------------------------------------- Log
                if let Some(j) = &self.job {
                    ui.group(|ui| {
                    ui.set_min_width(ui.available_width());
                        ui.strong("Protokoll");
                        let g = j.progress.lock().unwrap();
                        egui::ScrollArea::vertical().id_salt("log").max_height(180.0).stick_to_bottom(true).show(ui, |ui| {
                            for l in &g.log {
                                ui.monospace(l);
                            }
                        });
                    });
                }

                ui.collapsing("Checkliste LFM Reporting-Guideline (ACC)", |ui| {
                    for t in [
                        "Nur ein Vorfall pro Report, ein einziges Video.",
                        "Standings-Übersicht sichtbar oder am Anfang kurz eingeblendet (TAB).",
                        "HUD mit Gas-/Bremspedal-Anzeige durchgehend sichtbar und lesbar.",
                        "Beide Fahrersichten mit Far Chase (3 × F1); als Drittpartei beide Beteiligten + eigene Sicht.",
                        "Bei Absicht/entscheidenden Lenkeingaben zusätzlich Cockpit mit sichtbarem Lenkrad.",
                        "Max. 3 Minuten, Wiedergabe x1 (Ausnahme Blue Flag: ganze Runde, darf beschleunigt sein).",
                        "Upload z. B. YouTube „nicht gelistet“/Streamable, ohne Login abrufbar, keine Werbung, mind. 14 Tage verfügbar.",
                        "Max. 2 Reports pro Rennen, bis 48 h (Patrons 72 h) nach Sessionstart.",
                    ] {
                        ui.label(format!("• {t}"));
                    }
                });
            });
        });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.cfg.save();
        if let Some(a) = &self.acc {
            a.disconnect();
        }
    }
}

impl App {
    fn settings_ui(&mut self, ui: &mut egui::Ui, acc: &AccState) {
        ui.heading("Einstellungen");
        ui.separator();
        ui.strong("ACC Broadcasting");
        egui::Grid::new("accs").num_columns(2).show(ui, |ui| {
            ui.label("Host:");
            ui.text_edit_singleline(&mut self.cfg.acc_host);
            ui.end_row();
            ui.label("Port:");
            ui.add(egui::DragValue::new(&mut self.cfg.acc_port));
            ui.end_row();
            ui.label("connectionPassword:");
            ui.add(egui::TextEdit::singleline(&mut self.cfg.acc_connection_password).password(true));
            ui.end_row();
            ui.label("commandPassword:");
            ui.add(egui::TextEdit::singleline(&mut self.cfg.acc_command_password).password(true));
            ui.end_row();
        });
        ui.horizontal(|ui| {
            if ui.button("Aus broadcasting.json lesen").clicked() {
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
            if ui.button("broadcasting.json schreiben").on_hover_text("Schreibt Port und Passwörter von oben in die ACC-Konfiguration (Backup wird angelegt). ACC danach neu starten.").clicked() {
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
        if ui.button("Verbinden").clicked() {
            self.cfg.save();
            self.connect_acc();
        }
        if !self.acc_info.is_empty() {
            ui.label(RichText::new(&self.acc_info).weak());
        }
        ui.collapsing("Diagnose", |ui| {
            let c = &acc.packet_counts;
            ui.monospace(format!(
                "Registrierung {} · Realtime {} · Car-Updates {}\nEntry-List {} · Fahrzeugdaten {} · Track {}\nEntry-List angefordert: {}× · Fahrzeuge: {}/{} bekannt",
                c[1], c[2], c[3], c[4], c[6], c[5], acc.entry_list_requests, acc.known_cars(), acc.cars.len()
            ));
            if let Some(e) = &acc.last_parse_error {
                ui.label(RichText::new(format!("Letzter Paketfehler: {e}")).color(Color32::from_rgb(220, 120, 90)));
            }
        });

        ui.separator();
        ui.strong("OBS WebSocket (v5)");
        egui::Grid::new("obss").num_columns(2).show(ui, |ui| {
            ui.label("Host:");
            ui.text_edit_singleline(&mut self.cfg.obs_host);
            ui.end_row();
            ui.label("Port:");
            ui.add(egui::DragValue::new(&mut self.cfg.obs_port));
            ui.end_row();
            ui.label("Passwort:");
            ui.add(egui::TextEdit::singleline(&mut self.cfg.obs_password).password(true));
            ui.end_row();
        });

        ui.separator();
        ui.strong("Eigener Fahrer");
        ui.horizontal(|ui| {
            ui.label("Steam-ID:");
            ui.text_edit_singleline(&mut self.cfg.my_steam_id)
                .on_hover_text("Damit wird dein Fahrzeug nach dem Laden der Entrylist automatisch ausgewählt.");
        });

        ui.separator();
        ui.strong("Kameras");
        ui.label(RichText::new("Werden aus ACC gelesen, sobald verbunden.").weak());
        ui.label("Pflichtsicht (Far Chase):");
        ui.horizontal(|ui| camera_combo(ui, "cam_chase", &mut self.cfg.cam_chase, acc));
        ui.label("Cockpit (Lenkrad sichtbar):");
        ui.horizontal(|ui| camera_combo(ui, "cam_cockpit", &mut self.cfg.cam_cockpit, acc));
        ui.label("Von oben (optional):");
        ui.horizontal(|ui| camera_combo(ui, "cam_top", &mut self.cfg.cam_top, acc));

        ui.separator();
        ui.strong("Ablauf");
        ui.horizontal(|ui| {
            ui.label("Vorlauf vor jeder Sicht:");
            ui.add(egui::DragValue::new(&mut self.cfg.preroll_s).range(1.0..=10.0).speed(0.1).suffix(" s"));
        });
        ui.checkbox(&mut self.cfg.pause_between_views, "Aufnahme zwischen den Sichten pausieren (saubere Schnitte)");
        ui.horizontal(|ui| {
            ui.label("Standings (TAB) zu Beginn:");
            ui.add(egui::DragValue::new(&mut self.cfg.standings_tab_s).range(0.0..=10.0).speed(0.1).suffix(" s"));
        });
        ui.label(RichText::new("0 = aus (z. B. wenn die Standings ohnehin dauerhaft sichtbar sind)").weak());
        ui.checkbox(&mut self.cfg.focus_acc, "ACC-Fenster vor dem Start in den Vordergrund holen");
        ui.horizontal(|ui| {
            ui.label("HUD-Seite setzen:");
            egui::ComboBox::from_id_salt("hud")
                .selected_text(if self.cfg.hud_page.is_empty() { "nicht ändern".to_string() } else { self.cfg.hud_page.clone() })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.cfg.hud_page, String::new(), "nicht ändern");
                    for p in &acc.hud_pages {
                        ui.selectable_value(&mut self.cfg.hud_page, p.clone(), p);
                    }
                });
        });
        ui.add_space(8.0);
        if ui.button("Einstellungen speichern").clicked() {
            self.cfg.save();
        }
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
