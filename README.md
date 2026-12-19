# LFM Report Recorder (ACC)

Windows tool that automatically records report videos for **Low Fuel Motorsport** in **Assetto Corsa Competizione** according to the LFM reporting guideline.
It controls the ACC replay (time, car, camera, standings) and the recording in OBS. At the end there is **one finished video** in the recording folder.

Current version and changes: see [CHANGELOG.md](CHANGELOG.md) or the **Changelog** tab in the app.
[Integration roadmap for the ACC/AC EVO Overlay Suite (German)](docs/suite-integration.md)


Official rules: [LFM ACC reporting guideline (PDF)](https://drive.google.com/file/d/13kz8WVGOGjbKvZv7in6232_IgYrWa41U/view) · [LFM FAQ on reports](https://lowfuelmotorsport.com/faq?tab=faq). The **Guideline** tab in the app links to both.

![Record tab: driver list, involved drivers, time window and recording plan](docs/screenshots/record.png)

---

## Contents

- [Features](#features)
- [Screenshots](#screenshots)
- [Requirements](#requirements)
- [Setup](#setup)
- [Recording a report](#recording-a-report)
- [Recording modes](#recording-modes)
- [Saved replays](#saved-replays)
- [Settings](#settings)
- [Troubleshooting](#troubleshooting)
- [Building](#building)
- [Disclaimer](#disclaimer)
- [License](#license)

---

## Features

| Area | What the tool does |
|---|---|
| Driver list | loads the LFM entry list via session ID (or link) and split; alternatively the car list from the ACC replay |
| Views | both involved drivers with **Far Chase**, optionally **cockpit with steering wheel** and **top view** (ACC camera or free camera F7); as a **third party** both involved drivers plus your own view and any number of extra views |
| Standings | TAB overview as a separate section at the start of the video |
| One video | OBS is paused between the views – no jumps in the video |
| Modes | single incident · multiple incidents · blue flag (whole lap, ×1–×8) |
| F9 | global hotkey that also works directly in ACC; during a recording F9 cancels it. Confirmation by sound and an overlay on top of ACC, also when a recording is completely finished |
| Dry run | the complete sequence in ACC without OBS recording |
| Start check | before every recording checks ACC, the ACC window, OBS, scene, recording folder and disk space; also available as a button |
| Files | automatic file name from a template and a folder per event, e.g. `2026-12-07_GT3-Sprint-Series_Monza\Report_352579_S1_No44-Doe_vs_No12-Example_07-18.mkv`, "Open folder" |
| Checks | video length (max. 3 min), report counter per race, OBS check, warning as long as ACC reports no replay time |

## Screenshots

**Multiple incidents** – mark each incident with F9, all of them end up in one video:

![Multiple incidents mode with three marked incidents and the recording plan](docs/screenshots/multiple-incidents.png)

**Blue flag** – F9 sets lap start and end, playback can be sped up:

![Blue flag mode with lap start, lap end and playback speed](docs/screenshots/blue-flag.png)

**Settings** – ACC broadcasting, OBS WebSocket, file name templates and hotkeys:

![Settings tab with ACC, OBS and file name settings](docs/screenshots/settings.png)

**Guideline** – summary of the LFM reporting rules with links to the official documents:

![Guideline tab](docs/screenshots/guideline.png)

> The screenshots show the real app with sample data. ACC and OBS were simulated, so the drivers, times and folders are examples.

## Requirements

- Windows 10/11
- Assetto Corsa Competizione with the broadcasting interface enabled
- OBS Studio 28 or newer (obs-websocket is built in)

## Setup

### 1. ACC broadcasting
File `Documents\Assetto Corsa Competizione\Config\broadcasting.json`:

```json
{
  "updListenerPort": 9000,
  "connectionPassword": "asd",
  "commandPassword": ""
}
```

You can also do this in the tool: **Settings → ACC Broadcasting → "Write broadcasting.json"** (backs up the original file once as `broadcasting.json.bak`). Restart ACC afterwards.

### 2. OBS WebSocket
In OBS: **Tools → WebSocket Server Settings → Enable WebSocket server** (default port 4455).
Enter the password in the tool under **Settings → OBS WebSocket** and click **"Test connection"**. Then you can pick the **scene for reports** there.

> Pausing between the views only works if the recording in OBS uses its own encoder – i.e. **not** "Same as stream". Otherwise the tool records continuously and says so in the log.

### 3. HUD in ACC
The pedal display (throttle/brake) must be visible in the replay HUD. You set this up once in ACC.

### 4. Your Steam ID
Enter it under **Settings → Drivers & cameras**. Your car is then selected automatically after loading the entry list.

## Recording a report

1. Open the replay in ACC and **play it for a few seconds** – only then does ACC report the replay time.
2. **Driver list:** enter session ID and split → **Load entry list** (without LFM: **Load car list from ACC replay**).
3. **Involved drivers:** select yourself and the reported driver, if needed third party, cockpit or top view.
4. **Time window:** choose a mode, scrub the replay to the incident, set the seconds before/after.
5. **Recording:** check the plan and video length, optionally run a **Start check** or **Dry run** first, then **Start recording** (or **F9** in ACC). Pressing **F9** again cancels the recording. A reminder appears over ACC for up to four seconds during setup. Keep ACC in the foreground and avoid mouse and keyboard input until the completion message, unless the recorder prompts you.

The tool brings ACC to the front, shows the standings, plays every view from the start point, controls OBS and pauses the replay at the end.
The file name and **"Open folder"** appear in the log.

## Recording modes

| Mode | How to use | Result |
|---|---|---|
| **Single incident** | scrub to the incident, "Start recording" or F9 | clip around the current replay position |
| **Multiple incidents** | mark each incident with F9 | all incidents one after another in one video; incidents close together are merged |
| **Blue flag** | F9 alternately sets lap start and end, choose speed ×1–×8 | the whole lap; the 3-minute limit does not apply here |

For a blue flag the tool sets the speed via the replay bar and **always back to ×1 before the replay ends** – also on cancel.

## Saved replays

For a replay loaded from the menu, ACC sends no car list and does not accept direct jump and focus commands. The tool detects this and then works via the keyboard:

- **Assign cars:** switch to the car in ACC and click **"Take focus"** next to the role in the tool.
- **Enter names:** type the driver name in the name field next to it. It goes into the file name without a race number (with an LFM entry list the name is taken from the list, then with the race number).
- **Control:** replay bar via arrow keys + Enter (−5 s, +5 s, pause, speed). The tool hides the bar with a click into the picture and then takes only the necessary steps from "Play/Pause" (the route via the edge as a fallback). Shift + arrow right switches to the next car, Shift + arrow up to your own.
- Every step can be tested under **Settings → Replay control**.

In the replay directly on the server (before leaving the session) everything works automatically via the broadcasting API.

## Settings

Stored in `%APPDATA%\LFM Report Recorder\config.json`, the report counter in `reports.json` in the same folder.

| Section | Contents |
|---|---|
| ACC Broadcasting | host, port, passwords, read/write broadcasting.json |
| OBS WebSocket | connection, scene for reports, recording folder |
| Files & hotkeys | automatic renaming (templates for file name and event folder), F9 on/off, sound and overlay on F9, clear report counter |
| Drivers & cameras | Steam ID, cameras for Far Chase, cockpit and top view, F7 values (automatic or by hand) |
| Sequence & standings | pre-roll (default 7 s, existing values retained), pauses between views, standings duration |
| Replay control | mode (automatic / keyboard / API), key gap, tests |

File name placeholders: `{race}`, `{split}`, `{event}`, `{track}`, `{date}`, `{reported}`, `{me}`, `{involved}`, `{mode}`, `{time}`. The German placeholder names of versions up to 0.10 (`{rennen}`, `{strecke}`, …) still work.

## Troubleshooting

| Problem | Solution |
|---|---|
| "ACC does not report a replay time yet" | play the replay in ACC for a few seconds |
| Driver marked red in the plan | focus the car in ACC and click "Take focus" |
| Bar does not react with F7/Helicam | solved automatically: the tool operates the bar with the chase camera |
| F9 does nothing | F9 is taken by another program – see the note in the app |
| Pausing in OBS fails | don't set the recording encoder in OBS to "Same as stream" |
| Debugging | click "Copy log" in the log and pass the text on |

## Building

Requires: Rust (https://rustup.rs).

```bat
cargo build --release
```

or run `build.bat`. The EXE is then at `target\release\lfm-report-recorder.exe` and contains everything (icon, font, logo) – no installation needed.

`cargo test` checks the protocols (ACC packets, OBS login, LFM data) and plays through complete recording sequences against simulated ACC and OBS servers.

Font: Fira Sans (SIL Open Font License, see `assets/FiraSans-OFL.txt`). LFM logo used with permission.

## Disclaimer

This is an independent hobby project. It is **not affiliated with, endorsed by or connected to Low Fuel Motorsport (LFM) or Kunos Simulazioni** in any way. "Low Fuel Motorsport", "LFM", "Assetto Corsa Competizione" and "Kunos Simulazioni" are names and trademarks of their respective owners and are used here only to describe what the tool works with.

The software is provided **"as is", without any warranty**. Use it at your own risk. The author accepts **no responsibility or liability for errors**, incorrect or incomplete recordings, rejected reports, lost data or any other damage resulting from its use. Always check your video against the official LFM guideline before submitting a report.

## License

The source code is licensed under the [MIT License](LICENSE). The bundled Fira Sans font is under the SIL Open Font License; the LFM logo is not covered by the MIT License and is used with permission.

## Incident manager (experimental)

### Automatic capture

Enable **Incidents → Auto capture** once. With the recorder running and connected, live qualifying and race sessions each start a new archive entry, including offline sessions. Practice stays manual. Stop pauses the current session. Turning off automatic capture prevents future starts. After interrupted telemetry, capture may resume in a separate entry. Verify My car # before using Mine.

The editable title uses the server name from the local AC2.log when available, track, session type and local time. LFM labels with a unique 5–9 digit number are shortened to the presumed session ID and split if recognized. Check this against the event before reporting.

### Scan a saved replay

Open a saved replay in ACC. Automatic detection is on by default and independent of live capture. With a stable replay clock the recorder searches Documents\Assetto Corsa Competizione\Replay, including subfolders up to six levels deep, plus the last folder used for a manual import. It checks the track suffix of the standard ACC filename and the duration in the v25 header (within 3 seconds of elapsed plus remaining time). Files containing “highlights” anywhere in their name (case insensitive) are excluded from auto-detection and suggestions. They can still be selected via Browse. When there is no unique duration match, up to six same-track candidates appear with their durations. This is an inferred match. Verify the displayed name before recording. An unchanged file already imported with this version reopens its archive entry.

If telemetry is missing, the filename changed or there are multiple matches, click **Browse…** in Incidents and select the extracted .rpy file. Selection starts the scan. Use **Detect again** after a folder change. Race numbers and ACC IDs appear in the driver picker. During replay playback the selected import supplies fallback IDs when ACC and manual assignments have no mapping. Check the focus in ACC before recording.

Select your driver, then enable **Mine**. The experimental reader supports the tested ACC v25 layout up to 512 MiB. It checks all pairs using approximate vehicle rectangles. Replay? entries are candidates and may include near misses or miss real contacts. The reader uses the embedded server name and keeps the filename. LFMPR practice labels are preserved without inferring a session ID. Tested with one offline race and one online practice. Other layouts, including nonconsecutive car IDs, may be unsupported. Verify the replay and timing before recording.

Use **Details & video → Delete incident** or **Delete session** and confirm. Session deletion removes all its entries. Video files and recording history are kept.

### LFM driver mapping

Load the LFM entry list in Record. Incidents matches the session ID and split in the title. A single-split event only needs the ID. If identification is inconclusive, verify the event and choose **Link LFM**. The names are saved with the selected session. The incident list and filters use replay numbers.

Under **Driver mapping**, equal numbers are the default. Choose a different LFM driver for one car, or set **From replay #**, choose **LFM −1** or **LFM +1** and check the preview before **Apply shift**. For example, starting at #12 with +1 maps replay #12 to LFM #13, #13 to #14 and so on. The shift replaces corrections in that range. Missing target numbers and duplicate assignments block the shift. Reset restores equal numbers. With the linked list loaded, reports use LFM numbers and names while the camera uses the original ACC car.

### Manual capture and review

1. Connect to ACC. Load the entry list in Record, select your number, then open **Incidents → New session**. Use a separate session for each race. Check **My car #**.
2. **Start live capture** collects ACC Accident messages while connected. F8 adds a personal marker. Once enabled, F8 stays registered until exit and only marks during capture. Stop capture before opening a replay. Capture also stops on stale telemetry, a changed session key or replay playback.
3. Open the matching replay yourself. Use **Jump −10s** with writable ACC broadcasting and active replay telemetry. Adjust the signed replay offset in milliseconds if the clocks differ. **Mark now** can also bookmark the current replay position.
4. Check the message and fill in A/B and lap. Zero means unknown. ACC can report solo accidents or separate messages for each participant. Only exact repeats with identical car index and timestamp are suppressed. Dismiss redundant alerts. **Mine** filters assigned numbers, including your manual markers. Grouping uses race numbers, so teammates share a group.
5. Click **Record** on a row to review the drivers and cameras in Record. If My car is unset, choose your car. Third-party reporters choose which driver to report. The row replaces existing markers with the incident time plus offset, even if playback moves. Check the plan and press **Start recording**. For several incidents involving the same pair, select them and use **Prepare report** for review or **Record now** to start directly. The selection includes hidden rows. Both workflows reset extra views. Submission remains manual.

Both jumps try to focus car A before seeking. **Focus A** and **Focus B** switch cars without seeking, pausing or starting OBS. Playback continues if it was running. If ACC cannot confirm the car, the jump still runs and the status reports the focus problem.

**Jump to Incident** targets the incident time plus the configured offset. **Jump −10s** targets ten seconds before that same time, clamped to the replay start. Hover for the target. For saved replays, select Automatic with the replay bar enabled and keep ACC in focus at 1×. The preview pauses for verified five-second steps, corrects overshoot and plays through the target. Long jumps take time. F9 (when registered) cancels navigation. Check the reached time in Incidents. Direct-only mode sends a single replay-clock request and cannot force a saved replay to respond.
6. Under **Details & video**, link a finished recording from history to set Recorded. Update Submitted manually after filing. Notes, video paths, status and incidents are local in incidents.json next to config.json.

For the Overlay Suite, reuse src/incidents.rs (serde only). The host supplies session boundaries, live signals and persistence. The egui adapter, global hotkey, ACC connection and OBS job remain in the standalone app.

### Pit lane contacts

The Incident Manager hides likely pit lane overlaps by default. Clear **Exclude pit lane contacts** to review them all, or use **Include suspected ghost contacts** to bring back just the deep overlaps. **Show only my incidents** uses My car. Hiding a pit contact clears its recording selection but keeps the row in the archive.

The scanner estimates garage locations from parked cars at the start of ACC Q/P/O replays or from apparent returns to the garage in races. Both cars must be moving slowly near a pair of parked cars. This is a geometric estimate without a confirmed ACC ghost flag. It can miss pit entry and exit, small grids and replays without enough garage positions. Review the unfiltered list if a contact is missing. Live alerts and manual markers are unaffected. Reopening an older replay updates matching rows without restoring deleted incidents.
