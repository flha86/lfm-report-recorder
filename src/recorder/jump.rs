//! Preview a selected incident without touching OBS.
use super::*;
use crate::{
    acc::AccState,
    config::{Config, ReplayMode},
};

pub fn keyboard(mode: ReplayMode, s: &AccState) -> bool {
    mode == ReplayMode::Keys
        || (mode == ReplayMode::Auto && s.realtime.replay_playing && s.known_cars() == 0)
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
    if !rt.replay_session_time_ms.is_finite() || rt.replay_session_time_ms < 0. {
        return Err("Invalid replay clock".into());
    }
    Ok(rt.replay_session_time_ms)
}

fn target(ms: i32) -> Result<f32, String> {
    if ms < 0 {
        return Err("Incident is before the replay. Check the offset.".into());
    }
    Ok((ms - 10000).max(0) as f32)
}
fn step(delta: f32) -> Option<i32> {
    if delta > 2500. {
        Some(bar::PLUS5)
    } else if delta < -2500. {
        Some(bar::MINUS5)
    } else {
        None
    }
}

pub fn preview(acc: &AccClient, ms: i32, cfg: &Config, c: &AtomicBool) -> Result<String, String> {
    let target = target(ms)?;
    let s = acc.snapshot();
    let now = position(&s)?;
    let rt = &s.realtime;
    if now == 0. && rt.replay_remaining_ms <= 0. {
        return Err("Play the replay for a few seconds first.".into());
    }
    if rt.replay_remaining_ms > 0. && ms as f32 > now + rt.replay_remaining_ms + 1000. {
        return Err("Incident exceeds replay length. Check the loaded file and offset.".into());
    }
    #[cfg(not(test))]
    keys::focus_acc();
    sleep_cancellable(Duration::from_millis(400), c)?;
    let mut via = "ACC";
    if step(target - now).is_some() && !keyboard(cfg.replay_mode, &s) {
        let result = seek_replay(
            acc,
            target,
            30000.,
            rt.focused_car_index.max(0),
            (&rt.camera_set, &rt.camera),
            None,
            c,
        );
        check_cancel(c)?;
        if cfg.replay_mode == ReplayMode::Api {
            result?;
        }
    }
    let gap = cfg.bar_gap_ms;
    let y = cfg.free_click_y;
    if step(target - position(&acc.snapshot())?).is_some() {
        if !cfg.use_replay_bar || cfg.replay_mode == ReplayMode::Api {
            return Err(
                "ACC did not jump. Choose Auto and enable the replay bar in Settings.".into(),
            );
        }
        via = "Replay bar";
        if !keys::acc_foreground() {
            return Err("ACC is not in the foreground.".into());
        }
        if !pause_replay(acc, &cfg.key_play_pause, true, gap, y, c)? {
            return Err("Could not pause ACC. Check the Play/Pause binding.".into());
        }
        let mut selected = None;
        for _ in 0..800 {
            check_cancel(c)?;
            let before = position(&acc.snapshot())?;
            let Some(button) = step(target - before) else {
                break;
            };
            if !keys::acc_foreground() {
                return Err("ACC lost focus.".into());
            }
            if selected != Some(button) {
                if selected.is_some() {
                    break;
                }
                bar::select(button, gap, y, 0);
                selected = Some(button);
            }
            check_cancel(c)?;
            if !keys::acc_foreground() {
                return Err("ACC lost focus.".into());
            }
            bar::enter(gap);
            let start = Instant::now();
            loop {
                sleep_cancellable(Duration::from_millis(80), c)?;
                let after = position(&acc.snapshot())?;
                if (target - after).abs() <= 2500.
                    || (target - after).abs() + 1000. < (target - before).abs()
                {
                    break;
                }
                if start.elapsed() > Duration::from_millis(1200) {
                    return Err(format!(
                        "Replay bar did not move towards {}. Check the replay controls.",
                        fmt_time(target)
                    ));
                }
            }
        }
    }
    let actual = position(&acc.snapshot())?;
    if step(target - actual).is_some() {
        return Err(format!(
            "Missed {}. Reached {}.",
            fmt_time(target),
            fmt_time(actual)
        ));
    }
    check_cancel(c)?;
    if !cfg!(test) && keys::acc_foreground() {
        ensure_playing(
            acc,
            &cfg.key_play_pause,
            cfg.use_replay_bar && cfg.replay_mode != ReplayMode::Api,
            gap,
            y,
            &|_| {},
            c,
        )?;
    }
    Ok(format!(
        "{via} · target {} · reached {}",
        fmt_time(target),
        fmt_time(actual)
    ))
}

#[test]
fn preview_timing() {
    assert_eq!(target(374000).unwrap(), 364000.);
    assert_eq!(target(6000).unwrap(), 0.);
    assert!(target(-1).is_err());
    assert_eq!(step(-3100.), Some(bar::MINUS5));
    assert_eq!(step(3100.), Some(bar::PLUS5));
    assert_eq!(step(2400.), None);
}
#[test]
fn saved_replay_uses_keyboard() {
    let mut s = AccState::default();
    s.realtime.replay_playing = true;
    assert!(keyboard(ReplayMode::Auto, &s));
    assert!(!keyboard(ReplayMode::Api, &s));
    assert!(position(&s).is_err());
}
