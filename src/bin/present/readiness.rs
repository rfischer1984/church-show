//! "Ready to present?": checks the open service or playlist before Present (docs/readiness.md).
//! It only reads: nothing here changes a file or what's on screen.

use crate::deck::{self, Slide};
use crate::settings::Settings;
use churchshow::media::MediaRef;
use churchshow::render::WordsFit;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Ready,
    Warning,
    Critical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
    Screens,
    Lanes,
    Media,
    Sound,
    Fonts,
    Bibles,
    Templates,
    Words,
    Sync,
    Computer,
}

impl Check {
    const ALL: [Check; 10] = [Check::Screens, Check::Lanes, Check::Media, Check::Sound, Check::Words, Check::Fonts, Check::Bibles, Check::Templates, Check::Sync, Check::Computer];

    fn ready_title(self) -> &'static str {
        match self {
            Check::Screens => "Screens connected",
            Check::Lanes => "Lanes set",
            Check::Media => "Media found",
            Check::Sound => "Sound on",
            Check::Fonts => "Fonts available",
            Check::Bibles => "Bibles installed",
            Check::Templates => "Templates found",
            Check::Words => "Words fit",
            Check::Sync => "Sync up to date",
            Check::Computer => "This computer is ready",
        }
    }
}

impl Check {
    /// The check's name in the web's report (SuiteSpot Ready to present?).
    fn key(self) -> &'static str {
        match self {
            Check::Screens => "screens",
            Check::Lanes => "lanes",
            Check::Media => "media",
            Check::Sound => "sound",
            Check::Words => "words",
            Check::Fonts => "fonts",
            Check::Bibles => "bibles",
            Check::Templates => "templates",
            Check::Sync => "sync",
            Check::Computer => "computer",
        }
    }
}

/// A safe button for one problem. None of them changes a file.
#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    /// Download a file that is still in the cloud.
    Download(PathBuf),
    /// Jump to this item (its position in the service or playlist).
    Show(usize),
    ScreenSettings,
    InstallNdi,
    /// Church Show's own volume (Settings → Audio).
    AudioSettings,
    /// The computer's Sound settings (its output, mute and volume).
    SoundSettings,
}

impl Fix {
    pub fn label(&self) -> &'static str {
        match self {
            Fix::Download(_) => "Download",
            Fix::Show(_) => "Show",
            Fix::ScreenSettings => "Screen Settings",
            Fix::InstallNdi => "Install NDI Tools",
            Fix::AudioSettings => "Audio Settings",
            Fix::SoundSettings => "Sound Settings",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub check: Check,
    pub level: Level,
    pub text: String,
    /// What happens because of it, and what to do.
    pub detail: String,
    pub fix: Option<Fix>,
}

/// One card per check, in Check::ALL order: Ready, or its worst problem.
pub struct Card {
    pub level: Level,
    pub title: String,
    pub detail: String,
    pub fix: Option<Fix>,
}

pub struct Report {
    /// The service or playlist name (and its day and time).
    pub title: String,
    pub problems: Vec<Problem>,
    /// What presenting turns on: the main screen and the other enabled screens.
    pub screens: usize,
    /// What the ready lines say (screen names, what was looked at).
    ready: [String; 10],
}

impl Report {
    pub fn level(&self) -> Level {
        self.problems.iter().map(|p| p.level).max().unwrap_or(Level::Ready)
    }

    /// The chip beside the title: "Ready", "2 warnings", "1 problem".
    pub fn chip(&self) -> String {
        let count = |l: Level| self.problems.iter().filter(|p| p.level == l).count();
        let (critical, warnings) = (count(Level::Critical), count(Level::Warning));
        match (critical, warnings) {
            (0, 0) => "Ready".into(),
            (0, w) => plural(w, "warning"),
            (c, _) => plural(c, "problem"),
        }
    }

    /// The status line the automatic check shows once per service: None when it's ready.
    pub fn notice(&self) -> Option<String> {
        if self.level() == Level::Ready {
            return None;
        }
        let what = if self.title.is_empty() { "Check found".to_string() } else { format!("“{}” has", self.title) };
        Some(format!("{what} {}. Press Check to see what to fix.", self.chip()))
    }

    /// The main button: never blocks the show.
    pub fn go_label(&self) -> String {
        match self.level() {
            Level::Critical => "Present Anyway".into(),
            _ if self.screens == 1 => "Present on 1 screen".into(),
            _ => format!("Present on {} screens", self.screens),
        }
    }

