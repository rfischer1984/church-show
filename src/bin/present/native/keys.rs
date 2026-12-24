//! What the keyboard does in the native window: which pane has it (library, slides, the
//! pictures and videos panel), selecting and moving the selection, copy and paste, the
//! shortcut sheet. Which key is which shortcut is in `shortcuts.rs`.

use super::menus::{self, Ui};
use super::shortcuts::{self, Act, Area, Ctx, Dir, Press};
use super::{State, Workspace};
use crate::Ev;
use crate::proxy::Proxy;
use slint::{ComponentHandle, Model, SharedString};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

const MAC: bool = cfg!(target_os = "macos");
/// How wide a slide is shown when it hasn't been made bigger or smaller.
const NORMAL_WIDTH: f32 = 220.0;

/// What Copy took.
#[derive(Clone)]
enum Clip {
    /// The slides as they were when copied or cut (a presentation holding just those), so a cut's
    /// slides can still be pasted after they've left their presentation.
    Slides(churchshow::doc::Doc),
    /// Things that can go on a playlist or service: (name, source).
    Items(Vec<(String, String)>),
}

thread_local! {
    static AREA: Cell<Area> = const { Cell::new(Area::Slides) };
    static CLIP: RefCell<Option<Clip>> = const { RefCell::new(None) };
    /// A pane was given the keyboard by a click or Tab (until then the arrows are the show's, even with Shift).
    static CLAIMED: Cell<bool> = const { Cell::new(false) };
    /// The row each list's arrows are at (the end of the selection that Shift grows).
    static FILE_LEAD: RefCell<HashMap<&'static str, usize>> = RefCell::new(HashMap::new());
}

/// A click in a pane, or Tab, gives it the keyboard.
pub(super) fn set_area(a: Area) {
    AREA.with(|c| c.set(a));
    CLAIMED.with(|c| c.set(true));
}

fn area() -> Area {
    AREA.with(Cell::get)
}

/// The keys as this system writes them: "Ctrl+Delete" on Windows, "⌘⌫" on a Mac.
pub(super) fn show(win: &str) -> String {
    shortcuts::keys_for(MAC, win)
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy) {
    {
        let (ui, state, proxy, weak) = (ui.clone(), state.clone(), proxy.clone(), ws.as_weak());
        ws.on_shortcut(move |text, ctrl, shift, alt, plain| {
            let Some(ws) = weak.upgrade() else { return false };
            let ctx = Ctx { editing: ws.get_editing(), overlay: ws.get_overlay_open(), plain_focus: plain, area_claimed: CLAIMED.with(Cell::get) };
            // A quick action's own shortcut first: Settings refuses one the window already uses, and some
            // of the window's Ctrl keys ignore Alt (Ctrl+Alt+1 would otherwise be Ctrl+1).
            if !ctx.editing && !ctx.overlay {
                let key = key_name(&text);
                let hit = super::quick::shown(&ui).into_iter().find(|a| crate::quickactions::Shortcut::parse(&a.shortcut).is_some_and(|s| s.matches(&key, ctrl, shift, alt)));
                if let Some(a) = hit {
                    super::quick::run(&ui, &state, &proxy, &a);
                    return true;
                }
            }
            match shortcuts::map(&Press { text: &text, ctrl, shift, alt }, &ctx) {
                Some(act) => run(&ui, &ws, &state, &proxy, act),
                None => false,
            }
        });
    }
    {
        let weak = ws.as_weak();
        ws.on_keys_search(move |query| {
            let Some(ws) = weak.upgrade() else { return };
            let rows: Vec<super::KeyRow> = shortcuts::sheet(MAC, &query).into_iter().map(|l| super::KeyRow { group: l.group, keys: l.keys.into(), what: l.what.into() }).collect();
            ws.set_key_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
        });
    }
}

/// The key as a quick action's shortcut names it: "F5" for the function keys, else the text itself.
fn key_name(text: &str) -> String {
    use slint::platform::Key;
    let f = [Key::F1, Key::F2, Key::F3, Key::F4, Key::F5, Key::F6, Key::F7, Key::F8, Key::F9, Key::F10, Key::F11, Key::F12];
    let mut c = text.chars();
    match (c.next(), c.next()) {
        (Some(ch), None) => f.iter().position(|k| char::from(*k) == ch).map_or_else(|| text.to_string(), |i| format!("F{}", i + 1)),
        _ => text.to_string(),
    }
}

