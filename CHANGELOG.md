# Changelog

Church Show was called OpenPresenter in its first versions. It is in alpha.
Larger feature releases raise the middle number and reset the last number (for example, 0.3.3 → 0.4.0).
Minor fixes and bug-fix releases raise the last number (for example, 0.3.1 → 0.3.2).

## 0.91.4 alpha — 2026-12-30

- Fixed an issue where Next started the same video again. It happened after Clear all, when another picture or video was dropped on a video that was playing.
- Fixed an issue where the service log always said 0 pictures and never counted a late one.
- Improved: New Service starts on the library that's open on the left. Before, it could start on the team while My Library was open.
- Improved: The New Services choice in the account menu is now called AI Assistant Services, because that's all it changes.

## 0.91.3 alpha — 2026-12-30

- New: Church Show can keep a service log while you present. It has the slides, black and clear, lanes, warnings, late pictures and memory use, so problems are easier to track down. Turn on "Keep a service log" in Settings, General. Copy there copies the newest log, also while you present, so you can paste it to whoever is helping you. Email addresses, web addresses and PINs are left out. The names of songs, slides and files are in it.
- New: The New Service window shows which library the service goes to, and you can pick another one there.
- Fixed an issue where dropping a picture or video onto a video that was playing started it again. In a looping section, it could also cut the video off and move to the next slide.
- Fixed an issue where clicking a video that was already playing in a looping section could move the screens to another slide.

## 0.91.2 alpha — 2026-12-30

- Fixed an issue where Church Show could close during a service. It happened when Undo turned a group back into a single picture or video while its first slide was on the screens.
- Fixed an issue in personal services where the screens went blank when the picture, video or song on them became a group or got its own copy, and when that was undone.
- Improved: If you undo adding a picture or video while it's on the screens, it stays up until you choose another slide. Before, another picture or video from the group came up in its place.
- Improved: Each picture and video in a group shows its own name, on its slide and in the live panel. Before, they all had the name of the group.

## 0.91.1 alpha — 2026-12-29

- New: A video in a service takes more videos and pictures, as a picture does. Drop one on the video's title bar or at either end of its slide, and they become one group. The first video is slide 1. A drop on the middle of the slide still replaces the video.
- Fixed an issue where Church Show looked for a sync server's local address twice when it opened. Away from the server's network, that was 2 seconds of extra looking each time.

## 0.91.0 alpha — 2026-12-29

- New: Church Show finds sync servers on your network. Settings → Account → Add Server… lists them by name, and you can also type a server's local address. This needs Church Show Sync 0.26.0a or newer with Local Connections turned on.
- New: The first time a computer connects to a server on your network, Church Show shows a code. Compare it with the Server Code on the server's admin page. Nothing about you is sent until you say the codes match.
- New: A computer that is signed in uses the server's local address when it's in reach, and the web address everywhere else. You don't sign in again, and nothing is downloaded twice.
- New: Settings → Account says how you're connected: On your network, Over the internet or Not in reach right now.
- New: Settings → Account → Local Address… takes a server's new local address while you stay signed in, for a server that isn't in the list.
- Improved: If a server you added on your network has another key than the one you confirmed, Church Show stops using it there and tells you. After you set up a server again from a backup, remove it in Settings → Account and add it again with its new code.
- Improved: Church Show uses an address that a server gives it only after the server proves that the address is its own.
- Improved: If a server can't be used on your network yet, Settings → Account says what its admin has to save.
- Fixed an issue where things from one sync server didn't go to another after you switched between two servers. After a switch, Church Show compares everything again. Files that are already here aren't downloaded again.
- Fixed an issue for people who build Church Show: running its tests saved your own services file again.
- You can go back to 0.90.7. A computer that first signed in over your network then shows no server until you update again. Its library stays.

## 0.90.7 alpha — 2026-12-28

- Fixed an issue where Undo and the arrow keys stopped working after you moved the slide size slider, until you clicked somewhere else. The size slider in Multiview had the same problem.

## 0.90.6 alpha — 2026-12-28

- Improved: Church Show keeps the slides it just saved in memory, so a drop no longer opens the new file again to read it. The same goes for a picture used in a service for the first time. On Windows, opening a new file can take a few seconds.

## 0.90.5 alpha — 2026-12-28

- Improved: Dropping a picture between slides no longer opens the service's new copy one extra time.
- Improved: When a drop is slow, the log lists each step and how long it took.
- Fixed an issue where Next kept showing the old picture after a background was changed or removed.

## 0.90.4 alpha — 2026-12-28

- Improved: A picture that is already in your Library isn't copied again when you drop it on a slide or between slides.
- Improved: Church Show gets the Library and its folders ready in the background after it opens, so the first change waits less.
- Improved: Adding… and Moving… show right away, over the slides.
- Improved: The log names more of the steps in a slow change.
- Fixed an issue where Remove Group Background was missing from the Change Background menu after one slide of the group had been changed.

## 0.90.3 alpha — 2026-12-28

- New: Drop a picture or video on a slide with words, and a small menu asks where to use it: This Slide or Whole Group. Click away to cancel. A drop on the title bar still changes the whole group.
- Improved: Remove Background on a slide takes the background off that slide only, also when it came from the whole group. Remove Group Background is in the Change Background menu.
- Improved: A slide with words moves on its own when you drag it. Drop it between two slides of its group to change the order, in another group, or between two groups. A verse dragged out of a song is copied, and the song keeps it.
- Improved: A drop that takes a moment says Adding… or Moving… until it's done.
- Improved: When a step holds up the window, the log says which one and for how long.
- Fixed an issue where dragging a verse to another place in its song or Bible passage did nothing.
- Fixed an issue where the screens could change to another verse when a song on the screens got its own copy in the service. The words that are up stay up.

## 0.90.2 alpha — 2026-12-28

- New: Right-click a slide and choose Remove Background to take the picture or video off that slide. The words stay.
- Improved: Changes to a Team Library service are faster. Church Show no longer reads and copies every picture and video in the service each time.
- Improved: The label at the pointer goes away as soon as you let go.
- Fixed an issue where a picture or video dropped on a slide that had its own background changed nothing. It now replaces that slide's background.
- Fixed an issue where a new background for a whole group didn't show on slides with words that had their own background. Slides with only a picture keep it.

## 0.90.1 alpha — 2026-12-28

- New: Drop a picture between two verses of a song. The service gets its own copy of the song, and the song in Lyrics doesn't change.
- Improved: The space between groups is bigger again, so it's easier to hit.
- Improved: Dropping files on the window says where they went, such as Library > Backgrounds. Messages stay up longer.
- Fixed an issue where a picture on the title bar of a Bible passage you had changed was added as a slide. It is now the background of the group. Presentations with words work the same way.
- Fixed an issue where the message about copying to the Team Library covered Undo after a drop.
- Fixed an issue where double-clicking a folder in the Library also showed the picture under the pointer.

## 0.90.0 alpha — 2026-12-28

- New: Drop a picture or video anywhere on the title bar of a song or a Bible passage to make it the background of the whole group. This also works when the group is closed.
- New: Change Background shows the pictures in Library > Backgrounds. Choose a File opens the file window, as before.
- Improved: The whole group lights up while you hold a picture over it.
- Improved: The space between groups is bigger, so it's easier to drop something there as its own item.
- Improved: A background is set as soon as you drop it. Church Show asks first only when that group is on the screens.
- Improved: Undo stays for 10 seconds and shows over the service's title, so it no longer covers the Library's pictures.
- Improved: The Library stays open when you click a section.
- Improved: Check for Updates is on the About page only. The menu and the list of shortcuts now say Black, like the button.
- Fixed an issue where a picture dropped on another picture changed nothing. It now replaces that picture.
- Fixed an issue where a new background for the song on the screens didn't show until you clicked its slide again.

## 0.89.7 alpha — 2026-12-28

- Fixed an issue where a very faint trace of the slide could stay on a screen after you cleared it in Multiview.

## 0.89.6 alpha — 2026-12-28

- Fixed an issue where a screen you cleared in Multiview came back without its background picture when the next slide used the same one.
- Fixed an issue where going back to an earlier section with Previous didn't scroll to the slide on the screens.

## 0.89.5 alpha — 2026-12-28

- Improved: Opening a service or a section shows its slides from the start.
- Improved: The letter keys and brackets for the show, such as B for Black, also work in the Multiview window.
- Fixed an issue where the Stage button could take two or more clicks to close the Stage window.
- Fixed an issue where the Slide and Media boxes stayed on for a screen you had cleared in Multiview.
- Fixed an issue where the preview named the service instead of the item for a screen that shows Main.
- Fixed an issue on Windows where words set in Helvetica Neue changed shape while you typed in Edit.

## 0.89.4 alpha — 2026-12-28

- Improved: The Next caption shows the item's name on one line and its slide count under it, so the count is no longer cut off.
- Improved: A song opened in Edit shows the verse you selected.
- Improved: Ctrl+Q quits Church Show on Windows.
- Improved: The Add to Service menu shows Playlists only when you have a playlist. Hints and messages now say "service".
- Improved: Check says "No Bible passages to look up" when a service's passages were edited and carry their own words.
- Fixed an issue where adding a picture to a team service could make another picture in the service disappear. Pictures that already disappeared come back when you open the service in this version.
- Fixed an issue where the last slide's words stayed on the screens over the next picture. Moving to a picture or video in a service now takes the words down.
- Fixed an issue where a text box added in Edit to a song or a Bible passage didn't show on the slides.
- Fixed an issue where a text box added in Edit showed much bigger on the screens, because it took the template's size.
- Fixed an issue where Clear on the main window's tile in Multiview cleared every screen. It now clears that screen only.
- Fixed an issue where a picture dropped at the end of a section went into another item.
- Fixed an issue where your own edit to an item on the screens showed "changed this item" and Apply while you typed.
- Fixed an issue where a window that was maximized went under the taskbar when you restored it.
- Fixed an issue where a team picture's name showed as a long code in the Media box.
- Fixed an issue where the Alerts menu showed a heading with nothing under it.

## 0.89.3 alpha — 2026-12-28

- New: Every lane that has items starts when its section goes live, with Loop on or off, including the first time after Church Show opens. A lane you stop, or stop with Clear all, stays stopped until you click one of its tiles or go to another section.
- New: Settings has an Advanced page with the AI assistants settings.
- New: Right-click a picture or video you added to the Library to remove it from the list. The file stays on your computer.
- Improved: Lane tabs say "Ready" until their section goes live. "Click a tile" is gone.
- Improved: Church Show deletes old update downloads and keeps the two newest versions.
- Improved: Menu items you can't use right now are gray, such as Apply Template and Export Presentation with no presentation open. Save Project and Close Project show only while an older project is open.
- Improved: Edit Questions in the Trivia folder opens your trivia questions directly. They are no longer in Settings, Services.
- Improved: Settings shows Save only on pages that use it.
- Improved: The menus and Settings say "template" for slide looks, "service plan" for a team's service sections, and "Next Item" instead of "Next Playlist Item".
- Improved: A section that uses Main's template says "Same as Main" in its menu.
- Improved: The settings file path is on the About page. Check for Updates is in the main menu and on the About page.
- Improved: The Alerts menu has one settings item, Alert and Stage Settings.
- Removed: The Output device line in Settings, Audio, which did nothing. Church Show uses your computer's sound output.
- Fixed an issue where some Settings pages said changes save as you go. They are saved when you click Save.
- Fixed an issue where a message could show an Undo button that belonged to an earlier message.
- Fixed an issue where Esc didn't close the Sync panel.
- Fixed an issue where the AI assistant steps told Windows users to use Terminal.

## 0.89.2 alpha — 2026-12-27

- New: Undo and Redo work in Edit. Ctrl+Z (⌘Z on Mac) takes back the last change to the slides, such as a text box you just added.
- New: Multiview is in the Screens menu, and its button stays in the top bar when the window is half a screen wide.
- Improved: Editing a slide that is on your screens updates the screens when you go back to Show.
- Improved: Edit no longer makes another copy of a team service's slides each time you open it.
- Improved: Filter Library says when nothing matches. An X clears it, and so does Esc.
- Improved: Multiview says a screen is in a lane only while that lane plays, and names the slide on every screen. A main screen in a lane has Show Main and Clear.
- Improved: The Next caption counts slides the same way as Now.
- Improved: New Service lists the sections it will make.
- Improved: A lane that starts when you click one of its tiles now says "Click a tile".
- Improved: If the stage window is hidden behind the main window, the Stage button brings it to the front. Click again to close it.
- Fixed an issue where words typed on a picture in a team service didn't reach the service.
- Fixed an issue where the arrow keys, B and Esc did nothing after you typed in Edit and went back to Show.
- Fixed an issue where a screen kept Main's picture when you started its lane.
- Fixed an issue where your own edit to a slide on the screens asked you to press Apply.
- Fixed an issue where pictures in a team service still showed a long code instead of their name after the service changed.
- Fixed an issue where a deleted service left its group headings in the middle of the window.
- Fixed an issue where the profile button was cut off in Edit.
- Fixed an issue on Windows where Check warned about the font Helvetica Neue and the Font menu was empty. Arial is used in its place.
- Fixed an issue on Windows where Show in File Explorer didn't select the file.
- Fixed an issue on Windows where the window could open under the taskbar, or not maximized when you had left it maximized.
- Fixed an issue on Windows where Settings said Return instead of Enter.

## 0.89.1 alpha — 2026-12-27

- New: Deleting a service that is on your screens now says so first, and that the screens will go blank.
- Improved: Only one copy of Church Show runs at a time. Starting it again brings the open window to the front.
- Improved: Next and Previous now scroll the service to the slide they go to.
- Improved: Ctrl+Enter (⌘Return on Mac) starts and stops Present from anywhere in the main window, also while you type in Filter Library. Esc in Filter Library gives the keyboard back to the show.
- Improved: Black and Clear all stay in one place. The video controls now open below them.
- Improved: In a window half a screen wide, the service's name, the lane tabs and the Present button all fit.
- Improved: The message after you add something to a lane names the lane and the section.
- Improved: The screen menu now says an NDI screen isn't presenting while Present is off, as Multiview does. Only a blank picture goes out over NDI then.
- Improved: On Windows, the window stays clear of the taskbar and opens maximized if you left it that way. The menus follow the dark look.
- Improved: The log file now has the date and time on every line.
- Fixed an issue where the Now preview went black and stayed black after you deleted a service whose slide you had edited.
- Fixed an issue where the slide counter and the highlight stayed on an earlier slide when Next went to a picture or video in another group.
- Fixed an issue where Next stayed on the same picture after you cleared a slide and then showed a picture.
- Fixed an issue where SLIDE CLEARED and an earlier song's name stayed on after a picture or video was shown.
- Fixed an issue where Multiview said "Nothing showing" under a screen that showed a picture.
- Fixed an issue where the live pane named the service and Main's picture while a lane was playing.
- Fixed an issue where a slide still said "On screen" after Clear all.
- Fixed an issue where the main window and Stage could show different slides as next.
- Fixed an issue where the keyboard stopped working for the show after you dragged a panel's divider or switched libraries.
- Fixed an issue where a deleted service left an empty outline in the middle of the window.
- Fixed an issue where pictures in a team service showed a long code instead of their name.
- Fixed an issue where the Alerts menu opened away from its button.
- Fixed an issue where Multiview opened behind the main window.
- Fixed an issue where a page in Settings opened already scrolled down, and where Template looked empty when there were no templates.
- Fixed an issue on Windows where Church Show could crash while closing after Multiview had been open.
- Fixed an issue on Windows where some menus and help used Mac names, such as Finder and ⌘.
- Fixed an issue on Windows where showing a file in its folder could open the wrong folder when the path had a space in it.

## 0.89.0 alpha — 2026-12-27

- New: Every section of a service now shows in the service, even an empty one. An empty section has a box to drop things in, and it lights up when you're over it.
- New: Right-click a slide in a service to remove just that slide, duplicate it, change its background or move it to another section. Your library doesn't change.
- New: Add to Service lists the sections of the open service first, then your other services and their sections.
- New: Change a service's day or start time. Right-click the service and choose Date and Time.
- New: Give a section a start time, like Worship at 12:00 PM. It shows beside the section's name. It's for planning only and never changes your screens.
- New: Duplicate a service from its right-click menu.
- New: Undo now covers everything you add, move, remove, rename or change in a service, including a removed section.
- Improved: The right-click menus for slides, groups, sections and services are shorter. The rest is under More.
- Improved: Copy to Next Week now copies the slides made for that service too, so changing one week doesn't change the other.
- Improved: Importing a presentation into a service lists the open service first and waits for you to choose a section.
- Fixed an issue where something added or dropped went to another section or another service. If Church Show can't tell which section you want, it now asks.
- Fixed an issue where a section couldn't take anything until it already had something in it.
- Fixed an issue where changing a slide could also change it in last week's service, when this week's was started from it.
- Fixed an issue where a menu left open while a teammate changed the service could act on the wrong slide. Nothing happens now, and Church Show asks you to try again.
- Fixed an issue where a countdown inside a section didn't show on the Main screen.
- Removed: The vMix and OBS controls are off for now. Your vMix settings are kept.

## 0.88.0 alpha — 2026-12-27

- New: Changes from your other computers and your team now arrive within a few seconds. Before, they could take 30 seconds. This needs Church Show Sync 0.23.0 or later on your sync server. With an older server, syncing works as before.
- New: When a new version comes out while Church Show is open, the Update button appears at the top within about a minute. No window opens by itself. This works when your sync server is also where Church Show gets its updates.
- Improved: Renaming, moving or removing items in a service now syncs right away. So do new, imported and removed presentations, templates and imported songs.
- Fixed an issue where Church Show kept offering an older update after a newer one came out.
- Fixed an issue where AI assistants couldn't change a service while Present was off, if an NDI screen was turned on.

## 0.87.4 alpha — 2026-12-27

- Fixed an issue where a Loop section and its countdown stopped when you opened another service or presentation while presenting.
- Fixed an issue where the slides you had selected were deselected each time a Loop section moved on.
- Fixed an issue where a black or cleared screen came back on its own when the service's start time arrived. It now stays that way until you bring it back, then goes to the next section.
- Fixed an issue where items added to a running Loop section, or removed from it, weren't picked up until the section started again.
- Fixed an issue where a Loop section with a video could get stuck on the video the second time around.
- Fixed an issue where Shuffle in a Loop section could leave out some of the slides.
- Fixed an issue where a slide with a repeating video could stay up for several rounds of the video in a Loop section. It now moves on after the first.
- Fixed an issue where the service countdown could stay on the screen after it ended.

## 0.87.3 alpha — 2026-12-26

