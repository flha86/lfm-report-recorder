//! ACC broadcasts a replay clock, not a file path.
use crate::acc::AccState;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

pub fn standard() -> Option<PathBuf> {
    dirs::document_dir().map(|p| p.join("Assetto Corsa Competizione").join("Replay"))
}

#[derive(Clone, Debug)]
pub struct Clock {
    track: String,
    total: f64,
}
impl Clock {
    pub fn from_acc(s: &AccState) -> Option<Self> {
        let r = &s.realtime;
        let track = normalize(&s.track_name);
        let total = r
            .file_duration_ms
            .unwrap_or(r.replay_session_time_ms.max(0.) + r.replay_remaining_ms)
            as f64
            / 1000.;
        (r.replay_playing
            && r.replay_session_time_ms.is_finite()
            && r.replay_remaining_ms > 0.
            && (1.0..86400.).contains(&total)
            && !track.is_empty())
        .then_some(Self { track, total })
    }
    pub fn same_track(&self, b: &Self) -> bool {
        self.track == b.track
    }
    pub fn same(&self, b: &Self) -> bool {
        self.track == b.track && (self.total - b.total).abs() < 0.5
    }
    pub fn description(&self) -> String {
        format!("{} · {:.2} s", self.track, self.total)
    }
    pub fn track_matches(&self, path: &Path) -> bool {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            return false;
        };
        let name = stem.to_ascii_lowercase();
        let stem =
            name.trim_end_matches(|c: char| c == ')' || c.is_ascii_digit() || c == '(' || c == ' ');
        [name.as_str(), stem]
            .iter()
            .any(|n| normalize(n.strip_suffix("_mp").unwrap_or(n)).ends_with(&self.track))
    }
    #[cfg(test)]
    fn matches(&self, path: &Path) -> bool {
        eligible(path)
            && self.track_matches(path)
            && duration(path).is_some_and(|s| (s - self.total).abs() <= 3.)
    }
}
fn normalize(name: &str) -> String {
    let mut name: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    if name.len() > 4
        && name[name.len() - 4..]
            .parse::<u16>()
            .is_ok_and(|year| (2018..=2035).contains(&year))
    {
        name.truncate(name.len() - 4);
    }
    name
}
fn eligible(p: &Path) -> bool {
    p.extension().is_some_and(|s| s.eq_ignore_ascii_case("rpy"))
        && p.file_name().is_some_and(|n| {
            !n.to_string_lossy()
                .to_ascii_lowercase()
                .contains("highlights")
        })
}
pub fn duration(path: &Path) -> Option<f64> {
    let mut bytes = [0; 26];
    std::fs::File::open(path)
        .ok()?
        .read_exact(&mut bytes)
        .ok()?;
    let t = f64::from_le_bytes(bytes[18..26].try_into().ok()?);
    (bytes[..2] == [25, 0] && (1.0..86400.).contains(&t)).then_some(t)
}
#[derive(Debug)]
pub struct SearchError {
    pub message: String,
    pub choices: Vec<(PathBuf, f64)>,
}
pub fn locate(clock: &Clock, roots: Vec<PathBuf>) -> Result<PathBuf, SearchError> {
    let mut dirs = roots;
    let mut alternatives = Vec::new();
    let mut visited = std::collections::HashSet::new();
    let mut choices = Vec::new();
    let mut count = 0;
    while let Some(dir) = dirs.pop() {
        let Ok(root) = dir.canonicalize() else {
            continue;
        };
        if !visited.insert(root) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(ty) = entry.file_type() else { continue };
            let p = entry.path();
            if ty.is_dir() && !p.is_symlink() {
                dirs.push(p);
                continue;
            }
            if !ty.is_file() || !eligible(&p) {
                continue;
            }
            count += 1;
            if let Some(t) = duration(&p) {
                if clock.track_matches(&p) {
                    choices.push((p, t));
                } else if (t - clock.total).abs() <= 3. {
                    alternatives.push((p, t));
                }
            }
        }
    }
    let delta = |t: f64| (t - clock.total).abs();
    choices.sort_by(|a, b| delta(a.1).total_cmp(&delta(b.1)));
    let matches = choices.iter().take_while(|(_, t)| delta(*t) <= 3.).count();
    if matches == 1 {
        return Ok(choices.remove(0).0);
    }
    // ACC can keep reporting the previous circuit even after a reconnect.
    // Prefer a unique duration match over guessing a pre-green offset.
    if matches == 0 && !alternatives.is_empty() {
        if alternatives.len() == 1 {
            return Ok(alternatives.remove(0).0);
        }
        alternatives.sort_by(|a, b| delta(a.1).total_cmp(&delta(b.1)));
        let message = format!(
            "ACC {} · {} files on other tracks within 3 s. Select manually.",
            clock.description(),
            alternatives.len()
        );
        alternatives.truncate(6);
        return Err(SearchError {
            message,
            choices: alternatives,
        });
    }
    // Before green the reported sum can be shorter than the file. Only
    // infer a longer duration if there is exactly one full replay on track.
    if choices.len() == 1 && choices[0].1 > clock.total {
        return Ok(choices.remove(0).0);
    }
    let message = format!(
        "ACC {} · {count} full replay files · {} on track · {matches} within 3 s. Select manually or retry.",
        clock.description(),
        choices.len()
    );
    choices.truncate(6);
    Err(SearchError { message, choices })
}

