//! Client for the ACC broadcasting API (UDP).
//!
//! Protocol as in the official Kunos SDK (ksBroadcastingNetwork, protocol version 4).
//! Enabled in ACC via: Documents\Assetto Corsa Competizione\Config\broadcasting.json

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

// Outgoing messages
const REGISTER_COMMAND_APPLICATION: u8 = 1;
const UNREGISTER_COMMAND_APPLICATION: u8 = 9;
const REQUEST_ENTRY_LIST: u8 = 10;
const REQUEST_TRACK_DATA: u8 = 11;
const CHANGE_HUD_PAGE: u8 = 49;
const CHANGE_FOCUS: u8 = 50;
const INSTANT_REPLAY_REQUEST: u8 = 51;

// Incoming messages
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
    pub file_duration_ms: Option<f32>,
    /// When this update was received
    pub received: Option<Instant>,
}

impl Realtime {
    /// Current position in the replay (or the session time if no replay is playing), in ms.
    pub fn current_time_ms(&self) -> f32 {
        if !self.replay_playing {
            return self.session_time_ms;
        }
        // The session clock may count down before green or reset at a phase boundary.
        // File frames and incident times use the beginning of the saved replay.
        if let Some(duration) = self.file_duration_ms {
            return self.file_position(duration).unwrap_or(0.);
        }
        self.replay_session_time_ms.max(0.)
    }

    pub fn file_position(&self, duration: f32) -> Option<f32> {
        let left = self.replay_remaining_ms;
        (self.replay_playing && left > 0. && left <= duration + 500.)
            .then(|| (duration - left).max(0.))
    }
}

#[derive(Clone, Debug, Default)]
pub struct AccState {
    pub connected: bool,
    pub session_key: (u16,u16,u8),
    pub incidents: Vec<crate::incidents::Signal>,
    pub connection_id: i32,
    pub readonly: bool,
    pub error: Option<String>,
    pub track_name: String,
    /// Camera sets -> cameras, as reported by ACC
    pub camera_sets: BTreeMap<String, Vec<String>>,
    pub hud_pages: Vec<String>,
    pub cars: BTreeMap<u16, AccCar>,
    pub realtime: Realtime,
    pub last_packet: Option<Instant>,
    /// Received packets per message type (diagnostics)
    pub packet_counts: [u32; 8],
    /// How often the entry list was requested from ACC (diagnostics)
    pub entry_list_requests: u32,
    /// Most recent packet error (diagnostics, also while connected)
    pub last_parse_error: Option<String>,
}

