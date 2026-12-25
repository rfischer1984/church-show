use anyhow::{Context, Result, bail, ensure};
use quick_xml::{NsReader, events::Event, name::ResolveResult};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
    rc::Rc,
};
use zip::ZipArchive;

const MIB: u64 = 1024 * 1024;
pub(super) const MAX_ARCHIVE: u64 = 1024 * MIB;
const MAX_DIRECTORY: u64 = 8 * MIB;
const MAX_ENTRIES: usize = 16_000;
pub(super) const MAX_XML: u64 = 4 * MIB;
pub(super) const MAX_XML_TOTAL: u64 = 96 * MIB;
pub(super) const MAX_MEDIA: u64 = 256 * MIB;
const MAX_MEDIA_TOTAL: u64 = 768 * MIB;

pub(super) struct Package {
    pub(super) zip: ZipArchive<ZipInput>,
    xml_left: u64,
    media_left: u64,
}

impl Package {
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(
            path.metadata()?.is_file(),
            "Select a regular PowerPoint file"
        );
        let mut file = BufReader::new(File::open(path)?);
        let metadata = file.get_ref().metadata()?;
        let len = metadata.len();
        ensure!(
            metadata.is_file() && (22..=MAX_ARCHIVE).contains(&len),
            "PowerPoint file is empty, too large, or is not a regular file"
        );
        let (directory_start, count) = check_directory(&mut file, len)?;
        let directory_only = Rc::new(Cell::new(true));
        let input = ZipInput {
            file,
            directory_start,
            directory_only: Rc::clone(&directory_only),
        };
        let zip = ZipArchive::new(input).context("Invalid PowerPoint archive")?;
        directory_only.set(false);
        ensure!(
            zip.len() == count && zip.central_directory_start() == directory_start,
            "PowerPoint ZIP directory does not match its index"
        );
        Ok(Self {
            zip,
            xml_left: MAX_XML_TOTAL,
            media_left: MAX_MEDIA_TOTAL,
        })
    }

    pub fn contains(&self, part: &str) -> bool {
        self.zip.index_for_name(part).is_some()
    }

    fn read(&mut self, part: &str, media: bool) -> Result<Vec<u8>> {
        let (max, left) = if media {
            (MAX_MEDIA, &mut self.media_left)
        } else {
            (MAX_XML, &mut self.xml_left)
        };
        let limit = max.min(*left);
        let central = self.zip.central_directory_start();
        let mut entry = self
            .zip
            .by_name(part)
            .with_context(|| format!("Cannot open PowerPoint part {part}"))?;
        ensure!(
            entry.is_file() && !entry.is_symlink() && entry.size() <= limit,
            "PowerPoint part exceeds import limits or is not a file: {part}"
        );
        let range = part_range(&entry, central)?;
        ensure!(range.start < range.end, "Invalid PowerPoint part range");
        let expected = entry.size();
        let mut data = Vec::new();
        (&mut entry).take(expected + 1).read_to_end(&mut data)?;
        ensure!(
            data.len() as u64 == expected && expected <= limit,
            "PowerPoint part has an invalid size: {part}"
        );
        *left -= expected;
        Ok(data)
    }

    pub fn media(&mut self, part: &str) -> Result<Vec<u8>> {
        self.read(part, true)
    }

    pub fn xml(&mut self, part: &str) -> Result<Node> {
        parse_xml(&self.read(part, false)?)
            .with_context(|| format!("Invalid PowerPoint XML in {part}"))
    }

    pub fn relationships(&mut self, part: &str) -> Result<Relationships> {
        let rels = if part.is_empty() {
            "_rels/.rels".to_owned()
        } else if let Some((dir, name)) = part.rsplit_once('/') {
            format!("{dir}/_rels/{name}.rels")
        } else {
            format!("_rels/{part}.rels")
        };
        let mut result = Relationships::new();
        if !self.contains(&rels) {
            return Ok(result);
        }
        let root = self.xml(&rels)?;
        ensure!(
            root.is("pkg:Relationships"),
            "Invalid PowerPoint relationship part"
        );
        for rel in root.children("pkg:Relationship") {
            let id = rel
                .attr("Id")
                .context("PowerPoint relationship is missing its ID")?;
            let ty = rel
                .attr("Type")
                .context("PowerPoint relationship is missing its type")?;
            let target = rel
                .attr("Target")
                .context("PowerPoint relationship is missing its target")?;
            let part = match rel.attr("TargetMode") {
                None | Some("Internal") => resolve_part(part, target),
                _ => None,
            };
            ensure!(
                result
                    .insert(
                        id.into(),
                        Relationship {
                            ty: ty.into(),
                            part
                        }
                    )
                    .is_none(),
                "Duplicate PowerPoint relationship ID"
            );
        }
        Ok(result)
    }
}