- Fixed an issue on Mac where double-clicking a .bcog file, or dropping one on the Dock icon, didn't open it in Church Show.
- Fixed an issue on Mac where quitting from the Dock, logging out or shutting down closed Church Show without asking, even while something was on your screens.
- Fixed an issue where a Loop section with a picture or video between verses or songs got stuck and never showed the slides after it.
- Fixed an issue where a verse stayed over the picture on Main when a Loop section started over.
- Fixed a security issue where the Remote PIN was written to Church Show's log file. If you set your own PIN and have shared a log file, change the PIN in Settings → Remote.
- Fixed a security issue where a setting meant for testing could save your sign-in in a plain file.

## 0.87.2 alpha — 2026-12-25

- Improved: Updated the libraries Church Show is built with, including security fixes.
- Fixed an issue where a specially made PowerPoint file could make Church Show slow or use too much memory.
- Fixed an issue where a specially made file could crash Church Show.

## 0.87.1 alpha — 2026-12-23

- Improved: Settings → General no longer has Background picture. It only changed how the Church Show window looked on your computer, and never showed on your screens. Backgrounds for slides work as before.

## 0.87.0 alpha — 2026-12-23

- New: Settings → Account shows who's in each of your teams. Team leads and admins add and remove people there.
- Improved: The library drop-down now fills the width of the sidebar, so longer team names fit. The Members button next to it has moved to Settings → Account.
- Improved: Settings → Account no longer shows Church Show Planner, which isn't in use yet. Church Show also stops contacting it in the background. Library sync works as before.
- Fixed an issue where About could be cut off at the bottom of the list in Settings.

## 0.86.2 alpha — 2026-12-23

- Improved: The Remote now limits wrong PINs from all devices together, not only from each one. After 30 wrong PINs in 10 minutes, new devices have to wait. Phones you've allowed and devices that already gave the right PIN keep working.
- Improved: Another computer on the network can no longer take the place of a Church Show computer that's online.
- Fixed a security issue where opening a harmful project file could fill up the disk. Church Show now checks each file's size and the free space first, and a project that doesn't open leaves no pictures or videos behind.
- Improved: On Windows, Church Show checks a downloaded update again just before installing it.

## 0.86.1 alpha — 2026-12-23

- Changed: The Mac app's signature no longer contains a developer's name or email address. After this update, macOS may ask to let Church Show use your saved sign-in. Enter your Mac password and click Always Allow.

## 0.86.0 alpha — 2026-12-23

- New: Church Show asks for your sync server when it opens on a computer that doesn't have one. Type its address, then sign in. Skip closes the window, and Don't remind me stops it from opening again.
- New: Settings → Account has Add Server…, Change… and Remove for the sync server.
- New: Church Show checks that a sync server answers at the address before it saves it. If none does, it tells you.
- Improved: You can type a server address without https:// in front.
- Changed: Church Show no longer comes with a sync server address filled in. A computer that's signed in stays signed in to its server.

## 0.85.0 alpha — 2026-12-23

### New
- Presentations can have sections, lanes and loops, like services. They don't need a date. Click a presentation on the left to see its sections, then choose Add section….
- An imported PowerPoint opens as one section with all of its slides. It stays under Presentations until you want it, and you can present it by itself.
- You can drag slides, a section or a whole presentation from Presentations into a service. When you drop a whole presentation on a service, its sections come with it, with their loops and lanes.
- You can drag slides out of a service into a presentation's section. The service keeps its slides.

### Improved
- Export and Apply Template include every section's slides when a presentation has more than one section.
- Presentations you already have keep their slides and open the same way. A presentation gets sections the first time you use them.

### Good to know
- If you sync, update every computer to 0.85.0. An older version lists a presentation that has sections under Playlists.

## 0.84.1 alpha — 2026-12-23

### Improved
- You can drag slides out of a service to another section, a lane's tab or a different service. In the same service they move. A different service gets its own copy, and the first one doesn't change. Hold Option (Alt on Windows) to copy within the same service. Undo puts everything back.
- You can drag a whole group by its header to a section, a lane's tab or a different service.
- The list of your own presentations is now always called Presentations. It was called From My Library when a team was selected.

### Fixed
- Fixed an issue where dragging a slide from a service to a section showed "Select slides from a presentation" and did nothing.
- Fixed an issue on a Mac where closing Multiview in full screen left a black screen behind. Multiview now leaves full screen before it closes.

### Removed
- Team Presentations. To use a teammate's presentation, open the service it's in. Team services and their slides don't change.

## 0.84.0 alpha — 2026-12-23

### New
- Multiview opens in its own window, so you can move it to another display and keep working in Church Show. It opens where you left it if that display is still connected. The arrow keys, Space and a clicker still change slides while Multiview is in front. Closing it closes only Multiview.
- You can drag a song, Bible passage, presentation or media file onto a lane's tab. The lane opens and the item goes to the end of it. Dropping on the Main tab adds it to the section.
- You can use only part of a song. In Lyrics, click a verse or chorus, or hold ⌘ (Ctrl on Windows) or Shift to pick several, then drag them into a lane or the slides, or choose Add. Whole Song goes back to all of it.
- You can remove a presentation from Team Presentations. Right-click it and choose Remove. It comes off the list on this computer only, services that use it keep it, and Undo brings it back.

### Improved
- A lane shows a tile for every slide, not one tile for each item. Click any tile to show that slide on the lane's screens.
- On a Mac, vMix is off to start with, because vMix runs only on Windows. The Go live button is hidden until you choose streaming software in Settings → Streaming. To control vMix on a Windows PC from a Mac, choose vMix there and enter the PC's address.
- Settings → Account shows the sync server this computer uses while you're signed in. To change it, sign out and edit Server address.

### Fixed
- Fixed an issue where groups in a team service were listed under Team Presentations, and renaming a group renamed it there. Only presentations are listed now, by their own names.
- Fixed an issue where a song dragged into a lane looked like only its first verse was added.

## 0.83.2 alpha — 2026-12-23

### Improved
- The main window does less work during a service. It no longer checks the whole open project for changes every second. Church Show still checks when you save, open another project or quit.

### Fixed
- Fixed an issue where Church Show didn't tell you about unsaved edits it found after a crash. A message at the bottom of the window now names the presentation, and Open in Edit shows the edits and saves them. The copy from before them is in Earlier Versions. If some edits couldn't be restored, the message says so and Show Files opens the folder where they were kept.
- Fixed a typo in the message shown when a file isn't a Church Show presentation.

## 0.83.1 alpha — 2026-12-22

### Fixed
- Fixed a security issue where someone on the same Wi-Fi could try Remote PINs without being locked out. Five wrong PINs now lock that device out for 30 seconds, and longer each time, whichever part of the Remote it asks.
- Fixed a security issue on Windows where opening a presentation, project or backup from someone else could make the PC sign in to that person's computer. Church Show no longer follows a file's links to a network computer unless your presentations or media folder, or the opened file, is on it. Otherwise the item shows as missing.
- Fixed a security issue where a presentation from someone else could name a private file on your computer, and Church Show would include it in a project, a backup or the Team Library. Only pictures, videos, sounds and PDFs can be included now. If a slide uses anything else, Church Show names the file and doesn't save or share it.
- Fixed a security issue where a lane item changed by someone with access to your account could make Church Show upload a private file from your computer.
- Fixed an issue where importing a presentation didn't copy its background pictures into your library, or find media stored beside the presentation.

## 0.83.0 alpha — 2026-12-21

### New
- You can rename a group in a service. Right-click its header and choose Rename Group…, or click its name and then click it again a moment later, as in Finder or File Explorer. Type the new name and press Return, or press Esc to keep the old one. The new name applies only in this service, and your library keeps the original. A Bible passage keeps its version, for example "Wise Men (KJV)".
- You can drag a group by its header to move it, with all its slides, above or below another group, including into another section. A line shows where it will go, and Undo moves it back.
- Right-clicking a group's header opens the same menu as right-clicking one of its slides.

## 0.82.1 alpha — 2026-12-21

### Improved
- Slide fades on the screens are smoother. Dissolve and Fade Through now start and finish gently instead of at a constant speed, and fading to or from black and between pictures does the same.
- Fades now draw one frame per refresh of the audience screen, for example 60 times a second on a 60 Hz display, so every frame moves on by the same amount. Lane screens fade the same way.
- On Windows, the installer puts Church Show straight in the Start menu, not inside a Church Show folder.

### Removed
- The Start menu's Uninstall Church Show shortcut. To uninstall, use Windows Settings → Apps. Your projects and media are kept.

## 0.82.0 alpha — 2026-12-21

### New
- Pictures can now join a group of slides in a service. Drop one or more pictures anywhere inside an item's box (between its slides, after the last one, or in the empty space next to them) and they become slides of that item. This works for presentations, Bible passages and pictures.
- A picture item that takes a second picture becomes a group in the service, with the first picture as slide 1. It keeps its name, and your library doesn't change.
- You can drag a picture item already in the service into another item's box to move it in as a slide.
- You can drag a picture slide from one group to another. Several picked slides move together, in order. A group left with no slides leaves the service.
- Dragging a picture slide out of its group to the space above or below a box makes it its own picture item there.

### Improved
- While you drag, the item's box lights up when the drop will join it. Dropping in the gap above or below a box shows a line and still makes a new item there.
- Dropping one picture right on the middle of a slide still asks to make it the background. Dropping near a slide's edge puts it in as a slide.
- Every join and move is one Undo step that puts all the groups and the service back.

## 0.81.0 alpha — 2026-12-21

### New
- Church Show now tells your sync server which operating system this computer runs and how much free space it has, so the server's admin page can show them on each computer's page. Only your own sync server gets the free space.
- Settings → Account shows this computer's operating system and free space in Signed-in computers, for example "macOS 27.2 · 148.4 GB free".

## 0.80.0 alpha — 2026-12-21

### New
- Every copy of Church Show can now sign in to a sync server. In Settings → Account, enter your sync server's address, then sign in. Copies built from the source code used to hide sign-in, Sync and Team libraries.

### Improved
- Settings → Account is always there. Without a sync server, it says what sync does and asks for the server's address.
- The Sync button and Team libraries show once this computer has a sync server.
- The profile menu now says Sign In… instead of Sign in with SuiteSpot….

### Fixed
- Fixed an issue where signing in with no server address gave an unclear error. Church Show now asks for the address first.

## 0.79.5 alpha — 2026-12-21
Fixes from a review of 0.79.4's faster slide pictures.

### Fixed
- Fixed an issue where several slides with the same background read the same picture or video file at the same time. Church Show now reads each one once, so opening a song uses less memory and less processor time.
- Fixed an issue where Edit or the readiness check could pause for a moment while slide pictures started drawing.
- Fixed an issue where a slide picture could briefly show an old look after you changed a look or a Loop setting while the pictures were still drawing.
- Fixed an issue where a slide whose picture couldn't be drawn kept showing its previous picture. It's now blank.
- Fixed an issue where memory for stage display, countdown and alert text kept growing the longer Church Show ran.
- Fixed an issue where an AI assistant's add_media reported a media folder that had just been deleted. It now says the folder isn't there any more.

## 0.79.4 alpha — 2026-12-21
Slide pictures draw on several cores.

### Improved
- Slide pictures now draw on up to 4 cores at once. Changing the slide size or the window size fills the cards 2 to 3 times faster. In a test service with 109 slides, they took 42 to 65 ms instead of 94 to 167 ms.

### Fixed
- Fixed an issue where Church Show's memory use grew the longer it ran. Every letter shape it drew, at every size, stayed in memory. It now lets them go past 32 MB.

## 0.79.3 alpha — 2026-12-20
Slide pictures stay put when you change a looping section's settings.

### Fixed
- Fixed an issue where the slide pictures flickered when you changed Advance every, Shuffle, Countdown or Loop on a looping section. Each picture went blank for a moment while it was drawn again. The pictures now stay up until the new ones are ready. Adding an item or changing a look no longer makes them flicker either.

## 0.79.2 alpha — 2026-12-20
Slides in a looping section change without a flicker.

### Fixed
- Fixed an issue where the slide list flickered each time a looping section moved to the next slide. While presenting, the next slide briefly got the outline of a selected slide before it turned red as the live slide. It now turns red in one step. Clicking a slide while presenting changes the same way.
- Fixed an issue where Church Show 0.79.1 wrote a few extra lines to its log file each time a slide changed.

## 0.79.1 alpha — 2026-12-20
AI assistants can add pictures and videos to your library and make media folders.

### New
- AI assistants can add a picture, video, PDF or audio file from this computer to the Media library, into the folder you name. It's ready to use in a service or as a background straight away.
- AI assistants can make a new folder in the Media library.

### Improved
- When an AI assistant searches the library for media, it also sees your media folders.

## 0.79.0 alpha — 2026-12-19
Church Show works with its own presentations, and copies built from the source code work without a server.

### New
- Church Show is free software under the GNU General Public License, version 3 or later. Settings → About shows the license.

### Improved
- Church Show no longer opens or imports ProPresenter files (.pro), and no longer lists ProPresenter playlists or media folders. Settings no longer has a ProPresenter folder. Presentations you already imported are Church Show presentations and work as before.
- The Remote no longer answers the ProPresenter-style commands (/version and /v1/…). The phone remote, the stage page, the Lyrics page and the /api commands that Companion and Stream Deck use work as before.
- Copies of Church Show built from the source code have no sign-in, Sync, Teams or update checks, and work fully on one computer. Official downloads keep all of them.

## 0.78.0 alpha — 2026-12-19
Church Show has a new, cleaner look.

### New
- A new look: neutral dark gray instead of navy, one blue accent, flat panels and smaller corners. Everything stays in the same place and works the same way.

### Improved
- Settings → General no longer has a theme choice. The new look is the only one, so computers that used Brenton change to it too. Background picture is still there, under Background.
- Listen (voice to text) is turned off for now. Its button in the live pane and its section in Settings are gone, and Church Show no longer checks the sound devices for it at startup.
- Updated Slint to 1.19.1. Lists scroll and flick more smoothly, right-click menus and keyboard shortcuts are more reliable (Ctrl+V works with Caps Lock on), startup is faster, and the window no longer redraws while it's minimized.

## 0.77.6 alpha — 2026-12-14
Mouse wheel scrolling glides smoothly on Windows.

### Fixed
- Fixed an issue where each turn of a mouse wheel jumped a list in one step, and the list sometimes stopped for up to a second before it caught up. Each wheel step now glides over a few frames, in time with the screen, and starts the moment you turn the wheel.
- Fixed an issue where the workspace's timers could run up to a second late while nothing was on screen. Things that move or refresh in the window, like the live picture, now keep their pace.

## 0.77.5 alpha — 2026-12-13
Mouse wheel scrolling stops when you stop turning the wheel.

### Fixed
- Fixed an issue where lists kept scrolling for a moment after you stopped turning a mouse wheel, mostly on Windows. Each wheel step now glides for less than a tenth of a second and then stops.

## 0.77.4 alpha — 2026-12-12
AI assistants can put backgrounds behind your slides.

### New
- AI assistants can put a picture or video from your Media library behind every slide of a song, Bible passage or presentation in a service, or take it off again, like Set Background… on the item.
- AI assistants can put a picture or video behind one slide of a presentation or Bible passage. In a service this changes the service's own copy.

### Improved
- When an AI assistant reads a service, it sees which items have a background. It also knows that a picture or video placed just before a song works as its background.

## 0.77.3 alpha — 2026-12-11
The changelog in Settings fits its box, Present keeps you on the section you're looking at, and output windows stay on top.

### Fixed
- Fixed an issue where output windows (Main as a window, or a screen with no display) went behind other apps when you switched away from Church Show. They stay on top of every app again, and on a Mac they also show on every desktop.
- Fixed an issue where pressing Present moved the service view to the section on screen. You now stay on the section you were looking at.
- Fixed an issue where the last release in Settings → About ran past the bottom of the changelog box, and "Show all releases" was hidden under it. The box now grows with long lines.

## 0.77.2 alpha — 2026-12-11
Church Show stays on your screen when you present, and service clips stay out of the way.

### Fixed
- Fixed an issue on Mac where clicking Present moved the whole Church Show window to an extended display (like an Apple TV). The slides now cover the other display, and the window you work in stays where it was.
- Fixed an issue on Mac where clicking Church Show in the Dock while presenting put the window you work in on the projector, as a tab next to the slides.
- Fixed an issue where About was cut off at the bottom of the Settings list. Every section fits again, and the list scrolls when the window is short.
- Fixed an issue where a screen with no display chosen opened as a small window that stayed on top of every app, like your web browser. It now stays on top only while Church Show is the app in front.
- Fixed an issue where Listen moved ahead too soon in songs that sing one line several times on a slide. It now waits until the line has been sung as many times as the slide has it.
- Fixed an issue where Listen jumped back to an earlier slide with the same words, or skipped a one-line slide right after a slide with the same line.
- Fixed an issue where Listen changed the slide while its last words were still being sung. It now waits half a second after the last words before showing the next slide.

### Improved
- The Service Clips folder no longer shows in the Library. A service clip is the copy a service makes when you choose Edit on a passage or presentation in it, or Edit Look… on a song. It still opens from its service as before. A clip that no service has used for 30 days still goes to Church Show's Trash by itself.

## 0.77.1 alpha — 2026-12-11
Listen is much faster, and changes the screen by itself.

### New
- AI assistants can add a new song to your Lyrics library, with its words, author, CCLI number, copyright and song order. The song is saved the same way New song in Lyrics saves one. If a song with that title is already there, the assistant is told to change that one instead. This follows the AI assistants switch in Settings.

### Improved
- Listen now changes the screen by itself. When the singers reach the end of a slide, the next one goes up, so the words are there as they start singing them; it also goes to a verse or chorus sung out of order. A song it hears from your library, or a Bible passage said or read, goes up straight away too, and Resume service brings the service back. Turn this off in Settings → General → Listen → Change the screen by itself to get a card to click instead. Next and Previous work as always.
- A song is recognised from its first word or two: "Amazing" brings up Amazing Grace when no other song in your library starts that way. When several songs start the same way, or have the same words, the one in the service on screen is chosen; otherwise Listen waits for words only one song has.
- Listen looks at what it hears about every 0.6 seconds instead of every 2.5, and a clear match comes up at once instead of after a second look. On a slower computer it looks less often so the show keeps running smoothly.
- A reference with a two-digit verse ("John 3:16") comes up the moment it's said.
- When an AI assistant adds something to a service, it now hears which section it went into. If a Bible reading lands in Worship, or a song in Message, the assistant is told and can move it. Assistants are also told to put songs in Worship and readings in Message unless you ask otherwise.

### Fixed
- Fixed an issue where an AI assistant clearing a service could delete section headings (like Announcements and Post-Service) along with the items. Taking out a heading is now a separate step that an assistant takes only when you ask for it.
- Fixed an issue where an AI assistant was told a service was on the screens when only an output that was turned off still pointed at it.
- Fixed an issue where the Current, Upcoming, Past and Playlists labels under SERVICES showed as empty boxes in the sidebar.
- Fixed an issue where syncing could make extra copies of the built-in templates (like "Top Third" twice) on every computer and in SuiteSpot. The template file that already has the built-in's id now always keeps it.

