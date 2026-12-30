//! Loading slides to show: one presentation, or a whole service, named by a
//! "source" string the workspace UI also uses (for example file:<absolute path to .bcog>).

use churchshow::media::MediaRef;
use churchshow::rtf::Rgba;
use churchshow::scene;
use std::fs::{self, File, Metadata};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use crate::team_live::LibraryScope;

#[derive(Clone)]
pub struct Slide {
    pub group: String,
    pub text: String,
    pub notes: String,
    pub uuid: String,
    pub group_color: Option<Rgba>,
    /// None for cues without a slide (e.g. media-only): the current slide stays up.
    pub scene: Option<scene::Scene>,
    pub media: Option<MediaRef>,
    /// Index into `App::items`.
    pub item: usize,
    /// Transition into this slide (seconds), from the slide or its presentation.
    pub transition: Option<f32>,
    /// How this slide comes in (None = dissolve).
    pub effect: Option<churchshow::render::Transition>,
    /// Church Show playlists: the item's source (to match it with its stored entry).
    pub source: String,
    /// Stable identity of a synced service item, independent of its library.
    pub team_item_id: Option<String>,
    pub service_item: Option<ServiceItem>,
}

impl Slide {
    /// Whether this is a slide of a presentation in a service with a picture or video of its own. Its group's
    /// background doesn't show behind it.
    pub(crate) fn has_own_background(&self) -> bool {
        use churchshow::media::MediaKind;
        self.scene.is_some()
            && self.source.starts_with("file:")
            && self.media.as_ref().is_some_and(|m| m.kind != MediaKind::Audio)
            && self.service_item.as_ref().is_some_and(|x| !x.group_background)
    }
}

#[derive(Clone)]
pub struct ServiceItem {
    pub scope: LibraryScope,
    pub position: usize,
    pub list: Arc<crate::oplist::List>,
    /// The picture or video behind this slide is its group's, not its own.
    pub(crate) group_background: bool,
    /// The document this deck actually loaded. Sync can replace its path in place.
    pub(crate) document: Option<Arc<PersonalDocument>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PresentationRevision {
    size: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64),
    #[cfg(not(unix))]
    created: Option<SystemTime>,
}

impl PresentationRevision {
    fn from_metadata(metadata: Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;

        Self {
            size: metadata.len(),
            modified: metadata.modified().ok(),
            // An atomic replacement can have the same size and modification time.
            #[cfg(unix)]
            identity: (metadata.dev(), metadata.ino()),
            #[cfg(not(unix))]
            created: metadata.created().ok(),
        }
    }

    pub(crate) fn at(path: &Path) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        metadata.is_file().then(|| Self::from_metadata(metadata))
    }
}

#[derive(Debug)]
pub(crate) struct PersonalDocument {
    pub(crate) doc: churchshow::doc::Doc,
    pub(crate) revision: PresentationRevision,
}

impl PersonalDocument {
    fn load(path: &Path) -> anyhow::Result<Self> {
        if let Some((bytes, metadata)) = churchshow::safewrite::kept(path) {
            return Ok(Self { doc: churchshow::doc::Doc::from_bytes(&bytes)?, revision: PresentationRevision::from_metadata(metadata) });
        }
        let mut file = File::open(path)?;
        // The revision and bytes must come from the same handle. A sync commit can
        // replace the path between opening the presentation and capturing its revision.
        let revision = PresentationRevision::from_metadata(file.metadata()?);
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let doc = churchshow::doc::Doc::from_bytes(&bytes)?;
        Ok(Self { doc, revision })
    }
}

pub type Loaded = (String, Vec<String>, Vec<Slide>);

pub fn load_file(path: &Path) -> anyhow::Result<Loaded> {
    anyhow::ensure!(crate::teams::can_read_file(path), "That Team Library file is unavailable.");
    Ok(from_doc(&doc_from_path(path)?))
}

/// A Church Show presentation file (.bcog).
pub fn doc_from_path(path: &Path) -> anyhow::Result<churchshow::doc::Doc> {
    anyhow::ensure!(churchshow::doc::is_native_path(path), "Church Show can only open its own presentations (.bcog).");
    churchshow::doc::Doc::load(path)
}

/// The look an item names ("template"): a presentation whose first text slide sets it. A look that
/// isn't on this computer (removed, or still on its way from sync as "presentation:<id>") gives the
/// default look, so the item still shows.
pub(crate) fn item_template(template: Option<&str>) -> Option<churchshow::doc::Doc> {
    let t = template.filter(|t| !t.is_empty() && !t.starts_with("presentation:"))?;
    doc_from_path(Path::new(t)).map_err(|e| eprintln!("warning: look {t}: {e}")).ok()
}

/// Slides to show from a Church Show document.
pub fn from_doc(d: &churchshow::doc::Doc) -> Loaded {
    let slides = d
        .slides
        .iter()
        .map(|s| {
            let g = d.group(&s.group);
            Slide {
                group: g.map(|g| g.name.clone()).unwrap_or_default(),
                text: s.display_text(),
                notes: s.notes.clone(),
                uuid: s.id.clone(),
                group_color: g.and_then(|g| g.color.as_deref()).map(churchshow::doc::rgba),
                scene: Some(d.scene(s)),
                media: s.media_ref(),
                item: 0,
                transition: s.transition.or(d.transition),
                effect: s.effect.or(d.effect),
                source: String::new(),
                team_item_id: None,
                service_item: None,
            }
        })
        .collect();
    (d.name.clone(), vec![d.name.clone()], slides)
}

/// A scripture passage, as a source: "scripture:" + this as JSON.
#[derive(serde::Deserialize, serde::Serialize, Clone)]
pub struct ScriptureSpec {
    pub bible: String,
    pub reference: String,
    #[serde(default)]
    pub options: churchshow::scripture::Options,
    /// A presentation whose first slide sets the look.
    #[serde(default)]
    pub template: Option<String>,
}

