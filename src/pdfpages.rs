//! A PDF's pages as PNG pictures, drawn by the system's own PDF renderer
//! (Quartz on a Mac, Windows.Data.Pdf on Windows).
use anyhow::Result;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
#[path = "pdfpages/mac.rs"]
mod platform;
#[cfg(windows)]
#[path = "pdfpages/windows.rs"]
mod platform;

/// The longest edge of a drawn page, in pixels.
pub const MAX_EDGE: u32 = 1920;

/// Whether a path names a PDF, by its extension.
pub fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// How many pages the PDF has.
pub fn count(path: &Path) -> Result<usize> {
    #[cfg(any(target_os = "macos", windows))]
    return platform::count(path);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = path;
        anyhow::bail!("PDFs can only be shown on a Mac or Windows PC.")
    }
}

/// Draws every page, on white, to the PNG at `out(page)` (pages count from 0).
/// Returns the page count. Blocks: call it from a worker thread.
pub fn render(path: &Path, out: &(dyn Fn(usize) -> PathBuf + Sync)) -> Result<usize> {
    #[cfg(any(target_os = "macos", windows))]
    return platform::render(path, out);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (path, out);
        anyhow::bail!("PDFs can only be shown on a Mac or Windows PC.")
    }
}

/// The pixel size for a page of `w` × `h` points: longest edge [`MAX_EDGE`].
#[cfg_attr(not(any(target_os = "macos", windows, test)), allow(dead_code))]
fn pixels(w: f64, h: f64) -> (u32, u32) {
    let scale = f64::from(MAX_EDGE) / w.max(h);
    let side = |v: f64| (v * scale).round().clamp(1.0, f64::from(MAX_EDGE)) as u32;
    (side(w), side(h))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A one-page PDF, 200 × 100 points, with a red band across its top half.
    pub(crate) fn fixture() -> Vec<u8> {
        let mut pdf = String::from("%PDF-1.4\n");
        let mut xref = Vec::new();
        let content = "1 0 0 rg 0 50 200 50 re f\n";
        for (index, object) in [
            "<< /Type /Catalog /Pages 2 0 R >>".into(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".into(),
            format!("<< /Length {} >>\nstream\n{content}endstream", content.len()),
        ]
        .into_iter()
        .enumerate()
        {
            xref.push(pdf.len());
            pdf += &format!("{} 0 obj\n{object}\nendobj\n", index + 1);
        }
        let start = pdf.len();
        pdf += "xref\n0 5\n0000000000 65535 f \n";
        for offset in xref {
            pdf += &format!("{offset:010} 00000 n \n");
        }
        pdf += &format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n");
        pdf.into_bytes()
    }

    #[test]
    fn sizes_pages_to_the_longest_edge() {
        assert_eq!(pixels(200.0, 100.0), (1920, 960));
        assert_eq!(pixels(612.0, 792.0), (1484, 1920));
    }

    #[test]
    fn knows_a_pdf_by_its_extension() {
        assert!(is_pdf(Path::new("/a/Notes.PDF")));
        assert!(!is_pdf(Path::new("/a/pdf.png")));
        assert!(!is_pdf(Path::new("/a/pdf")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn draws_every_page() {
        let root = std::env::temp_dir().join(crate::doc::new_id());
        std::fs::create_dir(&root).unwrap();
        let input = root.join("in.pdf");
        std::fs::write(&input, fixture()).unwrap();
        assert_eq!(count(&input).unwrap(), 1);
        assert_eq!(render(&input, &|i| root.join(format!("p{i}.png"))).unwrap(), 1);
        let img = image::open(root.join("p0.png")).unwrap().into_rgba8();
        assert_eq!(img.dimensions(), (1920, 960));
        assert_eq!(
            (img.get_pixel(500, 200).0, img.get_pixel(500, 700).0),
            ([255, 0, 0, 255], [255, 255, 255, 255])
        );
        std::fs::write(root.join("bad.pdf"), b"not a pdf").unwrap();
        assert!(count(&root.join("bad.pdf")).is_err());
        let _ = std::fs::remove_dir_all(root);
    }
}