/// Does what the shortcut asks. True when the key was used.
fn run(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy, act: Act) -> bool {
    let say = |text: &str| ws.set_status(text.into());
    let menu = |id: &str| {
        let _ = proxy.send_event(Ev::Menu(id.into()));
    };
    let editing = ws.get_editing();
    // In Edit only these apply; the rest are for the slides and lists of Show. Undo and Redo are
    // Show's (what was done to slides and the library): in Edit a field has its own, and the
    // history could put a presentation back over what Edit changed.
    if editing && !matches!(act, Act::NewPresentation | Act::NewService | Act::FindLibrary | Act::Import | Act::Scripture | Act::Lyrics | Act::Close | Act::Sheet | Act::Menu(_) | Act::Duplicate) {
        return false;
    }
    match act {
        Act::Sheet => {
            ws.set_keys_open(!ws.get_keys_open());
            true
        }
        Act::Close => ws.invoke_close_top(),
        Act::Undo => {
            menus::undo_step(ws);
            true
        }
        Act::Redo => {
            menus::redo_step(ws);
            true
        }
        Act::NewPresentation => {
            menus::new_presentation(ui, ws, state);
            true
        }
        Act::NewService => {
            ws.invoke_new_playlist();
            true
        }
        Act::FindLibrary => {
            menu("find");
            true
        }
        Act::Import => {
            menu("import_pres");
            true
        }
        Act::Scripture => {
            if ws.global::<super::ScriptureData>().get_open() {
                ws.invoke_focus_scripture();
            } else {
                ws.invoke_open_scripture(false);
            }
            true
        }
        Act::Lyrics => {
            ws.set_tab(2);
            ws.invoke_tab_changed(2);
            true
        }
        Act::Menu(id) => {
            menu(id);
            true
        }
        Act::Bigger | Act::Smaller | Act::Normal => {
            let w = match act {
                Act::Bigger => ws.get_thumb_width() + 30.0,
                Act::Smaller => ws.get_thumb_width() - 30.0,
                _ => NORMAL_WIDTH,
            }
            .clamp(150.0, 420.0);
            ws.set_thumb_width(w);
            ws.invoke_thumb_size_done();
            true
        }
        Act::NextArea(back) => {
            let mut next = area().next(back);
            // Under the Audio tab the panel holds the audio list.
            if next == Area::Media && ws.get_tab() == 4 {
                next = Area::Audio;
            }
            set_area(next);
            if next == Area::Media && ws.get_tab() != 0 {
                ws.set_tab(0);
                ws.invoke_tab_changed(0);
            }
            ws.set_kb_area(match next { Area::Library => 0, Area::Slides => 1, Area::Media => 2, Area::Audio => 3 });
            ws.set_kb_seq(ws.get_kb_seq() + 1);
            ws.invoke_take_keys();
            true
        }
        Act::SelectAll => select_all(ws, state),
        Act::Move(d) => nav(ws, state, d, false),
        Act::Grow(d) => nav(ws, state, d, true),
        Act::Enter => enter(ui, ws, state),
        Act::Rename => {
            if !menus::library_action(ui, ws, state, &["Rename"]) {
                say("Select a playlist or presentation in the library first.");
            }
            true
        }
        Act::Trash => {
            if !menus::library_action(ui, ws, state, &["Remove", "Delete"]) {
                say("Only Church Show presentations and your own playlists can be removed.");
            }
            true
        }
        Act::Copy => copy(ui, ws, state),
        Act::Cut => {
            if area() != Area::Slides || own_current(ui, ws, state).is_none() || !copy(ui, ws, state) {
                return false;
            }
            remove_slides(ui, ws, state, "Cut")
        }
        Act::Paste => paste(ui, ws, state),
        Act::Duplicate => {
            if editing {
                if ws.get_ed_selected() >= 0 {
                    ws.invoke_ed_action("duplicatebox".into(), SharedString::default());
                } else {
                    ws.invoke_ed_duplicate_slide();
                }
                return true;
            }
            duplicate_slides(ui, ws, state)
        }
        Act::MoveSlides(d) => move_slides(ui, ws, state, d),
        Act::Remove => match area() {
            Area::Slides => remove_slides(ui, ws, state, "Removed"),
            Area::Library => {
                say(&format!("{} removes a library item.", show("Ctrl+Delete")));
                true
            }
            _ => false,
        },
    }
}