pub(super) fn part_range<R: Read>(
    entry: &zip::read::ZipFile<'_, R>,
    central: u64,
) -> Result<std::ops::Range<u64>> {
    let start = entry.header_start();
    let data = entry.data_start().context("Invalid PowerPoint part range")?;
    let end = data
        .checked_add(entry.compressed_size())
        .context("Invalid PowerPoint part range")?;
    ensure!(
        start < data && end <= central,
        "Invalid PowerPoint part range"
    );
    Ok(start..end)
}

// Keep zip's end-of-directory search out of file data during index construction.
// It may read a window that starts just before the validated directory.
pub(super) struct ZipInput {
    file: BufReader<File>,
    directory_start: u64,
    directory_only: Rc<Cell<bool>>,
}

impl Read for ZipInput {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if !self.directory_only.get() || buffer.is_empty() {
            return self.file.read(buffer);
        }
        let at = self.file.stream_position()?;
        let prefix = self.directory_start.saturating_sub(at);
        if prefix == 0 {
            return self.file.read(buffer);
        }
        if prefix >= buffer.len() as u64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid ZIP directory",
            ));
        }
        let (fill, input) = buffer.split_at_mut(prefix as usize);
        fill.fill(0);
        self.file.seek(SeekFrom::Start(self.directory_start))?;
        Ok(fill.len() + self.file.read(input)?)
    }
}

impl Seek for ZipInput {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.file.seek(from)
    }
}

// Bound the directory before zip allocates from the advertised entry count.
// This importer accepts single-disk ZIP archives within the classic ZIP limits.
fn check_directory(file: &mut BufReader<File>, len: u64) -> Result<(u64, usize)> {
    let tail_len = len.min(22 + u16::MAX as u64);
    file.seek(SeekFrom::End(-(tail_len as i64)))?;
    let mut tail = vec![0; tail_len as usize];
    file.read_exact(&mut tail)?;
    let end = (0..=tail.len() - 22)
        .rev()
        .find(|&i| {
            tail[i..].starts_with(b"PK\x05\x06") && i + 22 + u16_at(&tail, i + 20) == tail.len()
        })
        .context("PowerPoint file has no ZIP directory")?;
    let footer = &tail[end..];
    ensure!(
        !footer[4..].windows(4).any(|w| w == b"PK\x05\x06"),
        "Ambiguous PowerPoint ZIP footer"
    );
    let count = u16_at(footer, 10);
    let size = u32_at(footer, 12);
    let start = u32_at(footer, 16);
    ensure!(
        footer[4..8] == [0; 4]
            && u16_at(footer, 8) == count
            && count <= MAX_ENTRIES
            && size <= MAX_DIRECTORY
            && start + size == len - tail_len + end as u64,
        "PowerPoint ZIP directory exceeds import limits or uses an unsupported ZIP layout"
    );
    file.seek(SeekFrom::Start(start))?;
    let mut directory = vec![0; size as usize];
    file.read_exact(&mut directory)?;
    ensure!(
        !directory.windows(4).any(|w| w == b"PK\x05\x06"),
        "Ambiguous PowerPoint ZIP directory"
    );
    let mut names = HashSet::new();
    let mut at = 0;
    for _ in 0..count {
        let header = directory
            .get(at..at + 46)
            .context("Truncated PowerPoint ZIP directory")?;
        ensure!(
            header.starts_with(b"PK\x01\x02"),
            "Invalid PowerPoint ZIP directory"
        );
        let name_len = u16_at(header, 28);
        let name = directory
            .get(at + 46..at + 46 + name_len)
            .context("Truncated PowerPoint ZIP filename")?;
        ensure!(
            names.insert(name),
            "Duplicate part in PowerPoint ZIP directory"
        );
        at += 46 + name_len + u16_at(header, 30) + u16_at(header, 32);
    }
    ensure!(
        at == directory.len(),
        "Invalid PowerPoint ZIP directory length"
    );
    Ok((start, count))
}