/// Several passages picked at once ("John 3:16; Romans 5:8") become one item each when they go into a
/// service or playlist: (name, source) for each. A part with no book ("5:10") takes the book before it.
/// Anything else comes back as it was.
pub fn split_passages(name: &str, src: &str) -> Vec<(String, String)> {
    let Some(mut spec) = src.strip_prefix("scripture:").and_then(|j| serde_json::from_str::<serde_json::Value>(j).ok()) else {
        return vec![(name.to_string(), src.to_string())];
    };
    let reference = spec["reference"].as_str().unwrap_or_default().to_string();
    let parts: Vec<&str> = reference.split(';').map(str::trim).filter(|p| !p.is_empty()).collect();
    // A team's passage carries one saved copy of all its verses: it stays one item.
    if parts.len() < 2 || spec.get("team_scripture").is_some_and(|t| !t.is_null()) {
        return vec![(name.to_string(), src.to_string())];
    }
    let version = name.rsplit_once(" (").filter(|(_, v)| v.ends_with(')')).map(|(_, v)| format!(" ({v}")).unwrap_or_default();
    let mut book = String::new();
    parts
        .into_iter()
        .map(|part| {
            // The same rule the Bible uses (bible::parse_refs): a part without a book name takes the one before.
            let has_book = part.chars().skip_while(|c| c.is_ascii_digit() || c.is_whitespace()).any(char::is_alphabetic);
            let full = if !has_book && !book.is_empty() { format!("{book} {part}") } else { part.to_string() };
            // The book is everything up to the first number after its name ("1 John 3:16" → "1 John").
            if let Some(alpha) = full.find(char::is_alphabetic)
                && let Some(num) = full[alpha..].find(|c: char| c.is_ascii_digit())
            {
                book = full[..alpha + num].trim().to_string();
            }
            spec["reference"] = full.clone().into();
            (format!("{full}{version}"), format!("scripture:{spec}"))
        })
        .collect()
}

#[cfg(test)]
mod split_tests {
    #[test]
    fn several_passages_become_one_item_each() {
        let src = format!("scripture:{}", serde_json::json!({"bible": "KJV", "reference": "John 3:16; Romans 5:8; 5:10; 1 John 1:9"}));
        let parts = super::split_passages("John 3:16, … (KJV)", &src);
        let names: Vec<&str> = parts.iter().map(|p| p.0.as_str()).collect();
        assert_eq!(names, ["John 3:16 (KJV)", "Romans 5:8 (KJV)", "Romans 5:10 (KJV)", "1 John 1:9 (KJV)"]);
        assert!(parts[2].1.contains("Romans 5:10"));
        assert_eq!(super::split_passages("John 3:16", "scripture:{\"reference\":\"John 3:16\"}").len(), 1);
        // Parts with only numbers take the book before, as the Bible reads them.
        let src = format!("scripture:{}", serde_json::json!({"reference": "Psalm 23; 24; John 3:16 - 18; 20"}));
        let names: Vec<String> = super::split_passages("x", &src).into_iter().map(|p| p.0).collect();
        assert_eq!(names, ["Psalm 23", "Psalm 24", "John 3:16 - 18", "John 20"]);
        // A team's passage stays whole.
        let team = format!("scripture:{}", serde_json::json!({"reference": "John 3:16; Romans 5:8", "team_scripture": {"path": "x"}}));
        assert_eq!(super::split_passages("x", &team).len(), 1);
        assert_eq!(super::split_passages("Song", "song:{}"), vec![("Song".to_string(), "song:{}".to_string())]);
    }
}

/// A scripture passage as a Church Show document.
pub fn scripture_doc(spec: &ScriptureSpec) -> anyhow::Result<churchshow::doc::Doc> {
    use churchshow::{bible, scripture};
    let b = bible::load(&spec.bible)?;
    let spans = bible::parse_refs(&b, &spec.reference)?;
    let tpl = item_template(spec.template.as_deref());
    scripture::build(&b, &spans, &spec.options, tpl.as_ref())
}

/// A song as a source: "song:" + this as JSON. It carries the words (a copy from
/// the library), so playlists and projects work without the library.
#[derive(serde::Deserialize, serde::Serialize, Clone)]
pub struct SongSpec {
    pub song: churchshow::library::Song,
    /// A presentation whose first slide sets the look.
    #[serde(default)]
    pub template: Option<String>,
    /// Lines per slide when a stanza is long (0 = 4).
    #[serde(default)]
    pub lines: usize,
    /// Only these parts of the song ("Verse 1", "Chorus"; see library::part_names), and `song` has just their
    /// words. Empty: the whole song.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<String>,
}

pub fn song_doc(spec: &SongSpec) -> anyhow::Result<churchshow::doc::Doc> {
    let tpl = item_template(spec.template.as_deref());
    churchshow::library::song_doc(&spec.song, tpl.as_ref(), if spec.lines == 0 { 4 } else { spec.lines })
}

/// Bible trivia, as a source: "trivia:" + this as JSON (Trivia Options).
#[derive(serde::Deserialize, serde::Serialize, Clone)]
pub struct TriviaSpec {
    pub bible: String,
    /// How many questions (each followed by its answer).
    pub count: usize,
    /// Which wrong choices, and the questions of an item saved before it kept its keys.
    pub seed: u64,
    /// A presentation whose first slide sets the look (instead of the theme).
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub theme: churchshow::trivia::Theme,
    /// Video style: the slides time themselves (a countdown, then the answer).
    #[serde(default = "yes")]
    pub video: bool,
    #[serde(default)]
    pub level: churchshow::trivia::Level,
    #[serde(default)]
    pub kids: bool,
    #[serde(default)]
    pub choices: bool,
    #[serde(default)]
    pub source: churchshow::trivia::Source,
    /// Seconds to think, and seconds the answer stays up (video style).
    #[serde(default = "think")]
    pub think: u32,
    #[serde(default = "show")]
    pub show: u32,
    /// A tick in the last seconds and a chime with the answer (video style).
    #[serde(default)]
    pub sound: bool,
    /// The questions picked (so they stay the same); empty: picked from `seed`.
    #[serde(default)]
    pub keys: Vec<String>,
}

fn yes() -> bool {
    true
}
fn think() -> u32 {
    8
}
fn show() -> u32 {
    4
}

impl TriviaSpec {
    /// New trivia with the usual settings for the Bible picked in Scripture.
    pub fn new(bible: &str) -> TriviaSpec {
        TriviaSpec { bible: bible.into(), count: 10, seed: new_seed(), template: None, theme: Default::default(), video: true, level: Default::default(), kids: false, choices: false, source: Default::default(), think: 8, show: 4, sound: false, keys: Vec::new() }
    }

    fn bible(&self) -> anyhow::Result<std::sync::Arc<churchshow::bible::Bible>> {
        churchshow::bible::load(&self.bible).or_else(|_| churchshow::bible::load("KJV"))
    }

