use crate::replay_files::{self, Clock};
use crate::{incidents::*, *};
use std::path::PathBuf;
struct ScanResult {
    path: PathBuf,
    key: String,
    race: Option<Race>,
    duration_ms: f32,
}
struct Pending {
    suggestions: Receiver<Vec<(PathBuf, f64)>>,
    rx: Receiver<Result<ScanResult, String>>,
    clock: Option<Clock>,
}

#[derive(Default)]
pub struct Manager {
    data: Archive,
    editor: crate::link_ui::Editor,
    jump_label: String,
    jump: Option<(Arc<std::sync::atomic::AtomicBool>, Receiver<String>)>,
    log: server::ServerLog,
    paused: Option<(u16, u16, u8)>,
    delete: Option<Option<usize>>,
    path: String,
    scan: Option<Pending>,
    observed: Option<(Clock, Instant)>,
    attempted: bool,
    suggestions: Vec<(PathBuf, f64)>,
    track_requested: Option<Instant>,
    replay_key: Option<(u16, u16, u8)>,
    retry_requested: bool,
    loaded: Option<String>,
    pending_duration: Option<f32>,
    detection: String,

    race: usize,
    filter: Filter,
    active: Option<(u16, u16, u8)>,
    f8: Option<Receiver<()>>,
    notice: String,
    selected: Vec<usize>,
}
impl Manager {
    fn replay_controls(&mut self, ui: &mut egui::Ui, acc: &AccState) {
        let m = self;
        let mut enabled = !m.data.disable_replay_detection;
        if ui
            .checkbox(
                &mut enabled,
                "Detect and scan the current ACC replay automatically",
            )
            .changed()
        {
            m.data.disable_replay_detection = !enabled;
            m.attempted = false;
            config::save_incidents(&m.data);
        }
        if enabled && acc.realtime.replay_playing && m.observed.is_none() {
            ui.label("Replay detected. Waiting for track and replay duration from ACC.");
        }
        if !m.detection.is_empty() {
            ui.label(&m.detection);
        }
        let rt = &acc.realtime;
        if rt.replay_playing {
            if let Some(duration) = rt.file_duration_ms {
                ui.label(format!(
                    "Replay {} · file {} − remaining {}",
                    fmt_time(rt.current_time_ms()),
                    fmt_time(duration),
                    fmt_time(rt.replay_remaining_ms)
                ));
            }
            ui.collapsing("ACC clock diagnostics", |ui| {
                ui.label(format!(
                    "Session {:.3} s · replay {:.3} s · remaining {:.3} s",
                    rt.session_time_ms / 1000.,
                    rt.replay_session_time_ms / 1000.,
                    rt.replay_remaining_ms / 1000.
                ));
            });
        }
        if enabled && !m.suggestions.is_empty() && m.active.is_none() {
            let mut selected = None;
            for (p, t) in &m.suggestions {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                if ui
                    .button(format!("Open {name} · {t:.2} s"))
                    .on_hover_text(p.display().to_string())
                    .clicked()
                {
                    selected = Some(p.clone());
                }
            }
            if let Some(p) = selected {
                m.begin_scan(Some(p), None);
            }
        }
        if m.scan.is_some() {
            ui.spinner();
            ui.label("Checking replay…");
        } else if m.active.is_none() {
            ui.horizontal_wrapped(|ui| {
                let mut start = false;
                if ui.button("Browse…").clicked() {
                    let dir = if m.data.replay_folder.is_empty() {
                        replay_files::standard().unwrap_or_default()
                    } else {
                        PathBuf::from(&m.data.replay_folder)
                    };
                    match replay_files::browse(&dir) {
                        Ok(Some(path)) => {
                            m.path = path;
                            start = true;
                        }
                        Ok(None) => {}
                        Err(e) => m.notice = e,
                    }
                }
                ui.add(
                    egui::TextEdit::singleline(&mut m.path)
                        .hint_text("Replay file (optional)")
                        .desired_width(300.),
                );
                if start
                    || ui
                        .add_enabled(!m.path.is_empty(), egui::Button::new("Scan replay"))
                        .clicked()
                {
                    m.begin_scan(Some(PathBuf::from(m.path.trim().trim_matches('"'))), None);
                }
                if enabled && acc.realtime.replay_playing && ui.button("Detect again").clicked() {
                    m.retry_requested = true;
                }
            });
        }
    }
    fn current_replay(&self) -> Option<&Race> {
        let key = self.loaded.as_ref()?;
        self.data
            .races
            .get(self.race)
            .filter(|r| self.scan.is_none() && r.replay_file.as_ref() == Some(key))
    }
    fn begin_scan(&mut self, manual: Option<PathBuf>, clock: Option<Clock>) {
        let mut roots: Vec<_> = replay_files::standard().into_iter().collect();
        if !self.data.replay_folder.is_empty() {
            let folder = PathBuf::from(&self.data.replay_folder);
            // Browsing Replay/Temp should also include saved replays in sibling folders.
            let root = folder
                .ancestors()
                .find(|p| {
                    p.file_name()
                        .is_some_and(|s| s.eq_ignore_ascii_case("Replay"))
                })
                .unwrap_or(&folder);
            roots.push(root.to_path_buf());
        }
        let known: Vec<_> = self
            .data
            .races
            .iter()
            .filter(|r| r.pit_scan_done)
            .filter_map(|r| r.replay_file.clone())
            .collect();
        let (tx, rx) = channel();
        let (choices, suggestions) = channel();
        self.suggestions.clear();
        self.scan = Some(Pending {
            suggestions,
            rx,
            clock: clock.clone(),
        });
        self.attempted = true;
        self.loaded = None;
        self.detection = "Looking for replay…".into();
        std::thread::spawn(move || {
            let result = (|| {
                let path = match manual {
                    Some(path) => path,
                    None => {
                        replay_files::locate(clock.as_ref().ok_or("Replay unavailable")?, roots)
                            .map_err(|e| {
                                let _ = choices.send(e.choices);
                                e.message
                            })?
                    }
                };
                let key = replay_files::identity(&path).ok_or("Cannot read replay file")?;
                let race = if known.contains(&key) {
                    None
                } else {
                    let mut race = scan::read(path.to_str().ok_or("Invalid replay path")?)?;
                    if replay_files::identity(&path).as_ref() != Some(&key) {
                        return Err("File changed during scan. Retry.".into());
                    }
                    race.replay_file = Some(key.clone());
                    Some(race)
                };
                let duration_ms = (replay_files::duration(&path)
                    .ok_or("Missing replay duration")?
                    * 1000.) as f32;
                Ok(ScanResult {
                    path,
                    key,
                    race,
                    duration_ms,
                })
            })();
            let _ = tx.send(result);
        });
    }
    pub fn reset_replay(&mut self) {
        self.observed = None;
        self.track_requested = None;
        self.attempted = false;
        self.loaded = None;
        self.pending_duration = None;
        self.detection.clear();
        self.suggestions.clear();
        self.path.clear();
        // Drop the receiver so results from the previous session cannot bind later.
        self.scan = None;
        self.selected.clear();
        self.notice.clear();
    }

