//! Settings → Quick Actions: the buttons under Black / Clear all. Part of the draft, saved with Save.
//! See docs/quick-actions.md.

use super::{screens, Edit, QaRow, SettingsData, Work, Workspace};
use crate::quickactions::{Kind, Needs, QuickAction};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// Icons to choose from ("" = the action's own).
pub(super) const ICONS: [&str; 12] = ["", "bolt", "star", "favorite", "campaign", "timer", "music_note", "menu_book", "child_care", "celebration", "info", "volunteer_activism"];

fn list(d: &serde_json::Value) -> Vec<QuickAction> {
    serde_json::from_value(d["quick_actions"].clone()).unwrap_or_default()
}

/// Presentations to show (their src), from the looks Settings already lists.
fn items(w: &Work) -> Vec<(String, String)> {
    w.styles.iter().filter(|(n, _)| !n.starts_with("Template: ")).map(|(n, p)| (n.clone(), format!("file:{p}"))).collect()
}

/// The screens an action can show Main on or clear (not Main itself).
fn outputs(d: &serde_json::Value) -> Vec<(String, String)> {
    screens(d).into_iter().filter(|(id, _)| id != crate::settings::MAIN_SCREEN).collect()
}

/// A library item's name from its src ("file:/x/Welcome.bcog" → "Welcome").
fn item_name(src: &str) -> String {
    let path = src.split_once(':').map_or(src, |(_, p)| p);
    std::path::Path::new(path).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| src.to_string())
}

pub(super) fn fill(g: &SettingsData, w: &Work) {
    let d = &w.draft;
    let items = items(w);
    let outs = outputs(d);
    let rows: Vec<QaRow> = list(d)
        .iter()
        .filter_map(|a| {
            let kind = a.kind()?;
            let needs = match kind.needs() {
                Needs::Nothing => 0,
                Needs::Item => 1,
                Needs::Text => 2,
                Needs::Screen => 3,
            };
            Some(QaRow {
                name: a.name.as_str().into(),
                kind: Kind::ALL.iter().position(|(k, _, _)| *k == kind).unwrap_or(0) as i32,
                needs,
                value: a.value.as_str().into(),
                item_name: if a.value.is_empty() { "Nothing chosen".into() } else { item_name(&a.value).into() },
                item: items.iter().position(|(_, src)| *src == a.value).map_or(-1, |i| i as i32),
                screen: outs.iter().position(|(id, _)| *id == a.value).map_or(-1, |i| i as i32),
                icon: a.shown_icon().into(),
                own_icon: ICONS.iter().position(|i| *i == a.icon).unwrap_or(0) as i32,
                color: a.color.as_str().into(),
                shortcut: a.shortcut.as_str().into(),
                clears: kind.clears(),
            })
        })
        .collect();
    g.set_qa_rows(ModelRc::new(VecModel::from(rows)));
    let names = |v: Vec<String>| ModelRc::new(VecModel::from(v.into_iter().map(SharedString::from).collect::<Vec<_>>()));
    g.set_qa_kinds(names(Kind::ALL.iter().map(|(_, _, l)| l.to_string()).collect()));
    g.set_qa_items(names(items.iter().map(|(n, _)| n.clone()).collect()));
    g.set_qa_screens(names(outs.iter().map(|(_, n)| n.clone()).collect()));
}

/// Index `i` among the actions this version shows → its place in the saved list (which may hold
/// actions from a newer version, kept as they are).
fn at(list: &[QuickAction], i: i32) -> Option<usize> {
    list.iter().enumerate().filter(|(_, a)| a.kind().is_some()).nth(i.max(0) as usize).map(|(n, _)| n)
}

