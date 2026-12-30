//! The native workspace's lower panels — Media, Scripture and Lyrics, laid out like
//! the regular workspace's — and adding things to playlists and presentations
//! (the Playlist / Presentation buttons, New playlist…, and drag and drop).

use super::{State, Workspace, png_pixels};
use super::{AudioRow, Book, Folder, MediaRow, SongRow, Target, Verse};
use crate::Ev;
use crate::proxy::Proxy;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

type Ui = Arc<crate::ui::Ui>;

thread_local! {
    /// The panels' state, for the menus (what's picked).
    static PANELS: RefCell<Option<Rc<RefCell<Panels>>>> = const { RefCell::new(None) };
}

/// What Show / Add use now (the open tab's pick): (source, name).
pub(super) fn shown() -> Option<(String, String)> {
    PANELS.with(|p| p.borrow().as_ref().and_then(|p| p.borrow().shown.clone()))
}

#[derive(Default)]
struct Panels {
    /// Installed Bibles (abbreviation, name).
    bibles: Vec<(String, String)>,
    /// The chosen Bible's books (name, chapters).
    books: Vec<(String, usize)>,
    /// Verses found: (book, chapter, verse, text).
    rows: Vec<(String, u32, u32, String)>,
    /// Whether `rows` came from a reference (all of them count when none are picked).
    from_reference: bool,
    /// What's typed in the Scripture filter ("" = the book and chapter view).
    query: String,
    /// A reference's label ("John 3:16-18"), a search waiting, or what went wrong.
    label: String,
    searching: bool,
    error: String,
    /// The book and chapter shown (when nothing is typed).
    book: Option<usize>,
    chapter: u32,
    /// `rows` were replaced (the list is built again, not just its marks).
    rows_changed: bool,
    picked: BTreeSet<usize>,
    anchor: Option<usize>,
    /// Dragging across verses: (from, picked before, adding).
    vdrag: Option<(usize, BTreeSet<usize>, bool)>,
    /// A press on a verse already picked among several (a click then picks just it).
    press_on_picked: Option<usize>,
    songs: Vec<churchshow::library::Song>,
    /// What Show / Add / drag use: the tab's pick (a generated source) and its name.
    shown: Option<(String, String)>,
    /// Each tab keeps its own pick.
    verses_pick: Option<(String, String)>,
    song_pick: Option<(String, String)>,
    game_pick: Option<(String, String)>,
    /// The parts (verses, choruses) picked in the song shown, by their place in the order sung. None: the whole song.
    song_parts: BTreeSet<usize>,
    song_anchor: Option<usize>,
    /// Media folders: (id, name, files).
    folders: Vec<(String, String, Vec<serde_json::Value>)>,
    /// The Library's rows, in the order shown.
    lib_rows: Vec<Place>,
    /// The files view last open (Backgrounds, Videos, Slide decks or one of your folders).
    media_place: Place,
    /// Which folders are Church Show's own (they can be renamed; files can come off them).
    folder_local: Vec<bool>,
    /// People sharing with you, as last synced.
    shared: Vec<crate::sharedsync::Person>,
    /// Styles the popovers offer: (name, path).
    styles: Vec<(String, String)>,
    /// Index in `folders` of the folder files go into (the "media" folder for Backgrounds, Videos and Slide decks).
    folder: usize,
    /// What "Add to" adds: (kind "words" | "show", source, name); None = only a new playlist.
    adding: Option<(String, String, String)>,
    targets: Vec<Target>,
    /// The song open in the editor ("" = a new one).
    editing: String,
}

/// "John 3:16; John 3:17; John 3:19" → "John 3:16-17; John 3:19".
fn refs(rows: &[&(String, u32, u32, String)]) -> String {
    ref_parts(rows).iter().map(|(b, c, a, z)| if a == z { format!("{b} {c}:{a}") } else { format!("{b} {c}:{a}-{z}") }).collect::<Vec<_>>().join("; ")
}

fn ref_parts(rows: &[&(String, u32, u32, String)]) -> Vec<(String, u32, u32, u32)> {
    let mut parts: Vec<(String, u32, u32, u32)> = Vec::new();
    for (book, c, v, _) in rows {
        match parts.last_mut() {
            Some(l) if l.0 == *book && l.1 == *c && *v == l.3 + 1 => l.3 = *v,
            _ => parts.push((book.clone(), *c, *v, *v)),
        }
    }
    parts
}

/// Like the regular workspace's shortRefs: "John 3:16; John 3:18; Romans 8:28" →
/// "John 3:16, 18; Romans 8:28".
fn short_refs(reference: &str) -> String {
    let mut out = String::new();
    let mut last: Option<String> = None;
    for part in reference.split("; ") {
        // "Book C:V…": the book and chapter, then the verses.
        let split = part.rfind(':').and_then(|colon| {
            let (head, verses) = (&part[..colon], &part[colon + 1..]);
            let space = head.rfind(' ')?;
            head[space + 1..].chars().all(|c| c.is_ascii_digit()).then(|| (head.to_string(), verses.to_string()))
        });
        match split {
            Some((key, verses)) if last.as_deref() == Some(key.as_str()) => {
                out.push_str(", ");
                out.push_str(&verses);
            }
            Some((key, _)) => {
                if !out.is_empty() {
                    out.push_str("; ");
                }
                out.push_str(part);
                last = Some(key);
            }
            None => {
                if !out.is_empty() {
                    out.push_str("; ");
                }
                out.push_str(part);
                last = None;
            }
        }
    }
    out
}

fn psalm(label: String) -> String {
    match label.strip_prefix("Psalms ") {
        Some(rest) if rest.chars().next().is_some_and(|c| c.is_ascii_digit()) && rest.contains(':') => format!("Psalm {rest}"),
        _ => label,
    }
}

/// The book part of what's typed ("1 John 3:16; Rom" → "rom"), to narrow the book list.
fn book_query(q: &str) -> String {
    let last = q.split(';').next_back().unwrap_or("").trim().to_lowercase();
    // Drop the first number that follows a space (the chapter), and what's after it.
    let mut out = last.clone();
    let bytes: Vec<char> = last.chars().collect();
    for i in 1..bytes.len() {
        if bytes[i].is_ascii_digit() && bytes[..i].iter().any(|c| !c.is_ascii_digit() && !c.is_whitespace()) {
            out = bytes[..i].iter().collect::<String>().trim_end().to_string();
            break;
        }
    }
    out
}

/// The whole Scripture tab from its state (like the regular workspace's bsRender).
fn show_scripture(ui: &Ui, ws: &Workspace, p: &mut Panels) {
    // Books, narrowed by what's typed.
    let bq = book_query(&p.query);
    let books: Vec<Book> = p.books.iter().enumerate().filter(|(_, b)| bq.is_empty() || b.0.to_lowercase().contains(&bq)).map(|(i, (n, c))| Book { name: n.as_str().into(), chapters: *c as i32, index: i as i32 }).collect();
    ws.set_books(ModelRc::new(VecModel::from(books)));
    ws.set_book(p.book.map_or(-1, |b| b as i32));
    ws.set_chapter(p.chapter as i32);
    let searching = !p.query.trim().is_empty();
    if searching {
        ws.set_sc_mode(2);
        ws.set_sc_pane_title(if p.label.is_empty() { "Scripture".into() } else { p.label.as_str().into() });
        ws.set_sc_empty(if !p.error.is_empty() {
            p.error.as_str().into()
        } else if p.searching {
            "Searching…".into()
        } else if p.rows.is_empty() {
            "No matching verses.".into()
        } else {
            SharedString::default()
        });
    } else if let Some(b) = p.book.and_then(|b| p.books.get(b)) {
        ws.set_sc_mode(1);
        ws.set_sc_chapters(b.1 as i32);
        ws.set_sc_pane_title(if p.chapter > 0 { format!("{} {}", b.0, p.chapter) } else { b.0.clone() }.into());
        ws.set_sc_empty(SharedString::default());
    } else {
        ws.set_sc_mode(0);
        ws.set_sc_pane_title("Scripture".into());
        ws.set_sc_empty(SharedString::default());
    }
    set_verses(ws, p);
    pick_verses(ui, ws, p);
}

/// The verse rows. When they're the same rows, only the picked marks change (so the
/// row being pressed or dragged survives).
fn set_verses(ws: &Workspace, p: &mut Panels) {
    let search = !p.query.trim().is_empty();
    let none = p.picked.is_empty();
    let lit = |i: usize| p.picked.contains(&i) || (search && none && p.from_reference);
    let model = ws.get_verses();
    if !p.rows_changed && model.row_count() == p.rows.len() {
        for i in 0..p.rows.len() {
            if let Some(mut v) = model.row_data(i) {
                let (picked, l) = (p.picked.contains(&i), lit(i));
                if v.picked != picked || v.lit != l {
                    v.picked = picked;
                    v.lit = l;
                    model.set_row_data(i, v);
                }
            }
        }
        return;
    }
    p.rows_changed = false;
    let kind = if !search { 0 } else if p.from_reference { 1 } else { 2 };
    let rows: Vec<Verse> = p
        .rows
        .iter()
        .enumerate()
        .map(|(i, (b, c, v, t))| Verse {
            reference: if search { format!("{b} {c}:{v}") } else { format!("{v}") }.into(),
            text: t.as_str().into(),
            picked: p.picked.contains(&i),
            kind,
            lit: lit(i),
            part: 0,
        })
        .collect();
    ws.set_verses(ModelRc::new(VecModel::from(rows)));
}

/// What Show / Add / drag use (the regular workspace's bsPassage).
fn pick_verses(ui: &Ui, ws: &Workspace, p: &mut Panels) {
    let search = !p.query.trim().is_empty();
    let (reference, label) = if search {
        if !p.from_reference || p.rows.is_empty() {
            (None, String::new())
        } else {
            let r = if p.picked.is_empty() { p.label.clone() } else { refs(&p.picked.iter().filter_map(|&i| p.rows.get(i)).collect::<Vec<_>>()) };
            let l = short_refs(&r);
            (Some(r), l)
        }
    } else if p.book.is_some() && p.chapter > 0 && !p.picked.is_empty() {
        let picked: Vec<&(String, u32, u32, String)> = p.picked.iter().filter_map(|&i| p.rows.get(i)).collect();
        let parts = ref_parts(&picked);
        let book = parts.first().map(|x| x.0.clone()).unwrap_or_default();
        let runs: Vec<String> = parts.iter().map(|(_, _, a, z)| if a == z { a.to_string() } else { format!("{a}-{z}") }).collect();
        (Some(format!("{book} {}:{}", p.chapter, runs.join(&format!("; {}:", p.chapter)))), format!("{book} {}:{}", p.chapter, runs.join(", ")))
    } else {
        (None, String::new())
    };
    let Some(reference) = reference else {
        p.verses_pick = None;
        if ws.get_tab() == 1 {
            p.shown = None;
            ws.set_can_add(false);
        }
        ws.set_scripture_title(SharedString::default());
        return;
    };
    let abbrev = p.bibles.get(ws.get_bible_index() as usize).map(|b| b.0.clone()).unwrap_or_else(|| "KJV".into());
    let (options, template) = super::settings::verse_choices(ui);
    let label = psalm(label);
    let name = if options.reference && options.version { format!("{label} ({abbrev})") } else { label };
    let spec = serde_json::json!({ "bible": abbrev, "reference": reference, "options": options, "template": template });
    p.verses_pick = Some((format!("scripture:{spec}"), name.clone()));
    // What Show / Add use follows the tab that's open.
    if ws.get_tab() == 1 {
        p.shown = p.verses_pick.clone();
        ws.set_can_add(true);
    }
    ws.set_scripture_title(name.into());
}

fn abbrev(ws: &Workspace, p: &Panels) -> String {
    p.bibles.get(ws.get_bible_index() as usize).map(|b| b.0.clone()).unwrap_or_else(|| "KJV".into())
}

/// Looks up (or searches for) what's typed.
fn search_now(ui: &Ui, ws: &Workspace, p: &mut Panels) {
    let q = ws.get_bible_query().trim().to_string();
    p.query = q.clone();
    p.searching = false;
    p.error.clear();
    p.label.clear();
    p.rows.clear();
    p.rows_changed = true;
    p.picked.clear();
    p.anchor = None;
    p.from_reference = false;
    if !q.is_empty() {
        match ui.native_bible_find(&abbrev(ws, p), &q) {
            Ok((rows, is_ref, label)) => {
                p.rows = rows;
                p.from_reference = is_ref;
                p.label = label;
            }
            Err(e) => p.error = e.to_string(),
        }
    }
    show_scripture(ui, ws, p);
}

/// A chapter of the chosen book.
fn load_chapter(ui: &Ui, ws: &Workspace, p: &mut Panels, c: u32) {
    let Some(book) = p.book.and_then(|b| p.books.get(b)).map(|b| b.0.clone()) else { return };
    p.query.clear();
    p.searching = false;
    p.error.clear();
    p.label.clear();
    ws.set_bible_query(SharedString::default());
    p.chapter = c;
    p.picked.clear();
    p.anchor = None;
    p.from_reference = false;
    p.rows_changed = true;
    p.rows = match ui.native_bible_find(&abbrev(ws, p), &format!("{book} {c}")) {
        Ok((rows, _, _)) => rows,
        Err(e) => {
            super::fail(ws, e.to_string());
            Vec::new()
        }
    };
    show_scripture(ui, ws, p);
}

/// The Bibles and the chosen one's books.
fn fill_bible(ui: &Ui, ws: &Workspace, panels: &Rc<RefCell<Panels>>) {
    let bibles = ui.native_bibles();
    // The Bible chosen last (kept with the project, like the regular workspace).
    let prefs = ui.native_scripture_prefs();
    let chosen: Option<String> = prefs.get("op.sc.bible").and_then(|v| v.as_str()).and_then(|s| serde_json::from_str(s).ok());
    let at = chosen.and_then(|a| bibles.iter().position(|b| b.0.eq_ignore_ascii_case(&a))).unwrap_or(0);
    ws.set_bibles(ModelRc::new(VecModel::from(bibles.iter().map(|b| SharedString::from(b.0.as_str())).collect::<Vec<_>>())));
    ws.set_bible_index(at as i32);
    let books = bibles.get(at).and_then(|b| ui.native_bible_books(&b.0).ok()).unwrap_or_default();
    let mut p = panels.borrow_mut();
    p.bibles = bibles;
    p.books = books;
    if p.bibles.is_empty() {
        p.error = "No Bibles installed.".into();
    }
    show_scripture(ui, ws, &mut p);
}

fn find_songs(ui: &Ui, ws: &Workspace, panels: &Rc<RefCell<Panels>>) {
    let q = ws.get_song_query().trim().to_string();
    match ui.native_songs(&q) {
        Ok(songs) => {
            ws.set_songs_note(if !songs.is_empty() {
                SharedString::default()
            } else if !q.is_empty() {
                "No songs with those words.".into()
            } else {
                "No songs yet\nPress New to type or paste one, or Import lyrics files (.txt). You can also drop .txt files here.".into()
            });
            let rows: Vec<SongRow> = songs.iter().map(|s| SongRow { id: s.id.as_str().into(), title: s.title.as_str().into(), author: s.author.as_str().into() }).collect();
            ws.set_songs(ModelRc::new(VecModel::from(rows)));
            // The song picked stays picked; otherwise the first one (like the regular workspace).
            let keep = ws.get_selected_song().to_string();
            let pick = if songs.iter().any(|s| s.id == keep) { Some(keep) } else { songs.first().map(|s| s.id.clone()) };
            let mut p = panels.borrow_mut();
            p.songs = songs;
            match pick {
                Some(id) => pick_song(ui, ws, &mut p, &id),
                None => {
                    ws.set_selected_song(SharedString::default());
                    ws.set_song_slides(ModelRc::new(VecModel::<Verse>::default()));
                    p.song_pick = None;
                    if ws.get_tab() == 2 {
                        p.shown = None;
                        ws.set_can_add(false);
                    }
                }
            }
        }
        Err(e) => ws.set_songs_note(e.to_string().into()),
    }
}

/// Send to live on: the verses picked go on screen now, without being added anywhere.
fn send_live(ws: &Workspace, panels: &Rc<RefCell<Panels>>, proxy: &Proxy) {
    if !ws.get_send_live() || ws.get_quiet_pick() {
        return;
    }
    if let Some((src, name)) = panels.borrow().verses_pick.clone() {
        let _ = proxy.send_event(Ev::SendLive(src));
        ws.set_status(format!("{name} is live").into());
    }
}

/// How songs are shown: (style path, most lines per slide), kept in the library.
/// The look songs have in Lyrics (Settings' song style), if one is set.
pub(super) fn lyrics_style(ui: &Ui) -> Option<String> {
    song_display(ui).0
}

fn song_display(ui: &Ui) -> (Option<String>, usize) {
    let style = ui.native_pref("lyrics_style").filter(|s| !s.is_empty());
    let lines = ui.native_pref("lyrics_lines").and_then(|l| l.parse().ok()).filter(|l| [2, 3, 4, 6].contains(l)).unwrap_or(4);
    (style, lines)
}

/// A song as a source (it carries its words, like Bible verses).
fn song_src(ui: &Ui, song: &churchshow::library::Song, parts: Vec<String>) -> Option<String> {
    let (template, lines) = song_display(ui);
    let song = if parts.is_empty() { song.clone() } else { churchshow::library::only_parts(song, &parts)? };
    let spec = crate::deck::SongSpec { song, template, lines, parts };
    serde_json::to_string(&spec).ok().map(|j| format!("song:{j}"))
}

