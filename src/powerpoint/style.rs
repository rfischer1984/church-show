use super::package::Node;
use crate::doc::{Para, Run, Style, TBox};

pub(super) struct Theme<'a> {
    pub root: Option<&'a Node>,
    pub color_map: Option<&'a Node>,
}

impl Theme<'_> {
    fn element(&self, name: &str) -> Option<&Node> {
        self.root?.child("a:themeElements")?.child(name)
    }

    pub fn style_fill(&self, index: i64) -> Option<&Node> {
        let (list, base) = if index >= 1001 {
            ("a:bgFillStyleLst", 1001)
        } else {
            ("a:fillStyleLst", 1)
        };
        self.element("a:fmtScheme")?
            .child(list)?
            .children
            .get(usize::try_from(index.checked_sub(base)?).ok()?)
    }

    fn font(&self, face: &str) -> String {
        let (group, script) = match face {
            "+mj-lt" => ("a:majorFont", "a:latin"),
            "+mn-lt" => ("a:minorFont", "a:latin"),
            "+mj-ea" => ("a:majorFont", "a:ea"),
            "+mn-ea" => ("a:minorFont", "a:ea"),
            "+mj-cs" => ("a:majorFont", "a:cs"),
            "+mn-cs" => ("a:minorFont", "a:cs"),
            _ => return face.to_owned(),
        };
        self.element("a:fontScheme")
            .and_then(|fonts| fonts.child(group))
            .and_then(|family| {
                family
                    .child(script)
                    .filter(|n| n.attr("typeface") != Some(""))
                    .or_else(|| family.child("a:latin"))
            })
            .and_then(|family| family.attr("typeface"))
            .filter(|face| !face.is_empty() && face.len() <= 256)
            .unwrap_or("Arial")
            .to_owned()
    }

    pub fn fill_color(&self, container: &Node, placeholder: Option<&Node>) -> Option<String> {
        let node = container.children.first()?;
        let placeholder = placeholder.and_then(|n| self.color_with_placeholder(n, None));
        self.color_with_placeholder(node, placeholder)
            .map(color_hex)
    }

    fn color_with_placeholder(
        &self,
        node: &Node,
        placeholder: Option<[f32; 4]>,
    ) -> Option<[f32; 4]> {
        let val = node.attr("val").unwrap_or("");
        let mut color = match node.name.as_str() {
            "a:srgbClr" => rgb(val)?,
            "a:sysClr" => rgb(node.attr("lastClr").unwrap_or(match val {
                "windowText" => "000000",
                "window" => "ffffff",
                _ => return None,
            }))?,
            "a:scrgbClr" => {
                let srgb = |name| {
                    let v = fraction(node.number(name).unwrap_or(0)).clamp(0.0, 1.0);
                    if v <= 0.0031308 {
                        12.92 * v
                    } else {
                        1.055 * v.powf(1.0 / 2.4) - 0.055
                    }
                };
                [srgb("r"), srgb("g"), srgb("b"), 1.0]
            }
            "a:hslClr" => from_hsl(
                node.number("hue")? as f32 / 21_600_000.0,
                fraction(node.number("sat")?),
                fraction(node.number("lum")?),
                1.0,
            ),
            "a:prstClr" => rgb(preset_color(val)?)?,
            "a:schemeClr" if val == "phClr" => placeholder?,
            "a:schemeClr" => {
                let slot = self
                    .color_map
                    .and_then(|map| map.attr(val))
                    .unwrap_or(match val {
                        "bg1" => "lt1",
                        "bg2" => "lt2",
                        "tx1" => "dk1",
                        "tx2" => "dk2",
                        _ => val,
                    });
                let name = format!("a:{slot}");
                match self
                    .element("a:clrScheme")
                    .and_then(|colors| colors.child(&name))
                    .and_then(|slot| slot.children.first())
                {
                    Some(node) if !node.is("a:schemeClr") => {
                        self.color_with_placeholder(node, None)?
                    }
                    _ => rgb(match slot {
                        "dk1" => "000000",
                        "dk2" => "1f497d",
                        "lt1" => "ffffff",
                        "lt2" => "eeeCE1",
                        "accent1" => "4f81bd",
                        "accent2" => "c0504d",
                        "accent3" => "9bbb59",
                        "accent4" => "8064a2",
                        "accent5" => "4bacc6",
                        "accent6" => "f79646",
                        "hlink" => "0000ff",
                        "folHlink" => "800080",
                        _ => return None,
                    })?,
                }
            }
            _ => return None,
        };
        for transform in &node.children {
            let Some(v) = transform.number("val").map(fraction) else {
                continue;
            };
            match transform.name.as_str() {
                "a:alpha" => color[3] = v,
                "a:alphaMod" => color[3] *= v,
                "a:alphaOff" => color[3] += v,
                "a:shade" => color[..3].iter_mut().for_each(|c| *c *= v),
                "a:tint" => color[..3]
                    .iter_mut()
                    .for_each(|c| *c = 1.0 - (1.0 - *c) * v),
                "a:lum" | "a:lumMod" | "a:lumOff" | "a:sat" | "a:satMod" | "a:satOff" => {
                    let (hue, mut sat, mut lum) = to_hsl(color);
                    match transform.name.as_str() {
                        "a:lum" => lum = v,
                        "a:lumMod" => lum *= v,
                        "a:lumOff" => lum += v,
                        "a:sat" => sat = v,
                        "a:satMod" => sat *= v,
                        _ => sat += v,
                    }
                    color = from_hsl(hue, sat, lum, color[3]);
                }
                _ => {}
            }
            color = color.map(|c| c.clamp(0.0, 1.0));
        }
        Some(color)
    }
}

