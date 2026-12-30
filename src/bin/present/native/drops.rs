//! Where dragged things land in the slides shown: between two cards (a line shows where), onto a
//! card (one picture or video: the background, or in place of a picture), or at the end. The same rules for
//! presentations, playlists, services and a screen's lane; the cards work out where in the Slint
//! (`zone` on each card or lane tile) and say it as `card:<i>` / `lanetile:<i>` plus `drop-after`
//! and `drop-on`.

use super::{menus, services, State, Workspace};
use crate::oplist::{Entry, List};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

type Ui = Arc<crate::ui::Ui>;

/// The playlist's or service's item a card belongs to (its place in the list's items).
fn item_of(ui: &Ui, current: &str, card: usize) -> Option<usize> {
    let (_, _, deck) = ui.native_deck(current).ok()?;
    let s = deck.get(card)?;
    Some(s.service_item.as_ref().map_or(s.item, |x| x.position))
}

/// The gap in the list's items a drop before or after `card` means: before or after the card's item.
fn gap_of(ui: &Ui, current: &str, card: usize, after: bool) -> Option<usize> {
    item_of(ui, current, card).map(|i| i + usize::from(after))
}

/// New items (name, source) into the playlist or service shown, at the gap by `card`.
pub(super) fn insert_items(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, card: usize, after: bool, items: Vec<(String, String)>) {
    let Some(at) = gap_of(ui, current, card, after) else { return super::fail(ws, "That place isn't there any more. Try again.") };
    // Several passages: one item each.
    let items: Vec<(String, String)> = items.iter().flat_map(|(name, src)| crate::deck::split_passages(name, src)).collect();
    let n = items.len();
    let label = if n == 1 { "Added".to_string() } else { format!("Added {n} items") };
    services::change(ui, ws, state, current, &label, |l| {
        let at = at.min(l.items.len());
        for (k, (name, src)) in items.into_iter().enumerate() {
            l.items.insert(at + k, Entry::new(&name, &src));
        }
        Ok(())
    });
}

/// Dragged tiles of the playlist or service shown: their items move, in order, to the gap by `card`
/// (past the last card: the end of the section shown, or of the list).
pub(super) fn move_items(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, cards: &[usize], card: Option<usize>, after: bool) {
    let mut moved: Vec<usize> = cards.iter().filter_map(|c| item_of(ui, current, *c)).collect();
    moved.sort_unstable();
    moved.dedup();
    if moved.is_empty() {
        return;
    }
    let Some(gap) = gap_for(ui, state, current, card, after) else { return };
    // Dropped back where they are: nothing to do.
    let (first, last) = (moved[0], moved[moved.len() - 1]);
    if moved.windows(2).all(|w| w[1] == w[0] + 1) && (first..=last + 1).contains(&gap) {
        return;
    }
    let n = moved.len();
    let label = if n == 1 { "Moved".to_string() } else { format!("Moved {n} items") };
    services::change(ui, ws, state, current, &label, |l| {
        anyhow::ensure!(moved.iter().all(|i| l.items.get(*i).is_some_and(|e| !e.is_section())), "That item isn't there any more");
        let taken: Vec<Entry> = moved.iter().rev().map(|i| l.items.remove(*i)).collect::<Vec<_>>().into_iter().rev().collect();
        let at = (gap - moved.iter().filter(|i| **i < gap).count()).min(l.items.len());
        for (k, e) in taken.into_iter().enumerate() {
            l.items.insert(at + k, e);
        }
        Ok(())
    });
}

/// The gap in the list's items a drop by `card` means (before or after its item); past the last card,
/// the end of the section shown on its own, else after the last item.
pub(super) fn gap_for(ui: &Ui, state: &Rc<RefCell<State>>, current: &str, card: Option<usize>, after: bool) -> Option<usize> {
    match card {
        Some(c) => gap_of(ui, current, c, after),
        None => {
            let focus = state.borrow().focus.clone();
            let in_section = focus.and_then(|k| crate::oplist::find(current.strip_prefix("op:")?)?.section(&k)).map(|s| s.items.end);
            in_section.or_else(|| ui.native_deck(current).ok().and_then(|(_, _, deck)| deck.last().map(|s| s.service_item.as_ref().map_or(s.item, |x| x.position) + 1)))
        }
    }
}

/// What one picture or video let go on a slide of a playlist or service does (the card's `onto`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Onto {
    /// The background of the item's slides.
    Background = 0,
    /// The same, for a song, a Bible passage or a presentation with words (a passage changed in a service is one):
    /// its header and the rest of its box take the picture too.
    Group = 1,
    /// Takes the place of the item, a picture or video (one behind it would never show).
    Replace = 2,
    /// Nothing: it can only go before or after (a PDF's pages cover the whole screen).
    Nothing = 3,
}

impl Onto {
    /// `drawn`: the slide is drawn by Church Show, so a background shows behind it. `words`: one of the item's
    /// slides has words (a presentation of nothing but pictures takes more of them instead).
    pub(super) fn of(src: &str, drawn: bool, words: bool) -> Onto {
        use churchshow::media::MediaKind;
        if let Some(p) = src.strip_prefix("media:") {
            return match MediaKind::of_path(std::path::Path::new(p)) {
                Some(MediaKind::Image | MediaKind::Video) => Onto::Replace,
                _ => Onto::Nothing,
            };
        }
        match drawn {
            false => Onto::Nothing,
            true if src.starts_with("song:") || src.starts_with("scripture:") || (words && super::service_clips::is_presentation(src)) => Onto::Group,
            true => Onto::Background,
        }
    }
}

/// Where something in hand is over a slide `w` by `h` (`x`, `y` from its corner; half the gap around it counts):
/// 0 not over it, 1 before it, 2 after it, 3 onto it. `onto`: what letting go on it does (`Onto`), -1 when what's in
/// hand can't go onto a slide.
pub(super) fn card_zone(x: f32, y: f32, w: f32, h: f32, list_view: bool, onto: i32) -> i32 {
    // Over and under a song's slides in the grid is its box, which takes a picture as the background.
    let edge = if onto == Onto::Group as i32 && !list_view { 0.0 } else { 9.0 };
    if x < -7.0 || x >= w + 7.0 || y < -edge || y >= h + edge {
        return 0;
    }
    let along = if list_view { y / h } else { x / w };
    let takes = onto >= 0 && onto != Onto::Nothing as i32;
    if takes && along > 0.25 && along < 0.75 { 3 } else if along < 0.5 { 1 } else { 2 }
}

/// Where something in hand is over an item's box `h` tall (`y` from its top), off its slides: 0 not over it, 1 a new
/// item before it, 2 a new item after it, 3 on the box, 4 on the box and it's the item's background (`back`: one
/// picture or video in hand, over a group with words). `open`: its slides show. `last`: the last item of its section.
pub(super) fn box_zone(y: f32, h: f32, open: bool, last: bool, back: bool) -> i32 {
    // The space between two boxes is 26 to 28 px. It belongs to the box under it, but for the last bit.
    const ABOVE: f32 = 26.0;
    let below = if last { 24.0 } else { 2.0 };
    // For a background only the header's own edge ends the space above. The strip under the slides belongs to the space below.
    let top = if back { 0.0 } else { 18.0 };
    let bottom = if open { h - 6.0 } else { h };
    if y < -ABOVE || y >= h + below {
        0
    } else if y < top {
        1
    } else if y >= bottom {
        2
    } else if back {
        4
    } else {
        3
    }
}

/// Whether one of the slides of the item card `card` belongs to is on a screen people see now.
fn on_screens(ws: &Workspace, card: usize) -> bool {
    use slint::Model;
    let slides = ws.get_slides();
    slides.row_data(card).is_some_and(|c| slides.iter().any(|x| x.item_head == c.item_head && x.live))
}

/// One picture or video dropped onto a playlist's or service's item: it takes the place of a picture or video, or
/// becomes a background. On a slide with words (`takes_alone`) a small menu at the pointer asks: this slide, or its
/// whole group. A group's title bar (`whole`) means the group. Undo puts it back. Asks first while it's on the screens
/// (the menu says so and closes with nothing changed).
#[allow(clippy::too_many_arguments)]
pub(super) fn onto_item(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, card: usize, path: &str, name: &str, whole: bool) {
    use slint::Model;
    let Some(at) = item_of(ui, current, card) else { return };
    let Some(entry) = crate::oplist::find(current.strip_prefix("op:").unwrap_or_default()).and_then(|l| l.items.get(at).cloned()) else { return };
    let item = entry.name.clone();
    let replace = Onto::of(&entry.src, true, true) == Onto::Replace;
    let seen = services::Seen::now(current);
    let on_slide = {
        let (ui, state, current, path, seen) = (ui.clone(), state.clone(), current.to_string(), path.to_string(), seen.clone());
        move |ws: &Workspace| {
            if seen.still(ws) {
                change_slide(&ui, ws, &state, &current, card, "Changed a slide's background in", |file, cue| ui.native_pres_media_at(file, &path, Some(cue)));
            }
        }
    };
    let on_group = {
        let (ui, state, current, path, name, item) = (ui.clone(), state.clone(), current.to_string(), path.to_string(), name.to_string(), item.clone());
        move |ws: &Workspace| {
            // The question can be open for a while.
            if !seen.still(ws) {
                return;
            }
            if replace {
                services::change(&ui, ws, &state, &current, &format!("Replaced “{item}”"), |l| l.replace_item(at, Entry::new(&name, &format!("media:{path}"))));
            } else {
                set_group_background(&ui, ws, &state, &current, at, Some(&path), "Background set");
            }
        }
    };
    let slides_change = super::service_clips::edits_clips(current.strip_prefix("op:").unwrap_or_default());
    let changed = ui.native_deck(current).ok().filter(|_| !whole).and_then(|(_, _, deck)| {
        let s = deck.get(card)?;
        Some(changes(takes_alone(s, slides_change), s.has_own_background(), !s.text.trim().is_empty(), deck.iter().filter(|x| x.item == s.item).count()))
    });
    match changed {
        Some(Changes::Ask) => {
            super::submenu::begin();
            let live = if on_screens(ws, card) { "\u{a0}(on the screens now)" } else { "" };
            return menus::open_menu(ws, ws.get_drag_x(), ws.get_drag_y(), vec![
                (format!("#Use “{name}” behind{live}"), None),
                ("This Slide".into(), Some(Box::new(on_slide))),
                ("Whole Group".into(), Some(Box::new(on_group))),
            ]);
        }
        Some(Changes::Slide) => {
            if !ws.get_slides().row_data(card).is_some_and(|c| c.live) {
                return on_slide(ws);
            }
            return menus::ask(ws, &format!("Make “{name}” the background of slide {}?\nThat slide is on the screens now.", card + 1), "Make Background", on_slide);
        }
        Some(Changes::Group) | None => {}
    }
    if !on_screens(ws, card) {
        return on_group(ws);
    }
    let (question, ok) = if replace {
        (format!("Replace “{item}” with “{name}”?\n“{item}” is on the screens now."), "Replace")
    } else {
        (format!("Make “{name}” the background of “{item}”?\n“{item}” is on the screens now."), "Make Background")
    };
    menus::ask(ws, &question, ok, on_group);
}

