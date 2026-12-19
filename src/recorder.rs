//! Sequence control: play the replay in ACC, switch views and control OBS.
pub mod jump;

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
    /// Own car (ACC: Shift+arrow up jumps straight to it)
    pub is_own: bool,
    /// Free camera (F7) from above instead of an ACC camera
    pub f7: bool,
}

/// A clip to record (replay time in ms)
#[derive(Clone, Debug)]
pub struct Segment {
    pub start_ms: f32,
    pub end_ms: f32,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct Plan {
    /// Clips: one for a single incident, several for behaviour cases, one lap for a blue flag
    pub segments: Vec<Segment>,
    pub views: Vec<View>,
    /// Playback speed: how often to press "Speed >" in the replay bar (+×1 each, 0 = ×1, max. 7 = ×8; blue flag only)
    pub speed_steps: u32,
    /// Dry run: go through everything but record nothing
    pub dry_run: bool,
    /// New file name (without extension) for the finished recording
    pub rename_stem: Option<String>,
    /// Subfolder in the recording folder (per event) that the file is moved into
    pub rename_folder: Option<String>,
    /// OBS scene activated before recording (empty = don't change)
    pub obs_scene: String,
    /// Pre-roll: the replay starts this much earlier so ACC can load (not recorded)
    pub preroll_s: f32,
    pub pause_between_views: bool,
    pub standings_tab_s: f32,
    /// TAB toggles the standings (on/off) instead of only while held
    pub standings_toggle: bool,
    /// Height of the click into the free picture area (share of the window height from the top)
    pub free_click_y: f32,
    /// F7 camera: mouse movement down (px) and how long "back" (arrow down) is held
    pub f7_mouse_px: i32,
    /// Sideways rotation before tilting (px, positive = right)
    pub f7_yaw_px: i32,
    pub f7_back_ms: u64,
    /// Mouse wheel notches up before moving up (makes the F7 camera faster)
    pub f7_wheel: i32,
    /// Don't set up the F7 camera automatically, show a prompt window instead
    pub f7_manual: bool,
    /// Camera used while operating the replay bar (chase camera)
    pub nav_camera: (String, String),
    pub focus_acc: bool,
    pub hud_page: Option<String>,
    pub obs_host: String,
    pub obs_port: u16,
    pub obs_password: String,
    pub key_play_pause: crate::keys::KeyCombo,
    /// Fallback via the ACC replay bar (arrow keys + Enter)
    pub use_bar: bool,
    pub bar_gap_ms: u64,
    /// Keyboard only (saved replay: ACC does not accept focus/jump commands)
    pub keyboard_only: bool,
}

impl Plan {
    /// Length of all clips of one view (replay time, s)
    pub fn segments_len_s(&self) -> f32 {
        self.segments.iter().map(|s| (s.end_ms - s.start_ms) / 1000.0).sum()
    }
    pub fn total_len_s(&self) -> f32 {
        self.segments_len_s() * self.views.len() as f32 + self.standings_tab_s
    }
}

/// OBS control that does nothing in a dry run.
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

/// Renames the finished recording and moves it into a subfolder if needed
/// (OBS may only release the file shortly after stopping). Existing files are never overwritten.
fn rename_recording(path: &str, folder: Option<&str>, stem: &str) -> Result<String, String> {
    let src = std::path::Path::new(path);
    let base = src.parent().ok_or("no folder")?;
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

/// Speed back to ×1: chase camera first (otherwise the arrow keys go to F7/Helicam), then "Speed <".
fn reset_speed(acc: &AccClient, plan: &Plan) {
    keys::focus_acc();
    if !plan.nav_camera.1.is_empty() {
        let _ = acc.change_focus(None, Some((plan.nav_camera.0.as_str(), plan.nav_camera.1.as_str())));
        thread::sleep(Duration::from_millis(400));
    }
    // ACC also has steps below ×1 (×0.5 … ×0.125); pressing blindly several times ends up there.
    // So press "Speed <" one at a time and measure the speed from the replay time after each press
    // until it is at ×1. If the first press changes nothing, the selection was wrong: try another way to the bar.
    let gap = plan.bar_gap_ms;
    let y = plan.free_click_y;
    for attempt in 0..3 {
        let mut rate = replay_rate(acc);
        if rate < 0.05 {
            // Replay is paused, speed can't be measured: step back exactly as often as it was raised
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
            // The measurement fluctuates a bit: at high speed at least 0.5 difference, below that 30 %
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
        // Overshot: the next pass corrects in the other direction
    }
}

/// Playback speed from the replay time (0 = paused, 1 = normal)
fn replay_rate(acc: &AccClient) -> f32 {
    let t1 = acc.snapshot().realtime.current_time_ms();
    thread::sleep(Duration::from_millis(800));
    (acc.snapshot().realtime.current_time_ms() - t1) / 800.0
}

/// Sets the playback speed via the replay bar ("Speed >" or "Speed <" n times).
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
    pub(crate) start_notice: Option<Instant>,
    pub running: bool,
    pub current: String,
    pub step: usize,
    pub steps: usize,
    pub log: Vec<String>,
    pub output_path: Option<String>,
    /// Prompt window whose confirmation the sequence is waiting for
    pub prompt: Option<String>,
    /// Answer from the prompt window: Some(true) = OK, Some(false) = cancel
    pub prompt_answer: Option<bool>,
    /// Dry run (no file)
    pub dry_run: bool,
    /// Reason for aborting (for the overlay)
    pub error: Option<String>,
}

impl Progress {
    pub fn show_start_notice(&self, now: Instant) -> bool {
        self.running && !self.dry_run && self.prompt.is_none()
            && self.start_notice.is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(4))
    }
}

pub struct Job {
    pub progress: Arc<Mutex<Progress>>,
    pub cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn start(plan: Plan, acc: Arc<AccClient>) -> Job {
        let progress = Arc::new(Mutex::new(Progress {
            running: true,
            start_notice: (!plan.dry_run).then(Instant::now),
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
            // A crash in the sequence must not leave the UI stuck on "running"
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&plan, &acc, &p, &c, &log)))
                .unwrap_or_else(|e| {
                    let msg = e
                        .downcast_ref::<&str>()
                        .map(|s| s.to_string())
                        .or_else(|| e.downcast_ref::<String>().cloned())
                        .unwrap_or_else(|| "unknown error".into());
                    log(format!("✖ Internal error in the sequence: {msg}"));
                    recover_after_panic(&plan, &log);
                    Err("internal error".into())
                });
            match result {
                Ok(path) => {
                    if plan.dry_run {
                        log("✔ Dry run complete".into());
                    } else {
                        log(format!("✔ Done. File: {}", if path.is_empty() { "(see OBS)" } else { &path }));
                    }
                    p.lock_ok().output_path = Some(path);
                }
                Err(e) => {
                    log(format!("✖ Aborted: {e}"));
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

/// Clean up after a crash in the sequence: release held keys and stop a running
/// OBS recording (before the start we checked that OBS was not recording – so it is ours).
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
                    Ok(path) => log(format!("OBS recording stopped (incomplete): {path}")),
                    Err(e) => log(format!("⚠ Could not stop the OBS recording: {e} – please stop it in OBS")),
                }
            }
        }
        Err(e) => log(format!("⚠ OBS not reachable ({e}) – stop the recording in OBS if needed")),
    }
}

