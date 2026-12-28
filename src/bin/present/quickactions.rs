//! Quick actions: buttons under Black / Clear all that do one thing each, with an optional shortcut.
//! Kept in this computer's settings (`quick_actions`) and in a project export.

use serde::{Deserialize, Serialize};

/// At most this many quick actions.
pub const MAX: usize = 48;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct QuickAction {
    pub id: String,
    pub name: String,
    /// A Material icon name ("" = the kind's own icon).
    pub icon: String,
    /// The button's color ("" = the usual button color).
    pub color: String,
    /// What it does: one of `Kind`'s names. Kept as text so an unknown kind from a newer version
    /// doesn't stop the settings loading.
    pub kind: String,
    /// The library item's src, the countdown's src, the message text or the screen id.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub value: String,
    /// "Ctrl+Shift+K", "Alt+1", "F5" ("" = none). Ctrl is ⌘ on a Mac.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub shortcut: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Show,
    Countdown,
    Stage,
    Alert,
    Black,
    ClearSlide,
    ClearMedia,
    ClearAudio,
    ClearAll,
    Next,
    Prev,
    Pause,
    ScreenMain,
    ScreenClear,
}

/// What `value` holds for a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    Nothing,
    Item,
    Text,
    Screen,
}

impl Kind {
    /// In the order the Settings list shows them: (kind, saved name, label).
    pub const ALL: [(Kind, &'static str, &'static str); 14] = [
        (Kind::Show, "show", "Show a library item"),
        (Kind::Countdown, "countdown", "Start a countdown"),
        (Kind::Stage, "stage", "Send a stage message"),
        (Kind::Alert, "alert", "Show an alert"),
        (Kind::Black, "black", "Black"),
        (Kind::ClearSlide, "clear_slide", "Clear slide"),
        (Kind::ClearMedia, "clear_media", "Clear media"),
        (Kind::ClearAudio, "clear_audio", "Clear audio"),
        (Kind::ClearAll, "clear_all", "Clear all"),
        (Kind::Next, "next", "Next slide"),
        (Kind::Prev, "prev", "Previous slide"),
        (Kind::Pause, "pause", "Play / pause video"),
        (Kind::ScreenMain, "screen_main", "Show Main on a screen"),
        (Kind::ScreenClear, "screen_clear", "Clear one screen"),
    ];

    pub fn parse(s: &str) -> Option<Kind> {
        Self::ALL.iter().find(|(_, n, _)| *n == s).map(|(k, _, _)| *k)
    }
    pub fn name(self) -> &'static str {
        Self::ALL.iter().find(|(k, _, _)| *k == self).map(|(_, n, _)| *n).unwrap_or_default()
    }
    pub fn label(self) -> &'static str {
        Self::ALL.iter().find(|(k, _, _)| *k == self).map(|(_, _, l)| *l).unwrap_or_default()
    }
    pub fn needs(self) -> Needs {
        match self {
            Kind::Show => Needs::Item,
            Kind::Stage | Kind::Alert => Needs::Text,
            Kind::ScreenMain | Kind::ScreenClear => Needs::Screen,
            _ => Needs::Nothing,
        }
    }
    /// Takes something off the screens: the button gets a red edge.
    pub fn clears(self) -> bool {
        matches!(self, Kind::Black | Kind::ClearSlide | Kind::ClearMedia | Kind::ClearAudio | Kind::ClearAll | Kind::ScreenClear)
    }
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Show => "play_arrow",
            Kind::Countdown => "timer",
            Kind::Stage => "chat",
            Kind::Alert => "campaign",
            Kind::Black => "dark_mode",
            Kind::ClearSlide => "text_fields",
            Kind::ClearMedia => "hide_image",
            Kind::ClearAudio => "music_off",
            Kind::ClearAll => "close",
            Kind::Next => "chevron_right",
            Kind::Prev => "chevron_left",
            Kind::Pause => "play_pause",
            Kind::ScreenMain => "tv",
            Kind::ScreenClear => "tv_off",
        }
    }
    /// The remote command name for the built-in commands (`crate::remote::parse_cmd_name`).
    pub fn command(self) -> Option<&'static str> {
        Some(match self {
            Kind::Black => "black",
            Kind::ClearSlide => "clear_slide",
            Kind::ClearMedia => "clear_media",
            Kind::ClearAudio => "clear_audio",
            Kind::ClearAll => "clear_all",
            Kind::Next => "next",
            Kind::Prev => "prev",
            Kind::Pause => "pause",
            _ => return None,
        })
    }
}