    fn refresh_due(&self, now: Instant) -> bool {
        self.track_requested
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(2))
    }

    fn replay_poll(&mut self, clock: Option<Clock>) {
        let changed = match (&self.observed, &clock) {
            (Some((a, _)), Some(b)) => !a.same_track(b) || (self.loaded.is_some() && !a.same(b)),
            (None, None) => false,
            _ => true,
        };
        if changed {
            if self.observed.is_some() {
                self.reset_replay();
            }
            self.observed = clock.clone().map(|c| (c, Instant::now()));
            self.attempted = false;
            self.loaded = None;
            self.detection.clear();
            self.suggestions.clear();
        }
        if let Some(task) = &self.scan {
            let valid = task.clock.as_ref().is_none_or(|a| {
                !self.data.disable_replay_detection
                    && clock.as_ref().is_some_and(|b| a.same_track(b))
            });
            let result = match task.rx.try_recv() {
                Ok(r) => r,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => Err("Replay scan interrupted".into()),
            };
            if valid {
                self.suggestions = task.suggestions.try_recv().unwrap_or_default();
            }
            let automatic = task.clock.is_some();
            self.scan = None;
            if !valid {
                return;
            }
            match result {
                Err(e) => self.detection = e,
                Ok(result) => {
                    self.path = result.path.display().to_string();
                    if !automatic {
                        self.data.replay_folder = result
                            .path
                            .parent()
                            .unwrap_or(std::path::Path::new(""))
                            .display()
                            .to_string();
                    }
                    if let Some(i) = self
                        .data
                        .races
                        .iter()
                        .position(|r| r.replay_file.as_ref() == Some(&result.key))
                    {
                        if let Some(fresh) = result.race.as_ref() {
                            self.data.races[i].refresh_pit_flags(fresh);
                        }
                        self.race = i;
                        self.switch();
                    } else if let Some(r) = result.race {
                        self.add(r)
                    } else {
                        self.detection = "Session deleted. Retry.".into();
                        return;
                    }
                    self.loaded = Some(result.key);
                    let by_time = automatic
                        && clock
                            .as_ref()
                            .is_some_and(|c| !c.track_matches(&result.path));
                    self.pending_duration = Some(result.duration_ms);
                    self.detection = format!(
                        "{} · {} possible contacts",
                        result
                            .path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy(),
                        self.data.races[self.race].items.len()
                    );
                    if by_time {
                        self.detection.push_str(" · Matched by duration. ACC reports a different track. Verify the file.");
                    }
                    self.notice.clear();
                    config::save_incidents(&self.data);
                }
            }
            return;
        }
        if !self.data.disable_replay_detection
            && !self.attempted
            && self
                .observed
                .as_ref()
                .is_some_and(|(_, since)| since.elapsed() >= Duration::from_secs(1))
        {
            self.begin_scan(None, clock);
        }
    }
    pub fn number_conflict(&self, session: Option<&LfmSession>) -> bool {
        self.data
            .races
            .get(self.race)
            .is_some_and(|r| session.is_some_and(|s| r.entry.matches(s)) && r.conflict())
    }
    pub fn replay_number(&self, session: Option<&LfmSession>, n: i32) -> i32 {
        let Some(r) = self.data.races.get(self.race) else {
            return n;
        };
        if !session.is_some_and(|s| r.entry.matches(s)) {
            return n;
        }
        r.entry
            .corrections
            .iter()
            .find_map(|(&car, &report)| (report == n).then_some(car))
            .unwrap_or(n)
    }
    pub fn mapped_car(&self, n: i32) -> Option<u16> {
        let key = self.loaded.as_ref()?;
        let r = self.data.races.get(self.race)?;
        if r.replay_file.as_ref() != Some(key) {
            return None;
        }
        r.car_ids.get(&n).copied()
    }

    pub fn cancel_jump(&self) {
        if let Some((c, _)) = &self.jump {
            c.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    pub fn jump_panel(&mut self, ctx: &egui::Context, stop: bool) -> bool {
        let Some((_, rx)) = &self.jump else {
            return false;
        };
        if stop {
            self.cancel_jump()
        }
        match rx.try_recv() {
            Ok(msg) => {
                self.notice = msg;
                self.jump = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.notice = "Preview interrupted".into();
                self.jump = None;
            }
            Err(_) => {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.spinner();
                    ui.heading(&self.jump_label);
                    ui.label("Keep ACC in focus");
                    if ui.button("Cancel (F9)").clicked() {
                        self.cancel_jump()
                    }
                });
            }
        }
        true
    }

    fn auto_start(&mut self, live: bool, key: (u16, u16, u8)) -> bool {
        if live && self.paused != Some(key) {
            self.paused = None;
        }
        live && self.active.is_none()
            && self.data.automatic
            && matches!(key.2, 1 | 2)
            && self.paused.is_none()
            && self.scan.is_none()
    }

    fn register(&mut self, ctx: &egui::Context) {
        if self.f8.is_none() {
            let ctx = ctx.clone();
            let (rx, status) = hotkey::spawn_key(0x77, move || ctx.request_repaint());
            match status {
                Ok(()) => self.f8 = Some(rx),
                Err(e) => self.notice = e,
            }
        }
    }
    fn switch(&mut self) {
        self.editor = Default::default();
        self.delete = None;
        self.selected.clear();
        self.filter = Filter::default();
    }
    fn add(&mut self, r: Race) {
        self.race = self.data.races.len();
        self.data.races.push(r);
        self.switch();
    }
    fn remove(&mut self, id: Option<usize>) {
        if let Some(i) = id {
            self.data.races[self.race].items.remove(i);
        } else {
            self.data.races.remove(self.race);
            self.race = self.race.min(self.data.races.len().saturating_sub(1));
        }
        self.switch();
    }

    pub fn load() -> Self {
        let data = config::load_incidents();
        Self {
            race: data.races.len().saturating_sub(1),
            data,
            ..Default::default()
        }
    }
}
fn fresh(a: &AccState) -> bool {
    a.connected
        && a.realtime
            .received
            .is_some_and(|t| t.elapsed() < Duration::from_secs(3))
}
fn number(ui: &mut egui::Ui, label: &str, n: &mut i32) -> bool {
    ui.label(label);
    ui.add(egui::DragValue::new(n).range(0..=99999)).changed()
}
fn incident_car(
    acc: &AccState,
    ids: &std::collections::BTreeMap<i32, u16>,
    manual: &HashMap<i32, u16>,
    number: i32,
    report: i32,
) -> Option<u16> {
    if number <= 0 {
        return None;
    }
    let id = ids
        .get(&number)
        .copied()
        .or_else(|| acc.car_index_for_race_number(number))
        .or_else(|| manual.get(&report).copied())?;
    if acc
        .cars
        .get(&id)
        .is_some_and(|c| c.race_number > 0 && c.race_number != number)
    {
        return acc.car_index_for_race_number(number);
    }
    Some(id)
}
type JumpRequest = (i32, recorder::jump::Destination, String);

