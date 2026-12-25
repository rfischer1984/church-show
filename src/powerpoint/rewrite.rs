use super::{
    package::{
        MAX_ARCHIVE, MAX_MEDIA, MAX_XML, MAX_XML_TOTAL, Node, Package, decode_xml, parse_utf8_xml,
        part_range, resolve_part,
    },
    presentation_part, slide_paths,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::{HashMap, VecDeque},
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    ops::Range,
    path::Path,
};
use zip::{ZipWriter, write::SimpleFileOptions};

/// Writes a new scratch .pptx for Exact look crops with editable text shapes and
/// their fills removed from slides, layouts, and masters. Other package part
/// contents are retained.
/// The destination must not exist. An incomplete scratch copy is removed on error.
pub fn without_shape_text(source: &Path, destination: &Path) -> Result<()> {
    let mut package = Package::open(source)?;
    let parts = drawing_parts(&mut package)?;
    let output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .context("Cannot create the PowerPoint scratch copy")?;
    let result = write_package(&mut package, &parts, output);
    if result.is_err() {
        let _ = std::fs::remove_file(destination);
    }
    result
}

fn drawing_parts(package: &mut Package) -> Result<HashMap<String, &'static str>> {
    let (main, root) = presentation_part(package)?;
    let rels = package.relationships(&main)?;
    let mut queue: VecDeque<_> = slide_paths(&root, &rels)?
        .into_iter()
        .map(|path| (path.to_owned(), "p:sld"))
        .collect();
    for rel in rels.values() {
        if rel.is("slideMaster") {
            queue.push_back((
                rel.part
                    .clone()
                    .context("Invalid PowerPoint slide master relationship")?,
                "p:sldMaster",
            ));
        }
    }

    // Include unused drawing parts declared by the package as well.
    if package.contains("[Content_Types].xml") {
        let types = package.xml("[Content_Types].xml")?;
        ensure!(types.is("opc:Types"), "Invalid PowerPoint content types");
        for item in types.children("opc:Override") {
            let name = match item.attr("ContentType") {
                Some("application/vnd.openxmlformats-officedocument.presentationml.slide+xml") => {
                    "p:sld"
                }
                Some(
                    "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml",
                ) => "p:sldLayout",
                Some(
                    "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml",
                ) => "p:sldMaster",
                _ => continue,
            };
            let path = item
                .attr("PartName")
                .and_then(|name| resolve_part("", name))
                .context("Invalid PowerPoint drawing part name")?;
            queue.push_back((path, name));
        }
    }

    let mut parts = HashMap::new();
    while let Some((path, root)) = queue.pop_front() {
        if let Some(previous) = parts.get(&path) {
            ensure!(
                *previous == root,
                "Conflicting PowerPoint drawing part types"
            );
            continue;
        }
        ensure!(
            package.contains(&path),
            "Missing PowerPoint drawing part {path}"
        );
        for rel in package.relationships(&path)?.into_values() {
            let next = match root {
                "p:sld" | "p:sldMaster" if rel.is("slideLayout") => "p:sldLayout",
                "p:sldLayout" if rel.is("slideMaster") => "p:sldMaster",
                _ => continue,
            };
            queue.push_back((
                rel.part
                    .context("Invalid PowerPoint drawing relationship")?,
                next,
            ));
        }
        parts.insert(path, root);
    }
    Ok(parts)
}

