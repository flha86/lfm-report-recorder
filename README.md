# LFM Report Recorder (ACC)

Nimmt Report-Videos für **Low Fuel Motorsport** automatisch nach der ACC-Reporting-Guideline auf:
Replay in ACC abspielen, Fahrer- und Kamerasichten wechseln, OBS-Aufnahme starten, pausieren und beenden.

## Funktionen

- **LFM-Entrylist**: Session-ID (oder LFM-Link) + Split eingeben → Teilnehmer werden über
  `https://api3.lowfuelmotorsport.com/api/race/{id}` geladen.
- **Ohne LFM**: „Fahrzeugliste aus ACC-Replay laden“ liest Startnummern und Fahrernamen direkt aus dem geladenen
  Replay über die Broadcasting-API. Damit lässt sich auch ohne LFM-Session aufnehmen (z. B. für andere Ligen).
  „= fokussiertes Fahrzeug“ übernimmt das Auto, das in ACC gerade im Fokus ist, als eigenes Fahrzeug.
- **Gespeicherte Replays**: ACC liefert bei einem aus dem Menü geladenen Replay keine Fahrzeugliste über die
  Broadcasting-API. Dann in ACC auf das jeweilige Auto schalten und im Tool bei der Rolle **„Fokus übernehmen“** klicken.
  Ist dort schon ein Fahrer aus der LFM-Liste gewählt, wird er mit diesem Auto verknüpft (Name bleibt im Video-Plan).
  Im Replay direkt auf dem Server (vor dem Verlassen der Session) funktioniert die Zuordnung automatisch.
- **Replay-Steuerung per Tastatur** (gespeicherte Replays): Nimmt ACC die direkten Befehle nicht an, bedient das Tool
  die Replay-Leiste selbst – Pfeiltasten + Enter für „−5 Seconds“ und Play/Pause, Shift + Pfeil rechts zum Durchschalten
  der Autos. Dabei prüft es laufend Replay-Zeit und Fokus. Unter ⚙ Einstellungen → Replay-Steuerung lässt sich jeder Schritt testen.
- **Rollen**: eigenes Fahrzeug (automatisch über die Steam-ID), gemeldeter Fahrer.
  Mit dem Haken **„Ich bin Drittpartei“** wählst du den zweiten direkt Beteiligten und beliebig viele zusätzliche Fahrersichten aus.
- **Sichten nach Guideline**:
  - beide Beteiligten mit **Far Chase** (als Drittpartei: beide Beteiligten + eigene Sicht)
  - optional **Cockpit mit Lenkrad** (bei Absicht/entscheidenden Lenkeingaben)
  - optional **Sicht von oben** auf den Verursacher
- **Zeitfenster**: einstellbare Sekunden **vor** und **nach** der Replay-Position, an der du beim Klick auf „Aufnahme starten“ stehst.
- **Ein einziges Video**: OBS wird zwischen den Sichten pausiert, sodass keine Sprünge im Video landen.
- **Standings**: TAB wird zu Beginn für einstellbare Sekunden gehalten (Guideline: Übersicht muss sichtbar sein).
- Längenprüfung (max. 3 min), Wiedergabe immer x1, Checkliste der Guideline im Tool.

### Aufnahme-Modi und Komfort

- **Einzelner Vorfall** – Replay zum Vorfall spulen, „Aufnahme starten“ (oder **F9** direkt in ACC).
- **Mehrere Vorfälle** – jeden Vorfall mit **F9** markieren; alle landen nacheinander in einem Video (dicht folgende Vorfälle werden zusammengefasst).
- **Blaue Flagge** – mit **F9** Rundenstart und -ende setzen; die ganze Runde wird aufgenommen, optional mit schnellerer Wiedergabe („Speed >“ in der Replay-Leiste). Die 3-Minuten-Grenze gilt hier nicht.
- **Probelauf** – spielt den kompletten Ablauf in ACC durch, ohne dass OBS aufnimmt.
- **Automatischer Dateiname**, z. B. `Report_352579_S1_#44-Mustermann_07-18.mkv`, plus „Ordner öffnen“.
- **Report-Zähler** – warnt ab 2 Reports pro Rennen (Guideline; Ausnahme Langstrecke).
- **OBS-Check** – Szenenauswahl (wird vor der Aufnahme aktiviert) und Anzeige des Aufnahmeordners.

## Einrichtung

### 1. ACC Broadcasting aktivieren
Datei `Dokumente\Assetto Corsa Competizione\Config\broadcasting.json`:

```json
{
  "updListenerPort": 9000,
  "connectionPassword": "asd",
  "commandPassword": ""
}
```

Das geht auch im Tool: **⚙ Einstellungen → „broadcasting.json schreiben“** (legt ein Backup an).
ACC danach neu starten. Steht dort bereits eine Konfiguration, liest **„Aus broadcasting.json lesen“** sie ein.

### 2. OBS WebSocket aktivieren
OBS 28 oder neuer: **Werkzeuge → WebSocket-Server-Einstellungen → WebSocket-Server aktivieren** (Port 4455).
Passwort im Tool unter ⚙ Einstellungen eintragen, dann **„OBS testen“**.

Pausieren der Aufnahme funktioniert nicht, wenn im einfachen Ausgabemodus die Aufnahmequalität
„Gleich wie Stream“ eingestellt ist. Das Tool nimmt dann durchgehend auf und meldet das im Protokoll.

### 3. HUD in ACC
Die Pedal-Anzeige (Gas/Bremse) muss im Replay-HUD sichtbar sein. Das stellst du einmal in ACC ein.

## Ablauf

1. Replay in ACC öffnen und zum Vorfall spulen.
2. Im Tool Session-ID + Split eingeben → **Entrylist laden**
   (oder ohne LFM: **Fahrzeugliste aus ACC-Replay laden**).
3. Dich und den gemeldeten Fahrer auswählen (ggf. Drittpartei + weitere Sichten).
4. Sekunden davor/danach einstellen und den Aufnahmeplan prüfen.
5. **Aufnahme starten**: Das Tool holt ACC in den Vordergrund, spielt für jede Sicht das Replay ab Startpunkt ab,
   setzt Fahrzeug und Kamera, steuert OBS und beendet die Aufnahme nach der letzten Sicht.
   Der Pfad der Videodatei steht im Protokoll.

Die Fahrer werden über die Startnummer (`raceNumber`) aus LFM den Fahrzeugen im ACC-Replay zugeordnet.
Fahrer, die im Replay fehlen, werden markiert.

## Bauen

Benötigt: Rust (https://rustup.rs).

```bat
cargo build --release
```

Die EXE liegt danach unter `target\release\lfm-report-recorder.exe`, alternativ `build.bat` ausführen.
Ohne lokale Rust-Installation baut der GitHub-Workflow (`.github/workflows/build.yml`) die EXE bei jedem Push.
Sie liegt dann unter Actions → Artifacts.

Einstellungen werden unter `%APPDATA%\LFM Report Recorder\config.json` gespeichert.

## Tests

`cargo test` prüft die Protokolle (ACC-Pakete, OBS-Auth, LFM-Parsing) und spielt einen kompletten
Aufnahmeablauf gegen simulierte ACC- und OBS-Server durch.
