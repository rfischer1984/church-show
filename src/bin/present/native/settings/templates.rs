//! Settings → Templates: the templates, with New Template, Edit, Rename, Duplicate and Remove
//! (docs/screen-lanes.md, "Templates"). A template opens in the slide editor like a presentation.

use super::{fill, screen_field, screen_field_mut, screens, SettingsData, TemplateRow, Ui, Work, Workspace};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

/// The templates: (name, path), in the usual order.
fn list(ui: &Ui) -> Vec<(String, String)> {
    ui.native_templates().iter().map(|t| (t["name"].as_str().unwrap_or_default().to_string(), t["path"].as_str().unwrap_or_default().to_string())).collect()
}

fn name_of(ui: &Ui, path: &str) -> Option<String> {
    list(ui).into_iter().find(|t| t.1 == path).map(|t| t.0)
}

/// The page: the templates, which screens use each, and what a new one can start from.
pub(super) fn fill_templates(ui: &Ui, g: &SettingsData) {
    let list = list(ui);
    let rows: Vec<TemplateRow> = list
        .iter()
        .map(|(name, path)| {
            let users = ui.native_template_users(path);
            let used = if users.is_empty() { String::new() } else { format!("Used by {}", users.join(", ")) };
            TemplateRow { name: name.as_str().into(), path: path.as_str().into(), used: used.into() }
        })
        .collect();
    let starts: Vec<SharedString> = std::iter::once("Blank".to_string()).chain(list.iter().map(|(n, _)| format!("Copy of {n}"))).map(SharedString::from).collect();
    g.set_tpl_rows(ModelRc::new(VecModel::from(rows)));
    g.set_tpl_starts(ModelRc::new(VecModel::from(starts)));
    if g.get_tpl_start() as usize > list.len() {
        g.set_tpl_start(0);
    }
}

/// Screens in the draft whose look uses the template at `path` go back to Same as the slides
/// (Save writes the draft back, so they must stop using it there too).
fn forget_in_draft(d: &mut serde_json::Value, lanes: &mut [crate::lanelist::LaneDef], path: &str) {
    let same = |t: &str| crate::settings::same_file(t, path);
    crate::lanelist::forget_template(lanes, same);
    if d["main_template"].as_str().is_some_and(same) {
        d["main_template"] = serde_json::Value::Null;
    }
    let uses = |v: Option<&serde_json::Value>| v.and_then(|l| l["template"].as_str()).is_some_and(same);
    for (id, _) in screens(d) {
        if uses(screen_field(d, &id, "look")) && let Some(look) = screen_field_mut(d, &id, "look") {
            look["template"] = serde_json::Value::Null;
        }
    }
}

pub(super) fn wire(ui: &Ui, ws: &Workspace, work: &Rc<RefCell<Option<Work>>>) {
    let g = ws.global::<SettingsData>();
    let open_template = {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        move |path: &Path| {
            let Some(ws) = weak.upgrade() else { return };
            // Unsaved changes are saved before Settings closes for the editor (it stays open, saying why, if they can't be).
            let sd = ws.global::<SettingsData>();
            if sd.get_dirty() {
                sd.invoke_save();
                if sd.get_dirty() {
                    return;
                }
            }
            ws.set_settings_open(false);
            ws.invoke_pick(format!("file:{}", path.display()).into(), 1);
            ws.invoke_edit();
            // Its name and Save in the Add bar: Save goes back to Settings → Templates.
            ws.set_ed_template_name(name_of(&ui, &path.to_string_lossy()).unwrap_or_default().into());
            ws.set_ed_template_path(path.to_string_lossy().into_owned().into());
        }
    };
    let open_template = Rc::new(open_template);
    {
        // Save in the editor: saves the slide and the name, then goes back to Settings → Templates.
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_ed_template_save(move || {
            let Some(ws) = weak.upgrade() else { return };
            let path = ws.get_ed_template_path().to_string();
            let name = ws.get_ed_template_name().to_string();
            if name.trim().is_empty() {
                return ws.set_status("Give the template a name.".into());
            }
            // The slide first (Done saves it and closes Edit), then the name, so the save can't put the old name back.
            ws.invoke_ed_done();
            if ws.get_editing() {
                return;
            }
            if let Err(e) = ui.native_template_rename(&path, &name) {
                return super::super::fail(&ws, e.to_string());
            }
            super::open_at(&ws, 12);
            ws.set_status(format!("Saved template “{}”", name.trim()).into());
        });
    }
    {
        let (ui, weak, open) = (ui.clone(), ws.as_weak(), open_template.clone());
        g.on_tpl_new(move || {
            let Some(ws) = weak.upgrade() else { return };
            let g = ws.global::<SettingsData>();
            let name = g.get_tpl_new_name().to_string();
            let start = g.get_tpl_start() as usize;
            let from = start.checked_sub(1).and_then(|k| list(&ui).get(k).map(|t| t.1.clone()));
            match ui.native_template_new(&name, from.as_deref()) {
                Ok(p) => {
                    g.set_tpl_new_name("".into());
                    g.set_note("".into());
                    fill_templates(&ui, &g);
                    open(&p);
                }
                Err(e) => g.set_note(e.to_string().into()),
            }
        });
    }
    {
        let open = open_template.clone();
        g.on_tpl_edit(move |path| open(Path::new(path.as_str())));
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_tpl_rename(move |path, name| {
            let Some(ws) = weak.upgrade() else { return };
            let g = ws.global::<SettingsData>();
            g.set_note(ui.native_template_rename(&path, &name).err().map(|e| e.to_string()).unwrap_or_default().into());
            fill_templates(&ui, &g);
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        g.on_tpl_duplicate(move |path| {
            let Some(ws) = weak.upgrade() else { return };
            let g = ws.global::<SettingsData>();
            let name = name_of(&ui, &path).map_or_else(|| "Template copy".into(), |n| format!("{n} copy"));
            g.set_note(ui.native_template_new(&name, Some(&path)).err().map(|e| e.to_string()).unwrap_or_default().into());
            fill_templates(&ui, &g);
        });
    }
    {
        let (ui, weak, work) = (ui.clone(), ws.as_weak(), work.clone());
        g.on_tpl_remove(move |path| {
            let Some(ws) = weak.upgrade() else { return };
            let name = name_of(&ui, &path).unwrap_or_default();
            let users = ui.native_template_users(&path);
            let question = if users.is_empty() {
                format!("Remove the template “{name}”?")
            } else {
                format!("Remove the template “{name}”? {} use it and go back to Same as the slides.", users.join(", "))
            };
            let (ui, work) = (ui.clone(), work.clone());
            super::super::menus::ask(&ws, &question, "Remove", move |ws| {
                let g = ws.global::<SettingsData>();
                match ui.native_template_remove(&path) {
                    Ok(()) => {
                        g.set_note("".into());
                        if let Some(w) = work.borrow_mut().as_mut() {
                            forget_in_draft(&mut w.draft, &mut w.lanes, &path);
                            // Saved already: Save shouldn't count these as changes.
                            forget_in_draft(&mut w.base, &mut w.lanes_base, &path);
                            fill(&g, w);
                        }
                    }
                    Err(e) => g.set_note(e.to_string().into()),
                }
                fill_templates(&ui, &g);
            });
        });
    }
}
