//! Ablaufsteuerung: Replay in ACC abspielen, Sichten wechseln und OBS steuern.

use crate::acc::AccClient;
use crate::keys;
use crate::lock::LockExt;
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
    /// Eigenes Fahrzeug (ACC: Shift+Pfeil hoch springt direkt dorthin)
    pub is_own: bool,
    /// Freie Kamera (F7) von oben statt einer ACC-Kamera
    pub f7: bool,
}

/// Ein aufzunehmender Ausschnitt (Replay-Zeit in ms)
#[derive(Clone, Debug)]
pub struct Segment {
    pub start_ms: f32,
    pub end_ms: f32,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct Plan {
    /// Ausschnitte: einer beim Einzelvorfall, mehrere bei Verhaltensfällen, eine Runde bei Blauer Flagge
    pub segments: Vec<Segment>,
    pub views: Vec<View>,
    /// Wiedergabe-Tempo: so oft „Speed >“ in der Replay-Leiste (je +×1, 0 = ×1, max. 7 = ×8; nur Blaue Flagge)
    pub speed_steps: u32,
    /// Probelauf: alles abfahren, aber nichts aufnehmen
    pub dry_run: bool,
    /// Neuer Dateiname (ohne Endung) für die fertige Aufnahme
    pub rename_stem: Option<String>,
    /// Unterordner im Aufnahmeordner (pro Event), in den die Datei verschoben wird
    pub rename_folder: Option<String>,
    /// OBS-Szene, die vor der Aufnahme aktiviert wird (leer = nicht ändern)
    pub obs_scene: String,
    /// Vorlauf: Replay startet so viel früher, damit ACC laden kann (wird nicht aufgenommen)
    pub preroll_s: f32,
    pub pause_between_views: bool,
    pub standings_tab_s: f32,
    /// TAB schaltet die Standings um (an/aus) statt nur solange gehalten
    pub standings_toggle: bool,
    /// Höhe des Klicks ins freie Bild (Anteil der Fensterhöhe von oben)
    pub free_click_y: f32,
    /// F7-Kamera: Mausbewegung nach unten (px) und wie lange „zurück“ (Pfeil runter) gehalten wird
    pub f7_mouse_px: i32,
    /// Seitliche Drehung vor dem Neigen (px, positiv = rechts)
    pub f7_yaw_px: i32,
    pub f7_back_ms: u64,
    /// Mausrad-Rasten nach oben vor dem Hochfahren (macht die F7-Kamera schneller)
    pub f7_wheel: i32,
    /// F7-Kamera nicht automatisch einrichten, sondern Hinweisfenster zeigen
    pub f7_manual: bool,
    /// Kamera, mit der die Replay-Leiste bedient wird (Verfolgerkamera)
    pub nav_camera: (String, String),
    pub focus_acc: bool,
    pub hud_page: Option<String>,
    pub obs_host: String,
    pub obs_port: u16,
    pub obs_password: String,
    pub key_play_pause: crate::keys::KeyCombo,
    /// Fallback über die Replay-Leiste von ACC (Pfeiltasten + Enter)
    pub use_bar: bool,
    pub bar_gap_ms: u64,
    /// Nur Tastatur (gespeichertes Replay: ACC nimmt Fokus-/Sprungbefehle nicht an)
    pub keyboard_only: bool,
}

impl Plan {
    /// Länge aller Ausschnitte einer Sicht (Replay-Zeit, s)
    pub fn segments_len_s(&self) -> f32 {
        self.segments.iter().map(|s| (s.end_ms - s.start_ms) / 1000.0).sum()
    }
    pub fn total_len_s(&self) -> f32 {
        self.segments_len_s() * self.views.len() as f32 + self.standings_tab_s
    }
}

/// OBS-Steuerung, die im Probelauf nichts tut.
struct Rec {
    obs: Option<Obs>,
}

impl Rec {
    fn start_record(&mut self) -> Result<(), String> {
        self.obs.as_mut().map(|o| o.start_record()).unwrap_or(Ok(()))
    }
    fn pause_record(&mut self) -> Result<(), String> {
        self.obs.as_mut().map(|o| o.pause_record()).unwrap_or(Ok(()))
    }
    fn resume_record(&mut self) -> Result<(), String> {
        self.obs.as_mut().map(|o| o.resume_record()).unwrap_or(Ok(()))
    }
    fn stop_record(&mut self) -> Result<String, String> {
        self.obs.as_mut().map(|o| o.stop_record()).unwrap_or(Ok(String::new()))
    }
}

/// Benennt die fertige Aufnahme um und verschiebt sie ggf. in einen Unterordner
/// (OBS gibt die Datei evtl. erst kurz nach dem Stoppen frei). Vorhandene Dateien werden nie überschrieben.
fn rename_recording(path: &str, folder: Option<&str>, stem: &str) -> Result<String, String> {
    let src = std::path::Path::new(path);
    let base = src.parent().ok_or("kein Ordner")?;
    let dir = match folder.filter(|f| !f.is_empty()) {
        Some(f) => {
            let d = base.join(f);
            match std::fs::create_dir_all(&d) {
                Ok(()) => d,
                Err(_) => base.to_path_buf(),
            }
        }
        None => base.to_path_buf(),
    };
    let ext = src.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut target = dir.join(format!("{stem}{ext}"));
    let mut n = 2;
    while target.exists() {
        target = dir.join(format!("{stem}_{n}{ext}"));
        n += 1;
    }
    let mut last = String::new();
    for _ in 0..40 {
        match std::fs::rename(src, &target) {
            Ok(()) => return Ok(target.to_string_lossy().into_owned()),
            Err(e) => last = e.to_string(),
        }
        thread::sleep(Duration::from_millis(250));
    }
    Err(last)
}

/// Tempo zurück auf ×1: erst Verfolgerkamera (Pfeiltasten gehen sonst an F7/Helicam), dann „Speed <“.
fn reset_speed(acc: &AccClient, plan: &Plan) {
    keys::focus_acc();
    if !plan.nav_camera.1.is_empty() {
        let _ = acc.change_focus(None, Some((plan.nav_camera.0.as_str(), plan.nav_camera.1.as_str())));
        thread::sleep(Duration::from_millis(400));
    }
    // ACC hat auch Stufen unter ×1 (×0,5 … ×0,125), blindes Mehrfachdrücken landet dort.
    // Deshalb „Speed <“ einzeln drücken und nach jedem Druck das Tempo über die Replay-Zeit messen,
    // bis es bei ×1 steht. Ändert der erste Druck nichts, war die Auswahl falsch: anderer Weg zur Leiste.
    let gap = plan.bar_gap_ms;
    let y = plan.free_click_y;
    for attempt in 0..3 {
        let mut rate = replay_rate(acc);
        if rate < 0.05 {
            // Replay steht, Tempo nicht messbar: genau so oft zurück, wie hochgestellt wurde
            change_speed(plan.speed_steps.min(7), false, gap, y, attempt);
            keys::click_free_area(y);
            return;
        }
        if (0.8..1.3).contains(&rate) {
            break;
        }
        let faster = rate < 0.8;
        bar::select(if faster { bar::SPEED_UP } else { bar::SPEED_DOWN }, gap, y, attempt);
        let mut wrong_button = false;
        for i in 0..8 {
            let before = rate;
            bar::enter(gap);
            thread::sleep(Duration::from_millis(200));
            rate = replay_rate(acc);
            // Messung schwankt etwas: bei hohem Tempo mindestens 0,5 Unterschied, darunter 30 %
            let min_change = if before >= 1.5 { 0.5 } else { 0.3 * before };
            if i == 0 && (rate - before).abs() < min_change {
                wrong_button = true;
                break;
            }
            if (0.8..1.3).contains(&rate) || (faster && rate >= 1.3) || (!faster && rate < 0.8) {
                break;
            }
        }
        keys::click_free_area(y);
        thread::sleep(Duration::from_millis(300));
        if wrong_button {
            continue;
        }
        if (0.8..1.3).contains(&rate) {
            break;
        }
        // Übers Ziel hinaus: nächster Durchlauf korrigiert in die andere Richtung
    }
}

/// Wiedergabe-Tempo aus der Replay-Zeit (0 = angehalten, 1 = normal)
fn replay_rate(acc: &AccClient) -> f32 {
    let t1 = acc.snapshot().realtime.current_time_ms();
    thread::sleep(Duration::from_millis(800));
    (acc.snapshot().realtime.current_time_ms() - t1) / 800.0
}

/// Stellt das Wiedergabe-Tempo über die Replay-Leiste ein („Speed >“ bzw. „Speed <“ n-mal).
fn change_speed(steps: u32, faster: bool, gap_ms: u64, free_click_y: f32, attempt: u32) {
    if steps == 0 {
        return;
    }
    bar::select(if faster { bar::SPEED_UP } else { bar::SPEED_DOWN }, gap_ms, free_click_y, attempt);
    for _ in 0..steps {
        bar::enter(gap_ms);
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
    /// Hinweisfenster, auf dessen Bestätigung der Ablauf wartet
    pub prompt: Option<String>,
    /// Antwort aus dem Hinweisfenster: Some(true) = OK, Some(false) = Abbrechen
    pub prompt_answer: Option<bool>,
    /// Probelauf (keine Datei)
    pub dry_run: bool,
    /// Grund des Abbruchs (für die Einblendung)
    pub error: Option<String>,
}

pub struct Job {
    pub progress: Arc<Mutex<Progress>>,
    pub cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn start(plan: Plan, acc: Arc<AccClient>) -> Job {
        let progress = Arc::new(Mutex::new(Progress {
            running: true,
            steps: plan.views.len() * plan.segments.len(),
            dry_run: plan.dry_run,
            ..Default::default()
        }));
        let cancel = Arc::new(AtomicBool::new(false));
        let (p, c) = (progress.clone(), cancel.clone());
        thread::spawn(move || {
            let log = |msg: String| {
                let mut g = p.lock_ok();
                g.log.push(msg);
            };
            // Ein Absturz im Ablauf darf die Oberfläche nicht auf „läuft“ hängen lassen
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&plan, &acc, &p, &c, &log)))
                .unwrap_or_else(|e| {
                    let msg = e
                        .downcast_ref::<&str>()
                        .map(|s| s.to_string())
                        .or_else(|| e.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "unbekannter Fehler".into());
                    log(format!("✖ Interner Fehler im Ablauf: {msg}"));
                    recover_after_panic(&plan, &log);
                    Err("interner Fehler".into())
                });
            match result {
                Ok(path) => {
                    if plan.dry_run {
                        log("✔ Probelauf fertig".into());
                    } else {
                        log(format!("✔ Fertig. Datei: {}", if path.is_empty() { "(siehe OBS)" } else { &path }));
                    }
                    p.lock_ok().output_path = Some(path);
                }
                Err(e) => {
                    log(format!("✖ Abgebrochen: {e}"));
                    p.lock_ok().error = Some(e);
                }
            }
            let mut g = p.lock_ok();
            g.running = false;
            g.current.clear();
        });
        Job { progress, cancel }
    }
}