/// Picks a song: its slides below, ready to show or add.
fn pick_song(ui: &Ui, ws: &Workspace, p: &mut Panels, id: &str) {
    let Some(song) = p.songs.iter().find(|s| s.id == id).cloned() else { return };
    let Some(src) = song_src(ui, &song, Vec::new()) else { return };
    // The list splits the words the way the slides will.
    let (style, lines) = song_display(ui);
    let tpl = style.and_then(|t| crate::deck::doc_from_path(std::path::Path::new(&t)).ok());
    let lines = churchshow::library::lines_per_slide(tpl.as_ref(), lines);
    p.song_parts.clear();
    p.song_anchor = None;
    ws.set_song_part_label("".into());
    ws.set_selected_song(id.into());
    ws.set_song_title(song.title.as_str().into());
    // Who wrote it, its CCLI number and order (like the regular workspace).
    let by: Vec<String> = [song.author.clone(), if song.ccli.is_empty() { String::new() } else { format!("CCLI {}", song.ccli) }, if song.order.is_empty() { String::new() } else { format!("Order: {}", song.order) }].into_iter().filter(|x| !x.is_empty()).collect();
    ws.set_song_by(by.join(" · ").into());
    // Each section's name (kind 3), then its slides.
    let rows: Vec<Verse> = churchshow::library::sections_in_order(&song.lyrics, &song.order, lines)
        .into_iter()
        .enumerate()
        .flat_map(|(part, s)| {
            let part = part as i32;
            let head = Verse { reference: SharedString::default(), text: s.name.to_uppercase().into(), picked: false, kind: 3, lit: false, part };
            std::iter::once(head).chain(s.slides.into_iter().map(move |t| Verse { reference: s.name.as_str().into(), text: t.into(), picked: false, kind: 4, lit: false, part }))
        })
        .collect();
    ws.set_song_slides(ModelRc::new(VecModel::from(rows)));
    p.song_pick = Some((src, song.title.clone()));
    if ws.get_tab() == 2 {
        p.shown = p.song_pick.clone();
        ws.set_can_add(true);
    }
}

/// A verse or chorus clicked in the song shown (⌘: add or remove; Shift: a range). What Show, Add and
/// dragging use becomes just those parts; none picked (or all of them) is the whole song.
fn pick_part(ui: &Ui, ws: &Workspace, p: &mut Panels, part: usize, toggle: bool, range: bool) {
    let id = ws.get_selected_song();
    let Some(song) = p.songs.iter().find(|s| s.id == id.as_str()).cloned() else { return };
    let names = churchshow::library::part_names(&song);
    if part >= names.len() {
        return;
    }
    match (range, p.song_anchor) {
        (true, Some(a)) => {
            if !toggle {
                p.song_parts.clear();
            }
            p.song_parts.extend(a.min(part)..=a.max(part));
        }
        _ => {
            if !toggle {
                p.song_parts = BTreeSet::from([part]);
            } else if !p.song_parts.remove(&part) {
                p.song_parts.insert(part);
            }
            p.song_anchor = Some(part);
        }
    }
    let picked: Vec<String> = if p.song_parts.len() == names.len() { Vec::new() } else { p.song_parts.iter().map(|i| names[*i].clone()).collect() };
    let Some(src) = song_src(ui, &song, picked.clone()) else { return };
    let label = part_label(&picked);
    // The rows stay (a press on one may be starting a drag); only their marks change.
    let rows = ws.get_song_slides();
    for i in 0..rows.row_count() {
        let Some(mut r) = rows.row_data(i) else { continue };
        let on = p.song_parts.contains(&(r.part as usize));
        if r.picked != on {
            r.picked = on;
            rows.set_row_data(i, r);
        }
    }
    ws.set_song_part_label(label.as_str().into());
    p.song_pick = Some((src, if label.is_empty() { song.title.clone() } else { format!("{} ({label})", song.title) }));
    if ws.get_tab() == 2 {
        p.shown = p.song_pick.clone();
        ws.set_can_add(true);
    }
}

/// "Verse 1, Chorus"; many parts: "Verse 1, Chorus + 3 more".
fn part_label(parts: &[String]) -> String {
    let names: Vec<&str> = parts.iter().map(|p| p.split('#').next().unwrap_or(p)).collect();
    if names.len() <= 3 { names.join(", ") } else { format!("{} + {} more", names[..2].join(", "), names.len() - 2) }
}

/// Library sync's word on each tile: still coming from another computer, left out
/// (too big to sync) or missing. Returns whether a file that was coming has arrived
/// (the folder then needs reading again, for its picture).
pub(super) fn paint_media_notes(ws: &Workspace, st: &crate::librarysync::Status) -> bool {
    let media = ws.get_media();
    let mut arrived = false;
    for i in 0..media.row_count() {
        let Some(mut r) = media.row_data(i) else { continue };
        let path = std::path::Path::new(r.path.as_str());
        let exists = path.is_file();
        // A synced file sits in a folder named by its SHA-256.
        let sha = path.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name = churchshow::media::file_name(path);
        let coming = if exists { None } else { st.downloads.get(&sha) };
        let (note, progress, alert) = match coming {
            Some(d) if d.waiting => ("Waiting to download".to_string(), -1.0, 0),
            Some(d) if d.total > 0 => (format!("Downloading · {}%", d.done * 100 / d.total), d.done as f32 / d.total as f32, 0),
            Some(_) => ("Downloading…".to_string(), 0.0, 0),
            None if !exists && !r.online => ("File is missing".to_string(), -1.0, 2),
            None if exists && st.skipped.contains(&name) => ("Over 2 GB, not synced".to_string(), -1.0, 1),
            None => (String::new(), -1.0, 0),
        };
        if !r.note.is_empty() && note.is_empty() && exists {
            arrived = true;
        }
        if r.note.as_str() != note || r.progress != progress || r.alert != alert {
            r.note = note.into();
            r.progress = progress;
            r.alert = alert;
            media.set_row_data(i, r);
        }
    }
    arrived
}

/// Where the Library is open.
#[derive(Clone, PartialEq, Debug)]
#[derive(Default)]
enum Place {
    /// The folder tiles (the Library's start).
    #[default]
    Home,
    /// Shared with me: a tile for each person sharing with you.
    Shared,
    /// What one person shares with you (by their shared space's id).
    Person(String),
    /// Backgrounds, Videos or Slide decks: every file of that kind, whichever folder it's in.
    Kind(&'static str),
    /// One of your own folders (by id).
    Folder(String),
    Trivia,
    Lyrics,
    Scripture,
}

/// The built-in file folders: (kind, name, icon, what it's for, its file types).
const KINDS: [(&str, &str, &str, &str, &str); 3] = [
    ("image", "Backgrounds", "wallpaper", "Pictures for slide backgrounds and announcements.", "Pictures: JPG, PNG, GIF, WebP, HEIC"),
    ("video", "Videos", "movie", "Videos to play full screen or behind slides.", "Videos: MP4, MOV, M4V, WebM, MKV, AVI"),
    ("pdf", "Slide decks", "picture_as_pdf", "PDFs. Each page is a slide.", "PDFs"),
];
/// The folder files go into when they aren't put in one of your own.
const ROOT: &str = "media";

impl Place {
    /// The lower panel's tab for this place: 0 files, 1 Scripture, 2 Lyrics, 3 Trivia.
    fn tab(&self) -> i32 {
        match self {
            Place::Scripture => 1,
            Place::Lyrics => 2,
            Place::Trivia => 3,
            _ => 0,
        }
    }
    fn key(&self) -> String {
        match self {
            Place::Kind(k) => format!("kind:{k}"),
            Place::Folder(id) => format!("folder:{id}"),
            Place::Home => "home".into(),
            Place::Shared => "shared".into(),
            Place::Person(space) => format!("person:{space}"),
            other => format!("tab:{}", other.tab()),
        }
    }
    fn from_key(k: &str) -> Option<Place> {
        match k {
            "home" => return Some(Place::Home),
            "shared" => return Some(Place::Shared),
            _ => {}
        }
        if let Some(space) = k.strip_prefix("person:") {
            return Some(Place::Person(space.into()));
        }
        if let Some(kind) = k.strip_prefix("kind:") {
            return KINDS.iter().find(|x| x.0 == kind).map(|x| Place::Kind(x.0));
        }
        k.strip_prefix("folder:").map(|id| Place::Folder(id.into()))
    }
}

impl Panels {
    /// Where the Library is open, from the lower panel's tab.
    fn place(&self, tab: i32) -> Place {
        match tab {
            1 => Place::Scripture,
            2 => Place::Lyrics,
            3 => Place::Trivia,
            _ => self.media_place.clone(),
        }
    }
    /// The files a place shows: a folder's, or every file of one kind (each once).
    fn files(&self, place: &Place) -> Vec<serde_json::Value> {
        match place {
            Place::Folder(id) => self.folders.iter().find(|f| &f.0 == id).map(|f| f.2.clone()).unwrap_or_default(),
            // Shared files once they're on this computer.
            Place::Person(space) => self
                .shared
                .iter()
                .find(|p| &p.space == space)
                .map(|p| p.files().into_iter().filter(|f| f.path.is_file()).map(|f| serde_json::json!({ "path": f.path, "name": std::path::Path::new(&f.name).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or(f.name.clone()), "kind": shared_kind(&f.name) })).collect())
                .unwrap_or_default(),
            Place::Kind(kind) => {
                let mut seen = std::collections::HashSet::new();
                self.folders
                    .iter()
                    .flat_map(|f| f.2.iter())
                    .filter(|m| m["kind"].as_str() == Some(kind))
                    .filter(|m| seen.insert(m["path"].as_str().unwrap_or_default().to_string()))
                    .cloned()
                    .collect()
            }
            _ => Vec::new(),
        }
    }
}

/// What a shared file is, by its name (like the Library's own files).
fn shared_kind(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("");
    if ext.eq_ignore_ascii_case("pdf") {
        "pdf"
    } else if churchshow::media::MediaKind::of_ext(ext) == Some(churchshow::media::MediaKind::Video) {
        "video"
    } else {
        "image"
    }
}

/// "425.7 MB": a size for people.
fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut v = bytes as f64 / 1000.0;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    format!("{v:.1} {}", UNITS[i])
}

/// Takes `path` off the files view shown: off your folder, or, in Backgrounds, Videos or Slide decks,
/// off every folder that has it.
pub(super) fn unimport_shown(ui: &Ui, path: &str) -> anyhow::Result<()> {
    let ids: Vec<String> = PANELS
        .with(|p| {
            p.borrow().as_ref().map(|p| {
                let p = p.borrow();
                match &p.media_place {
                    Place::Folder(id) => vec![id.clone()],
                    _ => p.folders.iter().filter(|f| f.2.iter().any(|m| m["path"].as_str() == Some(path))).map(|f| f.0.clone()).collect(),
                }
            })
        })
        .unwrap_or_default();
    for id in ids {
        ui.native_unimport(path, Some(&id))?;
    }
    Ok(())
}

/// Taking a file off a list takes it off on every signed-in computer, so that asks first.
pub(super) fn confirm_remove(ui: &Ui, ws: &Workspace, what: &str, then: impl FnOnce(&Workspace) + 'static) {
    if ui.account.view().signed_in {
        super::menus::ask(ws, &format!("Remove {what} from this list?\nIt's removed from this list on all your computers. Presentations and services that use it still work, and the file isn't deleted."), "Remove", then);
    } else {
        then(ws);
    }
}

/// The pictures in Library > Backgrounds, as (name, file), in the order they show there.
pub(super) fn backgrounds(ui: &Ui) -> Vec<(String, String)> {
    let lib = ui.native_library();
    let mut seen = std::collections::HashSet::new();
    lib["media"].as_array().into_iter().flatten()
        .flat_map(|bin| bin["items"].as_array().into_iter().flatten())
        .filter(|m| m["kind"].as_str() == Some("image"))
        .filter_map(|m| Some((m["name"].as_str().unwrap_or_default().to_string(), m["path"].as_str()?.to_string())))
        .filter(|(_, path)| seen.insert(path.clone()))
        .collect()
}

/// The Library's folders, then what the one open holds.
fn fill_media(ui: &Ui, ws: &Workspace, panels: &Rc<RefCell<Panels>>) {
    let lib = ui.native_library();
    let folders: Vec<(String, String, Vec<serde_json::Value>)> = lib["media"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|bin| (bin["id"].as_str().unwrap_or(ROOT).to_string(), bin["name"].as_str().unwrap_or("Media").to_string(), bin["items"].as_array().into_iter().flatten().filter(|m| m["kind"].as_str() != Some("audio")).cloned().collect()))
        .collect();
    let local: Vec<bool> = lib["media"].as_array().into_iter().flatten().map(|b| b["local"].as_bool() == Some(true)).collect();
    let mut p = panels.borrow_mut();
    p.folders = folders;
    p.folder_local = local;
    // The place open last time (remembered like the regular workspace).
    if p.lib_rows.is_empty()
        && let Some(place) = ui.native_pref("library_place").as_deref().and_then(Place::from_key)
    {
        p.media_place = place;
    }
    p.shared = crate::sharedsync::read().people.into_iter().filter(|s| !s.folders.is_empty()).collect();
    if let Place::Folder(id) = &p.media_place
        && !p.folders.iter().any(|f| &f.0 == id)
    {
        p.media_place = Place::default();
    }
    // Someone who stopped sharing: back to Shared with me.
    if let Place::Person(space) = &p.media_place
        && !p.shared.iter().any(|x| &x.space == space)
    {
        p.media_place = Place::Shared;
    }
    let into = match &p.media_place {
        Place::Folder(id) => id.clone(),
        _ => ROOT.to_string(),
    };
    p.folder = p.folders.iter().position(|f| f.0 == into).unwrap_or(0);
    // The people sharing with you (left side, and the Shared with me tiles).
    let people: Vec<(Place, Folder)> = p
        .shared
        .iter()
        .map(|x| {
            let place = Place::Person(x.space.clone());
            let count = p.files(&place).len() as i32;
            (place, Folder { name: x.name.as_str().into(), count, icon: "person".into(), own: false, thumb: slint::Image::default() })
        })
        .collect();
    ws.set_sharers(ModelRc::new(VecModel::from(people.iter().map(|r| r.1.clone()).collect::<Vec<_>>())));
    // Built-in folders, then your own (the "media" folder only holds files for the built-ins).
    let mut rows: Vec<(Place, Folder)> = KINDS
        .iter()
        .map(|(kind, name, icon, ..)| {
            let place = Place::Kind(kind);
            let count = p.files(&place).len() as i32;
            (place, Folder { name: (*name).into(), count, icon: (*icon).into(), own: false, thumb: slint::Image::default() })
        })
        .collect();
    let games = crate::triviagames::read().len() as i32;
    rows.push((Place::Trivia, Folder { name: "Trivia".into(), count: games, icon: "quiz".into(), own: false, thumb: slint::Image::default() }));
    for (i, (id, name, items)) in p.folders.iter().enumerate() {
        if id != ROOT {
            let own = p.folder_local.get(i).copied().unwrap_or(false);
            rows.push((Place::Folder(id.clone()), Folder { name: name.as_str().into(), count: items.len() as i32, icon: "folder".into(), own, thumb: slint::Image::default() }));
        }
    }
    // The room the files take on this computer (files only in the cloud don't count).
    let mut seen = std::collections::HashSet::new();
    let bytes: u64 = p
        .folders
        .iter()
        .flat_map(|f| f.2.iter())
        .filter(|m| m["online"].as_bool() != Some(true))
        .filter_map(|m| m["path"].as_str())
        .filter(|path| seen.insert(path.to_string()))
        .filter_map(|path| std::fs::metadata(path).ok())
        .map(|m| m.len())
        .sum();
    ws.set_lib_storage(if bytes == 0 { SharedString::default() } else { format!("{} on this computer", size_text(bytes)).into() });
    // Shared with me shows its people as the tiles.
    if matches!(p.media_place, Place::Shared | Place::Person(_)) {
        rows = people;
    }
    // Each tile's picture: its first file on this computer (loaded on a worker).
    let covers: Vec<(usize, String)> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, r)| p.files(&r.0).iter().find(|m| m["online"].as_bool() != Some(true)).and_then(|m| m["path"].as_str()).map(|path| (i, path.to_string())))
        .collect();
    ws.set_folders(ModelRc::new(VecModel::from(rows.iter().map(|r| r.1.clone()).collect::<Vec<_>>())));
    p.lib_rows = rows.into_iter().map(|r| r.0).collect();
    show_folder(ui, ws, &p);
    load_covers(ui, ws, covers);
}

/// Puts each folder tile's picture in once it's made (a tile whose name changed meanwhile is left).
fn load_covers(ui: &Ui, ws: &Workspace, covers: Vec<(usize, String)>) {
    if covers.is_empty() {
        return;
    }
    let names: Vec<SharedString> = covers.iter().map(|(i, _)| ws.get_folders().row_data(*i).map(|f| f.name).unwrap_or_default()).collect();
    let (ui, weak) = (ui.clone(), ws.as_weak());
    std::thread::spawn(move || {
        for ((i, path), name) in covers.into_iter().zip(names) {
            let Some(px) = ui.native_media_thumb(std::path::Path::new(&path), 320).and_then(|png| png_pixels(&png)) else { continue };
            let weak = weak.clone();
            let sent = slint::invoke_from_event_loop(move || {
                let Some(ws) = weak.upgrade() else { return };
                let folders = ws.get_folders();
                if let Some(mut f) = folders.row_data(i).filter(|f| f.name == name) {
                    f.thumb = slint::Image::from_rgba8(px);
                    folders.set_row_data(i, f);
                }
            });
            if sent.is_err() {
                return;
            }
        }
    });
}

thread_local! {
    /// When a Library folder was last opened.
    static PLACE_OPENED: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}

/// Whether a click on a file is the second click of a double-click on its folder, this long after the folder
/// opened under the pointer. It must not put the file on the screens.
fn second_click(since_opened: std::time::Duration) -> bool {
    since_opened < std::time::Duration::from_millis(600)
}