fn u16_at(bytes: &[u8], at: usize) -> usize {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]) as usize
}

fn u32_at(bytes: &[u8], at: usize) -> u64 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as u64
}

pub(super) type Relationships = HashMap<String, Relationship>;

pub(super) struct Relationship {
    ty: String,
    pub part: Option<String>,
}

impl Relationship {
    pub fn is(&self, kind: &str) -> bool {
        [
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/",
            "http://schemas.microsoft.com/office/2007/relationships/",
        ]
        .iter()
        .any(|prefix| self.ty.strip_prefix(prefix) == Some(kind))
    }
}

// Resolve a package URI using '/' regardless of host OS. Only the archive index
// consumes this path. The media callback receives a separately sanitized leaf.
pub(super) fn resolve_part(owner: &str, target: &str) -> Option<String> {
    if target.is_empty() || target.len() > 2048 || target.contains(['?', '#', ':', '\\']) {
        return None;
    }
    let mut path: Vec<_> = if target.starts_with('/') {
        Vec::new()
    } else {
        owner.rsplit_once('/').map_or_else(Vec::new, |(dir, _)| {
            dir.split('/').map(str::to_owned).collect()
        })
    };
    let mut components = target
        .strip_prefix('/')
        .unwrap_or(target)
        .split('/')
        .peekable();
    while let Some(raw) = components.next() {
        let mut bytes = Vec::with_capacity(raw.len());
        let mut it = raw.bytes();
        while let Some(byte) = it.next() {
            bytes.push(if byte == b'%' {
                let high = (it.next()? as char).to_digit(16)?;
                let low = (it.next()? as char).to_digit(16)?;
                ((high << 4) | low) as u8
            } else {
                byte
            });
        }
        let component = String::from_utf8(bytes).ok()?;
        if component.contains(['/', '\\', ':', '?', '#']) || component.chars().any(char::is_control)
        {
            return None;
        }
        match component.as_str() {
            "" => return None,
            "." | ".." if components.peek().is_none() => return None,
            "." => {}
            ".." => {
                path.pop()?;
            }
            _ => path.push(component),
        }
    }
    (!path.is_empty()).then(|| path.join("/"))
}

#[derive(Default)]
pub(super) struct Node {
    pub bytes: std::ops::Range<usize>,
    pub name: String,
    attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
    pub text: String,
}

impl Node {
    pub fn is(&self, name: &str) -> bool {
        self.name == name
    }
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
    pub fn child(&self, name: &str) -> Option<&Node> {
        self.children.iter().find(|node| node.is(name))
    }
    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Node> {
        self.children.iter().filter(move |node| node.is(name))
    }
    pub fn find(&self, name: &str) -> Option<&Node> {
        self.child(name)
            .or_else(|| self.children.iter().find_map(|n| n.find(name)))
    }
    pub fn number(&self, key: &str) -> Option<i64> {
        self.attr(key)?.parse().ok()
    }
}

fn qualified(ns: ResolveResult<'_>, name: &str) -> Result<String> {
    let prefix = match ns {
        ResolveResult::Unbound => "",
        ResolveResult::Unknown(_) => bail!("Undeclared XML namespace prefix"),
        ResolveResult::Bound(uri) => match uri.as_ref() {
            "http://schemas.openxmlformats.org/presentationml/2006/main"
            | "http://purl.oclc.org/ooxml/presentationml/main" => "p:",
            "http://schemas.openxmlformats.org/drawingml/2006/main"
            | "http://purl.oclc.org/ooxml/drawingml/main" => "a:",
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            | "http://purl.oclc.org/ooxml/officeDocument/relationships" => "r:",
            "http://schemas.openxmlformats.org/package/2006/relationships" => "pkg:",
            "http://schemas.openxmlformats.org/package/2006/content-types" => "opc:",
            "http://schemas.openxmlformats.org/markup-compatibility/2006" => "mc:",
            "http://schemas.microsoft.com/office/powerpoint/2010/main" => "p14:",
            _ => "unknown:",
        },
    };
    Ok(format!("{prefix}{name}"))
}