/// What a picture or video let go on a slide changes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Changes {
    /// The menu asks: this slide or its whole group.
    Ask,
    Slide,
    Group,
}

/// `alone`: the slide can change on its own (`takes_alone`). `own`: it has a background of its own. `count`: the
/// slides in its group.
fn changes(alone: bool, own: bool, words: bool, count: usize) -> Changes {
    match (alone, count) {
        (false, _) => Changes::Group,
        // Its only slide: the group's background does the same, and a song stays the song in Lyrics.
        (true, 1) => if own { Changes::Slide } else { Changes::Group },
        // A slide with only a picture: the new one takes its place.
        _ if own && !words => Changes::Slide,
        _ => Changes::Ask,
    }
}

/// Whether a picture or video let go on this slide changes that slide only: any slide of a song, Bible passage or
/// presentation in a service whose slides can be changed (`slides_change`), and one with a background of its own.
pub(super) fn takes_alone(s: &crate::deck::Slide, slides_change: bool) -> bool {
    s.has_own_background() || (slides_change && s.scene.is_some() && menus::by_slide(&s.source))
}

/// Takes the background off slide `card` only. When it's the group's, the group's other slides keep it as their own.
pub(super) fn remove_background(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, card: usize) {
    const SAID: &str = "Removed a slide's background in";
    let Some(slide) = ui.native_deck(current).ok().and_then(|(_, _, deck)| deck.get(card).cloned()) else {
        return super::fail(ws, "That slide changed. Try again.");
    };
    if slide.has_own_background() {
        return change_slide(ui, ws, state, current, card, SAID, |file, cue| ui.native_pres_change(file, |doc| clear_slide_background(doc, cue)).map(|_| ()));
    }
    let result = (|| {
        let gone = || anyhow::anyhow!("That slide changed. Try again.");
        let mut list = crate::oplist::find(current.strip_prefix("op:").unwrap_or_default()).ok_or_else(|| anyhow::anyhow!("That service isn't there any more. Choose another one and try again."))?;
        let before = list.items.clone();
        let (at, held, _) = picked_slides(ui, current, &[card])?.pop().ok_or_else(gone)?;
        let entry = list.items.get(at).ok_or_else(gone)?;
        let picture = entry.background().map(std::path::PathBuf::from).ok_or_else(gone)?;
        let label = format!("{SAID} “{}”", entry.name);
        let copy = change_copy(ui, entry, |file, cues| {
            let cue = cues.get(held[0]).ok_or_else(gone)?;
            ui.native_pres_change(file, |doc| keep_background_on_others(doc, cue, &picture)).map(|_| ())
        })?;
        list.items[at].src = copy.clip.clone();
        if let Err(e) = list.set_item_background(at, None) {
            put_back(ui, &[copy]);
            return Err(e);
        }
        anyhow::Ok((label, before, list.items, copy))
    })();
    match result {
        Ok((label, before, after, copy)) => commit(ui, ws, state, current, &label, before, after, vec![copy]),
        Err(e) => super::fail(ws, e.to_string()),
    }
}

/// Puts the group's background `picture` on each slide that showed it, except slide `cue`.
fn keep_background_on_others(doc: &mut churchshow::doc::Doc, cue: &str, picture: &std::path::Path) -> anyhow::Result<()> {
    let kind = churchshow::media::MediaKind::of_path(picture).ok_or_else(|| anyhow::anyhow!("That background isn't a picture or video Church Show can open. Choose another one."))?;
    let showed: Vec<String> = doc.slides.iter().filter(|s| s.media.is_none() && s.id != cue).map(|s| s.id.clone()).collect();
    showed.iter().try_for_each(|id| doc.set_slide_media(id, picture, kind))
}

/// The background of the group at `at` (None: no background). Its slides with words show it, also those that had a
/// picture or video of their own. Slides with only a picture keep it. One Undo.
pub(super) fn set_group_background(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, at: usize, path: Option<&str>, label: &str) {
    let hidden = ui.native_deck(current).is_ok_and(|(_, _, deck)| {
        deck.iter().any(|s| s.service_item.as_ref().is_some_and(|x| x.position == at) && s.has_own_background() && !s.text.trim().is_empty())
    });
    if !hidden {
        services::change(ui, ws, state, current, label, |l| l.set_item_background(at, path));
        return;
    }
    let result = (|| {
        let mut list = crate::oplist::find(current.strip_prefix("op:").unwrap_or_default()).ok_or_else(|| anyhow::anyhow!("That service isn't there any more. Choose another one and try again."))?;
        let before = list.items.clone();
        let entry = list.items.get(at).ok_or_else(|| anyhow::anyhow!("That group isn't there any more. Try again."))?;
        let copy = change_copy(ui, entry, |file, _| ui.native_pres_change(file, clear_own_backgrounds).map(|_| ()))?;
        list.items[at].src = copy.clip.clone();
        if let Err(e) = list.set_item_background(at, path) {
            put_back(ui, &[copy]);
            return Err(e);
        }
        anyhow::Ok((before, list.items, copy))
    })();
    match result {
        Ok((before, after, copy)) => commit(ui, ws, state, current, label, before, after, vec![copy]),
        Err(e) => super::fail(ws, e.to_string()),
    }
}

/// Takes the pictures and videos off the slides with words.
fn clear_own_backgrounds(doc: &mut churchshow::doc::Doc) -> anyhow::Result<()> {
    for s in &mut doc.slides {
        if s.boxes.iter().any(|b| !b.text().trim().is_empty()) && s.media.as_ref().is_some_and(|m| m.kind != "audio") {
            s.media = None;
        }
    }
    Ok(())
}

/// Takes the picture or video off slide `cue`.
pub(super) fn clear_slide_background(doc: &mut churchshow::doc::Doc, cue: &str) -> anyhow::Result<()> {
    let s = doc.slides.iter_mut().find(|s| s.id == cue).ok_or_else(|| anyhow::anyhow!("That slide isn't there any more. Try again."))?;
    s.media = None;
    Ok(())
}

/// What a drop in a service aims at: a card (before it, after it or onto it), the gap between two
/// items' boxes (a new item there), or the inside of an item's box (it joins that item's slides).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Aim {
    Card,
    Between,
    Into,
}

/// The drop target the grid sent, read as a card: `card:<i>` stays as it is, `gap:<i>` is before or
/// after the item of card `i` (a new item), and `into:<i>` is the end of the item of card `i` (its
/// last card, after it).
pub(super) fn aim(ui: &Ui, current: &str, target: &str, after: bool) -> (String, bool, Aim) {
    if let Some(i) = target.strip_prefix("gap:") {
        return (format!("card:{i}"), after, Aim::Between);
    }
    if let Some(i) = target.strip_prefix("into:").and_then(|i| i.parse::<usize>().ok()) {
        let last = ui.native_deck(current).ok().map(|(_, _, deck)| {
            let pos: Vec<usize> = deck.iter().map(|s| s.service_item.as_ref().map_or(s.item, |x| x.position)).collect();
            last_card_of_item(&pos, i)
        });
        return (format!("card:{}", last.unwrap_or(i)), true, Aim::Into);
    }
    (target.to_string(), after, Aim::Card)
}

/// The last card of the item card `card` belongs to (`pos`: each card's item).
fn last_card_of_item(pos: &[usize], card: usize) -> usize {
    let Some(here) = pos.get(card) else { return card };
    card + pos[card..].iter().take_while(|p| *p == here).count() - 1
}

/// Whether a service item with source `src` takes slides dropped into its box: a presentation, a Bible
/// passage, or a picture or video (it becomes a presentation of its own in the service, with that as slide 1).
pub(super) fn takes_slides(src: &str) -> bool {
    use churchshow::media::MediaKind;
    match src.strip_prefix("media:") {
        Some(p) => matches!(MediaKind::of_path(std::path::Path::new(p)), Some(MediaKind::Image | MediaKind::Video)),
        None => super::service_clips::EditKind::of(src) == super::service_clips::EditKind::Clip,
    }
}

/// A drop by `card` that goes into an item's slides rather than between two items: the item's place in
/// the list and the slide in the item the drop is by. Between two slides of one item (two verses of a
/// passage) always counts. With `pictures` (pictures or videos in hand) the item's first and last
/// edges count too, and so does its box (`Aim::Into`), when the item takes slides. A drop on the gap
/// between two boxes (`Aim::Between`) never does.
pub(super) fn inside_item(ui: &Ui, current: &str, card: usize, after: bool, aim: Aim, pictures: bool) -> Option<(usize, usize)> {
    if aim == Aim::Between {
        return None;
    }
    let (_, _, deck) = ui.native_deck(current).ok()?;
    let pos: Vec<usize> = deck.iter().map(|s| s.service_item.as_ref().map_or(s.item, |x| x.position)).collect();
    let id = current.strip_prefix("op:").unwrap_or_default();
    let edges = pictures
        && super::service_clips::edits_clips(id)
        && crate::oplist::find(id).and_then(|l| l.items.get(*pos.get(card)?).map(|e| takes_slides(&e.src))).unwrap_or(false);
    if aim == Aim::Into && !edges {
        return None;
    }
    slot_in_item(&pos, card, after, edges)
}

/// The rule `inside_item` uses, on each card's item (`pos`): Some((item, card's place in the item)) when a
/// drop before or after `card` stays inside its item. `edges`: before the first card and after the last
/// count as inside too.
fn slot_in_item(pos: &[usize], card: usize, after: bool, edges: bool) -> Option<(usize, usize)> {
    let here = *pos.get(card)?;
    let first = (0..=card).rev().take_while(|i| pos[*i] == here).last()?;
    let last_in_item = pos.get(card + 1) != Some(&here);
    let first_in_item = card == first;
    (edges || (after && !last_in_item) || (!after && !first_in_item)).then_some((here, card - first))
}

/// What goes into an item's slides: a picture or video (its path), or words (a verse or song source).
pub(super) enum Into {
    Media(String),
    Words(String),
}

