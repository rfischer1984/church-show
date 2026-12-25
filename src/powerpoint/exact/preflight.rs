//! Reject PowerPoint content that could resolve external files or start active controls
//! during open/export, before handing the staged copy to an installed application.
#[path = "legacy.rs"]
mod legacy;

use super::Format;
use anyhow::{Context, Result, ensure};
use quick_xml::{Reader, events::Event};
use std::{
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
};
use zip::ZipArchive;

pub(super) fn check(path: &Path, format: Format) -> Result<()> {
    match format {
        Format::Pptx => {
            check_pptx(path).context("Check the PowerPoint presentation for linked content")
        }
        Format::Ppt => legacy::check(path)
            .context("Check the legacy PowerPoint presentation for linked content"),
        Format::Key => Ok(()),
    }
}

fn check_pptx(path: &Path) -> Result<()> {
    let mut central = BufReader::new(File::open(path)?);
    let mut zip = ZipArchive::new(BufReader::new(File::open(path)?))?;
    ensure!(
        zip.offset() == 0 && zip.by_name("[Content_Types].xml").is_ok(),
        "Expected a PowerPoint package"
    );
    // ZipArchive indexes one entry per name. Walk raw headers too, since Office could
    // choose a different entry when a ZIP repeats a name.
    let mut offset = zip.central_directory_start();
    let mut names = std::collections::HashSet::new();
    for index in 0..zip.len() {
        let (name, size) = {
            let entry = zip.by_index_raw(index)?;
            ensure!(
                entry.central_header_start() == offset,
                "Ambiguous PowerPoint package entries"
            );
            (entry.name()?.to_ascii_lowercase(), entry.size())
        };
        central.seek(SeekFrom::Start(offset))?;
        let mut header = [0; 46];
        central.read_exact(&mut header)?;
        ensure!(
            &header[..4] == b"PK\x01\x02",
            "Invalid PowerPoint package directory"
        );
        let count = |at| u64::from(u16::from_le_bytes([header[at], header[at + 1]]));
        offset += 46 + count(28) + count(30) + count(32);

        ensure!(
            names.insert(name.clone()),
            "Ambiguous PowerPoint package names"
        );
        ensure!(
            !name.contains("/activex/") && !name.ends_with("/vbaproject.bin"),
            "This presentation contains active controls or macros"
        );
        if name.ends_with(".rels") {
            ensure!(
                size <= 8 * 1024 * 1024,
                "Presentation relationship part is too large"
            );
            let part = zip.by_index(index)?;
            check_relationships(BufReader::new(part.take(8 * 1024 * 1024 + 1)))?;
        }
    }
    central.seek(SeekFrom::Start(offset))?;
    let mut signature = [0; 4];
    central.read_exact(&mut signature)?;
    ensure!(
        matches!(&signature, b"PK\x05\x06" | b"PK\x06\x06"),
        "Ambiguous PowerPoint package directory"
    );
    Ok(())
}

fn check_relationships(input: impl std::io::BufRead) -> Result<()> {
    const TRANSITIONAL_HYPERLINK: &str =
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
    const STRICT_HYPERLINK: &str =
        "http://purl.oclc.org/ooxml/officeDocument/relationships/hyperlink";
    let mut reader = Reader::from_reader(input);
    let mut buf = Vec::new();
    let mut seen_root = false;
    loop {
        match reader.read_event_into(&mut buf)? {
            Event::Start(element) | Event::Empty(element) if !seen_root => {
                ensure!(
                    element.local_name().as_ref() == "Relationships",
                    "Invalid PowerPoint relationships XML"
                );
                seen_root = true;
            }
            Event::Start(element) | Event::Empty(element)
                if element.local_name().as_ref() == "Relationship" =>
            {
                let mut kind = None;
                let mut mode = None;
                let mut target = None;
                for attr in element.attributes() {
                    let attr = attr?;
                    let slot = match attr.key.as_ref() {
                        "Type" => &mut kind,
                        "TargetMode" => &mut mode,
                        "Target" => &mut target,
                        _ => continue,
                    };
                    *slot = Some(
                        attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                            .into_owned(),
                    );
                }
                let target = target.context("A presentation relationship is missing its target")?;
                let external = match mode.as_deref() {
                    Some("External") => true,
                    None | Some("Internal") => {
                        let lower = target.trim().to_ascii_lowercase();
                        lower.contains([':', '\\'])
                            || lower.starts_with("//")
                            || ["%3a", "%5c", "%2f"]
                                .iter()
                                .any(|escape| lower.contains(escape))
                    }
                    _ => true,
                };
                let interactive = matches!(
                    kind.as_deref(),
                    Some(TRANSITIONAL_HYPERLINK | STRICT_HYPERLINK)
                );
                ensure!(
                    !external || interactive,
                    "This presentation uses external files or live content. Embed the linked content to use Exact look"
                );
            }
            Event::DocType(_) => {
                anyhow::bail!("Unexpected XML document type in a presentation relationship")
            }
            Event::Eof => {
                ensure!(seen_root, "Missing PowerPoint relationships XML");
                break;
            }
            _ => {}
        }
        ensure!(
            reader.buffer_position() <= 8 * 1024 * 1024,
            "Presentation relationship part is too large"
        );
        buf.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_a_powerpoint_zip_and_rejects_ambiguous_names() {
        use std::io::Write;
        use zip::{ZipWriter, write::SimpleFileOptions};

        let root = std::env::temp_dir().join(crate::doc::new_id());
        std::fs::create_dir(&root).unwrap();
        let job = super::super::job::Job {
            input: root.join("fixture.pptx"),
            images: root.join("images"),
            root,
        };

        for (name, external, accepted) in [
            ("ppt/_rels/presentation.xml.rels", false, true),
            ("ppt/_rels/presentation.xml.rels", true, false),
            ("_RELS/.RELS", false, false),
        ] {
            let mut archive = ZipWriter::new(File::create(&job.input).unwrap());
            for part in ["[Content_Types].xml", "_rels/.rels", name] {
                archive
                    .start_file(part, SimpleFileOptions::default())
                    .unwrap();
                let xml = if external && part == name {
                    r#"<Relationships><Relationship Type="video" Target="file:///clip.mp4" TargetMode="External"/></Relationships>"#
                } else {
                    "<Relationships/>"
                };
                archive.write_all(xml.as_bytes()).unwrap();
            }
            drop(archive.finish().unwrap());
            assert_eq!(check_pptx(&job.input).is_ok(), accepted);
        }
    }

    #[test]
    fn checks_powerpoint_relationships_before_opening_the_vendor_app() {
        let rel = |kind, target, mode: &str| {
            format!(
                "<Relationships><Relationship Type=\"{kind}\" Target=\"{target}\" {mode}/></Relationships>"
            )
        };
        let hyperlink =
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
        let external = "TargetMode=\"External\"";
        assert!(
            check_relationships(rel(hyperlink, "https://example.invalid/", external).as_bytes())
                .is_ok()
        );
        assert!(check_relationships(rel("image", "../media/image1.png", "").as_bytes()).is_ok());
        assert!(
            check_relationships(
                rel("oleObject", "https://example.invalid/file", external).as_bytes()
            )
            .is_err()
        );
        assert!(check_relationships(rel("image", "file&#58;//host/a", "").as_bytes()).is_err());
        assert!(check_relationships(rel("video", "%2f%2fhost/a", "").as_bytes()).is_err());
        assert!(
            check_relationships(b"<!DOCTYPE a SYSTEM 'file:///a'><Relationships/>".as_slice())
                .is_err()
        );
    }
}
