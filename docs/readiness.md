# Ready to present?

Added in 0.56.0. The window has a title and service line, a count, a card for each check, and three buttons at the
bottom.

## When it runs

- Pressing **Present** runs the check first. All ready: presenting starts at once, no extra click. Anything else: the
  **Ready to present?** sheet opens.
- **Check** in the Present area runs it any time (for example the night before).
- It never opens while presenting.
- **Automatic check** (0.66.0): the same check runs in the background at start, 1.5 s after a service opens or changes,
  after Stop presenting, and every 5 minutes. Never while presenting or with the sheet open, and it never opens the
  sheet. It puts a dot on Check (amber: warnings, red: a problem) and, once per service until the service is ready
  again, a status line: "“Sunday” has 2 warnings. Press Check to see what to fix." The tick box "Check in the
  background" in the sheet turns it off (setting `auto_check`, default on).

## What it checks

Only the service or playlist open in the workspace (what Present would start). Cards, in order: Screens, Lanes,
Media, Sound, Words, Fonts, Bibles, Templates, Sync, This computer.

| Check | Critical | Warning |
|---|---|---|
| Screens | The main display isn't connected | Another enabled screen's display isn't connected; NDI isn't installed for an NDI screen |
| Lanes | | A lane the service uses has no screen ticked |
| Media | A picture, video or audio file is missing or can't be read | A file is still in the cloud (it downloads when needed) |
| Sound (0.67.0) | The service has audio or video and the computer has no sound output | The output is muted or turned all the way down; Church Show's own volume (Settings → Audio) is at 0. Nothing is checked when the service has no audio or video. Ready: "Sound plays on MacBook Pro Speakers." (the system's default output, `platform::sound_output`) |
| Fonts | | A font the slides use, or a template brings in, isn't installed (another font shows) |
| Bibles | A passage's translation isn't installed | |
| Templates | | A section, lane or Live stream template file is missing (the slides' own look shows) |
| Words (2026-12-08) | | An item's words run past the bottom of their box, or shrink below 28 px on a 1080p screen (`SMALL_WORDS_PX`) |
| Sync (2026-12-08) | | Sync failed; last good sync over a day ago; files still downloading (Library and Shared with me). Not signed in: "Sync is off on this computer." |
| This computer (2026-12-08) | Under 1 GB free on the app's disk | Under 5 GB free; the Remote is on but only on localhost (no Wi-Fi or Ethernet address) |

Words are measured the way the screens draw them (`Renderer::words_fit`, the same fitting the screens use):
- with the item's section template (a service's sections; none, or a template that isn't here, means Main's), or for
  a lane's items the lane's template (the service's, else Settings → Lanes);
- then once more for each enabled live stream screen with a template that shows the item: Main's items on every
  such screen except those whose lane has its own items or Blank in that section (a lane kept from an earlier
  section counts); a lane's items on its own live stream screens, unless the lane has a template of its own.
  These problems name the screen: "Words are small in John 3 on Live Stream", and the advice names the template
  ("the Lower Third template shrinks the words to 16 px… pick a template with a bigger words box").
- The Fonts card also checks the fonts the templates bring in.

Later: audio output, memory.

## Fixes

One button per problem where a safe one exists: **Download** (cloud files), **Show** (jumps to the item),
**Screen Settings**, **Install NDI Tools**, **Audio Settings** (Church Show's Settings → Audio), **Sound Settings**
(the computer's own Sound settings: `x-apple.systempreferences:com.apple.Sound-Settings.extension` on a Mac,
`ms-settings:sound` on Windows). Nothing changes files or settings on its own.

## Going ahead

Never blocks the show. Warnings only: the main button reads "Present on N screens". A critical problem: it reads
"Present Anyway".
