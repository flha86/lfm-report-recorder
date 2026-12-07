//! Dateiname und Event-Ordner der fertigen Aufnahme aus einer Vorlage mit Platzhaltern.

use crate::config::RecordMode;

/// Standard-Vorlage für den Dateinamen (ohne Endung)
pub const DEFAULT_FILE_TEMPLATE: &str = "Report_{rennen}_{split}_{beteiligte}_{modus}_{zeit}";
/// Standard-Vorlage für den Unterordner pro Event (leer = kein Unterordner)
pub const DEFAULT_FOLDER_TEMPLATE: &str = "{datum}_{event}_{strecke}";

/// Platzhalter mit Erklärung (für die Einstellungen)
pub const PLACEHOLDERS: &[(&str, &str)] = &[
    ("{rennen}", "LFM-Session-ID"),
    ("{split}", "Split, z. B. S1"),
    ("{event}", "Event-Name aus LFM"),
    ("{strecke}", "Strecke"),
    ("{datum}", "Renndatum (JJJJ-MM-TT)"),
    ("{gemeldet}", "gemeldeter Fahrer, z. B. Nr44-Mustermann"),
    ("{ich}", "eigenes Fahrzeug"),
    ("{beteiligte}", "gemeldeter Fahrer vs. zweiter Beteiligter"),
    ("{modus}", "BlaueFlagge / 3Vorfaelle (leer beim Einzelvorfall)"),
    ("{zeit}", "Replay-Zeit des Vorfalls, z. B. 07-18"),
];

/// Alles, was in einen Namen einfließen kann. Fehlende Werte lassen den Platzhalter einfach weg.
#[derive(Clone, Debug, Default)]
pub struct NameInfo {
    pub race_id: Option<u64>,
    pub split: Option<i64>,
    pub event: String,
    pub track: String,
    /// JJJJ-MM-TT
    pub date: String,
    /// (Startnummer, Name); Startnummer 0 = nur der Name
    pub reported: Option<(i32, String)>,
    pub me: Option<(i32, String)>,
    /// Gegenpart des Gemeldeten: als Drittpartei der zweite Beteiligte, sonst ich
    pub other: Option<(i32, String)>,
    pub mode: RecordMode,
    pub incidents: usize,
    /// Replay-Zeit des Vorfalls (s)
    pub time_s: Option<u64>,
}

impl NameInfo {
    /// Beispielwerte für die Vorschau in den Einstellungen
    pub fn example() -> NameInfo {
        NameInfo {
            race_id: Some(352579),
            split: Some(1),
            event: "GT3 Sprint Series".into(),
            track: "Monza".into(),
            date: "2026-12-07".into(),
            reported: Some((44, "Mustermann".into())),
            me: Some((12, "Beispiel".into())),
            other: Some((12, "Beispiel".into())),
            mode: RecordMode::Single,
            incidents: 1,
            time_s: Some(438),
        }
    }
}

fn driver(d: &Option<(i32, String)>) -> String {
    match d {
        // Name ohne Startnummer (von Hand eingetragen, ohne LFM-Entrylist)
        Some((0, name)) => name.trim().to_string(),
        // Ohne Startnummer (nur über „Fokus übernehmen“ zugeordnet): ACC-Fahrzeugindex = -Nummer - 1
        Some((rn, _)) if *rn < 0 => format!("Auto{}", -rn - 1),
        Some((rn, name)) if !name.trim().is_empty() => format!("Nr{rn}-{}", name.trim()),
        Some((rn, _)) => format!("Nr{rn}"),
        None => String::new(),
    }
}

fn value(key: &str, i: &NameInfo) -> Option<String> {
    Some(match key {
        "rennen" => i.race_id.filter(|r| *r != 0).map(|r| r.to_string()).unwrap_or_default(),
        "split" => i.split.filter(|s| *s > 0).map(|s| format!("S{s}")).unwrap_or_default(),
        "event" => i.event.clone(),
        "strecke" => i.track.clone(),
        "datum" => i.date.clone(),
        "gemeldet" => driver(&i.reported),
        "ich" => driver(&i.me),
        "beteiligte" => match (driver(&i.reported), driver(&i.other)) {
            (a, b) if !a.is_empty() && !b.is_empty() => format!("{a}_vs_{b}"),
            (a, b) => format!("{a}{b}"),
        },
        "modus" => match i.mode {
            RecordMode::Blue => "BlaueFlagge".into(),
            RecordMode::Multi => format!("{}Vorfaelle", i.incidents),
            RecordMode::Single => String::new(),
        },
        "zeit" => i.time_s.map(|s| format!("{:02}-{:02}", s / 60, s % 60)).unwrap_or_default(),
        _ => return None,
    })
}