fn jump_buttons(
    ui: &mut egui::Ui,
    id: usize,
    ms: i32,
    ready: bool,
    jump: &mut Option<JumpRequest>,
) {
    use recorder::jump::Destination;
    for (label, destination) in [
        ("Jump to Incident", Destination::Incident),
        ("Jump −10s", Destination::LeadIn),
    ] {
        let target = destination.target(ms);
        let response = ui
            .push_id(label, |ui| {
                ui.add_enabled(ready && target.is_ok(), egui::Button::new(label))
            })
            .inner;
        let Ok(target) = target else { continue };
        let description = format!("Incident #{} · target {}", id + 1, fmt_time(target));
        let response = response.on_hover_text(&description);
        if response.clicked()
            && response
                .interact_pointer_pos()
                .is_none_or(|p| response.rect.contains(p))
        {
            jump.get_or_insert((ms, destination, description));
        }
    }
}

// A row always prepares one fixed marker. Only the explicit bulk action may start OBS.
fn review_row(
    ui: &mut egui::Ui,
    me: i32,
    cars: [i32; 2],
    time: Option<i32>,
    enabled: bool,
) -> Option<(i32, i32, i32, Vec<f32>, bool)> {
    let [a, b] = cars;
    let valid = a > 0 && b > 0 && a != b && time.is_some();
    let mut choice = None;
    let hint = "Open Record for review. Replaces current markers and extra views. OBS stays idle.";
    ui.add_enabled_ui(enabled && valid, |ui| {
        if cars.contains(&me) && me > 0 {
            if ui.button("Record").on_hover_text(hint).clicked() {
                choice = Some((me, if me == a { b } else { a }, me));
            }
        } else {
            ui.menu_button("Record", |ui| {
                if me <= 0 {
                    ui.label("Choose your car, or set My car above for a third-party report.");
                }
                for (reported, other) in [(a, b), (b, a)] {
                    let label = if me > 0 {
                        format!("Report #{reported}")
                    } else {
                        format!("I am #{other} · report #{reported}")
                    };
                    if ui.button(label).clicked() {
                        choice = Some((if me > 0 { me } else { other }, reported, other));
                        ui.close_menu();
                    }
                }
            })
            .response
            .on_hover_text(hint);
        }
    })
    .response
    .on_disabled_hover_text(
        "Check both cars, replay offset and driver mapping. Finish any running recording first.",
    );
    let (own, reported, other) = choice?;
    Some((own, reported, other, vec![time? as f32], false))
}

fn prefill_lfm(title: &str, key: Option<(u64, i64)>, input: &mut String, selected: &mut i64) {
    let mut fields = title.split(" · ");
    let id = fields
        .next()
        .and_then(|v| v.strip_prefix("LFM "))
        .and_then(|v| v.parse::<u64>().ok());
    let split = fields
        .next()
        .and_then(|v| v.strip_prefix("Split "))
        .and_then(|v| v.parse().ok())
        .unwrap_or(1);
    if let Some((id, split)) = key.or_else(|| id.map(|id| (id, split))) {
        *input = id.to_string();
        *selected = split;
    } else {
        input.clear();
        *selected = 1;
    }
}
fn replay_list(r: &Race, track: &str) -> (LfmSession, Option<i32>) {
    let linked = r.entry.key.is_some();
    let number = |n| if linked { r.entry.report(n) } else { n };
    let mut drivers: Vec<_> = r
        .names
        .iter()
        .map(|(&n, name)| LfmDriver {
            race_number: number(n),
            first_name: r.entry.name(n).unwrap_or(name).to_owned(),
            ..Default::default()
        })
        .collect();
    drivers.sort_by_key(|d| d.race_number);
    let me = r.names.contains_key(&r.me).then(|| number(r.me));
    let (race_id, split) = r.entry.key.unwrap_or((0, 1));
    (
        LfmSession {
            race_id,
            split,
            split_count: split,
            event_name: r.title.clone(),
            track_name: track.into(),
            drivers,
            ..Default::default()
        },
        me,
    )
}
impl App {
    pub fn record_replay(&mut self, ui: &mut egui::Ui, acc: &AccState) {
        self.manager.replay_controls(ui, acc);
        let Some(r) = self.manager.current_replay() else {
            return;
        };
        ui.label(&r.title);
        if r.conflict() {
            ui.label("Resolve duplicate numbers in Incidents first.");
            return;
        }
        let import = ui.add_enabled(
            !r.names.is_empty() && self.lfm_rx.is_none(),
            egui::Button::new(format!("Use {} replay drivers", r.names.len())),
        );
        let tip = "Replaces the current driver list, roles and manual assignments. Uses linked LFM names where available.";
        if import.on_hover_text(tip).clicked() {
            let (session, me) = replay_list(r, &acc.track_name);
            prefill_lfm(
                &r.title,
                r.entry.key,
                &mut self.race_id_input,
                &mut self.split,
            );
            self.acc_list_pending = None;
            self.apply_session(session, me);
            self.lfm_status = "Using drivers from the replay".into();
        }
    }

