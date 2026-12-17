#![cfg(windows)]

use std::fs;
use std::process::Command;

#[test]
fn menu_asset_failure_returns_nonzero_before_window_creation() {
    // Data is enough for Config::from_path, but not for MenuAssets::load.
    let root = std::env::temp_dir().join(format!("ok-menu-startup-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("Data")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_openkeeper-rs"))
        .arg("--dk2")
        .arg(&root)
        .arg("menu")
        .output()
        .unwrap();
    fs::remove_dir(root.join("Data")).unwrap();
    fs::remove_dir(root).unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("FONT_FRONTEND14.bf4"), "{stderr}");
}
