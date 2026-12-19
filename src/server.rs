// Adapted from flha86/acc-hud, MIT. Copyright (c) 2026 Florian.
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Seek, SeekFrom},
    path::Path,
    time::SystemTime,
};

// Read only complete new log lines. Rewind on rotation or truncation.
#[derive(Default)]
pub struct ServerLog {
    created: Option<SystemTime>,
    offset: u64,
    name: Option<String>,
}
impl ServerLog {
    pub fn poll(&mut self, path: &Path) -> Option<String> {
        if self.read(path).is_err() {
            *self = Self::default();
        }
        self.name.clone()
    }
    fn read(&mut self, path: &Path) -> io::Result<()> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        let created = meta.created().ok();
        if self.created != created || meta.len() < self.offset {
            *self = Self {
                created,
                ..Self::default()
            };
        }
        let mut reader = BufReader::new(file);
        reader.seek(SeekFrom::Start(self.offset))?;
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = reader.read_until(b'\n', &mut line)?;
            if n == 0 || line.last() != Some(&b'\n') {
                break;
            }
            self.offset += n as u64;
            let text = String::from_utf8_lossy(&line);
            if let Some((_, tail)) = text.split_once("Connecting to server '") {
                self.name = tail
                    .rsplit_once("' with track ")
                    .map(|(name, _)| name.trim().to_owned())
                    .filter(|s| !s.is_empty() && s.len() < 1024);
            } else if text.contains("Destroying PhysicsEngine") {
                self.name = None;
            }
        }
        Ok(())
    }
}
#[test]
fn server_changes_and_partial_lines() {
    use std::io::Write;
    let path = std::env::temp_dir().join(format!("acc-server-{}.log", std::process::id()));
    let mut log = ServerLog::default();
    let mut f = File::create(&path).unwrap();
    write!(f, "Log: Connecting to server 'LFMR #1' with track spa").unwrap();
    assert_eq!(log.poll(&path), None);
    writeln!(f).unwrap();
    assert_eq!(log.poll(&path).as_deref(), Some("LFMR #1"));
    writeln!(f, "Destroying PhysicsEngine").unwrap();
    assert_eq!(log.poll(&path), None);
    writeln!(f, "Connecting to server 'Sam's Racing' with track misano").unwrap();
    assert_eq!(log.poll(&path).as_deref(), Some("Sam's Racing"));
    drop(f);
    std::fs::write(&path, "new session\n").unwrap();
    assert_eq!(log.poll(&path), None);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(log.poll(&path), None);
}

pub fn lfm(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("lfmpr") {
        return None;
    }
    if !["lowfuelmotorsport", "lfm", "low fuel motorsport"]
        .iter()
        .any(|k| lower.contains(k))
    {
        return None;
    }
    let mut split = None;
    for (_, s) in lower
        .match_indices("split")
        .map(|(i, s)| (i, &lower[i + s.len()..]))
    {
        let digits = s
            .trim_start_matches([' ', ':', '#', '-', '_'])
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>();
        split = digits.parse::<u16>().ok().filter(|n| *n > 0);
    }
    let mut ids = lower
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| (5..=9).contains(&s.len()) && !s.starts_with('0'));
    let id = ids.next()?;
    if ids.any(|s| s != id) {
        return None;
    }
    Some(format!(
        "LFM {id}{}",
        split.map(|n| format!(" · Split {n}")).unwrap_or_default()
    ))
}
pub fn kind(k: u8) -> &'static str {
    match k {
        0 => "Practice",
        1 => "Qualifying",
        2 => "Race",
        _ => "Session",
    }
}
pub fn title(server: Option<&str>, track: &str, k: u8) -> String {
    let name = server
        .and_then(lfm)
        .or_else(|| server.map(str::to_owned))
        .unwrap_or_default();
    let track = if track.is_empty() { "ACC" } else { track };
    let prefix = if name.is_empty() {
        String::new()
    } else {
        format!("{name} · ")
    };
    format!("{prefix}{track} · {} · {}", kind(k), crate::naming::now())
}
#[test]
fn labels() {
    assert!(lfm("Practice 123456 #LFMPREU").is_none());
    assert_eq!(
        lfm("lowfuelmotorsport.com | S24W10 | #353459 | Split 2").as_deref(),
        Some("LFM 353459 · Split 2")
    );
    assert!(lfm("LFM-Livery-System").is_none());
    assert!(lfm("LFM 123456 654321").is_none());
    assert_ne!(title(None, "spa", 1), title(None, "spa", 2));
}
