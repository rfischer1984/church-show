//! Shared service templates in Settings and the existing New Service dialog.

use super::{SettingsData, SvcSection, Workspace, menus};
use crate::{
    oplist,
    teams::{self, Command, Reply, Template, TemplateDraft, TemplateSection, TemplateWeekly},
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;

type Scope = (crate::syncserver::ServerName, String, String);

#[derive(Default)]
struct Settings {
    scope: Option<Scope>,
    team_ids: Vec<String>,
    team: Option<String>,
    templates: Vec<Template>,
    selected: Option<String>,
    draft: Option<(Option<String>, TemplateDraft)>,
    busy: bool,
}

thread_local! {
    static SETTINGS: RefCell<Settings> = RefCell::new(Settings::default());
    static SERVICE_CHOICES: RefCell<Vec<Template>> = const { RefCell::new(Vec::new()) };
    /// New Service's teams, as listed after My Library.
    static SERVICE_TEAMS: RefCell<Vec<teams::Team>> = const { RefCell::new(Vec::new()) };
}

fn strings(names: impl Iterator<Item = String>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        names.map(SharedString::from).collect::<Vec<_>>(),
    ))
}

fn section_rows(sections: &[TemplateSection]) -> ModelRc<SvcSection> {
    ModelRc::new(VecModel::from(
        sections
            .iter()
            .map(|section| {
                let kind = section.kind();
                SvcSection {
                    name: section.name.clone().into(),
                    kind: kind.label().into(),
                    icon: kind.icon().into(),
                    lanes: "".into(),
                }
            })
            .collect::<Vec<_>>(),
    ))
}

pub(super) fn open(ws: &Workspace) {
    SETTINGS.with_borrow_mut(|s| s.draft = None);
    fill(ws);
    if teams::template_scope().is_some() {
        teams::check_soon();
    }
}

pub(super) fn fill(ws: &Workspace) {
    let scope = teams::template_scope();
    let directory = teams::view();
    let g = ws.global::<SettingsData>();
    SETTINGS.with_borrow_mut(|s| {
        if s.scope != scope {
            *s = Settings {
                scope,
                ..Settings::default()
            };
        }
        let team_ids: Vec<_> = directory.teams.iter().map(|t| t.id.clone()).collect();
        if s.team.as_ref().is_none_or(|team| !team_ids.contains(team)) {
            s.team = directory
                .active_team
                .filter(|id| team_ids.contains(id))
                .or_else(|| team_ids.first().cloned());
            s.selected = None;
            s.draft = None;
        }
        s.team_ids = team_ids;
        let team_index = s
            .team
            .as_ref()
            .and_then(|id| s.team_ids.iter().position(|t| t == id));
        let shared = s.team.as_deref().and_then(teams::template_directory);
        let available = shared.is_some();
        let manage = shared.as_ref().is_some_and(|d| d.can_manage);
        s.templates = shared.map(|d| d.templates).unwrap_or_default();
        if s.selected
            .as_ref()
            .is_none_or(|id| !s.templates.iter().any(|t| &t.id == id))
        {
            s.selected = s.templates.first().map(|t| t.id.clone());
        }
        let template_index = s
            .selected
            .as_ref()
            .and_then(|id| s.templates.iter().position(|t| &t.id == id));
        g.set_template_teams(strings(directory.teams.into_iter().map(|t| t.name)));
        g.set_template_team_index(team_index.map_or(-1, |i| i as i32));
        g.set_template_names(strings(s.templates.iter().map(|t| t.draft.name.clone())));
        g.set_template_index(template_index.map_or(-1, |i| i as i32));
        g.set_templates_available(available);
        g.set_templates_manage(manage);
        g.set_template_busy(s.busy);
        g.set_template_editing(s.draft.is_some());
        let selected = template_index.map(|i| &s.templates[i].draft);
        if s.draft.is_none() {
            show_draft(&g, selected);
        }
    });
}

fn show_draft(g: &SettingsData, draft: Option<&TemplateDraft>) {
    g.set_template_name(draft.map(|d| d.name.as_str()).unwrap_or_default().into());
    g.set_template_sections(section_rows(
        draft.map(|d| d.sections.as_slice()).unwrap_or_default(),
    ));
    let weekly = draft.and_then(|d| d.weekly.as_ref());
    g.set_template_weekday(weekly.map_or(0, |w| w.weekday.into()));
    g.set_template_time(weekly.map_or("10:30", |w| w.time.as_str()).into());
}