## 0.77.0 alpha — 2026-12-11
Listen now suggests what should come up next, from anything sung or said.

### New
- A "Next?" card under the Listen button. When Listen hears what should come up, the card names it: the next part of the song on screen, a song from your Lyrics library, or a Bible passage. Click Show to put it on the screens, or × to let it go. Listen never moves the show by itself, and a card goes away after 12 seconds.
- Songs don't need to be in the service. Listen looks through your whole Lyrics library, so a spontaneous song is found too. It moves to any part of the song on screen: the next verse, or a chorus sung again. A song from the library that isn't in the service goes up the way Send to live works, and Resume service brings the service back.
- Scripture is found two ways: a reference said aloud ("John chapter 3 verse 16", "Romans 8:28"), or verses read with no reference, searched across the whole Bible picked in Scripture.
- Settings → General → Listen → Speech model: download Fast (148 MB) or Accurate (574 MB) once. Accurate hears singing better but needs a fast computer. Without a model, Listen still hears and records as before.

### Improved
- The same thing isn't suggested twice in 30 seconds, and a suggestion needs a few seconds of matching words, so short common phrases ("Hallelujah", "Lord God") don't bring up a song.

### Privacy
- Everything stays on this computer: the sound and the words heard are never sent anywhere. Only the speech model is downloaded, once, when you click Download.

## 0.76.0 alpha — 2026-12-11
Listen: Church Show can hear the service, as a first step toward slides that follow the singing and the reading.

### New
- A Listen button in the live pane, under Black and Clear all. Click it to start listening; it turns green and a bar along its bottom shows the sound it hears. Click again to stop. Listen is off every time Church Show opens.
- Settings → General → Listen: pick what to listen to. Computer sound is what this computer plays (what you hear in its headphones), the way OBS's Desktop Audio works. A microphone or the sound board's USB input works too. A level meter shows it's hearing something.
- Record a test: saves what Listen hears to a sound file on this computer (in the app folder, under Listen recordings) so a whole service can be checked later. It stops by itself after 3 hours. Show Folder opens where the recordings are.
- Listen doesn't move the show yet. Following songs and bringing up scripture come in a later release.

### Privacy
- Sound never leaves the computer. Nothing is saved unless you click Record.
- On a Mac, macOS asks once before Church Show can use a microphone, or hear the computer's own sound (macOS 14.6 or later). On Windows, "Let desktop apps access your microphone" must be on to use a microphone.

## 0.75.0 alpha — 2026-12-11
AI assistants: Claude and ChatGPT can work on your services.

### New
- Claude and ChatGPT (Codex) on this computer can now read and change your services. Ask them to add a song or a Bible passage, move or remove items, add and rename sections, set looks, change a slide's words or fix a song's lyrics. Turn it on in Settings → General → AI assistants; it's off until you do.
- Settings → General → AI assistants shows how to connect the Claude app, Claude Code and ChatGPT (Codex), with a Copy button for each.
- With "Let them run the show" on, an assistant can also put an item on the screens, go to the next or previous slide and clear.

### Improved
- An assistant can't change the service that's on the screens, or a team service you can only view. In a team service you can edit, its changes go to the team like yours.
- Slide words changed by an assistant in a service go on the service's own copy, as Edit Slide Without Showing does. The library presentation and the Bible stay as they are.
- The status line says what an assistant changed, and the service list updates right away.

## 0.74.2 alpha — 2026-12-11

### Improved
- A Bible passage's right-click menu no longer has both Passage Options… and Scripture Display…, which opened the same settings. Scripture Display… is the one left, matching the Display button on the Scripture tab.

## 0.74.1 alpha — 2026-12-11
Edit in team services.

### Fixed
- Fixed an issue where Edit on a Bible passage in a team's service opened Passage Options instead of the slide editor. In a team service you can edit, Edit now opens the slide editor on the service's own copy, as it does in your own services, and the copy goes to the team with the service.
- Edit on an item already copied for a team service makes a new copy from it, so your changes always reach the team.

## 0.74.0 alpha — 2026-12-11
Looks for presentations, looks in team services, and looks that sync.

### New
- Edit Look… on a presentation in a service: change one slide's font, size, color, placement or background, and every slide of the presentation follows it in that service. The words still come from the presentation.
- Edit Look… also works in a team's services. The look goes to the team with the service.
- A song's or presentation's look now syncs with the service, so it shows on your other computers and in SuiteSpot.

### Improved
- A song's look is now under Edit Look… in its right-click menu, next to Edit Lyrics…. Use Default Look puts the song or presentation back the way it was.
- A song with its own look keeps it in a section that has its own template.
- When a look is missing, for example one still on its way from sync, the song or passage shows in the default look instead of not showing.

### Fixed
- Fixed an issue where a presentation added from the SuiteSpot Planner had an empty right-click menu in the service.

## 0.73.0 alpha — 2026-12-11
Change how a song looks in a service, like you can with Bible passages.

### New
- Edit, or Edit Slide Without Showing, on a song in a service now opens the slide editor on the song's look. Change the font, size, color, placement or background on its one slide, and every slide of the song follows it in that service.
- The words still come from the song in Lyrics, so a fix you make there shows up in the service in the new look.
- A song's slide menu in a service has Edit Lyrics… for the words, title, authors and song order, and Use Default Song Look to go back to the look songs have in Lyrics.

### Improved
- Edit Song… in the Lyrics tab's menu is now Edit Lyrics….
- When a song's look uses bigger words, each slide holds fewer lines so the words don't shrink.

## 0.72.1 alpha — 2026-12-10
Cleanup of the new video player and volume controls.

### Improved
- Video and audio lengths are remembered per file, so opening a lane with many videos is faster.
- A thumbnail or length that mpv can't read now gives up after 2 seconds instead of 5.
- On Windows, only WebM and OGG go straight to mpv. Windows' own player tries MKV, AVI, WMV and MPEG first, and mpv takes over if it can't play them.
- Dragging the video volume bar does less work while you drag.

### Fixed
- Fixed an issue where a video that mpv took over from the system player started again from the beginning. It now carries on from the same point.
- Fixed an issue where an audio file that failed to play stopped without a note in the log.

## 0.72.0 alpha — 2026-12-10
Church Show plays MKV, WebM, AVI, WMV, MPEG and OGG files.

### New
- Videos and audio that the Mac's or Windows' own player can't open now play through mpv, which comes with Church Show. That includes MKV, WebM, AVI, WMV, MPEG and OGG files. They work like any other video or audio file: Pause, Restart, the seek bar, volume and mute, and looping. Audio files can fade out too.
- These files get thumbnails and lengths in the Library too.
- If the system player starts a file and then can't play it, mpv takes over at the same volume, paused or playing as it was.

### Fixed
- Fixed an issue where WMV, MPG and MPEG videos and CAF, WMA and OGG audio were treated as media in some places but not others. The Library, slides, playlists, shared files and PowerPoint import now use one list of file types.

## 0.71.1 alpha — 2026-12-10
Videos play on Windows again.

### Fixed
- Fixed an issue where videos didn't play on Windows. Church Show gave up on a video while Windows was still opening it, and the log said "The system cannot find the path specified" or "Unspecified error".

## 0.71.0 alpha — 2026-12-09
Videos have their own volume control in the live pane.

### New
- Under a video's seek bar there's now a speaker button and a volume bar. Click the speaker to mute the video or turn its sound back on. Drag along the bar to turn it up or down.
- The volume stays where you set it for the next video. A new video always starts with its sound on, even if you muted the one before.

## 0.70.1 alpha — 2026-12-09
The layer cards are right while the live pane previews a screen that follows Main.

### Fixed
- Fixed an issue where a slide with only a picture or video lit the Slide card when the live pane previewed a screen that follows Main, such as Live Stream. The cards now show the same thing as on Main, so that slide lights Media.

## 0.70.0 alpha — 2026-12-09
Audio moves into the Library, and the live pane runs the full height of the window.

### New
- Audio is a tab next to Library, Scripture and Lyrics. Its folders are on the left and their files on the right. Click a file to play it, and click it again to stop it.
- When audio plays, a Playing box in the live pane shows its name and how far along it is. It has Pause, Fade out and Clear buttons. Fade out turns the audio down over 3 seconds, then stops it.

### Improved
- The Audio panel under the live pane is gone. The live pane now runs from the top of the window to the bottom.
- The tabs above the Library list fill the width of the column. When the column is too narrow for their names, they show icons, so no tab is cut off.

## 0.69.2 alpha — 2026-12-09
Quick actions take less room in the live pane.

### Improved
- The live pane no longer shows a Quick Actions heading or add buttons. Add quick actions in Settings → Quick Actions. With none set up, the live pane shows nothing for them.
- New "Show in the live pane" switch in Settings → Quick Actions hides the buttons. Their shortcuts still work.

## 0.69.1 alpha — 2026-12-09
Next and Previous work while the live pane previews a screen that follows Main.

### Fixed
- Fixed an issue where Next and Previous did nothing while the live pane previewed a screen that follows Main, such as a livestream screen. They now move the show, and that screen follows. On a screen with its own slides or a lane playing, they still move only that screen.

### Improved
- The Next picture now shows the next slide the way the previewed screen will show it, such as a lower third on a livestream screen.
- The Remote now checks a phone's or app's access in one place. Phones and apps see no change.

## 0.69.0 alpha — 2026-12-08
The live pane shows Next and Now side by side, and the Lyrics page shows one song at a time.

### New
- The Lyrics page that people open from the QR code now shows one song at a time. On a phone, tap the bar at the top to see every song in today's service and pick one, or use the arrows. On a tablet, the song list stays on the left. Follow still moves to the song being sung. Picking another song stops following until you tap Follow.
- Added Settings → General → Check the service automatically. It's off by default.

### Improved
- The live pane now shows the next slide and the slide on screen side by side, the same size: Next on the left, Now on the right. Changing slides no longer moves anything in the pane.
- The live preview now updates smoothly during fades and videos instead of in steps.
- Present now turns the screens on right away. The service is checked only when you click Check, unless you turn on Check the service automatically.
- A phone asking to control the show now appears as a small notice at the bottom of the window with Allow and Don't Allow. It no longer uses the Are you sure? window, and it goes away by itself if the phone stops asking.

## 0.68.2 alpha — 2026-12-08
The Slide, Media and Audio cards and Companion now agree on what's on screen.

### Fixed
- Fixed an issue where Companion and Stream Deck buttons showed Slide as on for a slide with only a picture, while the Slide card said Nothing on.
- Fixed an issue where Companion showed Media as off while video-style trivia was up.

### Improved
- Church Show now decides in one place which of Slide, Media and Audio is on screen, so the live pane, the Remote and Companion always show the same thing.

## 0.68.1 alpha — 2026-12-08
Pictures in presentations and Pre-Service now work like they do in Worship and Message.

### Fixed
- Fixed an issue where a slide with only a picture or video on it lit Slide as well as Media. A blank slide with its own picture background still lights Slide, because it covers the picture. The picture is on Media, as a background, and the Slide card says Nothing on. The words you show next appear in front of it.
- Fixed an issue where moving from Pre-Service (or another Loop section) to the next part of the service took its picture down. The picture now stays up until you clear it.
- Fixed an issue where a phone asking to control the show took over the keyboard and clicker until someone answered. The question no longer dims the show, arrow keys and clickers keep working, and you answer it by clicking Allow or Don't Allow.
- Fixed an issue where a phone that wasn't allowed could still go to the next slide or clear the screen through the older Remote addresses.
- Fixed an issue where a phone you turned away could ask again straight away. It has to wait a minute.
- Fixed an issue where a tap on a phone was carried out late, after the phone was allowed. Tap again once it's allowed.
- Fixed an issue where the phone Remote stopped waiting for your answer if the Wi-Fi dropped for a moment.
- Fixed an issue where a question like "Delete …?" didn't appear while a phone's question was on screen. Your question now comes first, and the phone's waits behind it.
- Fixed an issue where a phone you allowed could miss your answer if the Wi-Fi dropped at that moment, which left it in the allowed list but unable to control the show.
- Fixed an issue where the arrow keys didn't move through a right-click menu while a phone's question was on screen.

## 0.68.0 alpha — 2026-12-08
Phones using the Remote page in a browser need your OK before they control the show. The PIN is still what keeps everyone else out.

### New
- When a phone enters the Remote PIN, Church Show asks on this computer: "Allow this phone to control the show?" with the phone's name and address. Choose Allow or Don't Allow. The phone waits and shows the answer.
- An allowed phone stays allowed, even after Church Show restarts, until you remove it.
- Settings → Remote lists the allowed phones and when each was last used. Remove takes one away; Remove All takes them all away. A removed phone has to be allowed again.

### Improved
- Bitfocus Companion, Stream Deck and other Church Show computers still need only the PIN.
- A PIN you set yourself keeps working. An empty PIN still gets a new random PIN each time Church Show opens.

## 0.67.1 alpha — 2026-12-08
Ready to present? works from SuiteSpot.

### New
- Check in SuiteSpot's Show page now asks this computer to run Ready to present? on the service and shows the same cards. Words, fonts, sound and screens are this computer's own answers.

## 0.67.0 alpha — 2026-12-08
Ready to present? checks the sound.

### New
- Ready to present? has a Sound card. When the service has audio or video, it shows which output the sound plays on, for example "Sound plays on MacBook Pro Speakers."
- It warns when the computer has no sound output, when the sound is muted or turned all the way down, and when Church Show's own volume is at 0. Sound Settings and Audio Settings buttons take you to the right place to fix it.

## 0.66.1 alpha — 2026-12-08
Ready to present? checks words with your templates, and video controls sit in one row.

### Improved
- Ready to present? now checks the words with the templates your screens use: section and lane templates, and each live stream screen's template. A problem on one screen names it, for example "Words are small in John 3 on Live Stream", and says which template shrinks the words.
- The Fonts check now includes the fonts your templates use.
- Video controls are now in one row: play/pause, play from the start, the seek bar and the time. A video waiting on its first frame shows Play at the start of that row. The Media card now has only Clear, like Slide and Audio.

## 0.66.0 alpha — 2026-12-08
Church Show now checks your service in the background.

### New
- The Check button gets a dot when something isn't ready: amber for warnings, red for a problem. Church Show runs the check when the app starts, when you open a service, after you stop presenting and every 5 minutes. It never runs while you're presenting.
- The first time a service has problems, the status line says so once. Press Check to see what to fix.
- Turn it off with "Check in the background" in the Ready to present? window.

## 0.65.0 alpha — 2026-12-08
Ready to present? checks the words on your slides, sync and this computer too.

### New
- Ready to present? now checks three more things:
  - Words fit: it warns when a slide's words don't fit in their box, or shrink below 28 px on a 1080p screen.
  - Sync: it warns when sync isn't working, when the last sync was more than a day ago, or when files are still downloading.
  - This computer: it warns when less than 5 GB is free, and calls it a problem under 1 GB. It also warns when phones can't reach the Remote because the computer isn't on Wi-Fi or Ethernet.

### Fixed
- Fixed an issue where deleting a folder took its files out of Backgrounds, Videos and Slide decks when no other folder held them. They now stay in your Library.

## 0.64.0 alpha — 2026-12-08
Videos that wait for Play, a seek bar, and Delete Folder in the Library.

### New
- Videos start: Right away or When I press Play, in Loop Options. With When I press Play, a video goes on screen showing its first frame, still and silent, and the live pane shows a Play video button. Press it, or P, to start the video.
- Drag along the bar under a playing video to move to any point. The time shows beside it, such as 1:02 / 3:24.
- Right-click one of your own folders in the Library and choose Delete Folder. The files in it stay in your Library.

### Improved
- A folder of your own can't take the name of a built-in folder, such as Backgrounds or Videos.

### Fixed
- Fixed an issue where a video's sound kept playing after Stop presenting. The video now pauses when you stop presenting and plays on from the same spot when you present again.

## 0.63.0 alpha — 2026-12-08
Shared with me: pictures, videos and PDFs other people share with you on SuiteSpot.

### New
- Shared with me. Under the Library tab, the left pane lists My Library, Shared with me and each person who shares with you. Click a person to see their files.
- Shared files download to this computer and stay available when you're offline. When the owner removes a file or stops sharing, Church Show removes it here too.
- Right-click a shared file, or several, and choose Add to My Library to keep your own copy.

### Note
- Shared with me needs the SuiteSpot server update that adds sharing. Until your server has it, Shared with me stays empty.

## 0.62.0 alpha — 2026-12-08
Show the Library as tiles or a list, with previews that fit the panel.

### New
- Show the Library as tiles or a list with the two buttons beside Import. The list shows a small picture, the name and the type of each folder or file. Church Show remembers your choice.

### Improved
- Tiles and previews in the Library resize with the panel. A short panel shows one whole row, and a taller one shows bigger previews.
- The first tab is called Library again: Library, Scripture and Lyrics.

## 0.61.0 alpha — 2026-12-08
Saved trivia games, the Media, Scripture and Lyrics tabs back, and folder tiles in Media.

### New
- Saved trivia games. In Media, open Trivia and click New Game to save a game with a name. Drag a game onto a service or playlist, or right-click it to show it, add it, edit it, rename it, duplicate it or delete it. A service gets its own copy, so editing the game later doesn't change services already planned.
- Media opens on a tile for each folder: Backgrounds, Videos, Slide decks, Trivia and your own folders. Each tile shows a picture of its first file and how many things it holds.
- Click a tile to open the folder in the same pane. The back arrow, or the Media tab, takes you back to the tiles.

### Improved
- The Media, Scripture and Lyrics tabs are back. Scripture and Lyrics work as they did before 0.60.0.
- New Folder and Import are on the tiles view. Files you import there go in Backgrounds, Videos or Slide decks by type.

### Removed
- The folder list in the bottom-left panel. Folders are now tiles in Media.

## 0.60.0 alpha — 2026-12-08
A new Library: one list of folders for your files, songs, Bibles and trivia.

### New
- The Library replaces the Media, Scripture and Lyrics tabs. It lists Backgrounds, Videos, Slide decks, Trivia, Lyrics and Scripture, then your own folders.
- Backgrounds, Videos and Slide decks sort files by type: pictures go in Backgrounds, videos in Videos and PDFs in Slide decks.
- Your own folders hold pictures, videos and PDFs. Files in them also show in the folder for their type. Make one with New folder.
- Each folder has a ? button with help, a one-line description, and a strip where you can drop files or click to choose them.
- Trivia lists your own questions. Edit Questions opens Settings → Services.
- The bottom of the Library shows how much room your files take on this computer.
- Click Lyrics or Scripture to open its list. Click Library at the top to go back.

### Improved
- Church Show opens the Library where you left it.

