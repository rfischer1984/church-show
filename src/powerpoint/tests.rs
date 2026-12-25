use super::{ExactObjectKind, editable, without_shape_text};
use crate::doc::{Fill, new_id};
use crate::scene::Rect;
use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};
use zip::{ZipWriter, write::SimpleFileOptions};

const NS: &str = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
    xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
    xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"
    xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main""#;
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const FRAME: &str = r#"<a:off x="914400" y="457200"/><a:ext cx="1828800" cy="914400"/>"#;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("church-show-pptx-{}.pptx", new_id())))
    }

    fn archive(&self, entries: &[(&str, &[u8])]) {
        let mut zip = ZipWriter::new(File::create(&self.0).unwrap());
        for (name, bytes) in entries {
            zip.start_file(
                *name,
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
    }

    fn deck(&self, slides: &[(&str, String)], extra: &[(&str, &[u8])]) {
        let root = rels(&[("main", "officeDocument", "show/main.xml")]);
        let mut slide_ids = String::new();
        let mut targets = Vec::new();
        for (i, (target, _)) in slides.iter().enumerate() {
            slide_ids.push_str(&format!(r#"<p:sldId id="{}" r:id="s{i}"/>"#, 256 + i));
            targets.push((format!("s{i}"), *target));
        }
        let links: Vec<_> = targets
            .iter()
            .map(|(id, target)| (id.as_str(), "slide", *target))
            .collect();
        let relations = rels(&links);
        let pres = format!(
            r#"<p:presentation {NS}><p:sldIdLst>{slide_ids}</p:sldIdLst>
            <p:sldSz cx="9144000" cy="5143500"/>
            <p:defaultTextStyle><a:lvl1pPr algn="r"><a:defRPr sz="2400"><a:latin typeface="Arial"/></a:defRPr></a:lvl1pPr></p:defaultTextStyle>
            </p:presentation>"#
        );
        let mut entries: Vec<(&str, &[u8])> = vec![
            ("_rels/.rels", root.as_bytes()),
            ("show/main.xml", pres.as_bytes()),
            ("show/_rels/main.xml.rels", relations.as_bytes()),
        ];
        let names: Vec<_> = slides
            .iter()
            .map(|(target, _)| format!("show/{target}"))
            .collect();
        entries.extend(
            names
                .iter()
                .zip(slides)
                .map(|(name, (_, xml))| (name.as_str(), xml.as_bytes())),
        );
        entries.extend_from_slice(extra);
        self.archive(&entries);
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn rels(items: &[(&str, &str, &str)]) -> String {
    let mut xml =
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
            .to_owned();
    for (id, kind, target) in items {
        xml.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{OFFICE}/{kind}" Target="{target}"/>"#
        ));
    }
    xml.push_str("</Relationships>");
    xml
}

fn slide(attrs: &str, background: &str, shapes: &str, after: &str) -> String {
    format!(
        r#"<p:sld {NS} {attrs}><p:cSld>{background}<p:spTree>{shapes}</p:spTree></p:cSld>{after}</p:sld>"#
    )
}

fn text(frame: &str, name: &str, paragraphs: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm>{frame}</a:xfrm></p:spPr><p:txBody><a:bodyPr anchor="ctr" lIns="0"/>
        {paragraphs}</p:txBody></p:sp>"#
    )
}

fn picture(application: &str, id: &str) -> String {
    format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="3" name="Picture"/><p:cNvPicPr/>
        <p:nvPr>{application}</p:nvPr></p:nvPicPr><p:blipFill><a:blip r:embed="{id}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill>
        <p:spPr><a:xfrm>{FRAME}</a:xfrm></p:spPr></p:pic>"#
    )
}

fn graphic(kind: &str, frame: &str) -> String {
    format!(
        r#"<p:graphicFrame>{frame}<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/{kind}"/></a:graphic></p:graphicFrame>"#
    )
}

#[test]
fn preserves_editable_runs_notes_backgrounds_and_pictures_in_source_order() {
    let file = Fixture::new();
    let rich = text(
        FRAME,
        "Opening &amp; welcome",
        r#"
      <a:p><a:pPr algn="ctr"><a:defRPr b="1"/></a:pPr>
      <a:r><a:rPr sz="3600" i="true"><a:latin typeface="Georgia"/><a:solidFill><a:srgbClr val="112233"/></a:solidFill></a:rPr><a:t>  A &amp; &#x1f44b;</a:t></a:r>
      <a:r><a:rPr b="0"/><a:t> B </a:t></a:r><a:br/><a:fld><a:t>field</a:t></a:fld></a:p>
      <a:p><a:r><a:t>Last</a:t></a:r></a:p>"#,
    );
    let first = slide(
        "",
        r#"<p:bg><p:bgPr><a:solidFill><a:srgbClr val="AABBCC"/></a:solidFill></p:bgPr></p:bg>"#,
        &format!("{rich}{}", picture("", "image")),
        "",
    );
    let hidden = slide(r#"show="false""#, "", "", "");
    let last = slide(
        "",
        r#"<p:bg><p:bgPr><a:blipFill><a:blip r:embed="image"/></a:blipFill></p:bgPr></p:bg>"#,
        "",
        "",
    );
    let first_links = rels(&[
        ("image", "image", "../media/My%20Image.PNG"),
        ("notes", "notesSlide", "../notes.xml"),
    ]);
    let last_links = rels(&[("image", "image", "/show/media/My%20Image.PNG")]);
    let notes = format!(
        r#"<p:notes {NS}><p:cSld><p:spTree>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="sldNum"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>99</a:t></a:r></a:p></p:txBody></p:sp>
        <p:sp><p:nvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:txBody>
        <a:p><a:r><a:t>Remember</a:t></a:r><a:br/><a:r><a:t>this</a:t></a:r></a:p>
        <a:p/><a:p><a:r><a:t>Tomorrow</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#
    );
    file.deck(
        &[
            ("slides/slide9.xml", first),
            ("slides/slide2.xml", hidden),
            ("slides/slide1.xml", last),
        ],
        &[
            ("show/slides/_rels/slide9.xml.rels", first_links.as_bytes()),
            ("show/slides/_rels/slide1.xml.rels", last_links.as_bytes()),
            ("show/notes.xml", notes.as_bytes()),
            ("show/media/My Image.PNG", b"picture bytes"),
        ],
    );
    let mut names = Vec::new();
    let imported = editable(file.path(), false, |name, bytes| {
        names.push(name.to_owned());
        assert_eq!(bytes, b"picture bytes");
        Ok(PathBuf::from(name))
    })
    .unwrap();
    assert_eq!(names, ["pptx-My_Image.png"]);
    assert_eq!(imported.doc.slides.len(), 2);
    assert_eq!((imported.doc.size.w, imported.doc.size.h), (1920.0, 1080.0));
    let one = &imported.doc.slides[0];
    assert_eq!(one.notes, "Remember\nthis\n\nTomorrow");
    assert_eq!(
        one.background,
        Some(Fill::Color {
            color: "#aabbcc".into()
        })
    );
    assert_eq!(one.boxes[1].fill, imported.doc.slides[1].background);
    let rich = &one.boxes[0];
    assert_eq!(rich.name, "Opening & welcome");
    assert_eq!(
        (rich.x, rich.y, rich.w, rich.h),
        (192.0, 96.0, 384.0, 192.0)
    );
    assert_eq!(rich.valign, "middle");
    assert_eq!(rich.margins[0], 0.0);
    assert_eq!(rich.text(), "  A & 👋 B \nfield\nLast");
    assert_eq!(rich.paragraphs[0].align, "center");
    assert_eq!(rich.paragraphs[2].align, "right");
    let style = &rich.paragraphs[0].runs[0].style;
    assert_eq!(
        (
            style.font.as_str(),
            style.size,
            style.color.as_str(),
            style.bold,
            style.italic
        ),
        ("Georgia", 96.0, "#112233", true, true)
    );
    assert!(!rich.paragraphs[0].runs[1].style.bold);
    assert!(imported.media_warnings.is_empty());
    let all = editable(file.path(), true, |name, _| Ok(PathBuf::from(name))).unwrap();
    assert_eq!(all.doc.slides.len(), 3);
    assert!(all.doc.slides[1].boxes.is_empty());
    assert_eq!(
        all.doc.slides[2].background,
        imported.doc.slides[1].background
    );
}

#[test]
fn maps_chart_and_smartart_crop_geometry_and_reports_missing_bounds() {
    let file = Fixture::new();
    let chart = graphic("chart", &format!("<p:xfrm>{FRAME}</p:xfrm>"));
    let smartart = graphic("diagram", &format!("<p:xfrm>{FRAME}</p:xfrm>"));
    let missing = graphic("chart", "");
    let label = text(FRAME, "Label", "<a:p><a:r><a:t>Editable</a:t></a:r></a:p>");
    let group = format!(
        r#"<p:grpSp><p:grpSpPr><a:xfrm rot="5400000"><a:off x="914400" y="914400"/>
        <a:ext cx="3657600" cy="3657600"/><a:chOff x="0" y="0"/><a:chExt cx="1828800" cy="1828800"/>
        </a:xfrm></p:grpSpPr>{smartart}</p:grpSp>"#
    );
    let grouped_or_fallback = format!(
        "<mc:AlternateContent><mc:Choice Requires=\"p14\">{group}</mc:Choice><mc:Fallback>{label}</mc:Fallback></mc:AlternateContent>"
    );
    let content = format!("{chart}{label}{grouped_or_fallback}{missing}");
    file.deck(
        &[
            ("hidden.xml", slide(r#"show="0""#, "", "", "")),
            (
                "visible.xml",
                slide(
                    "",
                    "",
                    &content,
                    "<p:transition/><p:timing><p:anim/></p:timing>",
                ),
            ),
        ],
        &[],
    );
    let result = editable(file.path(), false, |_, _| panic!("unexpected media")).unwrap();
    assert_eq!(result.doc.slides[0].boxes.len(), 1);
    assert_eq!(result.exact_objects.len(), 2);
    let chart = result.exact_objects[0];
    assert_eq!(chart.kind, ExactObjectKind::Chart);
    assert_eq!(
        (chart.slide_index, chart.source_slide_index, chart.box_index),
        (0, 1, 0)
    );
    assert_eq!(
        chart.bounds,
        Rect {
            x: 192.0,
            y: 96.0,
            w: 384.0,
            h: 192.0
        }
    );
    let diagram = result.exact_objects[1];
    assert_eq!(diagram.kind, ExactObjectKind::SmartArt);
    assert_eq!(
        (
            diagram.slide_index,
            diagram.source_slide_index,
            diagram.box_index
        ),
        (0, 1, 1)
    );
    assert_eq!(
        diagram.bounds,
        Rect {
            x: 384.0,
            y: 576.0,
            w: 384.0,
            h: 768.0
        }
    );
    assert!(result.slides_needing_exact[0].1.contains("chart"));
    assert!(result.slides_needing_exact[0].1.contains("SmartArt"));
    assert!(result.slide_warnings[0].1.contains("no usable bounds"));
    assert!(result.slide_warnings[0].1.contains("transition"));
    assert!(result.slide_warnings[0].1.contains("Animations"));
    assert!(result.media_warnings.is_empty());
}

#[test]
fn uses_slide_layout_placeholder_and_master_theme() {
    let file = Fixture::new();
    let layout_rels = rels(&[("master", "slideMaster", "master.xml")]);
    let master_rels = rels(&[("theme", "theme", "theme.xml")]);
    let slide_rels = rels(&[("layout", "slideLayout", "layout.xml")]);
    let title = r#"<p:sp><p:nvSpPr><p:nvPr><p:ph idx="3"/></p:nvPr></p:nvSpPr>
        <p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>Inherited title</a:t></a:r></a:p></p:txBody></p:sp>"#;
    let layout = format!(
        r#"<p:sldLayout {NS}><p:cSld><p:spTree><p:sp><p:nvSpPr><p:nvPr>
        <p:ph type="ctrTitle" idx="3"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm>{FRAME}</a:xfrm></p:spPr>
        <p:txBody><a:bodyPr anchor="b"/><a:lstStyle><a:lvl1pPr algn="ctr"/></a:lstStyle>
        <a:p><a:r><a:t>Template prompt</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld>
        <p:clrMapOvr><a:overrideClrMapping tx1="accent1"/></p:clrMapOvr></p:sldLayout>"#
    );
    let master = format!(
        r#"<p:sldMaster {NS}><p:cSld><p:bg><p:bgRef idx="1001"><a:schemeClr val="accent1"/></p:bgRef></p:bg>
        <p:spTree/></p:cSld><p:clrMap tx1="dk1"/><p:txStyles><p:titleStyle><a:lvl1pPr><a:defRPr sz="4200">
        <a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mj-lt"/>
        </a:defRPr></a:lvl1pPr></p:titleStyle></p:txStyles></p:sldMaster>"#
    );
    let theme = format!(
        r#"<a:theme {NS}><a:themeElements><a:clrScheme><a:accent1><a:srgbClr val="884422"/></a:accent1></a:clrScheme>
        <a:fontScheme><a:majorFont><a:latin typeface="League Spartan"/></a:majorFont></a:fontScheme>
        <a:fmtScheme><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"><a:alpha val="50000"/></a:schemeClr></a:solidFill></a:bgFillStyleLst></a:fmtScheme>
        </a:themeElements></a:theme>"#
    );
    file.deck(
        &[("slide.xml", slide("", "", title, ""))],
        &[
            ("show/_rels/slide.xml.rels", slide_rels.as_bytes()),
            ("show/layout.xml", layout.as_bytes()),
            ("show/_rels/layout.xml.rels", layout_rels.as_bytes()),
            ("show/master.xml", master.as_bytes()),
            ("show/_rels/master.xml.rels", master_rels.as_bytes()),
            ("show/theme.xml", theme.as_bytes()),
        ],
    );
    let result = editable(file.path(), true, |_, _| panic!("unexpected media")).unwrap();
    let slide = &result.doc.slides[0];
    assert_eq!(
        slide.background,
        Some(Fill::Color {
            color: "#88442280".into()
        })
    );
    assert_eq!(slide.boxes.len(), 1);
    let title = &slide.boxes[0];
    assert_eq!(
        (title.x, title.y, title.w, title.h),
        (192.0, 96.0, 384.0, 192.0)
    );
    assert_eq!(
        (
            title.text().as_str(),
            title.valign.as_str(),
            title.align.as_str()
        ),
        ("Inherited title", "bottom", "center")
    );
    assert_eq!(
        (
            title.style.font.as_str(),
            title.style.size,
            title.style.color.as_str()
        ),
        ("League Spartan", 112.0, "#884422")
    );
}

#[test]
fn imports_embedded_playback_and_reports_additional_external_and_unsupported_media() {
    let file = Fixture::new();
    let mut links = rels(&[
        ("oldVideo", "video", "external-placeholder.mp4"),
        ("audio", "audio", "Bell.wav"),
        ("next", "video", "Next.mp4"),
        ("echo", "audio", "./Bell.wav"),
        ("icon", "image", "Icon.png"),
        ("unsupported", "image", "Diagram.emf"),
    ]);
    let suffix = r#"<Relationship Id="modern" Type="http://schemas.microsoft.com/office/2007/relationships/media" Target="Walk.mp4"/>
        <Relationship Id="outside" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" TargetMode="External" Target="file:///outside.png"/>"#;
    links.insert_str(links.find("</Relationships>").unwrap(), suffix);
    let video = picture(
        r#"<a:videoFile r:link="oldVideo"/><p:extLst><p:ext><p14:media r:embed="modern"/></p:ext></p:extLst>"#,
        "icon",
    );
    let audio = picture(r#"<a:audioFile r:link="audio"/>"#, "icon");
    let duplicate = picture(r#"<a:audioFile r:embed="echo"/>"#, "icon");
    let next = picture(r#"<a:videoFile r:embed="next"/>"#, "icon");
    let chart = graphic("chart", &format!("<p:xfrm>{FRAME}</p:xfrm>"));
    file.deck(
        &[
            (
                "video.xml",
                slide(
                    "",
                    "",
                    &format!(
                        "{video}{audio}{duplicate}{next}{}{}",
                        picture("", "outside"),
                        picture("", "unsupported")
                    ),
                    "",
                ),
            ),
            ("hidden.xml", slide(r#"show="0""#, "", "", "")),
            ("audio.xml", slide("", "", &format!("{audio}{chart}"), "")),
        ],
        &[
            ("show/_rels/video.xml.rels", links.as_bytes()),
            ("show/_rels/audio.xml.rels", links.as_bytes()),
            ("show/Walk.mp4", b"video"),
            ("show/Bell.wav", b"audio"),
            ("show/Next.mp4", b"next video"),
            ("show/Icon.png", b"icon"),
            ("show/Diagram.emf", b"vector"),
        ],
    );
    let mut imported = Vec::new();
    let result = editable(file.path(), false, |name, bytes| {
        imported.push((name.to_owned(), bytes.to_vec()));
        Ok(PathBuf::from(name))
    })
    .unwrap();
    assert_eq!(
        imported,
        [
            ("pptx-Walk.mp4".into(), b"video".to_vec()),
            ("pptx-Bell.wav".into(), b"audio".to_vec()),
            ("pptx-Icon.png".into(), b"icon".to_vec()),
            ("pptx-Next.mp4".into(), b"next video".to_vec()),
        ]
    );
    assert_eq!(result.doc.slides[0].media.as_ref().unwrap().kind, "video");
    assert_eq!(result.doc.slides[1].media.as_ref().unwrap().kind, "audio");
    assert_eq!(result.doc.slides.len(), 4);
    assert_eq!(result.doc.slides[1].label, "Embedded audio · Bell.wav");
    assert_eq!(result.doc.slides[2].label, "Embedded video · Next.mp4");
    assert_eq!(result.doc.slides[2].media.as_ref().unwrap().kind, "video");
    assert_eq!(result.doc.slides[3].media.as_ref().unwrap().kind, "audio");
    assert_eq!(result.doc.slides[3].boxes.len(), 1);
    assert_eq!(result.slides_needing_exact[0].0, 3);
    assert_eq!(result.exact_objects[0].slide_index, 3);
    assert_eq!(result.exact_objects[0].source_slide_index, 2);
    assert_eq!(result.media_warnings.len(), 1);
    let (slide, warning) = &result.media_warnings[0];
    assert_eq!(*slide, 0);
    assert!(
        warning.contains("slides immediately after")
            && warning.contains("linked or missing picture")
            && warning.contains("cannot display")
            && warning.contains("PowerPoint position"),
        "{warning}"
    );
}

#[test]
fn rejects_directory_duplicates_escape_targets_dtd_and_oversized_xml() {
    let file = Fixture::new();
    // zip's writer rejects duplicate names. Give two equal-length names the same raw name after writing.
    file.archive(&[("entry-a", b""), ("entry-b", b"")]);
    let mut bytes = std::fs::read(file.path()).unwrap();
    for at in 0..bytes.len() - 6 {
        if &bytes[at..at + 7] == b"entry-b" {
            bytes[at + 6] = b'a';
        }
    }
    std::fs::write(file.path(), bytes).unwrap();
    let error = editable(file.path(), false, |_, _| panic!("unexpected media")).unwrap_err();
    assert!(format!("{error:#}").contains("Duplicate part in PowerPoint ZIP directory"));
    for target in [
        "../show/main.xml",
        "%2e%2e/show/main.xml",
        "https://example.invalid/main.xml",
        "%2fshow/main.xml",
    ] {
        let links = rels(&[("main", "officeDocument", target)]);
        file.archive(&[("_rels/.rels", links.as_bytes())]);
        assert!(
            editable(file.path(), false, |_, _| panic!("unexpected media")).is_err(),
            "{target}"
        );
    }
    let broken = [
        format!(
            r#"<!DOCTYPE p:sld [<!ENTITY bad "unsafe">]>{}"#,
            slide("", "", "", "")
        ),
        format!("<p:sld {NS}><p:cSld>"),
        format!("{}{}", slide("", "", "", ""), " ".repeat(4 * 1024 * 1024)),
        format!(
            "<p:sld {NS}>{}{}</p:sld>",
            "<p:x>".repeat(70),
            "</p:x>".repeat(70)
        ),
    ];
    for xml in broken {
        file.deck(&[("broken.xml", xml)], &[]);
        assert!(editable(file.path(), false, |_, _| panic!("unexpected media")).is_err());
    }
}

#[test]
fn refuses_a_flood_of_namespace_declarations() {
    let flood: String = (0..5_000).map(|i| format!(" xmlns:x{i}=\"u{i}\"")).collect();
    let xml = |attrs: &str| format!("<a{attrs}><b/></a>").into_bytes();
    assert!(super::package::parse_utf8_xml(&xml(" xmlns:x=\"u\"")).is_ok());
    assert!(super::package::parse_utf8_xml(&xml(&flood)).is_err());
}

#[test]
fn surfaces_callback_failures_from_the_public_reader() {
    let file = Fixture::new();
    let links = rels(&[("image", "image", "image.png")]);
    file.deck(
        &[("slide.xml", slide("", "", &picture("", "image"), ""))],
        &[
            ("show/_rels/slide.xml.rels", links.as_bytes()),
            ("show/image.png", b"x"),
        ],
    );
    let error = editable(file.path(), false, |_, _| {
        anyhow::bail!("test callback failed")
    })
    .unwrap_err();
    assert!(format!("{error:#}").contains("test callback failed"));
}

#[test]
fn removes_entire_text_shapes_from_the_scratch_copy_and_preserves_graphics() {
    fn read_part(path: &Path, part: &str) -> Vec<u8> {
        use std::io::Read;
        let mut zip = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut bytes = Vec::new();
        zip.by_name(part).unwrap().read_to_end(&mut bytes).unwrap();
        bytes
    }

    let file = Fixture::new();
    let scratch = Fixture::new();
    let invalid = Fixture::new();
    let shape = text(
        FRAME,
        "Label",
        r#"<a:p><a:pPr algn="l"/><a:r><a:t>Editable &amp; text</a:t></a:r>
        <a:br/><a:fld><a:t>Dynamic label</a:t></a:fld><a:endParaRPr b="1"/></a:p>"#,
    );
    let shape = shape.replace(
        "</p:spPr>",
        r#"<a:solidFill><a:srgbClr val="FE12AC"/></a:solidFill></p:spPr>"#,
    );
    let graphic = r#"<p:graphicFrame><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">
        <a:p><a:r><a:t>Graphic text</a:t></a:r></a:p></a:graphicData></a:graphic></p:graphicFrame>"#;
    let graphic_fallback = text(
        FRAME,
        "Graphic fallback",
        "<a:p><a:r><a:t>Graphic fallback text</a:t></a:r></a:p>",
    );
    let alternate = format!(
        r#"<mc:AlternateContent><mc:Choice Requires="p14">{graphic}</mc:Choice>
        <mc:Fallback>{graphic_fallback}</mc:Fallback></mc:AlternateContent>"#
    );
    let background_shape = format!(
        r#"<p:sp><p:spPr><a:xfrm>{FRAME}</a:xfrm>
        <a:solidFill><a:srgbClr val="123ABC"/></a:solidFill></p:spPr></p:sp>"#
    );
    let group_props = format!("<p:grpSpPr><a:xfrm>{FRAME}</a:xfrm></p:grpSpPr>");
    let slide_xml = slide(
        "",
        "",
        &format!("{background_shape}<p:grpSp>{group_props}{shape}{alternate}</p:grpSp>"),
        "",
    );
    let slide_rels = rels(&[("layout", "slideLayout", "layouts/layout.xml")]);
    let layout_rels = rels(&[("master", "slideMaster", "../masters/master.xml")]);
    let layout =
        format!(r#"<p:sldLayout {NS}><p:cSld><p:spTree>{shape}</p:spTree></p:cSld></p:sldLayout>"#);
    let master = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
        <p:sldMaster {NS}><p:cSld><p:spTree>{shape}</p:spTree></p:cSld></p:sldMaster>"#
    );
    let master: Vec<_> = [0xff, 0xfe]
        .into_iter()
        .chain(master.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let unused =
        format!(r#"<p:sldLayout {NS}><p:cSld><p:spTree>{shape}</p:spTree></p:cSld></p:sldLayout>"#);
    let types = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
        <Override PartName="/show/unused.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>
        </Types>"#;
    file.deck(
        &[("slide.xml", slide_xml)],
        &[
            ("[Content_Types].xml", types),
            ("show/_rels/slide.xml.rels", slide_rels.as_bytes()),
            ("show/layouts/layout.xml", layout.as_bytes()),
            ("show/layouts/_rels/layout.xml.rels", layout_rels.as_bytes()),
            ("show/masters/master.xml", &master),
            ("show/unused.xml", unused.as_bytes()),
            ("show/charts/chart.xml", b"<chart>Chart label</chart>"),
            (
                "show/diagrams/data.xml",
                b"<diagram>Diagram label</diagram>",
            ),
            ("show/media/movie.mp4", b"movie bytes"),
        ],
    );
    without_shape_text(file.path(), scratch.path()).unwrap();
    for name in [
        "show/slide.xml",
        "show/layouts/layout.xml",
        "show/masters/master.xml",
        "show/unused.xml",
    ] {
        let content = read_part(scratch.path(), name);
        let xml = if content.starts_with(&[0xff, 0xfe]) {
            String::from_utf16(
                &content[2..]
                    .chunks_exact(2)
                    .map(|v| u16::from_le_bytes([v[0], v[1]]))
                    .collect::<Vec<_>>(),
            )
            .unwrap()
        } else {
            String::from_utf8(content).unwrap()
        };
        assert!(!xml.contains("Editable &amp; text") && !xml.contains("Dynamic label"));
        assert!(!xml.contains("FE12AC"));
        assert!(!xml.contains(r#"name="Label""#));
        assert!(!xml.contains("<a:endParaRPr"));
        if name == "show/slide.xml" {
            assert!(xml.contains("Graphic text") && xml.contains("Graphic fallback text"));
            assert!(xml.contains(&group_props));
            assert!(xml.contains(&background_shape));
        }
    }
    for name in [
        "[Content_Types].xml",
        "show/charts/chart.xml",
        "show/diagrams/data.xml",
        "show/media/movie.mp4",
        "show/_rels/slide.xml.rels",
    ] {
        assert_eq!(
            read_part(scratch.path(), name),
            read_part(file.path(), name)
        );
    }
    let original = editable(file.path(), false, |_, _| panic!("unexpected media")).unwrap();
    assert!(original.doc.slides[0].boxes.iter().any(|shape| {
        shape.fill
            == Some(Fill::Color {
                color: "#fe12ac".into(),
            })
    }));
    let read = editable(scratch.path(), false, |_, _| panic!("unexpected media")).unwrap();
    assert_eq!(read.doc.slides[0].boxes.len(), 1);
    assert_eq!(
        read.doc.slides[0].boxes[0].fill,
        Some(Fill::Color {
            color: "#123abc".into()
        }),
    );
    assert!(without_shape_text(file.path(), scratch.path()).is_err());
    assert!(without_shape_text(file.path(), file.path()).is_err());

    file.deck(&[("slide.xml", format!("<p:sld {NS}>"))], &[]);
    assert!(without_shape_text(file.path(), invalid.path()).is_err());
    assert!(!invalid.path().exists());
}