    /// Picks new questions (leaving out ones used lately).
    pub fn pick(&mut self) -> anyhow::Result<()> {
        let b = self.bible()?;
        let store = crate::triviastore::read();
        let want = churchshow::trivia::Want { count: self.count, level: self.level, kids: self.kids, choices: self.choices, source: self.source, seed: self.seed, custom: &store.custom, avoid: &store.recent };
        self.keys = churchshow::trivia::pick(&b, &want).into_iter().map(|q| q.key).collect();
        Ok(())
    }

    /// The questions are in use: the next trivia leaves them out for a while.
    pub fn remember(&self) {
        crate::triviastore::used(&self.keys);
    }

    pub fn questions(&self) -> anyhow::Result<Vec<churchshow::trivia::Question>> {
        let b = self.bible()?;
        let store = crate::triviastore::read();
        let multiple = self.choices || self.kids;
        if self.keys.is_empty() {
            let want = churchshow::trivia::Want { count: self.count, level: self.level, kids: self.kids, choices: self.choices, source: self.source, seed: self.seed, custom: &store.custom, avoid: &[] };
            return Ok(churchshow::trivia::pick(&b, &want));
        }
        Ok(churchshow::trivia::rebuild(&b, &self.keys, multiple, self.seed, &store.custom))
    }
}

/// A seed for new questions or new wrong choices.
pub fn new_seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
}

pub fn trivia_doc(spec: &TriviaSpec) -> anyhow::Result<churchshow::doc::Doc> {
    let tpl = item_template(spec.template.as_deref());
    churchshow::trivia::build(&spec.questions()?, spec.theme, tpl.as_ref())
}

/// Bible verses, a song or trivia (a "scripture:", "song:" or "trivia:" source) as a presentation.
pub fn generated_doc(src: &str) -> anyhow::Result<churchshow::doc::Doc> {
    if let Some(j) = src.strip_prefix("trivia:") {
        return trivia_doc(&serde_json::from_str(j)?);
    }
    if let Some(j) = src.strip_prefix("scripture:") {
        return scripture_doc(&serde_json::from_str(j)?);
    }
    if let Some(j) = src.strip_prefix("song:") {
        return song_doc(&serde_json::from_str(j)?);
    }
    anyhow::bail!("that isn't Bible verses or a song")
}

/// The slides of a list's items (a playlist or service, or one screen's lane), each item's slides
/// tagged with its place and source; an item that can't load is left out.
fn load_entries<'a>(
    entries: impl Iterator<Item = (usize, &'a crate::oplist::Entry)>,
    service: Option<(&Arc<crate::oplist::List>, LibraryScope)>,
    held: impl Fn(usize, &crate::oplist::Entry) -> Option<Arc<PersonalDocument>>,
) -> anyhow::Result<(Vec<String>, Vec<Slide>)> {
    let (mut items, mut slides) = (Vec::new(), Vec::new());
    let scope = service.map(|(_, scope)| scope);
    for (position, e) in entries {
        anyhow::ensure!(!e.src.starts_with("op:"), "playlists can't contain playlists");
        let mut document = None;
        let item_at = std::time::Instant::now();
        let native_path = (scope == Some(LibraryScope::Personal)).then(|| e.src.strip_prefix("file:"))
            .flatten().map(Path::new).filter(|path| churchshow::doc::is_native_path(path));
        let opened = if let Some(path) = native_path {
            let loaded = if !crate::teams::can_read_file(path) {
                Err(anyhow::anyhow!("That Team Library file is unavailable."))
            } else if let Some(document) = held(position, e) {
                Ok(document)
            } else {
                PersonalDocument::load(path).map(Arc::new)
            };
            loaded.map(|snapshot| {
                let loaded = from_doc(&snapshot.doc);
                document = Some(snapshot);
                loaded
            })
        } else if scope == Some(LibraryScope::Team) && let Some(song) = e.src.strip_prefix("song:") {
            load_song(song, false)
        } else {
            load(&e.src)
        };
        crate::ui::took(&format!("  item {}", e.name), item_at);
        match opened {
            Ok((_, _, s)) => {
                let n = items.len();
                // The item's background: under each of its slides that has no picture
                // or video of its own (it stays up, and clears, like any media).
                let bg = e.extra.get("background").and_then(|v| v.as_str()).map(Path::new).filter(|p| p.is_file()).and_then(|p| media_item(p).ok()).and_then(|l| l.2.into_iter().next()).and_then(|s| s.media);
                slides.extend(s.into_iter().map(|mut s| {
                    s.item = n;
                    s.source = e.src.clone();
                    s.team_item_id = scope.and_then(|scope| scope.item_id(e)).map(str::to_string);
                    s.service_item = service.map(|(list, scope)| ServiceItem {
                        scope, position, list: list.clone(), document: document.clone(), group_background: false,
                    });
                    if s.media.is_none() && s.scene.is_some() && bg.is_some() {
                        s.media = bg.clone();
                        if let Some(x) = s.service_item.as_mut() {
                            x.group_background = true;
                        }
                        // Its own fill would hide the background.
                        if let Some(sc) = s.scene.as_mut() {
                            sc.background = None;
                        }
                    }
                    s
                }));
                items.push(e.name.clone());
            }
            Err(err) => eprintln!("warning: {}: {err}", e.name),
        }
    }
    Ok((items, slides))
}

#[cfg(feature = "native-workspace")]
pub(crate) fn lane_preview_slides(
    list: Arc<crate::oplist::List>,
    scope: LibraryScope,
    lane: &crate::oplist::Lane,
) -> anyhow::Result<Vec<Slide>> {
    let (_, mut slides) = load_entries(lane.items.iter().enumerate(), Some((&list, scope)), |_, _| None)?;
    apply_lane_template(lane, &mut slides);
    Ok(slides)
}

/// A lane's template restyles its slides: the service's lane template, else the lane's own from
/// Settings → Lanes. The tiles and the screens both use this.
fn apply_lane_template(lane: &crate::oplist::Lane, slides: &mut [Slide]) {
    let path = if lane.template.is_empty() { crate::lanelist::template(&lane.lane) } else { lane.template.clone() };
    if let Some(t) = section_template(&path) {
        for s in slides.iter_mut().filter(|s| takes_template(s)) {
            restyle(s, Some(&t), &crate::settings::ScreenLook::default(), true);
        }
    }
}