    pub fn poll_incidents(&mut self, ctx: &egui::Context) {
        let m = &mut self.manager;
        let pressed = m.f8.as_ref().is_some_and(|rx| rx.try_iter().count() > 0);
        let Some(client) = &self.acc else {
            m.replay_key = None;
            m.replay_poll(None);
            m.active = None;
            return;
        };
        let (signals, key, live, ms) = {
            let mut state = client.state.lock_ok();
            (
                std::mem::take(&mut state.incidents),
                state.session_key,
                fresh(&state) && !state.realtime.replay_playing,
                state.realtime.current_time_ms(),
            )
        };
        if m.jump.is_none()
            && !self
                .job
                .as_ref()
                .is_some_and(|j| j.progress.lock_ok().running)
            && m.delete.is_none()
        {
            let (clock, playing) = {
                let mut st = client.state.lock_ok();
                let playing = fresh(&st) && st.realtime.replay_playing;
                let next = playing.then_some(st.session_key);
                if m.retry_requested || (m.replay_key.is_some() && m.replay_key != next) {
                    m.reset_replay();
                    st.realtime.file_duration_ms = None;
                    m.retry_requested = false;
                }
                m.replay_key = next;
                (if playing { Clock::from_acc(&st) } else { None }, playing)
            };
            // ACC can switch saved files without disconnecting or leaving replay mode.
            let now = Instant::now();
            if playing && m.refresh_due(now) {
                m.track_requested = Some(now);
                let _ = client.request_track_data();
            } else if !playing {
                m.track_requested = None;
            }
            m.replay_poll(clock);
            let mut state = client.state.lock_ok();
            if let Some(duration) = m.pending_duration.take() {
                let rt = &mut state.realtime;
                if rt.file_position(duration).is_some() {
                    rt.file_duration_ms = Some(duration);
                    m.observed = Clock::from_acc(&state).map(|c| (c, Instant::now()));
                } else if rt.replay_playing {
                    rt.file_duration_ms = None;
                    m.loaded = None;
                    m.detection = "Replay duration incompatible with ACC. Check the file.".into();
                }
            } else if m.loaded.is_none() {
                state.realtime.file_duration_ms = None;
            }
        }
        let mut dirty = false;
        if let Some(old) = m.active {
            let r = &mut m.data.races[m.race];
            let count = r.items.len();
            for s in signals.iter().filter(|s| s.key == old) {
                r.ingest(s.clone())
            }
            dirty = count != r.items.len();
            if old != key || !live {
                m.active = None;
                m.notice = "Capture stopped. Check the session.".into();
            }
        }

        if m.auto_start(live, key) {
            let acc = client.snapshot();
            let server =
                dirs::data_local_dir().and_then(|d| m.log.poll(&d.join("AC2/Saved/Logs/AC2.log")));
            let mut r = Race {
                title: server::title(server.as_deref(), &acc.track_name, key.2),
                me: self
                    .me
                    .filter(|&n| acc.car_index_for_race_number(n).is_some())
                    .unwrap_or_default()
                    .max(0),
                ..Default::default()
            };
            for c in acc.cars.values() {
                r.names.insert(c.race_number, c.drivers.join(" / "));
            }
            for s in signals.into_iter().filter(|s| s.key == key) {
                r.ingest(s)
            }
            m.add(r);
            m.active = Some(key);
            m.notice.clear();
            m.register(ctx);
            dirty = true;
        }
        let marked = pressed && m.active.is_some();
        if let Some(current) = m.active {
            let st = client.state.lock_ok();
            let r = &mut m.data.races[m.race];
            if current == st.session_key {
                for c in st
                    .cars
                    .values()
                    .filter(|c| c.race_number > 0 && !c.drivers.is_empty())
                {
                    if let std::collections::btree_map::Entry::Vacant(slot) =
                        r.names.entry(c.race_number)
                    {
                        slot.insert(c.drivers.join(" / "));
                        dirty = true;
                    }
                }
            }
        }
        if marked {
            m.data.races[m.race].mark(ms.max(0.) as i32);
        }
        if dirty || marked {
            config::save_incidents(&m.data);
        }
        if marked {
            self.f9_feedback("Incident saved".into(), true, true);
        }
    }
    pub fn incidents_ui(&mut self, ui: &mut egui::Ui, acc: &AccState) {
        let m = &mut self.manager;
        let mut dirty = false;
        if ui
            .checkbox(
                &mut m.data.automatic,
                "Auto capture · Qualifying + Race (including offline)",
            )
            .changed()
        {
            m.paused = None;
            config::save_incidents(&m.data);
        }
        ui.label(
            "Stop live capture pauses this session. Disable auto capture to prevent future starts.",
        );
        m.replay_controls(ui, acc);
        ui.colored_label(WARN, &m.notice);
        if let Some(id) = m.delete {
            let race = &m.data.races[m.race];
            let label = id
                .map(|n| {
                    format!(
                        "incident {} at {}",
                        n + 1,
                        fmt_time(race.items[n].ms as f32)
                    )
                })
                .unwrap_or_else(|| {
                    format!(
                        "session '{}' and its {} incidents",
                        race.title,
                        race.items.len()
                    )
                });
            ui.colored_label(WARN, format!("Delete {label}? Video files are kept."));
            ui.horizontal(|ui| {
                if ui.button("Confirm deletion").clicked() {
                    m.remove(id);
                    config::save_incidents(&m.data);
                }
                if ui.button("Cancel").clicked() {
                    m.delete = None;
                }
            });
            return;
        }
        let mut register = false;
        let mut action = None;
        let mut prepare = None;
        theme::subhead(ui, "Incident manager");
        ui.horizontal_wrapped(|ui| {
            let prev = m.race;
            ui.add_enabled_ui(m.active.is_none(), |ui| {
                egui::ComboBox::from_id_salt("race")
                    .selected_text(
                        m.data
                            .races
                            .get(m.race)
                            .map_or("Select session", |r| r.title.as_str()),
                    )
                    .show_ui(ui, |ui| {
                        for (n, r) in m.data.races.iter().enumerate().rev() {
                            ui.selectable_value(&mut m.race, n, format!("{} · {}", n + 1, r.title));
                        }
                    });
                if ui.button("+ New session").clicked() {
                    m.race = m.data.races.len();
                    let server = if fresh(acc) && !acc.realtime.replay_playing {
                        dirs::data_local_dir()
                            .and_then(|d| m.log.poll(&d.join("AC2/Saved/Logs/AC2.log")))
                    } else {
                        None
                    };
                    let title = if server.is_some() {
                        server::title(server.as_deref(), &acc.track_name, acc.session_key.2)
                    } else if let Some(s) = self.session.as_ref().filter(|s| s.race_id > 0) {
                        server::title(
                            Some(&format!("LFM {} · Split {}", s.race_id, s.split)),
                            &acc.track_name,
                            acc.session_key.2,
                        )
                    } else {
                        server::title(None, &acc.track_name, acc.session_key.2)
                    };
                    let mut race = Race {
                        title,
                        me: self.me.unwrap_or_default().max(0),
                        ..Default::default()
                    };
                    for c in acc.cars.values() {
                        race.names.insert(c.race_number, c.drivers.join(" / "));
                    }
                    if let Some(s) = &self.session {
                        race.connect_list(s, false);
                    }
                    m.editor = Default::default();
                    m.data.races.push(race);
                    dirty = true;
                }
            });
            if prev != m.race {
                m.editor = Default::default();
                m.selected.clear();
                m.filter = Filter::default();
            }
        });
        let Some(r) = m.data.races.get_mut(m.race) else {
            ui.label("Create a session to collect live ACC events or review a replay.");
            return;
        };
        let list = self.session.as_ref().filter(|s| s.race_id > 0);
        if let Some(s) = list {
            dirty |= r.connect_list(s, false);
        }
        dirty |= m.editor.show(ui, r, list);
        let mismatch = list.is_some_and(|s| !r.entry.matches(s));
        let conflict = r.conflict();
        if !mismatch && !conflict && r.me == 0 {
            if let Some(s) = list {
                let steam = self.cfg.my_steam_id.trim().trim_start_matches('S');
                if let Some(driver) = s
                    .drivers
                    .iter()
                    .find(|d| !steam.is_empty() && d.steam_id == steam)
                {
                    if let Some(car) = r
                        .car_numbers()
                        .into_iter()
                        .find(|&n| r.entry.report(n) == driver.race_number)
                    {
                        r.me = car;
                        dirty = true;
                    }
                }
            }
        }
        if mismatch {
            ui.colored_label(WARN,"Different or unverified entry list. Load the matching session or link the current list above before recording.");
        }
        if conflict {
            ui.colored_label(
                WARN,
                "Duplicate LFM number. Correct the assignment before recording.",
            );
        }
        let mut labels = std::collections::BTreeMap::new();
        for car in r.car_numbers() {
            let name = r
                .entry
                .name(car)
                .or_else(|| r.names.get(&car).map(String::as_str))
                .unwrap_or("");
            let lfm = r.entry.report(car);
            labels.insert(
                car,
                if lfm != car {
                    format!("{name} (LFM #{lfm})")
                } else {
                    name.to_string()
                },
            );
        }
        ui.horizontal_wrapped(|ui| {
            dirty |= ui.text_edit_singleline(&mut r.title).changed();
            if ui
                .add_enabled(m.active.is_none(), egui::Button::new("Delete session"))
                .clicked()
            {
                m.delete = Some(None);
            }
            dirty |= number(ui, "My car #", &mut r.me);
            egui::ComboBox::from_id_salt("driver-picker")
                .selected_text(
                    labels
                        .get(&r.me)
                        .map(String::as_str)
                        .unwrap_or("Select driver"),
                )
                .show_ui(ui, |ui| {
                    for (&n, name) in &labels {
                        dirty |= ui
                            .selectable_value(
                                &mut r.me,
                                n,
                                format!(
                                    "#{n} {name}{}",
                                    r.car_ids
                                        .get(&n)
                                        .map(|id| format!(" · ACC ID {id}"))
                                        .unwrap_or_default()
                                ),
                            )
                            .changed();
                    }
                });
            ui.label("Replay offset (ms)");
            dirty |= ui
                .add(egui::DragValue::new(&mut r.offset_ms).speed(100))
                .changed();
        });
        ui.horizontal_wrapped(|ui| {
            if m.active.is_some() {
                if ui.button("Stop live capture").clicked() {
                    m.paused = m.active.take();
                }
            } else if ui
                .add_enabled(
                    m.scan.is_none() && fresh(acc) && !acc.realtime.replay_playing,
                    egui::Button::new("Start live capture"),
                )
                .clicked()
            {
                m.active = Some(acc.session_key);
                m.notice.clear();
                m.paused = None;
                register = true;
            }
            if m.f8.is_some() {
                ui.label("F8 registered · marks during live capture");
            }
            if ui
                .add_enabled(fresh(acc), egui::Button::new("Mark now"))
                .clicked()
            {
                let offset = if acc.realtime.replay_playing {
                    r.offset_ms
                } else {
                    0
                };
                r.mark(
                    (acc.realtime.current_time_ms() as i32)
                        .saturating_sub(offset)
                        .max(0),
                );
                dirty = true;
            }
        });

        theme::hint(
            ui,
            "ACC accident alerts can include solo incidents. Verify both car numbers in the replay. Zero means unknown or no filter.",
        );
        ui.horizontal_wrapped(|ui| {
            let f = &mut m.filter;
            ui.checkbox(&mut f.mine, "Show only my incidents");
            let mut exclude=!f.show_pits;
            ui.checkbox(&mut exclude,"Exclude pit lane contacts").on_hover_text("Estimated from parked cars and garage returns. Uncertain locations remain visible.");
            f.show_pits=!exclude;
            ui.add_enabled_ui(exclude,|ui|{ui.checkbox(&mut f.include_ghosts,"Include suspected ghost contacts").on_hover_text("Show deep overlaps even when pit contacts are hidden.");});
            let hidden=r.items.iter().filter(|i|f.hides_pit(i)).count();
            if hidden>0{ui.label(format!("{hidden} pit contacts hidden"));}
            ui.checkbox(&mut f.group, "Group by driver");
            ui.checkbox(&mut f.manual, "Manual only");
            number(ui, "Driver #", &mut f.driver);
            ui.label("Lap");
            ui.add(egui::DragValue::new(&mut f.lap));
            egui::ComboBox::from_id_salt("status")
                .selected_text(f.status.map_or("All statuses".into(), |s| format!("{s:?}")))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut f.status, None, "All statuses");
                    for s in STATES {
                        ui.selectable_value(&mut f.status, Some(s), format!("{s:?}"));
                    }
                });
            if ui.button("Reset filters").clicked() {
                *f = Filter::default();
            }
        });
        let idle = !self
            .job
            .as_ref()
            .is_some_and(|j| j.progress.lock_ok().running);
        let ready = idle && fresh(acc) && !acc.readonly && acc.realtime.replay_playing;
        // ACC instant replay can replace a saved file with the end of the live session.
        let wrong_file = r.replay_file.is_some() && m.loaded.is_some() && r.replay_file != m.loaded;
        let needs_bar = r.replay_file.is_some()
            && (!self.cfg.use_replay_bar || self.cfg.replay_mode == ReplayMode::Api);
        let unbound = r.replay_file.is_some()
            && (m.loaded.is_none() || acc.realtime.file_duration_ms.is_none());
        let jump_ready = ready && !wrong_file && !needs_bar && !unbound;
        if unbound {
            ui.colored_label(
                WARN,
                "Detect or open the active replay file before jumping.",
            );
        }
        if wrong_file {
            ui.colored_label(
                WARN,
                "Different replay detected. Select the matching session before jumping.",
            );
        }
        if needs_bar {
            ui.colored_label(WARN,"Saved replay jumps require Automatic or Keyboard mode with the replay bar enabled.");
        }

        if !ready {
            theme::hint(
                ui,
                "Jump and recording need an active writable ACC replay. Play it briefly after loading and finish any running recording.",
            );
        }
        ui.label("Both jumps focus car A. Focus A / B switches cars without seeking.");
        let me = r.me;
        m.selected
            .retain(|&id| r.items.get(id).is_some_and(|i| !m.filter.hides_pit(i)));
        for (car, ids) in r.groups(&m.filter) {
            ui.push_id(car, |ui| {
                if m.filter.group {
                    ui.heading(if car == 0 {
                        "Unassigned".into()
                    } else {
                        format!(
                            "#{car} {} · {}",
                            labels.get(&car).cloned().unwrap_or_default(),
                            ids.len()
                        )
                    });
                }
                for id in ids {
                    let i = &mut r.items[id];
                    ui.push_id(id, |ui| {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            if i.pit_lane {
                                ui.label(if i.suspected_ghost {
                                    "Pit · suspected ghost"
                                } else {
                                    "Possible pit contact"
                                });
                            }
                            let mut selected = m.selected.contains(&id);
                            if ui
                                .checkbox(
                                    &mut selected,
                                    format!("{} · {}", id + 1, fmt_time(i.ms as f32)),
                                )
                                .changed()
                            {
                                if selected {
                                    m.selected.push(id)
                                } else {
                                    m.selected.retain(|n| *n != id)
                                }
                            }
                            ui.label(if i.replay {
                                "Replay?"
                            } else if i.source.is_some() {
                                "ACC"
                            } else {
                                "Manual"
                            });
                            dirty |= number(ui, "A #", &mut i.cars[0]);
                            dirty |= number(ui, "B #", &mut i.cars[1]);
                            ui.label("Lap");
                            dirty |= ui.add(egui::DragValue::new(&mut i.lap)).changed();
                            egui::ComboBox::from_id_salt("state")
                                .selected_text(format!("{:?}", i.status))
                                .show_ui(ui, |ui| {
                                    for s in STATES {
                                        dirty |= ui
                                            .selectable_value(&mut i.status, s, format!("{s:?}"))
                                            .changed();
                                    }
                                });
                            let cars = i.cars.map(|n| {
                                let report = r.entry.report(n);
                                let idx =
                                    incident_car(acc, &r.car_ids, &self.manual_map, n, report);
                                (n, idx)
                            });
                            if let Some(ms) = i.ms.checked_add(r.offset_ms) {
                                ui.push_id((m.race, car, id, i.ms), |ui| {
                                    let mut jump = None;
                                    jump_buttons(ui, id, ms, jump_ready, &mut jump);
                                    if let Some((ms, dest, label)) = jump {
                                        action.get_or_insert((Some((ms, dest)), cars[0], label));
                                    }
                                });
                            }
                            for (side, (n, idx)) in ["A", "B"].into_iter().zip(cars) {
                                let allowed = ready && !wrong_file && !unbound && idx.is_some();
                                let label = format!("Focus {side} · #{n}");
                                if ui
                                    .add_enabled(allowed, egui::Button::new(&label))
                                    .on_hover_text(
                                        "Switch car without seeking or changing playback",
                                    )
                                    .on_disabled_hover_text(
                                        "Load the matching replay and assign this car first",
                                    )
                                    .clicked()
                                {
                                    action.get_or_insert((None, (n, idx), label));
                                }
                            }
                            let time = i.ms.checked_add(r.offset_ms).filter(|v| *v >= 0);
                            if let Some(review) = review_row(
                                ui,
                                me,
                                i.cars,
                                time,
                                idle && !conflict
                                    && !mismatch
                                    && !wrong_file
                                    && self.lfm_rx.is_none()
                                    && self.acc_list_pending.is_none(),
                            ) {
                                prepare = Some(review);
                            }
                        });
                        let participants = i
                            .cars
                            .iter()
                            .filter_map(|n| labels.get(n).map(|name| format!("#{n} {name}")))
                            .collect::<Vec<_>>();
                        if !participants.is_empty() {
                            ui.label(participants.join(" ↔ "));
                        }
                        ui.collapsing("Details & video", |ui| {
                            if ui.button("Delete incident").clicked() {
                                m.delete = Some(Some(id));
                            }
                            if let Some((_, car)) = i.source {
                                ui.label(format!("ACC index {car} · {}", i.message));
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Notes");
                                dirty |= ui.text_edit_singleline(&mut i.note).changed();
                                ui.menu_button("Link recording", |ui| {
                                    for e in
                                        self.history.iter().rev().filter(|e| !e.file.is_empty())
                                    {
                                        if ui
                                            .button(format!("{} · {}", e.reported, e.file))
                                            .clicked()
                                        {
                                            i.video = e.file.clone();
                                            i.status = Status::Recorded;
                                            dirty = true;
                                            ui.close_menu();
                                        }
                                    }
                                });
                            });
                            if !i.video.is_empty() {
                                ui.label(&i.video);
                                if ui.button("Show in folder").clicked() {
                                    show_in_folder(&i.video)
                                }
                            }
                        });
                    });
                }
            });
        }
        ui.separator();
        ui.label(format!(
            "Selected IDs (including hidden) · {:?}",
            m.selected.iter().map(|n| n + 1).collect::<Vec<_>>()
        ));
        ui.horizontal_wrapped(|ui| {
            if ui.button("Clear selection").clicked() {m.selected.clear();}
            if m.selected.is_empty() {return}
            let Some((pair,times))=r.plan(&m.selected) else {
                ui.label("Set My car and the same two distinct drivers for all selected incidents. Check the offset.");
                return
            };
            for reported in pair {
                if reported==r.me {continue}
                let other=if reported==pair[0]{pair[1]}else{pair[0]};
                let edit=ui.add_enabled(idle && !conflict && !mismatch,egui::Button::new(format!("Prepare report #{reported}"))).clicked();
                let start=ui.add_enabled(ready && !conflict && !mismatch,egui::Button::new(format!("Record now · {} vs #{reported}",times.len()))).on_hover_text("Replace markers and record all selected incidents, including hidden ones.").clicked();
                if edit||start{prepare=Some((r.me,reported,other,times.clone(),start));}
            }
        });
        let import = if prepare.is_some()
            && list.is_none()
            && !r.names.is_empty()
            && r.replay_file.is_some()
        {
            prefill_lfm(
                &r.title,
                r.entry.key,
                &mut self.race_id_input,
                &mut self.split,
            );
            Some(replay_list(r, &acc.track_name).0)
        } else {
            None
        };
        let prepare = prepare.map(|(me, reported, other, times, start)| {
            let num = |n| {
                if list.is_some() || import.as_ref().is_some_and(|s| s.race_id > 0) {
                    r.entry.report(n)
                } else {
                    n
                }
            };
            let names = [me, reported, other].map(|n| {
                r.entry
                    .name(n)
                    .map(str::to_owned)
                    .or_else(|| r.names.get(&n).cloned())
                    .unwrap_or_default()
            });
            (num(me), num(reported), num(other), times, start, names)
        });
        if register {
            m.register(ui.ctx());
        }
        if dirty {
            config::save_incidents(&m.data);
        }
        if let Some((me, reported, other, times, start, names)) = prepare {
            if let Some(session) = import {
                self.extra = session
                    .drivers
                    .iter()
                    .map(|d| (d.race_number, Role::None))
                    .collect();
                self.session = Some(session);
                self.lfm_status = "Using drivers from the replay".into();
            }
            self.me = Some(me);
            self.reported = Some(reported);
            self.third_party = me != other;
            self.involved_other = self.third_party.then_some(other);
            self.names = names;
            if !self.third_party {
                self.names[2].clear();
            }
            for (_, role) in &mut self.extra {
                *role = Role::None;
            }
            self.markers = times;
            self.cfg.record_mode = RecordMode::Multi;
            self.tab = Tab::Record;
            if start {
                let views = self.planned_views();
                let segs = self.segments(acc);
                if !views.is_empty() && self.recording_problems(acc, &views, &segs).is_empty() {
                    self.start_job(acc, false);
                } else {
                    self.f9_feedback(
                        "Cannot record – check assignments in Record".into(),
                        false,
                        false,
                    );
                }
            }
        }
        if let (Some((seek, (number, index), description)), Some(client)) =
            (action, self.acc.clone())
        {
            let cfg = self.cfg.clone();
            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (tx, rx) = channel();
            self.manager.jump_label = description.clone();
            self.manager.jump = Some((cancel.clone(), rx));
            std::thread::spawn(move || {
                let focus = match index {
                    Some(idx) => recorder::jump::focus(&client, idx, &cfg, &cancel)
                        .map(|_| format!("Focused #{number}"))
                        .unwrap_or_else(|e| format!("Focus #{number}: {e}")),
                    None => "Car A unassigned · focus unchanged".into(),
                };
                let result = if let Some((ms, destination)) = seek {
                    let time = recorder::jump::preview(&client, ms, destination, &cfg, &cancel)
                        .unwrap_or_else(|e| e);
                    format!("{description} · {focus} · {time}")
                } else {
                    format!("{description} · {focus}")
                };
                let _ = tx.send(result);
            });
        }
    }
}