// ------------------------------------------------------------------ the slides

/// Deleting every slide of a group in a presentation's own list.
pub(super) const LAST_IN_GROUP: &str = "A group needs at least one slide. To take the group out, right-click it and choose Remove from Presentation.";

/// The Church Show presentation the slide keys change: (the source shown, its file). In a presentation's own list,
/// the one the chosen slides are in.
fn own_current(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) -> Option<(String, String)> {
    let src = state.borrow().current.clone()?;
    if src.starts_with("op:") {
        let (path, _) = super::presentations::own_slides(ui, &src, &chosen_slides(ws, state))?;
        return Some((src, path));
    }
    let path = src.strip_prefix("file:").filter(|p| p.to_ascii_lowercase().ends_with(".bcog"))?.to_string();
    Some((src, path))
}

/// The slides the keys work on: the ones picked, else the one the arrows are at (their places in the list).
fn chosen_slides(ws: &Workspace, state: &Rc<RefCell<State>>) -> Vec<usize> {
    let st = state.borrow();
    let n = ws.get_slides().row_count();
    let mut v: Vec<usize> = st.slide_picks.iter().copied().collect();
    if v.is_empty() && let Some(i) = st.slide_lead.or(st.slide_anchor).or(st.last_slide) {
        v.push(i);
    }
    v.retain(|i| *i < n);
    v
}

fn cues_of(ui: &Ui, state: &Rc<RefCell<State>>, places: &[usize]) -> Vec<String> {
    let Some(src) = state.borrow().current.clone() else { return vec![] };
    let Ok((_, _, deck)) = ui.native_deck(&src) else { return vec![] };
    places.iter().filter_map(|i| deck.get(*i)).map(|s| s.uuid.clone()).collect()
}

/// Picks these slides (by id) after the list was shown again.
fn select_cues(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, cues: &[String]) {
    let Some(src) = state.borrow().current.clone() else { return };
    let Ok((_, _, deck)) = ui.native_deck(&src) else { return };
    let places: Vec<usize> = deck.iter().enumerate().filter(|(_, s)| cues.contains(&s.uuid)).map(|(i, _)| i).collect();
    {
        let mut st = state.borrow_mut();
        st.slide_anchor = places.first().copied();
        st.slide_lead = places.last().copied();
        st.slide_picks = places.into_iter().collect();
    }
    menus::paint_picks(ws, state);
}

/// Changes the presentation shown, on disk, with Undo and Redo (the whole presentation is kept for both).
/// `change` returns the ids to leave picked.
pub(super) fn edit_slides(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, path: &str, label: &str, change: impl FnOnce(&mut churchshow::doc::Doc) -> anyhow::Result<Vec<String>>) -> bool {
    match ui.native_pres_change(path, change) {
        Ok((before, after, ids)) => {
            super::fill_library(ui, ws, state);
            select_cues(ui, ws, state, &ids);
            // Puts `to` back, but only while the file is still `expect` (what this change left, or found):
            // otherwise a later edit would be erased, so it refuses and forgets this presentation's history.
            let go = |to: churchshow::doc::Doc, expect: churchshow::doc::Doc, said: String, cant: &'static str| {
                let (ui, state, path, ids) = (ui.clone(), state.clone(), path.to_string(), ids.clone());
                move |ws: &Workspace| match ui.native_pres_replace(&path, &to, &expect) {
                    Ok(()) => {
                        super::fill_library(&ui, ws, &state);
                        select_cues(&ui, ws, &state, &ids);
                        ws.set_status(said.as_str().into());
                    }
                    Err(e) => match e.downcast_ref::<crate::ui::ChangedSince>() {
                        Some(c) => {
                            menus::forget_presentation(&path);
                            ws.set_status(format!("{c} — can't {cant}").into());
                        }
                        None => super::fail(ws, e.to_string()),
                    },
                }
            };
            let (undo, redo) = (go(before.clone(), after.clone(), format!("{label}: undone"), "undo that"), go(after, before, format!("{label}: done again"), "do that again"));
            menus::with_undo_for(ws, Some(path), label, undo, redo);
            true
        }
        Err(e) => {
            super::fail(ws, e.to_string());
            true
        }
    }
}

