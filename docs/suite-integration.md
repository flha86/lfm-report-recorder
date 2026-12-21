# ACC-Report-Recorder in der Overlay Suite

Die nächsten Änderungen bleiben im eigenständigen Recorder. Zuerst wird der ACC-Zugriff gekapselt. Sobald die Suite stabil läuft und für die Integration freigegeben ist, folgt eine rein lesende Reporting-Seite für ACC. Kamerasteuerung und OBS kommen zuletzt.

Grundlage sind [Recorder 0.15.6 inklusive PR #31](https://github.com/flha86/lfm-report-recorder/tree/16939c266df9ed8b489e0aa65cd3af1de5b4d2d1) und [Overlay Suite 0.16.0 inklusive PR #27](https://github.com/flha86/acc-acevo-overlay-suite/tree/f59aa0f79caec91b1066c6c4645afdcb1183f7ec). Die Suite bindet den Recorder bisher nicht ein. Ein gemeinsamer Windows-Build und ein Test im Spiel stehen aus.

## Was bereits getrennt ist

Der eigenständige Recorder nutzt jetzt [acc-report-core](../crates/acc-report-core). Das Rust-Paket benötigt im Betrieb nur Serde. Es startet keine Threads, öffnet keine Netzwerkverbindungen und registriert keine Hotkeys. Es enthält keine Windows- oder UI-Abhängigkeiten.

| Aufgabe | Schnittstelle heute | Verantwortung der Anwendung |
|---|---|---|
| ACC-Replay analysieren | `scan::read` liefert eine `Race` mit Zeitmarken, Namen und Fahrzeug-IDs | Datei erkennen, Hintergrundarbeit ausführen, Ergebnisse auf Aktualität prüfen |
| Vorfälle verwalten | `Archive`, `Race::ingest`, `groups`, `plan` | Ereignisse der richtigen Session zuordnen, JSON lesen und speichern |
| Boxenkontakte filtern | `pit_lane`, `suspected_ghost` und `Filter` | Filter und Anzahl ausgeblendeter Treffer anzeigen, bei alten Archiven `refresh_pit_flags` anwenden |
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

## Geplante Aufteilung im Recorder

Die folgenden Namen sind Vorschläge. Zuerst die Schnittstellen im Recorder erproben, danach bei Bedarf eigene Rust-Pakete daraus machen. Nur `acc-report-core` existiert bereits als Bibliothek.

| Modul | Verantwortung | Abnahme im eigenständigen Recorder |
|---|---|---|
| `acc-report-runtime` | Sessionwechsel, Live-Erfassung, Replay-Suche und Hintergrundscans aus `src/incident_ui.rs` und `src/replay_files.rs` | Wechsel von Qualifying zu Rennen und zwischen Replaydateien verwirft veraltete Ergebnisse. Archiv und manuelle Korrekturen bleiben erhalten. |
| `acc-report-control` | Fokus, Kamera, HUD, Sprünge und Wiedergabe über den ACC-Adapter | Ein Sprung verwendet die gewählte Zeile und Auto A. Fokus A/B verändert die Zeit nicht. Ein Abbruch gibt gehaltene Tasten frei. |
| `acc-report-recording` | Startprüfung, Aufnahmeplan, OBS-WebSocket, Fortschritt und Abbruch | Der Trockenlauf funktioniert ohne OBS. Zwei Kameras liefern bewegtes Bild. Bei Stillstand pausiert die Aufnahme und bricht bei erfolgloser Wiederaufnahme ab. |

Die Anwendung verwaltet Fenster, Hotkeys, Zugangsdaten und Speicherorte. Die Module erhalten ihre Abhängigkeiten vom jeweiligen Host. Die spätere React-Seite unter **ACC → Reporting** bündelt Incident Manager, Recorder, Reportverwaltung, Aufnahmehistorie und Einstellungen. Das bestehende egui bleibt bis dahin die Testoberfläche.

## Etappen und Abnahmekriterien

1. **Jetzt im Recorder umgesetzt.** Eigenständiges Paket für Scanner, Vorfälle und Zuordnung. Beide Anwendungen sollen später dieselbe Implementierung nutzen. Für den ersten Integrationsversuch die Bibliothek als versionierte, auf einen Commit fixierte Cargo-Abhängigkeit einbinden. Zuvor den Zugriff aus der Build-Umgebung prüfen.
2. **Als Nächstes nur im Recorder.** Den Zugriff auf `AccClient` in `src/recorder.rs`, `src/recorder/jump.rs` und `src/preflight.rs` hinter einer Rust-Schnittstelle kapseln. Zuerst lesende Zustandsabfragen, dann Fokus, HUD und Replaybefehle. Der eigenständige Adapter bleibt für An- und Abmeldung verantwortlich. Test mit aufgezeichneten Paketfolgen ohne OBS und ohne zweites UDP-Socket.
3. **Nach Freigabe der Suite zunächst nur lesen.** In [broadcast.rs](https://github.com/flha86/acc-acevo-overlay-suite/blob/f59aa0f79caec91b1066c6c4645afdcb1183f7ec/acc/src/broadcast.rs) das Nur-Lesen-Flag aus Paket 1 erhalten. Paket 2 endet bisher nach dem Fokus. Kamera, HUD, Replaystatus und beide Replayzeitwerte ergänzen. Kurze und vollständige Pakete testen. Paket 7 liefert bereits Typ, Text, Auto und Ereigniszeit. [feld.rs](https://github.com/flha86/acc-acevo-overlay-suite/blob/f59aa0f79caec91b1066c6c4645afdcb1183f7ec/acc/src/feld.rs) nutzt diese Daten für Diagnose und Strafen. Unfallmeldungen direkt an das Reporting weiterreichen, unabhängig vom optionalen Race-Control-Log. HUD und Strategie müssen ohne Befehlspasswort weiterlaufen.
4. **Archiv und Entrylist in der Suite.** Nur bei aktivem ACC die neue Seite freischalten. Scanner zunächst ohne Steuerrechte nutzen. `StartAuto.startnummer` aus Text auf eine eindeutige positive Nummer prüfen. Alle Teamfahrer erhalten. Fehlende oder doppelte Nummern manuell klären. Keine Splitanzahl erfinden. Vor dem Import Vorschau und Sicherung anbieten. Erneuter Import darf keine Duplikate erzeugen.
5. **Steuerung und Aufnahme zuletzt.** Die Suite meldet sich heute ohne Befehlspasswort an. Schreibrechte nur bei aktivierter Steuerung über denselben Dienst anfordern und vom Spiel bestätigen lassen. Vorschau und Aufnahme gegenseitig ausschließen. Nur eine Instanz darf F8/F9 und OBS steuern. Erst Trockenlauf, dann zwei Kameras mit OBS. Aufnahmeplanung und Hotkeys bis dahin im Recorder belassen.

### Erster PR zur Entkopplung

Eine lesende Rust-Schnittstelle für Zustandsabfragen einführen. Der Standalone-Adapter delegiert an `AccClient`. Ein Testadapter spielt dieselbe Folge aus Verbindung, Qualifying, Replay und Trennung ohne Netzwerk ab. Zuerst die Startprüfung umstellen, dann die Zustandsabfragen im Aufnahmeablauf und bei Sprüngen. Die bestehenden Befehle bleiben bis zum zweiten Schritt am Standalone-Adapter. Der erste PR ist abgeschlossen, wenn beide Adapter dieselben Startentscheidungen liefern und die Startprüfung keinen konkreten `AccClient` mehr benötigt.

### Vertrag für den nächsten Adapter

- Ein konsistentes Zustandsbild enthält Sitzungsschlüssel, Strecke, Verbindungsrechte, Empfangszeit, Fahrerfeld, Fokus, Kamera, HUD und beide Replayzeitwerte in Millisekunden. Die Replayposition entsteht bei zugeordneter Datei aus Dauer minus Restzeit. Den Session-Countdown vor Grün nicht verwenden.
- Unfallereignisse über einen eigenen begrenzten Kanal verteilen. Keine HUD-Ereignisse durch Entleeren einer gemeinsamen Liste verlieren. Überlauf sichtbar melden. Automatische Erfassung für Qualifying und Rennen, keine Live-Erfassung im Replay.
- Bei Spielwechsel, Trennung oder neuer Generation Jobs abbrechen und verspätete Ergebnisse verwerfen. Vor jedem Tastendruck ACC-Fokus und Generation prüfen. Gehaltene Tasten freigeben. Nur eine vom eigenen Job gestartete OBS-Aufnahme stoppen.
- Bei deaktiviertem Modul keine neuen Verbindungen, globalen Tasten oder Hintergrundscans. Keine ACC-spezifischen Decoder in `common` oder `acevo`. Eine Rückkehr zur eigenständigen App muss mit den ursprünglichen Daten möglich bleiben.

## Fachliche Regeln für die Übernahme

- **Live.** Der Suite-Decoder liefert `CarLocation` als `ort`. Nur ein zeitlich passender Wert 2 für das betroffene Fahrzeug spricht für die Boxengasse. Strecke (1), Einfahrt (3), Ausfahrt (4), unbekannte oder veraltete Werte bleiben sichtbar. Ein Unfallereignis allein belegt keinen zweiten Beteiligten. Die Nutzung von `ort` im Reporting ist geplant.
- **Gespeichertes Replay.** Die Datei liefert dem Scanner bisher kein bestätigtes Ghosting-Signal. Er schätzt die Boxenreihe aus geparkten Fahrzeugen oder Rückkehr zur Garage und prüft die Bewegung beider Autos. Verdächtige Boxentreffer standardmäßig ausblenden, jederzeit wieder anzeigen und aus der aktiven Aufnahmeauswahl entfernen. Manuelle Marker und archivierte Notizen erhalten.
- **Dateiauswahl.** Replayordner rekursiv durchsuchen. Highlights nur manuell zulassen. Bei veralteter Strecke und fehlendem passenden Streckentreffer nur eine eindeutige Laufzeitübereinstimmung innerhalb von drei Sekunden automatisch mit Warnung übernehmen. Bei mehreren Treffern die Auswahl anbieten. Bei „Detect again“ die alte Zuordnung lösen.
- **Aufnahme.** Bei gespeicherten Standardansichten mit 1× Geschwindigkeit und Aufnahmestart bei Sekunde 0 oder 1 die Kamera vor dem Abspielen einrichten. Die Standings zählen zum Vorlauf vor dem gewünschten Clip. Vor OBS-Start oder Fortsetzung höchstens einmal neu ansetzen. Bei ausbleibendem Fortschritt der Replayuhr keine Standbilder weiter aufnehmen.

## Aufwand und Freigabe

Grobe Planung für die verbleibende Arbeit, einschließlich Tests. Die Schätzung setzt voraus, dass der vorhandene Broadcast-Dienst und der LFM-Provider weiterverwendet werden können.

| Arbeit | Stunden |
|---|---:|
| Recorder modularisieren, davon Laufzeit 6–10, Steuerung 8–14 und Aufnahme 8–12 | 22–36 |
| Suite anbinden | 10–16 |
| React-Oberfläche | 12–20 |
| Einstellungen und Datenimport | 4–8 |
| Integrationstests und Fehlerbehebung | 10–16 |
| **Gesamt** | **58–96** |

Nach dem ersten Adaptertest und dem lesenden Suite-Prototyp neu schätzen. Falls die Steuerung instabil ist, bleibt der lesende Betrieb verfügbar. Die eigenständige Anwendung kann mit ihrem unveränderten Archiv weiterarbeiten.

## Prüfung

Im Recorder-Repository ausführen

```sh
cargo test --locked -p acc-report-core
cargo tree --locked -p acc-report-core -e normal
cargo test --locked --workspace
cargo build --locked --target x86_64-pc-windows-gnu
```

Der öffentliche Archivtest prüft das bisherige JSON-Format mit synthetischen Daten. Für private Replaytests absolute Pfade in `ACC_REPLAY_FIXTURE`, `ACC_PRACTICE_FIXTURE`, `ACC_REPLAY_DIR`, `ACC_LFM_DIR` und `ACC_PAUL_DIR` sowie die erwartete `ACC_LFM_ID` setzen. Dann `cargo test --locked --workspace -- --include-ignored --skip live_fetch` ausführen. Die privaten Dateien bleiben lokal.

Für die Regressionstests im jeweiligen privaten Testbestand gelten folgende Erwartungen.

| Fall | Erwartung |
|---|---|
| Paul Ricard, LFM 336776, bei gemeldetem Red Bull Ring und 1007,90 s | Bei eindeutiger Dauer Paul Ricard erkennen. Von neun Treffern fünf ausblenden. Der Treffer bei 8,218 s bleibt abrufbar. |
| Red Bull Ring, Offline-Rennen | Die bestätigten Kontakte bei 6:14 und 6:58 bleiben sichtbar. |
| Clip ab 3,2 s mit zwei Sekunden Standings | Erste Kamera pausiert einrichten, bei 1 s starten und die zweite Perspektive separat prüfen. |
| Gespeichertes Archiv erneut öffnen | Keine gelöschten Vorfälle wiederherstellen. Status, Fahrerzuordnung, Notizen und Videopfade beibehalten. |

Vor einer Freigabe in der Suite zusätzlich auf Windows prüfen, dass ACC → EVO → ACC alte Jobs beendet, höchstens eine ACC-Anmeldung aktiv ist, der Nur-Lesen-Modus keine Befehle sendet und Fokus, Sprünge sowie beide OBS-Perspektiven im Spiel funktionieren.