pub(crate) fn load_service(
    list: crate::oplist::List,
    scope: LibraryScope,
    lane: Option<(&str, &str)>,
) -> anyhow::Result<Loaded> {
    let list = Arc::new(list);
    let service = list.is_service().then_some((&list, scope));
    let held = |position, entry: &crate::oplist::Entry| {
        crate::team_live::held_document(&list, lane, position, entry)
    };
    if let Some((section, lane_id)) = lane {
        let lane = list.lane(section, lane_id).ok_or_else(|| anyhow::anyhow!("that lane isn't there any more"))?;
        let (items, mut slides) = load_entries(lane.items.iter().enumerate(), service, held)?;
        apply_lane_template(&lane, &mut slides);
        Ok((format!("{} · lane", list.title()), items, slides))
    } else {
        let entries = list.items.iter().enumerate().filter(|(_, entry)| !entry.is_section());
        let (items, mut slides) = load_entries(entries, service, held)?;
        if list.is_service() {
            apply_section_templates(&list, &mut slides);
        }
        Ok((list.title(), items, slides))
    }
}

/// A QR code item's link that means "this computer's Lyrics page": the address is worked out when the code is
/// drawn, so it follows the computer showing it (and a new network address) instead of the one that made it.
pub const LYRICS_LINK: &str = "church-show:lyrics";

/// A QR code that sends phones to the congregation's Lyrics page (the phone server must be running for it).
pub fn is_lyrics_qr(s: &Slide) -> bool {
    s.source.strip_prefix("qr:").and_then(|j| serde_json::from_str::<QrSpec>(j).ok()).is_some_and(|q| q.link == LYRICS_LINK)
}

/// Items that draw their own look keep it under a section's or lane's template: a QR code (its code
/// is the slide's picture), a countdown and Bible trivia.
fn takes_template(s: &Slide) -> bool {
    !["qr:", "countdown:", "trivia:"].iter().any(|p| s.source.starts_with(p))
}

/// A section's or lane's template choice that means "no template", even when Main or the lane has one in Settings.
pub const NO_TEMPLATE: &str = "none";

/// A section's or lane's template, loaded ("", "none" or a missing file: none).
/// A path saved on another computer (services and lanes sync) is looked up by its file name in this computer's
/// Templates folder.
fn section_template(path: &str) -> Option<churchshow::looks::Template> {
    let file = template_file(path)?;
    churchshow::looks::Template::load(&file).map_err(|e| eprintln!("warning: template {path}: {e}")).ok()
}

/// A section's, lane's or screen's template choice, loaded for Ready to present? (None: no template here).
pub(crate) fn load_template_choice(path: &str) -> Option<churchshow::looks::Template> {
    section_template(path)
}

/// Slides as a template restyles them on screen (QR codes, countdowns and trivia keep their look).
pub(crate) fn with_template(slides: &[Slide], t: &churchshow::looks::Template) -> Vec<Slide> {
    let mut slides = slides.to_vec();
    for s in slides.iter_mut().filter(|s| takes_template(s)) {
        restyle(s, Some(t), &crate::settings::ScreenLook::default(), true);
    }
    slides
}

/// A template choice's file on this computer: the path as saved, else the same file name in this computer's
/// Templates folder. None for "", "none" or a file that isn't here.
pub(crate) fn template_file(path: &str) -> Option<PathBuf> {
    if path.is_empty() || path == NO_TEMPLATE {
        return None;
    }
    let file = PathBuf::from(path);
    if file.exists() {
        return Some(file);
    }
    // Saved on another computer (lanes and settings sync): the same template in this one's Themes folder.
    let name = template_file_name(path)?;
    let here = crate::settings::Settings::load().library_dir().join("Themes").join(name);
    here.exists().then_some(here)
}

/// The file name at the end of a stored template path, whichever computer saved it ("C:\…\Lower Third.bcog"
/// on a Mac, "/Users/…/Lower Third.bcog" on Windows).
pub(crate) fn template_file_name(path: &str) -> Option<&str> {
    path.rsplit(['/', '\\']).next().filter(|n| !n.is_empty())
}

/// Whether a song item uses its own look: a look clip made by Edit Look… (in Service Clips), not a style.
pub(crate) fn song_has_own_look(src: &str) -> bool {
    src.strip_prefix("song:")
        .and_then(|j| serde_json::from_str::<SongSpec>(j).ok())
        .and_then(|spec| spec.template)
        .is_some_and(|t| {
            let t = Path::new(&t);
            // A team's service keeps its copy with the team's files, under a code.
            t.parent().and_then(Path::file_name).is_some_and(|d| d == churchshow::library::SERVICE_CLIPS_FOLDER)
                || (crate::teams::is_cache_path(t) && churchshow::doc::Doc::load(t).is_ok_and(|d| churchshow::library::is_service_clip(&d)))
        })
}

/// Each section's template (heading field "template") restyles the slides of its items on Main. An item
/// with its own look (item field "template", Edit Look…) uses that one instead.
fn apply_section_templates(list: &crate::oplist::List, slides: &mut [Slide]) {
    // A section without its own template takes Main's from Settings → Lanes.
    let main = crate::settings::main_template();
    let mut current = main.as_str();
    let at: Vec<&str> = list.items.iter().map(|e| {
        let own = e.extra.get("template").and_then(|v| v.as_str()).filter(|t| !t.is_empty());
        if e.is_section() {
            current = own.unwrap_or(main.as_str());
            return current;
        }
        // A song with its own look (Edit Look…) keeps it.
        if song_has_own_look(&e.src) {
            return NO_TEMPLATE;
        }
        own.filter(|t| !t.starts_with("presentation:")).unwrap_or(current)
    }).collect();
    let mut loaded: std::collections::HashMap<&str, Option<churchshow::looks::Template>> = std::collections::HashMap::new();
    for s in slides {
        let Some(path) = s.service_item.as_ref().and_then(|x| at.get(x.position).copied()).filter(|p| !p.is_empty() && takes_template(s)) else { continue };
        // A section template that isn't on this computer (removed, or set on another one) falls back to Main's.
        let main = main.as_str();
        if let Some(t) = loaded.entry(path).or_insert_with(|| section_template(path).or_else(|| (path != NO_TEMPLATE && path != main).then(|| section_template(main)).flatten())) {
            restyle(s, Some(t), &crate::settings::ScreenLook::default(), true);
        }
    }
}

