use ok_render::campaign::{CampaignLevel, CampaignProgress, LevelType, SecretLevelStatus};

#[test]
fn can_reload_secret_discovered_by_pinned_java_settings() {
    let path = scratch_file("secret-load");
    // Exact properties key produced by the real Java Settings.save pre-victory.
    std::fs::write(&path, "SECRET_LEVEL_STATUS1(string)=DISCOVERED\n").unwrap();
    let loaded = CampaignProgress::load(&path);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        loaded
            .unwrap()
            .secret_level_status(&CampaignLevel::new(LevelType::Secret, 1)),
        SecretLevelStatus::Discovered
    );
}

#[test]
fn java_secret_status_fallback_keeps_valid_legacy_rust_status() {
    let path = scratch_file("secret-mixed-load");
    let original = concat!(
        "SECRET_LEVEL_STATUS1(string)=DISCOVERED\n",
        "SECRET_LEVEL_STATUS1=IN_PROGRESS\n",
        "SECRET_LEVEL_STATUS2(string)=IN_PROGRESS\n",
        "SECRET_LEVEL_STATUS2=INVALID\n",
        "SECRET_LEVEL_STATUS3(bool)=true\n",
        "SECRET_LEVEL_STATUS4(string)=NOT_DISCOVED\n",
    );
    std::fs::write(&path, original).unwrap();
    let progress = CampaignProgress::load(&path).unwrap();
    let unchanged = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(unchanged, original, "reading must not rewrite progress");
    let status = |id| progress.secret_level_status(&CampaignLevel::new(LevelType::Secret, id));
    assert_eq!(status(1), SecretLevelStatus::InProgress);
    assert_eq!(status(2), SecretLevelStatus::InProgress);
    assert_eq!(status(3), SecretLevelStatus::NotDiscovered);
    assert_eq!(status(4), SecretLevelStatus::NotDiscovered);
}

fn scratch_file(purpose: &str) -> std::path::PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "openkeeper-{purpose}-{}-{unique}.properties",
        std::process::id()
    ))
}
