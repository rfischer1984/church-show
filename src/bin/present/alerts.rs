//! Alerts and stage messages.
//!
//! An alert is a short notice shown as a bar along the bottom of chosen screens, on top of
//! whatever they show ("Parent of #42 please come to Children's Church"). An alert kind
//! (Settings → Alerts) is its name, its text with a blank ("___"), the screens it goes to
//! and how long it stays. A stage message goes only to the Stage screen. Both are kept in
//! alerts.json next to settings.json (on this computer; the kinds and saved messages are
//! not synced).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// One kind of alert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertKind {
    pub id: String,
    pub name: String,
    /// The words, with a blank written as three underscores ("Parent of #___ please come…").
    pub text: String,
    /// The screens it goes to: "main" or a screen's id from Settings → Screens.
    #[serde(default)]
    pub screens: Vec<String>,
    /// Seconds it stays up; 0 = until it is cleared.
    #[serde(default)]
    pub seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Store {
    pub kinds: Vec<AlertKind>,
    /// Stage messages to pick from ("5 minutes", "Wrap up").
    pub stage_messages: Vec<String>,
    /// Seconds a stage message stays before it takes itself down; 0 = until it is cleared.
    pub stage_seconds: u32,
}

impl Default for Store {
    fn default() -> Store {
        Store { kinds: Vec::new(), stage_messages: ["5 minutes", "Wrap up", "Mic check", "Slow down"].map(String::from).to_vec(), stage_seconds: 0 }
    }
}

fn path() -> PathBuf {
    churchshow::platform::app_dir().join("alerts.json")
}

/// The stored kinds and messages (the usual ones when there are none, or the file can't be read).
pub fn read() -> Store {
    read_checked().unwrap_or_default()
}

/// The stored kinds and messages; an error when alerts.json is there but can't be read.
fn read_checked() -> anyhow::Result<Store> {
    match std::fs::read(path()) {
        Ok(b) => parse(&b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(e) => Err(e.into()),
    }
}

fn parse(bytes: &[u8]) -> anyhow::Result<Store> {
    serde_json::from_slice(bytes).map_err(|e| anyhow::anyhow!("alerts.json can't be read ({e}), so it was left as it is. Fix or remove the file, then try again"))
}

fn write(s: &Store) -> anyhow::Result<()> {
    let p = path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    churchshow::safewrite::write(&p, &serde_json::to_vec_pretty(s)?)?;
    Ok(())
}

/// Changes the stored kinds and messages (`f` gets them) and saves. A damaged alerts.json is
/// never written over with the usual ones.
pub fn change<T>(f: impl FnOnce(&mut Store) -> T) -> anyhow::Result<T> {
    let mut s = read_checked()?;
    let out = f(&mut s);
    write(&s)?;
    Ok(out)
}

/// A screen the alert can go to.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenRef {
    pub id: String,
    /// A video stream (NDI), which no alert goes to unless it asks for it.
    pub stream: bool,
}

/// The screens a new alert kind starts with: every screen except a stream.
pub fn default_screens(screens: &[ScreenRef]) -> Vec<String> {
    screens.iter().filter(|s| !s.stream).map(|s| s.id.clone()).collect()
}

/// Where an alert goes: the screens it names that are there. Never the Stage screen
/// (stage messages are their own thing) and never a stream it didn't name.
pub fn targets(kind_screens: &[String], screens: &[ScreenRef]) -> Vec<String> {
    screens.iter().filter(|s| kind_screens.contains(&s.id)).map(|s| s.id.clone()).collect()
}

/// The alert's words with the blank filled in; None when the blank is left empty (an alert with
/// a missing number helps nobody). Without a blank the words stand as they are.
pub fn fill(text: &str, value: &str) -> Option<String> {
    let value = value.trim();
    let Some(start) = text.find("___") else { return Some(text.trim().to_string()) };
    if value.is_empty() {
        return None;
    }
    let end = start + text[start..].chars().take_while(|c| *c == '_').map(char::len_utf8).sum::<usize>();
    Some(format!("{}{}{}", &text[..start], value, &text[end..]).trim().to_string())
}

/// Whether the text has a blank to fill.
pub fn has_blank(text: &str) -> bool {
    text.contains("___")
}

/// The alert on screen: its words, where, and when it takes itself down.
#[derive(Debug, Clone, PartialEq)]
pub struct Live {
    pub text: String,
    pub screens: Vec<String>,
    pub until: Option<std::time::Instant>,
}

/// A message on the Stage screen, and when it takes itself down.
#[derive(Debug, Clone, PartialEq)]
pub struct StageMessage {
    pub text: String,
    pub until: Option<std::time::Instant>,
}