### Removed
- The Media, Scripture and Lyrics tabs. The Media folder is no longer listed; its files are in Backgrounds, Videos and Slide decks.

## 0.59.0 alpha — 2026-12-08
Show PDFs from Media, one page per slide.

### New
- PDFs in Media: drop a PDF on the window or use Import in Media. It shows as one item with its first page as the picture. Click it and each page is a slide, labeled Page 1, Page 2 and so on.
- Show Now, quick actions, Service Clips and New Presentation from This work with PDFs too.

### Fixed
- Fixed an issue where lyrics in a style with a short text box, such as Lower Third, were shrunk to tiny text. Song slides now get no more lines than the style's text box holds, and the Lyrics list splits the words the same way.
- Fixed an issue where an empty reference box showed as a dark block on song slides.

## 0.58.0 alpha — 2026-12-08
Quick actions for the things you do every service, and 10 slide transitions.

### New
- Quick actions: a row of your own buttons in the live pane, under Black and Clear all. An action can show a presentation, picture, video or Service Clip from the library, start a countdown, send a stage message, show an alert, run a command (Black, Clear slide, Clear media, Clear audio, Clear all, Next, Previous, Play/Pause audio), or show Main or clear one screen.
- Set them up in Settings → Quick Actions: add, rename, remove, pick an icon and color, and move them up or down. You can also right-click anything in the library and choose Add to Quick Actions.
- Each quick action can have a shortcut, such as Ctrl+Shift+5 or F6. Church Show refuses a shortcut that's already taken and says what uses it.
- Actions that clear or black out screens have a red edge.
- 10 slide transitions: Cut, Dissolve, Fade Through, Flash, Soft Wipe, Push, Slide Up, Zoom, Blur and Iris. Hover a transition to see it play.
- Pick one default transition and its length in Loop Options. It's used for every slide that doesn't pick its own. A slide's own transition menu has all 10.

### Fixed
- Fixed an issue where Resume service sat right under Previous and Next. It now has the same 8 px gap as those buttons.
- Fixed an issue where a template saved on another computer wasn't found, even when this computer has a template with the same name.

### Removed
- The Network item in the sidebar.
- Default dissolve in Settings → Screens. Use the default transition in Loop Options instead. The group it was in is now called Startup.

## 0.57.0 alpha — 2026-12-07
See every screen at once with Multiview, and a new logo.

### New
- Multiview shows every screen in one sheet: Main, each screen that's turned on (displays, windows and NDI), and the Stage screen when it's on. Open it from Multiview in the screen menu, or from the Multiview button in the top bar on wider windows.
- Each tile has the screen's live picture, updated twice a second. It also shows the screen's lane, what's on it now and its status: Live, Not presenting, Disconnected, No NDI or Not running.
- Show Main and Clear on a tile work like the screen menu's buttons. Nothing else in Multiview changes what's on the screens.
- Click a tile to see that screen big, with its display, template and Live stream setting. Press Escape to go back.
- Drag tiles to put them in your own order, and use the slider to change their size. Church Show remembers both on this computer.

### Improved
- A new logo: an open book with a music note. It's the app and Dock icon, the Windows icon and installer icon, the .bcog file icon, and the mark in the top bar, all in the same colors.

## 0.56.0 alpha — 2026-12-07
Church Show now checks the open service before you present.

### New
- Ready to present? When you press Present, Church Show checks the open service or playlist first. If everything is ready, presenting starts at once. If not, a sheet lists what isn't ready: displays that aren't connected, lanes with no screens, missing or unreadable pictures, videos and audio, files still in the cloud, fonts that aren't installed, Bibles that aren't installed and missing templates.
- Each problem says what happens because of it and what to do. Its button downloads the file, jumps to the item, opens Screen Settings or opens the NDI Tools download page. None of them change your files.
- The sheet never stops the show. Present on 3 screens (or Present Anyway when something is missing) starts presenting, and Back to Workspace closes the sheet.
- Check, beside Present, runs the same check any time.

## 0.55.0 alpha — 2026-12-07
Live stream screens show Main as lower thirds again, and Looks are gone.

### New
- Live stream, in Settings → Screens, on any screen (NDI or a display). Turn it on and pick a template, such as Lower Third. That screen then shows everything in that template, Main's slides too, while the other screens show Main as usual. A lane that plays its own items there with a template of its own keeps it.

### Improved
- When the Scripture or Lyrics panel is narrow, Playlist, Presentation, Display and the expand button move to a second row instead of being cut off.

### Removed
- Looks (Settings → Screens → Looks, and Look in the Screens menu). Use Live stream on a screen, or a section's or lane's template, instead.

### Fixed
- Fixed an issue where a live stream screen that showed Main drew full-size words instead of a lower third. This started in 0.52.0, when templates moved from screens to sections and lanes.

## 0.54.3 alpha — 2026-12-07
Panel dividers that move on the first click, a Media, Scripture and Lyrics row that can grow tall, and fixes found while going through the app.

### Improved
- You can drag the Media, Scripture and Lyrics row up until the panels above are 140 points tall. The live picture gets smaller first, then its column scrolls.
- When the lane area is narrow, Show Main, Clear slide and Clear media move to a second row instead of running off the edge.
- An empty lane's card now says "Shows Main here".
- When two templates have the same name, the template list shows their file names so you can tell them apart.

### Fixed
- Fixed an issue where the first click on a panel divider did nothing and only a second click started the drag.
- Fixed an issue where a verse number ran into the first word of the verse in the slide list and on the Stage display.
- Fixed an issue where the Remote window said the Stage display needs no PIN. It uses the same PIN.

## 0.54.2 alpha — 2026-12-07
Safe start after a crash, lanes that hand their screens back to Main when you empty them during a show, panel dividers that follow the mouse, and faster services with Bible passages.

### New
- Safe start. If Church Show closes within 30 seconds of starting, the next start leaves the screens, the Remote and sharing with other computers and phones off, and asks before turning them on.
- After Church Show closes unexpectedly, the question that offers to open your service again has a Show Backups button. It opens the folder with the copies kept from before each save.
- A service clip that no service has used for 30 days moves to Church Show's Trash when Church Show starts. You can still put it back from there.

### Improved
- Services and presentations with Bible passages open faster. A Bible is read once and then kept in memory, so each passage no longer reads the whole Bible again. A test service with three passages went from 46 ms to 7 ms. A Bible you install or sync again is still picked up.
- Dragging a panel divider now keeps it under the mouse.
- The Service Clips folder shows only when you have clips.
- When two questions come up at once, such as after a crash, they now show one after the other instead of the second replacing the first.

### Fixed
- Fixed an issue where removing a lane's items while presenting left the last item on its screen, and that screen then ignored Main. Changes you make on this computer now reach the screens at once. Changes from another computer still wait for Apply.
- Fixed an issue where the Media, Scripture and Lyrics panels could get squeezed to a thin strip. A saved size that no longer fits now gives way to the panels above, and the divider moves from the first pixel.
- Fixed an issue where the screen menu above the preview showed Main's picture for the main screen while that screen played a lane.

## 0.54.1 alpha — 2026-12-07
Lanes play in the preview before you press Present, and the phone Remote always needs the PIN to control the show.

### Improved
- Lanes play whether or not you're presenting. Clicking a lane's tile shows it in that screen's preview right away, and Present puts the same thing on the screens. Show Main, Clear slide and Clear media on a lane's tab work before Present too.
- A lane's tab says "In preview" while it plays and you aren't presenting.
- Controlling the show from a phone, Companion or a Stream Deck always needs the PIN. The "Require a PIN" switch is gone from Settings → Remote.
- The Remote accepts the PIN only in the `X-PIN` header or after signing in, never in a web address, where it ended up in browser history. Companion and Stream Deck buttons that put `?pin=` in the address need the `X-PIN` header instead.
- The Remote is reachable only on this computer and its Wi-Fi or Ethernet network, not through a VPN or a second network. When the computer joins another network, the Remote moves to the new address within 10 seconds, and its QR code and the address in Settings follow. Lyrics QR codes on slides show the new address the next time their slides are opened.

### Fixed
- Fixed an issue where clicking a lane's tile while not presenting did nothing, and the preview for that screen kept showing Main.
- Fixed an issue where a lane screen showing only a picture said "Nothing showing" in the live pane.

## 0.54.0 alpha — 2026-12-06
A safer phone Remote, safer saving, and clearing that works the same on every screen.

### Improved
- The phone Remote shows the services, slides, notes and other services' pictures only after the PIN is entered. Without it, a phone sees the Lyrics page and what's on screen now, and never the stage message.
- When a lyrics QR code started the Remote for the congregation, phones get only the Lyrics page and the words on screen.
- New Remote PINs have 6 digits and come from the system's random source on every computer. PINs you already use keep working.
- A phone stays signed in for 12 hours after entering the PIN once, so lists and pictures load without asking again. The browser Stage page asks for the PIN too.
- Web pages from other sites can no longer read the Remote's answers, or reach it through a web address that points at the church's network.
- Settings, services, lanes, alerts, screens, starting sections, streaming settings, trivia questions and presentations are saved so a crash, a power cut or a full disk never leaves a file half written. A file that can't be read is kept as a dated copy each time it changes, before anything saves over it.
- When a save fails because the disk is full, the folder can't be written or another program holds the file, Church Show says so plainly.
- If Church Show closes unexpectedly, the next start shows when it happened and offers to open the service or presentation that was up, at the same slide. It opens in the workspace only; nothing goes on the screens until you press Present.
- Clear slide, Clear media and Black reach every screen, Main and lanes alike. Clear slide takes the words off and leaves pictures and videos playing, on lane screens too. Clear all also stops the lanes.
- A lane's tab has Clear slide and Clear media buttons for that lane's screens only, beside Show Main.
- A template's color or gradient background gives way when a picture or video is up, so the words show over the media on every screen. A template's background shows only when nothing is behind the words.
- The live preview shows what a screen really shows when it plays its own lane, including its Slide cleared and Black labels.
- Settings Save keeps changes another computer synced to starting sections and trivia questions while Settings was open.

### Fixed
- Fixed an issue where a picture tile in a lane showed black because the words before it stayed on top.
- Fixed an issue where picking a tile in a lane that had been stopped brought back the first tile's background.
- Fixed an issue where clicking the same tile again after Clear slide on its lane didn't bring the words back.

## 0.53.5 alpha — 2026-12-06
Media under scripture, a new Send to live icon, and cleanup.

### Improved
- Send to live has a new icon (a lightning bolt) that no longer looks like the Cast button.
- The slide grid is laid out once each time a service loads, not twice.

### Fixed
- Fixed an issue where a picture or video stayed hidden behind a scripture or song slide until you cleared the words. A slide's plain color background now gives way to the media, so the words show over it on every screen. A picture or gradient background you gave a slide still shows.

## 0.53.4 alpha — 2026-12-06
Lane tabs that fit, one service layout, and Save for every Settings page.

### Improved
- Lane tabs share the width above the slides, so every lane fits without scrolling. With many lanes, each tab shows less: first the status goes, then the line under the name, and a two-word name goes onto two lines. Edit Lanes shrinks to its icon when the row is full.
- Services always show their items as panels in the slide grid. The Layout button and View → Switch Service Layout are gone.
- Changes on the Alerts, Stage, Services and Streaming pages of Settings wait for Save, like every other setting. Closing Settings asks first, and Don't Save puts them back.
- Projects (.finn) and bundles bring along Main's template, section and lane templates, and an item's own background.

### Fixed
- Fixed an issue where dropping slides into an item left it half changed when a step failed.
- Fixed an issue where Undo after dropping slides into an item could undo a change made since, here or on another computer, including an edit to that item's slides.
- Fixed an issue where Clear media hid a lane's video but couldn't bring it back while Main showed only words.
- Fixed an issue where an item you closed in the slide grid opened again, or another item closed, after items above it were added or moved.
- Fixed an issue where picking slides with Shift and the arrow keys also picked the slides of a closed item.

## 0.53.3 alpha — 2026-12-06
Service items as panels, and more fixes from the full review.

### Improved
- Each item in a service is a panel with a header bar showing its icon, name and slide count. Scriptures show their version, such as KJV, and a header says On screen while one of its slides is up. In grid groups, click a header to close the item to just its header, and click again to open it. The header has a Layout button to switch between sidebar lists and grid groups.
- Arrow keys follow the panels: Up and Down go to the row above or below, and the cards of a closed item are skipped.
- Clear media also hides the pictures and videos on lane screens, and brings them back with Main's. Clear slide clears the lanes when Main has nothing up.
- The Lyrics page uses a team service's own copy of a song.
- Presentations and lanes keep settings saved by a newer Church Show, so opening and saving them here doesn't drop those settings.
- On Windows, pictures and videos linked with a drive letter ("C:\...") or a file:///C:/ link are found, and OneDrive files that are online only are recognized and downloaded before they play.
- New file names avoid characters and names that Windows refuses, so a presentation made on a Mac syncs to Windows.

### Fixed
- Fixed an issue where removing a template left Main, lanes and service sections still using it. They go back to none.
- Fixed an issue where a section template that isn't on this computer showed the slides' own look instead of Main's template.

## 0.53.2 alpha — 2026-12-06
Songs and scriptures in their own lists, a safer phone server, and fixes from a full review of the app.

### New
- An open section in the sidebar lists its items: songs, scriptures, presentations, pictures, videos and QR codes, each with its icon. Lane items are listed under the lane's name. Click an item to jump to its slides; a lane item opens its lane with that item picked. Click the section again to close the list.
- Service layout: View → Switch Service Layout picks sidebar lists, or grid groups, where each item of a section is a group in the slide grid that closes to its first card when you click its name. Church Show remembers your choice on this computer.
- In a service, each song starts on its own row with its name on its first slide, like Bible passages.
- Templates for sections and lanes have Same as Main (or Same as Settings for a lane) and None. None keeps each slide's own look even when Main or the lane has a template.

### Improved
- The Lyrics page and its QR code are words only. A lyrics QR code starts the phone server read-only: the Remote's controls stay off until you turn on Remote on the Church Show computer.
- The phone server makes room for a whole congregation on the Lyrics page, and the Remote's controls always get through.
- A lyrics QR code is saved as "this computer's Lyrics page", so it keeps working after the computer's network address changes or on another computer.
- Settings Save writes only what you changed, on top of what's saved now, so changes made elsewhere while Settings was open (on another computer, or under Account) stay. A setting that isn't valid stops the save before anything is written.
- Smooth wheel scrolling no longer moves a dropdown several entries at a time.
- Only one service is Current: of today's services that have started, the last one.
- A template saved on one computer is found on another by its name.

### Fixed
- Fixed an issue where saving a setting or a presentation while presenting restarted a playing video, brought back media you'd hidden, and took the screens out of Black.
- Fixed an issue where a section or lane template replaced the slide's background or picture, or blanked a slide with no words.
- Fixed an issue where one change from the sync server that couldn't be put in stopped syncing for good. It's tried again, and passed over after three tries.
- Fixed an issue where Edit opened the first slide after you'd moved with Next or Previous.
- Fixed an issue where right-clicking a verse with Send to live on put it on screen, and where clicking the verses already up started them over.
- Fixed an issue where Resume service flashed the slide it left from before moving on.
- Fixed an issue where "Psalm 23; 24" split into an item called "24".
- Fixed an issue where Clear on a lane that includes the main screen left the main screen showing Main.
- Fixed an issue where opening a project kept the old project's hidden media, alerts and Resume service button.
- Fixed an issue where two sections with the same name couldn't be told apart in Move to.
- Fixed an issue where Edit on a lane tile opened the wrong item after a tile was removed or moved.
- Fixed an issue where tiles dropped below a section shown on its own went to the end of the whole service.
- Fixed an issue where the Lyrics panel's New and Import buttons went off the edge after a song was picked.
- Fixed an issue where a media path with "%" before a letter like "–" closed Church Show.
- Settings or services that can't be read are kept as a .bad copy before anything is saved over them.

## 0.53.1 alpha — 2026-12-06

### New
- Lyrics for the congregation: a page phones open from a QR code, with every song in today's service in order, whatever section or lane it's in. It shows each song's words by verse with its copyright and CCLI line, follows the song being sung and highlights the verse. People can make the words bigger or smaller and switch between light and dark. No PIN, and it shows words only.
- Add Lyrics QR Code, on a section's right-click menu and on a lane's bar, puts the code on screen. The Remote popover has a Lyrics tab with the same code.
- A lyrics QR code going on screen starts the phone server if it isn't running yet, so the code always works.

## 0.53.0 alpha — 2026-12-06
A new phone Remote, and each Bible passage in a service reads as its own group.

### New
- The phone Remote is redesigned. Its home shows what's on air, with Follow and Control, then today's and upcoming services and your playlists, each with a picture of its first slide.
- Follow shows the slide on screen, its notes and the slides around it, and keeps up as the booth moves. It needs no PIN.
- Control asks for the PIN once, then changes slides with Previous, Next, a swipe on the big picture, or a tap on any slide. A menu holds Clear slide, Clear media, Clear all and Black.
- Pick the part of the service to control (Worship, Message and so on) from the Remote's section picker. The slide strip shows only that part.
- Open any service on the Remote to look through it. Tapping a slide while controlling shows it.
- Main has a Template in Settings → Lanes. It restyles every service section that doesn't pick its own.

### Improved
- In a service, each Bible passage starts on its own row with its name on its first slide ("John 3:16 (KJV) · 1 slide"), so passages in one section read as separate groups.
- Next in the live area shows a picture of the next slide and what it is ("Welcome deck · Slide 3 of 3"), not its words a second time.

## 0.52.1 alpha — 2026-12-06

### Improved
- Settings has one Save, on every page, that saves every change: screens, lanes, alerts, stage, streaming and the rest. Settings stays open and says "All changes saved."
- Closing Settings with changes that aren't saved asks first: Save, Don't Save or Keep Editing.
- Each lane in Settings → Lanes has a Template. A service's lane can still pick its own on the lane's bar, and that one wins.
- Editing a template from Settings → Templates shows its name and a Save button in the editor's Add bar. Save keeps your changes and the name, then goes back to Templates.
- The lane bar's Template button names the template the lane uses, including one set in Settings.
- In a narrow window, the top bar drops the app name and the Earlier Versions label so Present always fits.

### Fixed
- Fixed an issue where lane changes in Settings → Lanes didn't save until Settings closed. Lanes had no Save button.
- Fixed an issue where the editor ran past the bottom of the window, cutting off Objects.
- Fixed an issue where a section or lane template hid QR codes. QR codes, countdowns and Bible trivia keep their own look.
- Fixed an issue where lane tiles didn't show the lane's template, though the screens did.
- Fixed an issue where editing a template from Settings closed Settings without saving other changes.

## 0.52.0 alpha — 2026-12-06
Show an unplanned verse without changing the service, and set templates per section and lane.

