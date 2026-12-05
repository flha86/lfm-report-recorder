//! Minimaler Client für obs-websocket v5 (in OBS 28+ eingebaut).
//! OBS: Werkzeuge → WebSocket-Server-Einstellungen → aktivieren (Standard-Port 4455).

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::TcpStream;
use std::time::Duration;
use tungstenite::{Message, WebSocket};

pub struct Obs {
    ws: WebSocket<TcpStream>,
    next_id: u64,
}

pub fn auth_string(password: &str, salt: &str, challenge: &str) -> String {
    let secret = B64.encode(Sha256::digest(format!("{password}{salt}").as_bytes()));
    B64.encode(Sha256::digest(format!("{secret}{challenge}").as_bytes()))
}

impl Obs {
    pub fn connect(host: &str, port: u16, password: &str) -> Result<Obs, String> {
        let addr = format!("{host}:{port}");
        let stream = TcpStream::connect_timeout(
            &addr
                .parse()
                .or_else(|_| {
                    use std::net::ToSocketAddrs;
                    addr.to_socket_addrs()
                        .ok()
                        .and_then(|mut a| a.next())
                        .ok_or(())
                })
                .map_err(|_| format!("Ungültige OBS-Adresse {addr}"))?,
            Duration::from_secs(3),
        )
        .map_err(|e| format!("OBS nicht erreichbar ({addr}): {e} – WebSocket-Server in OBS aktiviert?"))?;
        stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
        let url = format!("ws://{addr}");
        let (ws, _) = tungstenite::client(url.as_str(), stream)
            .map_err(|e| format!("OBS WebSocket-Handshake: {e}"))?;
        let mut obs = Obs { ws, next_id: 1 };

        // Hello (op 0)
        let hello = obs.read_op(0)?;
        let mut identify = json!({"rpcVersion": 1, "eventSubscriptions": 0});
        if let Some(auth) = hello["d"].get("authentication") {
            if password.is_empty() {
                return Err("OBS verlangt ein Passwort (WebSocket-Einstellungen)".into());
            }
            let challenge = auth["challenge"].as_str().unwrap_or("");
            let salt = auth["salt"].as_str().unwrap_or("");
            identify["authentication"] = json!(auth_string(password, salt, challenge));
        }
        obs.send(json!({"op": 1, "d": identify}))?;
        obs.read_op(2)
            .map_err(|e| format!("OBS-Anmeldung fehlgeschlagen (Passwort?): {e}"))?;
        Ok(obs)
    }

    fn send(&mut self, v: Value) -> Result<(), String> {
        self.ws
            .send(Message::Text(v.to_string()))
            .map_err(|e| format!("OBS senden: {e}"))
    }

    fn read_op(&mut self, op: u64) -> Result<Value, String> {
        loop {
            let msg = self.ws.read().map_err(|e| format!("OBS lesen: {e}"))?;
            let text = match msg {
                Message::Text(t) => t.to_string(),
                Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
                Message::Close(c) => {
                    return Err(format!(
                        "OBS hat die Verbindung geschlossen{}",
                        c.map(|c| format!(": {}", c.reason)).unwrap_or_default()
                    ));
                }
                _ => continue,
            };
            let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            if v["op"].as_u64() == Some(op) {
                return Ok(v);
            }
        }
    }

    /// Sendet einen Request und liefert `responseData` zurück.
    pub fn request(&mut self, kind: &str, data: Option<Value>) -> Result<Value, String> {
        let id = self.next_id.to_string();
        self.next_id += 1;
        let mut d = json!({"requestType": kind, "requestId": id});
        if let Some(data) = data {
            d["requestData"] = data;
        }
        self.send(json!({"op": 6, "d": d}))?;
        loop {
            let v = self.read_op(7)?;
            if v["d"]["requestId"].as_str() != Some(id.as_str()) {
                continue;
            }
            let status = &v["d"]["requestStatus"];
            if status["result"].as_bool() == Some(true) {
                return Ok(v["d"]["responseData"].clone());
            }
            return Err(format!(
                "OBS {kind}: Fehler {} {}",
                status["code"],
                status["comment"].as_str().unwrap_or("")
            ));
        }
    }

    pub fn record_status(&mut self) -> Result<(bool, bool), String> {
        let r = self.request("GetRecordStatus", None)?;
        Ok((
            r["outputActive"].as_bool().unwrap_or(false),
            r["outputPaused"].as_bool().unwrap_or(false),
        ))
    }

    pub fn set_scene(&mut self, name: &str) -> Result<(), String> {
        self.request("SetCurrentProgramScene", Some(json!({"sceneName": name}))).map(|_| ())
    }

    /// Szenenliste, aktuelle Szene und Aufnahmeordner (für den OBS-Check)
    pub fn info(&mut self) -> Result<(Vec<String>, String, String), String> {
        let list = self.request("GetSceneList", None)?;
        let mut scenes: Vec<String> = list["scenes"]
            .as_array()
            .map(|a| a.iter().filter_map(|s| s["sceneName"].as_str().map(|x| x.to_string())).collect())
            .unwrap_or_default();
        scenes.reverse(); // OBS liefert von unten nach oben
        let current = list["currentProgramSceneName"].as_str().unwrap_or("").to_string();
        let dir = self
            .request("GetRecordDirectory", None)
            .ok()
            .and_then(|d| d["recordDirectory"].as_str().map(|x| x.to_string()))
            .unwrap_or_default();
        Ok((scenes, current, dir))
    }

    pub fn start_record(&mut self) -> Result<(), String> {
        self.request("StartRecord", None).map(|_| ())
    }
    pub fn pause_record(&mut self) -> Result<(), String> {
        self.request("PauseRecord", None).map(|_| ())
    }
    pub fn resume_record(&mut self) -> Result<(), String> {
        self.request("ResumeRecord", None).map(|_| ())
    }
    /// Beendet die Aufnahme und gibt den Dateipfad zurück.
    pub fn stop_record(&mut self) -> Result<String, String> {
        let r = self.request("StopRecord", None)?;
        Ok(r["outputPath"].as_str().unwrap_or("").to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn auth_matches_reference() {
        // Beispielwerte aus der obs-websocket-Protokolldokumentation
        let a = auth_string(
            "supersecretpassword",
            "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=",
            "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=",
        );
        assert_eq!(a, "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=");
    }
}
