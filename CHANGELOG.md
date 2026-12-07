# Changelog

Versionsschema x.y.z: große Erweiterungen oder Designänderungen erhöhen x, kleine Funktionsänderungen y, Fehlerbehebungen z.

## 0.10.1 – 07.12.2026
- Fahrerzeilen: Auto-Feld schmaler, Namensfeld nutzt die restliche Breite

## 0.10.0 – 07.12.2026
- Namensfeld hinter „Fokus übernehmen“ für jeden Beteiligten. Mit LFM-Entrylist wird der Name beim Wählen des Fahrers übernommen und lässt sich über das Pfeilmenü aus der Entrylist wählen, sonst von Hand eintippen
- Dateiname nutzt diese Namen: mit LFM-Entrylist Startnummer und Name (`Nr44-Max-Mustermann`), ohne Entrylist nur der Name (`Max-Mustermann`)

## 0.9.0 – 07.12.2026
- Startcheck vor jeder Aufnahme (F9 oder Knopf): ACC antwortet, ACC-Fenster läuft, OBS verbunden und nimmt nicht schon auf, gewählte OBS-Szene existiert, Aufnahmeordner existiert und hat genug Speicherplatz (mindestens 1 GB). Fehlt etwas, startet die Aufnahme nicht, die Einblendung über ACC nennt den Grund und das Protokoll zeigt alle Punkte
- Neuer Knopf „Startcheck“ neben „Probelauf“: prüft dasselbe, ohne aufzunehmen
- Dateiname aus einer Vorlage mit Platzhaltern (Einstellungen → Dateien & Tastenkürzel). Standard: `Report_352579_S1_Nr44-Mustermann_vs_Nr12-Beispiel_07-18`, jetzt mit beiden Beteiligten
- Fertige Aufnahmen landen in einem Ordner pro Event im OBS-Aufnahmeordner, z. B. `2026-12-07_GT3-Sprint-Series_Monza`. Vorlage leeren schaltet das ab
- Sichere Dateinamen: keine Leerzeichen, kein `#`, `%` oder `&`, keine doppelten Trenner, Länge begrenzt. Vorhandene Dateien werden nie überschrieben (_2, _3 …)
- Unter „Aufnahme“ steht vorab, wie die Datei heißen wird
- Ohne LFM-Entrylist: Ordner `Datum_Strecke` (Datum in Ortszeit), Fahrername aus der ACC-Fahrzeugliste, nur per „Fokus übernehmen“ zugeordnete Autos heißen `Auto4` (ACC-Index)

## 0.8.0 – 07.12.2026
- F9 während einer Aufnahme bricht sie ab (vorher wurde F9 ignoriert)
- Am Ende einer Aufnahme kommen Ton und Einblendung über ACC: „Aufnahme beendet“, „Aufnahme abgebrochen“ oder „Aufnahme fehlgeschlagen“. Das passiert erst, wenn alles fertig ist, also auch Tempo, Mausrad und Replay zurückgestellt sind. Abschaltbar wie bei F9
- Bestätigungston mit Lautstärkeregler (Standard 30 %) unter Einstellungen → Dateien & Tastenkürzel. Der Ton wird jetzt selbst erzeugt statt über den lauten Windows-Piepton

## 0.7.3 – 07.12.2026
- Gespeichertes Replay: Vor dem Zurückspulen mit „−5 Seconds“ wird das Replay angehalten und erst danach fortgesetzt. Das spart Klicks, vor allem bei Blauer Flagge mit erhöhtem Tempo
- F7-Kamera: Beim Zurückdrehen des Mausrads hält das Tool die linke Maustaste im Bild gedrückt (ohne Bewegung), weil ACC das Rad sonst ignoriert hat. Der Test-Knopf dreht nach 1,5 s auf dieselbe Weise zurück

## 0.7.2 – 07.12.2026
- Blaue Flagge: Das Tempo wird nach der Aufnahme schrittweise zurückgestellt und nach jedem Druck gemessen, bis es bei ×1 steht. Vorher landete es durch zu viele Klicks bei ×0,125
- F7-Kamera: Vor dem Zurückdrehen des Mausrads klickt das Tool ins Bild, damit ACC sicher im Vordergrund ist und die Replay-Leiste das Rad nicht abfängt

## 0.7.1 – 07.12.2026
- F7-Kamera: neue Standardwerte für eine neue Einstellungsdatei: Pfeil runter 6000 ms, Mausrad hoch 6 Rasten (Maus nach unten 4000 px und Drehung 650 px wie bisher). Bestehende Einstellungen bleiben unverändert

## 0.7.0 – 07.12.2026
- F7-Kamera: Vor dem Hochfahren dreht das Tool das Mausrad nach oben (Standard 2 Rasten), damit die Kamera schneller fährt. Einstellbar unter „Tempo: Mausrad hoch“. Nach der F7-Sicht dreht es das Mausrad genauso weit zurück, damit der nächste Report aus demselben Replay wieder mit dem alten Tempo startet (auch nach dem Test-Knopf und bei Abbruch)

## 0.6.2 – 07.12.2026
- Klick ins Bild: Der Mauszeiger bleibt danach in der Bildmitte stehen statt sofort zurückzuspringen. ACC wertet den Klick erst etwas später aus und hat ihn sonst an der alten Mausposition ausgeführt

## 0.6.1 – 07.12.2026
- Klick ins Bild: Das Tool holt ACC nach vorn, bewegt den Mauszeiger als echte Mausbewegung in die Mitte und klickt erst, wenn er dort steht. Vorher landete der Klick teils dort, wo die Maus zuletzt war (z. B. über dem Tool oder dem Standings-HUD)

