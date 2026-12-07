# LFM Report Recorder (ACC)

Windows-Tool, das Report-Videos für **Low Fuel Motorsport** in **Assetto Corsa Competizione** automatisch nach der LFM-Reporting-Guideline aufnimmt.
Es steuert das ACC-Replay (Zeitpunkt, Fahrzeug, Kamera, Standings) und die Aufnahme in OBS. Am Ende liegt **ein fertiges Video** im Aufnahmeordner.

Aktuelle Version und Änderungen: siehe [CHANGELOG.md](CHANGELOG.md) oder den Reiter **Changelog** in der App.

Offizielle Vorgaben: [ACC Reporting-Guideline von LFM (PDF)](https://drive.google.com/file/d/13kz8WVGOGjbKvZv7in6232_IgYrWa41U/view) · [LFM-FAQ zu Reports](https://lowfuelmotorsport.com/faq?tab=faq). Der Reiter **Guideline** in der App verlinkt beides.

---

## Inhalt

- [Funktionen](#funktionen)
- [Voraussetzungen](#voraussetzungen)
- [Einrichtung](#einrichtung)
- [Report aufnehmen](#report-aufnehmen)
- [Aufnahme-Modi](#aufnahme-modi)
- [Gespeicherte Replays](#gespeicherte-replays)
- [Einstellungen](#einstellungen)
- [Probleme und Lösungen](#probleme-und-lösungen)
- [Bauen](#bauen)

---

## Funktionen

| Bereich | Was das Tool macht |
|---|---|
| Fahrerliste | lädt die LFM-Entrylist über Session-ID (oder Link) und Split; alternativ die Fahrzeugliste aus dem ACC-Replay |
| Sichten | beide Beteiligten mit **Far Chase**, optional **Cockpit mit Lenkrad** und **Sicht von oben** (ACC-Kamera oder freie Kamera F7); als **Drittpartei** beide Beteiligten plus eigene Sicht und beliebige Zusatzsichten |
| Standings | TAB-Übersicht als eigener Abschnitt zu Beginn des Videos |
| Ein Video | OBS wird zwischen den Sichten pausiert – keine Sprünge im Video |
| Modi | Einzelner Vorfall · Mehrere Vorfälle · Blaue Flagge (ganze Runde, ×1–×8) |
| F9 | globales Tastenkürzel, funktioniert auch direkt in ACC; während einer Aufnahme bricht F9 sie ab. Bestätigung per Ton und Einblendung über ACC, auch wenn eine Aufnahme ganz fertig ist |
| Probelauf | kompletter Ablauf in ACC, ohne dass OBS aufnimmt |
| Startcheck | prüft vor jeder Aufnahme ACC, ACC-Fenster, OBS, Szene, Aufnahmeordner und Speicherplatz; auch einzeln per Knopf |
| Dateien | automatischer Dateiname aus Vorlage und Ordner pro Event, z. B. `2026-12-07_GT3-Sprint-Series_Monza\Report_352579_S1_Nr44-Mustermann_vs_Nr12-Beispiel_07-18.mkv`, „Ordner öffnen“ |
| Prüfungen | Videolänge (max. 3 min), Report-Zähler pro Rennen, OBS-Check, Warnung solange ACC keine Replay-Zeit meldet |

## Voraussetzungen

- Windows 10/11
- Assetto Corsa Competizione mit aktivierter Broadcasting-Schnittstelle
- OBS Studio 28 oder neuer (obs-websocket ist eingebaut)

## Einrichtung

### 1. ACC Broadcasting
Datei `Dokumente\Assetto Corsa Competizione\Config\broadcasting.json`:

```json
{
  "updListenerPort": 9000,
  "connectionPassword": "asd",
  "commandPassword": ""
}
```

Das geht auch im Tool: **Einstellungen → ACC Broadcasting → „broadcasting.json schreiben“** (sichert die ursprüngliche Datei einmalig als `broadcasting.json.bak`). ACC danach neu starten.

### 2. OBS WebSocket
In OBS: **Werkzeuge → WebSocket-Server-Einstellungen → WebSocket-Server aktivieren** (Standardport 4455).
Passwort im Tool unter **Einstellungen → OBS WebSocket** eintragen und **„Verbindung testen“**. Danach lässt sich dort die **Szene für Reports** auswählen.

> Pausieren zwischen den Sichten funktioniert nur, wenn die Aufnahme in OBS einen eigenen Encoder nutzt – also **nicht** „Gleich wie Stream“. Sonst nimmt das Tool durchgehend auf und meldet das im Protokoll.

### 3. HUD in ACC
Die Pedal-Anzeige (Gas/Bremse) muss im Replay-HUD sichtbar sein. Das stellst du einmal in ACC ein.

### 4. Eigene Steam-ID
Unter **Einstellungen → Fahrer & Kameras** eintragen. Dann wird dein Auto nach dem Laden der Entrylist automatisch ausgewählt.

## Report aufnehmen

1. Replay in ACC öffnen und **einige Sekunden abspielen** – erst dann meldet ACC die Replay-Zeit.
2. **Fahrerliste:** Session-ID und Split eingeben → **Entrylist laden** (ohne LFM: **Fahrzeugliste aus ACC-Replay laden**).
3. **Beteiligte Fahrer:** dich und den gemeldeten Fahrer wählen, bei Bedarf Drittpartei, Cockpit oder Sicht von oben.
4. **Zeitfenster:** Modus wählen, Replay zum Vorfall spulen, Sekunden davor/danach einstellen.
5. **Aufnahme:** Plan und Videolänge prüfen, optional erst **Startcheck** oder **Probelauf**, dann **Aufnahme starten** (oder **F9** in ACC). Erneut **F9** bricht die Aufnahme ab.

Das Tool holt ACC in den Vordergrund, zeigt die Standings, spielt jede Sicht ab dem Startpunkt ab, steuert OBS und hält das Replay am Ende an.
Dateiname und **„Ordner öffnen“** erscheinen im Protokoll.

## Aufnahme-Modi

| Modus | Bedienung | Ergebnis |
|---|---|---|
| **Einzelner Vorfall** | zum Vorfall spulen, „Aufnahme starten“ oder F9 | Ausschnitt um die aktuelle Replay-Position |
| **Mehrere Vorfälle** | jeden Vorfall mit F9 markieren | alle Vorfälle nacheinander in einem Video; dicht folgende werden zusammengefasst |
| **Blaue Flagge** | F9 setzt abwechselnd Rundenstart und -ende, Tempo ×1–×8 wählen | die ganze Runde; die 3-Minuten-Grenze gilt hier nicht |

Bei Blauer Flagge stellt das Tool das Tempo über die Replay-Leiste ein und **immer vor dem Ende des Replays wieder auf ×1** – auch bei Abbruch.

## Gespeicherte Replays

Bei einem aus dem Menü geladenen Replay liefert ACC keine Fahrzeugliste und nimmt keine direkten Sprung- und Fokusbefehle an. Das Tool erkennt das und arbeitet dann über die Tastatur:

- **Fahrzeuge zuordnen:** in ACC auf das Auto schalten und im Tool bei der Rolle **„Fokus übernehmen“** klicken.
- **Namen eintragen:** im Namensfeld daneben den Fahrernamen eintippen. Er landet ohne Startnummer im Dateinamen (mit LFM-Entrylist wird der Name aus der Liste übernommen, dann mit Startnummer).
- **Steuerung:** Replay-Leiste per Pfeiltasten + Enter (−5 s, +5 s, Pause, Tempo). Das Tool blendet die Leiste per Klick ins Bild aus und geht dann von „Play/Pause“ aus nur die nötigen Schritte (Weg über den Rand als Notlösung). Shift + Pfeil rechts schaltet zum nächsten Auto, Shift + Pfeil hoch zum eigenen.
- Jeder Schritt lässt sich unter **Einstellungen → Replay-Steuerung** testen.

Im Replay direkt auf dem Server (vor dem Verlassen der Session) funktioniert alles automatisch über die Broadcasting-API.

## Einstellungen

Gespeichert unter `%APPDATA%\LFM Report Recorder\config.json`, der Report-Zähler unter `reports.json` im selben Ordner.

| Abschnitt | Inhalt |
|---|---|
| ACC Broadcasting | Host, Port, Passwörter, broadcasting.json lesen/schreiben |
| OBS WebSocket | Verbindung, Szene für Reports, Aufnahmeordner |
| Dateien & Tastenkürzel | automatisch umbenennen (Vorlagen für Dateiname und Event-Ordner), F9 an/aus, Ton und Einblendung bei F9, Report-Zähler leeren |
| Fahrer & Kameras | Steam-ID, Kameras für Far Chase, Cockpit und Sicht von oben, F7-Werte (automatisch oder von Hand) |
| Ablauf & Standings | Vorlauf, Pausen zwischen den Sichten, Dauer der Standings |
| Replay-Steuerung | Modus (automatisch / Tastatur / API), Tastenabstand, Tests |

## Probleme und Lösungen

| Problem | Lösung |
|---|---|
| „ACC meldet noch keine Replay-Zeit“ | Replay in ACC einige Sekunden abspielen |
| Fahrer im Plan rot markiert | Auto in ACC fokussieren und „Fokus übernehmen“ klicken |
| Leiste reagiert nicht bei F7/Helicam | wird automatisch gelöst: das Tool bedient die Leiste mit der Verfolgerkamera |
| F9 ohne Funktion | F9 ist von einem anderen Programm belegt – Hinweis in der App beachten |
| Pausieren in OBS schlägt fehl | Aufnahme-Encoder in OBS nicht auf „Gleich wie Stream“ stellen |
| Fehlersuche | im Protokoll „Protokoll kopieren“ und den Text weitergeben |

## Bauen

Benötigt: Rust (https://rustup.rs).

```bat
cargo build --release
```

oder `build.bat` ausführen. Die EXE liegt danach unter `target\release\lfm-report-recorder.exe` und enthält alles (Icon, Schrift, Logo) – keine Installation nötig.

`cargo test` prüft die Protokolle (ACC-Pakete, OBS-Anmeldung, LFM-Daten) und spielt komplette Aufnahmeabläufe gegen simulierte ACC- und OBS-Server durch.

Schrift: Fira Sans (SIL Open Font License, siehe `assets/FiraSans-OFL.txt`). LFM-Logo mit Erlaubnis verwendet.
