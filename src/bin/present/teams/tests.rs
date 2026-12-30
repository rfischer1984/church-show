use super::{assets, cache, rebase, wire};
use crate::oplist::{Entry, List, section};
use crate::sync_client::Client;
use crate::syncserver::{ServerName, SyncServer};
use churchshow::doc::{Doc, Fill, new_id};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("churchshow-team-client-{}", new_id()));
        std::fs::create_dir(&root).unwrap();
        Self(root.canonicalize().unwrap())
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn scope(user: &str, epoch: &str) -> cache::Scope {
    cache::Scope {
        server: ServerName::from_saved("https://suitespot.invalid").unwrap(),
        user: user.into(),
        epoch: epoch.into(),
    }
}

fn open(root: &Path, scope: cache::Scope) -> cache::Workspace {
    let directory = wire::Directory {
        teams: vec![wire::Team {
            id: "worship".into(),
            name: "Worship".into(),
            lead: false,
        }],
        user_id: scope.user.clone(),
        admin: false,
        epoch: scope.epoch.clone(),
    };
    cache::Workspace::open(root, scope, directory).unwrap()
}

fn sample() -> List {
    List {
        id: new_id(),
        name: "Sunday".into(),
        date: Some("2026-12-06".into()),
        items: vec![section("Service")],
        ..List::default()
    }
}

fn remote(body: assets::Body, revision: i64, permission: wire::Permission) -> wire::Service {
    wire::Service {
        id: body.list.id.clone(),
        team_id: "worship".into(),
        owner_id: "anna".into(),
        owner_name: "Anna".into(),
        updated_at: 17,
        updated_by: "Anna".into(),
        revision,
        permission,
        editors: vec!["Anna".into()],
        refs: body.files.keys().cloned().collect(),
        body,
    }
}

fn accept(workspace: &mut cache::Workspace, service: wire::Service) {
    let list = assets::project_remote(&workspace.root, None, &service).unwrap();
    let mut state = workspace.state.clone();
    state.services.insert(service.id.clone(), service.clone());
    workspace.commit(state).unwrap();
    workspace.set_projection(&service, list);
}

fn pending<'a>(workspace: &'a cache::Workspace, id: &str) -> &'a cache::Edit {
    &workspace
        .state
        .pending
        .get(id)
        .expect("a durable pending edit")
        .first
}

fn path(entry: &Entry) -> &Path {
    Path::new(entry.src.strip_prefix("file:").unwrap())
}

#[test]
fn offline_edits_keep_the_original_revision_after_restart_and_refresh() {
    let sandbox = Sandbox::new();
    let scope = scope("anna", "one");
    let mut workspace = open(&sandbox.0, scope.clone());
    let body = assets::export(&workspace.root, sample(), &|_| false, None).unwrap();
    let id = body.list.id.clone();
    accept(
        &mut workspace,
        remote(body.clone(), 4, wire::Permission::Edit),
    );

    let before = workspace.lists[&id].clone();
    let mut after = before.clone();
    after.name = "Sunday morning".into();
    workspace
        .queue_changes(&sandbox.0, &[before], &[after])
        .unwrap();
    let operation = pending(&workspace, &id).operation_id.clone();
    drop(workspace);

    let mut workspace = open(&sandbox.0, scope);
    assert_eq!(pending(&workspace, &id).base_revision, Some(4));
    assert_eq!(pending(&workspace, &id).operation_id, operation);
    assert_eq!(workspace.lists[&id].name, "Sunday morning");
    let mut newer = body;
    newer.list.time = Some("10:30".into());
    accept(&mut workspace, remote(newer, 5, wire::Permission::Edit));
    let before = workspace.lists[&id].clone();
    let mut after = before.clone();
    after.name = "Early service".into();
    workspace
        .queue_changes(&sandbox.0, &[before], &[after])
        .unwrap();
    assert_eq!(pending(&workspace, &id).base_revision, Some(4));
    assert_eq!(workspace.lists[&id].name, "Early service");
    assert_eq!(
        pending(&workspace, &id).body.as_ref().unwrap().list.name,
        "Sunday morning"
    );
    assert_eq!(workspace.state.pending[&id].following.len(), 1);
    assert_eq!(workspace.state.services[&id].revision, 5);
}

