//! Read the PowerPoint Document stream from a legacy Compound File (MS-CFB, MS-PPT).
//! The guard scans old edit revisions too, since Office may repair a damaged presentation.
use anyhow::{Context, Result, ensure};
use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

const END: u32 = 0xffff_fffe;
const FREE: u32 = 0xffff_ffff;
const MINI_CUTOFF: usize = 4096;
const MINI_SECTOR: usize = 64;
const LINKED: &str = "This legacy PowerPoint presentation contains linked media, files or active controls. Embed the linked content to use Exact look";

pub(super) fn check(path: &Path) -> Result<()> {
    let mut compound = Compound::open(File::open(path)?)?;
    let directory = compound.regular_stream(compound.directory, None)?;
    let root = directory
        .get(..128)
        .context("Missing legacy PowerPoint directory")?;
    ensure!(root[66] == 5, "Invalid legacy PowerPoint root directory");
    let find = |name: &str| -> Result<&[u8]> {
        let wide = name
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut matches = directory.chunks_exact(128).filter(|entry| {
            entry[66] == 2
                && short(entry, 64) as usize == wide.len()
                && entry[..wide.len()].eq_ignore_ascii_case(&wide)
        });
        let entry = matches
            .next()
            .with_context(|| format!("Missing {name} stream"))?;
        ensure!(matches.next().is_none(), "Ambiguous {name} stream");
        Ok(entry)
    };
    let user = compound.stream(find("Current User")?, root)?;
    ensure!(
        user.len() >= 20 && word(&user, 12) == 0xe391_c05f,
        "Encrypted or unreadable legacy PowerPoint presentations cannot use Exact look"
    );
    let doc = compound.stream(find("PowerPoint Document")?, root)?;
    let edit_offset = word(&user, 16) as usize;
    ensure!(
        doc.get(edit_offset..)
            .is_some_and(|data| data.len() >= 8 && short(data, 2) == 0x0ff5),
        "Invalid legacy PowerPoint edit record"
    );
    inspect_records(&doc, 0)
}

fn inspect_records(mut input: &[u8], depth: usize) -> Result<()> {
    ensure!(depth < 128, "Legacy PowerPoint record nesting is too deep");
    while !input.is_empty() {
        ensure!(input.len() >= 8, "Incomplete legacy PowerPoint record");
        let flags = short(input, 0);
        let kind = short(input, 2);
        let len = word(input, 4) as usize;
        let body = input[8..]
            .get(..len)
            .context("Invalid legacy PowerPoint record length")?;
        // Linked OLE, ActiveX, external video or audio, and encrypted records.
        ensure!(
            !matches!(
                kind,
                0x0fce | 0x0fee | 0x1005
                    ..=0x1007 | 0x100d | 0x100e | 0x1010 | 0x2ee6 | 0x2ee7 | 0x2f14
            ),
            "{LINKED}"
        );
        match kind {
            0x0400 => {
                ensure!(
                    body.len() >= 8 && word(body, 4) == 0,
                    "This legacy PowerPoint presentation contains macros"
                );
            }
            // PPDrawingGroup / PPDrawing store an OfficeArt tree in the record body.
            0x040b | 0x040c => inspect_records(body, depth + 1)?,
            // OfficeArt primary, secondary and tertiary shape properties.
            0xf00b | 0xf121 | 0xf122 => {
                let properties = body
                    .get(..usize::from(flags >> 4) * 6)
                    .context("Truncated legacy PowerPoint drawing properties")?;
                for property in properties.chunks_exact(6) {
                    // BLIP names and web-component properties can reference outside files.
                    let id = short(property, 0) & 0x3fff;
                    ensure!(
                        !matches!(
                            id,
                            261 | 272 | 391 | 449 | 1351 | 1415 | 1479 | 1543 | 1664..=1666
                        ),
                        "{LINKED}"
                    );
                }
            }
            _ if flags & 0xf == 0xf => inspect_records(body, depth + 1)?,
            _ => {}
        }
        input = &input[8 + len..];
    }
    Ok(())
}

struct Compound {
    file: File,
    sector_size: usize,
    sector_count: usize,
    fat: Vec<u32>,
    directory: u32,
    mini_fat: u32,
    mini_fat_count: usize,
}