impl AccState {
    /// Cars for which ACC has already sent a race number or drivers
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

/// Connection to the ACC broadcasting API. A background thread receives the packets
/// and keeps `state` up to date; commands can be sent from any thread.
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
            .map_err(|e| format!("UDP send: {e}"))
    }

    fn connection_id(&self) -> Result<i32, String> {
        let s = self.state.lock_ok();
        if !s.connected {
            return Err("Not connected to ACC".into());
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

    /// Starts an instant replay from `start_ms` (session time) for `duration_ms`.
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
            // While not connected, repeat the registration every 2 s (ACC may not have started yet)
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
                            st.last_parse_error = Some(format!("type {}: {e}", buf[0]));
                            if !st.connected {
                                st.error = Some(format!("Packet error: {e}"));
                            }
                            false
                        }
                    };
                    let just_connected = !was_connected && st.connected;
                    let id = st.connection_id;
                    // As in the SDK: request the entry list again when car updates arrive for unknown cars
                    // (max. once per second). In replays the list is often still empty when connecting.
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
                    // On Windows recv returns an error on ICMP "port unreachable" (ACC not open)
                    let mut st = self.state.lock_ok();
                    if !st.connected {
                        st.error = Some(format!("No response from ACC ({e})"));
                    }
                    drop(st);
                    thread::sleep(Duration::from_millis(300));
                }
            }
            // Treat the connection as lost if nothing arrived for a while
            let mut st = self.state.lock_ok();
            if st.connected {
                if let Some(t) = st.last_packet {
                    if t.elapsed() > Duration::from_secs(5) {
                        st.connected = false;
                        st.error = Some("Lost connection to ACC (no data for 5 s)".into());
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Building messages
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
// Reading messages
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

/// Processes a packet. Returns `true` if the entry list should be requested again.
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
                    Some("Connected, but read-only – check commandPassword".into())
                } else {
                    None
                };
            } else {
                st.connected = false;
                st.error = Some(format!("ACC rejected the registration: {err}"));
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
            st.session_key = (_event_index,_session_index,_session_type);
            st.realtime = Realtime {
                session_time_ms: session_time,
                focused_car_index: focused,
                camera_set,
                camera,
                hud_page: hud,
                replay_playing: replay,
                replay_session_time_ms: rst,
                replay_remaining_ms: rrem,
                file_duration_ms: st.realtime.file_duration_ms.filter(|&d| replay && rrem >= 0. && rrem <= d + 500.),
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
            // Remove cars that are no longer in the list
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
            let track = r.string()?;
            if track != st.track_name {
                st.realtime.file_duration_ms = None;
            }
            st.track_name = track;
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
            // The rest (position, laps, times) is not needed
            need_entry_list = match st.cars.get(&car_index) {
                None => true,
                Some(c) => c.drivers.len() != driver_count as usize,
            };
        }
        7 => {
            // SDK v4 BROADCASTING_EVENT, Accident. Only one car ID is guaranteed.
            if r.u8()? == 2 {
                let message = r.string()?;
                let time = r.i32()?;
                let car = r.i32()?;
                if time >= 0 && !st.realtime.replay_playing && st.incidents.len() < 512 {
                    let number = u16::try_from(car).ok().and_then(|id| st.cars.get(&id))
                        .map(|c| c.race_number).filter(|n| *n > 0);
                    st.incidents.push(crate::incidents::Signal {
                        key: st.session_key, ms: time, car, number, message,
                    });
                }
            }
        }
        _ => {}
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

/// ACC usually stores its JSON files as UTF-16 LE.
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
    let path = broadcasting_json_path().ok_or("Documents folder not found")?;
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

/// Writes a broadcasting.json (UTF-16 LE as ACC expects). ACC must be restarted afterwards.
pub fn write_broadcasting_json(cfg: &BroadcastingJson) -> Result<PathBuf, String> {
    let path = broadcasting_json_path().ok_or("Documents folder not found")?;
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
    // Back up the original only once: an existing backup is never overwritten,
    // otherwise it would be lost after the second write
    let backup = path.with_extension("json.bak");
    if path.exists() && !backup.exists() {
        std::fs::copy(&path, &backup)
            .map_err(|e| format!("Could not create backup {}: {e}", backup.display()))?;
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
    fn accident_packet_is_live_only() {
        let mut st = AccState::default();
        st.cars.insert(4, AccCar { race_number: 86, ..Default::default() });
        let mut packet = vec![7, 2];
        s(&mut packet, "Check incident");
        packet.extend(12000i32.to_le_bytes());
        assert!(handle_packet(&packet, &mut st).is_err());
        packet.extend(4i32.to_le_bytes());
        handle_packet(&packet, &mut st).unwrap();
        st.realtime.replay_playing = true;
        handle_packet(&packet, &mut st).unwrap();
        assert_eq!(st.incidents.len(), 1);
        assert_eq!(st.incidents[0].number, Some(86));
        assert_eq!(st.incidents[0].ms, 12000);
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
        p.extend_from_slice(&[0u8; 40]); // the rest is ignored
        handle_packet(&p, &mut st).unwrap();
        assert!(st.realtime.replay_playing);
        assert_eq!(st.realtime.current_time_ms(), 60000.0);
        assert_eq!(st.realtime.camera, "Chase");
        st.realtime.file_duration_ms = Some(175000.);
        handle_packet(&p, &mut st).unwrap();
        assert_eq!(st.realtime.current_time_ms(),170000.);
        st.realtime.file_duration_ms = Some(3000.);
        handle_packet(&p, &mut st).unwrap();
        assert_eq!(st.realtime.file_duration_ms,None);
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
