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
        let total = (r.replay_session_time_ms as f64 + r.replay_remaining_ms as f64) / 1000.;
        (r.replay_playing
            && r.replay_session_time_ms >= 0.
            && r.replay_remaining_ms > 0.
            && (1.0..86400.).contains(&total)
            && !track.is_empty())
        .then_some(Self { track, total })
    }
    pub fn same(&self, b: &Self) -> bool {
        self.track == b.track && (self.total - b.total).abs() < 0.5
    }
    fn matches(&self, path: &Path) -> bool {
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            return false;
        };
        let name = stem.to_ascii_lowercase();
        let name = name.strip_suffix("_mp").unwrap_or(&name);
        if !normalize(name).ends_with(&self.track) {
            return false;
        }
        let mut bytes = [0; 26];
        if std::fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut bytes))
            .is_err()
            || bytes[..2] != [25, 0]
        {
            return false;
        }
        let duration = f64::from_le_bytes(bytes[18..26].try_into().unwrap());
        (self.total - duration).abs() <= 0.75
    }
}
fn normalize(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub fn locate(clock: &Clock, roots: Vec<PathBuf>) -> Result<PathBuf, String> {
    let mut dirs: Vec<_> = roots.into_iter().map(|p| (p, 0)).collect();
    let mut found = None;
    let mut visited = std::collections::HashSet::new();
    while let Some((dir, depth)) = dirs.pop() {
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
            if ty.is_dir() && depth < 6 {
                dirs.push((p, depth + 1));
                continue;
            }
            if !ty.is_file()
                || !p.extension().is_some_and(|s| s.eq_ignore_ascii_case("rpy"))
                || !clock.matches(&p)
            {
                continue;
            }
            if found.is_some() {
                return Err("Multiple matching replays. Use Browse to choose one.".into());
            }
            found = Some(p);
        }
    }
    found.ok_or_else(|| {
        format!(
            "No unique file for {} ({:.1} s). Use Browse or retry.",
            clock.track, clock.total
        )
    })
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
    }
}
