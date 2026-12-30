//! Desktop Team Libraries. Their projections and pending saves share a workspace
//! scoped to the signed-in SuiteSpot account, separate from personal library sync.

mod assets;
mod cache;
mod lane_readiness;
mod planner;
mod rebase;
mod templates;
#[cfg(test)]
mod tests;
mod wire;
mod worker;

pub use assets::ITEM_ID;
pub use templates::{
    Directory as TemplateDirectory, Draft as TemplateDraft, Section as TemplateSection, Template,
    Weekly as TemplateWeekly,
};
pub use wire::{Command, Comment, Comments, Member, Permission, Reply, Team};

use crate::{account::Account, oplist::List, sync_client::Client, syncserver::ServerName};
use anyhow::{Context, Result, ensure};
use cache::Workspace;
use churchshow::doc::{self, Doc};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

static STORE: OnceLock<Arc<Store>> = OnceLock::new();

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub teams: Vec<Team>,
    pub user_id: Option<String>,
    pub admin: bool,
    pub active_team: Option<String>,
    pub default_to_team: bool,
    pub pending: usize,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceInfo {
    pub team_id: String,
    pub owner_id: String,
    pub owner_name: String,
    pub permission: Permission,
    /// None until SuiteSpot has accepted the new service.
    pub revision: Option<i64>,
    pub updated_at: i64,
    pub updated_by: String,
    pub pending: bool,
    pub editors: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub can_read: bool,
    pub can_edit: bool,
    pub can_comment: bool,
    pub can_delete: bool,
    pub can_manage_permissions: bool,
    pub can_transfer: bool,
}

#[derive(Clone, PartialEq, Eq)]
struct Session {
    server: ServerName,
    fingerprint: String,
}

impl Session {
    fn for_client(client: &Client) -> Option<Self> {
        let token = client.token.as_ref()?;
        Some(Self {
            server: client.name().clone(),
            fingerprint: assets::sha(&serde_json::to_vec(&(client.name(), token)).ok()?),
        })
    }

    fn planner_path(&self, root: &Path) -> PathBuf {
        root.join("planner").join(format!("{}.json", self.fingerprint))
    }

    fn marker(&self, root: &Path) -> PathBuf {
        root.join("sessions")
            .join(format!("{}.json", self.fingerprint))
    }
}

#[derive(Default)]
struct State {
    session: Option<Session>,
    workspace: Option<Workspace>,
    error: Option<String>,
    unread: BTreeMap<String, u64>,
    hidden: BTreeSet<String>,
    planner: Option<planner::Preferences>,
    planner_status: String,
}

struct Store {
    root: PathBuf,
    account: Arc<Account>,
    data: Mutex<State>,
    wake: mpsc::Sender<worker::Job>,
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Store {
    fn client_session(&self) -> Option<(Client, Session)> {
        let client = self.account.staying_client()?;
        let session = Session::for_client(&client)?;
        Some((client, session))
    }

    fn matches(&self, session: &Session) -> bool {
        self.client_session()
            .is_some_and(|(_, current)| current == *session)
    }

    fn view_workspace<T>(&self, view: impl FnOnce(&State, &Workspace) -> T) -> Option<T> {
        let (_, session) = self.client_session()?;
        let data = self.data.lock().unwrap();
        if data.session.as_ref() != Some(&session) {
            return None;
        }
        let workspace = data.workspace.as_ref()?;
        self.matches(&session).then(|| view(&data, workspace))
    }

    fn mutate(&self, edit: impl FnOnce(&mut Workspace) -> Result<bool>) -> Result<()> {
        let (_, session) = self
            .client_session()
            .context("Sign in to open a Team Library.")?;
        let changed = {
            let waiting = std::time::Instant::now();
            let mut data = self.data.lock().unwrap();
            crate::slow("team change: waiting for sync", waiting);
            ensure!(
                data.session.as_ref() == Some(&session) && self.matches(&session),
                "The Team Library account changed."
            );
            edit(
                data.workspace
                    .as_mut()
                    .context("The Team Library is still loading.")?,
            )?
        };
        if changed {
            (self.changed)();
            let _ = self.wake.send(worker::Job::Refresh);
        }
        Ok(())
    }
}

pub fn start(account: Arc<Account>, changed: impl Fn() + Send + Sync + 'static) {
    let (wake, jobs) = mpsc::channel();
    let store = Arc::new(Store {
        root: cache_root(),
        account,
        data: Mutex::new(State::default()),
        wake,
        changed: Box::new(changed),
    });
    if STORE.set(store.clone()).is_ok() {
        if planner::FEATURE {
            planner::start_rehearsal(Arc::downgrade(&store));
        }
        worker::start(store, jobs);
    }
}

fn store() -> Result<&'static Arc<Store>> {
    STORE.get().context("The Team Library is still loading.")
}

