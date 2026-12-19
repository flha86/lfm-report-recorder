//! File name and event folder of the finished recording from a template with placeholders.

use crate::config::RecordMode;

/// Default template for the file name (without extension)
pub const DEFAULT_FILE_TEMPLATE: &str = "Report_{race}_{split}_{involved}_{mode}_{time}";
/// Default template for the subfolder per event (empty = no subfolder)
pub const DEFAULT_FOLDER_TEMPLATE: &str = "{date}_{event}_{track}";

/// Placeholders with an explanation (for the settings)
pub const PLACEHOLDERS: &[(&str, &str)] = &[
    ("{race}", "LFM session ID"),
    ("{split}", "split, e.g. S1"),
    ("{event}", "event name from LFM"),
    ("{track}", "track"),
    ("{date}", "race date (YYYY-MM-DD)"),
    ("{reported}", "reported driver, e.g. No44-Doe"),
    ("{me}", "own car"),
    ("{involved}", "reported driver vs. second involved driver"),
    ("{mode}", "BlueFlag / 3Incidents (empty for a single incident)"),
    ("{time}", "replay time of the incident, e.g. 07-18"),
];

/// Everything that can go into a name. Missing values simply drop the placeholder.
#[derive(Clone, Debug, Default)]
pub struct NameInfo {
    pub race_id: Option<u64>,
    pub split: Option<i64>,
    pub event: String,
    pub track: String,
    /// YYYY-MM-DD
    pub date: String,
    /// (race number, name); race number 0 = just the name
    pub reported: Option<(i32, String)>,
    pub me: Option<(i32, String)>,
    /// Counterpart of the reported driver: as a third party the second involved driver, otherwise me
    pub other: Option<(i32, String)>,
    pub mode: RecordMode,
    pub incidents: usize,
    /// Replay time of the incident (s)
    pub time_s: Option<u64>,
}

impl NameInfo {
    /// Sample values for the preview in the settings
    pub fn example() -> NameInfo {
        NameInfo {
            race_id: Some(352579),
            split: Some(1),
            event: "GT3 Sprint Series".into(),
            track: "Monza".into(),
            date: "2026-12-07".into(),
            reported: Some((44, "Doe".into())),
            me: Some((12, "Example".into())),
            other: Some((12, "Example".into())),
            mode: RecordMode::Single,
            incidents: 1,
            time_s: Some(438),
        }
    }
}

fn driver(d: &Option<(i32, String)>) -> String {
    match d {
        // Name without race number (typed by hand, without an LFM entry list)
        Some((0, name)) => name.trim().to_string(),
        // Without race number (only assigned via "Take focus"): ACC car index = -number - 1
        Some((rn, _)) if *rn < 0 => format!("Car{}", -rn - 1),
        Some((rn, name)) if !name.trim().is_empty() => format!("No{rn}-{}", name.trim()),
        Some((rn, _)) => format!("No{rn}"),
        None => String::new(),
    }
}

/// Value of a placeholder. The German names of earlier versions ({rennen}, {strecke}, …) still work,
/// so templates saved with an older version keep rendering.
fn value(key: &str, i: &NameInfo) -> Option<String> {
    Some(match key {
        "race" | "rennen" => i.race_id.filter(|r| *r != 0).map(|r| r.to_string()).unwrap_or_default(),
        "split" => i.split.filter(|s| *s > 0).map(|s| format!("S{s}")).unwrap_or_default(),
        "event" => i.event.clone(),
        "track" | "strecke" => i.track.clone(),
        "date" | "datum" => i.date.clone(),
        "reported" | "gemeldet" => driver(&i.reported),
        "me" | "ich" => driver(&i.me),
        "involved" | "beteiligte" => match (driver(&i.reported), driver(&i.other)) {
            (a, b) if !a.is_empty() && !b.is_empty() => format!("{a}_vs_{b}"),
            (a, b) => format!("{a}{b}"),
        },
        "mode" | "modus" => match i.mode {
            RecordMode::Blue => "BlueFlag".into(),
            RecordMode::Multi => format!("{}Incidents", i.incidents),
            RecordMode::Single => String::new(),
        },
        "time" | "zeit" => i.time_s.map(|s| format!("{:02}-{:02}", s / 60, s % 60)).unwrap_or_default(),
        _ => return None,
    })
}

