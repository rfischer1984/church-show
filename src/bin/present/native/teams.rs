//! Native Team Library selector and service collaboration panel.

use super::menus::{self, Then, Ui};
use super::{State, TeamAvatar, TeamPanelRow, TeamsData, Workspace};
use crate::proxy::Proxy;
use crate::syncserver::ServerName;
use crate::teams::{self, Command, Comment, Comments, Member, Permission, Reply};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

type Menu = Vec<(String, Option<Then>)>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Service {
    team: String,
    id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Target {
    section: Option<String>,
    item: Option<String>,
}

impl Target {
    fn contains(&self, comment: &Comment) -> bool {
        if let Some(item) = &self.item {
            return comment.item_id.as_ref() == Some(item);
        }
        match &self.section {
            Some(section) => {
                comment.section_id.as_ref() == Some(section) && comment.item_id.is_none()
            }
            None => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Panel {
    Permissions(Service),
    Comments(Service, Target),
    Versions(Service),
    Move { id: String, from: Option<String> },
    Members(String),
}

#[derive(Default)]
struct PanelState {
    account_scope: Option<(ServerName, String)>,
    sync_error: Option<String>,
    libraries: Vec<teams::Team>,
    panel: Option<Panel>,
    generation: u64,
    reply: Option<String>,
    comments: Vec<Comment>,
    member_leads: HashMap<String, bool>,
}

thread_local! {
    static VIEW: RefCell<PanelState> = RefCell::new(PanelState::default());
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

pub(super) fn selected_team() -> Option<String> {
    teams::active_team()
}

fn service(src: &str) -> Option<Service> {
    let id = src.strip_prefix("op:")?;
    Some(Service {
        team: teams::team_of(id)?,
        id: id.to_owned(),
    })
}

pub(super) fn row_access(src: &str) -> (bool, i32) {
    if let Some(path) = src.strip_prefix("file:") {
        return (!teams::can_edit_file(std::path::Path::new(path)), 0);
    }
    let Some(id) = src.strip_prefix("op:") else {
        return (false, 0);
    };
    (
        !teams::can_edit_service(id),
        teams::unread(id).min(i32::MAX as u64) as i32,
    )
}

pub(super) fn service_actions(ui: &Ui, src: &str) -> Menu {
    let Some(id) = src.strip_prefix("op:") else {
        return vec![];
    };
    let mut items = Vec::new();
    let team = service(src);
    if let Some(service) = &team {
        if teams::capabilities(id).can_manage_permissions {
            items.push(open_action(
                ui,
                "Permissions…",
                Panel::Permissions(service.clone()),
                "",
            ));
        }
        items.push(comment_action(ui, service.clone(), Target::default(), ""));
        items.push(open_action(
            ui,
            "Version History…",
            Panel::Versions(service.clone()),
            "",
        ));
    }
    let can_move = team.is_none()
        || teams::service_info(id).is_some_and(|v| v.permission == Permission::Owner);
    let from = team.map(|s| s.team);
    let has_destination = VIEW.with(|view| {
        view.borrow()
            .libraries
            .iter()
            .any(|team| Some(&team.id) != from.as_ref())
    });
    if can_move && has_destination && crate::oplist::find(id).is_some_and(|l| l.is_service()) {
        items.push(open_action(
            ui,
            "Move to Team…",
            Panel::Move {
                id: id.to_owned(),
                from,
            },
            "",
        ));
    }
    items
}

pub(super) fn section_actions(ui: &Ui, src: &str, section: &str) -> Menu {
    let Some(service) = service(src) else {
        return vec![];
    };
    let Some(section) = crate::oplist::find(&service.id)
        .and_then(|list| list.section(section))
        .filter(|section| section.at.is_some())
    else {
        return vec![];
    };
    vec![comment_action(
        ui,
        service,
        Target {
            section: Some(section.id),
            item: None,
        },
        &section.name,
    )]
}

pub(super) fn item_actions(ui: &Ui, src: &str, item: &str) -> Menu {
    let Some(service) = service(src) else {
        return vec![];
    };
    let Some(list) = crate::oplist::find(&service.id) else {
        return vec![];
    };
    let Some(entry) = list
        .items
        .iter()
        .find(|entry| entry.team_item_id() == Some(item))
    else {
        return vec![];
    };
    vec![comment_action(
        ui,
        service,
        Target {
            section: None,
            item: Some(item.to_owned()),
        },
        &entry.name,
    )]
}

fn lane_item(state: &Rc<RefCell<State>>, index: i32) -> Option<(Service, Target, String)> {
    let path = super::screens::lane_target(state)?;
    let (id, location) = path.split_once('#')?;
    let (section, screen) = location.split_once('@')?;
    let service = service(&format!("op:{id}"))?;
    let list = crate::oplist::find(id)?;
    let section = list.section(section)?;
    let lane = crate::oplist::lane_for(&section.lanes, &crate::lanelist::known(screen))?;
    let item = lane.items.get(index as usize)?;
    let item_id = item.team_item_id()?.to_owned();
    Some((
        service,
        Target {
            section: None,
            item: Some(item_id),
        },
        item.name.clone(),
    ))
}

fn comment_action(
    ui: &Ui,
    service: Service,
    target: Target,
    subject: &str,
) -> (String, Option<Then>) {
    let unread = teams::unread(&service.id);
    let label = if unread == 0 {
        "Comments…".into()
    } else {
        format!("Comments… ({unread} unread)")
    };
    open_action(ui, &label, Panel::Comments(service, target), subject)
}

fn open_action(ui: &Ui, label: &str, panel: Panel, subject: &str) -> (String, Option<Then>) {
    let (ui, subject) = (ui.clone(), subject.to_owned());
    menus::item(label, move |ws| open(&ui, ws, panel, &subject))
}

fn open(ui: &Ui, ws: &Workspace, panel: Panel, subject: &str) {
    let g = ws.global::<TeamsData>();
    VIEW.with(|view| {
        let mut view = view.borrow_mut();
        view.generation += 1;
        view.panel = Some(panel.clone());
        view.reply = None;
        view.comments.clear();
        view.member_leads.clear();
    });
    g.set_panel(
        match &panel {
            Panel::Permissions(_) => "Permissions",
            Panel::Comments(..) => "Comments",
            Panel::Versions(_) => "Version History",
            Panel::Move { .. } => "Move to Team",
            // Shown in Settings → Account, not in this window.
            Panel::Members(_) => "",
        }
        .into(),
    );
    let id = match &panel {
        Panel::Permissions(s) | Panel::Versions(s) | Panel::Comments(s, _) => Some(s.id.as_str()),
        Panel::Move { id, .. } => Some(id.as_str()),
        Panel::Members(_) => None,
    };
    let title = id
        .and_then(crate::oplist::find)
        .map(|s| s.title())
        .unwrap_or_default();
    let subject = match (title.is_empty(), subject.is_empty()) {
        (false, false) => format!("{title} · {subject}"),
        (false, true) => title,
        (true, _) => subject.to_owned(),
    };
    g.set_subject(subject.into());
    g.set_rows(ModelRc::default());
    g.set_candidates(ModelRc::default());
    g.set_draft("".into());
    g.set_replying_to("".into());
    g.set_can_comment(false);
    g.set_busy(false);
    load(ui, ws, panel);
}

fn close(ws: &Workspace) {
    VIEW.with(|view| {
        let mut view = view.borrow_mut();
        view.generation += 1;
        view.panel = None;
        view.reply = None;
        view.comments.clear();
        view.member_leads.clear();
    });
    let g = ws.global::<TeamsData>();
    g.set_panel("".into());
    g.set_rows(ModelRc::default());
    g.set_candidates(ModelRc::default());
    g.set_draft("".into());
}

fn run(
    ui: &Ui,
    ws: &Workspace,
    job: impl FnOnce() -> anyhow::Result<Reply> + Send + 'static,
    done: impl FnOnce(&Ui, &Workspace, Reply) + 'static,
) {
    let generation = VIEW.with(|view| view.borrow().generation);
    let ui = ui.clone();
    let g = ws.global::<TeamsData>();
    g.set_busy(true);
    g.set_message("Working…".into());
    let worker_ui = ui.clone();
    let scope = account_scope(&ui);
    let worker_scope = scope.clone();
    menus::background(
        ws,
        move || {
            anyhow::ensure!(
                account_scope(&worker_ui) == worker_scope,
                "The Team Library account changed."
            );
            job()
        },
        move |ws, reply| {
            if account_scope(&ui) != scope
                || VIEW.with(|view| view.borrow().generation != generation)
            {
                return;
            }
            let g = ws.global::<TeamsData>();
            g.set_busy(false);
            match reply {
                Ok(reply) => {
                    g.set_message("".into());
                    done(&ui, ws, reply);
                }
                Err(error) => {
                    let rows: Vec<_> = slint::Model::iter(&g.get_rows()).collect();
                    g.set_rows(model(rows));
                    g.set_message(error.to_string().into());
                }
            }
        },
    );
}

fn request(
    ui: &Ui,
    ws: &Workspace,
    command: Command,
    done: impl FnOnce(&Ui, &Workspace, Reply) + 'static,
) {
    run(ui, ws, move || teams::execute(command), done);
}

fn load(ui: &Ui, ws: &Workspace, panel: Panel) {
    let command = match &panel {
        Panel::Permissions(s) => Command::Permissions {
            team: s.team.clone(),
            service: s.id.clone(),
        },
        Panel::Comments(s, _) => Command::Comments {
            team: s.team.clone(),
            service: s.id.clone(),
        },
        Panel::Versions(s) => Command::Versions {
            team: s.team.clone(),
            service: s.id.clone(),
        },
        Panel::Members(team) => Command::Members { team: team.clone() },
        Panel::Move { from, .. } => {
            let rows = VIEW.with(|view| {
                view.borrow()
                    .libraries
                    .iter()
                    .filter(|team| Some(&team.id) != from.as_ref())
                    .map(|team| row(&team.id, &team.name, "", "Move"))
                    .collect()
            });
            show_rows(ws, rows, "No other teams are available.");
            if from.is_none() {
                ws.global::<TeamsData>().set_message(
                    "Content this service uses will be copied into the Team Library.".into(),
                );
            }
            return;
        }
    };
    request(ui, ws, command, move |ui, ws, reply| match (panel, reply) {
        (Panel::Permissions(_), Reply::Permissions(permissions)) => {
            let rows = permissions
                .members
                .into_iter()
                .map(|m| {
                    if m.id == permissions.owner_id {
                        return row(&m.id, &m.name, "Owner", "");
                    }
                    TeamPanelRow {
                        options: model(
                            ["Can view", "Can comment", "Can edit"]
                                .map(Into::into)
                                .to_vec(),
                        ),
                        choice: permission_index(m.permission),
                        ..row(
                            &m.id,
                            &m.name,
                            "",
                            if teams::is_admin() {
                                "Transfer ownership"
                            } else {
                                ""
                            },
                        )
                    }
                })
                .collect();
            show_rows(ws, rows, "No team members.");
            if teams::is_admin() {
                let mut rows: Vec<_> =
                    slint::Model::iter(&ws.global::<TeamsData>().get_rows()).collect();
                rows.push(row(
                    "",
                    "Activity",
                    "Permission and ownership changes",
                    "View",
                ));
                show_rows(ws, rows, "");
            }
        }
        (Panel::Comments(s, target), Reply::Comments(comments)) => {
            let can_comment = teams::capabilities(&s.id).can_comment;
            show_comments(ws, &s, &target, comments, can_comment);
        }
        (Panel::Versions(s), Reply::Versions(mut versions)) => {
            versions.sort_by_key(|v| std::cmp::Reverse(v.revision));
            let can_edit = teams::can_edit_service(&s.id);
            let rows = versions
                .into_iter()
                .map(|v| {
                    row(
                        &v.revision.to_string(),
                        &format!("Version {} · {}", v.revision, v.updated_by),
                        &when(v.updated_at),
                        if can_edit { "Restore" } else { "" },
                    )
                })
                .collect();
            show_rows(ws, rows, "No saved versions yet.");
        }
        (Panel::Members(team), Reply::Members(members)) => {
            // Everyone in a team sees who's in it. Leads and admins change it.
            if !can_manage(&team) {
                show_members(ws, members, Vec::new(), false, false);
                return;
            }
            request(ui, ws, Command::Candidates { team }, move |_, ws, reply| {
                let Reply::Members(candidates) = reply else {
                    return;
                };
                show_members(ws, members, candidates, true, teams::is_admin());
            });
        }
        _ => ws
            .global::<TeamsData>()
            .set_message("SuiteSpot returned an unexpected response.".into()),
    });
}

fn row(key: &str, title: &str, detail: &str, action: &str) -> TeamPanelRow {
    TeamPanelRow {
        key: key.into(),
        title: title.into(),
        detail: detail.into(),
        action: action.into(),
        ..Default::default()
    }
}

fn show_rows(ws: &Workspace, rows: Vec<TeamPanelRow>, empty: &str) {
    let g = ws.global::<TeamsData>();
    g.set_message(if rows.is_empty() {
        empty.into()
    } else {
        "".into()
    });
    g.set_rows(model(rows));
}

fn can_manage(team: &str) -> bool {
    teams::is_admin()
        || VIEW.with(|view| view.borrow().libraries.iter().any(|t| t.id == team && t.lead))
}

/// Settings → Account: the members of the team in the library drop-down, or of the first team.
pub(super) fn show_account_team(ui: &Ui, ws: &Workspace) {
    let index = VIEW.with(|view| {
        let active = teams::active_team();
        view.borrow().libraries.iter().position(|t| Some(&t.id) == active.as_ref())
    });
    show_team(ui, ws, index.unwrap_or(0));
}

fn show_team(ui: &Ui, ws: &Workspace, index: usize) {
    let Some(team) = VIEW.with(|view| view.borrow().libraries.get(index).cloned()) else {
        return;
    };
    ws.global::<TeamsData>().set_member_team(index as i32);
    open(ui, ws, Panel::Members(team.id), &team.name);
}

fn show_members(
    ws: &Workspace,
    members: Vec<Member>,
    candidates: Vec<Member>,
    manage: bool,
    admin: bool,
) {
    let current: HashSet<_> = members.iter().map(|m| m.id.clone()).collect();
    VIEW.with(|view| {
        view.borrow_mut().member_leads = members.iter().map(|m| (m.id.clone(), m.lead)).collect()
    });
    let rows = members
        .into_iter()
        .map(|m| {
            let mut row = row(
                &m.id,
                &m.name,
                if m.lead { "Team Lead" } else { "Member" },
                if !manage || (m.lead && !admin) { "" } else { "Remove" },
            );
            if admin {
                row.options = model(vec!["Member".into(), "Team Lead".into()]);
                row.choice = i32::from(m.lead);
            }
            row
        })
        .collect();
    ws.global::<TeamsData>().set_candidates(model(
        candidates
            .into_iter()
            .filter(|m| !current.contains(&m.id))
            .map(|m| row(&m.id, &m.name, "", "Add"))
            .collect(),
    ));
    show_rows(ws, rows, "This team has no members yet.");
}

fn permission_index(permission: Permission) -> i32 {
    match permission {
        Permission::Comment => 1,
        Permission::Edit => 2,
        _ => 0,
    }
}

fn when(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%b %-d, %Y · %-I:%M %p")
                .to_string()
        })
        .unwrap_or_default()
}

fn show_comments(
    ws: &Workspace,
    service: &Service,
    target: &Target,
    response: Comments,
    can_comment: bool,
) {
    let g = ws.global::<TeamsData>();
    g.set_can_comment(can_comment);
    let list = crate::oplist::find(&service.id);
    let rows = comment_rows(&response, target, list.as_ref(), can_comment);
    VIEW.with(|view| view.borrow_mut().comments = response.comments);
    show_rows(ws, rows, "No comments yet.");
}

fn comment_rows(
    response: &Comments,
    target: &Target,
    list: Option<&crate::oplist::List>,
    can_comment: bool,
) -> Vec<TeamPanelRow> {
    // SuiteSpot returns comments in read-cursor order, even when timestamps tie.
    let all = &response.comments;
    let unread: HashSet<_> = all
        .iter()
        .rev()
        .filter(|c| !teams::is_current_user(&c.author_id))
        .take(response.unread as usize)
        .map(|c| c.id.as_str())
        .collect();
    let comments = thread_order(all.iter().filter(|c| target.contains(c)));
    let mark_through = all.last().map(|c| c.id.as_str());
    let mut rows: Vec<_> = comments
        .into_iter()
        .map(|(c, indented)| {
            let mut detail = when(c.created_at);
            if target.section.is_none() && target.item.is_none()
                && let Some(label) = list.and_then(|list| comment_context(list, c))
            {
                detail = format!("{label} · {detail}");
            }
            TeamPanelRow {
                body: c.text.as_str().into(),
                indented,
                unread: unread.contains(c.id.as_str()),
                ..row(
                    &c.id,
                    &c.author_name,
                    &detail,
                    if can_comment { "Reply" } else { "" },
                )
            }
        })
        .collect();
    if response.unread > 0 && target.section.is_none() && target.item.is_none()
        && let Some(through) = mark_through
    {
        rows.insert(
            0,
            row(
                &format!("read:{through}"),
                "Unread comments",
                "",
                "Mark all as read",
            ),
        );
    }
    rows
}

fn comment_context(list: &crate::oplist::List, comment: &Comment) -> Option<String> {
    if let Some(id) = &comment.item_id {
        let matches = |entry: &&crate::oplist::Entry| entry.team_item_id() == Some(id.as_str());
        if let Some(item) = list.items.iter().find(matches) {
            return Some(item.name.clone());
        }
        let sections = list.sections();
        let item = sections
            .iter()
            .flat_map(|section| &section.lanes)
            .flat_map(|lane| &lane.items)
            .find(matches);
        return Some(
            item.map(|entry| entry.name.clone())
                .unwrap_or_else(|| "Item comment".into()),
        );
    }
    comment.section_id.as_ref().map(|id| {
        list.section(id)
            .map(|s| s.name)
            .unwrap_or_else(|| "Section comment".into())
    })
}

/// Parents precede replies even if their timestamps tie. Orphaned replies remain readable.
fn thread_order<'a>(comments: impl Iterator<Item = &'a Comment>) -> Vec<(&'a Comment, bool)> {
    let comments: Vec<_> = comments.collect();
    let mut children: HashMap<&str, Vec<&Comment>> = HashMap::new();
    let ids: HashSet<_> = comments.iter().map(|c| c.id.as_str()).collect();
    let mut roots = Vec::new();
    for &comment in &comments {
        if let Some(parent) = comment
            .parent_id
            .as_deref()
            .filter(|parent| ids.contains(parent))
        {
            children.entry(parent).or_default().push(comment);
        } else {
            roots.push(comment);
        }
    }
    let mut result = Vec::new();
    let mut seen = HashSet::new();
    for root in roots.into_iter().chain(comments) {
        let mut pending = vec![(root, false)];
        while let Some((comment, reply)) = pending.pop() {
            if seen.insert(comment.id.as_str()) {
                result.push((comment, reply));
                if let Some(replies) = children.get(comment.id.as_str()) {
                    pending.extend(replies.iter().rev().map(|&reply| (reply, true)));
                }
            }
        }
    }
    result
}

fn choose(ui: &Ui, ws: &Workspace, key: String, choice: i32) {
    let rows = ws.global::<TeamsData>().get_rows();
    if !slint::Model::iter(&rows).any(|row| {
        row.key == key
            && row.choice != choice
            && slint::Model::row_data(&row.options, choice as usize).is_some()
    }) {
        return;
    }
    let panel = VIEW.with(|v| v.borrow().panel.clone());
    let command = match &panel {
        Some(Panel::Permissions(s)) => {
            let Some(permission) =
                [Permission::View, Permission::Comment, Permission::Edit].get(choice as usize)
            else {
                return;
            };
            Command::SetPermission {
                team: s.team.clone(),
                service: s.id.clone(),
                user: key,
                permission: *permission,
            }
        }
        Some(Panel::Members(team)) if teams::is_admin() && matches!(choice, 0 | 1) => {
            Command::PutMember {
                team: team.clone(),
                user: key,
                lead: choice == 1,
            }
        }
        _ => return,
    };
    if let Some(panel) = panel {
        request(ui, ws, command, move |ui, ws, _| load(ui, ws, panel));
    }
}

fn act(ui: &Ui, ws: &Workspace, key: String) {
    let Some(panel) = VIEW.with(|v| v.borrow().panel.clone()) else {
        return;
    };
    let g = ws.global::<TeamsData>();
    if g.get_busy() {
        return;
    }
    let Some(selected) =
        slint::Model::iter(&g.get_rows())
            .chain(slint::Model::iter(&g.get_candidates()))
            .find(|row| row.key == key && !row.action.is_empty())
    else {
        return;
    };
    let name = selected.title.to_string();
    match &panel {
        Panel::Permissions(s) if key.is_empty() => {
            let command = Command::Activity {
                team: s.team.clone(),
                service: s.id.clone(),
            };
            request(ui, ws, command, move |_, ws, reply| {
                let Reply::Activity(events) = reply else {
                    return;
                };
                let mut rows = vec![row("permissions", "Permissions", "", "Back")];
                rows.extend(events.into_iter().map(|e| {
                    row(
                        &e.id,
                        &e.display_name,
                        &format!("{} · {}", e.action, when(e.created_at)),
                        "",
                    )
                }));
                show_rows(ws, rows, "");
            });
        }
        Panel::Permissions(_) if key == "permissions" => load(ui, ws, panel),
        Panel::Permissions(s) => {
            let command = Command::TransferOwnership {
                team: s.team.clone(),
                service: s.id.clone(),
                user: key,
            };
            confirm(
                ui,
                ws,
                &format!("Transfer ownership to {name}?"),
                "Transfer",
                command,
                panel,
            );
        }
        Panel::Versions(s) => {
            let Ok(revision) = key.parse() else { return };
            let command = Command::Restore {
                team: s.team.clone(),
                service: s.id.clone(),
                revision,
                operation_id: churchshow::edit::new_uuid(),
            };
            confirm(
                ui,
                ws,
                &format!("Restore version {revision}? This saves it as a new version."),
                "Restore",
                command,
                panel,
            );
        }
        Panel::Comments(s, _) => {
            if let Some(through) = key.strip_prefix("read:") {
                let command = Command::MarkRead {
                    team: s.team.clone(),
                    service: s.id.clone(),
                    through: through.to_owned(),
                };
                request(ui, ws, command, move |ui, ws, _| load(ui, ws, panel));
            } else if g.get_can_comment() {
                VIEW.with(|v| v.borrow_mut().reply = Some(key));
                g.set_replying_to(format!("Replying to {name}").into());
            }
        }
        Panel::Members(team) => {
            let exists = VIEW.with(|view| view.borrow().member_leads.contains_key(&key));
            if exists {
                let command = Command::RemoveMember {
                    team: team.clone(),
                    user: key,
                };
                confirm(
                    ui,
                    ws,
                    &format!("Remove {name} from this team?"),
                    "Remove",
                    command,
                    panel,
                );
            } else {
                let command = Command::PutMember {
                    team: team.clone(),
                    user: key,
                    lead: false,
                };
                request(ui, ws, command, move |ui, ws, _| load(ui, ws, panel));
            }
        }
        Panel::Move { id, from } => {
            let (id, from) = (id.clone(), from.clone());
            let ui = ui.clone();
            menus::ask(
                ws,
                &format!("Move this service to {name}?"),
                "Move",
                move |ws| {
                    run(
                        &ui,
                        ws,
                        move || {
                            if let Some(team) = from {
                                teams::execute(Command::Move {
                                    team,
                                    service: id,
                                    destination: key,
                                })
                            } else {
                                teams::move_personal(&id, &key).map(|_| Reply::Done)
                            }
                        },
                        move |_, ws, _| {
                            close(ws);
                            ws.set_status(format!("Moved to {name}").into());
                        },
                    );
                },
            );
        }
    }
}

fn confirm(ui: &Ui, ws: &Workspace, message: &str, label: &str, command: Command, panel: Panel) {
    let ui = ui.clone();
    menus::ask(ws, message, label, move |ws| {
        request(&ui, ws, command, move |ui, ws, _| load(ui, ws, panel));
    });
}

fn cancel_reply(ws: &Workspace) {
    VIEW.with(|v| v.borrow_mut().reply = None);
    ws.global::<TeamsData>().set_replying_to("".into());
}

fn post(ui: &Ui, ws: &Workspace) {
    let g = ws.global::<TeamsData>();
    let text = g.get_draft().trim().to_owned();
    if text.is_empty() || !g.get_can_comment() || g.get_busy() {
        return;
    }
    let (panel, parent) = VIEW.with(|v| {
        let v = v.borrow();
        let parent = v
            .reply
            .as_ref()
            .and_then(|id| v.comments.iter().find(|c| &c.id == id))
            .cloned();
        (v.panel.clone(), parent)
    });
    let Some(panel) = panel else { return };
    let Panel::Comments(s, target) = &panel else {
        return;
    };
    let (section_id, item_id) = match &parent {
        Some(c) => (c.section_id.clone(), c.item_id.clone()),
        None => (target.section.clone(), target.item.clone()),
    };
    request(
        ui,
        ws,
        Command::PostComment {
            team: s.team.clone(),
            service: s.id.clone(),
            id: churchshow::edit::new_uuid(),
            parent_id: parent.map(|c| c.id),
            section_id,
            item_id,
            text,
        },
        move |ui, ws, _| {
            ws.global::<TeamsData>().set_draft("".into());
            cancel_reply(ws);
            load(ui, ws, panel);
        },
    );
}

fn pick_library(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, index: i32) {
    let Ok(index) = usize::try_from(index) else {
        return;
    };
    let id = if index == 0 {
        None
    } else {
        let Some(id) = VIEW.with(|view| {
            view.borrow()
                .libraries
                .get(index - 1)
                .map(|team| team.id.clone())
        }) else {
            return;
        };
        Some(id)
    };
    if teams::active_team() == id {
        return;
    }
    let (ui, state) = (ui.clone(), state.clone());
    let worker_ui = ui.clone();
    let scope = account_scope(&ui);
    let g = ws.global::<TeamsData>();
    if g.get_library_busy() {
        return;
    }
    g.set_library_busy(true);
    menus::background(
        ws,
        move || {
            anyhow::ensure!(
                account_scope(&worker_ui) == scope,
                "The Team Library account changed."
            );
            teams::set_active_team(id.as_deref())
        },
        move |ws, result| {
            ws.global::<TeamsData>().set_library_busy(false);
            match result {
                Ok(()) => {
                    let mut st = state.borrow_mut();
                    st.lib_picks.clear();
                    st.lib_anchor = None;
                    drop(st);
                    menus::fill(&ui, ws, &state, false);
                }
                Err(error) => super::fail(ws, error.to_string()),
            }
            update(&ui, ws, &state);
        },
    );
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>, proxy: &Proxy) {
    let g = ws.global::<TeamsData>();
    {
        let (ui, weak, state) = (ui.clone(), ws.as_weak(), state.clone());
        g.on_pick_library(move |index| {
            if let Some(ws) = weak.upgrade() {
                pick_library(&ui, &ws, &state, index);
                // The keyboard goes back to the show, not to the picker or the filter under it.
                let weak = ws.as_weak();
                slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
                    if let Some(ws) = weak.upgrade() {
                        ws.invoke_take_keys();
                    }
                });
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_show_members(move |index| {
            if let Some(ws) = weak.upgrade() {
                show_team(&ui, &ws, index.max(0) as usize);
            }
        });
    }
    {
        let (ui, weak, state) = (ui.clone(), ws.as_weak(), state.clone());
        g.on_choose_default(move |team| {
            let Some(ws) = weak.upgrade() else { return };
            let g = ws.global::<TeamsData>();
            if g.get_library_busy() {
                return;
            }
            g.set_library_busy(true);
            let (ui, state) = (ui.clone(), state.clone());
            let worker_ui = ui.clone();
            let scope = account_scope(&ui);
            menus::background(
                &ws,
                move || {
                    anyhow::ensure!(
                        account_scope(&worker_ui) == scope,
                        "The Team Library account changed."
                    );
                    teams::set_default_to_team(team)
                },
                move |ws, result| {
                    ws.global::<TeamsData>().set_library_busy(false);
                    if let Err(error) = result {
                        super::fail(ws, error.to_string());
                    }
                    update(&ui, ws, &state);
                },
            );
        });
    }
    {
        let (proxy, weak) = (proxy.clone(), ws.as_weak());
        g.on_apply_live(move || {
            if weak
                .upgrade()
                .is_some_and(|ws| ws.global::<TeamsData>().get_pending_live())
                && crate::team_live::pending_change().is_some()
            {
                let _ = proxy.send_event(crate::Ev::TeamApplyLive);
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_refresh_panel(move || {
            let Some(ws) = weak
                .upgrade()
                .filter(|ws| !ws.global::<TeamsData>().get_busy())
            else {
                return;
            };
            if let Some(panel) = VIEW.with(|view| view.borrow().panel.clone()) {
                load(&ui, &ws, panel);
            }
        });
    }
    {
        let weak = ws.as_weak();
        g.on_close_panel(move || {
            if let Some(ws) = weak.upgrade() {
                close(&ws);
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_choose(move |key, index| {
            if let Some(ws) = weak
                .upgrade()
                .filter(|ws| !ws.global::<TeamsData>().get_busy())
            {
                choose(&ui, &ws, key.to_string(), index);
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_act(move |key| {
            if let Some(ws) = weak.upgrade() {
                act(&ui, &ws, key.to_string());
            }
        });
    }
    {
        let (ui, weak, state) = (ui.clone(), ws.as_weak(), state.clone());
        g.on_lane_comments(move |index| {
            let Some(ws) = weak.upgrade() else { return };
            if let Some((service, target, name)) = lane_item(&state, index) {
                open(&ui, &ws, Panel::Comments(service, target), &name);
            }
        });
    }
    {
        let weak = ws.as_weak();
        g.on_cancel_reply(move || {
            if let Some(ws) = weak.upgrade() {
                cancel_reply(&ws);
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_post(move || {
            if let Some(ws) = weak.upgrade() {
                post(&ui, &ws);
            }
        });
    }
    update(ui, ws, state);
    update_pending(ui, ws);
}

fn initials(name: &str) -> String {
    name.split_whitespace()
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect()
}

fn relative_time(seconds: i64, now: i64) -> String {
    match now.saturating_sub(seconds) {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", (now - seconds) / 60),
        _ => when(seconds),
    }
}

fn account_scope(ui: &Ui) -> Option<(ServerName, String)> {
    let account = ui.account.view();
    (account.signed_in && account.busy != Some(crate::account::Job::SigningOut))
        .then_some((account.server?, account.me.user.id))
}

/// Called from the workspace event loop, including when the current service changes.
pub(super) fn update(ui: &Ui, ws: &Workspace, state: &Rc<RefCell<State>>) {
    let g = ws.global::<TeamsData>();
    let scope = account_scope(ui);
    let scope_changed = VIEW.with(|view| {
        let mut view = view.borrow_mut();
        if view.account_scope == scope {
            return false;
        }
        view.account_scope = scope;
        view.sync_error = None;
        true
    });
    let directory = teams::view();
    let libraries = directory.teams;
    let can_keep_panel = VIEW.with(|view| match view.borrow().panel.as_ref() {
        Some(Panel::Permissions(service)) => {
            teams::capabilities(&service.id).can_manage_permissions
        }
        Some(Panel::Versions(service) | Panel::Comments(service, _)) => {
            teams::team_of(&service.id).as_deref() == Some(service.team.as_str())
        }
        Some(Panel::Members(id)) => libraries.iter().any(|team| team.id == *id),
        _ => true,
    });
    if scope_changed || !can_keep_panel {
        close(ws);
    }
    let (changed, selected) = VIEW.with(|view| {
        let mut view = view.borrow_mut();
        let changed = view.libraries != libraries;
        if changed {
            view.libraries = libraries.clone();
        }
        let index = view
            .libraries
            .iter()
            .position(|t| Some(&t.id) == directory.active_team.as_ref());
        (
            changed,
            index.map_or(0, |i| i as i32 + 1),
        )
    });
    if changed {
        g.set_libraries(model(
            std::iter::once("My Library".into())
                .chain(libraries.iter().map(|t| t.name.as_str().into()))
                .collect(),
        ));
        g.set_teams(model(
            libraries.iter().map(|t| t.name.as_str().into()).collect(),
        ));
    }
    if ws.get_settings_open()
        && ws.global::<super::SettingsData>().get_section() == super::settings::page::ACCOUNT
    {
        let shown = VIEW.with(|view| {
            let view = view.borrow();
            match &view.panel {
                Some(Panel::Members(id)) => view.libraries.iter().position(|t| t.id == *id),
                _ => None,
            }
        });
        match shown {
            // The list may be in another order now.
            Some(index) => g.set_member_team(index as i32),
            None => show_account_team(ui, ws),
        }
    }
    if !g.get_library_busy() {
        g.set_selected(selected);
    }
    g.set_default_to_team(directory.default_to_team);
    let current = state.borrow().current.clone();
    let service = current.as_deref().and_then(service);
    let info = service.as_ref().and_then(|s| teams::service_info(&s.id));
    if let Some(info) = info {
        g.set_access(
            match info.permission {
                Permission::Owner => "Owner",
                Permission::Edit => "Can edit",
                Permission::Comment => "Can comment",
                Permission::View => "Read only",
            }
            .into(),
        );
        g.set_read_only(matches!(
            info.permission,
            Permission::Comment | Permission::View
        ));
        let avatars: Vec<_> = info
            .editors
            .iter()
            .map(|name| TeamAvatar {
                initials: initials(name).into(),
                name: name.as_str().into(),
            })
            .collect();
        if !slint::Model::iter(&g.get_editors()).eq(avatars.iter().cloned()) {
            g.set_editors(model(avatars));
        }
        if !info.updated_by.is_empty() && info.updated_at > 0 {
            let time = relative_time(info.updated_at, chrono::Utc::now().timestamp());
            g.set_updated(format!("Updated by {} · {time}", info.updated_by).into());
        } else {
            g.set_updated("".into());
        }
    } else {
        g.set_access("".into());
        g.set_read_only(current.as_deref().is_some_and(|src| row_access(src).0));
        if slint::Model::row_count(&g.get_editors()) != 0 {
            g.set_editors(ModelRc::default());
        }
        g.set_updated("".into());
    }
    if changed || scope_changed {
        menus::fill(ui, ws, state, false);
    }
    if directory.user_id.is_some() {
        show_copy_notice(ws, teams::take_copy_notice);
        if directory.active_team.is_some() {
            let error = VIEW.with(|view| {
                let mut view = view.borrow_mut();
                if view.sync_error == directory.error {
                    return None;
                }
                view.sync_error = directory.error;
                view.sync_error.clone()
            });
            if let Some(error) = error {
                ws.set_status(error.into());
            }
        }
    }
}

fn show_copy_notice(ws: &Workspace, take: impl FnOnce() -> anyhow::Result<bool>) {
    let status = ws.get_status();
    // Not over a problem or a message with Undo: it waits for the next round.
    let undo = !ws.get_undo_label().is_empty() && status == ws.get_undo_text();
    if !status.is_empty() && (undo || status == ws.get_err_text()) {
        return;
    }
    if matches!(take(), Ok(true)) {
        ws.set_status("Copied from My Library to the Team Library.".into());
    }
}

/// Refreshes only after playback projection changes, including Apply and advancing live.
pub(super) fn update_pending(ui: &Ui, ws: &Workspace) {
    let g = ws.global::<TeamsData>();
    // While the operator edits the item, what's new in it is their own: it goes up when they leave Edit.
    let pending = crate::team_live::pending_change().filter(|id| ui.native_edit_service().as_ref() != Some(id));
    let text = pending.as_ref().map(|id| {
        let by = teams::service_info(id)
            .map(|view| view.updated_by)
            .unwrap_or_default();
        if by.is_empty() {
            "This live item changed".to_owned()
        } else {
            format!("{by} changed this item")
        }
    });
    g.set_pending_live(pending.is_some());
    g.set_pending_text(text.unwrap_or_default().into());
}

/// The parent smoke runner delegates `teams:...` steps here.
pub(super) fn smoke_step(ws: &Workspace, step: &str) -> bool {
    let Some(step) = step.strip_prefix("teams:") else {
        return false;
    };
    let g = ws.global::<TeamsData>();
    let (action, payload) = step.split_once(',').unwrap_or((step, ""));
    match action {
        "library" => {
            if let Some(index) =
                slint::Model::iter(&g.get_libraries()).position(|name| name == payload)
            {
                g.invoke_pick_library(index as i32);
            }
        }
        "members" => super::settings::open_at(ws, super::settings::page::ACCOUNT),
        "team" => g.invoke_show_members(payload.parse().unwrap_or(0)),
        "close" => g.invoke_close_panel(),
        "refresh" => g.invoke_refresh_panel(),
        "lane" => {
            if let Ok(index) = payload.parse() {
                g.invoke_lane_comments(index);
            }
        }
        "default" => g.invoke_choose_default(payload != "personal"),
        "apply" => g.invoke_apply_live(),
        "post" => {
            g.set_draft(payload.into());
            g.invoke_post();
        }
        "act" | "choose" => {
            let (title, index) = payload
                .rsplit_once(',')
                .and_then(|(name, index)| Some((name, index.parse::<i32>().ok()?)))
                .unwrap_or((payload, -1));
            let row = slint::Model::iter(&g.get_rows())
                .chain(slint::Model::iter(&g.get_candidates()))
                .find(|r| r.title == title);
            if let Some(row) = row {
                if action == "act" {
                    g.invoke_act(row.key);
                } else {
                    g.invoke_choose(row.key, index);
                }
            }
        }
        _ => eprintln!("native test step not understood: teams:{step}"),
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_without_a_window() -> Workspace {
        use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};

        struct Headless;
        impl slint::platform::Platform for Headless {
            fn create_window_adapter(
                &self,
            ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
                Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
            }
        }

        slint::platform::set_platform(Box::new(Headless)).unwrap();
        Workspace::new().unwrap()
    }

    #[test]
    fn smoke_steps_invoke_the_workspace_callbacks_without_a_window() {
        use std::cell::Cell;

        let ws = workspace_without_a_window();
        let g = ws.global::<TeamsData>();
        g.set_libraries(model(vec![
            "My Library".into(),
            "Worship".into(),
            "Youth".into(),
        ]));
        let picked = Rc::new(Cell::new(-1));
        let seen = picked.clone();
        g.on_pick_library(move |index| seen.set(index));
        assert!(smoke_step(&ws, "teams:library,Youth"));
        assert_eq!(picked.get(), 2);
        assert!(smoke_step(&ws, "teams:library,My Library"));
        assert_eq!(picked.get(), 0);

        let granted = Rc::new(RefCell::new(None));
        let seen = granted.clone();
        g.on_choose(move |key, index| *seen.borrow_mut() = Some((key.to_string(), index)));
        g.set_rows(model(vec![row("user-1", "Pat", "", "")]));
        assert!(smoke_step(&ws, "teams:choose,Pat,2"));
        assert_eq!(granted.borrow().as_ref(), Some(&("user-1".to_owned(), 2)));

        let applied = Rc::new(Cell::new(false));
        let seen = applied.clone();
        g.on_apply_live(move || seen.set(true));
        assert!(smoke_step(&ws, "teams:apply"));
        assert!(applied.get());
        assert!(!smoke_step(&ws, "row:Youth"));
    }

    #[test]
    fn copy_notice_waits_for_errors_and_appears_once() {
        let ws = workspace_without_a_window();
        use std::cell::Cell;

        ws.set_err_text("Another change failed".into());
        ws.set_status("Another change failed".into());
        let pending = Cell::new(true);
        let take = || Ok(pending.replace(false));
        show_copy_notice(&ws, take);
        assert!(pending.get());
        assert_eq!(ws.get_status(), "Another change failed");

        ws.set_status("Background set".into());
        ws.set_undo_text("Background set".into());
        ws.set_undo_label("Undo".into());
        show_copy_notice(&ws, take);
        assert!(pending.get());
        assert_eq!(ws.get_status(), "Background set", "Undo stays");

        ws.set_status("Added a presentation".into());
        show_copy_notice(&ws, take);
        assert_eq!(
            ws.get_status(),
            "Copied from My Library to the Team Library."
        );
        ws.set_status("Added another presentation".into());
        show_copy_notice(&ws, take);
        assert_eq!(ws.get_status(), "Added another presentation");
    }

    #[test]
    fn a_service_shows_all_threads_and_a_target_only_shows_its_own() {
        let comment = |id: &str, parent: Option<&str>, item: Option<&str>| Comment {
            id: id.into(),
            parent_id: parent.map(str::to_owned),
            section_id: item.map(|_| "worship".into()),
            item_id: item.map(str::to_owned),
            author_id: "user".into(),
            author_name: "Member".into(),
            text: id.into(),
            created_at: 0,
        };
        let comments = [
            comment("reply", Some("parent"), Some("song")),
            comment("parent", None, Some("song")),
            comment("service", None, None),
            comment("other", None, Some("video")),
        ];
        let response = Comments {
            comments: comments.to_vec(),
            unread: 4,
        };
        let rows = comment_rows(&response, &Target::default(), None, true);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].key, "read:other");

        let item_scope = Target {
            section: None,
            item: Some("song".into()),
        };
        let rows = comment_rows(&response, &item_scope, None, true);
        let visible: Vec<_> = rows
            .iter()
            .map(|row| (row.key.as_str(), row.indented))
            .collect();
        assert_eq!(visible, [("parent", false), ("reply", true)]);
    }
}