    pub fn cards(&self) -> Vec<Card> {
        Check::ALL
            .iter()
            .map(|&check| {
                let mine: Vec<&Problem> = self.problems.iter().filter(|p| p.check == check).collect();
                let i = Check::ALL.iter().position(|c| *c == check).unwrap_or(0);
                match mine.iter().max_by_key(|p| p.level) {
                    None => Card { level: Level::Ready, title: check.ready_title().into(), detail: self.ready[i].clone(), fix: None },
                    Some(worst) => {
                        let others: Vec<&str> = mine.iter().filter(|p| !std::ptr::eq(**p, *worst)).map(|p| p.text.as_str()).collect();
                        let detail = if others.is_empty() { worst.detail.clone() } else { format!("{} Also: {}.", worst.detail, others.join("; ")) };
                        Card { level: worst.level, title: worst.text.clone(), detail, fix: worst.fix.clone() }
                    }
                }
            })
            .collect()
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn names(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the check needs from the running app.
pub struct Env<'a> {
    pub settings: &'a Settings,
    /// Displays connected now.
    pub displays: usize,
    pub ndi_ok: bool,
    pub has_font: &'a mut dyn FnMut(&str) -> bool,
    /// How a slide's words fit, laid out as the screens draw them.
    pub words_fit: &'a mut dyn FnMut(&churchshow::scene::Scene) -> Option<WordsFit>,
    /// None when this computer isn't signed in to sync.
    pub sync: Option<SyncNow>,
    /// Free space on the disk Church Show keeps its files on.
    pub free_bytes: Option<u64>,
    /// The Remote is on but only reachable on this computer (no Wi-Fi or Ethernet address).
    pub remote_local_only: bool,
    /// The computer's sound output: Some(None) when it has none, None when it couldn't be read.
    pub sound: Option<Option<churchshow::platform::SoundOutput>>,
}

/// Library sync as it is now.
#[derive(Clone, Debug, Default)]
pub struct SyncNow {
    pub error: Option<String>,
    /// Files still coming from the server (your Library and Shared with me).
    pub downloading: usize,
    /// When the last pass finished without a problem (Unix seconds).
    pub last_ok: Option<i64>,
    pub now: i64,
}

/// What restyles an item's words on screen: its section's or lane's template ("" or "none": its own look),
/// and the lane it plays in (None: Main). For Main's items, `covered` holds the lanes that show their own items
/// (or nothing) in that section, so their screens don't show Main.
#[derive(Clone, Debug, Default)]
struct Restyle {
    template: String,
    lane: Option<String>,
    covered: BTreeSet<String>,
}

/// The live stream screens that show an item with a template of their own: (screen name, template).
/// A screen shows Main's items unless its lane has its own in that section (a screen in no lane, or a removed
/// one, always does). A lane with a template keeps it on its screens.
fn screen_templates(settings: &Settings, lane_ids: &[String], restyle: &Restyle) -> Vec<(String, String)> {
    let lane_template = restyle.lane.is_some() && !restyle.template.is_empty() && restyle.template != deck::NO_TEMPLATE;
    settings
        .outputs
        .iter()
        .filter(|o| o.enabled && o.live_stream && !lane_template)
        .filter(|o| {
            let in_lane = lane_ids.contains(&o.lane);
            match &restyle.lane {
                None => !in_lane || !restyle.covered.contains(&o.lane),
                Some(lane) => in_lane && o.lane == *lane,
            }
        })
        .filter_map(|o| o.look.template.as_ref().filter(|t| !t.is_empty() && *t != deck::NO_TEMPLATE).map(|t| (o.name.clone(), t.clone())))
        .collect()
}

/// Words cut off at the bottom of their box, or shrunk too small to read, on one item's slides.
/// `template`: the template that lays the words out there (its name), if one does.
pub fn words_problem(fits: &[WordsFit], item: &str, position: usize, template: Option<&str>) -> Option<Problem> {
    let cut = fits.iter().filter(|f| f.cut_off).count();
    let small: Vec<f32> = fits.iter().map(|f| f.smallest_px).filter(|px| *px < SMALL_WORDS_PX).collect();
    let slides = |n: usize| if n == 1 { "1 slide".to_string() } else { format!("{n} slides") };
    let (box_of, bigger) = match template {
        Some(t) => (format!("the {t} template's words box"), "pick a template with a bigger words box".to_string()),
        None => ("the words box".to_string(), "make its words box bigger".to_string()),
    };
    if cut > 0 {
        return Some(Problem { check: Check::Words, level: Level::Warning, text: format!("Words are cut off in {item}"), detail: format!("On {} the last lines don't fit in {box_of}, so they don't show. Split the slide, or {bigger}.", slides(cut)), fix: Some(Fix::Show(position)) });
    }
    let smallest = small.iter().copied().fold(f32::INFINITY, f32::min);
    let shrink = match template {
        Some(t) => format!("the {t} template shrinks the words"),
        None => "the words shrink".to_string(),
    };
    (!small.is_empty()).then(|| Problem { check: Check::Words, level: Level::Warning, text: format!("Words are small in {item}"), detail: format!("On {} {shrink} to {} px on a 1080p screen, which is hard to read from the back. Split the slide, or {}.", slides(small.len()), smallest.round(), if template.is_some() { bigger.as_str() } else { "shorten it" }), fix: Some(Fix::Show(position)) })
}

/// A template's name as the operator knows it: its file name without the extension.
fn template_name(path: &str) -> String {
    let name = deck::template_file_name(path).unwrap_or(path);
    Path::new(name).file_stem().map_or_else(|| name.to_string(), |n| n.to_string_lossy().into_owned())
}

/// Sound: the service's audio and video play on the computer's sound output. Nothing to check without them.
/// Returns the problems and the Ready card's line.
fn sound_problems(output: Option<&Option<churchshow::platform::SoundOutput>>, volume: u8, sounds: usize) -> (Vec<Problem>, String) {
    let on = |name: &str| if name.is_empty() { String::new() } else { format!(" on {name}") };
    if sounds == 0 {
        let ready = match output {
            Some(Some(o)) if !o.name.is_empty() => format!("No audio or video in this service. Sound plays on {}.", o.name),
            _ => "No audio or video in this service.".into(),
        };
        return (Vec::new(), ready);
    }
    let silent = if sounds == 1 { "The audio or video in this service plays silently" } else { "The audio and videos in this service play silently" };
    let problem = |level, text: String, detail: String, fix| Problem { check: Check::Sound, level, text, detail, fix: Some(fix) };
    let mut problems = Vec::new();
    match output {
        Some(None) => problems.push(problem(Level::Critical, "This computer has no sound output".into(), format!("{silent}. Plug in the sound board or speakers, then pick them in Sound settings."), Fix::SoundSettings)),
        Some(Some(o)) if o.muted => problems.push(problem(Level::Warning, "This computer's sound is muted".into(), format!("{silent}{}. Turn the sound back on.", on(&o.name)), Fix::SoundSettings)),
        Some(Some(o)) if o.volume.is_some_and(|v| v < 0.01) => problems.push(problem(Level::Warning, "This computer's sound is turned all the way down".into(), format!("{silent}{}. Turn the volume up.", on(&o.name)), Fix::SoundSettings)),
        _ => {}
    }
    if volume == 0 {
        problems.push(problem(Level::Warning, "Church Show's volume is at 0".into(), format!("{silent}. Turn the level up in Settings → Audio."), Fix::AudioSettings));
    }
    let ready = match output {
        Some(Some(o)) if !o.name.is_empty() => format!("Sound plays on {}.", o.name),
        Some(Some(_)) => "Sound is on.".into(),
        _ => "The sound output couldn't be checked.".into(),
    };
    (problems, ready)
}

/// Letters smaller than this on a 1080p screen are hard to read from the back of a room.
pub const SMALL_WORDS_PX: f32 = 28.0;
const GB: u64 = 1_000_000_000;

fn size(bytes: u64) -> String {
    if bytes >= 10 * GB { format!("{} GB", bytes / GB) } else { format!("{:.1} GB", bytes as f64 / GB as f64) }
}

fn ago(secs: i64) -> String {
    match secs.max(0) {
        s if s < 90 => "just now".into(),
        s if s < 90 * 60 => format!("{} minutes ago", (s + 30) / 60),
        s if s < 36 * 3600 => plural(((s + 1800) / 3600) as usize, "hour") + " ago",
        s => plural(((s + 43_200) / 86_400) as usize, "day") + " ago",
    }
}

/// Why a screen can't show anything right now, if it can't. `None` for an output is Main.
/// Used by Ready to present and by Multiview's status chips.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenGap {
    Disconnected,
    NoNdi,
}

pub fn screen_gap(settings: &Settings, output: Option<&crate::settings::OutputCfg>, displays: usize, ndi_ok: bool) -> Option<ScreenGap> {
    match output {
        // A window, or Automatic (the last display), is always there.
        None => settings.output_screen.filter(|n| !settings.main_window && *n >= displays).map(|_| ScreenGap::Disconnected),
        Some(o) if o.kind == "ndi" => (!ndi_ok).then_some(ScreenGap::NoNdi),
        Some(o) => o.display.is_some_and(|n| n >= displays).then_some(ScreenGap::Disconnected),
    }
}

/// Screens: the main display and every enabled screen's display connected; NDI there for NDI screens.
pub fn screen_problems(settings: &Settings, displays: usize, ndi_ok: bool) -> (Vec<Problem>, Vec<String>) {
    let mut problems = Vec::new();
    let mut ok = Vec::new();
    let main = if settings.main_name.is_empty() { "Main".to_string() } else { settings.main_name.clone() };
    match screen_gap(settings, None, displays, ndi_ok) {
        Some(_) => problems.push(Problem { check: Check::Screens, level: Level::Critical, text: format!("{main}'s display isn't connected"), detail: "Connect it, or pick another display in Screen Settings.".into(), fix: Some(Fix::ScreenSettings) }),
        None => ok.push(main),
    }
    for o in settings.outputs.iter().filter(|o| o.enabled) {
        match screen_gap(settings, Some(o), displays, ndi_ok) {
            Some(ScreenGap::NoNdi) => problems.push(Problem { check: Check::Screens, level: Level::Warning, text: "NDI isn't installed".into(), detail: format!("{} won't get a picture. Install NDI Tools, then restart Church Show.", o.name), fix: Some(Fix::InstallNdi) }),
            Some(ScreenGap::Disconnected) => problems.push(Problem { check: Check::Screens, level: Level::Warning, text: format!("{}'s display isn't connected", o.name), detail: "That screen stays dark. Connect it, or turn the screen off in Screen Settings.".into(), fix: Some(Fix::ScreenSettings) }),
            None => ok.push(o.name.clone()),
        }
    }
    (problems, ok)
}

/// One slide's picture, video or audio: missing or unreadable is critical, still in the cloud a warning.
pub fn media_problem(m: &MediaRef, item: &str, position: usize) -> Option<Problem> {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| m.original.clone());
    let Some(path) = &m.path else {
        let shown = Path::new(&m.original).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| m.original.clone());
        return Some(Problem { check: Check::Media, level: Level::Critical, text: format!("{shown} is missing"), detail: format!("It's in {item}. Find the file, or replace it in the service."), fix: Some(Fix::Show(position)) });
    };
    if churchshow::media::is_online_only(path) {
        return Some(Problem { check: Check::Media, level: Level::Warning, text: format!("{} is still in the cloud", name(path)), detail: format!("It's in {item}. Download it now so it plays without waiting."), fix: Some(Fix::Download(path.clone())) });
    }
    if std::fs::File::open(path).is_err() {
        return Some(Problem { check: Check::Media, level: Level::Critical, text: format!("{} can't be read", name(path)), detail: format!("It's in {item}. Check that the file is on this computer and you can open it."), fix: Some(Fix::Show(position)) });
    }
    None
}