/// Opens `place` in the Library (a row click, or a test step).
fn open_place(ui: &Ui, ws: &Workspace, panels: &Rc<RefCell<Panels>>, place: Place) {
    PLACE_OPENED.set(Some(std::time::Instant::now()));
    ui.native_set_pref("library_place", &place.key());
    let tab = place.tab();
    if tab == 0 {
        let into = {
            let mut p = panels.borrow_mut();
            p.media_place = place;
            match &p.media_place {
                Place::Folder(id) => id.clone(),
                _ => ROOT.to_string(),
            }
        };
        // Where dropped files go, like the regular workspace.
        if let Err(e) = ui.native_media_folder(&into, None) {
            super::fail(ws, e.to_string());
        }
        super::menus::clear_file_picks(ws, "media");
    }
    ws.set_lib_help(false);
    ws.set_tab(tab);
    ws.invoke_tab_changed(tab);
}

/// The Audio tab: its folders, and the files in the one picked.
pub(super) fn fill_audio(ui: &Ui, ws: &Workspace) {
    let live = ui.native_state()["audio"].as_str().unwrap_or("").to_string();
    fill_audio_with(ui, ws, &live);
}
/// The same, with the name of the audio playing now ("" = none).
pub(super) fn fill_audio_with(ui: &Ui, ws: &Workspace, live: &str) {
    let live = live.to_string();
    let lib = ui.native_library();
    let bins: Vec<&serde_json::Value> = lib["audio"].as_array().into_iter().flatten().collect();
    ws.set_audio_bins(ModelRc::new(VecModel::from(bins.iter().map(|b| SharedString::from(b["name"].as_str().unwrap_or("Audio"))).collect::<Vec<_>>())));
    if ws.get_audio_bin() as usize >= bins.len() {
        ws.set_audio_bin(0);
    }
    let rows: Vec<AudioRow> = bins
        .get(ws.get_audio_bin() as usize)
        .map(|b| {
            let local = b["local"].as_bool() == Some(true);
            b["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| {
                    let path = a["path"].as_str().unwrap_or_default();
                    // The audio playing is known by the start of its file name (like the regular workspace).
                    let fname = std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    AudioRow { name: a["name"].as_str().unwrap_or_default().into(), path: path.into(), live: !live.is_empty() && fname.starts_with(&live), online: a["online"].as_bool() == Some(true), local, picked: false }
                })
                .collect()
        })
        .unwrap_or_default();
    ws.set_audio(ModelRc::new(VecModel::from(rows)));
    // Picks stay on the same files (or go when the list changed).
    super::menus::paint_file_picks(ws);
}

fn show_folder(ui: &Ui, ws: &Workspace, p: &Panels) {
    let place = p.place(ws.get_tab());
    let all_types = "Pictures, videos and PDFs";
    ws.set_lib_home(matches!(place, Place::Home | Place::Shared));
    ws.set_lib_shared(matches!(place, Place::Shared | Place::Person(_)));
    // Where the back arrow goes, as the words before the title.
    ws.set_lib_crumb(match &place {
        Place::Home | Place::Shared => "",
        Place::Person(_) => "Shared with me  ›",
        _ => "Library  ›",
    }.into());
    // The left side: My Library (0), Shared with me (1), then each person (2 on).
    ws.set_lib_side(match &place {
        Place::Shared => 1,
        Place::Person(space) => p.shared.iter().position(|x| &x.space == space).map_or(1, |i| i as i32 + 2),
        _ => 0,
    });
    let (title, desc, types, help) = match &place {
        Place::Shared => (
            "Shared with me".to_string(),
            "Pictures, videos and PDFs people share with you.",
            "",
            "People share folders with you on SuiteSpot. They download to this computer by themselves and work offline. Right-click a file and choose Add to My Library to keep your own copy.",
        ),
        Place::Person(space) => (
            p.shared.iter().find(|x| &x.space == space).map(|x| x.name.clone()).unwrap_or_default(),
            "Shared with you. Add a file to your Library to keep your own copy.",
            "",
            "Click a file to show it, or drag it into a service or onto a slide. Right-click a file and choose Add to My Library to keep your own copy; files here go away if the person stops sharing them.",
        ),
        Place::Home => (
            "Library".to_string(),
            "Pictures, videos, PDFs and trivia games for your slides.",
            all_types,
            "Click a folder to open it, and the back arrow to come back here. Files you import here go in Backgrounds, Videos or Slide decks by their type. New Folder makes a folder of your own. Right-click a folder for more.",
        ),
        Place::Kind(kind) => {
            let k = KINDS.iter().find(|x| x.0 == *kind).unwrap();
            (k.1.to_string(), k.3, k.4, "Files you add go in the folder for their type: pictures in Backgrounds, videos in Videos and PDFs in Slide decks. Click one to show it, or drag it into a service or onto a slide. Right-click for more.")
        }
        Place::Folder(id) => (
            p.folders.iter().find(|f| &f.0 == id).map(|f| f.1.clone()).unwrap_or_default(),
            "Your folder. It can hold pictures, videos and PDFs.",
            all_types,
            "Files in your folders also show in Backgrounds, Videos or Slide decks. Taking a file out of this folder leaves it in the others. Right-click the folder to rename it.",
        ),
        Place::Trivia => (
            "Trivia".into(),
            "Saved games to use in any service.",
            "",
            "New Game saves a trivia game here. Drag a game into a service, or right-click it to add it, edit it or show it. A service gets its own copy, so editing the game later doesn't change services already planned. Edit Questions adds questions of your own, used with the built-in Bible questions.",
        ),
        _ => (String::new(), "", "", ""),
    };
    ws.set_folder_title(title.into());
    ws.set_folder_desc(desc.into());
    ws.set_folder_types(types.into());
    ws.set_folder_help(help.into());
    ws.set_folder(p.folder as i32);
    let rows: Vec<MediaRow> = p
        .files(&place)
        .iter()
        .map(|m| {
            let what = match m["kind"].as_str() { Some("video") => "Video", Some("pdf") => "PDF", _ => "Picture" };
            MediaRow {
                name: m["name"].as_str().unwrap_or_default().into(),
                path: m["path"].as_str().unwrap_or_default().into(),
                kind: 1,
                what: what.into(),
                thumb: slint::Image::default(),
                picked: false,
                online: m["online"].as_bool() == Some(true),
                local: m["local"].as_bool() == Some(true),
                note: SharedString::default(),
                progress: -1.0,
                alert: 0,
            }
        })
        .collect();
    // Online-only files aren't downloaded just for a picture.
    let paths: Vec<(usize, String)> = rows.iter().enumerate().filter(|(_, r)| !r.online).map(|(i, r)| (i, r.path.to_string())).collect();
    ws.set_media(ModelRc::new(VecModel::from(rows)));
    paint_media_notes(ws, &ui.sync.status());
    super::menus::paint_file_picks(ws);
    let (ui, weak) = (ui.clone(), ws.as_weak());
    std::thread::spawn(move || {
        for (i, path) in paths {
            let Some(px) = ui.native_media_thumb(std::path::Path::new(&path), 320).and_then(|png| png_pixels(&png)) else { continue };
            let weak = weak.clone();
            let sent = slint::invoke_from_event_loop(move || {
                let Some(ws) = weak.upgrade() else { return };
                let media = ws.get_media();
                if let Some(mut r) = media.row_data(i).filter(|r| r.path.as_str() == path) {
                    r.thumb = slint::Image::from_rgba8(px);
                    media.set_row_data(i, r);
                }
            });
            if sent.is_err() {
                return;
            }
        }
    });
}

/// The presentations something can be added to: the one open in Edit first ("After this slide in …", kind 5), then the
/// one shown ("End of …"), then the rest. (Services and playlists: places.rs.)
fn targets(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) -> Vec<Target> {
    let lib = ui.native_library();
    let t = |name: &str, path: &str, kind| Target { name: name.into(), path: path.into(), kind };
    let mut out = Vec::new();
    {
        out.push(t("ADD TO PRESENTATION", "", 0));
        let st = state.borrow();
        let editing = st.edit.as_ref().filter(|_| ws.get_editing()).and_then(|d| Some((d["name"].as_str()?.to_string(), d["path"].as_str()?.to_string()))).filter(|(_, p)| p.to_ascii_lowercase().ends_with(".bcog"));
        let row = st.current.as_deref().map(super::presentations::row_of);
        let shown = row.as_deref().and_then(|c| c.strip_prefix("file:")).filter(|p| p.to_ascii_lowercase().ends_with(".bcog") && editing.as_ref().is_none_or(|e| e.1 != *p)).map(|p| p.to_string());
        if let Some((name, path)) = &editing {
            out.push(t(&format!("After this slide in “{name}”"), path, 5));
        }
        let all: Vec<(String, String)> = lib["libraries"].as_array().into_iter().flatten().flat_map(|l| l["presentations"].as_array().cloned().unwrap_or_default()).filter_map(|p| Some((p["name"].as_str()?.to_string(), p["path"].as_str()?.to_string()))).filter(|(_, p)| p.to_ascii_lowercase().ends_with(".bcog")).collect();
        if let Some((name, path)) = shown.as_ref().and_then(|s| all.iter().find(|(_, p)| p == s)) {
            out.push(t(&format!("End of “{name}”"), path, 2));
        }
        for (name, path) in &all {
            if Some(path) == shown.as_ref() || editing.as_ref().is_some_and(|e| e.1 == *path) {
                continue;
            }
            out.push(t(name, path, 2));
        }
        out.push(t("New Presentation…", "", 4));
    }
    out
}

pub(super) fn slides(n: usize) -> String {
    format!("{n} slide{}", if n == 1 { "" } else { "s" })
}

/// The dots by Screens: the colors of the screens scripture goes to.
pub(super) fn scripture_dots(ui: &Ui, ws: &Workspace) {
    let st = ui.native_settings();
    let route = ui.native_route("scripture");
    let mut all = vec![("main".to_string(), st.main_color.clone())];
    all.extend(st.outputs.iter().filter(|o| o.enabled).map(|o| (o.id.clone(), o.color.clone())));
    let dots: Vec<slint::Color> = all.iter().filter(|(id, _)| route.as_ref().is_none_or(|r| r.contains(id))).filter_map(|(_, c)| super::hex(c)).collect();
    ws.set_scripture_dots(ModelRc::new(VecModel::from(dots)));
    // The pane's Screens button (like the regular workspace): every screen's dot, lit or a ring.
    let screens = super::menus::screens(ui);
    let sc: Vec<super::Dot> = if screens.len() < 2 { Vec::new() } else { screens.iter().map(|(id, color)| super::Dot { color: *color, main: id == "main", on: route.as_ref().is_none_or(|r| r.contains(id)) }).collect() };
    ws.set_sc_many(screens.len() > 1);
    ws.set_sc_dots(ModelRc::new(VecModel::from(sc)));
}

/// After something was added: the library's counts, and the slides if they changed.
fn added(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, target: &str, msg: String) {
    ui.invalidate(target);
    ws.set_status(msg.into());
    super::fill_library(ui, ws, state);
}

/// What's in hand while dragging, for the card that follows the pointer.
#[derive(Default)]
struct Hand {
    /// Where it started ("slides", "media", "audio", "lib", "words" or "edit") and which row.
    from: &'static str,
    index: i32,
    count: usize,
    thumb: slint::Image,
    icon: &'static str,
}

/// The slides picked again after the list was shown anew (the cards moved or came in new).
pub(super) fn repick(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, cues: &[String]) {
    let current = state.borrow().current.clone().unwrap_or_default();
    if cues.len() > 1 && let Ok((_, _, deck)) = ui.native_deck(&current) {
        let picks: BTreeSet<usize> = deck.iter().enumerate().filter(|(_, s)| cues.contains(&s.uuid)).map(|(i, _)| i).collect();
        state.borrow_mut().slide_picks = picks;
        super::menus::paint_picks(ws, state);
    }
}

/// Slides dropped (cues in `src`): moved before or after a slide of the presentation shown, or
/// copied to the end of another presentation. Both can be undone.
/// What a dragged source becomes inside an item's slides: a picture or video, or words (verses, a song).
/// Anything else (a presentation, a playlist item) can't go in the middle of another item.
fn into_slides(src: &str) -> Option<super::drops::Into> {
    if let Some(p) = src.strip_prefix("media:") {
        // A picture or video; not audio, and not a PDF (it's a whole item of its own).
        let kind = churchshow::media::MediaKind::of_path(std::path::Path::new(p));
        return matches!(kind, Some(churchshow::media::MediaKind::Image | churchshow::media::MediaKind::Video)).then(|| super::drops::Into::Media(p.to_string()));
    }
    (src.starts_with("scripture:") || src.starts_with("song:")).then(|| super::drops::Into::Words(src.to_string()))
}

fn drop_slides(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, target: &str, target_name: &str, after: bool, aim: super::drops::Aim) {
    let mut cues: Vec<String> = serde_json::from_str(src).unwrap_or_default();
    let current = state.borrow().current.clone().unwrap_or_default();
    // A playlist's or service's tiles (by their place): their items move to where the line showed.
    let held: Option<Vec<usize>> = serde_json::from_str(src).ok();
    // Slides of a presentation changed right there (its own list): moved among its other slides, or copied to
    // another presentation, as when it's shown plain.
    let own = held.as_ref().filter(|_| current.starts_with("op:")).and_then(|cards| {
        let own = super::presentations::own_slides(ui, &current, cards)?;
        if target.starts_with("file:") {
            return Some(own);
        }
        let card = target.strip_prefix("card:")?.parse::<usize>().ok()?;
        let (_, _, deck) = ui.native_deck(&current).ok()?;
        (aim != super::drops::Aim::Between && deck.get(card)?.item == deck.get(*cards.first()?)?.item).then_some(own)
    });
    if let (true, Some(cards), None) = (current.starts_with("op:"), held.as_ref(), own.as_ref()) {
        if target.starts_with("file:") {
            return super::fail(ws, "Only slides of a presentation can be copied there, one group at a time.");
        }
        if !(target == "slides:" || target.starts_with("card:") || target.starts_with("op:")) {
            return;
        }
        let copy = ws.global::<super::DragState>().get_copy();
        ws.global::<super::DragState>().set_copy(false);
        let cards = cards.clone();
        if let Some(t) = target.strip_prefix("op:") {
            let (ui, state, seen) = (ui.clone(), state.clone(), super::services::Seen::now(&current));
            return super::places::settle(ws, t, move |ws, target| if seen.still(ws) { super::drops::to_section(&ui, ws, &state, &current, &cards, target, copy) });
        }
        // Past the last group with every section showing: which section?
        if let Some(id) = super::places::unsure(state).filter(|_| target == "slides:") {
            let (ui, state, seen) = (ui.clone(), state.clone(), super::services::Seen::now(&current));
            return super::places::settle(ws, &id, move |ws, target| if seen.still(ws) { super::drops::to_section(&ui, ws, &state, &current, &cards, target, copy) });
        }
        let Ok((_, _, deck)) = ui.native_deck(&current) else { return };
        let card = target.strip_prefix("card:").and_then(|i| i.parse::<usize>().ok());
        // Pictures in hand (picture items, or picture slides of a group) let go inside another item's box
        // (between its slides, at either end of them, or in the empty part of the box) move into its slides
        // there. Picture slides let go between two items (not their whole group) become picture items there.
        if let Some(held) = super::drops::held_pictures(ui, &current, &cards) {
            use super::drops::{Held, To};
            let count = |p: usize| deck.iter().filter(|s| s.service_item.as_ref().map_or(s.item, |x| x.position) == p).count();
            let into = card.and_then(|c| super::drops::inside_item(ui, &current, c, after, aim, true));
            match into {
                Some((pos, off)) if held.iter().all(|h| matches!(h, Held::Item { .. })) => {
                    if !held.iter().any(|h| matches!(h, Held::Item { pos: p, .. } if *p == pos)) {
                        let media = held.iter().map(|h| match h {
                            Held::Item { path, .. } | Held::Slide { path, .. } => super::drops::Into::Media(path.clone()),
                        }).collect();
                        let moved = held.iter().map(|h| match h { Held::Item { pos, .. } | Held::Slide { pos, .. } => *pos }).collect();
                        return super::drops::insert_into_item(ui, ws, state, &current, pos, off, after, media, moved);
                    }
                }
                Some((pos, off)) => return super::drops::move_pictures(ui, ws, state, &current, held, To::Into { pos, offset: off, after }),
                None if !super::drops::all_whole(&held, count) => {
                    if let Some(gap) = super::drops::gap_for(ui, state, &current, card, after) {
                        return super::drops::move_pictures(ui, ws, state, &current, held, To::Gap(gap));
                    }
                }
                None => {}
            }
        }
        if super::drops::move_slides(ui, ws, state, &current, &cards, card, after, aim, copy) {
            return;
        }
        return super::drops::move_items(ui, ws, state, &current, &cards, card, after);
    }
    let path = match own {
        Some((path, picked)) => {
            cues = picked;
            path
        }
        None => match current.strip_prefix("file:") {
            Some(path) => path.to_string(),
            None => return,
        },
    };
    let n = cues.len();
    // Alt held: a copy, not a move.
    let copy = ws.global::<super::DragState>().get_copy();
    ws.global::<super::DragState>().set_copy(false);
    if let Some(target) = target.strip_prefix("op:") {
        let Ok((_, _, deck)) = ui.native_deck(&current) else { return };
        let indices: Vec<_> = deck.iter().enumerate().filter_map(|(i, slide)| cues.contains(&slide.uuid).then_some(i)).collect();
        return super::service_clips::add_selection(ui, ws, state, &current, &indices, target);
    }
    // Onto another presentation (its row): copies, and the originals stay.
    if let Some(dest) = target.strip_prefix("file:") {
        match ui.native_pres_copy_slides(dest, &path, &cues) {
            Ok(ids) => {
                added(ui, ws, state, target, String::new());
                // The copies' ids change each time they're made again.
                let ids = Rc::new(RefCell::new(ids));
                let (dest, from) = (dest.to_string(), path.clone());
                let (ui1, state1, dest1, ids1) = (ui.clone(), state.clone(), dest.clone(), ids.clone());
                let (ui2, state2) = (ui.clone(), state.clone());
                super::menus::with_undo(
                    ws,
                    &format!("Copied {} to “{target_name}”", slides(n)),
                    move |ws| match ui1.native_pres_delete_slides(&dest1, &ids1.borrow()) {
                        Ok(()) => added(&ui1, ws, &state1, &format!("file:{dest1}"), format!("Took the copies out of “{}”", dest_name(&dest1))),
                        Err(e) => super::fail(ws, e.to_string()),
                    },
                    move |ws| match ui2.native_pres_copy_slides(&dest, &from, &cues) {
                        Ok(new) => {
                            *ids.borrow_mut() = new;
                            added(&ui2, ws, &state2, &format!("file:{dest}"), format!("Copied again to “{}”", dest_name(&dest)));
                        }
                        Err(e) => super::fail(ws, e.to_string()),
                    },
                );
            }
            Err(e) => super::fail(ws, e.to_string()),
        }
        return;
    }
    // Within the presentation: before or after a card (or, on the empty area, at the end).
    let Ok((_, _, deck)) = ui.native_deck(&current) else { return };
    let card = target.strip_prefix("card:").and_then(|i| i.parse::<usize>().ok());
    let (target_cue, after) = match card.and_then(|i| deck.get(i)) {
        Some(s) => (s.uuid.clone(), after),
        None => match deck.last() {
            Some(s) => (s.uuid.clone(), true),
            None => return,
        },
    };
    // Alt-drag: copies go where the slides would have, and the originals stay.
    if copy {
        let (picked, to) = (cues.clone(), target_cue.clone());
        super::keys::edit_slides(ui, ws, state, &path, &format!("Copied {}", slides(n)), |doc| {
            let mut sub = doc.clone();
            sub.slides.retain(|s| picked.contains(&s.id));
            let ids = doc.insert_slides_from(&sub, None)?;
            let now: Vec<String> = doc.slides.iter().map(|s| s.id.clone()).collect();
            doc.set_order(&churchshow::doc::block_move(&now, &ids, &to, after)?)?;
            Ok(ids)
        });
        return;
    }
    match ui.native_pres_move_slides(&path, &cues, &target_cue, after) {

        Ok(Some(before)) => {
            super::fill_library(ui, ws, state);
            repick(ui, ws, state, &cues);
            let Ok(order) = churchshow::doc::block_move(&before, &cues, &target_cue, after) else { return };
            put_back(ui, ws, state, path, cues, before, order, n);
        }
        Ok(None) => ws.set_status(format!("{} already there", if n == 1 { "It's" } else { "They're" }).into()),
        Err(e) => super::fail(ws, e.to_string()),
    }
}

