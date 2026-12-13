//! Start check: before a recording, checks everything that would otherwise make a run worthless
//! (ACC reachable, ACC window present, OBS ready, correct scene, recording folder and disk space).

use crate::acc::AccClient;
use crate::keys;
use crate::obs::Obs;
use crate::recorder::Plan;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    /// Note, recording works anyway
    Warn,
    /// Recording is not started
    Fail,
}

#[derive(Clone, Debug)]
pub struct CheckItem {
    pub level: Level,
    pub text: String,
}

impl CheckItem {
    fn ok(t: impl Into<String>) -> Self {
        CheckItem { level: Level::Ok, text: t.into() }
    }
    fn warn(t: impl Into<String>) -> Self {
        CheckItem { level: Level::Warn, text: t.into() }
    }
    fn fail(t: impl Into<String>) -> Self {
        CheckItem { level: Level::Fail, text: t.into() }
    }
    pub fn symbol(&self) -> &'static str {
        match self.level {
            Level::Ok => "✔",
            Level::Warn => "⚠",
            Level::Fail => "✖",
        }
    }
}

/// First problem that prevents the start
pub fn first_failure(items: &[CheckItem]) -> Option<&CheckItem> {
    items.iter().find(|i| i.level == Level::Fail)
}

/// Minimum free space on the recording drive (bytes)
const MIN_FREE: u64 = 1 << 30;
/// Generous estimate of a recording's data rate (bytes/s, ≈ 40 Mbit/s)
const BYTES_PER_S: u64 = 5_000_000;

/// Roughly how much space the recording needs (with a reserve)
pub fn needed_bytes(plan: &Plan) -> u64 {
    let secs = plan.total_len_s().max(0.0) as u64 + (plan.preroll_s.max(0.0) as u64) * plan.views.len() as u64;
    MIN_FREE.max(secs * BYTES_PER_S * 2)
}

fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / (1u64 << 30) as f64)
}

fn obs_is_local(host: &str) -> bool {
    matches!(host.trim().to_lowercase().as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]" | "")
}

/// Runs all checks. If `keep_obs` is set and OBS is ready, the connection is returned
/// so the recording can keep using it.
pub fn run(plan: &Plan, acc: &AccClient, keep_obs: bool) -> (Vec<CheckItem>, Option<Obs>) {
    let mut items = Vec::new();

    // ACC: connected and currently sending data
    let st = acc.snapshot();
    let fresh = st.last_packet.map(|t| t.elapsed() < Duration::from_secs(3)).unwrap_or(false);
    if !st.connected || !fresh {
        items.push(CheckItem::fail("ACC is not responding – is ACC running with a replay open?"));
    } else if st.readonly {
        items.push(CheckItem::fail("ACC connection is read-only – check commandPassword in the settings"));
    } else if st.realtime.replay_playing {
        items.push(CheckItem::ok(format!("ACC connected · replay{}", if plan.keyboard_only { " (saved, keyboard control)" } else { "" })));
    } else if plan.keyboard_only {
        items.push(CheckItem::fail("ACC is not showing a replay – open the saved replay in ACC"));
    } else {
        items.push(CheckItem::ok("ACC connected · live session (instant replay)"));
    }

    // ACC window: needed for keys, mouse and the replay bar
    let needs_window = plan.keyboard_only || plan.use_bar || plan.views.iter().any(|v| v.f7) || plan.standings_tab_s > 0.0;
    if keys::acc_window_found() {
        items.push(CheckItem::ok("ACC window found"));
    } else if needs_window {
        items.push(CheckItem::fail("ACC window not found – ACC must be running (keys and the replay bar go to the window)"));
    } else {
        items.push(CheckItem::warn("ACC window not found"));
    }

    if plan.dry_run {
        items.push(CheckItem::ok("Dry run – OBS is not needed"));
        return (items, None);
    }

    // OBS
    let mut obs = match Obs::connect(&plan.obs_host, plan.obs_port, &plan.obs_password) {
        Ok(o) => o,
        Err(e) => {
            items.push(CheckItem::fail(format!("OBS: {e}")));
            return (items, None);
        }
    };
    match obs.record_status() {
        Ok((true, _)) => items.push(CheckItem::fail("OBS is already recording – stop the running recording first")),
        Ok(_) => items.push(CheckItem::ok("OBS connected · ready to record")),
        Err(e) => items.push(CheckItem::fail(format!("Cannot read the OBS status: {e}"))),
    }
    let (scenes, current, dir) = obs.info().unwrap_or_default();
    if plan.obs_scene.is_empty() {
        if current.is_empty() {
            items.push(CheckItem::ok("OBS scene will not be changed"));
        } else {
            items.push(CheckItem::ok(format!("OBS scene \"{current}\" (will not be changed)")));
        }
    } else if scenes.is_empty() || scenes.contains(&plan.obs_scene) {
        items.push(CheckItem::ok(format!("OBS scene \"{}\"{}", plan.obs_scene, if current == plan.obs_scene { " is active" } else { " will be activated" })));
    } else {
        items.push(CheckItem::fail(format!(
            "OBS scene \"{}\" does not exist (available: {}) – select it again in the settings",
            plan.obs_scene,
            scenes.join(", ")
        )));
    }

    // Recording folder and disk space (only checkable if OBS runs on this computer)
    if dir.is_empty() {
        items.push(CheckItem::warn("OBS reports no recording folder"));
    } else if !obs_is_local(&plan.obs_host) {
        items.push(CheckItem::ok(format!("Recording folder {dir} (OBS on another computer – not checked)")));
    } else if !std::path::Path::new(&dir).is_dir() {
        items.push(CheckItem::fail(format!("Recording folder {dir} does not exist – check it in OBS under Settings → Output")));
    } else {
        let need = needed_bytes(plan);
        match free_bytes(&dir) {
            Some(free) if free < need => items.push(CheckItem::fail(format!(
                "Not enough disk space in {dir}: {} free, at least {} needed",
                gb(free),
                gb(need)
            ))),
            Some(free) => items.push(CheckItem::ok(format!("Recording folder {dir} · {} free", gb(free)))),
            None => items.push(CheckItem::ok(format!("Recording folder {dir}"))),
        }
    }

    let ready = first_failure(&items).is_none();
    (items, (keep_obs && ready).then_some(obs))
}

/// Free space for the current user on the folder's drive
#[cfg(windows)]
fn free_bytes(dir: &str) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = dir.encode_utf16().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
fn free_bytes(_dir: &str) -> Option<u64> {
    None
}
