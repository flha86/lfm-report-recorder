//! Client für die ACC Broadcasting API (UDP).
//!
//! Protokoll nach dem offiziellen Kunos-SDK (ksBroadcastingNetwork, Protokollversion 4).
//! Aktivierung in ACC: Dokumente\Assetto Corsa Competizione\Config\broadcasting.json

use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::net::UdpSocket;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use crate::lock::LockExt;
use std::thread;
use std::time::{Duration, Instant};

const PROTOCOL_VERSION: u8 = 4;

// Ausgehende Nachrichten
const REGISTER_COMMAND_APPLICATION: u8 = 1;
const UNREGISTER_COMMAND_APPLICATION: u8 = 9;
const REQUEST_ENTRY_LIST: u8 = 10;
const REQUEST_TRACK_DATA: u8 = 11;
const CHANGE_HUD_PAGE: u8 = 49;
const CHANGE_FOCUS: u8 = 50;
const INSTANT_REPLAY_REQUEST: u8 = 51;

// Eingehende Nachrichten
const IN_REGISTRATION_RESULT: u8 = 1;
const IN_REALTIME_UPDATE: u8 = 2;
const IN_REALTIME_CAR_UPDATE: u8 = 3;
const IN_ENTRY_LIST: u8 = 4;
const IN_TRACK_DATA: u8 = 5;
const IN_ENTRY_LIST_CAR: u8 = 6;

