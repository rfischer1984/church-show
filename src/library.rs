//! Church Show's own library on this computer: a SQLite database
//! (`library.sqlite`) for songs (lyrics) and the media index, plus a media store
//! the app manages (`Media/<aa>/<hash>/<original name>`), so imported pictures,
//! videos and audio don't depend on the folders they came from.
//!
//! Everything lives in the app data folder (never a cloud-synced folder):
//! ~/Library/Application Support/Church Show/Library on macOS,
//! %APPDATA%\Church Show\Library on Windows.

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::{Path, PathBuf};

const SCHEMA: u32 = 4;

/// The library's independent presentations made from selected slides.
pub const SERVICE_CLIPS_FOLDER: &str = "Service Clips";

pub fn service_clips_dir(library: &Path) -> PathBuf {
    library.join(SERVICE_CLIPS_FOLDER)
}

/// Includes clips that an older client downloaded into the regular library.
pub fn service_clip_files(library: &Path) -> Result<Vec<PathBuf>> {
    fn files(dir: &Path) -> Result<Vec<PathBuf>> {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_file() && crate::doc::is_native_path(&entry.path()) {
                files.push(entry.path());
            }
        }
        Ok(files)
    }
    let mut clips = files(&service_clips_dir(library))?;
    clips.extend(files(library)?.into_iter().filter(|path| is_marked_service_clip_file(path)));
    clips.sort_by_key(|p| (p.file_name().map(|n| n.to_string_lossy().to_lowercase()), p.clone()));
    Ok(clips)
}

/// What the lists need to know about a presentation file without opening it each time.
#[derive(Clone, Debug, PartialEq)]
pub struct DeckFacts {
    /// A service's own copy of slides (a group), not a presentation of its own.
    pub service_clip: bool,
    /// The presentation's own id, the same on every computer it syncs to.
    pub id: String,
}

pub fn is_marked_service_clip_file(path: &Path) -> bool {
    deck_facts(path).is_some_and(|f| f.service_clip)
}

/// A presentation file's facts, read once until the file changes. None if it can't be read (or isn't downloaded yet).
pub fn deck_facts(path: &Path) -> Option<DeckFacts> {
    use std::sync::Mutex;
    use std::time::SystemTime;

    type Stamp = (u64, SystemTime);
    static CACHE: std::sync::LazyLock<Mutex<std::collections::HashMap<PathBuf, (Stamp, DeckFacts)>>> =
        std::sync::LazyLock::new(Default::default);
    let meta = std::fs::symlink_metadata(path).ok().filter(std::fs::Metadata::is_file)?;
    let stamp = meta.modified().ok().map(|modified| (meta.len(), modified));
    if let Some(stamp) = stamp
        && let Some((_, facts)) = CACHE.lock().unwrap().get(path).filter(|(known, _)| *known == stamp)
    {
        return Some(facts.clone());
    }
    if crate::media::is_online_only(path) {
        return None;
    }
    let doc = crate::doc::Doc::load(path).ok()?;
    let facts = DeckFacts { service_clip: is_service_clip(&doc), id: doc.id };
    if let Some(stamp) = stamp {
        let mut cache = CACHE.lock().unwrap();
        if cache.len() >= 16_384 {
            cache.clear();
        }
        cache.insert(path.to_path_buf(), (stamp, facts.clone()));
    }
    Some(facts)
}

// An unused group is invisible in the slide grid, and 0.41 round-trips the
// group list when it opens, edits, or makes a sync conflict copy of a document.
const SERVICE_CLIP_GROUP: &str = "church-show:service-clip";

pub fn is_service_clip(doc: &crate::doc::Doc) -> bool {
    doc.groups.iter().any(is_service_clip_group)
}

pub(crate) fn is_service_clip_group(group: &crate::doc::Group) -> bool {
    group.id == SERVICE_CLIP_GROUP
}

pub fn mark_service_clip(doc: &mut crate::doc::Doc) {
    if !is_service_clip(doc) {
        doc.groups.push(crate::doc::Group {
            id: SERVICE_CLIP_GROUP.to_string(),
            name: String::new(),
            color: None,
        });
    }
}

/// Themes sync as presentations marked like service clips, and go in the Themes folder.
pub const THEMES_FOLDER: &str = "Themes";
const THEME_GROUP: &str = "church-show:theme";

pub fn themes_dir(library: &Path) -> PathBuf {
    library.join(THEMES_FOLDER)
}

pub fn is_theme(doc: &crate::doc::Doc) -> bool {
    doc.groups.iter().any(|group| group.id == THEME_GROUP)
}

pub fn mark_theme(doc: &mut crate::doc::Doc) {
    if !is_theme(doc) {
        doc.groups.push(crate::doc::Group { id: THEME_GROUP.to_string(), name: String::new(), color: None });
    }
}

/// Writes an independent copy to a free path chosen by the service transaction.
pub fn write_service_clip(path: &Path, mut clip: crate::doc::Doc) -> Result<()> {
    anyhow::ensure!(!clip.slides.is_empty(), "Select slides to make a clip");
    anyhow::ensure!(crate::doc::is_native_path(path) && !path.try_exists()?, "The clip name is already in use");
    clip.id = crate::doc::new_id();
    mark_service_clip(&mut clip);
    clip.name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    clip.write_to(path)
}

/// A recoverable batch of files moved between Service Clips and its local trash.
#[derive(Clone)]
pub struct ServiceClipTrash {
    files: Vec<PathBuf>,
    trash: PathBuf,
}