impl Compound {
    fn open(mut file: File) -> Result<Self> {
        let mut header = [0; 512];
        file.read_exact(&mut header)?;
        ensure!(
            header[..8] == [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]
                && short(&header, 28) == 0xfffe
                && short(&header, 32) == 6
                && word(&header, 56) == MINI_CUTOFF as u32,
            "Expected a legacy PowerPoint Compound File"
        );
        let sector_size = match (short(&header, 26), short(&header, 30)) {
            (3, 9) => 512,
            (4, 12) => 4096,
            _ => anyhow::bail!("Unsupported legacy PowerPoint sector layout"),
        };
        let file_size = file.metadata()?.len();
        ensure!(
            file_size >= (sector_size * 3) as u64 && file_size % sector_size as u64 == 0,
            "Truncated legacy PowerPoint Compound File"
        );
        let sector_count = usize::try_from(file_size / sector_size as u64 - 1)?;
        let fat_count = word(&header, 44) as usize;
        let difat_count = word(&header, 72) as usize;
        ensure!(
            fat_count > 0 && fat_count <= sector_count && difat_count <= sector_count,
            "Invalid legacy PowerPoint sector allocation"
        );
        let mut this = Self {
            file,
            sector_size,
            sector_count,
            fat: Vec::new(),
            directory: word(&header, 48),
            mini_fat: word(&header, 60),
            mini_fat_count: word(&header, 64) as usize,
        };
        let mut ids = words(&header[76..])
            .filter(|id| *id != FREE)
            .collect::<Vec<_>>();
        let mut difat = word(&header, 68);
        let mut visited = HashSet::new();
        let mut sector = vec![0; sector_size];
        for _ in 0..difat_count {
            ensure!(visited.insert(difat), "Cyclic legacy PowerPoint FAT index");
            this.read_sector(difat, &mut sector)?;
            let last = sector_size - 4;
            ids.extend(words(&sector[..last]).filter(|id| *id != FREE));
            ensure!(
                ids.len() <= fat_count,
                "Invalid legacy PowerPoint FAT index"
            );
            difat = word(&sector, last);
        }
        ensure!(
            ids.len() == fat_count,
            "Missing legacy PowerPoint FAT sectors"
        );
        for id in ids {
            ensure!(visited.insert(id), "Duplicate legacy PowerPoint FAT sector");
            this.read_sector(id, &mut sector)?;
            this.fat.extend(words(&sector));
        }
        Ok(this)
    }

    fn read_sector(&mut self, id: u32, buffer: &mut [u8]) -> Result<()> {
        ensure!(
            (id as usize) < self.sector_count,
            "Invalid legacy PowerPoint sector location"
        );
        let offset = (u64::from(id) + 1) * self.sector_size as u64;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(buffer)?;
        Ok(())
    }

    fn regular_stream(&mut self, mut id: u32, size: Option<usize>) -> Result<Vec<u8>> {
        let mut result = Vec::new();
        let mut visited = HashSet::new();
        while id != END && size.is_none_or(|size| result.len() < size) {
            ensure!(visited.insert(id), "Cyclic legacy PowerPoint stream");
            let start = result.len();
            result.try_reserve(self.sector_size)?;
            result.resize(start + self.sector_size, 0);
            self.read_sector(id, &mut result[start..])?;
            id = *self
                .fat
                .get(id as usize)
                .context("Missing legacy PowerPoint FAT entry")?;
        }
        if let Some(size) = size {
            ensure!(
                result.len() >= size && id == END,
                "Invalid legacy PowerPoint stream length"
            );
            result.truncate(size);
        }
        Ok(result)
    }

    fn stream(&mut self, entry: &[u8], root: &[u8]) -> Result<Vec<u8>> {
        let id = word(entry, 116);
        let size = self.stream_size(entry)?;
        if size >= MINI_CUTOFF {
            return self.regular_stream(id, Some(size));
        }
        let mini_fat_size = self
            .mini_fat_count
            .checked_mul(self.sector_size)
            .context("Invalid legacy PowerPoint mini FAT size")?;
        let mini_fat = self.regular_stream(self.mini_fat, Some(mini_fat_size))?;
        let mini_stream = self.regular_stream(word(root, 116), Some(self.stream_size(root)?))?;
        let mut id = id as usize;
        let mut result = Vec::new();
        while result.len() < size {
            let start = id
                .checked_mul(MINI_SECTOR)
                .context("Invalid legacy PowerPoint mini sector")?;
            result.extend_from_slice(
                mini_stream
                    .get(start..)
                    .and_then(|tail| tail.get(..MINI_SECTOR))
                    .context("Invalid legacy PowerPoint mini stream")?,
            );
            let offset = id
                .checked_mul(4)
                .context("Invalid legacy PowerPoint mini FAT index")?;
            let entry = mini_fat
                .get(offset..)
                .and_then(|tail| tail.get(..4))
                .context("Missing legacy PowerPoint mini FAT entry")?;
            id = word(entry, 0) as usize;
        }
        ensure!(
            id == END as usize,
            "Invalid legacy PowerPoint mini stream length"
        );
        result.truncate(size);
        Ok(result)
    }