fn fraction(value: i64) -> f32 {
    value as f32 / 100_000.0
}

fn rgb(value: &str) -> Option<[f32; 4]> {
    if value.len() != 6 {
        return None;
    }
    let value = u32::from_str_radix(value, 16).ok()?;
    let [r, g, b] = [16, 8, 0].map(|shift| ((value >> shift) & 255) as f32 / 255.0);
    Some([r, g, b, 1.0])
}

fn color_hex(color: [f32; 4]) -> String {
    let [r, g, b, a] = color.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

fn to_hsl([r, g, b, _]: [f32; 4]) -> (f32, f32, f32) {
    let min = r.min(g).min(b);
    let max = r.max(g).max(b);
    let lum = (min + max) / 2.0;
    let delta = max - min;
    if delta == 0.0 {
        return (0.0, 0.0, lum);
    }
    let hue = if max == r {
        (g - b) / delta
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    (
        hue / 6.0,
        delta / (1.0 - (2.0 * lum - 1.0).abs()).max(f32::EPSILON),
        lum,
    )
}

fn from_hsl(hue: f32, sat: f32, lum: f32, alpha: f32) -> [f32; 4] {
    let lum = lum.clamp(0.0, 1.0);
    let a = sat.clamp(0.0, 1.0) * lum.min(1.0 - lum);
    let channel = |n: f32| {
        let k = (n + hue * 12.0_f32).rem_euclid(12.0_f32);
        lum - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    [channel(0.0_f32), channel(8.0_f32), channel(4.0_f32), alpha]
}

fn preset_color(name: &str) -> Option<&'static str> {
    Some(match name {
        "black" => "000000",
        "white" => "ffffff",
        "red" => "ff0000",
        "green" => "008000",
        "blue" => "0000ff",
        "yellow" => "ffff00",
        "orange" => "ffa500",
        "purple" => "800080",
        "gray" | "grey" => "808080",
        "ltGray" | "ltGrey" => "d3d3d3",
        "dkGray" | "dkGrey" => "a9a9a9",
        "cyan" | "aqua" => "00ffff",
        "magenta" | "fuchsia" => "ff00ff",
        "lime" => "00ff00",
        "navy" => "000080",
        "teal" => "008080",
        "silver" => "c0c0c0",
        "maroon" => "800000",
        "olive" => "808000",
        _ => return None,
    })
}

pub(super) struct TextContext<'a> {
    pub theme: &'a Theme<'a>,
    pub presentation_style: Option<&'a Node>,
    pub master_style: Option<&'a Node>,
    /// Existing placeholders in inheritance order, followed by the slide shape.
    pub shapes: &'a [Option<&'a Node>],
    pub units: f64,
    pub group_scale: f64,
}

