//! Shared with EngineTextureEntriesParityTest.java; no installed assets.
use ok_assets::textures::{EngineTexturesFile, TextureError};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn block(name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for row in include_str!("fixtures/engine_texture_entries.trace").lines() {
        let mut fields = row.split_ascii_whitespace();
        if fields.next() == Some(name) {
            let offset: usize = fields.next().unwrap().parse().unwrap();
            assert_eq!(offset, bytes.len());
            bytes.extend(fields.map(|hex| u8::from_str_radix(hex, 16).unwrap()));
        }
    }
    bytes
}

fn open(dat: Vec<u8>) -> Result<EngineTexturesFile, TextureError> {
    static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "ok-engine-entries-{}-{nonce}-{seq}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    let path = root.join("EngineTextures.dat");
    fs::write(path.with_extension("dir"), block("dir")).unwrap();
    fs::write(&path, dat).unwrap();
    let result = EngineTexturesFile::open(path);
    fs::remove_dir_all(root).unwrap();
    result
}

#[test]
fn separator_aliases_keep_the_last_entry_without_folding_case() {
    let textures = open(block("dat")).unwrap();
    let exact = textures
        .entries
        .iter()
        .find(|entry| entry.name == "A/TileMM0")
        .unwrap();
    assert_eq!(exact.res_x, 24);
    assert_eq!(exact.res_y, 8);
    assert_eq!(exact.data_start_location, 104);
    assert_eq!(exact.size, 8);
    assert_eq!((exact.s_res_x, exact.s_res_y), (7, 8));
    assert!(exact.alpha_flag);
    assert_eq!(textures.entries.len(), 4);
    assert_eq!(textures.entries[0].res_x, 16);
    // Rust callers iterate in file order. Keep the relative order of the
    // surviving rows, so the latest case-insensitive spelling still wins.
    let names: Vec<_> = textures
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, ["A/tileMM0", "Island", "A/TileMM0", "Tail"]);
}

#[test]
fn a_malformed_superseded_header_still_reports_the_original_error() {
    let mut dat = block("dat");
    dat[8..12].copy_from_slice(&4u32.to_le_bytes());
    assert!(matches!(
        open(dat),
        Err(TextureError::BadEntrySize { size: 4 })
    ));
}