/// A picture or video let go on slide `card`: asks, then it's the background of the slides `cues` in the
/// presentation at `path`. Cancel leaves the slides as they were.
#[allow(clippy::too_many_arguments)]
fn ask_slide_background(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, path: String, cues: Vec<String>, card: usize, src: &str, name: &str) {
    let q = if cues.len() > 1 { format!("Make “{name}” the background of the {} picked slides?\nTheir words show over it.", cues.len()) } else { format!("Make “{name}” the background of slide {}?\nIts words show over it.", card + 1) };
    let (ui, state, current, src, name) = (ui.clone(), state.clone(), current.to_string(), src.to_string(), name.to_string());
    super::menus::ask(ws, &q, "Make Background", move |ws| {
        let mut r = Ok(());
        for c in &cues {
            r = r.and(ui.native_pres_media_at(&path, &src, Some(c)));
        }
        state.borrow_mut().slide_picks.clear();
        match r {
            Ok(()) => {
                ui.invalidate(&format!("file:{path}"));
                added(&ui, ws, &state, &current, if cues.len() > 1 { format!("“{name}” is now the background of {} slides", cues.len()) } else { format!("“{name}” is now that slide's background") });
            }
            Err(e) => super::fail(ws, e.to_string()),
        }
    });
}

/// A move of slides in the presentation at `path` that can be undone (back to `before`) and done again (`order`).
#[allow(clippy::too_many_arguments)]
pub(super) fn put_back(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, path: String, cues: Vec<String>, before: Vec<String>, order: Vec<String>, n: usize) {
    let go = |to: Vec<String>, said: String| {
        let (ui, state, path, cues) = (ui.clone(), state.clone(), path.clone(), cues.clone());
        move |ws: &Workspace| match ui.native_pres_set_order(&path, &to) {
            Ok(()) => {
                super::fill_library(&ui, ws, &state);
                repick(&ui, ws, &state, &cues);
                ws.set_status(said.as_str().into());
            }
            Err(e) => super::fail(ws, e.to_string()),
        }
    };
    let (it, they) = if n == 1 { ("Slide is", "it was") } else { ("Slides are", "they were") };
    super::menus::with_undo(ws, &format!("Moved {}", slides(n)), go(before, format!("{it} back where {they}")), go(order, format!("Moved {} again", slides(n))));
}

/// A presentation's name from its path.
fn dest_name(path: &str) -> String {
    std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Slides dropped in Edit's list (cues in `src`): moved before or after a slide there.
fn drop_edit_slides(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, src: &str, target: &str, after: bool) {
    let moved: Vec<String> = serde_json::from_str(src).unwrap_or_default();
    let Some(target_cue) = target.strip_prefix("edcard:") else { return };
    let before: Vec<String> = ws.get_ed_slides().iter().map(|s| s.cue.to_string()).collect();
    let order = match churchshow::doc::block_move(&before, &moved, target_cue, after) {
        Ok(o) => o,
        Err(e) => return super::fail(ws, e.to_string()),
    };
    let n = moved.len();
    if order == before {
        return ws.set_status(format!("{} already there", if n == 1 { "It's" } else { "They're" }).into());
    }
    // (ed_change says what went wrong itself.)
    if super::ed_change(ui, ws, state, "slideorder", serde_json::json!({ "obj": order })).is_none() {
        return;
    }
    // Still in Edit: the same session; if it was left, straight on the saved presentation.
    let go = |to: Vec<String>, said: &'static str| {
        let (ui, state) = (ui.clone(), state.clone());
        move |ws: &Workspace| {
            if ws.get_editing() {
                // A failure is already on screen: not "back where they were".
                if super::ed_change(&ui, ws, &state, "slideorder", serde_json::json!({ "obj": to })).is_none() {
                    return;
                }
            } else if let Some(path) = state.borrow().edit_src.as_ref().and_then(|s| s.strip_prefix("file:")).map(str::to_string) {
                match ui.native_pres_set_order(&path, &to) {
                    Ok(()) => super::fill_library(&ui, ws, &state),
                    Err(e) => return super::fail(ws, e.to_string()),
                }
            }
            ws.set_status(said.into());
        }
    };
    super::menus::with_undo(ws, &format!("Moved {}", slides(n)), go(before, "Slides are back where they were"), go(order, "Slides moved again"));
}

