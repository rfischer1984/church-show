//! Video/audio playback on macOS via AVFoundation.
//!
//! `AVPlayer` decodes (in hardware where possible) and plays the audio track;
//! `AVPlayerItemVideoOutput` hands us BGRA frames, which on little-endian are
//! exactly the renderer's 0xAARRGGBB layout. Must be used on the main thread.

use crate::render::Image;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, MainThreadMarker};
use objc2_av_foundation::{
    AVPlayer, AVPlayerActionAtItemEnd, AVPlayerItem, AVPlayerItemStatus, AVPlayerItemVideoOutput,
};
use objc2_core_media::kCMTimeZero;
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelBufferPixelFormatTypeKey, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};
use objc2_av_foundation::{AVAssetImageGenerator, AVURLAsset};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImage};
use objc2_core_media::CMTime;
use std::path::Path;

/// File types AVFoundation can't open; these go straight to libmpv when it's bundled.
pub const CANT_OPEN: &[&str] = &["mkv", "webm", "avi", "wmv", "mpg", "mpeg", "ogg", "wma"];

pub struct SysPlayer {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    output: Retained<AVPlayerItemVideoOutput>,
    frame: Option<Image>,
    looping: bool,
    ended: bool,
}

impl SysPlayer {
    /// Starts playing `path` immediately.
    pub fn open(path: &Path, looping: bool) -> anyhow::Result<SysPlayer> {
        anyhow::ensure!(path.is_file(), "no such file: {}", path.display());
        let mtm = MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("video must start on the main thread"))?;
        let path_str = path.to_str().ok_or_else(|| anyhow::anyhow!("non-UTF-8 path"))?;
        unsafe {
            let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
            let item = AVPlayerItem::playerItemWithURL(&url, mtm);

            // CFString and NSString are toll-free bridged.
            let key: &NSString = &*(kCVPixelBufferPixelFormatTypeKey as *const _ as *const NSString);
            let bgra = NSNumber::numberWithUnsignedInt(kCVPixelFormatType_32BGRA);
            let value: &AnyObject = &bgra;
            let attrs = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[value]);
            let output =
                AVPlayerItemVideoOutput::initWithPixelBufferAttributes(AVPlayerItemVideoOutput::alloc(), Some(&attrs));
            item.addOutput(&output);

            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            // We handle the end ourselves (loop or hold).
            player.setActionAtItemEnd(AVPlayerActionAtItemEnd::None);
            player.play();
            Ok(SysPlayer { player, item, output, frame: None, looping, ended: false })
        }
    }

    /// Pulls the newest decoded frame, if any; returns true when a new frame arrived.
    /// Also handles looping and end-of-media.
    pub fn poll(&mut self) -> anyhow::Result<bool> {
        unsafe {
            if self.item.status() == AVPlayerItemStatus::Failed {
                let msg = self.item.error().map(|e| e.localizedDescription().to_string()).unwrap_or_default();
                anyhow::bail!("playback failed: {msg}");
            }
            let t = self.item.currentTime();
            let mut got = false;
            if self.output.hasNewPixelBufferForItemTime(t)
                && let Some(pb) = self.output.copyPixelBufferForItemTime_itemTimeForDisplay(t, std::ptr::null_mut()) {
                    CVPixelBufferLockBaseAddress(&pb, CVPixelBufferLockFlags::ReadOnly);
                    let (w, h) = (CVPixelBufferGetWidth(&pb), CVPixelBufferGetHeight(&pb));
                    let bpr = CVPixelBufferGetBytesPerRow(&pb);
                    let base = CVPixelBufferGetBaseAddress(&pb) as *const u8;
                    if !base.is_null() && w > 0 && h > 0 {
                        let img = self.frame.get_or_insert_with(|| Image::new(w as u32, h as u32));
                        if img.width != w as u32 || img.height != h as u32 {
                            *img = Image::new(w as u32, h as u32);
                        }
                        for y in 0..h {
                            let row = std::slice::from_raw_parts(base.add(y * bpr) as *const u32, w);
                            for (d, &s) in img.pixels[y * w..][..w].iter_mut().zip(row) {
                                *d = u32::from_le(s) | 0xff00_0000;
                            }
                        }
                        got = true;
                    }
                    CVPixelBufferUnlockBaseAddress(&pb, CVPixelBufferLockFlags::ReadOnly);
                }
            let dur = self.item.duration().seconds();
            let cur = t.seconds();
            if dur.is_finite() && dur > 0.0 && cur >= dur - 0.05 {
                if self.looping {
                    self.player.seekToTime(kCMTimeZero);
                    self.player.play();
                } else {
                    self.ended = true;
                }
            }
            Ok(got)
        }
    }

    /// Latest frame (None until the first one is decoded, or for audio-only media).
    pub fn frame(&self) -> Option<&Image> {
        self.frame.as_ref()
    }

    /// Current position and total duration in seconds (duration None until known).
    pub fn timing(&self) -> (f64, Option<f64>) {
        unsafe {
            let pos = self.item.currentTime().seconds();
            let dur = self.item.duration().seconds();
            (if pos.is_finite() { pos.max(0.0) } else { 0.0 }, (dur.is_finite() && dur > 0.0).then_some(dur))
        }
    }

    /// True once a non-looping item has played to the end.
    pub fn ended(&self) -> bool {
        self.ended
    }

    pub fn set_paused(&self, paused: bool) {
        unsafe {
            if paused { self.player.pause() } else { self.player.play() }
        }
    }

    /// Playback volume, 0.0–1.0.
    pub fn set_volume(&self, v: f32) {
        unsafe { self.player.setVolume(v.clamp(0.0, 1.0)) };
    }

    /// Moves to `secs` from the start (playing or paused, as it was).
    pub fn seek(&mut self, secs: f64) {
        unsafe { self.player.seekToTime(CMTime::with_seconds(secs.max(0.0), 600)) };
        self.ended = false;
    }

    pub fn restart(&mut self) {
        unsafe {
            self.player.seekToTime(kCMTimeZero);
            self.player.play();
        }
        self.ended = false;
    }
}

