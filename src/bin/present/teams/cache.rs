//! Durable per-account workspace snapshots and the outgoing service queue.

use super::assets::{self, Body};
use super::rebase;
use super::wire::{self, Directory, Permission, Rejection, Service};
use crate::oplist::List;
use anyhow::{Context, Result, ensure};
use churchshow::doc::{self, Doc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(super) fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .context("Missing Team Library cache directory.")?;
    fs::create_dir_all(dir)?;
    let temp = dir.join(format!(".{}.tmp", doc::new_id()));
    let result = (|| {
        let mut file = File::options().write(true).create_new(true).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        durable_rename(&temp, path)
    })();
    let _ = fs::remove_file(temp);
    result
}

pub(super) fn durable_rename(source: &Path, destination: &Path) -> Result<()> {
    fs::rename(source, destination)?;
    #[cfg(unix)]
    File::open(
        destination
            .parent()
            .context("Missing Team Library cache directory.")?,
    )?
    .sync_all()?;
    Ok(())
}

pub(super) fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    atomic_write(path, &serde_json::to_vec(value)?)
}

/// A session may recover a previously authenticated identity while offline. The
/// marker's filename contains a digest of the bearer session, and never its token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Scope {
    pub server: crate::syncserver::ServerName,
    pub user: String,
    pub epoch: String,
}