/// How long a video-style trivia slide stays up (think time, or answer time).
pub fn trivia_secs(slide: &Slide) -> Option<u32> {
    Some(video_trivia(slide, "")?.secs(slide))
}

impl TriviaSpec {
    /// How long a video-style trivia slide stays: think time on a question, answer time on an answer.
    pub fn secs(&self, slide: &Slide) -> u32 {
        if slide.group == "Answer" { self.show } else { self.think }.max(1)
    }
}

/// The video-style trivia a slide belongs to, if it is one (its own source, else the deck's `deck_src`).
/// Video trivia counts as media on the live controls; slides-style trivia stays a slide.
pub fn video_trivia(slide: &Slide, deck_src: &str) -> Option<TriviaSpec> {
    let src = if slide.source.is_empty() { deck_src } else { slide.source.as_str() };
    let spec: TriviaSpec = serde_json::from_str(src.strip_prefix("trivia:")?).ok()?;
    spec.video.then_some(spec)
}

/// A QR code item, as a source: "qr:" + this as JSON. Church Show draws the code itself.
#[derive(serde::Deserialize, serde::Serialize, Clone, Debug, PartialEq)]
pub struct QrSpec {
    pub link: String,
    /// Words under the code ("Give online"); may be empty.
    #[serde(default)]
    pub caption: String,
    /// The slide's color behind the code ("#rrggbb").
    #[serde(default = "qr_background")]
    pub background: String,
}

fn qr_background() -> String {
    "#0b1b33".into()
}

/// The colors the QR code window offers for the background (name, color).
pub const QR_BACKGROUNDS: [(&str, &str); 4] = [("Navy", "#0b1b33"), ("Black", "#000000"), ("White", "#ffffff"), ("Blue", "#1d4ed8")];

impl QrSpec {
    /// The name the item has in a list: its caption, else "QR code".
    pub fn title(&self) -> String {
        let c = self.caption.trim();
        if c.is_empty() { "QR code".into() } else { format!("QR code: {c}") }
    }

    pub fn source(&self) -> String {
        format!("qr:{}", serde_json::to_string(self).unwrap_or_default())
    }

    /// Checks what was typed: a link the code can hold, and a real color.
    pub fn check(&mut self) -> anyhow::Result<()> {
        self.link = self.link.trim().to_string();
        self.caption = self.caption.trim().chars().take(80).collect();
        anyhow::ensure!(!self.link.is_empty(), "type the link the code should open");
        anyhow::ensure!(crate::qr::encode(&self.link).is_some(), "that link is too long for a code that scans from across a room (most 200 characters)");
        anyhow::ensure!(churchshow::edit::parse_hex(&self.background).is_some(), "pick one of the background colors");
        Ok(())
    }
}

/// Where a code's picture is kept (the same link makes the same file).
fn qr_picture(link: &str) -> anyhow::Result<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(link.as_bytes());
    let name = churchshow::library::hex(&digest[..8]);
    // In the temporary folder: a picture of a code is made again whenever it is missing.
    let path = std::env::temp_dir().join("church-show-qr-codes").join(format!("{name}.png"));
    if path.is_file() {
        return Ok(path);
    }
    let modules = crate::qr::encode(link).ok_or_else(|| anyhow::anyhow!("that link is too long for a QR code"))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    // Dark on white with the four-module quiet zone the standard asks for, so it scans on any slide color.
    let (n, scale, quiet) = (modules.len() as u32, 12u32, 4u32);
    let side = (n + 2 * quiet) * scale;
    let mut img = image::GrayImage::from_pixel(side, side, image::Luma([255]));
    for (y, row) in modules.iter().enumerate() {
        for (x, _) in row.iter().enumerate().filter(|(_, dark)| **dark) {
            for dy in 0..scale {
                for dx in 0..scale {
                    img.put_pixel((x as u32 + quiet) * scale + dx, (y as u32 + quiet) * scale + dy, image::Luma([0]));
                }
            }
        }
    }
    // A temporary file of this writer's own (two screens can make the same code at once).
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}-{n}.png.tmp", std::process::id()));
    let saved = img.save_with_format(&tmp, image::ImageFormat::Png).map_err(anyhow::Error::from).and_then(|_| Ok(std::fs::rename(&tmp, &path)?));
    if let Err(e) = saved {
        let _ = std::fs::remove_file(&tmp);
        // Another writer finished the same picture first (on Windows the rename can fail while it is open).
        if !path.is_file() {
            return Err(e);
        }
    }
    Ok(path)
}

/// A QR code item as a one-slide presentation: the code, its caption under it, on a colored background.
pub fn qr_doc(spec: &QrSpec) -> anyhow::Result<churchshow::doc::Doc> {
    use churchshow::doc::{Doc, Fill, Para, Run, Slide as DocSlide, Style, TBox};
    let mut spec = spec.clone();
    spec.check()?;
    let link = if spec.link == LYRICS_LINK { crate::remote::lyrics_url() } else { spec.link.clone() };
    let picture = qr_picture(&link)?;
    let mut doc = Doc::new(&spec.title());
    let mut slide = DocSlide::blank(doc.size);
    slide.background = Some(Fill::Color { color: spec.background.clone() });
    let id = slide.id.clone();
    doc.slides.push(slide);
    let (sw, sh) = (doc.size.w, doc.size.h);
    let has_caption = !spec.caption.is_empty();
    let side = if has_caption { sh * 0.62 } else { sh * 0.78 };
    let at = doc.add_picture(&id, &picture)?;
    let top = if has_caption { sh * 0.07 } else { (sh - side) / 2.0 };
    {
        let b = &mut doc.slides[0].boxes[at];
        (b.x, b.y, b.w, b.h) = (((sw - side) / 2.0).round(), top.round(), side.round(), side.round());
    }
    if has_caption {
        // White words on a dark background, dark words on a light one.
        let dark = churchshow::edit::parse_hex(&spec.background).is_none_or(|c| 0.299 * c.0 + 0.587 * c.1 + 0.114 * c.2 < 0.55);
        let style = Style { size: 84.0, bold: true, color: if dark { "#ffffff".into() } else { "#0b1b33".into() }, ..Style::default() };
        let mut cap = TBox::new("Caption", sw * 0.08, sh * 0.74, sw * 0.84, sh * 0.2, style.clone(), "center");
        cap.fit = "shrink".into();
        cap.paragraphs = vec![Para { align: "center".into(), runs: vec![Run { text: spec.caption.clone(), style }] }];
        doc.slides[0].boxes.push(cap);
    }
    Ok(doc)
}

