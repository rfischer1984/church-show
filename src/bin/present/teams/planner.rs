//! The presenting computer's opt-in and native sync acknowledgments.

use super::{PersonalReady, Session, assets, wire};
use crate::{settings::Settings, sync_client::Client};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

/// Planner has been off since 0.87.0: no Settings part, no requests to the server, and a saved choice is left as it is.
/// Set true to bring it all back.
pub(super) const FEATURE: bool = false;

const COMPUTER: &str = "/v1/planner/computer";

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Preferences {
    pub enabled: bool,
    pub teams: BTreeSet<String>,
}

pub(super) fn profile(prefs: &Preferences, settings: &Settings, memberships: &[String]) -> Value {
    if !prefs.enabled {
        return json!({"screens": [], "teams": []});
    }
    // This computer's screens with the lane each is in (Settings → Lanes); the main screen apart, as before.
    let here = settings.screens_here();
    let screens: Vec<_> = here
        .iter()
        .skip(1)
        .map(|screen| json!({"id": screen.id, "name": screen.name, "lane": screen.lane}))
        .collect();
    let main_lane = here.first().map(|main| main.lane.clone()).unwrap_or_default();
    let teams: Vec<_> = prefs
        .teams
        .iter()
        .filter(|team| memberships.contains(team))
        .collect();
    json!({"enabled": true, "screens": screens, "main_lane": main_lane, "teams": teams})
}

/// The profile as SuiteSpot 0.7 takes it: screens with only an id and a name, and no main lane.
fn without_lanes(body: &Value) -> Value {
    let mut old = body.clone();
    if let Some(o) = old.as_object_mut() {
        o.remove("main_lane");
    }
    if let Some(screens) = old["screens"].as_array_mut() {
        for screen in screens.iter_mut().filter_map(Value::as_object_mut) {
            screen.remove("lane");
        }
    }
    old
}

#[derive(Default)]
pub(super) struct Publisher {
    scope: Option<(Session, String)>,
    profile: Option<Value>,
    team_ready: BTreeMap<(String, String), i64>,
    personal_ready: BTreeMap<String, PersonalReady>,
}

impl Publisher {
    pub fn update(
        &mut self,
        client: &Client,
        session: &Session,
        epoch: &str,
        body: Value,
    ) -> Result<()> {
        let scope = (session.clone(), epoch.to_owned());
        if self.scope.as_ref() != Some(&scope) {
            *self = Self {
                scope: Some(scope),
                ..Self::default()
            };
        }
        if self.profile.as_ref() != Some(&body) {
            // A withdrawal or newly selected team must reach SuiteSpot before we
            // use the new profile. Retry failures on the next worker pass.
            self.profile = None;
            self.team_ready.clear();
            self.personal_ready.clear();
            let mut response = send(client, reqwest::Method::PUT, COMPUTER, &body)?;
            // A SuiteSpot older than 0.8 doesn't know which lane each screen is in: it gets the profile without lanes.
            if response.status() == reqwest::StatusCode::BAD_REQUEST || response.status() == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
                response = send(client, reqwest::Method::PUT, COMPUTER, &without_lanes(&body))?;
            }
            anyhow::ensure!(
                response.status().is_success(),
                "SuiteSpot refused the screen profile ({})",
                response.status()
            );
            self.profile = Some(body);
        }
        Ok(())
    }

    pub fn registered(&self, session: &Session, epoch: &str, team: Option<&str>) -> bool {
        self.scope
            .as_ref()
            .is_some_and(|(key, version)| key == session && version == epoch)
            && self.profile.as_ref().is_some_and(|profile| {
                profile["enabled"] == true
                    && team.is_none_or(|team| {
                        profile["teams"]
                            .as_array()
                            .is_some_and(|teams| teams.iter().any(|id| id == team))
                    })
            })
    }

    pub fn team_acknowledged(&self, team: &str, service: &str, revision: i64) -> bool {
        self.team_ready.get(&(team.to_owned(), service.to_owned())) == Some(&revision)
    }

    /// Confirm that this revision can be projected entirely from the local cache.
    pub fn team_service(
        &mut self,
        root: &Path,
        client: &Client,
        service: &wire::Service,
    ) -> Result<()> {
        if assets::project_remote(root, None, service).is_ok()
            && send_ready(
                client,
                &json!({"team": service.team_id, "service": service.id, "revision": service.revision}),
            )?
        {
            self.team_ready.insert(
                (service.team_id.clone(), service.id.clone()),
                service.revision,
            );
        }
        Ok(())
    }

    pub fn personal_service(&mut self, client: &Client, service: PersonalReady) -> Result<()> {
        if self.personal_ready.get(&service.service) != Some(&service)
            && send_ready(client, &serde_json::to_value(&service)?)?
        {
            self.personal_ready.insert(service.service.clone(), service);
        }
        Ok(())
    }
}

