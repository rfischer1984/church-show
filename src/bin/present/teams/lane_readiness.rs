//! Read-only confirmation of the saved section lanes. It never changes playback.
use crate::{
    librarysync::{self, Presentations},
    oplist::{self, Entry, Lane, LaneMode, List, Section},
    settings::Settings,
    sync_client::Client,
};
use churchshow::{doc::Doc, library::Library};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, path::Path};

#[derive(Deserialize)]
pub(super) struct Check {
    revision: Revision,
    list: List,
    presentations: HashMap<String, i64>,
    epoch: String,
    space: Option<String>,
}

#[derive(Deserialize)]
struct Revision {
    team: Option<String>,
    service: String,
    revision: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Ready, Waiting, Paused, MissingMedia, Unmatched, Disconnected, VersionDiffers, PendingApply,
}

#[derive(Serialize)]
pub(super) struct Report {
    section: usize,
    screen: String,
    status: Status,
    item: Option<usize>,
}

/// Ready to present? for the web: this computer's own check of the service, when its copy is the revision the
/// web asked about. Otherwise why not, with the lane check's meanings ("waiting", "paused", "version_differs",
/// "pending_apply").
pub(super) fn readiness(expected: &Check) -> Value {
    let revision = &expected.revision;
    if churchshow::bible::project_workspace().is_some() {
        return crate::readiness::web_not_checked("paused");
    }
    let same = match &revision.team {
        Some(team) => {
            let epoch_matches = super::STORE.get().and_then(|store| {
                store.view_workspace(|_, workspace| workspace.scope.epoch == expected.epoch)
            }).unwrap_or(false);
            let local = super::service_info(&revision.service).filter(|info| info.team_id == *team).and_then(|info| info.revision);
            match local {
                Some(local) if epoch_matches && local == revision.revision => Ok(()),
                Some(local) if epoch_matches && local > revision.revision => Err("version_differs"),
                _ => Err("waiting"),
            }
        }
        // Personal services have no revision here: the copy on this computer is the one checked (as for lanes).
        None => match oplist::read_personal_checked() {
            Ok(lists) if lists.iter().any(|list| list.id == revision.service) => Ok(()),
            _ => Err("waiting"),
        },
    };
    let same = same.and_then(|()| {
        if crate::team_live::pending_screens(&revision.service).is_empty() { Ok(()) } else { Err("pending_apply") }
    });
    match same.map(|()| crate::readiness::run(&format!("op:{}", revision.service))) {
        Ok(Some(report)) => crate::readiness::web_report(&report),
        Ok(None) => crate::readiness::web_not_checked("waiting"),
        Err(status) => crate::readiness::web_not_checked(status),
    }
}

pub(super) fn check(
    expected: Check, client: &Client, settings: &Settings, physical: &[(u32, u32)],
    hashes: &Presentations,
) -> Vec<Report> {
    let paused = churchshow::bible::project_workspace().is_some();
    let revision = &expected.revision;
    let (local, synced) = if paused {
        (None, false)
    } else if let Some(team) = &revision.team {
        let info = super::service_info(&revision.service).filter(|info| {
            info.team_id == *team && info.revision == Some(revision.revision)
        });
        let epoch_matches = super::STORE.get().and_then(|store| {
            store.view_workspace(|_, workspace| workspace.scope.epoch == expected.epoch)
        }).unwrap_or(false);
        let list = info.as_ref().and_then(|_| super::lists().into_iter().find(|list| list.id == revision.service));
        (list, epoch_matches)
    } else {
        (oplist::read_personal_checked().ok().and_then(|lists| {
            lists.into_iter().find(|list| list.id == revision.service)
        }), true)
    };
    let library = Library::open_default().ok();
    let native_revisions = library.as_ref().and_then(|library| {
        let key = format!("sync:{}:{}", client.server, expected.space.as_deref()?);
        let scope = library.pref(&key).ok().flatten()?;
        (scope["epoch"] == expected.epoch).then(|| library.sync_state("presentation").ok()).flatten()
    }).unwrap_or_default();
    let verifier = Verify { expected: &expected.presentations, native: &native_revisions, library: library.as_ref(), hashes };
    // This computer's screens besides the main one, each with the lane it is in (none: it shows Main).
    let screens: Vec<oplist::Screen> = settings.screens_here().into_iter().skip(1).collect();
    let pending = crate::team_live::pending_screens(&revision.service);
    let wanted = expected.list.sections();
    let current = local.as_ref().map(List::sections).unwrap_or_default();
    let mut reports = Vec::new();
    for (index, section) in wanted.iter().enumerate() {
        let fallback = if paused { Status::Paused } else { Status::Waiting };
        let local_section = current.get(index).filter(|current| {
            current.id == section.id || (revision.team.is_some() && current.name == section.name)
        });
        let main = match (local.as_ref(), local_section) {
            (Some(list), Some(current)) if synced => verifier.main(&expected.list, section, list, current),
            (Some(_), None) if synced => (Status::VersionDiffers, None),
            _ => (fallback, None),
        };
        let main_disconnected = !settings.main_window && settings.output_screen.map_or(physical.is_empty(), |index| index >= physical.len());
        let main_status = if paused { Status::Paused } else if main_disconnected { Status::Disconnected }
            else if pending.iter().any(|id| id == "main") { Status::PendingApply } else { main.0 };
        reports.push(Report { section: index, screen: "main".into(), status: main_status, item: main.1 });
        for screen in &screens {
            let saved_lane = oplist::effective_lane(&wanted, index, &screen.lane).map(|(_, lane)| lane);
            let local_lane = synced.then(|| oplist::effective_lane(&current, index, &screen.lane))
                .flatten().map(|(_, lane)| lane);
            let output = settings.outputs.iter().find(|output| output.id == screen.id).expect("screen from settings");
            let (status, item) = if paused {
                (Status::Paused, None)
            } else if !output.enabled || (output.kind == "ndi" && crate::ndi::status().is_err())
                || (output.kind != "ndi" && output.display.is_some_and(|n| n >= physical.len())) {
                (Status::Disconnected, None)
            } else if !screen.lane.is_empty() && pending.contains(&screen.lane) {
                (Status::PendingApply, None)
            } else if local_section.is_none() || !synced {
                (if synced && local.is_some() { Status::VersionDiffers } else { Status::Waiting }, None)
            } else {
                verifier.lane(saved_lane, local_lane, (main_status, main.1))
            };
            reports.push(Report { section: index, screen: screen.id.clone(), status, item });
        }
        // A lane with no screen in it on this computer (by its lane id, which never looks like a screen id).
        for lane in &section.lanes {
            let key = lane.lane.clone();
            if !screens.iter().any(|s| s.lane == key) && settings.screens_here().first().is_none_or(|m| m.lane != key)
                && !reports.iter().any(|r| r.section == index && r.screen == key) {
                reports.push(Report { section: index, screen: key, status: if paused { Status::Paused } else { Status::Unmatched }, item: None });
            }
        }
    }
    reports
}

