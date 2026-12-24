//! Video and audio playback, thumbnails and lengths. The system player (AVFoundation on a Mac, Media
//! Foundation on Windows) handles what it can; libmpv, when it's bundled, plays the rest: the formats the
//! system player lists in `video_sys::CANT_OPEN`, and any file the system player gives up on.

use crate::render::Image;
use crate::video_mpv::{self, MpvPlayer};
use crate::video_sys::{self, SysPlayer};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// True for file types the system player can't open (they go straight to libmpv when it's there).
fn needs_mpv(path: &Path) -> bool {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    video_sys::CANT_OPEN.iter().any(|c| c.eq_ignore_ascii_case(ext))
}

/// What the system player and libmpv both do.
trait Engine {
    fn poll(&mut self) -> anyhow::Result<bool>;
    fn frame(&self) -> Option<&Image>;
    fn timing(&self) -> (f64, Option<f64>);
    fn ended(&self) -> bool;
    fn set_paused(&self, paused: bool);
    fn set_volume(&self, v: f32);
    fn seek(&mut self, secs: f64);
    fn restart(&mut self);
}

macro_rules! engine {
    ($t:ty) => {
        impl Engine for $t {
            fn poll(&mut self) -> anyhow::Result<bool> { <$t>::poll(self) }
            fn frame(&self) -> Option<&Image> { <$t>::frame(self) }
            fn timing(&self) -> (f64, Option<f64>) { <$t>::timing(self) }
            fn ended(&self) -> bool { <$t>::ended(self) }
            fn set_paused(&self, paused: bool) { <$t>::set_paused(self, paused) }
            fn set_volume(&self, v: f32) { <$t>::set_volume(self, v) }
            fn seek(&mut self, secs: f64) { <$t>::seek(self, secs) }
            fn restart(&mut self) { <$t>::restart(self) }
        }
    };
}
engine!(SysPlayer);
engine!(MpvPlayer);

/// Plays a video or audio file. Must be used on the main thread.
pub struct VideoPlayer {
    engine: Box<dyn Engine>,
    /// Still on the system player, which libmpv can take over from.
    on_system: bool,
    path: PathBuf,
    looping: bool,
    paused: Cell<bool>,
    volume: Cell<f32>,
}

impl VideoPlayer {
    /// Starts playing `path` immediately.
    pub fn open(path: &Path, looping: bool) -> anyhow::Result<VideoPlayer> {
        let mut mpv = video_mpv::available() && needs_mpv(path);
        let engine: Box<dyn Engine> = if mpv {
            Box::new(MpvPlayer::open(path, looping, 0.0)?)
        } else {
            match SysPlayer::open(path, looping) {
                Ok(p) => Box::new(p),
                Err(e) if video_mpv::available() => {
                    eprintln!("note: the system player can't open {} ({e}); trying libmpv", path.display());
                    mpv = true;
                    Box::new(MpvPlayer::open(path, looping, 0.0).map_err(|_| e)?)
                }
                Err(e) => return Err(e),
            }
        };
        Ok(VideoPlayer {
            engine,
            on_system: !mpv,
            path: path.to_path_buf(),
            looping,
            paused: Cell::new(false),
            volume: Cell::new(1.0),
        })
    }

    /// Pulls the newest decoded frame, if any; returns true when a new frame arrived. When the system
    /// player gives up on the file, libmpv takes over at the same point, volume and pause.
    pub fn poll(&mut self) -> anyhow::Result<bool> {
        match self.engine.poll() {
            Err(e) if self.on_system && video_mpv::available() => {
                eprintln!("note: the system player can't play {} ({e}); trying libmpv", self.path.display());
                let m = MpvPlayer::open(&self.path, self.looping, self.engine.timing().0)?;
                m.set_volume(self.volume.get());
                m.set_paused(self.paused.get());
                self.engine = Box::new(m);
                self.on_system = false;
                self.engine.poll()
            }
            r => r,
        }
    }

    /// Latest frame (None until the first one is decoded, or for audio-only media).
    pub fn frame(&self) -> Option<&Image> {
        self.engine.frame()
    }

