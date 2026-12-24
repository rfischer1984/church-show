//! Video/audio playback on Windows via Media Foundation (the same API surface as the
//! macOS `video.rs`).
//!
//! The Media Engine plays the file (audio included, hardware-decoded where possible)
//! in "frame server" mode: each new video frame is copied into a Direct3D 11 texture,
//! then to a CPU-readable copy, whose BGRA pixels are the renderer's 0xAARRGGBB.
//! Thumbnails (`poster_frame`) use a Source Reader asking for RGB32 frames.

use crate::render::{Image, PxRect};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D10::ID3D10Multithread;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Variant::VT_I8;
use windows::core::{BSTR, HSTRING, Interface, implement};

/// File types Media Foundation can't open without extra Store codecs; these go straight to libmpv.
/// (MKV, AVI and MPEG usually play; when one doesn't, libmpv takes over after it fails.)
pub const CANT_OPEN: &[&str] = &["webm", "ogg"];

/// Starts COM and Media Foundation once per process.
fn startup() -> anyhow::Result<()> {
    static DONE: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    DONE.get_or_init(|| unsafe {
        // The window system already set up COM on this thread; a second call is harmless.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| format!("Media Foundation didn't start: {e}"))
    })
    .clone()
    .map_err(|e| anyhow::anyhow!(e))
}

/// Receives the Media Engine's events (we only need "ended" and "error").
#[implement(IMFMediaEngineNotify)]
struct Notify {
    ended: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
}

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _param1: usize, _param2: u32) -> windows::core::Result<()> {
        if event == MF_MEDIA_ENGINE_EVENT_ENDED.0 as u32 {
            self.ended.store(true, Ordering::SeqCst);
        } else if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            self.failed.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
}

/// A GPU texture the engine draws into, and a CPU-readable copy of it.
struct Targets {
    w: u32,
    h: u32,
    render: ID3D11Texture2D,
    staging: ID3D11Texture2D,
}

pub struct SysPlayer {
    engine: IMFMediaEngine,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    _manager: IMFDXGIDeviceManager,
    _notify: IMFMediaEngineNotify,
    targets: Option<Targets>,
    ended_flag: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    last_pts: Option<i64>,
    frame: Option<Image>,
    looping: bool,
    ended: bool,
}

fn d3d_device() -> anyhow::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let (mut dev, mut ctx) = (None, None);
        let ok = unsafe { D3D11CreateDevice(None, driver, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)) };
        if let (Ok(()), Some(d), Some(c)) = (ok, dev, ctx) {
            return Ok((d, c));
        }
    }
    anyhow::bail!("no Direct3D 11 device for video")
}

