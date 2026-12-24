//! Editable import from a PowerPoint OOXML package.

pub mod exact;

mod package;
mod rewrite;
mod shape;
mod style;

use crate::{
    doc::{Doc, Fill, Size, Slide},
    media::MediaKind,
    scene::Rect,
};
use anyhow::{Context, Result, ensure};
use package::{Node, Package, Relationships};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};
use style::Theme;

pub use rewrite::without_shape_text;

#[derive(Debug)]
pub struct EditableImport {
    pub doc: Doc,
    /// One warning per slide containing a chart or SmartArt. Indices refer to `doc.slides`.
    pub slides_needing_exact: Vec<(usize, String)>,
    /// Chart and SmartArt crop candidates, in drawing order.
    pub exact_objects: Vec<ExactObject>,
    /// Media omissions or approximations, indexed by imported slide.
    pub media_warnings: Vec<(usize, String)>,
    /// Other editable import omissions, indexed by imported slide.
    pub slide_warnings: Vec<(usize, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExactObjectKind {
    Chart,
    SmartArt,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExactObject {
    pub kind: ExactObjectKind,
    pub slide_index: usize,
    pub source_slide_index: usize,
    /// Insert before this editable box. Equal indices are possible for adjacent crops.
    /// Indices refer to the original editable boxes, before inserting any crops.
    pub box_index: usize,
    /// Axis-aligned bounds in Doc coordinates. They may extend beyond the slide.
    /// A chart or diagram with missing geometry has a slide warning and no crop candidate.
    pub bounds: Rect,
}

/// Reads a .pptx into editable slides. The callback receives a safe leaf filename and
/// one complete embedded part at a time, once per part. The caller owns the returned
/// paths and cleanup of any media already imported if a later part or callback fails.
pub fn editable(
    path: &Path,
    include_hidden: bool,
    import_media: impl FnMut(&str, &[u8]) -> Result<PathBuf>,
) -> Result<EditableImport> {
    let package = Package::open(path).context("Cannot read the PowerPoint file")?;
    let mut importer = Importer {
        package,
        import_media,
        media: HashMap::new(),
        shared_parts: HashMap::new(),
        shapes_left: 150_000,
    };
    importer.presentation(path, include_hidden)
}

struct Part {
    root: Node,
    rels: Relationships,
}

struct Importer<F> {
    package: Package,
    import_media: F,
    media: HashMap<String, PathBuf>,
    shared_parts: HashMap<String, Rc<Part>>,
    shapes_left: usize,
}

#[derive(Default)]
struct Warnings {
    exact: BTreeSet<&'static str>,
    media: BTreeSet<&'static str>,
    slide: BTreeSet<&'static str>,
}

#[derive(Default)]
struct SlideMedia {
    parts: HashSet<String>,
    first: Option<String>,
    following: Vec<Slide>,
}

struct SlideContext<'a> {
    slide: &'a Part,
    layout: Option<&'a Part>,
    master: Option<&'a Part>,
    theme: Theme<'a>,
    theme_part: Option<&'a Part>,
    presentation_style: Option<&'a Node>,
    units: f64,
    size: Size,
    slide_index: usize,
    source_slide_index: usize,
}

impl<F: FnMut(&str, &[u8]) -> Result<PathBuf>> Importer<F> {
    fn part(&mut self, path: &str, root: &str) -> Result<Part> {
        let node = self.package.xml(path)?;
        ensure!(
            node.is(root),
            "Unexpected XML root in PowerPoint part {path}"
        );
        let rels = self.package.relationships(path)?;
        Ok(Part { root: node, rels })
    }

    fn related(
        &mut self,
        rels: &Relationships,
        kind: &str,
        root: &str,
    ) -> Result<Option<Rc<Part>>> {
        let Some(path) = related_path(rels, kind)? else {
            return Ok(None);
        };
        if let Some(part) = self.shared_parts.get(path) {
            ensure!(
                part.root.is(root),
                "Unexpected XML root in PowerPoint part {path}"
            );
            return Ok(Some(Rc::clone(part)));
        }
        let part = Rc::new(self.part(path, root)?);
        if self.shared_parts.len() >= 24 {
            self.shared_parts.clear();
        }
        self.shared_parts.insert(path.to_owned(), Rc::clone(&part));
        Ok(Some(part))
    }

    fn presentation(&mut self, path: &Path, include_hidden: bool) -> Result<EditableImport> {
        let (main, root) = presentation_part(&mut self.package)?;
        let presentation = Part {
            rels: self.package.relationships(&main)?,
            root,
        };
        let slide_size = presentation.root.child("p:sldSz");
        let dimension = |name, default| -> Result<f64> {
            let Some(node) = slide_size else {
                return Ok(default);
            };
            let n = node
                .number(name)
                .filter(|v| (914_400..=51_206_400).contains(v))
                .context("Invalid PowerPoint slide size")?;
            Ok(n as f64)
        };
        let w = dimension("cx", 9_144_000.0)?;
        let h = dimension("cy", 6_858_000.0)?;
        let units = 1920.0 / w.max(h);
        let mut doc = Doc::new(
            path.file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or("PowerPoint"),
        );
        doc.size = Size {
            w: (w * units) as f32,
            h: (h * units) as f32,
        };
        doc.background = Some(Fill::Color {
            color: "#ffffff".into(),
        });

        let slides = slide_paths(&presentation.root, &presentation.rels)?;
        let mut import = EditableImport {
            doc,
            slides_needing_exact: Vec::new(),
            exact_objects: Vec::new(),
            media_warnings: Vec::new(),
            slide_warnings: Vec::new(),
        };
        for (source_slide_index, path) in slides.into_iter().enumerate() {
            let part = self.part(path, "p:sld").with_context(|| {
                format!("Cannot read PowerPoint slide {}", source_slide_index + 1)
            })?;
            if !include_hidden && disabled(part.root.attr("show")) {
                continue;
            }
            let layout = self.related(&part.rels, "slideLayout", "p:sldLayout")?;
            let master = match &layout {
                Some(layout) => self.related(&layout.rels, "slideMaster", "p:sldMaster")?,
                None => None,
            };
            let theme = match &master {
                Some(master) => self.related(&master.rels, "theme", "a:theme")?,
                None => None,
            };
            let master_map = master.as_ref().and_then(|p| p.root.child("p:clrMap"));
            let layout_map = overridden_map(layout.as_deref(), master_map, master_map);
            let color_map = overridden_map(Some(&part), layout_map, master_map);
            let slide_index = import.doc.slides.len();
            let context = SlideContext {
                slide: &part,
                layout: layout.as_deref(),
                master: master.as_deref(),
                theme: Theme {
                    root: theme.as_ref().map(|p| &p.root),
                    color_map,
                },
                theme_part: theme.as_deref(),
                presentation_style: presentation.root.child("p:defaultTextStyle"),
                units,
                size: import.doc.size,
                slide_index,
                source_slide_index,
            };
            let mut slide = Slide::blank(import.doc.size);
            let mut warnings = Warnings::default();
            if presentation.root.child("p:embeddedFontLst").is_some() {
                warnings.slide.insert("PowerPoint embedded fonts use installed fonts or Church Show font substitutions.");
            }
            let mut media = SlideMedia::default();
            self.read_slide(
                &context,
                &mut slide,
                &mut warnings,
                &mut media,
                &mut import.exact_objects,
            )
            .with_context(|| {
                format!("Cannot import PowerPoint slide {}", source_slide_index + 1)
            })?;
            import.doc.slides.push(slide);
            import.doc.slides.extend(media.following);
            for (out, warnings) in [
                (&mut import.slides_needing_exact, warnings.exact),
                (&mut import.media_warnings, warnings.media),
                (&mut import.slide_warnings, warnings.slide),
            ] {
                if !warnings.is_empty() {
                    out.push((
                        slide_index,
                        warnings.into_iter().collect::<Vec<_>>().join(" "),
                    ));
                }
            }
        }
        Ok(import)
    }

    fn import_part(&mut self, path: &str) -> Result<PathBuf> {
        if let Some(imported) = self.media.get(path) {
            return Ok(imported.clone());
        }
        let leaf = path.rsplit('/').next().unwrap_or(path);
        let name = safe_media_name(leaf);
        let bytes = self.package.media(path)?;
        let imported = (self.import_media)(&name, &bytes)
            .with_context(|| format!("Cannot store embedded PowerPoint media {name}"))?;
        self.media.insert(path.to_owned(), imported.clone());
        Ok(imported)
    }

    fn image(
        &mut self,
        fill: &Node,
        rels: &Relationships,
        warnings: &mut Warnings,
    ) -> Result<Option<Fill>> {
        let blip = fill.child("a:blip");
        let id = blip.and_then(|b| b.attr("r:embed").or_else(|| b.attr("r:link")));
        let path = media_path(rels, id, &["image"]);
        let Some(path) = path.filter(|p| self.package.contains(p)) else {
            warnings
                .media
                .insert("A linked or missing picture could not be imported.");
            return Ok(None);
        };
        let extension = Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            extension.as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "webp"
        ) {
            warnings
                .media
                .insert("A picture uses a format Church Show cannot display.");
            return Ok(None);
        }
        let crop = fill.child("a:srcRect").is_some_and(nonzero_crop);
        let inset = fill
            .child("a:stretch")
            .and_then(|s| s.child("a:fillRect"))
            .is_some_and(nonzero_crop);
        if crop || inset || fill.child("a:tile").is_some() {
            warnings
                .media
                .insert("A picture's crop, inset or tiling was approximated.");
        }
        let imported = self.import_part(path)?;
        Ok(Some(Fill::Image {
            path: imported.display().to_string(),
            scale: if crop { "fill" } else { "stretch" }.into(),
        }))
    }

    fn fill(
        &mut self,
        fill: &Node,
        placeholder: Option<&Node>,
        part: &Part,
        context: &SlideContext<'_>,
        warnings: &mut Warnings,
    ) -> Result<Option<Fill>> {
        Ok(match fill.name.as_str() {
            "a:noFill" => None,
            "a:solidFill" => match context.theme.fill_color(fill, placeholder) {
                Some(color) => Some(Fill::Color { color }),
                None => {
                    warnings.slide.insert("A fill color could not be imported.");
                    None
                }
            },
            "a:blipFill" | "p:blipFill" => self.image(fill, &part.rels, warnings)?,
            "a:gradFill" if fill.child("a:lin").is_some() => {
                let mut stops: Vec<_> = fill
                    .child("a:gsLst")
                    .into_iter()
                    .flat_map(|list| list.children("a:gs"))
                    .filter_map(|stop| {
                        let position = stop.number("pos")?.clamp(0, 100_000) as f32 / 100_000.0;
                        Some((position, context.theme.fill_color(stop, placeholder)?))
                    })
                    .collect();
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                let angle = fill
                    .child("a:lin")
                    .and_then(|lin| lin.number("ang"))
                    .unwrap_or(0);
                (!stops.is_empty()).then(|| Fill::Gradient {
                    kind: "linear".into(),
                    angle: -(angle as f32) / 60_000.0,
                    stops,
                })
            }
            _ => {
                warnings
                    .slide
                    .insert("A fill effect could not be imported.");
                None
            }
        })
    }

    fn playback<'a>(
        &mut self,
        slide: &mut Slide,
        part: &Part,
        ids: impl IntoIterator<Item = Option<&'a str>>,
        kind: MediaKind,
        warnings: &mut Warnings,
        media: &mut SlideMedia,
        size: Size,
    ) -> Result<bool> {
        let types: &[_] = match kind {
            MediaKind::Audio => &["media", "audio"],
            MediaKind::Video => &["media", "video"],
            MediaKind::Image => return Ok(false),
        };
        let candidate = ids
            .into_iter()
            .find_map(|id| media_path(&part.rels, id, types).filter(|p| self.package.contains(p)));
        let Some(path) = candidate else {
            warnings
                .media
                .insert("Linked or missing audio or video could not be imported.");
            return Ok(false);
        };
        if !media.parts.insert(path.to_owned()) {
            return Ok(media.first.as_deref() == Some(path));
        }
        let extension = Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let known = kind != MediaKind::Image && MediaKind::of_ext(&extension) == Some(kind);
        if !known {
            warnings
                .media
                .insert("An embedded audio or video format may not play on this computer.");
        }
        let imported = self.import_part(path)?;
        let clip = crate::doc::media_for(&imported, kind);
        if slide.media.is_none() {
            slide.media = Some(clip);
            media.first = Some(path.to_owned());
            return Ok(true);
        }
        let mut following = Slide::blank(size);
        let name = path.rsplit('/').next().unwrap_or(path);
        let kind = if kind == MediaKind::Audio {
            "audio"
        } else {
            "video"
        };
        following.label = format!(
            "Embedded {kind} · {}",
            name.chars().take(100).collect::<String>()
        );
        following.media = Some(clip);
        media.following.push(following);
        warnings.media.insert(
            "Additional embedded audio or video appears on the slides immediately after this one.",
        );
        Ok(false)
    }
}

