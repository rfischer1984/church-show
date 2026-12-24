//! Video/audio playback through libmpv (FFmpeg underneath), for files the system player can't open:
//! MKV, WebM, AVI, WMV, MPEG, OGG and the like.
//!
//! libmpv is loaded at run time, so Church Show still runs where it isn't installed. It's looked for at
//! `OPENPRESENTER_LIBMPV`, then next to the app (`Contents/Frameworks/libmpv.dylib` on a Mac,
//! `libmpv-2.dll` beside the .exe on Windows). Frames come from mpv's software renderer as BGR0, which on
//! little-endian is the renderer's 0x00RRGGBB layout. Used on the main thread only.

use crate::render::Image;
use libloading::{Library, Symbol};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const FORMAT_DOUBLE: c_int = 5;
const EVENT_NONE: c_int = 0;
const EVENT_END_FILE: c_int = 7;
const EVENT_FILE_LOADED: c_int = 8;
const END_FILE_REASON_ERROR: c_int = 4;
const RENDER_API_TYPE: c_int = 1;
const RENDER_BLOCK_FOR_TARGET_TIME: c_int = 12;
const RENDER_SW_SIZE: c_int = 17;
const RENDER_SW_FORMAT: c_int = 18;
const RENDER_SW_STRIDE: c_int = 19;
const RENDER_SW_POINTER: c_int = 20;
const RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
struct Param {
    kind: c_int,
    data: *mut c_void,
}

#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct EndFile {
    reason: c_int,
    error: c_int,
}

type Handle = *mut c_void;

/// The libmpv functions Church Show uses.
struct Api {
    _lib: Library,
    create: unsafe extern "C" fn() -> Handle,
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(Handle, *const *const c_char) -> c_int,
    set_property: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    get_property: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    wait_event: unsafe extern "C" fn(Handle, f64) -> *mut Event,
    error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    terminate_destroy: unsafe extern "C" fn(Handle),
    render_create: unsafe extern "C" fn(*mut *mut c_void, Handle, *mut Param) -> c_int,
    render_update: unsafe extern "C" fn(*mut c_void) -> u64,
    render_render: unsafe extern "C" fn(*mut c_void, *mut Param) -> c_int,
    render_free: unsafe extern "C" fn(*mut c_void),
}

fn candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("OPENPRESENTER_LIBMPV") {
        v.push(PathBuf::from(p));
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        if cfg!(windows) {
            v.push(dir.join("libmpv-2.dll"));
        } else {
            v.push(dir.join("../Frameworks/libmpv.dylib"));
            v.push(dir.join("libmpv.dylib"));
        }
    }
    v
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| {
        let path = candidates().into_iter().find(|p| p.is_file())?;
        unsafe {
            let lib = Library::new(&path).map_err(|e| eprintln!("warning: can't load libmpv at {}: {e}", path.display())).ok()?;
            macro_rules! f {
                ($name:literal) => {{
                    let s: Symbol<_> = lib.get($name).ok()?;
                    *s
                }};
            }
            Some(Api {
                create: f!(b"mpv_create\0"),
                initialize: f!(b"mpv_initialize\0"),
                set_option_string: f!(b"mpv_set_option_string\0"),
                command: f!(b"mpv_command\0"),
                set_property: f!(b"mpv_set_property\0"),
                get_property: f!(b"mpv_get_property\0"),
                wait_event: f!(b"mpv_wait_event\0"),
                error_string: f!(b"mpv_error_string\0"),
                terminate_destroy: f!(b"mpv_terminate_destroy\0"),
                render_create: f!(b"mpv_render_context_create\0"),
                render_update: f!(b"mpv_render_context_update\0"),
                render_render: f!(b"mpv_render_context_render\0"),
                render_free: f!(b"mpv_render_context_free\0"),
                _lib: lib,
            })
        }
    })
    .as_ref()
}

/// True when libmpv was found, so files the system player can't open can still play.
pub fn available() -> bool {
    api().is_some()
}

