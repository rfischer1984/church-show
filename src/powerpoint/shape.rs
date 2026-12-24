use super::{
    ExactObject, ExactObjectKind, Importer, Part, SlideContext, SlideMedia, Warnings, disabled,
    enabled,
    package::Node,
    related_path,
    style::{TextContext, notes_text},
};
use crate::{
    doc::{Slide, Style, TBox},
    media::MediaKind,
    scene::Rect,
};
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;

impl<F: FnMut(&str, &[u8]) -> Result<PathBuf>> Importer<F> {
    pub(super) fn read_slide(
        &mut self,
        context: &SlideContext<'_>,
        slide: &mut Slide,
        warnings: &mut Warnings,
        media: &mut SlideMedia,
        exact: &mut Vec<ExactObject>,
    ) -> Result<()> {
        let content = context
            .slide
            .root
            .child("p:cSld")
            .context("Missing PowerPoint slide content")?;
        let tree = content
            .child("p:spTree")
            .context("Missing PowerPoint shape tree")?;
        if let Some((part, bg)) = [Some(context.slide), context.layout, context.master]
            .into_iter()
            .flatten()
            .find_map(|part| Some((part, part.root.child("p:cSld")?.child("p:bg")?)))
        {
            if let Some(props) = bg.child("p:bgPr") {
                if let Some(fill) = shape_fill(props) {
                    slide.background = self.fill(fill, None, part, context, warnings)?;
                }
            } else if let Some(reference) = bg.child("p:bgRef") {
                let index = reference.number("idx").unwrap_or(0);
                if let Some((theme, fill)) = context.theme_part.zip(context.theme.style_fill(index))
                {
                    slide.background =
                        self.fill(fill, reference.children.first(), theme, context, warnings)?;
                } else if !matches!(index, 0 | 1000) {
                    warnings
                        .slide
                        .insert("A theme background could not be imported.");
                }
            }
        }

        if !disabled(context.slide.root.attr("showMasterSp")) {
            let master_visible = context
                .layout
                .is_none_or(|layout| !disabled(layout.root.attr("showMasterSp")));
            for part in [context.master.filter(|_| master_visible), context.layout]
                .into_iter()
                .flatten()
            {
                if let Some(tree) = shape_tree(part) {
                    self.read_shapes(
                        tree,
                        part,
                        Transform::IDENTITY,
                        context,
                        slide,
                        warnings,
                        media,
                        exact,
                    )?;
                }
            }
        }
        self.read_shapes(
            tree,
            context.slide,
            Transform::IDENTITY,
            context,
            slide,
            warnings,
            media,
            exact,
        )?;

        if let Some(timing) = context.slide.root.child("p:timing") {
            let mut nodes = vec![timing];
            while let Some(node) = nodes.pop() {
                nodes.extend(node.children.iter().rev());
                match node.name.as_str() {
                    "p:anim" | "p:animClr" | "p:animEffect" | "p:animMotion" | "p:animRot"
                    | "p:animScale" | "p:set" | "p:cmd" => {
                        warnings.slide.insert("Animations were omitted.");
                    }
                    "p:sndTgt" => {
                        self.playback(
                            slide,
                            context.slide,
                            [node.attr("r:embed")],
                            MediaKind::Audio,
                            warnings,
                            media,
                            context.size,
                        )?;
                    }
                    _ => {}
                }
            }
        }
        if context.slide.root.child("p:transition").is_some()
            || context
                .slide
                .root
                .children("mc:AlternateContent")
                .any(|n| n.find("p:transition").is_some())
        {
            warnings
                .slide
                .insert("The PowerPoint slide transition was omitted.");
        }
        if let Some(path) = related_path(&context.slide.rels, "notesSlide")? {
            let notes = self.package.xml(path)?;
            ensure!(notes.is("p:notes"), "Invalid PowerPoint speaker notes");
            if let Some(tree) = notes.child("p:cSld").and_then(|n| n.child("p:spTree")) {
                slide.notes = tree
                    .children("p:sp")
                    .filter(|shape| {
                        placeholder(shape).and_then(|ph| ph.attr("type")) == Some("body")
                    })
                    .filter_map(|shape| shape.child("p:txBody"))
                    .map(notes_text)
                    .collect::<Vec<_>>()
                    .join("\n");
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn read_shapes(
        &mut self,
        tree: &Node,
        part: &Part,
        transform: Transform,
        context: &SlideContext<'_>,
        slide: &mut Slide,
        warnings: &mut Warnings,
        media: &mut SlideMedia,
        exact: &mut Vec<ExactObject>,
    ) -> Result<()> {
        for shape in &tree.children {
            self.shapes_left = self
                .shapes_left
                .checked_sub(1)
                .context("Too many drawing objects in the PowerPoint file")?;
            let metadata = nonvisual(shape);
            let name = metadata.and_then(|n| n.attr("name")).unwrap_or("");
            if metadata.is_some_and(|n| enabled(n.attr("hidden"))) {
                continue;
            }
            let on_slide = std::ptr::eq(part, context.slide);
            if !on_slide && placeholder(shape).is_some() {
                continue;
            }
            match shape.name.as_str() {
                "p:grpSp" => {
                    let group = shape
                        .child("p:grpSpPr")
                        .and_then(|props| props.child("a:xfrm"));
                    let local = group
                        .and_then(Transform::group)
                        .unwrap_or(Transform::IDENTITY);
                    self.read_shapes(
                        shape,
                        part,
                        transform.then(local),
                        context,
                        slide,
                        warnings,
                        media,
                        exact,
                    )?;
                }
                "p:graphicFrame" => {
                    let uri = shape
                        .child("a:graphic")
                        .and_then(|n| n.child("a:graphicData"))
                        .and_then(|n| n.attr("uri"));
                    let kind = match uri {
                        Some(
                            "http://schemas.openxmlformats.org/drawingml/2006/chart"
                            | "http://purl.oclc.org/ooxml/drawingml/chart"
                            | "http://schemas.microsoft.com/office/drawing/2014/chartex",
                        ) => Some(ExactObjectKind::Chart),
                        Some(
                            "http://schemas.openxmlformats.org/drawingml/2006/diagram"
                            | "http://purl.oclc.org/ooxml/drawingml/diagram",
                        ) => Some(ExactObjectKind::SmartArt),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        let (warning, missing) = match kind {
                            ExactObjectKind::Chart => (
                                "This slide contains a PowerPoint chart.",
                                "A chart has no usable bounds for Exact look cropping.",
                            ),
                            ExactObjectKind::SmartArt => (
                                "This slide contains PowerPoint SmartArt.",
                                "A SmartArt object has no usable bounds for Exact look cropping.",
                            ),
                        };
                        warnings.exact.insert(warning);
                        let inherited = inherited_shapes(shape, context, on_slide);
                        if let Some(bounds) = find_frame(&inherited, transform, context.units) {
                            exact.push(ExactObject {
                                kind,
                                slide_index: context.slide_index,
                                source_slide_index: context.source_slide_index,
                                box_index: slide.boxes.len(),
                                bounds,
                            });
                        } else {
                            warnings.slide.insert(missing);
                        }
                    } else {
                        warnings.slide.insert("A table, embedded object or other PowerPoint graphic could not be imported.");
                    }
                }
                "p:sp" | "p:pic" => {
                    let inherited = inherited_shapes(shape, context, on_slide);
                    let frame = find_frame(&inherited, transform, context.units);
                    if let Some(nv) = application_properties(shape) {
                        let markers = [
                            ("a:videoFile", MediaKind::Video),
                            ("a:audioFile", MediaKind::Audio),
                            ("a:wavAudioFile", MediaKind::Audio),
                            ("a:quickTimeFile", MediaKind::Video),
                        ]
                        .into_iter()
                        .find_map(|(name, kind)| Some((nv.child(name)?, kind)));
                        let modern = nv.find("p14:media");
                        let embed =
                            modern.and_then(|n| n.attr("r:embed").or_else(|| n.attr("r:link")));
                        let inferred_kind = embed
                            .and_then(|id| part.rels.get(id))
                            .and_then(|rel| rel.part.as_deref())
                            .and_then(|path| {
                                PathBuf::from(path)
                                    .extension()?
                                    .to_str()
                                    .map(str::to_ascii_lowercase)
                            })
                            .map(|ext| match MediaKind::of_ext(&ext) {
                                Some(MediaKind::Audio) => MediaKind::Audio,
                                _ => MediaKind::Video,
                            });
                        let kind = markers
                            .map(|(_, kind)| kind)
                            .or(inferred_kind)
                            .or(modern.map(|_| MediaKind::Video));
                        if let Some(kind) = kind {
                            let legacy = markers
                                .and_then(|(n, _)| n.attr("r:embed").or_else(|| n.attr("r:link")));
                            if self.playback(
                                slide,
                                part,
                                [embed, legacy],
                                kind,
                                warnings,
                                media,
                                context.size,
                            )?
                                && kind == MediaKind::Video
                            {
                                if frame.is_none_or(|r| !fills_slide(r, context)) {
                                    warnings.media.insert("A video uses Church Show's slide media layer in place of its PowerPoint position.");
                                }
                                continue;
                            }
                        }
                    }
                    let text = shape.child("p:txBody");
                    let has_text = text.is_some_and(|text| {
                        text.children("a:p").any(|p| {
                            p.children
                                .iter()
                                .any(|n| n.child("a:t").is_some_and(|t| !t.text.is_empty()))
                        })
                    });
                    let props = shape.child("p:spPr");
                    let fill = if let Some(fill) = shape
                        .child("p:blipFill")
                        .or_else(|| props.and_then(shape_fill))
                    {
                        self.fill(fill, None, part, context, warnings)?
                    } else if let Some(reference) =
                        shape.child("p:style").and_then(|s| s.child("a:fillRef"))
                    {
                        let index = reference.number("idx").unwrap_or(0);
                        if let Some((theme, fill)) =
                            context.theme_part.zip(context.theme.style_fill(index))
                        {
                            self.fill(fill, reference.children.first(), theme, context, warnings)?
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    let line = props
                        .and_then(|p| p.child("a:ln"))
                        .is_some_and(|l| l.child("a:noFill").is_none());
                    let line_ref = shape
                        .child("p:style")
                        .and_then(|s| s.child("a:lnRef"))
                        .and_then(|n| n.number("idx"));
                    let custom = props.is_some_and(|p| {
                        p.child("a:custGeom").is_some()
                            || p.child("a:prstGeom")
                                .and_then(|g| g.attr("prst"))
                                .is_some_and(|g| g != "rect")
                    });
                    if (line || line_ref.is_some_and(|i| i > 0))
                        && !props.is_some_and(|p|
                    {
                        p.child("a:ln")
                            .is_some_and(|l| l.child("a:noFill").is_some())
                    })
                {
                    warnings
                        .slide
                        .insert("A shape outline could not be imported.");
                }
                if custom {
                    warnings
                        .slide
                        .insert("A non-rectangular shape was approximated.");
                }
                if !has_text && fill.is_none() {
                    continue;
                }
                if !transform.is_upright()
                    || inherited
                        .iter()
                        .rev()
                        .flatten()
                        .find_map(|s| shape_transform(s))
                        .is_some_and(is_turned)
                {
                    warnings.slide.insert("A rotated or flipped drawing object was approximated by its bounding box.");
                }
                let Some(frame) = frame else {
                    warnings
                        .slide
                        .insert("A drawing object has no usable position or size.");
                    continue;
                };
                let mut box_ = TBox::new(
                    name,
                    frame.x,
                    frame.y,
                    frame.w,
                    frame.h,
                    Style::default(),
                    "left",
                );
                box_.fill = fill;
                if let Some(text) = text.filter(|_| has_text) {
                    let role = inherited
                        .iter()
                        .rev()
                        .flatten()
                        .filter_map(|s| placeholder(s))
                        .find_map(|ph| ph.attr("type"));
                    let style_name = match role {
                        Some("title" | "ctrTitle") => "p:titleStyle",
                        _ if placeholder(shape).is_some() => "p:bodyStyle",
                        _ => "p:otherStyle",
                    };
                    let master_style = context
                        .master
                        .and_then(|p| p.root.child("p:txStyles")?.child(style_name));
                    TextContext {
                        theme: &context.theme,
                        presentation_style: context.presentation_style,
                        master_style,
                        shapes: &inherited,
                        units: context.units,
                        group_scale: transform.min_scale(),
                    }
                        .populate(&mut box_, text, &mut warnings.slide);
                    }
                    slide.boxes.push(box_);
                }
                "mc:AlternateContent" => {
                    let choices = shape.children("mc:Choice");
                    let supported_choice = choices
                        .filter(|choice| {
                            choice.find("p:graphicFrame").is_some_and(|frame| {
                                frame
                                    .find("a:graphicData")
                                    .and_then(|data| data.attr("uri"))
                                    .is_some_and(|uri| {
                                        uri.ends_with("/chart")
                                            || uri.ends_with("/chartex")
                                            || uri.ends_with("/diagram")
                                    })
                            })
                        })
                        .next();
                    if let Some(branch) = supported_choice.or_else(|| shape.child("mc:Fallback")) {
                        self.read_shapes(
                            branch, part, transform, context, slide, warnings, media, exact,
                        )?;
                    } else {
                        warnings
                            .slide
                            .insert("A PowerPoint drawing extension could not be imported.");
                    }
                }
                "p:nvGrpSpPr" | "p:grpSpPr" | "p:extLst" => {}
                "p:cxnSp" => {
                    warnings
                        .slide
                        .insert("A line or connector could not be imported.");
                }
                _ => {
                    warnings
                        .slide
                        .insert("A PowerPoint drawing object could not be imported.");
                }
            }
        }
        Ok(())
    }
}

fn shape_tree(part: &Part) -> Option<&Node> {
    part.root.child("p:cSld")?.child("p:spTree")
}

fn nonvisual(shape: &Node) -> Option<&Node> {
    shape.children.iter().find_map(|node| node.child("p:cNvPr"))
}

fn application_properties(shape: &Node) -> Option<&Node> {
    shape.children.iter().find_map(|node| node.child("p:nvPr"))
}

fn placeholder(shape: &Node) -> Option<&Node> {
    application_properties(shape)?.child("p:ph")
}

fn inherited_shapes<'a>(
    shape: &'a Node,
    context: &SlideContext<'a>,
    on_slide: bool,
) -> [Option<&'a Node>; 3] {
    let Some(ph) = placeholder(shape).filter(|_| on_slide) else {
        return [None, None, Some(shape)];
    };
    let index = ph.number("idx").unwrap_or(0);
    let layout = context.layout.and_then(shape_tree).and_then(|tree| {
        tree.children
            .iter()
            .find(|shape| placeholder(shape).is_some_and(|p| p.number("idx").unwrap_or(0) == index))
    });
    let role = layout
        .and_then(placeholder)
        .and_then(|p| p.attr("type"))
        .or_else(|| ph.attr("type"))
        .unwrap_or("obj");
    let master_role = match role {
        "title" | "ctrTitle" => "title",
        "dt" | "hdr" | "ftr" | "sldNum" => role,
        _ => "body",
    };
    let master = context.master.and_then(shape_tree).and_then(|tree| {
        tree.children
            .iter()
            .find(|shape| placeholder(shape).is_some_and(|p| p.attr("type") == Some(master_role)))
    });
    [master, layout, Some(shape)]
}

fn shape_fill(props: &Node) -> Option<&Node> {
    props.children.iter().find(|n| {
        matches!(
            n.name.as_str(),
            "a:solidFill" | "a:noFill" | "a:blipFill" | "a:gradFill" | "a:pattFill" | "a:grpFill"
        )
    })
}

fn shape_transform(shape: &Node) -> Option<&Node> {
    shape
        .child("p:xfrm")
        .or_else(|| shape.child("p:spPr")?.child("a:xfrm"))
}

fn is_turned(node: &Node) -> bool {
    node.number("rot").unwrap_or(0).rem_euclid(21_600_000) != 0
        || enabled(node.attr("flipH"))
        || enabled(node.attr("flipV"))
}

fn find_frame(shapes: &[Option<&Node>], parent: Transform, units: f64) -> Option<Rect> {
    let xfrm = shapes
        .iter()
        .rev()
        .flatten()
        .filter_map(|shape| shape_transform(shape));
    let (offset, extent) = (
        xfrm.clone().find_map(|n| pair(n, "a:off", "x", "y")),
        xfrm.clone().find_map(|n| pair(n, "a:ext", "cx", "cy")),
    );
    let (x, y) = offset.unwrap_or((0.0, 0.0));
    let (w, h) = extent?;
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let center = Transform::translate(x + w / 2.0, y + h / 2.0);
    let rotation = xfrm
        .into_iter()
        .next()
        .map_or(Transform::IDENTITY, Transform::rotation);
    let matrix = parent.then(center).then(rotation);
    let points = [
        (-w / 2.0, -h / 2.0),
        (w / 2.0, -h / 2.0),
        (w / 2.0, h / 2.0),
        (-w / 2.0, h / 2.0),
    ]
    .map(|(x, y)| matrix.point(x, y));
    let x0 = points.iter().map(|p| p.0).fold(f64::INFINITY, f64::min) * units;
    let x1 = points.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max) * units;
    let y0 = points.iter().map(|p| p.1).fold(f64::INFINITY, f64::min) * units;
    let y1 = points.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max) * units;
    if x1 <= x0
        || y1 <= y0
        || [x0, x1, y0, y1]
            .into_iter()
            .any(|v| !v.is_finite() || v.abs() > 1_000_000.0)
    {
        return None;
    }
    Some(Rect {
        x: x0 as f32,
        y: y0 as f32,
        w: (x1 - x0) as f32,
        h: (y1 - y0) as f32,
    })
}

fn pair(node: &Node, child: &str, x: &str, y: &str) -> Option<(f64, f64)> {
    let node = node.child(child)?;
    Some((node.number(x)? as f64, node.number(y)? as f64))
}

fn fills_slide(bounds: Rect, context: &SlideContext<'_>) -> bool {
    bounds.x.abs() < 1.0
        && bounds.y.abs() < 1.0
        && (bounds.w - context.size.w).abs() < 1.0
        && (bounds.h - context.size.h).abs() < 1.0
}

#[derive(Clone, Copy)]
struct Transform {
    xx: f64,
    xy: f64,
    yx: f64,
    yy: f64,
    tx: f64,
    ty: f64,
}

impl Transform {
    const IDENTITY: Self = Self {
        xx: 1.0,
        xy: 0.0,
        yx: 0.0,
        yy: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    fn point(self, x: f64, y: f64) -> (f64, f64) {
        (
            self.xx * x + self.xy * y + self.tx,
            self.yx * x + self.yy * y + self.ty,
        )
    }

    fn then(self, child: Self) -> Self {
        let (tx, ty) = self.point(child.tx, child.ty);
        Self {
            xx: self.xx * child.xx + self.xy * child.yx,
            xy: self.xx * child.xy + self.xy * child.yy,
            yx: self.yx * child.xx + self.yy * child.yx,
            yy: self.yx * child.xy + self.yy * child.yy,
            tx,
            ty,
        }
    }

    fn translate(tx: f64, ty: f64) -> Self {
        Self {
            tx,
            ty,
            ..Self::IDENTITY
        }
    }

    fn rotation(node: &Node) -> Self {
        let degrees = node.number("rot").unwrap_or(0).rem_euclid(21_600_000) as f64 / 60_000.0;
        let (sin, cos) = degrees.to_radians().sin_cos();
        let h = if enabled(node.attr("flipH")) {
            -1.0
        } else {
            1.0
        };
        let v = if enabled(node.attr("flipV")) {
            -1.0
        } else {
            1.0
        };
        Self {
            xx: cos * h,
            xy: -sin * v,
            yx: sin * h,
            yy: cos * v,
            ..Self::IDENTITY
        }
    }

    fn group(node: &Node) -> Option<Self> {
        let (x, y) = pair(node, "a:off", "x", "y")?;
        let (w, h) = pair(node, "a:ext", "cx", "cy")?;
        let (cx, cy) = pair(node, "a:chOff", "x", "y")?;
        let (cw, ch) = pair(node, "a:chExt", "cx", "cy")?;
        if w <= 0.0 || h <= 0.0 || cw <= 0.0 || ch <= 0.0 {
            return None;
        }
        let scale = Self {
            xx: w / cw,
            yy: h / ch,
            ..Self::IDENTITY
        };
        Some(
            Self::translate(x + w / 2.0, y + h / 2.0)
                .then(Self::rotation(node))
                .then(scale)
                .then(Self::translate(-cx - cw / 2.0, -cy - ch / 2.0)),
        )
    }

    fn min_scale(self) -> f64 {
        self.xx.hypot(self.yx).min(self.xy.hypot(self.yy))
    }

    fn is_upright(self) -> bool {
        self.xy.abs() < 1e-9 && self.yx.abs() < 1e-9 && self.xx > 0.0 && self.yy > 0.0
    }
}
