use ok_render::campaign::{CampaignLevel, CampaignProgress, LevelType, SecretLevelStatus};
use std::{fs, path::PathBuf, sync::atomic::{AtomicUsize, Ordering}};

struct ProgressFixture(PathBuf);

impl ProgressFixture {
    fn new(lines: &str) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("ok-secret-eligibility-{}-{n}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => break dir,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create synthetic progress directory: {e}"),
            }
        };
        let fixture = Self(dir);
        fs::write(fixture.file(), lines).unwrap();
        fixture
    }

    fn file(&self) -> PathBuf {
        self.0.join("openkeeper.properties")
    }
}

impl Drop for ProgressFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Match the menu's persistence gate: write only after a new discovery.
fn discover_and_save(progress: &mut CampaignProgress, from: &CampaignLevel) -> bool {
    if !progress.discover_secret_level(from) {
        return false;
    }
    progress.save().unwrap();
    true
}

#[test]
fn ineligible_sources_never_write_secret_progress() {
    // Java SecretLevels.getLocatedSecretLevel rejects kinds other than Level
    // and rejects variations before checking the level number.
    let cases = [
        CampaignLevel::new(LevelType::Secret, 5),
        CampaignLevel::new(LevelType::MPD, 7),
        CampaignLevel::with_variation(LevelType::Level, 10, "a"),
        CampaignLevel::with_variation(LevelType::Level, 13, "test-variation"),
        CampaignLevel::with_variation(LevelType::Level, 0, "lobby_map"),
        CampaignLevel::new(LevelType::Level, 8),
    ];
    let initial = "# unchanged if no save occurs\nOtherSetting=retain\n";
    let mut leaks = Vec::new();
    for source in cases {
        let fixture = ProgressFixture::new(initial);
        let mut progress = CampaignProgress::load(fixture.file()).unwrap();
        let discovered = discover_and_save(&mut progress, &source);
        let persisted = fs::read_to_string(fixture.file()).unwrap();
        if discovered || persisted != initial {
            leaks.push((source.file_name(), discovered, persisted));
        }
    }
    assert!(leaks.is_empty(), "ineligible sources changed secret progress: {leaks:?}");
}

#[test]
fn eligible_levels_discover_once_without_downgrading_existing_progress() {
    // An explicit empty variation is the same as absent in CampaignLevel.getVariation().
    let mapping = [
        (CampaignLevel::with_variation(LevelType::Level, 5, ""), 1),
        (CampaignLevel::new(LevelType::Level, 7), 2),
        (CampaignLevel::new(LevelType::Level, 10), 3),
        (CampaignLevel::new(LevelType::Level, 13), 4),
    ];
    for (source, n) in mapping {
        let secret = CampaignLevel::new(LevelType::Secret, n);
        let fixture = ProgressFixture::new("OtherSetting=retain\n");
        let mut progress = CampaignProgress::load(fixture.file()).unwrap();
        assert_eq!(progress.secret_level_status(&secret), SecretLevelStatus::NotDiscovered);
        assert!(discover_and_save(&mut progress, &source));
        let mut progress = CampaignProgress::load(fixture.file()).unwrap();
        assert_eq!(progress.secret_level_status(&secret), SecretLevelStatus::Discovered);
        assert_eq!(progress.get("OtherSetting"), Some("retain"));
        let after = fs::read(fixture.file()).unwrap();
        assert!(!discover_and_save(&mut progress, &source));
        assert_eq!(fs::read(fixture.file()).unwrap(), after);

        let initial = format!("# no save on rediscovery\nSECRET_LEVEL_STATUS{n}=IN_PROGRESS\n");
        let existing = ProgressFixture::new(&initial);
        let mut progress = CampaignProgress::load(existing.file()).unwrap();
        assert!(!discover_and_save(&mut progress, &source));
        assert_eq!(progress.secret_level_status(&secret), SecretLevelStatus::InProgress);
        assert_eq!(fs::read_to_string(existing.file()).unwrap(), initial);
    }
}
