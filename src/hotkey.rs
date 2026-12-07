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
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};

    /// Spielt eine WAV-Datei aus dem Speicher ab (blockiert bis zum Ende, läuft im Hintergrund-Thread).
    pub fn play_wav(wav: &[u8]) {
        unsafe {
            PlaySoundW(wav.as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_SYNC | SND_NODEFAULT);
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
    pub fn play_wav(_wav: &[u8]) {}
    pub fn run(_tx: Sender<()>, ok: Sender<Result<(), String>>, _on_press: impl Fn()) {
        let _ = ok.send(Err("Globale Tastenkürzel nur unter Windows".into()));
    }
}

/// Bestätigungston: zwei kurze hohe Töne bei Erfolg, ein tiefer Ton bei Fehler (läuft im Hintergrund).
/// `volume` in Prozent (0 = stumm). Der Ton wird selbst erzeugt, weil der Windows-Piepton keine
/// Lautstärke kennt.
pub fn beep(ok: bool, volume: u8) {
    if volume == 0 {
        return;
    }
    let tones: &[(f32, u32)] = if ok { &[(1200.0, 70), (1700.0, 90)] } else { &[(380.0, 280)] };
    let wav = tone_wav(tones, volume.min(100) as f32 / 100.0);
    std::thread::spawn(move || imp::play_wav(&wav));
}

/// Erzeugt eine WAV-Datei (16 Bit, mono) aus Tönen (Frequenz in Hz, Dauer in ms) mit kurzer
/// Ein- und Ausblendung gegen Knacken. `gain` 0..1; die Lautstärke wirkt quadratisch, damit der
/// Regler im unteren Bereich fein genug ist.
pub fn tone_wav(tones: &[(f32, u32)], gain: f32) -> Vec<u8> {
    const RATE: u32 = 44_100;
    let amp = 0.6 * gain.clamp(0.0, 1.0).powi(2) * i16::MAX as f32;
    let mut samples: Vec<i16> = Vec::new();
    for &(freq, ms) in tones {
        let n = (RATE * ms / 1000) as usize;
        let fade = (RATE as usize / 200).min(n / 2); // 5 ms
        for i in 0..n {
            let env = if i < fade {
                i as f32 / fade as f32
            } else if i >= n - fade {
                (n - i) as f32 / fade as f32
            } else {
                1.0
            };
            let v = (2.0 * std::f32::consts::PI * freq * i as f32 / RATE as f32).sin();
            samples.push((v * env * amp) as i16);
        }
    }
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    #[test]
    fn wav_header_and_volume() {
        let loud = super::tone_wav(&[(1000.0, 100)], 1.0);
        let quiet = super::tone_wav(&[(1000.0, 100)], 0.3);
        assert_eq!(&loud[0..4], b"RIFF");
        assert_eq!(&loud[8..16], b"WAVEfmt ");
        assert_eq!(loud.len(), 44 + 4410 * 2);
        let peak = |w: &[u8]| w[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs()).max().unwrap();
        assert!(peak(&quiet) < peak(&loud) / 5);
    }
}