fn cache_root() -> PathBuf {
    churchshow::platform::app_dir().join("Team Libraries")
}

fn current<T>(f: impl FnOnce(&State, &Workspace) -> T) -> Option<T> {
    STORE.get()?.view_workspace(f)
}

pub fn view() -> View {
    current(|data, workspace| View {
        teams: workspace.state.directory.teams.clone(),
        user_id: Some(workspace.scope.user.clone()),
        admin: workspace.state.directory.admin,
        active_team: workspace.state.active.clone(),
        default_to_team: workspace.state.default_to_team,
        pending: workspace.state.pending.len(),
        error: data
            .error
            .clone()
            .or_else(|| workspace.recovery_error().map(str::to_owned)),
    })
    .unwrap_or_else(|| {
        let error = STORE.get().and_then(|store| {
            let (_, session) = store.client_session()?;
            let data = store.data.lock().unwrap();
            (data.session.as_ref() == Some(&session))
                .then(|| data.error.clone())
                .flatten()
        });
        View {
            error,
            ..View::default()
        }
    })
}

#[cfg(feature = "native-workspace")]
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PlannerView {
    pub available: bool,
    pub enabled: bool,
    pub status: String,
    pub teams: Vec<(String, String, bool)>,
}

#[cfg(feature = "native-workspace")]
pub fn planner_view() -> PlannerView {
    if !planner::FEATURE {
        return PlannerView::default();
    }
    current(|data, workspace| PlannerView {
        available: true,
        enabled: data.planner.as_ref().is_some_and(|prefs| prefs.enabled),
        status: data.planner_status.clone(),
        teams: workspace.state.directory.teams.iter().map(|team| (
            team.id.clone(),
            team.name.clone(),
            data.planner.as_ref().is_some_and(|prefs| prefs.teams.contains(&team.id)),
        )).collect(),
    }).unwrap_or_default()
}

#[cfg(feature = "native-workspace")]
pub fn set_planner_sharing(enabled: bool, team: Option<&str>) -> Result<()> {
    let store = store()?;
    let (_, session) = store.client_session().context("Sign in to use Church Show Planner.")?;
    {
        let mut data = store.data.lock().unwrap();
        ensure!(data.session.as_ref() == Some(&session) && store.matches(&session), "The SuiteSpot account changed.");
        let mut prefs = data.planner.clone().unwrap_or_default();
        match team {
            None => {
                prefs.enabled = enabled;
                if !enabled {
                    prefs.teams.clear();
                }
            }
            Some(team) => {
                ensure!(prefs.enabled, "Turn on the presenting computer first.");
                ensure!(data.workspace.as_ref().is_some_and(|workspace| workspace.has_team(team)), "This team is unavailable.");
                if enabled {
                    prefs.teams.insert(team.to_owned());
                } else {
                    prefs.teams.remove(team);
                }
            }
        }
        cache::write(&session.planner_path(&store.root), &prefs)?;
        data.planner = Some(prefs);
        data.planner_status = "Waiting for SuiteSpot…".into();
    }
    check_soon();
    (store.changed)();
    Ok(())
}

pub(crate) fn rehearsal_displays(sizes: Vec<(u32, u32)>, stage: Option<(u32, u32)>) {
    planner::displays(sizes, stage);
}