pub fn identity(p: &Path) -> Option<String> {
    let meta = p.metadata().ok()?;
    let time = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(format!(
        "{}|{}|{time}",
        p.canonicalize().ok()?.display(),
        meta.len()
    ))
}

#[cfg(windows)]
pub fn browse(initial: &Path) -> Result<Option<String>, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let filter: Vec<_> = "ACC replay (*.rpy)\0*.rpy\0\0".encode_utf16().collect();
    let folder: Vec<_> = initial.as_os_str().encode_wide().chain([0]).collect();
    let mut buffer = vec![0u16; 32768];
    // The buffers live through the synchronous native dialog.
    unsafe {
        let mut params: OPENFILENAMEW = std::mem::zeroed();
        params.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        params.hwndOwner = GetForegroundWindow();
        params.lpstrInitialDir = folder.as_ptr();
        params.lpstrFilter = filter.as_ptr();
        params.lpstrFile = buffer.as_mut_ptr();
        params.nMaxFile = buffer.len() as u32;
        params.Flags = OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER;
        if GetOpenFileNameW(&mut params) == 0 {
            let error = CommDlgExtendedError();
            return if error == 0 {
                Ok(None)
            } else {
                Err(format!("File dialog error {error}"))
            };
        }
    }
    let end = buffer.iter().position(|v| *v == 0).unwrap_or(buffer.len());
    Ok(Some(String::from_utf16_lossy(&buffer[..end])))
}
#[cfg(not(windows))]
pub fn browse(_: &Path) -> Result<Option<String>, String> {
    Err("Native file picker requires Windows.".into())
}

#[test]
fn detect_unique_only() {
    let root = std::env::temp_dir().join(format!("lfm-find-{}", std::process::id()));
    let sub = root.join("AutoSave");
    std::fs::create_dir_all(&sub).unwrap();
    let p = sub.join("ACC_261219-091836_O_mercedes_amg_gt3_evo_misano_mp.rpy");
    let mut bytes = [0; 26];
    bytes[0] = 25;
    bytes[18..].copy_from_slice(&2524.545f64.to_le_bytes());
    std::fs::write(&p, bytes).unwrap();
    let mut s = AccState::default();
    s.track_name = "Misano".into();
    s.realtime.replay_session_time_ms = 200000.;
    s.realtime.replay_remaining_ms = 2324545.;
    assert!(Clock::from_acc(&s).is_none());
    s.realtime.replay_playing = true;
    let c = Clock::from_acc(&s).unwrap();
    assert_eq!(locate(&c, vec![root.clone(), sub.clone()]).unwrap(), p);
    s.realtime.replay_remaining_ms += 5000.;
    assert!(!Clock::from_acc(&s).unwrap().matches(&p));
    s.track_name = "Spa".into();
    s.realtime.replay_remaining_ms -= 5000.;
    assert!(!Clock::from_acc(&s).unwrap().matches(&p));
    let copy = root.join("copy_misano.rpy");
    std::fs::copy(&p, &copy).unwrap();
    assert!(locate(&c, vec![root.clone()]).is_err());
    std::fs::remove_file(copy).unwrap();
    std::fs::remove_file(p).unwrap();
    std::fs::remove_dir(sub).unwrap();
    std::fs::remove_dir(root).unwrap();
}

#[test]
#[ignore = "Set ACC_REPLAY_DIR to the two private replay fixtures with their original filenames"]
fn real_replay_headers() {
    let dir = PathBuf::from(std::env::var("ACC_REPLAY_DIR").unwrap());
    for (track, duration, number, index) in [
        ("Red Bull Ring", 423874., 969, 19),
        ("misano", 2524545., 90, 1001),
    ] {
        let mut s = AccState::default();
        s.track_name = track.into();
        s.realtime.replay_playing = true;
        s.realtime.replay_session_time_ms = 130000.;
        s.realtime.replay_remaining_ms = duration - 130000.;
        let path = locate(&Clock::from_acc(&s).unwrap(), vec![dir.clone()]).unwrap();
        let race = crate::scan::read(path.to_str().unwrap()).unwrap();
        assert_eq!(race.car_ids[&number], index);
        if number == 969 {
            s.realtime.replay_session_time_ms = 0.;
            s.realtime.replay_remaining_ms = 364874.;
            let early = Clock::from_acc(&s).unwrap();
            assert_eq!(locate(&early, vec![dir.clone()]).unwrap(), path);
            s.realtime.file_duration_ms = Some((self::duration(&path).unwrap() * 1000.) as f32);
            assert!((s.realtime.current_time_ms() - 59000.).abs() < 5.);
        }
    }
}

