//! The Bible Trivia window: a quick start (who it's for) when trivia is added, and the
//! full options (Fine-tune…, or right-click a trivia item) with a picture of the first
//! question that follows every change.

use super::{menus, State, Workspace};
use crate::deck::TriviaSpec;
use crate::ui::Ui;
use slint::ComponentHandle;
use churchshow::trivia::{Level, Source, Theme};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Where the trivia goes when it's done.
enum Target {
    /// A new item at the end of a service section.
    New { list: String, key: String },
    /// A playlist item that's already there (its index in the stored list).
    Item { list: String, index: usize, name: String },
    /// A saved game in the Library's Trivia folder (new or already there).
    Game { id: String, name: String },
}

struct Edit {
    spec: TriviaSpec,
    target: Target,
}

thread_local! {
    static EDIT: RefCell<Option<Edit>> = const { RefCell::new(None) };
}

/// Who the trivia is for (the quick start).
#[derive(Clone, Copy, PartialEq)]
enum Preset {
    Everyone,
    Kids,
    Study,
}

impl Preset {
    fn from(s: &str) -> Option<Preset> {
        match s {
            "everyone" => Some(Preset::Everyone),
            "kids" => Some(Preset::Kids),
            "study" => Some(Preset::Study),
            _ => None,
        }
    }

    fn apply(self, t: &mut TriviaSpec) {
        let (theme, level, kids, choices, video, count, think, show) = match self {
            Preset::Everyone => (Theme::Midnight, Level::Mixed, false, false, true, 10, 8, 4),
            Preset::Kids => (Theme::Kids, Level::Easy, true, true, true, 10, 10, 5),
            // A group answering out loud: slides moved by hand, harder questions.
            Preset::Study => (Theme::Parchment, Level::Hard, false, false, false, 15, 15, 6),
        };
        (t.theme, t.level, t.kids, t.choices, t.video, t.count, t.think, t.show) = (theme, level, kids, choices, video, count, think, show);
    }

    fn of(t: &TriviaSpec) -> i32 {
        [Preset::Everyone, Preset::Kids, Preset::Study]
            .iter()
            .position(|p| {
                let mut x = t.clone();
                p.apply(&mut x);
                (x.theme, x.level, x.kids, x.choices, x.video, x.count) == (t.theme, t.level, t.kids, t.choices, t.video, t.count)
            })
            .map_or(-1, |i| i as i32)
    }
}

/// Add Bible Trivia (a Loop section's menu): the quick start.
pub(super) fn add(ui: &Arc<Ui>, ws: &Workspace, list: &str, key: &str) {
    let mut spec = super::services::new_trivia(ui);
    Preset::Everyone.apply(&mut spec);
    let _ = spec.pick();
    EDIT.with(|e| *e.borrow_mut() = Some(Edit { spec, target: Target::New { list: list.into(), key: key.into() } }));
    ws.set_trivia_title("Add Bible Trivia".into());
    ws.set_trivia_ok("Add".into());
    show(ui, ws);
    ws.set_trivia_open(1);
}

/// New Game in the Library's Trivia folder: a name, then the quick start.
pub(super) fn new_game(ui: &Arc<Ui>, ws: &Workspace) {
    let ui = ui.clone();
    menus::prompt(ws, "New trivia game", "Bible Trivia", move |ws, name| {
        let mut spec = super::services::new_trivia(&ui);
        Preset::Everyone.apply(&mut spec);
        let _ = spec.pick();
        let name = name.trim().to_string();
        EDIT.with(|e| *e.borrow_mut() = Some(Edit { spec, target: Target::Game { id: churchshow::doc::new_id(), name: name.clone() } }));
        ws.set_trivia_title(name.into());
        ws.set_trivia_ok("Save".into());
        show(&ui, ws);
        ws.set_trivia_open(1);
    });
}