impl Drop for SysPlayer {
    fn drop(&mut self) {
        unsafe { self.player.pause() };
    }
}

/// How long a video is, in seconds (None when it can't be read).
pub fn duration(path: &Path) -> Option<f64> {
    let path_str = path.to_str()?;
    unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        #[allow(deprecated)]
        let secs = asset.duration().seconds();
        (secs.is_finite() && secs > 0.0).then_some(secs)
    }
}

/// Grabs a single frame of a video, e.g. for thumbnails. `at` is in seconds (falls
/// back to the first frame if the video is shorter); the longest side is at most
/// `max_dim` pixels. Reads the file, so callers should skip cloud placeholders.
pub fn poster_frame(path: &Path, at: f64, max_dim: u32) -> anyhow::Result<Image> {
    let path_str = path.to_str().ok_or_else(|| anyhow::anyhow!("non-UTF-8 path"))?;
    unsafe {
        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
        let asset = AVURLAsset::URLAssetWithURL_options(&url, None);
        let generator = AVAssetImageGenerator::assetImageGeneratorWithAsset(&asset);
        generator.setAppliesPreferredTrackTransform(true);
        generator.setMaximumSize(CGSize::new(max_dim as f64, max_dim as f64));
        // Nearest keyframe within a second is fine for a thumbnail and much faster.
        generator.setRequestedTimeToleranceBefore(CMTime::with_seconds(1.0, 600));
        generator.setRequestedTimeToleranceAfter(CMTime::with_seconds(1.0, 600));
        #[allow(deprecated)]
        let grab = |t: f64| generator.copyCGImageAtTime_actualTime_error(CMTime::with_seconds(t, 600), std::ptr::null_mut());
        let cg = match grab(at.max(0.0)) {
            Ok(img) => img,
            Err(_) => grab(0.0).map_err(|e| anyhow::anyhow!("{}", e.localizedDescription()))?,
        };
        let (w, h) = (CGImage::width(Some(&cg)), CGImage::height(Some(&cg)));
        anyhow::ensure!(w > 0 && h > 0, "empty frame");
        let mut pixels = vec![0u32; w * h];
        let space = CGColorSpace::new_device_rgb();
        // Premultiplied ARGB in little-endian u32s = the renderer's 0xAARRGGBB.
        const PREMULTIPLIED_FIRST: u32 = 2;
        const BYTE_ORDER_32_LITTLE: u32 = 2 << 12;
        let ctx = CGBitmapContextCreate(
            pixels.as_mut_ptr().cast(),
            w,
            h,
            8,
            w * 4,
            space.as_deref(),
            PREMULTIPLIED_FIRST | BYTE_ORDER_32_LITTLE,
        )
        .ok_or_else(|| anyhow::anyhow!("can't create bitmap context"))?;
        CGContext::draw_image(Some(&ctx), CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(w as f64, h as f64)), Some(&cg));
        drop(ctx);
        Ok(Image { width: w as u32, height: h as u32, pixels })
    }
}
