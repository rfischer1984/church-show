# vMix control

**Off since 0.89.0.** The code and saved settings (`vmix.json`) are kept, but nothing is sent and no control shows.
`FEATURE` in `src/bin/present/vmix.rs` turns it back on.

Church Show controls vMix; it doesn't include any vMix
code. Built so OBS can be added later behind the same controls.

## Setup at church

- vMix runs on the **same computer** as Church Show: connect to `localhost:8088` (web API),
  with the TCP API on 8099 for live status if needed.
- Slides reach vMix through Church Show's **NDI output** (unchanged).
- **Settings → Streaming**: address (default this computer), port, **Test connection** (shows
  "Connected to vMix 28" or the reason it can't connect), and the inputs, picked from a list
  read from vMix: camera, Church Show's NDI input, the sound board's input.

## The stream button

- A **Go live** button next to Present (red outline). One click starts a 10-second
  "Going live in 10… Cancel" countdown, then starts the vMix stream.
- While live it turns solid red: **LIVE 12:34**, plus **· REC** when vMix is recording.
- Clicking it while live asks "Stop the live stream?". Recording start/stop is in its
  right-click menu.
- When vMix isn't reachable, it's gray ("vMix off"). Church Show keeps retrying quietly;
  nothing pops up and slides are never slowed down.
- **Nudges** (messages at the bottom, never automatic actions):
  - When the **Message** section starts and you aren't live: "The message is starting. Go live?"
    with Go live / Not now.
  - When the section after the Message starts and you're live: "The message has ended.
    Stop the stream?" with Stop / Not now.

The stream is **only started and stopped by hand**.

## Switching by section

- Church Show tells vMix what to show as the service moves between sections. vMix follows the
  section that's on screen (a song after the sermon goes back to that song's setting).
- Settings → Streaming has a table, one row per section name; a service can override a row:

| Section | vMix shows | Stream sound |
|---|---|---|
| Pre-Service | Countdown / "starting soon" | Off |
| Worship | Hold screen | Off |
| Announcements | Slides full screen | On |
| Message | Camera, slides small when a verse is up | On |
| Response | Hold screen | Off |
| Post-Service | "Thanks for joining" | Off |

