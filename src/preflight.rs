//! Startcheck: prüft vor einer Aufnahme alles, was einen Durchlauf sonst wertlos machen würde
//! (ACC erreichbar, ACC-Fenster da, OBS bereit, richtige Szene, Aufnahmeordner und Speicherplatz).

use crate::acc::AccClient;
use crate::keys;
use crate::obs::Obs;
use crate::recorder::Plan;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    /// Hinweis, Aufnahme geht trotzdem
    Warn,
    /// Aufnahme wird nicht gestartet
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

/// Erstes Problem, das den Start verhindert
pub fn first_failure(items: &[CheckItem]) -> Option<&CheckItem> {
    items.iter().find(|i| i.level == Level::Fail)
}

/// Mindestens frei auf dem Aufnahme-Laufwerk (Bytes)
const MIN_FREE: u64 = 1 << 30;
/// Großzügige Schätzung für die Datenrate einer Aufnahme (Bytes/s, ≈ 40 Mbit/s)
const BYTES_PER_S: u64 = 5_000_000;

/// Wie viel Platz die Aufnahme ungefähr braucht (mit Reserve)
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

/// Führt alle Prüfungen aus. Ist `keep_obs` gesetzt und OBS bereit, wird die Verbindung zurückgegeben,
/// damit die Aufnahme sie weiter nutzen kann.
pub fn run(plan: &Plan, acc: &AccClient, keep_obs: bool) -> (Vec<CheckItem>, Option<Obs>) {
    let mut items = Vec::new();

    // ACC: verbunden und sendet gerade Daten
    let st = acc.snapshot();
    let fresh = st.last_packet.map(|t| t.elapsed() < Duration::from_secs(3)).unwrap_or(false);
    if !st.connected || !fresh {
        items.push(CheckItem::fail("ACC antwortet nicht – läuft ACC und ist ein Replay geöffnet?"));
    } else if st.readonly {
        items.push(CheckItem::fail("ACC-Verbindung ist nur lesend – commandPassword in den Einstellungen prüfen"));
    } else if st.realtime.replay_playing {
        items.push(CheckItem::ok(format!("ACC verbunden · Replay{}", if plan.keyboard_only { " (gespeichert, Steuerung per Tastatur)" } else { "" })));
    } else if plan.keyboard_only {
        items.push(CheckItem::fail("ACC zeigt kein Replay – gespeichertes Replay in ACC öffnen"));
    } else {
        items.push(CheckItem::ok("ACC verbunden · Live-Session (Instant Replay)"));
    }

    // ACC-Fenster: für Tasten, Maus und Replay-Leiste nötig
    let needs_window = plan.keyboard_only || plan.use_bar || plan.views.iter().any(|v| v.f7) || plan.standings_tab_s > 0.0;
    if keys::acc_window_found() {
        items.push(CheckItem::ok("ACC-Fenster gefunden"));
    } else if needs_window {
        items.push(CheckItem::fail("ACC-Fenster nicht gefunden – ACC muss laufen (Tasten und Replay-Leiste gehen an das Fenster)"));
    } else {
        items.push(CheckItem::warn("ACC-Fenster nicht gefunden"));
    }

    if plan.dry_run {
        items.push(CheckItem::ok("Probelauf – OBS wird nicht benötigt"));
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
        Ok((true, _)) => items.push(CheckItem::fail("OBS nimmt bereits auf – laufende Aufnahme zuerst beenden")),
        Ok(_) => items.push(CheckItem::ok("OBS verbunden · bereit zur Aufnahme")),
        Err(e) => items.push(CheckItem::fail(format!("OBS-Status nicht lesbar: {e}"))),
    }
    let (scenes, current, dir) = obs.info().unwrap_or_default();
    if plan.obs_scene.is_empty() {
        if current.is_empty() {
            items.push(CheckItem::ok("OBS-Szene wird nicht geändert"));
        } else {
            items.push(CheckItem::ok(format!("OBS-Szene „{current}“ (wird nicht geändert)")));
        }
    } else if scenes.is_empty() || scenes.contains(&plan.obs_scene) {
        items.push(CheckItem::ok(format!("OBS-Szene „{}“{}", plan.obs_scene, if current == plan.obs_scene { " ist aktiv" } else { " wird aktiviert" })));
    } else {
        items.push(CheckItem::fail(format!(
            "OBS-Szene „{}“ gibt es nicht (vorhanden: {}) – in den Einstellungen neu wählen",
            plan.obs_scene,
            scenes.join(", ")
        )));
    }

    // Aufnahmeordner und Speicherplatz (nur prüfbar, wenn OBS auf diesem Rechner läuft)
    if dir.is_empty() {
        items.push(CheckItem::warn("OBS meldet keinen Aufnahmeordner"));
    } else if !obs_is_local(&plan.obs_host) {
        items.push(CheckItem::ok(format!("Aufnahmeordner {dir} (OBS auf anderem Rechner – nicht geprüft)")));
    } else if !std::path::Path::new(&dir).is_dir() {
        items.push(CheckItem::fail(format!("Aufnahmeordner {dir} existiert nicht – in OBS unter Einstellungen → Ausgabe prüfen")));
    } else {
        let need = needed_bytes(plan);
        match free_bytes(&dir) {
            Some(free) if free < need => items.push(CheckItem::fail(format!(
                "Zu wenig Speicherplatz in {dir}: {} frei, mindestens {} nötig",
                gb(free),
                gb(need)
            ))),
            Some(free) => items.push(CheckItem::ok(format!("Aufnahmeordner {dir} · {} frei", gb(free)))),
            None => items.push(CheckItem::ok(format!("Aufnahmeordner {dir}"))),
        }
    }

    let ready = first_failure(&items).is_none();
    (items, (keep_obs && ready).then_some(obs))
}

/// Freier Speicher für den aktuellen Benutzer auf dem Laufwerk des Ordners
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
