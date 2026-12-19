//! Preview a selected incident without touching OBS.
use super::*;
use crate::{
    acc::AccState,
    config::{Config, ReplayMode},
};

pub fn keyboard(mode: ReplayMode, s: &AccState) -> bool {
    mode == ReplayMode::Keys
        || (mode == ReplayMode::Auto
            && s.realtime.replay_playing
            && (s.realtime.file_duration_ms.is_some() || s.known_cars() == 0))
}

fn position(s: &AccState) -> Result<f32, String> {
    let rt = &s.realtime;
    if !s.connected
        || !rt.replay_playing
        || s.readonly
        || !rt
            .received
            .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
    {
        return Err("Open the replay and check the ACC connection and command password.".into());
    }
    if let Some(duration) = rt.file_duration_ms {
        return rt
            .file_position(duration)
            .ok_or_else(|| "Replay remaining time unavailable".into());
    }
    if !rt.replay_session_time_ms.is_finite() || rt.replay_session_time_ms < 0. {
        return Err("Invalid replay clock".into());
    }
    Ok(rt.replay_session_time_ms)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Destination {
    Incident,
    LeadIn,
}
impl Destination {
    pub fn target(self, ms: i32) -> Result<f32, String> {
        if ms < 0 {
            return Err("Incident before replay start. Check offset.".into());
        }
        Ok(match self {
            Self::Incident => ms,
            Self::LeadIn => (ms - 10000).max(0),
        } as f32)
    }
}

const TOLERANCE: f32 = 450.;
// Stop on the early side of the target and play the final fraction of a step.
// A changed direction after an overshoot must select the other bar button.
fn step(delta: f32) -> Option<i32> {
    if delta < -TOLERANCE {
        Some(bar::MINUS5)
    } else if delta > 5200. {
        Some(bar::PLUS5)
    } else {
        None
    }
}

fn approach(
    mut at: f32,
    target: f32,
    mut press: impl FnMut(i32, f32) -> Result<f32, String>,
) -> Result<f32, String> {
    let mut turns = 0;
    let mut previous = None;
    for _ in 0..1600 {
        let Some(button) = step(target - at) else {
            return Ok(at);
        };
        if previous.is_some_and(|p| p != button) {
            turns += 1;
        }
        if turns > 3 {
            break;
        }
        previous = Some(button);
        let next = press(button, at)?;
        let distance = if button == bar::PLUS5 {
            next - at
        } else {
            at - next
        };
        if distance <= 0. || distance > 12500. {
            return Err(format!(
                "Unexpected replay step {} → {}. Target {}.",
                fmt_time(at),
                fmt_time(next),
                fmt_time(target)
            ));
        }
        at = next;
    }
    Err(format!(
        "Could not settle at {}. Reached {}.",
        fmt_time(target),
        fmt_time(at)
    ))
}

fn guard(c: &AtomicBool) -> Result<(), String> {
    check_cancel(c)?;
    if !keys::acc_foreground() {
        return Err("ACC lost focus. Jump stopped.".into());
    }
    Ok(())
}

// Wait for two distinct telemetry packets at rest, never for a cached value alone.
fn settled(acc: &AccClient, before: f32, c: &AtomicBool) -> Result<f32, String> {
    let start = Instant::now();
    let mut last = None;
    loop {
        guard(c)?;
        let state = acc.snapshot();
        let at = position(&state)?;
        if (at - before).abs() > 100. {
            let stamp = state.realtime.received;
            if let Some((prev, t)) = last {
                if t != stamp && (at - prev as f32).abs() < 10. {
                    return Ok(at);
                }
            }
            last = Some((at, stamp));
        }
        if start.elapsed() > Duration::from_secs(2) {
            return Err(format!(
                "Replay bar did not settle. Before {} · now {}. Check playback speed and controls.",
                fmt_time(before),
                fmt_time(at)
            ));
        }
        sleep_cancellable(Duration::from_millis(25), c)?;
    }
}

// A preview must hit the requested timestamp. Recording can spend part
// of its lead-in on navigation as long as camera setup still fits.
fn setup_fits(actual: f32, clip_start: f32) -> bool {
    actual + 700. <= clip_start || (clip_start < 700. && actual <= clip_start + TOLERANCE)
}

pub(super) fn preroll(
    acc: &AccClient,
    target: f32,
    clip_start: f32,
    plan: &Plan,
    c: &AtomicBool,
) -> Result<f32, String> {
    let mut last = 0.;
    // Only a failed setup gets a second interval of lead-in.
    for extra in [0., plan.preroll_s * 1000.] {
        let seek = (target - extra).max(0.);
        last = seek_bar(
            acc,
            seek,
            &plan.key_play_pause,
            plan.bar_gap_ms,
            plan.free_click_y,
            c,
        )?;
        if setup_fits(last, clip_start) {
            return Ok(last);
        }
        if seek == 0. {
            break;
        }
    }
    Err(format!(
        "Not enough camera setup time at {} before clip {}",
        fmt_time(last),
        fmt_time(clip_start)
    ))
}

pub(super) fn verify_start(actual: f32, target: f32) -> Result<(), String> {
    if actual > target + TOLERANCE {
        return Err(format!(
            "Overshot {} at {}",
            fmt_time(target),
            fmt_time(actual)
        ));
    }
    Ok(())
}

pub(super) fn via_bar(
    acc: &AccClient,
    target: f32,
    key: &crate::keys::KeyCombo,
    gap: u64,
    y: f32,
    c: &AtomicBool,
) -> Result<f32, String> {
    let actual = seek_bar(acc, target, key, gap, y, c)?;
    verify_start(actual, target)?;
    Ok(actual)
}

// A saved replay can report its first movement at 1 s. Reserve that
// tick and the normal 700 ms camera setup before resuming the clock.
pub(super) fn setup_paused(capture: f32) -> bool {
    capture < 1700.
}

pub(super) fn prepare_start(acc: &AccClient, plan: &Plan, c: &AtomicBool) -> Result<f32, String> {
    let at = seek_paused(
        acc,
        0.,
        &plan.key_play_pause,
        plan.bar_gap_ms,
        plan.free_click_y,
        c,
    )?;
    verify_start(at, 0.)?;
    Ok(at)
}

pub(super) fn resume_start(
    acc: &AccClient,
    at: f32,
    plan: &Plan,
    c: &AtomicBool,
) -> Result<(), String> {
    resume_bar(
        acc,
        at,
        &plan.key_play_pause,
        plan.bar_gap_ms,
        plan.free_click_y,
        c,
    )?;
    keys::click_free_area(plan.free_click_y);
    Ok(())
}

fn seek_paused(
    acc: &AccClient,
    target: f32,
    key: &crate::keys::KeyCombo,
    gap: u64,
    y: f32,
    c: &AtomicBool,
) -> Result<f32, String> {
    guard(c)?;
    if !pause_replay(acc, key, true, gap, y, c)? {
        return Err("Could not pause ACC. Check the Play/Pause binding.".into());
    }
    let duration = acc.snapshot().realtime.file_duration_ms;
    let mut selected = None;
    let at = approach(position(&acc.snapshot())?, target, |button, before| {
        guard(c)?;
        if acc.snapshot().realtime.file_duration_ms != duration {
            return Err("Replay changed during jump".into());
        }
        if selected != Some(button) {
            if !bar::goto(button, gap, y) {
                return Err("ACC replay bar unavailable".into());
            }
            selected = Some(button);
        }
        guard(c)?;
        bar::enter(gap);
        settled(acc, before, c)
    })?;
    guard(c)?;
    Ok(at)
}

fn resume_bar(
    acc: &AccClient,
    at: f32,
    key: &crate::keys::KeyCombo,
    gap: u64,
    y: f32,
    c: &AtomicBool,
) -> Result<(), String> {
    guard(c)?;
    // Resume from the preceding five-second step and verify playback crosses the target.
    let toggle = || -> Result<(), String> {
        guard(c)?;
        if key.is_empty() {
            bar::enter(gap)
        } else if !key.tap(50) {
            return Err("Invalid Play/Pause key".into());
        }
        Ok(())
    };
    if key.is_empty() && !bar::goto(bar::PAUSE, gap, y) {
        return Err("Cannot select Play/Pause".into());
    }
    // ACC can already be advancing after a bar step. Do not pause it again.
    if position(&acc.snapshot())? <= at + 15. {
        toggle()?;
    }
    Ok(())
}

fn seek_bar(
    acc: &AccClient,
    target: f32,
    key: &crate::keys::KeyCombo,
    gap: u64,
    y: f32,
    c: &AtomicBool,
) -> Result<f32, String> {
    let at = seek_paused(acc, target, key, gap, y, c)?;
    resume_bar(acc, at, key, gap, y, c)?;
    let started = Instant::now();
    loop {
        guard(c)?;
        let cur = position(&acc.snapshot())?;
        if cur > at + 15. && cur >= target - 100. {
            return Ok(cur);
        }
        if started.elapsed() > Duration::from_secs(12)
            || (started.elapsed() > Duration::from_secs(2) && cur <= at + 15.)
        {
            return Err(format!(
                "Playback stalled at {}. Target {}. Check Play/Pause and use 1× speed.",
                fmt_time(cur),
                fmt_time(target)
            ));
        }
        sleep_cancellable(Duration::from_millis(20), c)?;
    }
}

pub(super) fn focused(current: i32, idx: u16) -> bool {
    current >= 0 && matches!(current.abs_diff(i32::from(idx)), 0 | 1000)
}

/// Switch car without requesting a camera, playback or seek change.
pub fn focus(acc: &AccClient, idx: u16, cfg: &Config, c: &AtomicBool) -> Result<(), String> {
    check_cancel(c)?;
    #[cfg(not(test))]
    {
        keys::focus_acc();
        sleep_cancellable(Duration::from_millis(300), c)?;
        guard(c)?;
    }
    let state = acc.snapshot();
    position(&state)?;
    check_cancel(c)?;
    if focused(state.realtime.focused_car_index, idx) {
        return Ok(());
    }
    if cfg.replay_mode != ReplayMode::Keys && focus_car(acc, idx, None, c)?.is_some() {
        return Ok(());
    }
    if cfg.replay_mode != ReplayMode::Api {
        let check = || {
            guard(c)?;
            let s = acc.snapshot();
            position(&s)?;
            if s.realtime.file_duration_ms != state.realtime.file_duration_ms {
                return Err("Replay changed during focus switch".into());
            }
            Ok(())
        };
        if focus_by_bar_checked(acc, idx, false, cfg.bar_gap_ms, c, check)? {
            return Ok(());
        }
    }
    Err(format!("ACC did not confirm focus on car index {idx}"))
}

pub fn preview(
    acc: &AccClient,
    ms: i32,
    destination: Destination,
    cfg: &Config,
    c: &AtomicBool,
) -> Result<String, String> {
    let target = destination.target(ms)?;
    let state = acc.snapshot();
    let now = position(&state)?;
    let rt = &state.realtime;
    if now == 0. && rt.replay_remaining_ms <= 0. {
        return Err("Play the replay for a few seconds first.".into());
    }
    if rt.replay_remaining_ms > 0. && target > now + rt.replay_remaining_ms + 1000. {
        return Err("Target exceeds replay length. Check the file and offset.".into());
    }
    check_cancel(c)?;
    #[cfg(not(test))]
    keys::focus_acc();
    sleep_cancellable(Duration::from_millis(300), c)?;
    // Instant replay can replace a saved replay. Never mix that command with
    // keyboard navigation or retry relative to the live session clock.
    let actual = if cfg.replay_mode == ReplayMode::Api
        || (cfg.replay_mode == ReplayMode::Auto && !cfg.use_replay_bar)
    {
        let before = position(&acc.snapshot())?;
        if (before - target).abs() <= TOLERANCE {
            before
        } else {
            acc.instant_replay(
                target,
                30000.,
                rt.focused_car_index.max(0),
                &rt.camera_set,
                &rt.camera,
            )?;
            let start = Instant::now();
            loop {
                sleep_cancellable(Duration::from_millis(25), c)?;
                let cur = position(&acc.snapshot())?;
                if (cur - target).abs() <= TOLERANCE || start.elapsed() > Duration::from_secs(3) {
                    break cur;
                }
            }
        }
    } else {
        if !cfg.use_replay_bar {
            return Err("Enable the replay bar in Settings.".into());
        }
        via_bar(
            acc,
            target,
            &cfg.key_play_pause,
            cfg.bar_gap_ms,
            cfg.free_click_y,
            c,
        )?
    };
    if (target - actual).abs() > TOLERANCE {
        return Err(format!(
            "Missed {}. Reached {}. Use Automatic with replay bar at 1×.",
            fmt_time(target),
            fmt_time(actual)
        ));
    }
    Ok(format!(
        "Target {} · reached {}",
        fmt_time(target),
        fmt_time(actual)
    ))
}

#[test]
fn absolute_targets_and_repeat() {
    for (mode, expected) in [
        (Destination::Incident, 374000.),
        (Destination::LeadIn, 364000.),
    ] {
        let goal = mode.target(374000).unwrap();
        assert_eq!(goal, expected);
        for start in [0., 100001., goal, goal + 800., 418600.] {
            let at = approach(start, goal, |b, x| {
                Ok(if b == bar::PLUS5 {
                    x + 5000.
                } else {
                    (x - 5000.).max(0.)
                })
            })
            .unwrap();
            assert!((0.0..=5200.).contains(&(goal - at)));
        }
    }
    assert_eq!(Destination::LeadIn.target(4000).unwrap(), 0.);
    assert!(Destination::Incident.target(-1).is_err());
}
#[test]
fn correct_overshoot_and_stop_on_wrong_motion() {
    let mut commands = vec![];
    let at = approach(0., 8000., |b, x| {
        commands.push(b);
        Ok(if b == bar::PLUS5 {
            x + 10000.
        } else {
            x - 5000.
        })
    })
    .unwrap();
    assert_eq!(commands, [bar::PLUS5, bar::MINUS5]);
    assert_eq!(at, 5000.);
    assert!(approach(0., 8000., |_, _| Ok(0.)).is_err());
    assert!(approach(12000., 8000., |_, _| Ok(17000.)).is_err());
}
#[test]
fn saved_replay_uses_keyboard() {
    let mut s = AccState::default();
    s.realtime.replay_playing = true;
    assert!(keyboard(ReplayMode::Auto, &s));
    s.cars.insert(
        1,
        crate::acc::AccCar {
            race_number: 19,
            ..Default::default()
        },
    );
    assert!(!keyboard(ReplayMode::Auto, &s));
    s.realtime.file_duration_ms = Some(423874.);
    assert!(keyboard(ReplayMode::Auto, &s));
    assert!(!keyboard(ReplayMode::Api, &s));
    assert!(position(&s).is_err());
}

#[test]
fn saved_replay_positions_ignore_session_countdown_and_reset() {
    let mut s = AccState::default();
    s.connected = true;
    s.realtime.received = Some(Instant::now());
    s.realtime.replay_playing = true;
    s.realtime.file_duration_ms = Some(423874.);
    s.realtime.session_time_ms = 37000.;
    s.realtime.replay_session_time_ms = 37000.;
    s.realtime.replay_remaining_ms = 253874.;
    assert_eq!(s.realtime.current_time_ms(), 170000.);
    assert_eq!(position(&s).unwrap(), 170000.);
    s.realtime.replay_session_time_ms = 0.;
    s.realtime.replay_remaining_ms = 364874.;
    let start = position(&s).unwrap();
    assert_eq!(start, 59000.);
    let mut presses = 0;
    let at = approach(start, 146800., |button, _| {
        assert_eq!(button, bar::PLUS5);
        presses += 1;
        s.realtime.replay_remaining_ms -= 5000.;
        position(&s)
    })
    .unwrap();
    assert_eq!(presses, 17);
    assert_eq!(at, 144000.);
    s.realtime.replay_remaining_ms = 277074.;
    assert_eq!(position(&s).unwrap(), 146800.);
    s.realtime.replay_remaining_ms = 423874.;
    assert_eq!(s.realtime.current_time_ms(), 0.);
    s.realtime.replay_remaining_ms = 0.;
    assert!(position(&s).is_err());
}

#[test]
fn focus_matches_acc_index_variants_but_never_unknown() {
    assert!(focused(1001, 1));
    assert!(focused(19, 19));
    assert!(focused(1, 1001));
    assert!(!focused(-1, 999));
    assert!(!focused(19, 20));
}

#[test]
fn second_view_can_use_remaining_preroll() {
    // 02:26.8 incident, five seconds before, two seconds pre-roll.
    let start = 146800. - 5000.;
    assert!(verify_start(141000., 139800.).is_err());
    assert!(setup_fits(141000., start));
    assert!(!setup_fits(141600., start));
    assert!(verify_start(141900., start).is_ok());
    assert!(verify_start(142500., start).is_err());
}
