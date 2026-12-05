//! Ablaufsteuerung: Replay in ACC abspielen, Sichten wechseln und OBS steuern.

use crate::acc::AccClient;
use crate::keys;
use crate::obs::Obs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct View {
    pub label: String,
    pub car_index: u16,
    pub camera_set: String,
    pub camera: String,
}

#[derive(Clone, Debug)]
pub struct Plan {
    /// Replay-Zeitpunkt des Vorfalls (ms Sessionzeit)
    pub incident_ms: f32,
    pub before_s: f32,
    pub after_s: f32,
    pub views: Vec<View>,
    /// Vorlauf: Replay startet so viel früher, damit ACC laden kann (wird nicht aufgenommen)
    pub preroll_s: f32,
    pub pause_between_views: bool,
    pub standings_tab_s: f32,
    pub focus_acc: bool,
    pub hud_page: Option<String>,
    pub obs_host: String,
    pub obs_port: u16,
    pub obs_password: String,
}

impl Plan {
    pub fn clip_len_s(&self) -> f32 {
        self.before_s + self.after_s
    }
    pub fn total_len_s(&self) -> f32 {
        self.clip_len_s() * self.views.len() as f32
    }
}

#[derive(Default)]
pub struct Progress {
    pub running: bool,
    pub current: String,
    pub step: usize,
    pub steps: usize,
    pub log: Vec<String>,
    pub output_path: Option<String>,
}

