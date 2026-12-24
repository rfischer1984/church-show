//! PDF pages drawn with Windows' own PDF reader (Windows.Data.Pdf).
use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::Streams::{FileOpenDisposition, FileRandomAccessStream};
use windows::Storage::{FileAccessMode, StorageFile, StorageOpenOptions};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows_core::HSTRING;

/// Runs `work` on a fresh thread in the multithreaded apartment, where waiting on
/// Windows' async calls can't block the thread that has to finish them.
fn in_mta<T: Send>(work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    std::thread::scope(|s| {
        s.spawn(|| {
            // Safe to call on a new thread; a failure shows up as the next call's error.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            work()
        })
        .join()
        .map_err(|_| anyhow!("Couldn't open the PDF."))?
    })
}

fn open(path: &Path) -> Result<PdfDocument> {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(full.as_os_str()))
        .and_then(|op| op.join())
        .context("Couldn't find the PDF.")?;
    PdfDocument::LoadFromFileAsync(&file)
        .and_then(|op| op.join())
        .context("Couldn't open the PDF. It may be damaged or password-protected.")
}

pub(super) fn count(path: &Path) -> Result<usize> {
    in_mta(|| Ok(open(path)?.PageCount()? as usize))
}

pub(super) fn render(path: &Path, out: &(dyn Fn(usize) -> PathBuf + Sync)) -> Result<usize> {
    in_mta(|| {
        let document = open(path)?;
        let count = document.PageCount()? as usize;
        for index in 0..count {
            let number = index + 1;
            let page = document
                .GetPage(index as u32)
                .with_context(|| format!("Couldn't read page {number} of the PDF."))?;
            let size = page.Size()?;
            let (width, height) = super::pixels(f64::from(size.Width), f64::from(size.Height));
            let options = PdfPageRenderOptions::new()?;
            options.SetDestinationWidth(width)?;
            options.SetDestinationHeight(height)?;
            let target = HSTRING::from(out(index).as_os_str());
            let stream = FileRandomAccessStream::OpenWithOptionsAsync(
                &target,
                FileAccessMode::ReadWrite,
                StorageOpenOptions::None,
                FileOpenDisposition::CreateAlways,
            )
            .and_then(|op| op.join())
            .with_context(|| format!("Couldn't save the picture of page {number}."))?;
            // PNG is the default format; the background is white unless a page sets its own.
            page.RenderWithOptionsToStreamAsync(&stream, &options)
                .and_then(|op| op.join())
                .with_context(|| format!("Couldn't draw page {number} of the PDF."))?;
            stream.Close()?;
        }
        Ok(count)
    })
}