fn edit_sections(ws: &Workspace, refill: bool, edit: impl FnOnce(&mut Vec<TemplateSection>)) {
    SETTINGS.with_borrow_mut(|s| {
        if let Some((_, draft)) = s.draft.as_mut() {
            edit(&mut draft.sections);
            if refill {
                ws.global::<SettingsData>()
                    .set_template_sections(section_rows(&draft.sections));
            }
        }
    });
}

fn run(ws: &Workspace, command: Command, scope: Scope) {
    let g = ws.global::<SettingsData>();
    SETTINGS.with_borrow_mut(|s| s.busy = true);
    g.set_template_busy(true);
    let result_scope = scope.clone();
    menus::background(
        ws,
        move || {
            anyhow::ensure!(
                teams::template_scope().as_ref() == Some(&scope),
                "The Team Library account changed."
            );
            teams::execute(command)
        },
        move |ws, result| {
            if teams::template_scope().as_ref() != Some(&result_scope) {
                fill(ws);
                return;
            }
            SETTINGS.with_borrow_mut(|s| {
                s.busy = false;
                if let Ok(reply) = &result {
                    s.draft = None;
                    s.selected = match reply {
                        Reply::Template(template) => Some(template.id.clone()),
                        _ => None,
                    };
                }
            });
            fill(ws);
            if let Err(error) = result {
                super::fail(ws, error.to_string());
            }
        },
    );
}

pub(super) fn wire(ws: &Workspace) {
    let g = ws.global::<SettingsData>();
    let weak = ws.as_weak();
    g.on_template_pick_team(move |index| {
        let Some(ws) = weak.upgrade() else { return };
        SETTINGS.with_borrow_mut(|s| {
            s.team = s.team_ids.get(index as usize).cloned();
            s.selected = None;
        });
        fill(&ws);
    });
    let weak = ws.as_weak();
    g.on_template_pick(move |index| {
        let Some(ws) = weak.upgrade() else { return };
        SETTINGS.with_borrow_mut(|s| {
            s.selected = s.templates.get(index as usize).map(|t| t.id.clone())
        });
        fill(&ws);
    });
    let weak = ws.as_weak();
    g.on_template_edit(move |new| {
        let Some(ws) = weak.upgrade() else { return };
        SETTINGS.with_borrow_mut(|s| {
            let form = if new {
                Some((
                    None,
                    TemplateDraft {
                        sections: oplist::DEFAULT_SECTIONS
                            .iter()
                            .map(|(name, kind)| TemplateSection {
                                name: (*name).into(),
                                kind: kind.key().into(),
                            })
                            .collect(),
                        ..TemplateDraft::default()
                    },
                ))
            } else {
                s.templates
                    .iter()
                    .find(|t| Some(&t.id) == s.selected.as_ref())
                    .map(|t| (Some(t.id.clone()), t.draft.clone()))
            };
            if let Some((_, draft)) = &form {
                show_draft(&ws.global::<SettingsData>(), Some(draft));
            }
            s.draft = form;
        });
        fill(&ws);
    });
    let weak = ws.as_weak();
    g.on_template_cancel(move || {
        let Some(ws) = weak.upgrade() else { return };
        SETTINGS.with_borrow_mut(|s| s.draft = None);
        fill(&ws);
    });
    let weak = ws.as_weak();
    g.on_template_section_change(move |index, name| {
        let Some(ws) = weak.upgrade() else { return };
        edit_sections(&ws, false, |sections| {
            if let Some(section) = sections.get_mut(index as usize) {
                section.name = name.trim().to_owned();
            }
        });
    });
    let weak = ws.as_weak();
    g.on_template_section_kind(move |index| {
        let Some(ws) = weak.upgrade() else { return };
        edit_sections(&ws, true, |sections| {
            if let Some(section) = sections.get_mut(index as usize) {
                let kinds = oplist::SectionKind::ALL;
                let current = kinds
                    .iter()
                    .position(|kind| *kind == section.kind())
                    .unwrap_or(0);
                section.kind = kinds[(current + 1) % kinds.len()].key().into();
            }
        });
    });
    let weak = ws.as_weak();
    g.on_template_section_move(move |index, by| {
        let Some(ws) = weak.upgrade() else { return };
        edit_sections(&ws, true, |sections| {
            let (from, to) = (index as usize, (index + by) as usize);
            if from < sections.len() && to < sections.len() {
                sections.swap(from, to);
            }
        });
    });
    let weak = ws.as_weak();
    g.on_template_section_remove(move |index| {
        let Some(ws) = weak.upgrade() else { return };
        edit_sections(&ws, true, |sections| {
            if (index as usize) < sections.len() {
                sections.remove(index as usize);
            }
        });
    });
    let weak = ws.as_weak();
    g.on_template_section_add(move |name| {
        let Some(ws) = weak.upgrade() else { return };
        let name = name.trim();
        if !name.is_empty() {
            edit_sections(&ws, true, |sections| {
                sections.push(TemplateSection {
                    name: name.into(),
                    kind: oplist::SectionKind::guess(name).key().into(),
                });
            });
        }
    });
    let weak = ws.as_weak();
    g.on_template_save(move || {
        let Some(ws) = weak.upgrade() else { return };
        let selection =
            SETTINGS.with_borrow(|s| Some((s.scope.clone()?, s.team.clone()?, s.draft.clone()?)));
        let Some((scope, team, (id, mut draft))) = selection else {
            return;
        };
        let g = ws.global::<SettingsData>();
        draft.name = g.get_template_name().trim().to_owned();
        if draft.name.is_empty() || draft.sections.iter().any(|s| s.name.is_empty()) {
            return super::fail(&ws, "Give the template and its sections a name.");
        }
        draft.weekly = match g.get_template_weekday() {
            0 => None,
            weekday => {
                let Some(time) = oplist::clock(g.get_template_time().trim()) else {
                    return super::fail(&ws, "Enter the start time, for example 10:30.");
                };
                Some(TemplateWeekly {
                    weekday: weekday as u8,
                    time,
                })
            }
        };
        run(
            &ws,
            Command::SaveTemplate {
                team,
                id,
                draft,
                operation_id: None,
            },
            scope,
        );
    });
    let weak = ws.as_weak();
    g.on_template_remove(move || {
        let Some(ws) = weak.upgrade() else { return };
        let selected = SETTINGS.with_borrow(|s| {
            let id = s.selected.clone()?;
            let name = s.templates.iter().find(|t| t.id == id)?.draft.name.clone();
            Some((s.scope.clone()?, s.team.clone()?, id, name))
        });
        if let Some((scope, team, id, name)) = selected {
            menus::ask(
                &ws,
                &format!("Delete “{name}”? Services already made from it will stay."),
                "Delete",
                move |ws| {
                    run(ws, Command::DeleteTemplate { team, id }, scope);
                },
            );
        }
    });
}

