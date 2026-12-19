# ACC-Report-Recorder in der Overlay Suite

Verglichen wurden der Recorder 0.15.4 (`01ed6dc`) und die ACC/AC-EVO Overlay Suite 0.6.3 (`e3bb56c`). Dieser erste Schritt betrifft nur den Recorder. Die Suite bleibt bis zum Abschluss ihrer Stabilisierung unverändert.

## Was bereits getrennt ist

Der eigenständige Recorder nutzt jetzt [acc-report-core](../crates/acc-report-core). Das Rust-Paket benötigt im Betrieb nur Serde. Es startet keine Threads, öffnet keine Netzwerkverbindungen und registriert keine Hotkeys. Es enthält keine Windows- oder UI-Abhängigkeiten.

| Aufgabe | Schnittstelle heute | Verantwortung der Anwendung |
|---|---|---|
| ACC-Replay analysieren | `scan::read` liefert eine `Race` mit Zeitmarken, Namen und Fahrzeug-IDs | Datei erkennen, Hintergrundarbeit ausführen, Ergebnisse auf Aktualität prüfen |
| Vorfälle verwalten | `Archive`, `Race::ingest`, `groups`, `plan` | Ereignisse der richtigen Session zuordnen, JSON lesen und speichern |
| Fahrer zuordnen | `LfmSession`, `Race::connect_list`, `EntryList::report` | Teilnehmer abrufen, Korrekturen bestätigen |
| Servernamen lesen | `server::lfm` | ACC-Log beobachten, Sessionwechsel erkennen |

Die Bibliothek verarbeitet ACC-v25-Dateien synchron. Der Host muss große Dateien außerhalb des UI-Threads scannen. Ein ermittelter Kontakt bleibt ein Prüfhinweis. Die Startnummer im Report kann von der Replaynummer abweichen. Für Kameras zählt die ursprüngliche Fahrzeug-ID.

## Architekturvergleich und Entscheidungen

| Bereich | Recorder | Suite und geplante Anbindung |
|---|---|---|
| Oberfläche | eframe/egui in `src/main.rs` und `src/incident_ui.rs` | Tauri v2 und React. Später eine ACC-Seite in `tauri/src/acc` mit Rust-Kommandos. Keine zweite Oberfläche starten. |
| ACC | `src/acc.rs` verwaltet UDP, Zustand und Steuerbefehle | `acc/src/modul.rs` steuert den Lebenszyklus von `feld::Dienst`. Dieser Dienst bleibt der einzige UDP-Eigentümer in der Suite. |
| LFM | `src/lfm.rs` lädt eine Entrylist per HTTP | `common/src/lfm/provider.rs` bietet bereits `LfmProvider::rennteilnehmer`. Einen Adapter im ACC-Bereich ergänzen. |
| OBS | `src/obs.rs` steuert Aufnahmen über WebSocket | `tauri/src-tauri/src/obs.rs` liefert eine lokale Browserquelle. Beide Aufgaben bleiben getrennt. |
| Speicherung | `src/config.rs` speichert `incidents.json` und `reports.json` getrennt | Zunächst nur expliziter Import einer Kopie in einen eigenen ACC-Bereich. Kein gemeinsamer Schreibzugriff beider Anwendungen. |
| Spielwechsel | Die eigenständige App kennt nur ACC | `common::spiel::Stand` enthält Spiel und Generation. Alle asynchronen Ergebnisse müssen zum aktuellen Stand passen. EVO-Stintberichte bleiben unabhängig. |

## Etappen und Abnahmekriterien

