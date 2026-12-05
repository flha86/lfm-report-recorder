//! Globales Tastenkürzel F9 (funktioniert auch, während ACC im Vordergrund ist).

use std::sync::mpsc::{Receiver, channel};

/// Startet einen Hintergrund-Thread, der F9 systemweit registriert. Jeder Druck kommt als
/// Nachricht im Receiver an; `on_press` wird zusätzlich aufgerufen (z. B. um die Oberfläche neu zu zeichnen).
pub fn spawn_f9(on_press: impl Fn() + Send + 'static) -> (Receiver<()>, Result<(), String>) {
    let (tx, rx) = channel();
    let (ok_tx, ok_rx) = channel();
    std::thread::spawn(move || imp::run(tx, ok_tx, on_press));
    let status = ok_rx
        .recv_timeout(std::time::Duration::from_secs(2))
        .unwrap_or_else(|_| Err("Tastenkürzel-Thread antwortet nicht".into()));
    (rx, status)
}

#[cfg(windows)]
mod imp {
    use std::sync::mpsc::Sender;
    use windows_sys::Win32::System::Diagnostics::Debug::Beep;

    pub fn beep(ok: bool) {
        unsafe {
            if ok {
                Beep(1200, 70);
                Beep(1700, 90);
            } else {
                Beep(380, 280);
            }
        }
    }
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_NOREPEAT, RegisterHotKey, VK_F9};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

    pub fn run(tx: Sender<()>, ok: Sender<Result<(), String>>, on_press: impl Fn()) {
        unsafe {
            if RegisterHotKey(std::ptr::null_mut(), 1, MOD_NOREPEAT, VK_F9 as u32) == 0 {
                let _ = ok.send(Err("F9 ist bereits von einem anderen Programm belegt".into()));
                return;
            }
            let _ = ok.send(Ok(()));
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY {
                    if tx.send(()).is_err() {
                        break;
                    }
                    on_press();
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::sync::mpsc::Sender;
    pub fn beep(_ok: bool) {}
    pub fn run(_tx: Sender<()>, ok: Sender<Result<(), String>>, _on_press: impl Fn()) {
        let _ = ok.send(Err("Globale Tastenkürzel nur unter Windows".into()));
    }
}

/// Bestätigungston: zwei kurze hohe Töne bei Erfolg, ein tiefer Ton bei Fehler (läuft im Hintergrund).
pub fn beep(ok: bool) {
    std::thread::spawn(move || imp::beep(ok));
}