fn presentation_part(package: &mut Package) -> Result<(String, Node)> {
    let root_rels = package.relationships("")?;
    let main = related_path(&root_rels, "officeDocument")?
        .context("PowerPoint file has no presentation part")?
        .to_owned();
    let root = package.xml(&main)?;
    ensure!(
        root.is("p:presentation"),
        "Invalid PowerPoint presentation part"
    );
    Ok((main, root))
}

fn slide_paths<'a>(root: &Node, rels: &'a Relationships) -> Result<Vec<&'a str>> {
    let mut seen = HashSet::new();
    let mut paths = Vec::new();
    for entry in root
        .child("p:sldIdLst")
        .into_iter()
        .flat_map(|list| list.children("p:sldId"))
    {
        ensure!(paths.len() < 4096, "Too many slides in the PowerPoint file");
        let id = entry
            .attr("r:id")
            .context("PowerPoint slide is missing its relationship ID")?;
        let path = rels
            .get(id)
            .filter(|rel| rel.is("slide"))
            .and_then(|rel| rel.part.as_deref())
            .context("Invalid PowerPoint slide relationship")?;
        ensure!(seen.insert(path), "Duplicate PowerPoint slide part");
        paths.push(path);
    }
    Ok(paths)
}

fn related_path<'a>(rels: &'a Relationships, kind: &str) -> Result<Option<&'a str>> {
    let mut matching = rels.values().filter(|rel| rel.is(kind));
    let Some(rel) = matching.next() else {
        return Ok(None);
    };
    ensure!(
        matching.next().is_none(),
        "Multiple PowerPoint {kind} relationships"
    );
    Ok(Some(rel.part.as_deref().with_context(|| {
        format!("Invalid PowerPoint {kind} relationship")
    })?))
}