fn c(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

pub struct MpvPlayer {
    api: &'static Api,
    mpv: Handle,
    render: *mut c_void,
    frame: Option<Image>,
    buf: Vec<u8>,
    ended: bool,
    failed: Option<String>,
}

impl MpvPlayer {
    /// Starts playing `path` immediately, `from` seconds in.
    pub fn open(path: &Path, looping: bool, from: f64) -> anyhow::Result<MpvPlayer> {
        let start = format!("{:.3}", from.max(0.0));
        MpvPlayer::start(path, &[("loop-file", if looping { "inf" } else { "no" }), ("start", &start)])
    }

    /// Opens `path` with these mpv options on top of the usual ones.
    fn start(path: &Path, extra: &[(&str, &str)]) -> anyhow::Result<MpvPlayer> {
        anyhow::ensure!(path.is_file(), "no such file: {}", path.display());
        let api = api().ok_or_else(|| anyhow::anyhow!("libmpv isn't installed"))?;
        unsafe {
            let mpv = (api.create)();
            anyhow::ensure!(!mpv.is_null(), "libmpv couldn't start");
            let mut p = MpvPlayer { api, mpv, render: std::ptr::null_mut(), frame: None, buf: Vec::new(), ended: false, failed: None };
            for (k, v) in [
                ("vo", "libmpv"),
                ("hwdec", "auto-copy-safe"),
                ("keep-open", "yes"),
                ("idle", "yes"),
                ("terminal", "no"),
                ("input-default-bindings", "no"),
                ("audio-display", "no"),
            ]
            .iter()
            .chain(extra)
            {
                (api.set_option_string)(mpv, c(k).as_ptr(), c(v).as_ptr());
            }
            p.check((api.initialize)(mpv))?;
            let sw = c"sw";
            let mut block: c_int = 0;
            let mut params = [
                Param { kind: RENDER_API_TYPE, data: sw.as_ptr() as *mut c_void },
                Param { kind: RENDER_BLOCK_FOR_TARGET_TIME, data: &mut block as *mut c_int as *mut c_void },
                Param { kind: 0, data: std::ptr::null_mut() },
            ];
            let mut render = std::ptr::null_mut();
            let r = (api.render_create)(&mut render, mpv, params.as_mut_ptr());
            p.render = render;
            p.check(r)?;
            let path_s = c(&path.to_string_lossy());
            let load = c("loadfile");
            let args = [load.as_ptr(), path_s.as_ptr(), std::ptr::null()];
            p.check((api.command)(mpv, args.as_ptr()))?;
            Ok(p)
        }
    }

    fn check(&self, code: c_int) -> anyhow::Result<()> {
        if code >= 0 {
            return Ok(());
        }
        let msg = unsafe { CStr::from_ptr((self.api.error_string)(code)) }.to_string_lossy().into_owned();
        anyhow::bail!("libmpv: {msg}")
    }

    /// Reads a property in mpv's `format` (FORMAT_FLAG → c_int, FORMAT_INT64 → i64, FORMAT_DOUBLE → f64).
    fn get<T: Default>(&self, name: &CStr, format: c_int) -> Option<T> {
        let mut v = T::default();
        let r = unsafe { (self.api.get_property)(self.mpv, name.as_ptr(), format, &mut v as *mut T as *mut c_void) };
        (r >= 0).then_some(v)
    }

    fn set<T>(&self, name: &CStr, format: c_int, mut v: T) {
        unsafe { (self.api.set_property)(self.mpv, name.as_ptr(), format, &mut v as *mut T as *mut c_void) };
    }

    fn get_f64(&self, name: &CStr) -> Option<f64> {
        self.get::<f64>(name, FORMAT_DOUBLE).filter(|v| v.is_finite())
    }

    fn cmd(&self, args: &[&str]) {
        let owned: Vec<CString> = args.iter().map(|a| c(a)).collect();
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|a| a.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { (self.api.command)(self.mpv, ptrs.as_ptr()) };
    }

    /// Renders the newest frame, if mpv has one; returns true when a new frame arrived.
    pub fn poll(&mut self) -> anyhow::Result<bool> {
        unsafe {
            loop {
                let e = &*(self.api.wait_event)(self.mpv, 0.0);
                match e.id {
                    EVENT_NONE => break,
                    EVENT_END_FILE if !e.data.is_null() => {
                        let end = &*(e.data as *const EndFile);
                        if end.reason == END_FILE_REASON_ERROR {
                            let msg = CStr::from_ptr((self.api.error_string)(end.error)).to_string_lossy().into_owned();
                            self.failed = Some(msg);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(msg) = &self.failed {
                anyhow::bail!("playback failed: {msg}");
            }
            self.ended = self.get::<c_int>(c"eof-reached", FORMAT_FLAG).is_some_and(|v| v != 0);
            if (self.api.render_update)(self.render) & RENDER_UPDATE_FRAME == 0 {
                return Ok(false);
            }
            let Some((w, h)) = self.video_size() else { return Ok(false) };
            Ok(self.render_into(w, h))
        }
    }

    /// The video's display size, once mpv knows it.
    fn video_size(&self) -> Option<(usize, usize)> {
        let (w, h) = (self.get::<i64>(c"dwidth", FORMAT_INT64)?, self.get::<i64>(c"dheight", FORMAT_INT64)?);
        (w > 0 && h > 0 && w <= 16384 && h <= 16384).then_some((w as usize, h as usize))
    }

    /// Draws mpv's current frame at w×h into `frame`; false when mpv had nothing to draw.
    fn render_into(&mut self, w: usize, h: usize) -> bool {
        unsafe {
            let stride = w * 4;
            self.buf.resize(stride * h, 0);
            let mut size: [c_int; 2] = [w as c_int, h as c_int];
            let fmt = c"bgr0";
            let mut stride_v: usize = stride;
            let mut params = [
                Param { kind: RENDER_SW_SIZE, data: size.as_mut_ptr() as *mut c_void },
                Param { kind: RENDER_SW_FORMAT, data: fmt.as_ptr() as *mut c_void },
                Param { kind: RENDER_SW_STRIDE, data: &mut stride_v as *mut usize as *mut c_void },
                Param { kind: RENDER_SW_POINTER, data: self.buf.as_mut_ptr() as *mut c_void },
                Param { kind: 0, data: std::ptr::null_mut() },
            ];
            if (self.api.render_render)(self.render, params.as_mut_ptr()) < 0 {
                return false;
            }
            let img = self.frame.get_or_insert_with(|| Image::new(w as u32, h as u32));
            if img.width != w as u32 || img.height != h as u32 {
                *img = Image::new(w as u32, h as u32);
            }
            for (d, s) in img.pixels.iter_mut().zip(self.buf.chunks_exact(4)) {
                *d = u32::from_le_bytes([s[0], s[1], s[2], 0xff]);
            }
            true
        }
    }

    /// Waits up to `secs` for mpv to load the file (false if it failed or took too long).
    fn wait_loaded(&mut self, secs: f64) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs_f64(secs);
        while let Some(left) = end.checked_duration_since(std::time::Instant::now()) {
            let e = unsafe { &*(self.api.wait_event)(self.mpv, left.as_secs_f64()) };
            match e.id {
                EVENT_FILE_LOADED => return true,
                EVENT_END_FILE => return false,
                _ => {}
            }
        }
        false
    }

    /// Latest frame (None until the first one is decoded, or for audio-only media).
    pub fn frame(&self) -> Option<&Image> {
        self.frame.as_ref()
    }

    /// Current position and total duration in seconds (duration None until known).
    pub fn timing(&self) -> (f64, Option<f64>) {
        (self.get_f64(c"time-pos").unwrap_or(0.0).max(0.0), self.get_f64(c"duration").filter(|d| *d > 0.0))
    }

    /// True once a non-looping item has played to the end.
    pub fn ended(&self) -> bool {
        self.ended
    }

    pub fn set_paused(&self, paused: bool) {
        self.set(c"pause", FORMAT_FLAG, c_int::from(paused));
    }

    /// Playback volume, 0.0–1.0.
    pub fn set_volume(&self, v: f32) {
        self.set(c"volume", FORMAT_DOUBLE, f64::from(v.clamp(0.0, 1.0)) * 100.0);
    }

    /// Moves to `secs` from the start (playing or paused, as it was).
    pub fn seek(&mut self, secs: f64) {
        self.cmd(&["seek", &format!("{:.3}", secs.max(0.0)), "absolute+exact"]);
        self.ended = false;
    }

    pub fn restart(&mut self) {
        self.cmd(&["seek", "0", "absolute+exact"]);
        self.set_paused(false);
        self.ended = false;
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        unsafe {
            if !self.render.is_null() {
                (self.api.render_free)(self.render);
            }
            (self.api.terminate_destroy)(self.mpv);
        }
    }
}

/// How long a file is, in seconds (None when libmpv can't read it).
pub fn duration(path: &Path) -> Option<f64> {
    let mut p = MpvPlayer::start(path, &[("pause", "yes"), ("ao", "null"), ("vid", "no")]).ok()?;
    if !p.wait_loaded(2.0) {
        return None;
    }
    p.get_f64(c"duration").filter(|d| *d > 0.0)
}

/// One frame at `at` seconds (the first frame if the video is shorter), at most `max_dim` pixels on its
/// longest side, for thumbnails.
pub fn poster_frame(path: &Path, at: f64, max_dim: u32) -> anyhow::Result<Image> {
    let mut p = MpvPlayer::start(path, &[("pause", "yes"), ("ao", "null"), ("hr-seek", "yes")])?;
    anyhow::ensure!(p.wait_loaded(2.0), "libmpv couldn't open the file");
    if p.get_f64(c"duration").is_some_and(|d| at < d) && at > 0.0 {
        p.cmd(&["seek", &format!("{at:.3}"), "absolute+exact"]);
    }
    let end = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while std::time::Instant::now() < end {
        loop {
            match unsafe { (*(p.api.wait_event)(p.mpv, 0.0)).id } {
                EVENT_NONE => break,
                EVENT_END_FILE => anyhow::bail!("libmpv couldn't read a frame"),
                _ => {}
            }
        }
        let fresh = unsafe { (p.api.render_update)(p.render) } & RENDER_UPDATE_FRAME != 0;
        if fresh
            && let Some((w, h)) = p.video_size()
        {
            let scale = (f64::from(max_dim.max(1)) / w.max(h) as f64).min(1.0);
            let (tw, th) = (((w as f64 * scale).round() as usize).max(1), ((h as f64 * scale).round() as usize).max(1));
            if p.render_into(tw, th) {
                return p.frame.take().ok_or_else(|| anyhow::anyhow!("no frame"));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    anyhow::bail!("libmpv didn't produce a frame in time")
}
