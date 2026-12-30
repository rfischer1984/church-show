//! App settings, kept in ~/Library/Application Support/Church Show/settings.json.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How a screen draws what's live: an optional template, and which layers show.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ScreenLook {
    /// A presentation whose first slide restyles the live text (e.g. a lower third).
    pub template: Option<String>,
    /// Pictures and videos.
    pub media: bool,
    /// Slide background colors and shapes behind text.
    pub backgrounds: bool,
    /// Slide text.
    pub text: bool,
}

impl Default for ScreenLook {
    fn default() -> Self {
        ScreenLook { template: None, media: true, backgrounds: true, text: true }
    }
}

/// An extra output (besides the main audience output).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OutputCfg {
    pub id: String,
    pub name: String,
    /// "display" (a screen, opened with Present) or "ndi" (a network video source).
    pub kind: String,
    /// Display index for "display" outputs; None = a window.
    pub display: Option<usize>,
    /// Shows its own slides instead of mirroring the main output.
    pub own: bool,
    /// NDI only: send just the slide text on a transparent background.
    pub transparent: bool,
    /// A live stream screen: it draws everything in `look.template` (e.g. a lower third), Main's slides too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub live_stream: bool,
    pub enabled: bool,
    pub look: ScreenLook,
    /// Dot color for this screen ("#rrggbb"; never red or green — those mean on/off).
    pub color: String,
    /// The lane in Settings → Lanes this screen is in on this computer ("": it only shows Main).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub lane: String,
}

impl Default for OutputCfg {
    fn default() -> Self {
        OutputCfg { id: String::new(), name: "Output".into(), kind: "display".into(), display: None, own: false, transparent: false, live_stream: false, enabled: true, look: ScreenLook::default(), color: "#a46bff".into(), lane: String::new() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Display for the audience output (index); None = the last display.
    pub output_screen: Option<usize>,
    /// Turn the output on when the app starts.
    pub output_at_launch: bool,
    /// Draw slides without their background colors (media and text only).
    pub ignore_backgrounds: bool,
    /// Keep a service log while presenting (servicelog.rs).
    pub service_log: bool,
    /// How long the default transition takes, in seconds, when a slide doesn't set its own (0 = cut).
    pub transition: f32,
    /// The default transition (Options… in the Loop bar) for slides that don't set their own.
    #[serde(deserialize_with = "churchshow::render::lenient_transition_or_default")]
    pub transition_effect: churchshow::render::Transition,
    /// Videos go up on their first frame and wait for Play (Loop Options → Videos start).
    pub video_waits: bool,
    /// Ready to present? checks the open service in the background (marking the Check button) and before Present
    /// turns the screens on (docs/readiness.md). Off by default: the check runs only when Check is clicked.
    /// Stored under a new name in 0.68.3: the old "auto_check" (on for everyone) is ignored.
    #[serde(rename = "check_automatically")]
    pub auto_check: bool,
    /// Media and audio volume, 0–100.
    pub volume: u8,
    pub remote_port: u16,
    /// Fixed remote PIN; None = a new random one each launch.
    pub remote_pin: Option<String>,
    pub remote_at_launch: bool,
    /// Download cloud (online-only) media files when a presentation is opened.
    pub auto_download: bool,
    /// Let other Church Show computers on the local network see this one (and see them).
    pub network_share: bool,
    /// Name shown to other computers; None = the Mac's name.
    pub computer_name: Option<String>,
    /// Other Church Show computers added by address (another VLAN or subnet).
    pub manual_peers: Vec<String>,
    /// With sharing on: other Church Show computers can see this one.
    pub peer_visible: bool,
    /// With sharing on: the Church Show mobile app can find this computer
    /// (advertises the remote-control service with Bonjour; the PIN still applies).
    pub mobile_visible: bool,
    /// Extra outputs (displays and NDI streams).
    pub outputs: Vec<OutputCfg>,
    /// The main output's look.
    pub main_look: ScreenLook,
    /// Main's template (Settings → Lanes): restyles service sections that don't pick their own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_template: Option<String>,
    /// The sync server for Church Show accounts, by its name (`ServerName`); None = this computer doesn't use one.
    pub sync_server: Option<String>,
    /// Don't ask for a sync server when Church Show opens (Don't remind me).
    pub skip_server_setup: bool,
    /// Look for a newer Church Show at launch and once a day.
    pub auto_update: bool,
    /// A version the user chose to skip (not offered automatically again).
    pub skip_update: Option<String>,
    /// Where Church Show keeps its presentations (None = Documents/Church Show Library).
    pub presentations_folder: Option<String>,
    /// Where imported media goes (None = a Media folder inside the presentations folder).
    pub media_folder: Option<String>,
    /// Copy pictures/videos into the media folder when they're added.
    pub copy_media: bool,
    /// Draw Church Show's window with the graphics card (read at startup).
    pub hardware_acceleration: bool,
    /// Main screen opens as a window (for testing) instead of full screen.
    #[serde(alias = "windowed_screens")]
    pub main_window: bool,
    /// Name and dot color of the main screen.
    pub main_name: String,
    pub main_color: String,
    /// The lane the main screen is in on this computer ("": it only shows Main).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub main_lane: String,
    /// The buttons under Black / Clear all (Settings → Quick Actions).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quick_actions: Vec<crate::quickactions::QuickAction>,
    /// The quick action buttons show in the live pane (Settings → Quick Actions). Off: only their shortcuts work.
    pub show_quick_actions: bool,
    /// AI assistants (Claude, ChatGPT) on this computer may read and change services (assistant.rs). Off by default.
    pub assistant_access: bool,
    /// With `assistant_access`: they may also put items on the screens, go to the next slide and clear.
    pub assistant_run_show: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            main_template: None,
            output_screen: None,
            output_at_launch: false,
            ignore_backgrounds: false,
            service_log: false,
            transition: 0.5,
            transition_effect: churchshow::render::Transition::Dissolve,
            video_waits: false,
            auto_check: false,
            volume: 100,
            remote_port: 1025,
            remote_pin: None,
            remote_at_launch: false,
            auto_download: true,
            network_share: false,
            computer_name: None,
            manual_peers: Vec::new(),
            peer_visible: true,
            mobile_visible: false,
            outputs: Vec::new(),
            main_look: ScreenLook::default(),
            sync_server: None,
            skip_server_setup: false,
            auto_update: true,
            skip_update: None,
            presentations_folder: None,
            media_folder: None,
            copy_media: true,
            hardware_acceleration: true,
            main_window: false,
            main_name: "Main".into(),
            main_color: "#4f8dff".into(),
            main_lane: String::new(),
            quick_actions: Vec::new(),
            show_quick_actions: true,
            assistant_access: false,
            assistant_run_show: false,
        }
    }
}

