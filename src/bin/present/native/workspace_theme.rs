//! Appearance preferences for this computer's native workspace.

use super::{SettingsData, Theme, Workspace};
use serde::{Deserialize, Serialize};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Style {
    #[default]
    ChurchShow,
    Brenton,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Background {
    on: bool,
    photo: Option<String>,
}

impl Background {
    fn path(&self, directory: &Path) -> Option<PathBuf> {
        let id = self.photo.as_ref()?;
        (id.len() == 36 && id.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit()))
            .then(|| directory.join(format!("{id}.jpg")))
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
struct Appearance {
    style: Style,
    church_show: Background,
    brenton: Background,
}

impl Appearance {
    fn current(&self) -> &Background {
        match self.style {
            Style::ChurchShow => &self.church_show,
            Style::Brenton => &self.brenton,
        }
    }

    fn background_mut(&mut self, style: Style) -> &mut Background {
        match style {
            Style::ChurchShow => &mut self.church_show,
            Style::Brenton => &mut self.brenton,
        }
    }
}

fn load(directory: &Path) -> anyhow::Result<Appearance> {
    match fs::read(directory.join("appearance.json")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Appearance::default()),
        Err(e) => Err(e.into()),
    }
}

fn apply(ws: &Workspace, state: &Appearance, directory: &Path) {
    let background = state.current();
    let photo = background.path(directory);
    let image = photo.as_deref().filter(|_| background.on).and_then(|path| slint::Image::load_from_path(path).ok());
    let visible = image.is_some();
    let theme = ws.global::<Theme>();
    // One look for everyone since 0.78.0. A saved Brenton choice still picks which saved picture shows.
    theme.set_brenton(false);
    theme.set_picture_visible(visible);
    theme.set_picture(image.unwrap_or_default());
    let settings = ws.global::<SettingsData>();
    settings.set_theme_photo_available(photo.is_some_and(|path| path.is_file()));
    settings.set_theme_photo_on(visible);
    let note = if background.on && !visible { "Couldn't open the saved background. Choose a new picture." } else { "" };
    settings.set_theme_note(note.into());
}

/// Update from the latest saved preferences even when two workspaces are open.
fn commit(directory: &Path, update: impl FnOnce(&mut Appearance) -> Option<PathBuf>) -> anyhow::Result<Appearance> {
    fs::create_dir_all(directory)?;
    let lock = OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(directory.join("appearance.lock"))?;
    lock.try_lock().map_err(|e| anyhow::anyhow!("can't lock appearance preferences: {e}"))?;
    let mut next = load(directory)?;
    let obsolete = update(&mut next);
    crate::project::write_json(&directory.join("appearance.json"), &serde_json::to_value(&next)?)?;
    if let Some(path) = obsolete {
        let _ = fs::remove_file(path);
    }
    Ok(next)
}

fn save(ws: &Workspace, state: &RefCell<Appearance>, directory: &Path, display_style: Option<Style>,
        update: impl FnOnce(&mut Appearance) -> Option<PathBuf>) -> bool {
    match commit(directory, update) {
        Ok(mut next) => {
            if let Some(style) = display_style {
                next.style = style;
            }
            apply(ws, &next, directory);
            state.replace(next);
            true
        }
        Err(e) => {
            eprintln!("warning: can't save workspace appearance: {e}");
            ws.global::<SettingsData>().set_theme_note(
                "Couldn't save the theme. Try again, or close any other open Church Show window and retry.".into(),
            );
            false
        }
    }
}

fn encode_photo(source: &Path) -> anyhow::Result<Vec<u8>> {
    let mut reader = image::ImageReader::open(source)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(10_000);
    limits.max_image_height = Some(10_000);
    limits.max_alloc = Some(160 * 1024 * 1024);
    reader.limits(limits);
    let photo = reader.decode()?.thumbnail(1600, 1000);
    let photo = photo.blur((photo.width().max(photo.height()) as f32 / 90.0).max(1.0));
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 85).encode_image(&photo.to_rgb8())?;
    Ok(bytes)
}

fn import_photo(source: &Path, directory: &Path) -> Result<Background, &'static str> {
    let background = Background { on: true, photo: Some(churchshow::doc::new_id()) };
    let bytes = encode_photo(source).map_err(|e| {
        eprintln!("warning: can't read workspace picture: {e}");
        "Couldn't open this picture. Try a smaller JPEG or PNG."
    })?;
    let dest = background.path(directory).expect("generated photo id");
    crate::project::write_bytes(&dest, &bytes).map_err(|e| {
        eprintln!("warning: can't save workspace picture: {e}");
        "Couldn't save the picture. Check your available disk space and try again."
    })?;
    Ok(background)
}

