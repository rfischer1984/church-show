# Projects and presentations

A **`.finn` project** saves the whole Church Show workspace. A **`.bcog`
presentation** is one presentation that you can import or drag into a playlist.
Saving a project does not rename its presentations or convert them to `.finn`.

- **File → Save** (⌘S on Mac, Ctrl+S on Windows) updates the current `.finn` file.
  The first Save asks for its name and location.
- **File → Save As…** (⇧⌘S / Ctrl+Shift+S) creates a new `.finn` file and makes it
  current. The previous project file is kept. Choose an unused filename.
- **File → Open Project…** (⌘O / Ctrl+O) restores a saved workspace.
- **File → New Project** starts an empty project.
- The editor's **Save Project** button does exactly the same thing as File → Save.
- Presentation edits stay inside the working project. There is no separate
  presentation-saving step.
- **File → Export Presentation…**, or right-click a presentation in the library
  or a playlist and choose **Export Presentation…**, makes a standalone `.bcog` copy for sharing or
  importing into another project. It does not add a duplicate to this library or
  change the current project file.
- New/Open offer **Save Project**, **Discard Changes**, and **Cancel** when needed.

Slide edits are journaled locally after the app receives them, so interrupted work
can be recovered when you reopen Church Show. Local working files, playlists,
and settings also survive restarts. Recovery does not overwrite your last saved
`.finn`; use Save to update it. Recovery preserves files changed by another app,
restoring a separate recovered presentation only when necessary.

A **`.finn` project** keeps its presentations, themes, playlists, Bible versions,
screen and look choices, settings and panel layout inside it. **Pictures, videos and
audio stay where they are** (normally Documents/Church Show Library/Media, or the
media folder you chose) and the project links to them, so saves stay small. Each
link remembers the file's place relative to the project, the media folder and the
presentations folder. On another computer Church Show looks there and then by name
(and size) inside those folders; anything it can't find is listed with
**Locate Folder…**. Moving or replacing a file in the media folder changes it in
every project that uses it.

**File → Export Bundle…** makes one self-contained `.zip` with every picture, video
and audio file inside, for another computer or a full backup. It doesn't change the
open project. **File → Import Bundle…** opens a bundle as a new, untitled project;
its pictures and videos go into the media folder (in a folder named after the
bundle, reusing identical files), so saving it makes a small linked `.finn`.
Older all-in-one `.finn` files still open the same way.

Before saving, Church Show checks the whole project. Missing presentations and
items Church Show can't open stop the save. Linked files that can't be found right now
stay linked and are mentioned. Export Bundle also stops on missing or cloud-only
files. Screen choices for things outside the project, and fonts this computer
doesn't have, are shown once. Fonts aren't packed (most can't legally be copied);
the project lists the fonts it uses, and opening it where some are missing says
which. Local network identity and remote PINs stay on the computer.

Opening a project uses a managed working folder separate from the original
library. Reopening it replaces its previous working cache, rather than importing
another numbered copy of every presentation. Saving repeatedly updates the same
project archive. Presentation backups remain in Church Show's Backups folder.

To edit text, double-click its box on the slide. Click outside the box or press
Escape to finish. Drag the box border or its handles to move or resize it.

For development, `OPENPRESENTER_DATA_DIR` selects a separate settings/data folder
so test workspaces do not change normal user settings.