impl SysPlayer {
    /// Starts playing `path` immediately.
    pub fn open(path: &Path, looping: bool) -> anyhow::Result<SysPlayer> {
        anyhow::ensure!(path.is_file(), "no such file: {}", path.display());
        startup()?;
        unsafe {
            let (device, context) = d3d_device()?;
            // The engine uses the device from its own threads too.
            if let Ok(mt) = device.cast::<ID3D10Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
            let mut token = 0u32;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or_else(|| anyhow::anyhow!("no DXGI device manager"))?;
            manager.ResetDevice(&device, token)?;

            let ended_flag = Arc::new(AtomicBool::new(false));
            let failed = Arc::new(AtomicBool::new(false));
            let notify: IMFMediaEngineNotify = Notify { ended: ended_flag.clone(), failed: failed.clone() }.into();

            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.ok_or_else(|| anyhow::anyhow!("no attributes"))?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
            attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;

            let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_ALL)?;
            let engine = factory.CreateInstance(0, &attrs)?;
            engine.SetLoop(looping)?;
            engine.SetSource(&BSTR::from(path.to_string_lossy().as_ref()))?;
            engine.Play()?;
            Ok(SysPlayer {
                engine,
                device,
                context,
                _manager: manager,
                _notify: notify,
                targets: None,
                ended_flag,
                failed,
                last_pts: None,
                frame: None,
                looping,
                ended: false,
            })
        }
    }

    /// Pulls the newest decoded frame, if any; returns true when a new frame arrived.
    /// Also notices the end of the media.
    pub fn poll(&mut self) -> anyhow::Result<bool> {
        if self.failed.load(Ordering::SeqCst) {
            let code = unsafe { self.engine.GetError().map(|e| e.GetErrorCode()).unwrap_or(0) };
            anyhow::bail!("playback failed (Media Foundation error {code})");
        }
        if !self.looping && self.ended_flag.load(Ordering::SeqCst) {
            self.ended = true;
        }
        unsafe {
            // Ok(time) only when there's a frame to show; skip if it's the one we have.
            let Ok(pts) = self.engine.OnVideoStreamTick() else { return Ok(false) };
            if self.last_pts == Some(pts) {
                return Ok(false);
            }
            // OnVideoStreamTick also answers Ok (S_FALSE) before the file has loaded, and the
            // size isn't known until then: keep waiting instead of failing the video.
            let (mut w, mut h) = (0u32, 0u32);
            if self.engine.GetNativeVideoSize(Some(&mut w), Some(&mut h)).is_err() {
                return Ok(false);
            }
            if w == 0 || h == 0 {
                return Ok(false); // audio only
            }
            if self.targets.as_ref().is_none_or(|t| t.w != w || t.h != h) {
                self.targets = Some(self.make_targets(w, h)?);
            }
            let t = self.targets.as_ref().unwrap();
            let dst = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
            if self.engine.TransferVideoFrame(&t.render, None, &dst, None).is_err() {
                return Ok(false);
            }
            self.last_pts = Some(pts);
            self.context.CopyResource(&t.staging, &t.render);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&t.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let img = self.frame.get_or_insert_with(|| Image::new(w, h));
            if img.width != w || img.height != h {
                *img = Image::new(w, h);
            }
            let base = map.pData as *const u8;
            for y in 0..h as usize {
                let row = std::slice::from_raw_parts(base.add(y * map.RowPitch as usize) as *const u32, w as usize);
                for (d, &s) in img.pixels[y * w as usize..][..w as usize].iter_mut().zip(row) {
                    *d = u32::from_le(s) | 0xff00_0000;
                }
            }
            self.context.Unmap(&t.staging, 0);
            Ok(true)
        }
    }

    fn make_targets(&self, w: u32, h: u32) -> anyhow::Result<Targets> {
        let mut desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let (mut render, mut staging) = (None, None);
        unsafe {
            self.device.CreateTexture2D(&desc, None, Some(&mut render))?;
            desc.Usage = D3D11_USAGE_STAGING;
            desc.BindFlags = 0;
            desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
            self.device.CreateTexture2D(&desc, None, Some(&mut staging))?;
        }
        Ok(Targets {
            w,
            h,
            render: render.ok_or_else(|| anyhow::anyhow!("no video texture"))?,
            staging: staging.ok_or_else(|| anyhow::anyhow!("no video copy texture"))?,
        })
    }

    /// Latest frame (None until the first one is decoded, or for audio-only media).
    pub fn frame(&self) -> Option<&Image> {
        self.frame.as_ref()
    }

    /// Current position and total duration in seconds (duration None until known).
    pub fn timing(&self) -> (f64, Option<f64>) {
        let (pos, dur) = unsafe { (self.engine.GetCurrentTime(), self.engine.GetDuration()) };
        (if pos.is_finite() { pos.max(0.0) } else { 0.0 }, (dur.is_finite() && dur > 0.0).then_some(dur))
    }

    /// True once a non-looping item has played to the end.
    pub fn ended(&self) -> bool {
        self.ended
    }

    pub fn set_paused(&self, paused: bool) {
        unsafe {
            let _ = if paused { self.engine.Pause() } else { self.engine.Play() };
        }
    }

    /// Playback volume, 0.0–1.0.
    pub fn set_volume(&self, v: f32) {
        unsafe {
            let _ = self.engine.SetVolume(v.clamp(0.0, 1.0) as f64);
        }
    }

    /// Moves to `secs` from the start (playing or paused, as it was).
    pub fn seek(&mut self, secs: f64) {
        unsafe {
            let _ = self.engine.SetCurrentTime(secs.max(0.0));
        }
        self.ended_flag.store(false, Ordering::SeqCst);
        self.ended = false;
    }

    pub fn restart(&mut self) {
        unsafe {
            let _ = self.engine.SetCurrentTime(0.0);
            let _ = self.engine.Play();
        }
        self.ended_flag.store(false, Ordering::SeqCst);
        self.ended = false;
    }
}