fn write_package(
    package: &mut Package,
    parts: &HashMap<String, &'static str>,
    output: File,
) -> Result<()> {
    let mut zip = ZipWriter::new(io::BufWriter::new(output));
    let central = package.zip.central_directory_start();
    let mut compressed_ranges = Vec::new();
    let mut total = 0_u64;
    let mut xml_total = 0_u64;
    for index in 0..package.zip.len() {
        let entry = package
            .zip
            .by_index(index)
            .context("Cannot open a PowerPoint scratch-copy part")?;
        let name = entry.name()?.into_owned();
        let path = name.strip_suffix('/').unwrap_or(&name);
        ensure!(
            resolve_part("", path).is_some()
                && !path.starts_with('/')
                && !path.split('/').any(|segment| matches!(segment, "." | ".."))
                && !entry.is_symlink(),
            "Invalid PowerPoint scratch-copy part name: {name}"
        );
        let size = entry.size();
        total = total
            .checked_add(size)
            .context("PowerPoint scratch copy exceeds its size limit")?;
        ensure!(
            total <= MAX_ARCHIVE && size <= MAX_MEDIA,
            "PowerPoint scratch copy exceeds its size limit"
        );
        compressed_ranges.push(part_range(&entry, central)?);

        let mut options = SimpleFileOptions::default().compression_method(entry.compression());
        if let Some(time) = entry.last_modified() {
            options = options.last_modified_time(time);
        }
        if entry.is_dir() {
            ensure!(size == 0, "PowerPoint directory entry contains data");
            zip.add_directory(name, options)?;
            continue;
        }
        zip.start_file(&name, options)?;
        let mut entry = entry.take(size + 1);
        if let Some(root) = parts.get(&name) {
            xml_total += size;
            ensure!(
                size <= MAX_XML && xml_total <= MAX_XML_TOTAL,
                "PowerPoint drawing XML exceeds import limits"
            );
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes)?;
            ensure!(
                bytes.len() as u64 == size,
                "Invalid PowerPoint drawing part size"
            );
            write_drawing(&bytes, root, &mut zip)
                .with_context(|| format!("Cannot remove text shapes from {name}"))?;
        } else {
            let copied = io::copy(&mut entry, &mut zip)?;
            ensure!(copied == size, "Invalid PowerPoint scratch-copy part size");
        }
    }
    compressed_ranges.sort_unstable_by_key(|range| range.start);
    ensure!(
        compressed_ranges
            .windows(2)
            .all(|ranges| ranges[0].end <= ranges[1].start),
        "Overlapping PowerPoint scratch-copy parts"
    );
    zip.finish()?.flush()?;
    Ok(())
}

fn write_drawing(bytes: &[u8], expected: &str, output: &mut impl Write) -> Result<()> {
    let decoded = decode_xml(bytes)?;
    let root = parse_utf8_xml(&decoded)?;
    ensure!(root.is(expected), "Invalid PowerPoint drawing part");
    let mut removed = Vec::new();
    if let Some(tree) = root
        .child("p:cSld")
        .and_then(|slide| slide.child("p:spTree"))
    {
        text_shape_ranges(tree, &mut removed);
    }
    if removed.is_empty() {
        output.write_all(bytes)?;
        return Ok(());
    }
    let encoding = match bytes.get(..2) {
        Some([0xff, 0xfe]) => Some(true),
        Some([0xfe, 0xff]) => Some(false),
        _ => None,
    };
    if encoding.is_some() {
        output.write_all(&bytes[..2])?;
    }
    let mut at = 0;
    for range in removed
        .into_iter()
        .chain(std::iter::once(decoded.len()..decoded.len()))
    {
        let chunk = &decoded[at..range.start];
        if let Some(little) = encoding {
            let encoded: Vec<_> = std::str::from_utf8(chunk)?
                .encode_utf16()
                .flat_map(|word| {
                    if little {
                        word.to_le_bytes()
                    } else {
                        word.to_be_bytes()
                    }
                })
                .collect();
            output.write_all(&encoded)?;
        } else {
            output.write_all(chunk)?;
        }
        at = range.end;
    }
    Ok(())
}

fn text_shape_ranges(tree: &Node, removed: &mut Vec<Range<usize>>) {
    for node in &tree.children {
        match node.name.as_str() {
            "p:sp" if node.child("p:txBody").is_some() => removed.push(node.bytes.clone()),
            "p:grpSp" | "mc:Choice" | "mc:Fallback" => text_shape_ranges(node, removed),
            // A fallback group may be a drawing of the chart or diagram itself.
            "mc:AlternateContent" => {
                let contains_graphic = node
                    .children("mc:Choice")
                    .any(|choice| choice.find("p:graphicFrame").is_some());
                for branch in &node.children {
                    if !contains_graphic || !branch.is("mc:Fallback") {
                        text_shape_ranges(branch, removed);
                    }
                }
            }
            _ => {}
        }
    }
}
