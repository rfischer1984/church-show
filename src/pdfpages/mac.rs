//! PDF pages drawn with Quartz.
use anyhow::{Context, Result, ensure};
use objc2_core_foundation::{CFURL, CGAffineTransform, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo};
use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    ptr::NonNull,
};

const CROP_BOX: i32 = 1;

// The repository's CoreGraphics dependency doesn't enable the PDF bindings.
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPDFDocumentCreateWithURL(url: &CFURL) -> Option<NonNull<c_void>>;
    fn CGPDFDocumentRelease(document: NonNull<c_void>);
    fn CGPDFDocumentGetNumberOfPages(document: NonNull<c_void>) -> usize;
    fn CGPDFDocumentGetPage(document: NonNull<c_void>, index: usize) -> Option<NonNull<c_void>>;
    fn CGPDFPageGetBoxRect(page: NonNull<c_void>, kind: i32) -> CGRect;
    fn CGPDFPageGetRotationAngle(page: NonNull<c_void>) -> i32;
    fn CGPDFPageGetDrawingTransform(
        page: NonNull<c_void>,
        kind: i32,
        rect: CGRect,
        rotation: i32,
        preserve_aspect_ratio: bool,
    ) -> CGAffineTransform;
    fn CGContextDrawPDFPage(context: &CGContext, page: NonNull<c_void>);
}

struct Document(NonNull<c_void>);

impl Drop for Document {
    fn drop(&mut self) {
        // This wrapper owns one reference from CGPDFDocumentCreateWithURL.
        unsafe { CGPDFDocumentRelease(self.0) };
    }
}

fn open(path: &Path) -> Result<Document> {
    let bytes = path.as_os_str().as_encoded_bytes();
    // Core Foundation copies the path during this call.
    let url = unsafe {
        CFURL::from_file_system_representation(None, bytes.as_ptr(), bytes.len().try_into()?, false)
    }
    .context("Couldn't read the PDF's location.")?;
    // The URL lives through creation, and the document owns the resulting reference.
    let document = Document(
        unsafe { CGPDFDocumentCreateWithURL(&url) }
            .context("Couldn't open the PDF. It may be damaged or password-protected.")?,
    );
    Ok(document)
}

pub(super) fn count(path: &Path) -> Result<usize> {
    let document = open(path)?;
    Ok(unsafe { CGPDFDocumentGetNumberOfPages(document.0) })
}

pub(super) fn render(path: &Path, out: &(dyn Fn(usize) -> PathBuf + Sync)) -> Result<usize> {
    let document = open(path)?;
    let count = unsafe { CGPDFDocumentGetNumberOfPages(document.0) };
    let colors = CGColorSpace::new_device_rgb().context("Create the page color space")?;
    for index in 0..count {
        let number = index + 1;
        // The borrowed page stays valid while the document is retained.
        let page = unsafe { CGPDFDocumentGetPage(document.0, number) }
            .with_context(|| format!("Couldn't read page {number} of the PDF."))?;
        let mut size = unsafe { CGPDFPageGetBoxRect(page, CROP_BOX) }.size;
        if unsafe { CGPDFPageGetRotationAngle(page) }.rem_euclid(180) == 90 {
            std::mem::swap(&mut size.width, &mut size.height);
        }
        ensure!(
            size.width.is_finite() && size.height.is_finite() && size.width > 0.0 && size.height > 0.0,
            "Page {number} of the PDF has no size."
        );
        let (width, height) = super::pixels(size.width, size.height);
        let rect = CGRect::new(CGPoint::ZERO, CGSize::new(width.into(), height.into()));
        let stride = width as usize * 4;
        let mut pixels = vec![0; stride * height as usize];
        // The RGBA buffer stays allocated and exclusively available to the context
        // until the context is dropped. White fill makes every output pixel opaque.
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast(),
                width as usize,
                height as usize,
                8,
                stride,
                Some(&colors),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        }
        .with_context(|| format!("Create a picture for page {number}"))?;
        CGContext::set_rgb_fill_color(Some(&context), 1.0, 1.0, 1.0, 1.0);
        CGContext::fill_rect(Some(&context), rect);
        // Quartz's drawing transform centers a smaller page without upscaling.
        // Put the page in a point-sized box, then scale the context to the PNG dimensions.
        let page_rect = CGRect::new(CGPoint::ZERO, size);
        CGContext::scale_ctm(
            Some(&context),
            f64::from(width) / size.width,
            f64::from(height) / size.height,
        );
        unsafe {
            let transform = CGPDFPageGetDrawingTransform(page, CROP_BOX, page_rect, 0, true);
            CGContext::concat_ctm(Some(&context), transform);
            CGContextDrawPDFPage(&context, page);
        }
        drop(context);
        image::save_buffer(out(index), &pixels, width, height, image::ColorType::Rgba8)
            .with_context(|| format!("Couldn't save the picture of page {number}."))?;
    }
    Ok(count)
}
