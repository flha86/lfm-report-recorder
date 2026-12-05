//! Windows-spezifisch: ACC-Fenster in den Vordergrund holen und Tasten (Scancodes) senden.

#[cfg(windows)]
mod imp {
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
        KEYEVENTF_SCANCODE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEINPUT,
        SendInput,
    };
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, SetCursorPos};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindow,
    };

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if n <= 0 {
                return 1;
            }
            let title = String::from_utf16_lossy(&buf[..n as usize]);
            let t = title.trim();
            // ACC heißt intern "AC2"
            if t == "AC2" || t.starts_with("AC2 ") || t.contains("Assetto Corsa Competizione") {
                *(lparam as *mut HWND) = hwnd;
                return 0;
            }
            1
        }
    }

    fn find_acc() -> HWND {
        let mut found: HWND = std::ptr::null_mut();
        unsafe { EnumWindows(Some(enum_cb), &mut found as *mut HWND as LPARAM) };
        found
    }

    pub fn focus_acc() -> bool {
        unsafe {
            let found = find_acc();
            if found.is_null() {
                return false;
            }
            ShowWindow(found, SW_RESTORE);
            SetForegroundWindow(found) != 0
        }
    }

    fn key_event(scan: u16, up: bool) -> INPUT {
        // Scancodes > 0xFF markieren erweiterte Tasten (E0-Präfix, z. B. Pfeiltasten)
        let ext = scan > 0xFF;
        let scan = scan & 0xFF;
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: scan,
                    dwFlags: KEYEVENTF_SCANCODE
                        | if up { KEYEVENTF_KEYUP } else { 0 }
                        | if ext { KEYEVENTF_EXTENDEDKEY } else { 0 },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    pub fn key_down(scan: u16) {
        let i = [key_event(scan, false)];
        unsafe { SendInput(1, i.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    }

    pub fn key_up(scan: u16) {
        let i = [key_event(scan, true)];
        unsafe { SendInput(1, i.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    }

    pub fn tap(scan: u16) {
        key_down(scan);
        thread::sleep(Duration::from_millis(60));
        key_up(scan);
    }

    pub fn mouse_move(dx: i32, dy: i32) {
        let i = [INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT { dx, dy, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: 0 },
            },
        }];
        unsafe { SendInput(1, i.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    }

    fn mouse_button(flags: u32) {
        let i = [INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0 },
            },
        }];
        unsafe { SendInput(1, i.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    }

    /// Klickt ins freie Bild von ACC (Mitte, `y_ratio` der Fensterhöhe von oben), um die Replay-Leiste
    /// auszublenden. Die Mausposition wird danach wiederhergestellt.
    pub fn click_free_area(y_ratio: f32) -> bool {
        unsafe {
            let hwnd = find_acc();
            if hwnd.is_null() {
                return false;
            }
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetWindowRect(hwnd, &mut r) == 0 || r.right <= r.left {
                return false;
            }
            let mut old = POINT { x: 0, y: 0 };
            let had_old = GetCursorPos(&mut old) != 0;
            let x = (r.left + r.right) / 2;
            let y = r.top + ((r.bottom - r.top) as f32 * y_ratio.clamp(0.05, 0.9)) as i32;
            SetCursorPos(x, y);
            thread::sleep(Duration::from_millis(60));
            mouse_button(MOUSEEVENTF_LEFTDOWN);
            thread::sleep(Duration::from_millis(50));
            mouse_button(MOUSEEVENTF_LEFTUP);
            thread::sleep(Duration::from_millis(60));
            if had_old {
                SetCursorPos(old.x, old.y);
            }
            true
        }
    }

    /// Drückt die linke Maustaste im freien Bild von ACC und hält sie (für die F7-Kamera).
    /// Rückgabe: alte Mausposition zum Wiederherstellen.
    pub fn left_down_in_free_area(y_ratio: f32) -> Option<(i32, i32)> {
        unsafe {
            let hwnd = find_acc();
            if hwnd.is_null() {
                return None;
            }
            let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            if GetWindowRect(hwnd, &mut r) == 0 || r.right <= r.left {
                return None;
            }
            let mut old = POINT { x: 0, y: 0 };
            GetCursorPos(&mut old);
            let x = (r.left + r.right) / 2;
            let y = r.top + ((r.bottom - r.top) as f32 * y_ratio.clamp(0.05, 0.9)) as i32;
            SetCursorPos(x, y);
            thread::sleep(Duration::from_millis(60));
            mouse_button(MOUSEEVENTF_LEFTDOWN);
            thread::sleep(Duration::from_millis(60));
            Some((old.x, old.y))
        }
    }

    pub fn left_up_restore(old: Option<(i32, i32)>) {
        mouse_button(MOUSEEVENTF_LEFTUP);
        thread::sleep(Duration::from_millis(60));
        if let Some((x, y)) = old {
            unsafe { SetCursorPos(x, y) };
        }
    }

    /// Bewegt die Maus kurz hin und zurück. ACC wechselt dadurch von der Tastatur-Navigation der
    /// Replay-Leiste in den Mausmodus, damit Tasten wie TAB wieder beim Spiel ankommen.
    pub fn nudge_mouse() {
        mouse_move(4, 0);
        thread::sleep(Duration::from_millis(40));
        mouse_move(-4, 0);
        thread::sleep(Duration::from_millis(40));
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn focus_acc() -> bool {
        false
    }
    pub fn key_down(_scan: u16) {}
    pub fn key_up(_scan: u16) {}
    pub fn tap(_scan: u16) {}
    pub fn nudge_mouse() {}
    pub fn mouse_move(_dx: i32, _dy: i32) {}
    pub fn left_down_in_free_area(_y_ratio: f32) -> Option<(i32, i32)> {
        None
    }
    pub fn left_up_restore(_old: Option<(i32, i32)>) {}
    pub fn click_free_area(_y_ratio: f32) -> bool {
        true
    }
}

pub use imp::*;

/// Scancode der TAB-Taste (Standings-Übersicht in ACC)
pub const SCAN_TAB: u16 = 0x0F;
/// F7 (freie Kamera in ACC)
pub const SCAN_F7: u16 = 0x41;
/// Pfeil runter (erweiterte Taste)
pub const SCAN_DOWN: u16 = 0x150;

pub const SCAN_CTRL: u16 = 0x1D;
pub const SCAN_SHIFT: u16 = 0x2A;
pub const SCAN_ALT: u16 = 0x38;

/// Tastenkombination, z. B. Strg+Leertaste. `key` ist der egui-Tastenname ("Space", "P", "F1", "Left" …).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KeyCombo {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: String,
}

impl KeyCombo {
    pub fn is_empty(&self) -> bool {
        self.key.is_empty()
    }

    pub fn label(&self) -> String {
        if self.key.is_empty() {
            return "nicht festgelegt".into();
        }
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Strg".to_string());
        }
        if self.shift {
            parts.push("Umschalt".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        parts.push(match self.key.as_str() {
            "Space" => "Leertaste".to_string(),
            "Left" => "Pfeil links".to_string(),
            "Right" => "Pfeil rechts".to_string(),
            "Up" => "Pfeil hoch".to_string(),
            "Down" => "Pfeil runter".to_string(),
            k => k.to_string(),
        });
        parts.join("+")
    }

    /// Drückt die Kombination einmal (Taste `hold_ms` gehalten).
    pub fn tap(&self, hold_ms: u64) -> bool {
        let Some(scan) = scancode(&self.key) else { return false };
        let mods: Vec<u16> = [(self.ctrl, SCAN_CTRL), (self.shift, SCAN_SHIFT), (self.alt, SCAN_ALT)]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, s)| *s)
            .collect();
        for m in &mods {
            key_down(*m);
        }
        key_down(scan);
        std::thread::sleep(std::time::Duration::from_millis(hold_ms));
        key_up(scan);
        for m in mods.iter().rev() {
            key_up(*m);
        }
        true
    }
}

/// Parst eine Tastenfolge wie "Left Left Enter" oder "Strg+Space Down Enter".
pub fn parse_sequence(seq: &str) -> Result<Vec<KeyCombo>, String> {
    let mut out = Vec::new();
    for token in seq.split_whitespace() {
        let mut k = KeyCombo::default();
        for part in token.split('+') {
            let p = part.trim();
            match p.to_ascii_lowercase().as_str() {
                "ctrl" | "strg" => k.ctrl = true,
                "shift" | "umschalt" => k.shift = true,
                "alt" => k.alt = true,
                "" => {}
                other => {
                    let name = normalize_key(other);
                    if scancode(&name).is_none() {
                        return Err(format!("Unbekannte Taste „{p}“"));
                    }
                    k.key = name;
                }
            }
        }
        if k.key.is_empty() {
            return Err(format!("Keine Taste in „{token}“"));
        }
        out.push(k);
    }
    Ok(out)
}

fn normalize_key(s: &str) -> String {
    match s {
        "links" | "left" | "pfeillinks" => "Left".into(),
        "rechts" | "right" => "Right".into(),
        "hoch" | "up" | "oben" => "Up".into(),
        "runter" | "down" | "unten" => "Down".into(),
        "enter" | "return" | "eingabe" => "Enter".into(),
        "space" | "leertaste" | "leer" => "Space".into(),
        "esc" | "escape" => "Escape".into(),
        "tab" => "Tab".into(),
        "pageup" | "bildauf" => "PageUp".into(),
        "pagedown" | "bildab" => "PageDown".into(),
        "home" | "pos1" => "Home".into(),
        "end" | "ende" => "End".into(),
        other => {
            let mut c = other.chars();
            match c.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
                None => String::new(),
            }
        }
    }
}

/// Spielt eine Tastenfolge ab (zwischen den Tasten `gap_ms` Pause).
pub fn play_sequence(seq: &[KeyCombo], gap_ms: u64) {
    for k in seq {
        k.tap(50);
        std::thread::sleep(std::time::Duration::from_millis(gap_ms));
    }
}

/// Scancode (Set 1) zu einem egui-Tastennamen. Werte > 0xFF = erweiterte Taste.
pub fn scancode(name: &str) -> Option<u16> {
    let letters = "QWERTYUIOP";
    let row2 = "ASDFGHJKL";
    let row3 = "ZXCVBNM";
    if name.len() == 1 {
        let ch = name.chars().next()?.to_ascii_uppercase();
        if let Some(i) = letters.find(ch) {
            return Some(0x10 + i as u16);
        }
        if let Some(i) = row2.find(ch) {
            return Some(0x1E + i as u16);
        }
        if let Some(i) = row3.find(ch) {
            return Some(0x2C + i as u16);
        }
        if ch.is_ascii_digit() {
            let d = ch.to_digit(10)? as u16;
            return Some(if d == 0 { 0x0B } else { 0x01 + d });
        }
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()) {
        return match n {
            1..=10 => Some(0x3A + n),
            11 => Some(0x57),
            12 => Some(0x58),
            _ => None,
        };
    }
    Some(match name {
        "Space" => 0x39,
        "Enter" => 0x1C,
        "Tab" => 0x0F,
        "Backspace" => 0x0E,
        "Escape" => 0x01,
        "Minus" => 0x0C,
        "Equals" | "Plus" => 0x0D,
        "Comma" => 0x33,
        "Period" => 0x34,
        "Slash" => 0x35,
        "Semicolon" => 0x27,
        "Quote" => 0x28,
        "Backtick" => 0x29,
        "Backslash" => 0x2B,
        "OpenBracket" => 0x1A,
        "CloseBracket" => 0x1B,
        "Up" => 0x148,
        "Down" => 0x150,
        "Left" => 0x14B,
        "Right" => 0x14D,
        "PageUp" => 0x149,
        "PageDown" => 0x151,
        "Home" => 0x147,
        "End" => 0x14F,
        "Insert" => 0x152,
        "Delete" => 0x153,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scancodes() {
        assert_eq!(scancode("P"), Some(0x19));
        assert_eq!(scancode("A"), Some(0x1E));
        assert_eq!(scancode("M"), Some(0x32));
        assert_eq!(scancode("1"), Some(0x02));
        assert_eq!(scancode("0"), Some(0x0B));
        assert_eq!(scancode("F1"), Some(0x3B));
        assert_eq!(scancode("F12"), Some(0x58));
        assert_eq!(scancode("Space"), Some(0x39));
        assert_eq!(scancode("Left"), Some(0x14B));
        let k = KeyCombo { ctrl: true, key: "Space".into(), ..Default::default() };
        assert_eq!(k.label(), "Strg+Leertaste");
        let seq = parse_sequence("Left left Strg+Enter f1").unwrap();
        assert_eq!(seq.len(), 4);
        assert_eq!(seq[1].key, "Left");
        assert!(seq[2].ctrl && seq[2].key == "Enter");
        assert_eq!(seq[3].key, "F1");
        assert!(parse_sequence("Links Quatsch").is_err());
    }
}
