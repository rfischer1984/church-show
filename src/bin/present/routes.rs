//! Which screens a presentation goes to ("All" unless set):
//! ~/Library/Application Support/Church Show/routes.json maps a source to screen ids
//! ("main" or an output id). Playlist items keep their own choice in playlists.json.

use std::collections::HashMap;
use std::path::PathBuf;

fn path() -> PathBuf {
    churchshow::platform::app_dir().join("routes.json")
}

pub fn read() -> HashMap<String, Vec<String>> {
    std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Sets (Some) or clears (None = all screens) the screens for `src`.
pub fn set(src: &str, screens: Option<Vec<String>>) -> anyhow::Result<()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = LOCK.lock().unwrap();
    let mut all = read();
    match screens {
        Some(s) => {
            all.insert(src.to_string(), s);
        }
        None => {
            all.remove(src);
        }
    }
    let p = path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    churchshow::safewrite::write(&p, &serde_json::to_vec_pretty(&all)?)?;
    Ok(())
}

/// The operator's own order for presentations in each library folder
/// (~/Library/Application Support/Church Show/order.json: library → file names).
pub mod order {
    use std::collections::HashMap;
    use churchshow::media::file_name as name;
    use std::path::{Path, PathBuf};

    fn path() -> PathBuf {
        churchshow::platform::app_dir().join("order.json")
    }

    fn read() -> HashMap<String, Vec<String>> {
        std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Sorts `files` by the saved order; files not in it keep their (alphabetical) place after.
    pub fn apply(library: &str, files: &mut [PathBuf]) {
        let saved = read().remove(library).unwrap_or_default();
        files.sort_by_key(|f| saved.iter().position(|n| *n == name(f)).unwrap_or(usize::MAX));
    }

    /// Saves `files` (already in display order) with `new_file` inserted at `index`.
    pub fn insert(library: &str, mut files: Vec<PathBuf>, new_file: &Path, index: usize) -> anyhow::Result<()> {
        files.retain(|f| f != new_file);
        let at = index.min(files.len());
        files.insert(at, new_file.to_path_buf());
        let mut all = read();
        all.insert(library.to_string(), files.iter().map(|f| name(f)).collect());
        let p = path();
        std::fs::create_dir_all(p.parent().unwrap())?;
        churchshow::safewrite::write(&p, &serde_json::to_vec_pretty(&all)?)?;
        Ok(())
    }
}