const LEVELS: [&str; 9] = [
    "a:lvl1pPr",
    "a:lvl2pPr",
    "a:lvl3pPr",
    "a:lvl4pPr",
    "a:lvl5pPr",
    "a:lvl6pPr",
    "a:lvl7pPr",
    "a:lvl8pPr",
    "a:lvl9pPr",
];

impl TextContext<'_> {
    fn style(&self) -> Style {
        Style {
            font: self.theme.font("+mn-lt"),
            size: self.points(18.0),
            color: "#000000".into(),
            ..Style::default()
        }
    }

    fn points(&self, points: f64) -> f32 {
        (points * 12_700.0 * self.units * self.group_scale).clamp(0.1, 20_000.0) as f32
    }

    fn apply_run(&self, style: &mut Style, props: &Node) {
        if let Some(value) = props.number("sz").filter(|n| (1..=400_000).contains(n)) {
            style.size = self.points(value as f64 / 100.0);
        }
        if let Some(face) = props
            .child("a:latin")
            .and_then(|font| font.attr("typeface"))
            .filter(|face| !face.is_empty() && face.len() <= 256)
        {
            style.font = self.theme.font(face);
        }
        if let Some(color) = props
            .child("a:solidFill")
            .and_then(|fill| self.theme.fill_color(fill, None))
        {
            style.color = color;
        }
        if let Some(value) = props.attr("b") {
            style.bold = matches!(value, "1" | "true");
        }
        if let Some(value) = props.attr("i") {
            style.italic = matches!(value, "1" | "true");
        }
        if let Some(value) = props.number("baseline") {
            style.script = match value.cmp(&0) {
                std::cmp::Ordering::Greater => "super",
                std::cmp::Ordering::Less => "sub",
                std::cmp::Ordering::Equal => "normal",
            }
            .into();
        }
    }

    fn apply_para(&self, style: &mut Style, align: &mut &'static str, props: &Node) {
        if let Some(value) = props.attr("algn") {
            *align = match value {
                "ctr" => "center",
                "r" => "right",
                "just" | "justLow" | "dist" | "thaiDist" => "justify",
                _ => "left",
            };
        }
        if let Some(defaults) = props.child("a:defRPr") {
            self.apply_run(style, defaults);
        }
    }

    pub fn populate(
        &self,
        box_: &mut TBox,
        text: &Node,
        warnings: &mut std::collections::BTreeSet<&'static str>,
    ) {
        let body = |key| {
            self.shapes
                .iter()
                .rev()
                .flatten()
                .filter_map(|shape| shape.child("p:txBody")?.child("a:bodyPr"))
                .find_map(|body| body.attr(key))
        };
        if body("vert").is_some_and(|v| v != "horz")
            || body("numCol")
                .and_then(|n| n.parse::<u32>().ok())
                .is_some_and(|n| n > 1)
        {
            warnings.insert("Vertical or multi-column text was approximated.");
        }
        box_.valign = match body("anchor") {
            Some("ctr") => "middle",
            Some("b") => "bottom",
            _ => "top",
        }
        .into();
        box_.margins = [
            ("lIns", 91_440),
            ("tIns", 45_720),
            ("rIns", 91_440),
            ("bIns", 45_720),
        ]
        .map(|(key, default)| {
            (body(key)
                .and_then(|v| v.parse::<i32>().ok())
                .unwrap_or(default) as f64
                * self.units
                * self.group_scale)
                .clamp(0.0, 20_000.0) as f32
        });
        let autofit = self
            .shapes
            .iter()
            .rev()
            .flatten()
            .filter_map(|shape| shape.child("p:txBody")?.child("a:bodyPr"))
            .find_map(|body| {
                body.children.iter().find(|n| {
                    matches!(
                        n.name.as_str(),
                        "a:noAutofit" | "a:normAutofit" | "a:spAutoFit"
                    )
                })
            });
        if autofit.is_some_and(|n| n.is("a:normAutofit")) {
            box_.fit = "shrink".into();
        }
        let font_scale = autofit
            .and_then(|n| n.number("fontScale"))
            .map_or(1.0, fraction)
            .clamp(0.01, 1.0);
        for paragraph in text.children("a:p") {
            let props = paragraph.child("a:pPr");
            let level = props.and_then(|p| p.number("lvl")).unwrap_or(0).clamp(0, 8) as usize;
            let mut style = self.style();
            let mut align = "left";
            for node in [self.presentation_style, self.master_style]
                .into_iter()
                .flatten()
            {
                self.apply_list(node, level, &mut style, &mut align);
            }
            for shape in self.shapes.iter().flatten() {
                if let Some(font_ref) = shape.child("p:style").and_then(|s| s.child("a:fontRef")) {
                    match font_ref.attr("idx") {
                        Some("major") => style.font = self.theme.font("+mj-lt"),
                        Some("minor") => style.font = self.theme.font("+mn-lt"),
                        _ => {}
                    }
                    if let Some(color) = self.theme.fill_color(font_ref, None) {
                        style.color = color;
                    }
                }
                if let Some(shape_text) = shape.child("p:txBody") {
                    if let Some(list) = shape_text.child("a:lstStyle") {
                        self.apply_list(list, level, &mut style, &mut align);
                    }
                    if !std::ptr::eq(shape_text, text) {
                        let matching = shape_text
                            .children("a:p")
                            .filter_map(|p| p.child("a:pPr"))
                            .find(|p| p.number("lvl").unwrap_or(0) == level as i64);
                        if let Some(props) = matching {
                            self.apply_para(&mut style, &mut align, props);
                        }
                    }
                }
            }
            if let Some(props) = props {
                self.apply_para(&mut style, &mut align, props);
            }
            let mut line = Para {
                align: align.into(),
                runs: Vec::new(),
            };
            let mut empty_style = style.clone();
            if let Some(end) = paragraph.child("a:endParaRPr") {
                self.apply_run(&mut empty_style, end);
            }
            empty_style.size *= font_scale;
            if box_.paragraphs.is_empty() {
                box_.style = empty_style.clone();
                box_.align = align.into();
            }
            for child in &paragraph.children {
                if child.is("a:br") {
                    box_.paragraphs.push(std::mem::replace(
                        &mut line,
                        Para {
                            align: align.into(),
                            runs: Vec::new(),
                        },
                    ));
                } else if let Some(text) = run_text(child).filter(|s| !s.is_empty()) {
                    let mut style = style.clone();
                    if let Some(props) = child.child("a:rPr") {
                        self.apply_run(&mut style, props);
                    }
                    style.size *= font_scale;
                    line.runs.push(Run {
                        text: text.to_owned(),
                        style,
                    });
                }
            }
            box_.paragraphs.push(line);
        }
        if let Some(run) = box_.paragraphs.iter().flat_map(|p| &p.runs).next() {
            box_.style = run.style.clone();
        }
    }

    fn apply_list(&self, list: &Node, level: usize, style: &mut Style, align: &mut &'static str) {
        for name in ["a:defPPr", LEVELS[level]] {
            if let Some(props) = list.child(name) {
                self.apply_para(style, align, props);
            }
        }
    }
}

fn run_text(node: &Node) -> Option<&str> {
    if matches!(node.name.as_str(), "a:r" | "a:fld") {
        Some(&node.child("a:t")?.text)
    } else {
        None
    }
}

pub(super) fn notes_text(text: &Node) -> String {
    let mut lines = Vec::new();
    for para in text.children("a:p") {
        let mut line = String::new();
        for node in &para.children {
            if node.is("a:br") {
                line.push('\n');
            }
            if let Some(text) = run_text(node) {
                line.push_str(text);
            }
        }
        lines.push(line);
    }
    lines.join("\n")
}