impl QuickAction {
    pub fn kind(&self) -> Option<Kind> {
        Kind::parse(&self.kind)
    }
    /// The icon the button shows.
    pub fn shown_icon(&self) -> &str {
        if !self.icon.is_empty() {
            &self.icon
        } else {
            self.kind().map(Kind::icon).unwrap_or("bolt")
        }
    }
}

/// A shortcut, as typed: a key with Ctrl/⌘, Alt/⌥ or Shift, or an F-key on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// "K", "1", "F5", "," …
    pub key: String,
}

fn f_key(k: &str) -> Option<u8> {
    k.strip_prefix('F').and_then(|n| n.parse().ok()).filter(|n| (1..=12).contains(n))
}

impl Shortcut {
    /// Reads "Ctrl+Shift+K", "cmd+k", "⌘⇧K", "Alt+1", "F5". None when it isn't a shortcut the app allows.
    pub fn parse(text: &str) -> Option<Shortcut> {
        let mut s = Shortcut { ctrl: false, alt: false, shift: false, key: String::new() };
        let mut rest = text.trim().to_string();
        for (sym, which) in [("⌘", 0), ("⌃", 0), ("⌥", 1), ("⇧", 2)] {
            if rest.contains(sym) {
                rest = rest.replace(sym, "+");
                match which {
                    0 => s.ctrl = true,
                    1 => s.alt = true,
                    _ => s.shift = true,
                }
            }
        }
        // "Ctrl++" names the + key.
        let plus = rest.trim_end().ends_with("++") || rest.trim() == "+";
        if plus {
            rest = rest.trim_end().trim_end_matches('+').to_string();
        }
        let parts: Vec<&str> = rest.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
        let (mods, key) = match (plus, parts.split_last()) {
            (true, _) => (&parts[..], "+".to_string()),
            (false, Some((k, m))) => (m, k.to_string()),
            (false, None) => return None,
        };
        for m in mods {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "cmd" | "command" | "meta" => s.ctrl = true,
                "alt" | "option" | "opt" => s.alt = true,
                "shift" => s.shift = true,
                _ => return None,
            }
        }
        let upper = key.to_uppercase();
        let one_character = key.chars().count() == 1 && !key.chars().all(char::is_whitespace);
        if f_key(&upper).is_none() && !one_character {
            return None;
        }
        s.key = upper;
        let modified = s.ctrl || s.alt || s.shift;
        // A plain key belongs to the show (Space, arrows) or to typing; Shift alone with a letter is typing too.
        if !modified && f_key(&s.key).is_none() {
            return None;
        }
        if !s.ctrl && !s.alt && s.shift && f_key(&s.key).is_none() {
            return None;
        }
        Some(s)
    }

    /// The saved and shown form: "Ctrl+Alt+Shift+K".
    pub fn text(&self) -> String {
        let mut out = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                out.push_str(name);
            }
        }
        out.push_str(&self.key);
        out
    }

    /// A key press (`text` as the window gives it: the character, or a function key's name).
    pub fn matches(&self, text: &str, ctrl: bool, shift: bool, alt: bool) -> bool {
        self.ctrl == ctrl && self.alt == alt && self.shift == shift && self.key.eq_ignore_ascii_case(text)
    }
}

