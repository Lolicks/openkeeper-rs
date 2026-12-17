//! Byte-level coverage shared with ContainerPayloadsParityTest.java.
use ok_assets::textures::{Dk2TextureDecoder, EngineTexturesFile, TextureError};
use ok_assets::wad::{WadError, WadFile};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn block(name: &str) -> Vec<u8> {
    let mut bytes = Vec::new();
    for row in include_str!("fixtures/container_payloads.trace").lines() {
        let mut fields = row.split_ascii_whitespace();
        if fields.next() == Some(name) {
            assert_eq!(bytes.len(), fields.next().unwrap().parse::<usize>().unwrap());
            bytes.extend(fields.map(|hex| u8::from_str_radix(hex, 16).unwrap()));
        }
    }
    assert!(!bytes.is_empty(), "{name}");
    bytes
}

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ok-container-payloads-{}-{nonce}-{seq}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn wad_extraction_and_texture_pixels_match_shared_bytes() {
    let root = Scratch::new();
    let wad_path = root.0.join("sample.wad");
    fs::write(&wad_path, block("wad")).unwrap();
    let wad = WadFile::open(wad_path).unwrap();
    let dir_key = format!("Doc{}EngineTextures.dir", std::path::MAIN_SEPARATOR);
    let dat_key = format!("Doc{}EngineTextures.dat", std::path::MAIN_SEPARATOR);
    assert_eq!(wad.wad_file_entry_count(), 2);
    assert_eq!(
        wad.wad_file_entries().collect::<Vec<_>>(),
        [dir_key.as_str(), dat_key.as_str()]
    );
    assert_eq!(wad.get_file_data(&dir_key).unwrap(), block("dir"));
    assert_eq!(wad.get_file_data(&dat_key).unwrap(), block("dat"));

    let dir = wad.extract_file_data(&dir_key, &root.0).unwrap();
    let dat = wad.extract_file_data(&dat_key, &root.0).unwrap();
    assert_eq!(fs::read(dir).unwrap(), block("dir"));
    let tex_bytes = fs::read(&dat).unwrap();
    assert_eq!(tex_bytes, block("dat"));
    let file = EngineTexturesFile::open(dat).unwrap();
    assert_eq!(file.entries.len(), 2);

    for (name, width, palette) in [("Z/Leaf", 16, "leaf_argb"), ("Plate", 8, "plate_argb")] {
        let entry = file.entries.iter().find(|entry| entry.name == name).unwrap();
        let decoded = file
            .decode_texture(&tex_bytes, entry, &mut Dk2TextureDecoder::new())
            .unwrap();
        assert_eq!((decoded.width, decoded.height), (width, 8));
        let palette = block(palette);
        assert_eq!(decoded.pixels.len(), width as usize * 8);
        for (i, pixel) in decoded.pixels.iter().enumerate() {
            let lane = (i % width as usize) / 8 * 4;
            assert_eq!(
                pixel.to_be_bytes().as_slice(),
                &palette[lane..lane + 4],
                "{name} pixel {i}"
            );
        }
    }
}

#[test]
fn truncated_wad_member_is_rejected_when_read() {
    let root = Scratch::new();
    let mut bytes = block("wad");
    bytes.pop().unwrap();
    let path = root.0.join("truncated.wad");
    fs::write(&path, bytes).unwrap();
    let wad = WadFile::open(path).unwrap();
    let dat_key = format!("Doc{}EngineTextures.dat", std::path::MAIN_SEPARATOR);
    assert!(matches!(
        wad.get_file_data(&dat_key),
        Err(WadError::Io(err)) if err.kind() == ErrorKind::UnexpectedEof
    ));
}

#[test]
fn truncated_texture_payload_is_rejected_when_decoded() {
    let root = Scratch::new();
    let mut bytes = block("dat");
    bytes.pop().unwrap();
    let path = root.0.join("truncated.dat");
    fs::write(path.with_extension("dir"), block("dir")).unwrap();
    fs::write(&path, &bytes).unwrap();
    let file = EngineTexturesFile::open(path).unwrap();
    let plate = file.entries.iter().find(|entry| entry.name == "Plate").unwrap();
    assert!(matches!(
        file.decode_texture(&bytes, plate, &mut Dk2TextureDecoder::new()),
        Err(TextureError::TooShort { width: 8, height: 8 })
    ));
}
