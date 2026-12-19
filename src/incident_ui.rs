use crate::{incidents::*, *};
#[derive(Default)]
pub struct Manager {
    data: Archive,
    race: usize,
    filter: Filter,
    active: Option<(u16, u16, u8)>,
    f8: Option<Receiver<()>>,
    notice: String,
    selected: Vec<usize>,
}
impl Manager {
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
    pub fn poll_incidents(&mut self) {
        let m = &mut self.manager;
        let pressed = m.f8.as_ref().is_some_and(|rx| rx.try_iter().count() > 0);
        let Some(client) = &self.acc else {
            m.active = None;
            return;
        };
        let mut state = client.state.lock_ok();
        let signals = std::mem::take(&mut state.incidents);
        let Some(key) = m.active else { return };
        let race = &mut m.data.races[m.race];
        let count = race.items.len();
        for s in signals.into_iter().filter(|s| s.key == key) {
            race.ingest(s)
        }
        if state.session_key != key || !fresh(&state) || state.realtime.replay_playing {
            m.active = None;
            m.notice = "Capture stopped. Check the session before restarting.".into();
        } else if pressed {
            race.mark(state.realtime.current_time_ms().max(0.) as i32);
        }
        drop(state);
        if count != race.items.len() {
            config::save_incidents(&m.data);
            if pressed {
                self.f9_feedback("Incident saved".into(), true, true);
            }
        }
    }
    pub fn incidents_ui(&mut self, ui: &mut egui::Ui, acc: &AccState) {
        let m = &mut self.manager;
        let mut dirty = false;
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
                    let title = if let Some(s) = self.session.as_ref().filter(|s| s.race_id > 0) {
                        format!("LFM {} · Split {}", s.race_id, s.split)
                    } else {
                        format!("{} · Session {}", acc.track_name, m.race + 1)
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
            dirty |= number(ui, "My car #", &mut r.me);
            ui.label("Replay offset (ms)");
            dirty |= ui
                .add(egui::DragValue::new(&mut r.offset_ms).speed(100))
                .changed();
        });
        ui.horizontal_wrapped(|ui| {
            if m.active.is_some() {
                if ui.button("Stop live capture").clicked() {
                    m.active = None;
                }
            } else if ui
                .add_enabled(
                    fresh(acc) && !acc.realtime.replay_playing,
                    egui::Button::new("Start live capture"),
                )
                .clicked()
            {
                m.active = Some(acc.session_key);
                m.notice.clear();
                if m.f8.is_none() {
                    let ctx = ui.ctx().clone();
                    let (rx, status) = hotkey::spawn_key(0x77, move || ctx.request_repaint());
                    match status {
                        Ok(()) => m.f8 = Some(rx),
                        Err(e) => m.notice = e,
                    }
                }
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
        ui.colored_label(WARN, &m.notice);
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
                            ui.label(if i.source.is_some() { "ACC" } else { "Manual" });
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
                        });
                        ui.collapsing("Details & video", |ui| {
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
                let button=egui::Button::new(format!("Replace markers · report #{reported}"));
                if reported!=r.me && ui.add_enabled(idle,button).clicked() {
                    let other=if reported==pair[0]{pair[1]}else{pair[0]};
                    prepare=Some((r.me,reported,other,times.clone()));
                }
            }
        });
        if dirty {
            config::save_incidents(&m.data);
        }
        if let Some((me, reported, other, times)) = prepare {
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
        }
        if let Some(ms) = jump {
            self.run_replay_test("Incident", move |a| {
                let snap = a.snapshot();
                let rt = &snap.realtime;
                if !fresh(&snap) || !rt.replay_playing {
                    return "Replay unavailable".into();
                }
                match recorder::seek_replay(
                    a,
                    (ms as f32 - 10000.).max(0.),
                    30000.,
                    rt.focused_car_index.max(0),
                    (&rt.camera_set, &rt.camera),
                    None,
                    &std::sync::atomic::AtomicBool::new(false),
                ) {
                    Ok(Some(_)) => "Jumped".into(),
                    Ok(None) => "Jump failed".into(),
                    Err(e) => e,
                }
            });
        }
        self.test_result_ui(ui);
    }
}