/// A stale revision or revoked service only affects that service. A connection
/// error or server failure ends this batch, leaving other revisions to retry.
fn send_ready(client: &Client, body: &Value) -> Result<bool> {
    let response = send(
        client,
        reqwest::Method::POST,
        "/v1/planner/computer/ready",
        body,
    )?;
    let status = response.status();
    if matches!(status.as_u16(), 403 | 404 | 409) {
        return Ok(false);
    }
    anyhow::ensure!(
        status.is_success(),
        "SuiteSpot refused the readiness update ({status})"
    );
    Ok(true)
}

fn send(
    client: &Client,
    method: reqwest::Method,
    path: &str,
    body: &Value,
) -> Result<reqwest::blocking::Response> {
    let token = client
        .token
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Sign in to use Church Show Planner."))?;
    Ok(client.http(Duration::from_secs(5))
        .map_err(anyhow::Error::msg)?
        .request(method, format!("{}{path}", client.server))
        .bearer_auth(token)
        .json(body)
        .send()?)
}

/// The window loop supplies sizes only. Monitor names and settings paths stay local.
#[derive(Clone)]
struct Displays {
    physical: Vec<(u32, u32)>,
    stage: Option<(u32, u32)>,
}

static DISPLAYS: std::sync::Mutex<Displays> = std::sync::Mutex::new(Displays { physical: Vec::new(), stage: None });

pub(super) fn displays(physical: Vec<(u32, u32)>, stage: Option<(u32, u32)>) {
    *DISPLAYS.lock().unwrap_or_else(|error| error.into_inner()) = Displays { physical, stage };
}

fn rehearsal_setup(settings: &Settings, displays: &[(u32, u32)], stage: Option<(u32, u32)>, include_look: bool) -> Value {
    let fallback = (1920, 1080);
    let display = |index: Option<usize>| index.and_then(|i| displays.get(i).copied());
    let screen = |id: &str, name: &str, color: &str, kind, size: (u32, u32), transparent, look: &crate::settings::ScreenLook| {
        let template = include_look.then_some(look.template.as_deref()).flatten().map(Path::new)
            .filter(|path| crate::teams::can_read_file(path))
            .and_then(|path| churchshow::looks::Template::load(path).ok())
            .map(|template| template.rehearsal_preview());
        let name: String = name.chars().filter(|character| !character.is_control()).take(128).collect();
        let color = churchshow::doc::hex(churchshow::doc::rgba(color));
        json!({
            "id": id, "name": name, "color": color.chars().take(7).collect::<String>(), "kind": kind,
            "width": size.0.clamp(160, 8192), "height": size.1.clamp(90, 8192),
            "transparent": transparent, "backgrounds": look.backgrounds && !settings.ignore_backgrounds,
            "media": look.media, "text": look.text, "has_template": look.template.is_some(), "template": template,
        })
    };
    let main_size = if settings.main_window {
        (640, 360)
    } else {
        display(settings.output_screen).or_else(|| displays.last().copied()).unwrap_or(fallback)
    };
    let mut screens = vec![screen(
        "main", &settings.main_name, &settings.main_color, "main", main_size, false, &settings.main_look,
    )];
    for output in settings.outputs.iter().filter(|output| output.enabled).take(if stage.is_some() { 46 } else { 47 }) {
        let ndi = output.kind == "ndi";
        let size = if ndi { fallback } else { display(output.display).unwrap_or((640, 360)) };
        screens.push(screen(&output.id, &output.name, &output.color, if ndi { "ndi" } else { "display" },
            size, ndi && output.transparent, &output.look));
    }
    if let Some(size) = stage {
        screens.push(screen("stage", "Stage", "#f5b86d", "stage", size, false, &Default::default()));
    }
    let mut setup = json!({ "screens": screens });
    if setup.to_string().len() > 120 * 1024 {
        for screen in setup["screens"].as_array_mut().into_iter().flatten() {
            screen["template"] = Value::Null;
        }
    }
    setup
}

#[derive(Deserialize)]
struct RehearsalRequest {
    id: String,
    include_look: bool,
    check: Option<super::lane_readiness::Check>,
    /// Ready to present? for the web, about this saved revision.
    #[serde(default)]
    readiness: Option<super::lane_readiness::Check>,
}

