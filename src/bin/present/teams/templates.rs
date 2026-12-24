//! Shared Planner service templates. Instantiation uses ordinary Team Library saves.

use super::wire::{check_id, http_status, write_request};
use crate::{
    oplist::{self, Entry, SectionKind},
    sync_client::Client,
};
use anyhow::Result;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub name: String,
    #[serde(default = "other")]
    pub kind: String,
}

fn other() -> String {
    "other".to_owned()
}

impl Section {
    pub fn kind(&self) -> SectionKind {
        SectionKind::parse(&self.kind).unwrap_or(SectionKind::Other)
    }

    pub fn entry(&self) -> Entry {
        let mut entry = oplist::section_of_kind(&self.name, self.kind());
        entry
            .extra
            .insert("sid".into(), churchshow::doc::new_id().into());
        entry
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Weekly {
    pub weekday: u8,
    pub time: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub name: String,
    pub sections: Vec<Section>,
    pub weekly: Option<Weekly>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    pub id: String,
    pub team_id: String,
    pub owner_id: String,
    #[serde(flatten)]
    pub draft: Draft,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Directory {
    pub templates: Vec<Template>,
    pub can_manage: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct CreateAttempt {
    pub draft: Draft,
    pub operation_id: String,
}

fn path(team: &str, id: Option<&str>) -> Result<String> {
    check_id(team)?;
    let root = format!("/v1/teams/{team}/templates");
    if let Some(id) = id {
        check_id(id)?;
        Ok(format!("{root}/{id}"))
    } else {
        Ok(root)
    }
}

pub(super) fn list(client: &Client, team: &str) -> Result<Option<Directory>> {
    let response = match write_request::<Directory>(client, Method::GET, &path(team, None)?, None) {
        Ok(directory) => directory,
        // The server before Planner has no templates endpoint.
        Err(error) if matches!(http_status(&error), Some(404 | 405)) => return Ok(None),
        Err(error) => return Err(error),
    };
    for template in &response.templates {
        validate_identity(template, team)?;
    }
    Ok(Some(response))
}

fn validate_identity(template: &Template, team: &str) -> Result<()> {
    check_id(&template.id)?;
    anyhow::ensure!(
        template.team_id == team,
        "SuiteSpot returned a template from another team."
    );
    Ok(())
}

pub(super) fn save(
    client: &Client,
    team: &str,
    id: Option<&str>,
    draft: Draft,
    operation_id: Option<&str>,
) -> Result<Template> {
    let method = if id.is_some() {
        Method::PUT
    } else {
        Method::POST
    };
    let mut body = serde_json::to_value(draft)?;
    if id.is_none() {
        let key = operation_id
            .ok_or_else(|| anyhow::anyhow!("The template creation needs an operation ID."))?;
        check_id(key)?;
        body["operation_id"] = key.into();
    }
    let saved = write_request(client, method, &path(team, id)?, Some(body))?;
    validate_identity(&saved, team)?;
    anyhow::ensure!(
        id.is_none_or(|id| saved.id == id),
        "SuiteSpot returned a different template."
    );
    Ok(saved)
}

pub(super) fn remove(client: &Client, team: &str, id: &str) -> Result<()> {
    write_request::<Value>(client, Method::DELETE, &path(team, Some(id))?, None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_contract_round_trips_and_instantiates_ordinary_sections() {
        let template: Template = serde_json::from_value(serde_json::json!({
            "id": "template-1", "team_id": "worship", "owner_id": "organizer",
            "name": "Sunday Morning",
            "sections": [{"name": "Songs", "kind": "worship"}, {"name": "Closing"}],
            "weekly": {"weekday": 7, "time": "10:30"}
        }))
        .unwrap();
        let first: Vec<_> = template.draft.sections.iter().map(Section::entry).collect();
        let second = template.draft.sections[0].entry();
        assert_eq!(first[0].src, "section:Songs");
        assert_eq!(first[0].extra["kind"], "worship");
        assert_eq!(first[1].extra["kind"], "other");
        assert_ne!(first[0].extra["sid"], second.extra["sid"]);
        assert_eq!(
            serde_json::to_value(template.draft).unwrap()["weekly"]["time"],
            "10:30"
        );
    }
}