fn check_cancel(c: &AtomicBool) -> Result<(), String> {
    if c.load(Ordering::SeqCst) {
        Err("cancelled by the user".into())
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

/// Sets focus and camera and checks whether ACC really switched the focus.
/// In saved replays ACC reports cars as 1000 + index – so both forms are tried.
/// Returns the index that ACC accepted.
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
    // Set the camera anyway
    if camera.is_some() {
        acc.change_focus(None, camera)?;
    }
    Ok(None)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeekBase {
    /// Start time in replay time
    Replay,
    /// Start time in session time (this is how the Kunos SDK calculates)
    Session,
}

/// Requests an instant replay from `target_ms` (replay time) and checks whether ACC jumps back.
/// Tries both time bases; `preferred` is tried first.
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
                    continue; // same time base, already tried
                }
                target_ms + (rt.session_time_ms - rt.replay_session_time_ms)
            }
        };
        acc.instant_replay(start.max(0.0), duration_ms, car_index, camera.0, camera.1)?;
        // Success: the replay time jumps clearly back close to the target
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

/// Controls the ACC replay bar via arrow keys + Enter (position counted from the left edge).
/// Order of the buttons (from the left): Quit, Reverse, HUD, Results, −5 s, Pause, +5 s,
/// Speed <, Speed >, Car <, Car >, camera up, camera down.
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

    /// Selects `target` in the bar without counting from the edge: a click into the picture hides the
    /// bar, then the first key press opens it invisibly on "Play/Pause" (without moving the
    /// selection). From there it is only a few steps. Arrow up/down does not move the
    /// selection; pressing up twice shows the bar on "Play/Pause".
    /// Returns false if the ACC window was not found (then nothing was pressed).
    pub fn goto(target: i32, gap_ms: u64, free_click_y: f32) -> bool {
        if !crate::keys::click_free_area(free_click_y) {
            return false;
        }
        thread::sleep(Duration::from_millis(300.max(gap_ms)));
        let (k, n) = if target == PAUSE {
            (key("Up"), 2)
        } else if target < PAUSE {
            // +1 for the key press that activates the bar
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

    /// Selects `target`; `attempt` picks the route: 0 = via "Play/Pause" (fast),
    /// 1 = old route via the left edge, 2+ = via the right edge with a longer pause.
    /// For routes 1 and 2 the bar is reset with a click first.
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

    /// Old route: moves all the way to the left edge ("Quit Replay", never confirmed) and counts
    /// from there with arrow right to the target position. LAST + 2 steps are enough from any position
    /// (+1 for the key press that activates the bar).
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

    /// Fallback route via the right edge (slower but robust): all the way to the right, then with
    /// arrow left to the target position.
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

    /// Shift+arrow right: next car (Shift+left: previous, Shift+up: own car)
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

/// Fallback: cycle through the cars with Shift+arrow right until ACC focuses the target.
pub fn focus_by_bar(acc: &AccClient, idx: u16, is_own: bool, gap_ms: u64, c: &AtomicBool) -> Result<bool, String> {
    focus_by_bar_checked(acc, idx, is_own, gap_ms, c, || check_cancel(c))
}

fn focus_by_bar_checked(acc: &AccClient, idx: u16, is_own: bool, gap_ms: u64, c: &AtomicBool, check: impl Fn() -> Result<(), String>) -> Result<bool, String> {
    let matches = |f: i32| jump::focused(f, idx);
    if matches(acc.snapshot().realtime.focused_car_index) {
        return Ok(true);
    }
    if is_own {
        // Own car: Shift+arrow up instead of cycling
        check()?;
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
        check()?;
        bar::next_car(gap_ms);
        sleep_cancellable(Duration::from_millis(200), c)?;
        let f = acc.snapshot().realtime.focused_car_index;
        if matches(f) {
            return Ok(true);
        }
        if i == 2 && f == first {
            return Err("Shift+arrow right does not switch the car – is ACC in the foreground?".into());
        }
        if !seen.insert(f) {
            break; // cycled through all cars once
        }
    }
    Ok(false)
}

/// Fallback: press "−5 Seconds" in the replay bar until the replay time is before `target_ms`.
pub fn rewind_by_bar(acc: &AccClient, target_ms: f32, gap_ms: u64, free_click_y: f32, c: &AtomicBool) -> Result<bool, String> {
    let now = acc.snapshot().realtime.current_time_ms();
    if now <= target_ms {
        // Target is ahead (e.g. the next incident): fast-forward with "+5 Seconds", the replay plays the rest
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
    // First via "Play/Pause" (fast), then via the left and finally the right edge (robust).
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
                break; // selection was not on "−5 Seconds"
            }
            worked = true;
        }
        if worked {
            return Ok(false);
        }
    }
    Err("Replay bar: \"−5 Seconds\" did not move the time back (wrong selection?)".into())
}