#[derive(Deserialize)]
struct RehearsalRequests {
    requests: Vec<RehearsalRequest>,
}

pub(super) fn start_rehearsal(store: std::sync::Weak<super::Store>) {
    std::thread::spawn(move || {
        let hashes = crate::librarysync::Presentations::default();
        loop {
            let Some(store) = store.upgrade() else { return };
            if let Some((client, session)) = store.client_session()
                && super::planner_enabled(&client)
                && let Ok(response) = send(&client, reqwest::Method::POST, "/v1/planner/computer/rehearsal", &json!({"lane_readiness":true, "readiness":crate::readiness::can_run()}))
                && let Ok(pending) = response.error_for_status().and_then(|response| response.json::<RehearsalRequests>())
                && !pending.requests.is_empty()
            {
                let sizes = DISPLAYS.lock().unwrap_or_else(|error| error.into_inner()).clone();
                let settings = Settings::load();
                let plain = rehearsal_setup(&settings, &sizes.physical, sizes.stage, false);
                let with_look = pending.requests.iter().any(|request| request.include_look)
                    .then(|| rehearsal_setup(&settings, &sizes.physical, sizes.stage, true));
                for RehearsalRequest { id, include_look, check, readiness } in pending.requests {
                    if !store.matches(&session) || !super::planner_enabled(&client) {
                        break;
                    }
                    if let Err(error) = wire::check_id(&id) {
                        eprintln!("warning: invalid Planner rehearsal ID: {error}");
                        continue;
                    }
                    if let Some(basis) = readiness {
                        let report = super::lane_readiness::readiness(&basis);
                        if store.matches(&session) && super::planner_enabled(&client) {
                            let _ = send(&client, reqwest::Method::PUT, &format!("/v1/planner/rehearsal/{id}/readiness"), &report);
                        }
                        continue;
                    }
                    if let Some(check) = check {
                        let lanes = super::lane_readiness::check(check, &client, &settings, &sizes.physical, &hashes);
                        if store.matches(&session) && super::planner_enabled(&client) {
                            let _ = send(&client, reqwest::Method::PUT, &format!("/v1/planner/rehearsal/{id}/lanes"), &json!({"lanes":lanes}));
                        }
                        continue;
                    }
                    let setup = if include_look { with_look.as_ref().unwrap_or(&plain) } else { &plain };
                    if send(&client, reqwest::Method::PUT, &format!("/v1/planner/rehearsal/{id}"), setup)
                        .is_ok_and(|response| matches!(response.status().as_u16(), 400 | 413 | 422))
                    {
                        let _ = send(&client, reqwest::Method::PUT, &format!("/v1/planner/rehearsal/{id}"), &plain);
                    }
                }
            }
            drop(store);
            std::thread::sleep(Duration::from_secs(6));
        }
    });
}

#[cfg(test)]
mod rehearsal_tests {
    use super::*;

    #[test]
    fn a_readiness_request_carries_the_lane_checks_basis() {
        let pending: RehearsalRequests = serde_json::from_value(json!({"requests": [
            {"id": "r1", "include_look": false, "readiness": {
                "revision": {"team": "t1", "service": "s1", "revision": 4},
                "list": {"id": "s1", "name": "Sunday", "items": []},
                "presentations": {}, "epoch": "e1", "space": null
            }},
            {"id": "r2", "include_look": true}
        ]})).unwrap();
        assert!(pending.requests[0].readiness.is_some() && pending.requests[0].check.is_none());
        assert!(pending.requests[1].readiness.is_none(), "older servers send no readiness");
    }

    #[test]
    fn rehearsal_returns_monitor_sizes_and_look_flags_without_local_paths() {
        let mut settings = Settings::default();
        settings.output_screen = Some(0);
        settings.main_look.template = Some("/private/local-template.bcog".into());
        settings.outputs.push(crate::settings::OutputCfg {
            id: "stream".into(), name: "Stream".into(), kind: "ndi".into(),
            transparent: true, ..Default::default()
        });
        settings.outputs.push(crate::settings::OutputCfg {
            id: "disabled".into(), enabled: false, ..Default::default()
        });
        let setup = rehearsal_setup(&settings, &[(3440, 1440)], None, true);
        assert_eq!(setup["screens"].as_array().unwrap().len(), 2);
        assert_eq!(setup["screens"][0]["width"], 3440);
        assert_eq!(setup["screens"][0]["has_template"], true);
        assert_eq!(setup["screens"][1]["width"], 1920);
        assert_eq!(setup["screens"][1]["transparent"], true);
        assert!(!setup.to_string().contains("local-template"));
    }
}
