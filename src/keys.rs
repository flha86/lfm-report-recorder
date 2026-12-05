//! Windows-spezifisch: ACC-Fenster in den Vordergrund holen und Tasten (Scancodes) senden.

#[cfg(windows)]
mod imp {
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, SendInput,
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
            // ACC heißt intern "AC2"
            if t == "AC2" || t.starts_with("AC2 ") || t.contains("Assetto Corsa Competizione") {
                *(lparam as *mut HWND) = hwnd;
                return 0;
            }
            1
        }
    }

    pub fn focus_acc() -> bool {
        unsafe {
            let mut found: HWND = std::ptr::null_mut();
            EnumWindows(Some(enum_cb), &mut found as *mut HWND as LPARAM);
            if found.is_null() {
                return false;
            }
            ShowWindow(found, SW_RESTORE);
            SetForegroundWindow(found) != 0
        }
    }

    fn key_event(scan: u16, up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: 0,
                    wScan: scan,
                    dwFlags: KEYEVENTF_SCANCODE | if up { KEYEVENTF_KEYUP } else { 0 },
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
}

#[cfg(not(windows))]
mod imp {
    pub fn focus_acc() -> bool {
        false
    }
    pub fn key_down(_scan: u16) {}
    pub fn key_up(_scan: u16) {}
    pub fn tap(_scan: u16) {}
}

pub use imp::*;

/// Scancode der TAB-Taste (Standings-Übersicht in ACC)
pub const SCAN_TAB: u16 = 0x0F;
