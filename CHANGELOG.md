# Changelog

Version scheme x.y.z: major extensions or design changes increase x, small feature changes y, bug fixes z.

## 0.15.6 – Unreleased
- Search nested replay folders without a depth limit. When no track match fits, accept a unique duration match within three seconds and flag the track mismatch.

## 0.15.5 – Unreleased
- Refresh ACC track information during replay playback and discard stale scans when switching sessions or tracks.
- Support the ACC v25 header layout found in Paul Ricard LFM qualifying.

## 0.15.4 – Unreleased
- Show a brief hands-off reminder over ACC during recording setup. The existing overlay setting controls it.

## 0.15.3 – Unreleased
- Use the configured pre-roll before each normal view. Default to seven seconds and preserve saved values.
- Start normal saved replay captures on the preceding whole second, including standings. Retry one late start before starting or resuming OBS. Keep the requested clip end.

## 0.15.2 – Unreleased
- Allow navigation to use part of the recording pre-roll, retry early when camera setup needs more time and check the actual capture start before starting or resuming OBS.

## 0.15.1 – Unreleased
- Bring ACC forward for incident focus requests, including the currently selected car.
- Seek normal saved replay clips with the verified preview controls. Monitor playback and recover once from a pause during a normal clip. Stop incomplete recordings if playback cannot continue.

## 0.15.0 – Unreleased
- Open Record from an incident row to review drivers and a fixed time marker before starting OBS.
- Focus car A before either incident jump. Switch between A and B without seeking using the focus buttons in each row.

## 0.14.1 – Unreleased
- Use saved replay duration minus ACC remaining time for preview, markers and recording. Avoid using the race countdown at replay start.
- Allow one longer full replay on the same track when ACC reports a shorter duration. Require file detection or selection for saved incident jumps.

## 0.14.0 – Unreleased
- Detect or browse replays in Record and import drivers with linked LFM names and number corrections.
- Show the clicked incident and target during jumps. Guard against switching files via instant replay.

## 0.13.1 – Unreleased
- Jump to the incident or ten seconds before it. Verify the replay clock and correct overshoot.
- Refresh ACC track data on replay entry, show nearby files on failed detection and exclude highlights from automatic selection.

## 0.13.0
- Match LFM names by race number, correct individual entries or preview a one-number shift from a selected car onward.
- Detect a saved ACC replay by track and duration, scan it automatically and reuse saved reviews.
- Browse for replays with the Windows file picker. Keep race numbers and ACC IDs together for recording.

## 0.12.0
- Start recordings from Incidents. Preview jumps now support saved replay controls, position checks and cancellation.
- Optional automatic incident capture for qualifying and races, editable server-based titles and driver selection.
- Delete individual incidents or entire sessions with confirmation.
- Experimental local ACC v25 replay scanner for possible contacts.

## 0.11.0 – 2026-12-13
- The whole program is now in English: interface, messages, log, overlays, README and changelog
- File name templates use English placeholders: `{race}`, `{split}`, `{event}`, `{track}`, `{date}`, `{reported}`, `{me}`, `{involved}`, `{mode}`, `{time}`. The German names of earlier versions (`{rennen}`, `{strecke}`, …) still work, and unchanged default templates are switched to the new defaults automatically
- File names are in English: `No44-Doe` instead of `Nr44-Mustermann`, `BlueFlag` and `3Incidents` instead of `BlaueFlagge` and `3Vorfaelle`, `Car4` instead of `Auto4`
- A corrupt settings file is now backed up as `.broken` (previously `.defekt`)

## 0.10.1 – 2026-12-07
- Driver rows: car field narrower, name field uses the remaining width

## 0.10.0 – 2026-12-07
- Name field next to "Take focus" for every involved driver. With an LFM entry list the name is filled in when picking the driver and can be chosen from the entry list via the arrow menu, otherwise it is typed by hand
- The file name uses these names: with an LFM entry list race number and name (`No44-John-Doe`), without an entry list just the name (`John-Doe`)

## 0.9.0 – 2026-12-07
- Start check before every recording (F9 or button): ACC responds, ACC window is running, OBS is connected and not already recording, the selected OBS scene exists, the recording folder exists and has enough disk space (at least 1 GB). If something is missing, the recording does not start, the overlay on top of ACC names the reason and the log shows all points
- New "Start check" button next to "Dry run": checks the same without recording
- File name from a template with placeholders (Settings → Files & hotkeys). Default: `Report_352579_S1_No44-Doe_vs_No12-Example_07-18`, now with both involved drivers
- Finished recordings go into a folder per event inside the OBS recording folder, e.g. `2026-12-07_GT3-Sprint-Series_Monza`. Clearing the template turns this off
- Safe file names: no spaces, no `#`, `%` or `&`, no doubled separators, limited length. Existing files are never overwritten (_2, _3 …)
- "Recording" shows in advance what the file will be called
- Without an LFM entry list: folder `Date_Track` (date in local time), driver name from the ACC car list, cars only assigned via "Take focus" are called `Car4` (ACC index)

## 0.8.0 – 2026-12-07
- F9 during a recording cancels it (previously F9 was ignored)
- At the end of a recording a sound and an overlay on top of ACC appear: "Recording finished", "Recording cancelled" or "Recording failed". This only happens once everything is done, i.e. speed, mouse wheel and replay have been reset. Can be turned off like for F9
- Confirmation sound with a volume slider (default 30 %) under Settings → Files & hotkeys. The sound is now generated by the tool instead of using the loud Windows beep

