// Adapted from flha86/acc-hud, MIT. Copyright (c) 2026 Florian.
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