fn fonts_of(slides: &[Slide]) -> BTreeSet<String> {
    slides
        .iter()
        .filter_map(|s| s.scene.as_ref())
        .flat_map(|sc| sc.boxes.iter())
        .flat_map(|b| b.paragraphs.iter())
        .flat_map(|p| p.runs.iter())
        .map(|r| r.style.font.trim().to_string())
        .filter(|f| !f.is_empty())
        .collect()
}

/// Checks `src` (what the workspace has open: "op:<id>", a presentation, …).
pub fn check(src: &str, env: &mut Env) -> Report {
    let settings = env.settings;
    let mut problems = Vec::new();
    let (screen, screens_ok) = screen_problems(settings, env.displays, env.ndi_ok);
    problems.extend(screen);
    let screens = 1 + settings.outputs.iter().filter(|o| o.enabled).count();

    // A service shows one section at a time ("op:<id>#<section>"): check all of it.
    let src = src.split_once('#').map_or(src, |(list, _)| list);
    let list = src.strip_prefix("op:").and_then(crate::oplist::find_playback);
    let title = match &list {
        Some(l) => l.title(),
        None => deck::load(src).map(|(t, _, _)| t).unwrap_or_default(),
    };
    // Every item that can play: Main's items, then each lane's, each with what restyles its words.
    let mut items: Vec<(usize, crate::oplist::Entry, Restyle)> = Vec::new();
    let mut templates: Vec<(String, String)> = Vec::new();
    let mut lanes_used: BTreeSet<String> = BTreeSet::new();
    match &list {
        Some(l) => {
            let main_template = settings.main_template.clone().unwrap_or_default();
            let mut lane_items = Vec::new();
            // Lanes that keep showing their own items (or blank) from an earlier section.
            let mut kept: BTreeSet<String> = BTreeSet::new();
            for s in l.sections() {
                // The lanes whose screens don't show Main in this section.
                let mut covered = kept.clone();
                for lane in &s.lanes {
                    let own = match lane.mode {
                        crate::oplist::LaneMode::Items => !lane.items.is_empty(),
                        crate::oplist::LaneMode::Blank => true,
                        crate::oplist::LaneMode::Main => false,
                    };
                    if own { covered.insert(lane.lane.clone()) } else { covered.remove(&lane.lane) };
                    if own && lane.keep { kept.insert(lane.lane.clone()) } else { kept.remove(&lane.lane) };
                }
                let own = if s.at.is_some() { l.section_template(&s.id) } else { String::new() };
                if s.at.is_some() {
                    templates.push((s.name.clone(), if own.is_empty() { main_template.clone() } else { own.clone() }));
                }
                // Templates restyle a service's sections (not a playlist's). One that isn't here falls back to Main's.
                let template = match own.as_str() {
                    _ if !l.is_service() => String::new(),
                    "" => main_template.clone(),
                    t if t != deck::NO_TEMPLATE && deck::template_file(t).is_none() => main_template.clone(),
                    t => t.to_string(),
                };
                for at in s.items.clone().filter(|at| !l.items[*at].is_section()) {
                    items.push((at, l.items[at].clone(), Restyle { template: template.clone(), lane: None, covered: covered.clone() }));
                }
                for lane in &s.lanes {
                    if lane.mode == crate::oplist::LaneMode::Items && !lane.items.is_empty() {
                        lanes_used.insert(lane.lane.clone());
                        let at = s.at.unwrap_or(0);
                        let template = if lane.template.is_empty() { crate::lanelist::template(&lane.lane) } else { lane.template.clone() };
                        let restyle = Restyle { template, lane: Some(lane.lane.clone()), ..Default::default() };
                        lane_items.extend(lane.items.iter().cloned().map(|e| (at, e, restyle.clone())));
                    }
                    if !lane.template.is_empty() {
                        templates.push((format!("{} lane", s.name), lane.template.clone()));
                    }
                }
            }
            items.extend(lane_items);
        }
        None if !src.is_empty() => items.push((0, crate::oplist::Entry { name: title.clone(), src: src.to_string(), ..Default::default() }, Restyle::default())),
        None => {}
    }

    // Lanes: each one the service uses has a screen here.
    let here = settings.screens_here();
    let defs = crate::lanelist::read();
    let mut lanes_ok = Vec::new();
    for id in &lanes_used {
        let name = defs.iter().find(|d| d.id == *id).map_or_else(|| id.clone(), |d| d.name.clone());
        if here.iter().any(|s| s.lane == *id) {
            lanes_ok.push(name.clone());
        } else {
            problems.push(Problem { check: Check::Lanes, level: Level::Warning, text: format!("The {name} lane has no screens"), detail: "Its items won't show anywhere. Add a screen to the lane in Screen Settings.".into(), fix: Some(Fix::ScreenSettings) });
        }
        let def_template = crate::lanelist::template(id);
        if !def_template.is_empty() {
            templates.push((format!("{name} lane"), def_template));
        }
    }

    // Media, Bibles and fonts, item by item.
    let mut fonts = BTreeSet::new();
    let mut media_seen = BTreeSet::new();
    let (mut media_count, mut passages, mut worded, mut sounds) = (0usize, 0usize, 0usize, 0usize);
    let lane_ids: Vec<String> = defs.iter().map(|d| d.id.clone()).collect();
    let mut loaded: HashMap<String, Option<churchshow::looks::Template>> = HashMap::new();
    for (position, e, restyle) in &items {
        let is_passage = e.src.starts_with("scripture:");
        passages += is_passage as usize;
        match deck::load(&e.src) {
            Ok((_, _, slides)) => {
                for m in slides.iter().filter_map(|s| s.media.as_ref()) {
                    let key = m.path.clone().map_or_else(|| m.original.clone(), |p| p.display().to_string());
                    if media_seen.insert(key) {
                        media_count += 1;
                        sounds += matches!(m.kind, churchshow::media::MediaKind::Audio | churchshow::media::MediaKind::Video) as usize;
                        problems.extend(media_problem(m, &e.name, *position));
                    }
                }
                fonts.extend(fonts_of(&slides));
                // Words as each screen showing the item draws them: with its section's or lane's template, then
                // with each live stream screen's own template.
                let mut fit = |slides: &[deck::Slide]| -> Vec<WordsFit> { slides.iter().filter_map(|s| s.scene.as_ref()).filter_map(|sc| (env.words_fit)(sc)).collect() };
                let screens = screen_templates(settings, &lane_ids, restyle);
                for path in std::iter::once(&restyle.template).chain(screens.iter().map(|(_, p)| p)) {
                    loaded.entry(path.clone()).or_insert_with(|| deck::load_template_choice(path));
                }
                let template = |path: &str| loaded.get(path).and_then(Option::as_ref);
                let base = match template(&restyle.template) {
                    Some(t) => deck::with_template(&slides, t),
                    None => slides,
                };
                fonts.extend(fonts_of(&base));
                let fits = fit(&base);
                worded += fits.len();
                let base_name = template(&restyle.template).map(|_| template_name(&restyle.template));
                problems.extend(words_problem(&fits, &e.name, *position, base_name.as_deref()));
                for (screen, path) in &screens {
                    if let Some(t) = template(path) {
                        let drawn = deck::with_template(&base, t);
                        fonts.extend(fonts_of(&drawn));
                        problems.extend(words_problem(&fit(&drawn), &format!("{} on {screen}", e.name), *position, Some(&template_name(path))));
                    }
                }
            }
            Err(err) if is_passage => problems.push(Problem { check: Check::Bibles, level: Level::Critical, text: format!("{err}"), detail: format!("{} won't show. Install that Bible, or pick another translation for the passage.", e.name), fix: Some(Fix::Show(*position)) }),
            Err(_) => problems.push(Problem { check: Check::Media, level: Level::Critical, text: format!("{} can't be opened", e.name), detail: "It won't show. Find the file, or remove the item from the service.".into(), fix: Some(Fix::Show(*position)) }),
        }
    }
    let missing_fonts: Vec<String> = fonts.iter().filter(|f| !(env.has_font)(f)).cloned().collect();
    for f in &missing_fonts {
        problems.push(Problem { check: Check::Fonts, level: Level::Warning, text: format!("The font {f} isn't installed"), detail: "Another font shows in its place. Install the font on this computer.".into(), fix: None });
    }

    // Templates: sections', lanes' and live stream screens'.
    for o in settings.outputs.iter().filter(|o| o.enabled && o.live_stream) {
        if let Some(t) = o.look.template.as_ref().filter(|t| !t.is_empty()) {
            templates.push((o.name.clone(), t.clone()));
        }
    }
    let mut seen = BTreeSet::new();
    for (whose, path) in templates.iter().filter(|(_, p)| !p.is_empty() && p != deck::NO_TEMPLATE) {
        if seen.insert((whose.clone(), path.clone())) && deck::template_file(path).is_none() {
            let file = template_name(path);
            problems.push(Problem { check: Check::Templates, level: Level::Warning, text: format!("The {file} template is missing"), detail: format!("{whose} shows its slides' own look. Pick another template for it."), fix: None });
        }
    }

    // Sync: working, nothing still on its way, and recent.
    let sync_ready = match &env.sync {
        None => "Sync is off on this computer.".to_string(),
        Some(s) => {
            if let Some(err) = &s.error {
                problems.push(Problem { check: Check::Sync, level: Level::Warning, text: "Sync isn't working".into(), detail: format!("{}. Changes from your other computers may be missing.", err.trim_end_matches('.')), fix: None });
            } else if let Some(age) = s.last_ok.map(|t| s.now - t).filter(|a| *a > 24 * 3600) {
                problems.push(Problem { check: Check::Sync, level: Level::Warning, text: format!("Last synced {}", ago(age)), detail: "Changes from your other computers may be missing. Check that this computer is online.".into(), fix: None });
            }
            if s.downloading > 0 {
                problems.push(Problem { check: Check::Sync, level: Level::Warning, text: format!("{} still downloading", if s.downloading == 1 { "1 file is".to_string() } else { format!("{} files are", s.downloading) }), detail: "Each one shows once it's here. Leave Church Show open until they finish.".into(), fix: None });
            }
            match s.last_ok {
                Some(t) => format!("Synced {}.", ago(s.now - t)),
                None => "Signed in to sync.".into(),
            }
        }
    };

    // This computer: room on the disk, and a Remote phones can reach.
    if let Some(free) = env.free_bytes.filter(|f| *f < 5 * GB) {
        problems.push(Problem { check: Check::Computer, level: if free < GB { Level::Critical } else { Level::Warning }, text: format!("Only {} free on this computer", size(free)), detail: format!("Saving and downloads can fail when the disk is full. Delete files you don't need, or empty the {}.", if cfg!(windows) { "Recycle Bin" } else { "Trash" }), fix: None });
    }
    if env.remote_local_only {
        problems.push(Problem { check: Check::Computer, level: Level::Warning, text: "Phones can't reach the Remote".into(), detail: "This computer isn't on Wi-Fi or Ethernet, so the Remote only works on this computer. Connect it to the church network.".into(), fix: None });
    }
    let computer_ready = match env.free_bytes {
        Some(free) => format!("{} free on this computer.", size(free)),
        None => String::new(),
    };

    let (sound, sound_ready) = sound_problems(env.sound.as_ref(), settings.volume, sounds);
    problems.extend(sound);

    // In Check::ALL order.
    let ready = [
        if screens_ok.is_empty() { String::new() } else { format!("{} {} connected.", names(&screens_ok), if screens_ok.len() == 1 { "is" } else { "are" }) },
        if lanes_ok.is_empty() { "No lanes in this service.".into() } else { format!("{} {} screens.", names(&lanes_ok), if lanes_ok.len() == 1 { "has" } else { "have" }) },
        match media_count { 0 => "No pictures, videos or audio.".into(), 1 => "The 1 file is on this computer.".into(), n => format!("All {n} files are on this computer.") },
        sound_ready,
        match worded { 0 => "No slides with words.".into(), 1 => "The words fit on the 1 slide.".into(), n => format!("The words fit on all {n} slides.") },
        if fonts.is_empty() { "No fonts to check.".into() } else { "The fonts in this service are installed.".into() },
        match passages { 0 => "No Bible passages to look up.".into(), 1 => "The passage's Bible is installed.".into(), n => format!("The Bibles for all {n} passages are installed.") },
        if seen.is_empty() { "No templates.".into() } else { "Every template is on this computer.".into() },
        sync_ready,
        computer_ready,
    ];
    Report { title, problems, screens, ready }
}