pub(super) fn decode_xml(bytes: &[u8]) -> Result<std::borrow::Cow<'_, [u8]>> {
    let little = match bytes.get(..2) {
        Some([0xff, 0xfe]) => true,
        Some([0xfe, 0xff]) => false,
        _ => return Ok(bytes.into()),
    };
    ensure!(bytes.len() % 2 == 0, "Truncated UTF-16 XML");
    let words = bytes[2..].chunks_exact(2).map(|w| {
        if little {
            u16::from_le_bytes([w[0], w[1]])
        } else {
            u16::from_be_bytes([w[0], w[1]])
        }
    });
    let decoded = char::decode_utf16(words).collect::<std::result::Result<String, _>>()?;
    Ok(decoded.into_bytes().into())
}

fn parse_xml(bytes: &[u8]) -> Result<Node> {
    parse_utf8_xml(&decode_xml(bytes)?)
}

pub(super) fn parse_utf8_xml(bytes: &[u8]) -> Result<Node> {
    let mut reader = NsReader::from_reader(bytes);
    reader.config_mut().expand_empty_elements = true;
    let mut nodes = vec![Node::default()];
    let mut count = 0;
    loop {
        let start = reader.buffer_position() as usize;
        match reader.read_event()? {
            Event::Start(element) => {
                count += 1;
                ensure!(
                    count <= 60_000 && nodes.len() <= 64,
                    "PowerPoint XML exceeds structure limits"
                );
                let (ns, local) = reader.resolver().resolve_element(element.name());
                let mut node = Node {
                    name: qualified(ns, local.as_ref())?,
                    bytes: start..start,
                    ..Default::default()
                };
                for attr in element.attributes() {
                    let attr = attr?;
                    if attr.key.as_ref() == "xmlns" || attr.key.as_ref().starts_with("xmlns:") {
                        continue;
                    }
                    let (ns, local) = reader.resolver().resolve_attribute(attr.key);
                    ensure!(
                        node.attrs.len() < 128,
                        "PowerPoint XML element has too many attributes"
                    );
                    node.attrs.push((
                        qualified(ns, local.as_ref())?,
                        attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)?
                            .into_owned(),
                    ));
                }
                nodes.push(node);
            }
            Event::End(_) => {
                ensure!(nodes.len() > 1, "Unexpected closing XML tag");
                let mut node = nodes.pop().unwrap();
                node.bytes.end = reader.buffer_position() as usize;
                nodes.last_mut().unwrap().children.push(node);
            }
            Event::Text(value) => nodes
                .last_mut()
                .unwrap()
                .text
                .push_str(&value.xml10_content()),
            Event::CData(value) => nodes
                .last_mut()
                .unwrap()
                .text
                .push_str(&value.xml10_content()),
            Event::GeneralRef(value) => {
                let entity = if let Some(c) = value.resolve_char_ref()? {
                    ensure!(
                        matches!(c, '\t' | '\r' | '\n')
                            || (c >= ' ' && c != '\u{fffe}' && c != '\u{ffff}'),
                        "Invalid XML character"
                    );
                    c
                } else {
                    match &*value {
                        "amp" => '&',
                        "lt" => '<',
                        "gt" => '>',
                        "apos" => '\'',
                        "quot" => '"',
                        _ => bail!("Unsupported XML entity"),
                    }
                };
                nodes.last_mut().unwrap().text.push(entity);
            }
            Event::DocType(_) => bail!("PowerPoint XML cannot contain a document type declaration"),
            Event::Eof => break,
            _ => {}
        }
    }
    ensure!(nodes.len() == 1, "Unclosed XML tag");
    let mut root = nodes.pop().unwrap();
    ensure!(
        root.children.len() == 1 && root.text.trim().is_empty(),
        "PowerPoint XML must have a single root"
    );
    Ok(root.children.pop().unwrap())
}