fn load_song(json: &str, personal: bool) -> anyhow::Result<Loaded> {
    let mut spec: SongSpec = serde_json::from_str(json)?;
    if personal && let Some(now) = churchshow::library::Library::open_default().ok()
        .and_then(|library| library.song(&spec.song.id).ok().flatten())
    {
        // Only some parts of it: their words as the library has them now (as they were kept, if they're gone).
        if spec.parts.is_empty() {
            spec.song = now;
        } else if let Some(cut) = churchshow::library::only_parts(&now, &spec.parts) {
            spec.song = cut;
        }
    }
    spec.song.order = spec.song.order.chars().take(2000).collect();
    Ok(from_doc(&song_doc(&spec)?))
}

/// A path-backed source can refer to a copy inside the signed-in team's cache.
pub(crate) fn source_path(src: &str) -> Option<PathBuf> {
    if let Some(path) = src.strip_prefix("file:").or_else(|| src.strip_prefix("media:")) {
        return Some(PathBuf::from(path));
    }
    let data: serde_json::Value = serde_json::from_str(src.strip_prefix("scripture:")?).ok()?;
    data["team_scripture"]["path"].as_str().map(PathBuf::from)
}

/// Loads a source string (see module docs).
pub fn load(src: &str) -> anyhow::Result<Loaded> {
    if let Some(f) = src.strip_prefix("file:") {
        return load_file(Path::new(f));
    }
    if let Some(j) = src.strip_prefix("scripture:") {
        let data: serde_json::Value = serde_json::from_str(j)?;
        if let Some(snapshot) = data["team_scripture"]["path"].as_str() {
            return load_file(Path::new(snapshot));
        }
        let spec: ScriptureSpec = serde_json::from_value(data)?;
        return Ok(from_doc(&scripture_doc(&spec)?));
    }
    if let Some(j) = src.strip_prefix("song:") {
        return load_song(j, true);
    }
    if let Some(j) = src.strip_prefix("trivia:") {
        let spec: TriviaSpec = serde_json::from_str(j)?;
        return Ok(from_doc(&trivia_doc(&spec)?));
    }
    if let Some(p) = src.strip_prefix("media:") {
        if churchshow::pdfpages::is_pdf(Path::new(p)) {
            return pdf_item(Path::new(p));
        }
        return media_item(Path::new(p));
    }
    if let Some(spec) = src.strip_prefix("lane:") {
        // "lane:<service id>#<section key>@<lane id>": one lane's own items in a section.
        let (id, rest) = spec.split_once('#').ok_or_else(|| anyhow::anyhow!("not a lane: {src:?}"))?;
        let (key, screen) = rest.split_once('@').ok_or_else(|| anyhow::anyhow!("not a lane: {src:?}"))?;
        let (list, scope) = crate::oplist::find_playback_scoped(id).ok_or_else(|| anyhow::anyhow!("no service {id:?}"))?;
        return load_service(list, scope, Some((key, screen)));
    }
    if let Some(j) = src.strip_prefix("qr:") {
        let spec: QrSpec = serde_json::from_str(j)?;
        return Ok(from_doc(&qr_doc(&spec)?));
    }
    if src.starts_with("countdown:") {
        // A big clock counting to the service's start; the screen draws it (see channel.rs).
        let slide = Slide { group: "Countdown".into(), text: "Countdown to the start".into(), notes: String::new(), uuid: String::new(), group_color: None, scene: Some(scene::Scene::blank()), media: None, item: 0, transition: None, effect: None, source: src.to_string(), team_item_id: None, service_item: None };
        return Ok(("Countdown".into(), vec!["Countdown".into()], vec![slide]));
    }
    if let Some(name) = src.strip_prefix("op:") {
        let (list, scope) = crate::oplist::find_playback_scoped(name).ok_or_else(|| anyhow::anyhow!("no playlist named {name:?}"))?;
        return load_service(list, scope, None);
    }
    anyhow::bail!("unknown source {src:?}")
}

/// Removes slide background colors (Settings → Ignore background colors).
pub fn strip_backgrounds(slides: &mut [Slide]) {
    for s in slides {
        if let Some(sc) = &mut s.scene {
            sc.background = None;
        }
    }
}

/// Starts downloading any cloud-only media these slides use.
pub fn download_cloud_media(slides: &[Slide]) {
    let mut seen = std::collections::HashSet::new();
    for path in slides.iter().filter_map(|s| s.media.as_ref()?.path.clone()) {
        if seen.insert(path.clone()) && churchshow::media::is_online_only(&path) {
            churchshow::media::download_in_background(path);
        }
    }
}

/// Applies a screen's look to slides: template restyle (a live stream screen's), then layer switches.
/// QR codes, countdowns and trivia keep their own look.
pub fn apply_look(slides: &mut [Slide], look: &crate::settings::ScreenLook) {
    let tpl = load_template(look);
    for s in slides.iter_mut() {
        restyle(s, tpl.as_ref().filter(|_| takes_template(s)), look, false);
    }
}

/// The look a screen draws `src` in. A lane playing its own items with a template of its own keeps
/// that template, so the screen's live stream template is left out; the layer switches still apply.
pub fn look_for_deck(src: &str, look: &crate::settings::ScreenLook) -> crate::settings::ScreenLook {
    let mut look = look.clone();
    if look.template.is_some() && lane_has_template(src) {
        look.template = None;
    }
    look
}

fn lane_has_template(src: &str) -> bool {
    let Some((id, rest)) = src.strip_prefix("lane:").and_then(|spec| spec.split_once('#')) else { return false };
    let Some((key, lane_id)) = rest.split_once('@') else { return false };
    let Some(lane) = crate::oplist::find_playback_scoped(id).and_then(|(list, _)| list.lane(key, lane_id)) else { return false };
    let path = if lane.template.is_empty() { crate::lanelist::template(&lane.lane) } else { lane.template.clone() };
    !path.is_empty() && path != NO_TEMPLATE
}

