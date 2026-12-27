# Screens, lanes, stage messages and alerts

Words as in `GLOSSARY.md`; the core decision is `docs/adr/0001-screen-lanes-per-section.md`. Lanes arrived in
**0.39.0**. Later sections say which version changed what.

## The church's screens

- **Left** and **Right** (the two front projectors), **Lobby** (TV), **Stream** (NDI to vMix),
  **Stage** (text only). Names, colors and displays are set in Settings → Screens (already possible).
- **Main** is the live show the operator clicks through. It is not a screen: screens **show Main**.
  Left and Right show Main almost always. One of them is the window Church Show draws first; that
  is a technical detail the operator never sees or picks.

## Three ways screens differ

1. **Everything the same:** every screen shows Main (default).
2. **One item on some screens:** the item's **Screens ▸** submenu ticks Left, Right, Lobby, Stream,
   with **Both (Main)** for Left + Right. A screen not ticked keeps showing what it had (existing
   behaviour). The submenu replaces the Screens… pop-up and stays open while you tick (0.38.0).
3. **Different things at the same time:** lanes.

## Lanes

- A section can give any screen except Stage a **lane**: its own list of items (any item kind,
  plus the new QR code item). A screen without a lane in a section shows Main.
- A lane moves on its own, never with the clicker: one item with one slide stays up; several go by
  on a timer and start over (like a loop section).
- **Kept lane**: switch "Keep showing after this section". Kept: it stays until a later section
  gives that screen another lane (or "Show Main here" / "Blank here"). Not kept (the default): it
  ends with its section and the screen goes back to showing Main.
- Lanes belong to the service: putting up something from outside the service (a library
  presentation, Scripture) doesn't disturb them. They end when another service or playlist is
  opened, or on **Clear all (Esc)**.
- Services only; playlists have no lanes.
- **Planning**: each section heading gets screen tabs (Main · Right · Lobby · Stream), a card per
  screen showing what it will do in that section ("Lobby: QR code (kept)", "Right: shows Main"),
  and picking a tab shows that screen's lane to add, drag and remove items as usual.
- **Starting lanes**: Settings → Services' starting sections can hold lanes too (Pre-Service:
  Lobby = Giving QR code, kept; Stream = countdown). New services start with them; existing
  services don't change.
- **Live**: the live area lists every screen with what it's showing, with **Show Main** and
  **Clear** buttons per screen.

## QR code item

A link, an optional caption ("Give online") and a background; Church Show draws the code. Usable
in lanes and sections (giving, website, sign-up form, Wi-Fi).

## Stage screen

- Text only, never pictures or videos: Main's current and next words, notes, clock and timers
  (as now).