/// A saved game's options (its questions stay the same until New Questions).
pub(super) fn edit_game(ui: &Arc<Ui>, ws: &Workspace, id: &str) {
    let Some(g) = crate::triviagames::get(id) else { return super::fail(ws, "That game was deleted.") };
    EDIT.with(|e| *e.borrow_mut() = Some(Edit { spec: g.spec, target: Target::Game { id: g.id, name: g.name.clone() } }));
    ws.set_trivia_title(g.name.into());
    ws.set_trivia_ok("Save".into());
    show(ui, ws);
    ws.set_trivia_open(2);
}

/// "10 questions · Kids · KJV": what a saved game is, in a line.
fn detail(t: &TriviaSpec) -> String {
    let who = match Preset::of(t) {
        0 => "Everyone",
        1 => "Kids",
        2 => "Bible study",
        _ => "Custom",
    };
    format!("{} questions · {who} · {}", t.count, t.bible)
}

/// The Trivia folder's saved games.
pub(super) fn fill_games(ws: &Workspace) {
    let rows: Vec<super::GameRow> = crate::triviagames::read()
        .iter()
        .map(|g| super::GameRow { id: g.id.as_str().into(), name: g.name.as_str().into(), detail: detail(&g.spec).into() })
        .collect();
    ws.set_games(slint::ModelRc::new(slint::VecModel::from(rows)));
}

/// Trivia Options… on a trivia item in a playlist or service.
pub(super) fn options(ui: &Arc<Ui>, ws: &Workspace, list: &str, index: usize, name: &str, spec: TriviaSpec) {
    EDIT.with(|e| *e.borrow_mut() = Some(Edit { spec, target: Target::Item { list: list.into(), index, name: name.into() } }));
    ws.set_trivia_title("Trivia Options".into());
    ws.set_trivia_ok("Done".into());
    show(ui, ws);
    ws.set_trivia_open(2);
}

/// The window's settings and its picture, from the trivia being set up.
fn show(ui: &Arc<Ui>, ws: &Workspace) {
    let Some(t) = EDIT.with(|e| e.borrow().as_ref().map(|e| e.spec.clone())) else { return };
    ws.set_trivia_preset(Preset::of(&t));
    ws.set_trivia_video(t.video);
    ws.set_trivia_count(t.count as i32);
    ws.set_trivia_level(match t.level {
        Level::Easy => 0,
        Level::Mixed => 1,
        Level::Hard => 2,
    });
    ws.set_trivia_kids(t.kids);
    ws.set_trivia_choices(t.choices || t.kids);
    ws.set_trivia_from(match t.source {
        Source::Builtin => 0,
        Source::Mine => 1,
        Source::Both => 2,
    });
    ws.set_trivia_mine(crate::triviastore::read().custom.len() as i32);
    ws.set_trivia_think(t.think as i32);
    ws.set_trivia_show(t.show as i32);
    ws.set_trivia_sound(t.sound);
    ws.set_trivia_theme(Theme::ALL.iter().position(|x| *x == t.theme).unwrap_or(0) as i32);
    ws.set_trivia_bible(t.bible.as_str().into());
    // The first question's picture, drawn on a worker (only the newest one shows).
    let src = format!("trivia:{}", serde_json::to_string(&t).unwrap_or_default());
    ws.set_trivia_src(src.as_str().into());
    let (ui, weak) = (ui.clone(), ws.as_weak());
    std::thread::spawn(move || {
        let Some(px) = ui.native_thumb(&src, 0, 640).ok().and_then(|png| super::png_pixels(&png)) else { return };
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ws) = weak.upgrade().filter(|ws| ws.get_trivia_src().as_str() == src) {
                ws.set_trivia_picture(slint::Image::from_rgba8(px));
            }
        });
    });
}