fn new_id() -> String {
    format!("qa{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()))
}

pub(super) fn wire(ws: &Workspace, edit: &Edit) {
    let g = ws.global::<SettingsData>();
    // Every change: in the draft, then checked so a taken shortcut is named at once (Save refuses it too).
    let change = {
        let (edit, weak) = (edit.clone(), ws.as_weak());
        move |f: &dyn Fn(&mut Vec<QuickAction>, &Work)| {
            let note = RefCell::new(None);
            edit(true, &|w| {
                let mut l = list(&w.draft);
                f(&mut l, w);
                if let Err(e) = crate::quickactions::tidy(&mut l.clone()) {
                    *note.borrow_mut() = Some(e);
                }
                w.draft["quick_actions"] = serde_json::to_value(&l).unwrap_or_default();
            });
            if let (Some(n), Some(ws)) = (note.into_inner(), weak.upgrade()) {
                ws.global::<SettingsData>().set_note(n.into());
            }
        }
    };
    let change = Rc::new(change);
    {
        let change = change.clone();
        g.on_qa_add(move || {
            change(&|l, _| {
                if l.len() < crate::quickactions::MAX {
                    l.push(QuickAction { id: new_id(), name: "Clear all".into(), kind: "clear_all".into(), ..Default::default() });
                }
            });
        });
    }
    {
        let change = change.clone();
        g.on_qa_remove(move |i| change(&|l, _| if let Some(n) = at(l, i) { l.remove(n); }));
    }
    {
        let change = change.clone();
        g.on_qa_move(move |i, by| {
            change(&|l, _| {
                let (Some(from), Some(to)) = (at(l, i), at(l, i + by)) else { return };
                l.swap(from, to);
            });
        });
    }
    {
        let change = change.clone();
        g.on_qa_edit(move |i, field, value| {
            let (field, value) = (field.to_string(), value.to_string());
            change(&|l, w| {
                let Some(a) = at(l, i).and_then(|n| l.get_mut(n)) else { return };
                match field.as_str() {
                    "name" => a.name = value.clone(),
                    "value" => a.value = value.clone(),
                    "color" => a.color = value.clone(),
                    "shortcut" => {
                        // Saved in one form ("Ctrl+Shift+K"); kept as typed when it isn't a shortcut, so the note can say why.
                        a.shortcut = crate::quickactions::Shortcut::parse(&value).map_or_else(|| value.trim().to_string(), |s| s.text());
                    }
                    "icon" => a.icon = value.parse::<usize>().ok().and_then(|n| ICONS.get(n)).map_or_else(String::new, |s| s.to_string()),
                    "kind" => {
                        let Some((k, name, label)) = value.parse::<usize>().ok().and_then(|n| Kind::ALL.get(n)) else { return };
                        // A name that only said what it did follows the new choice.
                        let said_what_it_did = a.name.is_empty() || a.kind().is_some_and(|old| old.label() == a.name);
                        if a.kind() != Some(*k) {
                            a.kind = name.to_string();
                            a.value.clear();
                        }
                        if said_what_it_did {
                            a.name = label.to_string();
                        }
                    }
                    "item" => {
                        if let Some((n, src)) = value.parse::<usize>().ok().and_then(|n| items(w).into_iter().nth(n)) {
                            if a.name.is_empty() || a.name == Kind::Show.label() {
                                a.name = n;
                            }
                            a.value = src;
                        }
                    }
                    "screen" => {
                        if let Some((id, _)) = value.parse::<usize>().ok().and_then(|n| outputs(&w.draft).into_iter().nth(n)) {
                            a.value = id;
                        }
                    }
                    _ => {}
                }
            });
        });
    }
}

/// The library's right-click "Add to Quick Actions": saved at once (Settings isn't open). Err is a plain reason.
pub(in super::super) fn add_item(ui: &crate::ui::Ui, name: &str, src: &str) -> Result<(), String> {
    let mut st = ui.native_settings();
    if st.quick_actions.iter().any(|a| a.kind() == Some(Kind::Show) && a.value == src) {
        return Err(format!("“{name}” is already a quick action."));
    }
    if st.quick_actions.len() >= crate::quickactions::MAX {
        return Err(format!("You have the most quick actions there can be ({}). Remove one in Settings → Quick Actions first.", crate::quickactions::MAX));
    }
    st.quick_actions.push(QuickAction { id: new_id(), name: name.chars().take(40).collect(), kind: Kind::Show.name().into(), value: src.into(), ..Default::default() });
    ui.native_settings_save(st).map(|_| ()).map_err(|e| format!("“{name}” couldn't be added ({e}). Try again."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_skip_actions_from_a_newer_version_but_keep_their_place() {
        let l = vec![
            QuickAction { id: "a".into(), kind: "black".into(), ..Default::default() },
            QuickAction { id: "b".into(), kind: "rocket".into(), ..Default::default() },
            QuickAction { id: "c".into(), kind: "next".into(), ..Default::default() },
        ];
        assert_eq!(at(&l, 0), Some(0));
        assert_eq!(at(&l, 1), Some(2), "the second shown is the third saved");
        assert_eq!(at(&l, 2), None);
    }

    #[test]
    fn item_names_come_from_their_file() {
        assert_eq!(item_name("file:/x/Welcome.bcog"), "Welcome");
        assert_eq!(item_name("countdown:"), "countdown:");
    }
}
