//! First-run DK2 folder selection with the native Windows folder picker.
#[cfg(windows)]
use std::ffi::OsString;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
#[cfg(windows)]
use std::path::Path;
use std::path::PathBuf;

use ok_core::{Config, ConfigError};
#[cfg(windows)]
use ok_core::DEFAULT_DK2_PATHS;
#[cfg(windows)]
use ok_render::campaign::CampaignProgress;
#[cfg(windows)]
use windows::core::{HRESULT, w};
#[cfg(windows)]
use windows::Win32::Foundation::ERROR_CANCELLED;
#[cfg(windows)]
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
#[cfg(windows)]
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    SIGDN_FILESYSPATH,
};

#[cfg(windows)]
const DK2_KEY: &str = "DungeonKeeperIIFolder";

#[cfg(windows)]
pub(crate) fn menu_install(explicit: Option<&Path>) -> Result<Option<Config>, String> {
    if let Some(path) = explicit {
        return Config::from_path(path).map(Some).map_err(|error| error.to_string());
    }

    let configured = std::env::var_os("DK2_PATH").map(PathBuf::from);
    let remembered = CampaignProgress::load_default().ok()
        .and_then(|profile| profile.get(DK2_KEY).filter(|path| !path.is_empty()).map(PathBuf::from));
    let java = std::env::current_dir().ok().and_then(|dir| super::saved_java_dk2_path(&dir));
    let detected = detect(configured.into_iter().chain(remembered).chain(java)
        .chain(DEFAULT_DK2_PATHS.iter().map(PathBuf::from)));
    if let Some(config) = detected {
        return Ok(Some(config));
    }

    select_install(
        || pick_folder().map_err(|error| {
            format!("Не удалось открыть выбор папки Dungeon Keeper 2: {error}")
        }),
        |error| ok_render::show_error(&error.to_string()),
        |config| {
            if let Err(error) = remember(&config.dk2_path) {
                eprintln!("Не удалось запомнить папку Dungeon Keeper 2: {error}");
            }
        },
    )
}

fn detect(paths: impl IntoIterator<Item = PathBuf>) -> Option<Config> {
    paths.into_iter().find_map(|path| Config::from_path(&path).ok())
}

fn select_install(
    mut pick: impl FnMut() -> Result<Option<PathBuf>, String>,
    mut report_invalid: impl FnMut(ConfigError),
    mut on_selected: impl FnMut(&Config),
) -> Result<Option<Config>, String> {
    loop {
        let Some(path) = pick()? else { return Ok(None) };
        match Config::from_path(&path) {
            Ok(config) => {
                on_selected(&config);
                return Ok(Some(config));
            }
            Err(error) => report_invalid(error),
        }
    }
}

#[cfg(windows)]
fn remember(path: &Path) -> std::io::Result<()> {
    let mut profile = CampaignProgress::load_default()?;
    let path = path.to_str().ok_or_else(|| std::io::Error::new(
        std::io::ErrorKind::InvalidData, "Путь не представим в файле настроек",
    ))?;
    profile.set(DK2_KEY, path);
    profile.save()
}

#[cfg(windows)]
fn pick_folder() -> windows::core::Result<Option<PathBuf>> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // The matching successful CoInitializeEx was called on this thread.
            unsafe { CoUninitialize() };
        }
    }
    // This runs on the app thread, before winit creates the game event loop.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _apartment = Apartment;
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
        dialog.SetTitle(w!("Выберите папку установленной Dungeon Keeper 2"))?;
        if let Err(error) = dialog.Show(None) {
            if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(error);
        }
        let path = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        // The shell owns the returned allocation until CoTaskMemFree.
        let path_value = OsString::from_wide(path.as_wide());
        CoTaskMemFree(Some(path.0.cast()));
        Ok(Some(PathBuf::from(path_value)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(name: &str) -> Self {
            let base = std::env::temp_dir().join(format!("openkeeper-setup-{}-{name}", std::process::id()));
            Self(base)
        }

        fn add_installation(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            let maps = path.join("Data/Editor/Maps");
            std::fs::create_dir_all(&maps).unwrap();
            std::fs::write(maps.join("FrontEnd3DLevel.kwd"), b"fixture marker").unwrap();
            path
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn detection_skips_stale_paths_without_overriding_the_first_valid_path() {
        let f = Fixture::new("detection");
        let first = f.add_installation("configured");
        let second = f.add_installation("fallback");
        assert_eq!(detect([first.clone(), second.clone()]).unwrap().dk2_path, first);
        assert_eq!(detect([f.0.join("stale-remembered"), second.clone()]).unwrap().dk2_path, second);
    }

    #[test]
    fn picker_retries_a_wrong_folder_and_only_remembers_a_valid_selection() {
        let f = Fixture::new("retry");
        let valid = f.add_installation("valid");
        let mut choices = [Some(f.0.join("wrong")), Some(valid.clone())].into_iter();
        let mut invalid = 0;
        let mut selected = Vec::new();
        let result = select_install(|| Ok(choices.next().unwrap()), |_| invalid += 1,
            |config| selected.push(config.dk2_path.clone())).unwrap().unwrap();
        assert_eq!(result.dk2_path, valid);
        assert_eq!(selected, vec![valid]);
        assert_eq!(invalid, 1);
    }

    #[test]
    fn cancelling_after_invalid_selection_never_remembers_a_folder() {
        let f = Fixture::new("cancel");
        let mut choices = [Some(f.0.join("wrong")), None].into_iter();
        let mut invalid = 0;
        let choice = select_install(|| Ok(choices.next().unwrap()), |_| invalid += 1,
            |_| panic!("a cancelled picker must not remember a folder")).unwrap();
        assert!(choice.is_none());
        assert_eq!(invalid, 1);
    }
}
