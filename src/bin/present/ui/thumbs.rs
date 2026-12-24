//! Slide and media thumbnails: the PNG cache, and the spare renderers that draw several at once.

use super::{DeckEntry, Ui};
use crate::deck::Slide;
use churchshow::media::{MediaKind, ScaleMode};
use churchshow::render::{fit_rect, Image, PxRect, Renderer};
use churchshow::scene;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(super) struct Thumbs {
    pub(super) decks: HashMap<String, DeckEntry>,
    pub(super) pngs: HashMap<(String, usize, u32), Arc<Vec<u8>>>,
    /// Goes up whenever slides are forgotten, so a picture drawn from the old slides isn't kept.
    pub(super) forgot: u64,
}

/// Most slide thumbnails drawn at once, and most spare renderers kept.
const MAX_THUMB_THREADS: usize = 4;

/// How many slide thumbnails are drawn at once: the cores but one (the show keeps one).
pub(crate) fn thumb_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(1)).clamp(1, MAX_THUMB_THREADS)
}

/// Spare renderers for slide thumbnails, so several draw at once. They share the main renderer's pictures,
/// and go 30 s after the last thumbnail (each keeps its own fonts in memory).
#[derive(Default)]
pub(super) struct ThumbRenderers {
    images: churchshow::render::ImageCache,
    spares: Mutex<Vec<Renderer>>,
    used: Mutex<Option<std::time::Instant>>,
    letting_go: std::sync::atomic::AtomicBool,
}

impl ThumbRenderers {
    /// A pool whose renderers share `images` (the main renderer's pictures).
    pub(super) fn new(images: churchshow::render::ImageCache) -> Self {
        ThumbRenderers { images, ..Default::default() }
    }

    fn take(&self) -> Renderer {
        let spare = self.spares.lock().unwrap_or_else(|e| e.into_inner()).pop();
        spare.unwrap_or_else(|| Renderer::with_images(self.images.clone()))
    }

    fn give(self: &Arc<Self>, r: Renderer) {
        {
            let mut spares = self.spares.lock().unwrap_or_else(|e| e.into_inner());
            if spares.len() < MAX_THUMB_THREADS {
                spares.push(r);
            }
        }
        *self.used.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
        // One thread at most watches for 30 s without a thumbnail.
        if !self.letting_go.swap(true, std::sync::atomic::Ordering::SeqCst) {
            let pool = self.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(30));
                let idle = pool.used.lock().unwrap_or_else(|e| e.into_inner()).is_none_or(|t| t.elapsed().as_secs() >= 30);
                if idle {
                    let gone = std::mem::take(&mut *pool.spares.lock().unwrap_or_else(|e| e.into_inner()));
                    pool.letting_go.store(false, std::sync::atomic::Ordering::SeqCst);
                    drop(gone);
                    return;
                }
            });
        }
    }
}

impl Ui {
    pub(super) fn thumb(&self, src: &str, i: usize, w: u32) -> anyhow::Result<Arc<Vec<u8>>> {
        let w = w.clamp(80, 1280);
        let key = (src.to_string(), i, w);
        let forgot = self.thumbs.lock().unwrap_or_else(|e| e.into_inner()).forgot;
        let (_, _, slides) = self.deck(src)?;
        if let Some(p) = self.thumbs.lock().unwrap_or_else(|e| e.into_inner()).pngs.get(&key) {
            return Ok(p.clone());
        }
        let s = slides.get(i).ok_or_else(|| anyhow::anyhow!("no slide {i}"))?;
        let bytes = Arc::new(self.render_thumbnail(s, w)?);
        let mut t = self.thumbs.lock().unwrap_or_else(|e| e.into_inner());
        // Keep the thumbnail cache to a sensible size (they're quick to redraw).
        if t.pngs.values().map(|b| b.len()).sum::<usize>() > 96 << 20 {
            t.pngs.clear();
        }
        if t.forgot == forgot {
            t.pngs.insert(key, bytes.clone());
        }
        Ok(bytes)
    }

    /// A slide's picture for the phone Remote (the same thumbnails the workspace uses).
    pub(crate) fn remote_thumb(&self, src: &str, i: usize, w: u32) -> anyhow::Result<Arc<Vec<u8>>> {
        self.thumb(src, i, w)
    }

    pub(crate) fn render_thumbnail(&self, s: &Slide, w: u32) -> anyhow::Result<Vec<u8>> {
        let mut r = self.thumb_renderers.take();
        let png = Self::draw_thumbnail(&mut r, s, w);
        self.thumb_renderers.give(r);
        png
    }

    fn draw_thumbnail(r: &mut Renderer, s: &Slide, w: u32) -> anyhow::Result<Vec<u8>> {
        let h = w * 9 / 16;
        let pic = s.media.as_ref().and_then(|m| {
            let path = m.path.as_ref()?;
            match m.kind {
                MediaKind::Image => r.images.get(path).map(|p| (p, m.scale)),
                MediaKind::Video => r.images.poster(path, m.poster_time, 640).map(|p| (p, m.scale)),
                MediaKind::Audio => None,
            }
        });
        let blank = scene::Scene::blank();
        let sc = s.scene.as_ref().unwrap_or(&blank);
        r.render(sc, w, h, pic.as_ref().map(|(p, m)| (&**p, *m))).png_bytes()
    }

    pub(super) fn media_thumb(&self, path: &Path, w: u32) -> Option<Vec<u8>> {
        if !crate::teams::can_read_file(path) {
            return None;
        }
        let w = w.clamp(64, 640);
        let h = w * 9 / 16;
        // A PDF's first page (drawn before taking the renderer).
        let first_page = if churchshow::pdfpages::is_pdf(path) { Some(crate::deck::pdf_pages(path).ok()?.into_iter().next()?) } else { None };
        let mut r = self.renderer.lock().unwrap_or_else(|e| e.into_inner());
        let pic = if let Some(page) = &first_page { r.images.get(page)? } else { match MediaKind::of_path(path)? {
            MediaKind::Image => r.images.get(path)?,
            MediaKind::Video => r.images.poster(path, 0.0, 640)?,
            MediaKind::Audio => return None,
        } };
        let mut out = Image::filled(w, h, 0xff00_0000);
        let area = PxRect::new(0.0, 0.0, w as f32, h as f32);
        let dst = fit_rect(pic.width as f32, pic.height as f32, area, ScaleMode::Fit);
        out.draw_image(&pic, dst, area, 1.0);
        out.png_bytes().ok()
    }
}