/// Changes one setting; settings that change which questions fit pick new ones.
fn set(t: &mut TriviaSpec, field: &str, value: &str) -> bool {
    let n = value.parse::<i64>().unwrap_or(0);
    let on = value == "true";
    let mut repick = false;
    match field {
        "preset" => {
            if let Some(p) = Preset::from(value) {
                p.apply(t);
                repick = true;
            }
        }
        "video" => t.video = on,
        "count" => {
            t.count = n.clamp(1, 50) as usize;
            repick = true;
        }
        "level" => {
            t.level = [Level::Easy, Level::Mixed, Level::Hard][n.clamp(0, 2) as usize];
            repick = true;
        }
        "kids" => {
            t.kids = on;
            if on {
                t.theme = Theme::Kids;
            } else if t.theme == Theme::Kids {
                t.theme = Theme::Midnight;
            }
            repick = true;
        }
        "choices" => t.choices = on,
        "from" => {
            t.source = [Source::Builtin, Source::Mine, Source::Both][n.clamp(0, 2) as usize];
            repick = true;
        }
        // −/+ by a second, from 3 to 60.
        "think" => t.think = (t.think as i64 + n).clamp(3, 60) as u32,
        "show" => t.show = (t.show as i64 + n).clamp(2, 30) as u32,
        "sound" => t.sound = on,
        "theme" => t.theme = Theme::ALL[n.clamp(0, 4) as usize],
        "bible" => {
            t.bible = value.to_string();
            repick = true;
        }
        "new" => {
            t.seed = crate::deck::new_seed();
            repick = true;
        }
        _ => return false,
    }
    if repick {
        let _ = t.pick();
    }
    true
}

pub(super) fn wire(ui: &Arc<Ui>, ws: &Workspace, state: &Rc<RefCell<State>>) {
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_trivia_set(move |field, value| {
            let Some(ws) = weak.upgrade() else { return };
            let changed = EDIT.with(|e| e.borrow_mut().as_mut().is_some_and(|e| set(&mut e.spec, &field, &value)));
            if changed {
                show(&ui, &ws);
            }
        });
    }
    {
        let (ui, weak) = (ui.clone(), ws.as_weak());
        ws.on_trivia_bible_menu(move |x, y| {
            let Some(ws) = weak.upgrade() else { return };
            let current = ws.get_trivia_bible().to_string();
            let items = ui
                .native_bibles()
                .into_iter()
                .map(|(abbrev, name)| {
                    let mark = if abbrev == current { "✓ " } else { "" };
                    let (ui, abbrev) = (ui.clone(), abbrev.clone());
                    let then: menus::Then = Box::new(move |ws: &Workspace| {
                        if EDIT.with(|e| e.borrow_mut().as_mut().is_some_and(|e| set(&mut e.spec, "bible", &abbrev))) {
                            show(&ui, ws);
                        }
                    });
                    (format!("{mark}{name}"), Some(then))
                })
                .collect();
            menus::open_menu(&ws, x, y, items);
        });
    }
    {
        let (ui, state, weak) = (ui.clone(), state.clone(), ws.as_weak());
        ws.on_trivia_done(move |keep| {
            let Some(ws) = weak.upgrade() else { return };
            ws.set_trivia_open(0);
            let Some(edit) = EDIT.with(|e| e.borrow_mut().take()) else { return };
            if !keep {
                return;
            }
            if let Target::Game { id, name } = edit.target {
                match crate::triviagames::save(crate::triviagames::Game { id, name, spec: edit.spec }) {
                    Ok(g) => {
                        fill_games(&ws);
                        ws.set_game_sel(g.id.as_str().into());
                        ws.set_status(format!("Saved “{}”", g.name).into());
                    }
                    Err(e) => super::fail(&ws, e.to_string()),
                }
                return;
            }
            edit.spec.remember();
            let src = format!("trivia:{}", serde_json::to_string(&edit.spec).unwrap_or_default());
            match edit.target {
                Target::New { list, key } => {
                    super::services::change(&ui, &ws, &state, &list, "Added Bible Trivia", |l| l.add_in(crate::oplist::Entry::new("Bible Trivia", &src), Some(&key)));
                }
                Target::Game { .. } => {}
                Target::Item { list, index, name } => {
                    let op = format!("op:{list}");
                    super::services::recorded(&ui, &ws, &state, &op, &format!("Changed “{name}”"), || {
                        ui.native_playlist_change("update", serde_json::json!({ "playlist": list, "index": index, "name": name, "src": src }))?;
                        ui.invalidate(&op);
                        menus::fill(&ui, &ws, &state, true);
                        Ok(())
                    });
                }
            }
        });
    }
}