/// Pictures and videos (`src`: their names and sources) dropped on a presentation: a slide each, in order.
fn drop_media_slides(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, path: &str, src: &str, pname: &str) {
    let items: Vec<serde_json::Value> = serde_json::from_str(src).unwrap_or_default();
    let paths: Vec<String> = items.iter().filter_map(|it| it["src"].as_str()?.strip_prefix("media:").map(str::to_string)).collect();
    match ui.native_pres_media_slides(path, &paths) {
        Ok(ids) => {
            added(ui, ws, state, &format!("file:{path}"), String::new());
            let label = format!("Added {} to “{pname}”", slides(ids.len()));
            let ids = Rc::new(RefCell::new(ids));
            let path = path.to_string();
            let (ui1, state1, path1, ids1) = (ui.clone(), state.clone(), path.clone(), ids.clone());
            let (ui2, state2) = (ui.clone(), state.clone());
            super::menus::with_undo(
                ws,
                &label,
                move |ws| match ui1.native_pres_delete_slides(&path1, &ids1.borrow()) {
                    Ok(()) => added(&ui1, ws, &state1, &format!("file:{path1}"), format!("Took them out of “{}”", dest_name(&path1))),
                    Err(e) => super::fail(ws, e.to_string()),
                },
                move |ws| match ui2.native_pres_media_slides(&path, &paths) {
                    Ok(new) => {
                        *ids.borrow_mut() = new;
                        added(&ui2, ws, &state2, &format!("file:{path}"), format!("Added them again to “{}”", dest_name(&path)));
                    }
                    Err(e) => super::fail(ws, e.to_string()),
                },
            );
        }
        Err(e) => super::fail(ws, e.to_string()),
    }
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy) {
    let panels = Rc::new(RefCell::new(Panels::default()));
    PANELS.with(|p| *p.borrow_mut() = Some(panels.clone()));

    // The lower tabs fill themselves when opened.
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_tab_changed(move |tab| {
            let Some(ws) = weak.upgrade() else { return };
            // Remembered for next time (like the regular workspace).
            ui.native_set_pref("bottom_tab", &tab.to_string());
            {
                let mut p = panels.borrow_mut();
                p.shown = match tab { 1 => p.verses_pick.clone(), 2 => p.song_pick.clone(), 3 => p.game_pick.clone(), _ => None };
                ws.set_can_add(p.shown.is_some());
            }
            match tab {
                0 => fill_media(&ui, &ws, &panels),
                3 => {
                    super::services::fill_trivia(&ws);
                    super::trivia::fill_games(&ws);
                    show_folder(&ui, &ws, &panels.borrow());
                }
                1 => {
                    if panels.borrow().bibles.is_empty() {
                        fill_bible(&ui, &ws, &panels);
                    }
                }
                2 => find_songs(&ui, &ws, &panels),
                4 => fill_audio(&ui, &ws),
                _ => {}
            }
        });
    }
    {
        // Library sync put in media folders or Bibles from another computer.
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_files_synced(move || {
            let Some(ws) = weak.upgrade() else { return };
            ui.native_bibles_synced();
            fill_media(&ui, &ws, &panels);
            super::trivia::fill_games(&ws);
            fill_audio(&ui, &ws);
            let loaded = !panels.borrow().bibles.is_empty();
            if loaded {
                fill_bible(&ui, &ws, &panels);
            }
        });
    }
    {
        // A song that was just imported: Lyrics, with it picked.
        let (ui, weak, panels) = (ui.clone(), ws.as_weak(), panels.clone());
        ws.on_show_song(move |id| {
            let Some(ws) = weak.upgrade() else { return };
            ws.set_song_query(SharedString::default());
            ws.set_tab(2);
            ws.invoke_tab_changed(2);
            pick_song(&ui, &ws, &mut panels.borrow_mut(), &id);
        });
    }
    fill_media(ui, ws, &panels);
    fill_audio(ui, ws);
    if let Some(tab) = ui.native_pref("bottom_tab").and_then(|t| t.parse::<i32>().ok()).filter(|t| (1..=4).contains(t)) {
        ws.set_tab(tab);
        ws.invoke_tab_changed(tab);
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_audio_bin_changed(move || {
            if let Some(ws) = weak.upgrade() {
                fill_audio(&ui, &ws);
            }
        });
    }
    {
        let (ui, proxy, weak) = (ui.clone(), proxy.clone(), ws.as_weak());
        ws.on_audio_click(move |path, live| {
            if let Some(ws) = weak.upgrade() {
                super::menus::clicked_file(&ws, "audio", &path);
                super::keys::set_area(super::shortcuts::Area::Audio);
            }
            // Playing: stop it. Otherwise: play it.
            if live {
                let _ = proxy.send_event(Ev::Cmd(crate::Cmd::ClearAudio));
                return;
            }
            match ui.native_media_event(&path) {
                Some(ev) => {
                    let _ = proxy.send_event(ev);
                }
                None => {
                    if let Some(ws) = weak.upgrade() {
                        ws.set_status("Can't play that file.".into());
                    }
                }
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_audio_remove(move |path| {
            let Some(ws) = weak.upgrade() else { return };
            let name = std::path::Path::new(path.as_str()).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let ui2 = ui.clone();
            confirm_remove(&ui, &ws, &format!("“{name}”"), move |ws| match ui2.native_unimport(&path, None) {
                Ok(()) => fill_audio(&ui2, ws),
                Err(e) => super::fail(ws, e.to_string()),
            });
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_import_audio(move || {
            let Some(ws) = weak.upgrade() else { return };
            ws.set_status("Choose audio files…".into());
            let (ui, weak) = (ui.clone(), ws.as_weak());
            std::thread::spawn(move || {
                let r = ui.native_import_media(true, "media").map_err(|e| e.to_string());
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ws) = weak.upgrade() else { return };
                    match r {
                        Ok(0) => ws.set_status("".into()),
                        Ok(n) => {
                            ws.set_status(format!("Added {n} file{}", if n == 1 { "" } else { "s" }).into());
                            ws.invoke_audio_bin_changed();
                        }
                        Err(e) => super::fail(&ws, e),
                    }
                });
            });
        });
    }

    // Scripture (like the regular workspace's bottom pane).
    let sc_timer = Rc::new(slint::Timer::default());
    {
        // Completing a reference (like the regular workspace).
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        let timer = Rc::new(slint::Timer::default());
        ws.on_bible_suggest(move |q| {
            let (ui, panels, weak) = (ui.clone(), panels.clone(), weak.clone());
            timer.start(slint::TimerMode::SingleShot, Duration::from_millis(120), move || {
                let Some(ws) = weak.upgrade() else { return };
                if ws.get_bible_query() != q || q.trim().chars().count() < 2 { return; }
                let ab = abbrev(&ws, &panels.borrow());
                if let Some(full) = super::scripture::completion(&ui, &ab, &q) {
                    ws.set_bible_sugg_for_bytes(q.len() as i32);
                    ws.set_bible_sugg_bytes(full.len() as i32);
                    ws.set_bible_sugg_for(q.clone());
                    ws.set_bible_sugg(full.into());
                }
            });
        });
    }
    {
        // Enter: look it up now.
        let (ui, panels, weak, timer) = (ui.clone(), panels.clone(), ws.as_weak(), sc_timer.clone());
        ws.on_bible_find(move || {
            timer.stop();
            if let Some(ws) = weak.upgrade() {
                search_now(&ui, &ws, &mut panels.borrow_mut());
            }
        });
    }
    {
        // Typing: "Searching…", then the lookup after a short pause.
        let (ui, panels, weak, timer) = (ui.clone(), panels.clone(), ws.as_weak(), sc_timer.clone());
        ws.on_bible_query_edited(move || {
            let Some(ws) = weak.upgrade() else { return };
            timer.stop();
            {
                let mut p = panels.borrow_mut();
                p.query = ws.get_bible_query().trim().to_string();
                p.searching = !p.query.is_empty();
                p.error.clear();
                p.label.clear();
                p.from_reference = false;
                p.picked.clear();
                p.anchor = None;
                p.rows.clear();
                p.rows_changed = true;
                if p.query.is_empty() {
                    // Back to the chapter that was open.
                    let c = p.chapter;
                    if p.book.is_some() && c > 0 {
                        load_chapter(&ui, &ws, &mut p, c);
                        return;
                    }
                }
                show_scripture(&ui, &ws, &mut p);
            }
            let (ui, panels, weak) = (ui.clone(), panels.clone(), weak.clone());
            timer.start(slint::TimerMode::SingleShot, Duration::from_millis(250), move || {
                if let Some(ws) = weak.upgrade() {
                    search_now(&ui, &ws, &mut panels.borrow_mut());
                }
            });
        });
    }
    {
        let (ui, panels, weak, timer) = (ui.clone(), panels.clone(), ws.as_weak(), sc_timer.clone());
        ws.on_bible_changed(move || {
            let Some(ws) = weak.upgrade() else { return };
            timer.stop();
            let abbrev = panels.borrow().bibles.get(ws.get_bible_index() as usize).map(|b| b.0.clone());
            let Some(a) = abbrev else { return };
            let mut prefs = ui.native_scripture_prefs();
            if !prefs.is_object() {
                prefs = serde_json::json!({});
            }
            prefs["op.sc.bible"] = serde_json::Value::String(a.clone()).to_string().into();
            let _ = ui.native_set_scripture_prefs(&prefs);
            let mut p = panels.borrow_mut();
            p.books = ui.native_bible_books(&a).unwrap_or_default();
            if !ws.get_bible_query().trim().is_empty() {
                search_now(&ui, &ws, &mut p);
            } else if p.book.is_some() {
                let c = p.chapter.max(1);
                load_chapter(&ui, &ws, &mut p, c);
            } else {
                show_scripture(&ui, &ws, &mut p);
            }
        });
    }
    {
        // A book: its first chapter.
        let (ui, panels, weak, timer) = (ui.clone(), panels.clone(), ws.as_weak(), sc_timer.clone());
        ws.on_book_click(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            timer.stop();
            let mut p = panels.borrow_mut();
            p.book = Some(i.max(0) as usize);
            load_chapter(&ui, &ws, &mut p, 1);
        });
    }
    {
        let (ui, panels, weak, timer) = (ui.clone(), panels.clone(), ws.as_weak(), sc_timer.clone());
        ws.on_chapter_click(move |c| {
            timer.stop();
            if let Some(ws) = weak.upgrade() {
                load_chapter(&ui, &ws, &mut panels.borrow_mut(), c.max(1) as u32);
            }
        });
    }
    {
        // Pressing a verse: picks it (Shift: a range, ⌘: adds or removes) and starts a
        // drag across verses; pressing one already picked keeps the pick to drag it away.
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_verse_click(move |i, toggle, range| {
            let Some(ws) = weak.upgrade() else { return };
            let i = i.max(0) as usize;
            let mut p = panels.borrow_mut();
            p.press_on_picked = None;
            match (range, p.anchor) {
                (true, Some(a)) => {
                    let mut base = if toggle { p.picked.clone() } else { BTreeSet::new() };
                    base.extend(a.min(i)..=a.max(i));
                    p.picked = base;
                }
                _ if toggle => {
                    if !p.picked.remove(&i) {
                        p.picked.insert(i);
                    }
                    p.anchor = Some(i);
                    p.vdrag = Some((i, p.picked.clone(), p.picked.contains(&i)));
                }
                _ if p.picked.contains(&i) => {
                    p.press_on_picked = Some(i);
                    return;
                }
                _ => {
                    p.picked = BTreeSet::from([i]);
                    p.anchor = Some(i);
                    p.vdrag = Some((i, BTreeSet::new(), true));
                }
            }
            set_verses(&ws, &mut p);
            pick_verses(&ui, &ws, &mut p);
        });
    }
    {
        // Dragging across verses picks them.
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_verse_drag_over(move |j| {
            let Some(ws) = weak.upgrade() else { return };
            let mut p = panels.borrow_mut();
            let Some((from, base, adding)) = p.vdrag.clone() else { return };
            let j = j.max(0) as usize;
            let mut sel = base;
            for x in from.min(j)..=from.max(j) {
                if adding {
                    sel.insert(x);
                } else {
                    sel.remove(&x);
                }
            }
            if sel != p.picked {
                p.picked = sel;
                set_verses(&ws, &mut p);
                pick_verses(&ui, &ws, &mut p);
            }
        });
    }
    {
        let panels = panels.clone();
        let (proxy, weak) = (proxy.clone(), ws.as_weak());
        ws.on_verse_release(move || {
            panels.borrow_mut().vdrag = None;
            if let Some(ws) = weak.upgrade() {
                send_live(&ws, &panels, &proxy);
            }
        });
    }
    {
        // A plain click on a verse picked among several (not dragged away) picks just it.
        let (ui, panels, weak, proxy) = (ui.clone(), panels.clone(), ws.as_weak(), proxy.clone());
        ws.on_verse_tap(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            let mut p = panels.borrow_mut();
            let i = i.max(0) as usize;
            if p.press_on_picked == Some(i) && p.picked.len() > 1 {
                p.picked = BTreeSet::from([i]);
                p.anchor = Some(i);
                set_verses(&ws, &mut p);
                pick_verses(&ui, &ws, &mut p);
            }
            // A press on a picked verse that didn't drag: it goes live now (a fresh pick went at release).
            let tapped = p.press_on_picked.take() == Some(i);
            drop(p);
            if tapped {
                send_live(&ws, &panels, &proxy);
            }
        });
    }
    {
        // Search results: click to pick (Shift: a range, ⌘: add or remove); the list stays.
        let (ui, panels, weak, proxy) = (ui.clone(), panels.clone(), ws.as_weak(), proxy.clone());
        ws.on_result_click(move |i, toggle, range| {
            let Some(ws) = weak.upgrade() else { return };
            let i = i.max(0) as usize;
            let mut p = panels.borrow_mut();
            match (range, p.anchor) {
                (true, Some(a)) => {
                    if !toggle {
                        p.picked.clear();
                    }
                    p.picked.extend(a.min(i)..=a.max(i));
                }
                _ if toggle => {
                    if !p.picked.remove(&i) {
                        p.picked.insert(i);
                    }
                    p.anchor = Some(i);
                }
                _ => {
                    p.picked = BTreeSet::from([i]);
                    p.anchor = Some(i);
                }
            }
            set_verses(&ws, &mut p);
            pick_verses(&ui, &ws, &mut p);
            drop(p);
            send_live(&ws, &panels, &proxy);
        });
    }
    {
        let proxy = proxy.clone();
        ws.on_resume(move || {
            let _ = proxy.send_event(Ev::Resume);
        });
    }
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_verse_select_all(move || {
            let Some(ws) = weak.upgrade() else { return };
            let mut p = panels.borrow_mut();
            p.picked = (0..p.rows.len()).collect();
            p.anchor = Some(0);
            set_verses(&ws, &mut p);
            pick_verses(&ui, &ws, &mut p);
        });
    }
    {
        let (panels, proxy) = (panels.clone(), proxy.clone());
        ws.on_scripture_show(move || {
            if let Some((src, _)) = panels.borrow().shown.clone().filter(|s| s.0.starts_with("scripture:")) {
                let _ = proxy.send_event(Ev::Open { src, slide: 0 });
            }
        });
    }

    // Dragging: what's dragged is kept here until it's dropped.
    let dragged: Rc<RefCell<Option<(String, String, String)>>> = Rc::new(RefCell::new(None));
    {
        let (ui, panels, dragged, weak, state) = (ui.clone(), panels.clone(), dragged.clone(), ws.as_weak(), state.clone());
        ws.on_drag_start(move |what, which| {
            let Some(ws) = weak.upgrade() else { return };
            let name_of = |p: &str| std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            // What the card that follows the pointer shows: where it started (and which row), how many, a picture, an icon.
            let mut hand = Hand { from: "words", index: -1, ..Default::default() };
            // (kind, source, name)
            let item = match what.as_str() {
                "verse" => {
                    hand.icon = "menu_book";
                    panels.borrow().shown.clone().map(|(src, name)| ("words".to_string(), src, name))
                }
                "game" => {
                    hand.icon = "quiz";
                    crate::triviagames::get(&which).map(|g| ("words".to_string(), g.src(), g.name))
                }
                "song" => {
                    hand.icon = "music_note";
                    let mut p = panels.borrow_mut();
                    let id = if which.is_empty() { ws.get_selected_song().to_string() } else { which.to_string() };
                    pick_song(&ui, &ws, &mut p, &id);
                    p.shown.clone().map(|(src, name)| ("words".to_string(), src, name))
                }
                // The song shown, or just its picked verses and choruses.
                "songpart" => {
                    hand.icon = "music_note";
                    panels.borrow().song_pick.clone().map(|(src, name)| ("words".to_string(), src, name))
                }
                "media" | "audio" => {
                    let media = what == "media";
                    hand.from = if media { "media" } else { "audio" };
                    hand.icon = if media { "image" } else { "music_note" };
                    if media {
                        if let Some((i, m)) = ws.get_media().iter().enumerate().find(|(_, m)| m.path.as_str() == which.as_str()) {
                            hand.index = i as i32;
                            hand.thumb = m.thumb.clone();
                            hand.icon = if m.what == "Video" { "movie" } else { "image" };
                        }
                    } else if let Some(i) = ws.get_audio().iter().position(|a| a.path.as_str() == which.as_str()) {
                        hand.index = i as i32;
                    }
                    // Several picked (this one too): all of them (for a playlist, like the regular workspace;
                    // pictures and videos also make a slide each on a presentation).
                    let picks = super::menus::file_picks(&what);
                    if picks.len() > 1 && picks.iter().any(|p| p.as_str() == which.as_str()) {
                        hand.count = picks.len();
                        let many: Vec<serde_json::Value> = picks.iter().map(|p| serde_json::json!({ "name": name_of(p), "src": format!("media:{p}") })).collect();
                        Some((if media { "manymedia" } else { "many" }.to_string(), serde_json::Value::Array(many).to_string(), format!("{} items", picks.len())))
                    } else {
                        Some(("media".to_string(), which.to_string(), name_of(which.as_str())))
                    }
                }
                "show" => {
                    hand.from = "lib";
                    hand.icon = "description";
                    hand.index = ws.get_entries().iter().position(|e| e.src == which).map_or(-1, |i| i as i32);
                    let picks = state.borrow().lib_picks.clone();
                    let name = |row: &str| ws.get_entries().iter().find(|e| e.src.as_str() == row).map(|e| e.name.to_string()).unwrap_or_default();
                    if picks.len() > 1 && picks.iter().any(|p| p.as_str() == which.as_str()) && picks.iter().all(|p| p.starts_with("file:")) {
                        hand.count = picks.len();
                        let entries: Vec<super::Entry> = ws.get_entries().iter().collect();
                        let many: Vec<serde_json::Value> = picks.iter().map(|p| serde_json::json!({ "name": entries.iter().find(|e| e.src.as_str() == p).map(|e| e.name.to_string()).unwrap_or_default(), "src": p })).collect();
                        Some(("many".to_string(), serde_json::Value::Array(many).to_string(), format!("{} presentations", picks.len())))
                    } else {
                        let (kind, src) = super::presentations::in_hand(&ui, which.as_str());
                        // Known by the presentation's name, also when one of its sections is in hand.
                        let row = if which.starts_with("file:") { which.to_string() } else { super::presentations::row_of(super::services::split(src.as_str()).0) };
                        Some((kind.to_string(), src, name(&row)))
                    }
                }
                // A slide card (or the picked ones) of the presentation shown.
                "slides" => {
                    let i: usize = which.parse().unwrap_or(0);
                    let current = state.borrow().current.clone().unwrap_or_default();
                    let Ok((_, _, deck)) = ui.native_deck(&current) else { return };
                    let picks: Vec<usize> = state.borrow().slide_picks.iter().copied().collect();
                    let held: Vec<usize> = if picks.len() > 1 && picks.contains(&i) { picks } else { vec![i] };
                    let cues: Vec<String> = held.iter().filter_map(|k| deck.get(*k).map(|s| s.uuid.clone())).collect();
                    if cues.is_empty() {
                        return;
                    }
                    hand = Hand { from: "slides", index: i as i32, count: held.len(), thumb: ws.get_slides().iter().find(|c| c.index == i as i32).map(|c| c.thumb).unwrap_or_default(), icon: "" };
                    // A playlist's or service's tiles go by their place: pictures and videos have no slide id
                    // (they'd all match), and the same presentation can be in the list twice.
                    let held_src = if current.starts_with("op:") { serde_json::to_string(&held) } else { serde_json::to_string(&cues) }.unwrap_or_default();
                    Some(("slides".to_string(), held_src, if held.len() > 1 { slides(held.len()) } else { format!("Slide {}", i + 1) }))
                }
                // A whole group of a service or playlist (by its header): it moves before or after another group.
                "group" => {
                    let i: usize = which.parse().unwrap_or(0);
                    let current = state.borrow().current.clone().unwrap_or_default();
                    let Ok((_, names, deck)) = ui.native_deck(&current) else { return };
                    let Some(slide) = deck.get(i) else { return };
                    let name = super::head_name(names.get(slide.item).map_or("", |n| n.as_str())).0;
                    hand = Hand { from: "group", index: i as i32, count: 1, thumb: ws.get_slides().iter().find(|c| c.index == i as i32).map(|c| c.thumb).unwrap_or_default(), icon: "" };
                    Some(("group".to_string(), i.to_string(), format!("“{name}”")))
                }
                // A tile of the lane open now: it moves within the lane.
                "lanetile" => {
                    let i: usize = which.parse().unwrap_or(0);
                    let Some(row) = ws.get_lane_rows().iter().find(|r| r.item == i as i32) else { return };
                    hand = Hand { from: "lanetile", index: i as i32, count: 1, thumb: row.thumb.clone(), icon: "" };
                    Some(("lanetile".to_string(), i.to_string(), row.name.to_string()))
                }
                // A slide in the editor's list (or the picked ones).
                "edit" => {
                    let all: Vec<super::EditSlide> = ws.get_ed_slides().iter().collect();
                    let Some(i) = all.iter().position(|s| s.cue == which) else { return };
                    let picks = state.borrow().ed_picks.clone();
                    let held: Vec<String> = if picks.len() > 1 && picks.iter().any(|c| c.as_str() == which.as_str()) { all.iter().filter(|s| picks.iter().any(|c| c.as_str() == s.cue.as_str())).map(|s| s.cue.to_string()).collect() } else { vec![which.to_string()] };
                    hand = Hand { from: "edit", index: i as i32, count: held.len(), thumb: all[i].thumb.clone(), icon: "" };
                    Some(("edit".to_string(), serde_json::to_string(&held).unwrap_or_default(), if held.len() > 1 { slides(held.len()) } else { format!("Slide {}", i + 1) }))
                }
                _ => None,
            };
            let Some(item) = item else { return };
            ws.set_drag_label(item.2.as_str().into());
            ws.set_drag_from(hand.from.into());
            ws.set_drag_from_index(hand.index);
            ws.set_drag_count(hand.count.max(1) as i32);
            ws.set_drag_thumb(hand.thumb);
            ws.set_drag_icon(hand.icon.into());
            // Presentations take verses, songs and media; playlists take anything.
            ws.set_drag_pres_ok(item.0 != "show" && item.0 != "many");
            ws.set_drag_media(item.0 == "media");
            // Pictures and videos in hand (from Media, or a service's own picture and video items) can
            // join an item's slides; the grid shows that over the item's box.
            let picture = |src: &str| matches!(into_slides(src), Some(super::drops::Into::Media(_)));
            let joins = match item.0.as_str() {
                "media" => picture(&format!("media:{}", item.1)),
                "manymedia" => serde_json::from_str::<Vec<serde_json::Value>>(&item.1).unwrap_or_default().iter().all(|it| picture(it["src"].as_str().unwrap_or(""))),
                "slides" => {
                    let current = state.borrow().current.clone().unwrap_or_default();
                    let held: Vec<usize> = serde_json::from_str(&item.1).unwrap_or_default();
                    current.starts_with("op:") && super::drops::held_pictures(&ui, &current, &held).is_some()
                }
                _ => false,
            };
            ws.set_drag_joins(joins);
            // Slides with words go anywhere among their own group's slides, its start and end too.
            let own = Some(()).filter(|_| item.0 == "slides").and_then(|()| {
                let held: Vec<usize> = serde_json::from_str(&item.1).ok()?;
                super::drops::held_group(&ui, state.borrow().current.as_deref()?, &held)
            });
            ws.set_drag_group(own.map_or(-1, |i| i as i32));
            ws.set_drop_src("".into());
            // The list was drawn again after the last drop: the box it aimed at can't say it's over.
            ws.set_box_aim("".into());
            ws.set_box_aim_join(-1);
            ws.set_join_item(-1);
            ws.set_onto_item(-1);
            ws.set_hover_card(-1);
            ws.set_drag_active(true);
            // Esc has the keys, to call the drag off.
            ws.invoke_take_keys();
            *dragged.borrow_mut() = Some(item);
        });
    }
    {
        // Esc: the drag (or a selection box) is called off.
        let (state, dragged, weak) = (state.clone(), dragged.clone(), ws.as_weak());
        ws.on_drag_cancel(move || {
            let Some(ws) = weak.upgrade() else { return };
            super::menus::cancel_box(&ws, &state);
            dragged.borrow_mut().take();
            ws.set_drag_active(false);
            ws.set_drop_src("".into());
        });
    }
    {
        let (ui, state, dragged, weak) = (ui.clone(), state.clone(), dragged.clone(), ws.as_weak());
        ws.on_card_zone(super::drops::card_zone);
        ws.on_box_zone(super::drops::box_zone);
        // What was in hand (its kind, source and name), let go on `target`.
        let land = Rc::new(move |ws: Workspace, (kind, src, name): (String, String, String), target: String, target_name: String, after: bool, onto: bool| {
            // A presentation's section that has no list yet: made now, unless its own slides were let go on it.
            let target = match target.strip_prefix("pres:") {
                Some(own) if kind == "slides" && state.borrow().current.as_deref() == Some(own) => return,
                Some(_) => match super::presentations::section_of_row(&ui, &target) {
                    Ok(row) => row,
                    Err(e) => return super::fail(&ws, e.to_string()),
                },
                None => target,
            };
            // Onto a lane's tab (or Main's): that tab opens, and what's in hand goes to its end.
            let target = match target.strip_prefix("lanetab:") {
                Some(tab) => {
                    ws.invoke_lane_tab(tab.into());
                    if super::screens::open_lane().map_or("".to_string(), |l| l.1) != tab {
                        return super::fail(&ws, "That lane isn't available any more. Click the service again and try once more.");
                    }
                    // Slides and groups of the service go to the lane (or section) by name.
                    match super::services::target(&state).filter(|_| kind == "slides" || kind == "group") {
                        Some(t) => format!("op:{t}"),
                        None => "slides:".to_string(),
                    }
                }
                None => target,
            };
            // On a group's title bar or the rest of its box: the whole group.
            let whole = target.starts_with("onto:");
            let (target, onto) = match target.strip_prefix("onto:") {
                Some(i) => (format!("card:{i}"), true),
                None => (target, onto),
            };
            // In a service: the gap between two items' boxes (a new item there), or inside an item's box
            // (into its slides), read as a card from here on.
            let (target, after, aim) = {
                let current = state.borrow().current.clone().unwrap_or_default();
                super::drops::aim(&ui, &current, &target, after)
            };
            let onto = onto && aim == super::drops::Aim::Card;
            // A presentation with sections of its own (or one of them): copied where it was let go.
            if kind == "list" {
                let current = state.borrow().current.clone().unwrap_or_default();
                let card = target.strip_prefix("card:").and_then(|i| i.parse::<usize>().ok()).filter(|_| super::screens::open_lane().is_none());
                let shown = target == "slides:" || target.starts_with("card:") || target.starts_with("lanetile:");
                let to = match target.strip_prefix("op:") {
                    Some(t) => Some(t.to_string()),
                    None if shown => super::services::target(&state),
                    None => None,
                };
                let Some(to) = to else { return super::fail(&ws, "Drop it on a service.") };
                let gap = card.and_then(|c| super::drops::gap_for(&ui, &state, &current, Some(c), after));
                return super::drops::send_list(&ui, &ws, &state, &src, &name, &to, gap);
            }
            let lane_tile = target.strip_prefix("lanetile:").and_then(|i| i.parse::<usize>().ok());
            // A lane tile: moved within its lane (before or after another tile, or to the end).
            if kind == "lanetile" {
                if lane_tile.is_some() || target == "slides:" {
                    super::drops::lane_move(&ui, &ws, &state, src.parse().unwrap_or(0), lane_tile, after);
                }
                return;
            }
            // Into the lane open now, before or after a tile.
            if let Some(tile) = lane_tile {
                let items: Vec<(String, String)> = match kind.as_str() {
                    "many" | "manymedia" => serde_json::from_str::<Vec<serde_json::Value>>(&src).unwrap_or_default().iter()
                        .map(|it| (it["name"].as_str().unwrap_or("").to_string(), it["src"].as_str().unwrap_or("").to_string())).collect(),
                    "media" => vec![(name.clone(), format!("media:{src}"))],
                    _ => vec![(name.clone(), src.clone())],
                };
                // Each one after the one before it, in order.
                for (k, (n, sr)) in items.iter().enumerate() {
                    super::drops::lane_insert(&ui, &ws, &state, Some(tile + k), after || k > 0, n, sr);
                }
                return;
            }
            let service_card = {
                let current = state.borrow().current.clone().unwrap_or_default();
                target.strip_prefix("card:").and_then(|i| i.parse::<usize>().ok()).filter(|_| current.starts_with("op:") && super::screens::open_lane().is_none()).map(|c| (current, c))
            };
            if target.is_empty() {
                return;
            }
            // A whole group: before or after the group it was dropped by (into that group's section).
            if kind == "group" {
                let current = state.borrow().current.clone().unwrap_or_default();
                let card = target.strip_prefix("card:").and_then(|i| i.parse::<usize>().ok());
                // On a section, a lane's tab or another service: all of its slides go there.
                let ask = super::places::unsure(&state).filter(|_| target == "slides:");
                if let (Some(t), Ok((_, _, deck))) = (target.strip_prefix("op:").map(str::to_string).or(ask), ui.native_deck(&current)) {
                    let item = |s: &crate::deck::Slide| s.service_item.as_ref().map_or(s.item, |x| x.position);
                    let Some(p) = src.parse::<usize>().ok().and_then(|i| deck.get(i)).map(&item) else { return };
                    let cards: Vec<usize> = deck.iter().enumerate().filter(|(_, s)| item(s) == p).map(|(i, _)| i).collect();
                    let (ui, state, seen) = (ui.clone(), state.clone(), super::services::Seen::now(&current));
                    return super::places::settle(&ws, &t, move |ws, target| if seen.still(ws) { super::drops::to_section(&ui, ws, &state, &current, &cards, target, false) });
                }
                if current.starts_with("op:") && (card.is_some() || target == "slides:") {
                    super::drops::move_items(&ui, &ws, &state, &current, &[src.parse().unwrap_or(0)], card, after);
                }
                return;
            }
            // Slides: moved within the presentation shown, or copied to another one (here or in Edit).
            if kind == "slides" {
                return drop_slides(&ui, &ws, &state, &src, &target, &target_name, after, aim);
            }
            if kind == "edit" {
                return drop_edit_slides(&ui, &ws, &state, &src, &target, after);
            }
            // Several pictures and videos on a presentation (its row, or the slides shown): a slide each, in pick order.
            let kind = if kind == "manymedia" {
                let current = state.borrow().current.clone().unwrap_or_default();
                let on_slides = target == "slides:" || target.starts_with("card:");
                match target.strip_prefix("file:").or(current.strip_prefix("file:").filter(|_| on_slides)) {
                    Some(path) => {
                        let title = if on_slides { ws.get_title_text().to_string() } else { target_name.clone() };
                        return drop_media_slides(&ui, &ws, &state, path, &src, &title);
                    }
                    None => "many".to_string(),
                }
            } else {
                kind
            };
            // Several at once into a playlist or service shown, between two of its cards.
            if let Some((current, card)) = service_card.as_ref().filter(|_| kind == "many" || kind == "manymedia") {
                let items: Vec<(String, String)> = serde_json::from_str::<Vec<serde_json::Value>>(&src).unwrap_or_default().iter()
                    .map(|it| (it["name"].as_str().unwrap_or("").to_string(), it["src"].as_str().unwrap_or("").to_string())).collect();
                // Between two slides of one item: pictures, videos and words go into its slides there. Pictures
                // and videos also join an item at either end of its slides, or anywhere in its box.
                let into: Option<Vec<super::drops::Into>> = items.iter().map(|(_, sr)| into_slides(sr)).collect();
                if let Some(into) = into {
                    let pictures = into.iter().all(|x| matches!(x, super::drops::Into::Media(_)));
                    if let Some((pos, off)) = super::drops::inside_item(&ui, current, *card, after, aim, pictures) {
                        return super::drops::insert_into_item(&ui, &ws, &state, current, pos, off, after, into, Vec::new());
                    }
                }
                let items = items.into_iter().map(|(n, sr)| (n, if kind == "manymedia" && !sr.contains(':') { format!("media:{sr}") } else { sr })).collect();
                return super::drops::insert_items(&ui, &ws, &state, current, *card, after, items);
            }
            // Several at once: only onto a playlist.
            if kind == "many" {
                let current = state.borrow().current.clone().unwrap_or_default();
                // The playlist's id (from its source; the name shown is only a label).
                // Onto the slides of a service: into the section shown on its own, if one is.
                let list = if let Some(key) = target.strip_prefix("op:") { Some(key.to_string()) } else if (target == "slides:" || target.starts_with("card:")) && current.starts_with("op:") { super::services::target(&state) } else { None };
                let Some(list) = list else { return super::fail(&ws, "Drop them on a service or one of its sections.") };
                let items = serde_json::from_str::<Vec<serde_json::Value>>(&src).unwrap_or_default().iter()
                    .map(|it| (it["name"].as_str().unwrap_or("").to_string(), it["src"].as_str().unwrap_or("").to_string())).collect();
                return super::places::add(&ui, &ws, &state, &list, items);
            }
            // A picture or video onto a presentation row: a new presentation there (before or after it).
            if kind == "media" && target.starts_with("file:") {
                let lib = ui.native_library();
                let index = lib["libraries"].as_array().into_iter().flatten().find_map(|l| l["presentations"].as_array()?.iter().position(|p| p["src"].as_str() == Some(target.as_str())));
                if let Some(i) = index {
                    let at = i + usize::from(ws.get_drop_after());
                    match ui.native_pres_from_media_at(&src, at) {
                        Ok(p) => {
                            let new_src = format!("file:{}", p.display());
                            let made = p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name.clone());
                            super::menus::fill(&ui, &ws, &state, false);
                            super::load_slides(&ui, &ws, &state, &new_src, &made);
                            ws.set_status(format!("New presentation “{made}”").into());
                        }
                        Err(e) => super::fail(&ws, e.to_string()),
                    }
                    return;
                }
            }
            // Onto the slides shown (like the regular workspace): a playlist takes it at the end; a
            // presentation takes words after a slide (or at the end) and media as a slide's background
            // (the picked slides' too) or a new slide.
            if target == "slides:" || target.starts_with("card:") {
                let current = state.borrow().current.clone().unwrap_or_default();
                let card = target.strip_prefix("card:").and_then(|i| i.parse::<usize>().ok());
                // Between two cards of a playlist or service (where the line shows), or onto one: a picture
                // or video becomes that item's background, or takes the place of a picture.
                if let Some((current, card)) = service_card.as_ref() {
                    if onto && kind == "media" {
                        // A slide of the presentation itself takes it as that slide's background.
                        let picks: Vec<usize> = state.borrow().slide_picks.iter().copied().collect();
                        let cards = if picks.len() > 1 && picks.contains(card) { picks } else { vec![*card] };
                        if let Some((path, cues)) = super::presentations::own_slides(&ui, current, &cards) {
                            return ask_slide_background(&ui, &ws, &state, current, path, cues, *card, &src, &name);
                        }
                        return super::drops::onto_item(&ui, &ws, &state, current, *card, &src, &name, whole);
                    }
                    let item_src = if kind == "media" { format!("media:{src}") } else { src.clone() };
                    // Between two slides of one item (two verses of a passage): into its slides there. A picture or
                    // video also joins an item at either end of its slides, or anywhere in its box.
                    if let Some(into) = into_slides(&item_src) {
                        let pictures = matches!(into, super::drops::Into::Media(_));
                        if let Some((pos, off)) = super::drops::inside_item(&ui, current, *card, after, aim, pictures) {
                            return super::drops::insert_into_item(&ui, &ws, &state, current, pos, off, after, vec![into], Vec::new());
                        }
                    }
                    return super::drops::insert_items(&ui, &ws, &state, current, *card, after, vec![(name.clone(), item_src)]);
                }
                if let Some(list) = super::services::target(&state).filter(|_| current.starts_with("op:")) {
                    let item_src = if kind == "media" { format!("media:{src}") } else { src.clone() };
                    return super::places::add(&ui, &ws, &state, &list, vec![(name, item_src)]);
                }
                let Some(path) = current.strip_prefix("file:").map(str::to_string) else {
                    return super::fail(&ws, "Select a service or presentation on the left first, then drop things into it.");
                };
                if !path.to_ascii_lowercase().ends_with(".bcog") {
                    return super::fail(&ws, "Church Show can only change its own presentations (.bcog).");
                }
                let pname = ws.get_title_text().to_string();
                let cue_of = |i: usize| ui.native_deck(&current).ok().and_then(|(_, _, sl)| sl.get(i).map(|s| s.uuid.clone()));
                // New slides land in the gap the line showed: after the card, or before it (after the one
                // before, or moved to the front when it's the first).
                let place = |n: usize| -> anyhow::Result<()> {
                    let Some(i) = card.filter(|_| !after) else { return Ok(()) };
                    if i > 0 || n == 0 {
                        return Ok(());
                    }
                    ui.invalidate(&current);
                    let (_, _, deck) = ui.native_deck(&current)?;
                    let new: Vec<String> = deck.iter().rev().take(n).rev().map(|s| s.uuid.clone()).collect();
                    let first = deck.first().map(|s| s.uuid.clone()).unwrap_or_default();
                    ui.native_pres_move_slides(&path, &new, &first, false).map(|_| ())
                };
                let result = match kind.as_str() {
                    "words" => {
                        let at = card.and_then(|i| if after { Some(i) } else { i.checked_sub(1) });
                        let cue = at.and_then(cue_of);
                        ui.native_pres_add_after(&path, &src, cue.as_deref())
                            .and_then(|n| place(n).map(|()| n))
                            .map(|n| format!("Added {name} to “{pname}” ({})", slides(n)))
                    }
                    // Onto a card's middle: asks first, then it's that slide's background (all the picked ones,
                    // when it's one of them). Cancel leaves the slides as they were.
                    "media" if onto && card.is_some() => {
                        let i = card.unwrap_or(0);
                        let picks: Vec<usize> = state.borrow().slide_picks.iter().copied().collect();
                        let many = picks.len() > 1 && picks.contains(&i);
                        let cues: Vec<String> = if many { picks.iter().filter_map(|k| cue_of(*k)).collect() } else { cue_of(i).into_iter().collect() };
                        return ask_slide_background(&ui, &ws, &state, &current, path.clone(), cues, i, &src, &name);
                    }
                    // Between cards: a new slide with it, where the line showed (past the last card: the end).
                    "media" => ui.native_pres_media(&path, &src).and_then(|()| match card {
                        Some(i) => {
                            ui.invalidate(&current);
                            let (_, _, deck) = ui.native_deck(&current)?;
                            let new = deck.last().map(|s| s.uuid.clone()).unwrap_or_default();
                            match deck.get(i).map(|s| s.uuid.clone()) {
                                Some(to) if to != new => ui.native_pres_move_slides(&path, &[new], &to, after).map(|_| ()),
                                _ => Ok(()),
                            }
                        }
                        None => Ok(()),
                    }).map(|()| format!("Added a slide with “{name}” to “{pname}”")),
                    _ => return super::fail(&ws, "Drop it on a service."),
                };
                match result {
                    Ok(msg) => added(&ui, &ws, &state, &current, msg),
                    Err(e) => super::fail(&ws, e.to_string()),
                }
                return;
            }
            // Onto an empty library: a new presentation from it.
            if target == "newpres:" {
                let made = match kind.as_str() {
                    "media" => ui.native_pres_from_media(&src).map(|p| format!("file:{}", p.display())),
                    "words" => ui.native_new_presentation(&src, &name),
                    _ => return ws.set_status("Drop a picture or video here to make a new presentation.".into()),
                };
                match made {
                    Ok(new_src) => {
                        let made_name = std::path::Path::new(new_src.trim_start_matches("file:")).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name.clone());
                        super::menus::fill(&ui, &ws, &state, false);
                        super::load_slides(&ui, &ws, &state, &new_src, &made_name);
                        ws.set_status(format!("New presentation “{made_name}”").into());
                    }
                    Err(e) => super::fail(&ws, e.to_string()),
                }
                return;
            }
            if let Some(list) = target.strip_prefix("op:") {
                let item_src = if kind == "media" { format!("media:{src}") } else { src };
                return super::places::add(&ui, &ws, &state, list, vec![(name, item_src)]);
            }
            let result = if let Some(path) = target.strip_prefix("file:") {
                match kind.as_str() {
                    "words" => ui.native_pres_add(path, &src).map(|n| format!("Added {name} to “{target_name}” ({})", slides(n))),
                    "media" => ui.native_pres_media(path, &src).map(|()| format!("Added a slide with “{name}” to “{target_name}”")),
                    _ => return,
                }
            } else {
                return;
            };
            match result {
                Ok(msg) => added(&ui, &ws, &state, &target, msg),
                Err(e) => super::fail(&ws, e.to_string()),
            }
        });
        ws.on_drag_drop(move || {
            let Some(ws) = weak.upgrade() else { return };
            let target = ws.get_drop_src().to_string();
            let target_name = ws.get_drop_name().to_string();
            let (after, onto) = (ws.get_drop_after(), ws.get_drop_on());
            ws.set_drag_active(false);
            ws.set_drop_src("".into());
            ws.set_drop_on(false);
            ws.set_hover_card(-1);
            let Some(held) = dragged.borrow_mut().take() else { return };
            // The label leaves the pointer first, and a message says it's working: saving the change can take a moment.
            let (weak, land) = (weak.clone(), land.clone());
            let busy = if matches!(held.0.as_str(), "slides" | "group" | "edit" | "lanetile") { "Moving…" } else { "Adding…" };
            ws.set_busy_text(busy.into());
            ws.set_status(if target.is_empty() { "" } else { busy }.into());
            let let_go = std::time::Instant::now();
            slint::Timer::single_shot(Duration::from_millis(40), move || {
                crate::slow("drop: waiting for the window", let_go);
                let step = std::time::Instant::now();
                crate::trail::start();
                if let Some(ws) = weak.upgrade() {
                    land(ws.clone_strong(), held, target, target_name, after, onto);
                    // Nothing changed, or a menu or question asks first.
                    if ws.get_status() == busy {
                        ws.set_status("".into());
                    }
                }
                crate::slow("drop", step);
                crate::trail::end(crate::is_slow(step));
            });
        });
    }

    // Lyrics: typing narrows the list after a short pause.
    let typing = Rc::new(slint::Timer::default());
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_songs_find(move || {
            let (ui, panels, weak) = (ui.clone(), panels.clone(), weak.clone());
            typing.start(slint::TimerMode::SingleShot, Duration::from_millis(250), move || {
                if let Some(ws) = weak.upgrade() {
                    find_songs(&ui, &ws, &panels);
                }
            });
        });
    }
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_song_click(move |id| {
            if let Some(ws) = weak.upgrade() {
                pick_song(&ui, &ws, &mut panels.borrow_mut(), &id);
            }
        });
    }
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_song_part(move |part, toggle, range| {
            if let Some(ws) = weak.upgrade() {
                pick_part(&ui, &ws, &mut panels.borrow_mut(), part.max(0) as usize, toggle, range);
            }
        });
    }
    {
        let (panels, proxy) = (panels.clone(), proxy.clone());
        ws.on_song_show(move |i| {
            if let Some((src, _)) = panels.borrow().shown.clone().filter(|s| s.0.starts_with("song:")) {
                let _ = proxy.send_event(Ev::Open { src, slide: i.max(0) as usize });
            }
        });
    }

    // The song editor.
    {
        let (weak, panels) = (ws.as_weak(), panels.clone());
        ws.on_song_new(move || {
            let Some(ws) = weak.upgrade() else { return };
            panels.borrow_mut().editing.clear();
            for f in [Workspace::set_sg_title, Workspace::set_sg_author, Workspace::set_sg_ccli, Workspace::set_sg_copyright, Workspace::set_sg_order, Workspace::set_sg_lyrics] {
                f(&ws, SharedString::default());
            }
            ws.set_sg_note("".into());
            ws.set_song_is_new(true);
            ws.set_song_editing(true);
        });
    }
    {
        let (weak, panels) = (ws.as_weak(), panels.clone());
        ws.on_song_edit(move || {
            let Some(ws) = weak.upgrade() else { return };
            let mut p = panels.borrow_mut();
            let Some(s) = p.songs.iter().find(|s| s.id == ws.get_selected_song().as_str()).cloned() else { return };
            p.editing = s.id.clone();
            ws.set_sg_title(s.title.into());
            ws.set_sg_author(s.author.into());
            ws.set_sg_ccli(s.ccli.into());
            ws.set_sg_copyright(s.copyright.into());
            ws.set_sg_order(s.order.into());
            ws.set_sg_lyrics(s.lyrics.into());
            ws.set_sg_note("".into());
            ws.set_song_is_new(false);
            ws.set_song_editing(true);
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_song_cancel(move || {
            if let Some(ws) = weak.upgrade() {
                ws.set_song_editing(false);
            }
        });
    }
    {
        let (ui, panels, weak, state) = (ui.clone(), panels.clone(), ws.as_weak(), state.clone());
        ws.on_song_save(move || {
            let Some(ws) = weak.upgrade() else { return };
            // As long as the regular workspace's fields allow (too long: said, not cut).
            for (what, value, most) in [("title", ws.get_sg_title(), 200), ("words & music by", ws.get_sg_author(), 200), ("CCLI song number", ws.get_sg_ccli(), 40), ("copyright", ws.get_sg_copyright(), 300), ("song order", ws.get_sg_order(), 300)] {
                if value.trim().chars().count() > most {
                    ws.set_sg_note(format!("The {what} can be at most {most} letters.").into());
                    return;
                }
            }
            let song = churchshow::library::Song {
                id: panels.borrow().editing.clone(),
                title: ws.get_sg_title().trim().to_string(),
                author: ws.get_sg_author().trim().to_string(),
                ccli: ws.get_sg_ccli().trim().to_string(),
                copyright: ws.get_sg_copyright().trim().to_string(),
                order: ws.get_sg_order().trim().to_string(),
                lyrics: ws.get_sg_lyrics().to_string(),
            };
            if song.title.is_empty() {
                ws.set_sg_note("Give the song a title.".into());
                return;
            }
            match ui.native_song_save(&song) {
                Ok(id) => {
                    ws.set_song_editing(false);
                    find_songs(&ui, &ws, &panels);
                    ws.set_status(format!("Saved “{}”", song.title).into());
                    pick_song(&ui, &ws, &mut panels.borrow_mut(), &id);
                    // Services and playlists show the song as it is now.
                    ui.invalidate("op:");
                    if state.borrow().current.as_deref().is_some_and(|c| c.starts_with("op:")) {
                        super::fill_library(&ui, &ws, &state);
                    }
                }
                Err(e) => ws.set_sg_note(e.to_string().into()),
            }
        });
    }
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_song_delete(move || {
            let Some(ws) = weak.upgrade() else { return };
            // Asks first (like the regular workspace).
            let title = ws.get_sg_title().trim().to_string();
            let (ui, panels) = (ui.clone(), panels.clone());
            super::menus::ask(&ws, &format!("Delete “{title}” from your songs?\nServices and presentations that use it keep their copy."), "Delete", move |ws| {
            let id = panels.borrow().editing.clone();
            match ui.native_song_delete(&id) {
                Ok(()) => {
                    ws.set_song_editing(false);
                    ws.set_selected_song("".into());
                    ws.set_song_title("".into());
                    ws.set_song_slides(ModelRc::new(VecModel::<Verse>::default()));
                    let mut p = panels.borrow_mut();
                    p.shown = None;
                    p.song_pick = None;
                    drop(p);
                    ws.set_can_add(false);
                    find_songs(&ui, ws, &panels);
                    ws.set_status(format!("Deleted “{title}”").into());
                }
                Err(e) => ws.set_sg_note(e.to_string().into()),
            }
            });
        });
    }

    // Media: a folder shows its files; a click plays one.
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_folder_click(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            let Some(place) = panels.borrow().lib_rows.get(i.max(0) as usize).cloned() else { return };
            open_place(&ui, &ws, &panels, place);
        });
    }
    // The Library as tiles or a list (remembered).
    ws.set_media_list(ui.native_pref("media_view").as_deref() == Some("list"));
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_media_view_changed(move || {
            let Some(ws) = weak.upgrade() else { return };
            ui.native_set_pref("media_view", if ws.get_media_list() { "list" } else { "tiles" });
        });
    }
    {
        // The back arrow (or the Library tab again): the folder tiles.
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_lib_back(move || {
            let Some(ws) = weak.upgrade() else { return };
            // One person's files go back to Shared with me; everything else to the start.
            let to = if matches!(panels.borrow().media_place, Place::Person(_)) && ws.get_tab() == 0 { Place::Shared } else { Place::Home };
            open_place(&ui, &ws, &panels, to);
        });
    }
    {
        // The left side: My Library, Shared with me, or one person.
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_lib_side_click(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            let to = match i {
                0 => Place::Home,
                1 => Place::Shared,
                n => match panels.borrow().shared.get((n - 2).max(0) as usize) {
                    Some(x) => Place::Person(x.space.clone()),
                    None => return,
                },
            };
            open_place(&ui, &ws, &panels, to);
        });
    }
    {
        // Right-click a folder: import into it, or rename it (Church Show's own folders).
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_folder_menu(move |i, x, y| {
            let Some(ws) = weak.upgrade() else { return };
            let (id, name, local) = {
                let p = panels.borrow();
                // Only your own folders and the built-in file folders have a menu.
                let id = match p.lib_rows.get(i.max(0) as usize) {
                    Some(Place::Folder(id)) => id.clone(),
                    Some(Place::Kind(_)) => ROOT.to_string(),
                    _ => return,
                };
                let Some(at) = p.folders.iter().position(|f| f.0 == id) else { return };
                (id.clone(), p.folders[at].1.clone(), id != ROOT && p.folder_local.get(at).copied().unwrap_or(false))
            };
            let mut items = vec![super::menus::item("Import into This Folder…", move |ws: &Workspace| {
                ws.invoke_folder_click(i);
                ws.invoke_import_media();
            })];
            if local {
                let del = (ui.clone(), panels.clone(), id.clone(), name.clone());
                let (ui, panels) = (ui.clone(), panels.clone());
                items.push(super::menus::item("Rename Folder…", move |ws: &Workspace| {
                    super::menus::prompt(ws, "Rename media folder:", &name, move |ws, new_name| {
                        match ui.native_media_folder(&id, Some(&new_name)) {
                            Ok(_) => fill_media(&ui, ws, &panels),
                            Err(e) => super::fail(ws, e.to_string()),
                        }
                    });
                }));
                let (ui, panels, id, name) = del;
                items.push(super::menus::item("Delete Folder…", move |ws: &Workspace| {
                    let (ui, panels, id) = (ui.clone(), panels.clone(), id.clone());
                    super::menus::ask(ws, &format!("Delete the folder “{name}”?\nThe files in it stay in your Library. The folder is deleted on all your computers."), "Delete Folder", move |ws| {
                        match ui.native_delete_media_folder(&id) {
                            Ok(()) => {
                                let mut p = panels.borrow_mut();
                                if matches!(&p.media_place, Place::Folder(f) if *f == id) {
                                    p.media_place = Place::Home;
                                }
                                drop(p);
                                fill_media(&ui, ws, &panels);
                            }
                            Err(e) => super::fail(ws, e.to_string()),
                        }
                    });
                }));
            }
            super::menus::open_menu(&ws, x, y, items);
        });
    }
    {
        // The hover ✕ on a file: off this list (the file stays).
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_media_remove(move |path| {
            let Some(ws) = weak.upgrade() else { return };
            let name = std::path::Path::new(path.as_str()).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let (ui2, panels) = (ui.clone(), panels.clone());
            confirm_remove(&ui, &ws, &format!("“{name}”"), move |ws| match unimport_shown(&ui2, &path) {
                Ok(()) => fill_media(&ui2, ws, &panels),
                Err(e) => super::fail(ws, e.to_string()),
            });
        });
    }
    {
        let (ui, state, proxy, weak) = (ui.clone(), state.clone(), proxy.clone(), ws.as_weak());
        ws.on_media_click(move |path| match {
            if PLACE_OPENED.get().is_some_and(|opened| second_click(opened.elapsed())) {
                return;
            }
            // A PDF opens like a presentation: its pages as slides.
            if churchshow::pdfpages::is_pdf(std::path::Path::new(path.as_str())) {
                if let Some(ws) = weak.upgrade() {
                    super::menus::clicked_file(&ws, "media", &path);
                    super::keys::set_area(super::shortcuts::Area::Media);
                    let name = std::path::Path::new(path.as_str()).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                    super::load_slides(&ui, &ws, &state, &format!("media:{path}"), &name);
                }
                return;
            }
            if let Some(ws) = weak.upgrade() {
                super::menus::clicked_file(&ws, "media", &path);
                super::keys::set_area(super::shortcuts::Area::Media);
                if ws.get_media().iter().any(|m| m.path == path && m.online) {
                    ws.set_status("Downloading from the cloud — it will play once it's here.".into());
                }
            }
            ui.native_media_event(&path)
        } {
            Some(ev) => {
                let _ = proxy.send_event(ev);
            }
            None => {
                if let Some(ws) = weak.upgrade() {
                    ws.set_status("Can't play that file.".into());
                }
            }
        });
    }

    // Add to a playlist or presentation.
    {
        let (ui, state, panels, weak) = (ui.clone(), state.clone(), panels.clone(), ws.as_weak());
        ws.on_add_open(move |only, what, x, y| {
            let Some(ws) = weak.upgrade() else { return };
            let item = if what == "show" {
                let src = state.borrow().current.clone();
                // A presentation goes by its own name, with its sections when it has any.
                src.map(|s| match super::presentations::row_of(&s) {
                    row if row != s => ("show".to_string(), super::presentations::sectioned(&ui, &row).unwrap_or_else(|| row.clone()), dest_name(row.trim_start_matches("file:"))),
                    _ => ("show".to_string(), s, ws.get_title_text().to_string()),
                })
            } else {
                panels.borrow().shown.clone().map(|(s, n)| ("words".to_string(), s, n))
            };
            if item.is_none() {
                return;
            }
            // A service (its sections) or a playlist.
            if only == 1 {
                let Some((_, src, name)) = item else { return };
                return super::places::open_at(&ws, &state, x, y, super::places::putting(&ui, &state, vec![(name, src)]));
            }
            let t = targets(&ui, &ws, &state);
            ws.set_targets(ModelRc::new(VecModel::from(t.clone())));
            let mut p = panels.borrow_mut();
            p.targets = t;
            p.adding = item;
            ws.set_add_x(x);
            ws.set_add_y(y);
            ws.set_naming(0);
            ws.set_adding(true);
        });
    }
    {
        let (panels, weak) = (panels.clone(), ws.as_weak());
        ws.on_new_playlist(move || {
            let Some(ws) = weak.upgrade() else { return };
            panels.borrow_mut().adding = None;
            open_new_service(&ws);
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_svc_pick_template(move |index| {
            if let Some(ws) = weak.upgrade() {
                super::templates::pick_service_template(&ws, index, &service_name(&ws));
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_svc_pick_library(move |index| {
            if let Some(ws) = weak.upgrade() {
                super::templates::pick_service_library(&ws, index, &service_name(&ws));
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_svc_pick_day(move |n| {
            let Some(ws) = weak.upgrade() else { return };
            // A name still the old day's suggestion follows the new day.
            let suggested = ws.get_new_name() == service_name(&ws).as_str();
            if n != NO_DATE {
                let day = first_day() + chrono::Duration::days(n as i64);
                DAYS.with_borrow_mut(|d| d.picked = Some(day));
            }
            ws.set_svc_day(n);
            if suggested {
                ws.set_new_name(service_name(&ws).into());
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_svc_shift(move |weeks| {
            let Some(ws) = weak.upgrade() else { return };
            DAYS.with_borrow_mut(|d| d.week += weeks as i64);
            show_days(&ws);
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_add_cancel(move || {
            if let Some(ws) = weak.upgrade() {
                ws.set_adding(false);
                ws.set_naming(0);
                super::places::take_waiting();
            }
        });
    }
    {
        let (ui, state, panels, weak) = (ui.clone(), state.clone(), panels.clone(), ws.as_weak());
        ws.on_add_pick(move |i| {
            let Some(ws) = weak.upgrade() else { return };
            let (target, item) = {
                let p = panels.borrow();
                (p.targets.get(i as usize).cloned(), p.adding.clone())
            };
            let (Some(t), Some((kind, src, name))) = (target, item) else { return };
            let result = match t.kind {
                4 => {
                    ws.set_new_name(name.as_str().into());
                    ws.set_naming(t.kind);
                    return;
                }
                2 if kind == "words" => {
                    let pname = t.name.trim_start_matches("End of “").trim_end_matches('”').to_string();
                    ui.native_pres_add(&t.path, &src).map(|n| (format!("file:{}", t.path), format!("Added {name} to the end of “{pname}” ({})", slides(n))))
                }
                5 => {
                    // Into the presentation open in Edit, after the slide shown there.
                    ws.set_adding(false);
                    ws.invoke_ed_action("addsource".into(), serde_json::json!({ "src": src, "name": name }).to_string().into());
                    return;
                }
                _ => return,
            };
            ws.set_adding(false);
            match result {
                Ok((target, msg)) => added(&ui, &ws, &state, &target, msg),
                Err(e) => super::fail(&ws, e.to_string()),
            }
        });
    }
    {
        let (ui, state, panels, weak) = (ui.clone(), state.clone(), panels.clone(), ws.as_weak());
        ws.on_add_name_done(move || {
            let Some(ws) = weak.upgrade() else { return };
            if ws.get_naming() == WHEN {
                return save_service_when(&ui, &ws, &state);
            }
            let new_name = ws.get_new_name().trim().to_string();
            if new_name.is_empty() {
                return;
            }
            let item = panels.borrow().adding.clone();
            if ws.get_naming() == 5 {
                match ui.native_new_media_folder(&new_name, true) {
                    Ok(id) => {
                        ws.set_adding(false);
                        ws.set_naming(0);
                        open_place(&ui, &ws, &panels, Place::Folder(id));
                        ws.set_status("Folder created. Drop files on it or use Import.".into());
                    }
                    Err(e) => super::fail(&ws, e.to_string()),
                }
                return;
            }
            if ws.get_naming() == 3 {
                // New Service: made, then opened.
                let (date, time, start) = new_service_choice(&ws);
                let template = super::templates::selected_service_template(&ws);
                let made = ui.native_service_create(
                    &new_name, date.as_deref(), time.as_deref(), start,
                    template.as_ref(),
                    super::templates::service_team(&ws),
                );
                match made {
                    Ok(s) => {
                        ws.set_adding(false);
                        ws.set_naming(0);
                        let src = format!("op:{s}");
                        let what = if date.is_some() { "service" } else { "playlist" };
                        added(&ui, &ws, &state, &src, format!("New {what} “{}”", super::playlists::pl_label(&s)));
                        super::load_slides(&ui, &ws, &state, &src, "");
                        // What New Service was opened for goes in now (it asks which section).
                        if let Some(put) = super::places::take_waiting() {
                            put(&ws, &s);
                        }
                    }
                    Err(e) => super::fail(&ws, e.to_string()),
                }
                return;
            }
            let result = match (ws.get_naming(), item) {
                (4, Some((kind, src, _))) if kind == "words" => ui.native_new_presentation(&src, &new_name).map(|_| format!("New presentation “{new_name}”")),
                _ => return,
            };
            match result {
                Ok(msg) => {
                    ws.set_adding(false);
                    ws.set_naming(0);
                    added(&ui, &ws, &state, "", msg);
                }
                Err(e) => super::fail(&ws, e.to_string()),
            }
        });
    }
    // Trivia: saved games. A click picks one (for Add to and dragging), a double-click shows it.
    {
        let (panels, weak) = (panels.clone(), ws.as_weak());
        ws.on_game_click(move |id| {
            let Some(ws) = weak.upgrade() else { return };
            let Some(g) = crate::triviagames::get(&id) else { return };
            let pick = Some((g.src(), g.name.clone()));
            let mut p = panels.borrow_mut();
            p.game_pick = pick.clone();
            p.shown = pick;
            ws.set_can_add(true);
            ws.set_game_sel(id);
        });
    }
    {
        let proxy = proxy.clone();
        ws.on_game_show(move |id| {
            if let Some(g) = crate::triviagames::get(&id) {
                let _ = proxy.send_event(Ev::Open { src: g.src(), slide: 0 });
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_game_new(move || {
            if let Some(ws) = weak.upgrade() {
                super::trivia::new_game(&ui, &ws);
            }
        });
    }
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_game_menu(move |id, x, y| {
            let Some(ws) = weak.upgrade() else { return };
            super::submenu::begin();
            let Some(g) = crate::triviagames::get(&id) else { return };
            let id = id.to_string();
            let mut items = Vec::new();
            {
                let id = id.clone();
                items.push(super::menus::item("Show", move |ws: &Workspace| ws.invoke_game_show(id.as_str().into())));
            }
            items.push(super::places::add_menu(&state, "Add to Service", true, super::places::putting(&ui, &state, vec![(g.name.clone(), g.src())])));
            {
                let (ui, id) = (ui.clone(), id.clone());
                items.push(super::menus::item("Edit Game…", move |ws: &Workspace| super::trivia::edit_game(&ui, ws, &id)));
            }
            {
                let (id, name) = (id.clone(), g.name.clone());
                items.push(super::menus::item("Rename…", move |ws: &Workspace| {
                    let id = id.clone();
                    super::menus::prompt(ws, "Rename trivia game:", &name, move |ws, new_name| {
                        let saved = crate::triviagames::get(&id).ok_or_else(|| anyhow::anyhow!("That game was deleted.")).and_then(|g| crate::triviagames::save(crate::triviagames::Game { name: new_name, ..g }));
                        match saved {
                            Ok(_) => super::trivia::fill_games(ws),
                            Err(e) => super::fail(ws, e.to_string()),
                        }
                    });
                }));
            }
            {
                let id = id.clone();
                items.push(super::menus::item("Duplicate", move |ws: &Workspace| match crate::triviagames::duplicate(&id) {
                    Ok(g) => {
                        super::trivia::fill_games(ws);
                        ws.invoke_game_click(g.id.as_str().into());
                    }
                    Err(e) => super::fail(ws, e.to_string()),
                }));
            }
            items.push(super::menus::line());
            {
                let (ui, name) = (ui.clone(), g.name.clone());
                items.push(super::menus::item("Delete…", move |ws: &Workspace| {
                    let id = id.clone();
                    let question = if ui.account.view().signed_in {
                        format!("Delete “{name}”?\nIt's deleted on all your computers. Services that already have it keep their copy.")
                    } else {
                        format!("Delete “{name}”?\nServices that already have it keep their copy.")
                    };
                    super::menus::ask(ws, &question, "Delete", move |ws| match crate::triviagames::delete(&id) {
                        Ok(()) => {
                            ws.set_game_sel("".into());
                            super::trivia::fill_games(ws);
                        }
                        Err(e) => super::fail(ws, e.to_string()),
                    });
                }));
            }
            super::menus::open_menu(&ws, x, y, items);
        });
    }
    // Trivia: Edit Questions opens the church's own questions.
    {
        let weak = ws.as_weak();
        ws.on_trivia_questions(move || {
            if let Some(ws) = weak.upgrade() {
                super::settings::open_at(&ws, super::settings::page::TRIVIA);
            }
        });
    }
    // Media: a new folder, and importing pictures and videos into the one shown.
    {
        let weak = ws.as_weak();
        ws.on_new_folder(move || {
            if let Some(ws) = weak.upgrade() {
                ws.set_new_name("New Folder".into());
                ws.set_naming(5);
                ws.set_adding(true);
            }
        });
    }
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_import_media(move || {
            let Some(ws) = weak.upgrade() else { return };
            let folder = { let p = panels.borrow(); p.folders.get(p.folder).map(|f| f.0.clone()).unwrap_or_else(|| "media".into()) };
            ws.set_status("Choose pictures, videos or PDFs…".into());
            // The file picker waits, then the files are copied in: on a worker.
            let (ui, weak) = (ui.clone(), ws.as_weak());
            std::thread::spawn(move || {
                let r = ui.native_import_media(false, &folder).map_err(|e| e.to_string());
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ws) = weak.upgrade() else { return };
                    match r {
                        Ok(0) => ws.set_status("".into()),
                        Ok(n) => {
                            ws.set_status(format!("Added {n} file{}", if n == 1 { "" } else { "s" }).into());
                            ws.set_tab(0);
                            ws.invoke_tab_changed(0);
                        }
                        Err(e) => super::fail(&ws, e),
                    }
                });
            });
        });
    }
    // Lyrics: import .txt files as songs.
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_import_songs(move || {
            let Some(ws) = weak.upgrade() else { return };
            ws.set_status("Choose lyrics files (.txt) to add…".into());
            let (ui, weak) = (ui.clone(), ws.as_weak());
            std::thread::spawn(move || {
                let (added, errors) = ui.native_import_songs();
                let last = added.last().and_then(|v| v["id"].as_str().map(str::to_string));
                let n = added.len();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ws) = weak.upgrade() else { return };
                    ws.set_song_query("".into());
                    ws.set_tab(2);
                    ws.invoke_tab_changed(2);
                    if let Some(id) = last {
                        ws.invoke_song_click(id.into());
                    }
                    ws.set_status(if n > 0 {
                        format!("Added {n} song{}{}", if n == 1 { "" } else { "s" }, if errors.is_empty() { String::new() } else { format!(" — {} couldn't be read", errors.len()) })
                    } else {
                        errors.first().cloned().unwrap_or_else(|| "No songs added".into())
                    }.into());
                });
            });
        });
    }

    // Popovers.
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_open_pop(move |kind, x, y| {
            let Some(ws) = weak.upgrade() else { return };
            let styles: Vec<(String, String)> = ui.native_styles().into_iter().map(|(n, p)| (n.trim_start_matches("Template: ").to_string(), p)).collect();
            let index = |path: Option<&str>| path.and_then(|p| styles.iter().position(|s| s.1 == p)).map_or(0, |i| i as i32 + 1);
            ws.set_style_names(ModelRc::new(VecModel::from(std::iter::once("Default look".to_string()).chain(styles.iter().map(|s| s.0.clone())).map(SharedString::from).collect::<Vec<_>>())));
            match kind.as_str() {
                "verses" => {
                    // A playlist's scripture item ("item:<list>:<k>"): its own choices; else the defaults.
                    let item = ws.get_route_src().strip_prefix("item:").and_then(|r| r.rsplit_once(':')).and_then(|(list, k)| {
                        let lib = ui.native_library();
                        let it = super::playlists::listed_items(&lib, list).get(k.parse::<usize>().ok()?)?.clone();
                        serde_json::from_str::<serde_json::Value>(it["src"].as_str()?.strip_prefix("scripture:")?).ok()
                    });
                    match item {
                        Some(spec) => {
                            let o = &spec["options"];
                            ws.set_sv_per(o["per_slide"].as_u64().unwrap_or(1) as i32);
                            ws.set_sv_numbers(o["numbers"].as_bool() != Some(false));
                            ws.set_sv_reference(o["reference"].as_bool() != Some(false));
                            ws.set_sv_version(o["version"].as_bool() != Some(false));
                            ws.set_sv_style(index(spec["template"].as_str()));
                        }
                        None => {
                            let (o, style) = super::settings::verse_choices(&ui);
                            ws.set_sv_per(o.per_slide as i32);
                            ws.set_sv_numbers(o.numbers);
                            ws.set_sv_reference(o.reference);
                            ws.set_sv_version(o.version);
                            ws.set_sv_style(index(style.as_deref()));
                        }
                    }
                }
                "songs" => {
                    let (style, lines) = song_display(&ui);
                    ws.set_song_style(index(style.as_deref()));
                    ws.set_song_lines(lines as i32);
                }
                _ => return,
            }
            panels.borrow_mut().styles = styles;
            ws.set_pop_x(x);
            ws.set_pop_y(y);
            ws.set_pop(kind);
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_close_pop(move || {
            if let Some(ws) = weak.upgrade() {
                ws.set_pop("".into());
            }
        });
    }
    {
        let (ui, panels, weak, state) = (ui.clone(), panels.clone(), ws.as_weak(), state.clone());
        ws.on_verses_apply(move || {
            let Some(ws) = weak.upgrade() else { return };
            let style = { let p = panels.borrow(); (ws.get_sv_style() as usize).checked_sub(1).and_then(|i| p.styles.get(i)).map(|s| s.1.clone()).unwrap_or_default() };
            // A playlist's scripture item: that item changes (like the regular workspace).
            if let Some((list, k)) = ws.get_route_src().strip_prefix("item:").and_then(|r| r.rsplit_once(':')).map(|(l, k)| (l.to_string(), k.parse::<usize>().unwrap_or(0))) {
                let lib = ui.native_library();
                let Some(it) = super::playlists::listed_items(&lib, &list).get(k).cloned() else { return };
                let Some(mut spec) = it["src"].as_str().and_then(|s| s.strip_prefix("scripture:")).and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok()) else { return };
                spec["options"] = serde_json::json!({ "per_slide": ws.get_sv_per(), "numbers": ws.get_sv_numbers(), "reference": ws.get_sv_reference(), "version": ws.get_sv_version() });
                spec["template"] = if style.is_empty() { serde_json::Value::Null } else { style.clone().into() };
                let r = spec["reference"].as_str().unwrap_or("").to_string();
                let name = if ws.get_sv_reference() && ws.get_sv_version() { format!("{r} ({})", spec["bible"].as_str().unwrap_or("")) } else { r.clone() };
                let old = it["name"].as_str().unwrap_or("").to_string();
                let name = if old.starts_with(&r) { name } else { old };
                let op = format!("op:{list}");
                let done = super::services::recorded(&ui, &ws, &state, &op, &format!("Changed how {r} is shown"), || {
                    ui.native_playlist_change("update", serde_json::json!({ "playlist": list, "index": k, "name": name, "src": format!("scripture:{spec}") }))?;
                    ui.invalidate(&op);
                    if state.borrow().current.as_deref() == Some(op.as_str()) {
                        super::load_slides(&ui, &ws, &state, &op, &list);
                    }
                    Ok(())
                });
                if done {
                    ws.set_pop("".into());
                }
                return;
            }
            let mut prefs = ui.native_scripture_prefs();
            super::settings::set_pref(&mut prefs, "per", ws.get_sv_per().into());
            super::settings::set_pref(&mut prefs, "nums", ws.get_sv_numbers().into());
            super::settings::set_pref(&mut prefs, "refline", ws.get_sv_reference().into());
            super::settings::set_pref(&mut prefs, "ver", ws.get_sv_version().into());
            super::settings::set_pref(&mut prefs, "style", style.into());
            match ui.native_set_scripture_prefs(&prefs) {
                Ok(()) => {
                    ws.set_pop("".into());
                    pick_verses(&ui, &ws, &mut panels.borrow_mut());
                    ws.set_status("Scripture display updated".into());
                }
                Err(e) => super::fail(&ws, e.to_string()),
            }
        });
    }
    {
        let (ui, panels, weak) = (ui.clone(), panels.clone(), ws.as_weak());
        ws.on_song_display(move |style, lines| {
            let Some(ws) = weak.upgrade() else { return };
            let path = { let p = panels.borrow(); (style as usize).checked_sub(1).and_then(|i| p.styles.get(i)).map(|s| s.1.clone()).unwrap_or_default() };
            ui.native_set_pref("lyrics_style", &path);
            ui.native_set_pref("lyrics_lines", &lines.to_string());
            ws.set_song_style(style);
            ws.set_song_lines(lines);
            let id = ws.get_selected_song().to_string();
            if !id.is_empty() {
                pick_song(&ui, &ws, &mut panels.borrow_mut(), &id);
            }
        });
    }
    // The Scripture pane's Screens button: the Screens submenu for Scripture.
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_screens_menu(move |x, y| {
            let Some(ws) = weak.upgrade() else { return };
            super::menus::open_screens_menu(&ui, &ws, &state, x, y, super::submenu::Target::Scripture, "Scripture");
        });
    }
    scripture_dots(ui, ws);
}

/// `naming` for the Date and Time window.
const WHEN: i32 = 7;
/// `svc-day` for No date (a playlist).
const NO_DATE: i32 = 14;

/// The two weeks of days New Service and Date and Time show.
#[derive(Default)]
struct Days {
    /// Weeks from this one to the first week shown (below 0: past ones).
    week: i64,
    picked: Option<chrono::NaiveDate>,
    /// Date and Time: the service being changed.
    service: String,
}

thread_local! {
    static DAYS: RefCell<Days> = RefCell::new(Days::default());
}

fn first_day() -> chrono::NaiveDate {
    chrono::Local::now().date_naive() + chrono::Duration::weeks(DAYS.with_borrow(|d| d.week))
}

/// The weeks from this one to the one `day` is in (counted from `today`).
fn weeks_to(today: chrono::NaiveDate, day: chrono::NaiveDate) -> i64 {
    (day - today).num_days().div_euclid(7)
}

/// The day picked, or None for No date.
fn picked_day(ws: &Workspace) -> Option<chrono::NaiveDate> {
    DAYS.with_borrow(|d| d.picked).filter(|_| ws.get_svc_day() != NO_DATE)
}

/// The name suggested for a new service on the day picked.
fn service_name(ws: &Workspace) -> String {
    picked_day(ws).map_or_else(|| "Playlist".into(), |d| format!("{} Service", d.format("%A")))
}

/// Shows two weeks of days, with the picked one lit when it's among them.
fn show_days(ws: &Workspace) {
    let (first, today) = (first_day(), chrono::Local::now().date_naive());
    let week = |w: i64| -> Vec<super::SvcDay> {
        (0..7)
            .map(|i| {
                let d = first + chrono::Duration::days(w * 7 + i);
                let top = if d == today { "Today".to_string() } else { d.format("%a").to_string() };
                super::SvcDay { top: top.into(), num: d.format("%-d").to_string().into() }
            })
            .collect()
    };
    ws.set_svc_week0(ModelRc::new(VecModel::from(week(0))));
    ws.set_svc_week1(ModelRc::new(VecModel::from(week(1))));
    let last = first + chrono::Duration::days(13);
    ws.set_svc_range(format!("{} to {}", first.format("%b %-d"), last.format("%b %-d, %Y")).into());
    ws.set_svc_earlier(ws.get_naming() == WHEN || DAYS.with_borrow(|d| d.week) > 0);
    if ws.get_svc_day() != NO_DATE {
        let at = picked_day(ws).map(|d| (d - first).num_days()).filter(|n| (0..14).contains(n));
        ws.set_svc_day(at.map_or(-1, |n| n as i32));
    }
}

/// Opens New Service: the next two weeks to pick from, next Sunday picked.
pub(super) fn open_new_service(ws: &Workspace) {
    use chrono::Datelike;
    super::places::take_waiting();
    let today = chrono::Local::now().date_naive();
    let sunday = today + chrono::Duration::days((7 - today.weekday().num_days_from_sunday() as i64) % 7);
    DAYS.replace(Days { picked: Some(sunday), ..Default::default() });
    ws.set_naming(3);
    ws.set_svc_day(0);
    show_days(ws);
    ws.set_svc_time("10:30 AM".into());
    ws.set_svc_start(0);
    let sections: Vec<String> = crate::servicesections::read().into_iter().map(|s| s.name).collect();
    ws.set_svc_sections(if sections.is_empty() { String::new() } else { format!("{}.", sections.join(", ")) }.into());
    ws.set_new_name(service_name(ws).into());
    super::templates::new_service_options(ws, &service_name(ws));
    ws.set_adding(true);
}

/// Date and Time…: another day or start time for a service.
pub(super) fn open_service_when(ws: &Workspace, id: &str) {
    let Some(list) = crate::oplist::find(id) else { return };
    let picked = list.date.as_deref().and_then(crate::oplist::day);
    let today = chrono::Local::now().date_naive();
    DAYS.replace(Days { week: picked.map_or(0, |d| weeks_to(today, d)), picked, service: id.to_string() });
    ws.set_naming(WHEN);
    ws.set_svc_day(0);
    show_days(ws);
    ws.set_svc_time(list.time.as_deref().map(crate::oplist::clock_label).unwrap_or_default().into());
    ws.set_prompt_text(list.name.as_str().into());
    ws.set_adding(true);
}

/// Saves Date and Time (one Undo). A time that can't be read keeps the window open.
fn save_service_when(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let id = DAYS.with_borrow(|d| d.service.clone());
    let Some(date) = picked_day(ws).map(|d| d.format("%Y-%m-%d").to_string()) else { return ws.set_status("Pick a day for the service.".into()) };
    let time = ws.get_svc_time().to_string();
    if super::services::change(ui, ws, state, &format!("op:{id}"), "Changed the date and time", |l| l.set_when(&date, &time)) {
        ws.set_adding(false);
        ws.set_naming(0);
    }
}

pub(super) fn service_templates_changed(ws: &Workspace) {
    if ws.get_naming() == 3 {
        super::templates::service_options_changed(ws, &service_name(ws));
    }
}

/// What New Service has picked: (day, start time, how it starts).
fn new_service_choice(ws: &Workspace) -> (Option<String>, Option<String>, crate::oplist::Start) {
    let date = picked_day(ws).map(|d| d.format("%Y-%m-%d").to_string());
    let time = date.as_ref().map(|_| ws.get_svc_time().to_string()).filter(|t| !t.trim().is_empty());
    // A playlist (no day) starts empty.
    let start = match ws.get_svc_start() {
        _ if date.is_none() => crate::oplist::Start::Empty,
        1 => crate::oplist::Start::Last,
        2 => crate::oplist::Start::Empty,
        _ => crate::oplist::Start::Sections,
    };
    (date, time, start)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_double_click_on_a_folder_does_not_play_the_file_under_the_pointer() {
        let ms = std::time::Duration::from_millis;
        assert!(super::second_click(ms(150)));
        // Windows allows half a second between the two clicks.
        assert!(super::second_click(ms(500)));
        assert!(!super::second_click(ms(700)));
    }

    #[test]
    fn date_and_time_opens_on_the_weeks_the_service_is_in() {
        let d = |s: &str| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        let today = d("2026-12-27");
        for (day, weeks) in [("2026-12-27", 0), ("2027-01-02", 0), ("2027-01-03", 1), ("2026-12-26", -1), ("2026-12-20", -1), ("2026-12-19", -2)] {
            assert_eq!(super::weeks_to(today, d(day)), weeks, "{day}");
        }
    }

    #[test]
    fn library_sorts_files_by_type_and_your_folders_keep_their_own() {
        use super::{Panels, Place};
        let f = |path: &str, kind: &str| serde_json::json!({"path": path, "kind": kind});
        let p = Panels {
            folders: vec![
                ("media".into(), "Media".into(), vec![f("/a.png", "image"), f("/b.mp4", "video"), f("/c.pdf", "pdf")]),
                ("easter".into(), "Easter".into(), vec![f("/a.png", "image"), f("/d.jpg", "image")]),
            ],
            ..Default::default()
        };
        let paths = |place: Place| p.files(&place).iter().map(|m| m["path"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        // A file in two folders shows once in Backgrounds.
        assert_eq!(paths(Place::Kind("image")), ["/a.png", "/d.jpg"]);
        assert_eq!(paths(Place::Kind("video")), ["/b.mp4"]);
        assert_eq!(paths(Place::Kind("pdf")), ["/c.pdf"]);
        assert_eq!(paths(Place::Folder("easter".into())), ["/a.png", "/d.jpg"]);
        assert!(paths(Place::Lyrics).is_empty());
        // The lower panel's tab follows the place; files keep the last files view.
        assert_eq!(p.place(2), Place::Lyrics);
        // Media starts on the folder tiles, which hold no files of their own.
        assert_eq!(p.place(0), Place::Home);
        assert!(paths(Place::Home).is_empty());
        assert_eq!(Place::from_key(&Place::Home.key()), Some(Place::Home));
        assert_eq!(Place::from_key(&Place::Folder("easter".into()).key()), Some(Place::Folder("easter".into())));
        assert_eq!(Place::from_key("kind:pdf"), Some(Place::Kind("pdf")));
        assert_eq!(Place::from_key("kind:zzz"), None);
    }

    #[test]
    fn storage_sizes_read_like_people_write_them() {
        assert_eq!(super::size_text(512), "512 bytes");
        assert_eq!(super::size_text(67_200), "67.2 KB");
        assert_eq!(super::size_text(425_700_000), "425.7 MB");
        assert_eq!(super::size_text(1_200_000_000), "1.2 GB");
    }

    #[test]
    fn picked_verses_join_into_runs() {
        let r = |b: &str, c, v| (b.to_string(), c, v, String::new());
        let rows = [r("John", 3, 16), r("John", 3, 17), r("John", 3, 19), r("Romans", 8, 28)];
        assert_eq!(super::refs(&rows.iter().collect::<Vec<_>>()), "John 3:16-17; John 3:19; Romans 8:28");
    }
}