- Per item **"Don't show on stage"** (for example a trivia loop the band doesn't need).
- **Stage messages**: type one or pick a saved one ("5 minutes", "Wrap up", "Mic check",
  "Slow down"); shown large across the top of the Stage screen until cleared or timed out. Never on
  any other screen. Saved messages are in Settings → Stage.

## Alerts

- Shown on top of whatever the chosen screens show, as a bar along the bottom, without stopping it.
- **Settings → Alerts** holds alert kinds: name, text with a blank, screens, how long. Examples:
  "Parent of #___ please come to Children's Church" (Left, Right, Lobby; until cleared),
  "Car with plate ___ has its lights on" (Left, Right, Lobby; 30 seconds).
- Live: an **Alerts** button in the top bar: pick one, fill the blank, Show; Clear to take it down.
- The **Stream** is never ticked by default; an alert goes to the stream only if its kind ticks it.

## Release order

0.37.0 drag and select (with fixes) → 0.38.0 shortcuts + Screens ▸ submenu → 0.39.0 screens,
lanes, stage messages and alerts → 0.40.0 vMix control.

## As built in 0.39.0

Where the build differs from the text above, or the text was silent and a choice was made.

**Data.** A lane is stored in its section's heading, as the heading field `lanes` (a list), so it
syncs, copies with the service and older versions keep it as it is. Each lane is
`{screen, screen_name, mode: items|main|blank, keep, every, items: [item…]}`; its items are ordinary service items
(plus `qr:` and `countdown:` sources). A heading without `lanes`, and every older file, loads and saves
exactly as before. Lanes are read one at a time: a lane this version can't read (a newer mode) is kept as it is when
the others are edited. Per-item "Don't show on stage" is the item field `nostage`. Starting lanes live in
`service-lanes.json` (`[{name, lanes}]`, by starting section name) and sync as their own item (`servicelanes/lanes`),
apart from `service-sections.json`: Church Show 0.38 rewrites the sections item with only names and kinds and sends
it back, which would otherwise take the lanes with it. `service-sections.json` keeps fields it doesn't know. Alert kinds,
saved stage messages and the stage message time are in `alerts.json` on that computer (not synced); if that file
can't be read, changes are refused with a message instead of writing the usual ones over it.

**Which screen can have a lane.** Every screen in Settings → Screens (Right, Lobby, Stream…). The screen
Church Show draws first (Main's window) is what the Main tab stands for; it never has a lane. Stage has none.
Screen ids differ from computer to computer, so a lane names its screen by id and by name. A lane is a screen's
when it names that screen's id; otherwise, when the id it names isn't a screen on this computer, when it names that
screen's name (case aside). A lane from before names (id only) works where the id is. Editing a lane of this screen's
own id refreshes its name.

**When a section runs.** A section runs when one of its slides goes up on Main. Pressing Present with a service open
in the workspace starts that service's first section if Main isn't showing a service or playlist; Main's slide takes over
when one of the service's slides goes up. While presenting, right-click a section with lanes, Start This Section's
Lanes, to run a section with nothing of its own on Main (Main's next slide takes over again). Lanes run only while
presenting. Jumping to a later section, or back, finds the lane in force the same way: the latest section
up to it that says anything about the screen, if it is that section or its lane is kept. Show Main here
says something, so it also ends a kept lane for the sections after it. A section with a kept Blank here
keeps the screen blank. An own-items lane with no items shows Main (and, like Show Main here, ends a kept lane before
it). A lane whose items can't be loaded leaves its screen on Main until the lane is changed.

**Timing.** A lane's slides each stay the lane's time (8 seconds unless set) or the item's own time; video-style
trivia times itself; one slide stays up for good. Lanes start over when their definition is edited while live.

**Ending.** Clear all (Esc), Clear on a screen, and Show Main on a screen end the lane in force there. It does not
start again until a different lane is in force for that screen (a later section's own). Opening another service
or a playlist ends every lane and forgets what was ended. A lane's screen ignores per-item Screens choices and
Main's slides while its lane runs. Black (B) goes to lane screens too, and stays on as their lanes go round or start.
A screen made again in Settings (a new look or mode), or added while presenting, gets the lane in force at once.

**Planning.** Tabs show Main plus every screen. The Main tab is the section's own items. A screen's tab shows
its lane with Own items / Show Main here / Blank here, Keep showing after this section, rows to move and
remove, Add QR code and Add countdown. Items come from Add to Service while the lane is open or by dragging onto the lane panel.
Remove this lane asks first. Remove Section's question says when the section's lanes go with it.
Starting lanes: Settings → Services, Lanes… on each starting section (a menu per screen: QR code, countdown, Show Main,
Blank, Keep, Remove…). No starting lanes are set by default (the church's link and screens aren't known).

**QR code item.** Link up to about 200 characters; caption up to 80; background one of Navy, Black, White, Blue.
The code is always dark on white so it scans. Added with right-click on a section, Add QR Code…, or in a lane. The picture is
made in the temporary folder when needed (each writer through its own temporary file).

**Countdown item.** The stream example needs one, so a Countdown item exists: a big clock to the service's start on its screen
("Welcome" when there is no start time or it has come). It is added to lanes only. Its clock is redrawn every second.

**Live area.** A SCREENS list under NEXT: every screen (Main, each screen, Stage while it is open) with what it shows, Show Main and
Clear. On Main, Clear clears the slide (never brings it back); Show Main does nothing there. On Stage, Clear takes the message down.
The list's rows are changed in place, so a click isn't lost while it refreshes. Clear on a screen that shows Main holds it clear
until Main moves on from where it was when Clear was pressed.

**Stage.** Stage was already text only. Don't Show on Stage is in the item's right-click menu. Stage messages and alerts are in
the **Alerts** button's menu (top bar): saved messages, Type a Message…, Clear Stage Message; alert kinds, the blank prompt, Clear
Alert. An empty message or an empty blank isn't sent. A stage message stays until cleared unless Settings → Stage sets a time
(0 = until cleared). The browser Stage page shows messages too and leaves out Don't Show on Stage items (the state it polls
lists them as `nostage_items`).

**Alerts.** The bar is drawn over Main and each chosen screen's picture, at the bottom, about a tenth of the screen high. A new
kind ticks every screen except a stream (an NDI screen). One alert is up at a time; showing another replaces it.

## One routing model in services (0.40.0)

Per-item **Screens ▸** and the section's screen tabs (lanes) conflicted in a service. Since then:

- In a **service**, the screen tabs are the only way to say what a screen shows. A service item's
  right-click menu has no **Screens ▸**; it has **Move to Lane ▸** (Right, Lobby, Stream: moves the
  item into that screen's lane for its section) and **Copy to Lane ▸** (a copy there, the original
  stays on Main).
- Items inside a lane have no Screens menu; they get **Move to Lane ▸** and **Move to Main**.
- Existing service items set with Screens ▸ to only some screens are converted once, when the
  service is first opened: the item moves into those screens' lanes for its section, with a notice
  ("2 items moved into lanes") and Undo.
- Outside services (library presentations, playlists) **Screens ▸** stays as it is, and so does the
  Scripture window's Screens button: lanes exist only in services.

## As built in 0.40.0 (one routing model, same editor on every tab)

- **No screen choice in service menus.** A service item's right-click menu has no Screens ▸ and no Move/Copy to Lane. Lanes are made in the
  screen tabs. Playlists, library presentations and the Scripture window keep Screens.
- **Services route only by lanes.** At run time a service item's own `screens` field counts for nothing (`List::screens_of`): leftovers (an item
  ticked only Main, another computer's screen ids, an item whose lanes couldn't be written) all show on Main like any other item. Playlists and
  library presentations still use it. So the `lanes_converted` marker can sync: a second computer that never converts loses nothing.
- **Conversion.** When a service is opened (`oplist::conversion`, `List::convert_screens`) an item set only to screens other than Main moves into each
  ticked screen's lane for its section, once (the service field `lanes_converted`), only on a computer with screens set up (so a service first opened on
  a bare computer keeps its choices for later). An item ticked for every screen (Main and all screens) is left alone. An item that also had Main ticked
  stays on Main with its screen choice cleared and gets no lane copy (it shows on every screen without a lane). A screen id this computer doesn't have is
  left alone, and an item whose lanes can't all be written stays as it was. Items before a service's first section are not converted. A notice names the
  screens that got lanes ("2 items moved into lanes: Lobby, Stream"); its Undo/Redo puts the whole service back only while the stored service is the
  one it changed (`oplist::swap_if_unchanged`), and otherwise says it changed since; Undo keeps the marker. Opening a service already marked does no
  work. Playlists are never touched.
- **Same editor on every tab.** Main's tab and every screen's tab use the same `LoopBar` (Advance every, Shuffle, Countdown, Loop, Options…), the same
  Options window and the same `loop-set` callback. On a screen's tab it writes to the lane: lane fields `shuffle`, `videos_timed`, `at_end` (0 start
  over = Loop on, 1 stay on the last slide = Loop off), `countdown`, `countdown_at` (all left out of the file while unchanged, so old lanes read and write
  as before). All of them work on the lane's screen: Advance every, Loop and Shuffle time it; Countdown draws the same countdown Main draws (a chip
  bottom or top right, or the whole screen in the last minute, `countdown::draw`) on that screen while the lane runs (not over a Countdown item, under
  Black or after Clear); with Videos "Play to end" a video's slide stays at least the video's length (`video::duration`; a lane screen shows a still of
  the video, as before). On Main's tab the bar is on every section that has a heading. Its Loop switch is the section's kind
  (`List::set_looping`): on makes it a Loop section; off gives it back the kind its name suggests (Other if that is Loop). With Loop off, Advance every and
  Shuffle are shown dimmed with "Off: the clicker moves the slides". Countdown works on Main with Loop on or off (a section with Countdown on runs the
  countdown timer without moving the slides). "Next section" after the last slide stays a Main-only choice in Options. Switching back to Main's tab
  shows the section's own values again (`services::show_settings`). The bar never widens its panel: its words elide and it clips, so the preview and
  live area stay inside the window. The item list is still the lane's rows (add, drag in, move, remove), not the slide thumbnails Main's panel shows. A
  lane saved with mode Main keeps Add QR code… and Add countdown.