    fn stream_size(&self, entry: &[u8]) -> Result<usize> {
        let lower = u64::from(word(entry, 120));
        let upper = if self.sector_size == 4096 {
            u64::from(word(entry, 124)) << 32
        } else {
            0
        };
        Ok(usize::try_from(lower | upper)?)
    }
}

fn short(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn words(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes.chunks_exact(4).map(|item| word(item, 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(flags: u16, kind: u16, body: &[u8]) -> Vec<u8> {
        [
            flags.to_le_bytes().as_slice(),
            &kind.to_le_bytes(),
            &(body.len() as u32).to_le_bytes(),
            body,
        ]
        .concat()
    }

    fn compound_fixture(body: &[u8], encrypted: bool) -> Vec<u8> {
        let mut data = vec![0u8; 5 * 512];
        let (header, rest) = data.split_at_mut(512);
        let (fat, rest) = rest.split_at_mut(512);
        let (directory, rest) = rest.split_at_mut(512);
        let (mini_fat, mini_stream) = rest.split_at_mut(512);

        let put = |target: &mut [u8], offset, value: u32| {
            target[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        };

        header[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
        header[26..34].copy_from_slice(&[3, 0, 0xfe, 0xff, 9, 0, 6, 0]);
        header[76..].fill(255);
        for (offset, value) in [
            (44, 1),
            (48, 1),
            (56, 4096),
            (60, 2),
            (64, 1),
            (68, END),
            (76, 0),
        ] {
            put(header, offset, value);
        }
        fat.fill(255);
        mini_fat.fill(255);
        put(fat, 0, 0xffff_fffd);
        for index in [1, 2, 3] {
            put(fat, 4 * index, END);
        }
        put(mini_fat, 0, END);
        put(mini_fat, 4, END);

        let mut user = [0; 20];
        put(
            &mut user,
            12,
            if encrypted { 0xf3d1_c4df } else { 0xe391_c05f },
        );
        put(&mut user, 16, body.len() as u32);
        let doc = [body, record(0, 0x0ff5, &[]).as_slice()].concat();
        assert!(doc.len() <= 64);
        mini_stream[..20].copy_from_slice(&user);
        mini_stream[64..64 + doc.len()].copy_from_slice(&doc);

        for (index, name, kind, first, len) in [
            (0, "Root Entry", 5, 3, 128),
            (1, "Current User", 2, 0, user.len() as u32),
            (2, "PowerPoint Document", 2, 1, doc.len() as u32),
        ] {
            let entry = &mut directory[128 * index..128 * (index + 1)];
            let name = name
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            entry[..name.len()].copy_from_slice(&name);
            entry[64] = name.len() as u8;
            entry[66] = kind;
            put(entry, 116, first);
            put(entry, 120, len);
        }
        data
    }

    #[test]
    fn legacy_powerpoint_preflight_checks_encryption_links_and_macros() {
        let path =
            std::env::temp_dir().join(format!("church-show-fixture-{}.ppt", crate::doc::new_id()));
        let clean = record(15, 0x03e8, &[]);
        let links = record(15, 0x0409, &record(15, 0x0fce, &[]));
        let mut macro_body = [0; 12];
        macro_body[4] = 1;
        let macro_info = record(15, 0x03ff, &record(2, 0x0400, &macro_body));
        for (body, encrypted, accepted) in [
            (&clean, false, true),
            (&clean, true, false),
            (&links, false, false),
            (&macro_info, false, false),
        ] {
            std::fs::write(&path, compound_fixture(body, encrypted)).unwrap();
            assert_eq!(check(&path).is_ok(), accepted);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejects_an_external_picture_inside_an_officeart_drawing() {
        let props = record(0x13, 0xf00b, &[5, 1, 0, 0, 0, 0]);
        assert!(inspect_records(&record(0, 0x040c, &props), 0).is_err());
    }
}