fn overridden_map<'a>(
    part: Option<&'a Part>,
    inherited: Option<&'a Node>,
    master: Option<&'a Node>,
) -> Option<&'a Node> {
    let Some(override_) = part.and_then(|p| p.root.child("p:clrMapOvr")) else {
        return inherited;
    };
    if override_.child("a:masterClrMapping").is_some() {
        master
    } else {
        override_.child("a:overrideClrMapping").or(inherited)
    }
}

fn media_path<'a>(rels: &'a Relationships, id: Option<&str>, kinds: &[&str]) -> Option<&'a str> {
    let rel = rels.get(id?)?;
    kinds
        .iter()
        .any(|kind| rel.is(kind))
        .then_some(rel.part.as_deref())
        .flatten()
}

fn safe_media_name(leaf: &str) -> String {
    // Prefixing also avoids reserved Windows device filenames such as CON and NUL.
    let (stem, ext) = leaf.rsplit_once('.').unwrap_or((leaf, ""));
    let clean = |s: &str, max| {
        s.chars()
            .take(max)
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    let mut name = format!("pptx-{}", clean(stem, 100));
    if !ext.is_empty() {
        name.push('.');
        name.push_str(&clean(ext, 12).to_ascii_lowercase());
    }
    name
}

fn disabled(value: Option<&str>) -> bool {
    matches!(value, Some("0" | "false"))
}
fn enabled(value: Option<&str>) -> bool {
    matches!(value, Some("1" | "true"))
}
fn nonzero_crop(rect: &Node) -> bool {
    ["l", "t", "r", "b"].into_iter().any(|key| {
        rect.attr(key)
            .is_some_and(|v| !matches!(v, "0" | "0%" | "0.0%"))
    })
}

#[cfg(test)]
mod tests;