#[test]
fn exclude_highlights_before_ranking() {
    let root = std::env::temp_dir().join(format!("lfm-saved-replays-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let clock = Clock {
        track: normalize("Red Bull Ring 2024"),
        total: 426.0,
    };
    let mut bytes = [0; 26];
    bytes[0] = 25;
    let write = |name: &str, t: f64| {
        let p = root.join(name);
        let mut data = bytes;
        data[18..26].copy_from_slice(&t.to_le_bytes());
        std::fs::write(&p, data).unwrap();
        p
    };
    let clip = write(
        "ACC_261216-130302_R_lamborghini_huracan_gt3_evo2_red_bull_ring_highlights.rpy",
        426.,
    );
    let renamed = write("HiGhLiGhTs_red_bull_ring_mp.RPY", 426.);
    let other = write(
        "ACC_261216-090707_O_lamborghini_huracan_gt3_evo2_red_bull_ring.rpy",
        65.,
    );
    let err = locate(&clock, vec![root.clone()]).unwrap_err();
    assert_eq!(err.choices, vec![(other.clone(), 65.)]);
    let full = write(
        "ACC_261216-130302_R_lamborghini_huracan_gt3_evo2_red_bull_ring.rpy",
        423.874,
    );
    assert_eq!(locate(&clock, vec![root.clone()]).unwrap(), full);
    let early = Clock {
        track: clock.track.clone(),
        total: 364.874,
    };
    assert!(locate(&early, vec![root.clone()]).is_err());
    std::fs::remove_file(other).unwrap();
    assert_eq!(locate(&early, vec![root.clone()]).unwrap(), full);
    for p in [full, clip, renamed] {
        std::fs::remove_file(p).unwrap();
    }
    std::fs::remove_dir(root).unwrap();
}

#[test]
#[ignore = "Set ACC_LFM_DIR and ACC_LFM_ID for the private Misano fixtures"]
fn lfm_weekend() {
    let id = std::env::var("ACC_LFM_ID").unwrap();
    let dir = PathBuf::from(std::env::var("ACC_LFM_DIR").unwrap());
    for (phase, duration) in [("_Q_", 981388.), ("_R_", 4060814.)] {
        let clock = Clock {
            track: "misano".into(),
            total: duration / 1000.,
        };
        let path = locate(&clock, vec![dir.clone()]).unwrap();
        assert!(path.file_name().unwrap().to_string_lossy().contains(phase));
        let race = crate::scan::read(path.to_str().unwrap()).unwrap();
        let label = if phase == "_Q_" { "Qualifying" } else { "Race" };
        assert!(
            race.title
                .starts_with(&format!("LFM {id} · Split 1 · {label} · "))
        );
        assert_eq!(race.names.len(), 33);
        assert!((1..=33).all(|n| !race.names[&n].is_empty()));
        assert_eq!(race.car_ids[&19], 1029);
        assert!(!race.items.is_empty());
    }
}

#[test]
#[ignore = "Set ACC_PAUL_DIR to the private Paul Ricard qualifying replay directory"]
fn paul_ricard_qualifying() {
    let dir = PathBuf::from(std::env::var("ACC_PAUL_DIR").unwrap());
    let clock = Clock {
        track: normalize("Paul Ricard"),
        total: 1007.90,
    };
    let path = locate(&clock, vec![dir.clone()]).unwrap();
    let stale = Clock {
        track: normalize("Red Bull Ring"),
        total: 1007.90,
    };
    assert_eq!(locate(&stale, vec![dir]).unwrap(), path);
    let race = crate::scan::read(path.to_str().unwrap()).unwrap();
    assert!(
        race.title
            .starts_with("LFM 336776 · Split 1 · Qualifying · ")
    );
    assert_eq!(race.names.len(), 32);
    assert_eq!(race.car_ids.len(), 32);
}

#[test]
fn stale_track_across_replay_folders() {
    let root = std::env::temp_dir().join(format!("lfm-stale-{}", std::process::id()));
    let temp = root.join("Temp");
    let saved = root.join("saved/LFM/season/series/week/split/qualifying");
    std::fs::create_dir_all(&temp).unwrap();
    std::fs::create_dir_all(&saved).unwrap();
    let write = |p: PathBuf, t: f64| {
        let mut bytes = [0; 26];
        bytes[0] = 25;
        bytes[18..].copy_from_slice(&t.to_le_bytes());
        std::fs::write(&p, bytes).unwrap();
        p
    };
    let old = write(temp.join("ACC_red_bull_ring.rpy"), 423.87);
    let clip = write(temp.join("ACC_highlights_spa.rpy"), 1007.9);
    let paul = write(saved.join("ACC_paul_ricard_mp.rpy"), 1009.69);
    let c = Clock {
        track: normalize("Red Bull Ring"),
        total: 1007.90,
    };
    let search = || locate(&c, vec![root.clone(), temp.clone()]);
    assert_eq!(search().unwrap(), paul);
    let duplicate = write(root.join("ACC_misano.rpy"), 1008.);
    assert_eq!(search().unwrap_err().choices.len(), 2);
    for p in [old, clip, paul, duplicate] {
        std::fs::remove_file(p).unwrap();
    }
    std::fs::remove_dir(temp).unwrap();
    for d in saved.ancestors().take_while(|d| d.starts_with(&root)) {
        std::fs::remove_dir(d).unwrap();
    }
}