pub fn path() -> PathBuf {
    churchshow::platform::app_dir().join("settings.json")
}

/// The id of the screen Church Show draws first (Main's window).
pub const MAIN_SCREEN: &str = "main";
/// The Stage screen's picture, kept with the screens' pictures (no screen can have this id).
pub const STAGE_PREVIEW: &str = "@stage";

static MAIN_TEMPLATE: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

static DEFAULT_EFFECT: std::sync::RwLock<churchshow::render::Transition> = std::sync::RwLock::new(churchshow::render::Transition::Dissolve);

/// The default transition for slides that don't set their own, as last loaded or saved.
pub fn default_effect() -> churchshow::render::Transition {
    *DEFAULT_EFFECT.read().unwrap_or_else(|e| e.into_inner())
}

/// Main's template from Settings → Lanes ("" = none), as last loaded or saved.
pub fn main_template() -> String {
    MAIN_TEMPLATE.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// One of this computer's screens as Settings has it: the main screen's fields live apart from the
/// others' (`main_name`, `main_look`…), and this puts them side by side.
pub struct ScreenInfo<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub color: &'a str,
    pub look: &'a ScreenLook,
    /// The lane it is in on this computer ("": none), as saved (it may name a removed lane).
    pub lane: &'a str,
    /// A video stream (NDI).
    pub stream: bool,
}