#[derive(Clone, Debug, Default)]
pub struct AccCar {
    pub car_index: u16,
    pub race_number: i32,
    pub car_model: u8,
    pub team_name: String,
    pub drivers: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Realtime {
    pub session_time_ms: f32,
    pub focused_car_index: i32,
    pub camera_set: String,
    pub camera: String,
    pub hud_page: String,
    pub replay_playing: bool,
    pub replay_session_time_ms: f32,
    pub replay_remaining_ms: f32,
    /// Zeitpunkt, zu dem dieses Update empfangen wurde
    pub received: Option<Instant>,
}

impl Realtime {
    /// Aktuelle Position im Replay (bzw. Sessionzeit, falls kein Replay läuft), in ms.
    pub fn current_time_ms(&self) -> f32 {
        if self.replay_playing && self.replay_session_time_ms > 0.0 {
            self.replay_session_time_ms
        } else {
            self.session_time_ms
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct AccState {
    pub connected: bool,
    pub connection_id: i32,
    pub readonly: bool,
    pub error: Option<String>,
    pub track_name: String,
    /// Kamerasets -> Kameras, wie von ACC gemeldet
    pub camera_sets: BTreeMap<String, Vec<String>>,
    pub hud_pages: Vec<String>,
    pub cars: BTreeMap<u16, AccCar>,
    pub realtime: Realtime,
    pub last_packet: Option<Instant>,
    /// Empfangene Pakete je Nachrichtentyp (Diagnose)
    pub packet_counts: [u32; 8],
    /// Wie oft die Entry-List bei ACC angefordert wurde (Diagnose)
    pub entry_list_requests: u32,
    /// Zuletzt aufgetretener Paketfehler (Diagnose, auch bei bestehender Verbindung)
    pub last_parse_error: Option<String>,
}

impl AccState {
    /// Fahrzeuge, für die ACC bereits Startnummer bzw. Fahrer geliefert hat
    pub fn known_cars(&self) -> usize {
        self.cars
            .values()
            .filter(|c| c.race_number > 0 || !c.drivers.is_empty())
            .count()
    }
}

impl AccState {
    pub fn car_index_for_race_number(&self, race_number: i32) -> Option<u16> {
        self.cars
            .values()
            .find(|c| c.race_number == race_number)
            .map(|c| c.car_index)
    }
}

#[derive(Clone, Debug)]
pub struct AccConfig {
    pub host: String,
    pub port: u16,
    pub connection_password: String,
    pub command_password: String,
}

/// Verbindung zur ACC Broadcasting API. Ein Hintergrund-Thread empfängt die Pakete
/// und hält `state` aktuell; Befehle können von jedem Thread gesendet werden.
pub struct AccClient {
    socket: UdpSocket,
    pub state: Arc<Mutex<AccState>>,
    stop: Arc<AtomicBool>,
    register_packet: Vec<u8>,
}

impl AccClient {
    pub fn connect(cfg: &AccConfig) -> Result<Arc<AccClient>, String> {
        let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind: {e}"))?;
        socket
            .connect((cfg.host.as_str(), cfg.port))
            .map_err(|e| format!("UDP connect {}:{}: {e}", cfg.host, cfg.port))?;
        socket
            .set_read_timeout(Some(Duration::from_millis(500)))
            .ok();

        let client = Arc::new(AccClient {
            socket,
            state: Arc::new(Mutex::new(AccState::default())),
            stop: Arc::new(AtomicBool::new(false)),
            register_packet: build_register(
                "LFM Report Recorder",
                &cfg.connection_password,
                100,
                &cfg.command_password,
            ),
        });

        client.send(&client.register_packet)?;

        let reader = client.clone();
        thread::spawn(move || reader.receive_loop());
        Ok(client)
    }

    pub fn disconnect(&self) {
        let id = self.state.lock_ok().connection_id;
        let mut b = Vec::new();
        b.push(UNREGISTER_COMMAND_APPLICATION);
        b.extend_from_slice(&id.to_le_bytes());
        let _ = self.send(&b);
        self.stop.store(true, Ordering::SeqCst);
    }

    fn send(&self, data: &[u8]) -> Result<(), String> {
        self.socket
            .send(data)
            .map(|_| ())
            .map_err(|e| format!("UDP senden: {e}"))
    }

    fn connection_id(&self) -> Result<i32, String> {
        let s = self.state.lock_ok();
        if !s.connected {
            return Err("Nicht mit ACC verbunden".into());
        }
        Ok(s.connection_id)
    }

    pub fn request_entry_list(&self) -> Result<(), String> {
        let id = self.connection_id()?;
        self.send(&simple_request(REQUEST_ENTRY_LIST, id))
    }

    pub fn request_track_data(&self) -> Result<(), String> {
        let id = self.connection_id()?;
        self.send(&simple_request(REQUEST_TRACK_DATA, id))
    }

    pub fn change_focus(
        &self,
        car_index: Option<u16>,
        camera: Option<(&str, &str)>,
    ) -> Result<(), String> {
        let id = self.connection_id()?;
        self.send(&build_change_focus(id, car_index, camera))
    }

    pub fn change_hud_page(&self, page: &str) -> Result<(), String> {
        let id = self.connection_id()?;
        let mut b = vec![CHANGE_HUD_PAGE];
        b.extend_from_slice(&id.to_le_bytes());
        write_string(&mut b, page);
        self.send(&b)
    }

    /// Startet ein Instant Replay ab `start_ms` (Sessionzeit) für `duration_ms`.
    pub fn instant_replay(
        &self,
        start_ms: f32,
        duration_ms: f32,
        car_index: i32,
        camera_set: &str,
        camera: &str,
    ) -> Result<(), String> {
        let id = self.connection_id()?;
        self.send(&build_instant_replay(
            id,
            start_ms,
            duration_ms,
            car_index,
            camera_set,
            camera,
        ))
    }

    pub fn snapshot(&self) -> AccState {
        self.state.lock_ok().clone()
    }

    fn receive_loop(self: Arc<Self>) {
        let mut buf = vec![0u8; 65536];
        let mut last_register = Instant::now();
        let mut last_entry_request = Instant::now() - Duration::from_secs(10);
        while !self.stop.load(Ordering::SeqCst) {
            // Solange keine Verbindung besteht, Registrierung alle 2 s wiederholen (ACC evtl. noch nicht gestartet)
            if !self.state.lock_ok().connected && last_register.elapsed() > Duration::from_secs(2) {
                let _ = self.send(&self.register_packet);
                last_register = Instant::now();
            }
            match self.socket.recv(&mut buf) {
                Ok(n) => {
                    let mut st = self.state.lock_ok();
                    st.last_packet = Some(Instant::now());
                    let was_connected = st.connected;
                    let need_entry_list = match handle_packet(&buf[..n], &mut st) {
                        Ok(need) => need,
                        Err(e) => {
                            st.last_parse_error = Some(format!("Typ {}: {e}", buf[0]));
                            if !st.connected {
                                st.error = Some(format!("Paketfehler: {e}"));
                            }
                            false
                        }
                    };
                    let just_connected = !was_connected && st.connected;
                    let id = st.connection_id;
                    // Wie im SDK: Entry-List erneut anfordern, wenn Car-Updates für unbekannte Fahrzeuge
                    // kommen (max. 1× pro Sekunde). In Replays ist die Liste beim Verbinden oft noch leer.
                    let request_entries = st.connected
                        && (just_connected
                            || (need_entry_list && last_entry_request.elapsed() > Duration::from_secs(1)));
                    if request_entries {
                        st.entry_list_requests += 1;
                        last_entry_request = Instant::now();
                    }
                    drop(st);
                    if request_entries {
                        let _ = self.send(&simple_request(REQUEST_ENTRY_LIST, id));
                    }
                    if just_connected {
                        let _ = self.send(&simple_request(REQUEST_TRACK_DATA, id));
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => {
                    // Unter Windows liefert recv bei ICMP "port unreachable" einen Fehler (ACC nicht offen)
                    let mut st = self.state.lock_ok();
                    if !st.connected {
                        st.error = Some(format!("Keine Antwort von ACC ({e})"));
                    }
                    drop(st);
                    thread::sleep(Duration::from_millis(300));
                }
            }
            // Verbindung als getrennt betrachten, wenn länger nichts kam
            let mut st = self.state.lock_ok();
            if st.connected {
                if let Some(t) = st.last_packet {
                    if t.elapsed() > Duration::from_secs(5) {
                        st.connected = false;
                        st.error = Some("Verbindung zu ACC verloren (keine Daten seit 5 s)".into());
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Nachrichten bauen
// ---------------------------------------------------------------------------

fn write_string(b: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    b.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    b.extend_from_slice(bytes);
}

fn simple_request(kind: u8, connection_id: i32) -> Vec<u8> {
    let mut b = vec![kind];
    b.extend_from_slice(&connection_id.to_le_bytes());
    b
}

pub fn build_register(
    display_name: &str,
    connection_password: &str,
    update_interval_ms: i32,
    command_password: &str,
) -> Vec<u8> {
    let mut b = vec![REGISTER_COMMAND_APPLICATION, PROTOCOL_VERSION];
    write_string(&mut b, display_name);
    write_string(&mut b, connection_password);
    b.extend_from_slice(&update_interval_ms.to_le_bytes());
    write_string(&mut b, command_password);
    b
}

pub fn build_change_focus(
    connection_id: i32,
    car_index: Option<u16>,
    camera: Option<(&str, &str)>,
) -> Vec<u8> {
    let mut b = vec![CHANGE_FOCUS];
    b.extend_from_slice(&connection_id.to_le_bytes());
    match car_index {
        Some(i) => {
            b.push(1);
            b.extend_from_slice(&i.to_le_bytes());
        }
        None => b.push(0),
    }
    match camera {
        Some((set, cam)) if !set.is_empty() && !cam.is_empty() => {
            b.push(1);
            write_string(&mut b, set);
            write_string(&mut b, cam);
        }
        _ => b.push(0),
    }
    b
}

pub fn build_instant_replay(
    connection_id: i32,
    start_ms: f32,
    duration_ms: f32,
    car_index: i32,
    camera_set: &str,
    camera: &str,
) -> Vec<u8> {
    let mut b = vec![INSTANT_REPLAY_REQUEST];
    b.extend_from_slice(&connection_id.to_le_bytes());
    b.extend_from_slice(&start_ms.to_le_bytes());
    b.extend_from_slice(&duration_ms.to_le_bytes());
    b.extend_from_slice(&car_index.to_le_bytes());
    write_string(&mut b, camera_set);
    write_string(&mut b, camera);
    b
}

// ---------------------------------------------------------------------------
// Nachrichten lesen
// ---------------------------------------------------------------------------

struct Reader<'a>(Cursor<&'a [u8]>);

impl<'a> Reader<'a> {
    fn u8(&mut self) -> Result<u8, String> {
        let mut x = [0u8; 1];
        self.0.read_exact(&mut x).map_err(|e| e.to_string())?;
        Ok(x[0])
    }
    fn u16(&mut self) -> Result<u16, String> {
        let mut x = [0u8; 2];
        self.0.read_exact(&mut x).map_err(|e| e.to_string())?;
        Ok(u16::from_le_bytes(x))
    }
    fn i32(&mut self) -> Result<i32, String> {
        let mut x = [0u8; 4];
        self.0.read_exact(&mut x).map_err(|e| e.to_string())?;
        Ok(i32::from_le_bytes(x))
    }
    fn f32(&mut self) -> Result<f32, String> {
        let mut x = [0u8; 4];
        self.0.read_exact(&mut x).map_err(|e| e.to_string())?;
        Ok(f32::from_le_bytes(x))
    }
    fn string(&mut self) -> Result<String, String> {
        let len = self.u16()? as usize;
        let mut v = vec![0u8; len];
        self.0.read_exact(&mut v).map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&v).into_owned())
    }
}

/// Verarbeitet ein Paket. Rückgabe `true`, wenn die Entry-List neu angefordert werden sollte.
pub fn handle_packet(data: &[u8], st: &mut AccState) -> Result<bool, String> {
    let mut r = Reader(Cursor::new(data));
    let kind = r.u8()?;
    if let Some(c) = st.packet_counts.get_mut(kind as usize) {
        *c += 1;
    }
    let mut need_entry_list = false;
    match kind {
        IN_REGISTRATION_RESULT => {
            let connection_id = r.i32()?;
            let success = r.u8()? > 0;
            let readonly = r.u8()? == 0;
            let err = r.string()?;
            if success {
                st.connected = true;
                st.connection_id = connection_id;
                st.readonly = readonly;
                st.error = if readonly {
                    Some("Verbunden, aber nur lesend – commandPassword prüfen".into())
                } else {
                    None
                };
            } else {
                st.connected = false;
                st.error = Some(format!("ACC hat die Registrierung abgelehnt: {err}"));
            }
        }
        IN_REALTIME_UPDATE => {
            let _event_index = r.u16()?;
            let _session_index = r.u16()?;
            let _session_type = r.u8()?;
            let _phase = r.u8()?;
            let session_time = r.f32()?;
            let _session_end = r.f32()?;
            let focused = r.i32()?;
            let camera_set = r.string()?;
            let camera = r.string()?;
            let hud = r.string()?;
            let replay = r.u8()? > 0;
            let (rst, rrem) = if replay {
                (r.f32()?, r.f32()?)
            } else {
                (0.0, 0.0)
            };
            st.realtime = Realtime {
                session_time_ms: session_time,
                focused_car_index: focused,
                camera_set,
                camera,
                hud_page: hud,
                replay_playing: replay,
                replay_session_time_ms: rst,
                replay_remaining_ms: rrem,
                received: Some(Instant::now()),
            };
        }
        IN_ENTRY_LIST => {
            let _conn = r.i32()?;
            let count = r.u16()?;
            let mut indices = Vec::new();
            for _ in 0..count {
                indices.push(r.u16()?);
            }
            // Fahrzeuge, die nicht mehr in der Liste sind, entfernen
            st.cars.retain(|k, _| indices.contains(k));
            for i in indices {
                st.cars.entry(i).or_insert_with(|| AccCar {
                    car_index: i,
                    ..Default::default()
                });
            }
        }
        IN_ENTRY_LIST_CAR => {
            let car_index = r.u16()?;
            let car_model = r.u8()?;
            let team_name = r.string()?;
            let race_number = r.i32()?;
            let _cup = r.u8()?;
            let _current_driver = r.u8()?;
            let _nationality = r.u16()?;
            let n = r.u8()?;
            let mut drivers = Vec::new();
            for _ in 0..n {
                let first = r.string()?;
                let last = r.string()?;
                let _short = r.string()?;
                let _cat = r.u8()?;
                let _nat = r.u16()?;
                drivers.push(format!("{first} {last}").trim().to_string());
            }
            st.cars.insert(
                car_index,
                AccCar {
                    car_index,
                    race_number,
                    car_model,
                    team_name,
                    drivers,
                },
            );
        }
        IN_TRACK_DATA => {
            let _conn = r.i32()?;
            st.track_name = r.string()?;
            let _track_id = r.i32()?;
            let _meters = r.i32()?;
            let sets = r.u8()?;
            st.camera_sets.clear();
            for _ in 0..sets {
                let name = r.string()?;
                let n = r.u8()?;
                let mut cams = Vec::new();
                for _ in 0..n {
                    cams.push(r.string()?);
                }
                st.camera_sets.insert(name, cams);
            }
            let pages = r.u8()?;
            st.hud_pages.clear();
            for _ in 0..pages {
                st.hud_pages.push(r.string()?);
            }
        }
        IN_REALTIME_CAR_UPDATE => {
            let car_index = r.u16()?;
            let _driver_index = r.u16()?;
            let driver_count = r.u8()?;
            // Rest (Position, Runden, Zeiten) wird nicht benötigt
            need_entry_list = match st.cars.get(&car_index) {
                None => true,
                Some(c) => c.drivers.len() != driver_count as usize,
            };
        }
        _ => {} // Broadcasting-Events werden nicht benötigt
    }
    Ok(need_entry_list)
}

// ---------------------------------------------------------------------------
// broadcasting.json
// ---------------------------------------------------------------------------

pub fn broadcasting_json_path() -> Option<PathBuf> {
    dirs::document_dir().map(|d| {
        d.join("Assetto Corsa Competizione")
            .join("Config")
            .join("broadcasting.json")
    })
}

/// ACC speichert seine JSON-Dateien meist als UTF-16 LE.
fn decode_acc_json(bytes: &[u8]) -> String {
    let utf16 = bytes.len() >= 2
        && ((bytes[0] == 0xFF && bytes[1] == 0xFE) || bytes.iter().skip(1).step_by(2).take(8).all(|b| *b == 0));
    if utf16 {
        let start = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE { 2 } else { 0 };
        let units: Vec<u16> = bytes[start..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        let s = String::from_utf8_lossy(bytes).into_owned();
        s.trim_start_matches('\u{feff}').to_string()
    }
}

#[derive(Debug, Clone, Default)]
pub struct BroadcastingJson {
    pub port: u16,
    pub connection_password: String,
    pub command_password: String,
}

pub fn read_broadcasting_json() -> Result<BroadcastingJson, String> {
    let path = broadcasting_json_path().ok_or("Dokumente-Ordner nicht gefunden")?;
    let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = decode_acc_json(&bytes);
    let v: serde_json::Value =
        serde_json::from_str(text.trim_matches('\0')).map_err(|e| format!("JSON: {e}"))?;
    Ok(BroadcastingJson {
        port: v["updListenerPort"].as_u64().unwrap_or(0) as u16,
        connection_password: v["connectionPassword"].as_str().unwrap_or("").to_string(),
        command_password: v["commandPassword"].as_str().unwrap_or("").to_string(),
    })
}

/// Schreibt eine broadcasting.json (UTF-16 LE wie von ACC erwartet). ACC muss danach neu gestartet werden.
pub fn write_broadcasting_json(cfg: &BroadcastingJson) -> Result<PathBuf, String> {
    let path = broadcasting_json_path().ok_or("Dokumente-Ordner nicht gefunden")?;
    let json = serde_json::json!({
        "updListenerPort": cfg.port,
        "connectionPassword": cfg.connection_password,
        "commandPassword": cfg.command_password,
    });
    let text = serde_json::to_string_pretty(&json).unwrap();
    let mut out = vec![0xFF, 0xFE];
    for u in text.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    // Das Original nur einmal sichern: ein vorhandenes Backup wird nie überschrieben,
    // sonst wäre es nach dem zweiten Schreiben verloren
    let backup = path.with_extension("json.bak");
    if path.exists() && !backup.exists() {
        std::fs::copy(&path, &backup)
            .map_err(|e| format!("Backup {} konnte nicht angelegt werden: {e}", backup.display()))?;
    }
    std::fs::write(&path, out).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(b: &mut Vec<u8>, x: &str) {
        write_string(b, x)
    }

    #[test]
    fn register_layout() {
        let b = build_register("A", "pw", 100, "cmd");
        assert_eq!(b[0], 1);
        assert_eq!(b[1], 4);
        assert_eq!(&b[2..4], &1u16.to_le_bytes());
        assert_eq!(b[4], b'A');
        assert_eq!(&b[5..7], &2u16.to_le_bytes());
        assert_eq!(&b[9..13], &100i32.to_le_bytes());
    }

    #[test]
    fn instant_replay_layout() {
        let b = build_instant_replay(7, 1000.0, 2000.0, 3, "Drivable", "Chase");
        assert_eq!(b[0], 51);
        assert_eq!(&b[1..5], &7i32.to_le_bytes());
        assert_eq!(&b[5..9], &1000f32.to_le_bytes());
        assert_eq!(&b[9..13], &2000f32.to_le_bytes());
        assert_eq!(&b[13..17], &3i32.to_le_bytes());
    }

    #[test]
    fn parse_registration_and_realtime() {
        let mut st = AccState::default();
        let mut p = vec![1u8];
        p.extend_from_slice(&5i32.to_le_bytes());
        p.push(1);
        p.push(1);
        s(&mut p, "");
        handle_packet(&p, &mut st).unwrap();
        assert!(st.connected && !st.readonly && st.connection_id == 5);

        let mut p = vec![2u8];
        p.extend_from_slice(&0u16.to_le_bytes());
        p.extend_from_slice(&0u16.to_le_bytes());
        p.push(10);
        p.push(5);
        p.extend_from_slice(&123456f32.to_le_bytes());
        p.extend_from_slice(&0f32.to_le_bytes());
        p.extend_from_slice(&2i32.to_le_bytes());
        s(&mut p, "Drivable");
        s(&mut p, "Chase");
        s(&mut p, "Basic HUD");
        p.push(1);
        p.extend_from_slice(&60000f32.to_le_bytes());
        p.extend_from_slice(&5000f32.to_le_bytes());
        p.extend_from_slice(&[0u8; 40]); // Rest wird ignoriert
        handle_packet(&p, &mut st).unwrap();
        assert!(st.realtime.replay_playing);
        assert_eq!(st.realtime.current_time_ms(), 60000.0);
        assert_eq!(st.realtime.camera, "Chase");
    }

    #[test]
    fn parse_entry_car_and_track() {
        let mut st = AccState::default();
        let mut p = vec![6u8];
        p.extend_from_slice(&3u16.to_le_bytes());
        p.push(32);
        s(&mut p, "Team");
        p.extend_from_slice(&77i32.to_le_bytes());
        p.push(0);
        p.push(0);
        p.extend_from_slice(&0u16.to_le_bytes());
        p.push(1);
        s(&mut p, "Max");
        s(&mut p, "Muster");
        s(&mut p, "MUS");
        p.push(0);
        p.extend_from_slice(&0u16.to_le_bytes());
        handle_packet(&p, &mut st).unwrap();
        assert_eq!(st.car_index_for_race_number(77), Some(3));
        assert_eq!(st.cars[&3].drivers[0], "Max Muster");

        let mut p = vec![5u8];
        p.extend_from_slice(&1i32.to_le_bytes());
        s(&mut p, "spa");
        p.extend_from_slice(&1i32.to_le_bytes());
        p.extend_from_slice(&7004i32.to_le_bytes());
        p.push(1);
        s(&mut p, "Drivable");
        p.push(2);
        s(&mut p, "Chase");
        s(&mut p, "Cockpit");
        p.push(1);
        s(&mut p, "Basic HUD");
        handle_packet(&p, &mut st).unwrap();
        assert_eq!(st.camera_sets["Drivable"], vec!["Chase", "Cockpit"]);
        assert_eq!(st.hud_pages, vec!["Basic HUD"]);
    }

    #[test]
    fn decode_utf16() {
        let text = "{\"updListenerPort\": 9000}";
        let mut b = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            b.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_acc_json(&b), text);
        assert_eq!(decode_acc_json(text.as_bytes()), text);
    }
}