impl ServiceClipTrash {
    pub fn new(library: &Path, files: Vec<PathBuf>) -> Result<Self> {
        let folder = service_clips_dir(library);
        anyhow::ensure!(files.iter().all(|path| {
            crate::doc::is_native_path(path)
                && (path.parent() == Some(&folder)
                    || (path.parent() == Some(library) && is_marked_service_clip_file(path)))
        }), "Expected files in Service Clips");
        let trash = folder.join(".Trash").join(crate::doc::new_id());
        Ok(Self { files, trash })
    }

    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    pub fn move_files(&self, restore: bool) -> Result<()> {
        if self.files.is_empty() {
            return Ok(());
        }
        let moves: Vec<_> = self.files.iter().enumerate().map(|(index, path)| {
            let trashed = self.trash.join(index.to_string()).join(path.file_name().unwrap());
            if restore { (trashed, path.clone()) } else { (path.clone(), trashed) }
        }).collect();
        for (from, to) in &moves {
            anyhow::ensure!(from.is_file() && !to.try_exists()?, "Could not move “{}”: a file is missing or the name is in use", from.display());
        }
        for (_, to) in &moves {
            std::fs::create_dir_all(to.parent().unwrap())?;
        }
        for (i, (from, to)) in moves.iter().enumerate() {
            if let Err(error) = std::fs::rename(from, to) {
                for (from, to) in moves[..i].iter().rev() {
                    std::fs::rename(to, from).with_context(|| format!("Could not roll back a move after {error}: {}", to.display()))?;
                }
                return Err(error).with_context(|| format!("Could not move {}", from.display()));
            }
        }
        if restore {
            for (from, _) in &moves {
                let _ = std::fs::remove_dir(from.parent().unwrap());
            }
            let _ = std::fs::remove_dir(&self.trash);
        }
        Ok(())
    }
}

pub struct Library {
    db: Connection,
    root: PathBuf,
}

/// A song: words with section headers ("Verse 1", "Chorus", …).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub author: String,
    pub copyright: String,
    pub ccli: String,
    /// The words. A line that is only a section name ("Verse 1", "[Chorus]")
    /// starts a section; a blank line starts a new slide inside a section.
    pub lyrics: String,
    /// The order sections are sung in ("V1 C V2 C B C", or "Verse 1, Chorus, …").
    /// Empty: as written in the words.
    pub order: String,
}

/// A picture, video or audio file kept in the library.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MediaItem {
    pub hash: String,
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
}

/// One section of a song and its slides (each a few lines).
#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub name: String,
    pub slides: Vec<String>,
}

impl Library {
    /// The library in the app data folder (made on first use).
    pub fn open_default() -> Result<Library> {
        Library::open(&crate::platform::app_dir().join("Library"))
    }