/// Free camera (F7) from above: press F7, tilt straight down while holding the left mouse button in the
/// free picture area (ACC limits the tilt itself), speed it up with the mouse wheel
/// and move up out of the car by holding arrow down.
pub fn setup_f7_camera(mouse_px: i32, yaw_px: i32, back_ms: u64, wheel: i32, free_click_y: f32) {
    keys::tap(keys::SCAN_F7);
    thread::sleep(Duration::from_millis(400));
    let old = keys::left_down_in_free_area(free_click_y);
    // Rotate sideways first: F7 starts in the cockpit looking slightly to the side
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
        // Mouse wheel up: the F7 camera moves faster
        keys::wheel_in_free_area(free_click_y, wheel);
        thread::sleep(Duration::from_millis(150));
    }
    if back_ms > 0 {
        keys::key_down(keys::SCAN_DOWN);
        thread::sleep(Duration::from_millis(back_ms));
        keys::key_up(keys::SCAN_DOWN);
    }
    // Hide the replay bar that appears due to the mouse movement with a click into the picture
    thread::sleep(Duration::from_millis(150));
    keys::click_free_area(free_click_y);
}

/// Turns the mouse wheel down by as many notches as `setup_f7_camera` turned it up.
fn restore_f7_wheel(plan: &Plan) {
    f7_wheel_back(plan.free_click_y, plan.f7_wheel);
}

/// Mouse wheel `notches` notches down in the F7 camera. First a real click into the picture (ACC surely in the
/// foreground, replay bar hidden). ACC probably ignored a wheel without a held button at the end of the view;
/// so, as when tilting, hold the left button in the picture (without moving, so the camera does not
/// rotate) and turn the wheel meanwhile.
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

/// Text of the prompt window for the manually adjusted F7 camera
pub const F7_PROMPT: &str = "Set up the free camera (F7) for the top view:\n\n\
     1. Press F7 in ACC\n\
     2. Hold the left mouse button and look down\n\
     3. Set the height with the arrow keys\n\n\
     The replay is paused. Press OK and the tool continues the recording.";

/// Shows a prompt window (via the UI) and waits for OK. Cancel ends the recording.
fn ask_user(p: &Mutex<Progress>, c: &AtomicBool, text: &str) -> Result<(), String> {
    {
        let mut g = p.lock_ok();
        g.prompt = Some(text.to_string());
        g.prompt_answer = None;
    }
    let result = loop {
        if c.load(Ordering::SeqCst) {
            break Err("cancelled by the user".to_string());
        }
        let answer = p.lock_ok().prompt_answer;
        match answer {
            Some(true) => break Ok(()),
            Some(false) => break Err("cancelled by the user".to_string()),
            None => thread::sleep(Duration::from_millis(50)),
        }
    };
    let mut g = p.lock_ok();
    g.prompt = None;
    g.prompt_answer = None;
    result
}

/// Starts a paused replay with Enter only (no arrow keys, so an adjusted free camera
/// is not moved). The first key press activates the bar on "Play".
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

/// Makes sure the replay is playing forward – otherwise press Play/Pause.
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
                log(format!("  Replay is paused – pressing {}", key.label()));
            }
            key.tap(60);
        } else if use_bar {
            if attempt == 0 {
                log("  Replay is paused – pressing Play in the replay bar".into());
            }
            // First via "Play/Pause", then via the right edge
            bar::select(bar::PAUSE, gap_ms, free_click_y, attempt * 2);
            bar::enter(gap_ms);
        } else {
            log("  ⚠ Replay is paused – set a Play/Pause key or enable the replay bar".into());
            return Ok(());
        }
    }
    Ok(())
}

/// Waits until ACC has started the new replay (replay time jumps before `before_ms`).
fn wait_rewind(acc: &AccClient, before_ms: f32, timeout: Duration, c: &AtomicBool) -> Result<bool, String> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        check_cancel(c)?;
        let rt = acc.snapshot().realtime;
        if rt.replay_playing && rt.current_time_ms() < before_ms {
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(10));
    }
    Ok(false)
}

/// No wall-clock substitute: a paused replay would produce a still image.
fn wait_replay_time(
    acc: &AccClient,
    target_ms: f32,
    timeout: Duration,
    c: &AtomicBool,
) -> Result<(), String> {
    wait_with_recovery(acc,target_ms,timeout,c,None)
}

fn wait_with_recovery(
    acc: &AccClient,
    target_ms: f32,
    timeout: Duration,
    c: &AtomicBool,
    mut recover: Option<&mut dyn FnMut(f32) -> Result<(), String>>,
) -> Result<(), String> {
    let mut deadline = Instant::now()+timeout;
    let start = Instant::now();
    let mut last_motion = start;
    let initial = acc.snapshot().realtime;
    let mut last = initial.current_time_ms();
    loop {
        check_cancel(c)?;
        let rt = acc.snapshot().realtime;
        if !rt.replay_playing || rt.file_duration_ms != initial.file_duration_ms {
            return Err("Replay ended or changed during recording".into());
        }
        let now = rt.current_time_ms();
        if now >= target_ms {
            return Ok(());
        }
        if now > last + 10. {
            last = now;
            last_motion = Instant::now();
        }
        if last_motion.elapsed() >= Duration::from_millis(1200) {
            if let Some(resume) = recover.take() {
                let before = Instant::now();
                resume(now)?;
                last_motion = Instant::now();
                deadline += before.elapsed();
                continue;
            }
            return Err(format!("Replay stalled at {} before {}. Check ACC playback and Play/Pause settings.", fmt_time(now), fmt_time(target_ms)));
        }
        if Instant::now() >= deadline {
            return Err(format!("Replay only reached {} before timeout. Target {}.",fmt_time(now),fmt_time(target_ms)));
        }
        sleep_cancellable(Duration::from_millis(20), c)?;
    }
}

