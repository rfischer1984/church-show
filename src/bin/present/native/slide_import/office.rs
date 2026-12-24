use anyhow::{Context, Result, ensure};
use image::{DynamicImage, GenericImageView, ImageReader, Limits};
use churchshow::doc::{self, Doc, Fill, Size, Slide, TBox};
use churchshow::powerpoint::{self, exact};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::ui::Ui;

struct Scratch(PathBuf);

impl Scratch {
    fn create() -> Result<Self> {
        let path = std::env::temp_dir().join(format!("churchshow-office-{}", doc::new_id()));
        #[cfg(unix)]
        let created = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&path)
        };
        #[cfg(not(unix))]
        let created = fs::create_dir(&path);
        created.context("Couldn't create an import folder")?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn import(
    ui: &Ui,
    path: &Path,
    fixed: bool,
    include_hidden: bool,
) -> Result<(PathBuf, usize)> {
    let scratch = Scratch::create()?;
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let (mut doc, warnings) = if fixed {
        ensure!(
            !ui.live(),
            "Stop presenting before importing with Exact look."
        );
        let images = exact::render(path, include_hidden, &scratch.0)?;
        (image_presentation(&name, &images)?, 0)
    } else {
        let mut assets = 0;
        let editable = powerpoint::editable(path, include_hidden, |name, bytes| {
            let ext = Path::new(name)
                .extension()
                .and_then(|value| value.to_str())
                .filter(|ext| {
                    ext.len() <= 12 && ext.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
                .context("An embedded media file doesn't have a usable format")?;
            assets += 1;
            let staged = scratch.0.join(format!("embedded-{assets}.{ext}"));
            fs::write(&staged, bytes)?;
            Ok(staged)
        })?;
        finish_editable(ui, path, include_hidden, &scratch.0, editable)?
    };
    keep_media(ui, &mut doc)?;
    Ok((ui.native_save_office(doc)?, warnings))
}

fn image_reader(path: &Path) -> Result<ImageReader<std::io::BufReader<fs::File>>> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader)
}

fn image_presentation(name: &str, images: &[PathBuf]) -> Result<Doc> {
    let first = images.first().context(
        "There are no slides to import. To import hidden slides, select Include hidden slides.",
    )?;
    let (width, height) = image_reader(first)?.into_dimensions()?;
    ensure!(
        width > 0
            && height > 0
            && width <= 8192
            && height <= 8192
            && width <= 16 * height
            && height <= 16 * width,
        "The exported slide size is outside the supported range."
    );
    let mut doc = Doc::new(name);
    let longest = width.max(height) as f32;
    doc.size = Size {
        w: 1920.0 * width as f32 / longest,
        h: 1920.0 * height as f32 / longest,
    };
    for image in images {
        let mut slide = Slide::blank(doc.size);
        if let Some(source) = exact::source_slide_index(image) {
            slide.label = format!("Slide {source}");
        }
        slide.background = Some(Fill::Image {
            path: image.to_string_lossy().into_owned(),
            scale: "stretch".into(),
        });
        doc.slides.push(slide);
    }
    Ok(doc)
}

fn crop_picture(
    image: &DynamicImage,
    size: Size,
    frame: [f32; 4],
) -> Option<(DynamicImage, [f32; 4])> {
    let [x, y, width, height] = frame;
    let (image_w, image_h) = image.dimensions();
    let sx = image_w as f32 / size.w;
    let sy = image_h as f32 / size.h;
    let left = (x * sx).floor().clamp(0.0, image_w as f32) as u32;
    let top = (y * sy).floor().clamp(0.0, image_h as f32) as u32;
    let right = ((x + width) * sx).ceil().clamp(0.0, image_w as f32) as u32;
    let bottom = ((y + height) * sy).ceil().clamp(0.0, image_h as f32) as u32;
    if left >= right || top >= bottom {
        return None;
    }
    Some((
        image.crop_imm(left, top, right - left, bottom - top),
        [
            left as f32 / sx,
            top as f32 / sy,
            (right - left) as f32 / sx,
            (bottom - top) as f32 / sy,
        ],
    ))
}

fn warn(slide: &mut Slide, message: &str) {
    if !slide.notes.is_empty() {
        slide.notes.push_str("\n\n");
    }
    slide.notes.push_str(message);
    if !slide.label.ends_with(" · Import warning") {
        if slide.label.is_empty() {
            slide.label = "Import warning".into();
        } else {
            slide.label.push_str(" · Import warning");
        }
    }
}