pub struct Job {
    pub progress: Arc<Mutex<Progress>>,
    pub cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn start(plan: Plan, acc: Arc<AccClient>) -> Job {
        let progress = Arc::new(Mutex::new(Progress {
            running: true,
            steps: plan.views.len(),
            ..Default::default()
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let (p, c) = (progress.clone(), cancel.clone());
        thread::spawn(move || {
            let log = |msg: String| {
                let mut g = p.lock().unwrap();
                g.log.push(msg);
            };
            let result = run(&plan, &acc, &p, &c, &log);
            match result {
                Ok(path) => {
                    log(format!("✔ Fertig. Datei: {}", if path.is_empty() { "(siehe OBS)" } else { &path }));
                    p.lock().unwrap().output_path = Some(path);
                }
                Err(e) => log(format!("✖ Abgebrochen: {e}")),
            }
            let mut g = p.lock().unwrap();
            g.running = false;
            g.current.clear();
        });
        Job { progress, cancel }
    }
}

fn check_cancel(c: &AtomicBool) -> Result<(), String> {
    if c.load(Ordering::SeqCst) {
        Err("vom Benutzer abgebrochen".into())
    } else {
        Ok(())
    }
}

fn sleep_cancellable(d: Duration, c: &AtomicBool) -> Result<(), String> {
    let end = Instant::now() + d;
    while Instant::now() < end {
        check_cancel(c)?;
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Wartet, bis ACC das neue Replay gestartet hat (Replay-Zeit springt vor `before_ms`).
fn wait_rewind(acc: &AccClient, before_ms: f32, timeout: Duration, c: &AtomicBool) -> Result<bool, String> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        check_cancel(c)?;
        let rt = acc.snapshot().realtime;
        if rt.replay_playing && rt.replay_session_time_ms < before_ms {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(false)
}

/// Wartet, bis die Replay-Zeit `target_ms` erreicht hat. Liefert false bei Timeout
/// (z. B. wenn ACC keine Replay-Zeit meldet) – dann wird auf die Wanduhr zurückgefallen.
fn wait_replay_time(
    acc: &AccClient,
    target_ms: f32,
    timeout: Duration,
    c: &AtomicBool,
) -> Result<bool, String> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        check_cancel(c)?;
        let rt = acc.snapshot().realtime;
        if rt.replay_playing && rt.replay_session_time_ms >= target_ms {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(false)
}

fn run(
    plan: &Plan,
    acc: &AccClient,
    p: &Mutex<Progress>,
    c: &AtomicBool,
    log: &dyn Fn(String),
) -> Result<String, String> {
    if plan.views.is_empty() {
        return Err("Keine Sichten ausgewählt".into());
    }
    let start_ms = (plan.incident_ms - plan.before_s * 1000.0).max(0.0);
    let end_ms = plan.incident_ms + plan.after_s * 1000.0;
    let preroll_ms = plan.preroll_s * 1000.0;
    log(format!(
        "Vorfall bei {} · Ausschnitt {} – {} · {} Sicht(en) · Gesamtlänge ca. {:.0} s",
        fmt_time(plan.incident_ms),
        fmt_time(start_ms),
        fmt_time(end_ms),
        plan.views.len(),
        plan.total_len_s()
    ));

    log(format!("Verbinde mit OBS ({}:{}) …", plan.obs_host, plan.obs_port));
    let mut obs = Obs::connect(&plan.obs_host, plan.obs_port, &plan.obs_password)?;
    let (active, _) = obs.record_status()?;
    if active {
        return Err("OBS nimmt bereits auf – bitte die laufende Aufnahme zuerst beenden".into());
    }

    if plan.focus_acc {
        if keys::focus_acc() {
            log("ACC-Fenster in den Vordergrund geholt".into());
        } else {
            log("Hinweis: ACC-Fenster nicht gefunden/fokussiert".into());
        }
        sleep_cancellable(Duration::from_millis(400), c)?;
    }
    if let Some(page) = &plan.hud_page {
        acc.change_hud_page(page)?;
        log(format!("HUD-Seite: {page}"));
    }

    let mut can_pause = plan.pause_between_views;
    let mut recording = false;

    let result = (|| -> Result<String, String> {
        for (i, view) in plan.views.iter().enumerate() {
            check_cancel(c)?;
            {
                let mut g = p.lock().unwrap();
                g.step = i + 1;
                g.current = view.label.clone();
            }
            log(format!(
                "[{}/{}] {} – {} / {}",
                i + 1,
                plan.views.len(),
                view.label,
                view.camera_set,
                view.camera
            ));

            // Replay mit Vorlauf starten
            let replay_from = (start_ms - preroll_ms).max(0.0);
            let duration = end_ms - replay_from + 1500.0;
            acc.instant_replay(
                replay_from,
                duration,
                view.car_index as i32,
                &view.camera_set,
                &view.camera,
            )?;
            let requested = Instant::now();
            // Fokus/Kamera zusätzlich explizit setzen (falls ACC die Startkamera ignoriert)
            sleep_cancellable(Duration::from_millis(250), c)?;
            acc.change_focus(
                Some(view.car_index),
                Some((&view.camera_set, &view.camera)),
            )?;

            // Erst warten, bis das neue Replay läuft (Zeit springt zurück), dann auf den Startpunkt
            let rewound = wait_rewind(acc, start_ms - 100.0, Duration::from_secs(4), c)?;
            let synced = rewound
                && wait_replay_time(
                    acc,
                    start_ms,
                    Duration::from_secs_f32(plan.preroll_s + 4.0),
                    c,
                )?;
            if !synced {
                log("  ⚠ Keine Replay-Zeit von ACC – nutze Zeitsteuerung".into());
                let lead = Duration::from_secs_f32((start_ms - replay_from) / 1000.0);
                sleep_cancellable(lead.saturating_sub(requested.elapsed()), c)?;
            }

            // Aufnahme starten bzw. fortsetzen
            if !recording {
                obs.start_record()?;
                recording = true;
                log("  REC: OBS-Aufnahme gestartet".into());
                if plan.standings_tab_s > 0.0 && i == 0 {
                    // Standings kurz zu Beginn einblenden (Guideline: Übersicht muss sichtbar sein)
                    keys::key_down(keys::SCAN_TAB);
                    sleep_cancellable(Duration::from_secs_f32(plan.standings_tab_s), c)?;
                    keys::key_up(keys::SCAN_TAB);
                }
            } else if can_pause {
                if let Err(e) = obs.resume_record() {
                    log(format!("  ⚠ Fortsetzen fehlgeschlagen ({e}) – nehme durchgehend auf"));
                    can_pause = false;
                }
            }

            // Bis zum Ende des Ausschnitts warten
            let clip_wall = Duration::from_secs_f32((end_ms - start_ms) / 1000.0 + 3.0);
            let reached = if synced {
                wait_replay_time(acc, end_ms, clip_wall, c)?
            } else {
                sleep_cancellable(Duration::from_secs_f32((end_ms - start_ms) / 1000.0), c)?;
                true
            };
            if !reached {
                log("  ⚠ Replay-Ende nicht erkannt – fahre fort".into());
            }

            if i + 1 < plan.views.len() && can_pause {
                if let Err(e) = obs.pause_record() {
                    log(format!(
                        "  ⚠ Pausieren nicht möglich ({e}) – Sichtwechsel wird mit aufgenommen"
                    ));
                    can_pause = false;
                }
            }
        }
        thread::sleep(Duration::from_millis(300));
        let path = obs.stop_record()?;
        recording = false;
        log("OBS-Aufnahme beendet".into());
        Ok(path)
    })();

    if result.is_err() && recording {
        // Bei Fehler/Abbruch Aufnahme sauber beenden
        let _ = obs.resume_record();
        if let Ok(path) = obs.stop_record() {
            log(format!("OBS-Aufnahme beendet (unvollständig): {path}"));
        }
    }
    result
}

pub fn fmt_time(ms: f32) -> String {
    let total = (ms / 1000.0).max(0.0);
    let h = (total / 3600.0) as u32;
    let m = ((total % 3600.0) / 60.0) as u32;
    let s = total % 60.0;
    if h > 0 {
        format!("{h}:{m:02}:{s:04.1}")
    } else {
        format!("{m:02}:{s:04.1}")
    }
}

#[cfg(test)]
mod sim {
    //! Ende-zu-Ende-Test gegen einen simulierten ACC- und OBS-Server.
    use super::*;
    use crate::acc::{AccClient, AccConfig};
    use std::net::{TcpListener, UdpSocket};
    use tungstenite::Message;

    fn s(b: &mut Vec<u8>, x: &str) {
        b.extend_from_slice(&(x.len() as u16).to_le_bytes());
        b.extend_from_slice(x.as_bytes());
    }

    fn fake_acc() -> u16 {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = sock.local_addr().unwrap().port();
        sock.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        thread::spawn(move || {
            let mut peer = None;
            let mut replay_base = 500_000f32; // Benutzer steht bei 500 s
            let mut replay_t0 = Instant::now();
            let mut buf = [0u8; 2048];
            let mut entry_requests = 0;
            loop {
                if let Ok((n, from)) = sock.recv_from(&mut buf) {
                    peer = Some(from);
                    match buf[0] {
                        1 => {
                            let mut p = vec![1u8];
                            p.extend_from_slice(&1i32.to_le_bytes());
                            p.push(1);
                            p.push(1);
                            s(&mut p, "");
                            sock.send_to(&p, from).unwrap();
                        }
                        10 if { entry_requests += 1; entry_requests == 1 } => {
                            // Wie im Replay beobachtet: erste Entry-List ist leer
                            let mut p = vec![4u8];
                            p.extend_from_slice(&1i32.to_le_bytes());
                            p.extend_from_slice(&0u16.to_le_bytes());
                            sock.send_to(&p, from).unwrap();
                        }
                        10 => {
                            let mut p = vec![4u8];
                            p.extend_from_slice(&1i32.to_le_bytes());
                            p.extend_from_slice(&2u16.to_le_bytes());
                            p.extend_from_slice(&0u16.to_le_bytes());
                            p.extend_from_slice(&1u16.to_le_bytes());
                            sock.send_to(&p, from).unwrap();
                            for (idx, rn) in [(0u16, 11i32), (1, 22)] {
                                let mut p = vec![6u8];
                                p.extend_from_slice(&idx.to_le_bytes());
                                p.push(1);
                                s(&mut p, "T");
                                p.extend_from_slice(&rn.to_le_bytes());
                                p.extend_from_slice(&[0, 0, 0, 0]);
                                p.push(0);
                                sock.send_to(&p, from).unwrap();
                            }
                        }
                        51 => {
                            let start = f32::from_le_bytes(buf[5..9].try_into().unwrap());
                            replay_base = start;
                            replay_t0 = Instant::now() + Duration::from_millis(300); // Ladezeit
                        }
                        _ => {}
                    }
                    let _ = n;
                }
                if let Some(to) = peer {
                    let t = replay_base
                        + Instant::now().saturating_duration_since(replay_t0).as_secs_f32() * 1000.0;
                    let mut p = vec![2u8];
                    p.extend_from_slice(&[0, 0, 0, 0, 1, 1]);
                    p.extend_from_slice(&t.to_le_bytes());
                    p.extend_from_slice(&0f32.to_le_bytes());
                    p.extend_from_slice(&0i32.to_le_bytes());
                    s(&mut p, "Drivable");
                    s(&mut p, "Chase");
                    s(&mut p, "Basic HUD");
                    p.push(1);
                    p.extend_from_slice(&t.to_le_bytes());
                    p.extend_from_slice(&1000f32.to_le_bytes());
                    let _ = sock.send_to(&p, to);
                    // Car-Updates für beide Fahrzeuge (nur Kopf: Index, Fahrerindex, Fahrerzahl)
                    for idx in [0u16, 1] {
                        let mut p = vec![3u8];
                        p.extend_from_slice(&idx.to_le_bytes());
                        p.extend_from_slice(&0u16.to_le_bytes());
                        p.push(0);
                        p.extend_from_slice(&[0u8; 60]);
                        let _ = sock.send_to(&p, to);
                    }
                }
            }
        });
        port
    }

    fn fake_obs(log: Arc<Mutex<Vec<String>>>) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        thread::spawn(move || {
            let (stream, _) = l.accept().unwrap();
            let mut ws = tungstenite::accept(stream).unwrap();
            ws.send(Message::Text(r#"{"op":0,"d":{"rpcVersion":1}}"#.into())).unwrap();
            let mut active = false;
            loop {
                let Ok(m) = ws.read() else { break };
                let Message::Text(t) = m else { continue };
                let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                match v["op"].as_u64() {
                    Some(1) => ws.send(Message::Text(r#"{"op":2,"d":{"negotiatedRpcVersion":1}}"#.into())).unwrap(),
                    Some(6) => {
                        let kind = v["d"]["requestType"].as_str().unwrap().to_string();
                        log.lock().unwrap().push(format!("{:.1} {kind}", 0.0));
                        let data = match kind.as_str() {
                            "GetRecordStatus" => serde_json::json!({"outputActive": active, "outputPaused": false}),
                            "StartRecord" => { active = true; serde_json::json!({}) }
                            "StopRecord" => { active = false; serde_json::json!({"outputPath": "C:/Videos/test.mkv"}) }
                            _ => serde_json::json!({}),
                        };
                        let r = serde_json::json!({"op":7,"d":{"requestType":kind,"requestId":v["d"]["requestId"],"requestStatus":{"result":true,"code":100},"responseData":data}});
                        ws.send(Message::Text(r.to_string().into())).unwrap();
                    }
                    _ => {}
                }
            }
        });
        port
    }

    #[test]
    fn full_sequence() {
        let obs_calls = Arc::new(Mutex::new(Vec::new()));
        let acc_port = fake_acc();
        let obs_port = fake_obs(obs_calls.clone());
        let acc = AccClient::connect(&AccConfig {
            host: "127.0.0.1".into(),
            port: acc_port,
            connection_password: "asd".into(),
            command_password: String::new(),
        })
        .unwrap();
        let t = Instant::now();
        while acc.snapshot().cars.len() < 2 || acc.snapshot().cars[&1].race_number != 22 {
            assert!(t.elapsed() < Duration::from_secs(5), "keine ACC-Daten");
            thread::sleep(Duration::from_millis(20));
        }
        let st = acc.snapshot();
        let incident = st.realtime.current_time_ms();
        assert!(incident >= 500_000.0);
        let views = [11, 22]
            .iter()
            .map(|rn| View {
                label: format!("#{rn}"),
                car_index: st.car_index_for_race_number(*rn).unwrap(),
                camera_set: "Drivable".into(),
                camera: "FarChase".into(),
            })
            .collect();
        let plan = Plan {
            incident_ms: incident,
            before_s: 0.6,
            after_s: 0.6,
            views,
            preroll_s: 1.0,
            pause_between_views: true,
            standings_tab_s: 0.0,
            focus_acc: false,
            hud_page: None,
            obs_host: "127.0.0.1".into(),
            obs_port,
            obs_password: String::new(),
        };
        let job = Job::start(plan, acc.clone());
        let t = Instant::now();
        while job.progress.lock().unwrap().running {
            assert!(t.elapsed() < Duration::from_secs(20), "Timeout");
            thread::sleep(Duration::from_millis(50));
        }
        let g = job.progress.lock().unwrap();
        for l in &g.log {
            println!("{l}");
        }
        assert_eq!(g.output_path.as_deref(), Some("C:/Videos/test.mkv"));
        assert!(!g.log.iter().any(|l| l.contains("⚠")), "Synchronisation fehlgeschlagen");
        let calls: Vec<String> = obs_calls.lock().unwrap().iter().map(|c| c[4..].to_string()).collect();
        assert_eq!(calls, ["GetRecordStatus", "StartRecord", "PauseRecord", "ResumeRecord", "StopRecord"]);
        println!("Dauer: {:.1} s", t.elapsed().as_secs_f32());
    }
}