/// Runs Ready to present? the way the workspace does (with its renderer for the words and fonts). The workspace
/// sets it when it starts; until then this computer can't check for the web.
type Runner = Box<dyn Fn(&str) -> Report + Send + Sync>;
static RUNNER: std::sync::OnceLock<Runner> = std::sync::OnceLock::new();

pub fn set_runner(run: impl Fn(&str) -> Report + Send + Sync + 'static) {
    let _ = RUNNER.set(Box::new(run));
}

/// Ready to present? for `src`, when this computer can run it.
pub fn run(src: &str) -> Option<Report> {
    RUNNER.get().map(|run| run(src))
}

pub fn can_run() -> bool {
    RUNNER.get().is_some()
}

/// The report as SuiteSpot's Ready to present? shows it (status "checked"): the cards in order, with titles and
/// details as the desktop shows them. A fix never carries a local path.
pub fn web_report(report: &Report) -> serde_json::Value {
    use serde_json::json;
    // Plain text the server accepts: no control characters, and not too long.
    let clean = |text: &str, max: usize| text.chars().map(|c| if c.is_control() { ' ' } else { c }).take(max).collect::<String>();
    let level = |l: Level| match l {
        Level::Ready => "ready",
        Level::Warning => "warning",
        Level::Critical => "critical",
    };
    let fix = |f: &Option<Fix>| match f {
        None => serde_json::Value::Null,
        Some(Fix::Show(item)) => json!({"kind": "show", "item": item}),
        Some(Fix::Download(_)) => json!({"kind": "download"}),
        Some(Fix::ScreenSettings) => json!({"kind": "screen_settings"}),
        Some(Fix::InstallNdi) => json!({"kind": "install_ndi"}),
        Some(Fix::AudioSettings) => json!({"kind": "audio_settings"}),
        Some(Fix::SoundSettings) => json!({"kind": "sound_settings"}),
    };
    let count = |l: Level| report.problems.iter().filter(|p| p.level == l).count();
    let cards: Vec<_> = Check::ALL
        .iter()
        .zip(report.cards())
        .map(|(check, c)| json!({"check": check.key(), "level": level(c.level), "title": clean(&c.title, 200), "detail": clean(&c.detail, 2000), "fix": fix(&c.fix)}))
        .collect();
    json!({
        "status": "checked",
        "title": clean(&report.title, 200),
        "warnings": count(Level::Warning),
        "critical": count(Level::Critical),
        "screens": report.screens,
        "cards": cards,
    })
}