## 0.6.0 – 07.12.2026
- Replay-Leiste: Das Tool zählt nicht mehr jedes Mal vom Rand der Leiste aus, sondern startet bei „Play/Pause“ (Klick ins Bild, dann 1 bis 4 Tastendrücke statt bis zu 20). Klappt das nicht, nimmt es wie bisher den Weg über den Rand
- Blaue Flagge: Das Tempo wird nach dem Einstellen und nach dem Zurückstellen auf ×1 geprüft und bei Bedarf über den Rand der Leiste wiederholt

## 0.5.2 – 07.12.2026
- Blaue Flagge: Das Zurückstellen auf ×1 nach der letzten Sicht ist nicht mehr am Ende des Videos zu sehen
- „broadcasting.json schreiben“: Das Backup der ursprünglichen Datei wird nicht mehr beim zweiten Schreiben überschrieben
- Zeitanzeige: z. B. 59,96 s erscheint als „01:00.0“ statt „00:60.0“
- Klick ins Bild nutzt überall die eingestellte Höhe
- Code aufgeräumt (Modi als feste Typen, ungenutzter Code entfernt); config.json bleibt kompatibel

## 0.5.1 – 07.12.2026
- Abbruch während der Standings: TAB bleibt nicht mehr gedrückt
- Interner Fehler während der Aufnahme: Das Tool hängt nicht mehr auf „Aufnahme läuft“, lässt gehaltene Tasten los und beendet die OBS-Aufnahme
- Beschädigte Einstellungen oder Report-Zähler werden nicht mehr still durch Standardwerte ersetzt: Die alte Datei wird als .defekt gesichert und oben in der App gemeldet
- Einstellungen werden sicher gespeichert (erst in eine temporäre Datei), Speicherfehler werden angezeigt
- Kann OBS die Aufnahme bei einem Abbruch nicht beenden, steht das jetzt im Protokoll

## 0.5.0 – 05.12.2026
- Reiter Guideline: Link zur offiziellen ACC Reporting-Guideline von LFM (PDF) und zur LFM-FAQ zu Reports

## 0.4.1 – 05.12.2026
- Knöpfe „atmen“ beim Klick kurz auf (Leuchtrahmen), damit sichtbar ist, dass der Klick angekommen ist
- „Einstellungen speichern“ zeigt kurz „✔ Gespeichert“
- „Abbrechen“ während der Aufnahme zeigt „Wird abgebrochen …“, bis OBS beendet und das Replay angehalten ist

## 0.4.0 – 05.12.2026
- Rückmeldung bei F9: Bestätigungston und kurze Einblendung oben am Bildschirm (über ACC, ohne ACC den Fokus zu nehmen), z. B. „Vorfall 2 markiert · 14:05.9“
- Fehler werden ebenfalls gemeldet (tiefer Ton, rote Einblendung), z. B. wenn ACC noch keine Replay-Zeit meldet oder eine Aufnahme läuft
- Ton und Einblendung einzeln abschaltbar unter Einstellungen → Dateien & Tastenkürzel, mit Test-Knopf

## 0.3.0 – 05.12.2026
- Neuer Reiter „Changelog“ in der App
- README komplett überarbeitet, Changelog auch im Repository

## 0.2.1 – 05.12.2026
- Blaue Flagge: Wiedergabe-Tempo direkt als ×1 bis ×8 einstellbar
- Blaue Flagge: Beschleunigen auch im Live-Replay; das Tempo steht vor dem Ende des Replays immer wieder auf ×1 (auch bei Abbruch)
- Mehrere Vorfälle im Live-Replay: Für jeden Vorfall springt das Tool neu, damit das Replay nicht mittendrin endet
- Versionsnummer im Fenstertitel und in der Kopfzeile

## 0.2.0 – 05.12.2026
- Aufnahme-Modi: Einzelner Vorfall, Mehrere Vorfälle (alle in einem Video), Blaue Flagge (ganze Runde, Start/Ende markieren)
- Globales Tastenkürzel F9, auch direkt in ACC: Aufnahme starten, Vorfall markieren oder Rundenstart/-ende setzen
- Probelauf: kompletter Ablauf in ACC ohne OBS-Aufnahme
- Fertige Aufnahme wird automatisch umbenannt (z. B. Report_352579_S1_#44-Mustermann_07-18.mkv), „Ordner öffnen“
- Report-Zähler pro Rennen mit Warnung ab 2 Reports
- OBS-Check: Szene für Reports wählen, Anzeige von aktiver Szene und Aufnahmeordner, Prüfung beim Programmstart
- Protokoll lässt sich kopieren und ist größer

## 0.1.x – Testversionen
- Aufnahme nach der LFM-Reporting-Guideline: Sichten der Beteiligten (Far Chase), optional Cockpit und Sicht von oben, Drittpartei-Modus
- LFM-Entrylist über Session-ID und Split, alternativ Fahrzeugliste aus dem ACC-Replay; Zuordnung über „Fokus übernehmen“
- Steuerung von OBS (Start, Pause, Fortsetzen, Stopp) über obs-websocket
- Replay-Steuerung über die Broadcasting-API und für gespeicherte Replays über die Replay-Leiste per Tastatur
- Standings (TAB) als eigener Abschnitt am Anfang, Replay wird nach der Aufnahme angehalten
- Sicht von oben mit der freien Kamera F7 (automatisch oder von Hand mit Hinweisfenster)
- Hinweis und Sperre, solange ACC noch keine Replay-Zeit meldet
- Design in LFM-Farben, Programm-Icon und LFM-Logo