/// Draws an alert as a bar along the bottom of a picture, over what is there (about a tenth
/// of the height, so it covers little of the slide).
pub fn draw_bar(r: &mut churchshow::render::Renderer, img: &mut churchshow::render::Image, text: &str) {
    use churchshow::render::PxRect;
    use churchshow::rtf::{Align, Rgba};
    let (w, h) = (img.width as f32, img.height as f32);
    let size = (h * 0.045).max(14.0);
    let bar_h = size * 1.2 + size * 0.9;
    let top = h - bar_h;
    img.fill_color(PxRect::new(0.0, top, w, bar_h), Rgba(0.0, 0.0, 0.0, 0.85));
    img.fill_color(PxRect::new(0.0, top, w, (h * 0.008).max(3.0)), Rgba(1.0, 0.76, 0.12, 1.0));
    let fitted = r.fit_text_size(text, w * 0.94, size * 1.25, size, 10.0, true);
    r.draw_label(img, PxRect::new(w * 0.03, top + size * 0.45, w * 0.94, size * 1.3), text, fitted, Rgba(1.0, 1.0, 1.0, 1.0), true, Align::Center);
}

pub fn deadline(seconds: u32) -> Option<std::time::Instant> {
    (seconds > 0).then(|| std::time::Instant::now() + std::time::Duration::from_secs(seconds as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screens() -> Vec<ScreenRef> {
        vec![
            ScreenRef { id: "main".into(), stream: false },
            ScreenRef { id: "right".into(), stream: false },
            ScreenRef { id: "lobby".into(), stream: false },
            ScreenRef { id: "stream".into(), stream: true },
        ]
    }

    #[test]
    fn the_blank_is_filled_and_the_rest_stays() {
        assert_eq!(fill("Parent of #___ please come to Children's Church", "42").as_deref(), Some("Parent of #42 please come to Children's Church"));
        assert_eq!(fill("Car with plate ___ has its lights on", " ABC 123 ").as_deref(), Some("Car with plate ABC 123 has its lights on"));
        assert_eq!(fill("Please silence your phones", "x").as_deref(), Some("Please silence your phones"), "no blank: the words stand");
        assert!(has_blank("Pager ___"));
        assert!(!has_blank("Pager"));
    }

    #[test]
    fn an_empty_blank_is_refused() {
        assert_eq!(fill("Parent of #___ please come to Children's Church", "  "), None);
        assert_eq!(fill("Please silence your phones", "").as_deref(), Some("Please silence your phones"));
    }

    #[test]
    fn a_damaged_alerts_file_is_reported_not_replaced() {
        assert!(parse(b"{\"kinds\": [").is_err(), "change() refuses to write over it");
        assert!(parse(b"{}").is_ok());
    }

    #[test]
    fn the_bar_is_about_a_tenth_of_the_screen() {
        let mut r = churchshow::render::Renderer::new();
        let mut img = churchshow::render::Image::filled(640, 360, 0xff00_0000);
        draw_bar(&mut r, &mut img, "Parent of #42 please come to Children's Church");
        // The gold line along the top of the bar.
        let gold = |y: u32| img.pixels[(y * 640 + 10) as usize] != 0xff00_0000;
        let top = (0..360).find(|y| gold(*y)).unwrap();
        assert!((320..=330).contains(&top), "the bar starts {top}px down a 360px screen");
    }

    #[test]
    fn a_new_kind_leaves_the_stream_out_and_an_alert_goes_only_where_it_says() {
        assert_eq!(default_screens(&screens()), ["main", "right", "lobby"]);
        // The stream gets an alert only when the kind ticks it.
        assert_eq!(targets(&["main".into(), "lobby".into()], &screens()), ["main", "lobby"]);
        assert_eq!(targets(&["stream".into()], &screens()), ["stream"]);
        // A screen that was taken away is skipped; nothing is ever sent to "stage".
        assert_eq!(targets(&["gone".into(), "stage".into()], &screens()), Vec::<String>::new());
    }

    #[test]
    fn a_file_from_before_alerts_has_the_usual_stage_messages_and_no_kinds() {
        let s: Store = serde_json::from_str("{}").unwrap();
        assert!(s.kinds.is_empty());
        assert_eq!(s.stage_messages.first().map(String::as_str), Some("5 minutes"));
        let k: AlertKind = serde_json::from_str(r#"{"id":"a","name":"Pager","text":"Parent of #___"}"#).unwrap();
        assert_eq!((k.seconds, k.screens.len()), (0, 0));
    }
}