fn load_template(look: &crate::settings::ScreenLook) -> Option<churchshow::looks::Template> {
    look.template.as_deref().filter(|t| !t.is_empty()).and_then(|t| match churchshow::looks::Template::load(Path::new(t)) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("warning: screen template {t}: {e}");
            None
        }
    })
}

/// `added`: boxes added in Edit stay (a section's, lane's or Main's template), or only the item's words show (a screen's).
fn restyle(s: &mut Slide, tpl: Option<&churchshow::looks::Template>, look: &crate::settings::ScreenLook, added: bool) {
    use churchshow::scene::Paint;
    {
        if !look.media {
            s.media = s.media.take().filter(|m| m.kind == churchshow::media::MediaKind::Audio);
        }
        let Some(sc) = &mut s.scene else { return };
        if let Some(t) = &tpl {
            *sc = if added { t.apply_keeping_added(sc) } else { t.apply(sc) };
            // A picture or video behind the slide stays visible: the template's own fill would hide it.
            if s.media.as_ref().is_some_and(|m| m.kind != churchshow::media::MediaKind::Audio) {
                sc.background = None;
            }
        }
        if !look.backgrounds {
            sc.background = None;
            for b in &mut sc.boxes {
                b.fill = None;
            }
        }
        if !look.media {
            if matches!(sc.background, Some(Paint::Image { .. })) {
                sc.background = None;
            }
            for b in &mut sc.boxes {
                if matches!(b.fill, Some(Paint::Image { .. })) {
                    b.fill = None;
                }
            }
        }
        if !look.text {
            for b in &mut sc.boxes {
                b.paragraphs.clear();
            }
        }
    }
}

/// A single picture, video or audio file as a one-cue deck (playlist item).
fn media_item(path: &Path) -> anyhow::Result<Loaded> {
    anyhow::ensure!(crate::teams::can_read_file(path), "This team media is no longer available.");
    let kind = churchshow::media::MediaKind::of_path(path).ok_or_else(|| anyhow::anyhow!("not a media file: {}", path.display()))?;
    anyhow::ensure!(path.exists(), "file not found: {}", path.display());
    let name = Path::new(&crate::teams::media_name(path)).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    Ok((name.clone(), vec![name.clone()], vec![media_slide(path, kind, name)]))
}

/// A PDF as one item: each page is a picture slide.
fn pdf_item(path: &Path) -> anyhow::Result<Loaded> {
    anyhow::ensure!(crate::teams::can_read_file(path), "This team media is no longer available.");
    anyhow::ensure!(path.exists(), "file not found: {}", path.display());
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let slides = pdf_pages(path)?.iter().enumerate().map(|(i, page)| media_slide(page, churchshow::media::MediaKind::Image, format!("Page {}", i + 1))).collect();
    Ok((name.clone(), vec![name], slides))
}

/// A PDF's pages as PNG pictures, drawn the first time and kept in "PDF Pages" in the app
/// folder, under a key from the file's path, size and date (a changed PDF is drawn again).
pub fn pdf_pages(path: &Path) -> anyhow::Result<Vec<PathBuf>> {
    pdf_pages_in(&churchshow::platform::app_dir().join("PDF Pages"), path)
}

fn pdf_pages_in(cache: &Path, path: &Path) -> anyhow::Result<Vec<PathBuf>> {
    use sha2::{Digest, Sha256};
    static DRAWING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    // Named after the PDF: the live pane shows a picture's file name.
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let meta = fs::metadata(path).map_err(|_| anyhow::anyhow!("Couldn't find the PDF “{stem}”. It may have been moved or deleted. Add it to Media again."))?;
    let stamp = format!("{}|{}|{:?}", path.display(), meta.len(), meta.modified().ok());
    let key = churchshow::library::hex(&Sha256::digest(stamp.as_bytes())[..12]);
    let dir = cache.join(key);
    let page = |i: usize| dir.join(format!("{stem} page {}.png", i + 1));
    let drawn = |count: &Path| -> Option<Vec<PathBuf>> {
        let n: usize = fs::read_to_string(count).ok()?.trim().parse().ok()?;
        let pages: Vec<PathBuf> = (0..n).map(page).collect();
        pages.iter().all(|p| p.exists()).then_some(pages)
    };
    let count = dir.join("pages.txt");
    if let Some(pages) = drawn(&count) {
        return Ok(pages);
    }
    let _one_at_a_time = DRAWING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(pages) = drawn(&count) {
        return Ok(pages);
    }
    // Start clean: a half-drawn earlier try leaves nothing behind.
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)?;
    let n = churchshow::pdfpages::render(path, &page)?;
    anyhow::ensure!(n > 0, "The PDF “{stem}” has no pages.");
    fs::write(&count, n.to_string())?;
    Ok((0..n).map(page).collect())
}

/// The own name of slide `i`, when it is a picture or video by itself in a group with others: without it every one of
/// them has the group's name. None for any other slide, and for a team file whose name isn't known here.
pub fn own_name(slides: &[Slide], i: usize) -> Option<String> {
    let slide = slides.get(i)?;
    let path = slide.media.as_ref().filter(|m| m.kind != churchshow::media::MediaKind::Audio)?.path.as_deref()?;
    // (A PDF's pages have no slide of their own: they keep the PDF's name.)
    let alone = |j: Option<usize>| j.and_then(|j| slides.get(j)).is_none_or(|s| s.item != slide.item);
    if slide.scene.is_none() || !slide.text.trim().is_empty() || (alone(i.checked_sub(1)) && alone(Some(i + 1))) {
        return None;
    }
    crate::teams::known_name(path).and_then(|name| Some(Path::new(&name).file_stem()?.to_string_lossy().into_owned()))
}

/// A slide that is only a picture, video or audio file.
fn media_slide(path: &Path, kind: churchshow::media::MediaKind, name: String) -> Slide {
    Slide {
        group: name,
        text: String::new(),
        notes: String::new(),
        uuid: String::new(),
        group_color: None,
        // No slide: the media plays under whatever slide is up (like a media cue).
        scene: None,
        media: Some(MediaRef {
            path: Some(path.to_path_buf()),
            original: path.display().to_string(),
            kind,
            scale: Default::default(),
            end: Default::default(),
            poster_time: 0.0,
            transition: None,
        }),
        item: 0,
        transition: None,
        effect: None,
        source: String::new(),
        team_item_id: None,
        service_item: None,
    }
}

#[cfg(test)]
mod name_tests {
    use super::*;