pub(super) fn wire(ws: &Workspace) {
    let directory = churchshow::platform::app_dir().join("Appearance");
    let state = Rc::new(RefCell::new(load(&directory).unwrap_or_default()));
    apply(ws, &state.borrow(), &directory);
    let settings = ws.global::<SettingsData>();
    {
        let (weak, state, directory) = (ws.as_weak(), state.clone(), directory.clone());
        settings.on_pick_workspace_theme(move |brenton| {
            if let Some(ws) = weak.upgrade() {
                save(&ws, &state, &directory, None, |next| {
                    next.style = if brenton { Style::Brenton } else { Style::ChurchShow };
                    None
                });
            }
        });
    }
    {
        let (weak, state, directory) = (ws.as_weak(), state.clone(), directory.clone());
        settings.on_toggle_theme_photo(move |on| {
            if let Some(ws) = weak.upgrade() {
                let style = state.borrow().style;
                save(&ws, &state, &directory, Some(style), |next| {
                    next.background_mut(style).on = on;
                    None
                });
            }
        });
    }
    let weak = ws.as_weak();
    settings.on_choose_theme_photo(move |path| {
        let Some(ws) = weak.upgrade() else { return };
        let settings = ws.global::<SettingsData>();
        if settings.get_theme_photo_busy() {
            return;
        }
        settings.set_theme_photo_busy(true);
        settings.set_theme_note("".into());
        let style = state.borrow().style;
        let work_directory = directory.clone();
        let path = path.to_string();
        let (state, directory) = (state.clone(), directory.clone());
        super::menus::background(&ws, move || {
            let source = if path.is_empty() {
                churchshow::platform::choose_files("Choose a background picture", false).into_iter().next()
            } else {
                Some(PathBuf::from(path))
            };
            source.map(|source| import_photo(&source, &work_directory))
        }, move |ws, result| {
            let settings = ws.global::<SettingsData>();
            settings.set_theme_photo_busy(false);
            match result {
                Some(Ok(background)) => {
                    let new = background.path(&directory);
                    let display_style = state.borrow().style;
                    if !save(ws, &state, &directory, Some(display_style), |next| {
                        let slot = next.background_mut(style);
                        let old = slot.path(&directory);
                        *slot = background;
                        old
                    }) && let Some(path) = new {
                        let _ = fs::remove_file(path);
                    }
                }
                Some(Err(message)) => settings.set_theme_note(message.into()),
                None => {}
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_switches_are_saved_per_theme() {
        let mut state = Appearance::default();
        assert!(!state.current().on);
        state.style = Style::Brenton;
        state.brenton.on = true;
        state.style = Style::ChurchShow;
        assert!(!state.current().on);
        let saved = serde_json::to_vec(&state).unwrap();
        let mut reopened: Appearance = serde_json::from_slice(&saved).unwrap();
        reopened.style = Style::Brenton;
        assert!(reopened.current().on);
    }

    #[test]
    fn choosing_a_theme_keeps_a_picture_saved_by_another_workspace() {
        let directory = std::env::temp_dir().join(churchshow::doc::new_id());
        let before = load(&directory).unwrap();
        let photo = churchshow::doc::new_id();
        commit(&directory, |next| {
            next.brenton.photo = Some(photo.clone());
            next.brenton.on = true;
            None
        }).unwrap();
        assert_ne!(before, load(&directory).unwrap());
        let after = commit(&directory, |next| {
            next.style = Style::Brenton;
            None
        }).unwrap();
        assert_eq!(after.brenton.photo.as_deref(), Some(photo.as_str()));
        assert!(after.current().on);
        let toggled = commit(&directory, |next| {
            next.background_mut(Style::ChurchShow).on = true;
            None
        }).unwrap();
        assert_eq!(toggled.style, Style::Brenton);
        assert!(toggled.church_show.on);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn only_generated_photo_names_resolve_inside_appearance() {
        let directory = Path::new("Appearance");
        let mut background = Background { on: true, photo: Some("../settings.json".into()) };
        assert!(background.path(directory).is_none());
        background.photo = Some(churchshow::doc::new_id());
        let photo = background.path(directory).unwrap();
        assert_eq!(photo.parent(), Some(directory));
        assert_eq!(photo.extension().and_then(|ext| ext.to_str()), Some("jpg"));
    }
}
