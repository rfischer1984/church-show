//! Personal Planner clips travel as an immutable .bcog blob and its media refs.
//! Each service gets an editable local copy without adding it to the reusable library.

use super::{MAX_BODY, is_sha};
use anyhow::{Context, Result, ensure};
use churchshow::{
    doc::Doc,
    library::{Library, hash_file},
};
use serde_json::{Map, Value};
use sha2::Digest;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const SOURCE: &str = "file:blob:";

fn root(lib: &Library) -> PathBuf {
    lib.root().join("Planner Service Clips")
}

pub fn is_local(lib: &Library, path: &Path) -> bool {
    path.parent().and_then(Path::parent) == Some(root(lib).as_path())
        && path
            .file_stem()
            .and_then(|sha| sha.to_str())
            .is_some_and(is_sha)
        && path.extension().is_some_and(|ext| ext == "bcog")
}

fn media_sha(source: &str) -> Result<&str> {
    source
        .strip_prefix("blob:")
        .filter(|sha| is_sha(sha))
        .context("The Planner clip contains an invalid media reference.")
}

fn read_raw(path: &Path) -> Result<Doc> {
    ensure!(
        path.metadata()?.len() <= MAX_BODY,
        "The Planner clip is too large."
    );
    Doc::load(path)
}

pub fn materialize(
    lib: &Library,
    service: &str,
    sha: &str,
    mut fetch: impl FnMut(&str, &str) -> Result<PathBuf>,
) -> Result<PathBuf> {
    ensure!(
        is_sha(sha),
        "The service contains an invalid Planner clip reference."
    );
    let raw = fetch(sha, "Service clip.bcog")?;
    let mut clip = read_raw(&raw)?;
    ensure!(!clip.id.is_empty(), "The Planner clip is missing an ID.");
    clip.try_map_media_paths(|source| {
        let path = fetch(media_sha(source)?, "media")?;
        *source = path
            .to_str()
            .context("The clip media path is not valid text.")?
            .to_owned();
        Ok(())
    })?;
    let path = root(lib)
        .join(super::hash(&Value::String(service.into())))
        .join(format!("{sha}.bcog"));
    if !path.is_file() {
        let baseline = super::hash(&serde_json::to_value(&clip)?);
        fs::create_dir_all(path.parent().context("The service clip has no folder.")?)?;
        fs::write(path.with_extension("baseline"), baseline)?;
        clip.write_to(&path)?;
    }
    Ok(path)
}

/// Returns the portable source for a clip inside the service clip store. Untouched
/// clips retain the original bytes. A local edit creates a new immutable asset.
pub fn export(
    lib: &Library,
    pres: &super::Presentations,
    path: &Path,
    files: &mut BTreeMap<String, PathBuf>,
    names: &mut Map<String, Value>,
) -> Result<Option<String>> {
    if !is_local(lib, path) {
        return Ok(None);
    }
    let original = path
        .file_stem()
        .and_then(|sha| sha.to_str())
        .context("The clip is missing its hash.")?;
    let mut register = |sha: &str, path: PathBuf, name: &str| {
        names.insert(sha.to_owned(), name.into());
        files.insert(sha.to_owned(), path);
    };
    let mut clip = Doc::load(path)?;
    let local_hash = super::hash(&serde_json::to_value(&clip)?);
    let sha = if fs::read_to_string(path.with_extension("baseline"))
        .as_deref()
        .ok()
        == Some(local_hash.as_str())
    {
        let raw = pres
            .have(lib, original)?
            .context("The original Planner clip is missing.")?;
        let mut clip = read_raw(&raw)?;
        clip.try_map_media_paths(|source| {
            let sha = media_sha(source)?;
            let path = pres
                .have(lib, sha)?
                .context("The Planner clip's media is missing.")?;
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            register(sha, path, &name);
            Ok(())
        })?;
        register(original, raw, "Service clip.bcog");
        original.to_owned()
    } else {
        clip.try_map_media_paths(|source| {
            let file = PathBuf::from(source.as_str());
            let sha = hash_file(&file)?;
            let name = file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            register(&sha, file, &name);
            *source = format!("blob:{sha}");
            Ok(())
        })?;
        let bytes = serde_json::to_vec(&clip)?;
        let sha = super::hex(&sha2::Sha256::digest(&bytes));
        let snapshot = path.with_file_name(format!("{sha}.wire"));
        if !snapshot.is_file() {
            fs::write(&snapshot, bytes)?;
        }
        register(&sha, snapshot, "Service clip.bcog");
        sha
    };
    Ok(Some(format!("{SOURCE}{sha}")))
}
