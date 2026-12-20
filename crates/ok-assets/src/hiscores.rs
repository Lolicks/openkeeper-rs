//! Порт `HiScoresFile`/`HiScoresEntry` (OpenKeeper, GPL-3.0-or-later).
//!
//! HiScores.dat — записи без заголовка до конца файла:
//! `u32 score`, затем имя и уровень — по 32 UTF-16 code unit, строка
//! обрывается на первом нуле (readVaryingLengthStringUtf16).

use std::{collections::HashMap, io::Read, path::Path};

use crate::bytes::{decode_utf16_lossy, java_trim, ByteReader};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum HiScoresError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unexpected end of HiScores data")]
    Eof,
    #[error("unsupported or invalid OpenKeeper HiScores.okh data: {0}")]
    InvalidOkh(&'static str),
}

impl From<crate::bytes::UnexpectedEof> for HiScoresError {
    fn from(_: crate::bytes::UnexpectedEof) -> Self {
        HiScoresError::Eof
    }
}

/// Порт `HiScoresEntry`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HiScoresEntry {
    pub score: i32,
    pub name: String,
    pub level: String,
}

/// Порт `HiScoresFile`.
#[derive(Debug, Clone, Default)]
pub struct HiScoresFile {
    pub entries: Vec<HiScoresEntry>,
}

/// Порт `readVaryingLengthStringUtf16(length)`: прочитать `length` code unit,
/// обрезать по первому нулю, декодировать UTF-16LE.
fn read_varying_utf16(r: &mut ByteReader, length: usize) -> Result<String, crate::bytes::UnexpectedEof> {
    let bytes = r.read_bytes(length * 2)?;
    let units: Vec<u16> = bytes
        .as_chunks::<2>().0.iter()
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .take_while(|u| *u != 0)
        .collect();
    Ok(decode_utf16_lossy(&units))
}

impl HiScoresFile {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, HiScoresError> {
        Self::parse(&std::fs::read(path)?)
    }

    /// Use Java's current table if present, otherwise import DK II's DAT.
    /// Java locates HiScores.okh relative to its working directory.
    pub fn open_ranked(java_directory: &Path, dk2_root: &Path) -> Result<Vec<HiScoresEntry>, HiScoresError> {
        let path = java_directory.join("HiScores.okh");
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Self::open(dk2_root.join("Data/Settings/HiScores.dat"))
                    .map(Self::into_legacy_ranked);
            }
            Err(error) => return Err(error.into()),
        };
        let mut data = Vec::new();
        file.take((MAX_OKH_BYTES + 1) as u64).read_to_end(&mut data)?;
        let mut table = parse_okh(&data)?;
        // The exporter already wrote tie order. Java's reload uses a stable sort.
        table.entries.sort_by_key(|entry| std::cmp::Reverse(entry.score));
        table.entries.truncate(10);
        Ok(table.entries)
    }

    /// Original DAT entries are imported one at a time in Java; each new
    /// tie is inserted above existing ties before trimming to ten entries.
    pub fn into_legacy_ranked(mut self) -> Vec<HiScoresEntry> {
        self.entries.reverse();
        self.entries.sort_by_key(|entry| std::cmp::Reverse(entry.score));
        self.entries.truncate(10);
        self.entries
    }

    /// `HiScoresFile(Path)` — читает записи, пока есть данные.
    pub fn parse(data: &[u8]) -> Result<Self, HiScoresError> {
        let mut r = ByteReader::new(data);
        let mut entries = Vec::new();
        // Java читает до конца файла; неполная запись — исключение.
        while r.remaining() > 0 {
            let score = r.read_i32()?;
            let name = java_trim(&read_varying_utf16(&mut r, 32)?).to_string();
            let level = java_trim(&read_varying_utf16(&mut r, 32)?).to_string();
            entries.push(HiScoresEntry { score, name, level });
        }
        Ok(Self { entries })
    }
}

// Narrow reader for the two concrete Savables in OpenKeeper's HiScores.java.
// Layout: jMonkeyEngine v3.9.0-stable BinaryImporter / BinaryInputCapsule.
const MAX_OKH_BYTES: usize = 1024 * 1024;
// The official exporter keeps at most ten; allow generous room for old
// manually generated tables without multiplying allocations via repeated IDs.
const MAX_OKH_ENTRIES: usize = 128;
const MAX_OKH_STRING_BYTES: usize = 4096;
const TABLE_CLASS: &[u8] = b"toniarts.openkeeper.game.data.HiScores";
const ENTRY_CLASS: &[u8] = b"toniarts.openkeeper.game.data.HiScores$HiScoresEntry";
const TYPE_INT: u8 = 10;
const TYPE_STRING: u8 = 70;
const TYPE_LIST: u8 = 100;