impl Drop for SysPlayer {
    fn drop(&mut self) {
        unsafe {
            let _ = self.engine.Shutdown();
        }
    }
}

/// How long a video is, in seconds (None when it can't be read). Reads the file's header only.
pub fn duration(path: &Path) -> Option<f64> {
    startup().ok()?;
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None).ok()?;
        let v = reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION).ok()?;
        // 100-nanosecond units.
        let hns = (*v.Anonymous.Anonymous).Anonymous.uhVal;
        (hns > 0).then(|| hns as f64 / 10_000_000.0)
    }
}

/// Grabs a single frame of a video, e.g. for thumbnails. `at` is in seconds (falls
/// back to the first frame); the longest side is at most `max_dim` pixels.
pub fn poster_frame(path: &Path, at: f64, max_dim: u32) -> anyhow::Result<Image> {
    startup()?;
    unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or_else(|| anyhow::anyhow!("no attributes"))?;
        // Lets the reader convert whatever the video is into RGB32 for us.
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs)?;
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mt = MFCreateMediaType()?;
        mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        reader.SetCurrentMediaType(stream, None, &mt)?;
        if at > 0.0 {
            let mut pos = PROPVARIANT::default();
            (*pos.Anonymous.Anonymous).vt = VT_I8;
            (*pos.Anonymous.Anonymous).Anonymous.hVal = (at * 10_000_000.0) as i64; // 100 ns units
            let _ = reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &pos);
        }
        let mut sample = None;
        for _ in 0..30 {
            let mut flags = 0u32;
            reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if sample.is_some() || flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        let sample = sample.ok_or_else(|| anyhow::anyhow!("no video frame"))?;
        let ty = reader.GetCurrentMediaType(stream)?;
        let size = ty.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
        anyhow::ensure!(w > 0 && h > 0, "empty frame");
        // Bytes per row; negative means the rows are stored bottom-up.
        let stride = ty.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or((w * 4) as i32);
        let buf = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut len) = (std::ptr::null_mut(), 0u32);
        buf.Lock(&mut data, None, Some(&mut len))?;
        let mut img = Image::new(w as u32, h as u32);
        let row_bytes = stride.unsigned_abs() as usize;
        if !data.is_null() && len as usize >= row_bytes * h {
            for y in 0..h {
                let src_row = if stride < 0 { h - 1 - y } else { y };
                let row = std::slice::from_raw_parts(data.add(src_row * row_bytes) as *const u32, w);
                for (d, &s) in img.pixels[y * w..][..w].iter_mut().zip(row) {
                    *d = u32::from_le(s) | 0xff00_0000;
                }
            }
        }
        buf.Unlock()?;
        // Shrink to fit `max_dim`.
        let k = (max_dim as f32 / w.max(h) as f32).min(1.0);
        if k < 1.0 {
            let (sw, sh) = (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1));
            let mut small = Image::new(sw, sh);
            let r = PxRect::new(0.0, 0.0, sw as f32, sh as f32);
            small.draw_image(&img, r, r, 1.0);
            img = small;
        }
        Ok(img)
    }
}