/// Replaces the placeholders and turns the result into a safe Windows file name.
/// Unknown placeholders stay as text (the preview shows that).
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

/// Maximum length of a name part (characters); Windows allows 255, the whole path should stay below 260
const MAX_LEN: usize = 100;

/// Safe file/folder name for Windows: no forbidden characters, no spaces,
/// no doubled or trailing separators, no reserved device names, limited length.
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
    // Merge separators: a run of "_" and "-" becomes "_" if it contains a "_", otherwise "-";
    // separators at the start and end are dropped (e.g. for empty placeholders)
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

/// Today's date (local time) as YYYY-MM-DD – fallback if LFM provides no race date
#[cfg(windows)]
pub fn today() -> String {
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
}

/// Today's date (UTC) as YYYY-MM-DD – fallback if LFM provides no race date
#[cfg(not(windows))]
pub fn today() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Days since 1970-01-01 → (year, month, day), after H. Hinnant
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
        assert_eq!(render(DEFAULT_FILE_TEMPLATE, &i), "Report_352579_S1_No44-Doe_vs_No12-Example_07-18");
        assert_eq!(render(DEFAULT_FOLDER_TEMPLATE, &i), "2026-12-07_GT3-Sprint-Series_Monza");
    }

    #[test]
    fn missing_values_leave_no_gaps() {
        let i = NameInfo { reported: Some((7, String::new())), time_s: Some(65), mode: RecordMode::Blue, ..Default::default() };
        assert_eq!(render(DEFAULT_FILE_TEMPLATE, &i), "Report_No7_BlueFlag_01-05");
        assert_eq!(render(DEFAULT_FOLDER_TEMPLATE, &NameInfo::default()), "");
        // only assigned via "Take focus": no race number, ACC index 4
        let f = NameInfo { reported: Some((-5, "Car ACC index 4".into())), other: Some((-1, String::new())), ..Default::default() };
        assert_eq!(render("{involved}", &f), "Car4_vs_Car0");
        // names typed by hand: with LFM including the number, without it just the name
        let h = NameInfo { reported: Some((44, "John Doe".into())), other: Some((0, "Jane Example".into())), ..Default::default() };
        assert_eq!(render("{involved}", &h), "No44-John-Doe_vs_Jane-Example");
        let m = NameInfo { mode: RecordMode::Multi, incidents: 3, ..Default::default() };
        assert_eq!(render("{mode}", &m), "3Incidents");
        // German placeholder names from earlier versions still work
        assert_eq!(render("Report_{rennen}_{split}_{beteiligte}_{modus}_{zeit}", &NameInfo::example()), render(DEFAULT_FILE_TEMPLATE, &NameInfo::example()));
        assert_eq!(render("{datum}_{event}_{strecke}", &NameInfo::example()), render(DEFAULT_FOLDER_TEMPLATE, &NameInfo::example()));
    }

    #[test]
    fn unknown_placeholders_and_unsafe_chars() {
        let i = NameInfo { event: "LFM: Pro/Am \"Cup\" #3".into(), ..Default::default() };
        assert_eq!(render("{event}_{doesnotexist}", &i), "LFM_Pro_Am_Cup_3_{doesnotexist}");
        assert_eq!(render("{EVENT}", &i), "LFM_Pro_Am_Cup_3");
        assert_eq!(sanitize("  ..Race.. "), "Race");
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

pub fn now() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { GetLocalTime(&mut t) };
        format!("{:04}-{:02}-{:02} {:02}:{:02}", t.wYear,t.wMonth,t.wDay,t.wHour,t.wMinute)
    }
    #[cfg(not(windows))]
    {
        let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
        format!("{} {:02}:{:02} UTC",today(),s/3600%24,s/60%60)
    }
}