/// Delete (and Cut): takes the chosen slides out of the presentation; Undo brings them back.
fn remove_slides(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, verb: &str) -> bool {
    let Some((src, path)) = own_current(ui, ws, state) else {
        ws.set_status("Slides can be removed from a Church Show presentation. In a service, right-click the item.".into());
        return true;
    };
    let places = chosen_slides(ws, state);
    let cues = cues_of(ui, state, &places);
    if cues.is_empty() {
        return false;
    }
    let own = format!("file:{path}");
    let total = if src.starts_with("op:") { ui.native_deck(&src).map_or(0, |(_, _, deck)| deck.iter().filter(|s| s.source == own).count()) } else { ws.get_slides().row_count() };
    if cues.len() >= total {
        ws.set_status(if src.starts_with("op:") { LAST_IN_GROUP } else { "A presentation needs at least one slide." }.into());
        return true;
    }
    let first = places.first().copied().unwrap_or(0);
    let label = format!("{verb} {}", super::panels::slides(cues.len()));
    let done = edit_slides(ui, ws, state, &path, &label, |doc| {
        for c in &cues {
            doc.delete(c)?;
        }
        Ok(vec![])
    });
    // The arrows stay where the slides were.
    let mut st = state.borrow_mut();
    let left = ws.get_slides().row_count().saturating_sub(1);
    let at = first.min(left);
    st.slide_anchor = Some(at);
    st.slide_lead = Some(at);
    done
}

fn duplicate_slides(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) -> bool {
    let Some((_, path)) = own_current(ui, ws, state) else {
        ws.set_status("Slides can be duplicated in a Church Show presentation.".into());
        return true;
    };
    let cues = cues_of(ui, state, &chosen_slides(ws, state));
    if cues.is_empty() {
        return false;
    }
    let label = format!("Duplicated {}", super::panels::slides(cues.len()));
    edit_slides(ui, ws, state, &path, &label, |doc| cues.iter().map(|c| doc.duplicate(c)).collect())
}

/// Ctrl+Alt+arrows: the chosen slides one place earlier (Left, Up) or later (Right, Down).
fn move_slides(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, d: Dir) -> bool {
    let Some((src, path)) = own_current(ui, ws, state) else {
        ws.set_status("Slides move in a Church Show presentation.".into());
        return true;
    };
    let places = chosen_slides(ws, state);
    let (Some(&lo), Some(&hi)) = (places.iter().min(), places.iter().max()) else { return false };
    let Ok((_, _, deck)) = ui.native_deck(&src) else { return false };
    let later = matches!(d, Dir::Right | Dir::Down);
    let cues: Vec<String> = places.iter().filter_map(|i| deck.get(*i)).map(|s| s.uuid.clone()).collect();
    // The slide just outside the block, on the side it moves to.
    let target = if later { deck.get(hi + 1) } else { lo.checked_sub(1).and_then(|i| deck.get(i)) };
    // In a presentation's own list slides move within their group.
    let Some(target) = target.filter(|t| deck.get(lo).is_some_and(|s| s.item == t.item)) else {
        ws.set_status(if later { "Already last" } else { "Already first" }.into());
        return true;
    };
    match ui.native_pres_move_slides(&path, &cues, &target.uuid, later) {
        Ok(Some(before)) => {
            super::fill_library(ui, ws, state);
            super::panels::repick(ui, ws, state, &cues);
            if cues.len() == 1 {
                select_cues(ui, ws, state, &cues);
            }
            let Ok(order) = churchshow::doc::block_move(&before, &cues, &target.uuid, later) else { return true };
            super::panels::put_back(ui, ws, state, path, cues, before, order, places.len());
        }
        Ok(None) => ws.set_status("Already there".into()),
        Err(e) => super::fail(ws, e.to_string()),
    }
    true
}

// ------------------------------------------------------------------ copy and paste

/// A copy sets the clipboard's text too, so a picture copied from another app earlier isn't pasted instead.
fn mark_clipboard() {
    if std::env::var_os("OPENPRESENTER_NATIVE_STEPS").is_some() {
        return;
    }
    let _ = arboard::Clipboard::new().and_then(|mut c| c.set_text("Church Show"));
}