fn preroll_start(capture_ms: f32, seconds: f32) -> f32 {
    (capture_ms - seconds * 1000.).max(0.)
}

// The saved replay remaining-time feed can advance in whole seconds even
// with 100 ms UDP updates. Cover the requested interval from the earlier tick.
fn capture_window(start_ms: f32, standings_ms: f32, saved: bool) -> (f32, f32) {
    let capture = (start_ms - standings_ms).max(0.);
    if !saved {
        return (capture, start_ms);
    }
    let tick = (capture / 1000.).floor() * 1000.;
    (tick, start_ms - (capture - tick))
}

fn await_capture(
    target: f32,
    mut wait: impl FnMut() -> Result<f32, String>,
    mut retry: impl FnMut(f32) -> Result<(), String>,
) -> Result<f32, String> {
    let mut actual = wait()?;
    if jump::verify_start(actual, target).is_err() {
        retry(actual)?;
        actual = wait()?;
        jump::verify_start(actual, target)?;
    }
    Ok(actual)
}

fn run(
    plan: &Plan,
    acc: &AccClient,
    p: &Mutex<Progress>,
    c: &AtomicBool,
    log: &dyn Fn(String),
) -> Result<String, String> {
    if plan.views.is_empty() {
        return Err("No views selected".into());
    }
    if plan.segments.is_empty() {
        return Err("No clip set".into());
    }
    let preroll_ms = plan.preroll_s * 1000.0;
    for (k, s) in plan.segments.iter().enumerate() {
        log(format!(
            "{}Clip {} – {}",
            if plan.segments.len() > 1 { format!("Incident {}: ", k + 1) } else { String::new() },
            fmt_time(s.start_ms),
            fmt_time(s.end_ms)
        ));
    }
    log(format!("{} view(s) · total length approx. {:.0} s{}", plan.views.len(), plan.total_len_s(), if plan.dry_run { " · DRY RUN (no recording)" } else { "" }));

    p.lock_ok().current = "Start check".into();
    log("Start check …".into());
    let (checks, obs_conn) = crate::preflight::run(plan, acc, true);
    for item in &checks {
        log(format!("  {} {}", item.symbol(), item.text));
    }
    if let Some(f) = crate::preflight::first_failure(&checks) {
        return Err(format!("Start check: {}", f.text));
    }
    let mut obs = if plan.dry_run {
        Rec { obs: None }
    } else {
        let Some(mut o) = obs_conn else { return Err("Start check: OBS not ready".into()) };
        if !plan.obs_scene.is_empty() {
            match o.set_scene(&plan.obs_scene) {
                Ok(()) => log(format!("OBS scene: {}", plan.obs_scene)),
                Err(e) => return Err(format!("Could not activate OBS scene \"{}\": {e}", plan.obs_scene)),
            }
        }
        Rec { obs: Some(o) }
    };
    let mut speed_applied = false;
    // F7 camera sped up with the mouse wheel: turn it back after the view
    let mut f7_wheel_raised = false;

    if plan.focus_acc || plan.use_bar {
        if keys::focus_acc() {
            log("Brought the ACC window to the front".into());
        } else {
            log("Note: ACC window not found/focused".into());
        }
        sleep_cancellable(Duration::from_millis(400), c)?;
    }
    if let Some(page) = &plan.hud_page {
        acc.change_hud_page(page)?;
        log(format!("HUD page: {page}"));
    }

    let mut can_pause = plan.pause_between_views;
    let mut seek_base: Option<SeekBase> = None;
    let mut use_sequence = plan.keyboard_only;
    if plan.keyboard_only {
        log("Saved replay detected – controlling via keyboard and replay bar".into());
    }
    let mut recording = false;

    let result = (|| -> Result<String, String> {
        let total_steps = plan.segments.len() * plan.views.len();
        let mut step = 0usize;
        for (si, seg) in plan.segments.iter().enumerate() {
        let start_ms = seg.start_ms.max(0.0);
        let end_ms = seg.end_ms;
        if plan.segments.len() > 1 {
            log(format!("— Incident {}/{} —", si + 1, plan.segments.len()));
        }
        for view in plan.views.iter() {
            let i = step;
            step += 1;
            check_cancel(c)?;
            {
                let mut g = p.lock_ok();
                g.step = step;
                g.steps = total_steps;
                g.current = if plan.segments.len() > 1 { format!("Incident {} · {}", si + 1, view.label) } else { view.label.clone() };
            }
            log(format!(
                "[{}/{}] {} – {} / {}",
                step,
                total_steps,
                view.label,
                view.camera_set,
                view.camera
            ));

            // 1. Set car + camera (with verification)
            let cam_pair = (view.camera_set.as_str(), view.camera.as_str());
            // Don't set an ACC camera for the F7 camera
            let cam = if view.f7 { None } else { Some(cam_pair) };
            // The replay bar can only be operated by keyboard with a normal car camera
            // (F7 and Helicam capture the arrow keys). So navigate with the chase camera first
            // and set the view's camera only shortly before recording.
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
                Some(v) if v != view.car_index => log(format!("  Focus set (ACC accepts index {v})")),
                Some(_) => {}
                None => {
                    if plan.keyboard_only && focus_by_bar(acc, view.car_index, view.is_own, plan.bar_gap_ms, c)? {
                        if has_nav {
                            acc.change_focus(None, Some(nav))?;
                        }
                    } else if plan.use_bar && !plan.keyboard_only && focus_by_bar(acc, view.car_index, view.is_own, plan.bar_gap_ms, c)? {
                        log("  Focus set via the replay bar".into());
                        if cam.is_some() {
                            acc.change_focus(None, cam)?;
                        }
                    } else {
                        log(format!("  ⚠ ACC did not switch the focus to index {}", view.car_index));
                    }
                }
            }
            let car_for_replay = accepted.unwrap_or(view.car_index) as i32;

            // 2. Back to the start point (with pre-roll)
            // Before the first view the standings (TAB) are shown as a separate section
            let tab_lead_ms = if i == 0 && plan.standings_tab_s > 0.0 { plan.standings_tab_s * 1000.0 } else { 0.0 };
            // Setting up the F7 camera takes a while: extend the pre-roll accordingly
            let f7_lead_ms = if view.f7 && !plan.f7_manual { plan.f7_back_ms as f32 + 1500.0 } else { 0.0 };
            let replay_from = (start_ms - tab_lead_ms - preroll_ms - f7_lead_ms).max(0.0);
            // With sped-up playback add a buffer so the instant replay does not end before the speed is back at ×1
            let duration = end_ms - replay_from + 1500.0 + if plan.speed_steps > 0 { 8000.0 * (1.0 + plan.speed_steps.min(7) as f32) } else { 0.0 };
            // Live (instant replay) always jumps anew, otherwise the running instant replay ends midway.
            let base = if use_sequence {
                None
            } else {
                seek_replay(acc, replay_from, duration, car_for_replay, cam.unwrap_or(("", "")), seek_base, c)?
            };
            let mut paused_start = None;
            match base {
                Some(b) => {
                    if seek_base.is_none() && b == SeekBase::Session {
                        log("  Replay jump via session time".into());
                    }
                    seek_base = Some(b);
                    // Set focus/camera again after the jump (ACC sometimes resets them on instant replay)
                    sleep_cancellable(Duration::from_millis(200), c)?;
                    acc.change_focus(Some(car_for_replay as u16), cam)?;
                }
                None => {
                    if !use_sequence {
                        log("  ACC does not accept the replay jump – using the replay bar (−5 Seconds)".into());
                        use_sequence = true;
                    }
                    if !plan.use_bar {
                        return Err(format!(
                            "ACC did not jump back to the start point {}. Enable the replay bar under ⚙ Settings.",
                            fmt_time(replay_from)
                        ));
                    }
                    if plan.speed_steps == 0 && !view.f7 {
                        // At the beginning, configure the camera before playback advances.
                        let (capture, _) = capture_window(start_ms, tab_lead_ms, true);
                        let target = preroll_start(capture, plan.preroll_s);
                        log(format!("  Pre-roll {:.1} s · target {}", plan.preroll_s, fmt_time(target)));
                        let actual = if jump::setup_paused(capture) {
                            let at = jump::prepare_start(acc, plan, c)?;
                            paused_start = Some(at);
                            log("  Replay start · setting up camera while paused".into());
                            at
                        } else {
                            jump::preroll(acc, target, capture, plan, c)?
                        };
                        log(format!("  Pre-roll reached {} · capture scheduled for {}", fmt_time(actual), fmt_time(capture)));
                    } else {
                        if acc.snapshot().realtime.current_time_ms() > replay_from + 1000.0 {
                            // Rewind in the paused replay: otherwise it keeps playing (for a blue flag at
                            // increased speed) and needs many more "−5 Seconds". It is resumed afterwards.
                            if !pause_replay(acc, &plan.key_play_pause, plan.use_bar, plan.bar_gap_ms, plan.free_click_y, c)? {
                                log("  ⚠ Could not pause the replay before rewinding".into());
                            }
                        }
                        if !rewind_by_bar(acc, replay_from, plan.bar_gap_ms, plan.free_click_y, c)? {
                            return Err(format!("ACC did not jump back to the start point {}", fmt_time(replay_from)));
                        }
                    }
                    // Set the navigation camera again (the bar can change it)
                    if has_nav {
                        acc.change_focus(None, Some(nav))?;
                    }
                }
            }
            if view.f7 && plan.f7_manual {
                // Pause the replay, the user sets up the free camera, then continue
                if !pause_replay(acc, &plan.key_play_pause, plan.use_bar, plan.bar_gap_ms, plan.free_click_y, c)? {
                    log("  ⚠ Could not pause the replay".into());
                }
                log("  Waiting for the free camera (F7) to be set up …".into());
                ask_user(
                    p,
                    c,
                    F7_PROMPT,
                )?;
                keys::focus_acc();
                sleep_cancellable(Duration::from_millis(400), c)?;
                if !play_with_enter(acc, plan.bar_gap_ms, c)? {
                    log("  ⚠ Replay does not continue after the setup".into());
                }
                keys::click_free_area(plan.free_click_y);
                sleep_cancellable(Duration::from_millis(300), c)?;
            } else {
                if !use_sequence || plan.speed_steps > 0 || view.f7 {
                    ensure_playing(acc, &plan.key_play_pause, plan.use_bar, plan.bar_gap_ms, plan.free_click_y, log, c)?;
                }
                if plan.speed_steps > 0 && !speed_applied {
                    // Blue flag: speed up playback (the guideline allows it here).
                    // Saved replay: once for all views; live: per view, then straight back to ×1.
                    keys::focus_acc();
                    let mut rate = 0.0;
                    for attempt in 0..3 {
                        if attempt > 0 {
                            log("  Speed not applied – trying again via the edge of the bar".into());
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
                    log(format!("  Playback speed approx. ×{rate:.1}"));
                    if !use_sequence && !view.f7 {
                        keys::click_free_area(plan.free_click_y);
                        sleep_cancellable(Duration::from_millis(300), c)?;
                    }
                }
                if use_sequence || view.f7 {
                    // After using the bar: click into the picture right away so the bar releases the keyboard
                    keys::click_free_area(plan.free_click_y);
                    sleep_cancellable(Duration::from_millis(300), c)?;
                }
                if view.f7 {
                    setup_f7_camera(plan.f7_mouse_px, plan.f7_yaw_px, plan.f7_back_ms, plan.f7_wheel, plan.free_click_y);
                    f7_wheel_raised = plan.f7_wheel > 0;
                    log("  F7 top camera set up".into());
                } else if use_sequence && cam.is_some() {
                    // Only now set the view's camera (e.g. Helicam, cockpit)
                    acc.change_focus(None, cam)?;
                    sleep_cancellable(Duration::from_millis(200), c)?;
                }
            }

            // Dismiss before waiting for the first OBS start (including standings).
            // Never delay the replay just to display a notification.
            p.lock_ok().start_notice = None;
            let saved = use_sequence && plan.speed_steps == 0 && !view.f7;
            let (capture, view_start) = capture_window(start_ms, tab_lead_ms, saved);
            let wait = || {
                // Allow the extra lead-in and a second seek. The motion watchdog
                // still fails promptly when the clock stops advancing.
                let remaining = (capture - acc.snapshot().realtime.current_time_ms()).max(0.) / 1000.;
                let timeout = Duration::from_secs_f32(plan.preroll_s.max(remaining) + 6.);
                let threshold = if saved { (capture - 10.).max(0.) } else { capture };
                wait_replay_time(acc, threshold, timeout, c)?;
                Ok(acc.snapshot().realtime.current_time_ms())
            };
            if saved {
                if let Some(at) = paused_start {
                    jump::resume_start(acc, at, plan, c)?;
                }
                // Retry only before OBS starts/resumes, so no duplicate material is recorded.
                let actual = await_capture(capture, wait, |late| {
                    check_cancel(c)?;
                    log(format!("  Missed {} at {}. Retrying this view once.", fmt_time(capture), fmt_time(late)));
                    if has_nav {
                        acc.change_focus(None, Some(nav))?;
                        sleep_cancellable(Duration::from_millis(300), c)?;
                    }
                    let paused = if jump::setup_paused(capture) {
                        Some(jump::prepare_start(acc, plan, c)?)
                    } else {
                        jump::preroll(acc, preroll_start(capture, 2. * plan.preroll_s), capture, plan, c)?;
                        None
                    };
                    keys::click_free_area(plan.free_click_y);
                    sleep_cancellable(Duration::from_millis(300), c)?;
                    if cam.is_some() {
                        acc.change_focus(None, cam)?;
                        sleep_cancellable(Duration::from_millis(200), c)?;
                    }
                    if let Some(at) = paused {
                        jump::resume_start(acc, at, plan, c)?;
                    }
                    Ok(())
                })?;
                log(format!("  Capture ready at {} · requested clip {}", fmt_time(actual), fmt_time(start_ms)));
            } else {
                wait()?;
            }
            let mut just_started = false;
            if tab_lead_ms > 0.0 {
                obs.start_record()?;
                recording = true;
                just_started = true;
                log(format!("  {} – standings (TAB) for {:.1} s", if plan.dry_run { "DRY: start (no recording)" } else { "REC: OBS recording started" }, plan.standings_tab_s));
                // Hide the replay bar with a click into the free picture area, otherwise TAB goes to the bar instead of the game
                // (only needed if the bar was operated by keyboard)
                if !saved && (use_sequence || plan.use_bar) {
                    if !keys::click_free_area(plan.free_click_y) {
                        log("  ⚠ ACC window not found for the click into the picture".into());
                    }
                    sleep_cancellable(Duration::from_millis(400), c)?;
                }
                if plan.standings_toggle {
                    keys::tap(keys::SCAN_TAB);
                } else {
                    keys::key_down(keys::SCAN_TAB);
                }
                // Evaluate the result only after releasing: on cancel TAB must not stay pressed
                let shown = wait_replay_time(acc, view_start, Duration::from_secs_f32(plan.standings_tab_s + 3.0), c);
                if plan.standings_toggle {
                    keys::tap(keys::SCAN_TAB);
                } else {
                    keys::key_up(keys::SCAN_TAB);
                }
                shown?;
            }

            // Start or resume the recording
            if just_started {
                // already running since the standings
            } else if !recording {
                obs.start_record()?;
                recording = true;
                log(if plan.dry_run { "  DRY: start (no recording)".into() } else { "  REC: OBS recording started".into() });
            } else if can_pause {
                if let Err(e) = obs.resume_record() {
                    log(format!("  ⚠ Resume failed ({e}) – recording continuously"));
                    can_pause = false;
                }
            }

            // Wait until the end of the clip
            let clip_wall = Duration::from_secs_f32((end_ms - start_ms) / 1000.0 + 3.0);
            if use_sequence && plan.speed_steps == 0 && !view.f7 {
                let mut resume = |at: f32| {
                    check_cancel(c)?;
                    let rt = acc.snapshot().realtime;
                    if !keys::acc_foreground() || !rt.received.is_some_and(|t| t.elapsed() < Duration::from_millis(800)) {
                        return Err("Replay stalled. ACC lost focus or stopped sending updates.".into());
                    }
                    if rt.current_time_ms() > at + 10. { return Ok(()); }
                    log(format!("Replay paused at {}. Pausing OBS and resuming ACC once.",fmt_time(at)));
                    obs.pause_record()?;
                    jump::via_bar(acc, at, &plan.key_play_pause, plan.bar_gap_ms, plan.free_click_y, c)?;
                    keys::click_free_area(plan.free_click_y);
                    obs.resume_record()
                };
                wait_with_recovery(acc,end_ms,clip_wall,c,Some(&mut resume))?;
            } else {
                wait_replay_time(acc, end_ms, clip_wall, c)?;
            }
            let last = step == total_steps;
            // Live replay with speed: back to ×1 before the instant replay ends, otherwise the replay breaks.
            // None of this may end up in the video: pause even after the last view (stopping also works while paused).
            let reset_now = speed_applied && !use_sequence;
            if (!last || reset_now) && can_pause {
                if let Err(e) = obs.pause_record() {
                    log(format!(
                        "  ⚠ Cannot pause ({e}) – the view change will be recorded too"
                    ));
                    can_pause = false;
                }
            }
            if f7_wheel_raised && !last {
                // Still in the F7 camera: turn the camera speed back (after the last view only after stopping)
                restore_f7_wheel(plan);
                f7_wheel_raised = false;
                log("  F7 camera speed reset".into());
            }
            if reset_now {
                reset_speed(acc, plan);
                speed_applied = false;
                log("  Playback speed back to ×1".into());
            }
        }
        }
        thread::sleep(Duration::from_millis(300));
        let mut path = obs.stop_record()?;
        recording = false;
        if plan.dry_run {
            log("Dry run finished – nothing was recorded".into());
            return Ok(String::new());
        }
        log("OBS recording stopped".into());
        if let (Some(stem), false) = (&plan.rename_stem, path.is_empty()) {
            match rename_recording(&path, plan.rename_folder.as_deref(), stem) {
                Ok(newp) => {
                    let np = std::path::Path::new(&newp);
                    let name = |p: Option<&std::path::Path>| p.and_then(|p| p.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    let moved = np.parent() != std::path::Path::new(&path).parent();
                    log(format!("File renamed: {}{}", if moved { format!("{}\\", name(np.parent())) } else { String::new() }, name(Some(np))));
                    path = newp;
                }
                Err(e) => log(format!("⚠ Rename failed ({e}) – the file keeps its OBS name")),
            }
        }
        Ok(path)
    })();

    if result.is_err() && recording {
        // On error/cancel stop the recording cleanly
        let _ = obs.resume_record();
        match obs.stop_record() {
            Ok(path) if !plan.dry_run => log(format!("OBS recording stopped (incomplete): {path}")),
            Ok(_) => {}
            Err(e) => log(format!("⚠ Could not stop the OBS recording ({e}) – please stop it in OBS")),
        }
    }
    // Pause the replay after the recording (saved replay via keyboard/bar;
    // in a live session the instant replay ends by itself)
    if f7_wheel_raised {
        // Reset the F7 camera speed while the F7 camera is still active (before switching cameras for the bar),
        // so the next report from the same replay starts with the old speed again
        restore_f7_wheel(plan);
        log("F7 camera speed reset".into());
    }
    if speed_applied {
        // Speed must be back at ×1 before leaving the replay
        reset_speed(acc, plan);
        log("Playback speed back to ×1".into());
    }
    if use_sequence {
        let no_cancel = AtomicBool::new(false);
        // Switch back to the chase camera before pausing, otherwise the arrow keys don't work in the bar
        if !plan.nav_camera.1.is_empty() {
            let _ = acc.change_focus(None, Some((plan.nav_camera.0.as_str(), plan.nav_camera.1.as_str())));
            thread::sleep(Duration::from_millis(400));
        }
        match pause_replay(acc, &plan.key_play_pause, plan.use_bar, plan.bar_gap_ms, plan.free_click_y, &no_cancel) {
            Ok(true) => log("Replay paused".into()),
            Ok(false) => log("⚠ Could not pause the replay".into()),
            Err(e) => log(format!("⚠ Pausing the replay: {e}")),
        }
    }
    result
}

/// Pauses the replay (Play/Pause key or "Pause" in the replay bar) and checks that the time stands still.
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
            // Hide the bar again
            crate::keys::click_free_area(free_click_y);
        } else {
            return Ok(false);
        }
        sleep_cancellable(Duration::from_millis(300), c)?;
    }
    Ok(!running(c)?)
}