fn finish_editable(
    ui: &Ui,
    source: &Path,
    include_hidden: bool,
    scratch: &Path,
    editable: powerpoint::EditableImport,
) -> Result<(Doc, usize)> {
    let powerpoint::EditableImport {
        mut doc,
        slides_needing_exact,
        exact_objects,
        media_warnings,
        slide_warnings,
        ..
    } = editable;
    ensure!(
        !doc.slides.is_empty(),
        "There are no slides to import. To import hidden slides, select Include hidden slides."
    );
    let mut warnings = std::collections::HashSet::new();
    for (index, message) in media_warnings.into_iter().chain(slide_warnings) {
        warn(&mut doc.slides[index], &message);
        warnings.insert(index);
    }
    let rendered = if !exact_objects.is_empty() && !ui.live() && exact::available("pptx") {
        // Editable text is still drawn by Church Show after the graphic has been inserted.
        // Remove it from the export so overlapping text does not become part of the picture.
        let graphics = scratch.join("PowerPoint graphics.pptx");
        let export = powerpoint::without_shape_text(source, &graphics)
            .and_then(|()| exact::render(&graphics, include_hidden, scratch));
        match export {
            Ok(paths) => paths
                .into_iter()
                .filter_map(|path| Some((exact::source_slide_index(&path)?, path)))
                .collect(),
            Err(error) => {
                eprintln!("PowerPoint import could not render charts or SmartArt: {error:#}");
                HashMap::new()
            }
        }
    } else {
        HashMap::new()
    };
    let mut objects = exact_objects.into_iter().peekable();
    for (index, message) in slides_needing_exact {
        let look = objects
            .peek()
            .filter(|object| object.slide_index == index)
            .and_then(|object| rendered.get(&(object.source_slide_index + 1)));
        let image = look.and_then(|path| {
            image_reader(path)
                .and_then(|reader| Ok(reader.decode()?))
                .ok()
        });
        let mut added = 0;
        let mut omitted = false;
        let mut in_slide = 0;
        while let Some(object) = objects.next_if(|object| object.slide_index == index) {
            let position = in_slide;
            in_slide += 1;
            let rect = object.bounds;
            let Some((crop, [x, y, w, h])) = image
                .as_ref()
                .and_then(|image| crop_picture(image, doc.size, [rect.x, rect.y, rect.w, rect.h]))
            else {
                omitted = true;
                continue;
            };
            let path = scratch.join(format!("graphic-{index}-{position}.png"));
            crop.save(&path)
                .context("Couldn't save the chart or SmartArt picture")?;
            let name = match object.kind {
                powerpoint::ExactObjectKind::Chart => "Chart",
                powerpoint::ExactObjectKind::SmartArt => "SmartArt",
            };
            let mut picture = TBox::new(name, x, y, w, h, Default::default(), "left");
            picture.fill = Some(Fill::Image {
                path: path.to_string_lossy().into_owned(),
                scale: "stretch".into(),
            });
            doc.slides[index]
                .boxes
                .insert(object.box_index + added, picture);
            added += 1;
        }
        if added == 0 || omitted {
            warn(&mut doc.slides[index], &message);
            warnings.insert(index);
        }
    }
    Ok((doc, warnings.len()))
}

fn keep_media(ui: &Ui, doc: &mut Doc) -> Result<()> {
    let mut saved = HashMap::<String, String>::new();
    doc.try_map_media_paths(|path| {
        if !saved.contains_key(path) {
            let stored = ui.native_keep_imported_media(Path::new(path))?;
            saved.insert(path.clone(), stored.to_string_lossy().into_owned());
        }
        *path = saved[path].clone();
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_look_keeps_one_image_per_returned_slide_in_source_order() {
        let scratch = Scratch::create().unwrap();
        let images: Vec<_> = [1, 3]
            .into_iter()
            .map(|source| {
                let path = scratch.0.join(format!("slide-{source:06}.png"));
                image::RgbImage::from_pixel(400, 300, image::Rgb([100, 50, 10]))
                    .save(&path)
                    .unwrap();
                path
            })
            .collect();

        let presentation = image_presentation("Sunday slides", &images).unwrap();
        let restored = Doc::from_bytes(&presentation.to_bytes().unwrap()).unwrap();
        assert_eq!(
            restored.size,
            Size {
                w: 1920.0,
                h: 1440.0
            }
        );
        assert_eq!(
            restored
                .slides
                .iter()
                .map(|slide| slide.label.as_str())
                .collect::<Vec<_>>(),
            ["Slide 1", "Slide 3"]
        );
        for (slide, path) in restored.slides.iter().zip(&images) {
            assert!(slide.boxes.is_empty());
            assert_eq!(
                slide.background,
                Some(Fill::Image {
                    path: path.to_string_lossy().into_owned(),
                    scale: "stretch".into()
                })
            );
        }
    }
}