fn copy(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) -> bool {
    let (clip, said) = match area() {
        Area::Slides => {
            let source = state.borrow().current.clone().unwrap_or_default();
            let indices = chosen_slides(ws, state);
            let own = if source.starts_with("op:") { super::presentations::own_slides(ui, &source, &indices) } else { None };
            if own.is_none() && !super::service_clips::is_presentation(&source) {
                ws.set_status("Select slides in a presentation to copy.".into());
                return true;
            }
            if indices.is_empty() {
                return false;
            }
            let picked = match &own {
                Some((path, cues)) => super::service_clips::slides_doc(std::path::Path::new(path), cues),
                None => super::service_clips::selected_slides(ui, &source, &indices),
            };
            let sub = match picked {
                Ok(d) => d,
                Err(e) => {
                    super::fail(ws, e.to_string());
                    return true;
                }
            };
            let said = format!("Copied {}", super::panels::slides(sub.slides.len()));
            (Clip::Slides(sub), said)
        }
        Area::Library => {
            let st = state.borrow();
            let srcs: Vec<String> = if st.lib_picks.is_empty() { st.current.iter().map(|c| super::presentations::row_of(c)).collect() } else { st.lib_picks.clone() };
            drop(st);
            let entries = ws.get_entries();
            let items: Vec<(String, String)> = srcs.iter().filter(|s| s.starts_with("file:")).filter_map(|s| entries.iter().find(|e| e.src.as_str() == s.as_str()).map(|e| (e.name.to_string(), s.clone()))).collect();
            if items.is_empty() {
                ws.set_status("Select a presentation in the library to copy.".into());
                return true;
            }
            let said = if items.len() == 1 { format!("Copied “{}”", items[0].0) } else { format!("Copied {} presentations", items.len()) };
            (Clip::Items(items), said)
        }
        Area::Media | Area::Audio => {
            // The Scripture and Lyrics tabs: what's picked there (verses, a song).
            if area() == Area::Media && ws.get_tab() != 0 {
                let Some((src, name)) = super::panels::shown() else { return false };
                (Clip::Items(vec![(name.clone(), src)]), format!("Copied “{name}”"))
            } else {
                let list = if area() == Area::Media { "media" } else { "audio" };
                let paths = menus::file_picks(list);
                if paths.is_empty() {
                    return false;
                }
                let items: Vec<(String, String)> = paths.iter().map(|p| (std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(), format!("media:{p}"))).collect();
                let said = format!("Copied {} file{}", items.len(), if items.len() == 1 { "" } else { "s" });
                (Clip::Items(items), said)
            }
        }
    };
    CLIP.with(|c| *c.borrow_mut() = Some(clip));
    mark_clipboard();
    ws.set_status(said.into());
    true
}

fn paste(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) -> bool {
    // A picture from another app (the clipboard has it, and Copy hasn't replaced it): a new picture in pictures and videos.
    if let Some(png) = clipboard_picture() {
        return paste_picture(ui, ws, &png);
    }
    let clip = CLIP.with(|c| c.borrow().clone());
    match clip {
        None => false,
        Some(Clip::Slides(sub)) => {
            if let Some((_, path)) = own_current(ui, ws, state) {
                // After the last slide picked, else at the end.
                let after = cues_of(ui, state, &chosen_slides(ws, state)).last().cloned().filter(|_| !state.borrow().slide_picks.is_empty());
                let label = format!("Pasted {}", super::panels::slides(sub.slides.len()));
                return edit_slides(ui, ws, state, &path, &label, |doc| doc.insert_slides_from(&sub, after.as_deref()));
            }
            if !super::service_clips::paste(ui, ws, state, sub) {
                ws.set_status("Open a service or a Church Show presentation to paste slides into.".into());
            }
            true
        }
        Some(Clip::Items(items)) => {
            // Onto the playlist or service shown, like dragging them there.
            let Some(list) = state.borrow().current.as_deref().and_then(|c| c.strip_prefix("op:")).map(|l| l.split('#').next().unwrap_or(l).to_string()) else {
                ws.set_status("Open a playlist or service to paste into.".into());
                return true;
            };
            for (name, src) in &items {
                super::playlists::add_to_playlist(ws, &list, name, src);
            }
            true
        }
    }
}