/// Ctrl/⌘ shortcuts the app already uses (menus and the window's own keys), and what they do.
const TAKEN: &[(&str, &str)] = &[
    ("Ctrl+,", "Settings"),
    ("Ctrl+Alt+,", "Configure Screens"),
    ("Ctrl+Q", "Quit"),
    ("Ctrl+N", "New Presentation"),
    ("Ctrl+Shift+N", "New Service"),
    ("Ctrl+I", "Import Presentation"),
    ("Ctrl+Shift+I", "Import Media"),
    ("Ctrl+Shift+R", crate::menu::FILE_BROWSER),
    ("Ctrl+W", "Close Panel"),
    ("Ctrl+O", "Open Project"),
    ("Ctrl+S", "Save"),
    ("Ctrl+Shift+S", "Save As"),
    ("Ctrl+Z", "Undo"),
    ("Ctrl+Shift+Z", "Redo"),
    ("Ctrl+Y", "Redo"),
    ("Ctrl+X", "Cut"),
    ("Ctrl+C", "Copy"),
    ("Ctrl+V", "Paste"),
    ("Ctrl+A", "Select All"),
    ("Ctrl+D", "Duplicate"),
    ("Ctrl+F", "Find in Library"),
    ("Ctrl+K", "Scripture"),
    ("Ctrl+L", "Lyrics"),
    ("Ctrl+E", "Edit Presentation"),
    ("Ctrl+Shift+T", "Apply Theme"),
    ("Ctrl+1", "Show mode"),
    ("Ctrl+2", "Edit mode"),
    ("Ctrl+=", "Larger Slides"),
    ("Ctrl++", "Larger Slides"),
    ("Ctrl+-", "Smaller Slides"),
    ("Ctrl+0", "Normal Size Slides"),
    ("Ctrl+/", "Keyboard Shortcuts"),
    ("F1", "Keyboard Shortcuts"),
    ("F2", "Rename"),
];

/// What already uses this shortcut in the app, if anything.
pub fn taken_by(s: &Shortcut) -> Option<&'static str> {
    let text = s.text();
    if let Some((_, what)) = TAKEN.iter().find(|(t, _)| *t == text) {
        return Some(what);
    }
    // The window's Ctrl keys don't care about extra Shift/Alt for these letters (shortcuts::ctrl_act).
    if s.ctrl {
        let plain = Shortcut { alt: false, shift: false, ..s.clone() }.text();
        let loose = ["Ctrl+A", "Ctrl+C", "Ctrl+X", "Ctrl+V", "Ctrl+D", "Ctrl+Y", "Ctrl+F", "Ctrl+I", "Ctrl+K", "Ctrl+L", "Ctrl+W", "Ctrl+E", "Ctrl+1", "Ctrl+2", "Ctrl+0", "Ctrl+=", "Ctrl+-"];
        if loose.contains(&plain.as_str()) {
            return TAKEN.iter().find(|(t, _)| *t == plain).map(|(_, w)| *w);
        }
    }
    None
}