1. **Jetzt im Recorder umgesetzt.** Eigenständiges Paket für Scanner, Vorfälle und Zuordnung. Beide Anwendungen sollen später dieselbe Implementierung nutzen. Für den ersten Integrationsversuch die Bibliothek als versionierte, auf einen Commit fixierte Cargo-Abhängigkeit einbinden. Zuvor den Zugriff aus der Build-Umgebung prüfen.
2. **Als Nächstes nur im Recorder.** Den Zugriff auf `AccClient` in `src/recorder.rs`, `src/recorder/jump.rs` und `src/preflight.rs` hinter einer Rust-Schnittstelle kapseln. Zuerst lesende Zustandsabfragen, dann Fokus, HUD und Replaybefehle. Der eigenständige Adapter bleibt für An- und Abmeldung verantwortlich. Test mit aufgezeichneten Paketfolgen ohne OBS und ohne zweites UDP-Socket.
3. **Nach Freigabe der Suite zunächst nur lesen.** Den ACC-Decoder in `acc/src/broadcast.rs` ergänzen. Paket 1 verwirft heute das Nur-Lesen-Flag, Paket 2 endet nach dem Fokus, Paket 7 verwirft die Ereigniszeit. `acc/src/feld.rs` zählt Ereignisse bislang nur. Kamera, HUD, Replaystatus, Replayzeit, Restzeit und Unfallzeit übernehmen. Den vorhandenen Decoder mit kurzen und vollständigen Paketen testen. Normale HUD-Nutzung bleibt ohne Befehlspasswort möglich.
4. **Archiv und Entrylist in der Suite.** Nur bei aktivem ACC die neue Seite freischalten. Scanner zunächst ohne Steuerrechte nutzen. `StartAuto.startnummer` aus Text auf eine eindeutige positive Nummer prüfen. Alle Teamfahrer erhalten. Fehlende oder doppelte Nummern manuell klären. Keine Splitanzahl erfinden. Vor dem Import Vorschau und Sicherung anbieten. Erneuter Import darf keine Duplikate erzeugen.
5. **Steuerung und Aufnahme zuletzt.** Die Suite meldet sich heute ohne Befehlspasswort an. Schreibrechte nur bei aktivierter Steuerung über denselben Dienst anfordern und vom Spiel bestätigen lassen. Vorschau und Aufnahme gegenseitig ausschließen. Nur eine Instanz darf F8/F9 und OBS steuern. Erst Trockenlauf, dann zwei Kameras mit OBS. Aufnahmeplanung und Hotkeys bis dahin im Recorder belassen.

### Vertrag für den nächsten Adapter

- Ein konsistentes Zustandsbild enthält Sitzungsschlüssel, Strecke, Verbindungsrechte, Empfangszeit, Fahrerfeld, Fokus, Kamera, HUD und beide Replayzeitwerte in Millisekunden. Die Replayposition entsteht bei zugeordneter Datei aus Dauer minus Restzeit. Den Session-Countdown vor Grün nicht verwenden.
- Unfallereignisse über einen eigenen begrenzten Kanal verteilen. Keine HUD-Ereignisse durch Entleeren einer gemeinsamen Liste verlieren. Überlauf sichtbar melden. Automatische Erfassung für Qualifying und Rennen, keine Live-Erfassung im Replay.
- Bei Spielwechsel, Trennung oder neuer Generation Jobs abbrechen und verspätete Ergebnisse verwerfen. Vor jedem Tastendruck ACC-Fokus und Generation prüfen. Gehaltene Tasten freigeben. Nur eine vom eigenen Job gestartete OBS-Aufnahme stoppen.
- Bei deaktiviertem Modul keine neuen Verbindungen, globalen Tasten oder Hintergrundscans. Keine ACC-spezifischen Decoder in `common` oder `acevo`. Eine Rückkehr zur eigenständigen App muss mit den ursprünglichen Daten möglich bleiben.

## Prüfung

Im Recorder-Repository ausführen

```sh
cargo test --locked -p acc-report-core
cargo tree --locked -p acc-report-core -e normal
cargo test --locked --workspace
cargo build --locked --target x86_64-pc-windows-gnu
```

Der öffentliche Archivtest prüft das bisherige JSON-Format mit synthetischen Daten. Für private Replaytests absolute Pfade in `ACC_REPLAY_FIXTURE`, `ACC_PRACTICE_FIXTURE`, `ACC_REPLAY_DIR` und `ACC_LFM_DIR` sowie die erwartete `ACC_LFM_ID` setzen. Dann `cargo test --locked --workspace -- --include-ignored --skip live_fetch` ausführen. Die privaten Dateien bleiben lokal.

Vor einer Freigabe in der Suite zusätzlich auf Windows prüfen, dass ACC → EVO → ACC alte Jobs beendet, höchstens eine ACC-Anmeldung aktiv ist, der Nur-Lesen-Modus keine Befehle sendet und Fokus, Sprünge sowie beide OBS-Perspektiven im Spiel funktionieren.