fn be_u32(r: &mut ByteReader<'_>) -> Result<u32, HiScoresError> {
    Ok(u32::from_be_bytes(r.read_bytes(4)?.try_into().expect("four bytes")))
}

fn be_field(r: &mut ByteReader<'_>) -> Result<u32, HiScoresError> {
    let width = r.read_u8()?;
    Ok(match width {
        0..=4 => {
            let mut bytes = [0; 4];
            bytes[4 - width as usize..].copy_from_slice(r.read_bytes(width as usize)?);
            u32::from_be_bytes(bytes)
        }
        // jME special encodings for signed -1 (NULL) and -2 (DEFAULT).
        0xff => u32::MAX,
        0xfe => u32::MAX - 1,
        _ => return Err(HiScoresError::InvalidOkh("invalid compressed int width")),
    })
}

struct OkhClass<'a> {
    name: &'a [u8],
    fields: HashMap<u8, (u8, &'a [u8])>,
}

struct OkhFile<'a> {
    classes: HashMap<u8, OkhClass<'a>>,
    locations: HashMap<u32, usize>,
    objects: &'a [u8],
}

impl<'a> OkhFile<'a> {
    fn capsule(&self, id: u32, class: &[u8]) -> Result<(&OkhClass<'a>, ByteReader<'a>), HiScoresError> {
        let location = *self.locations.get(&id).ok_or(HiScoresError::InvalidOkh("object id"))?;
        let mut bytes = ByteReader::new(self.objects.get(location..).ok_or(HiScoresError::InvalidOkh("object offset"))?);
        let schema = self.classes.get(&bytes.read_u8()?)
            .filter(|schema| schema.name == class)
            .ok_or(HiScoresError::InvalidOkh("unexpected object class"))?;
        let length = be_u32(&mut bytes)? as usize;
        Ok((schema, ByteReader::new(bytes.read_bytes(length)?)))
    }

    fn table(&self, id: u32) -> Result<HiScoresFile, HiScoresError> {
        let (schema, mut data) = self.capsule(id, TABLE_CLASS)?;
        let field = schema.fields.get(&data.read_u8()?).copied();
        if field != Some((TYPE_LIST, b"entries".as_slice())) {
            return Err(HiScoresError::InvalidOkh("expected entries list"));
        }
        let size = be_field(&mut data)? as usize;
        // Every element needs at least one byte. Check before iterating.
        if size > MAX_OKH_ENTRIES || size > data.remaining() {
            return Err(HiScoresError::InvalidOkh("list size"));
        }
        let entries = (0..size)
            .map(|_| self.entry(be_field(&mut data)?))
            .collect::<Result<_, _>>()?;
        if data.remaining() != 0 {
            return Err(HiScoresError::InvalidOkh("trailing entries data"));
        }
        Ok(HiScoresFile { entries })
    }

    fn entry(&self, id: u32) -> Result<HiScoresEntry, HiScoresError> {
        let (schema, mut data) = self.capsule(id, ENTRY_CLASS)?;
        let mut entry = HiScoresEntry {
            score: 0, name: "OpenKeeper".into(), level: "1".into()
        };
        while data.remaining() > 0 {
            let field = schema.fields.get(&data.read_u8()?).copied()
                .ok_or(HiScoresError::InvalidOkh("unknown entry field alias"))?;
            match field {
                (TYPE_INT, b"score") => entry.score = be_field(&mut data)? as i32,
                (TYPE_STRING, b"name") => entry.name = okh_string(&mut data)?,
                (TYPE_STRING, b"level") => entry.level = okh_string(&mut data)?,
                _ => return Err(HiScoresError::InvalidOkh("unknown entry field")),
            }
        }
        Ok(entry)
    }
}

fn okh_string(data: &mut ByteReader<'_>) -> Result<String, HiScoresError> {
    let length = be_field(data)?;
    if length == u32::MAX {
        return Ok(String::new());
    }
    let length = length as usize;
    if length > MAX_OKH_STRING_BYTES {
        return Err(HiScoresError::InvalidOkh("entry string too large"));
    }
    Ok(String::from_utf8_lossy(data.read_bytes(length)?).into_owned())
}

