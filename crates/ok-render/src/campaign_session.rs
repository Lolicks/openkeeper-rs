//! Shared profile handoff between MenuApp and the one level process it owns.
//! The menu yields writes until that child is proven to have exited.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use ok_game::world::{
    GameEvent, GameEventEntity, GameEventListener, GameEventListenerRef, GameEventType, ThingFlag,
};

use crate::campaign::{CampaignLevel, CampaignProgress, LevelType};

const PROFILE_ENV: &str = "OPENKEEPER_MENU_PROFILE";
const CAMPAIGN_ENV: &str = "OPENKEEPER_MENU_CAMPAIGN";
const LOCATE_HIDDEN_LAND: i32 = 129;

#[derive(Clone, Debug)]
pub(crate) struct LevelProfile {
    path: PathBuf,
    campaign: Option<CampaignLevel>,
}

impl LevelProfile {
    #[cfg(windows)]
    pub(crate) fn menu_path() -> io::Result<PathBuf> {
        let path = CampaignProgress::default_path()
            .unwrap_or_else(|| PathBuf::from("openkeeper.properties"));
        // Anchor once in the parent, without requiring the profile to exist.
        std::path::absolute(path)
    }

    pub(crate) fn for_launch(path: &Path, level: &CampaignLevel) -> io::Result<Self> {
        let campaign = CampaignProgress::located_secret_level(level).map(|_| level.clone());
        Self::new(path.to_path_buf(), campaign)
    }

    fn new(path: PathBuf, campaign: Option<CampaignLevel>) -> io::Result<Self> {
        if !path.is_absolute() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Menu profile path must be absolute"));
        }
        Ok(Self { path, campaign })
    }

    pub(crate) fn configure(&self, child: &mut Command) {
        child.env(PROFILE_ENV, &self.path).env_remove(CAMPAIGN_ENV);
        if let Some(level) = &self.campaign {
            child.env(CAMPAIGN_ENV, level.level.to_string());
        }
    }

    #[cfg(windows)]
    pub(crate) fn from_environment() -> io::Result<Option<Self>> {
        Self::from_handoff(std::env::var_os(PROFILE_ENV), std::env::var_os(CAMPAIGN_ENV))
    }

    fn from_handoff(path: Option<OsString>, level: Option<OsString>) -> io::Result<Option<Self>> {
        let Some(path) = path else { return Ok(None) };
        let campaign = level.and_then(|level| level.to_str()?.parse::<u8>().ok())
            .map(|level| CampaignLevel::new(LevelType::Level, level))
            .filter(|level| CampaignProgress::located_secret_level(level).is_some());
        Self::new(path.into(), campaign).map(Some)
    }

    pub(crate) fn load(&self) -> io::Result<CampaignProgress> {
        CampaignProgress::load(&self.path)
    }

    pub(crate) fn startup_settings(&self) -> crate::menu::MenuSettings {
        match self.load() {
            Ok(progress) => crate::menu::MenuSettings::load(&progress),
            Err(error) => {
                log::warn!("уровень: не удалось прочитать профиль от меню: {error}");
                crate::menu::MenuSettings::load(&CampaignProgress::new(&self.path))
            }
        }
    }

    pub(crate) fn save_sound_settings(&self, settings: &crate::menu::MenuSettings) -> io::Result<()> {
        let mut progress = self.load()?;
        settings.save(&mut progress);
        self.save(&progress)
    }

    fn save(&self, progress: &CampaignProgress) -> io::Result<()> {
        self.save_with_replace(progress, |from, to| fs::rename(from, to))
    }

    fn save_with_replace(
        &self,
        progress: &CampaignProgress,
        replace: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> io::Result<()> {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};
        static NEXT: AtomicU64 = AtomicU64::new(0);

        // Keep an existing symlink; reject a dangling one. The temporary
        // file belongs beside the actual destination, on the same volume.
        let target = match fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.file_type().is_symlink() => fs::canonicalize(&self.path)?,
            Ok(_) => self.path.clone(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => self.path.clone(),
            Err(error) => return Err(error),
        };
        let permissions = match fs::metadata(&target) {
            Ok(meta) if meta.is_file() => {
                // Preserve the ordinary write-permission check without
                // truncating the current file.
                fs::OpenOptions::new().write(true).open(&target)?;
                Some(meta.permissions())
            }
            Ok(_) => return Err(io::Error::new(io::ErrorKind::InvalidInput, "Profile is not a file")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        let parent = target.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Profile has no parent"))?;
        fs::create_dir_all(parent)?;
        let clock = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let ordinal = NEXT.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".openkeeper-profile-{}-{clock}-{ordinal}.tmp", std::process::id()));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        let written = (|| {
            if let Some(permissions) = permissions {
                file.set_permissions(permissions)?;
            }
            file.write_all(progress.to_properties().as_bytes())?;
            file.sync_all()
        })();
        drop(file);
        // A stop can kill the child during this write. Never truncate or
        // unlink the live profile before the one same-volume replacement.
        let result = written.and_then(|()| replace(&temporary, &target));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    pub(crate) fn discovery_listener(&self) -> Option<GameEventListenerRef> {
        self.campaign.as_ref()?;
        Some(Arc::new(Mutex::new(SecretDiscovery(self.clone()))))
    }
}