pub fn planner_enabled(client: &Client) -> bool {
    let Some(store) = STORE.get() else { return false };
    let data = store.data.lock().unwrap();
    data.session == Session::for_client(client) && data.planner.as_ref().is_some_and(|prefs| prefs.enabled)
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PersonalReady {
    pub service: String,
    pub revision: i64,
    pub presentations: BTreeMap<String, i64>,
}

pub fn planner_personal_ready(client: &Client, epoch: &str, services: Vec<PersonalReady>) {
    if !services.is_empty()
        && let (Some(store), Some(session)) = (STORE.get(), Session::for_client(client))
    {
        let _ = store.wake.send(worker::Job::PersonalReady(session, epoch.to_owned(), services));
    }
}

pub fn template_directory(team: &str) -> Option<TemplateDirectory> {
    current(|_, workspace| {
        workspace
            .has_team(team)
            .then(|| workspace.state.templates.get(team).cloned())
            .flatten()
    })
    .flatten()
}

pub fn template_scope() -> Option<(ServerName, String, String)> {
    current(|_, workspace| {
        let scope = &workspace.scope;
        (
            scope.server.clone(),
            scope.user.clone(),
            scope.epoch.clone(),
        )
    })
}

/// Checks the server for team changes soon, instead of at the next 30-second check.
pub fn check_soon() {
    if let Some(store) = STORE.get() {
        let _ = store.wake.send(worker::Job::Refresh);
    }
}

pub fn active_team() -> Option<String> {
    current(|_, workspace| workspace.state.active.clone()).flatten()
}

pub fn set_active_team(team: Option<&str>) -> Result<()> {
    // My Library remains available when signed out or before Team Libraries finish loading.
    if team.is_none() && current(|_, _| ()).is_none() {
        return Ok(());
    }
    store()?.mutate(|workspace| {
        if let Some(team) = team {
            ensure!(
                workspace.has_team(team),
                "This Team Library is no longer available."
            );
        }
        let mut state = workspace.state.clone();
        state.active = team.map(str::to_owned);
        workspace.commit(state)
    })
}

pub fn default_team() -> Option<String> {
    current(|_, workspace| workspace.default_team()).flatten()
}

pub fn set_default_to_team(enabled: bool) -> Result<()> {
    store()?.mutate(|workspace| {
        let mut state = workspace.state.clone();
        state.default_to_team = enabled;
        workspace.commit(state)
    })
}

pub fn lists() -> Vec<List> {
    current(|_, workspace| workspace.lists.values().cloned().collect()).unwrap_or_default()
}

pub fn team_of(service_id: &str) -> Option<String> {
    current(|_, workspace| {
        workspace.permission(service_id)?;
        workspace.team_of(service_id).map(str::to_owned)
    })
    .flatten()
}

pub fn is_admin() -> bool {
    current(|_, workspace| workspace.state.directory.admin).unwrap_or(false)
}

pub fn is_current_user(user_id: &str) -> bool {
    current(|_, workspace| workspace.scope.user == user_id).unwrap_or(false)
}

pub fn service_info(service_id: &str) -> Option<ServiceInfo> {
    current(|_, workspace| {
        let team_id = workspace.team_of(service_id)?.to_owned();
        let permission = workspace.permission(service_id)?;
        let service = workspace.state.services.get(service_id);
        Some(ServiceInfo {
            team_id,
            owner_id: service.map_or_else(|| workspace.scope.user.clone(), |s| s.owner_id.clone()),
            owner_name: service.map_or_else(String::new, |s| s.owner_name.clone()),
            permission,
            revision: service.map(|s| s.revision),
            updated_at: service.map_or(0, |s| s.updated_at),
            updated_by: service.map_or_else(String::new, |s| s.updated_by.clone()),
            pending: workspace.state.pending.contains_key(service_id),
            editors: service
                .map(|s| {
                    if s.editors.is_empty() {
                        vec![s.owner_name.clone()]
                    } else {
                        s.editors.clone()
                    }
                })
                .unwrap_or_default(),
        })
    })
    .flatten()
}

pub fn capabilities(service_id: &str) -> Capabilities {
    let Some(info) = service_info(service_id) else {
        return Capabilities::default();
    };
    let owner = info.permission == Permission::Owner;
    let admin = is_admin();
    Capabilities {
        can_read: true,
        can_edit: owner || info.permission == Permission::Edit,
        can_comment: info.permission != Permission::View,
        can_delete: owner,
        can_manage_permissions: owner || admin,
        can_transfer: admin,
    }
}

pub fn can_edit_service(service_id: &str) -> bool {
    match service_info(service_id) {
        Some(info) => matches!(info.permission, Permission::Owner | Permission::Edit),
        None => STORE
            .get()
            .is_none_or(|store| !store.data.lock().unwrap().hidden.contains(service_id)),
    }
}

pub fn unread(service_id: &str) -> u64 {
    current(|data, workspace| {
        workspace.permission(service_id)?;
        data.unread.get(service_id).copied()
    })
    .flatten()
    .unwrap_or(0)
}

pub fn queue_changes(before: &[List], after: &[List]) -> Result<()> {
    let store = store()?;
    store.mutate(|workspace| workspace.queue_changes(&store.root, before, after))
}

pub fn queue_new(team: &str, mut list: List) -> Result<()> {
    if list.id.is_empty() {
        list.id = doc::new_id();
    }
    let store = store()?;
    store.mutate(|workspace| workspace.queue_new(&store.root, team, list))
}

pub fn copy_to_team(team: &str, list: &List) -> Result<String> {
    let mut copy = list.clone();
    copy.id = doc::new_id();
    let id = copy.id.clone();
    queue_new(team, copy)?;
    Ok(id)
}

/// Run from a background thread. The personal record is removed only once the
/// destination has been saved, and only if no one changed the original meanwhile.
pub fn move_personal(id: &str, team: &str) -> Result<()> {
    let store = store()?;
    let (_, session) = store
        .client_session()
        .context("Sign in to move a service to a Team Library.")?;
    let list = crate::oplist::read_personal()
        .into_iter()
        .find(|list| list.id == id)
        .context("This service is no longer in My Library.")?;
    let moved = {
        let mut data = store.data.lock().unwrap();
        ensure!(
            data.session.as_ref() == Some(&session) && store.matches(&session),
            "The Team Library account changed."
        );
        data.workspace
            .as_mut()
            .context("The Team Library is still loading.")?
            .queue_personal_move(&store.root, team, list)?
    };
    (store.changed)();
    let (send, receive) = mpsc::sync_channel(1);
    store
        .wake
        .send(worker::Job::Confirm(session.clone(), moved.clone(), send))
        .map_err(|_| anyhow::anyhow!("Team Library sync is unavailable."))?;
    receive
        .recv()
        .context("Team Library sync is unavailable.")??;
    crate::oplist::update_personal(|lists| {
        let data = store.data.lock().unwrap();
        ensure!(
            store.matches(&session) && data.session.as_ref() == Some(&session),
            "The Team Library account changed."
        );
        let workspace = data
            .workspace
            .as_ref()
            .context("The Team Library is unavailable.")?;
        ensure!(
            workspace.team_of(&moved.service) == Some(team)
                && workspace.lists.contains_key(&moved.service),
            "The destination service is unavailable."
        );
        if let Some(index) = lists.iter().position(|list| list.id == id) {
            ensure!(
                assets::sha(&serde_json::to_vec(&lists[index])?) == moved.fingerprint,
                "The service changed during the move. The original is still in My Library."
            );
            lists.remove(index);
        }
        Ok(())
    })?;
    (store.changed)();
    Ok(())
}

/// Consume the one-time notice queued when content first enters this workspace.
pub fn take_copy_notice() -> Result<bool> {
    let store = store()?;
    let (_, session) = store
        .client_session()
        .context("Sign in to open a Team Library.")?;
    let mut data = store.data.lock().unwrap();
    ensure!(
        data.session.as_ref() == Some(&session) && store.matches(&session),
        "The Team Library account changed."
    );
    data.workspace
        .as_mut()
        .context("The Team Library is still loading.")?
        .take_copy_notice()
}

/// Validate new or changed My Library rows just before a personal list write.
pub fn validate_personal_changes(before: &[List], after: &[List]) -> Result<()> {
    assets::validate_personal_changes(before, after, is_cache_path)
}

/// Also identifies files from an earlier account or a removed team, so callers
/// never fall through to ordinary personal-library saves for a stale editor.
pub fn is_cache_path(path: &Path) -> bool {
    let root = STORE
        .get()
        .map_or_else(cache_root, |store| store.root.clone());
    path.starts_with(&root)
        || root.canonicalize().is_ok_and(|root| {
            path.starts_with(&root)
                || path
                    .canonicalize()
                    .is_ok_and(|actual| actual.starts_with(root))
        })
}

pub fn can_read_file(path: &Path) -> bool {
    !is_cache_path(path) || current(|_, workspace| workspace.can_read_file(path)).unwrap_or(false)
}

/// A team file's own name. Its copy on this computer is named by a code (its contents' SHA-256).
fn shared_name(path: &Path) -> Option<String> {
    let code = path.file_stem()?.to_str()?;
    if code.len() != 64 || !is_cache_path(path) {
        return None;
    }
    current(|_, workspace| workspace.file_name(code)).flatten()
}

/// A media file's name, unless it is a team file with only its code for a name here.
pub fn known_name(path: &Path) -> Option<String> {
    let coded = || is_cache_path(path) && path.file_stem().is_some_and(|s| s.len() == 64);
    shared_name(path).or_else(|| if coded() { None } else { Some(path.file_name()?.to_string_lossy().into_owned()) })
}

/// A media file's name as people know it: "02-Christmas-Evergreen.jpg".
pub fn media_name(path: &Path) -> String {
    use churchshow::media::MediaKind;
    if let Some(name) = known_name(path) {
        return name;
    }
    match MediaKind::of_path(path) {
        // Nobody knows its name any more: what it is, not its code.
        Some(MediaKind::Image) => "Picture".into(),
        Some(MediaKind::Video) => "Video".into(),
        Some(MediaKind::Audio) => "Audio".into(),
        None => path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
    }
}

pub fn can_edit_file(path: &Path) -> bool {
    !is_cache_path(path) || current(|_, workspace| workspace.can_edit_file(path)).unwrap_or(false)
}

/// Whether the presentation at `path` is a team service's copy you can edit, with no other copy of it in that service.
pub fn edits_alone(path: &Path) -> bool {
    is_cache_path(path) && current(|_, workspace| workspace.edits_alone(path)).unwrap_or(false)
}

/// The team service whose files `path` is one of.
pub fn service_of_file(path: &Path) -> Option<String> {
    current(|_, workspace| workspace.service_of_file(path)).flatten()
}

pub fn presentation_changed(path: &Path, document: &Doc) -> Result<()> {
    let store = store()?;
    store.mutate(|workspace| workspace.replace_presentation(&store.root, path, document))
}

pub fn dispatch(command: Command, callback: impl FnOnce(Result<Reply>) + Send + 'static) {
    let job = match store().and_then(|store| {
        let (_, session) = store
            .client_session()
            .context("Sign in to open a Team Library.")?;
        Ok((store, session))
    }) {
        Ok((store, session)) => (
            store,
            worker::Job::Command(session, command, Box::new(callback)),
        ),
        Err(error) => {
            callback(Err(error));
            return;
        }
    };
    if let Err(error) = job.0.wake.send(job.1)
        && let worker::Job::Command(_, _, callback) = error.0
    {
        callback(Err(anyhow::anyhow!("Team Library sync is unavailable.")));
    }
}

/// Blocking adapter for callers that already run their work off the UI thread.
pub fn execute(command: Command) -> Result<Reply> {
    let (send, receive) = mpsc::sync_channel(1);
    dispatch(command, move |result| {
        let _ = send.send(result);
    });
    receive
        .recv()
        .context("Team Library sync is unavailable.")?
}

/// For tests: every kind of team request fails before the server gets anything.
#[cfg(test)]
pub fn sends_nothing_to(client: &Client) -> bool {
    let file = std::env::temp_dir().join(format!("church-show-team-{}", churchshow::doc::new_id()));
    std::fs::write(&file, "x").unwrap();
    let failed = wire::may_attach(client, "abc").is_err()
        && wire::claim_upload(client, &file, "abc").is_err()
        && wire::directory(client).is_err()
        && wire::write_request::<serde_json::Value>(client, reqwest::Method::POST, "/v1/teams/a/services", None).is_err();
    let _ = std::fs::remove_file(&file);
    failed
}