pub fn fmt_time(ms: f32) -> String {
    // Round to tenths of a second first so that e.g. 59.96 s does not show up as "00:60.0"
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
    //! End-to-end test against a simulated ACC and OBS server.
    use super::*;
    use crate::acc::{AccClient, AccConfig};
    use std::net::{TcpListener, UdpSocket};
    use tungstenite::Message;

    fn s(b: &mut Vec<u8>, x: &str) {
        b.extend_from_slice(&(x.len() as u16).to_le_bytes());
        b.extend_from_slice(x.as_bytes());
    }

    fn fake_acc() -> u16 {
        simulated_acc(false)
    }

    fn simulated_acc(freeze:bool) -> u16 {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = sock.local_addr().unwrap().port();
        sock.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        thread::spawn(move || {
            let mut peer = None;
            let mut replay_base = 500_000f32; // user is at 500 s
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
                            // As observed in replays: the first entry list is empty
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
                            replay_t0 = Instant::now() + Duration::from_millis(300); // loading time
                        }
                        _ => {}
                    }
                    let _ = n;
                }
                if let Some(to) = peer {
                    let t = replay_base
                        + Instant::now().saturating_duration_since(replay_t0).as_secs_f32() * 1000.0;
                    let t = if freeze { t.min(replay_base + 2200.) } else { t };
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
                    // Car updates for both cars (header only: index, driver index, driver count)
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
    fn incident_preview_seeks_ten_seconds_early() {
        let acc = AccClient::connect(&AccConfig {
            host: "127.0.0.1".into(),
            port: fake_acc(),
            connection_password: "asd".into(),
            command_password: String::new(),
        }).unwrap();
        let start = Instant::now();
        while !acc.snapshot().realtime.replay_playing {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(20));
        }
        let mut cfg = crate::config::Config::default();
        cfg.replay_mode = crate::config::ReplayMode::Api;
        jump::focus(&acc, 1, &cfg, &AtomicBool::new(false)).unwrap();
        assert_eq!(acc.snapshot().realtime.focused_car_index, 1);
        assert!(acc.snapshot().realtime.current_time_ms() >= 500000.);
        jump::preview(&acc, 374000, jump::Destination::LeadIn, &cfg, &AtomicBool::new(false)).unwrap();
        assert!((acc.snapshot().realtime.current_time_ms() - 364000.).abs() < 1500.);
        assert_eq!(acc.snapshot().realtime.focused_car_index, 1);
        jump::focus(&acc, 0, &cfg, &AtomicBool::new(false)).unwrap();
        assert_eq!(acc.snapshot().realtime.focused_car_index, 0);
        jump::preview(&acc, 374000, jump::Destination::LeadIn, &cfg, &AtomicBool::new(false)).unwrap();
        assert!((acc.snapshot().realtime.current_time_ms() - 364000.).abs() < 1500.);
        acc.disconnect();
    }

    #[test]
    fn full_sequence() {
        run_sequence(false);
    }

    #[test]
    fn stalled_recording_stops_obs_before_next_view() {
        run_sequence(true);
    }

    fn run_sequence(freeze:bool) {
        let obs_calls = Arc::new(Mutex::new(Vec::new()));
        let acc_port = simulated_acc(freeze);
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
            assert!(t.elapsed() < Duration::from_secs(5), "no ACC data");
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
        if freeze {
            let calls = obs_calls.lock_ok();
            assert!(g.error.as_deref().is_some_and(|msg|msg.contains("Replay stalled")), "{:?}",g.error);
            assert!(calls.iter().any(|s|s.ends_with("StartRecord")));
            assert!(calls.last().unwrap().ends_with("StopRecord"));
            assert_eq!(g.step,1);
            return;
        }
        assert_eq!(g.output_path.as_deref(), Some("C:/Videos/test.mkv"));
        assert!(!g.log.iter().any(|l| l.contains("⚠")), "synchronisation failed");
        let calls: Vec<String> = obs_calls.lock_ok().iter().map(|c| c[4..].to_string()).collect();
        assert_eq!(calls, ["GetRecordStatus", "GetSceneList", "GetRecordDirectory", "StartRecord", "PauseRecord", "ResumeRecord", "StopRecord"]);
        assert!(g.log.iter().any(|l| l.contains("✔ OBS connected")));
        println!("Duration: {:.1} s", t.elapsed().as_secs_f32());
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
            assert!(t.elapsed() < Duration::from_secs(5), "no ACC data");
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
        assert!(g.log.iter().any(|l| l.contains("Dry run complete")));
        assert!(!g.log.iter().any(|l| l.contains("⚠")), "synchronisation failed");
        let calls: Vec<String> = obs_calls.lock_ok().iter().map(|c| c[4..].to_string()).collect();
        assert!(calls.is_empty(), "a dry run must not talk to OBS: {calls:?}");
        println!("Duration: {:.1} s", t.elapsed().as_secs_f32());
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
        let out = super::rename_recording(src.to_str().unwrap(), None, "Report_1_S1_No44-Test_07-18").unwrap();
        assert!(out.ends_with("Report_1_S1_No44-Test_07-18.mkv"));
        std::fs::write(&src, b"y").unwrap();
        let out2 = super::rename_recording(src.to_str().unwrap(), None, "Report_1_S1_No44-Test_07-18").unwrap();
        assert!(out2.ends_with("Report_1_S1_No44-Test_07-18_2.mkv"));
        // into the event folder, without overwriting the existing file
        std::fs::write(&src, b"z").unwrap();
        let out3 = super::rename_recording(src.to_str().unwrap(), Some("2026-12-07_Event"), "Report_1_S1_No44-Test_07-18").unwrap();
        assert_eq!(std::path::Path::new(&out3), dir.join("2026-12-07_Event").join("Report_1_S1_No44-Test_07-18.mkv"));
        std::fs::write(&src, b"w").unwrap();
        let out4 = super::rename_recording(src.to_str().unwrap(), Some("2026-12-07_Event"), "Report_1_S1_No44-Test_07-18").unwrap();
        assert!(out4.ends_with("Report_1_S1_No44-Test_07-18_2.mkv"));
        assert_eq!(std::fs::read(&out3).unwrap(), b"z");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn saved_replay_whole_second_capture() {
    // 04:35.1 clip with two seconds of standings, then a second camera.
    let (capture, _) = capture_window(275100., 2000., true);
    assert_eq!(preroll_start(capture, 7.), 266000.);
    assert_eq!(preroll_start(capture, 2.), 271000.);
    assert_eq!(preroll_start(3100., 7.), 0.);
    assert_eq!(capture_window(275100., 2000., true), (273000., 275000.));
    assert_eq!(capture_window(275100., 0., true), (275000., 275000.));
    assert_eq!(capture_window(275100., 2000., false), (273100., 275100.));
    assert_eq!(capture_window(141800., 0., true), (141000., 141000.));
    assert_eq!(capture_window(500., 2000., true), (0., 500.));
    assert_eq!(capture_window(275000., 2000., true), (273000., 275000.));
}

#[test]
fn retry_late_view_before_obs_only_once() {
    let mut ticks = [274000., 273000.].into_iter();
    let mut retries = 0;
    let actual = await_capture(273000., || Ok(ticks.next().unwrap()), |late| {
        assert_eq!(late, 274000.);
        retries += 1;
        Ok(())
    }).unwrap();
    assert_eq!((actual, retries), (273000., 1));
    let mut retries = 0;
    assert!(await_capture(273000., || Ok(274000.), |_| { retries+=1; Ok(()) }).is_err());
    assert_eq!(retries, 1);
    assert!(await_capture(273000., || Err("Cancelled".into()), |_| panic!()).is_err());
}

#[test]
fn start_notice_only_during_initial_recording_setup() {
    let now = Instant::now();
    let mut p = Progress { running: true, start_notice: Some(now), ..Default::default() };
    assert!(p.show_start_notice(now + Duration::from_secs(3)));
    assert!(!p.show_start_notice(now + Duration::from_secs(4)));
    p.dry_run = true;
    assert!(!p.show_start_notice(now));
    p.dry_run = false;
    p.prompt = Some("F7".into());
    assert!(!p.show_start_notice(now));
    p.prompt = None;
    p.running = false;
    assert!(!p.show_start_notice(now));
    p.running = true;
    p.start_notice = None;
    assert!(!p.show_start_notice(now));
}

#[test]
fn early_saved_clip_sets_up_before_first_tick() {
    for (start, tab, expected, paused) in [
        (3200., 2000., 1000., true),
        (3200., 0., 3000., false),
        (0., 2000., 0., true),
        (0., 0., 0., true),
        (4000., 2000., 2000., false),
    ] {
        let (capture, _) = capture_window(start, tab, true);
        assert_eq!(capture, expected);
        assert_eq!(jump::setup_paused(capture), paused);
        assert!(await_capture(capture, || Ok(expected), |_| panic!()).is_ok());
        assert!(jump::verify_start(expected + 1000., capture).is_err());
    }
}
