use crate::{incidents::*, *};
#[derive(Default)]
pub struct Manager {
    data: Archive,
    jump: Option<(Arc<std::sync::atomic::AtomicBool>, Receiver<String>)>,
    log: server::ServerLog,
    paused: Option<(u16, u16, u8)>,
    delete: Option<Option<usize>>,
    path: String,
    scan: Option<Receiver<Result<Race, String>>>,

    race: usize,
    filter: Filter,
    active: Option<(u16, u16, u8)>,
    f8: Option<Receiver<()>>,
    notice: String,
    selected: Vec<usize>,
}
impl Manager {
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
                    ui.heading("Seeking incident · keep ACC in focus");
                    if ui.button("Cancel jump (F9)").clicked() {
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
impl App {
    pub fn poll_incidents(&mut self, ctx: &egui::Context) {
        let m = &mut self.manager;
        let pressed = m.f8.as_ref().is_some_and(|rx| rx.try_iter().count() > 0);
        let Some(client) = &self.acc else {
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
        if m.scan.is_some() {
            ui.label("Scanning replay…");
            if let Some(result) = m.scan.as_ref().and_then(|rx| rx.try_recv().ok()) {
                m.scan = None;
                match result {
                    Ok(r) => {
                        m.notice = format!(
                            "{} possible contacts. Set My car # and verify in replay.",
                            r.items.len()
                        );
                        m.add(r);
                        config::save_incidents(&m.data);
                    }
                    Err(e) => m.notice = e,
                }
            }
        } else if m.active.is_none() {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut m.path)
                        .hint_text("Path to ACC .rpy file")
                        .desired_width(340.),
                );
                if ui.button("Scan replay").clicked() {
                    let path = m.path.trim().trim_matches('"').to_owned();
                    let (tx, rx) = channel();
                    m.scan = Some(rx);
                    std::thread::spawn(move || {
                        let _ = tx.send(scan::read(&path));
                    });
                }
            });
        }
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
        let mut jump = None;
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
                        for d in &s.drivers {
                            race.names.insert(d.race_number, full_name(d));
                        }
                    }
                    m.data.races.push(race);
                    dirty = true;
                }
            });
            if prev != m.race {
                m.selected.clear();
                m.filter = Filter::default();
            }
        });
        let Some(r) = m.data.races.get_mut(m.race) else {
            ui.label("Create a session to collect live ACC events or review a replay.");
            return;
        };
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
                    r.names
                        .get(&r.me)
                        .map(String::as_str)
                        .unwrap_or("Select driver"),
                )
                .show_ui(ui, |ui| {
                    for (&n, name) in &r.names {
                        dirty |= ui
                            .selectable_value(&mut r.me, n, format!("#{n} {name}"))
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
            ui.checkbox(&mut f.mine, "Mine");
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
        if !ready {
            theme::hint(
                ui,
                "Jump and recording need an active writable ACC replay. Play it briefly after loading and finish any running recording.",
            );
        }
        let me = r.me;
        for (car, ids) in r.groups(&m.filter) {
            ui.push_id(car, |ui| {
                if m.filter.group {
                    ui.heading(if car == 0 {
                        "Unassigned".into()
                    } else {
                        format!(
                            "#{car} {} · {}",
                            r.names.get(&car).cloned().unwrap_or_default(),
                            ids.len()
                        )
                    });
                }
                for id in ids {
                    let i = &mut r.items[id];
                    ui.push_id(id, |ui| {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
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
                            if ui
                                .add_enabled(ready, egui::Button::new("Jump −10s"))
                                .clicked()
                            {
                                jump = Some(i.ms.saturating_add(r.offset_ms));
                            }
                            if me>0 && i.cars.contains(&me) {
                                if let Some(&opponent)=i.cars.iter().find(|&&n|n>0 && n!=me){
                                    let time=i.ms.checked_add(r.offset_ms).filter(|v|*v>=0);
                                    if ui.add_enabled(ready && time.is_some(),egui::Button::new(format!("Record vs #{opponent}"))).on_hover_text("Start OBS recording for this incident only. Replaces current markers.").clicked(){
                                        prepare=Some((me,opponent,me,vec![time.unwrap() as f32],true));
                                    }
                                }
                            }
                        });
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
                let edit=ui.add_enabled(idle,egui::Button::new(format!("Prepare report #{reported}"))).clicked();
                let start=ui.add_enabled(ready,egui::Button::new(format!("Record {} vs #{reported}",times.len()))).on_hover_text("Replace markers and record all selected incidents, including hidden ones.").clicked();
                if edit||start{prepare=Some((r.me,reported,other,times.clone(),start));}
            }
        });
        if register {
            m.register(ui.ctx());
        }
        if dirty {
            config::save_incidents(&m.data);
        }
        if let Some((me, reported, other, times, start)) = prepare {
            self.me = Some(me);
            self.reported = Some(reported);
            self.third_party = me != other;
            self.involved_other = self.third_party.then_some(other);
            self.names = [self.me, self.reported, self.involved_other].map(|n| {
                n.and_then(|v| self.driver(v))
                    .map(full_name)
                    .unwrap_or_default()
            });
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
        if let (Some(ms), Some(client)) = (jump, self.acc.clone()) {
            let cfg = self.cfg.clone();
            let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (tx, rx) = channel();
            self.manager.jump = Some((cancel.clone(), rx));
            std::thread::spawn(move || {
                let result = recorder::jump::preview(&client, ms, &cfg, &cancel);
                let _ = tx.send(result.unwrap_or_else(|e| format!("Preview: {e}")));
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
