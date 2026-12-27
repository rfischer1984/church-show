# Church Show

Presentation software for running church services on screens: planning a service ahead,
then showing its songs, slides, Bible passages and media live.

## Library

**Presentation**:
A set of slides saved as one file in the library (a `.bcog`).
_Avoid_: Deck, document, show

**Song**:
Lyrics and their order, kept in the library and shown as slides.

**Playlist**:
An undated, ordered list of items to show.
_Avoid_: Set list

**Service**:
A dated (and timed) list of items to show, split into sections.
_Avoid_: Event, playlist (for a dated one)

**Section**:
A named part of a service (Pre-Service, Worship, Announcements, Message, Response, Post-Service) holding its items in order.
_Avoid_: Segment, block

**Loop section**:
A section whose items play by themselves on a timer and start over, such as Pre-Service.

**Item**:
One entry in a playlist or service: a presentation, song, Bible passage, media, countdown, announcement, trivia or QR code.
_Avoid_: Cue (a cue is one slide), entry

**Group**:
An item together with its slides, as the operator sees it in a service. Menus and messages say group.

**QR code item**:
An item that shows a QR code for a link, with an optional caption, drawn by Church Show.

**Lane**:
A named group of screens, set up in Settings → Lanes, such as Front (Left and Right) or Stream. Each section of a service can give a lane its own list of items, shown on the lane's screens instead of Main while that section runs. Main is the lane every screen is in; it can't be renamed or removed. A screen is in at most one other lane.
_Avoid_: Track, screen playlist

**Kept lane**:
A lane that stays on its screens after its section ends, until a later section gives that lane other items. A lane that isn't kept ends with its section, and its screens go back to showing Main.

**Service clip**:
A new presentation made from slides picked out of another presentation to add them to a service. It's a copy: later changes to the original don't reach it.
_Avoid_: Excerpt, linked slides

## Teams and sharing

**Sync server**:
The server a church runs for accounts, syncing and teams. The project is Church Show Sync. Some messages in the app and some of the code still call it SuiteSpot, its earlier name.

**Team**:
A group of people who plan and run services together, such as a worship team or a youth team. A server can hold several teams, set up by an Admin on the server.
_Avoid_: Group, organization

**Team Library**:
A team's shared library, where its services and the presentations, songs and media they use live, so its members can work on them together.
_Avoid_: Shared folder, space (the server's word)

**Owner**:
The person a service belongs to. Decides who else may change it.

**Can edit**:
Permission to change a service: its items, sections, lanes and the slides of the presentations in it.

**Can view**:
Read-only permission: open, rehearse and present a service, but not change it.

**Team Lead**:
A team member who adds and removes that team's members. Appointed by an Admin.

**Can comment**:
Permission to leave comments on a service without changing it.

**Comment**:
A note left on a service, section or item for the people planning it, such as "Can we swap verse 2 and 3?". Never shown on a screen.
_Avoid_: Note (slides have notes), message (that's the stage or chat)

**Service template**:
A team's starting point for new services: sections, lanes, time, and optionally a repeat such as every Sunday at 10:30.
_Avoid_: Starting sections (its old name)

**Version History**:
Earlier saved versions of a service or presentation, any of which can be restored.

## Import

**Editable import**:
A PowerPoint file read by Church Show itself into real slides that can be changed afterwards.

**Exact look import**:
A PowerPoint or Keynote file brought in as one picture per slide, made by PowerPoint or Keynote on that computer, looking exactly as it did there.

## Screens

**Screen**:
A named place Church Show shows things, such as a projector, a TV or an NDI stream (Left, Right, Lobby, Stream), set up in Settings → Screens.
_Avoid_: Output, display, channel (code words for the same thing)

**Main**:
The live show the operator runs: the items and slides Next, Previous and the clicker move through. Main is not a screen; screens show it.
_Avoid_: Main screen, main output

**Show Main**:
What a screen does unless a lane says otherwise: shows Main's current slide in that screen's own look.
_Avoid_: Follow Main, mirror

**Stage screen**:
A screen for the people on stage that shows only text: Main's current and next words, notes, the clock and timers, and stage messages.
_Avoid_: Confidence monitor, stage display

**Presenting computer**:
The computer chosen to run a **Service**. Its **Screens**, and which lane each one is in, decide where the service's **Lanes** show.

**Stage message**:
A short message sent only to the Stage screen, such as "5 minutes" or "Wrap up".

**Alert**:
A short notice shown on top of whatever chosen screens are showing, without stopping it, such as a Children's Church pager number.
_Avoid_: Message (that's the stage), announcement (that's an item)

**Look**:
How a screen draws a slide: which layers show, and on a live stream screen its template.

**Live stream screen**:
A screen with Live stream on: it draws everything, Main's slides too, in its own template, such as a lower third.
_Avoid_: Look set (removed in 0.55.0)

## Streaming

**Go live**:
Starting the stream in vMix with the Go live button (off since 0.89.0), after a 10-second countdown that can be cancelled. Only ever done by hand.
_Avoid_: Broadcast, publish

**Nudge**:
A question at the bottom of the window that suggests going live or stopping the stream ("The message is starting. Go live?"). It never does anything by itself.
_Avoid_: Prompt, popup, auto-start

**vMix row**:
One line of Settings → vMix: what vMix shows while a section with that name is on screen, and whether the stream hears the sound board. A service can override a row for one section.