/// The folders and files that 0.90.7 made for a server, an account and a sign-in. The names are
/// SHA-256 sums worked out apart from this code.
#[test]
fn team_libraries_from_0_90_7_are_found_whatever_way_the_server_is_reached() {
    let server = SyncServer::reached_at("https://sync.example.org", "https://192.0.2.10:47811".into());
    let session = super::Session::for_client(&Client::to(server, Some("device-token"))).unwrap();
    let root = Path::new("/teams");
    assert_eq!(session.marker(root), root.join("sessions/a7abb93941ad12135f0c7bcafbfd4ce55ca75e8d28b56ed8e812c21f6b21a907.json"));
    assert_eq!(session.planner_path(root), root.join("planner/a7abb93941ad12135f0c7bcafbfd4ce55ca75e8d28b56ed8e812c21f6b21a907.json"));

    let scope: cache::Scope = serde_json::from_str(r#"{"server":"https://sync.example.org","user":"anna","epoch":"one"}"#).unwrap();
    assert!(scope.server == session.server);
    assert_eq!(scope.root(root), root.join("workspaces/715ac9dd002fc397314aadaa260d7bf772ad0df1f2c2e4803b7465f9e8b1457d"));
}

#[test]
fn team_requests_go_to_where_the_server_is_reached() {
    let http = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let server = SyncServer::reached_at("https://sync.example.org", format!("http://{}", http.server_addr()));
    let seen = std::thread::spawn(move || {
        (0..3)
            .map(|_| {
                let request = http.recv_timeout(std::time::Duration::from_secs(5)).unwrap().unwrap();
                let line = format!("{} {}", request.method(), request.url());
                request.respond(tiny_http::Response::empty(204)).unwrap();
                line
            })
            .collect::<Vec<_>>()
    });
    let sandbox = Sandbox::new();
    let file = sandbox.0.join("welcome.png");
    std::fs::write(&file, "x").unwrap();
    let client = Client::to(server, Some("t"));
    assert!(wire::may_attach(&client, "abc").unwrap());
    wire::claim_upload(&client, &file, "abc").unwrap();
    wire::write_request::<Value>(&client, reqwest::Method::POST, "/v1/teams/worship/services", None).unwrap();
    assert_eq!(seen.join().unwrap(), ["HEAD /v1/blobs/abc/team-attachment", "PUT /v1/blobs/abc", "POST /v1/teams/worship/services"]);
}

#[test]
fn scope_and_permission_gate_cached_files_and_pending_edits() {
    let sandbox = Sandbox::new();
    let original = sandbox.0.join("local.bcog");
    Doc::new("Slides").write_to(&original).unwrap();
    let mut anna = open(&sandbox.0, scope("anna", "one"));
    let mut list = sample();
    list.items.push(Entry::new(
        "Slides",
        &format!("file:{}", original.display()),
    ));
    let id = list.id.clone();
    anna.queue_new(&sandbox.0.join("unused-cache"), "worship", list)
        .unwrap();
    let projected = path(&anna.lists[&id].items[1]).to_owned();

    let other = open(&sandbox.0, scope("sam", "one"));
    let reset = open(&sandbox.0, scope("anna", "two"));
    let different_server = open(
        &sandbox.0,
        cache::Scope {
            server: ServerName::from_saved("https://other.invalid").unwrap(),
            ..scope("anna", "one")
        },
    );
    for workspace in [&other, &reset, &different_server] {
        assert!(workspace.lists.is_empty());
        assert!(workspace.state.pending.is_empty());
        assert!(!workspace.can_read_file(&projected));
    }

    let body = pending(&anna, &id).body.clone().unwrap();
    let mut state = anna.state.clone();
    state.pending.clear();
    anna.commit(state).unwrap();
    accept(&mut anna, remote(body, 1, wire::Permission::View));
    assert!(anna.can_read_file(&projected));
    assert!(!anna.can_edit_file(&projected));
    let before = anna.lists[&id].clone();
    let mut changed = before.clone();
    changed.name = "Denied".into();
    assert!(
        anna.queue_changes(&sandbox.0, &[before], &[changed])
            .is_err()
    );
    let mut state = anna.state.clone();
    state.directory.teams.clear();
    anna.commit(state).unwrap();
    anna.retain_access();
    assert!(!anna.can_read_file(&projected));
    assert!(anna.lists.is_empty());
}

#[test]
fn presentation_and_lane_assets_round_trip_and_held_files_survive_autosaves() {
    let sandbox = Sandbox::new();
    let library = sandbox.0.join("source");
    std::fs::create_dir(&library).unwrap();
    let image = library.join("picture.png");
    std::fs::write(&image, b"an opaque image blob").unwrap();
    let original = library.join("screens.bcog");
    let mut doc = Doc::new("Screens");
    doc.background = Some(Fill::Image {
        path: image.display().to_string(),
        scale: "fit".into(),
    });
    doc.write_to(&original).unwrap();
    let mut list = sample();
    list.items[0].extra.insert(
        "lanes".into(),
        json!([{
            "screen": "stage", "items": [{
                "src": format!("media:{}", image.display()), "name": "Media",
                "laneSyncLocal": {"wire": "/owner-path"}, "laneSyncSource": "file:/owner-path"
            }],
        }]),
    );
    list.items.push(Entry::new(
        "Screens",
        &format!("file:{}", original.display()),
    ));
    let id = list.id.clone();

    let cache = sandbox.0.join("cache");
    let mut workspace = open(&cache, scope("anna", "one"));
    workspace.queue_new(&cache, "worship", list).unwrap();
    let first = path(&workspace.lists[&id].items[1]).to_owned();
    let body = pending(&workspace, &id).body.as_ref().unwrap();
    let portable = serde_json::to_string(body).unwrap();
    assert!(!portable.contains(&library.display().to_string()));
    assert!(!portable.contains("/owner-path"));
    assert_eq!(body.files.len(), 2);
    assert!(body.list.items[0].extra["lanes"][0]["items"][0][assets::ITEM_ID].is_string());

    let initial = std::fs::read(&first).unwrap();
    for name in ["Version two", "Version three"] {
        assert!(workspace.can_edit_file(&first));
        assert!(workspace.can_read_file(&first));
        doc.name = name.into();
        workspace
            .replace_presentation(&cache, &first, &doc)
            .unwrap();
        let latest = path(&workspace.lists[&id].items[1]);
        assert_ne!(latest, first);
        assert_eq!(Doc::load(latest).unwrap().name, name);
    }
    assert_eq!(std::fs::read(first).unwrap(), initial);
    assert_eq!(Doc::load(&original).unwrap().name, "Screens");
}

#[test]
fn missing_or_untrusted_assets_cannot_replace_a_complete_projection() {
    let sandbox = Sandbox::new();
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let body = assets::export(&workspace.root, sample(), &|_| false, None).unwrap();
    let id = body.list.id.clone();
    accept(
        &mut workspace,
        remote(body.clone(), 1, wire::Permission::View),
    );

    let mut missing = body.clone();
    missing.list.items.push(Entry::new(
        "Missing",
        &format!("media:blob:{}", "a".repeat(64)),
    ));
    missing.list.items[1]
        .extra
        .insert(assets::ITEM_ID.into(), "missing".into());
    missing.files.insert(
        "a".repeat(64),
        assets::FileInfo {
            name: "missing.mp4".into(),
        },
    );
    assert!(
        assets::project_remote(
            &workspace.root,
            None,
            &remote(missing, 2, wire::Permission::View)
        )
        .is_err()
    );

    let mut hostile = body;
    hostile.list.items.push(Entry::new(
        "Local",
        r#"song:{"template":"C:\\Users\\owner\\private.bcog"}"#,
    ));
    hostile.list.items[1]
        .extra
        .insert(assets::ITEM_ID.into(), "local".into());
    assert!(
        assets::project_remote(
            &workspace.root,
            None,
            &remote(hostile, 2, wire::Permission::View)
        )
        .is_err()
    );
    assert_eq!(workspace.state.services[&id].revision, 1);
    assert_eq!(workspace.lists[&id].items.len(), 1);
}

#[test]
fn a_queued_successor_preserves_server_merges_and_local_reverts() {
    let sandbox = Sandbox::new();
    let mut list = sample();
    list.items.push(Entry::new("Original", "countdown:"));
    let root = &sandbox.0;
    let sent = assets::export(root, list, &|_| false, None).unwrap();
    let mut saved = sent.clone();
    saved.list.time = Some("10:30".into());
    let mut other = Entry::new("Remote addition", "countdown:");
    other.extra.insert(assets::ITEM_ID.into(), "remote".into());
    saved.list.items.push(other);
    let mut local = sent.clone();
    local.list.items[1].name = "Local successor".into();
    let merged = rebase::after_save(root, &sent, &saved, &local).unwrap();
    assert_eq!(merged.list.time.as_deref(), Some("10:30"));
    assert_eq!(merged.list.items[1].name, "Local successor");
    assert_eq!(merged.list.items[2].name, "Remote addition");
}

#[test]
fn create_retry_reopens_the_same_operation_and_personal_move_ticket() {
    let sandbox = Sandbox::new();
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let list = sample();
    let first = workspace
        .queue_personal_move(&sandbox.0, "worship", list.clone())
        .unwrap();
    let first_op = pending(&workspace, &first.service).operation_id.clone();
    drop(workspace);
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let second = workspace
        .queue_personal_move(&sandbox.0, "worship", list.clone())
        .unwrap();
    assert_eq!(first, second);
    assert_eq!(pending(&workspace, &second.service).operation_id, first_op);
    let mut changed = list;
    changed.time = Some("12:30".into());
    assert!(
        workspace
            .queue_personal_move(&sandbox.0, "worship", changed)
            .is_err()
    );
    assert_eq!(workspace.state.pending.len(), 1);
}

#[test]
fn inline_scripture_retains_its_reference_and_materializes_its_optional_fallback() {
    let sandbox = Sandbox::new();
    let cache = sandbox.0.join("cache");
    let fallback = sandbox.0.join("Passage.bcog");
    Doc::new("Passage").write_to(&fallback).unwrap();
    let mut list = sample();
    let inline = json!({
        "bible": "Imported", "reference": "John 3:16",
        "team_scripture": {"path": fallback}
    });
    list.items
        .push(Entry::new("John 3:16", &format!("scripture:{inline}")));
    let mut workspace = open(&cache, scope("anna", "one"));
    let id = list.id.clone();
    workspace.queue_new(&cache, "worship", list).unwrap();
    let body = pending(&workspace, &id).body.as_ref().unwrap();
    let decode = |list: &List| {
        serde_json::from_str::<Value>(list.items[1].src.strip_prefix("scripture:").unwrap())
            .unwrap()
    };
    let portable = decode(&body.list);
    assert_eq!(portable["reference"], "John 3:16");
    assert!(
        portable["team_scripture"]["path"]
            .as_str()
            .unwrap()
            .starts_with("blob:")
    );
    let local = decode(&workspace.lists[&id]);
    assert_eq!(local["bible"], "Imported");
    assert!(workspace.can_read_file(Path::new(local["team_scripture"]["path"].as_str().unwrap())));
}

#[test]
fn revoked_edit_grant_shows_the_confirmed_revision_and_parks_the_draft() {
    let sandbox = Sandbox::new();
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let body = assets::export(&workspace.root, sample(), &|_| false, None).unwrap();
    let id = body.list.id.clone();
    accept(&mut workspace, remote(body, 7, wire::Permission::Edit));

    let before = workspace.lists[&id].clone();
    let mut after = before.clone();
    after.name = "Blocked draft".into();
    workspace
        .queue_changes(&sandbox.0, std::slice::from_ref(&before), &[after.clone()])
        .unwrap();

    let mut state = workspace.state.clone();
    state.services.get_mut(&id).unwrap().permission = wire::Permission::View;
    workspace.update_authority(state).unwrap();
    assert_eq!(workspace.lists[&id], before);
    assert_eq!(workspace.state.services[&id].revision, 7);
    assert_eq!(
        pending(&workspace, &id).body.as_ref().unwrap().list.name,
        "Blocked draft"
    );
    assert!(
        workspace
            .queue_changes(&sandbox.0, std::slice::from_ref(&before), &[after])
            .is_err()
    );

    drop(workspace);
    let workspace = open(&sandbox.0, scope("anna", "one"));
    assert_eq!(workspace.lists[&id], before);
    assert_eq!(pending(&workspace, &id).base_revision, Some(7));
}

#[test]
fn every_completed_offline_save_replays_in_order_with_a_new_revision() {
    let sandbox = Sandbox::new();
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let initial = assets::export(&workspace.root, sample(), &|_| false, None).unwrap();
    let id = initial.list.id.clone();
    accept(&mut workspace, remote(initial, 6, wire::Permission::Edit));

    let expected = ["First saved edit", "Second saved edit", "Final saved edit"];
    for name in expected {
        let before = workspace.lists[&id].clone();
        let mut after = before.clone();
        after.name = name.into();
        workspace
            .queue_changes(&sandbox.0, &[before], &[after])
            .unwrap();
    }
    let submitted = &workspace.state.pending[&id];
    let operation_ids: Vec<_> = std::iter::once(&submitted.first)
        .chain(submitted.following.iter())
        .map(|edit| edit.operation_id.clone())
        .collect();
    assert_eq!(operation_ids.len(), 3);
    assert_ne!(operation_ids[0], operation_ids[1]);
    assert_ne!(operation_ids[1], operation_ids[2]);
    drop(workspace);

    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    for (index, (name, operation_id)) in expected.into_iter().zip(operation_ids).enumerate() {
        let base = 6 + index as i64;
        let mut state = workspace.state.clone();
        let edit = &mut state.pending.get_mut(&id).unwrap().first;
        assert_eq!(edit.base_revision, Some(base));
        assert_eq!(edit.operation_id, operation_id);
        let body = edit.body.clone().unwrap();
        assert_eq!(body.list.name, name);
        edit.sealed = true;
        let attempted = edit.clone();
        workspace.commit(state).unwrap();

        let mut saved = body;
        saved.list.time = Some("10:30".into());
        let service = remote(saved, base + 1, wire::Permission::Edit);
        let confirmed = assets::project_remote(&workspace.root, None, &service).unwrap();
        workspace
            .acknowledge(&id, &attempted, Some((service, confirmed)))
            .unwrap();
        assert_eq!(workspace.state.services[&id].revision, base + 1);
        assert_eq!(workspace.lists[&id].name, expected[2]);
        assert_eq!(workspace.lists[&id].time.as_deref(), Some("10:30"));
    }
    assert!(workspace.state.pending.is_empty());
}

#[test]
fn a_remote_lane_move_and_a_local_item_edit_keep_one_service_wide_identity() {
    let sandbox = Sandbox::new();
    let mut list = sample();
    list.items[0].extra.insert(
        "lanes".into(),
        json!([
            {"screen": "stage", "items": [{"src": "countdown:", "name": "Countdown"}]},
            {"screen": "lobby"}
        ]),
    );
    let sent = assets::export(&sandbox.0, list, &|_| false, None).unwrap();
    let mut saved = sent.clone();
    let lanes = saved.list.items[0].extra.get_mut("lanes").unwrap();
    lanes[1]["items"] = lanes[0]["items"].take();
    lanes[0].as_object_mut().unwrap().remove("items");

    let mut local = sent.clone();
    let lanes = local.list.items[0].extra.get_mut("lanes").unwrap();
    lanes[0]["items"][0]["name"] = "Updated countdown".into();
    let merged = rebase::after_save(&sandbox.0, &sent, &saved, &local).unwrap();
    let projected = assets::project_local(&sandbox.0, &merged).unwrap();
    let lanes = &projected.items[0].extra["lanes"];
    assert!(lanes[0].get("items").is_none());
    assert_eq!(lanes[1]["items"][0]["name"], "Updated countdown");
    assert_eq!(
        lanes[1]["items"][0][assets::ITEM_ID],
        sent.list.items[0].extra["lanes"][0]["items"][0][assets::ITEM_ID]
    );
}

#[test]
fn browsing_my_library_keeps_the_enabled_team_default() {
    let sandbox = Sandbox::new();
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let mut state = workspace.state.clone();
    state.directory.teams.push(wire::Team {
        id: "music".into(),
        name: "Music".into(),
        lead: false,
    });
    state.active = Some("music".into());
    workspace.commit(state.clone()).unwrap();
    assert_eq!(workspace.default_team().as_deref(), Some("music"));
    state.active = None;
    workspace.commit(state.clone()).unwrap();
    assert_eq!(workspace.default_team().as_deref(), Some("worship"));
    state.default_to_team = false;
    workspace.commit(state).unwrap();
    assert_eq!(workspace.default_team(), None);
}

#[test]
fn a_definitive_rejection_archives_the_bad_save_and_promotes_the_correction() {
    let sandbox = Sandbox::new();
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let body = assets::export(&workspace.root, sample(), &|_| false, None).unwrap();
    let id = body.list.id.clone();
    accept(&mut workspace, remote(body, 8, wire::Permission::Edit));

    let original = workspace.lists[&id].clone();
    let mut bad = original.clone();
    bad.items
        .push(Entry::new("Rejected attachment", "countdown:"));
    workspace
        .queue_changes(&sandbox.0, &[original], &[bad])
        .unwrap();
    let mut corrected = workspace.lists[&id].clone();
    corrected.items.pop();
    corrected.name = "Corrected service".into();
    workspace
        .queue_changes(
            &sandbox.0,
            &[workspace.lists[&id].clone()],
            &[corrected.clone()],
        )
        .unwrap();
    let rejected = pending(&workspace, &id).clone();
    let correction_id = workspace.state.pending[&id].following[0]
        .operation_id
        .clone();
    workspace
        .reject(
            &id,
            &rejected,
            wire::Rejection::Permanent,
            "Upload too large".into(),
        )
        .unwrap();
    drop(workspace);

    let workspace = open(&sandbox.0, scope("anna", "one"));
    let saved_rejection = &workspace.state.rejected[0];
    assert_eq!(saved_rejection.edit, rejected);
    assert_eq!(saved_rejection.reason, "Upload too large");
    let next = pending(&workspace, &id);
    assert_eq!(next.operation_id, correction_id);
    assert_eq!(next.base_revision, Some(8));
    assert!(!next.sealed);
    assert_eq!(workspace.lists[&id], corrected);
}

#[test]
fn a_rejected_creation_stays_editable_until_the_author_corrects_it() {
    let sandbox = Sandbox::new();
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let list = sample();
    let id = list.id.clone();
    workspace
        .queue_new(&sandbox.0, "worship", list.clone())
        .unwrap();
    let rejected = pending(&workspace, &id).clone();
    workspace
        .reject(
            &id,
            &rejected,
            wire::Rejection::Permanent,
            "Storage full".into(),
        )
        .unwrap();
    drop(workspace);

    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    assert!(workspace.state.pending.is_empty());
    assert_eq!(workspace.recovery_error(), Some("Storage full"));
    assert_eq!(workspace.permission(&id), Some(wire::Permission::Owner));
    let before = workspace.lists[&id].clone();
    let mut corrected = before.clone();
    corrected.name = "Ready to save".into();
    workspace
        .queue_changes(&sandbox.0, &[before], &[corrected])
        .unwrap();
    assert!(workspace.recovery_error().is_none());
    assert_ne!(pending(&workspace, &id).operation_id, rejected.operation_id);
    assert_eq!(pending(&workspace, &id).base_revision, None);
    assert_eq!(workspace.state.rejected[0].edit, rejected);
}

#[test]
fn an_expired_base_rebases_the_correction_without_overwriting_other_changes() {
    let sandbox = Sandbox::new();
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let body = assets::export(&workspace.root, sample(), &|_| false, None).unwrap();
    let id = body.list.id.clone();
    accept(
        &mut workspace,
        remote(body.clone(), 4, wire::Permission::Edit),
    );
    for name in ["Old saved draft", "Corrected draft"] {
        let before = workspace.lists[&id].clone();
        let mut after = before.clone();
        after.name = name.into();
        workspace
            .queue_changes(&sandbox.0, &[before], &[after])
            .unwrap();
    }
    let mut latest = body;
    latest.list.time = Some("10:30".into());
    accept(&mut workspace, remote(latest, 30, wire::Permission::Edit));

    let rejected = pending(&workspace, &id).clone();
    workspace
        .reject(
            &id,
            &rejected,
            wire::Rejection::ExpiredBase,
            "Base expired".into(),
        )
        .unwrap();
    let corrected = pending(&workspace, &id);
    assert_eq!(corrected.base_revision, Some(30));
    assert_eq!(
        corrected.body.as_ref().unwrap().list.name,
        "Corrected draft"
    );
    assert_eq!(
        corrected.body.as_ref().unwrap().list.time.as_deref(),
        Some("10:30")
    );
    assert_eq!(workspace.state.rejected[0].edit.base_revision, Some(4));
}

#[test]
fn the_personal_asset_copy_notice_survives_restart_and_is_consumed_once() {
    let sandbox = Sandbox::new();
    let cache = sandbox.0.join("cache");
    let media = sandbox.0.join("local.png");
    std::fs::write(&media, b"fake image").unwrap();
    let mut workspace = open(&cache, scope("anna", "one"));
    assert!(!workspace.take_copy_notice().unwrap());
    let mut list = sample();
    list.items.push(Entry::new(
        "Local asset",
        &format!("media:{}", media.display()),
    ));
    workspace.queue_new(&cache, "worship", list).unwrap();
    drop(workspace);

    let mut workspace = open(&cache, scope("anna", "one"));
    assert!(workspace.take_copy_notice().unwrap());
    let mut second = sample();
    second.items.push(Entry::new(
        "Local asset",
        &format!("media:{}", media.display()),
    ));
    workspace.queue_new(&cache, "worship", second).unwrap();
    drop(workspace);

    let mut workspace = open(&cache, scope("anna", "one"));
    assert!(!workspace.take_copy_notice().unwrap());
}

#[test]
fn an_external_move_parks_old_team_saves_and_allows_new_destination_edits() {
    let sandbox = Sandbox::new();
    let scope = scope("anna", "one");
    let mut workspace = open(&sandbox.0, scope.clone());
    let mut state = workspace.state.clone();
    state.directory.teams.push(wire::Team {
        id: "music".into(),
        name: "Music".into(),
        lead: false,
    });
    workspace.commit(state).unwrap();

    let initial = assets::export(&workspace.root, sample(), &|_| false, None).unwrap();
    let id = initial.list.id.clone();
    accept(
        &mut workspace,
        remote(initial.clone(), 8, wire::Permission::Edit),
    );
    for name in ["First worship save", "Second worship save"] {
        let before = workspace.lists[&id].clone();
        let mut after = before.clone();
        after.name = name.into();
        workspace
            .queue_changes(&sandbox.0, &[before], &[after])
            .unwrap();
    }
    let mut state = workspace.state.clone();
    state.pending.get_mut(&id).unwrap().first.sealed = true;
    let old = state.pending[&id].clone();
    workspace.commit(state).unwrap();

    let mut moved = remote(initial, 9, wire::Permission::Edit);
    moved.team_id = "music".into();
    let ready = ["music".to_owned()].into_iter().collect();
    let inventory = [(id.clone(), moved.clone())].into_iter().collect();
    assert_eq!(
        workspace.observe_inventory(&ready, &inventory).unwrap(),
        (true, true)
    );
    assert!(!workspace.state.pending.contains_key(&id));
    assert!(!workspace.lists.contains_key(&id));
    accept(&mut workspace, moved);

    let before = workspace.lists[&id].clone();
    let mut after = before.clone();
    after.name = "Music team edit".into();
    workspace
        .queue_changes(&sandbox.0, &[before], &[after.clone()])
        .unwrap();
    drop(workspace);

    let workspace = open(&sandbox.0, scope);
    let next = &workspace.state.pending[&id];
    assert_eq!(next.team, "music");
    assert_eq!(next.first.base_revision, Some(9));
    assert_ne!(next.first.operation_id, old.first.operation_id);
    assert_eq!(workspace.state.rejected.len(), 2);
    assert!(
        workspace
            .state
            .rejected
            .iter()
            .all(|save| save.team == "worship")
    );
    assert_eq!(workspace.state.rejected[0].edit, old.first);
    assert_eq!(workspace.state.rejected[1].edit, old.following[0]);
    assert_eq!(workspace.lists[&id], after);
}

#[test]
fn first_copy_notice_distinguishes_received_songs_from_new_lane_snapshots() {
    let sandbox = Sandbox::new();
    let mut workspace = open(&sandbox.0, scope("anna", "one"));
    let song = |id: &str| format!("song:{}", json!({"song": {"id": id, "name": id}}));
    let mut received = sample();
    received.items[0].extra.insert(
        "lanes".into(),
        json!([
            {"screen": "stage", "items": [{"src": song("Received song"), "name": "Song"}]},
        ]),
    );
    let received = assets::export(&workspace.root, received, &|_| false, None).unwrap();
    let id = received.list.id.clone();
    accept(&mut workspace, remote(received, 3, wire::Permission::Edit));
    assert!(!workspace.take_copy_notice().unwrap());

    let before = workspace.lists[&id].clone();
    let mut after = before.clone();
    after.name = "Updated plan".into();
    after
        .items
        .push(Entry::new("Same song in Main", &song("Received song")));
    workspace
        .queue_changes(&sandbox.0, &[before], &[after])
        .unwrap();
    assert!(!workspace.take_copy_notice().unwrap());

    let before = workspace.lists[&id].clone();
    let mut after = before.clone();
    after.items[0].extra.get_mut("lanes").unwrap()[0]["items"]
        .as_array_mut()
        .unwrap()
        .push(json!({"src": song("New personal song"), "name": "New personal song"}));
    workspace
        .queue_changes(&sandbox.0, &[before], &[after])
        .unwrap();
    assert!(workspace.take_copy_notice().unwrap());
    assert!(!workspace.take_copy_notice().unwrap());
}

#[test]
fn planner_sources_round_trip_through_the_shipped_team_projection_and_deck_loader() {
    let sandbox = Sandbox::new();
    let workspace = open(&sandbox.0, scope("anna", "one"));
    let fixture: Value = serde_json::from_str(include_str!("fixtures/planner-items.json")).unwrap();
    let mut list = sample();
    let inline: Vec<Entry> = serde_json::from_value(fixture["items"].clone()).unwrap();
    list.items.extend(inline);

    let announcement = serde_json::to_vec(&fixture["announcement"]).unwrap();
    let image = sandbox.0.join("image.png");
    image::DynamicImage::new_rgb8(2, 2).save(&image).unwrap();
    let media = std::fs::read(&image).unwrap();
    let blob_dir = workspace.root.join("blobs");
    std::fs::create_dir_all(&blob_dir).unwrap();
    let mut files = std::collections::BTreeMap::new();
    for (name, kind, bytes) in [
        ("Welcome to Church.bcog", "file", announcement),
        ("Photo.png", "media", media),
    ] {
        let hash = assets::sha(&bytes);
        std::fs::write(blob_dir.join(&hash), bytes).unwrap();
        files.insert(hash.clone(), assets::FileInfo { name: name.into() });
        let mut entry = Entry::new(name, &format!("{kind}:blob:{hash}"));
        entry.extra.insert(assets::ITEM_ID.into(), new_id().into());
        list.items.push(entry);
    }
    let service = remote(assets::Body { list, files }, 1, wire::Permission::View);
    let projected = assets::project_remote(&workspace.root, None, &service).unwrap();

    let items = &projected.items;
    // Team playback resolves the embedded song independently of any personal song store.
    let song = crate::deck::generated_doc(&items[1].src).unwrap();
    assert!(song.slides[0].text().contains("We sing together"));
    for (item, words) in [
        (2, "For God so loved"),
        (3, "Give online"),
        (4, "Countdown"),
        (5, "Join us for coffee"),
    ] {
        let (_, _, slides) = crate::deck::load(&items[item].src).unwrap();
        assert!(
            slides.iter().any(|slide| slide.text.contains(words)),
            "missing {words} in {:?}",
            items[item].name
        );
    }
    let (_, _, slides) = crate::deck::load(&items[6].src).unwrap();
    assert!(
        slides[0]
            .media
            .as_ref()
            .and_then(|media| media.path.as_ref())
            .is_some_and(|path| path.is_file())
    );
}

#[test]
fn a_template_create_retry_keeps_its_key_for_the_exact_draft_across_restart() {
    let sandbox = Sandbox::new();
    let account = scope("anna", "one");
    let mut workspace = open(&sandbox.0, account.clone());
    let original = crate::teams::TemplateDraft {
        name: "Sunday".into(),
        sections: vec![crate::teams::TemplateSection {
            name: "Worship".into(),
            kind: "worship".into(),
        }],
        weekly: Some(crate::teams::TemplateWeekly {
            weekday: 7,
            time: "10:30".into(),
        }),
    };
    let key = workspace
        .begin_template_create("worship", &original)
        .unwrap();
    drop(workspace);

    let mut workspace = open(&sandbox.0, account);
    assert_eq!(
        workspace
            .begin_template_create("worship", &original)
            .unwrap(),
        key
    );
    let mut changed = original.clone();
    changed.weekly.as_mut().unwrap().time = "11:00".into();
    let changed_key = workspace
        .begin_template_create("worship", &changed)
        .unwrap();
    assert_ne!(key, changed_key);
    assert_eq!(
        workspace
            .begin_template_create("worship", &original)
            .unwrap(),
        key
    );

    workspace
        .acknowledge_template_create("worship", &key)
        .unwrap();
    assert_ne!(
        workspace
            .begin_template_create("worship", &original)
            .unwrap(),
        key
    );
    assert_eq!(
        workspace
            .begin_template_create("worship", &changed)
            .unwrap(),
        changed_key
    );
}

#[test]
fn planner_exports_only_lane_screen_names_and_current_selected_teams() {
    use super::planner::{Preferences, profile};
    use crate::settings::{OutputCfg, Settings};
    let settings = Settings {
        outputs: vec![
            OutputCfg { id: "lobby".into(), name: "Lobby".into(), display: Some(4), ..OutputCfg::default() },
            OutputCfg { id: "stream".into(), name: "Stream".into(), kind: "ndi".into(), transparent: true, ..OutputCfg::default() },
        ],
        ..Settings::default()
    };
    let mut prefs = Preferences::default();
    let memberships = ["worship".to_string(), "welcome".to_string()];
    assert_eq!(profile(&prefs, &settings, &memberships), json!({"screens": [], "teams": []}));
    prefs.enabled = true;
    prefs.teams.extend(["worship".into(), "previous-team".into()]);
    assert_eq!(profile(&prefs, &settings, &memberships), json!({
        "enabled": true,
        "screens": [{"id": "lobby", "name": "Lobby", "lane": ""}, {"id": "stream", "name": "Stream", "lane": ""}],
        "main_lane": "",
        "teams": ["worship"]
    }));
    assert_eq!(profile(&prefs, &Settings::default(), &[]), json!({"enabled": true, "screens": [], "main_lane": "", "teams": []}));
}

#[test]
fn planner_acknowledgment_waits_for_all_nested_media_and_uses_native_session() {
    use super::{PersonalReady, Session, planner::{Preferences, Publisher, profile}};
    use crate::settings::Settings;
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let client = Client::to(SyncServer::for_updates(&format!("http://{}", server.server_addr())), Some("sandbox-device"));
    let session = Session::for_client(&client).unwrap();
    let api = std::thread::spawn(move || {
        let messages = [
            (tiny_http::Method::Put, "/v1/planner/computer", 204, json!({"enabled": true, "screens": [], "main_lane": "", "teams": ["worship"]})),
            (tiny_http::Method::Post, "/v1/planner/computer/ready", 204, json!({"team": "worship", "service": "sunday", "revision": 8})),
            (tiny_http::Method::Post, "/v1/planner/computer/ready", 409, json!({"service": "private-sunday", "revision": 10, "presentations": {"clip-id": 2}})),
            (tiny_http::Method::Post, "/v1/planner/computer/ready", 204, json!({"service": "private-sunday", "revision": 10, "presentations": {"clip-id": 2}})),
            (tiny_http::Method::Post, "/v1/planner/computer/ready", 204, json!({"service": "private-sunday", "revision": 10, "presentations": {"clip-id": 3}})),
            (tiny_http::Method::Put, "/v1/planner/computer", 204, json!({"screens": [], "teams": []})),
        ];
        for (method, route, status, value) in messages {
            let mut request = server.recv_timeout(std::time::Duration::from_secs(3)).unwrap().unwrap();
            assert_eq!(request.method(), &method);
            assert_eq!(request.url(), route);
            assert!(request.headers().iter().any(|header| header.field.equiv("Authorization") && header.value.as_str() == "Bearer sandbox-device"));
            assert_eq!(serde_json::from_reader::<_, Value>(request.as_reader()).unwrap(), value);
            request.respond(tiny_http::Response::empty(status)).unwrap();
        }
    });

    let mut publisher = Publisher::default();
    assert!(!publisher.registered(&session, "epoch", Some("worship")));
    let prefs = Preferences { enabled: true, teams: ["worship".to_owned()].into() };
    publisher.update(&client, &session, "epoch", profile(&prefs, &Settings::default(), &["worship".into()])).unwrap();
    assert!(publisher.registered(&session, "epoch", Some("worship")));
    assert!(!publisher.registered(&session, "epoch", Some("other")));
    assert!(!publisher.registered(&session, "other-epoch", Some("worship")));

    let sandbox = Sandbox::new();
    let blob_dir = sandbox.0.join("blobs");
    std::fs::create_dir_all(&blob_dir).unwrap();
    let media = b"video bytes";
    let media_hash = assets::sha(media);
    let mut doc = Doc::new("Welcome");
    doc.background = Some(Fill::Image { path: format!("blob:{media_hash}"), scale: "fit".into() });
    let raw = serde_json::to_vec(&doc).unwrap();
    let doc_hash = assets::sha(&raw);
    std::fs::write(blob_dir.join(&doc_hash), raw).unwrap();
    let mut list = sample();
    list.id = "sunday".into();
    let mut entry = Entry::new("Welcome", &format!("file:blob:{doc_hash}"));
    entry.extra.insert(assets::ITEM_ID.into(), "welcome".into());
    list.items.push(entry);
    let service = remote(assets::Body { list, files: [
        (doc_hash, assets::FileInfo { name: "welcome.bcog".into() }),
        (media_hash.clone(), assets::FileInfo { name: "welcome.mp4".into() }),
    ].into() }, 8, wire::Permission::View);

    publisher.team_service(&sandbox.0, &client, &service).unwrap();
    assert!(!publisher.team_acknowledged("worship", "sunday", 8));
    std::fs::write(blob_dir.join(&media_hash), media).unwrap();
    publisher.team_service(&sandbox.0, &client, &service).unwrap();
    assert!(publisher.team_acknowledged("worship", "sunday", 8));
    let receipt = |revision| PersonalReady {
        service: "private-sunday".into(),
        revision: 10,
        presentations: [("clip-id".into(), revision)].into(),
    };
    for revision in [2, 2, 2, 3] {
        publisher.personal_service(&client, receipt(revision)).unwrap();
    }
    publisher.update(&client, &session, "epoch", profile(&Preferences::default(), &Settings::default(), &[])).unwrap();
    assert!(!publisher.registered(&session, "epoch", None));
    assert!(!publisher.team_acknowledged("worship", "sunday", 8));
    api.join().unwrap();
}

#[test]
fn a_file_keeps_its_name_and_a_services_own_copy_is_edited_in_place() {
    let sandbox = Sandbox::new();
    let picture = sandbox.0.join("02-Evergreen.png");
    std::fs::write(&picture, b"a picture").unwrap();
    let clip = sandbox.0.join("01-Nativity 16.bcog");
    Doc::new("Nativity").write_to(&clip).unwrap();
    let mut list = sample();
    list.items.push(Entry::new("02-Evergreen", &format!("media:{}", picture.display())));
    list.items.push(Entry::new("Nativity", &format!("file:{}", clip.display())));
    let id = list.id.clone();
    let cache = sandbox.0.join("cache");
    let mut workspace = open(&cache, scope("anna", "one"));
    workspace.queue_new(&cache, "worship", list).unwrap();
    let code = |workspace: &cache::Workspace| {
        let src = workspace.lists[&id].items[1].src.clone();
        Path::new(src.strip_prefix("media:").unwrap()).file_stem().unwrap().to_string_lossy().into_owned()
    };
    assert_eq!(workspace.file_name(&code(&workspace)).as_deref(), Some("02-Evergreen.png"));

    // Any later change exports the service again, from the files in the cache.
    let before = workspace.lists[&id].clone();
    let mut after = before.clone();
    after.items.push(section("Closing"));
    workspace.queue_changes(&cache, &[before], &[after]).unwrap();
    assert_eq!(workspace.file_name(&code(&workspace)).as_deref(), Some("02-Evergreen.png"));

    let own = path(&workspace.lists[&id].items[2]).to_owned();
    assert!(workspace.edits_alone(&own));
    assert_eq!(workspace.service_of_file(&own).as_deref(), Some(id.as_str()));
    assert!(!workspace.edits_alone(&clip), "not the service's copy");
    // The same presentation twice in the service: Edit makes a copy for one of them.
    let before = workspace.lists[&id].clone();
    let mut twice = before.clone();
    let mut again = twice.items[2].clone();
    let mut doc = Doc::load(&own).unwrap();
    doc.name = "Other words".into();
    let other = sandbox.0.join("other.bcog");
    doc.write_to(&other).unwrap();
    again.src = format!("file:{}", other.display());
    again.extra.clear();
    twice.items.push(again);
    workspace.queue_changes(&cache, &[before], &[twice]).unwrap();
    assert!(!workspace.edits_alone(path(&workspace.lists[&id].items[2])));
}

#[test]
fn a_shared_picture_keeps_its_ending_and_one_that_lost_it_opens_again() {
    let sandbox = Sandbox::new();
    let picture = sandbox.0.join("02-Evergreen.png");
    image::DynamicImage::new_rgb8(2, 2).save(&picture).unwrap();
    let mut list = sample();
    list.items.push(Entry::new("02-Evergreen", &format!("media:{}", picture.display())));
    let id = list.id.clone();
    let cache = sandbox.0.join("cache");
    let mut workspace = open(&cache, scope("anna", "one"));
    workspace.queue_new(&cache, "worship", list).unwrap();
    let shown = |workspace: &cache::Workspace| PathBuf::from(workspace.lists[&id].items[1].src.strip_prefix("media:").unwrap());
    let code = shown(&workspace).file_stem().unwrap().to_string_lossy().into_owned();
    let add_section = |workspace: &mut cache::Workspace, name: &str| {
        let before = workspace.lists[&id].clone();
        let mut after = before.clone();
        after.items.push(section(name));
        workspace.queue_changes(&cache, &[before], &[after]).unwrap();
    };
    let stored = |workspace: &cache::Workspace| workspace.state.pending[&id].following.back().unwrap_or(&workspace.state.pending[&id].first).body.as_ref().unwrap().files[&code].name.clone();
    let set = |workspace: &mut cache::Workspace, name: &str| {
        let mut state = workspace.state.clone();
        let queue = state.pending.get_mut(&id).unwrap();
        for edit in std::iter::once(&mut queue.first).chain(&mut queue.following) {
            edit.body.as_mut().unwrap().files.get_mut(&code).unwrap().name = name.into();
        }
        workspace.commit(state).unwrap();
        workspace.reproject();
    };

    // The file's code (before 0.89.2), or a name with no ending (0.89.2 and 0.89.3).
    for damaged in [format!("{code}.png"), code.clone(), "02-Evergreen".into(), "St.Paul".into()] {
        set(&mut workspace, &damaged);
        assert_eq!(shown(&workspace).extension().unwrap(), "png", "{damaged}");
        assert!(crate::deck::load(&workspace.lists[&id].items[1].src).is_ok(), "{damaged}");
        // Any later change puts the name right for everyone.
        add_section(&mut workspace, "Closing");
        let right = if damaged == "St.Paul" { "St.Paul.png" } else { "02-Evergreen.png" };
        assert_eq!(stored(&workspace), right, "{damaged}");
        assert!(crate::deck::load(&workspace.lists[&id].items[1].src).is_ok(), "{damaged}");
    }
}

#[test]
fn a_change_does_not_read_the_services_files_again() {
    let sandbox = Sandbox::new();
    let root = sandbox.0.join("team");
    std::fs::create_dir_all(&root).unwrap();
    let picture = sandbox.0.join("Picture.png");
    std::fs::write(&picture, b"first").unwrap();
    let mut list = sample();
    list.items.push(Entry::new("Picture", &format!("media:{}", picture.display())));
    let first = assets::export(&root, list, &|_| true, None).unwrap();
    let shown = assets::project_local(&root, &first).unwrap();
    let local = PathBuf::from(shown.items[1].src.strip_prefix("media:").unwrap());

    // The name says what the file holds, so other bytes of the same size aren't noticed: it wasn't read.
    std::fs::write(&local, b"other").unwrap();
    let again = assets::export(&root, shown.clone(), &|_| true, None).unwrap();
    assert_eq!(again.list.items[1].src, first.list.items[1].src);
    assert_eq!(std::fs::read_dir(root.join("blobs")).unwrap().count(), 1);

    // A file of another size, or one whose stored copy is gone, is read and stored.
    std::fs::write(&local, b"longer than before").unwrap();
    let changed = assets::export(&root, shown.clone(), &|_| true, None).unwrap();
    assert_ne!(changed.list.items[1].src, first.list.items[1].src);
    std::fs::write(&local, b"first").unwrap();
    let hash = first.list.items[1].src.rsplit(':').next().unwrap();
    std::fs::remove_file(root.join("blobs").join(hash)).unwrap();
    let restored = assets::export(&root, shown, &|_| true, None).unwrap();
    assert_eq!(restored.list.items[1].src, first.list.items[1].src);
    assert!(root.join("blobs").join(hash).is_file());
}