#[test]
fn automatic_qualifying_and_race() {
    let mut m = Manager::default();
    let q = (1, 1, 1);
    assert!(!m.auto_start(true, q));
    m.data.automatic = true;
    assert!(!m.auto_start(true, (1, 0, 0)));
    assert!(!m.auto_start(false, q));
    assert!(m.auto_start(true, q));
    m.paused = Some(q);
    assert!(!m.auto_start(true, q));
    assert!(m.auto_start(true, (1, 2, 2)));
}
#[test]
fn deletion_clears_stale_selection() {
    let mut m = Manager::default();
    m.add(Race::default());
    m.add(Race::default());
    m.data.races[1].mark(12);
    m.data.races[1].mark(34);
    m.selected.push(0);
    m.remove(Some(0));
    assert_eq!(m.data.races[1].items[0].ms, 34);
    assert!(m.selected.is_empty());
    m.remove(None);
    assert_eq!(m.race, 0);
    assert_eq!(m.data.races.len(), 1);
    m.remove(None);
    assert!(m.data.races.is_empty());
    let old: Archive = serde_json::from_str(r#"{"races":[]}"#).unwrap();
    assert!(!old.automatic);
}

#[test]
fn report_number_keeps_original_camera() {
    let mut m = Manager::default();
    let mut r = Race::default();
    r.entry.key = Some((123456, 1));
    r.entry.set(90, 27);
    r.car_ids.insert(90, 1001);
    r.replay_file = Some("test".into());
    m.loaded = r.replay_file.clone();
    m.add(r);
    let mut s = LfmSession {
        race_id: 123456,
        split: 1,
        ..Default::default()
    };
    assert_eq!(m.mapped_car(m.replay_number(Some(&s), 27)), Some(1001));
    s.split = 2;
    assert_eq!(m.replay_number(Some(&s), 27), 27);
}

#[test]
fn click_filtered_rows_in_both_directions() {
    let ctx = egui::Context::default();
    let mut positions = vec![];
    let frame = |events: Vec<egui::Event>| {
        let mut jump = None;
        let mut centers = vec![];
        let _ = ctx.run(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    for (id, ms) in [(7, 418600), (2, 374000), (14, 900000)] {
                        let row = ui.horizontal(|ui| {
                            ui.push_id((0, 969, id, ms), |ui| {
                                jump_buttons(ui, id, ms, true, &mut jump)
                            });
                        });
                        centers.push(row.response.rect);
                    }
                });
            },
        );
        (centers, jump)
    };
    positions.extend(frame(vec![]).0);
    for (row, x, expected) in [(1, 10., 374000.), (0, 10., 418600.), (1, -10., 364000.)] {
        let rect = positions[row];
        let pos = egui::pos2(
            if x > 0. { rect.left() } else { rect.right() } + x,
            rect.center().y,
        );
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![egui::Event::PointerMoved(pos), press(true)]);
        let (ms, dest, _) = frame(vec![press(false)]).1.unwrap();
        assert_eq!(dest.target(ms).unwrap(), expected);
    }
}

