//! Rasterize PowerPoint's PDF export with the system PDF renderer.
use super::slide_path;
use anyhow::{Context, Result, ensure};
use std::path::Path;

pub(super) fn rasterize(path: &Path, indices: &[usize], images: &Path) -> Result<()> {
    let count = crate::pdfpages::count(path).context("PowerPoint did not produce a readable PDF")?;
    ensure!(
        count == indices.len(),
        "PowerPoint exported {count} PDF pages for {} slides",
        indices.len()
    );
    crate::pdfpages::render(path, &|page| slide_path(images, indices[page]))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasterizes_a_pdf_fixture_at_the_original_slide_index() {
        let root = std::env::temp_dir().join(crate::doc::new_id());
        std::fs::create_dir(&root).unwrap();
        let input = root.join("fixture.pdf");
        std::fs::write(&input, crate::pdfpages::tests::fixture()).unwrap();
        assert!(rasterize(&input, &[2, 3], &root).is_err());
        rasterize(&input, &[3], &root).unwrap();
        let img = image::open(slide_path(&root, 3)).unwrap().into_rgba8();
        assert_eq!(img.dimensions(), (1920, 960));
        assert_eq!(
            (img.get_pixel(500, 200).0, img.get_pixel(500, 700).0),
            ([255, 0, 0, 255], [255, 255, 255, 255])
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