impl Settings {
    /// Every screen, the main one first.
    pub fn screens(&self) -> impl Iterator<Item = ScreenInfo<'_>> {
        let main = ScreenInfo { id: MAIN_SCREEN, name: &self.main_name, color: &self.main_color, look: &self.main_look, lane: &self.main_lane, stream: false };
        std::iter::once(main).chain(self.outputs.iter().map(|o| ScreenInfo { id: &o.id, name: &o.name, color: &o.color, look: &o.look, lane: &o.lane, stream: o.kind == "ndi" }))
    }

    /// The screen with this id.
    pub fn screen(&self, id: &str) -> Option<ScreenInfo<'_>> {
        self.screens().find(|s| s.id == id)
    }

    /// Every screen's usual look, the main one first (to change).
    pub fn looks_mut(&mut self) -> impl Iterator<Item = &mut ScreenLook> {
        std::iter::once(&mut self.main_look).chain(self.outputs.iter_mut().map(|o| &mut o.look))
    }

    /// The names of the screens whose look uses the template at `path`.
    pub fn template_users(&self, path: &str) -> Vec<String> {
        let uses = |t: &Option<String>| t.as_deref().is_some_and(|t| same_file(t, path));
        self.screens().filter(|s| uses(&s.look.template)).map(|s| s.name.to_string()).collect()
    }

    /// Screens whose look uses the template at `path` go back to Same as the slides. Returns whether any did.
    pub fn forget_template(&mut self, path: &str) -> bool {
        let mut changed = false;
        for look in self.looks_mut() {
            if look.template.as_deref().is_some_and(|t| same_file(t, path)) {
                look.template = None;
                changed = true;
            }
        }
        if self.main_template.as_deref().is_some_and(|t| same_file(t, path)) {
            self.main_template = None;
            changed = true;
        }
        changed
    }

    /// The screens an alert can go to: every screen, the main one first.
    pub fn alert_screens(&self) -> Vec<crate::alerts::ScreenRef> {
        self.screens().map(|s| crate::alerts::ScreenRef { id: s.id.to_string(), stream: s.stream }).collect()
    }

    /// How screen `id` draws what's live.
    pub fn look_for(&self, id: &str) -> ScreenLook {
        self.screen(id).map(|s| s.look.clone()).unwrap_or_default()
    }

    /// This computer's screens (the main one first) with the lane each is in. A lane that
    /// was removed counts as none.
    pub fn screens_here(&self) -> Vec<crate::oplist::Screen> {
        let lanes = crate::lanelist::read();
        let lane = |id: &str| if lanes.iter().any(|d| d.id == id) { id.to_string() } else { String::new() };
        self.screens().map(|s| crate::oplist::Screen::in_lane(s.id, s.name, &lane(s.lane))).collect()
    }

    pub fn load() -> Settings {
        let bytes = std::fs::read(path()).ok();
        let parsed = bytes.as_deref().map(serde_json::from_slice::<Settings>);
        // A file that can't be read (a newer version's, or damaged) is kept as settings.json.bad before the
        // defaults are used, so the next save can't lose it.
        if let Some(Err(e)) = &parsed {
            let keep = churchshow::safewrite::keep_damaged(&path());
            eprintln!("warning: settings couldn't be read ({e}); a copy is kept at {}", keep.map(|k| k.display().to_string()).unwrap_or_default());
        }
        let mut s: Settings = parsed.and_then(Result::ok).unwrap_or_default();
        s.drop_old_screen_templates();
        s.share_main_template();
        s
    }

    /// Main's template, where loading a service reads it (`main_template()`).
    /// Templates belong to service sections and lanes since 0.52.0; only a live stream screen keeps one (0.55.0).
    /// A template saved before 0.52.0 on any other screen no longer restyles it.
    fn drop_old_screen_templates(&mut self) {
        self.main_look.template = None;
        for o in self.outputs.iter_mut().filter(|o| !o.live_stream) {
            o.look.template = None;
        }
    }

    fn share_main_template(&self) {
        *MAIN_TEMPLATE.write().unwrap_or_else(|e| e.into_inner()) = self.main_template.clone().unwrap_or_default();
        *DEFAULT_EFFECT.write().unwrap_or_else(|e| e.into_inner()) = self.transition_effect;
    }

    /// Checks values; returns a message for the first bad one.
    pub fn validate(&mut self) -> Result<(), String> {
        if !(0.0..=10.0).contains(&self.transition) {
            return Err("Transition must be between 0 and 10 seconds.".into());
        }
        self.volume = self.volume.min(100);
        if self.remote_port < 1024 {
            return Err("Remote port must be 1024 or higher.".into());
        }
        if let Some(p) = &mut self.remote_pin {
            *p = p.trim().to_string();
            if p.is_empty() {
                self.remote_pin = None;
            } else if p.len() < 4 {
                return Err("The remote PIN needs at least 4 characters.".into());
            }
        }
        self.main_name = self.main_name.trim().chars().take(40).collect();
        if self.main_name.is_empty() {
            self.main_name = "Main".into();
        }
        check_color(&self.main_color, &self.main_name)?;
        for o in &self.outputs {
            check_color(&o.color, &o.name)?;
        }
        let mut ids = std::collections::HashSet::new();
        for o in &mut self.outputs {
            o.name = o.name.trim().chars().take(60).collect();
            if o.name.is_empty() {
                return Err("Every output needs a name.".into());
            }
            if o.id.is_empty() || !ids.insert(o.id.clone()) {
                return Err("Two outputs share an id.".into());
            }
            if o.kind != "display" && o.kind != "ndi" {
                return Err(format!("Unknown output type {:?}.", o.kind));
            }
        }
        if self.outputs.len() > 8 {
            return Err("At most 8 extra outputs.".into());
        }
        crate::quickactions::tidy(&mut self.quick_actions)?;
        // Computers added by address: trimmed, no repeats, a sensible number.
        let mut seen = std::collections::HashSet::new();
        self.manual_peers = self.manual_peers.iter().map(|a| a.trim().to_string()).filter(|a| !a.is_empty() && seen.insert(a.to_lowercase())).collect();
        if self.manual_peers.len() > 32 || self.manual_peers.iter().any(|a| a.len() > 255 || a.contains(char::is_whitespace)) {
            return Err("Each computer address is an IP address or name, like 10.0.20.15 (at most 32).".into());
        }
        if let Some(n) = &mut self.computer_name {
            *n = n.trim().chars().take(60).collect();
            if n.is_empty() {
                self.computer_name = None;
            }
        }
        for (f, what) in [(&mut self.presentations_folder, "presentations"), (&mut self.media_folder, "media")] {
            if let Some(p) = f {
                *p = p.trim().trim_end_matches('/').to_string();
                if p.is_empty() {
                    *f = None;
                } else if std::fs::create_dir_all(p.as_str()).is_err() {
                    return Err(format!("Can't use that {what} folder — choose one you can write to."));
                }
            }
        }
        Ok(())
    }

    pub fn save(&self) -> anyhow::Result<()> {
        self.share_main_template();
        let p = path();
        std::fs::create_dir_all(p.parent().unwrap())?;
        churchshow::safewrite::write(&p, &serde_json::to_vec_pretty(self)?)?;
        Ok(())
    }
}