/// The picture on the clipboard, as PNG bytes.
fn clipboard_picture() -> Option<Vec<u8>> {
    if std::env::var_os("OPENPRESENTER_NATIVE_STEPS").is_some() {
        return None;
    }
    let img = arboard::Clipboard::new().ok()?.get_image().ok()?;
    let (w, h) = (u32::try_from(img.width).ok()?, u32::try_from(img.height).ok()?);
    let rgba = image::RgbaImage::from_raw(w, h, img.bytes.into_owned())?;
    let mut png = Vec::new();
    rgba.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some(png)
}

/// Keeps a pasted picture as a file and adds it to the pictures and videos folder shown.
fn paste_picture(ui: &Ui, ws: &Workspace, png: &[u8]) -> bool {
    let dir = churchshow::platform::app_dir().join("Pasted pictures");
    let stamp = chrono::Local::now().format("%Y-%m-%d %H.%M.%S");
    let path = dir.join(format!("Pasted picture {stamp}.png"));
    match std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&path, png)) {
        Ok(()) => {
            ws.set_tab(0);
            ws.invoke_tab_changed(0);
            ui.import_dropped(vec![path]);
            ws.set_status("Pasted a picture into pictures and videos".into());
        }
        Err(e) => super::fail(ws, format!("The picture couldn't be saved: {e}")),
    }
    true
}

// ------------------------------------------------------------------ selecting and moving

fn select_all(ws: &Workspace, state: &Rc<RefCell<State>>) -> bool {
    match area() {
        Area::Slides => {
            let n = ws.get_slides().row_count();
            if n == 0 {
                return false;
            }
            {
                let mut st = state.borrow_mut();
                st.slide_picks = (0..n).collect();
                st.slide_anchor = Some(0);
                st.slide_lead = Some(n - 1);
            }
            menus::paint_picks(ws, state);
        }
        Area::Media if ws.get_tab() != 0 => return false,
        Area::Media | Area::Audio => {
            let (list, n) = if area() == Area::Media { ("media", ws.get_media().row_count()) } else { ("audio", ws.get_audio().row_count()) };
            if n == 0 {
                return false;
            }
            menus::set_file_picks(ws, list, (0..n).collect(), Some(0));
            FILE_LEAD.with(|l| l.borrow_mut().insert(list, n - 1));
        }
        Area::Library => {
            let entries: Vec<super::Entry> = ws.get_entries().iter().filter(|e| e.kind == 2 && e.src.starts_with("file:")).collect();
            if entries.is_empty() {
                return false;
            }
            {
                let mut st = state.borrow_mut();
                st.lib_picks = entries.iter().map(|e| e.src.to_string()).collect();
                st.lib_anchor = st.lib_picks.first().cloned();
                st.lib_lead = st.lib_picks.last().cloned();
            }
            menus::paint_picks(ws, state);
        }
    }
    true
}

/// How far an arrow moves in a list laid out `cols` wide.
fn step(d: Dir, cols: usize) -> isize {
    match d {
        Dir::Left => -1,
        Dir::Right => 1,
        Dir::Up => -(cols as isize),
        Dir::Down => cols as isize,
    }
}

/// Where a slide card sits in the grid: its row (heading, item header, row under it) and column.
struct GridSpot {
    hidden: bool,
    row: (i32, i32, i32),
    col: i32,
}

/// The card an arrow goes to from `at`, as the cards are laid out: Left and Right go to the
/// previous or next card shown, Up and Down to the row above or below (the nearest column there).
/// Cards of a closed item are skipped.
fn grid_step(cards: &[GridSpot], at: usize, d: Dir) -> usize {
    let shown: Vec<usize> = (0..cards.len()).filter(|&i| !cards[i].hidden).collect();
    let Some(&first) = shown.first() else { return at };
    let here = shown.iter().position(|&i| i >= at).map_or(*shown.last().unwrap(), |p| shown[p]);
    if here != at && cards.get(at).is_some_and(|c| c.hidden) {
        return here;
    }
    let p = shown.iter().position(|&i| i == here).unwrap_or(0);
    match d {
        Dir::Left => shown[p.saturating_sub(1)],
        Dir::Right => shown[(p + 1).min(shown.len() - 1)],
        Dir::Up | Dir::Down => {
            let mut rows: Vec<(i32, i32, i32)> = shown.iter().map(|&i| cards[i].row).collect();
            rows.dedup();
            let r = rows.iter().position(|&r| r == cards[here].row).unwrap_or(0);
            let r = if d == Dir::Up { r.checked_sub(1) } else { (r + 1 < rows.len()).then_some(r + 1) };
            let Some(r) = r else { return here };
            let col = cards[here].col;
            let row: Vec<usize> = shown.iter().copied().filter(|&i| cards[i].row == rows[r]).collect();
            row.iter().copied().rfind(|&i| cards[i].col <= col).unwrap_or(row.first().copied().unwrap_or(first))
        }
    }
}