- **Empty tab = Main.** The "Own items" and "Show Main here" buttons are gone; Blank here (a switch) and Keep showing after this section stay. A lane saved with mode Main still
  loads and behaves as before, shown as an empty tab. Rule for kept lanes: a screen's lane that exists for a section (even one emptied again) ends a lane kept from an earlier
  section, as Show Main here did; a tab never edited has no lane and ends nothing.
- **Tabs fit.** The cards share the row's width down to 120 px; with more screens than fit the row scrolls sideways and keeps the picked tab in view. Names and card text elide.
  The Main tab is "Main · all screens" and its card lists the screens that show Main (the main screen's name first).

## As built in 0.44.1

The four-square View button opens a Tiles or List menu in the Show toolbar on Main and each screen tab. Each screen
remembers its view on this computer. Tiles show the first slide for each lane
item that has a preview. Both views keep the lane's existing order and actions.
The view choice does not affect the service, playback, or output.

## Custom lanes (0.47.0)

Until 0.46 every screen in Settings → Screens had its own lane. Now lanes are set up on their own:

- **Settings → Lanes** lists the lanes. **Main** is always first, covers all screens and can't be renamed or
  removed. Every other lane has a name and ticks for the screens it covers. Add Lane and Remove are on the page.
  Show's section tabs are Main plus one tab per lane, with **Edit Lanes…** beside them to open this page.
- **A screen is in at most one lane besides Main.** A new screen is in no lane: it shows Main. Stage is never in a
  lane. The screen Church Show draws first can be in a lane like any other.
- **Names sync, screens don't.** The list of lanes syncs with the account. Which screens each lane covers is set on each
  computer, like the screens themselves, and the computer that presents decides.
- **Renaming** a lane never touches its items: a lane has an id that doesn't change.
- **Removing** a lane that services use first says how many ("Front has items in 3 services"), then hides those items
  instead of deleting them. Adding a lane with the same name brings them back.
- **Playing.** A lane's screens play it together, on one timer and at the same slide, each in its own look. When it ends
  they go back to Main's current slide. Timing, Shuffle, Countdown, Loop, Options and Keep work as before, per lane.
- **First run.** Church Show makes one lane per screen it has (except the screen it draws first), named after the screen,
  so tabs and services look as before. Lanes saved by older versions belong to the lane named after their screen.
- **Stays per screen:** the live area's screen list (Show Main, Clear), alerts, and Screens ▸ on library presentations,
  playlists and the Scripture window.

## When lanes play (0.48.0)

Until 0.47 every lane of a section started by itself when the section ran. Now:

- **Loop on starts by itself.** A lane with Loop on starts when its section runs (a slide of the section goes up on Main,
  Present with the service open for the first section, or Start This Section's Lanes). Blank here also applies by itself.
- **Loop off waits.** A lane with Loop off does nothing until the operator, while presenting, opens its tab and clicks a
  tile. That tile goes up on the lane's screens; the other screens keep showing Main. With Loop off the lane moves only
  when another tile is clicked (Advance every doesn't move it), like Main with its clicker.
- **Clicking a tile of a looping lane** jumps there and keeps looping on its timer.
- **Stopping.** While presenting, the lane's tab has Show Main (its screens go back to Main's current slide) and Clear
  (its screens go blank, other screens keep Main). Esc (Clear all) stops every lane. A stopped lane stays stopped for the
  rest of its section, looping or not, until a tile of it is clicked or a later section gives the lane other items.
- **Kept lanes** carry on into later sections only if they are playing (started by themselves or by a click). One that
  was never started stays waiting.
- **New lanes start with Loop off.** Lanes saved before 0.48 keep the Loop setting they have.
- Clicking a tile in a section that isn't the running one makes that section the running one first, as Start This
  Section's Lanes does.

## Selecting, editing and clearing in services (0.49.0)

- **Selected slide.** In a service (Main tab, every lane tab) and in a presentation, the slide or tile clicked last has a
  3 px outline in the accent blue; the live slide has the live color.
- **Edit in a service** (the Edit button or Edit Slide in the slide menu) works on the service's own copy, a service
  clip, so the library and the Bible never change:
  - a presentation's slide: a copy of the presentation (the first edit makes it; later edits use it). **Edit Library
    Presentation** in the slide menu edits the original instead.
  - a Bible passage: a copy of its slides as an editable presentation (it stops following the Bible text).
    **Passage Options…** in the slide menu keeps the verses-per-slide options.
  - a picture or video: a one-slide presentation with it as the background, to add words on it.
  - songs and trivia keep their own editors (the song editor, Trivia Options…), since their slides are rebuilt.
  - Team services keep editing as before (their items come from the team library).
  - Playlists (not services) keep editing the presentation itself.
- **Lane tiles** get the same: the clicked tile is outlined; Edit on a lane tile makes the same kind of copy for that
  lane item.
- **Clear buttons in the live area** (Clear all, Slide, Media) and Black act on every screen, whichever screen the
  preview shows. Slide also clears screens playing a lane (their lanes stop). A screen's own Clear is in the Screens list.

## Templates (0.49.0)

A template is a one-slide presentation whose text boxes and background restyle slides: a service section's look on Main
(heading field "template"), a lane's look (lane field "template"), a Bible passage's style, Apply Template in the editor.
Since 0.52.0 screens have no template of their own: a screen's old
`look.template` is ignored when settings load. They live in the Themes folder (kept for
older versions) and sync like presentations. The app calls them **Templates** everywhere; templates for new services are
**service templates**.

- **Settings → Templates** lists them, with New Template, Edit, Rename, Duplicate and Remove.
- **New Template** asks for a name and what to start from: a blank slide (a Text box and a Reference box) or a copy of
  an existing template. It opens in the slide editor with sample words.
- **Edit** opens the template in the slide editor; it saves as you go, like presentations.
- Sections, lanes and Bible passages that use a template follow its changes; presentations a template was applied to keep their
  look (applying copies it).
- Remove asks first and says which screens use it (they go back to Same as the slides).

## Live stream screens (0.55.0)

Since 0.52.0 a screen had no template, so a stream screen that showed Main drew full-size words instead of a lower
third. Now:

- **Live stream switch.** Every screen in Settings → Screens (NDI or a display, such as HDMI into a capture card) has a
  **Live stream** switch. On, it shows a **Template** menu. The Pictures & video, Slide backgrounds, Text and
  Transparent switches stay as they are.
- **Showing Main.** A screen with Live stream on draws Main's slides in its template. A Main section's template never
  restyles it.
- **In a lane.** A lane playing its own items on the screen uses the lane's template if it has one, else the screen's
  Live stream template. When the lane stops, the screen goes back to Main in its Live stream template.
- **Order.** The lane's template (own items only), then the Live stream template, then the slides' own look. QR codes,
  countdowns and trivia keep their own look.
- **Looks removed** (0.55.0). Settings → Screens → Looks and Look ▸ in the Screens menu are gone.
  A `look` field saved on a service item stays in the file untouched, so older versions that sync it keep it.
- **No copying.** A lane's template is never copied to a screen. Set Live stream once on the NDI screen.

## Slides as tiles, and drops on tabs (0.84.0)

- A lane's panel shows a tile for every slide of every item, so a song dragged in shows all its verses. An item's
  buttons are on its first tile. Items still move and are removed as a whole. The list view has a row for each item.
- Clicking a tile plays that slide on the lane's screens, not only the item's first slide.
- A lane's tab takes what's dragged onto it. The tab opens and the item goes to the end of the lane.
- In Lyrics, one or more verses and choruses can be picked and dragged in on their own (`SongSpec.parts` in `deck.rs`).