/// Why this computer couldn't check the revision the web asked about ("waiting", "paused", "version_differs",
/// "pending_apply"): no cards.
pub fn web_not_checked(status: &str) -> serde_json::Value {
    serde_json::json!({"status": status, "title": "", "warnings": 0, "critical": 0, "screens": 0, "cards": []})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::OutputCfg;

    fn output(name: &str, kind: &str, display: Option<usize>) -> OutputCfg {
        OutputCfg { id: name.to_lowercase(), name: name.into(), kind: kind.into(), display, ..Default::default() }
    }

    #[test]
    fn a_disconnected_main_display_is_critical_and_another_screen_a_warning() {
        let mut s = Settings { output_screen: Some(2), outputs: vec![output("Lobby", "display", Some(3)), output("Right", "display", Some(1))], ..Default::default() };
        let (p, ok) = screen_problems(&s, 2, true);
        assert_eq!(p.iter().map(|p| p.level).collect::<Vec<_>>(), vec![Level::Critical, Level::Warning]);
        assert_eq!(p[1].text, "Lobby's display isn't connected");
        assert_eq!(ok, vec!["Right".to_string()]);
        s.main_window = true;
        assert_eq!(screen_problems(&s, 2, true).0.len(), 1, "a window is always there");
    }

    #[test]
    fn ndi_screens_need_ndi_and_turned_off_screens_dont_count() {
        let mut lobby = output("Lobby", "display", Some(5));
        lobby.enabled = false;
        let s = Settings { outputs: vec![output("Stream", "ndi", None), lobby], ..Default::default() };
        let (p, _) = screen_problems(&s, 1, false);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].fix, Some(Fix::InstallNdi));
    }

    fn media(path: Option<PathBuf>, original: &str) -> MediaRef {
        MediaRef { path, original: original.into(), kind: churchshow::media::MediaKind::Image, scale: Default::default(), end: Default::default(), poster_time: 0.0, transition: None }
    }

    #[test]
    fn missing_media_is_critical_and_gets_a_show_button() {
        let m = media(None, "/old/Welcome Loop.mov");
        let p = media_problem(&m, "Welcome", 4).unwrap();
        assert_eq!((p.level, p.text.as_str(), p.fix), (Level::Critical, "Welcome Loop.mov is missing", Some(Fix::Show(4))));
        assert!(p.detail.starts_with("It's in Welcome."));
        let here = std::env::temp_dir().join(format!("cs-ready-{}.png", std::process::id()));
        std::fs::write(&here, b"x").unwrap();
        assert_eq!(media_problem(&media(Some(here.clone()), "x"), "x", 0), None);
        let _ = std::fs::remove_file(here);
    }

    #[test]
    fn the_button_never_blocks_and_counts_the_screens() {
        let warn = Problem { check: Check::Fonts, level: Level::Warning, text: "w".into(), detail: String::new(), fix: None };
        let mut r = Report { title: "Sunday".into(), problems: vec![], screens: 3, ready: Default::default() };
        assert_eq!((r.chip(), r.go_label()), ("Ready".to_string(), "Present on 3 screens".to_string()));
        assert_eq!(r.notice(), None, "a ready service says nothing");
        r.problems = vec![warn.clone(), warn.clone()];
        assert_eq!((r.chip(), r.go_label()), ("2 warnings".to_string(), "Present on 3 screens".to_string()));
        assert_eq!(r.notice().as_deref(), Some("“Sunday” has 2 warnings. Press Check to see what to fix."));
        r.problems.push(Problem { level: Level::Critical, check: Check::Media, ..warn });
        assert_eq!((r.chip(), r.go_label()), ("1 problem".to_string(), "Present Anyway".to_string()));
        r.title.clear();
        assert_eq!(r.notice().as_deref(), Some("Check found 1 problem. Press Check to see what to fix."));
        let cards = r.cards();
        assert_eq!(cards.len(), 10);
        assert_eq!(card(&r, Check::Fonts).level, Level::Warning);
        assert_eq!(cards[0].level, Level::Ready);
    }

    #[test]
    fn the_web_gets_every_card_in_order_without_local_paths() {
        let mut r = Report { title: "Sunday\tService".into(), problems: vec![], screens: 3, ready: Default::default() };
        r.problems.push(Problem { check: Check::Media, level: Level::Warning, text: "Intro.mp4 is in the cloud".into(), detail: "It downloads\nwhen needed.".into(), fix: Some(Fix::Download(PathBuf::from("/Users/me/Intro.mp4"))) });
        r.problems.push(Problem { check: Check::Words, level: Level::Critical, text: "x".repeat(300), detail: String::new(), fix: Some(Fix::Show(7)) });
        let web = web_report(&r);
        assert_eq!((web["status"].as_str(), web["warnings"].as_u64(), web["critical"].as_u64(), web["screens"].as_u64()), (Some("checked"), Some(1), Some(1), Some(3)));
        assert_eq!(web["title"], "Sunday Service", "no control characters");
        let cards = web["cards"].as_array().unwrap();
        let keys: Vec<&str> = cards.iter().map(|c| c["check"].as_str().unwrap()).collect();
        assert_eq!(keys, ["screens", "lanes", "media", "sound", "words", "fonts", "bibles", "templates", "sync", "computer"]);
        assert_eq!(cards[2]["level"], "warning");
        assert_eq!(cards[2]["fix"], serde_json::json!({"kind": "download"}));
        assert_eq!(cards[2]["detail"], "It downloads when needed.");
        assert_eq!(cards[4]["fix"], serde_json::json!({"kind": "show", "item": 7}));
        assert_eq!(cards[4]["title"].as_str().unwrap().chars().count(), 200);
        assert_eq!(cards[0]["level"], "ready");
        assert!(cards[0]["fix"].is_null());
        assert!(!web.to_string().contains("/Users/me"), "never a local path");
        assert_eq!(web_not_checked("version_differs")["cards"], serde_json::json!([]));
    }

    #[test]
    fn sound_warns_only_when_the_service_plays_sound() {
        use churchshow::platform::SoundOutput;
        let speakers = |muted, volume| Some(Some(SoundOutput { name: "MacBook Pro Speakers".into(), muted, volume: Some(volume) }));
        let check = |out: Option<Option<SoundOutput>>, volume, sounds| {
            let (problems, ready) = sound_problems(out.as_ref(), volume, sounds);
            (problems.iter().map(|p| (p.level, p.text.clone(), p.fix.clone())).collect::<Vec<_>>(), ready)
        };
        // Nothing that plays sound: never a problem, even with no output or the volume at 0.
        assert_eq!(check(Some(None), 0, 0), (vec![], "No audio or video in this service.".into()));
        assert_eq!(check(speakers(true, 0.0), 0, 0).0, vec![]);
        // Sound to play, all fine: names the output.
        assert_eq!(check(speakers(false, 0.75), 80, 2), (vec![], "Sound plays on MacBook Pro Speakers.".into()));
        // No output is a problem; muted or all the way down are warnings.
        assert_eq!(check(Some(None), 80, 1).0, vec![(Level::Critical, "This computer has no sound output".into(), Some(Fix::SoundSettings))]);
        assert_eq!(check(speakers(true, 0.75), 80, 1).0, vec![(Level::Warning, "This computer's sound is muted".into(), Some(Fix::SoundSettings))]);
        assert_eq!(check(speakers(false, 0.0), 80, 1).0[0].1, "This computer's sound is turned all the way down");
        // Church Show's own volume at 0 opens Settings → Audio.
        assert_eq!(check(speakers(false, 0.75), 0, 1).0, vec![(Level::Warning, "Church Show's volume is at 0".into(), Some(Fix::AudioSettings))]);
        let (problems, _) = sound_problems(speakers(true, 0.5).as_ref(), 80, 3);
        assert_eq!(problems[0].detail, "The audio and videos in this service play silently on MacBook Pro Speakers. Turn the sound back on.");
        // Couldn't read the output: no problem, and the card says so.
        assert_eq!(check(None, 80, 1), (vec![], "The sound output couldn't be checked.".into()));
    }

    #[test]
    fn live_stream_templates_apply_to_the_screens_that_show_the_item() {
        let screen = |name: &str, lane: &str, template: &str, live_stream: bool| crate::settings::OutputCfg {
            name: name.into(),
            lane: lane.into(),
            enabled: true,
            live_stream,
            look: crate::settings::ScreenLook { template: Some(template.into()), ..Default::default() },
            ..Default::default()
        };
        let settings = Settings {
            outputs: vec![
                screen("Stream", "", "/t/Lower Third.bcog", true),
                screen("Kids Stream", "kids", "/t/Kids.bcog", true),
                screen("Old lane", "gone", "/t/Old.bcog", true),
                screen("Side", "", "/t/Side.bcog", false),
                screen("Plain", "", "none", true),
            ],
            ..Default::default()
        };
        let lanes = vec!["kids".to_string()];
        let names = |r: Restyle| screen_templates(&settings, &lanes, &r).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        // Main: every live stream screen shows it; not a screen without live stream, not "none".
        assert_eq!(names(Restyle::default()), ["Stream", "Kids Stream", "Old lane"]);
        // A section where the kids lane has its own items: its screen doesn't show Main's.
        let covered = BTreeSet::from(["kids".to_string(), "gone".to_string()]);
        assert_eq!(names(Restyle { covered, ..Default::default() }), ["Stream", "Old lane"], "a removed lane's screen shows Main");
        // A lane's items: its live stream screens' templates apply when the lane has none of its own.
        assert_eq!(names(Restyle { lane: Some("kids".into()), ..Default::default() }), ["Kids Stream"]);
        assert!(names(Restyle { template: "/t/Kids words.bcog".into(), lane: Some("kids".into()), ..Default::default() }).is_empty());
    }

    fn fit(cut_off: bool, smallest_px: f32) -> WordsFit {
        WordsFit { cut_off, smallest_px }
    }

    #[test]
    fn cut_off_words_come_before_small_ones_and_fine_slides_say_nothing() {
        assert_eq!(words_problem(&[fit(false, 60.0), fit(false, 44.0)], "Amazing Grace", 2, None), None);
        let small = words_problem(&[fit(false, 60.0), fit(false, 21.4), fit(false, 25.0)], "John 3", 5, None).unwrap();
        assert_eq!((small.text.as_str(), small.fix), ("Words are small in John 3", Some(Fix::Show(5))));
        assert!(small.detail.starts_with("On 2 slides the words shrink to 21 px"), "{}", small.detail);
        let cut = words_problem(&[fit(true, 30.0), fit(false, 20.0)], "Notices", 1, None).unwrap();
        assert_eq!(cut.text, "Words are cut off in Notices");
        assert!(cut.detail.starts_with("On 1 slide the last lines"));
        // A template lays the words out: the advice names it.
        let small = words_problem(&[fit(false, 16.0)], "John 3 on Live Stream", 5, Some("Lower Third")).unwrap();
        assert_eq!(small.detail, "On 1 slide the Lower Third template shrinks the words to 16 px on a 1080p screen, which is hard to read from the back. Split the slide, or pick a template with a bigger words box.");
        let cut = words_problem(&[fit(true, 30.0)], "Notices", 1, Some("Lower Third")).unwrap();
        assert!(cut.detail.contains("don't fit in the Lower Third template's words box"), "{}", cut.detail);
        assert_eq!(template_name("C:\\Themes\\Lower Third.bcog"), "Lower Third");
    }

    fn env_check(sync: Option<SyncNow>, free_bytes: Option<u64>, remote_local_only: bool) -> Report {
        let settings = Settings::default();
        let mut has_font = |_: &str| true;
        let mut words_fit = |_: &churchshow::scene::Scene| None;
        let mut env = Env { settings: &settings, displays: 1, ndi_ok: true, has_font: &mut has_font, words_fit: &mut words_fit, sync, free_bytes, remote_local_only, sound: None };
        check("", &mut env)
    }

    fn card(r: &Report, check: Check) -> Card {
        r.cards().swap_remove(Check::ALL.iter().position(|c| *c == check).unwrap())
    }

    fn texts(r: &Report, check: Check) -> Vec<(Level, String)> {
        r.problems.iter().filter(|p| p.check == check).map(|p| (p.level, p.text.clone())).collect()
    }

    #[test]
    fn sync_warns_when_it_fails_falls_behind_or_is_still_downloading() {
        let now = 1_800_000_000;
        let fine = env_check(Some(SyncNow { last_ok: Some(now - 300), now, ..Default::default() }), None, false);
        assert!(texts(&fine, Check::Sync).is_empty());
        assert_eq!(card(&fine, Check::Sync).detail, "Synced 5 minutes ago.");
        assert_eq!(card(&env_check(None, None, false), Check::Sync).detail, "Sync is off on this computer.");
        let behind = env_check(Some(SyncNow { last_ok: Some(now - 3 * 86_400), downloading: 2, now, ..Default::default() }), None, false);
        assert_eq!(texts(&behind, Check::Sync), vec![(Level::Warning, "Last synced 3 days ago".into()), (Level::Warning, "2 files are still downloading".into())]);
        let failing = env_check(Some(SyncNow { error: Some("The server didn't answer.".into()), last_ok: Some(now - 3 * 86_400), now, ..Default::default() }), None, false);
        assert_eq!(texts(&failing, Check::Sync), vec![(Level::Warning, "Sync isn't working".into())]);
        assert!(failing.problems[0].detail.starts_with("The server didn't answer. Changes"));
    }

    #[test]
    fn low_disk_space_warns_under_5_gb_and_is_critical_under_1_gb() {
        assert!(texts(&env_check(None, Some(80 * GB), false), Check::Computer).is_empty());
        assert_eq!(card(&env_check(None, Some(80 * GB), false), Check::Computer).detail, "80 GB free on this computer.");
        assert_eq!(texts(&env_check(None, Some(3_400_000_000), false), Check::Computer), vec![(Level::Warning, "Only 3.4 GB free on this computer".into())]);
        let full = env_check(None, Some(400_000_000), true);
        assert_eq!(texts(&full, Check::Computer), vec![(Level::Critical, "Only 0.4 GB free on this computer".into()), (Level::Warning, "Phones can't reach the Remote".into())]);
        assert_eq!(full.go_label(), "Present Anyway");
    }
}