### New
- Send to live: turn it on in the Scripture panel, and clicking a verse shows it on screen straight away. The service doesn't change. Next on the verse's last slide, or Resume service, goes back to the service at the next slide.
- Templates are set per service section and per lane. Right-click a section and choose Template, or use Template on a lane's bar. The slides in the grid show the template, so you see what goes on screen.
- The screen menu at the top of the live area shows every screen with a small picture of it, what it shows, and its own Show Main and Clear.
- Several passages picked at once go into a service or playlist as one item each, with their own names.
- Edit Slide Without Showing, on a slide's right-click menu, opens it in Edit without putting it on screen.

### Improved
- A service reads Current in the sidebar from its start time until the end of that day.
- Scrolling with a mouse wheel moves smoothly instead of jumping a step at a time (mostly noticeable on Windows).
- The live picture is made on a background thread, so it doesn't hold up scrolling while a video plays.
- The add button reads "Service" when a service is open.
- The window no longer has a colored border. The Present button shows the state: red while presenting, with an amber ring when something is up but the audience can't see it.

### Changed
- Screens no longer have their own template in Settings → Screens. Use a section's or lane's template instead. A screen that had a template shows the slides' own look until you set one.
- The Screens list below the live controls moved into the screen menu.

### Fixed
- Fixed an issue where pressing the arrow keys left the slide you clicked earlier outlined too.
- Fixed an issue where lane changes were lost when Settings closed with the close button or Escape.

## 0.51.1 alpha — 2026-12-06

### Fixed
- Fixed an issue where a picture dropped between two verses of a passage (two slides of one item) went to the end of the section. It now goes in right there, on the service's own copy of the item. The library and the Bible don't change, and Undo takes it back out.
- Fixed an issue where dragging a picture tile in a service could move every picture item at once, or leave a copy at the end. Dragging a picture tile between two slides of another item moves it into that item there.
- The card that follows the pointer says where a drop goes: "between slides 5 and 6" inside an item, or "after" the item between two items.

## 0.51.0 alpha — 2026-12-06
Drag things exactly where you want them, and a cleaner live area.

### New
- Dragging into a service, playlist, lane or presentation shows a blue line where it will land, and it lands there: between two scriptures, before the first item, anywhere. Past the last item, it goes at the end.
- Drag a service's or playlist's tiles to move their items, the same as slides in a presentation. Lane tiles move by dragging too.
- Drop one picture or video on the middle of a slide or item and Church Show asks whether to make it the background. Cancel leaves everything as it was. Near a slide's edges, it goes in between instead.
- The live area shows what's on screen as three cards side by side: Slide, Media and Audio. Each says what's on it and has its own Clear. The Media card has restart and pause.

### Improved
- Every drop and move into a service, playlist or lane can be undone and redone, like slide moves.
- Clear all is solid red and clears every screen straight away, with no question first.
- Black and Clear all sit together below the layer cards. Next is wider than Previous.

### Fixed
- Fixed an issue where things dropped into a service always went to the end of the section.
- Fixed an issue where items in a service couldn't be moved by dragging.

## 0.50.0 alpha — 2026-12-06
Stronger live controls, clearer lane tabs, and a window edge that shows when you're on air.

### New
- The live area shows the next slide's picture beside its words, under the big picture of what's on screen now.
- Previous and Next are big buttons you can hit without looking. Black has its own button.
- Clear all asks "Clear every screen?" first, with Cancel and Clear all. If you don't answer, it goes back after 5 seconds.
- The window's edge shows where things stand: red while presenting, amber when something is up but the audience can't see it, blue otherwise.
- Lane tabs show what each lane is doing: Playing (with a red dot), Waiting for a tile, Stopped, Shows Main, or before presenting, Plays on Present or Waits for a tile. Each tab has the lane's colour and a dot for each of its screens. Main stays at the left as All screens.

### Improved
- Video-style Bible trivia counts as media on the live controls: it lights Media, Clear Media takes it down, and a picture or video replaces it. Slides-style trivia stays a slide. Words still go over a background picture as before.
- A section loop waits while the screen is cleared or black, and starts again when you click a slide. A video that ends or a missing picture doesn't stop it.
- A lane kept from an earlier section says Playing on its tab, with "kept from" and the section's name.
- The Screens list rows are taller, with bigger Show Main and Clear buttons. When only a picture or video is up, Main's row and the live area name it.
- The Media panel at the bottom no longer marks what's on screen. It's only a place to find media.
- Settings → Screens explains what turning off Pictures & video hides.

### Fixed
- Fixed an issue where clicking a picture again after video trivia didn't put it back on screen.
- Fixed an issue where Remote showed a VPN's address, which phones on the church Wi-Fi can't reach. It uses the wired or Wi-Fi address now.
- Fixed an issue where Clear on the main screen's row did nothing while video trivia was up.
- Fixed an issue where pressing Slide while a video item was up started the video over.

## 0.49.1 alpha — 2026-12-05

### Fixed
- Fixed an issue where clicking a picture or video in a service didn't outline its tile. The tile you click is outlined for every kind of item, and shows the live color when it's on screen.

## 0.49.0 alpha — 2026-12-05
Templates in Settings, and editing and selecting in services that works like presentations.