    pub fn open(root: &Path) -> Result<Library> {
        std::fs::create_dir_all(root.join("Media"))?;
        let db = Connection::open(root.join("library.sqlite")).context("can't open the library database")?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON; PRAGMA synchronous=NORMAL;")?;
        let lib = Library { db, root: root.to_path_buf() };
        lib.migrate()?;
        Ok(lib)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where library media files live.
    pub fn media_dir(&self) -> PathBuf {
        self.root.join("Media")
    }

    fn migrate(&self) -> Result<()> {
        let v: u32 = self.db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if v > SCHEMA {
            anyhow::bail!("this library was made by a newer Church Show");
        }
        if v < 1 {
            self.db.execute_batch(
                "BEGIN;
                 CREATE TABLE songs(
                    id TEXT PRIMARY KEY, title TEXT NOT NULL, author TEXT NOT NULL DEFAULT '',
                    copyright TEXT NOT NULL DEFAULT '', ccli TEXT NOT NULL DEFAULT '',
                    lyrics TEXT NOT NULL, created INTEGER NOT NULL, modified INTEGER NOT NULL);
                 CREATE TABLE media(
                    hash TEXT PRIMARY KEY, name TEXT NOT NULL, path TEXT NOT NULL,
                    size INTEGER NOT NULL, created INTEGER NOT NULL);
                 CREATE VIRTUAL TABLE song_search USING fts5(id UNINDEXED, title, lyrics, author, tokenize='unicode61 remove_diacritics 2');
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        if v < 2 {
            self.db.execute_batch(
                "BEGIN;
                 ALTER TABLE songs ADD COLUMN song_order TEXT NOT NULL DEFAULT '';
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        }
        if v < 3 {
            self.db.execute_batch(
                "BEGIN;
                 CREATE TABLE prefs(key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 PRAGMA user_version = 3;
                 COMMIT;",
            )?;
        }
        if v < 4 {
            // Library sync: what each item was when it last matched the server.
            self.db.execute_batch(
                "BEGIN;
                 CREATE TABLE sync_state(kind TEXT NOT NULL, id TEXT NOT NULL, rev INTEGER NOT NULL, hash TEXT NOT NULL,
                    PRIMARY KEY(kind, id));
                 PRAGMA user_version = 4;
                 COMMIT;",
            )?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ songs

    /// Adds a song (new id) or updates one (same id). Returns its id.
    pub fn save_song(&self, song: &Song) -> Result<String> {
        let title = song.title.trim();
        anyhow::ensure!(!title.is_empty(), "give the song a title");
        anyhow::ensure!(title.len() <= 200 && song.lyrics.len() <= 200_000, "that song is too long");
        let id = if song.id.is_empty() { crate::doc::new_id() } else { song.id.clone() };
        let t = crate::platform::unix_now();
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO songs(id, title, author, copyright, ccli, lyrics, created, modified, song_order) VALUES(?1,?2,?3,?4,?5,?6,?7,?7,?8)
             ON CONFLICT(id) DO UPDATE SET title=?2, author=?3, copyright=?4, ccli=?5, lyrics=?6, modified=?7, song_order=?8",
            params![id, title, song.author.trim(), song.copyright.trim(), song.ccli.trim(), song.lyrics, t, song.order.trim()],
        )?;
        tx.execute("DELETE FROM song_search WHERE id = ?1", params![id])?;
        tx.execute("INSERT INTO song_search(id, title, lyrics, author) VALUES(?1,?2,?3,?4)", params![id, title, song.lyrics, song.author.trim()])?;
        tx.commit()?;
        Ok(id)
    }

    pub fn song(&self, id: &str) -> Result<Option<Song>> {
        Ok(self
            .db
            .query_row("SELECT id, title, author, copyright, ccli, lyrics, song_order FROM songs WHERE id = ?1", params![id], |r| {
                Ok(Song { id: r.get(0)?, title: r.get(1)?, author: r.get(2)?, copyright: r.get(3)?, ccli: r.get(4)?, lyrics: r.get(5)?, order: r.get(6)? })
            })
            .optional()?)
    }

    pub fn delete_song(&self, id: &str) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM songs WHERE id = ?1", params![id])?;
        tx.execute("DELETE FROM song_search WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    /// Songs by title, or the ones matching `query` (title, words or author;
    /// best matches first). At most `limit`.
    pub fn songs(&self, query: &str, limit: usize) -> Result<Vec<Song>> {
        let row = |r: &rusqlite::Row| Ok(Song { id: r.get(0)?, title: r.get(1)?, author: r.get(2)?, copyright: r.get(3)?, ccli: r.get(4)?, lyrics: r.get(5)?, order: r.get(6)? });
        let terms: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .filter(|w| !w.is_empty())
            .map(|w| format!("\"{}\"*", w.replace('"', "")))
            .collect();
        if terms.is_empty() {
            let mut st = self.db.prepare("SELECT id, title, author, copyright, ccli, lyrics, song_order FROM songs ORDER BY title COLLATE NOCASE LIMIT ?1")?;
            return Ok(st.query_map(params![limit as i64], row)?.collect::<rusqlite::Result<_>>()?);
        }
        let mut st = self.db.prepare(
            "SELECT s.id, s.title, s.author, s.copyright, s.ccli, s.lyrics, s.song_order FROM song_search f JOIN songs s ON s.id = f.id
             WHERE song_search MATCH ?1 ORDER BY bm25(song_search, 0.0, 10.0, 1.0, 2.0) LIMIT ?2",
        )?;
        Ok(st.query_map(params![terms.join(" AND "), limit as i64], row)?.collect::<rusqlite::Result<_>>()?)
    }

    pub fn song_count(&self) -> Result<usize> {
        Ok(self.db.query_row("SELECT COUNT(*) FROM songs", [], |r| r.get::<_, i64>(0))? as usize)
    }

    // ------------------------------------------------------------------ sync state

    /// What a synced item was when it last matched the server: (rev, content hash).
    pub fn sync_state(&self, kind: &str) -> Result<std::collections::HashMap<String, (i64, String)>> {
        let mut st = self.db.prepare("SELECT id, rev, hash FROM sync_state WHERE kind = ?1")?;
        let rows = st.query_map(params![kind], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, i64>(1)?, r.get::<_, String>(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_sync_state(&self, kind: &str, id: &str, rev: i64, hash: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO sync_state(kind, id, rev, hash) VALUES(?1, ?2, ?3, ?4) ON CONFLICT(kind, id) DO UPDATE SET rev = ?3, hash = ?4",
            params![kind, id, rev, hash],
        )?;
        Ok(())
    }

    pub fn forget_sync_state(&self, kind: &str, id: &str) -> Result<()> {
        self.db.execute("DELETE FROM sync_state WHERE kind = ?1 AND id = ?2", params![kind, id])?;
        Ok(())
    }

    /// Starts over (another account or server, or the server restored a backup).
    pub fn clear_sync_state(&self) -> Result<()> {
        self.db.execute("DELETE FROM sync_state", [])?;
        Ok(())
    }

    // ------------------------------------------------------------------ prefs

    /// A setting for this computer (e.g. panel sizes), as JSON.
    pub fn pref(&self, key: &str) -> Result<Option<serde_json::Value>> {
        let v: Option<String> = self.db.query_row("SELECT value FROM prefs WHERE key = ?1", params![key], |r| r.get(0)).optional()?;
        Ok(v.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn set_pref(&self, key: &str, value: &serde_json::Value) -> Result<()> {
        self.db.execute(
            "INSERT INTO prefs(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    /// The names of the settings that start with this.
    pub fn prefs_starting(&self, with: &str) -> Result<Vec<String>> {
        let mut st = self.db.prepare("SELECT key FROM prefs WHERE substr(key, 1, length(?1)) = ?1")?;
        Ok(st.query_map(params![with], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    // ------------------------------------------------------------------ media

    /// Copies a picture, video or audio file into the library (once: the same
    /// file imported again, under any name, gives the copy already there).
    /// Returns where it is kept.
    pub fn add_media(&self, src: &Path) -> Result<PathBuf> {
        let staged = stage_media(&self.root, src)?;
        self.commit_media(staged)
    }

    /// `path` as the library keeps it, when it's one of its own files (Media/ab/<hash>/name), so it isn't copied again.
    pub fn own_media(&self, path: &Path) -> Option<PathBuf> {
        let hash = path.parent()?.file_name()?.to_str().filter(|h| h.len() == 64)?;
        let kept = self.db.query_row("SELECT path FROM media WHERE hash = ?1", params![hash], |r| r.get::<_, String>(0)).optional().ok()?.map(PathBuf::from)?;
        let same = kept == path || std::fs::canonicalize(&kept).ok().is_some_and(|k| std::fs::canonicalize(path).ok() == Some(k));
        (same && kept.is_file()).then_some(kept)
    }

    /// Files a copy made by [`stage_media`] (quick: the copying and hashing are
    /// already done, so the library isn't held up by a big video).
    pub fn commit_media(&self, staged: Staged) -> Result<PathBuf> {
        let Staged { tmp, hash, name } = staged;
        if let Some(p) = self
            .db
            .query_row("SELECT path FROM media WHERE hash = ?1", params![hash], |r| r.get::<_, String>(0))
            .optional()?
            .map(PathBuf::from)
            .filter(|p| p.is_file())
        {
            let _ = std::fs::remove_file(&tmp);
            return Ok(p);
        }
        let dir = self.media_dir().join(&hash[..2]).join(&hash);
        std::fs::create_dir_all(&dir)?;
        let dest = dir.join(&name);
        if dest.is_file() {
            let _ = std::fs::remove_file(&tmp);
        } else if let Err(e) = std::fs::rename(&tmp, &dest) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e).context("can't file the copy in the library");
        }
        let size = std::fs::metadata(&dest)?.len();
        self.db.execute(
            "INSERT INTO media(hash, name, path, size, created) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(hash) DO UPDATE SET path=?3, size=?4",
            params![hash, name, dest.display().to_string(), size as i64, crate::platform::unix_now()],
        )?;
        Ok(dest)
    }

    /// Where a downloaded file is put while it arrives (then filed with [`Library::file_download`]).
    pub fn incoming(&self) -> Result<PathBuf> {
        let dir = self.media_dir().join(".incoming");
        std::fs::create_dir_all(&dir)?;
        Ok(dir.join(format!("{}.part", crate::doc::new_id())))
    }

    /// Files a downloaded copy whose hash was already checked.
    pub fn file_download(&self, tmp: PathBuf, hash: &str, name: &str) -> Result<PathBuf> {
        let name = Path::new(name).file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.starts_with('.')).unwrap_or_else(|| "media".into());
        self.commit_media(Staged { tmp, hash: hash.into(), name })
    }

    /// The library's copy of a file, by hash.
    pub fn media_path(&self, hash: &str) -> Result<Option<PathBuf>> {
        Ok(self.db.query_row("SELECT path FROM media WHERE hash = ?1", params![hash], |r| r.get::<_, String>(0)).optional()?.map(PathBuf::from).filter(|p| p.is_file()))
    }

    pub fn media(&self) -> Result<Vec<MediaItem>> {
        let mut st = self.db.prepare("SELECT hash, name, path, size FROM media ORDER BY name COLLATE NOCASE")?;
        Ok(st
            .query_map([], |r| Ok(MediaItem { hash: r.get(0)?, name: r.get(1)?, path: PathBuf::from(r.get::<_, String>(2)?), size: r.get::<_, i64>(3)? as u64 }))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// A consistent copy of the database (safe while Church Show is running).
    pub fn backup_to(&self, dest: &Path) -> Result<()> {
        anyhow::ensure!(!dest.exists(), "that file already exists");
        self.db.execute("VACUUM INTO ?1", params![dest.display().to_string()])?;
        Ok(())
    }
}

/// A copy of a media file waiting to be filed in the library, with the hash of
/// exactly the bytes copied.
pub struct Staged {
    tmp: PathBuf,
    hash: String,
    name: String,
}

/// Copies `src` into the library's staging area, hashing the same bytes as they
/// are copied (a file that changes meanwhile can't end up under the wrong hash).
/// Needs no database, so it can run without holding the library.
pub fn stage_media(root: &Path, src: &Path) -> Result<Staged> {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    anyhow::ensure!(src.is_file(), "file not found: {}", src.display());
    let name = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "media".into());
    let dir = root.join("Media").join(".incoming");
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!("{}.part", crate::doc::new_id()));
    let res = (|| -> Result<String> {
        let mut input = std::fs::File::open(src)?;
        let mut out = std::fs::File::create(&tmp)?;
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            out.write_all(&buf[..n])?;
        }
        out.sync_all()?;
        Ok(hex(&h.finalize()))
    })();
    match res {
        Ok(hash) => Ok(Staged { tmp, hash, name }),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e).with_context(|| format!("can't copy {} into the library", src.display()))
        }
    }
}

/// Bytes as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-256 of a file, as hex.
pub fn hash_file(p: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

// ------------------------------------------------------------------ lyrics

const SECTION_WORDS: &[&str] = &[
    "verse", "chorus", "pre-chorus", "prechorus", "pre chorus", "bridge", "tag", "intro", "outro", "ending", "refrain", "interlude",
    "vamp", "instrumental", "coda", "turnaround", "post-chorus", "breakdown",
];

/// "Verse 1", "[Chorus]", "CHORUS 2:", "V1" → the section name; anything else → None.
pub fn section_name(line: &str) -> Option<String> {
    let t = line.trim().trim_start_matches('[').trim_end_matches(']').trim_end_matches(':').trim();
    if t.is_empty() || t.len() > 24 {
        return None;
    }
    let lower = t.to_lowercase();
    let word = SECTION_WORDS.iter().find(|w| lower.starts_with(*w))?;
    let rest = lower[word.len()..].trim();
    // Only a number (or nothing) may follow: "Verse 1", not "Verse of the day".
    if !rest.is_empty() && !rest.chars().all(|c| c.is_ascii_digit() || c == ' ' || c == 'x') {
        return None;
    }
    let mut name: String = t.chars().take(1).flat_map(|c| c.to_uppercase()).chain(t.chars().skip(1).map(|c| c.to_ascii_lowercase())).collect();
    if let Some(i) = name.find('-') {
        // "Pre-chorus" → "Pre-Chorus"
        let (a, b) = name.split_at(i + 1);
        name = format!("{a}{}", b.chars().take(1).flat_map(|c| c.to_uppercase()).chain(b.chars().skip(1)).collect::<String>());
    }
    Some(name)
}

/// The song's sections and slides. Words before the first section header go in
/// "Verse". A blank line starts a new slide; long stanzas are split every
/// `max_lines` lines.
pub fn sections(lyrics: &str, max_lines: usize) -> Vec<Section> {
    let max_lines = max_lines.max(1);
    let mut out: Vec<Section> = Vec::new();
    let mut stanza: Vec<String> = Vec::new();
    let flush = |out: &mut Vec<Section>, stanza: &mut Vec<String>| {
        if stanza.is_empty() {
            return;
        }
        if out.is_empty() {
            out.push(Section { name: "Verse".into(), slides: vec![] });
        }
        for chunk in stanza.chunks(max_lines) {
            out.last_mut().unwrap().slides.push(chunk.join("\n"));
        }
        stanza.clear();
    };
    for raw in lyrics.lines() {
        let line = raw.trim_end();
        if let Some(name) = section_name(line) {
            flush(&mut out, &mut stanza);
            out.push(Section { name, slides: vec![] });
        } else if line.trim().is_empty() {
            flush(&mut out, &mut stanza);
        } else {
            stanza.push(line.trim().to_string());
        }
    }
    flush(&mut out, &mut stanza);
    // A section named again without its words ("Chorus" on its own) is sung again
    // there: copy in the words it had before.
    for i in 0..out.len() {
        if out[i].slides.is_empty()
            && let Some(prev) = out[..i].iter().find(|p| same_section(&p.name, &out[i].name) && !p.slides.is_empty())
        {
            out[i].slides = prev.slides.clone();
        }
    }
    out.retain(|s| !s.slides.is_empty());
    out
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

fn same_section(a: &str, b: &str) -> bool {
    squash(a) == squash(b)
}

/// "V1" → "verse1", "C" → "chorus", "PC" → "prechorus", "Bridge 2" → "bridge2".
fn order_key(token: &str) -> String {
    let t = squash(token);
    let split = t.find(|c: char| c.is_ascii_digit()).unwrap_or(t.len());
    let (word, num) = t.split_at(split);
    let word = match word {
        "v" => "verse",
        "c" | "ch" => "chorus",
        "pc" | "p" | "pre" => "prechorus",
        "b" | "br" => "bridge",
        "t" => "tag",
        "i" | "in" => "intro",
        "o" | "out" => "outro",
        "e" | "end" => "ending",
        "r" => "refrain",
        "it" | "int" => "interlude",
        w => w,
    };
    format!("{word}{num}")
}

/// The song in the order it's sung: `order` names sections ("V1 C V2 C B C" or
/// "Verse 1, Chorus, Verse 2, Chorus") and each is copied in every time it's
/// named. Empty `order`: as written. "C" also finds "Chorus 1" when the song has
/// only numbered choruses.
pub fn sections_in_order(lyrics: &str, order: &str, max_lines: usize) -> Vec<Section> {
    let written = sections(lyrics, max_lines);
    let tokens: Vec<String> = if order.contains(',') {
        order.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
    } else {
        // Spaces: "V1 C V2" — a number after a word belongs to it ("Verse 1").
        let mut out: Vec<String> = Vec::new();
        for w in order.split_whitespace() {
            match out.last_mut() {
                Some(last) if w.chars().all(|c| c.is_ascii_digit()) && !last.chars().any(|c| c.is_ascii_digit()) => {
                    last.push(' ');
                    last.push_str(w);
                }
                _ => out.push(w.to_string()),
            }
        }
        out
    };
    if tokens.is_empty() {
        return written;
    }
    let mut out = Vec::new();
    // A song is never sung in more than 100 parts (a longer order is cut there).
    for t in tokens.into_iter().take(100) {
        let key = order_key(&t);
        let found = written
            .iter()
            .find(|s| squash(&s.name) == key)
            .or_else(|| written.iter().find(|s| squash(&s.name).starts_with(&key) && !key.chars().any(|c| c.is_ascii_digit())));
        if let Some(s) = found {
            out.push(s.clone());
        }
    }
    if out.is_empty() { written } else { out }
}

/// A name for each of the song's sections, in the order sung: "Chorus", or "Verse#2" for the second section
/// written as "Verse" when its words are different (so the right one is found again).
pub fn part_names(song: &Song) -> Vec<String> {
    let written = sections(&song.lyrics, usize::MAX);
    sections_in_order(&song.lyrics, &song.order, usize::MAX)
        .iter()
        .map(|s| {
            let same = written.iter().filter(|w| same_section(&w.name, &s.name));
            match same.clone().position(|w| w.slides == s.slides) {
                Some(n) if n > 0 => format!("{}#{}", s.name, n + 1),
                _ => s.name.clone(),
            }
        })
        .collect()
}

/// The song with only these parts (names from `part_names`), in that order. Parts it no longer has are left
/// out; None when it has none of them.
pub fn only_parts(song: &Song, parts: &[String]) -> Option<Song> {
    let written = sections(&song.lyrics, usize::MAX);
    let words: Vec<String> = parts
        .iter()
        .filter_map(|p| {
            let (name, n) = p.rsplit_once('#').and_then(|(a, n)| Some((a, n.parse::<usize>().ok()?))).unwrap_or((p, 1));
            let s = written.iter().filter(|w| same_section(&w.name, name)).nth(n.max(1) - 1)?;
            Some(format!("[{}]\n{}", s.name, s.slides.join("\n\n")))
        })
        .collect();
    (!words.is_empty()).then(|| Song { lyrics: words.join("\n\n"), order: String::new(), ..song.clone() })
}

/// Reads a lyrics text file (e.g. from SongSelect): the first line is the title;
/// "Words and Music by…", "©…" and "CCLI Song #…" lines become the song's details.
pub fn parse_song_text(text: &str, fallback_title: &str) -> Song {
    let mut lines: Vec<&str> = text.lines().collect();
    while lines.first().is_some_and(|l| l.trim().is_empty()) {
        lines.remove(0);
    }
    let mut song = Song::default();
    // A first line that isn't a section header is the title.
    if let Some(first) = lines.first().filter(|l| section_name(l).is_none() && l.trim().len() <= 120) {
        song.title = first.trim().to_string();
        lines.remove(0);
    }
    let mut body = Vec::new();
    for l in lines {
        let t = l.trim();
        let lower = t.to_lowercase();
        if let Some(n) = lower.strip_prefix("ccli song #").or_else(|| lower.strip_prefix("ccli song number")).or_else(|| lower.strip_prefix("ccli #")) {
            song.ccli = n.trim_matches([' ', ':', '#']).to_string();
        } else if lower.starts_with("ccli license") || lower.starts_with("for use solely") || lower.starts_with("note: reproduction") {
            // License footer: not part of the words.
        } else if t.starts_with('©') || lower.starts_with("copyright") {
            song.copyright = t.to_string();
        } else if lower.starts_with("words and music by") || lower.starts_with("words by") || lower.starts_with("music by") || lower.starts_with("written by") {
            song.author = t.split_once("by").map(|(_, a)| a.trim().to_string()).unwrap_or_default();
        } else {
            body.push(l);
        }
    }
    song.lyrics = body.join("\n").trim().to_string();
    if song.title.is_empty() {
        song.title = fallback_title.trim().to_string();
    }
    song
}

fn group_color(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if n.starts_with("chorus") || n.starts_with("refrain") {
        "#d6453d"
    } else if n.starts_with("pre") {
        "#e08a2c"
    } else if n.starts_with("bridge") {
        "#8e5bd0"
    } else if n.starts_with("tag") || n.starts_with("ending") || n.starts_with("outro") || n.starts_with("coda") {
        "#2e9e6b"
    } else {
        "#3d7bd6"
    }
}

/// A song as a presentation: one slide per stanza, grouped by section, in the
/// look of `template`'s first slide. Its words box gets the lyrics, with no more
/// lines per slide than that box holds; a reference box is left off.
pub fn song_doc(song: &Song, template: Option<&crate::doc::Doc>, max_lines: usize) -> Result<crate::doc::Doc> {
    use crate::doc::{self, Group};
    anyhow::ensure!(!sections(&song.lyrics, 1).is_empty(), "“{}” has no words yet", song.title);
    let mut d = doc::Doc::new(song.title.trim());
    let mut proto = match template.and_then(|t| t.slides.iter().find(|s| !s.boxes.is_empty())) {
        Some(s) => {
            let t = template.unwrap();
            d.size = t.size;
            d.background = t.background.clone();
            d.transition = t.transition;
            s.clone()
        }
        None => lyric_slide(),
    };
    let (main, reference) = crate::scripture::doc_roles(&proto);
    let mut main = main.ok_or_else(|| anyhow::anyhow!("the style's first slide has no text box"))?;
    if let Some(r) = reference.filter(|r| *r != main) {
        proto.boxes.remove(r);
        if r < main {
            main -= 1;
        }
    }
    let secs = sections_in_order(&song.lyrics, &song.order, max_lines.min(lines_that_fit(&proto.boxes[main])).max(1));
    for sec in secs {
        let gid = match d.groups.iter().find(|g| g.name == sec.name) {
            Some(g) => g.id.clone(),
            None => {
                let id = doc::new_id();
                d.groups.push(Group { id: id.clone(), name: sec.name.clone(), color: Some(group_color(&sec.name).into()) });
                id
            }
        };
        for text in &sec.slides {
            let mut s = proto.clone();
            s.id = doc::new_id();
            s.group = Some(gid.clone());
            for b in &mut s.boxes {
                b.id = doc::new_id();
            }
            let sid = s.id.clone();
            d.slides.push(s);
            d.set_text(&sid, main, text)?;
        }
    }
    Ok(d)
}

/// Lines per song slide in `template`'s look: `max_lines`, or fewer when its
/// words box holds fewer.
pub fn lines_per_slide(template: Option<&crate::doc::Doc>, max_lines: usize) -> usize {
    let proto = template.and_then(|t| t.slides.iter().find(|s| !s.boxes.is_empty())).cloned().unwrap_or_else(lyric_slide);
    match crate::scripture::doc_roles(&proto).0 {
        Some(main) => max_lines.min(lines_that_fit(&proto.boxes[main])).max(1),
        None => max_lines.max(1),
    }
}

/// How many lines of words fit in `b` at the size its words use (else its own text size), at least one.
fn lines_that_fit(b: &crate::doc::TBox) -> usize {
    let room = b.h - b.margins[1] - b.margins[3];
    let size = b.paragraphs.iter().flat_map(|p| &p.runs).map(|r| r.style.size).find(|s| *s > 0.0).unwrap_or(b.style.size);
    let line = size.max(1.0) * 1.2;
    ((room / line).floor() as usize).max(1)
}

/// The default look for lyrics: big white centered words on black.
fn lyric_slide() -> crate::doc::Slide {
    use crate::doc::{Size, Slide, Style, TBox};
    let style = Style { font: "Helvetica Neue".into(), size: 80.0, color: "#ffffff".into(), bold: true, ..Style::default() };
    let mut words = TBox::new("Lyrics", 120.0, 140.0, 1680.0, 800.0, style, "center");
    words.fit = "shrink".into();
    words.role = "body".into();
    Slide { boxes: vec![words], ..Slide::blank(Size { w: 1920.0, h: 1080.0 }) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_cut_to_some_parts_keeps_their_words() {
        let song = Song { title: "S".into(), lyrics: "Verse 1\none\n\ntwo\n\nChorus\nsing\n\nVerse 2\nthree\n\nVerse 2\nother".into(), order: String::new(), ..Default::default() };
        assert_eq!(part_names(&song), ["Verse 1", "Chorus", "Verse 2", "Verse 2#2"]);
        let sung = Song { order: "V1 C V2 C".into(), ..song.clone() };
        assert_eq!(part_names(&sung), ["Verse 1", "Chorus", "Verse 2", "Chorus"]);
        let cut = only_parts(&sung, &["Verse 1".into(), "Verse 2#2".into(), "Chorus".into(), "Gone".into()]).unwrap();
        let got: Vec<(String, Vec<String>)> = sections_in_order(&cut.lyrics, &cut.order, 4).into_iter().map(|s| (s.name, s.slides)).collect();
        assert_eq!(got, [
            ("Verse 1".to_string(), vec!["one".to_string(), "two".into()]),
            ("Verse 2".into(), vec!["other".into()]),
            ("Chorus".into(), vec!["sing".into()]),
        ]);
        assert!(only_parts(&song, &["Bridge".into()]).is_none());
    }

    fn temp() -> PathBuf {
        let p = std::env::temp_dir().join(format!("cs-library-test-{}", crate::doc::new_id()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn the_librarys_own_file_is_used_as_it_is() {
        let dir = temp();
        let lib = Library::open(&dir.join("Library")).unwrap();
        let picture = dir.join("hills.png");
        std::fs::write(&picture, b"a picture").unwrap();
        assert_eq!(lib.own_media(&picture), None, "not in the library yet");
        let kept = lib.commit_media(stage_media(lib.root(), &picture).unwrap()).unwrap();
        assert_eq!(lib.own_media(&kept), Some(kept.clone()));
        // A file from somewhere else in a folder with the same name is still copied in.
        let other = dir.join(kept.parent().unwrap().file_name().unwrap());
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("hills.png"), b"another picture").unwrap();
        assert_eq!(lib.own_media(&other.join("hills.png")), None);
        std::fs::remove_file(&kept).unwrap();
        assert_eq!(lib.own_media(&kept), None, "deleted");
    }

    const GRACE: &str = "Amazing Grace\nWords and Music by John Newton\n\nVerse 1\nAmazing grace how sweet the sound\nThat saved a wretch like me\n\nI once was lost but now am found\nWas blind but now I see\n\n[Chorus]\nMy chains are gone\nI've been set free\n\nCCLI Song # 4768151\n© 2006 sixsteps Music\nCCLI License # 123456";

    #[test]
    fn song_look_restyles_every_slide_and_keeps_new_words() {
        let mut song = parse_song_text(GRACE, "x");
        // The look: the song's first slide, restyled in the editor (its words' size and colour, the box moved).
        let mut look = song_doc(&song, None, 4).unwrap();
        look.slides.truncate(1);
        let b = &mut look.slides[0].boxes[0];
        b.y = 600.0;
        for r in b.paragraphs.iter_mut().flat_map(|p| p.runs.iter_mut()) {
            r.style.size = 50.0;
            r.style.color = "#ff0000".into();
        }
        // The words change in the library afterwards.
        song.lyrics.push_str("\n\nVerse 2\nTwas grace that taught my heart to fear");
        let d = song_doc(&song, Some(&look), 4).unwrap();
        assert!(d.slides.len() > 1);
        for s in &d.slides {
            let b = &s.boxes[0];
            assert_eq!(b.y, 600.0);
            assert!(b.paragraphs.iter().flat_map(|p| &p.runs).all(|r| r.style.size == 50.0 && r.style.color == "#ff0000"));
        }
        let text: String = d.slides.iter().flat_map(|s| &s.boxes[0].paragraphs).flat_map(|p| &p.runs).map(|r| r.text.as_str()).collect();
        assert!(text.contains("Twas grace that taught my heart to fear"));
    }

    #[test]
    fn reads_songselect_text() {
        let s = parse_song_text(GRACE, "x");
        assert_eq!(s.title, "Amazing Grace");
        assert_eq!(s.author, "John Newton");
        assert_eq!(s.ccli, "4768151");
        assert_eq!(s.copyright, "© 2006 sixsteps Music");
        assert!(!s.lyrics.contains("CCLI"));
        let secs = sections(&s.lyrics, 4);
        assert_eq!(secs.len(), 2);
        assert_eq!(secs[0].name, "Verse 1");
        assert_eq!(secs[0].slides.len(), 2); // split at the blank line
        assert_eq!(secs[1].name, "Chorus");
        assert_eq!(secs[1].slides, vec!["My chains are gone\nI've been set free"]);
    }

    #[test]
    fn repeats_and_song_order() {
        // A chorus named again (on its own, or with its words) is sung again.
        let words = "Verse 1\nA\n\nChorus\nC1\nC2\n\nVerse 2\nB\n\nChorus\n\nBridge\nX";
        let names = |v: Vec<Section>| v.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        let secs = sections(words, 4);
        assert_eq!(names(secs.clone()), ["Verse 1", "Chorus", "Verse 2", "Chorus", "Bridge"]);
        assert_eq!(secs[3].slides, vec!["C1\nC2"]);
        // A song order: short or long names, commas or spaces, repeats.
        let o = sections_in_order(words, "V1 C V2 C B C C", 4);
        assert_eq!(names(o), ["Verse 1", "Chorus", "Verse 2", "Chorus", "Bridge", "Chorus", "Chorus"]);
        let o = sections_in_order(words, "Verse 2, Chorus, Bridge", 4);
        assert_eq!(names(o), ["Verse 2", "Chorus", "Bridge"]);
        // Unknown names are skipped; nothing usable = as written.
        assert_eq!(names(sections_in_order(words, "Zz", 4)).len(), 5);
        // "C" finds "Chorus 1" when choruses are numbered.
        let o = sections_in_order("Verse\nA\n\nChorus 1\nB", "V C V", 4);
        assert_eq!(names(o), ["Verse", "Chorus 1", "Verse"]);
        // In slides: the repeated chorus is there each time, in one group.
        let song = Song { title: "T".into(), lyrics: words.into(), order: "V1 C V2 C".into(), ..Default::default() };
        let d = song_doc(&song, None, 4).unwrap();
        assert_eq!(d.slides.len(), 4);
        assert_eq!(d.slides[1].group, d.slides[3].group);
    }

    #[test]
    fn a_short_words_box_gets_fewer_lines_and_no_reference_box() {
        use crate::doc::{Doc, Size, Slide, Style, TBox};
        // Like the Lower Third style: a 200-high words box at size 56 and a reference box.
        let style = |size| Style { font: "Arial".into(), size, color: "#ffffff".into(), ..Style::default() };
        let mut words = TBox::new("Text", 80.0, 830.0, 1500.0, 200.0, style(56.0), "left");
        words.margins = [36.0, 14.0, 36.0, 14.0];
        let refbox = TBox::new("Reference", 1580.0, 830.0, 260.0, 200.0, style(34.0), "center");
        let mut tpl = Doc::new("Lower Third");
        tpl.slides.push(Slide { boxes: vec![refbox, words], ..Slide::blank(Size { w: 1920.0, h: 1080.0 }) });
        let song = Song { title: "T".into(), lyrics: "Verse 1\na\nb\nc\nd".into(), ..Default::default() };
        let d = song_doc(&song, Some(&tpl), 4).unwrap();
        assert_eq!(d.slides.len(), 2); // 2 lines a slide, not 4
        for s in &d.slides {
            assert_eq!(s.boxes.len(), 1);
            assert_eq!(s.boxes[0].name, "Text");
        }
        assert_eq!(lines_per_slide(Some(&tpl), 4), 2);
        // The plain look holds the chosen 4.
        assert_eq!(song_doc(&song, None, 4).unwrap().slides.len(), 1);
        assert_eq!(lines_per_slide(None, 4), 4);
    }

    #[test]
    fn section_headers() {
        for (l, want) in [("Verse 1", Some("Verse 1")), ("[CHORUS]", Some("Chorus")), ("pre-chorus:", Some("Pre-Chorus")), ("Bridge", Some("Bridge")), ("Verse of the day", None), ("Amazing grace", None), ("", None)] {
            assert_eq!(section_name(l).as_deref(), want, "{l}");
        }
        // Long stanzas without blank lines are split.
        let secs = sections("a\nb\nc\nd\ne", 2);
        assert_eq!(secs[0].slides, vec!["a\nb", "c\nd", "e"]);
    }

    #[test]
    fn songs_are_saved_found_and_made_into_slides() {
        let root = temp();
        let lib = Library::open(&root).unwrap();
        let mut s = parse_song_text(GRACE, "x");
        let id = lib.save_song(&s).unwrap();
        lib.save_song(&Song { title: "How Great Thou Art".into(), lyrics: "O Lord my God\nWhen I in awesome wonder".into(), ..Default::default() }).unwrap();
        assert_eq!(lib.song_count().unwrap(), 2);
        // Search by words, title or author; prefixes count.
        assert_eq!(lib.songs("wretch", 10).unwrap()[0].id, id);
        assert_eq!(lib.songs("newt", 10).unwrap()[0].id, id);
        assert_eq!(lib.songs("awesome wond", 10).unwrap()[0].title, "How Great Thou Art");
        assert!(lib.songs("zzz", 10).unwrap().is_empty());
        assert_eq!(lib.songs("", 10).unwrap()[0].title, "Amazing Grace"); // by title
        // Updating keeps one copy and the search follows; the song order is kept.
        s.id = id.clone();
        s.order = "V1 C V1".into();
        s.lyrics = s.lyrics.replace("wretch", "soul");
        lib.save_song(&s).unwrap();
        assert_eq!(lib.song_count().unwrap(), 2);
        assert!(lib.songs("wretch", 10).unwrap().is_empty());
        assert_eq!(lib.song(&id).unwrap().unwrap().order, "V1 C V1");
        // As slides: one per stanza, grouped by section.
        // In the song order V1 C V1: verse 1 (2 slides), chorus, verse 1 again.
        let d = song_doc(&lib.song(&id).unwrap().unwrap(), None, 4).unwrap();
        assert_eq!(d.slides.len(), 5);
        assert_eq!(d.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), vec!["Verse 1", "Chorus"]);
        assert!(d.slides[0].text().contains("Amazing grace"));
        lib.delete_song(&id).unwrap();
        assert_eq!(lib.song_count().unwrap(), 1);
        drop(lib);
        // Reopening keeps everything.
        assert_eq!(Library::open(&root).unwrap().song_count().unwrap(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn media_is_kept_once() {
        let root = temp();
        let lib = Library::open(&root.join("lib")).unwrap();
        let a = root.join("Welcome.png");
        std::fs::write(&a, b"picture bytes").unwrap();
        let kept = lib.add_media(&a).unwrap();
        assert!(kept.starts_with(lib.media_dir()) && kept.ends_with("Welcome.png"));
        assert_eq!(std::fs::read(&kept).unwrap(), b"picture bytes");
        // The same picture under another name: the copy already there.
        let b = root.join("Copy of welcome.png");
        std::fs::copy(&a, &b).unwrap();
        assert_eq!(lib.add_media(&b).unwrap(), kept);
        // The original can go; the library keeps its copy.
        std::fs::remove_file(&a).unwrap();
        assert!(kept.is_file());
        assert_eq!(lib.media().unwrap().len(), 1);
        // Settings for this computer.
        assert!(lib.pref("panels").unwrap().is_none());
        lib.set_pref("panels", &serde_json::json!({"show": {"left": 260}})).unwrap();
        lib.set_pref("panels", &serde_json::json!({"show": {"left": 300}})).unwrap();
        assert_eq!(lib.pref("panels").unwrap().unwrap()["show"]["left"], 300);
        let backup = root.join("backup.sqlite");
        lib.backup_to(&backup).unwrap();
        assert!(backup.is_file());
        drop(lib);
        std::fs::remove_dir_all(root).unwrap();
    }
}