/// Ctrl+arrows move the selection (nothing is shown); Shift+arrows grow it from where it began.
fn nav(ws: &Workspace, state: &Rc<RefCell<State>>, d: Dir, extend: bool) -> bool {
    match area() {
        Area::Slides => {
            let n = ws.get_slides().row_count();
            if n == 0 {
                return false;
            }
            let cols = ws.get_grid_cols().max(1) as usize;
            {
                let mut st = state.borrow_mut();
                let lead = st.slide_lead.or(st.slide_anchor).or(st.last_slide).unwrap_or(0).min(n - 1);
                let slides = ws.get_slides();
                let cards: Vec<GridSpot> = (0..n)
                    .filter_map(|i| slides.row_data(i))
                    .map(|c| GridSpot { hidden: c.hidden, row: (c.block, c.heads, c.pos / cols as i32), col: c.pos % cols as i32 })
                    .collect();
                let to = grid_step(&cards, lead, d);
                let from = if extend { st.slide_anchor.unwrap_or(lead).min(n - 1) } else { to };
                st.slide_anchor = Some(from);
                st.slide_lead = Some(to);
                // Slides of a closed item between the two aren't picked (they can't be seen).
                st.slide_picks = (from.min(to)..=from.max(to)).filter(|&i| cards.get(i).is_none_or(|c| !c.hidden)).collect();
            }
            menus::paint_picks(ws, state);
            if let Some(to) = state.borrow().slide_lead {
                ws.invoke_reveal_slide(to as i32);
            }
        }
        Area::Media if ws.get_tab() != 0 => return false,
        Area::Media | Area::Audio => {
            let media = area() == Area::Media;
            let (list, n) = if media { ("media", ws.get_media().row_count()) } else { ("audio", ws.get_audio().row_count()) };
            if n == 0 || (!media && matches!(d, Dir::Left | Dir::Right)) {
                return false;
            }
            let cols = if media { ws.get_media_cols().max(1) as usize } else { 1 };
            let (picks, anchor) = menus::file_state(list);
            let lead = FILE_LEAD.with(|l| l.borrow().get(list).copied()).filter(|l| picks.contains(l)).or(anchor).unwrap_or(0).min(n - 1);
            let to = (lead as isize + step(d, cols)).clamp(0, n as isize - 1) as usize;
            let from = if extend { anchor.unwrap_or(lead).min(n - 1) } else { to };
            menus::set_file_picks(ws, list, (from.min(to)..=from.max(to)).collect(), Some(from));
            FILE_LEAD.with(|l| l.borrow_mut().insert(list, to));
        }
        Area::Library => {
            let entries: Vec<super::Entry> = ws.get_entries().iter().collect();
            let rows: Vec<usize> = entries.iter().enumerate().filter(|(_, e)| (e.kind == 1 || e.kind == 2) && !e.src.is_empty()).map(|(i, _)| i).collect();
            if rows.is_empty() {
                return false;
            }
            let mut st = state.borrow_mut();
            let at = st.lib_lead.clone().or_else(|| st.lib_picks.last().cloned()).or_else(|| st.current.as_deref().map(super::presentations::row_of)).and_then(|s| rows.iter().position(|i| entries[*i].src.as_str() == s));
            let to = match at {
                Some(p) => (p as isize + step(d, 1)).clamp(0, rows.len() as isize - 1) as usize,
                None => 0,
            };
            let from = if extend { st.lib_anchor.clone().and_then(|a| rows.iter().position(|i| entries[*i].src.as_str() == a)).or(at).unwrap_or(to) } else { to };
            let picked: Vec<String> = rows[from.min(to)..=from.max(to)].iter().map(|i| entries[*i].src.to_string()).collect();
            st.lib_anchor = Some(entries[rows[from]].src.to_string());
            st.lib_lead = Some(entries[rows[to]].src.to_string());
            st.lib_picks = picked;
            drop(st);
            menus::paint_picks(ws, state);
        }
    }
    true
}

