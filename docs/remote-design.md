# Phone Remote design

The Remote is the page Church Show serves on the church's network (see NETWORK.md, Remote-control API). This page
records the design it was built from in 0.53.0 and what changed since.

## Decisions

- **A web page for now.** Church Show serves the page, so it works on any iPhone or Android phone from the QR code with
  nothing to install. People can save it to the home screen. An App Store app comes later and should use the same API.
- **Home screen:** an On air card at the top (what is live, with Follow and Control), then services (Current,
  Upcoming), then playlists. Each row has a slide picture, the name and the date. Library presentations sit in a
  separate tab, not on home.
- **Follow and Control:** Follow needs no PIN and only watches. Control needs the PIN once; the phone remembers it until
  Church Show restarts.
- **Real slide pictures:** the big picture and the strip show what is on screen (backgrounds, templates), from the
  thumbnails Church Show already makes.
- **Control screen:** big current slide, notes under it, a strip of slide pictures at the bottom grouped by section with
  the live slide outlined red. Swipe or tap to change slides, plus a slim Previous / Next bar. Clear and Black sit in a
  small menu.
- **Pick the part of the service to control:** a section picker (Pre-Service, Worship, Announcements, Message,
  Post-Service) on the control screen, as a dropdown or a list, shows only that section's slides and controls it.
- **Main only** at first; lanes (Foyer, Kids, Stream) come later.
- **Both users:** the pastor on stage and a volunteer in the room. The notes panel grows and shrinks.
- **Not in the first version:** scripture search, Send to live and editing from the phone.

## Built (0.53.0)

The page is `src/bin/present/web/remote.html`; the endpoints are in NETWORK.md (`/api/services`, `/api/deck`,
`/api/thumb`, `/api/open`). Follow polls the live state; Control asks for the PIN once.

## What the design needed from the app

- Service structure for the remote: services with sections and items (today only `/api/playlists` with item names).
- Slide pictures: a thumbnail endpoint for a slide of the live deck and of any service.
- Follow without the PIN, Control with it (already how the PIN works: reading is open, control needs it).

## Phones need the operator's OK (0.68.0)

After the PIN, a phone browser asks the computer (`POST /api/phone`); the operator chooses Allow or Don't Allow. An
allowed phone keeps a cookie and stays allowed until it is removed in Settings → Remote. Apps (Companion, Stream Deck,
other Church Show computers) stay PIN-only. NETWORK.md lists the endpoints.
