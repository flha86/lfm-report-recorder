//! Windows-specific: bring the ACC window to the front and send keys (scancodes).

#[cfg(windows)]
mod imp {
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
        KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
        MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
    };
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowRect, SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SetCursorPos,
    };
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
            // ACC is called "AC2" internally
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

    /// Is an ACC window running?
    pub fn acc_window_found() -> bool {
        !find_acc().is_null()
    }

    pub fn acc_foreground() -> bool {
        let hwnd = find_acc();
        !hwnd.is_null() && unsafe { GetForegroundWindow() == hwnd }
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
        // Scancodes > 0xFF mark extended keys (E0 prefix, e.g. arrow keys)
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

    /// Mouse event with absolute coordinates (normalised to the virtual desktop)
    fn mouse_abs(x: i32, y: i32, flags: u32) {
        unsafe {
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2);
            let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2);
            let nx = (((x - vx) as i64 * 65535) / (vw - 1) as i64) as i32;
            let ny = (((y - vy) as i64 * 65535) / (vh - 1) as i64) as i32;
            let i = [INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: nx,
                        dy: ny,
                        mouseData: 0,
                        dwFlags: flags | MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }];
            SendInput(1, i.as_ptr(), std::mem::size_of::<INPUT>() as i32);
        }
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

    /// Brings ACC to the front and reliably puts the mouse pointer in the center of the picture (`y_ratio` of the
    /// window height from the top). The move is sent as a real mouse movement (SendInput) so that
    /// ACC notices it too; SetCursorPos alone only moves the Windows pointer. It only continues once
    /// the pointer is verifiably there.
    /// Returns the target point and the old mouse position, or None without an ACC window.
    fn move_to_free_area(y_ratio: f32) -> Option<((i32, i32), Option<(i32, i32)>)> {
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
            let old = (GetCursorPos(&mut old) != 0).then_some((old.x, old.y));
            if GetForegroundWindow() != hwnd {
                SetForegroundWindow(hwnd);
                thread::sleep(Duration::from_millis(150));
            }
            let x = (r.left + r.right) / 2;
            let y = r.top + ((r.bottom - r.top) as f32 * y_ratio.clamp(0.05, 0.9)) as i32;
            for _ in 0..10 {
                mouse_abs(x, y, 0);
                thread::sleep(Duration::from_millis(30));
                // Small wiggle as a relative movement, in case ACC only evaluates relative mouse data
                mouse_move(1, 0);
                mouse_move(-1, 0);
                SetCursorPos(x, y);
                thread::sleep(Duration::from_millis(40));
                let mut p = POINT { x: 0, y: 0 };
                if GetCursorPos(&mut p) != 0 && (p.x - x).abs() <= 2 && (p.y - y).abs() <= 2 {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(60));
            Some(((x, y), old))
        }
    }

    /// Clicks into the free picture area of ACC (center, `y_ratio` of the window height from the top) to hide
    /// the replay bar. The pointer is reliably moved to the center first and stays there afterwards:
    /// ACC only evaluates the click in the next frame and reads the current pointer position then.
    /// Restoring the pointer immediately made the click land at the old position.
    pub fn click_free_area(y_ratio: f32) -> bool {
        let Some(((x, y), _old)) = move_to_free_area(y_ratio) else {
            return false;
        };
        thread::sleep(Duration::from_millis(120));
        mouse_abs(x, y, MOUSEEVENTF_LEFTDOWN);
        thread::sleep(Duration::from_millis(80));
        mouse_abs(x, y, MOUSEEVENTF_LEFTUP);
        thread::sleep(Duration::from_millis(150));
        true
    }

    /// Turns the mouse wheel in the free picture area of ACC by `notches` notches (positive = up).
    /// The pointer is moved to the center of the picture first so the wheel does not end up in another
    /// window (e.g. the tool).
    pub fn wheel_in_free_area(y_ratio: f32, notches: i32) -> bool {
        if notches == 0 {
            return true;
        }
        if move_to_free_area(y_ratio).is_none() {
            return false;
        }
        thread::sleep(Duration::from_millis(80));
        wheel(notches);
        true
    }

    /// Turns the mouse wheel at the current pointer position by `notches` notches (positive = up).
    pub fn wheel(notches: i32) {
        for _ in 0..notches.abs() {
            let i = [INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        // WHEEL_DELTA = 120 per notch, negative = down
                        mouseData: (120 * notches.signum()) as u32,
                        dwFlags: MOUSEEVENTF_WHEEL,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }];
            unsafe { SendInput(1, i.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
            thread::sleep(Duration::from_millis(120));
        }
    }

    /// Presses and holds the left mouse button in the free picture area of ACC (for the F7 camera).
    /// Returns the old mouse position for restoring.
    pub fn left_down_in_free_area(y_ratio: f32) -> Option<(i32, i32)> {
        let ((x, y), old) = move_to_free_area(y_ratio)?;
        mouse_abs(x, y, MOUSEEVENTF_LEFTDOWN);
        thread::sleep(Duration::from_millis(60));
        old
    }

    pub fn left_up_restore(old: Option<(i32, i32)>) {
        mouse_button(MOUSEEVENTF_LEFTUP);
        thread::sleep(Duration::from_millis(60));
        if let Some((x, y)) = old {
            unsafe { SetCursorPos(x, y) };
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn acc_window_found() -> bool {
        true
    }
    pub fn focus_acc() -> bool {
        false
    }
    pub fn key_down(_scan: u16) {}
    pub fn key_up(_scan: u16) {}
    pub fn tap(_scan: u16) {}
    pub fn mouse_move(_dx: i32, _dy: i32) {}
    pub fn left_down_in_free_area(_y_ratio: f32) -> Option<(i32, i32)> {
        None
    }
    pub fn left_up_restore(_old: Option<(i32, i32)>) {}
    pub fn wheel_in_free_area(_y_ratio: f32, _notches: i32) -> bool {
        true
    }
    pub fn wheel(_notches: i32) {}
    pub fn click_free_area(_y_ratio: f32) -> bool {
        true
    }
}

pub use imp::*;

#[cfg(not(windows))]
pub fn acc_foreground() -> bool { false }

/// Scancode of the TAB key (standings overview in ACC)
pub const SCAN_TAB: u16 = 0x0F;
/// F7 (free camera in ACC)
pub const SCAN_F7: u16 = 0x41;
/// Arrow down (extended key)
pub const SCAN_DOWN: u16 = 0x150;

pub const SCAN_CTRL: u16 = 0x1D;
pub const SCAN_SHIFT: u16 = 0x2A;
pub const SCAN_ALT: u16 = 0x38;

/// Key combination, e.g. Ctrl+Space. `key` is the egui key name ("Space", "P", "F1", "Left" …).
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
            return "not set".into();
        }
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".to_string());
        }
        if self.shift {
            parts.push("Shift".to_string());
        }
        if self.alt {
            parts.push("Alt".to_string());
        }
        parts.push(match self.key.as_str() {
            "Space" => "Space".to_string(),
            "Left" => "Arrow left".to_string(),
            "Right" => "Arrow right".to_string(),
            "Up" => "Arrow up".to_string(),
            "Down" => "Arrow down".to_string(),
            k => k.to_string(),
        });
        parts.join("+")
    }

    /// Presses the combination once (key held for `hold_ms`).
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

/// Scancode (set 1) for an egui key name. Values > 0xFF = extended key.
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
        assert_eq!(k.label(), "Ctrl+Space");
    }
}