/// Enter or Return: shows the selected slide (or picture, or sound); in the library, opens the
/// selected item (renames it on a Mac).
fn enter(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) -> bool {
    match area() {
        Area::Slides => {
            let at = {
                let st = state.borrow();
                st.slide_lead.or_else(|| st.slide_picks.iter().next().copied()).or(st.slide_anchor).or(st.last_slide)
            };
            match at.filter(|i| *i < ws.get_slides().row_count()) {
                Some(i) => {
                    ws.invoke_show_slide(i as i32);
                    state.borrow_mut().slide_lead = Some(i);
                    true
                }
                None => false,
            }
        }
        // The pictures and videos list under the Scripture or Lyrics tab isn't on screen: nothing to show.
        Area::Media if ws.get_tab() != 0 => false,
        Area::Media | Area::Audio => {
            let list = if area() == Area::Media { "media" } else { "audio" };
            let (picks, anchor) = menus::file_state(list);
            let row = FILE_LEAD.with(|l| l.borrow().get(list).copied()).filter(|l| picks.contains(l)).or(picks.first().copied()).or(anchor);
            let Some(path) = row.and_then(|r| menus::file_path(list, r)) else { return false };
            if list == "media" {
                ws.invoke_media_click(path.as_str().into());
            } else {
                let live = ws.get_audio().iter().find(|a| a.path.as_str() == path).is_some_and(|a| a.live);
                ws.invoke_audio_click(path.as_str().into(), live);
            }
            true
        }
        Area::Library => {
            if MAC {
                return menus::library_action(ui, ws, state, &["Rename"]);
            }
            let src = {
                let st = state.borrow();
                st.lib_picks.last().cloned()
            };
            match src {
                Some(src) => {
                    ws.invoke_pick(src.as_str().into(), 1);
                    true
                }
                None => false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn arrows_follow_the_grid_and_skip_closed_items() {
        use super::{grid_step, GridSpot, Dir};
        // Item one: cards 0 1 2 | 3 (two rows of 3 columns); item two closed: 4 5 hidden; item three: 6.
        let spot = |hidden, row: (i32, i32), col| GridSpot { hidden, row: (0, row.0, row.1), col };
        let cards = [spot(false, (0, 0), 0), spot(false, (0, 0), 1), spot(false, (0, 0), 2), spot(false, (0, 1), 0),
            spot(true, (1, 0), 0), spot(true, (1, 0), 1), spot(false, (2, 0), 0)];
        assert_eq!(grid_step(&cards, 2, Dir::Down), 3);
        assert_eq!(grid_step(&cards, 3, Dir::Right), 6);
        assert_eq!(grid_step(&cards, 3, Dir::Down), 6);
        assert_eq!(grid_step(&cards, 6, Dir::Up), 3);
        assert_eq!(grid_step(&cards, 6, Dir::Left), 3);
        assert_eq!(grid_step(&cards, 1, Dir::Up), 1);
    }

    use super::super::service_clips::slides_doc;
    use churchshow::doc::{Doc, Slide};

    #[test]
    fn cut_slides_can_still_be_pasted_elsewhere() {
        let dir = std::env::temp_dir().join(format!("op-keys-test-{}", churchshow::doc::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Source.bcog");
        let mut src = Doc::new("Source");
        for i in 0..3 {
            let mut s = Slide::blank(src.size);
            s.notes = format!("slide {i}");
            src.slides.push(s);
        }
        let cues: Vec<String> = src.slides[1..].iter().map(|s| s.id.clone()).collect();
        src.write_to(&path).unwrap();
        // Copy or Cut takes the slides' content...
        let clip = slides_doc(&path, &cues).unwrap();
        // ...Cut takes them out of the presentation...
        for c in &cues {
            src.delete(c).unwrap();
        }
        src.write_to(&path).unwrap();
        assert!(slides_doc(&path, &cues).is_err(), "the file no longer has them");
        // ...and Paste into another presentation still has them.
        let mut other = Doc::new("Other");
        other.slides.push(Slide::blank(other.size));
        let ids = other.insert_slides_from(&clip, None).unwrap();
        assert_eq!(ids.len(), 2);
        let notes: Vec<&str> = other.slides.iter().map(|s| s.notes.as_str()).collect();
        assert_eq!(notes, ["", "slide 1", "slide 2"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