/// Aufräumen nach einem Absturz im Ablauf: gehaltene Tasten loslassen und eine laufende
/// OBS-Aufnahme beenden (vor dem Start wurde geprüft, dass OBS nicht aufnimmt – sie ist also unsere).
fn recover_after_panic(plan: &Plan, log: &dyn Fn(String)) {
    keys::key_up(keys::SCAN_TAB);
    keys::key_up(keys::SCAN_DOWN);
    keys::left_up_restore(None);
    if plan.dry_run {
        return;
    }
    match Obs::connect(&plan.obs_host, plan.obs_port, &plan.obs_password) {
        Ok(mut o) => {
            if let Ok((true, paused)) = o.record_status() {
                if paused {
                    let _ = o.resume_record();
                }
                match o.stop_record() {
                    Ok(path) => log(format!("OBS-Aufnahme beendet (unvollständig): {path}")),
                    Err(e) => log(format!("⚠ OBS-Aufnahme konnte nicht beendet werden: {e} – bitte in OBS stoppen")),
                }
            }
        }
        Err(e) => log(format!("⚠ OBS nicht erreichbar ({e}) – Aufnahme ggf. in OBS stoppen")),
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

/// Setzt Fokus und Kamera und prüft, ob ACC den Fokus wirklich gewechselt hat.
/// ACC meldet Fahrzeuge in gespeicherten Replays als 1000 + Index – deshalb werden beide Schreibweisen probiert.
/// Rückgabe: der Index, den ACC akzeptiert hat.
pub fn focus_car(acc: &AccClient, idx: u16, camera: Option<(&str, &str)>, c: &AtomicBool) -> Result<Option<u16>, String> {
    let mut variants = vec![idx];
    if idx >= 1000 {
        variants.push(idx - 1000);
    } else {
        variants.push(idx + 1000);
    }
    for v in variants {
        acc.change_focus(Some(v), camera)?;
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(900) {
            check_cancel(c)?;
            let f = acc.snapshot().realtime.focused_car_index;
            if f == idx as i32 || f == v as i32 {
                return Ok(Some(v));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    // Kamera trotzdem setzen
    if camera.is_some() {
        acc.change_focus(None, camera)?;
    }
    Ok(None)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeekBase {
    /// Startzeit in Replay-Zeit
    Replay,
    /// Startzeit in Session-Zeit (so rechnet das Kunos-SDK)
    Session,
}

/// Fordert ein Instant Replay ab `target_ms` (Replay-Zeit) an und prüft, ob ACC zurückspringt.
/// Probiert beide Zeitbasen; `preferred` wird zuerst versucht.
pub fn seek_replay(
    acc: &AccClient,
    target_ms: f32,
    duration_ms: f32,
    car_index: i32,
    camera: (&str, &str),
    preferred: Option<SeekBase>,
    c: &AtomicBool,
) -> Result<Option<SeekBase>, String> {
    let order = match preferred {
        Some(SeekBase::Session) => [SeekBase::Session, SeekBase::Replay],
        _ => [SeekBase::Replay, SeekBase::Session],
    };
    for base in order {
        let rt = acc.snapshot().realtime;
        let now = rt.current_time_ms();
        let start = match base {
            SeekBase::Replay => target_ms,
            SeekBase::Session => {
                if !rt.replay_playing || (rt.session_time_ms - rt.replay_session_time_ms).abs() < 500.0 {
                    continue; // gleiche Zeitbasis, schon probiert
                }
                target_ms + (rt.session_time_ms - rt.replay_session_time_ms)
            }
        };
        acc.instant_replay(start.max(0.0), duration_ms, car_index, camera.0, camera.1)?;
        // Erfolg: Replay-Zeit springt deutlich zurück in die Nähe des Ziels
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(2500) {
            check_cancel(c)?;
            let rt2 = acc.snapshot().realtime;
            let cur = rt2.current_time_ms();
            let jumped = cur < now - 1500.0 || (start > now + 1500.0 && cur > now + 1500.0);
            if rt2.replay_playing && jumped && (cur - target_ms).abs() < 8000.0 {
                return Ok(Some(base));
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(None)
}

/// Steuerung der Replay-Leiste in ACC über Pfeiltasten + Enter (Position wird vom linken Rand gezählt).
/// Reihenfolge der Schaltflächen (von links): Quit, Reverse, HUD, Results, −5 s, Pause, +5 s,
/// Speed <, Speed >, Car <, Car >, Kamera hoch, Kamera runter.
pub mod bar {
    use crate::keys::{KeyCombo, scancode};
    use std::thread;
    use std::time::Duration;

    pub const MINUS5: i32 = 4;
    pub const PAUSE: i32 = 5;
    pub const PLUS5: i32 = 6;
    pub const SPEED_DOWN: i32 = 7;
    pub const SPEED_UP: i32 = 8;
    pub const CAR_PREV: i32 = 9;
    pub const CAR_NEXT: i32 = 10;
    pub const LAST: i32 = 12;

    fn key(name: &str) -> KeyCombo {
        debug_assert!(scancode(name).is_some());
        KeyCombo { key: name.into(), ..Default::default() }
    }

    /// Wählt `target` in der Leiste aus, ohne über den Rand zu zählen: Klick ins Bild blendet die
    /// Leiste aus, danach öffnet der erste Tastendruck sie unsichtbar auf „Play/Pause“ (ohne die
    /// Auswahl zu bewegen). Von dort sind es nur noch wenige Schritte. Pfeil hoch/runter bewegt
    /// die Auswahl nicht; zweimal hoch blendet die Leiste auf „Play/Pause“ ein.
    /// Liefert false, wenn das ACC-Fenster nicht gefunden wurde (dann wurde nichts gedrückt).
    pub fn goto(target: i32, gap_ms: u64, free_click_y: f32) -> bool {
        if !crate::keys::click_free_area(free_click_y) {
            return false;
        }
        thread::sleep(Duration::from_millis(300.max(gap_ms)));
        let (k, n) = if target == PAUSE {
            (key("Up"), 2)
        } else if target < PAUSE {
            // +1 für den Tastendruck, der die Leiste aktiviert
            (key("Left"), PAUSE - target + 1)
        } else {
            (key("Right"), target - PAUSE + 1)
        };
        for _ in 0..n {
            k.tap(30);
            thread::sleep(Duration::from_millis(gap_ms));
        }
        true
    }

    /// Wählt `target` aus; `attempt` bestimmt den Weg: 0 = über „Play/Pause“ (schnell),
    /// 1 = alter Weg über den linken Rand, ab 2 = über den rechten Rand mit mehr Pause.
    /// Bei Weg 1 und 2 wird die Leiste vorher per Klick zurückgesetzt.
    pub fn select(target: i32, gap_ms: u64, free_click_y: f32, attempt: u32) {
        if attempt == 0 && goto(target, gap_ms, free_click_y) {
            return;
        }
        crate::keys::click_free_area(free_click_y);
        thread::sleep(Duration::from_millis(400));
        if attempt <= 1 {
            goto_edge(target, gap_ms);
        } else {
            goto_right(target, gap_ms + 40);
        }
    }

    /// Alter Weg: fährt ganz nach links an den Rand („Quit Replay“, wird nie bestätigt) und zählt
    /// von dort mit Pfeil rechts zur Zielposition. LAST + 2 Schritte reichen von jeder Position
    /// (+1 für den Tastendruck, der die Leiste aktiviert).
    pub fn goto_edge(target: i32, gap_ms: u64) {
        let right = key("Right");
        let left = key("Left");
        for _ in 0..(LAST + 2) {
            left.tap(30);
            thread::sleep(Duration::from_millis(gap_ms));
        }
        for _ in 0..target {
            right.tap(30);
            thread::sleep(Duration::from_millis(gap_ms));
        }
    }

    /// Ausweichweg über den rechten Rand (langsamer, aber robust): ganz nach rechts, dann mit
    /// Pfeil links zur Zielposition.
    pub fn goto_right(target: i32, gap_ms: u64) {
        let right = key("Right");
        let left = key("Left");
        for _ in 0..(LAST + 4) {
            right.tap(30);
            thread::sleep(Duration::from_millis(gap_ms));
        }
        for _ in 0..(LAST - target) {
            left.tap(30);
            thread::sleep(Duration::from_millis(gap_ms));
        }
    }

    /// Shift+Pfeil rechts: nächstes Auto (Shift+links: vorheriges, Shift+hoch: eigenes Auto)
    pub fn next_car(gap_ms: u64) {
        KeyCombo { shift: true, key: "Right".into(), ..Default::default() }.tap(40);
        thread::sleep(Duration::from_millis(gap_ms));
    }

    pub fn own_car(gap_ms: u64) {
        KeyCombo { shift: true, key: "Up".into(), ..Default::default() }.tap(40);
        thread::sleep(Duration::from_millis(gap_ms));
    }

    pub fn enter(gap_ms: u64) {
        key("Enter").tap(40);
        thread::sleep(Duration::from_millis(gap_ms));
    }
}

/// Fallback: Fahrzeuge mit Shift+Pfeil rechts durchschalten, bis ACC das Ziel fokussiert.
pub fn focus_by_bar(acc: &AccClient, idx: u16, is_own: bool, gap_ms: u64, c: &AtomicBool) -> Result<bool, String> {
    let matches = |f: i32| f == idx as i32 || f == idx as i32 + 1000 || f + 1000 == idx as i32;
    if matches(acc.snapshot().realtime.focused_car_index) {
        return Ok(true);
    }
    if is_own {
        // Eigenes Auto: Shift+Pfeil hoch statt durchschalten
        bar::own_car(gap_ms);
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(1000) {
            check_cancel(c)?;
            if matches(acc.snapshot().realtime.focused_car_index) {
                return Ok(true);
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    let first = acc.snapshot().realtime.focused_car_index;
    let mut seen = std::collections::HashSet::new();
    seen.insert(first);
    for i in 0..100 {
        check_cancel(c)?;
        bar::next_car(gap_ms);
        sleep_cancellable(Duration::from_millis(200), c)?;
        let f = acc.snapshot().realtime.focused_car_index;
        if matches(f) {
            return Ok(true);
        }
        if i == 2 && f == first {
            return Err("Shift+Pfeil rechts wechselt das Auto nicht – ist ACC im Vordergrund?".into());
        }
        if !seen.insert(f) {
            break; // einmal komplett durchgeschaltet
        }
    }
    Ok(false)
}

/// Fallback: „−5 Seconds“ der Replay-Leiste drücken, bis die Replay-Zeit vor `target_ms` liegt.
pub fn rewind_by_bar(acc: &AccClient, target_ms: f32, gap_ms: u64, free_click_y: f32, c: &AtomicBool) -> Result<bool, String> {
    let now = acc.snapshot().realtime.current_time_ms();
    if now <= target_ms {
        // Ziel liegt vorne (z. B. nächster Vorfall): mit „+5 Seconds“ vorspulen, den Rest läuft das Replay
        if target_ms - now > 15_000.0 {
            bar::select(bar::PLUS5, gap_ms, free_click_y, 0);
            for _ in 0..400 {
                check_cancel(c)?;
                if acc.snapshot().realtime.current_time_ms() >= target_ms - 6000.0 {
                    break;
                }
                bar::enter(gap_ms);
                sleep_cancellable(Duration::from_millis(250), c)?;
            }
            if acc.snapshot().realtime.current_time_ms() > target_ms {
                return rewind_by_bar(acc, target_ms, gap_ms, free_click_y, c);
            }
        }
        return Ok(true);
    }
    // Erst über „Play/Pause“ (schnell), danach über den linken und zuletzt den rechten Rand (robust).
    for attempt in 0..3 {
        check_cancel(c)?;
        bar::select(bar::MINUS5, gap_ms, free_click_y, attempt);
        let mut worked = false;
        for i in 0..400 {
            check_cancel(c)?;
            let before = acc.snapshot().realtime.current_time_ms();
            bar::enter(gap_ms);
            sleep_cancellable(Duration::from_millis(250), c)?;
            let now = acc.snapshot().realtime.current_time_ms();
            if now <= target_ms {
                return Ok(true);
            }
            if i == 0 && now > before - 2500.0 {
                break; // Auswahl stand nicht auf „−5 Seconds“
            }
            worked = true;
        }
        if worked {
            return Ok(false);
        }
    }
    Err("Replay-Leiste: „−5 Seconds“ hat die Zeit nicht zurückgesetzt (Auswahl falsch?)".into())
}

/// Freie Kamera (F7) von oben: F7 drücken, mit gehaltener linker Maustaste im freien Bild
/// senkrecht nach unten neigen (ACC begrenzt die Neigung selbst), mit dem Mausrad schneller stellen
/// und mit gehaltenem Pfeil runter aus dem Auto nach oben fahren.
pub fn setup_f7_camera(mouse_px: i32, yaw_px: i32, back_ms: u64, wheel: i32, free_click_y: f32) {
    keys::tap(keys::SCAN_F7);
    thread::sleep(Duration::from_millis(400));
    let old = keys::left_down_in_free_area(free_click_y);
    // Erst seitlich drehen: F7 startet im Cockpit leicht zur Seite geschaut
    if yaw_px != 0 {
        let dir = yaw_px.signum() * 25;
        for _ in 0..(yaw_px.abs() / 25).max(1) {
            keys::mouse_move(dir, 0);
            thread::sleep(Duration::from_millis(8));
        }
        thread::sleep(Duration::from_millis(60));
    }
    let steps = (mouse_px.abs() / 50).max(1);
    for _ in 0..steps {
        keys::mouse_move(0, 50);
        thread::sleep(Duration::from_millis(8));
    }
    thread::sleep(Duration::from_millis(100));
    keys::left_up_restore(old);
    thread::sleep(Duration::from_millis(200));
    if wheel != 0 {
        // Mausrad nach oben: F7-Kamera fährt schneller
        keys::wheel_in_free_area(free_click_y, wheel);
        thread::sleep(Duration::from_millis(150));
    }
    if back_ms > 0 {
        keys::key_down(keys::SCAN_DOWN);
        thread::sleep(Duration::from_millis(back_ms));
        keys::key_up(keys::SCAN_DOWN);
    }
    // Replay-Leiste, die durch die Mausbewegung erscheint, per Klick ins Bild wieder ausblenden
    thread::sleep(Duration::from_millis(150));
    keys::click_free_area(free_click_y);
}

/// Dreht das Mausrad so viele Rasten nach unten, wie `setup_f7_camera` nach oben gedreht hat.
fn restore_f7_wheel(plan: &Plan) {
    f7_wheel_back(plan.free_click_y, plan.f7_wheel);
}

/// Mausrad `notches` Rasten nach unten in der F7-Kamera. Erst ein echter Klick ins Bild (ACC sicher im
/// Vordergrund, Replay-Leiste aus). Ein Rad ohne gehaltene Taste hat ACC am Ende der Sicht vermutlich
/// ignoriert; deshalb wie beim Neigen die linke Taste im Bild halten (ohne Bewegung, die Kamera dreht
/// sich also nicht) und dabei drehen.
pub fn f7_wheel_back(free_click_y: f32, notches: i32) {
    if notches <= 0 {
        return;
    }
    keys::click_free_area(free_click_y);
    thread::sleep(Duration::from_millis(300));
    let _ = keys::left_down_in_free_area(free_click_y);
    thread::sleep(Duration::from_millis(150));
    keys::wheel(-notches);
    thread::sleep(Duration::from_millis(100));
    keys::left_up_restore(None);
    thread::sleep(Duration::from_millis(150));
}

/// Text des Hinweisfensters für die von Hand eingestellte F7-Kamera
pub const F7_PROMPT: &str = "Freie Kamera (F7) für die Sicht von oben einstellen:\n\n\
     1. In ACC F7 drücken\n\
     2. Mit gehaltener linker Maustaste nach unten schauen\n\
     3. Mit den Pfeiltasten die Höhe einstellen\n\n\
     Das Replay ist angehalten. Mit OK setzt das Tool die Aufnahme fort.";

/// Zeigt ein Hinweisfenster (über die Oberfläche) und wartet auf OK. Abbrechen beendet die Aufnahme.
fn ask_user(p: &Mutex<Progress>, c: &AtomicBool, text: &str) -> Result<(), String> {
    {
        let mut g = p.lock_ok();
        g.prompt = Some(text.to_string());
        g.prompt_answer = None;
    }
    let result = loop {
        if c.load(Ordering::SeqCst) {
            break Err("vom Benutzer abgebrochen".to_string());
        }
        let answer = p.lock_ok().prompt_answer;
        match answer {
            Some(true) => break Ok(()),
            Some(false) => break Err("vom Benutzer abgebrochen".to_string()),
            None => thread::sleep(Duration::from_millis(50)),
        }
    };
    let mut g = p.lock_ok();
    g.prompt = None;
    g.prompt_answer = None;
    result
}

/// Startet ein angehaltenes Replay nur mit Enter (keine Pfeiltasten, damit eine eingestellte
/// freie Kamera nicht verschoben wird). Der erste Tastendruck aktiviert die Leiste auf „Play“.
fn play_with_enter(acc: &AccClient, gap_ms: u64, c: &AtomicBool) -> Result<bool, String> {
    for _ in 0..3 {
        let t1 = acc.snapshot().realtime.current_time_ms();
        sleep_cancellable(Duration::from_millis(400), c)?;
        let t2 = acc.snapshot().realtime.current_time_ms();
        if t2 - t1 > 150.0 {
            return Ok(true);
        }
        bar::enter(gap_ms);
        sleep_cancellable(Duration::from_millis(300), c)?;
    }
    let t1 = acc.snapshot().realtime.current_time_ms();
    sleep_cancellable(Duration::from_millis(400), c)?;
    Ok(acc.snapshot().realtime.current_time_ms() - t1 > 150.0)
}

/// Stellt sicher, dass das Replay vorwärts läuft – sonst Play/Pause drücken.
fn ensure_playing(acc: &AccClient, key: &crate::keys::KeyCombo, use_bar: bool, gap_ms: u64, free_click_y: f32, log: &dyn Fn(String), c: &AtomicBool) -> Result<(), String> {
    for attempt in 0..2 {
        let t1 = acc.snapshot().realtime.current_time_ms();
        sleep_cancellable(Duration::from_millis(500), c)?;
        let t2 = acc.snapshot().realtime.current_time_ms();
        if t2 - t1 > 200.0 {
            return Ok(());
        }
        if !key.is_empty() {
            if attempt == 0 {
                log(format!("  Replay steht – drücke {}", key.label()));
            }
            key.tap(60);
        } else if use_bar {
            if attempt == 0 {
                log("  Replay steht – drücke Play in der Replay-Leiste".into());
            }
            // Erst über „Play/Pause“, dann über den rechten Rand
            bar::select(bar::PAUSE, gap_ms, free_click_y, attempt * 2);
            bar::enter(gap_ms);
        } else {
            log("  ⚠ Replay steht – Play/Pause-Taste festlegen oder Replay-Leiste aktivieren".into());
            return Ok(());
        }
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
    if plan.segments.is_empty() {
        return Err("Kein Ausschnitt festgelegt".into());
    }
    let preroll_ms = plan.preroll_s * 1000.0;
    for (k, s) in plan.segments.iter().enumerate() {
        log(format!(
            "{}Ausschnitt {} – {}",
            if plan.segments.len() > 1 { format!("Vorfall {}: ", k + 1) } else { String::new() },
            fmt_time(s.start_ms),
            fmt_time(s.end_ms)
        ));
    }
    log(format!("{} Sicht(en) · Gesamtlänge ca. {:.0} s{}", plan.views.len(), plan.total_len_s(), if plan.dry_run { " · PROBELAUF (keine Aufnahme)" } else { "" }));

    p.lock_ok().current = "Startcheck".into();
    log("Startcheck …".into());
    let (checks, obs_conn) = crate::preflight::run(plan, acc, true);
    for item in &checks {
        log(format!("  {} {}", item.symbol(), item.text));
    }
    if let Some(f) = crate::preflight::first_failure(&checks) {
        return Err(format!("Startcheck: {}", f.text));
    }
    let mut obs = if plan.dry_run {
        Rec { obs: None }
    } else {
        let Some(mut o) = obs_conn else { return Err("Startcheck: OBS nicht bereit".into()) };
        if !plan.obs_scene.is_empty() {
            match o.set_scene(&plan.obs_scene) {
                Ok(()) => log(format!("OBS-Szene: {}", plan.obs_scene)),
                Err(e) => return Err(format!("OBS-Szene „{}“ konnte nicht aktiviert werden: {e}", plan.obs_scene)),
            }
        }
        Rec { obs: Some(o) }
    };
    let mut speed_applied = false;
    // F7-Kamera per Mausrad schneller gestellt: nach der Sicht wieder zurückdrehen
    let mut f7_wheel_raised = false;

    if plan.focus_acc || plan.use_bar {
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
    let mut seek_base: Option<SeekBase> = None;
    let mut use_sequence = plan.keyboard_only;
    if plan.keyboard_only {
        log("Gespeichertes Replay erkannt – Steuerung über Tastatur und Replay-Leiste".into());
    }
    let mut recording = false;

    let result = (|| -> Result<String, String> {
        let total_steps = plan.segments.len() * plan.views.len();
        let mut step = 0usize;
        for (si, seg) in plan.segments.iter().enumerate() {
        let start_ms = seg.start_ms.max(0.0);
        let end_ms = seg.end_ms;
        if plan.segments.len() > 1 {
            log(format!("— Vorfall {}/{} —", si + 1, plan.segments.len()));
        }
        for view in plan.views.iter() {
            let i = step;
            step += 1;
            check_cancel(c)?;
            {
                let mut g = p.lock_ok();
                g.step = step;
                g.steps = total_steps;
                g.current = if plan.segments.len() > 1 { format!("Vorfall {} · {}", si + 1, view.label) } else { view.label.clone() };
            }
            log(format!(
                "[{}/{}] {} – {} / {}",
                step,
                total_steps,
                view.label,
                view.camera_set,
                view.camera
            ));

            // 1. Fahrzeug + Kamera setzen (mit Prüfung)
            let cam_pair = (view.camera_set.as_str(), view.camera.as_str());
            // Bei der F7-Kamera keine ACC-Kamera setzen
            let cam = if view.f7 { None } else { Some(cam_pair) };
            // Die Replay-Leiste lässt sich nur mit einer normalen Fahrzeugkamera per Tastatur bedienen
            // (F7 und Helicam fangen die Pfeiltasten ab). Daher erst mit der Verfolgerkamera
            // navigieren und die Kamera der Sicht erst kurz vor der Aufnahme setzen.
            let nav = (plan.nav_camera.0.as_str(), plan.nav_camera.1.as_str());
            let has_nav = !plan.nav_camera.1.is_empty();
            if use_sequence && has_nav {
                acc.change_focus(None, Some(nav))?;
                sleep_cancellable(Duration::from_millis(300), c)?;
            }
            let accepted = if plan.keyboard_only {
                None
            } else {
                focus_car(acc, view.car_index, cam, c)?
            };
            match accepted {
                Some(v) if v != view.car_index => log(format!("  Fokus gesetzt (ACC akzeptiert Index {v})")),
                Some(_) => {}
                None => {
                    if plan.keyboard_only && focus_by_bar(acc, view.car_index, view.is_own, plan.bar_gap_ms, c)? {
                        if has_nav {
                            acc.change_focus(None, Some(nav))?;
                        }
                    } else if plan.use_bar && !plan.keyboard_only && focus_by_bar(acc, view.car_index, view.is_own, plan.bar_gap_ms, c)? {
                        log("  Fokus über die Replay-Leiste gesetzt".into());
                        if cam.is_some() {
                            acc.change_focus(None, cam)?;
                        }
                    } else {
                        log(format!("  ⚠ ACC hat den Fokus nicht auf Index {} gewechselt", view.car_index));
                    }
                }
            }
            let car_for_replay = accepted.unwrap_or(view.car_index) as i32;

            // 2. Zurück zum Startpunkt (mit Vorlauf)
            // Vor der ersten Sicht werden die Standings (TAB) als eigener Abschnitt gezeigt
            let tab_lead_ms = if i == 0 && plan.standings_tab_s > 0.0 { plan.standings_tab_s * 1000.0 } else { 0.0 };
            // Die F7-Kamera einzurichten dauert etwas: Vorlauf entsprechend verlängern
            let f7_lead_ms = if view.f7 && !plan.f7_manual { plan.f7_back_ms as f32 + 1500.0 } else { 0.0 };
            let replay_from = (start_ms - tab_lead_ms - preroll_ms - f7_lead_ms).max(0.0);
            // Bei beschleunigter Wiedergabe Puffer, damit das Instant Replay nicht endet, bevor das Tempo zurück auf ×1 steht
            let duration = end_ms - replay_from + 1500.0 + if plan.speed_steps > 0 { 8000.0 * (1.0 + plan.speed_steps.min(7) as f32) } else { 0.0 };
            // Live (Instant Replay) wird immer neu gesprungen, sonst endet das laufende Instant Replay mittendrin.
            let base = if use_sequence {
                None
            } else {
                seek_replay(acc, replay_from, duration, car_for_replay, cam.unwrap_or(("", "")), seek_base, c)?
            };
            match base {
                Some(b) => {
                    if seek_base.is_none() && b == SeekBase::Session {
                        log("  Replay-Sprung über Session-Zeit".into());
                    }
                    seek_base = Some(b);
                    // Fokus/Kamera nach dem Sprung erneut setzen (ACC setzt beim Instant Replay teils zurück)
                    sleep_cancellable(Duration::from_millis(200), c)?;
                    acc.change_focus(Some(car_for_replay as u16), cam)?;
                }
                None => {
                    if !use_sequence {
                        log("  ACC nimmt den Replay-Sprung nicht an – nutze die Replay-Leiste (−5 Seconds)".into());
                        use_sequence = true;
                    }
                    if !plan.use_bar {
                        return Err(format!(
                            "ACC ist nicht zum Startpunkt {} zurückgesprungen. Replay-Leiste unter ⚙ Einstellungen aktivieren.",
                            fmt_time(replay_from)
                        ));
                    }
                    if acc.snapshot().realtime.current_time_ms() > replay_from + 1000.0 {
                        // Zurückspulen im angehaltenen Replay: sonst läuft es (bei Blauer Flagge mit
                        // erhöhtem Tempo) weiter und braucht viel mehr „−5 Seconds“. Fortgesetzt wird danach.
                        if !pause_replay(acc, &plan.key_play_pause, plan.use_bar, plan.bar_gap_ms, plan.free_click_y, c)? {
                            log("  ⚠ Replay ließ sich vor dem Zurückspulen nicht anhalten".into());
                        }
                    }
                    if !rewind_by_bar(acc, replay_from, plan.bar_gap_ms, plan.free_click_y, c)? {
                        return Err(format!("ACC ist nicht zum Startpunkt {} zurückgesprungen", fmt_time(replay_from)));
                    }
                    // Navigationskamera wieder setzen (Leiste kann sie verändern)
                    if has_nav {
                        acc.change_focus(None, Some(nav))?;
                    }
                }
            }
            if view.f7 && plan.f7_manual {
                // Replay anhalten, Benutzer stellt die freie Kamera selbst ein, danach weiter
                if !pause_replay(acc, &plan.key_play_pause, plan.use_bar, plan.bar_gap_ms, plan.free_click_y, c)? {
                    log("  ⚠ Replay ließ sich nicht anhalten".into());
                }
                log("  Warte auf das Einstellen der freien Kamera (F7) …".into());
                ask_user(
                    p,
                    c,
                    F7_PROMPT,
                )?;
                keys::focus_acc();
                sleep_cancellable(Duration::from_millis(400), c)?;
                if !play_with_enter(acc, plan.bar_gap_ms, c)? {
                    log("  ⚠ Replay läuft nach dem Einstellen nicht weiter".into());
                }
                keys::click_free_area(plan.free_click_y);
                sleep_cancellable(Duration::from_millis(300), c)?;
            } else {
                ensure_playing(acc, &plan.key_play_pause, plan.use_bar, plan.bar_gap_ms, plan.free_click_y, log, c)?;
                if plan.speed_steps > 0 && !speed_applied {
                    // Blaue Flagge: Wiedergabe beschleunigen (Guideline erlaubt das hier).
                    // Gespeichertes Replay: einmal für alle Sichten; Live: pro Sicht, danach sofort zurück auf ×1.
                    keys::focus_acc();
                    let mut rate = 0.0;
                    for attempt in 0..3 {
                        if attempt > 0 {
                            log("  Tempo nicht übernommen – erneut über den Rand der Leiste".into());
                        }
                        change_speed(plan.speed_steps.min(7), true, plan.bar_gap_ms, plan.free_click_y, attempt);
                        speed_applied = true;
                        let t1 = acc.snapshot().realtime.current_time_ms();
                        sleep_cancellable(Duration::from_millis(1000), c)?;
                        rate = (acc.snapshot().realtime.current_time_ms() - t1) / 1000.0;
                        if rate > 1.4 {
                            break;
                        }
                    }
                    log(format!("  Wiedergabe-Tempo ca. ×{rate:.1}"));
                    if !use_sequence && !view.f7 {
                        keys::click_free_area(plan.free_click_y);
                        sleep_cancellable(Duration::from_millis(300), c)?;
                    }
                }
                if use_sequence || view.f7 {
                    // Nach Bedienung der Leiste: sofort ins Bild klicken, damit die Leiste die Tastatur abgibt
                    keys::click_free_area(plan.free_click_y);
                    sleep_cancellable(Duration::from_millis(300), c)?;
                }
                if view.f7 {
                    setup_f7_camera(plan.f7_mouse_px, plan.f7_yaw_px, plan.f7_back_ms, plan.f7_wheel, plan.free_click_y);
                    f7_wheel_raised = plan.f7_wheel > 0;
                    log("  F7-Kamera von oben eingerichtet".into());
                } else if use_sequence && cam.is_some() {
                    // Jetzt erst die Kamera der Sicht setzen (z. B. Helicam, Cockpit)
                    acc.change_focus(None, cam)?;
                    sleep_cancellable(Duration::from_millis(200), c)?;
                }
            }

            let mut just_started = false;
            if tab_lead_ms > 0.0 {
                // Standings-Abschnitt: Aufnahme beginnt TAB-Dauer vor dem Ausschnitt
                let tab_start = start_ms - tab_lead_ms;
                if !wait_replay_time(acc, tab_start, Duration::from_secs_f32(plan.preroll_s + 6.0), c)? {
                    log("  ⚠ Startpunkt nicht erreicht – Replay läuft nicht weiter?".into());
                }
                obs.start_record()?;
                recording = true;
                just_started = true;
                log(format!("  {} – Standings (TAB) für {:.1} s", if plan.dry_run { "PROBE: Start (ohne Aufnahme)" } else { "REC: OBS-Aufnahme gestartet" }, plan.standings_tab_s));
                // Replay-Leiste per Klick ins freie Bild ausblenden, sonst landet TAB in der Leiste statt im Spiel
                // (nur nötig, wenn die Leiste per Tastatur bedient wurde)
                if use_sequence || plan.use_bar {
                    if !keys::click_free_area(plan.free_click_y) {
                        log("  ⚠ ACC-Fenster für den Klick ins Bild nicht gefunden".into());
                    }
                    sleep_cancellable(Duration::from_millis(400), c)?;
                }
                if plan.standings_toggle {
                    keys::tap(keys::SCAN_TAB);
                } else {
                    keys::key_down(keys::SCAN_TAB);
                }
                // Ergebnis erst nach dem Loslassen auswerten: bei Abbruch darf TAB nicht gedrückt bleiben
                let shown = wait_replay_time(acc, start_ms, Duration::from_secs_f32(plan.standings_tab_s + 3.0), c);
                if plan.standings_toggle {
                    keys::tap(keys::SCAN_TAB);
                } else {
                    keys::key_up(keys::SCAN_TAB);
                }
                let shown = shown?;
                if !shown {
                    log("  ⚠ Replay-Zeit lief während der Standings nicht weiter".into());
                }
            }

            let synced = wait_replay_time(acc, start_ms, Duration::from_secs_f32(plan.preroll_s + 6.0), c)?;
            if !synced {
                log("  ⚠ Startpunkt nicht erreicht – Replay läuft nicht weiter?".into());
            }

            // Aufnahme starten bzw. fortsetzen
            if just_started {
                // läuft bereits seit den Standings
            } else if !recording {
                obs.start_record()?;
                recording = true;
                log(if plan.dry_run { "  PROBE: Start (ohne Aufnahme)".into() } else { "  REC: OBS-Aufnahme gestartet".into() });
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
            let last = step == total_steps;
            // Live-Replay mit Tempo: vor dem Ende des Instant Replays zurück auf ×1, sonst geht das Replay kaputt.
            // Dabei darf nichts davon ins Video: auch nach der letzten Sicht erst pausieren (Stoppen geht auch pausiert).
            let reset_now = speed_applied && !use_sequence;
            if (!last || reset_now) && can_pause {
                if let Err(e) = obs.pause_record() {
                    log(format!(
                        "  ⚠ Pausieren nicht möglich ({e}) – Sichtwechsel wird mit aufgenommen"
                    ));
                    can_pause = false;
                }
            }
            if f7_wheel_raised && !last {
                // Noch in der F7-Kamera: Kameratempo zurückdrehen (nach der letzten Sicht erst nach dem Stoppen)
                restore_f7_wheel(plan);
                f7_wheel_raised = false;
                log("  F7-Kameratempo zurückgestellt".into());
            }
            if reset_now {
                reset_speed(acc, plan);
                speed_applied = false;
                log("  Wiedergabe-Tempo zurück auf ×1".into());
            }
        }
        }
        thread::sleep(Duration::from_millis(300));
        let mut path = obs.stop_record()?;
        recording = false;
        if plan.dry_run {
            log("Probelauf beendet – es wurde nichts aufgenommen".into());
            return Ok(String::new());
        }
        log("OBS-Aufnahme beendet".into());
        if let (Some(stem), false) = (&plan.rename_stem, path.is_empty()) {
            match rename_recording(&path, plan.rename_folder.as_deref(), stem) {
                Ok(newp) => {
                    let np = std::path::Path::new(&newp);
                    let name = |p: Option<&std::path::Path>| p.and_then(|p| p.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    let moved = np.parent() != std::path::Path::new(&path).parent();
                    log(format!("Datei umbenannt: {}{}", if moved { format!("{}\\", name(np.parent())) } else { String::new() }, name(Some(np))));
                    path = newp;
                }
                Err(e) => log(format!("⚠ Umbenennen nicht möglich ({e}) – Datei bleibt unter dem OBS-Namen")),
            }
        }
        Ok(path)
    })();

    if result.is_err() && recording {
        // Bei Fehler/Abbruch Aufnahme sauber beenden
        let _ = obs.resume_record();
        match obs.stop_record() {
            Ok(path) if !plan.dry_run => log(format!("OBS-Aufnahme beendet (unvollständig): {path}")),
            Ok(_) => {}
            Err(e) => log(format!("⚠ OBS-Aufnahme konnte nicht beendet werden ({e}) – bitte in OBS stoppen")),
        }
    }
    // Replay nach der Aufnahme anhalten (gespeichertes Replay über Tastatur/Leiste;
    // in einer Live-Session endet das Instant Replay von selbst)
    if f7_wheel_raised {
        // F7-Kameratempo zurück, solange die F7-Kamera noch aktiv ist (vor dem Kamerawechsel für die Leiste),
        // damit der nächste Report aus demselben Replay wieder mit dem alten Tempo startet
        restore_f7_wheel(plan);
        log("F7-Kameratempo zurückgestellt".into());
    }
    if speed_applied {
        // Tempo muss vor dem Verlassen des Replays wieder auf ×1 stehen
        reset_speed(acc, plan);
        log("Wiedergabe-Tempo zurück auf ×1".into());
    }
    if use_sequence {
        let no_cancel = AtomicBool::new(false);
        // Vor dem Anhalten zurück auf die Verfolgerkamera, sonst greifen die Pfeiltasten nicht in der Leiste
        if !plan.nav_camera.1.is_empty() {
            let _ = acc.change_focus(None, Some((plan.nav_camera.0.as_str(), plan.nav_camera.1.as_str())));
            thread::sleep(Duration::from_millis(400));
        }
        match pause_replay(acc, &plan.key_play_pause, plan.use_bar, plan.bar_gap_ms, plan.free_click_y, &no_cancel) {
            Ok(true) => log("Replay angehalten".into()),
            Ok(false) => log("⚠ Replay konnte nicht angehalten werden".into()),
            Err(e) => log(format!("⚠ Replay anhalten: {e}")),
        }
    }
    result
}

/// Hält das Replay an (Play/Pause-Taste oder „Pause“ in der Replay-Leiste) und prüft, ob die Zeit steht.
pub fn pause_replay(
    acc: &AccClient,
    key: &crate::keys::KeyCombo,
    use_bar: bool,
    gap_ms: u64,
    free_click_y: f32,
    c: &AtomicBool,
) -> Result<bool, String> {
    let running = |c: &AtomicBool| -> Result<bool, String> {
        let t1 = acc.snapshot().realtime.current_time_ms();
        sleep_cancellable(Duration::from_millis(400), c)?;
        let t2 = acc.snapshot().realtime.current_time_ms();
        Ok((t2 - t1).abs() > 100.0)
    };
    for attempt in 0..3 {
        if !running(c)? {
            return Ok(true);
        }
        if !key.is_empty() && attempt == 0 {
            key.tap(60);
        } else if use_bar {
            bar::select(bar::PAUSE, gap_ms, free_click_y, attempt);
            bar::enter(gap_ms);
            // Leiste wieder ausblenden
            crate::keys::click_free_area(free_click_y);
        } else {
            return Ok(false);
        }
        sleep_cancellable(Duration::from_millis(300), c)?;
    }
    Ok(!running(c)?)
}

pub fn fmt_time(ms: f32) -> String {
    // Erst auf Zehntelsekunden runden, damit z. B. 59,96 s nicht als „00:60.0“ erscheint
    let tenths = (ms.max(0.0) / 100.0).round() as u64;
    let h = tenths / 36_000;
    let m = (tenths / 600) % 60;
    let s = (tenths % 600) as f32 / 10.0;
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
            let mut focused: i32 = 0;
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
                        50 if buf[5] == 1 => {
                            focused = u16::from_le_bytes([buf[6], buf[7]]) as i32;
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
                    p.extend_from_slice(&focused.to_le_bytes());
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
                        log.lock_ok().push(format!("{:.1} {kind}", 0.0));
                        let data = match kind.as_str() {
                            "GetRecordStatus" => serde_json::json!({"outputActive": active, "outputPaused": false}),
                            "StartRecord" => { active = true; serde_json::json!({}) }
                            "StopRecord" => { active = false; serde_json::json!({"outputPath": "C:/Videos/test.mkv"}) }
                            "GetSceneList" => serde_json::json!({"scenes": [{"sceneName": "Reports"}], "currentProgramSceneName": "Reports"}),
                            "GetRecordDirectory" => serde_json::json!({"recordDirectory": std::env::temp_dir().to_string_lossy()}),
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
                is_own: false,
                f7: false,
            })
            .collect();
        let plan = Plan {
            segments: vec![Segment { start_ms: incident - 600.0, end_ms: incident + 600.0, label: String::new() }],
            views,
            preroll_s: 1.0,
            pause_between_views: true,
            standings_tab_s: 0.5,
            speed_steps: 0,
            dry_run: false,
            rename_stem: None,
            rename_folder: None,
            obs_scene: String::new(),
            standings_toggle: false,
            free_click_y: 0.35,
            f7_mouse_px: 3000,
            f7_yaw_px: 0,
            f7_back_ms: 1500,
            f7_wheel: 0,
            f7_manual: false,
            nav_camera: (String::new(), String::new()),
            focus_acc: false,
            hud_page: None,
            obs_host: "127.0.0.1".into(),
            obs_port,
            obs_password: String::new(),
            key_play_pause: Default::default(),
            use_bar: false,
            bar_gap_ms: 80,
            keyboard_only: false,
        };
        let job = Job::start(plan, acc.clone());
        let t = Instant::now();
        while job.progress.lock_ok().running {
            assert!(t.elapsed() < Duration::from_secs(20), "Timeout");
            thread::sleep(Duration::from_millis(50));
        }
        let g = job.progress.lock_ok();
        for l in &g.log {
            println!("{l}");
        }
        assert_eq!(g.output_path.as_deref(), Some("C:/Videos/test.mkv"));
        assert!(!g.log.iter().any(|l| l.contains("⚠")), "Synchronisation fehlgeschlagen");
        let calls: Vec<String> = obs_calls.lock_ok().iter().map(|c| c[4..].to_string()).collect();
        assert_eq!(calls, ["GetRecordStatus", "GetSceneList", "GetRecordDirectory", "StartRecord", "PauseRecord", "ResumeRecord", "StopRecord"]);
        assert!(g.log.iter().any(|l| l.contains("✔ OBS verbunden")));
        println!("Dauer: {:.1} s", t.elapsed().as_secs_f32());
    }

    #[test]
    fn multi_dry_run() {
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
                is_own: false,
                f7: false,
            })
            .collect();
        let plan = Plan {
            segments: vec![
                Segment { start_ms: incident - 600.0, end_ms: incident + 600.0, label: String::new() },
                Segment { start_ms: incident + 6000.0, end_ms: incident + 7000.0, label: String::new() },
            ],
            views,
            preroll_s: 1.0,
            pause_between_views: true,
            standings_tab_s: 0.5,
            speed_steps: 0,
            dry_run: true,
            rename_stem: None,
            rename_folder: None,
            obs_scene: String::new(),
            standings_toggle: false,
            free_click_y: 0.35,
            f7_mouse_px: 3000,
            f7_yaw_px: 0,
            f7_back_ms: 1500,
            f7_wheel: 0,
            f7_manual: false,
            nav_camera: (String::new(), String::new()),
            focus_acc: false,
            hud_page: None,
            obs_host: "127.0.0.1".into(),
            obs_port,
            obs_password: String::new(),
            key_play_pause: Default::default(),
            use_bar: false,
            bar_gap_ms: 80,
            keyboard_only: false,
        };
        let job = Job::start(plan, acc.clone());
        let t = Instant::now();
        while job.progress.lock_ok().running {
            assert!(t.elapsed() < Duration::from_secs(40), "Timeout");
            thread::sleep(Duration::from_millis(50));
        }
        let g = job.progress.lock_ok();
        for l in &g.log {
            println!("{l}");
        }
        assert_eq!(g.output_path.as_deref(), Some(""));
        assert_eq!(g.steps, 4);
        assert!(g.log.iter().any(|l| l.contains("Probelauf fertig")));
        assert!(!g.log.iter().any(|l| l.contains("⚠")), "Synchronisation fehlgeschlagen");
        let calls: Vec<String> = obs_calls.lock_ok().iter().map(|c| c[4..].to_string()).collect();
        assert!(calls.is_empty(), "Probelauf darf OBS nicht ansprechen: {calls:?}");
        println!("Dauer: {:.1} s", t.elapsed().as_secs_f32());
    }

    #[test]
    fn time_format_rounds_correctly() {
        assert_eq!(fmt_time(59_960.0), "01:00.0");
        assert_eq!(fmt_time(845_900.0), "14:05.9");
        assert_eq!(fmt_time(3_599_990.0), "1:00:00.0");
        assert_eq!(fmt_time(-5.0), "00:00.0");
    }

    #[test]
    fn rename_file() {
        let dir = std::env::temp_dir().join(format!("lfmrr_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("2026-12-05 20-00-00.mkv");
        std::fs::write(&src, b"x").unwrap();
        let out = super::rename_recording(src.to_str().unwrap(), None, "Report_1_S1_Nr44-Test_07-18").unwrap();
        assert!(out.ends_with("Report_1_S1_Nr44-Test_07-18.mkv"));
        std::fs::write(&src, b"y").unwrap();
        let out2 = super::rename_recording(src.to_str().unwrap(), None, "Report_1_S1_Nr44-Test_07-18").unwrap();
        assert!(out2.ends_with("Report_1_S1_Nr44-Test_07-18_2.mkv"));
        // in den Event-Ordner, ohne die vorhandene Datei zu überschreiben
        std::fs::write(&src, b"z").unwrap();
        let out3 = super::rename_recording(src.to_str().unwrap(), Some("2026-12-07_Event"), "Report_1_S1_Nr44-Test_07-18").unwrap();
        assert_eq!(std::path::Path::new(&out3), dir.join("2026-12-07_Event").join("Report_1_S1_Nr44-Test_07-18.mkv"));
        std::fs::write(&src, b"w").unwrap();
        let out4 = super::rename_recording(src.to_str().unwrap(), Some("2026-12-07_Event"), "Report_1_S1_Nr44-Test_07-18").unwrap();
        assert!(out4.ends_with("Report_1_S1_Nr44-Test_07-18_2.mkv"));
        assert_eq!(std::fs::read(&out3).unwrap(), b"z");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
