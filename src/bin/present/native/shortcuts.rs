//! Keyboard shortcuts: which key does what (`map`), and the shortcut sheet's rows (`sheet`).
//! Plain keys used while running a service (arrows, Space, [ ], Esc, C M A B P R) are not
//! here: they keep working as they always did. Everything new needs Ctrl/⌘, Alt/⌥ or Shift
//! (or is one of F1, F2, Tab, Enter), so a clicker can't set one off.

use slint::platform::Key;

/// Where the keyboard is: the pane that was clicked last, or reached with Tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Area {
    #[default]
    Slides,
    Library,
    /// The pictures and videos panel.
    Media,
    /// The audio list (the Audio tab).
    Audio,
}

impl Area {
    /// Tab: library, slides, then the pictures and videos panel.
    pub fn next(self, back: bool) -> Area {
        const ORDER: [Area; 3] = [Area::Library, Area::Slides, Area::Media];
        // The audio list sits where the pictures and videos do (the Audio tab).
        let at = if self == Area::Audio { Area::Media } else { self };
        let i = ORDER.iter().position(|a| *a == at).unwrap_or(1);
        ORDER[if back { (i + 2) % 3 } else { (i + 1) % 3 }]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Dir {
    Left,
    Right,
    Up,
    Down,
}

/// What a key press asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Act {
    SelectAll,
    /// Shift+arrows: grow the selection.
    Grow(Dir),
    /// Ctrl/⌘+arrows: move the selection without showing anything.
    Move(Dir),
    /// Enter or Return: show the selected slide (or rename, in the library on a Mac).
    Enter,
    /// Tab (true: Shift+Tab).
    NextArea(bool),
    Copy,
    Cut,
    Paste,
    Duplicate,
    /// Ctrl+Alt/⌘⌥+arrows: move the selected slides one place.
    MoveSlides(Dir),
    /// Delete, Backspace: remove the selected slides.
    Remove,
    /// Ctrl+Delete / ⌘⌫: the library item to the trash.
    Trash,
    Undo,
    Redo,
    NewPresentation,
    NewService,
    FindLibrary,
    Import,
    Scripture,
    Lyrics,
    Close,
    Bigger,
    Smaller,
    Normal,
    Sheet,
    Rename,
    /// A menu action by its name ("present", "mode_show", "mode_edit", "edit_selected").
    Menu(&'static str),
}

/// A key press as the window reports it. `ctrl` is Ctrl on Windows, ⌘ on a Mac.
pub(super) struct Press<'a> {
    pub text: &'a str,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

/// What's going on around the press.
pub(super) struct Ctx {
    pub editing: bool,
    /// A window, menu or question is open on top.
    pub overlay: bool,
    /// The window's own keys have the keyboard (not a text field).
    pub plain_focus: bool,
    /// A pane was given the keyboard by a click or Tab. Until then Shift+arrows are the show's
    /// (some clickers send Shift), not "grow the selection".
    pub area_claimed: bool,
}

fn is(text: &str, k: Key) -> bool {
    let mut c = text.chars();
    c.next() == Some(char::from(k)) && c.next().is_none()
}

fn arrow(text: &str) -> Option<Dir> {
    [(Key::LeftArrow, Dir::Left), (Key::RightArrow, Dir::Right), (Key::UpArrow, Dir::Up), (Key::DownArrow, Dir::Down)].into_iter().find(|(k, _)| is(text, *k)).map(|(_, d)| d)
}

/// The shortcut a key press is, if it is one.
pub(super) fn map(p: &Press, c: &Ctx) -> Option<Act> {
    let letter = p.text.chars().next().filter(|_| p.text.chars().count() == 1).map(|ch| ch.to_ascii_lowercase());
    // Over a window or menu: only closing it and the sheet.
    if c.overlay {
        return match (p.ctrl, letter) {
            (true, Some('w')) => Some(Act::Close),
            (true, Some('q')) if !p.alt => Some(Act::Menu("quit")),
            _ if is(p.text, Key::F1) || (p.ctrl && letter == Some('/')) => Some(Act::Sheet),
            _ => None,
        };
    }
    if is(p.text, Key::F1) || (p.ctrl && letter == Some('/')) {
        return Some(Act::Sheet);
    }
    if p.ctrl {
        let act = ctrl_act(p, letter)?;
        // These work on the slides and lists, or on what's on screen: with a text field in hand (the
        // library filter, the Scripture box) they are its own keys, or nothing.
        let for_the_window = matches!(act, Act::SelectAll | Act::Copy | Act::Cut | Act::Paste | Act::Duplicate | Act::Move(_) | Act::Grow(_) | Act::MoveSlides(_) | Act::Trash | Act::Undo | Act::Redo);
        return (c.plain_focus || !for_the_window).then_some(act);
    }
    if p.alt {
        return None;
    }
    if is(p.text, Key::F2) {
        return Some(Act::Rename);
    }
    // The rest are plain keys: only when the window's own keys have the keyboard (a text field keeps its own).
    if !c.plain_focus {
        return None;
    }
    if let Some(d) = arrow(p.text) {
        return (p.shift && c.area_claimed).then_some(Act::Grow(d));
    }
    if is(p.text, Key::Return) {
        return Some(Act::Enter);
    }
    if is(p.text, Key::Tab) || is(p.text, Key::Backtab) {
        return Some(Act::NextArea(p.shift || is(p.text, Key::Backtab)));
    }
    if is(p.text, Key::Delete) || is(p.text, Key::Backspace) {
        // In Edit the picture or text box takes these (the window's Edit keys come first).
        return (!c.editing).then_some(Act::Remove);
    }
    None
}

/// What a Ctrl/⌘ key press is, wherever the keyboard is.
fn ctrl_act(p: &Press, letter: Option<char>) -> Option<Act> {
    if let Some(d) = arrow(p.text) {
        return Some(if p.alt {
            Act::MoveSlides(d)
        } else if p.shift {
            Act::Grow(d)
        } else {
            Act::Move(d)
        });
    }
    if is(p.text, Key::Delete) || is(p.text, Key::Backspace) {
        return Some(Act::Trash);
    }
    if is(p.text, Key::Return) {
        return Some(Act::Menu("present"));
    }
    match letter? {
        'a' => Some(Act::SelectAll),
        'c' => Some(Act::Copy),
        'x' => Some(Act::Cut),
        'v' => Some(Act::Paste),
        'd' => Some(Act::Duplicate),
        'z' if p.shift => Some(Act::Redo),
        'z' => Some(Act::Undo),
        'y' => Some(Act::Redo),
        'n' if p.shift => Some(Act::NewService),
        'n' => Some(Act::NewPresentation),
        'f' => Some(Act::FindLibrary),
        'i' => Some(Act::Import),
        'k' => Some(Act::Scripture),
        'l' => Some(Act::Lyrics),
        'w' => Some(Act::Close),
        'q' if !p.alt => Some(Act::Menu("quit")),
        '=' | '+' => Some(Act::Bigger),
        '-' | '_' => Some(Act::Smaller),
        '0' => Some(Act::Normal),
        '1' => Some(Act::Menu("mode_show")),
        '2' | 'e' => Some(Act::Menu("mode_edit")),
        _ => None,
    }
}

// ------------------------------------------------------------------ the shortcut sheet

/// (group, Windows keys, what it does). A Mac's keys are made from the Windows ones (Ctrl → ⌘,
/// Alt → ⌥, Shift → ⇧) unless `MAC` says otherwise.
const SHEET: &[(&str, &str, &str)] = &[
    ("Running a service", "→  ↓  Space", "Next slide"),
    ("Running a service", "←  ↑", "Previous slide"),
    ("Running a service", "]  [", "Next / previous item"),
    ("Running a service", "Esc", "Clear all screens (also calls off a drag)"),
    ("Running a service", "C", "Clear slide (toggle)"),
    ("Running a service", "M", "Clear media"),
    ("Running a service", "A", "Stop audio"),
    ("Running a service", "B", "Fade to black (toggle)"),
    ("Running a service", "P  /  R", "Pause / restart video"),
    ("Running a service", "Ctrl+Enter", "Present / stop presenting"),
    ("Slides", "Enter", "Show the selected slide"),
    ("Slides", "Ctrl+Arrows", "Move the selection without showing it"),
    ("Slides", "Shift+Arrows", "Grow the selection (once you have clicked or Tabbed to the pane)"),
    ("Slides", "Ctrl+A", "Select all (slides, pictures and videos, audio)"),
    ("Slides", "Ctrl+Alt+Arrows", "Move the selected slides one place"),
    ("Slides", "Ctrl+C", "Copy slides (or a song or presentation in the library)"),
    ("Slides", "Ctrl+X", "Cut slides"),
    ("Slides", "Ctrl+V", "Paste slides, into a service, or a picture into pictures and videos"),
    ("Slides", "Ctrl+D", "Duplicate the selected slides"),
    ("Slides", "Delete", "Remove the selected slides (Undo brings them back)"),
    ("Slides", "Alt-drag", "Drop a copy instead of moving"),
    ("Slides", "Ctrl+=  /  Ctrl+-  /  Ctrl+0", "Bigger, smaller, normal slide size"),
    ("Slides", "Tab", "Move between library, slides and the media panel"),
    ("Slides", "Shift+V", "Open the Tiles and List menu"),
    ("Library", "Ctrl+F", "Filter the library"),
    ("Library", "Ctrl+N", "New presentation"),
    ("Library", "Ctrl+Shift+N", "New service"),
    ("Library", "Ctrl+I", "Import"),
    ("Library", "F2", "Rename the selected item"),
    ("Library", "Ctrl+Delete", "Move the selected item to the trash (Undo)"),
    ("Editing", "Ctrl+Z", "Undo"),
    ("Editing", "Ctrl+Y  /  Ctrl+Shift+Z", "Redo"),
    ("Editing", "Ctrl+E", "Edit the selected presentation"),
    ("Editing", "Ctrl+1  /  Ctrl+2", "Show / Edit"),
    ("Editing", "Ctrl+C  /  X  /  V", "Copy, cut, paste a picture or text box (Edit)"),
    ("Editing", "Delete", "Delete the selected picture or text box (Edit)"),
    ("Editing", "Arrows", "Nudge the text box (Edit, Shift = 10)"),
    ("Editing", "Ctrl+S", "Save"),
    ("Windows", "Ctrl+K", "Scripture, ready to type a reference"),
    ("Windows", "Ctrl+L", "Lyrics"),
    ("Windows", "Ctrl+W", "Close the window or panel you're in"),
    ("Windows", "Ctrl+,", "Settings"),
    ("Windows", "F1", "This sheet"),
    ("Windows", "Ctrl+Q  /  Alt+F4", "Quit (asks first only if something is on a screen)"),
];

/// Where a Mac's keys aren't just the Windows ones with symbols.
const MAC: &[(&str, &str)] = &[
    ("Ctrl+Delete", "⌘⌫"),
    ("Delete", "⌫"),
    ("F2", "Return"),
    ("F1", "⌘/"),
    ("Ctrl+Q  /  Alt+F4", "⌘Q"),
    ("Ctrl+C  /  X  /  V", "⌘C  /  X  /  V"),
    ("Ctrl+=  /  Ctrl+-  /  Ctrl+0", "⌘=  /  ⌘-  /  ⌘0"),
    ("Ctrl+1  /  Ctrl+2", "⌘1  /  ⌘2"),
    ("Ctrl+Enter", "⌘Return"),
    ("Enter", "Return"),
    ("Ctrl+Y  /  Ctrl+Shift+Z", "⌘⇧Z"),
];

/// One key combination on a Mac: "Ctrl+Alt+Arrows" → "⌘⌥ Arrows", "Ctrl+Z" → "⌘Z".
fn mac_keys(win: &str) -> String {
    if let Some((_, m)) = MAC.iter().find(|(w, _)| *w == win) {
        return (*m).to_string();
    }
    let parts: Vec<&str> = win.split('+').collect();
    let (key, mods) = parts.split_last().map(|(k, m)| (*k, m.to_vec())).unwrap_or((win, vec![]));
    let symbols: String = mods.iter().map(|m| match *m { "Ctrl" => "⌘", "Alt" => "⌥", "Shift" => "⇧", o => o }).collect();
    if symbols.is_empty() {
        key.to_string()
    } else if key.chars().count() > 1 && !key.starts_with(['=', '-', ',']) {
        format!("{symbols} {key}")
    } else {
        format!("{symbols}{key}")
    }
}

/// Keys written for this system: the Windows ones, or a Mac's symbols.
pub(super) fn keys_for(mac: bool, win: &str) -> String {
    if mac { mac_keys(win) } else { win.to_string() }
}

/// A line of the sheet: a group's name (no keys), or a shortcut.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Line {
    pub group: bool,
    pub keys: String,
    pub what: String,
}

/// The sheet for this system, narrowed to the lines that have every word of `query`.
pub(super) fn sheet(mac: bool, query: &str) -> Vec<Line> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
    let mut out: Vec<Line> = Vec::new();
    for (group, win, what) in SHEET {
        let keys = if mac { mac_keys(win) } else { (*win).to_string() };
        let hay = format!("{group} {keys} {win} {what}").to_lowercase();
        if !words.iter().all(|w| hay.contains(w.as_str())) {
            continue;
        }
        if out.iter().rev().find(|l| l.group).is_none_or(|l| l.what != *group) {
            out.push(Line { group: true, keys: String::new(), what: (*group).to_string() });
        }
        out.push(Line { group: false, keys, what: (*what).to_string() });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(text: &str, ctrl: bool, shift: bool, alt: bool) -> Option<Act> {
        map(&Press { text, ctrl, shift, alt }, &Ctx { editing: false, overlay: false, plain_focus: true, area_claimed: true })
    }
    fn k(key: Key) -> String {
        char::from(key).to_string()
    }

    #[test]
    fn plain_show_keys_are_never_shortcuts() {
        for t in [k(Key::RightArrow), k(Key::LeftArrow), k(Key::UpArrow), k(Key::DownArrow), " ".into(), "]".into(), "[".into(), k(Key::Escape), "c".into(), "m".into(), "a".into(), "b".into(), "p".into(), "r".into()] {
            assert_eq!(press(&t, false, false, false), None, "{t:?}");
        }
    }

    #[test]
    fn new_shortcuts_need_ctrl_alt_or_shift() {
        assert_eq!(press("z", true, false, false), Some(Act::Undo));
        assert_eq!(press("z", true, true, false), Some(Act::Redo));
        assert_eq!(press("y", true, false, false), Some(Act::Redo));
        assert_eq!(press("n", true, false, false), Some(Act::NewPresentation));
        assert_eq!(press("N", true, true, false), Some(Act::NewService));
        assert_eq!(press(&k(Key::LeftArrow), true, false, false), Some(Act::Move(Dir::Left)));
        assert_eq!(press(&k(Key::DownArrow), false, true, false), Some(Act::Grow(Dir::Down)));
        assert_eq!(press(&k(Key::RightArrow), true, false, true), Some(Act::MoveSlides(Dir::Right)));
        assert_eq!(press(&k(Key::Delete), true, false, false), Some(Act::Trash));
        assert_eq!(press(&k(Key::Delete), false, false, false), Some(Act::Remove));
        assert_eq!(press("=", true, false, false), Some(Act::Bigger));
        assert_eq!(press("+", true, true, false), Some(Act::Bigger));
        assert_eq!(press("0", true, false, false), Some(Act::Normal));
        assert_eq!(press(&k(Key::F1), false, false, false), Some(Act::Sheet));
        assert_eq!(press(&k(Key::F2), false, false, false), Some(Act::Rename));
        assert_eq!(press(&k(Key::Return), false, false, false), Some(Act::Enter));
        assert_eq!(press(&k(Key::Tab), false, false, false), Some(Act::NextArea(false)));
    }

    #[test]
    fn a_text_field_keeps_its_plain_keys() {
        let c = Ctx { editing: false, overlay: false, plain_focus: false, area_claimed: true };
        let p = |t: &str, shift| map(&Press { text: t, ctrl: false, shift, alt: false }, &c);
        assert_eq!(p(&k(Key::Return), false), None);
        assert_eq!(p(&k(Key::Delete), false), None);
        assert_eq!(p(&k(Key::Tab), false), None);
        assert_eq!(p(&k(Key::LeftArrow), true), None);
        let present = |overlay| map(&Press { text: &k(Key::Return), ctrl: true, shift: false, alt: false }, &Ctx { overlay, ..c });
        assert_eq!(present(false), Some(Act::Menu("present")), "Ctrl+Enter works from anywhere in the window");
        assert_eq!(present(true), None, "but not under a question");
    }

    #[test]
    fn a_text_field_keeps_its_ctrl_keys_but_the_window_wide_ones_still_work() {
        let c = Ctx { editing: false, overlay: false, plain_focus: false, area_claimed: true };
        let p = |t: &str, shift, alt| map(&Press { text: t, ctrl: true, shift, alt }, &c);
        // Typed in the library filter or the Scripture box: nothing happens to slides or the show.
        for (t, shift) in [("a", false), ("c", false), ("x", false), ("v", false), ("d", false), ("z", false), ("z", true), ("y", false)] {
            assert_eq!(p(t, shift, false), None, "{t:?}");
        }
        for d in [Key::LeftArrow, Key::RightArrow, Key::UpArrow, Key::DownArrow] {
            assert_eq!(p(&k(d), false, false), None);
            assert_eq!(p(&k(d), true, false), None);
            assert_eq!(p(&k(d), false, true), None);
        }
        assert_eq!(p(&k(Key::Delete), false, false), None);
        assert_eq!(p(&k(Key::Backspace), false, false), None);
        // These are about the window, so they work from a field.
        assert_eq!(p(&k(Key::Return), false, false), Some(Act::Menu("present")));
        assert_eq!(p("n", false, false), Some(Act::NewPresentation));
        assert_eq!(p("f", false, false), Some(Act::FindLibrary));
        assert_eq!(p("k", false, false), Some(Act::Scripture));
        assert_eq!(p("l", false, false), Some(Act::Lyrics));
        assert_eq!(p("w", false, false), Some(Act::Close));
        assert_eq!(p("q", false, false), Some(Act::Menu("quit")));
        // AltGr+Q types "@" on some keyboards.
        assert_eq!(p("q", false, true), None);
        assert_eq!(p("1", false, false), Some(Act::Menu("mode_show")));
        // And with the window's own keys they all work.
        assert_eq!(press("d", true, false, false), Some(Act::Duplicate));
        assert_eq!(press(&k(Key::Return), true, false, false), Some(Act::Menu("present")));
    }

    #[test]
    fn shift_arrows_grow_the_selection_only_after_a_pane_was_clicked_or_tabbed_to() {
        let p = |claimed| map(&Press { text: &k(Key::RightArrow), ctrl: false, shift: true, alt: false }, &Ctx { editing: false, overlay: false, plain_focus: true, area_claimed: claimed });
        // Until then it's a clicker's Shift+arrow: the show's Next.
        assert_eq!(p(false), None);
        assert_eq!(p(true), Some(Act::Grow(Dir::Right)));
    }

    #[test]
    fn over_a_window_only_close_and_the_sheet_work() {
        let c = Ctx { editing: false, overlay: true, plain_focus: true, area_claimed: true };
        let p = |t: &str, ctrl| map(&Press { text: t, ctrl, shift: false, alt: false }, &c);
        assert_eq!(p("w", true), Some(Act::Close));
        assert_eq!(p("q", true), Some(Act::Menu("quit")));
        assert_eq!(p("n", true), None);
        assert_eq!(p(&k(Key::F1), false), Some(Act::Sheet));
    }

    #[test]
    fn tab_goes_round_the_three_areas() {
        assert_eq!(Area::Library.next(false), Area::Slides);
        assert_eq!(Area::Slides.next(false), Area::Media);
        assert_eq!(Area::Media.next(false), Area::Library);
        assert_eq!(Area::Library.next(true), Area::Media);
    }

    #[test]
    fn the_sheet_shows_ctrl_on_windows_and_command_on_a_mac() {
        let win = sheet(false, "undo");
        assert!(win.iter().any(|l| l.keys == "Ctrl+Z" && l.what == "Undo"));
        let mac = sheet(true, "undo");
        assert!(mac.iter().any(|l| l.keys == "⌘Z"));
        assert!(!mac.iter().any(|l| l.keys.contains("Ctrl")));
        assert!(sheet(true, "").iter().any(|l| l.keys == "⌘⌥ Arrows"));
        assert!(sheet(true, "").iter().any(|l| l.keys == "⌘⌫"));
        assert!(sheet(false, "").iter().any(|l| l.keys == "F1"));
    }

    #[test]
    fn the_sheet_is_grouped_and_searchable() {
        let all = sheet(false, "");
        let groups: Vec<&str> = all.iter().filter(|l| l.group).map(|l| l.what.as_str()).collect();
        assert_eq!(groups, ["Running a service", "Slides", "Library", "Editing", "Windows"]);
        let found = sheet(false, "trash");
        assert_eq!(found.iter().filter(|l| l.group).count(), 1);
        assert!(found.iter().any(|l| l.keys == "Ctrl+Delete"));
        assert!(sheet(false, "zzzz").is_empty());
        // Every word has to match, in any order.
        assert!(!sheet(false, "shift new").is_empty());
    }
}