    /// Current position and total duration in seconds (duration None until known).
    pub fn timing(&self) -> (f64, Option<f64>) {
        self.engine.timing()
    }

    /// True once a non-looping item has played to the end.
    pub fn ended(&self) -> bool {
        self.engine.ended()
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.set(paused);
        self.engine.set_paused(paused);
    }

    /// Playback volume, 0.0–1.0.
    pub fn set_volume(&self, v: f32) {
        self.volume.set(v);
        self.engine.set_volume(v);
    }

    /// Moves to `secs` from the start (playing or paused, as it was).
    pub fn seek(&mut self, secs: f64) {
        self.engine.seek(secs);
    }

    pub fn restart(&mut self) {
        self.paused.set(false);
        self.engine.restart();
    }
}

/// How long a video is, in seconds (None when it can't be read). Remembered per file and change time,
/// since opening a lane asks for every video slide's length.
pub fn duration(path: &Path) -> Option<f64> {
    static KNOWN: Mutex<Option<HashMap<(PathBuf, std::time::SystemTime), Option<f64>>>> = Mutex::new(None);
    let key = (path.to_path_buf(), std::fs::metadata(path).and_then(|m| m.modified()).ok()?);
    if let Some(d) = KNOWN.lock().ok()?.get_or_insert_with(HashMap::new).get(&key) {
        return *d;
    }
    let sys = || video_sys::duration(path);
    let mpv = || video_mpv::available().then(|| video_mpv::duration(path)).flatten();
    let d = if needs_mpv(path) { mpv().or_else(sys) } else { sys().or_else(mpv) };
    if let Ok(mut known) = KNOWN.lock() {
        let known = known.get_or_insert_with(HashMap::new);
        if known.len() > 2000 {
            known.clear();
        }
        known.insert(key, d);
    }
    d
}

/// Grabs a single frame of a video, e.g. for thumbnails. `at` is in seconds (falls back to the first
/// frame if the video is shorter); the longest side is at most `max_dim` pixels. Reads the file, so
/// callers should skip cloud placeholders.
pub fn poster_frame(path: &Path, at: f64, max_dim: u32) -> anyhow::Result<Image> {
    if video_mpv::available() && needs_mpv(path) {
        return video_mpv::poster_frame(path, at, max_dim);
    }
    match video_sys::poster_frame(path, at, max_dim) {
        Err(e) if video_mpv::available() => video_mpv::poster_frame(path, at, max_dim).map_err(|_| e),
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use super::needs_mpv;
    use crate::media::MediaKind;
    use std::path::Path;

    #[test]
    fn formats_the_system_player_cant_open_go_to_mpv() {
        for ext in crate::video_sys::CANT_OPEN {
            assert!(needs_mpv(Path::new(&format!("a.{}", ext.to_uppercase()))), "{ext}");
            // Every one is in the one list of media types, so it can be imported.
            assert!(matches!(MediaKind::of_ext(ext), Some(MediaKind::Video | MediaKind::Audio)), "{ext}");
        }
        for f in ["a.mp4", "a.mov", "a.m4v", "a.mp3", "a.wav", "a.m4a", "noext"] {
            assert!(!needs_mpv(Path::new(f)), "{f}");
        }
    }

    /// Run with OPENPRESENTER_LIBMPV and MPV_TEST_FILE (a file the system player can't open) set:
    /// cargo test --release --features native-workspace mpv_reads -- --ignored
    #[test]
    #[ignore]
    fn mpv_reads_thumbnails_and_lengths() {
        let path = std::path::PathBuf::from(std::env::var("MPV_TEST_FILE").expect("MPV_TEST_FILE"));
        assert!(crate::video_mpv::available(), "libmpv didn't load");
        let len = super::duration(&path).expect("no length");
        let img = super::poster_frame(&path, 1.0, 320).expect("no thumbnail");
        let lit = img.pixels.iter().filter(|p| **p & 0x00ff_ffff > 0x0010_1010).count();
        println!("length {len:.2}s, thumbnail {}x{}, {lit} lit pixels", img.width, img.height);
        assert!(len > 0.0 && img.width.max(img.height) == 320 && lit > 0);
    }
}
