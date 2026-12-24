//! Team Library protocol. Requests use the existing Church Show bearer client.

use super::assets::Body;
use crate::sync_client::{Client, Refused};
use anyhow::Result;
use reqwest::Method;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Owner,
    Edit,
    Comment,
    #[default]
    View,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    pub id: String,
    pub name: String,
    pub lead: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub lead: bool,
    #[serde(default)]
    pub permission: Permission,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Permissions {
    pub members: Vec<Member>,
    pub owner_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Comment {
    pub id: String,
    pub parent_id: Option<String>,
    pub section_id: Option<String>,
    pub item_id: Option<String>,
    pub author_id: String,
    pub author_name: String,
    pub text: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Comments {
    pub comments: Vec<Comment>,
    pub unread: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Version {
    pub revision: i64,
    pub updated_at: i64,
    pub updated_by: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Activity {
    pub id: String,
    pub display_name: String,
    pub action: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Directory {
    pub teams: Vec<Team>,
    pub user_id: String,
    pub admin: bool,
    pub epoch: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Service {
    pub id: String,
    pub team_id: String,
    pub owner_id: String,
    pub owner_name: String,
    pub permission: Permission,
    pub revision: i64,
    pub updated_at: i64,
    pub updated_by: String,
    #[serde(default)]
    pub editors: Vec<String>,
    pub body: Body,
    pub refs: Vec<String>,
}

/// IDs are single path segments. Refuse delimiters before passing a path to the bearer client.
pub(super) fn check_id(id: &str) -> Result<()> {
    anyhow::ensure!(
        !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
        "Invalid Team Library identifier."
    );
    Ok(())
}

#[derive(Debug)]
pub(super) struct RequestError {
    refusal: Refused,
    status: Option<u16>,
    suite_error: bool,
}

impl From<Refused> for RequestError {
    fn from(refusal: Refused) -> Self {
        Self {
            refusal,
            status: None,
            suite_error: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rejection {
    Permanent,
    ExpiredBase,
}

pub(super) fn upload_rejection(error: &anyhow::Error) -> Option<Rejection> {
    let error = error.downcast_ref::<RequestError>()?;
    matches!(error.status, Some(400 | 413 | 415 | 422 | 507)).then_some(Rejection::Permanent)
}

pub(super) fn write_rejection(error: &anyhow::Error, replaying: bool) -> Option<Rejection> {
    let error = error.downcast_ref::<RequestError>()?;
    // SuiteSpot reaches these checks only after looking up the original operation.
    // They can therefore prove rejection even when the first response was lost.
    if error.suite_error
        && let Refused::Other(message) = &error.refusal
    {
        match (error.status, message.as_str()) {
            (
                Some(409),
                "That base version is no longer available. Refresh the service before saving again.",
            ) => {
                return Some(Rejection::ExpiredBase);
            }
            (
                Some(400),
                "You don't have access to a file used by this service."
                | "That service is too large.",
            ) => {
                return Some(Rejection::Permanent);
            }
            _ => {}
        }
    }
    if replaying {
        return None;
    }
    matches!(
        error.status,
        Some(400 | 403 | 404 | 409 | 410 | 413 | 415 | 422)
    )
    .then_some(Rejection::Permanent)
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.refusal {
            Refused::SignedOut(message) | Refused::Other(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for RequestError {}

pub(super) fn http_status(error: &anyhow::Error) -> Option<u16> {
    error.downcast_ref::<RequestError>()?.status
}

pub(super) fn signed_out(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<RequestError>()
        .is_some_and(|e| matches!(e.refusal, Refused::SignedOut(_)))
}

/// A readable personal shared-space blob can still need an upload grant.
pub(super) fn may_attach(client: &Client, hash: &str) -> Result<bool> {
    use crate::sync_client::offline;
    use std::time::Duration;
    let response = client.http(Duration::from_secs(30))
        .map_err(anyhow::Error::msg)?
        .head(format!("{}/v1/blobs/{hash}/team-attachment", client.server))
        .bearer_auth(client.token.as_deref().unwrap_or_default())
        .send()
        .map_err(|error| anyhow::Error::msg(offline(&error)))?;
    match response.status().as_u16() {
        200 | 204 => Ok(true),
        404 => Ok(false),
        _ => Err(response_error(response).into()),
    }
}

pub(super) fn claim_upload(client: &Client, path: &std::path::Path, hash: &str) -> Result<()> {
    use crate::sync_client::offline;
    use std::time::Duration;
    let file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let response = client.http(Duration::from_secs(60 + size / 250_000))
        .map_err(anyhow::Error::msg)?
        .put(format!("{}/v1/blobs/{hash}", client.server))
        .bearer_auth(client.token.as_deref().unwrap_or_default())
        .body(reqwest::blocking::Body::sized(file, size))
        .send()
        .map_err(|error| anyhow::Error::msg(offline(&error)))?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(response_error(response).into())
    }
}

fn response_error(response: reqwest::blocking::Response) -> RequestError {
    let code = response.status().as_u16();
    let message = response
        .json::<Value>()
        .ok()
        .and_then(|value| value["error"].as_str().map(str::to_owned));
    let suite_error = message.is_some();
    let message = message.unwrap_or_else(|| crate::sync_client::not_ours(code));
    RequestError {
        refusal: if code == 401 {
            Refused::SignedOut(message)
        } else {
            Refused::Other(message)
        },
        status: Some(code),
        suite_error,
    }
}

/// Service mutations need the exact response status to distinguish recovery
/// from an ambiguous write. Successful responses with unreadable bodies remain ambiguous.
pub(super) fn write_request<T: DeserializeOwned>(
    client: &Client,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<T> {
    use crate::sync_client::offline;
    use std::time::Duration;
    let mut request = client.http(Duration::from_secs(60))
        .map_err(anyhow::Error::msg)?
        .request(method, format!("{}{path}", client.server))
        .bearer_auth(client.token.as_deref().unwrap_or_default());
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request
        .send()
        .map_err(|error| anyhow::Error::msg(offline(&error)))?;
    if !response.status().is_success() {
        return Err(response_error(response).into());
    }
    let body = response
        .text()
        .map_err(|error| anyhow::Error::msg(offline(&error)))?;
    Ok(serde_json::from_str(if body.is_empty() {
        "null"
    } else {
        &body
    })?)
}

pub(super) fn request<T: DeserializeOwned>(
    client: &Client,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> Result<T> {
    client
        .request(method, path, body)
        .map_err(|e| RequestError::from(e).into())
}

pub(super) const TEAMS: &str = "/v1/teams";

pub(super) fn directory(client: &Client) -> Result<Directory> {
    request(client, Method::GET, TEAMS, None)
}

fn team_path(team: &str) -> Result<String> {
    check_id(team)?;
    Ok(format!("{TEAMS}/{team}"))
}

fn services_path(team: &str) -> Result<String> {
    Ok(format!("{}/services", team_path(team)?))
}

fn service_path(team: &str, service: &str) -> Result<String> {
    check_id(service)?;
    Ok(format!("{}/{service}", services_path(team)?))
}

pub(super) fn services(client: &Client, team: &str) -> Result<Vec<Service>> {
    #[derive(Deserialize)]
    struct Answer {
        services: Vec<Service>,
    }
    Ok(request::<Answer>(client, Method::GET, &services_path(team)?, None)?.services)
}

pub(super) fn save(
    client: &Client,
    team: &str,
    service: &str,
    operation_id: &str,
    base_revision: Option<i64>,
    body: &Body,
) -> Result<Service> {
    let mut data = json!({ "operation_id": operation_id, "body": body, "refs": body.refs() });
    let (method, path) = match base_revision {
        Some(revision) => {
            data["base_revision"] = revision.into();
            (Method::PUT, service_path(team, service)?)
        }
        None => {
            data["id"] = service.into();
            (Method::POST, services_path(team)?)
        }
    };
    write_request(client, method, &path, Some(data))
}

pub(super) fn delete(client: &Client, team: &str, service: &str) -> Result<()> {
    write_request::<Value>(client, Method::DELETE, &service_path(team, service)?, None)?;
    Ok(())
}

#[derive(Debug, Clone)]
pub enum Command {
    SaveTemplate {
        team: String,
        id: Option<String>,
        draft: super::templates::Draft,
        /// Set by the worker after durably reserving this exact create.
        operation_id: Option<String>,
    },
    DeleteTemplate {
        team: String,
        id: String,
    },
    Members {
        team: String,
    },
    Candidates {
        team: String,
    },
    PutMember {
        team: String,
        user: String,
        lead: bool,
    },
    RemoveMember {
        team: String,
        user: String,
    },
    Permissions {
        team: String,
        service: String,
    },
    SetPermission {
        team: String,
        service: String,
        user: String,
        permission: Permission,
    },
    TransferOwnership {
        team: String,
        service: String,
        user: String,
    },
    Comments {
        team: String,
        service: String,
    },
    PostComment {
        team: String,
        service: String,
        id: String,
        parent_id: Option<String>,
        section_id: Option<String>,
        item_id: Option<String>,
        text: String,
    },
    MarkRead {
        team: String,
        service: String,
        through: String,
    },
    Versions {
        team: String,
        service: String,
    },
    Restore {
        team: String,
        service: String,
        revision: i64,
        operation_id: String,
    },
    Activity {
        team: String,
        service: String,
    },
    Move {
        team: String,
        service: String,
        destination: String,
    },
}

#[derive(Debug, Clone)]
pub enum Reply {
    Template(super::templates::Template),
    Done,
    Members(Vec<Member>),
    Permissions(Permissions),
    Comments(Comments),
    Versions(Vec<Version>),
    Activity(Vec<Activity>),
}

impl Command {
    /// A service mutation which must follow its queued saves.
    pub(super) fn needs_flushed_service(&self) -> Option<&str> {
        match self {
            Self::TransferOwnership { service, .. }
            | Self::Restore { service, .. }
            | Self::Move { service, .. } => Some(service),
            _ => None,
        }
    }

    pub(super) fn execute(self, client: &Client) -> Result<Reply> {
        use Command::*;
        #[derive(Deserialize)]
        struct MembersAnswer {
            members: Vec<Member>,
        }
        #[derive(Deserialize)]
        struct VersionsAnswer {
            versions: Vec<Version>,
        }
        #[derive(Deserialize)]
        struct ActivityAnswer {
            events: Vec<self::Activity>,
        }

        let get = Method::GET;
        let post = Method::POST;
        let put = Method::PUT;
        let done = |method, path: String, body| {
            request::<Value>(client, method, &path, body).map(|_| Reply::Done)
        };
        match self {
            SaveTemplate {
                team,
                id,
                draft,
                operation_id,
            } => {
                super::templates::save(client, &team, id.as_deref(), draft, operation_id.as_deref())
                    .map(Reply::Template)
            }
            DeleteTemplate { team, id } => {
                super::templates::remove(client, &team, &id).map(|()| Reply::Done)
            }
            Members { ref team } | Candidates { ref team } => {
                let resource = if matches!(self, Candidates { .. }) {
                    "candidates"
                } else {
                    "members"
                };
                Ok(Reply::Members(
                    request::<MembersAnswer>(
                        client,
                        get,
                        &format!("{}/{resource}", team_path(team)?),
                        None,
                    )?
                    .members,
                ))
            }
            PutMember { team, user, lead } => {
                check_id(&user)?;
                done(
                    put,
                    format!("{}/members/{user}", team_path(&team)?),
                    Some(json!({ "lead": lead })),
                )
            }
            RemoveMember { team, user } => {
                check_id(&user)?;
                done(
                    Method::DELETE,
                    format!("{}/members/{user}", team_path(&team)?),
                    None,
                )
            }
            Permissions { team, service } => request(
                client,
                get,
                &format!("{}/permissions", service_path(&team, &service)?),
                None,
            )
            .map(Reply::Permissions),
            SetPermission {
                team,
                service,
                user,
                permission,
            } => {
                anyhow::ensure!(
                    permission != Permission::Owner,
                    "Use Transfer ownership to change the Owner."
                );
                done(
                    put,
                    format!("{}/permissions", service_path(&team, &service)?),
                    Some(json!({ "user_id": user, "permission": permission })),
                )
            }
            TransferOwnership {
                team,
                service,
                user,
            } => done(
                post,
                format!("{}/owner", service_path(&team, &service)?),
                Some(json!({ "user_id": user })),
            ),
            Comments { team, service } => request(
                client,
                get,
                &format!("{}/comments", service_path(&team, &service)?),
                None,
            )
            .map(Reply::Comments),
            PostComment {
                team,
                service,
                id,
                parent_id,
                section_id,
                item_id,
                text,
            } => {
                let data = json!({ "id": id, "parent_id": parent_id, "section_id": section_id, "item_id": item_id, "text": text });
                done(
                    post,
                    format!("{}/comments", service_path(&team, &service)?),
                    Some(data),
                )
            }
            MarkRead {
                team,
                service,
                through,
            } => {
                check_id(&through)?;
                done(
                    post,
                    format!("{}/comments/read", service_path(&team, &service)?),
                    Some(json!({ "through": through })),
                )
            }
            Versions { team, service } => Ok(Reply::Versions(
                request::<VersionsAnswer>(
                    client,
                    get,
                    &format!("{}/versions", service_path(&team, &service)?),
                    None,
                )?
                .versions,
            )),
            Restore {
                team,
                service,
                revision,
                operation_id,
            } => done(
                post,
                format!(
                    "{}/versions/{revision}/restore",
                    service_path(&team, &service)?
                ),
                Some(json!({ "operation_id": operation_id })),
            ),
            Activity { team, service } => Ok(Reply::Activity(
                request::<ActivityAnswer>(
                    client,
                    get,
                    &format!("{}/activity", service_path(&team, &service)?),
                    None,
                )?
                .events,
            )),
            Move {
                team,
                service,
                destination,
            } => done(
                post,
                format!("{}/move", service_path(&team, &service)?),
                Some(json!({ "team_id": destination })),
            ),
        }
    }
}

#[cfg(test)]
mod rejection_tests {
    use super::{Refused, Rejection, RequestError, upload_rejection, write_rejection};

    fn answer(status: u16, message: &str, suite_error: bool) -> anyhow::Error {
        RequestError {
            refusal: Refused::Other(message.into()),
            status: Some(status),
            suite_error,
        }
        .into()
    }

    #[test]
    fn upload_limits_and_quota_are_terminal_before_any_service_write() {
        for status in [413, 507] {
            let error = answer(status, "Upload rejected", false);
            assert_eq!(upload_rejection(&error), Some(Rejection::Permanent));
            assert_eq!(write_rejection(&error, true), None);
        }
    }

    #[test]
    fn only_a_definitive_outcome_can_advance_the_sealed_operation() {
        for status in [400, 403, 404, 409, 413, 422] {
            let error = answer(status, "Write rejected", true);
            assert_eq!(write_rejection(&error, false), Some(Rejection::Permanent));
            assert_eq!(write_rejection(&error, true), None);
        }
        for status in [401, 408, 425, 429, 500, 502, 503, 504] {
            let error = answer(status, "Try again", true);
            assert_eq!(upload_rejection(&error), None);
            assert_eq!(write_rejection(&error, false), None);
            assert_eq!(write_rejection(&error, true), None);
        }
        let size = "That service is too large.";
        assert_eq!(
            write_rejection(&answer(400, size, true), true),
            Some(Rejection::Permanent)
        );
        assert_eq!(write_rejection(&answer(400, size, false), true), None);
        let no_grant = "You don't have access to a file used by this service.";
        assert_eq!(
            write_rejection(&answer(400, no_grant, true), true),
            Some(Rejection::Permanent)
        );
        assert_eq!(write_rejection(&answer(400, no_grant, false), true), None);
        let expired =
            "That base version is no longer available. Refresh the service before saving again.";
        assert_eq!(
            write_rejection(&answer(409, expired, true), true),
            Some(Rejection::ExpiredBase)
        );
        assert_eq!(write_rejection(&answer(409, expired, false), true), None);
        assert_eq!(
            write_rejection(&anyhow::anyhow!("Response lost"), false),
            None
        );
    }
}