struct SecretDiscovery(LevelProfile);

impl GameEventListener for SecretDiscovery {
    fn on_game_event(&mut self, event: &GameEvent) {
        if event.event_type != GameEventType::SpecialActivated
            || event.subject_kind != Some(ThingFlag::Object)
            || event.subject_id != LOCATE_HIDDEN_LAND
            || !matches!(event.entity, Some(GameEventEntity::Object(_)))
        {
            return;
        }
        let Some(level) = self.0.campaign.as_ref() else { return };
        let save = (|| -> io::Result<()> {
            // Do not reuse a startup settings snapshot or default after an
            // I/O error. Pause Apply can have changed the same profile.
            let mut progress = self.0.load()?;
            if progress.discover_secret_level(level) {
                self.0.save(&progress)?;
            }
            Ok(())
        })();
        if let Err(error) = save {
            log::error!("Could not save the discovered secret level: {error}");
        }
    }
}

// Keep the actual child handle (and therefore the profile lease) on every
// uncertain result. The small interface also makes the failure paths testable
// without a window or a subprocess.
pub(crate) trait ManagedChild {
    fn exited(&mut self) -> io::Result<bool>;
    fn kill(&mut self) -> io::Result<()>;
    fn wait(&mut self) -> io::Result<()>;
}

pub(crate) fn take_exited<C: ManagedChild>(slot: &mut Option<C>) -> io::Result<Option<C>> {
    if let Some(child) = slot.as_mut() {
        if child.exited()? {
            return Ok(slot.take());
        }
    }
    Ok(None)
}