/// Pictures, videos or words dropped into item `pos` (a presentation, song, Bible passage, picture or video) go in
/// by slide `offset` (after it, or before it), on the service's own copy of it (the library and the
/// Bible don't change, like Edit). A picture or video item's copy is a presentation with it as slide 1. `remove` are items that moved in (an image tile dragged there): they leave the list. Undo
/// puts the copy and the list back.
pub(super) fn insert_into_item(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, pos: usize, offset: usize, after: bool, what: Vec<Into>, remove: Vec<usize>) {
    let id = current.strip_prefix("op:").unwrap_or_default().to_string();
    let Some(list) = crate::oplist::find(&id) else { return };
    let Some(entry) = list.items.get(pos).cloned() else { return };
    let step = std::time::Instant::now();
    let ready = (|| -> anyhow::Result<String> {
        let song = entry.src.starts_with("song:");
        anyhow::ensure!(super::service_clips::edits_clips(&id) && (song || takes_slides(&entry.src)),
            "“{}” can't take slides in the middle. Drop it before or after it instead.", entry.name);
        // A song's slides come from Lyrics, so the service gets its own copy of them (the song doesn't change).
        if song {
            return Ok(format!("file:{}", ui.native_service_clip_of(&entry.src, &entry.name)?.display()));
        }
        Ok(super::presentations::editable(ui, &id, &entry.src, &entry.name)?.0)
    })();
    let clip = match ready {
        Ok(c) => c,
        Err(e) => return super::fail(ws, e.to_string()),
    };
    crate::slow("drop: own copy", step);
    crate::trail::mark("making the service's copy");
    let step = std::time::Instant::now();
    let path = clip.strip_prefix("file:").unwrap_or_default().to_string();
    // The service's copy as it was (None: made just now for this), put back if a step fails part way.
    // A copy made just now isn't read back: opening a new file can wait for a virus scan.
    let before = if clip == entry.src { churchshow::safewrite::read(path.as_ref()).ok() } else { None };
    crate::trail::mark("reading the copy as it was");
    let result = (|| -> anyhow::Result<(String, Option<Vec<u8>>, Vec<u8>)> {
        let before = before.clone();
        ui.invalidate(&clip);
        let cues = |ui: &Ui| -> anyhow::Result<Vec<String>> {
            ui.invalidate(&clip);
            Ok(ui.native_deck(&clip)?.2.iter().map(|s| s.uuid.clone()).collect())
        };
        let start = cues(ui)?;
        // Everything goes in after an anchor slide: the card's slide, or the one before it. Before the
        // item's first slide, the first thing goes in before it, and the rest after that one.
        let gone = || anyhow::anyhow!("That place isn't there any more. Try again.");
        let front = !after && offset == 0;
        let mut anchor = start.get(if after { offset } else { offset.saturating_sub(1) }).cloned().ok_or_else(gone)?;
        let mut before_anchor = front;
        for w in &what {
            let had = cues(ui)?;
            match w {
                Into::Media(m) => ui.native_pres_media(&path, m)?,
                Into::Words(src) if !before_anchor => {
                    ui.native_pres_add_after(&path, src, Some(&anchor))?;
                }
                Into::Words(src) => {
                    ui.native_pres_add_after(&path, src, None)?;
                }
            }
            let new: Vec<String> = cues(ui)?.into_iter().filter(|c| !had.contains(c)).collect();
            let Some(last) = new.last().cloned() else { continue };
            if before_anchor || matches!(w, Into::Media(_)) {
                ui.native_pres_move_slides(&path, &new, &anchor, !before_anchor)?;
            }
            anchor = last;
            before_anchor = false;
        }
        let after_bytes = churchshow::safewrite::read(path.as_ref())?;
        crate::trail::mark("reading the finished copy");
        Ok((clip.clone(), before, after_bytes))
    })();
    let (clip, clip_before, clip_after) = match result {
        Ok(x) => x,
        Err(e) => {
            // Nothing half done stays: the copy goes back as it was, or a copy made for this goes.
            match &before {
                Some(b) => {
                    let _ = churchshow::safewrite::write_kept(path.as_ref(), b);
                }
                None if clip != entry.src => {
                    let _ = std::fs::remove_file(&path);
                }
                None => {}
            }
            ui.invalidate(&clip);
            return super::fail(ws, e.to_string());
        }
    };
    crate::slow("drop: slides added", step);
    // The list: the item now uses the service's copy, and items that moved in leave.
    let items_before = list.items.clone();
    let mut items_after = items_before.clone();
    items_after[pos].src = clip.clone();
    let mut gone = remove.clone();
    gone.sort_unstable();
    for i in gone.into_iter().rev().filter(|i| *i != pos) {
        if i < items_after.len() {
            items_after.remove(i);
        }
    }
    let label = if remove.is_empty() { format!("Added to “{}”", entry.name) } else { format!("Moved into “{}”", entry.name) };
    let file = Copy { clip, before: clip_before, after: clip_after };
    commit(ui, ws, state, current, &label, items_before, items_after, vec![file]);
}

/// A service copy (`file:` source) a drop changed: its bytes before (None: made just now for this, so
/// Undo leaves it) and after.
struct Copy {
    clip: String,
    before: Option<Vec<u8>>,
    after: Vec<u8>,
}

/// Saves the list as `items_after` (the copies in `files` are already changed on disk) and puts one Undo
/// step in the message at the bottom that puts the list and every copy back. Undo and Redo put things back
/// only if the list and the copies are still as this left them (a change made since, here or synced from
/// another computer, or an edit to a copy's slides, isn't overwritten).
fn commit(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, label: &str, items_before: Vec<Entry>, items_after: Vec<Entry>, files: Vec<Copy>) {
    type Bytes = Vec<(String, Option<Vec<u8>>)>;
    let put = move |items: Vec<Entry>, write: Bytes, expect: Option<(Vec<Entry>, Bytes)>| {
        let (ui, state, current) = (ui.clone(), state.clone(), current.to_string());
        move |ws: &Workspace| -> anyhow::Result<()> {
            let id = current.strip_prefix("op:").unwrap_or_default();
            if let Some((expect, files)) = &expect {
                let file_moved = files.iter().any(|(clip, b)| match (b, clip.strip_prefix("file:")) {
                    (Some(b), Some(p)) => churchshow::safewrite::read(p.as_ref()).ok().as_ref() != Some(b),
                    _ => false,
                });
                anyhow::ensure!(!file_moved && crate::oplist::find(id).is_some_and(|l| &l.items == expect), services::CHANGED_SINCE);
            }
            for (clip, bytes) in &write {
                if let (Some(b), Some(p)) = (bytes.as_ref(), clip.strip_prefix("file:")) {
                    churchshow::safewrite::write_kept(p.as_ref(), b).map_err(|e| anyhow::anyhow!("Couldn't change “{p}”: {e}"))?;
                }
                ui.invalidate(clip);
            }
            services::apply(&ui, ws, &state, &current, |l| {
                l.items = items.clone();
                Ok(())
            })
        }
    };
    let id = current.strip_prefix("op:").unwrap_or_default().to_string();
    let olds: Bytes = files.iter().map(|f| (f.clip.clone(), f.before.clone())).collect();
    let news: Bytes = files.iter().map(|f| (f.clip.clone(), Some(f.after.clone()))).collect();
    let touched: Bytes = files.iter().map(|f| (f.clip.clone(), None)).collect();
    if let Err(e) = put(items_after.clone(), touched, None)(ws) {
        return super::fail(ws, e.to_string());
    }
    // The list as saved (saving can tidy it), which Undo expects to find.
    let saved = crate::oplist::find(&id).map_or_else(|| items_after.clone(), |l| l.items);
    menus::with_undo_result(ws, label, put(items_before.clone(), olds.clone(), Some((saved, news.clone()))), put(items_after, news, Some((items_before, olds))));
    ws.set_status(label.to_string().into());
}

/// The items `cards` belong to in the service shown (their places in the list), with the picked slides of each
/// (counted from the item's first) and how many slides it has.
fn picked_slides(ui: &Ui, current: &str, cards: &[usize]) -> anyhow::Result<Vec<(usize, Vec<usize>, usize)>> {
    let (_, _, deck) = ui.native_deck(current)?;
    let pos: Vec<usize> = deck.iter().map(|s| s.service_item.as_ref().map_or(s.item, |x| x.position)).collect();
    by_item(&pos, cards).ok_or_else(|| anyhow::anyhow!("Those slides changed. Try again."))
}

