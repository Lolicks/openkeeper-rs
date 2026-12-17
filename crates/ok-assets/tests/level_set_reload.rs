//! KWD catalog reload regression tests. The first scenario is shared with Java.
use ok_assets::kwd::{KwdError, KwdFile};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

fn block(name: &str, size: usize) -> Vec<u8> {
    let mut bytes = vec![0; size];
    for line in include_str!("fixtures/level_set_reload.trace").lines() {
        let mut fields = line.split_ascii_whitespace();
        if fields.next() == Some(name) {
            let offset: usize = fields.next().unwrap().parse().unwrap();
            for (i, value) in fields.enumerate() {
                bytes[offset + i] = value.parse().unwrap();
            }
        }
    }
    bytes
}

fn write_level_fixture() -> (PathBuf, KwdFile) {
    static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "ok-reload-{}-{nonce}-{sequence}",
        std::process::id()
    ));
    fs::create_dir(&root).unwrap();
    let level = root.join("level.kwd");
    fs::write(&level, block("level", 25883)).unwrap();
    fs::write(root.join("map.kld"), block("map", 40)).unwrap();
    fs::write(root.join("base.kwd"), []).unwrap();
    let kwd = KwdFile::load(level).unwrap();
    (root, kwd)
}

#[test]
fn load_level_set_retries_after_error_but_does_not_replay_success() {
    let (root, mut kwd) = write_level_fixture();

    // A missing final catalog must not mark the set as loaded.
    assert_missing(kwd.load_level_set(&root));
    fs::write(root.join("doors.kld"), block("door", 84).repeat(2)).unwrap();
    kwd.load_level_set(&root).unwrap();
    assert_eq!(kwd.things.as_ref().unwrap().len(), 2);

    // Two legitimate sections survive, but a second load must not append two more.
    kwd.load_level_set(&root).unwrap();
    assert_eq!(kwd.things.as_ref().unwrap().len(), 2);
    fs::remove_dir_all(&root).unwrap();
    kwd.load_level_set(&root).expect("no I/O after success");
    assert_eq!(kwd.things.as_ref().unwrap().len(), 2);
}

fn assert_missing(result: Result<(), KwdError>) {
    assert!(
        matches!(&result, Err(KwdError::Io(e)) if e.kind() == ErrorKind::NotFound),
        "expected missing catalog, got {result:?}"
    );
}

#[test]
fn only_an_installed_level_reopens_the_merge_on_the_same_paths() {
    let (root, mut kwd) = write_level_fixture();
    let doors = root.join("doors.kld");
    fs::write(&doors, block("door", 84)).unwrap();
    kwd.load_level_set(&root).unwrap();
    assert_eq!(kwd.things.as_ref().unwrap().len(), 1);

    // Explicit overlay still merges, but must not reopen the completed level set.
    kwd.load_file(&doors).unwrap();
    assert_eq!(kwd.things.as_ref().unwrap().len(), 2);
    fs::remove_file(&doors).unwrap();
    kwd.load_level_set(&root).unwrap();

    let level_b = root.join("level-b.kwd");
    let mut replacement = block("level", 25883);
    replacement[56] = b'B'; // name in UTF-16LE; deliberately keep the same catalog paths
    replacement[25659] = 0;
    fs::write(&level_b, replacement.as_slice()).unwrap();
    assert!(matches!(
        kwd.load_file(&level_b),
        Err(KwdError::LevelCorrupted(0))
    ));
    kwd.load_level_set(&root).unwrap(); // No replacement was installed.

    replacement[25659] = 222;
    fs::write(&level_b, replacement).unwrap();
    kwd.load_file(&level_b).unwrap();
    assert_eq!(kwd.level.as_ref().unwrap().name, "B");
    assert_missing(kwd.load_level_set(&root));

    // Replacing LEVEL is an overlay, not creating a fresh KwdFile.
    fs::write(doors, block("door", 84)).unwrap();
    kwd.load_level_set(&root).unwrap();
    assert_eq!(kwd.things.as_ref().unwrap().len(), 3);
    kwd.load_level_set(&root).unwrap();
    assert_eq!(kwd.things.as_ref().unwrap().len(), 3);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn edits_to_the_public_catalog_paths_or_base_are_not_cached_as_success() {
    let (root, mut kwd) = write_level_fixture();
    fs::write(root.join("doors.kld"), block("door", 84)).unwrap();
    kwd.load_level_set(&root).unwrap();
    kwd.level.as_mut().unwrap().paths[2].path = "alternate.kld".to_string();
    assert_missing(kwd.load_level_set(&root));

    fs::write(root.join("alternate.kld"), block("door", 84)).unwrap();
    kwd.load_level_set(&root).unwrap();
    let alternate_root = root.join("other-root");
    fs::create_dir(&alternate_root).unwrap();
    assert_missing(kwd.load_level_set(&alternate_root));
    fs::remove_dir_all(root).unwrap();
}