#[test]
fn replay_drivers_keep_camera_numbers_and_linked_names() {
    let mut r = Race::default();
    r.names.insert(19, "Replay Driver".into());
    r.me = 19;
    let (list, me) = replay_list(&r, "misano");
    assert_eq!(me, Some(19));
    assert_eq!(full_name(&list.drivers[0]), "Replay Driver");
    r.entry.key = Some((123456, 2));
    r.entry.set(19, 18);
    r.entry.names.insert(18, "Linked Driver".into());
    let (list, me) = replay_list(&r, "misano");
    assert_eq!(me, Some(18));
    assert_eq!(list.drivers[0].race_number, 18);
    assert_eq!(full_name(&list.drivers[0]), "Linked Driver");
}

#[test]
fn focus_uses_replay_id_before_corrected_report_number() {
    let ids = std::collections::BTreeMap::from([(90, 1001), (27, 1002)]);
    let manual = HashMap::from([(27, 12)]);
    let acc = AccState::default();
    assert_eq!(incident_car(&acc, &ids, &manual, 90, 27), Some(1001));
    assert_eq!(incident_car(&acc, &ids, &manual, 27, 90), Some(1002));
    assert_eq!(incident_car(&acc, &ids, &manual, 0, 27), None);
    assert_eq!(incident_car(&acc, &ids, &manual, 8, 27), Some(12));
}