## 0.7.3 – 2026-12-07
- Saved replay: before rewinding with "−5 Seconds" the replay is paused and only resumed afterwards. This saves clicks, especially for a blue flag at increased speed
- F7 camera: when turning the mouse wheel back, the tool holds the left mouse button in the picture (without moving), because ACC ignored the wheel otherwise. The test button turns it back the same way after 1.5 s

## 0.7.2 – 2026-12-07
- Blue flag: after the recording the speed is reset step by step and measured after each press until it is at ×1. Previously too many clicks ended up at ×0.125
- F7 camera: before turning the mouse wheel back the tool clicks into the picture so ACC is surely in the foreground and the replay bar does not capture the wheel

## 0.7.1 – 2026-12-07
- F7 camera: new defaults for a new settings file: arrow down 6000 ms, mouse wheel up 6 notches (mouse down 4000 px and rotation 650 px as before). Existing settings stay unchanged

## 0.7.0 – 2026-12-07
- F7 camera: before moving up, the tool turns the mouse wheel up (default 2 notches) so the camera moves faster. Adjustable under "Speed: mouse wheel up". After the F7 view it turns the wheel back by the same amount so the next report from the same replay starts with the old speed again (also after the test button and on cancel)

## 0.6.2 – 2026-12-07
- Click into the picture: the mouse pointer now stays in the center of the picture instead of jumping back right away. ACC evaluates the click a little later and otherwise executed it at the old mouse position

## 0.6.1 – 2026-12-07
- Click into the picture: the tool brings ACC to the front, moves the mouse pointer to the center as a real mouse movement and only clicks once it is there. Previously the click sometimes landed where the mouse was last (e.g. over the tool or the standings HUD)

## 0.6.0 – 2026-12-07
- Replay bar: the tool no longer counts from the edge of the bar every time but starts at "Play/Pause" (click into the picture, then 1 to 4 key presses instead of up to 20). If that fails, it takes the route via the edge as before
- Blue flag: the speed is verified after setting it and after resetting it to ×1, and repeated via the edge of the bar if needed

## 0.5.2 – 2026-12-07
- Blue flag: resetting to ×1 after the last view is no longer visible at the end of the video
- "Write broadcasting.json": the backup of the original file is no longer overwritten on the second write
- Time display: e.g. 59.96 s shows as "01:00.0" instead of "00:60.0"
- Click into the picture uses the configured height everywhere
- Code cleaned up (modes as fixed types, unused code removed); config.json stays compatible

## 0.5.1 – 2026-12-07
- Cancel during the standings: TAB no longer stays pressed
- Internal error during the recording: the tool no longer hangs on "Recording running", releases held keys and stops the OBS recording
- Corrupt settings or report counter are no longer silently replaced by defaults: the old file is backed up and reported at the top of the app
- Settings are saved safely (to a temporary file first), save errors are shown
- If OBS cannot stop the recording on cancel, this now shows in the log

## 0.5.0 – 2026-12-05
- Guideline tab: link to the official LFM ACC reporting guideline (PDF) and the LFM FAQ on reports

## 0.4.1 – 2026-12-05
- Buttons briefly "breathe" on click (glowing outline) so you can see the click registered
- "Save settings" briefly shows "✔ Saved"
- "Cancel" during the recording shows "Cancelling …" until OBS has stopped and the replay is paused

## 0.4.0 – 2026-12-05
- Feedback on F9: confirmation sound and a short overlay at the top of the screen (on top of ACC, without taking the focus from ACC), e.g. "Incident 2 marked · 14:05.9"
- Errors are reported as well (low sound, red overlay), e.g. when ACC does not report a replay time yet or a recording is running
- Sound and overlay can be turned off individually under Settings → Files & hotkeys, with a test button

## 0.3.0 – 2026-12-05
- New "Changelog" tab in the app
- README completely revised, changelog also in the repository

## 0.2.1 – 2026-12-05
- Blue flag: playback speed directly adjustable as ×1 to ×8
- Blue flag: speeding up also works in the live replay; the speed is always back at ×1 before the replay ends (also on cancel)
- Multiple incidents in the live replay: the tool jumps anew for each incident so the replay does not end midway
- Version number in the window title and in the header

## 0.2.0 – 2026-12-05
- Recording modes: single incident, multiple incidents (all in one video), blue flag (whole lap, mark start/end)
- Global F9 hotkey, also directly in ACC: start recording, mark incident or set lap start/end
- Dry run: complete sequence in ACC without an OBS recording
- The finished recording is renamed automatically (e.g. Report_352579_S1_#44-Doe_07-18.mkv), "Open folder"
- Report counter per race with a warning from 2 reports
- OBS check: choose the scene for reports, shows the active scene and recording folder, check at program start
- The log can be copied and is larger

## 0.1.x – test versions
- Recording according to the LFM reporting guideline: views of the involved drivers (Far Chase), optional cockpit and top view, third-party mode
- LFM entry list via session ID and split, alternatively the car list from the ACC replay; assignment via "Take focus"
- OBS control (start, pause, resume, stop) via obs-websocket
- Replay control via the broadcasting API and, for saved replays, via the replay bar using the keyboard
- Standings (TAB) as a separate section at the start, the replay is paused after the recording
- Top view with the free camera F7 (automatic or by hand with a prompt window)
- Note and lock as long as ACC does not report a replay time yet
- Design in LFM colors, program icon and LFM logo