fn parse_okh(data: &[u8]) -> Result<HiScoresFile, HiScoresError> {
    if data.len() > MAX_OKH_BYTES {
        return Err(HiScoresError::InvalidOkh("file too large"));
    }
    let mut r = ByteReader::new(data);
    if r.read_bytes(4)? != b"JME3" || be_u32(&mut r)? != 3 {
        return Err(HiScoresError::InvalidOkh("signature or version"));
    }
    let class_count = be_u32(&mut r)?;
    // A valid OpenKeeper table has one class when empty, otherwise two.
    // With fewer than 256 classes jME always uses a one-byte class alias.
    if !matches!(class_count, 1..=2) {
        return Err(HiScoresError::InvalidOkh("class count"));
    }
    let mut classes = HashMap::new();
    for _ in 0..class_count {
        let alias = r.read_u8()?;
        let hierarchy = usize::from(r.read_u8()?);
        r.skip(hierarchy * 4)?;
        let length = be_u32(&mut r)? as usize;
        let name = r.read_bytes(length)?;
        if name != TABLE_CLASS && name != ENTRY_CLASS {
            return Err(HiScoresError::InvalidOkh("unexpected class"));
        }
        let field_count = be_u32(&mut r)?;
        if field_count > 3 {
            return Err(HiScoresError::InvalidOkh("field count"));
        }
        let mut fields = HashMap::new();
        for _ in 0..field_count {
            let field_alias = r.read_u8()?;
            let kind = r.read_u8()?;
            let length = be_u32(&mut r)? as usize;
            let name = r.read_bytes(length)?;
            fields.insert(field_alias, (kind, name));
        }
        classes.insert(alias, OkhClass { name, fields });
    }

    let location_count = be_u32(&mut r)? as usize;
    if location_count > MAX_OKH_ENTRIES + 1 || location_count > r.remaining() / 8 {
        return Err(HiScoresError::InvalidOkh("object location count"));
    }
    let mut locations = HashMap::new();
    for _ in 0..location_count {
        let (id, offset) = (be_u32(&mut r)?, be_u32(&mut r)? as usize);
        if locations.insert(id, offset).is_some() {
            return Err(HiScoresError::InvalidOkh("duplicate object id"));
        }
    }
    if be_u32(&mut r)? != 1 {
        return Err(HiScoresError::InvalidOkh("root object count"));
    }
    let root = be_u32(&mut r)?;
    let objects = r.read_bytes(r.remaining())?;
    OkhFile { classes, locations, objects }.table(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16_fixed(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut units: Vec<u16> = text.encode_utf16().collect();
        units.resize(32, 0);
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    #[test]
    fn parses_entries_like_java() {
        let mut data = Vec::new();
        data.extend_from_slice(&1337i32.to_le_bytes());
        data.extend_from_slice(&utf16_fixed("Horny"));
        data.extend_from_slice(&utf16_fixed("Level 3"));
        data.extend_from_slice(&7i32.to_le_bytes());
        data.extend_from_slice(&utf16_fixed("Imp"));
        data.extend_from_slice(&utf16_fixed("Secret 1"));

        let file = HiScoresFile::parse(&data).unwrap();
        assert_eq!(file.entries.len(), 2);
        assert_eq!(file.entries[0].score, 1337);
        assert_eq!(file.entries[0].name, "Horny");
        assert_eq!(file.entries[0].level, "Level 3");
        assert_eq!(file.entries[1].score, 7);
        assert_eq!(file.entries[1].name, "Imp");
    }

    #[test]
    fn legacy_import_puts_later_ties_first_at_the_cutoff() {
        let entry = |number: usize| HiScoresEntry {
            score: if number == 0 { 200 } else { 100 },
            name: number.to_string(),
            level: "Level 1".into(),
        };
        let ranked = HiScoresFile { entries: (0..12).map(entry).collect() }.into_legacy_ranked();
        let names: Vec<&str> = ranked.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["0", "11", "10", "9", "8", "7", "6", "5", "4", "3"]);
    }

    // Build bytes of a JME3 table in the BinaryExporter v3 layout. Class
    // and location maps deliberately do not follow object/alias order.
    fn fixture_okh(root: &[u8], entries: &[&[u8]]) -> Vec<u8> {
        fn u32be(out: &mut Vec<u8>, number: u32) {
            out.extend(number.to_be_bytes());
        }
        fn string(out: &mut Vec<u8>, value: &[u8]) {
            u32be(out, value.len() as u32);
            out.extend(value);
        }
        let mut out = b"JME3".to_vec();
        u32be(&mut out, 3);
        u32be(&mut out, if entries.is_empty() { 1 } else { 2 });
        if !entries.is_empty() {
            out.extend([2, 1]);
            u32be(&mut out, 0);
            string(&mut out, ENTRY_CLASS);
            u32be(&mut out, 3);
            for (alias, kind, name) in [
                (2, TYPE_STRING, b"level".as_slice()),
                (0, TYPE_INT, b"score".as_slice()),
                (1, TYPE_STRING, b"name".as_slice()),
            ] {
                out.extend([alias, kind]);
                string(&mut out, name);
            }
        }
        out.extend([1, 1]);
        u32be(&mut out, 0);
        string(&mut out, TABLE_CLASS);
        u32be(&mut out, 1);
        out.extend([0, TYPE_LIST]);
        string(&mut out, b"entries");

        let mut objects = Vec::new();
        objects.push(1);
        string(&mut objects, root);
        let mut locations = vec![(1, 0)];
        for (index, entry) in entries.iter().enumerate() {
            locations.push(((index + 2) as u32, objects.len() as u32));
            objects.push(2);
            string(&mut objects, entry);
        }
        u32be(&mut out, locations.len() as u32);
        for (id, location) in locations.into_iter().rev() {
            u32be(&mut out, id);
            u32be(&mut out, location);
        }
        u32be(&mut out, 1);
        u32be(&mut out, 1);
        out.extend(objects);
        out
    }

    #[test]
    fn reads_jme_score_cards_and_default_fields() {
        let name = "Даша";
        let entry = [0, 2, 0x12, 0x34, 1, 1, name.len() as u8]
            .into_iter().chain(name.bytes()).collect::<Vec<_>>();
        let negative = [0, 0xfe, 2, 1, 3, b'M', b'P', b'D'];
        let fixture = fixture_okh(&[0, 1, 2, 1, 2, 1, 3], &[&entry, &negative]);
        let parsed = parse_okh(&fixture).unwrap();
        assert_eq!(parsed.entries, [
            HiScoresEntry { score: 0x1234, name: name.into(), level: "1".into() },
            HiScoresEntry { score: -2, name: "OpenKeeper".into(), level: "MPD".into() },
        ]);
        for length in 0..fixture.len() {
            assert!(parse_okh(&fixture[..length]).is_err());
        }
        assert!(parse_okh(&fixture_okh(&[0, 0], &[])).unwrap().entries.is_empty());
    }

    #[test]
    fn rejects_excessive_reference_counts_and_strings_before_materializing_them() {
        // Repeated references to one stored object cannot expand arbitrarily.
        let mut root = vec![0, 1, (MAX_OKH_ENTRIES + 1) as u8];
        for _ in 0..=MAX_OKH_ENTRIES {
            root.extend([1, 2]);
        }
        assert!(matches!(
            parse_okh(&fixture_okh(&root, &[&[]])),
            Err(HiScoresError::InvalidOkh("list size"))
        ));

        let length = (MAX_OKH_STRING_BYTES + 1) as u16;
        let mut entry = vec![1, 2];
        entry.extend(length.to_be_bytes());
        entry.resize(4 + length as usize, b'x');
        assert!(matches!(
            parse_okh(&fixture_okh(&[0, 1, 1, 1, 2], &[&entry])),
            Err(HiScoresError::InvalidOkh("entry string too large"))
        ));
    }

    #[test]
    fn current_okh_overrides_original_dat_and_keeps_stored_ties() {
        let root = std::env::temp_dir().join(format!("ok-score-formats-{}", std::process::id()));
        let folder = root.join("Data/Settings");
        std::fs::create_dir_all(&folder).unwrap();
        let old_file = folder.join("HiScores.dat");
        let dat: Vec<u8> = 50i32.to_le_bytes().into_iter()
            .chain(utf16_fixed("Original")).chain(utf16_fixed("1")).collect();
        std::fs::write(old_file, dat).unwrap();
        assert_eq!(HiScoresFile::open_ranked(&root, &root).unwrap()[0].name, "Original");

        let current = fixture_okh(&[0, 1, 2, 1, 3, 1, 2], &[
            &[0, 1, 100, 1, 1, 1, b'A'],
            &[0, 1, 100, 1, 1, 1, b'B'],
        ]);
        std::fs::write(root.join("HiScores.okh"), current).unwrap();
        let names: Vec<_> = HiScoresFile::open_ranked(&root, &root).unwrap()
            .into_iter().map(|entry| entry.name).collect();
        assert_eq!(names, ["B", "A"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn partial_entry_is_an_error_like_java() {
        // Java readVaryingLengthStringUtf16 бросает исключение на нехватке байт.
        assert!(HiScoresFile::parse(&[0u8; 10]).is_err());
        assert!(HiScoresFile::parse(&[0u8; 70]).is_err());
    }
}