pub(super) fn new_service_options(ws: &Workspace, fallback_name: &str) {
    refresh_service_libraries(ws, true);
    refresh_service_options(ws, fallback_name, true);
    if teams::template_scope().is_some() && ws.get_svc_templates().row_count() == 0 {
        teams::check_soon();
    }
}

pub(super) fn service_options_changed(ws: &Workspace, fallback_name: &str) {
    refresh_service_libraries(ws, false);
    refresh_service_options(ws, fallback_name, false);
}

fn choice(templates: &[Template], index: i32) -> Option<&Template> {
    let index = usize::try_from(index).ok()?.checked_sub(1)?;
    templates.get(index)
}

fn refreshed_index(current: Option<&Template>, next: &[Template], choose_first: bool) -> i32 {
    if choose_first {
        return i32::from(!next.is_empty());
    }
    current
        .and_then(|current| {
            next.iter().position(|template| {
                template.id == current.id && template.team_id == current.team_id
            })
        })
        .map_or(0, |index| index as i32 + 1)
}

/// The team whose library New Service has picked (None: My Library).
pub(super) fn service_team(ws: &Workspace) -> Option<String> {
    let index = usize::try_from(ws.get_svc_library_index()).ok()?.checked_sub(1)?;
    SERVICE_TEAMS.with_borrow(|teams| teams.get(index).map(|team| team.id.clone()))
}

pub(super) fn pick_service_library(ws: &Workspace, index: i32, fallback_name: &str) {
    ws.set_svc_library_index(index);
    // Each team has its own templates.
    refresh_service_options(ws, fallback_name, true);
}

/// The libraries a service can go to. It opens on the one new services go to (the account menu's New Services).
fn refresh_service_libraries(ws: &Workspace, opening: bool) {
    let picked = if opening { teams::default_team() } else { service_team(ws) };
    let latest = teams::view().teams;
    ws.set_svc_library_index(library_index(&latest, picked.as_deref()));
    if opening || SERVICE_TEAMS.with_borrow(|old| *old != latest) {
        ws.set_svc_libraries(strings(
            (!latest.is_empty())
                .then(|| "My Library".to_owned())
                .into_iter()
                .chain(latest.iter().map(|team| team.name.clone())),
        ));
        SERVICE_TEAMS.replace(latest);
    }
}

fn library_index(teams: &[teams::Team], picked: Option<&str>) -> i32 {
    teams.iter().position(|team| Some(team.id.as_str()) == picked).map_or(0, |at| at as i32 + 1)
}