impl Settings {
    /// Seeing other Church Show computers on the network was removed in 0.58.0 (projects sync through
    /// the account now), so this computer no longer looks for them or shows itself to them.
    pub fn peers_on(&self) -> bool {
        false
    }
    pub fn mobile_on(&self) -> bool {
        self.network_share && self.mobile_visible
    }
}

/// Screen dot colors can't be red or green (those always mean off and on).
pub fn check_color(hex: &str, name: &str) -> Result<(), String> {
    let h = hex.trim().trim_start_matches('#');
    let v = (h.len() == 6).then(|| u32::from_str_radix(h, 16).ok()).flatten().ok_or_else(|| format!("“{name}” needs a color like #4f8dff."))?;
    let (r, g, b) = (((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    let sat = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    if sat < 0.3 || !(0.15..=0.9).contains(&l) {
        return Ok(()); // greys, near-black and pastels are fine
    }
    let hue = if max == r { 60.0 * (((g - b) / d) % 6.0) } else if max == g { 60.0 * ((b - r) / d + 2.0) } else { 60.0 * ((r - g) / d + 4.0) };
    let hue = (hue + 360.0) % 360.0;
    if hue < 18.0 || hue > 342.0 {
        return Err(format!("Red is reserved for “on air” — pick another color for “{name}”."));
    }
    if (85.0..=160.0).contains(&hue) {
        return Err(format!("Green is reserved for “on” — pick another color for “{name}”."));
    }
    Ok(())
}

impl Settings {
    /// Where presentations are kept.
    pub fn library_dir(&self) -> std::path::PathBuf {
        self.presentations_folder.as_ref().map(std::path::PathBuf::from).unwrap_or_else(churchshow::doc::library_dir)
    }
    /// Where imported media goes.
    pub fn media_dir(&self) -> std::path::PathBuf {
        self.media_folder.as_ref().map(std::path::PathBuf::from).unwrap_or_else(|| self.library_dir().join("Media"))
    }
}

/// Two stored paths name the same file (the same text, or the same file on disk).
pub fn same_file(a: &str, b: &str) -> bool {
    a == b || std::fs::canonicalize(a).ok().is_some_and(|x| std::fs::canonicalize(b).ok() == Some(x))
}

#[cfg(test)]
mod tests {
    #[test]
    fn colors() {
        assert!(super::check_color("#4f8dff", "x").is_ok()); // blue
        assert!(super::check_color("#ff8a1f", "x").is_ok()); // orange
        assert!(super::check_color("#a46bff", "x").is_ok()); // purple
        assert!(super::check_color("#ff2020", "x").is_err()); // red
        assert!(super::check_color("#22cc44", "x").is_err()); // green
        assert!(super::check_color("#3ccf8e", "x").is_err()); // our "on" green
        assert!(super::check_color("bad", "x").is_err());
    }

    #[test]
    fn only_a_live_stream_screen_keeps_its_template() {
        let with = |live_stream| super::OutputCfg { live_stream, look: super::ScreenLook { template: Some("/t/Lower Third.bcog".into()), ..Default::default() }, ..Default::default() };
        let mut s = super::Settings { outputs: vec![with(true), with(false)], ..Default::default() };
        s.main_look.template = Some("/t/Old.bcog".into());
        s.drop_old_screen_templates();
        assert_eq!(s.outputs[0].look.template.as_deref(), Some("/t/Lower Third.bcog"));
        assert_eq!(s.outputs[1].look.template, None, "a template from before 0.52.0 stays gone");
        assert_eq!(s.main_look.template, None);
    }
}