### New
- Settings → Templates lists your templates (the looks a screen or Bible passage can use, such as Lower Third). Make a new one from a blank slide or a copy of another, then edit it in the slide editor with sample words. Rename, duplicate or remove templates there too. Removing a template that screens use asks first, and those screens go back to Same as the slides.
- Edit in a service now opens the slide editor on the service's own copy: of a presentation, a Bible passage, or a picture or video (to add words on it). The library and the Bible don't change. Edit Library Presentation in the slide menu still edits the original, and Passage Options… keeps a passage's verse settings. Songs and trivia keep their own editors.
- Lane tiles: click one to pick it (it's outlined), then Edit works on it the same way.

### Improved
- The slide you clicked has a clear blue outline in services and presentations. It used to be a thin grey edge that was hard to see on bright slides.
- "Themes" are now called Templates everywhere, as in Settings → Screens.

### Fixed
- Fixed an issue where the Clear all, Slide and Media buttons cleared only the screen shown in the preview. They now clear every screen, and Slide also clears screens playing a lane.
- Fixed an issue where Edit did nothing on a picture, Bible passage or trivia slide in a service.

## 0.48.0 alpha — 2026-12-05
Lanes play when you choose.

### Improved
- A lane with Loop on starts by itself when its section runs, as before. A lane with Loop off now waits: while presenting, open its tab and click a tile to put that tile on the lane's screens. The other screens keep showing Main.
- With Loop off, a lane moves only when you click another tile. With Loop on, clicking a tile jumps there and keeps looping.
- New lanes start with Loop off. Lanes you already have keep their Loop setting.

### New
- Show Main and Clear on a lane's tab while presenting. Show Main puts the lane's screens back on Main; Clear blanks them. A stopped lane stays stopped for the rest of its section unless you click one of its tiles.

## 0.47.1 alpha — 2026-12-05

### Fixed
- Fixed an issue where renaming a lane in Settings → Lanes saved after every letter, so you could only change one letter at a time and couldn't clear the name to type a new one. A lane's name now saves when you press Return or leave the box. An empty name isn't saved: the old name comes back.

## 0.47.0 alpha — 2026-12-05
Set up your own lanes: name them, choose their screens, and add or remove them.

### New
- Settings → Lanes. Add a lane, give it a name, and tick the screens it covers on this computer, such as Front for Left and Right. Rename, reorder or remove lanes there too. Main covers every screen and stays first.
- Edit Lanes… next to the tabs in a service section opens Settings → Lanes.
- A lane can cover more than one screen. Its screens play it together, at the same slide, each in its own look, and go back to Main's current slide when it ends.
- The screen Church Show draws first can be in a lane like any other screen.
- Lane names sync to all your computers. Which screens a lane covers is set on each computer.

### Improved
- A service section shows a tab for Main and one for each lane, with the screens that lane covers on this computer.
- Renaming a lane keeps its items and settings in every service.
- Removing a lane that services use asks first. Its items are kept, hidden, and come back if you add a lane with the same name.
- Church Show makes one lane per screen the first time it opens, named after the screen, so your services look the same as before.
- Themes sync to all your computers and to SuiteSpot, like presentations. The built-in themes stay one copy each.
- SuiteSpot Show gets the same lanes once SuiteSpot is updated to 0.8.0. Until then, SuiteSpot keeps working as before.

## 0.46.1 alpha — 2026-12-05

### Fixed
- Fixed an issue where clicking the edge of a screen name box in Settings did not let you type.

## 0.46.0 alpha — 2026-12-05
Check screen lane readiness from SuiteSpot Show.

### New
- Confirm saved lane order, local media, playback settings, and screen mapping when Show checks this Mac.
- Show can report a paused sync, missing media, disconnected output, or an edit waiting for Apply. Presenting stays on Church Show.

### Fixed
- Close a saved project from File to return to My Library and resume sync when Church Show has a verified copy of the personal workspace.

## 0.45.0 alpha — 2026-12-04
Rehearse in Church Show’s web workspace.

### New
- When Planner sharing is on, the computer can answer a request for virtual screens. Church Show sends display sizes and looks for that rehearsal. Presenting stays on this computer.

## 0.44.1 alpha — 2026-12-04
Choose how each screen lane looks in Show.

### Fixed
- Fixed an issue where screen lanes only showed a list. The four-square button in the section toolbar now opens a Tiles or List menu, and each screen remembers its view on this computer.

## 0.44.0 alpha — 2026-12-01
Prepare and edit a service in Church Show Planner.

### New
- Share this computer's screens with Planner in Settings → Account. Choose which teams can use the computer in their services.
- Tell Planner when this computer has received a saved service and downloaded its media.

### Improved
- Screen lanes match by ID first and then by a unique screen name when a service goes to another computer.
- Receive slide edits and media added in Planner in the same service in Church Show.

## 0.43.0 alpha — 2026-12-01
Plan services together in a Team Library.

### New
- Switch between My Library and the Team Libraries you belong to. Team services bring along the presentations, songs and media they use.
- A service owner can give each teammate Can edit, Can comment, or Can view permission. Team members can rehearse and present services they can view.
- Leave threaded comments on a service, section or item. Unread comments show in the workspace and stay off the screens.
- Use Version History to restore an earlier save. Restoring makes a new version.
- During a live service, updates to the item on screen wait for Apply. Updates to other items appear as they arrive.

### Improved
- Account screens call the server SuiteSpot. Existing addresses and sign-ins still work.
- Switch between slide tiles and a compact list from the slide pane. The main Edit button opens presentation slides. Trivia Options are in the trivia slide’s menu.

## 0.42.0 alpha — 2026-12-01
Bring slides from PowerPoint into Church Show and use selected slides in a service.

### New
- Make a service clip from selected slides. Drag them onto a service or section, choose Add to Service from the slide menu, or copy and paste after an item in an open service. The clip keeps its own copy of the slides.
- Find clips in the Service Clips folder in the library. Clips that are no longer in a service are marked Unused. Use Remove Unused Clips to move them to Trash. You can undo that move.
- Import .pptx presentations as editable slides. Church Show brings in text boxes, pictures, backgrounds, speaker notes, and supported embedded video and audio. Hidden slides are skipped unless you choose Include hidden slides.
- Choose Exact look to import each slide as a picture using PowerPoint or Keynote, when available. Older .ppt and Keynote files use Exact look.
- Keep an imported presentation in the library or add it to a section of an upcoming service from the import options.

## 0.41.0 alpha — 2026-12-01
Two looks for the Church Show workspace.

### New
- Settings → General → Theme has previews for Church Show and Brenton. Pick either to switch right away. Brenton uses teal panels, orange controls, and League Spartan.
- Each theme can have a background picture. Choose a picture and Church Show makes a blurred copy for the workspace. Both themes start with the picture off.
- Each computer keeps its own theme and background. Slides, Stage, and streams keep their presentation settings.

## 0.40.3 alpha — 2026-12-01
Screens return to Main when their running section is removed.

### Fixed
- Fixed an issue where a screen could keep playing a lane from a deleted section or service. The lanes now end, their screens return to Main, and Church Show clears the section's pending vMix switch and question.

## 0.40.2 alpha — 2026-12-01
Safer vMix section changes and clearer update choices.

### Fixed
- Fixed an issue where Install and restart stayed unavailable after you stopped presenting. A slide or video kept in the preview no longer counts as live. Active Stage content, independent screens and audio still keep updates from interrupting the service.
- Fixed an issue where an old section could switch vMix after you stopped presenting or moved to a section with no vMix setting. Waiting switches are now cancelled, including while vMix is offline. Church Show still takes its picture off the camera when needed.
- Fixed an issue where a question about starting or stopping the stream stayed after you stopped presenting or opened another service or playlist.

### Improved
- The vMix control is smaller and less prominent than Present. LIVE, recording and countdown status remain visible.
- Update offers show Install and restart, Install after I quit, and Remind me later. Restart is unavailable while something is live. The choices stay in view below the update notes.

## 0.40.1 alpha — 2026-12-01
Stage page updates and centered countdowns.

### Fixed
- Fixed an issue where the browser Stage page kept the previous presentation's words and notes after switching presentations or editing slides. It now loads the changed slides, without downloading them again for each video timer update.
- Fixed an issue where large countdown numbers and their captions appeared to the right of center. Main and lane countdowns now use the same drawing code.
- Fixed two layout warnings in Settings. Starting lanes and the empty alerts message now have the intended spacing.
- Fixed two Windows test issues. The folder rename test now builds paths for the system it runs on, and the media test closes its database before removing its temporary folder.

### Improved
- Streaming settings and screen labels use the same names throughout the app.

## 0.40.0 alpha — 2026-11-30
vMix control: a Go live button, recording, and vMix following the section on screen.

### New
- Settings → Streaming has the vMix settings. Type the computer vMix runs on (empty means this one) and its web controller port (8088), then press Test. Church Show says "Connected to vMix 28" or why it can't reach it. Pick the camera, Church Show's own NDI input and the sound board's input from the list Church Show reads from vMix. Turn on vMix's web controller in vMix's Settings first. You can also type the address with its port, such as 192.168.1.20:8088.
- A Go live button next to Present. A red outline means ready. One click starts "Going live in 10… Cancel", and after ten seconds the vMix stream starts. The button then says "Starting…" until vMix reports the stream running, and a second click does nothing meanwhile. While live it turns solid red with the time (LIVE 12:34) and · REC when vMix is recording. Clicking it while live asks "Stop the live stream?". Right-click it to start or stop recording. If you start the stream in vMix itself during the ten seconds, the countdown stops and nothing more is sent. When vMix can't be reached it is gray and says "vMix off"; Church Show keeps trying quietly and nothing pops up. One missed answer from vMix doesn't count: the button only goes gray after three missed answers in a row, and the LIVE time keeps counting through a short gap. If vMix stops answering during the ten seconds, going live is called off and Church Show says so. The stream is only ever started or stopped by you.
- Questions at the bottom, never automatic. When a Message section starts and you are not live: "The message is starting. Go live?" (Go live, Not now). When the next section starts and you are live: "The message has ended. Stop the stream?" (Stop, Not now).
- vMix follows the section on screen. The Streaming settings have a table with a row for each section name: what vMix shows (slides full screen, camera, camera with slides small while a Bible verse is up, hold screen, or leave it as it is) and whether the stream hears the sound board. The rows start as Pre-Service, Worship, Announcements, Message, Response and Post-Service as agreed. Stream sound off mutes the sound board's input in vMix only, so the room still hears it. Right-click a section in a service, vMix, to give that service its own choice for the section. A Stream lane with a countdown gives vMix its Pre-Service picture through Church Show's NDI input. When a section with no row comes next, or you stop presenting or open another service or playlist, Church Show takes its slides off the camera if it put them there, so they never stay stuck over the camera on the stream.
- Church Show talks to vMix in the background with short waits, so vMix being off or slow never slows a slide. When sections change quickly while vMix is slow, only the newest change is sent, and Go live and recording never wait behind them. If vMix refuses a change, Church Show says so.
- Settings → Streaming starts with a Streaming software choice: vMix (the default) or OBS Studio. OBS Studio is only a placeholder for now: its page shows the address, port, password and a scene for each section, greyed out, with "OBS control is coming in a later version". With OBS picked the Go live button is gray and says "OBS – coming soon", nothing is ever sent to OBS, and the questions and section switching are off.
- Every tab in a service section (Main, Right, Lobby, Stream…) now has the same bar: Advance every, Shuffle, a countdown to the start, Loop and Options…, set for that tab alone. On a screen's tab, the lane plays on its own timer and never moves with the clicker; with Loop off it stops on its last slide. Its countdown shows on that screen, where Options puts it, and with Videos set to Play to end a video's slide stays up as long as the video (a screen shows a still of it). On Main's tab, Loop on makes the section play by itself on its timer, as Pre-Service does; Loop off leaves the clicker in charge, and Advance every and Shuffle wait until Loop is on. Old Loop sections open with Loop on, the rest with it off. The countdown works on Main with Loop on or off. Switching back to Main's tab shows Main's own settings again. The bar fits narrow windows, so the preview and live area stay in view. An empty tab shows Main. Adding anything to it replaces Main on that screen for the section, and taking out the last item goes back to Main. Blank here and Keep showing after this section stay. The Show Main here and Own items buttons are gone (a lane saved with Show Main here still works and shows as an empty tab).
- The Main tab is now called Main · all screens, and its card lists the screens that show Main.
- The row of screen tabs fits any number of screens. The cards share the width, down to a minimum, then the row scrolls sideways and keeps the tab you picked in view. Names and card text are cut off with … instead of overlapping.
- Items in a service no longer have a Screens choice in their right-click menu. To put something on a screen, add it in that screen's tab. A Screens choice left over from before does nothing in a service. Library presentations, playlists and the Scripture window keep Screens.
- Items in a service that were set with Screens to screens other than Main move into those screens' lanes, once, when you open the service. Church Show says how many moved and where ("2 items moved into lanes: Lobby, Stream") and Undo puts them back. Items that also had Main ticked stay on Main and show on every screen without a lane. Items set to every screen stay as they are, and playlists are never changed.

### Fixed
- Fixed an issue where a long list of update notes pushed Install and Restart off the screen.

## 0.39.0 alpha — 2026-11-30
Screens that show different things at the same time, QR codes, stage messages and alerts.

### New
- Lanes. A section of a service can give any screen except Stage its own list of items, a lane, that plays on its own timer and never moves with the clicker. One item with one slide stays up. Several go by and start over. A screen without a lane shows Main as before. Lanes are for services only.
  - Open a service, pick a section and you see a tab for Main and one for each screen in Settings → Screens, with a card saying what that screen does here ("Lobby: QR code (kept)", "Right: shows Main"). Pick a screen's tab to fill its lane: drag items in, use Add to Playlist, or use Add QR code or Add countdown. Move or remove items with the buttons on each row.
  - Keep showing after this section keeps a lane on its screen until a later section gives that screen another lane. Without it, the lane ends with its section and the screen goes back to showing Main. Show Main here and Blank here are the other two choices for a section. A lane with no items yet leaves its screen showing Main.
  - A section's lanes start when one of its slides goes up on Main. Press Present with a service open and its first section's lanes start right away, so a Pre-Service made only of lanes (a QR code in the lobby, a countdown on the stream) is up before the first slide. For a later section with nothing of its own on Main, right-click it while presenting and pick Start This Section's Lanes.
  - Lanes end when you open another service or playlist, and on Clear all (Esc). Showing something from outside the service, such as a library presentation or Scripture, doesn't disturb them. Black (B) covers lane screens too, and stays on while their lanes go round.
  - A lane remembers its screen's name as well, so a service planned on another computer shows its lanes on the screens with the same names here (Left, Right, Lobby, Stream).
  - Remove this lane asks first, and Remove Section says when the section's lanes go with it.
  - Settings → Services: each starting section has Lanes… for starting lanes. New services start with them. Services you already have don't change. Starting lanes sync on their own, so a computer still on 0.38 can't wipe them.
- The live area lists every screen with what it is showing now, with Show Main and Clear on each. Clear only ever clears, on Main too.
- QR code item. Type a link, an optional caption such as "Give online" and pick a background. Church Show draws the code. Add it to a section (right-click the section, Add QR Code…) or to a screen's lane.
- Stage messages. Alerts in the top bar also lists your saved stage messages and Type a Message…. A message shows large across the top of the Stage screen, and only there, until you clear it. Settings → Stage holds the saved messages and can take a message down after a time.
- Right-click an item in a service, Don't Show on Stage, to keep its words off the Stage screen and the browser Stage page, for example a trivia loop the band doesn't need. The Stage screen only ever shows text.
- Alerts. Settings → Alerts holds alert kinds: a name, the words with a blank (write ___), the screens it goes to and how long it stays. Alerts in the top bar picks one, asks for the blank, and shows it as a thin bar along the bottom of those screens, over whatever they show. Clear Alert takes it down. A new alert kind never has the stream ticked. An empty blank or an empty stage message isn't sent. If alerts.json can't be read, Church Show says so and leaves it as it is instead of starting over.

### Improved
- Alerts, stage messages and each screen's Show Main and Clear can also be run from the local control address, for other tools.

## 0.38.0 alpha — 2026-11-30
Keyboard shortcuts, a longer Undo and Redo, and a Screens submenu.

### New
- Keyboard shortcuts for the library, the slides and the pictures and videos panel. On a Mac, Ctrl is ⌘, Alt is ⌥ and F2 is Return. Press F1 (⌘/) to see them all, in groups, with a search box. The sheet is also in the profile menu.
  - Enter shows the selected slide. Ctrl+arrows move the selection without showing anything, Shift+arrows grow it (after you click or Tab into a pane; before that Shift+arrows still go to the next and previous slide, for clickers that send Shift), Ctrl+A selects all. In a text field, such as the library filter or Scripture, Ctrl+A, C, X, V, Z, D and the arrows stay the field's own and do nothing to the slides. Ctrl+Alt+arrows move the selected slides one place. Tab moves between the library, the slides and the pictures and videos panel.
  - Ctrl+C, X, V and D copy, cut, paste and duplicate what you clicked last: slides, or a song or presentation in the library (paste it on a playlist or service, like dragging it there). A picture copied from another app pastes into pictures and videos. Delete removes the selected slides. Ctrl+Delete moves the selected library item to the trash. Plain Delete never removes a library item.
  - Ctrl+N new presentation, Ctrl+Shift+N new service, Ctrl+F filter the library, Ctrl+I import, F2 rename, Ctrl+K Scripture ready to type a reference, Ctrl+L Lyrics, Ctrl+W close the window or panel you are in (never the main window or a screen), Ctrl+= / Ctrl+- / Ctrl+0 bigger, smaller or normal slides, Ctrl+Enter present, Ctrl+1 / Ctrl+2 Show / Edit.
  - Hold Alt (⌥) while dragging slides to drop copies instead of moving them. The card shows a +.
  - The keys that run a service are unchanged: arrows, Space, ] [, Esc, C, M, A, B, P and R. Every new shortcut needs Ctrl (⌘), Alt (⌥) or Shift, or is F1, F2, Tab or Enter, so a clicker can't set one off.
- Undo keeps the last 50 changes instead of one, and every change has a Redo. Ctrl+Z undoes, Ctrl+Y or Ctrl+Shift+Z redoes, in Show (in Edit, Ctrl+Z is the field's own). If a presentation was changed since, for example by typing in Edit, Undo says so and leaves it as it is. It covers moved, copied and added slides, removed presentations, and the new cut, paste, duplicate and delete. The message's Undo button still works and offers Redo after an Undo. Inside a text field, Ctrl+Z still undoes your typing.
- Right-click menus can have submenus: hover a row or press Right to open one, Left to close it.

### Improved
- Screens is now a submenu for presentations, playlist and service items, and Scripture: All screens, each screen with a check, and Look. Each click saves at once and the submenu stays open, so you can tick several. The last screen can't be unticked. The Screens… pop-up with its Apply button is gone.
- Menus show their keys. Tab outlines the pane the keyboard is in for a few seconds.
- Scripture, Settings and the name and date dialogs close with Ctrl+W (⌘W) even while you are typing in them.

### Fixed
- Fixed an issue on Windows where the keyboard shortcut sheet showed ⌘ instead of Ctrl.
- Fixed an issue on a Mac where ⌘N made a service and ⌘W could close the main window. ⌘N is now a new presentation, ⌘⇧N a new service, and ⌘W closes only the panel on top.

## 0.37.0 alpha — 2026-11-30
Dragging, selecting and reordering slides.

### New
- Drag slides to put them in a new order, in Show and in Edit. A blue line shows exactly where they'll land. It works while the presentation is live: the slide that's showing keeps showing, and Next follows the new order.
- Drop slides on another presentation in the library to copy them to its end. The originals stay.
- Press on empty space in the slides, the pictures and videos, or the audio list and drag to draw a selection box. Items light up as the box touches them. Hold Ctrl (⌘ on a Mac) to add to what's already selected.
- Drop several pictures or videos on a presentation to make one slide for each, in the order you selected them.
- Undo for every reorder, copy and drop above, in the message at the bottom.

### Improved
- What you're dragging now follows the pointer as a see-through card with its picture or icon and name. Several items show as a stack with a count ("3 slides"). The items you picked up fade where they were.
- The card turns gray with a "no" sign over somewhere it can't go, and nothing is outlined.
- Dragging near the top or bottom edge of a list or grid scrolls it.
- Esc during a drag or a selection box calls it off without clearing the screens. The rest of the time, Esc clears the screens as before.
- Only the left mouse button drags now.
- A click on a slide that wanders a little (a finger or a trackpad) is still a click: the slide goes live. It takes a longer drag to pick a slide up.
- Over a ProPresenter presentation, the card says it is read-only and to import it first.
- A drag or selection box can no longer get stuck if the pointer is cancelled or the lists reload under it.
- Slide pictures in Show and in Edit are sharper at Windows display scaling (125% and up). Each is now drawn at the size it is shown, in screen pixels, instead of being stretched from a smaller picture. They are drawn again a moment after you stop resizing the window or moving the size slider.

### Fixed
- Fixed an issue where choosing Screens… for an item in a service or playlist and turning some screens off still showed every screen's dot on its slide cards. The choice was saved and the live show followed it, but the slide cards weren't redrawn until you picked the service again.
- Fixed an issue where an item you removed from a playlist or service stayed on the screens while it was showing. It now leaves the screens, along with its picture or video, and nothing else jumps into its place. Audio keeps playing.
- Fixed an issue where a presentation you removed from the library stayed on the screens while it was showing.
- Fixed an issue on Windows where closing the output window closed Church Show. It now only stops presenting.

## 0.36.4 alpha — 2026-11-30
An update badge on your profile.

### New
- When an update is ready, the profile bubble shows a small arrow badge. Click the bubble: the first item opens the update. The badge goes away once it's installed or you choose Later. It never blinks, so it's fine during a service.

## 0.36.3 alpha — 2026-11-30
Updates that go in when you ask, and the Church Show icon on Windows.

### Fixed
- Fixed an issue where Install and Restart waited until you quit Church Show even though nothing was showing. An open output or stage screen with nothing on it no longer counts as live. Updates still wait while a slide, video, picture or audio is up, and still never install on their own.
- Fixed an issue on Windows where the main window showed a blank icon in its title bar and the taskbar. It now shows the Church Show logo.

## 0.36.2 alpha — 2026-11-30
A test release for Windows updates.

### Improved
- This release exists so Church Show 0.36.1 on Windows can show updating end to end: check, download, install and reopen. Nothing else changed.

## 0.36.1 alpha — 2026-11-29
Windows fixes: updates and file pickers.

### Fixed
- Fixed an issue on Windows where Set Background, Import, Open Project, Save As and Export opened their file picker on another screen or behind Church Show, so it looked like nothing happened. They now open in front of Church Show, on its screen.
- Fixed an issue on Windows where Church Show closed to install an update but the update never installed. If Church Show takes more than 30 seconds to close, the installer now closes it and carries on. Each step is written to %LOCALAPPDATA%\Church Show\Logs\update.log.

## 0.36.0 alpha — 2026-11-29
Bible trivia, rebuilt.

### New
- Video style for Bible trivia. Each question shows with a timer bar and a countdown, then the answer comes up by itself, over a slowly moving glow. Set the think time and how long the answer shows. Choose Slides instead to move through the questions yourself.
- Five trivia looks: Midnight, Game Show, Parchment, Clean Light and Kids.
- Multiple choice. On the answer slide the right choice turns green and the others fade.
- New kinds of questions: Who said it?, True or false, Which book comes next, and Bible story questions for kids.
- Add Bible Trivia… asks who it's for: Everyone, Kids or Bible study. Fine-tune… opens every option with a picture of the first question that updates as you change things.
- Right-click a trivia slide and choose Trivia Options… to change an item later, or to pick new questions.
- Your own trivia questions. Add them in Settings → Services, with up to three wrong answers for multiple choice. Each trivia item can use the built-in questions, yours, or both. They sync to your other computers.
- Optional sounds: a tick in the last three seconds and a chime with the answer.

### Improved
- Trivia text is much larger and easier to read from the back of the room.
- New trivia leaves out the last 50 questions you used, on every computer.
- The Stage display shows the answer during the question.
- In a Loop section, trivia keeps its own think and answer times instead of the loop's time per slide.

## 0.35.0 alpha — 2026-11-29
Loop settings, slide backgrounds, and safer sync.

### New
- Loop settings. Select a Loop section such as Pre-Service to set the time per slide, shuffle and the countdown from a bar above its slides. Options… sets what videos do, what happens after the last slide, where the countdown shows (including full screen for the last minute), and what happens at the start time.
- Right-click an item in a loop to show it longer or skip it.
- Set Background. Right-click a slide in a service or playlist to put a picture or video behind all of that item's slides. It works like any media: Clear Media takes it away, and the next item's background replaces it. Backgrounds sync to your other computers.

### Improved
- Bible trivia has its own dark background, so it reads over any picture.
- Sync pauses while a project is open, so a project never changes the library on your other computers.

### Fixed
- Fixed a security issue where another signed-in computer could make this one upload any of its files through a synced presentation or playlist.
- Fixed an issue where sync could delete presentations on every computer if the library folder was missing for a moment.
- Fixed an issue where a computer that updated late never got items of new kinds, such as media folders and Bibles, that were synced before it updated.
- Fixed an issue where a service section could point at the wrong part after sections were added, moved or synced.
- Fixed an issue where Auto-size text stayed ticked after you picked another text box.
- Fixed an issue where a start time like "10:30 AM" turned on the countdown switch but no countdown showed.
- Fixed an issue where Church Show kept trying the graphics card after it failed to draw.
- Fixed an issue where a loop could advance slides in a different service.

## 0.34.1 alpha — 2026-11-29
Hardware acceleration and quieter Windows updates.

### New
- Hardware acceleration. Church Show now draws its window with the graphics card: Metal on Mac, and the NVIDIA, AMD or Intel driver on Windows. Turn it off in Settings → General if the window flickers. If the graphics card can't start, Church Show uses the processor and Settings shows why.

### Improved
- Windows updates now install after you quit with only a progress bar. Restart Now opens the new version when it's done.
- Edit on a song in a service opens the song editor. Edit on verses opens their display options, and Edit on Bible trivia picks new questions. None of these add anything to Presentations.
- Song edits now show in every service that uses the song.
- Removed the ProPresenter folder and ProPresenter playlist settings.

### Fixed
- Fixed an issue where the Screens… window didn't respond to clicks.
- Fixed an issue where the checkboxes in How verses are shown didn't respond to clicks.

## 0.34.0 alpha — 2026-11-29
Bible trivia for your loops, and fixes for services.

### New
- **Bible trivia.** Right-click a Loop section such as Pre-Service and choose Add Bible Trivia. It adds ten questions, each followed by its answer: which book a verse is from, finish the verse, and which book comes next. They come from the Bible picked in Scripture and use your scripture look, and each one you add asks different questions.

### Fixed
- Fixed an issue where you couldn't edit anything in a service or playlist: Edit, Edit Slide, and the right-click menu on its slides did nothing.
- Fixed an issue where the Pre-Service picture stayed on screen under the service's first slides. It now clears as soon as a slide from another section goes up, unless that slide has its own picture or video.
- Fixed an issue where a section showed LIVE in the sidebar when you weren't presenting.

## 0.33.0 alpha — 2026-11-29
Services in sections, and your Media panel and Bibles on every computer.

### New
- **Service sections.** A service opens in the sidebar to show its parts, such as Pre-Service, Worship, Announcements, Message, Response and Post-Service. Click a part to see only its slides, or click the service to see all of it.
- **Section kinds.** Picking a Worship section opens Lyrics, a Message section opens Scripture, and an Announcements section opens Media. Right-click a section to rename it, change its kind, move it or remove it, or use Add section… under the service.
- **Things go where they belong.** With a section picked, what you add goes into it. With the whole service picked, songs go into Worship, verses into the Message, and anything else before Post-Service.
- **Loop sections.** While Pre-Service or Post-Service is on screen, its slides go round on their own every 8 seconds (right-click to change the time). Turn on Countdown to the Start to show "Service starts in 4:12" in a corner of the audience screen and on the Stage display.
- The section on screen shows LIVE in the sidebar. When the next arrow reaches the end of a section, it carries on into the next one, and the slides shown follow it.
- **Settings → Services** sets the sections new services start with, and it syncs to your other computers.
- **Media and Audio sync.** Every folder and file in the Media and Audio panels is now the same on all your computers. Add, rename or remove something on one computer, and the others match.
- **Bible sync.** A Bible you import on one computer is added on the others, and removing it removes it everywhere. The built-in KJV stays on every computer.
- Files from your other computers download in the background. Each tile shows its progress, and the Sync menu lists what's coming and how much is left.

### Improved
- Removing a file from a Media or Audio list asks first while you're signed in, because it comes off the list on all your computers. The file itself isn't deleted.
- Tiles show when a file is waiting to download, is missing, or is over 2 GB and stays on the computer that has it.
- Scripture, Stage and Remote now line up with the Present button.

### Fixed
- Fixed an issue where a picture or video added while its file was missing never showed a thumbnail after the file arrived.

## 0.32.1 alpha — 2026-11-29
Tidier services and playlists.

### Improved
- Two services can share a name. Each one keeps its own day, so "Sunday Service" on Dec 6 and Dec 13 stay separate without numbers or dates added to their names.
- Older services whose names carried a date, like "Sunday Service (2026-11-29)", are renamed to "Sunday Service" and keep that day.
- Choosing No date in New Service makes a playlist: the window says New playlist, and the start time and starting sections are hidden.
- The profile menu shows your name and email at the top.

### Fixed
- Fixed an issue where dragging an item onto a service in the sidebar sometimes added it to a different list.
- Fixed an issue where a service and a playlist with the same name could be mixed up when syncing.

## 0.32.0 alpha — 2026-11-29
Sync and your account, up front.

### New
- **Sync button** next to Show and Edit. Its icon tells you at a glance whether your library is up to date, syncing, has a problem or isn't signed in. Click it to see when it last synced, sync now, or copy a problem's message.
- **Profile bubble** at the right of the top bar: your account and computers, Manage Accounts (admins), Settings, Check for Updates, Back Up Everything, Restore from Backup, Import Bible, Keyboard Shortcuts, What's New and About, and Sign Out.
- **Windows:** the menu bar is now a Menu button at the left of the top bar, with the same menus. Tap Alt to open it from the keyboard.

### Improved
- The menus keep only what you use to build and run services. Settings, updates, backups, Import Bible and help moved to the profile bubble, and the Help menu is gone. Settings is no longer a separate top-bar button.
- The Present and Stop Presenting buttons have rounded corners.
- Syncing after an edit happens when you press Done, not after every small change.

### Fixed
- Fixed an issue where going back to an earlier version while editing left the old copy in Edit, so later changes couldn't be saved.
- Fixed an issue where a change that couldn't be saved stopped Church Show from quitting. Quitting now explains and still works; the change is kept and offered back next time.
- Fixed Past services being listed oldest first in Add to Playlist menus.
- Fixed a conflict copy of a service losing its day when another service already had its name.

## 0.31.1 alpha — 2026-11-29
Sharper pictures, and right-click that works the first time.

### Fixed
- Fixed an issue where the live preview, slide thumbnails and media thumbnails looked soft and grainy. Pictures shrunk to less than half their size are now averaged down properly, and the preview is made at exactly the size it's shown.
- Fixed an issue where right-clicking a playlist, service or presentation while another right-click menu was open only closed that menu. The new menu now opens right away.

## 0.31.0 alpha — 2026-11-29
Everything saves as you go.

### New
- **No more saving.** Church Show saves every change as you make it and syncs it to your other computers. Save, Save As, Revert, New Project and Open Project are gone, and quitting only asks when something is on a screen.
- **Earlier Versions.** Church Show keeps an earlier version of a presentation every few minutes while you change it, and before another computer's change replaces it. Choose File → Earlier Versions… (or Earlier Versions in Edit) to go back to one; what was there is kept too.
- File → New Service… (⌘N). New Presentation… is now ⇧⌘N.

### Improved
- The live preview is sharper (it was drawn small and stretched).
- The window title is just "Church Show".
- Import Bundle asks first, since it replaces your services and settings on every computer.

### Fixed
- Fixed an issue where restoring Church Show on Windows after minimizing it showed the window behind it until something changed.
- Fixed an issue where a service synced through an older Church Show lost its date and showed under Playlists. It gets its date back from its name, and fields Church Show doesn't know are now kept when it syncs.
- Fixed an issue where a service's conflict copy lost its date.
- Fixed the network message saying "this Mac" on Windows.

## 0.30.0 alpha — 2026-11-29
Services.

### New
- **Services.** Plan each service for its day: the sidebar's Services list shows what's coming up first (soonest on top), the last few past services, then your playlists with no date.
- **New Service…** asks for the day (the next two weeks to pick from), the start time and how to start: Pre-Service, Service and Post-Service sections, a copy of the last service, or empty. Every week can have the same name; the day tells them apart.
- **Sections.** A service's slides show under its section headings. New items go into the Service section. Right-click an item to move it to another section, or use Move Up and Move Down to carry it across one.
- **Copy to Next Week** (right-click a service) makes the same service seven days later.
- Services sync with your other computers like playlists, with their day, time and sections.

### Improved
- Add to Playlist menus list upcoming services first, by their day.
- The phone remote leaves section headings out of a service's items.

## 0.29.6 alpha — 2026-11-29
Big videos sync.

### Fixed
- Fixed an issue where a big video (over about 100 MB) never finished syncing on a slower connection: uploads stopped after two minutes and started over. They now get as long as they need at 2 Mbps.
- Fixed an issue where text copied with the sync message's **Copy** button had garbled quotes and accents.
- Clearer message when a transfer stops partway.

## 0.29.5 alpha — 2026-11-29
Sync problems you can copy.

### New
- When library sync has a problem, Settings → Account shows a **Copy** button next to the message, so you can paste it into an email or a chat.

### Improved
- A picture or video too big for the sync server (over 2 GB) no longer stops syncing. The presentation syncs without it, the file stays on this computer, and Settings → Account names it.
- Clearer messages when the connection to the sync server is refused along the way (for example by Cloudflare), instead of only an error number.

## 0.29.4 alpha — 2026-11-29
Rounded tabs.

### Fixed
- Fixed an issue where the selected tab (Show / Edit, Media / Scripture / Lyrics, Text / Box / Slide, verses and lines per slide) and blue buttons like Present had square corners. They're rounded now.

## 0.29.3 alpha — 2026-11-29
Updates are published on the sync server.

### Improved
- Publishing an update moved to the sync server's admin page: drop the release file on the page and every Church Show offers the update. Packaging makes the release file, which holds the Mac and Windows installers, already signed.
- Settings → Account no longer has Publish an update.

## 0.29.2 alpha — 2026-11-29
Playlists sync too.

### New
- **Library sync** now includes playlists. Their presentations, pictures and videos, Bible verses and songs open on every computer.
- Two playlists can't share a name. If a playlist arriving from another computer has the same name as one here that hasn't synced yet, the one here gets a number ("Sunday 2").
- If a playlist changed on two computers before they synced, Church Show keeps both, like it does for songs and presentations.

### Known issues
- Which screens a playlist item goes to is saved per computer, so it may need setting again on another computer.
- Videos over 100 MB can't be sent through the server yet.

## 0.29.1 alpha — 2026-11-29
Presentations sync too.

### New
- **Library sync** now includes presentations, with their pictures and videos. A computer that doesn't have a picture yet downloads it into its library.
- If a presentation changed on two computers before they synced, Church Show keeps both, like it does for songs.
- Removing a presentation on one computer removes it from the others. The file stays in its folder, like Remove always does.

### Known issues
- Videos over 100 MB can't be sent through the server yet, so a presentation that uses one doesn't sync.

## 0.29.0 alpha — 2026-11-29
Songs sync between your computers.

### New
- **Library sync:** sign in on each computer (Settings → Account) and your songs stay the same on all of them. New songs, edits and deletes reach the others within about 30 seconds.
- If a song changed on two computers before they synced, Church Show keeps both: the other computer's version, plus yours as a copy named "(conflict, <computer name>)".
- Settings → Account shows when your songs last synced, with a **Sync Now** button.

### Improved
- Includes the shorter changelog from 0.28.4.

## 0.28.4 alpha — 2026-11-29
A shorter changelog.

### Improved
- Settings → About shows the newest release open and the others closed; click a release to open it, or **Show all releases** to see every one.

## 0.28.3 alpha — 2026-11-29
The first update installed from inside Church Show.

### Improved
- This release exists so Church Show 0.28.2 can show updating end to end: check, download, install, reopen.

## 0.28.2 alpha — 2026-11-29
Updates install.

### Fixed
- Fixed an issue where an update downloaded but didn't install when Church Show quit, so it reopened as the old version. Church Show 0.28.0 and 0.28.1 have this problem; install 0.28.2 by hand once, and updates work from then on.
- Fixed an issue where the update window's release notes ran into its buttons.
- Fixed an issue where an NDI output that's always running made Church Show think something was on a screen, so updates waited for quit even with nothing showing.

## 0.28.1 alpha — 2026-11-29
Publish updates from Church Show, and copy and paste.

### New
- **Publish an update** in Settings → Account (admins). Choose the disk image or Windows installer, check the version and what's new, and click **Publish**. It's signed with this computer's release key and sent with your sign-in; no password or Terminal needed.

### Fixed
- Fixed an issue where Copy, Paste, Cut, Select All, Undo and Redo did nothing in Church Show's text fields, from the Edit menu or with ⌘C, ⌘V and the other shortcuts.

## 0.28.0 alpha — 2026-11-28
One app, and updates from inside Church Show.

### New
- **One Church Show.** The native workspace is now Church Show's workspace, on Mac and Windows. The separate Church Show Native Test app is no longer needed; you can delete it.
- **Check for Updates.** Church Show looks for a new version when it opens and once a day, and shows what's new. You can also choose **Church Show → Check for Updates…** or the button in **Settings → About** at any time.
- **Updates never interrupt a service.** While anything is on a screen, Church Show doesn't pop up about an update; an **Update** button appears in the top bar instead. Choose **Install When I Quit** and the update downloads now and goes in when you next quit. When nothing is showing, **Install and Restart** installs it right away.
- **Cancel Download** and **Hide** while an update downloads, **Try Again** if something goes wrong, and **Skip This Version** to stop being offered one version.
- **Settings → General → Check for updates automatically** turns the daily check off.

### Improved
- Updates are signed. Church Show installs an update only if its signature, size and contents match what was published, so a changed download is never installed.
- An interrupted or cancelled download picks up where it stopped.
- Presentation clickers and arrow keys keep working while the update window is open.
- The changelog in Settings → About starts with the releases.

## 0.27.1 alpha — 2026-11-15
Church Show Native Test: its menus.

### Bug fixes
- **The menu bar is back** in Church Show Native Test (the native window had replaced it with an empty one), and every menu item works there: About, Settings, Import, Export, Find, the Edit and View items, and the rest.
- **Help → Keyboard Shortcuts** shows the list of shortcuts in the Native Test app too.
- **Settings → About** shows the version and the full changelog in the Native Test app (it showed only the name).

## 0.27.0 alpha — 2026-11-15
A test build of the new native workspace.

### Main features
- **Church Show Native Test** is a second app you can install next to Church Show. It is the same program with a new workspace window drawn natively instead of in a web view. It's meant to look and work exactly like the regular one. It uses the same library, playlists, presentations, settings and projects.
- Use one app or the other, not both at once: they share the same files.
- Known differences from the regular workspace: dropdowns aren't grouped (Themes / Presentations), search results don't highlight the matching words, verse text can't be selected for copying, there are no tooltips, Tab doesn't move between buttons, and the text size while typing in an Auto-size box is estimated. Changing a slide's transition when that presentation has unsaved recovered edits asks you to review them in Edit first.
- The regular Church Show app works as before.

## 0.26.0 alpha — 2026-11-15
Scan to open the phone remote.

### Main features
- **QR code for the phone remote**: Remote now shows a QR code. Scan it with the phone's camera to open the remote straight away, with the PIN already filled in. The PIN goes along only in the part of the link that stays on the phone, and the remote page removes it from the address bar once it has been saved.

## 0.25.3 alpha — 2026-11-15
Finding out why Church Show asks to save when nothing changed.

### Bug fixes
- **When Church Show thinks the project changed**, it now writes what it thinks changed to its log (Help → Show Log Files), for example "library op_playlists" or a presentation's file. This is to track down the save question that comes up even when nothing was changed; the fix follows once the log shows the cause.

## 0.25.2 alpha — 2026-11-15
Every screen changes at the same moment.

### Bug fixes
- **Screens stay in step**: when you change slides with more than one screen (or an NDI stream), every screen now gets its new picture in the same moment and runs the transition on the same clock. Before, the other screens were drawn separately and at a slower pace, so they could change a little after Main, more so on big displays.

## 0.25.1 alpha — 2026-11-15
Save As works when a presentation is missing.

### Bug fixes
- **Save and Save As no longer stop** when a playlist item, a screen's look or the Bible verse look points at a presentation that isn't on this computer (deleted, renamed, or made on another computer). The project saves, keeps pointing at it, and says once that it can't be found right now. Opening that project works too.
- The Show / Edit switch and other button rows have rounder buttons that match the box around them.

## 0.25.0 alpha — 2026-11-15
Find Church Show computers on another network.

### Main features
- **Add a computer by address** (Settings → Network → Computers on another network): for a Church Show computer on another VLAN or subnet, which broadcasts can't reach. Type its IP address; both computers then see each other (sharing on both, UDP port 47810 allowed through any firewall between them). Each address shows Connected once it answers.

## 0.24.0 alpha — 2026-11-15
Choose how each slide comes in.

### Main features
- **Transitions in each slide's footer**: under every slide of a Church Show presentation, pick **Cut**, **Dissolve**, **Fade Through** (the old words fade away before the new ones come in, so they never overlap) or **Soft Wipe** (a soft edge sweeps left to right), and how long it takes (0.25–2 s).
- Every screen, including NDI, uses the slide's transition. The video underneath keeps playing.

### Bug fixes
- A dissolve no longer dims words that are the same on both slides.
- The second screen and stream show the transition when switching presentations, after a clear, and when a slide comes back after a clear.
- Panel sizes: an old retry can't overwrite newer sizes.

## 0.23.1 alpha — 2026-11-15
Panel sizes stay put.

### Bug fixes
- **Panel sizes are kept for this computer** in the library and saved as soon as you drag. Opening a project no longer puts back the sizes stored in it.

## 0.23.0 alpha — 2026-11-15
A library on this computer, with songs.

### Main features
- **Library**: Church Show keeps its own SQLite library in the app data folder. Imported pictures, videos and audio are copied in once (by content) and keep working wherever the originals were. See docs/LIBRARY.md.
- **Lyrics** tab next to Media and Scripture: your songs, searchable by title, author or any words. New (type or paste), Import (.txt, e.g. SongSelect) or drop .txt files. Edit or delete with the song editor.
- **Song order** ("V1 C V2 C B C"): sections are copied in each time they're named. Naming a section again in the words ("Chorus" on its own line) repeats it there too.
- **Songs work like everything else**: Show, Add to Playlist / Presentation / New…, drag onto playlists, presentations and slides, right-click, Edit Slide from a playlist. A Display button sets the style and lines per slide.
- **Duplicate Slide** and **Delete Slide** when right-clicking one slide of a presentation.

### Changes
- Settings → Media now shows the library (and Show in Finder) instead of a media folder; older projects still find files in the old media folder.

### Bug fixes
- Importing a big video no longer holds up the library, and the copy is filed under the fingerprint of exactly the bytes copied.
- A failed upload no longer leaves its temporary copy behind.
- Settings shows the right presentations folder again.

## 0.22.3 alpha — 2026-11-15
Bible references complete in the box, and search results stay put.

### Bug fixes
- **Completes in the box**: typing a book (in the Bible panel or the Scripture window) fills in the rest right in the box ("Joh" → "John "), highlighted. Keep typing to replace it; Tab or → takes it; Escape removes it. No more pop-up list.
- **Clicking a search result picks it** instead of narrowing the list to that one verse. Shift-click picks a range, ⌘-click adds or removes one; Show, Playlist, Presentation, right-click and dragging use the picked verses (none picked = all of them). Right-click → Select All.

## 0.22.2 alpha — 2026-11-15
The Edit button works for playlists.

### Bug fixes
- **Edit above the slides now works with a playlist open**: click a slide, then Edit, and its presentation opens on that slide (it was greyed out; only the Edit tab, ⌘E and right-click → Edit Slide worked).

## 0.22.1 alpha — 2026-11-15
No more "save changes?" when nothing changed.

### Bug fixes
- **Only real changes ask to save**: opening a media folder, resizing panels, changing Scripture window choices (verses per slide, version…) and the volume no longer mark the project as changed. They're still saved with the project when you save.
- Projects that were saved in an earlier version stay unchanged after updating.

## 0.22.0 alpha — 2026-11-15
Drag Bible verses into presentations.

### Main features
- **Drag verses onto a presentation**: drop picked verses from the Bible panel on a presentation in the list (added at the end), or on one of its slides (added right after that slide). Dropping on a playlist still adds them to the playlist.

## 0.21.1 alpha — 2026-11-15
One menu for adding verses.

### Bug fixes
- **Right-click verses** (Bible panel or Scripture window) now lists every playlist and every presentation in one menu, with **New Playlist…** and **New Presentation…** to make one from the verses.
- The Presentation buttons also offer **New Presentation…**.

## 0.21.0 alpha — 2026-11-15
Pick Bible verses the way you'd pick files.

### Main features
- **Pick several verses** in the Bible panel: press and drag across them, Shift-click for a range, or ⌘-click (Ctrl on Windows) to add or remove single verses, even ones apart (John 3:14-16, 18). ⌘-drag adds a range. Right-click → Select Whole Chapter.
- Drag picked verses onto a playlist, or right-click them, as before.

## 0.20.0 alpha — 2026-11-15
Right-click Bible verses to add them anywhere.

### Main features
- **Right-click selected verses** in the Bible panel or the Scripture window: Add to Playlist… and Add to Presentation… (plus Show Now).

## 0.19.0 alpha — 2026-11-15
Edit slides from a playlist, and add Bible verses to presentations.

### Main features
- **Edit slides in playlists**: with a playlist open, Edit (or right-click a slide → Edit Slide) opens that slide's presentation on that slide. Bible verses in a playlist can be turned into a presentation to edit, and ProPresenter files are imported first; the playlist then uses the editable copy.
- **Add verses to a presentation**: a Presentation button in the Bible panel and Add to presentation… in the Scripture window put the selected verses into a presentation as their own slides: after the slide open in Edit, or at the end of the presentation you pick. They keep the look they had in the preview.
- From a presentation's slides, Edit now opens on the slide you clicked.

### Bug fixes
- Playlists refresh when a presentation in them changes, and a live playlist stays on the same slide.
- Adding slides before the slide on screen no longer changes what's on screen.

## 0.18.0 alpha — 2026-11-14
Small project files: pictures and videos are linked, not copied in.

### Main features
- **Linked projects**: Save keeps presentations, playlists and settings inside the .finn and links to pictures, videos and audio where they are, like PowerPoint. A 150 MB project becomes about 10 KB.
- **Pictures and videos in the right place**: they live in the media folder (Documents/Church Show Library/Media, or the one you chose), not a hidden working folder. Files left in the old hidden folder are moved there the next time the project is saved.
- **Finds moved files**: on another computer, or after moving things, Church Show looks next to the project and in the media and presentations folders. Anything it can't find is listed with **Locate Folder…**.
- **File → Export Bundle…**: one self-contained .zip with everything inside, for another computer or a full backup.
- **File → Import Bundle…**: opens a bundle as a new project and puts its pictures and videos in the media folder.

### Changes
- Older all-in-one .finn files still open; their pictures and videos are put in the media folder, and the next Save makes the small linked kind. (Earlier versions of Church Show can't open linked projects.)

### Windows packages
- Windows x64 MSI and EXE installers, plus the portable EXE/ZIP. Both installers use one per-user Windows Installer product, with Start menu and desktop shortcuts and an Uninstall Church Show shortcut. Projects, media and settings are retained during uninstall.
- Setup.exe includes Microsoft's WebView2 runtime bootstrapper and installs the runtime if needed. The MSI reports a clear prerequisite message when the runtime is missing. Enabled NDI output still requires the separately installed NDI runtime.
- Build-time checks extract and compare every installed file, verify the EXE's embedded MSI, and check upgrade/uninstall metadata. Installation and uninstallation still need a test on a real Windows PC.

## 0.17.2 alpha — 2026-11-14
Dock Quit and logging out ask about unsaved changes too.

### Bug fixes
- **Quit asks first, from anywhere on macOS**: Dock → Quit, Quit in the app switcher, logging out, restarting and shutting down now bring Church Show to the front and ask the same question as ⌘Q (Save Project · Quit Without Saving · Cancel). Cancel keeps Church Show open and stops the logout or shutdown. Force Quit still quits right away.

## 0.17.1 alpha — 2026-11-14
Quitting asks about unsaved changes.

### Bug fixes
- **Quit asks first**: closing the window, ⌘Q / Quit, Ctrl+Q and Alt+F4 on Windows, and Q on an output screen ask "Save changes to this project?" (Save Project · Quit Without Saving · Cancel) when the project has changes. Nothing quits if the save fails or is cancelled.
- **Presenting**: quitting while the screens, stage display or audio are on asks first, even with nothing to save.
- If the workspace page doesn't answer, quitting again still quits (the working copy is kept).
- Dock → Quit and logging out don't ask yet.

## 0.17.0 alpha — 2026-11-14
Projects tell you what won't travel, and Remove gets out of the way.

### Main features
- **Save check**: before a project is saved, Church Show checks everything it packs. Files it can't find, files that are only in the cloud and ProPresenter playlists are listed together (instead of one at a time). Screen choices that stay on this computer and fonts this computer doesn't have are shown once before saving.
- **Missing fonts**: a project now remembers which fonts it uses. Opening it on a computer without some of them says which ones.

### Changes
- **Remove right away, with Undo**: right-click → Remove no longer asks first (the file is never deleted). "Removed … · Undo" brings it back, also for several at once.

## 0.16.0 alpha — 2026-11-13
Looks for every screen at once, and screens for scripture.

### Main features
- **Looks** (Settings → Screens → Looks): a named set of how every screen shows something, for example "Scripture" = full screen with no background on the projectors and a lower third on the live stream. Pick a look under Screens… on a presentation, a playlist item or scripture; screens a look doesn't change keep their usual look.
- **Screens for scripture**: a Screens button next to Show (and Show now in the Scripture window) chooses which screens Bible verses go to, and their look. It's remembered.
- **Words or Reference boxes**: in the editor, mark a template's text box as the one for the words or for the Bible reference ("As a template"), instead of letting Church Show guess.

### Bug fixes
- Clear all and Black now reach every screen, including one still showing an earlier presentation, and Main's held picture.
- Playlist items keep their own screens when an item can't be opened, or when the playlist is edited while it's live.
- A picture or video item in a playlist goes to its own screens, not the previous item's.
- A lower-third template no longer shows an empty bar on slides without words, or an empty reference box on songs.

## 0.15.0 alpha — 2026-11-13
Right-click pictures and text boxes in the editor.

### Main features
- **Right-click menu** on a picture or text box (on the slide or in Objects): Cut, Copy, Paste, Duplicate, Bring to Front, Send to Back, Replace Picture… and Delete. Right-click an empty part of the slide to Paste or add a text box or picture.
- **Copy and paste between slides and presentations** (⌘C / ⌘X / ⌘V, or Ctrl on Windows). Pasting into a presentation of a different size keeps the box in the same spot.
- **Delete key** deletes the selected picture or text box (it asks first). Typing in a text box is never affected.

### Changes
- **Apply to all slides leaves pictures alone**: pictures on this slide aren't copied, and pictures on other slides stay as they are.

## 0.14.0 alpha — 2026-11-13
OpenPresenter is now **Church Show**.

### Main features
- **New name**: the app, windows, menus, About, phone remote, stage display and NDI sources (e.g. "Church Show Live Stream") are now Church Show. Re-pick the NDI source once in vMix/OBS.
- **Folders move over by themselves**: on first start, the settings folder and Documents/OpenPresenter Library are renamed to Church Show (nothing copied or deleted), and saved settings, playlists and presentation links point at the new folders.

### Bug fixes
- Presentation files can no longer slip code into the page through a group color.
- Apply to all keeps the words of text boxes that have a picture behind them.
- Slides with a broken size no longer make huge images; thumbnails are capped.
- Added pictures follow the "copy media" setting.
- A recreated NDI screen gets the current picture right away; NDI on standby no longer draws video at full size.
- The phone remote server handles at most 48 requests at once; the list of other computers forgets ones that went quiet.
- Projects: a failed open no longer deletes the project it just opened; each presentation has its own recovery record, so one can't overwrite another; damaged project files are rejected instead of crashing; media is only reused when the files really match; changed pictures inside presentations mark the project unsaved.

## 0.13.0 alpha — 2026-11-13
Pictures on slides, and a simpler edit screen.

### Main features
- **Add bar in the editor**: **Text box** and **Picture** buttons sit above the slide.
- **Pictures on slides**: choose a picture and it's placed in the middle of the slide, keeping its shape. Move and resize it like a text box; set it to Fit, Fill or Stretch; Replace… or Remove it. Pictures are saved with the project.
- **Bring to front / Send to back** for pictures and text boxes, so a picture can sit behind the words.
- **Apply to all slides** copies pictures too, without turning other slides' text boxes into pictures.

### Changes
- The edit screen no longer has a Save Project button. File → Save (⌘S) still saves the project.

## 0.12.1 alpha — 2026-11-13

### Improvements
- Right-click a presentation in the library or an OpenPresenter playlist and choose **Export Presentation…**. It uses the same `.bcog` export dialog as File → Export Presentation and exports the clicked presentation, even when a different presentation is selected or being edited. Media and Scripture playlist items keep their existing menus.

## 0.12.0 alpha — 2026-11-13
One saving workflow for the whole project.

### Main features
- **Save Project**: File → Save, Save As and the editor's Save Project button all save the whole `.finn` project. Presentation edits stay in the working project as you move between presentations; no separate Save Presentation step.
- **Export Presentation…**: creates a standalone `.bcog` copy without switching the active project or adding another presentation to the library.
- **New Project**: starts an empty workspace. New/Open ask once whether to save, discard changes or cancel. Cancelled or failed saves keep the current project open.
- **Crash recovery**: acknowledged slide edits are journaled locally and recovered on restart. If the source changed elsewhere, recovery preserves it and restores a separate recovered presentation. The last explicitly saved `.finn` stays unchanged until Save.
- A few source-only Easter eggs credit developer Raymond Fischer.

## 0.11.0 alpha — 2026-11-13
Whole-project files and editing text directly on the slide.

### Main features
- **.finn projects**: File → Save writes the current whole-project archive; Save As… creates a new file and makes it current. First-time Save opens Save As. Open Project… restores the workspace from a .finn file. Repeated saves replace the current file rather than creating numbered copies.
- **.bcog presentations stay separate**: individual presentations remain drag-and-drop .bcog files. Projects include their presentations, playlists, linked images/video/audio, themes, media folders, imported Bibles, screen assignments and layout. Network identity and remote PINs remain local to the computer.
- **NDI standby**: enabled NDI outputs are created at startup with blank/transparent frames and a regular standby heartbeat, so receivers can discover them before Present. Slides only leave the app while Present is on.
- **Optional text-box Fill**: a transparent box stays transparent until Fill is enabled or its color swatch is changed. Fill applies only to that box; slide fill remains separate in the Slide tab.
- **On-slide text editing**: double-click a text box and type directly on the canvas. Click outside or press Escape to finish. The separate bottom text-entry area is removed. Positioning/resizing and text styling controls remain available.

### Bug fixes
- macOS project file dialogs use native AppKit panels on the UI thread.
- Project saves flush debounced text and notes and wait for pending edits before writing the archive. The editor's Save Presentation button continues to save its .bcog file.
- Failed project saves leave the previous .finn intact; opening validates the archive before switching workspaces.

## 0.10.2 alpha — 2026-11-13

### Bug fixes
- **NDI**: screens no longer show slides while you aren't presenting; they send an empty frame until you press Present, and go empty again when you stop.

## 0.10.1 alpha — 2026-11-13
Fixes for the Windows build.

### Bug fixes
- **Windows**: the app closed right away on start, because the menu shortcuts used the Mac ⌘ key. Windows menus now use Ctrl, and "Show in Finder" reads "Show in Explorer".
- **Windows**: if the Microsoft Edge WebView2 Runtime is missing, the app now says so and offers the download page, instead of running with no window.

## 0.10.0 alpha — 2026-11-13
A first Windows build (x64), made once for testing on a Windows PC.

### Main features
- **Windows (64-bit Intel/AMD)**: OpenPresenter.exe runs from a folder, no installer. Settings are in %APPDATA%\OpenPresenter and logs in %LOCALAPPDATA%\OpenPresenter\Logs.
  - **Video**: plays with sound through Windows' own Media Foundation, with thumbnails for videos.
  - **NDI**: works when NDI Tools or the NDI Runtime is installed.
  - **Mobile app announcement**: needs Apple's Bonjour.
  - **Using it**: Windows file and folder pickers, Show in Explorer, Ctrl-click to pick several, and "Ctrl+" in shortcut hints. Double-clicking a .bcog file opens it in the workspace.
- Not yet tested on a real Windows PC; built from the Mac.

### Bug fixes
- Mac-only pieces (file pickers, Finder, settings folders, NDI search, Bonjour) now go through one place, so each works on both systems.

## 0.9.0 alpha — 2026-11-13
Drawing uses all your Mac's cores.

### Main features
- **Multi-core drawing**: scaling video and pictures onto screens and crossfades are split into bands and drawn on up to 8 cores at once. A 1080p video frame with a crossfade takes about 1.2 ms instead of 8.5 ms (about 7× faster), so more screens, higher resolutions and transitions stay smooth. Small pictures (like thumbnails) still use one core, where that's faster. The result is pixel-for-pixel identical (checked by a test).
- Set `OPENPRESENTER_DRAW_THREADS=1` to draw on one core when troubleshooting.

## 0.8.1 alpha — 2026-11-13
Less CPU and memory, and LIVE only while presenting.

### Bug fixes
- LIVE badges and the preview's LIVE tag showed for an NDI screen that kept streaming after presenting stopped. Nothing says LIVE unless you're presenting.
- Screens that aren't open were redrawn for every video frame just to feed their small preview; they now update a few times a second.
- Unchanged pictures were copied, converted for NDI and shrunk for the preview again on every frame; they're skipped now. Main's last picture is shared instead of copied.
- When not presenting, Main is drawn at 1280×720 for the 640-pixel preview instead of 1920×1080. Preview images are compressed faster.
- The picture cache kept every image at full size forever. It now drops the least recently used pictures past 384 MB, and stores pictures larger than 4K at 4K.
- Slide thumbnails no longer pile up while editing (old versions are dropped), and the thumbnail cache is capped.
- Code tidy-ups from the Rust linter.

## 0.8.0 alpha — 2026-11-13
Live Scripture search, monitor discovery refresh, and a computer-by-computer network browser.

### Main features
- Scripture references resolve as you type in the lower panel, including multiple passages such as `John 3:16; Genesis 1:1`. Show, drag and Playlist use the combined passage.
- Both Scripture inputs suggest matching books, abbreviated references, chapters and verses. Use the arrows and Enter/Tab, or click a suggestion. Completing a later reference preserves earlier passages. Enter resolves results; Show remains explicit.
- Connected monitors refresh once a second and are numbered with their names and resolutions. Screens settings update while open and retain disconnected display assignments.
- The library shows an expandable local computer. Expanding a network computer collapses the local lists and other computers; it shows that computer’s playlists and presentation names. Older peers still expose playlists and need this update to expose presentations.

### Bug fixes
- Scripture requests discard late responses so an older query cannot replace newer results.

## 0.7.2 alpha — 2026-11-13
- Removed the redundant “Send to” selector from the slide toolbar. Slide clicks and Scripture Show actions use the existing presentation/playlist screen assignments. The preview screen selector remains available for monitoring outputs.

## 0.7.1 alpha — 2026-11-13
- Simplified the preview status: an idle screen shows only “Nothing showing.” Removed the instructional text and screen-settings explanation beneath it; active slides still show their slide number.

## 0.7.0 alpha — 2026-11-13
Media folders and imports into the selected folder.

### Main features
- Create named media folders with the folder-plus button beside Media/Scripture. Right-click a folder to rename it or import directly into it.
- Import and Finder/browser drops add pictures and videos to the selected folder. The selection and empty folders survive app restarts.
- Existing “Imported here” media is preserved in a folder named Media. Existing ProPresenter media folders accept new app-owned media links without changing the ProPresenter source.

### Bug fixes
- Local media and audio now appear even when no ProPresenter Show folder is installed.
- Removing a media link affects only its folder; files and other folders’ links stay intact. Concurrent imports serialize folder updates and save them with an atomic rename.

## 0.6.0 alpha — 2026-11-13
Colored screen pickers and adjustable workspace panels.

### Main features
- **Screen colors in the preview selector**: Main, display, and NDI screens show their assigned routing color in the selected control and dropdown. Slide destinations use those colors too.
- **Resizable panels**: drag the dividers to adjust the library, slide area, preview, and bottom media/audio panels. Show and Edit keep separate layouts. Keyboard arrows adjust focused dividers; double-click a divider or choose View → Reset Panel Sizes to restore defaults.

### Bug fixes
- LIVE badges no longer disappear when a presentation name is truncated. They stay beside the name and also appear beside the slide-area title, with the active screen names in their tooltip.
- The preview's LIVE/PREVIEW status now describes the selected screen, including an output that could not start. Narrow preview panels scroll instead of clipping their controls.

## 0.5.0 alpha — 2026-11-13
A softer glass look throughout OpenPresenter.

### Main features
- **Glass workspace**: translucent blue-gray panels, gentle highlights, rounded controls, and subtle depth while keeping the existing layout and blue identity. Present, live screens, and multi-selection retain their distinct states.
- **Polished dialogs**: removal confirmations and other prompts use a frosted card, an action icon, clearer heading and detail text, and consistent Cancel and action buttons. Settings, Scripture, themes, context menus, and popovers use the same surfaces.
- **Matching companion pages**: the phone remote, PIN screen, and standalone editor use the updated style.
- **Accessibility**: reduced motion and increased contrast or reduced transparency preferences are respected. Slide content and audience output are unchanged by the interface styling.

## 0.4.0 alpha — 2026-11-13
Pick several things at once, like in Finder.

### Main features
- **Pick several at once**: hold ⌘ and click to add or drop one, or hold Shift and click to pick everything in between. This works for presentations, playlists, slides (in Show and Edit), media and audio. Picking never sends anything to the screen; a plain click works as before.
- **Act on everything picked**: right-click or drag to use the whole group.
  - **Presentations**: Screens, Apply Theme, Add to Playlist and Remove for all of them. Drag them onto a playlist.
  - **Slides**: Duplicate or Delete them. Drop a picture on one to make it the background of all of them.
  - **Playlist items**: Remove them from the playlist.
  - **Media and audio**: Add them to a playlist (or drag them onto one) and Remove them from the list.
  - **Playlists**: Delete them.

## 0.3.3 alpha — 2026-11-13
Clearer switches.

### Bug fixes
- Switching between Media and Scripture (and other two-way switches like Align, Bold/Italic and Verses per slide) only made the text a little whiter. The chosen side is now filled in blue, so a click clearly shows.

## 0.3.2 alpha — 2026-11-13
Much lower CPU use with NDI.

### Bug fixes
- NDI screens re-sent the same still picture 30 times a second, using about a fifth of a processor core while nothing changed. A still picture is now re-sent twice a second, and new pictures, transitions and video still go out at full speed. Idle CPU use went from about 22% to under 3%.

## 0.3.1 alpha — 2026-11-13
New logo design.

### Bug fixes
- The logo is now a projector screen on a tripod with a cross, a play button and a hill, in the app's blue on near-black. It's used for the app icon, the .bcog file icon and the logo in the app's top-left corner.
- Quitting the app left its "visible to the mobile app" announcement running, so the mobile app could see old copies of this computer. The announcement now ends when the app quits, and leftovers are cleared at start.

## 0.3.0 alpha — 2026-11-13
New logo, and .bcog files that look like they belong to OpenPresenter.

### Main features
- **New logo**: a blue screen on a near-black tile, matching the app's look. The logo in the app's top-left corner matches it.
- **.bcog file icons**: OpenPresenter presentations show the logo on a dark page labelled BCOG in Finder.
- **Open from Finder**: double-click a .bcog file (or drop it on the Dock icon) to open it in OpenPresenter.

### Bug fixes
- Themes are removed instead of moved to the Trash, the same as presentations.
- Remove is simpler: right-click → Remove. To bring something back, drag it in or use File → Import Presentation.

## 0.2.1 alpha — 2026-11-13
Presentations are removed, not deleted.

### Bug fixes
- Delete moved presentation files to the Trash. It's now **Remove from OpenPresenter**: the presentation leaves the app's list, and its file stays where it is.
- Removed presentations can be added back: right-click a presentation → Add Back a Removed Presentation…, File → Add Back Removed Presentation…, or Import the file again (no copy is made).

## 0.2.0 alpha — 2026-11-13
A new look across the whole app.

### Main features
- **New look**: OpenPresenter has its own style now: a flat, near-black design with one bright blue accent, the Noto Sans font and solid Material icons. It covers the workspace, Edit mode, Settings, Scripture, dialogs, menus and the phone remote.
- **Picture-first cards**: slides, media and themes show as pictures with their names underneath. The selected presentation is filled in blue.

### Bug fixes
- Clicking a slide made two slides look selected: the next slide also got a blue outline. Now only the slide that's showing is outlined; the NEXT box under the preview still shows what's coming.

## 0.1.2 alpha — 2026-11-13
Bug-fix release.

### Bug fixes
- NDI still showed as "not installed" in the installed app: macOS blocked the app from loading the NDI runtime because it's signed by another developer. The app is now allowed to load it.
- If NDI is installed but can't be loaded, Settings now says why, instead of asking you to install NDI Tools again.

## 0.1.1 alpha — 2026-11-13
Bug-fix release.

### Bug fixes
- NDI Tools weren't detected after installing them, so NDI screens couldn't be used. OpenPresenter now finds the NDI runtime inside the NDI Tools apps (Scan Converter, Video Monitor and the others).

## 0.1.0 alpha — 2026-11-13
First release: the workspace, .bcog presentations, scripture, themes, and multiple screens with NDI.

### Main features
- **Workspace**: one window with Playlists, Presentations and Network on the left, the Slides area in the middle, the preview with a Present button top right, and Media / Scripture and Audio along the bottom.
- **OpenPresenter presentations (.bcog)**: OpenPresenter's own file format. ProPresenter .pro files are converted when you drag them in from Finder, click Import, or use File → Import. ProPresenter files are never changed.
- **Presentations folder**: choose where presentations are kept, on this Mac or in a cloud folder. Media can be copied into a media folder of your choosing.
- **Slide editing**: edit text, fonts, colors, sizes, positions, backgrounds and pictures on any slide; Apply to All; auto-size text to fill the box; add and remove text boxes and slides.
- **Themes**: seven built-in looks, including Lower Third, Top Third and Center Card. Save any slide as a theme, apply a theme to a whole presentation, or start a new presentation from one.
- **Scripture**: King James Version built in, and import your own Bibles (JSON, Zefania, OSIS, OpenSong or Beblia; zipped or gzipped). Look up several references at once with `;`, search for words, copy the text, and choose how verses appear: verse numbers, verses per slide, reference line and version.
- **Playlists**: playlists look just like presentations. Drag presentations, pictures, videos and verses into them, and drag pictures between presentations in the left list to make a new presentation.
- **Media and audio**: drag-and-drop media and audio bins, pictures behind slide text, video playback, and volume.
- **Screens**: add display and NDI screens with names and colors. Choose which screens each presentation or playlist item goes to (shown as colored dots). Different screens can show different presentations at once. Each screen can have its own template and its own switches for text, backgrounds and pictures. Main can run as a window for testing.
- **Preview**: pick any screen to watch and control. The Slide, Media, Audio and Black buttons light up when they're on, and each one turns off and on again.
- **LIVE markers**: every presentation that is on a screen shows LIVE while you're presenting.
- **NDI**: send any screen to live-stream software over NDI, with a transparent background for lower thirds. A button installs NDI Tools.
- **Network**: other OpenPresenter computers on the network show up (turn this on or off with a right-click). Browse and play another computer's playlists, use a phone remote and stage display with a PIN, and be found by the mobile app over Bonjour.
- **Settings and menus**: settings for General, Screens, Audio, Network and Media, a full menu bar, keyboard shortcuts, and this About page with the changelog.
- **macOS package**: a self-contained app and DMG for Apple silicon Macs, macOS 12 or later.

### Bug fixes
- The Slide and Media buttons can now turn things back on after they've been turned off, including after Clear all, and on other screens too.
- LIVE showed only one presentation, and kept showing after presenting stopped.
- Screens set to their own slides ignored presentations routed to them, and other screens kept their pictures only until the next change.
- Present showed nothing because the output window opened behind the workspace.
- New Playlist and other prompts did nothing; they're now in-app dialogs.
- The app crashed when the window lost focus after closing.
- Auto-size text grew past the edge of its box.
- Thumbnails stayed out of date after edits.
- Scripture references and word searches picked the wrong verses ("love" matched "beloved").
- Media import was slow to respond.
- Deleting a presentation now moves it to the Trash reliably.
