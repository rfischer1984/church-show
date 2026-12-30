//! The background team refresh, blob transfers, and replay of durable edits.

use super::{Session, State, Store, assets, cache, planner, wire};
use crate::sync_client::Client;
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

type Completion = Box<dyn FnOnce(Result<wire::Reply>) + Send>;

pub(super) enum Job {
    Refresh,
    PersonalReady(Session, String, Vec<super::PersonalReady>),
    Confirm(Session, cache::PersonalMove, mpsc::SyncSender<Result<()>>),
    Command(Session, wire::Command, Completion),
}

pub(super) fn start(store: Arc<Store>, jobs: mpsc::Receiver<Job>) {
    std::thread::spawn(move || {
        let mut last_session = None;
        let mut publisher = planner::Publisher::default();
        let mut next_refresh = Instant::now();
        let mut waiting = None;
        loop {
            let session = store.client_session().map(|(_, session)| session);
            if session != last_session || Instant::now() >= next_refresh {
                refresh(&store, &mut publisher);
                last_session = session;
                next_refresh = Instant::now() + Duration::from_secs(30);
            }
            let job = match waiting.take() {
                Some(job) => Ok(job),
                None => jobs.recv_timeout(Duration::from_secs(1)),
            };
            match job {
                Ok(Job::Refresh) => {
                    waiting = after_refreshes(&jobs);
                    next_refresh = Instant::now();
                }
                Ok(Job::PersonalReady(session, epoch, services)) => {
                    if let Some((client, current)) = store.client_session()
                        && current == session
                        && super::planner_enabled(&client)
                        && publisher.registered(&session, &epoch, None)
                    {
                        for service in services {
                            if !store.matches(&session) || !super::planner_enabled(&client) {
                                break;
                            }
                            if publisher.personal_service(&client, service).is_err() {
                                break;
                            }
                        }
                    }
                }
                Ok(Job::Confirm(session, moved, done)) => {
                    let result = if store.matches(&session) {
                        refresh(&store, &mut publisher);
                        next_refresh = Instant::now() + Duration::from_secs(30);
                        with_session(&store, &session, |data| {
                            let workspace = data
                                .workspace
                                .as_ref()
                                .context("The Team Library is unavailable.")?;
                            ensure!(
                                workspace
                                    .state
                                    .services
                                    .get(&moved.service)
                                    .is_some_and(|service| service.team_id == moved.team)
                                    && !workspace.state.pending.contains_key(&moved.service),
                                "The move is waiting for SuiteSpot. The original is still in My Library. Retry Move once sync is available."
                            );
                            Ok(())
                        })
                    } else {
                        Err(anyhow::anyhow!("The Team Library account changed."))
                    };
                    let _ = done.send(result);
                }
                Ok(Job::Command(session, command, callback)) => {
                    callback(execute(&store, &session, command));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}

/// One refresh covers every request for one that came before it, so slow refreshes never pile up.
/// Returns the job behind them, if there is one.
fn after_refreshes(jobs: &mpsc::Receiver<Job>) -> Option<Job> {
    jobs.try_iter().find(|job| !matches!(job, Job::Refresh))
}

fn refresh(store: &Store, publisher: &mut planner::Publisher) {
    let session = store.client_session();
    let key = session.as_ref().map(|(_, key)| key);
    let mut changed = false;
    {
        let mut data = store.data.lock().unwrap();
        if data.session.as_ref() != key {
            data.workspace = None;
            data.unread.clear();
            data.error = None;
            data.planner = key.filter(|_| planner::FEATURE).and_then(|session| cache::read(&session.planner_path(&store.root)).ok().flatten());
            data.planner_status.clear();
            data.session = key.cloned();
            changed = true;
        }
    }
    let Some((client, session)) = session else {
        if changed {
            (store.changed)();
        }
        return;
    };

    let result = initialize_offline(store, &session);
    if changed || result.as_ref().is_ok_and(|changed| *changed) {
        (store.changed)();
    }
    let online = pass(store, &client, &session, publisher);
    let error = online.err().or_else(|| result.err());
    if error.as_ref().is_some_and(wire::signed_out) && store.matches(&session) {
        let _ = std::fs::remove_file(session.marker(&store.root));
        let mut data = store.data.lock().unwrap();
        data.workspace = None;
        data.unread.clear();
    }
    let message = error.map(|error| error.to_string());
    let mut data = store.data.lock().unwrap();
    if data.session.as_ref() == Some(&session) && data.error != message {
        data.error = message;
        drop(data);
        (store.changed)();
    }
}

fn initialize_offline(store: &Store, session: &Session) -> Result<bool> {
    if store.data.lock().unwrap().workspace.is_some() {
        return Ok(false);
    }
    let Some(scope) = cache::read::<cache::Scope>(&session.marker(&store.root))? else {
        return Ok(false);
    };
    ensure!(
        scope.server == session.server,
        "The Team Library belongs to a different server."
    );
    let account = store.account.view();
    ensure!(
        account.me.user.id.is_empty() || account.me.user.id == scope.user,
        "The Team Library belongs to a different account."
    );
    let directory = wire::Directory {
        teams: Vec::new(),
        user_id: scope.user.clone(),
        admin: false,
        epoch: scope.epoch.clone(),
    };
    let workspace = cache::Workspace::open(&store.root, scope, directory)?;
    with_session(store, session, |data| {
        data.workspace = Some(workspace);
        remember_ids(data);
        Ok(true)
    })
}

fn with_session<T>(
    store: &Store,
    session: &Session,
    f: impl FnOnce(&mut State) -> Result<T>,
) -> Result<T> {
    let mut data = store.data.lock().unwrap();
    ensure!(
        data.session.as_ref() == Some(session) && store.matches(session),
        "The Team Library account changed."
    );
    f(&mut data)
}

fn with_workspace<T>(
    store: &Store,
    session: &Session,
    f: impl FnOnce(&mut cache::Workspace) -> Result<T>,
) -> Result<T> {
    with_session(store, session, |data| {
        f(data
            .workspace
            .as_mut()
            .context("The Team Library is still loading.")?)
    })
}

fn remember_ids(data: &mut State) {
    if let Some(workspace) = &data.workspace {
        data.hidden.extend(workspace.state.services.keys().cloned());
        data.hidden.extend(workspace.state.pending.keys().cloned());
        data.hidden
            .extend(workspace.state.recovery_drafts.keys().cloned());
    }
}

fn membership(store: &Store, client: &Client, session: &Session) -> Result<Vec<String>> {
    let directory = wire::directory(client)?;
    ensure!(
        !directory.user_id.is_empty() && !directory.epoch.is_empty(),
        "SuiteSpot did not identify the Team Library workspace."
    );
    let account = store.account.view();
    ensure!(
        account.me.user.id.is_empty() || account.me.user.id == directory.user_id,
        "The Team Library account changed."
    );
    for team in &directory.teams {
        wire::check_id(&team.id)?;
    }
    let ids: Vec<_> = directory.teams.iter().map(|team| team.id.clone()).collect();
    let scope = cache::Scope {
        server: session.server.clone(),
        user: directory.user_id.clone(),
        epoch: directory.epoch.clone(),
    };
    let changed = with_session(store, session, |data| {
        let switched = data
            .workspace
            .as_ref()
            .is_none_or(|workspace| workspace.scope != scope);
        if switched {
            data.workspace = None;
            data.unread.clear();
            data.workspace = Some(cache::Workspace::open(
                &store.root,
                scope.clone(),
                directory.clone(),
            )?);
        }
        let workspace = data.workspace.as_mut().unwrap();
        let mut state = workspace.state.clone();
        state.directory = directory;
        state.templates.retain(|team, _| ids.contains(team));
        state
            .services
            .retain(|_, service| ids.contains(&service.team_id));
        if state
            .active
            .as_ref()
            .is_some_and(|active| !ids.contains(active))
        {
            state.active = None;
        }
        let changed = workspace.update_authority(state)?;
        remember_ids(data);
        Ok(switched || changed)
    })?;
    if changed {
        (store.changed)();
    }
    let marker = session.marker(&store.root);
    if cache::read::<cache::Scope>(&marker).ok().flatten().as_ref() != Some(&scope) {
        cache::write(&marker, &scope)?;
    }
    Ok(ids)
}

fn pass(store: &Store, client: &Client, session: &Session, publisher: &mut planner::Publisher) -> Result<()> {
    let teams = membership(store, client, session)?;
    let planner_scope = refresh_planner(store, client, session, publisher, &teams);
    let mut inventory = BTreeMap::new();
    let mut ready = BTreeSet::new();
    let mut first_error = None;
    for team in &teams {
        ensure!(store.matches(session), "The Team Library account changed.");
        match wire::services(client, team) {
            Ok(services) => {
                for service in services {
                    wire::check_id(&service.id)?;
                    ensure!(
                        service.team_id == *team && service.revision > 0,
                        "SuiteSpot returned a service in the wrong workspace."
                    );
                    ensure!(
                        inventory.insert(service.id.clone(), service).is_none(),
                        "SuiteSpot returned a duplicate service."
                    );
                }
                ready.insert(team.clone());
            }
            Err(error) if wire::signed_out(&error) => return Err(error),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }

    // Apply removals and permission changes before any asset transfer. Keep the
    // previous complete content if a newer copy still needs files.
    let (changed, parked) = with_session(store, session, |data| {
        remember_ids(data);
        let workspace = data.workspace.as_mut().unwrap();
        let result = workspace.observe_inventory(&ready, &inventory)?;
        data.unread
            .retain(|id, _| workspace.permission(id).is_some());
        Ok(result)
    })?;
    if changed {
        (store.changed)();
    }
    if parked {
        first_error.get_or_insert_with(|| anyhow::anyhow!(
            "A service moved to another Team Library. Church Show kept the previous team's saves for recovery."
        ));
    }

    for service in inventory.values() {
        if let Err(error) = publish(store, client, session, service) {
            if wire::signed_out(&error) {
                return Err(error);
            }
            first_error.get_or_insert(error);
        }
    }

    let queued = with_workspace(store, session, |workspace| {
        Ok(workspace
            .state
            .pending
            .iter()
            .map(|(id, pending)| (id.clone(), 1 + pending.following.len()))
            .collect::<Vec<_>>())
    })?;
    for (id, count) in queued {
        for _ in 0..count {
            match push(store, client, session, &id, &ready, &mut inventory) {
                Ok(Advance::Saved) => {}
                Ok(Advance::Waiting) => break,
                Ok(Advance::Rejected(error)) => {
                    first_error.get_or_insert(error);
                }
                Err(error) if wire::signed_out(&error) => return Err(error),
                Err(error) => {
                    first_error.get_or_insert(error);
                    break;
                }
            }
        }
    }

    if let Some((epoch, prefs)) = planner_scope {
        for service in inventory.values() {
            if !publisher.registered(session, &epoch, Some(&service.team_id))
                || publisher.team_acknowledged(&service.team_id, &service.id, service.revision)
            {
                continue;
            }
            let Ok(root) = with_session(store, session, |data| {
                ensure!(data.planner.as_ref() == Some(&prefs), "Planner sharing changed.");
                let workspace = data.workspace.as_ref().context("The Team Library is unavailable.")?;
                ensure!(
                    !workspace.state.pending.contains_key(&service.id)
                        && workspace.state.services.get(&service.id).is_some_and(|cached| {
                            cached.team_id == service.team_id && cached.revision == service.revision
                        })
                        && workspace.lists.contains_key(&service.id),
                    "The service is still syncing."
                );
                Ok(workspace.root.clone())
            }) else { continue };
            if !store.matches(session) || publisher.team_service(&root, client, service).is_err()
            {
                break;
            }
        }
    }

    for team in &teams {
        let result = refresh_team_templates(store, client, session, team);
        if let Err(error) = result
            && wire::signed_out(&error)
        {
            return Err(error);
        }
    }
    let comment_services = with_workspace(store, session, |workspace| {
        Ok(workspace
            .state
            .services
            .values()
            .filter(|service| ready.contains(&service.team_id))
            .map(|service| (service.id.clone(), service.team_id.clone()))
            .collect::<Vec<_>>())
    })?;
    for (service, team) in comment_services {
        ensure!(store.matches(session), "The Team Library account changed.");
        match (wire::Command::Comments {
            service: service.clone(),
            team: team.clone(),
        })
        .execute(client)
        {
            Ok(wire::Reply::Comments(comments)) => {
                notice_unread(store, session, &service, comments.unread)?;
            }
            Err(error) if wire::signed_out(&error) => return Err(error),
            _ => {}
        }
    }
    first_error.map_or(Ok(()), Err)
}

fn refresh_planner(
    store: &Store,
    client: &Client,
    session: &Session,
    publisher: &mut planner::Publisher,
    memberships: &[String],
) -> Option<(String, planner::Preferences)> {
    let (epoch, prefs) = with_session(store, session, |data| {
        let workspace = data.workspace.as_ref().context("The Team Library is unavailable.")?;
        let prefs = data.planner.clone().context("Planner sharing has not been set up.")?;
        Ok((workspace.scope.epoch.clone(), prefs))
    }).ok()?;
    let body = planner::profile(&prefs, &crate::settings::Settings::load(), memberships);
    let sent = publisher.update(client, session, &epoch, body);
    let status = match &sent {
        Ok(()) if prefs.enabled => "Available in Church Show Planner.",
        Ok(()) => "",
        Err(_) if prefs.enabled => "Waiting for SuiteSpot to confirm sharing.",
        Err(_) => "Waiting for SuiteSpot to turn off sharing.",
    };
    let changed = with_session(store, session, |data| {
        if data.planner.as_ref() != Some(&prefs) || data.planner_status == status {
            return Ok(false);
        }
        data.planner_status = status.into();
        Ok(true)
    }).unwrap_or(false);
    if changed {
        (store.changed)();
    }
    sent.ok().filter(|()| prefs.enabled).map(|()| (epoch, prefs))
}

fn publish(
    store: &Store,
    client: &Client,
    session: &Session,
    service: &wire::Service,
) -> Result<()> {
    let root = with_workspace(store, session, |workspace| {
        let ready = workspace
            .state
            .services
            .get(&service.id)
            .is_some_and(|cached| {
                cached.revision >= service.revision
                    && cached.team_id == service.team_id
                    && (workspace.lists.contains_key(&service.id)
                        || workspace.state.pending.contains_key(&service.id))
            });
        Ok((!ready).then(|| workspace.root.clone()))
    })?;
    let Some(root) = root else { return Ok(()) };
    let list = assets::project_remote(&root, Some(client), service)?;
    let changed = with_session(store, session, |data| {
        let workspace = data.workspace.as_mut().unwrap();
        let mut state = workspace.state.clone();
        state.services.insert(service.id.clone(), service.clone());
        let changed = workspace.commit(state)?;
        workspace.set_projection(service, list);
        remember_ids(data);
        Ok(changed)
    })?;
    if changed {
        (store.changed)();
    }
    Ok(())
}

enum Advance {
    Waiting,
    Saved,
    Rejected(anyhow::Error),
}

fn recover(
    store: &Store,
    session: &Session,
    id: &str,
    attempted: &cache::Edit,
    kind: wire::Rejection,
    error: anyhow::Error,
) -> Result<Advance> {
    let message = match kind {
        wire::Rejection::ExpiredBase => {
            "The save used a version that expired. Church Show kept the draft for recovery."
                .to_owned()
        }
        wire::Rejection::Permanent => format!("{error} Church Show kept this save for recovery."),
    };
    with_workspace(store, session, |workspace| {
        workspace.reject(id, attempted, kind, message.clone())
    })?;
    (store.changed)();
    Ok(Advance::Rejected(anyhow::anyhow!(message)))
}

fn push(
    store: &Store,
    client: &Client,
    session: &Session,
    id: &str,
    ready: &BTreeSet<String>,
    inventory: &mut BTreeMap<String, wire::Service>,
) -> Result<Advance> {
    let attempt = with_workspace(store, session, |workspace| {
        let Some(pending) = workspace.state.pending.get(id) else {
            return Ok(None);
        };
        if !ready.contains(&pending.team) {
            return Ok(None);
        }
        let remote = inventory.get(id);
        let delete = pending.first.body.is_none();
        if let Some(remote) = remote {
            ensure!(
                remote.team_id == pending.team,
                "A service with pending edits moved to another team."
            );
            ensure!(
                remote.permission == wire::Permission::Owner
                    || (!delete && remote.permission == wire::Permission::Edit),
                "A pending edit needs permission from the service Owner."
            );
        } else if pending.first.base_revision.is_some() && !delete {
            anyhow::bail!("A service with pending edits is no longer available.");
        }
        Ok(Some((
            workspace.root.clone(),
            pending.team.clone(),
            pending.first.clone(),
        )))
    })?;
    let Some((root, team, mut edit)) = attempt else {
        return Ok(Advance::Waiting);
    };
    let replaying = edit.sealed;
    if !replaying {
        if let Some(body) = &edit.body
            && let Err(error) = assets::upload(&root, client, body, &|| store.matches(session))
        {
            if let Some(kind) = wire::upload_rejection(&error) {
                return recover(store, session, id, &edit, kind, error);
            }
            return Err(error);
        }
        with_workspace(store, session, |workspace| {
            let mut state = workspace.state.clone();
            let pending = state
                .pending
                .get_mut(id)
                .context("The queued service changed.")?;
            ensure!(pending.first == edit, "The queued service changed.");
            edit.sealed = true;
            pending.first = edit.clone();
            workspace.commit(state)?;
            Ok(())
        })?;
    }
    ensure!(store.matches(session), "The Team Library account changed.");
    let sent = if let Some(body) = &edit.body {
        wire::save(
            client,
            &team,
            id,
            &edit.operation_id,
            edit.base_revision,
            body,
        )
        .map(Some)
    } else if inventory.contains_key(id) {
        wire::delete(client, &team, id).map(|_| None)
    } else {
        Ok(None)
    };
    let ack = match sent {
        Ok(Some(saved)) => {
            ensure!(
                saved.id == id && saved.team_id == team && saved.revision > 0,
                "SuiteSpot returned a different service."
            );
            let list = assets::project_remote(&root, Some(client), &saved)?;
            Some((saved, list))
        }
        Ok(None) => None,
        Err(error) => {
            if let Some(kind) = wire::write_rejection(&error, replaying) {
                return recover(store, session, id, &edit, kind, error);
            }
            return Err(error);
        }
    };
    let confirmed = ack.as_ref().map(|(service, _)| service.clone());
    with_workspace(store, session, |workspace| {
        workspace.acknowledge(id, &edit, ack)
    })?;
    if let Some(confirmed) = confirmed {
        inventory.insert(id.into(), confirmed);
    } else {
        inventory.remove(id);
    }
    (store.changed)();
    Ok(Advance::Saved)
}

fn notice_unread(store: &Store, session: &Session, id: &str, unread: u64) -> Result<()> {
    let changed = with_session(store, session, |data| {
        let previous = data.unread.get(id).copied().unwrap_or(0);
        if unread == 0 {
            data.unread.remove(id);
        } else {
            data.unread.insert(id.to_owned(), unread);
        }
        Ok(previous != unread)
    })?;
    if changed {
        (store.changed)();
    }
    Ok(())
}

fn refresh_team_templates(
    store: &Store,
    client: &Client,
    session: &Session,
    team: &str,
) -> Result<()> {
    ensure!(store.matches(session), "The Team Library account changed.");
    let directory = super::templates::list(client, team)?;
    let changed = with_workspace(store, session, |workspace| {
        let mut state = workspace.state.clone();
        match directory {
            Some(directory) => {
                state.templates.insert(team.to_owned(), directory);
            }
            None => {
                state.templates.remove(team);
            }
        }
        workspace.commit(state)
    })?;
    if changed {
        (store.changed)();
    }
    Ok(())
}

fn execute(store: &Store, queued: &Session, mut command: wire::Command) -> Result<wire::Reply> {
    let (client, session) = store
        .client_session()
        .context("Sign in to open a Team Library.")?;
    ensure!(&session == queued, "The Team Library account changed.");
    membership(store, &client, &session)?;
    if let Some(service) = command.needs_flushed_service() {
        with_workspace(store, &session, |workspace| {
            ensure!(
                !workspace.state.pending.contains_key(service),
                "Wait for the pending service edits to sync."
            );
            Ok(())
        })?;
    }
    let template_change = match &mut command {
        wire::Command::SaveTemplate {
            team,
            id: None,
            draft,
            operation_id,
        } => {
            let key = with_workspace(store, &session, |workspace| {
                workspace.begin_template_create(team, draft)
            })?;
            *operation_id = Some(key.clone());
            Some((team.clone(), Some(key)))
        }
        wire::Command::SaveTemplate { team, .. } | wire::Command::DeleteTemplate { team, .. } => {
            Some((team.clone(), None))
        }
        _ => None,
    };
    let badge = match &command {
        wire::Command::Comments { service, .. } | wire::Command::MarkRead { service, .. } => {
            Some(service.clone())
        }
        _ => None,
    };
    let changes_library = matches!(
        command,
        wire::Command::PutMember { .. }
            | wire::Command::RemoveMember { .. }
            | wire::Command::SetPermission { .. }
            | wire::Command::TransferOwnership { .. }
            | wire::Command::Restore { .. }
            | wire::Command::Move { .. }
    );
    ensure!(store.matches(&session), "The Team Library account changed.");
    let reply = command.execute(&client)?;
    ensure!(store.matches(&session), "The Team Library account changed.");
    if let Some((team, operation_id)) = template_change {
        if let Some(key) = operation_id {
            with_workspace(store, &session, |workspace| {
                workspace.acknowledge_template_create(&team, &key)
            })?;
        }
        // Create replay can return the original snapshot of a changed or deleted
        // template. Fetch current values before showing them in Settings.
        let _ = refresh_team_templates(store, &client, &session, &team);
        // Weekly templates can add services of their own.
        let _ = store.wake.send(Job::Refresh);
    }
    if let Some(id) = badge {
        if let wire::Reply::Comments(comments) = &reply {
            notice_unread(store, &session, &id, comments.unread)?;
        } else {
            let _ = store.wake.send(Job::Refresh);
        }
    }
    if changes_library {
        let _ = store.wake.send(Job::Refresh);
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_refreshes_become_one_and_other_jobs_keep_their_place() {
        let (send, jobs) = mpsc::channel();
        let session = Session { server: crate::syncserver::ServerName::from_saved("https://sync.example.org").unwrap(), fingerprint: "f".into() };
        let (done, _answer) = mpsc::sync_channel(1);
        let moved = cache::PersonalMove { team: "t".into(), service: "one".into(), fingerprint: "f".into() };
        for _ in 0..5 {
            send.send(Job::Refresh).unwrap();
        }
        send.send(Job::Confirm(session, moved, done)).unwrap();
        send.send(Job::Refresh).unwrap();
        assert!(matches!(after_refreshes(&jobs), Some(Job::Confirm(..))));
        assert!(matches!(jobs.try_recv(), Ok(Job::Refresh)), "what came later is still there");
        assert!(after_refreshes(&jobs).is_none());
    }
}
