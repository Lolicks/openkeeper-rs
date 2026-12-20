//! Player-visible error paths that do not require a working D3D device.

use std::io;
use std::path::Path;

pub(crate) const STARTUP_ERROR_FILE: &str = "OPENKEEPER_STARTUP_ERROR_FILE";
/// Reserved for a real result when the child cannot write the result file.
pub(crate) const RESULT_WON_EXIT: u8 = 24;
pub(crate) const RESULT_LOST_EXIT: u8 = 25;

/// Used only with unique, per-launch files in a directory chosen by the menu.
pub(crate) fn publish(path: &Path, text: &str) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_os_string();
    temporary.push(".writing");
    let temporary = std::path::PathBuf::from(temporary);
    std::fs::write(&temporary, text)?;
    let result = std::fs::rename(&temporary, path);
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result
}

#[cfg(windows)]
pub fn show_error(message: &str) {
    use windows::core::PCWSTR;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    log::error!("{message}");
    let message: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    let title: Vec<u16> = "OpenKeeper-rs".encode_utf16().chain(std::iter::once(0)).collect();
    // Both strings are NUL-terminated and live throughout this synchronous call.
    unsafe {
        let _ = MessageBoxW(None, PCWSTR(message.as_ptr()), PCWSTR(title.as_ptr()), MB_OK | MB_ICONERROR);
    }
}

/// Launcher-owned game windows report failure back to the still-visible menu.
/// Standalone launches (or failed side-channel writes) use a native dialog.
#[cfg(windows)]
pub fn report_level_startup_failure(message: &str) {
    if let Some(path) = std::env::var_os(STARTUP_ERROR_FILE) {
        match publish(Path::new(&path), message) {
            Ok(()) => {
                log::error!("{message}");
                return;
            }
            Err(error) => log::error!("ошибка передачи причины запуска в меню: {error}"),
        }
    }
    show_error(message);
}