fn refresh_service_options(ws: &Workspace, fallback_name: &str, opening: bool) {
    let latest = service_team(ws)
        .as_deref()
        .and_then(teams::template_directory)
        .map(|directory| directory.templates)
        .unwrap_or_default();
    let previous = SERVICE_CHOICES.with_borrow(|previous| {
        (opening || *previous != latest).then(|| {
            (
                previous.is_empty(),
                (!opening)
                    .then(|| choice(previous, ws.get_svc_template_index()).cloned())
                    .flatten(),
            )
        })
    });
    let Some((was_empty, before)) = previous else {
        return;
    };
    let index = refreshed_index(before.as_ref(), &latest, opening || was_empty);
    let after = choice(&latest, index);
    update_suggestions(ws, before.as_ref(), after, fallback_name);
    ws.set_svc_templates(strings(
        (!latest.is_empty())
            .then(|| "No template".to_owned())
            .into_iter()
            .chain(latest.iter().map(|t| t.draft.name.clone())),
    ));
    SERVICE_CHOICES.replace(latest);
    ws.set_svc_template_index(index);
}

pub(super) fn selected_service_template(ws: &Workspace) -> Option<Template> {
    if ws.get_svc_day() == 14 {
        return None;
    }
    SERVICE_CHOICES.with_borrow(|templates| choice(templates, ws.get_svc_template_index()).cloned())
}

pub(super) fn pick_service_template(ws: &Workspace, index: i32, fallback_name: &str) {
    let (before, after) = SERVICE_CHOICES.with_borrow(|templates| {
        (
            choice(templates, ws.get_svc_template_index()).cloned(),
            choice(templates, index).cloned(),
        )
    });
    update_suggestions(ws, before.as_ref(), after.as_ref(), fallback_name);
    ws.set_svc_template_index(index);
}

fn replace_default(current: &str, old: &str, new: &str) -> Option<SharedString> {
    (current == old && old != new).then(|| new.into())
}

fn update_suggestions(
    ws: &Workspace,
    before: Option<&Template>,
    after: Option<&Template>,
    fallback_name: &str,
) {
    let name = |template: &Template| template.draft.name.clone();
    let before_name = before.map(name).unwrap_or_else(|| fallback_name.to_owned());
    let after_name = after.map(name).unwrap_or_else(|| fallback_name.to_owned());
    if let Some(name) = replace_default(&ws.get_new_name(), &before_name, &after_name) {
        ws.set_new_name(name);
    }
    let time = |template: &Template| {
        template
            .draft
            .weekly
            .as_ref()
            .map(|weekly| weekly.time.clone())
    };
    let before_time = before.and_then(time).unwrap_or_else(|| "10:30".to_owned());
    let after_time = after.and_then(time).unwrap_or_else(|| "10:30".to_owned());
    if let Some(time) = replace_default(&ws.get_svc_time(), &before_time, &after_time) {
        ws.set_svc_time(time);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(id: &str, name: &str) -> Template {
        Template {
            id: id.into(),
            team_id: "worship".into(),
            owner_id: "owner".into(),
            draft: TemplateDraft {
                name: name.into(),
                ..TemplateDraft::default()
            },
        }
    }

    #[test]
    fn a_new_service_opens_on_the_library_new_services_go_to() {
        let team = |id: &str| teams::Team { id: id.into(), name: id.into(), lead: false };
        let teams = [team("music"), team("worship")];
        assert_eq!(library_index(&teams, None), 0, "My Library");
        assert_eq!(library_index(&teams, Some("worship")), 2);
        assert_eq!(library_index(&teams, Some("left")), 0, "a team you're no longer in");
    }

    #[test]
    fn refreshing_picker_keeps_ids_through_rename_and_order_changes_and_clears_deletion() {
        let selected = template("first", "A service");
        let renamed = template("first", "Z service");
        let other = template("other", "Other");
        assert_eq!(
            refreshed_index(Some(&selected), &[other.clone(), renamed], false),
            2
        );
        assert_eq!(refreshed_index(Some(&selected), &[other], false), 0);
    }

    #[test]
    fn updating_template_defaults_preserves_custom_titles_and_times() {
        assert_eq!(
            replace_default("A service", "A service", "Z service").unwrap(),
            "Z service"
        );
        assert_eq!(replace_default("10:30", "10:30", "11:00").unwrap(), "11:00");
        assert!(replace_default("My title", "A service", "Z service").is_none());
        assert!(replace_default("12:20", "10:30", "11:00").is_none());
    }
}
