# The library

Church Show keeps its own library on this computer, in the app data folder
(`~/Library/Application Support/Church Show/Library` on a Mac,
`%APPDATA%\Church Show\Library` on Windows), never a cloud-synced folder:

- `library.sqlite` — a SQLite database with your songs (lyrics), searchable by
  title, author or any words, and an index of the media kept.
- `Media/` — pictures, videos and audio you import, each kept once (by content),
  under its original name, so they keep working wherever the originals were.

Settings → Media → *Keep a copy in the library* turns copying off (files are then
used where they are).

## Songs (Lyrics)

The **Lyrics** tab (next to Media and Scripture) lists your songs. **New** types or
pastes one, **Import** adds lyrics files (`.txt`, e.g. from SongSelect: the first
line is the title; "Words and Music by…", "©…" and "CCLI Song #…" lines become
details). Dropping `.txt` files on the window imports them too.

Words format: a line that is only a section name (Verse 1, Chorus, Pre-Chorus,
Bridge, Tag, Intro, Outro, Ending, Refrain…; brackets or a colon are fine) starts a
section; naming a section again (e.g. "Chorus" on its own line) repeats it there.
A blank line starts a new slide; long stanzas are split by *Most lines per slide*
(Display).

**Song order** ("V1 C V2 C B C", or full names with commas) sets the order the song
is sung in; each section is copied in every time it's named. V = Verse, C = Chorus,
PC = Pre-Chorus, B = Bridge, T = Tag, I = Intro, O = Outro, E = Ending.

Songs work like Bible verses: Show, add to a playlist or presentation (or a new
one), drag onto a playlist, presentation or slide, right-click. A song in a playlist
or project carries a copy of its words, so it works without the library; Edit Slide
turns it into a presentation to edit.