- Today only the **Message** row matters (music isn't streamed); the table is ready for later.
- "Stream sound off" mutes the **sound board's input in vMix**, so the room still hears it.
- Streaming music later needs a **CCLI Streaming License**.

## Later (not in the first vMix release)

- Lower-thirds: song lyrics, Bible reference or speaker name sent to a vMix title.
- Buttons to switch inputs by hand, and a countdown input before the service.
- Starting and stopping the stream automatically.
- OBS support behind the same controls.

## Off, and Macs (0.84.0)

- **Streaming software** in Settings → Streaming can be None, vMix or OBS Studio (still a placeholder). With None, the Go
  live button and a section's vMix menu are hidden and nothing is ever sent.
- vMix runs only on Windows, so a Mac starts with None. A Mac's saved vMix setting with no address (or this
  computer's) also counts as None. A Mac can still control vMix on a PC: choose vMix and enter the PC's address.
- vmix.json stores None as `"software": "off"`. Versions before 0.84.0 read that as vMix.

## As built in 0.40.0

Where the build differs from the text above, or the text was silent and a choice was made.

**What it calls.** vMix's web API on the configured address and port: `GET /api` (the state XML: `version`, `inputs` with
`key`, `number`, `title`, `type`, `streaming`, `recording`) and `GET /api/?Function=NAME&Input=KEY` for `StartStreaming`,
`StopStreaming`, `StartRecording`, `StopRecording`, `CutDirect`, `OverlayInput1In`, `OverlayInput1Out`, `AudioOn` and
`AudioOff` (the Shortcut Function Reference and Developer API in vMix's help, version 28). Inputs are called by their key (a GUID), so renaming an
input in vMix doesn't break the setting. The TCP API (8099) isn't used: the web API is polled once a second while vMix answers.
This was written against the documentation only; vMix isn't installed on the build computer, so every test runs against a
pretend vMix (see `vmix.rs` tests), not the real program.

**Data.** Settings are in `vmix.json` next to `settings.json` (which is untouched, so old settings files load as they were):
`{host, port, camera, slides, sound, hold, rows: [{section, shows, sound}]}`. An input is `{key, title}`. `shows` is
`slides` (Church Show's NDI input full screen), `camera`, `camera_verse` (camera, with Church Show's input as Overlay 1 while a
Bible verse is up), `hold` (the optional Hold screen input) or `nothing`; an unknown value reads as `nothing`. A service's own
choice is the section heading's field `vmix` (`{"shows": …, "sound": …}`, either part optional), so it syncs and older versions keep it.
A section whose name has no row and no override is left alone, except that Church Show's picture comes off the camera
(`OverlayInput1Out`) if Church Show put it there. A damaged `vmix.json` is left as it is, with a message. An address typed with
its port ("192.168.1.20:8088") is split: the part after the colon becomes the port. Anything else with a colon (an IPv6 address)
is refused with a message.

**Choices where the doc was silent.** Hold screen, Countdown and "Thanks for joining" have no picture of their own in vMix:
Countdown and Thanks are Church Show's picture (a Stream lane gives them), and Hold screen is a fourth optional input picked in
Settings. A row's rows are matched by section name, case aside. The 10 seconds can be cancelled by clicking the button again.
Go live from the question starts the same 10 seconds; Stop from the question stops at once (the question was the ask).
LIVE time counts from when Church Show first saw the stream running (vMix's state has no stream clock), so a stream started
in vMix itself before Church Show opened counts from then. The questions leave by themselves when they no longer fit (you went
live yourself). "Message section" means a section of kind Message or named Message. "The section after the Message" means any
different section that starts after it. Recording start/stop sits in the button's right-click menu next to "vMix Settings…".
Offline: a switch Church Show wanted while vMix was off is made when vMix comes back (the newest one only); Go live and recording are refused with a message.
Church Show never changes vMix until a service is presenting. Stopping presenting, or opening another service or a playlist,
changes nothing in vMix except taking Church Show's picture off the camera if Church Show put it there.

**Staying in step with vMix (review fixes, 0.40.0).**
- *Off means off.* vMix counts as off ("vMix off", gray) only after `MISSES_UNTIL_OFF` (3) looks in a row go unanswered, about
  three seconds; a single miss changes nothing. The LIVE time is kept through misses and only reset when vMix answers and isn't
  streaming. When vMix goes off during the 10 seconds, the countdown is called off and a message says so ("Going live was called off").
- *Starting….* After the 10 seconds the button shows "Starting…" (the countdown look) until vMix reports streaming, and a click
  does nothing then. If vMix hasn't reported it after 15 seconds (`STARTING_SECS`), the button goes back to Go live with a message.
  Seeing vMix streaming (started by Church Show or in vMix itself) ends any countdown, so StartStreaming is never sent twice.
- *Newest only.* The background thread takes every waiting request before it acts: new settings first, then the stream and
  recording buttons in order, then only the newest switch. It looks again before each call of a switch, so a stream or
  recording button goes out next and a newer switch replaces the rest of the one being made. When a switch is dropped this way and
  it would have taken Church Show's picture off the camera, the newer switch does that too (`vmix::newest`).
- *Problems are said.* A switch call vMix refuses shows one message ("vMix didn't switch for this section: …").
- The vMix thread's shared state recovers from a panic on another thread (the lock is never left poisoned for the button's timer),
  and it keeps no growing list of calls.
- The input pickers use the inputs vMix last reported, or those the last Test read, so "Press Test to read vMix's inputs" does what it says.

**OBS later.** `StreamController` in `vmix.rs` is the boundary (state, one call, and what start/stop stream and recording
mean); the button, countdown, questions and table only use it. OBS would be another implementation of it.

**Running section.** The section on screen is the 0.39 running section (`lane_section`, which a Pre-Service made only of lanes counts as).

## Streaming software choice (owner, 2026-11-30, ships in 0.40.0)

- The Settings page is **Settings → Streaming** (was "vMix"). At the top, a **Streaming software**
  drop-down: **vMix** (default) or **OBS Studio**.
- Each choice shows its own settings and options below it. vMix: everything above.
- **OBS Studio is listed but not working yet.** Its page shows what it will need (OBS WebSocket
  address, default this computer, port 4455, password, and the scene for each section) with a note
  "OBS control is coming in a later version", and its fields can't be used yet. Nothing is sent
  to OBS.
- With OBS chosen, the Go live button is gray with "OBS – coming soon" and does nothing; the
  nudges and section switching are off.

**Streaming software (as built).** Settings → Streaming starts with a Streaming software choice, saved as `"software": "vmix" | "obs"` in `vmix.json` (a file without it, or with an
unknown value, means vMix). OBS Studio is a placeholder: its page shows the address, port 4455, password and a scene for each section as greyed text, and nothing is stored or
sent. With OBS chosen the Go live button is gray and reads "OBS – coming soon" and does nothing, and the questions and section switching are off. In code `Software` picks the
controller (`vmix::controller`): `Vmix` talks to vMix, `Obs` is a stub that always answers "OBS control is coming in a later version" and never opens a connection; the real OBS code
replaces that stub.

## As built in 0.40.2

Stopping presentation, opening another service or playlist, and a section with
no vMix row cancel older queued section calls. This also applies while vMix is
offline and between calls of a slow switch. Required overlay removal is kept.
A call already sent cannot be recalled. Stopping or leaving the service also
clears its Go live or Stop question. Manual streaming and recording are unchanged.
The vMix control is shorter and lighter than Present, with its full status label.