/// `picked_slides` on each card's item (`pos`). None when a card isn't there.
fn by_item(pos: &[usize], cards: &[usize]) -> Option<Vec<(usize, Vec<usize>, usize)>> {
    let mut cards = cards.to_vec();
    cards.sort_unstable();
    cards.dedup();
    let mut out: Vec<(usize, Vec<usize>, usize)> = Vec::new();
    for c in cards {
        let p = *pos.get(c)?;
        let first = pos.iter().position(|x| *x == p)?;
        match out.last_mut() {
            Some((q, held, _)) if *q == p => held.push(c - first),
            _ => out.push((p, vec![c - first], pos.iter().filter(|x| **x == p).count())),
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The service's copy of an item, changed by `f` (which gets the copy's file and its slides' ids). A song's slides
/// come from Lyrics, so its copy is a presentation with the same words. Puts everything back if `f` fails.
fn change_copy(ui: &Ui, entry: &Entry, f: impl FnOnce(&str, &[String]) -> anyhow::Result<()>) -> anyhow::Result<Copy> {
    let (clip, new) = if entry.src.starts_with("song:") {
        (format!("file:{}", ui.native_service_clip_of(&entry.src, &entry.name)?.display()), true)
    } else {
        super::service_clips::clip_for(ui, &entry.src, &entry.name)?
    };
    let path = clip.trim_start_matches("file:").to_string();
    let before = if new { None } else { Some(churchshow::safewrite::read(path.as_ref())?) };
    let done = (|| {
        ui.invalidate(&clip);
        let cues: Vec<String> = ui.native_deck(&clip)?.2.iter().map(|s| s.uuid.clone()).collect();
        f(&path, &cues)?;
        Ok(churchshow::safewrite::read(path.as_ref())?)
    })();
    ui.invalidate(&clip);
    match done {
        Ok(after) => Ok(Copy { clip, before, after }),
        Err(e) => {
            put_back(ui, &[Copy { clip, before, after: Vec::new() }]);
            Err(e)
        }
    }
}

/// Copies as they were before a change that didn't finish (one made for it goes).
fn put_back(ui: &Ui, files: &[Copy]) {
    for f in files {
        let path = f.clip.trim_start_matches("file:");
        let _ = match &f.before {
            Some(b) => churchshow::safewrite::write_kept(path.as_ref(), b),
            None => std::fs::remove_file(path),
        };
        ui.invalidate(&f.clip);
    }
}

/// Takes slides (`cards`) out of the service shown. A group with every slide picked goes; the others keep the rest,
/// on the service's own copy (the library, Lyrics and the Bible don't change). One Undo.
pub(super) fn take_out(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, cards: &[usize]) {
    let mut files = Vec::new();
    let result = (|| {
        let list = crate::oplist::find(current.strip_prefix("op:").unwrap_or_default()).ok_or_else(|| anyhow::anyhow!("That service isn't there any more. Choose another one and try again."))?;
        let picked = picked_slides(ui, current, cards)?;
        let (mut items, mut gone) = (list.items.clone(), Vec::new());
        for (p, held, count) in &picked {
            let entry = list.items.get(*p).ok_or_else(|| anyhow::anyhow!("Those slides changed. Try again."))?;
            if held.len() >= *count {
                gone.push(*p);
                continue;
            }
            let copy = change_copy(ui, entry, |path, cues| {
                let out = held.iter().map(|h| cues.get(*h).cloned()).collect::<Option<Vec<_>>>().ok_or_else(|| anyhow::anyhow!("Those slides changed. Try again."))?;
                ui.native_pres_delete_slides(path, &out)
            })?;
            items[*p].src = copy.clip.clone();
            files.push(copy);
        }
        for p in gone.iter().rev() {
            items.remove(*p);
        }
        let n: usize = picked.iter().map(|(_, held, _)| held.len()).sum();
        let label = match picked.as_slice() {
            [(p, _, _)] if gone.is_empty() => format!("Removed {} from “{}”", super::panels::slides(n), list.items[*p].name),
            [(p, _, _)] => format!("Removed “{}”", list.items[*p].name),
            _ if gone.len() == picked.len() => format!("Removed {} groups", gone.len()),
            _ => format!("Removed {}", super::panels::slides(n)),
        };
        anyhow::Ok((list.items, items, label))
    })();
    match result {
        Ok((before, after, label)) => {
            state.borrow_mut().slide_picks.clear();
            commit(ui, ws, state, current, &label, before, after, files);
        }
        Err(e) => {
            put_back(ui, &files);
            super::fail(ws, e.to_string());
        }
    }
}

/// Changes one slide (`card`) on the service's own copy of its group. One Undo, called `label` with the group's name.
pub(super) fn change_slide(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, card: usize, label: &str, f: impl FnOnce(&str, &str) -> anyhow::Result<()>) {
    let result = (|| {
        let list = crate::oplist::find(current.strip_prefix("op:").unwrap_or_default()).ok_or_else(|| anyhow::anyhow!("That service isn't there any more. Choose another one and try again."))?;
        let gone = || anyhow::anyhow!("That slide changed. Try again.");
        let (p, held, _) = picked_slides(ui, current, &[card])?.pop().ok_or_else(gone)?;
        let entry = list.items.get(p).ok_or_else(gone)?;
        let copy = change_copy(ui, entry, |path, cues| f(path, cues.get(held[0]).ok_or_else(gone)?))?;
        let mut items = list.items.clone();
        items[p].src = copy.clip.clone();
        anyhow::Ok((format!("{label} “{}”", entry.name), list.items.clone(), items, copy))
    })();
    match result {
        Ok((label, before, after, copy)) => commit(ui, ws, state, current, &label, before, after, vec![copy]),
        Err(e) => super::fail(ws, e.to_string()),
    }
}

/// The group at `pos` once more, right after itself. The service's own copy of slides is copied too, so that changing
/// one group doesn't change the other.
pub(super) fn duplicate_group(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, pos: usize) {
    let Some(list) = crate::oplist::find(current.strip_prefix("op:").unwrap_or_default()) else { return };
    let Some(mut entry) = list.items.get(pos).cloned() else { return super::fail(ws, "That group isn't there any more. Try again.") };
    let mut made = Vec::new();
    if let Err(e) = own_copies(ui, &mut entry, &mut made) {
        for clip in made {
            let _ = std::fs::remove_file(path_of_clip(&clip));
        }
        return super::fail(ws, e.to_string());
    }
    let label = format!("Duplicated “{}”", entry.name);
    services::change(ui, ws, state, current, &label, |l| {
        anyhow::ensure!(pos < l.items.len(), "That group isn't there any more. Try again.");
        l.items.insert(pos + 1, entry);
        Ok(())
    });
}

/// A copy of service `id` on `date` named `name`. It has its own copies of slides and looks made for that service, so
/// changing one service never changes the other. Returns its id.
pub(super) fn copy_service(ui: &Ui, id: &str, date: Option<&str>, name: &str) -> anyhow::Result<String> {
    let mut made = Vec::new();
    let result = ui.native_service_copy(id, date, |l| {
        l.name = name.to_string();
        l.for_each_entry(|e| own_copies(ui, e, &mut made))
    });
    if result.is_err() {
        for clip in made {
            let _ = std::fs::remove_file(path_of_clip(&clip));
        }
    }
    result
}

fn path_of_clip(clip: &str) -> &str {
    clip.trim_start_matches("file:")
}

/// `own_entry`, and the item's own look (Edit Look…) copied too. What it makes goes in `made`.
fn own_copies(ui: &Ui, e: &mut Entry, made: &mut Vec<String>) -> anyhow::Result<()> {
    if own_entry(ui, e)? {
        made.push(e.src.clone());
    }
    let mut look = |t: &str| -> anyhow::Result<Option<String>> {
        let path = std::path::Path::new(t);
        if !path.is_file() || !(ui.native_is_service_clip(path) || crate::teams::is_cache_path(path)) {
            return Ok(None);
        }
        let copy = ui.native_service_clip_of(&format!("file:{t}"), &e.name)?.display().to_string();
        made.push(copy.clone());
        Ok(Some(copy))
    };
    if let Some(json) = e.src.strip_prefix("song:") {
        if let Ok(mut spec) = serde_json::from_str::<crate::deck::SongSpec>(json)
            && let Some(copy) = spec.template.as_deref().map(&mut look).transpose()?.flatten()
        {
            spec.template = Some(copy);
            e.src = format!("song:{}", serde_json::to_string(&spec)?);
        }
    } else if let Some(copy) = e.template().map(str::to_string).as_deref().map(&mut look).transpose()?.flatten() {
        e.set_template(Some(&copy));
    }
    Ok(())
}

/// Makes a copied item stand on its own: no shared id, and its own copy of a service's slides. True when it made one.
fn own_entry(ui: &Ui, e: &mut Entry) -> anyhow::Result<bool> {
    for key in [crate::teams::ITEM_ID, "planner_item_id"] {
        e.extra.remove(key);
    }
    // Slides that aren't on this computer can't be copied. The item stays as it is.
    let Some(path) = e.src.strip_prefix("file:").map(std::path::PathBuf::from).filter(|p| p.is_file()) else { return Ok(false) };
    if !super::service_clips::is_presentation(&e.src) || !(ui.native_is_service_clip(&path) || crate::teams::is_cache_path(&path)) {
        return Ok(false);
    }
    e.src = format!("file:{}", ui.native_service_clip_of(&e.src, &e.name)?.display());
    Ok(true)
}

/// A picture in hand from the service shown: a picture item (all of it), or one picture slide of a
/// group (a presentation in the service whose slide is only a picture or video).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Held {
    Item { pos: usize, path: String },
    Slide { pos: usize, offset: usize, path: String },
}

impl Held {
    fn pos(&self) -> usize {
        match self {
            Held::Item { pos, .. } | Held::Slide { pos, .. } => *pos,
        }
    }
}

/// The service's cards in hand (`cards`, in order) as pictures, or None if any of them isn't one (a
/// song's or a passage's slide, a slide with words): those keep moving their whole item.
pub(super) fn held_pictures(ui: &Ui, current: &str, cards: &[usize]) -> Option<Vec<Held>> {
    let list = crate::oplist::find(current.strip_prefix("op:")?)?;
    let (_, _, deck) = ui.native_deck(current).ok()?;
    let pos: Vec<usize> = deck.iter().map(|s| s.service_item.as_ref().map_or(s.item, |x| x.position)).collect();
    let picture = |kind: churchshow::media::MediaKind| matches!(kind, churchshow::media::MediaKind::Image | churchshow::media::MediaKind::Video);
    let mut cards = cards.to_vec();
    cards.sort_unstable();
    cards.dedup();
    let mut held: Vec<Held> = Vec::new();
    for c in cards {
        let (s, p) = (deck.get(c)?, *pos.get(c)?);
        let entry = list.items.get(p)?;
        if let Some(m) = entry.src.strip_prefix("media:") {
            let kind = churchshow::media::MediaKind::of_path(std::path::Path::new(m))?;
            if !picture(kind) {
                return None;
            }
            if !held.iter().any(|h| h.pos() == p) {
                held.push(Held::Item { pos: p, path: m.to_string() });
            }
            continue;
        }
        let media = s.media.as_ref().filter(|m| picture(m.kind))?;
        let path = media.path.as_ref()?.to_string_lossy().into_owned();
        if !takes_slides(&entry.src) || !s.text.trim().is_empty() {
            return None;
        }
        let first = (0..=c).rev().take_while(|i| pos[*i] == p).last()?;
        held.push(Held::Slide { pos: p, offset: c - first, path });
    }
    (!held.is_empty()).then_some(held)
}

/// Whether every group a slide in hand comes from is in hand whole (`count`: each item's slides), so
/// moving them between items moves those items as they are.
pub(super) fn all_whole(held: &[Held], count: impl Fn(usize) -> usize) -> bool {
    held.iter().all(|h| match h {
        Held::Item { .. } => true,
        Held::Slide { pos, .. } => held.iter().filter(|x| matches!(x, Held::Slide { pos: q, .. } if q == pos)).count() >= count(*pos),
    })
}

/// Whether these cards of the service shown are only part of a group, so they move on their own: the slides by
/// group (`picked_slides`). None: whole groups, a playlist, or a group that can't be split (a PDF, a trivia game), which move as they are.
fn splits(ui: &Ui, current: &str, cards: &[usize]) -> Option<Vec<(usize, Vec<usize>, usize)>> {
    let id = current.strip_prefix("op:")?;
    if !super::service_clips::edits_clips(id) {
        return None;
    }
    let list = crate::oplist::find(id)?;
    let picked = picked_slides(ui, current, cards).ok()?;
    let by_slide = |p: usize| list.items.get(p).is_some_and(|e| menus::by_slide(&e.src));
    let part = picked.iter().any(|(_, held, count)| held.len() < *count);
    (part && picked.iter().all(|(p, ..)| by_slide(*p))).then_some(picked)
}

/// The first card of the group the slides in hand (`cards`) are part of, when it's one group: its box takes them, at
/// its start and end too.
pub(super) fn held_group(ui: &Ui, current: &str, cards: &[usize]) -> Option<usize> {
    match splits(ui, current, cards)?.as_slice() {
        [(_, held, _)] => Some(cards.iter().min()? - held.first()?),
        _ => None,
    }
}

/// Slides in hand (`cards`), some of them with words, let go by `card`: they move on their own, among their group's
/// slides, into another group's, or between two groups as a group of their own. False when they don't (`splits`), so
/// their whole groups move.
#[allow(clippy::too_many_arguments)]
pub(super) fn move_slides(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, cards: &[usize], card: Option<usize>, after: bool, aim: Aim, copy: bool) -> bool {
    let Some(picked) = splits(ui, current, cards) else { return false };
    let own = held_group(ui, current, cards).zip(card.filter(|_| aim != Aim::Between)).and_then(|(first, c)| {
        let (p, _, count) = picked.first()?;
        (first..first + count).contains(&c).then_some((*p, c - first))
    });
    if let Some((pos, offset)) = own.or_else(|| inside_item(ui, current, card?, after, aim, false)) {
        slides_into(ui, ws, state, current, &picked, pos, offset, after, copy);
    } else if let Some(gap) = gap_for(ui, state, current, card, after) {
        to_place(ui, ws, state, current, cards, current.strip_prefix("op:").unwrap_or_default(), Some(gap), copy);
    }
    true
}

/// The slide of a group of `n` that slides moving within it (`moving`) go by, and whether after it: the nearest one that
/// stays put to slide `offset`, where they were let go (after or before it). None when all of them move.
fn stays(n: usize, moving: &[usize], offset: usize, after: bool) -> Option<(usize, bool)> {
    let gap = offset + usize::from(after);
    let put = |i: &usize| !moving.contains(i);
    (0..gap.min(n)).rev().find(put).map(|i| (i, true)).or_else(|| (gap..n).find(put).map(|i| (i, false)))
}

/// Slides of a service's groups (`picked`) into group `pos` by its slide `offset`, on the service's own copy of each
/// group. A group left with no slides leaves the service, and a song keeps the slides taken to another group. One Undo.
#[allow(clippy::too_many_arguments)]
fn slides_into(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, picked: &[(usize, Vec<usize>, usize)], pos: usize, offset: usize, after: bool, copy: bool) {
    let (mut files, mut made): (Vec<Copy>, Vec<String>) = (Vec::new(), Vec::new());
    let result = (|| {
        let gone = || anyhow::anyhow!("Those slides changed. Try again.");
        let list = crate::oplist::find(current.strip_prefix("op:").unwrap_or_default()).ok_or_else(gone)?;
        let target = list.items.get(pos).ok_or_else(gone)?;
        anyhow::ensure!(target.src.starts_with("song:") || takes_slides(&target.src), "“{}” can't take slides in the middle. Drop it before or after it instead.", target.name);
        // Moved within the group, the slides themselves. The others come from a copy of their group made for this.
        let within = |p: usize| p == pos && !copy;
        let mut from: Vec<Option<(String, Vec<String>)>> = Vec::new();
        for (p, held, _) in picked {
            if within(*p) {
                from.push(None);
                continue;
            }
            let e = list.items.get(*p).ok_or_else(gone)?;
            let path = ui.native_service_clip_of(&e.src, &e.name)?.display().to_string();
            made.push(format!("file:{path}"));
            let ids: Vec<String> = ui.native_deck(&format!("file:{path}"))?.2.iter().map(|s| s.uuid.clone()).collect();
            from.push(Some((path, held.iter().map(|h| ids.get(*h).cloned()).collect::<Option<Vec<_>>>().ok_or_else(gone)?)));
        }
        let moving = picked.iter().find(|(p, ..)| within(*p)).map_or(&[][..], |(_, held, _)| held.as_slice());
        let mut same = false;
        let changed = change_copy(ui, target, |path, cues| {
            let Some((at, mut after)) = stays(cues.len(), moving, offset, after) else {
                same = true;
                return Ok(());
            };
            let mut anchor = cues[at].clone();
            for ((_, held, _), source) in picked.iter().zip(&from) {
                let ids = match source {
                    Some((path_from, ids)) => ui.native_pres_copy_slides(path, path_from, ids)?,
                    None => held.iter().map(|h| cues.get(*h).cloned()).collect::<Option<Vec<_>>>().ok_or_else(gone)?,
                };
                let moved = ui.native_pres_move_slides(path, &ids, &anchor, after)?;
                same = moved.is_none() && source.is_none() && picked.len() == 1;
                anchor = ids.last().cloned().ok_or_else(gone)?;
                after = true;
            }
            Ok(())
        })?;
        let mut new_src = vec![(pos, changed.clip.clone())];
        files.push(changed);
        if same {
            return Ok(None);
        }
        let (mut leaving, mut kept) = (Vec::new(), copy);
        for (p, held, count) in picked.iter().filter(|(p, ..)| *p != pos && !copy) {
            let e = &list.items[*p];
            if held.len() >= *count {
                leaving.push(*p);
            } else if e.src.starts_with("song:") {
                kept = true;
            } else {
                let rest = change_copy(ui, e, |path, cues| {
                    let out = held.iter().map(|h| cues.get(*h).cloned()).collect::<Option<Vec<_>>>().ok_or_else(gone)?;
                    ui.native_pres_delete_slides(path, &out)
                })?;
                new_src.push((*p, rest.clip.clone()));
                files.push(rest);
            }
        }
        let n: usize = picked.iter().map(|(_, held, _)| held.len()).sum();
        let what = if n == 1 { "slide".to_string() } else { format!("{n} slides") };
        let into = if picked.iter().all(|(p, ..)| *p == pos) { "in" } else { "into" };
        let label = format!("{} {what} {into} “{}”", if kept { "Copied" } else { "Moved" }, target.name);
        let after = items_after(&list.items, &leaving, &new_src, usize::MAX, Vec::new());
        anyhow::Ok(Some((label, list.items.clone(), after)))
    })();
    for clip in made {
        let _ = std::fs::remove_file(path_of_clip(&clip));
        ui.invalidate(&clip);
    }
    match result {
        Ok(Some((label, before, after))) => commit(ui, ws, state, current, &label, before, after, files),
        Ok(None) => {
            put_back(ui, &files);
            ws.set_status("Already there".into());
        }
        Err(e) => {
            put_back(ui, &files);
            super::fail(ws, e.to_string());
        }
    }
}

/// Where pictures in hand go: into item `pos` by its slide `offset` (after it, or before it), or as
/// items of their own into the gap before list item `gap`.
pub(super) enum To {
    Into { pos: usize, offset: usize, after: bool },
    Gap(usize),
}

/// What a move of pictures does to the list: the items before, which leave, which take a new source
/// (their service copy), and the new items going into the gap (before list item `at`).
fn items_after(before: &[Entry], gone: &[usize], new_src: &[(usize, String)], at: usize, added: Vec<Entry>) -> Vec<Entry> {
    let mut out = Vec::with_capacity(before.len() + added.len());
    let mut added = Some(added);
    for (i, e) in before.iter().enumerate() {
        if i == at {
            out.extend(added.take().unwrap_or_default());
        }
        if gone.contains(&i) {
            continue;
        }
        let mut e = e.clone();
        if let Some((_, src)) = new_src.iter().find(|(p, _)| *p == i) {
            e.src = src.clone();
        }
        out.push(e);
    }
    out.extend(added.take().unwrap_or_default());
    out
}

/// Pictures in hand (picture items and picture slides of groups) moved into another group at a slide,
/// or out between two items as pictures of their own. Slides leave their group's service copy (the
/// library doesn't change); a group left with no slides leaves the service, and picture items that
/// moved into a group leave the list. One Undo puts every group and the list back.
pub(super) fn move_pictures(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, held: Vec<Held>, to: To) {
    let id = current.strip_prefix("op:").unwrap_or_default().to_string();
    let Some(list) = crate::oplist::find(&id) else { return };
    let Ok((_, _, deck)) = ui.native_deck(current) else { return };
    let count = |p: usize| deck.iter().filter(|s| s.service_item.as_ref().map_or(s.item, |x| x.position) == p).count();
    let target = match to {
        To::Into { pos, .. } => Some(pos),
        To::Gap(_) => None,
    };
    // Picture items dropped into their own box stay where they are.
    let held: Vec<Held> = held.into_iter().filter(|h| !matches!(h, Held::Item { pos, .. } if Some(*pos) == target)).collect();
    if held.is_empty() {
        return;
    }
    // The groups whose every slide is in hand leave the list (unless one of them is where they go).
    let mut groups: Vec<usize> = held.iter().filter(|h| matches!(h, Held::Slide { .. })).map(Held::pos).collect();
    groups.sort_unstable();
    groups.dedup();
    let emptied: Vec<usize> = groups.iter().copied().filter(|p| Some(*p) != target && held.iter().filter(|h| matches!(h, Held::Slide { pos, .. } if pos == p)).count() >= count(*p)).collect();
    // Service copies: the target and every group that keeps some slides.
    let mut copies: Vec<(usize, String, bool)> = Vec::new();
    let mut made: Vec<String> = Vec::new();
    let ready = (|| -> anyhow::Result<()> {
        anyhow::ensure!(super::service_clips::edits_clips(&id), "This service can't be changed here.");
        let mut want: Vec<usize> = groups.iter().copied().filter(|p| !emptied.contains(p)).collect();
        want.extend(target);
        want.sort_unstable();
        want.dedup();
        for p in want {
            let e = list.items.get(p).ok_or_else(|| anyhow::anyhow!("That item isn't there any more. Try again."))?;
            anyhow::ensure!(takes_slides(&e.src), "“{}” can't take slides. Drop it before or after it instead.", e.name);
            let (clip, new) = super::service_clips::clip_for(ui, &e.src, &e.name)?;
            if new {
                made.push(clip.clone());
            }
            copies.push((p, clip, new));
        }
        Ok(())
    })();
    let path_of = |p: usize| copies.iter().find(|(q, _, _)| *q == p).map(|(_, c, _)| c.strip_prefix("file:").unwrap_or_default().to_string());
    let undo_made = |made: &[String]| {
        for c in made {
            if let Some(p) = c.strip_prefix("file:") {
                let _ = std::fs::remove_file(p);
            }
            ui.invalidate(c);
        }
    };
    if let Err(e) = ready {
        undo_made(&made);
        return super::fail(ws, e.to_string());
    }
    let before: Vec<(String, Option<Vec<u8>>)> = copies.iter().map(|(_, c, new)| (c.clone(), if *new { None } else { churchshow::safewrite::read(c.strip_prefix("file:").unwrap_or_default().as_ref()).ok() })).collect();
    let cues = |path: &str| -> anyhow::Result<Vec<String>> {
        let clip = format!("file:{path}");
        ui.invalidate(&clip);
        Ok(ui.native_deck(&clip)?.2.iter().map(|s| s.uuid.clone()).collect())
    };
    let result = (|| -> anyhow::Result<()> {
        // Each slide in hand by its id in its group's copy (groups that leave whole aren't changed).
        let mut ids: Vec<Option<(String, String)>> = Vec::new();
        for h in &held {
            ids.push(match h {
                Held::Slide { pos, offset, .. } => match path_of(*pos) {
                    Some(path) => Some((path.clone(), cues(&path)?.get(*offset).cloned().ok_or_else(|| anyhow::anyhow!("Those slides changed. Try again."))?)),
                    None => None,
                },
                Held::Item { .. } => None,
            });
        }
        if let To::Into { pos, offset, after } = to {
            let dest = path_of(pos).unwrap_or_default();
            let start = cues(&dest)?;
            let gone = || anyhow::anyhow!("That place isn't there any more. Try again.");
            let mut anchor = start.get(if after { offset } else { offset.saturating_sub(1) }).cloned().ok_or_else(gone)?;
            let mut before_anchor = !after && offset == 0;
            for (h, id) in held.iter().zip(&ids) {
                let new: Vec<String> = match (h, id) {
                    (_, Some((src, cue))) if *src == dest => {
                        // Within the group itself: the slide moves (by itself it's already there).
                        if *cue != anchor {
                            ui.native_pres_move_slides(&dest, std::slice::from_ref(cue), &anchor, !before_anchor)?;
                        }
                        anchor = cue.clone();
                        before_anchor = false;
                        continue;
                    }
                    (_, Some((src, cue))) => ui.native_pres_copy_slides(&dest, src, std::slice::from_ref(cue))?,
                    (Held::Item { path, .. } | Held::Slide { path, .. }, None) => {
                        let had = cues(&dest)?;
                        ui.native_pres_media(&dest, path)?;
                        cues(&dest)?.into_iter().filter(|c| !had.contains(c)).collect()
                    }
                };
                let Some(last) = new.last().cloned() else { continue };
                ui.native_pres_move_slides(&dest, &new, &anchor, !before_anchor)?;
                anchor = last;
                before_anchor = false;
            }
        }
        // The slides that moved out leave the groups that keep some.
        let mut out: Vec<(String, Vec<String>)> = Vec::new();
        for (src, cue) in ids.iter().flatten() {
            if matches!(to, To::Into { pos, .. } if path_of(pos).as_deref() == Some(src.as_str())) {
                continue;
            }
            match out.iter_mut().find(|(p, _)| p == src) {
                Some((_, v)) => v.push(cue.clone()),
                None => out.push((src.clone(), vec![cue.clone()])),
            }
        }
        for (src, gone) in &out {
            ui.native_pres_delete_slides(src, gone)?;
        }
        Ok(())
    })();
    if let Err(e) = result {
        for (clip, b) in &before {
            if let (Some(b), Some(p)) = (b, clip.strip_prefix("file:")) {
                let _ = churchshow::safewrite::write_kept(p.as_ref(), b);
            }
            ui.invalidate(clip);
        }
        undo_made(&made);
        return super::fail(ws, e.to_string());
    }
    // The list: copies in use, picture items that moved and emptied groups leave, new picture items go in.
    let mut gone: Vec<usize> = held.iter().filter(|h| matches!(h, Held::Item { .. })).map(Held::pos).collect();
    gone.extend(&emptied);
    let new_src: Vec<(usize, String)> = copies.iter().map(|(p, c, _)| (*p, c.clone())).collect();
    let (at, added) = match to {
        To::Gap(at) => {
            let added = held.iter().map(|h| match h {
                Held::Item { pos, .. } => list.items[*pos].clone(),
                Held::Slide { path, .. } => {
                    let name = std::path::Path::new(path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    Entry::new(&name, &format!("media:{path}"))
                }
            });
            (at, added.collect())
        }
        To::Into { .. } => (usize::MAX, Vec::new()),
    };
    let items_before = list.items.clone();
    let after_items = items_after(&items_before, &gone, &new_src, at, added);
    let n = held.len();
    let what = if n == 1 { "picture".to_string() } else { format!("{n} pictures") };
    let label = match to {
        To::Into { pos, .. } => format!("Moved {what} into “{}”", items_before[pos].name),
        To::Gap(_) => format!("Moved {what}"),
    };
    let files = copies
        .iter()
        .zip(before)
        .map(|((_, clip, _), (_, b))| Copy { clip: clip.clone(), before: b, after: churchshow::safewrite::read(clip.strip_prefix("file:").unwrap_or_default().as_ref()).unwrap_or_default() })
        .collect();
    commit(ui, ws, state, current, &label, items_before, after_items, files);
}

/// A list with items taken out (`gone`), others given a new source (their service copy), and `added` at the end of
/// `section` (or of one of its lanes; with no section, where new items go).
fn moved_to(list: &List, gone: &[usize], new_src: &[(usize, String)], section: Option<&str>, lane: Option<&str>, added: Vec<Entry>) -> anyhow::Result<List> {
    let missing = || anyhow::anyhow!("That section isn't there any more. Try again.");
    // By its heading's place: a section saved without an id goes by its place, which shifts as items leave.
    let at = section.map(|k| list.section(k).map(|s| s.at).ok_or_else(missing)).transpose()?;
    let mut out = list.clone();
    out.items = items_after(&list.items, gone, new_src, usize::MAX, Vec::new());
    let at = at.map(|at| at.map(|a| a - gone.iter().filter(|g| **g < a).count()));
    for e in added {
        let Some(at) = at else {
            out.add_in(e, None)?;
            continue;
        };
        match (out.sections().into_iter().find(|s| s.at == at).map(|s| s.key()), lane) {
            (Some(key), Some(lane)) => out.lane_add(&key, lane, e)?,
            (Some(key), None) => out.add_in(e, Some(&key))?,
            (None, _) => out.items.insert(0, e),
        }
    }
    Ok(out)
}

/// The service's cards in hand, let go on a section, a lane or another service (`target`: "id", "id#section" or
/// "id#section@lane"). In the same service they move there. Another service gets copies, and so does the same one
/// with Alt held (`copy`). An item with every slide in hand goes as it is. Some slides of a presentation or Bible
/// passage go as a new group. Some of a song's go as a group too, and the song keeps them.
pub(super) fn to_section(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, cards: &[usize], target: &str, copy: bool) {
    to_place(ui, ws, state, current, cards, target, None, copy);
}

/// `to_section`, or into the gap before item `gap` of the service `target`.
#[allow(clippy::too_many_arguments)]
fn to_place(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, cards: &[usize], target: &str, gap: Option<usize>, copy: bool) {
    let mut made: Vec<String> = Vec::new();
    if let Err(e) = send(ui, ws, state, current, cards, target, gap, copy, &mut made) {
        for clip in made {
            let _ = std::fs::remove_file(clip.trim_start_matches("file:"));
            ui.invalidate(&clip);
        }
        super::fail(ws, e.to_string());
    }
}

#[allow(clippy::too_many_arguments)]
fn send(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, current: &str, cards: &[usize], target: &str, gap: Option<usize>, copy: bool, made: &mut Vec<String>) -> anyhow::Result<()> {
    let id = current.strip_prefix("op:").unwrap_or_default();
    let (to, place) = crate::oplist::split_key(target);
    let (section, lane) = match place.map(|p| p.split_once('@').map_or((p, None), |(s, l)| (s, Some(crate::lanelist::known(l))))) {
        Some((s, l)) => (Some(s), l),
        None => (None, None),
    };
    let gone = || anyhow::anyhow!("Those slides changed. Try again.");
    let from = crate::oplist::find(id).ok_or_else(gone)?;
    let dest = crate::oplist::find(to).ok_or_else(|| anyhow::anyhow!("That service isn't there any more. Choose another one and try again."))?;
    anyhow::ensure!(crate::teams::can_edit_service(&dest.id), "You can view “{}”, but not change it.", dest.name);
    let same = from.id == dest.id;
    let moving = same && !copy;
    let deck = ui.native_deck(current)?.2;
    let pos: Vec<usize> = deck.iter().map(|s| s.service_item.as_ref().map_or(s.item, |x| x.position)).collect();
    let items = by_item(&pos, cards).ok_or_else(gone)?;
    // Let go on the section they're in already: they stay.
    if moving && lane.is_none() && let Some(s) = section.and_then(|k| from.section(k)) && items.iter().all(|(p, ..)| s.items.contains(p)) {
        return Ok(());
    }
    let cues = |clip: &str| -> anyhow::Result<Vec<String>> {
        ui.invalidate(clip);
        Ok(ui.native_deck(clip)?.2.iter().map(|s| s.uuid.clone()).collect())
    };
    let (mut leaving, mut new_src, mut added, mut files) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let (mut n, mut kept) = (0, false);
    // Reads everything and makes the new groups first. Slides leave their old group only after that.
    let mut takes: Vec<(String, Vec<String>, bool)> = Vec::new();
    for (p, held, count) in &items {
        let e = from.items.get(*p).ok_or_else(gone)?;
        n += held.len();
        let song = e.src.starts_with("song:");
        let part = held.len() < *count && (song || super::service_clips::is_presentation(&e.src) || e.src.starts_with("scripture:"));
        if !part {
            let mut e = e.clone();
            if moving {
                leaving.push(*p);
            } else {
                // A service's own copy of slides belongs to that service: the other one gets its own.
                if own_entry(ui, &mut e)? {
                    made.push(e.src.clone());
                }
            }
            added.push(e);
            continue;
        }
        // Some of its slides: a new group with just those.
        let clip = format!("file:{}", ui.native_service_clip_of(&e.src, &e.name)?.display());
        made.push(clip.clone());
        let all = cues(&clip)?;
        anyhow::ensure!(held.iter().all(|h| *h < all.len()), gone());
        let rest: Vec<String> = all.iter().enumerate().filter(|(i, _)| !held.contains(i)).map(|(_, c)| c.clone()).collect();
        ui.native_pres_delete_slides(clip.trim_start_matches("file:"), &rest)?;
        ui.invalidate(&clip);
        let mut entry = e.clone();
        entry.src = clip;
        for key in [crate::teams::ITEM_ID, "planner_item_id"] {
            entry.extra.remove(key);
        }
        added.push(entry);
        if !moving {
            continue;
        }
        if song {
            kept = true;
            continue;
        }
        let (own, new) = super::service_clips::clip_for(ui, &e.src, &e.name)?;
        if new {
            made.push(own.clone());
        }
        let ids = cues(&own)?;
        let out = held.iter().map(|h| ids.get(*h).cloned()).collect::<Option<Vec<_>>>().ok_or_else(gone)?;
        new_src.push((*p, own.clone()));
        takes.push((own, out, new));
    }
    let after = match gap {
        Some(at) => items_after(&dest.items, &leaving, &new_src, at, added),
        None => moved_to(&dest, &leaving, &new_src, section, lane.as_deref(), added)?.items,
    };
    for (own, out, new) in takes {
        let path = own.trim_start_matches("file:").to_string();
        let before = if new { None } else { Some(churchshow::safewrite::read(path.as_ref())?) };
        let done = ui.native_pres_delete_slides(&path, &out).and_then(|_| Ok(churchshow::safewrite::read(path.as_ref())?));
        match done {
            Ok(bytes) => files.push(Copy { clip: own, before, after: bytes }),
            Err(e) => {
                files.push(Copy { clip: own, before, after: Vec::new() });
                for f in &files {
                    if let Some(b) = &f.before {
                        let _ = churchshow::safewrite::write_kept(f.clip.trim_start_matches("file:").as_ref(), b);
                    }
                    ui.invalidate(&f.clip);
                }
                return Err(e);
            }
        }
    }
    let what = if n == 1 { "slide".to_string() } else { format!("{n} slides") };
    let lane_name = lane.as_ref().map(|l| crate::lanelist::read().into_iter().find(|d| d.id == *l).map_or_else(|| l.clone(), |d| d.name));
    let place = lane_name.or_else(|| section.and_then(|k| dest.section(k)).map(|s| if same { s.name } else { format!("{} · {}", dest.label(), s.name) }))
        .unwrap_or_else(|| dest.label());
    let verb = if moving && !kept { "Moved" } else { "Copied" };
    commit(ui, ws, state, &format!("op:{}", dest.id), &if gap.is_some() { format!("{verb} {what}") } else { format!("{verb} {what} to “{place}”") }, dest.items.clone(), after, files);
    Ok(())
}

/// A presentation's list, or one section of it (`from`: "op:id" or "op:id#section"), copied to `target` ("id",
/// "id#section" or "id#section@lane"). On a whole service its sections come along with their lanes and loops, before
/// the closing loop. On a section, a lane or between two groups (`gap`: before that item) only the groups go in.
pub(super) fn send_list(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, from: &str, name: &str, target: &str, gap: Option<usize>) {
    let mut made: Vec<String> = Vec::new();
    if let Err(e) = copy_list(ui, ws, state, from, name, target, gap, &mut made) {
        for clip in made {
            let _ = std::fs::remove_file(clip.trim_start_matches("file:"));
            ui.invalidate(&clip);
        }
        super::fail(ws, e.to_string());
    }
}

#[allow(clippy::too_many_arguments)]
fn copy_list(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, from: &str, name: &str, target: &str, gap: Option<usize>, made: &mut Vec<String>) -> anyhow::Result<()> {
    let (from, key) = services::split(from);
    let from = crate::oplist::find(from.trim_start_matches("op:")).ok_or_else(|| anyhow::anyhow!("That presentation isn't there any more."))?;
    let (to, place) = crate::oplist::split_key(target);
    let dest = crate::oplist::find(to).ok_or_else(|| anyhow::anyhow!("That service isn't there any more. Choose another one and try again."))?;
    anyhow::ensure!(crate::teams::can_edit_service(&dest.id), "You can view “{}”, but not change it.", dest.name);
    if from.id == dest.id {
        ws.set_status("It's already in this presentation. To move a section, right-click it and choose Move Up or Move Down.".into());
        return Ok(());
    }
    let sections: Vec<_> = from.sections().into_iter().filter(|s| key.is_none_or(|k| s.key() == k)).collect();
    anyhow::ensure!(!sections.is_empty(), "That section isn't there any more.");
    let headings = place.is_none() && gap.is_none() && dest.is_service();
    // Each group made for this presentation belongs to it: the service gets a copy of its own.
    let mut own = |src: &str, name: &str| -> anyhow::Result<String> {
        if !src.strip_prefix("file:").is_some_and(|p| ui.native_is_service_clip(std::path::Path::new(p))) {
            return Ok(src.to_string());
        }
        let copy = format!("file:{}", ui.native_service_clip_of(src, name)?.display());
        made.push(copy.clone());
        Ok(copy)
    };
    let (mut added, mut left_lanes) = (Vec::new(), false);
    for s in &sections {
        if headings {
            // The section every presentation starts with takes the presentation's name.
            let title = if s.at.is_none() || s.name == crate::oplist::SLIDES_SECTION { name } else { s.name.as_str() };
            let mut heading = match s.at {
                Some(at) => crate::oplist::heading_copy(&from.items[at], title),
                None => crate::oplist::heading_copy(&crate::oplist::section_of_kind(title, crate::oplist::SectionKind::Other), title),
            };
            for item in heading.extra.get_mut("lanes").and_then(|v| v.as_array_mut()).into_iter().flatten()
                .filter_map(|lane| lane.get_mut("items").and_then(|v| v.as_array_mut())).flatten()
            {
                if let Some(src) = item["src"].as_str().map(str::to_string) {
                    item["src"] = own(&src, item["name"].as_str().unwrap_or_default())?.into();
                }
            }
            added.push(heading);
        } else {
            left_lanes |= !s.lanes.is_empty();
        }
        for e in &from.items[s.items.clone()] {
            added.push(Entry { src: own(&e.src, &e.name)?, ..e.clone() });
        }
    }
    let mut after = dest.clone();
    let mut label = dest.label();
    match (gap, place.map(|p| p.split_once('@').map_or((p, None), |(s, l)| (s, Some(crate::lanelist::known(l)))))) {
        (Some(gap), _) => {
            let at = gap.min(after.items.len());
            after.items.splice(at..at, added);
        }
        (None, Some((section, lane))) => {
            after = moved_to(&dest, &[], &[], Some(section), lane.as_deref(), added)?;
            if let Some(s) = dest.section(section) {
                label = format!("{label} · {}", s.name);
            }
        }
        (None, None) => {
            let last = after.sections().into_iter().next_back().filter(|s| headings && s.at.is_some_and(|at| at > 0) && s.kind == crate::oplist::SectionKind::Loop);
            let at = last.and_then(|s| s.at).unwrap_or(after.items.len());
            after.items.splice(at..at, added);
        }
    }
    let what = match key {
        Some(_) if sections[0].name != crate::oplist::SLIDES_SECTION => sections[0].name.clone(),
        _ => name.to_string(),
    };
    let lanes = if left_lanes { ", without its lanes" } else { "" };
    commit(ui, ws, state, &format!("op:{}", dest.id), &format!("Added “{what}” to “{label}”{lanes}"), dest.items.clone(), after.items, Vec::new());
    Ok(())
}

/// The lane open now: (list id, section key, lane id).
fn lane_here(state: &Rc<RefCell<State>>) -> Option<(String, String, String)> {
    let (key, screen) = super::screens::open_lane()?;
    let id = state.borrow().current.as_deref()?.strip_prefix("op:")?.to_string();
    Some((id, key, crate::lanelist::known(&screen)))
}

/// A new item into the lane open now, before or after tile `tile` (None: at the end).
pub(super) fn lane_insert(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, tile: Option<usize>, after: bool, name: &str, src: &str) {
    let Some((id, key, lane)) = lane_here(state) else { return };
    let entry = Entry::new(name, src);
    let said = format!("Added “{name}” to “{}”", super::playlists::pl_label(&format!("{id}#{key}@{lane}")));
    services::change(ui, ws, state, &format!("op:{id}"), &said, |l| {
        let Some(t) = tile else { return l.lane_add(&key, &lane, entry) };
        l.edit_lane(&key, &lane, |x| {
            let at = (t + usize::from(after)).min(x.items.len());
            x.items.insert(at, entry);
            Ok(())
        })
    });
}

/// A lane tile dragged to another place in its lane: before or after tile `tile` (None: the end).
pub(super) fn lane_move(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, from: usize, tile: Option<usize>, after: bool) {
    let Some((id, key, lane)) = lane_here(state) else { return };
    services::change(ui, ws, state, &format!("op:{id}"), "Moved in the lane", |l| {
        l.edit_lane(&key, &lane, |x| {
            anyhow::ensure!(from < x.items.len(), "That item isn't there any more");
            let gap = tile.map_or(x.items.len(), |t| t + usize::from(after)).min(x.items.len());
            if gap == from || gap == from + 1 {
                return Ok(());
            }
            let e = x.items.remove(from);
            x.items.insert(if gap > from { gap - 1 } else { gap }, e);
            Ok(())
        })
    });
}

#[cfg(test)]
mod tests {
    use super::{Onto, last_card_of_item, slot_in_item};

    // Cards of three items: item 0 has three slides, item 1 one, item 2 two.
    const POS: [usize; 6] = [0, 0, 0, 1, 2, 2];

    const SONG: &str = "song:{}";
    const PASSAGE: &str = "scripture:{}";
    const PICTURE: &str = "media:/a/Dawn.JPG";

    /// The box's zone with one picture in hand.
    fn box_of(src: &str, y: f32, open: bool) -> i32 {
        super::box_zone(y, if open { 200.0 } else { 36.0 }, open, false, Onto::of(src, true, true) == Onto::Group)
    }

    #[test]
    fn slides_moving_in_their_group_go_by_the_nearest_slide_that_stays() {
        use super::stays;
        assert_eq!(stays(4, &[3], 1, false), Some((0, true)), "the last verse before the second");
        assert_eq!(stays(4, &[3], 0, false), Some((0, false)), "to the front");
        assert_eq!(stays(4, &[0], 3, true), Some((3, true)), "to the end");
        assert_eq!(stays(4, &[1], 1, true), Some((0, true)), "let go on itself: it stays");
        assert_eq!(stays(5, &[1, 3], 1, true), Some((0, true)), "several, let go by one of them");
        assert_eq!(stays(3, &[0, 1], 0, false), Some((2, false)));
        assert_eq!(stays(2, &[0, 1], 0, true), None);
        assert_eq!(stays(3, &[], 1, true), Some((1, true)), "slides from another group");
    }

    #[test]
    fn a_picture_on_a_slide_with_words_asks_which() {
        use super::{Changes, changes};
        assert_eq!(changes(true, false, true, 4), Changes::Ask, "a verse of a song");
        assert_eq!(changes(true, true, true, 4), Changes::Ask, "words over a background of their own");
        assert_eq!(changes(true, true, false, 4), Changes::Slide, "a slide with only a picture");
        assert_eq!(changes(true, false, true, 1), Changes::Group, "the only slide of a song");
        assert_eq!(changes(true, true, true, 1), Changes::Slide);
        assert_eq!(changes(false, false, true, 4), Changes::Group, "a playlist, or a trivia game");
    }

    #[test]
    fn taking_the_groups_background_off_one_slide_leaves_the_others() {
        use churchshow::doc::{Doc, Slide};
        use churchshow::media::MediaKind;
        let mut doc = Doc::new("Test");
        for id in ["one", "two", "own"] {
            let mut s = Slide::blank(doc.size);
            s.id = id.into();
            doc.slides.push(s);
        }
        doc.set_slide_media("own", std::path::Path::new("/a/own.png"), MediaKind::Image).unwrap();
        super::keep_background_on_others(&mut doc, "one", std::path::Path::new("/a/group.png")).unwrap();
        let shows: Vec<Option<&str>> = doc.slides.iter().map(|s| s.media.as_ref().map(|m| m.path.as_str())).collect();
        assert_eq!(shows, [None, Some("/a/group.png"), Some("/a/own.png")]);
    }

    #[test]
    fn a_group_background_takes_the_place_of_backgrounds_behind_words() {
        use churchshow::doc::{Doc, Slide};
        use churchshow::media::MediaKind;
        let mut doc = Doc::new("Test");
        for (id, words) in [("words", true), ("picture", false)] {
            let mut s = Slide::blank(doc.size);
            s.id = id.into();
            if words {
                s.boxes = vec![churchshow::doc::TBox::new("Text", 0.0, 0.0, 100.0, 50.0, Default::default(), "center")];
            }
            doc.slides.push(s);
            if words {
                doc.set_text(id, 0, "Live words").unwrap();
            }
            doc.set_slide_media(id, std::path::Path::new("/a/old.png"), MediaKind::Image).unwrap();
        }
        let whole = doc.clone();
        super::clear_own_backgrounds(&mut doc).unwrap();
        assert!(doc.slides[0].media.is_none());
        assert!(doc.slides[1].media.is_some(), "a slide with only a picture keeps it");
        // Remove Background on one slide leaves the others.
        doc = whole;
        super::clear_slide_background(&mut doc, "picture").unwrap();
        assert!(doc.slides[0].media.is_some() && doc.slides[1].media.is_none());
        assert!(super::clear_slide_background(&mut doc, "gone").is_err());
    }

    #[test]
    fn one_picture_on_the_header_of_a_song_or_passage_is_its_background() {
        for src in [SONG, PASSAGE] {
            for open in [true, false] {
                for y in [0.0, 5.0, 18.0, 35.0] {
                    assert_eq!(box_of(src, y, open), 4, "{src} open={open} y={y}");
                }
            }
        }
    }

    #[test]
    fn one_picture_on_the_header_of_a_picture_goes_before_or_after_it() {
        for open in [true, false] {
            assert_eq!(box_of(PICTURE, 5.0, open), 1);
            assert_eq!(box_of(PICTURE, 30.0, open), 3);
        }
    }

    #[test]
    fn the_space_between_two_groups_is_a_new_item() {
        for src in [SONG, PASSAGE, PICTURE] {
            for open in [true, false] {
                let h = if open { 200.0 } else { 36.0 };
                assert_eq!(box_of(src, -26.0, open), 1);
                assert_eq!(box_of(src, -1.0, open), 1);
                // Closed boxes are 28 px apart: the next box takes the last 26, this one the first 2.
                assert_eq!(box_of(src, h + 1.0, open), 2);
                assert_eq!(box_of(src, h + 2.0, open), 0);
            }
        }
        // Under a song's slides, and under the last group of a section.
        assert_eq!(box_of(SONG, 195.0, true), 2);
        assert_eq!(box_of(PICTURE, 195.0, true), 2);
        assert_eq!(super::box_zone(220.0, 200.0, true, true, true), 2);
    }

    #[test]
    fn anything_else_on_a_songs_header_goes_before_or_after_it() {
        assert_eq!(super::box_zone(5.0, 36.0, false, false, false), 1);
        assert_eq!(super::box_zone(30.0, 36.0, false, false, false), 3);
    }

    #[test]
    fn one_picture_on_a_slide_goes_onto_its_middle_and_beside_its_edges() {
        let at = |x: f32, y: f32, src: &str| super::card_zone(x, y, 200.0, 120.0, false, Onto::of(src, true, true) as i32);
        for src in [SONG, PASSAGE, PICTURE] {
            assert_eq!(at(100.0, 60.0, src), 3, "{src}");
            assert_eq!(at(10.0, 60.0, src), 1, "{src}");
            // The gap between two verses.
            assert_eq!(at(-5.0, 60.0, src), 1, "{src}");
            assert_eq!(at(205.0, 60.0, src), 2, "{src}");
            assert_eq!(at(210.0, 60.0, src), 0, "{src}");
        }
        // Between two rows of verses is the song's box.
        assert_eq!(at(100.0, 125.0, SONG), 0);
        assert_eq!(at(100.0, 125.0, PICTURE), 3);
        // As a list, it's the gap between two verses.
        assert_eq!(super::card_zone(100.0, 58.0, 400.0, 56.0, true, Onto::Group as i32), 2);
    }

    #[test]
    fn what_cannot_go_onto_a_slide_goes_before_or_after_it() {
        // A song or several pictures in hand (-1), and one picture over a PDF's page.
        for onto in [-1, Onto::of("media:/a/Notes.pdf", false, false) as i32] {
            assert_eq!(super::card_zone(90.0, 60.0, 200.0, 120.0, false, onto), 1);
            assert_eq!(super::card_zone(110.0, 60.0, 200.0, 120.0, false, onto), 2);
        }
    }

    #[test]
    fn a_passage_changed_in_a_service_still_takes_a_background_by_its_header() {
        // A picture was put between two of its slides, so it's a presentation now.
        let changed = "file:/a/John 3-16.bcog";
        assert_eq!(Onto::of(changed, true, true), Onto::Group);
        for open in [true, false] {
            assert_eq!(box_of(changed, 18.0, open), 4);
        }
        // Nothing but pictures: one more goes into it.
        assert_eq!(Onto::of("file:/a/Photos.bcog", true, false), Onto::Background);
        assert_eq!(super::box_zone(30.0, 200.0, true, false, false), 3);
    }

    #[test]
    fn picked_cards_are_sorted_by_group_with_each_groups_size() {
        // Slide 2 of the first group, and all of the last group (picked out of order, one twice).
        assert_eq!(super::by_item(&POS, &[5, 1, 4, 5]), Some(vec![(0, vec![1], 3), (2, vec![0, 1], 2)]));
        assert_eq!(super::by_item(&POS, &[9]), None);
    }

    #[test]
    fn between_two_slides_of_one_item_is_inside_it() {
        assert_eq!(slot_in_item(&POS, 0, true, false), Some((0, 0)));
        assert_eq!(slot_in_item(&POS, 1, false, false), Some((0, 1)));
        assert_eq!(slot_in_item(&POS, 5, false, false), Some((2, 1)));
    }

    #[test]
    fn an_items_edges_are_between_items_unless_pictures_join() {
        // After the last slide, before the first, and a one-slide item's both sides.
        assert_eq!(slot_in_item(&POS, 2, true, false), None);
        assert_eq!(slot_in_item(&POS, 0, false, false), None);
        assert_eq!(slot_in_item(&POS, 3, true, false), None);
        assert_eq!(slot_in_item(&POS, 3, false, false), None);
        // Pictures into an item that takes slides: they join it at that edge.
        assert_eq!(slot_in_item(&POS, 2, true, true), Some((0, 2)));
        assert_eq!(slot_in_item(&POS, 0, false, true), Some((0, 0)));
        assert_eq!(slot_in_item(&POS, 3, true, true), Some((1, 0)));
        assert_eq!(slot_in_item(&POS, 3, false, true), Some((1, 0)));
    }

    #[test]
    fn moving_pictures_rebuilds_the_list_in_one_go() {
        use crate::oplist::Entry;
        let names = |v: &[Entry]| v.iter().map(|e| e.name.clone()).collect::<Vec<_>>().join(",");
        let before: Vec<Entry> = ["S", "a", "b", "c", "M"].iter().map(|n| Entry::new(n, &format!("media:/{n}.png"))).collect();
        // b moves into a (a now uses its copy); c's group emptied; nothing new.
        let out = super::items_after(&before, &[2, 3], &[(1, "file:/a.bcog".into())], usize::MAX, Vec::new());
        assert_eq!(names(&out), "S,a,M");
        assert_eq!(out[1].src, "file:/a.bcog");
        // A slide out of a into the gap before M: a new picture item there.
        let out = super::items_after(&before, &[], &[], 4, vec![Entry::new("x", "media:/x.png")]);
        assert_eq!(names(&out), "S,a,b,c,x,M");
        // Into the gap at the very end.
        let out = super::items_after(&before, &[1], &[], 5, vec![Entry::new("x", "media:/x.png")]);
        assert_eq!(names(&out), "S,b,c,M,x");
    }

    #[test]
    fn slides_move_to_the_end_of_a_section_or_into_its_lane() {
        use crate::oplist::{Entry, List, SectionKind, section_of_kind};
        let item = |n: &str| Entry::new(n, &format!("media:/{n}.png"));
        // One heading saved before headings had ids: it goes by its place.
        let mut old = section_of_kind("Response", SectionKind::Other);
        old.extra.remove("sid");
        let list = List { items: vec![section_of_kind("Pre", SectionKind::Loop), item("a"), item("b"), old, item("c")], ..Default::default() };
        let names = |l: &List| l.items.iter().map(|e| e.name.clone()).collect::<Vec<_>>().join(",");
        let keys: Vec<String> = list.sections().iter().map(|s| s.key()).collect();
        let out = super::moved_to(&list, &[1], &[], Some(&keys[1]), None, vec![item("a")]).unwrap();
        assert_eq!(names(&out), "Pre,b,Response,c,a");
        let out = super::moved_to(&list, &[4], &[(1, "file:/a.bcog".into())], Some(&keys[0]), None, vec![item("c")]).unwrap();
        assert_eq!(names(&out), "Pre,a,b,c,Response");
        assert_eq!(out.items[1].src, "file:/a.bcog");
        let out = super::moved_to(&list, &[2], &[], Some(&keys[1]), Some("left"), vec![item("b")]).unwrap();
        assert_eq!(names(&out), "Pre,a,Response,c");
        assert_eq!(out.sections()[1].lanes[0].items[0].name, "b");
        assert!(super::moved_to(&list, &[], &[], Some("nope"), None, vec![item("x")]).is_err());
    }

    #[test]
    fn a_group_is_whole_only_when_all_its_slides_are_in_hand() {
        use super::Held;
        let slide = |pos, offset| Held::Slide { pos, offset, path: "/p.png".into() };
        let count = |p: usize| if p == 1 { 3 } else { 1 };
        assert!(super::all_whole(&[Held::Item { pos: 2, path: "/p.png".into() }], count));
        assert!(!super::all_whole(&[slide(1, 0)], count));
        assert!(super::all_whole(&[slide(1, 0), slide(1, 1), slide(1, 2)], count));
        assert!(super::all_whole(&[slide(4, 0)], count));
    }

    #[test]
    fn the_box_means_the_end_of_its_item() {
        assert_eq!(last_card_of_item(&POS, 0), 2);
        assert_eq!(last_card_of_item(&POS, 1), 2);
        assert_eq!(last_card_of_item(&POS, 3), 3);
        assert_eq!(last_card_of_item(&POS, 4), 5);
        assert_eq!(last_card_of_item(&POS, 9), 9);
    }

    #[test]
    fn only_presentations_passages_and_pictures_take_slides() {
        assert!(super::takes_slides("file:/x/Welcome.bcog"));
        assert!(super::takes_slides("scripture:{}"));
        assert!(super::takes_slides("media:/x/logo.png"));
        assert!(super::takes_slides("media:/x/clip.mp4"));
        assert!(!super::takes_slides("media:/x/song.mp3"));
        assert!(!super::takes_slides("media:/x/pages.pdf"));
        assert!(!super::takes_slides("song:{}"));
        assert!(!super::takes_slides("file:/x/talk.pdf"));
    }

    #[test]
    fn moving_items_to_a_gap_keeps_their_order() {
        // The same arithmetic `move_items` uses on a list's items.
        let mut items: Vec<char> = "abcdef".chars().collect();
        let moved = [1usize, 2]; // b, c
        let gap = 5; // before f
        let taken: Vec<char> = moved.iter().rev().map(|i| items.remove(*i)).collect::<Vec<_>>().into_iter().rev().collect();
        let at = gap - moved.iter().filter(|i| **i < gap).count();
        for (k, e) in taken.into_iter().enumerate() {
            items.insert(at + k, e);
        }
        assert_eq!(items.iter().collect::<String>(), "adebcf");
    }
}