struct Verify<'a> {
    expected: &'a HashMap<String, i64>,
    native: &'a HashMap<String, (i64, String)>,
    library: Option<&'a Library>,
    hashes: &'a Presentations,
}

impl Verify<'_> {
    fn main(&self, saved: &List, section: &Section, local: &List, current: &Section) -> (Status, Option<usize>) {
        // The web knows that older timed Pre-Service and Post-Service headings use Loop.
        let kind = |section: &Section, list: &List| {
            if section.kind == oplist::SectionKind::Other
                && matches!(section.name.to_ascii_lowercase().as_str(), "pre-service" | "post-service")
                && section.at.is_some_and(|i| list.items[i].extra.contains_key("every")) {
                oplist::SectionKind::Loop
            } else { section.kind }
        };
        if kind(section, saved) != kind(current, local) || section.every != current.every
            || section.countdown != current.countdown || section.opts != current.opts
            || saved.time != local.time || saved.date != local.date {
            return (Status::VersionDiffers, None);
        }
        self.entries(&saved.items[section.items.clone()], &local.items[current.items.clone()])
    }

    fn lane(&self, saved: Option<&Lane>, local: Option<&Lane>, main: (Status, Option<usize>)) -> (Status, Option<usize>) {
        match (saved, local) {
            (None, None) => main,
            (Some(saved), Some(local)) => {
                let config = |l: &Lane| (l.mode, l.keep, l.every, l.shuffle, l.videos_timed, l.at_end, l.countdown, l.countdown_at);
                if config(saved) != config(local) { return (Status::VersionDiffers, None); }
                match saved.mode {
                    LaneMode::Main => main,
                    LaneMode::Blank => (Status::Ready, None),
                    LaneMode::Items if saved.items.is_empty() && local.items.is_empty() => main,
                    LaneMode::Items => self.entries(&saved.items, &local.items),
                }
            }
            _ => (Status::VersionDiffers, None),
        }
    }

    fn entries(&self, expected: &[Entry], local: &[Entry]) -> (Status, Option<usize>) {
        if expected.len() != local.len() { return (Status::VersionDiffers, None); }
        for (i, (wanted, got)) in expected.iter().zip(local).enumerate() {
            if let Err(status) = self.entry(wanted, got) { return (status, Some(i)); }
        }
        (Status::Ready, None)
    }

    fn entry(&self, wanted: &Entry, got: &Entry) -> Result<(), Status> {
        if wanted.name != got.name || wanted.screens != got.screens
            || wanted.loop_secs() != got.loop_secs() || wanted.loop_skip() != got.loop_skip()
            || wanted.no_stage() != got.no_stage() {
            return Err(Status::VersionDiffers);
        }
        let source = if wanted.src.starts_with("file:blob:") { &wanted.src }
            else { wanted.extra.get(librarysync::LANE_SYNC_SOURCE).and_then(Value::as_str)
                .filter(|s| s.starts_with("blob:") || s.starts_with("presentation:")).unwrap_or(&wanted.src) };
        self.source(source, &got.src)?;
        let background = |entry: &Entry| entry.extra.get("background").and_then(Value::as_str).map(str::to_owned);
        match (background(wanted), background(got)) {
            (Some(expected), Some(local)) => self.source(&expected, &local),
            (Some(_), None) => Err(Status::MissingMedia),
            (None, Some(_)) => Err(Status::VersionDiffers),
            (None, None) => Ok(()),
        }
    }

    fn source(&self, expected: &str, got: &str) -> Result<(), Status> {
        let blob = expected.strip_prefix("media:blob:").or_else(|| expected.strip_prefix("blob:"));
        if let Some(hash) = blob {
            let path = got.strip_prefix("media:").unwrap_or(got);
            let actual = self.hashes.sha(Path::new(path)).ok_or(Status::MissingMedia)?;
            return (actual == hash).then_some(()).ok_or(Status::VersionDiffers);
        }
        if let Some(id) = expected.strip_prefix("presentation:") {
            let path = got.strip_prefix("file:").ok_or(Status::MissingMedia)?;
            let doc = self.read_doc(path)?;
            let revision = self.expected.get(id).ok_or(Status::Waiting)?;
            let (saved, wire_hash) = self.native.get(id).ok_or(Status::Waiting)?;
            let actual = self.hashes.readiness_hash(&doc).map_err(|_| Status::MissingMedia)?;
            return (doc.id == id && saved == revision && actual == *wire_hash)
                .then_some(()).ok_or(Status::VersionDiffers);
        }
        if let Some(hash) = expected.strip_prefix("file:blob:") {
            let path = got.strip_prefix("file:").ok_or(Status::MissingMedia)?;
            let doc = self.read_doc(path)?;
            let file = Path::new(path);
            let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
            let json = serde_json::to_value(&doc).map_err(|_| Status::VersionDiffers)?;
            if let Some(lib) = self.library
                && librarysync::planner_clips::is_local(lib, file) {
                let baseline = std::fs::read_to_string(file.with_extension("baseline")).ok();
                if stem != hash || baseline.as_deref() != Some(librarysync::hash(&json).as_str()) {
                    return Err(Status::VersionDiffers);
                }
                let raw = self.hashes.have(lib, hash).ok().flatten().ok_or(Status::MissingMedia)?;
                if self.hashes.sha(&raw).as_deref() != Some(hash) { return Err(Status::VersionDiffers); }
                let mut portable = Doc::load(&raw).map_err(|_| Status::MissingMedia)?;
                let mut local = doc;
                let mut expected = Vec::new();
                portable.try_map_media_paths(|path| {
                    expected.push(path.strip_prefix("blob:").unwrap_or_default().to_owned());
                    Ok(())
                }).map_err(|_| Status::MissingMedia)?;
                let mut media = Vec::new();
                local.try_map_media_paths(|path| {
                    media.push(self.hashes.sha(Path::new(path)).unwrap_or_default());
                    Ok(())
                }).map_err(|_| Status::MissingMedia)?;
                return (expected == media).then_some(()).ok_or(Status::VersionDiffers);
            }
            let actual = super::assets::sha(&serde_json::to_vec(&doc).map_err(|_| Status::VersionDiffers)?);
            if stem != format!("{hash}-{actual}") { return Err(Status::VersionDiffers); }
            let mut doc = doc;
            doc.try_map_media_paths(|media| {
                let path = Path::new(media);
                let expected = path.file_stem().and_then(|stem| stem.to_str());
                anyhow::ensure!(expected.is_some() && expected == self.hashes.sha(path).as_deref(), "Team media has changed");
                Ok(())
            }).map_err(|_| Status::VersionDiffers)?;
            return Ok(());
        }
        if ["song:", "scripture:", "trivia:", "qr:", "countdown:"].iter()
            .any(|prefix| expected.starts_with(prefix)) {
            // JSON field order is irrelevant for embedded items.
            let decode = |s: &str| s.split_once(':').and_then(|(_, data)| serde_json::from_str::<Value>(data).ok());
            return (expected == got || (expected.split_once(':').map(|x| x.0) == got.split_once(':').map(|x| x.0)
                && decode(expected).is_some() && decode(expected) == decode(got)))
                .then_some(()).ok_or(Status::VersionDiffers);
        }
        Err(Status::MissingMedia)
    }

    fn read_doc(&self, path: &str) -> Result<Doc, Status> {
        let mut doc = Doc::load(Path::new(path)).map_err(|_| Status::MissingMedia)?;
        doc.try_map_media_paths(|media| {
            anyhow::ensure!(self.hashes.sha(Path::new(media)).is_some(), "Missing presentation media");
            Ok(())
        }).map_err(|_| Status::MissingMedia)?;
        Ok(doc)
    }
}