/// Tidies the list before it's saved: names trimmed, known kinds, shortcuts in one form and not
/// taken twice. Err is a plain reason to show.
pub fn tidy(list: &mut [QuickAction]) -> Result<(), String> {
    if list.len() > MAX {
        return Err(format!("At most {MAX} quick actions."));
    }
    let mut ids = std::collections::HashSet::new();
    let mut keys: Vec<(String, String)> = Vec::new();
    for a in list.iter_mut() {
        a.name = a.name.trim().chars().take(40).collect();
        // One a newer Church Show made: kept as it is (not shown here).
        let Some(kind) = a.kind() else {
            continue;
        };
        if a.name.is_empty() {
            a.name = kind.label().to_string();
        }
        if a.id.is_empty() || !ids.insert(a.id.clone()) {
            return Err("Two quick actions share an id.".into());
        }
        a.value = a.value.trim().chars().take(500).collect();
        if a.icon.len() > 40 || a.icon.chars().any(|c| !(c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit())) {
            a.icon.clear();
        }
        if !a.color.is_empty() && crate::settings::check_color(&a.color, &a.name).is_err() {
            a.color.clear();
        }
        if a.shortcut.trim().is_empty() {
            a.shortcut.clear();
            continue;
        }
        let Some(s) = Shortcut::parse(&a.shortcut) else {
            return Err(format!("“{}” isn't a shortcut Church Show can use for “{}”. Use Ctrl, Alt or Shift with a key, or an F-key.", a.shortcut.trim(), a.name));
        };
        if let Some(what) = taken_by(&s) {
            return Err(format!("{} is already {what}. Choose another shortcut for “{}”.", s.text(), a.name));
        }
        let text = s.text();
        if let Some((_, other)) = keys.iter().find(|(k, _)| *k == text) {
            return Err(format!("{text} is already used by the quick action “{other}”."));
        }
        keys.push((text.clone(), a.name.clone()));
        a.shortcut = text;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qa(kind: &str, shortcut: &str) -> QuickAction {
        QuickAction { id: format!("{kind}{shortcut}"), name: kind.into(), kind: kind.into(), shortcut: shortcut.into(), ..Default::default() }
    }

    #[test]
    fn shortcuts_read_in_any_spelling_and_save_in_one() {
        assert_eq!(Shortcut::parse("cmd+shift+k").unwrap().text(), "Ctrl+Shift+K");
        assert_eq!(Shortcut::parse("⌘⇧K").unwrap().text(), "Ctrl+Shift+K");
        assert_eq!(Shortcut::parse("Option+1").unwrap().text(), "Alt+1");
        assert_eq!(Shortcut::parse("f5").unwrap().text(), "F5");
        assert_eq!(Shortcut::parse("Ctrl++").unwrap().text(), "Ctrl++");
        assert!(Shortcut::parse("K").is_none(), "a plain letter is typing");
        assert!(Shortcut::parse("Shift+K").is_none(), "Shift with a letter is typing");
        assert!(Shortcut::parse("Shift+F3").is_some());
        assert!(Shortcut::parse("F13").is_none());
        assert!(Shortcut::parse("Ctrl+Space bar").is_none());
        assert!(Shortcut::parse("Hyper+K").is_none());
        assert!(Shortcut::parse("").is_none());
    }

    #[test]
    fn a_shortcut_matches_its_key_press() {
        let s = Shortcut::parse("Alt+B").unwrap();
        assert!(s.matches("b", false, false, true));
        assert!(!s.matches("b", true, false, true));
        assert!(Shortcut::parse("F5").unwrap().matches("F5", false, false, false));
    }

    #[test]
    fn a_taken_shortcut_is_refused_with_what_uses_it() {
        let mut list = vec![qa("black", "cmd+s")];
        assert_eq!(tidy(&mut list).unwrap_err(), "Ctrl+S is already Save. Choose another shortcut for “black”.");
        let mut list = vec![qa("black", "Ctrl+Shift+C")];
        assert!(tidy(&mut list).unwrap_err().contains("Copy"), "the window's Ctrl+C ignores Shift");
        let mut list = vec![qa("black", "F2")];
        assert!(tidy(&mut list).unwrap_err().contains("Rename"));
        let mut list = vec![qa("black", "Alt+B"), qa("clear_all", "alt+b")];
        assert_eq!(tidy(&mut list).unwrap_err(), "Alt+B is already used by the quick action “black”.");
    }

    #[test]
    fn tidy_fills_names_and_keeps_good_lists() {
        let mut list = vec![QuickAction { id: "a".into(), kind: "clear_all".into(), shortcut: "ctrl+alt+b".into(), color: "#ff2020".into(), icon: "Bad Icon".into(), ..Default::default() }];
        tidy(&mut list).unwrap();
        assert_eq!(list[0].name, "Clear all");
        assert_eq!(list[0].shortcut, "Ctrl+Alt+B");
        assert_eq!(list[0].color, "", "a color that reads as live/off is dropped");
        assert_eq!(list[0].icon, "");
        let mut newer = vec![qa("launch_rocket", "")];
        assert!(tidy(&mut newer).is_ok(), "a newer version's action doesn't stop Save");
    }

    #[test]
    fn kinds_round_trip_and_clearing_ones_are_marked() {
        for (k, name, _) in Kind::ALL {
            assert_eq!(Kind::parse(name), Some(k));
            assert_eq!(k.name(), name);
            if let Some(c) = k.command() {
                assert!(crate::remote::parse_cmd_name(c, None).is_some(), "{c} is a remote command");
            }
        }
        assert!(Kind::ClearAll.clears() && Kind::ScreenClear.clears() && Kind::Black.clears());
        assert!(!Kind::Show.clears() && !Kind::Next.clears());
    }

    #[test]
    fn saved_actions_survive_a_round_trip_and_unknown_fields() {
        let a = QuickAction { id: "1".into(), name: "Welcome".into(), kind: "show".into(), value: "file:/x/Welcome.bcog".into(), ..Default::default() };
        let json = serde_json::to_value(&a).unwrap();
        assert!(json.get("shortcut").is_none());
        let back: QuickAction = serde_json::from_value(json).unwrap();
        assert_eq!(back, a);
        let newer: QuickAction = serde_json::from_str(r#"{"id":"2","kind":"rocket","later":true}"#).unwrap();
        assert_eq!(newer.kind(), None);
    }
}
