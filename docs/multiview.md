# Screen multiview (0.57.0)

Multiview shows every screen at once. It extends the screen menu in the live area (`native/live.rs`), which
already has a small picture of each screen.

## Where it opens
- A window of its own since 0.84.0 (a sheet over the workspace before that), so it can sit on a second monitor while
  the workspace is used. It opens where it was last closed, if that display is still connected.
- Opened from Multiview in the screen menu and from a Multiview button in the top bar.
- Clicking Multiview again brings the window to the front. Closing it, with the title bar or Escape, closes only
  Multiview. Closing the main window quits Church Show and closes it too.
- The arrow keys, Space and Page Up/Down still run the show from this window.

## Which screens
- Main, every enabled screen (displays, windows and NDI), and the Stage screen.
- Screens that are turned off are left out.

## Each tile
- The live picture.
- The screen's name and color dot.
- Its lane: "Shows Main" or the lane's name.
- What's on it now: the item and slide.
- A status chip: Live, Not presenting, Disconnected or No NDI. It uses the same screen check as Ready to present
  (`readiness::screen_problems`).

## What you can do
- Show Main and Clear, the same buttons as the screen menu. There are no other controls, so the window can't change anything by accident.
- Click a tile to make it big, with details: display, resolution, template, Live stream on or off. Escape goes back
  to the grid; Escape again closes Multiview.

## Layout
- An automatic grid with a size slider.
- Drag a tile to reorder. The order is remembered on this computer (`native_pref`). No named layouts yet.

## Refresh
- Pictures update every half second, the same as the screen menu, and only while Multiview is open.