pub(crate) fn stop_and_take<C: ManagedChild>(slot: &mut Option<C>) -> io::Result<Option<C>> {
    // A successful poll is already proof. An error is not proof that the
    // process is gone, but a requested stop can still succeed.
    if let Ok(Some(child)) = take_exited(slot) {
        return Ok(Some(child));
    }
    let Some(child) = slot.as_mut() else { return Ok(None) };
    if let Err(error) = child.kill() {
        // It may have exited between poll and kill; do not block waiting
        // for a process we could not stop and cannot prove exited.
        return match take_exited(slot) {
            Ok(Some(child)) => Ok(Some(child)),
            _ => Err(error),
        };
    }
    child.wait()?;
    Ok(slot.take())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::catalog::{object_flag, GameObject, Player};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{ObjectThing, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};
    use ok_game::world::{ObjectInteractOutcome, World, WorldObjectId};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct ProfileFixture(PathBuf);

    impl ProfileFixture {
        fn new() -> Self {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let clock = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "ok-managed-secret-{}-{clock}-{sequence}", std::process::id()
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn path(&self) -> PathBuf {
            std::path::absolute(self.0.join("profile").join("openkeeper.properties")).unwrap()
        }
    }

    impl Drop for ProfileFixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn game_world() -> (KwdFile, World) {
        let thing = |object_id, x, player_id| Thing::Object(ObjectThing {
            object_id, pos_x: x, player_id, ..ObjectThing::default()
        });
        let terrain = Terrain { terrain_id: 1, flags: terrain_flag::OWNABLE, ..Terrain::default() };
        let tile = |player_id| Tile {
            terrain_id: 1, player_id, bridge: BridgeTerrainType::None, unknown: 0,
        };
        let object = |object_id| GameObject {
            object_id, flags: object_flag::OBJECT_TYPE_SPECIAL, ..GameObject::default()
        };
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap { width: 2, height: 1, tiles: vec![tile(3), tile(4)] }),
            terrain_tiles: Some([(1, terrain)].into()),
            players: Some([3, 4].map(|id| (id, Player { player_id: id, ..Player::default() })).into()),
            objects: Some([(128, object(128)), (129, object(129))].into()),
            things: Some(vec![thing(129, 1, 4), thing(128, 0, 3), thing(129, 0, 3), thing(129, 0, 3)]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3, 4]).unwrap();
        (kwd, world)
    }

    fn find_objects(world: &World, kind: u8, owner: u8) -> Vec<WorldObjectId> {
        world.objects().filter(|(_, object)| object.object_id == kind && object.owner_id == owner)
            .map(|(id, _)| id).collect()
    }

    #[test]
    fn discovery_is_saved_only_on_actual_activation_in_the_bound_profile() {
        let profile = ProfileFixture::new();
        let other = ProfileFixture::new();
        let path = profile.path();
        let level = CampaignLevel::new(LevelType::Level, 7);
        let launch = LevelProfile::for_launch(&path, &level).unwrap();
        assert!(!path.exists(), "preparing launch does not discover a secret");
        let mut cmd = Command::new("fixture-child");
        launch.configure(&mut cmd);
        let env = |key: &str| cmd.get_envs().find(|(k, _)| *k == std::ffi::OsStr::new(key))
            .and_then(|(_, value)| value.map(OsString::from));
        let child = LevelProfile::from_handoff(env(PROFILE_ENV), env(CAMPAIGN_ENV)).unwrap().unwrap();
        assert_eq!(child.path, path);
        let mut parent_snapshot = child.load().unwrap();
        assert!(!path.exists());

        // Simulate an actual Pause Apply persistence before activation.
        let mut initial = child.load().unwrap();
        initial.set("SECRET_LEVEL_STATUS2", "NOT_DISCOVED");
        initial.set("KEEP(string)", "unrelated");
        let mut settings = crate::menu::MenuSettings::load(&initial);
        settings.master_volume = 0.75;
        initial.save().unwrap();
        child.save_sound_settings(&settings).unwrap();
        let before = fs::read(&path).unwrap();

        let (kwd, mut world) = game_world();
        world.add_game_event_listener(child.discovery_listener().unwrap());
        let wrong = find_objects(&world, 129, 4)[0];
        let heal = find_objects(&world, 128, 3)[0];
        let secrets = find_objects(&world, 129, 3);
        assert_eq!(world.interact_object_by_id(&kwd, 3, wrong), ObjectInteractOutcome::None);
        assert_eq!(world.interact_object_by_id(&kwd, 3, heal), ObjectInteractOutcome::Consumed);
        assert_eq!(fs::read(&path).unwrap(), before);

        assert_eq!(world.interact_object_by_id(&kwd, 3, secrets[0]), ObjectInteractOutcome::Consumed);
        // No render/audio tick, result file or child exit needed.
        let saved = child.load().unwrap();
        assert_eq!(saved.get("SECRET_LEVEL_STATUS2(string)"), Some("DISCOVERED"));
        assert_eq!(saved.get("SECRET_LEVEL_STATUS2"), None);
        assert_eq!(saved.get("KEEP(string)"), Some("unrelated"));
        assert_eq!(crate::menu::MenuSettings::load(&saved).master_volume, 0.75);
        assert!(!other.path().exists());

        settings.master_volume = 0.5;
        child.save_sound_settings(&settings).unwrap();
        let mut after_pause = fs::read(&path).unwrap();
        after_pause.extend_from_slice(b"# a repeated activation must not rewrite this\n");
        fs::write(&path, &after_pause).unwrap();
        assert_eq!(world.interact_object_by_id(&kwd, 3, secrets[1]), ObjectInteractOutcome::Consumed);
        assert_eq!(fs::read(&path).unwrap(), after_pause);
        let events = world.take_game_events();
        assert_eq!(events.iter().filter(|event| event.event_type == GameEventType::SpecialActivated
            && event.subject_id == LOCATE_HIDDEN_LAND).count(), 2, "presentation consumer still sees both activations");
        assert!(parent_snapshot.get("SECRET_LEVEL_STATUS2(string)").is_none());
        let (latest, settings) = crate::menu::read_menu_profile(parent_snapshot.path()).unwrap();
        parent_snapshot = latest;
        assert_eq!(parent_snapshot.get("SECRET_LEVEL_STATUS2(string)"), Some("DISCOVERED"));
        assert_eq!(settings.master_volume, 0.5);
    }

    #[test]
    fn non_campaign_launch_has_no_discovery_identity_and_handoff_is_absolute() {
        let profile = ProfileFixture::new();
        for level in [
            CampaignLevel::with_variation(LevelType::Level, 7, "a"),
            CampaignLevel::with_variation(LevelType::Level, 0, "Level7"),
            CampaignLevel::new(LevelType::MPD, 7),
            CampaignLevel::new(LevelType::Secret, 2),
        ] {
            let launch = LevelProfile::for_launch(&profile.path(), &level).unwrap();
            assert!(launch.discovery_listener().is_none());
            let mut cmd = Command::new("fixture-child");
            cmd.env(CAMPAIGN_ENV, "7");
            launch.configure(&mut cmd);
            assert_eq!(cmd.get_envs().find(|(k, _)| *k == std::ffi::OsStr::new(CAMPAIGN_ENV)).unwrap().1, None);
        }
        assert!(LevelProfile::from_handoff(None, Some("7".into())).unwrap().is_none());
        let lobby = CampaignLevel::with_variation(LevelType::Level, 0, "Level7");
        let unmanaged = LevelProfile::for_launch(&profile.path(), &lobby).unwrap();
        let (kwd, mut world) = game_world();
        if let Some(listener) = unmanaged.discovery_listener() {
            world.add_game_event_listener(listener);
        }
        let id = find_objects(&world, 129, 3)[0];
        assert_eq!(world.interact_object_by_id(&kwd, 3, id), ObjectInteractOutcome::Consumed);
        assert!(!profile.path().exists());
        assert!(LevelProfile::from_handoff(Some("relative/openkeeper.properties".into()), Some("7".into())).is_err());
    }

    #[test]
    fn known_typed_status_survives_conflicting_legacy_alias_and_reset_replaces_both() {
        let profile = ProfileFixture::new();
        let path = profile.path();
        let level = CampaignLevel::new(LevelType::Level, 7);
        let secret = CampaignLevel::new(LevelType::Secret, 2);
        let mut progress = CampaignProgress::new(&path);
        progress.set("SECRET_LEVEL_STATUS2", "NOT_DISCOVED");
        progress.set("SECRET_LEVEL_STATUS2(string)", "IN_PROGRESS");
        progress.set("Other(string)", "untouched");
        progress.save().unwrap();
        let before = fs::read(&path).unwrap();
        assert_eq!(progress.secret_level_status(&secret), crate::campaign::SecretLevelStatus::InProgress);
        let (kwd, mut world) = game_world();
        world.add_game_event_listener(LevelProfile::for_launch(&path, &level).unwrap().discovery_listener().unwrap());
        let id = find_objects(&world, 129, 3)[0];
        assert_eq!(world.interact_object_by_id(&kwd, 3, id), ObjectInteractOutcome::Consumed);
        assert_eq!(fs::read(&path).unwrap(), before, "an already known typed status is never rewritten");
        assert_eq!(CampaignProgress::load(&path).unwrap().secret_level_status(&secret),
            crate::campaign::SecretLevelStatus::InProgress);
        progress.set_secret_level_status(&secret, crate::campaign::SecretLevelStatus::NotDiscovered);
        progress.save().unwrap();
        let reset = CampaignProgress::load(&path).unwrap();
        assert_eq!(reset.get("SECRET_LEVEL_STATUS2"), None);
        assert_eq!(reset.get("SECRET_LEVEL_STATUS2(string)"), Some("NOT_DISCOVED"));
        assert_eq!(reset.get("Other(string)"), Some("untouched"));
    }

    #[test]
    fn unreadable_profile_is_not_replaced_on_activation() {
        let profile = ProfileFixture::new();
        let path = profile.path();
        fs::create_dir_all(&path).unwrap();
        let sentinel = path.join("sentinel");
        fs::write(&sentinel, b"keep").unwrap();
        let level = CampaignLevel::new(LevelType::Level, 7);
        let child = LevelProfile::for_launch(&path, &level).unwrap();
        assert!(child.load().is_err());
        let defaults = crate::menu::MenuSettings::load(&CampaignProgress::new(&path));
        assert_eq!(child.startup_settings(), defaults);
        assert!(child.save_sound_settings(&defaults).is_err());
        let (kwd, mut world) = game_world();
        world.add_game_event_listener(child.discovery_listener().unwrap());
        let id = find_objects(&world, 129, 3)[0];
        assert_eq!(world.interact_object_by_id(&kwd, 3, id), ObjectInteractOutcome::Consumed);
        assert_eq!(fs::read(sentinel).unwrap(), b"keep");
    }

    #[test]
    fn failed_replacement_leaves_profile_and_cleans_only_own_temporary() {
        let fixture = ProfileFixture::new();
        let path = fixture.path();
        let level = CampaignLevel::new(LevelType::Level, 7);
        let child = LevelProfile::for_launch(&path, &level).unwrap();
        let mut progress = child.load().unwrap();
        progress.set("Other(string)", "keep");
        progress.save().unwrap();
        let before = fs::read(&path).unwrap();
        let unrelated = path.with_file_name(".openkeeper-profile-someone-else.tmp");
        fs::write(&unrelated, b"keep").unwrap();

        assert!(progress.discover_secret_level(&level));
        let error = child.save_with_replace(&progress, |scratch, target| {
            assert_eq!(target, path);
            assert_eq!(scratch.parent(), path.parent());
            assert_eq!(fs::read(target).unwrap(), before);
            assert!(fs::read_to_string(scratch).unwrap().contains("SECRET_LEVEL_STATUS2(string)=DISCOVERED"));
            Err(failed())
        }).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read(&unrelated).unwrap(), b"keep");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn managed_save_follows_existing_profile_link_and_refuses_dangling_link() {
        use std::os::unix::fs::symlink;
        let fixture = ProfileFixture::new();
        let path = fixture.path();
        fs::create_dir(path.parent().unwrap()).unwrap();
        let destination = path.with_file_name("profile-target.properties");
        symlink(&destination, &path).unwrap();
        let child = LevelProfile::for_launch(&path, &CampaignLevel::new(LevelType::Level, 5)).unwrap();
        let mut progress = child.load().unwrap();
        progress.set("Other(string)", "keep");
        assert!(child.save(&progress).is_err());
        assert_eq!(fs::read_link(&path).unwrap(), destination);
        assert!(!destination.exists());

        fs::write(&destination, b"Old(string)=keep\n").unwrap();
        let mut latest = child.load().unwrap();
        latest.set("Other(string)", "keep");
        child.save(&latest).unwrap();
        assert_eq!(fs::read_link(&path).unwrap(), destination);
        assert_eq!(child.load().unwrap().get("Other(string)"), Some("keep"));
    }

    struct FakeChild {
        exited: Option<bool>,
        kill: bool,
        wait: bool,
    }
    fn failed() -> io::Error { io::Error::other("simulated process status error") }
    impl ManagedChild for FakeChild {
        fn exited(&mut self) -> io::Result<bool> { self.exited.ok_or_else(failed) }
        fn kill(&mut self) -> io::Result<()> { self.kill.then_some(()).ok_or_else(failed) }
        fn wait(&mut self) -> io::Result<()> { self.wait.then_some(()).ok_or_else(failed) }
    }

    #[test]
    fn profile_handoff_keeps_child_on_poll_and_stop_errors() {
        let mut slot = Some(FakeChild { exited: None, kill: false, wait: false });
        assert!(take_exited(&mut slot).is_err());
        assert!(stop_and_take(&mut slot).is_err());
        slot.as_mut().unwrap().kill = true;
        assert!(stop_and_take(&mut slot).is_err());
        slot.as_mut().unwrap().exited = Some(false);
        assert!(take_exited(&mut slot).unwrap().is_none());
        slot.as_mut().unwrap().exited = Some(true);
        assert!(take_exited(&mut slot).unwrap().is_some());
        assert!(slot.is_none());
        let mut stopped = Some(FakeChild { exited: Some(false), kill: true, wait: true });
        assert!(stop_and_take(&mut stopped).unwrap().is_some());
        assert!(stopped.is_none());
    }
}