    #[test]
    fn a_picture_or_video_in_a_group_has_its_own_name() {
        let slide = |item, name: &str, words: &str| Slide {
            item,
            text: words.into(),
            scene: Some(churchshow::scene::Scene::blank()),
            ..media_slide(Path::new(name), churchshow::media::MediaKind::Video, "Welcome".into())
        };
        let page = |name| Slide { item: 3, ..media_slide(Path::new(name), churchshow::media::MediaKind::Image, "Page".into()) };
        let deck = [slide(0, "/Welcome.mp4", ""), slide(0, "/Child care.mp4", ""), slide(0, "/blue.png", "Words"), slide(1, "/Alone.mp4", ""), page("/a.png"), page("/b.png")];
        let names: Vec<_> = (0..deck.len()).map(|i| own_name(&deck, i)).collect();
        assert_eq!(names, [Some("Welcome".into()), Some("Child care".into()), None, None, None, None]);
    }
}

#[cfg(test)]
mod lane_item_tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pdf_is_one_item_with_a_picture_slide_per_page_drawn_once() {
        let root = std::env::temp_dir().join(churchshow::doc::new_id());
        fs::create_dir_all(&root).unwrap();
        let pdf = root.join("Notes.pdf");
        fs::write(&pdf, one_page_pdf()).unwrap();
        let cache = root.join("cache");
        let pages = pdf_pages_in(&cache, &pdf).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(pages[0].file_name().unwrap(), "Notes page 1.png");
        let drawn = fs::metadata(&pages[0]).unwrap().modified().unwrap();
        // The second time, the same pictures are used.
        assert_eq!(pdf_pages_in(&cache, &pdf).unwrap(), pages);
        assert_eq!(fs::metadata(&pages[0]).unwrap().modified().unwrap(), drawn);
        // A changed PDF is drawn again, into a new folder.
        let mut bytes = one_page_pdf();
        bytes.extend_from_slice(b"\n");
        fs::write(&pdf, bytes).unwrap();
        let again = pdf_pages_in(&cache, &pdf).unwrap();
        assert_ne!(again[0].parent(), pages[0].parent());
        assert!(pdf_pages_in(&cache, &root.join("Gone.pdf")).unwrap_err().to_string().contains("Gone"));
        let _ = fs::remove_dir_all(root);
    }

    /// The one-page PDF the library's own tests use (200 × 100 points).
    fn one_page_pdf() -> Vec<u8> {
        let mut pdf = String::from("%PDF-1.4\n");
        let mut xref = Vec::new();
        let content = "1 0 0 rg 0 50 200 50 re f\n";
        for (index, object) in [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".into(),
            format!("<< /Length {} >>\nstream\n{content}endstream", content.len()),
        ]
        .into_iter()
        .enumerate()
        {
            xref.push(pdf.len());
            pdf += &format!("{} 0 obj\n{object}\nendobj\n", index + 1);
        }
        let start = pdf.len();
        pdf += "xref\n0 5\n0000000000 65535 f \n";
        for offset in xref {
            pdf += &format!("{offset:010} 00000 n \n");
        }
        pdf += &format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n");
        pdf.into_bytes()
    }

    #[test]
    fn a_template_saved_on_another_computer_is_found_by_name() {
        assert_eq!(template_file_name(r"C:\Users\Admin\Documents\Church Show Library\Themes\Lower Third 2.bcog"), Some("Lower Third 2.bcog"));
        assert_eq!(template_file_name("/Users/x/Documents/Church Show Library/Themes/Lower Third.bcog"), Some("Lower Third.bcog"));
        assert_eq!(template_file_name("Plain.bcog"), Some("Plain.bcog"));
        assert_eq!(template_file_name("/Themes/"), None);
    }

    #[test]
    fn a_live_stream_template_restyles_words_but_not_qr_codes() {
        let dir = std::env::temp_dir().join(format!("cs-stream-template-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let theme = |name: &str| churchshow::themes::builtin().into_iter().find(|t| t.name == name).unwrap();
        let path = dir.join("Lower Third.bcog");
        theme("Lower Third").write_to(&path).unwrap();
        let (_, _, words) = from_doc(&theme("Classic"));
        let mut qr = words.clone();
        qr[0].source = "qr:{}".into();
        let look = crate::settings::ScreenLook { template: Some(path.display().to_string()), ..Default::default() };
        let (mut restyled, mut kept) = (words.clone(), qr.clone());
        apply_look(&mut restyled, &look);
        apply_look(&mut kept, &look);
        let scene = |s: &[Slide]| format!("{:?}", s[0].scene);
        assert_ne!(scene(&restyled), scene(&words), "words take the lower third");
        assert_eq!(scene(&kept), scene(&qr), "a QR code keeps its own look");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_qr_code_item_is_one_slide_with_the_code_and_its_caption() {
        let spec = QrSpec { link: "https://example.org/give".into(), caption: "Give online".into(), background: "#0b1b33".into() };
        let (title, items, slides) = load(&spec.source()).unwrap();
        assert_eq!(title, "QR code: Give online");
        assert_eq!((items.len(), slides.len()), (1, 1));
        assert_eq!(slides[0].text, "Give online");
        let scene = slides[0].scene.as_ref().unwrap();
        assert_eq!(scene.boxes.len(), 2, "the code and the caption");
        // Without a caption it is the code alone.
        let bare = QrSpec { caption: String::new(), ..spec.clone() };
        assert_eq!(load(&bare.source()).unwrap().2[0].scene.as_ref().unwrap().boxes.len(), 1);
    }

    #[test]
    fn a_qr_code_needs_a_link_it_can_hold_and_a_real_color() {
        let mut ok = QrSpec { link: " https://example.org ".into(), caption: String::new(), background: "#000000".into() };
        assert!(ok.check().is_ok());
        assert_eq!(ok.link, "https://example.org");
        assert!(QrSpec { link: String::new(), ..ok.clone() }.check().is_err());
        assert!(QrSpec { link: "x".repeat(400), ..ok.clone() }.check().is_err());
        assert!(QrSpec { background: "navy".into(), ..ok.clone() }.check().is_err());
    }

    #[test]
    fn a_countdown_item_is_one_slide_the_screen_draws_itself() {
        let (_, items, slides) = load("countdown:").unwrap();
        assert_eq!((items.len(), slides.len()), (1, 1));
        assert!(slides[0].source.starts_with("countdown:"));
    }
}