impl Scope {
    pub fn root(&self, root: &Path) -> PathBuf {
        let key = serde_json::to_vec(self).expect("scope consists of strings");
        root.join("workspaces").join(assets::sha(&key))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Edit {
    pub operation_id: String,
    pub base_revision: Option<i64>,
    #[serde(default)]
    pub base_body: Option<Body>,
    pub body: Option<Body>,
    /// Set just before sending the service write. Its outcome may be ambiguous.
    pub sealed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Pending {
    pub team: String,
    pub first: Edit,
    /// All later completed saves, in the order they will be replayed.
    pub following: VecDeque<Edit>,
}

impl Pending {
    pub fn last(&self) -> &Edit {
        self.following.back().unwrap_or(&self.first)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct State {
    pub directory: Directory,
    pub services: BTreeMap<String, Service>,
    pub pending: BTreeMap<String, Pending>,
    #[serde(default)]
    pub templates: BTreeMap<String, super::templates::Directory>,
    #[serde(default)]
    template_creates: BTreeMap<String, Vec<super::templates::CreateAttempt>>,
    #[serde(default)]
    pub rejected: Vec<Rejected>,
    #[serde(default)]
    pub recovery_drafts: BTreeMap<String, Rejected>,
    #[serde(default)]
    pub moves: BTreeMap<String, PersonalMove>,
    pub active: Option<String>,
    pub default_to_team: bool,
    #[serde(default)]
    copy_notice: CopyNotice,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
enum CopyNotice {
    #[default]
    Unseen,
    Pending,
    Shown,
}

impl State {
    fn mark_copy_notice(&mut self) {
        if self.copy_notice == CopyNotice::Unseen {
            self.copy_notice = CopyNotice::Pending;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Rejected {
    pub service: String,
    pub team: String,
    pub edit: Edit,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct PersonalMove {
    pub team: String,
    pub service: String,
    pub fingerprint: String,
}

pub(super) struct Workspace {
    pub scope: Scope,
    pub root: PathBuf,
    pub state: State,
    pub lists: BTreeMap<String, List>,
}

/// A file name that is only the file's code in the team cache ("9b93….jpg").
fn is_code_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name);
    stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Workspace {
    pub fn open(root: &Path, scope: Scope, directory: Directory) -> Result<Self> {
        let root = scope.root(root);
        fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        let state = read(&root.join("state.json"))?.unwrap_or_else(|| State {
            directory,
            services: BTreeMap::new(),
            pending: BTreeMap::new(),
            templates: BTreeMap::new(),
            template_creates: BTreeMap::new(),
            rejected: Vec::new(),
            recovery_drafts: BTreeMap::new(),
            moves: BTreeMap::new(),
            active: None,
            default_to_team: true,
            copy_notice: CopyNotice::Unseen,
        });
        ensure!(
            state.directory.user_id == scope.user && state.directory.epoch == scope.epoch,
            "The Team Library cache belongs to another workspace."
        );
        let mut workspace = Self {
            scope,
            root,
            state,
            lists: BTreeMap::new(),
        };
        workspace.reproject();
        Ok(workspace)
    }

    pub fn commit(&mut self, state: State) -> Result<bool> {
        if state == self.state && self.root.join("state.json").is_file() {
            return Ok(false);
        }
        write(&self.root.join("state.json"), &state)?;
        self.state = state;
        Ok(true)
    }

    /// Save the exact draft and retry key before posting a template or scheduling services.
    pub fn begin_template_create(
        &mut self,
        team: &str,
        draft: &super::templates::Draft,
    ) -> Result<String> {
        ensure!(
            self.has_team(team),
            "This Team Library is no longer available."
        );
        if let Some(attempt) = self
            .state
            .template_creates
            .get(team)
            .into_iter()
            .flatten()
            .find(|attempt| &attempt.draft == draft)
        {
            return Ok(attempt.operation_id.clone());
        }
        let operation_id = doc::new_id();
        let mut state = self.state.clone();
        state.template_creates.entry(team.into()).or_default().push(
            super::templates::CreateAttempt {
                draft: draft.clone(),
                operation_id: operation_id.clone(),
            },
        );
        self.commit(state)?;
        Ok(operation_id)
    }

    pub fn acknowledge_template_create(&mut self, team: &str, operation_id: &str) -> Result<()> {
        let mut state = self.state.clone();
        if let Some(attempts) = state.template_creates.get_mut(team) {
            attempts.retain(|attempt| attempt.operation_id != operation_id);
            if attempts.is_empty() {
                state.template_creates.remove(team);
            }
        }
        self.commit(state)?;
        Ok(())
    }

    pub fn has_team(&self, team: &str) -> bool {
        self.state.directory.teams.iter().any(|row| row.id == team)
    }

    pub fn team_of(&self, id: &str) -> Option<&str> {
        let team = self
            .state
            .services
            .get(id)
            .map(|s| s.team_id.as_str())
            .or_else(|| self.state.pending.get(id).map(|p| p.team.as_str()))
            .or_else(|| self.state.recovery_drafts.get(id).map(|p| p.team.as_str()))?;
        self.has_team(team).then_some(team)
    }

    pub fn permission(&self, id: &str) -> Option<Permission> {
        self.team_of(id)?;
        if let Some(service) = self.state.services.get(id) {
            return Some(service.permission);
        }
        let edit = self
            .state
            .pending
            .get(id)
            .map(|p| &p.first)
            .or_else(|| self.state.recovery_drafts.get(id).map(|draft| &draft.edit))?;
        edit.base_revision.is_none().then_some(Permission::Owner)
    }

    fn optimistic(&self, id: &str) -> Option<&Edit> {
        let team = self.team_of(id)?;
        if !matches!(
            self.permission(id),
            Some(Permission::Edit | Permission::Owner)
        ) {
            return None;
        }
        self.state
            .pending
            .get(id)
            .filter(|p| p.team == team)
            .map(Pending::last)
            .or_else(|| {
                self.state
                    .recovery_drafts
                    .get(id)
                    .filter(|draft| draft.team == team)
                    .map(|draft| &draft.edit)
            })
    }

    pub fn reproject(&mut self) {
        let ids: BTreeSet<_> = self
            .state
            .services
            .keys()
            .chain(self.state.pending.keys())
            .chain(self.state.recovery_drafts.keys())
            .cloned()
            .collect();
        self.lists = ids
            .into_iter()
            .filter_map(|id| {
                self.permission(&id)?;
                let projected = match self.optimistic(&id) {
                    Some(edit) => assets::project_local(&self.root, edit.body.as_ref()?),
                    None => assets::project_remote(&self.root, None, self.state.services.get(&id)?),
                };
                projected.ok().map(|list| (id, list))
            })
            .collect();
    }

    pub fn recovery_error(&self) -> Option<&str> {
        self.state
            .recovery_drafts
            .values()
            .find(|draft| self.has_team(&draft.team))
            .map(|draft| draft.reason.as_str())
    }

    /// Park the exact failed request and promote the next completed save in the
    /// same transaction. The next snapshot includes all edits made after the
    /// confirmed base, including corrections to the rejected snapshot.
    pub fn reject(
        &mut self,
        id: &str,
        attempted: &Edit,
        kind: Rejection,
        reason: String,
    ) -> Result<()> {
        let mut state = self.state.clone();
        let mut queue = state
            .pending
            .remove(id)
            .context("The queued service changed.")?;
        ensure!(queue.first == *attempted, "The queued service changed.");
        let rejected = Rejected {
            service: id.into(),
            team: queue.team.clone(),
            edit: attempted.clone(),
            reason,
        };
        state.rejected.push(rejected.clone());

        let saved = state
            .services
            .get(id)
            .filter(|saved| saved.team_id == queue.team);
        let expired = kind == Rejection::ExpiredBase;
        if expired && attempted.base_body.is_some() {
            ensure!(
                saved
                    .zip(attempted.base_revision)
                    .is_some_and(|(saved, base)| saved.revision > base),
                "Waiting for the latest Team Library service before recovering an expired save."
            );
        }
        let repaired = saved.zip(attempted.base_body.as_ref()).filter(|_| expired);
        if expired && repaired.is_none() {
            // Older queued edits can lack the base snapshot. Preserve every save
            // without treating an unverified local snapshot as new server truth.
            state
                .rejected
                .extend(queue.following.into_iter().map(|edit| Rejected {
                    edit,
                    ..rejected.clone()
                }));
        } else if let Some(mut next) = queue.following.pop_front() {
            next.base_revision = attempted.base_revision;
            next.base_body = attempted.base_body.clone();
            if let Some((saved, base)) = repaired {
                for edit in std::iter::once(&mut next).chain(queue.following.iter_mut()) {
                    if let Some(local) = &edit.body {
                        edit.body = Some(rebase::after_save(&self.root, base, &saved.body, local)?);
                    }
                }
                next.base_revision = Some(saved.revision);
                next.base_body = Some(saved.body.clone());
            }
            queue.first = next;
            state.pending.insert(id.into(), queue);
        } else {
            let is_personal_move = state.moves.values().any(|moved| moved.service == id);
            state.moves.retain(|_, moved| moved.service != id);
            if let Some(attempted_body) = &attempted.body
                && !is_personal_move
            {
                let mut draft = rejected;
                if let Some((saved, base)) = repaired {
                    draft.edit.body = Some(rebase::after_save(
                        &self.root,
                        base,
                        &saved.body,
                        attempted_body,
                    )?);
                    draft.edit.base_revision = Some(saved.revision);
                    draft.edit.base_body = Some(saved.body.clone());
                }
                state.recovery_drafts.insert(id.into(), draft);
            }
        }
        self.commit(state)?;
        self.reproject();
        Ok(())
    }

    /// The name a team file was added with, by its code. It always has the ending the file needs to open.
    pub fn file_name(&self, code: &str) -> Option<String> {
        let pending = self.state.pending.values().flat_map(|p| std::iter::once(&p.first).chain(&p.following)).filter_map(|e| e.body.as_ref());
        let saved = self.state.services.values().map(|s| &s.body);
        let bodies: Vec<_> = pending.chain(saved).collect();
        let names = || bodies.iter().filter_map(|b| b.files.get(code)).map(|f| &f.name).filter(|n| !n.is_empty() && !is_code_name(n));
        if let Some(whole) = names().find(|n| assets::known_ending(n).is_some()) {
            return Some(whole.clone());
        }
        // Services saved before 0.89.4 can have lost the name or its ending: the name of an item that shows the file.
        let item = || {
            bodies.iter().find_map(|b| {
                let lanes = b.list.sections().into_iter().flat_map(|s| s.lanes).flat_map(|l| l.items);
                b.list.items.iter().cloned().chain(lanes).find(|e| e.src.strip_prefix("media:blob:") == Some(code) && !is_code_name(&e.name)).map(|e| e.name)
            })
        };
        let name = names().next().cloned().or_else(item)?;
        if assets::known_ending(&name).is_some() {
            return Some(name);
        }
        let coded = bodies.iter().filter_map(|b| b.files.get(code)).find_map(|f| assets::known_ending(&f.name)).map(str::to_owned);
        Some(format!("{name}.{}", coded.unwrap_or_else(|| assets::ending(&self.root, code, &name))))
    }

    pub fn default_team(&self) -> Option<String> {
        if !self.state.default_to_team {
            return None;
        }
        self.state
            .active
            .clone()
            .filter(|active| self.has_team(active))
            .or_else(|| {
                self.state
                    .directory
                    .teams
                    .first()
                    .map(|team| team.id.clone())
            })
    }

    pub fn acknowledge(
        &mut self,
        id: &str,
        attempted: &Edit,
        ack: Option<(Service, List)>,
    ) -> Result<()> {
        let mut state = self.state.clone();
        let mut queued = state
            .pending
            .remove(id)
            .context("The queued service changed.")?;
        ensure!(queued.first == *attempted, "The queued service changed.");
        let mut projection = None;
        if let Some((saved, list)) = ack {
            let can_edit = matches!(saved.permission, Permission::Owner | Permission::Edit);
            projection = Some(list);
            if !queued.following.is_empty() {
                let mut ancestor = queued.first.body.context("The queued service changed.")?;
                let mut rebased = saved.body.clone();
                for edit in &mut queued.following {
                    let Some(local) = edit.body.take() else { break };
                    rebased = rebase::after_save(&self.root, &ancestor, &rebased, &local)?;
                    ancestor = local;
                    edit.body = Some(rebased.clone());
                }
                queued.first = queued.following.pop_front().unwrap();
                queued.first.base_revision = Some(saved.revision);
                queued.first.base_body = Some(saved.body.clone());
                if can_edit {
                    projection = queued
                        .last()
                        .body
                        .as_ref()
                        .map(|body| assets::project_local(&self.root, body))
                        .transpose()?;
                }
                state.pending.insert(id.into(), queued);
            }
            state.services.insert(id.into(), saved);
        } else {
            state.services.remove(id);
        }
        self.commit(state)?;
        if let Some(list) = projection {
            self.lists.insert(id.into(), list);
        } else {
            self.lists.remove(id);
        }
        Ok(())
    }

    pub fn retain_access(&mut self) {
        let allowed: BTreeSet<_> = self
            .lists
            .keys()
            .filter(|id| self.permission(id).is_some())
            .cloned()
            .collect();
        self.lists.retain(|id, _| allowed.contains(id));
    }

    pub fn update_authority(&mut self, state: State) -> Result<bool> {
        let authority_changed = self.state.services.iter().any(|(id, old)| {
            state
                .services
                .get(id)
                .is_none_or(|new| old.permission != new.permission || old.team_id != new.team_id)
        });
        let changed = self.commit(state)?;
        if authority_changed {
            self.reproject();
        } else if changed {
            self.retain_access();
        }
        Ok(changed)
    }

    /// An authoritative inventory can show that a collaborator moved a service.
    /// Keep its previous team's work for recovery without replaying it into the
    /// destination or blocking edits made there.
    pub fn observe_inventory(
        &mut self,
        ready: &BTreeSet<String>,
        inventory: &BTreeMap<String, Service>,
    ) -> Result<(bool, bool)> {
        const MOVED: &str = "The service moved to another Team Library. Church Show kept the previous team's saves for recovery.";
        let mut state = self.state.clone();
        let mut parked = false;
        for (id, remote) in inventory {
            if state
                .pending
                .get(id)
                .is_some_and(|pending| pending.team != remote.team_id)
            {
                let pending = state.pending.remove(id).unwrap();
                for edit in std::iter::once(pending.first).chain(pending.following) {
                    state.rejected.push(Rejected {
                        service: id.clone(),
                        team: pending.team.clone(),
                        edit,
                        reason: MOVED.into(),
                    });
                }
                parked = true;
            }
            if state
                .recovery_drafts
                .get(id)
                .is_some_and(|draft| draft.team != remote.team_id)
            {
                let mut draft = state.recovery_drafts.remove(id).unwrap();
                draft.reason = MOVED.into();
                state.rejected.push(draft);
                parked = true;
            }
        }
        state.moves.retain(|_, ticket| {
            inventory
                .get(&ticket.service)
                .is_none_or(|remote| remote.team_id == ticket.team)
        });

        state.services.retain(|id, old| {
            if let Some(remote) = inventory.get(id) {
                return remote.team_id == old.team_id;
            }
            !ready.contains(&old.team_id)
        });
        for (id, old) in &mut state.services {
            if let Some(remote) = inventory.get(id) {
                old.permission = remote.permission;
                old.owner_id.clone_from(&remote.owner_id);
                old.owner_name.clone_from(&remote.owner_name);
                old.editors.clone_from(&remote.editors);
            }
        }
        Ok((self.update_authority(state)?, parked))
    }

    pub fn set_projection(&mut self, service: &Service, list: List) {
        match self.optimistic(&service.id) {
            None => {
                self.lists.insert(service.id.clone(), list);
            }
            Some(edit) if !self.lists.contains_key(&service.id) => {
                if let Some(body) = &edit.body
                    && let Ok(projected) = assets::project_local(&self.root, body)
                {
                    self.lists.insert(service.id.clone(), projected);
                }
            }
            _ => {}
        }
    }

    fn readable_service(&self, path: &Path) -> Option<&List> {
        self.lists.values().find(|list| {
            self.permission(&list.id).is_some()
                && path.starts_with(assets::service_dir(&self.root, &list.id))
        })
    }

    pub fn can_read_file(&self, path: &Path) -> bool {
        path.canonicalize()
            .is_ok_and(|path| self.readable_service(&path).is_some())
    }

    fn allow_asset(&self, cache: &Path, path: &Path) -> bool {
        !path.starts_with(cache) || self.readable_service(path).is_some()
    }

    fn edit_target(&self, alias: &Path) -> Result<(&List, PathBuf)> {
        let list = self
            .readable_service(alias)
            .context("This presentation is no longer in an available Team Library service.")?;
        ensure!(
            matches!(
                self.permission(&list.id),
                Some(Permission::Edit | Permission::Owner)
            ),
            "You don't have permission to edit this presentation."
        );
        ensure!(
            alias.starts_with(assets::service_dir(&self.root, &list.id).join("presentations"))
                && doc::is_native_path(alias),
            "This Team Library file is not an editable presentation."
        );
        let paths = assets::presentation_paths(list);
        if paths.contains(alias) {
            return Ok((list, alias.to_owned()));
        }

        // The editor can keep its original path across autosaves. Find its current
        // version by presentation id without rewriting any of the old files.
        let original = Doc::load(alias)?;
        let mut candidates = paths
            .into_iter()
            .filter(|p| Doc::load(p).is_ok_and(|doc| doc.id == original.id));
        let current = candidates
            .next()
            .context("This presentation is no longer in the service.")?;
        ensure!(
            candidates.next().is_none(),
            "Several copies share this presentation identity. Reopen the presentation before editing."
        );
        Ok((list, current))
    }

    pub fn replace_presentation(
        &mut self,
        cache: &Path,
        path: &Path,
        document: &Doc,
    ) -> Result<bool> {
        let (list, target) = self.edit_target(&path.canonicalize()?)?;
        ensure!(
            Doc::load(&target)?.id == document.id,
            "This is a different presentation."
        );
        self.edit(
            cache,
            &[(list.id.clone(), Some(list.clone()))],
            Some((&target, document)),
        )
    }

    pub fn can_edit_file(&self, path: &Path) -> bool {
        path.canonicalize()
            .is_ok_and(|path| self.edit_target(&path).is_ok())
    }

    /// `path` is in its service now, can be edited, and is the only presentation there with its identity.
    pub fn edits_alone(&self, path: &Path) -> bool {
        let Ok(path) = path.canonicalize() else { return false };
        let Ok((list, target)) = self.edit_target(&path) else { return false };
        let Ok(own) = Doc::load(&path) else { return false };
        target == path
            && assets::presentation_paths(list)
                .iter()
                .filter(|p| Doc::load(p).is_ok_and(|doc| doc.id == own.id))
                .count() == 1
    }

    pub fn service_of_file(&self, path: &Path) -> Option<String> {
        self.readable_service(&path.canonicalize().ok()?).map(|list| list.id.clone())
    }

    /// A file already in the team cache is stored under its code there: it keeps the name it was added with.
    fn keep_names(&self, mut body: Body) -> Body {
        for (code, info) in &mut body.files {
            if (is_code_name(&info.name) || assets::known_ending(&info.name).is_none())
                && let Some(name) = self.file_name(code) {
                    info.name = name;
                }
        }
        body
    }

    fn copies_new_song(&self, list: &List) -> bool {
        if self.state.copy_notice != CopyNotice::Unseen {
            return false;
        }
        let mut songs = assets::inline_songs(list);
        let confirmed = self
            .state
            .services
            .values()
            .filter(|service| self.has_team(&service.team_id))
            .map(|service| &service.body.list);
        for known in self.lists.values().chain(confirmed) {
            if songs.is_empty() {
                return false;
            }
            for song in assets::inline_songs(known) {
                songs.remove(&song);
            }
        }
        !songs.is_empty()
    }

    pub fn take_copy_notice(&mut self) -> Result<bool> {
        if self.state.copy_notice != CopyNotice::Pending {
            return Ok(false);
        }
        let mut state = self.state.clone();
        state.copy_notice = CopyNotice::Shown;
        self.commit(state)
    }

    pub fn queue_new(&mut self, cache: &Path, team: &str, list: List) -> Result<bool> {
        self.queue_creation(cache, team, list, None)
    }

    pub fn queue_personal_move(
        &mut self,
        cache: &Path,
        team: &str,
        mut list: List,
    ) -> Result<PersonalMove> {
        let origin = list.id.clone();
        let fingerprint = assets::sha(&serde_json::to_vec(&list)?);
        if let Some(moved) = self.state.moves.get(&origin) {
            ensure!(
                moved.team == team && moved.fingerprint == fingerprint,
                "The personal service or destination changed after a Team Library move was queued."
            );
            return Ok(moved.clone());
        }
        list.id = doc::new_id();
        let moved = PersonalMove {
            team: team.into(),
            service: list.id.clone(),
            fingerprint,
        };
        self.queue_creation(cache, team, list, Some((origin, moved.clone())))?;
        Ok(moved)
    }

    fn queue_creation(
        &mut self,
        cache: &Path,
        team: &str,
        list: List,
        moved: Option<(String, PersonalMove)>,
    ) -> Result<bool> {
        ensure!(self.has_team(team), "Choose a Team Library you belong to.");
        wire::check_id(&list.id)?;
        ensure!(
            !self.state.services.contains_key(&list.id)
                && !self.state.pending.contains_key(&list.id)
                && !self.state.recovery_drafts.contains_key(&list.id),
            "This service already exists in a Team Library."
        );
        let copied = std::cell::Cell::new(moved.is_some() || self.copies_new_song(&list));
        let cache = cache.canonicalize().unwrap_or_else(|_| cache.to_path_buf());
        let body = assets::export(
            &self.root,
            list,
            &|path| {
                copied.set(copied.get() || !path.starts_with(&cache));
                self.allow_asset(&cache, path)
            },
            None,
        )?;
        let body = self.keep_names(body);
        let local = assets::project_local(&self.root, &body)?;
        let mut state = self.state.clone();
        if copied.get() {
            state.mark_copy_notice();
        }
        state.pending.insert(
            local.id.clone(),
            Pending {
                team: team.into(),
                first: Edit {
                    operation_id: doc::new_id(),
                    base_revision: None,
                    base_body: None,
                    body: Some(body),
                    sealed: false,
                },
                following: VecDeque::new(),
            },
        );
        if let Some((id, moved)) = moved {
            state.moves.insert(id, moved);
        }
        let changed = self.commit(state)?;
        self.lists.insert(local.id.clone(), local);
        Ok(changed)
    }

    pub fn queue_changes(&mut self, cache: &Path, before: &[List], after: &[List]) -> Result<bool> {
        let old: BTreeMap<_, _> = before.iter().map(|list| (&list.id, list)).collect();
        let new: BTreeMap<_, _> = after.iter().map(|list| (&list.id, list)).collect();
        ensure!(
            old.len() == before.len() && new.len() == after.len(),
            "Duplicate Team Library service."
        );
        ensure!(
            new.keys().all(|id| old.contains_key(id)),
            "Use New Service to add a Team Library service."
        );
        let edits: Vec<_> = old
            .into_iter()
            .filter_map(|(id, old)| {
                let updated = new.get(id).copied();
                if updated == Some(old) {
                    return None;
                }
                Some((id, old, updated))
            })
            .collect();
        for (id, old, _) in &edits {
            ensure!(
                self.lists.get(*id) == Some(*old),
                "This service was updated. Open it again before saving."
            );
        }
        let edits: Vec<_> = edits
            .into_iter()
            .map(|(id, _, updated)| (id.clone(), updated.cloned()))
            .collect();
        self.edit(cache, &edits, None)
    }

    fn edit(
        &mut self,
        cache: &Path,
        edits: &[(String, Option<List>)],
        replacement: Option<(&Path, &Doc)>,
    ) -> Result<bool> {
        let mut state = self.state.clone();
        let copied = std::cell::Cell::new(false);
        let cache = cache.canonicalize().unwrap_or_else(|_| cache.to_path_buf());
        let mut projections = Vec::new();
        for (id, list) in edits {
            let team = self
                .team_of(id)
                .context("This service is no longer in the current Team Library.")?;
            ensure!(
                state
                    .pending
                    .get(id)
                    .is_none_or(|pending| pending.team == team),
                "This service moved to another team while it had pending edits."
            );
            let permission = self.permission(id);
            ensure!(
                permission == Some(Permission::Owner)
                    || (list.is_some() && permission == Some(Permission::Edit)),
                "You don't have permission to change this service."
            );
            if !copied.get() && list.as_ref().is_some_and(|list| self.copies_new_song(list)) {
                copied.set(true);
            }
            let step = std::time::Instant::now();
            let body = list
                .clone()
                .map(|list| {
                    assets::export(
                        &self.root,
                        list,
                        &|path| {
                            copied.set(copied.get() || !path.starts_with(&cache));
                            self.allow_asset(&cache, path)
                        },
                        replacement,
                    )
                })
                .transpose()?
                .map(|body| self.keep_names(body));
            crate::slow("team change: reading its files", step);
            let step = std::time::Instant::now();
            let projection = body
                .as_ref()
                .map(|b| assets::project_local(&self.root, b))
                .transpose()?;
            crate::slow("team change: placing its files", step);
            projections.push((id.clone(), projection));
            if list.is_none() {
                state.moves.retain(|_, moved| moved.service != *id);
            }
            let draft = state.recovery_drafts.remove(id);
            let (base_revision, base_body) = match draft {
                Some(draft) => (draft.edit.base_revision, draft.edit.base_body),
                None => state
                    .services
                    .get(id)
                    .map(|s| (Some(s.revision), Some(s.body.clone())))
                    .unwrap_or_default(),
            };
            let mut edit = Edit {
                operation_id: doc::new_id(),
                base_revision,
                base_body,
                body,
                sealed: false,
            };
            match state.pending.get_mut(id) {
                Some(pending) => {
                    // This snapshot follows the previous local one. The server revision
                    // it depends on becomes known when that operation is acknowledged.
                    edit.base_revision = None;
                    edit.base_body = None;
                    pending.following.push_back(edit);
                }
                None => {
                    state.pending.insert(
                        id.clone(),
                        Pending {
                            team: team.into(),
                            first: edit,
                            following: VecDeque::new(),
                        },
                    );
                }
            }
        }
        if copied.get() {
            state.mark_copy_notice();
        }
        let step = std::time::Instant::now();
        let changed = self.commit(state)?;
        crate::slow("team change: saving", step);
        for (id, projection) in projections {
            if let Some(list) = projection {
                self.lists.insert(id, list);
            } else {
                self.lists.remove(&id);
            }
        }
        Ok(changed)
    }
}