#[test]
fn record_row_reviews_both_orders_without_starting_obs() {
    for cars in [[969, 111], [111, 969]] {
        let ctx = egui::Context::default();
        let frame = |events: Vec<egui::Event>| {
            let mut result = None;
            let mut pos = egui::Pos2::ZERO;
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        pos = ui.next_widget_position() + egui::vec2(12., 8.);
                        result = review_row(ui, 969, cars, Some(374000), true);
                    });
                },
            );
            (pos, result)
        };
        let pos = frame(vec![]).0;
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(vec![egui::Event::PointerMoved(pos), click(true)]);
        assert_eq!(
            frame(vec![click(false)]).1,
            Some((969, 111, 969, vec![374000.], false))
        );
    }
}

#[test]
fn replay_refresh_discards_previous_track_and_pending_results() {
    let mut m = Manager::default();
    let mut state = AccState::default();
    state.realtime.replay_playing = true;
    state.track_name = "Red Bull Ring".into();
    state.realtime.replay_remaining_ms = 423874.;
    m.replay_poll(Clock::from_acc(&state));
    let now = Instant::now();
    m.track_requested = Some(now);
    assert!(!m.refresh_due(now));
    assert!(m.refresh_due(now + Duration::from_secs(2)));
    m.loaded = Some("old".into());
    m.path = "old.rpy".into();
    m.selected.push(3);
    m.attempted = true;
    m.suggestions.push(("old.rpy".into(), 423.874));
    let (tx, rx) = channel();
    m.scan = Some(Pending {
        rx,
        suggestions: channel().1,
        clock: None,
    });
    state.track_name = "Paul Ricard".into();
    state.realtime.replay_remaining_ms = 1007900.;
    m.replay_poll(Clock::from_acc(&state));
    assert!(tx.send(Err("late".into())).is_err());
    assert!(m.loaded.is_none() && !m.attempted && m.path.is_empty());
    assert!(m.suggestions.is_empty() && m.selected.is_empty());
    assert!(m.observed.unwrap().0.description().contains("paulricard"));
}