/// Ersetzt die Platzhalter und macht daraus einen sicheren Windows-Dateinamen.
/// Unbekannte Platzhalter bleiben als Text stehen (die Vorschau zeigt das).
pub fn render(template: &str, info: &NameInfo) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let key = after[..close].trim().to_lowercase();
                match value(&key, info) {
                    Some(v) => out.push_str(&v),
                    None => out.push_str(&rest[open..open + close + 2]),
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push_str(&rest[open..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    sanitize(&out)
}

/// Höchstlänge eines Namensteils (Zeichen); Windows erlaubt 255, der ganze Pfad sollte unter 260 bleiben
const MAX_LEN: usize = 100;

/// Sicherer Datei-/Ordnername für Windows: keine verbotenen Zeichen, keine Leerzeichen,
/// keine doppelten oder hängenden Trenner, keine reservierten Gerätenamen, begrenzte Länge.
pub fn sanitize(s: &str) -> String {
    let mapped: String = s
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' | '#' | '%' | '&' => '_',
            ' ' | '\t' => '-',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    // Trenner zusammenfassen: eine Folge aus „_“ und „-“ wird zu „_“, wenn ein „_“ darin ist, sonst zu „-“;
    // Trenner am Anfang und Ende fallen weg (z. B. bei leeren Platzhaltern)
    let mut out = String::with_capacity(mapped.len());
    let mut pending: Option<char> = None;
    for c in mapped.chars() {
        if c == '_' || c == '-' {
            pending = Some(if c == '_' || pending == Some('_') { '_' } else { '-' });
            continue;
        }
        if let Some(p) = pending.take() {
            if !out.is_empty() {
                out.push(p);
            }
        }
        out.push(c);
    }
    let mut out: String = out.trim_matches(|c: char| c == '.' || c == ' ').to_string();
    if out.chars().count() > MAX_LEN {
        out = out.chars().take(MAX_LEN).collect();
        out = out.trim_end_matches(['_', '-', '.', ' ']).to_string();
    }
    let upper = out.split('.').next().unwrap_or("").to_uppercase();
    let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT")) && upper.len() == 4 && upper.as_bytes()[3].is_ascii_digit());
    if reserved {
        out.push('_');
    }
    out
}

/// Heutiges Datum (Ortszeit) als JJJJ-MM-TT – Ersatz, wenn LFM kein Renndatum liefert
#[cfg(windows)]
pub fn today() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

/// Heutiges Datum (UTC) als JJJJ-MM-TT – Ersatz, wenn LFM kein Renndatum liefert
#[cfg(not(windows))]
pub fn today() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Tage seit 1970-01-01 → (Jahr, Monat, Tag), nach H. Hinnant
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_templates() {
        let i = NameInfo::example();
        assert_eq!(render(DEFAULT_FILE_TEMPLATE, &i), "Report_352579_S1_Nr44-Mustermann_vs_Nr12-Beispiel_07-18");
        assert_eq!(render(DEFAULT_FOLDER_TEMPLATE, &i), "2026-12-07_GT3-Sprint-Series_Monza");
    }

    #[test]
    fn missing_values_leave_no_gaps() {
        let i = NameInfo { reported: Some((7, String::new())), time_s: Some(65), mode: RecordMode::Blue, ..Default::default() };
        assert_eq!(render(DEFAULT_FILE_TEMPLATE, &i), "Report_Nr7_BlaueFlagge_01-05");
        assert_eq!(render(DEFAULT_FOLDER_TEMPLATE, &NameInfo::default()), "");
        // nur über „Fokus übernehmen“ zugeordnet: keine Startnummer, ACC-Index 4
        let f = NameInfo { reported: Some((-5, "Fahrzeug ACC-Index 4".into())), other: Some((-1, String::new())), ..Default::default() };
        assert_eq!(render("{beteiligte}", &f), "Auto4_vs_Auto0");
        // von Hand eingetragene Namen: mit LFM samt Nummer, ohne nur der Name
        let h = NameInfo { reported: Some((44, "Max Mustermann".into())), other: Some((0, "Erika Muster".into())), ..Default::default() };
        assert_eq!(render("{beteiligte}", &h), "Nr44-Max-Mustermann_vs_Erika-Muster");
        let m = NameInfo { mode: RecordMode::Multi, incidents: 3, ..Default::default() };
        assert_eq!(render("{modus}", &m), "3Vorfaelle");
    }

    #[test]
    fn unknown_placeholders_and_unsafe_chars() {
        let i = NameInfo { event: "LFM: Pro/Am \"Cup\" #3".into(), ..Default::default() };
        assert_eq!(render("{event}_{gibtsnicht}", &i), "LFM_Pro_Am_Cup_3_{gibtsnicht}");
        assert_eq!(render("{EVENT}", &i), "LFM_Pro_Am_Cup_3");
        assert_eq!(sanitize("  ..Rennen.. "), "Rennen");
        assert_eq!(sanitize("a -- b"), "a-b");
        assert_eq!(sanitize("CON"), "CON_");
        assert_eq!(sanitize("com1.txt"), "com1.txt_");
        assert_eq!(sanitize("Österreich-Ring"), "Österreich-Ring");
        assert_eq!(sanitize(&"x".repeat(300)).len(), 100);
    }

    #[test]
    fn dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_794), (2026, 12, 7));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(today().len(), 10);
    }
}
