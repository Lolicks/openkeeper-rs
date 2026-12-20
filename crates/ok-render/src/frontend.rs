//! 3D-фронтенд главного меню: `FrontEnd3DLevel` + кампанейский стол.
//!
//! Порт `MainMenuState` (3D-часть), `HeroGateFrontEndConstructor`,
//! `FrontEndLevelControl`, `HighlightBlinkControl`, `ArrowBlinkControl` и
//! `MainMenuInteraction` (пикинг уровня лучом). Базовая сцена мира строится
//! один раз; модели уровней/стрелок/подсветки добавляются каждый кадр через
//! `crate::scene::append_frontend_models`.

use std::cell::{Cell, RefCell};
use std::f32::consts::TAU;
use std::path::Path;

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::{resolve_real_file_name, KwdFile};
use ok_game::world::FLOOR_HEIGHT;
use ok_game::World;

use crate::campaign::{
    CampaignLevel, CampaignProgress, LevelStatus, LevelType, SecretLevelStatus,
};
use crate::mesh_cache::{MeshCache, MeshData, MeshGroup};
use crate::scene::{argb, Scene};
use crate::tex_cache::TextureCache;

/// Каталог карт DK2 (порт `PathUtils.DKII_MAPS_FOLDER`).
const MAPS_SUBDIR: &str = "Data/editor/maps";
/// Корень текстур/мешей DK2.
const MESHES_WAD: &str = "Data/Meshes.WAD";
/// ID первого хранителя (`Player.KEEPER1_ID`).
const KEEPER1_ID: u8 = 3;
/// Сколько секунд мигает синяя подсветка `_E` (`HighlightBlinkControl`).
const HIGHLIGHT_SECONDS: f32 = 8.0;
/// Частота мигания подсветки (`HighlightBlinkControl.BLINK_SPEED`).
const HIGHLIGHT_SPEED: f32 = 2.0;
/// Частота мигания стрелки (`ArrowBlinkControl.BLINK_SPEED`).
const ARROW_SPEED: f32 = 1.5;
/// Подъём уровня при наведении (`FrontEndLevelControl.MOVE_VECTOR.y`).
pub const HOVER_LIFT: f32 = 0.025;

/// Текстура уровня по прогрессу.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LevelTexture {
    /// Обычная (`DiffuseMap` материала).
    Base,
    /// Пройденный уровень (`_D`).
    Decayed,
    /// Синяя подсветка (`_E`).
    Highlight,
}

/// Альтернативные текстуры одного меша (`MATERIAL_ALTERNATIVE_TEXTURES`).
#[derive(Clone, Debug, Default)]
struct SpotTextures {
    base: Option<String>,
    decayed: Option<String>,
    highlight: Option<String>,
}

/// Один уровень на 3D-карте кампании.
struct Spot {
    level: CampaignLevel,
    /// `3dmap_levelN[var]` / `Secret_LevelN`.
    mesh: String,
    /// `3dmaplevelN[var]_arrows` (у секретных уровней стрелок нет).
    arrow: Option<String>,
    aabb_min: [f32; 3],
    aabb_max: [f32; 3],
    textures: SpotTextures,
}

/// 3D-фронтенд меню.
pub struct Frontend {
    kwd: KwdFile,
    world: World,
    textures: Option<TextureCache>,
    meshes: RefCell<MeshCache>,
    /// Базовая сцена мира (`build_frontend_scene` с пустыми extras).
    base_scene: Scene,
    /// Позиция стола кампании: тайл 11 комнаты HeroGateFrontEnd.
    base_translation: [f32; 3],
    spots: Vec<Spot>,
    /// Маска playable-спотов, обновляется в [`Frontend::scene`].
    playable_mask: Cell<u64>,
    /// Время первого кадра — начало 8-секундного мигания `_E`.
    highlight_start: Cell<Option<f32>>,
    /// Стрелки текущего уровня видны (включаются на `selectCampaignLevel`).
    arrows_visible: Cell<bool>,
}

/// Герои My Pet Dungeon по уровням 1..6 (`HeroGateFrontEndConstructor
/// .showMpdProgress`): показывается существо последнего пройденного.
const MPD_CREATURES: [&str; 6] = [
    "Dwarf",
    "Guard",
    "Knight",
    "Lord Of The Land",
    "Prince Balder",
    "King Reginald",
];

/// Уровни, подсвечиваемые `_E` при активном номере
/// (`HeroGateFrontEndConstructor.HIGHLIGHT_BY_ACTIVE_LEVEL`).
fn highlighted_levels(active: u8) -> &'static [u8] {
    match active {
        6 => &[7, 8],
        7 => &[7, 8, 10],
        8 => &[8, 10, 12],
        9 => &[10, 12],
        10 => &[12],
        11 => &[11, 12, 16],
        13 => &[13, 16],
        17 => &[17, 18],
        _ => &[],
    }
}

/// `FrontEndLevelControl.setPlayable(levelNum <= nextPlayableLevel)`.
fn is_playable(level: &CampaignLevel, next: u8) -> bool {
    level.level > 0 && level.level <= next
}

/// Секретный уровень виден, если он найден или проходится
/// (`HeroGateFrontEndConstructor.java:166-177`: `DISCOVERED`/`IN_PROGRESS`).
/// Секретный 5 не требует статуса, но показывается только в полнолуние.
fn secret_visible(level: &CampaignLevel, progress: &CampaignProgress) -> bool {
    if level.level == 5 {
        return crate::full_moon::is_full_moon_now();
    }
    matches!(
        progress.secret_level_status(level),
        SecretLevelStatus::Discovered | SecretLevelStatus::InProgress
    )
}

/// Текстура уровня: `_E` (мигание 8 с, затем сплошная), иначе `_D` для
/// пройденного, иначе обычная.
fn level_texture(
    level: &CampaignLevel,
    progress: &CampaignProgress,
    next: u8,
    elapsed: f32,
) -> LevelTexture {
    if highlighted_levels(next).contains(&level.level) {
        if elapsed >= HIGHLIGHT_SECONDS {
            return LevelTexture::Highlight;
        }
        let wave = (elapsed * HIGHLIGHT_SPEED * TAU).sin() * 0.5 + 0.5;
        return if wave >= 0.5 {
            LevelTexture::Highlight
        } else {
            LevelTexture::Base
        };
    }
    if progress.level_status(level) == LevelStatus::Completed {
        LevelTexture::Decayed
    } else {
        LevelTexture::Base
    }
}

/// Цвет стрелки: сплошной красный при наведении, иначе белый↔красный.
fn arrow_tint(now: f32, solid_red: bool) -> u32 {
    if solid_red {
        return argb(255, 0, 0, 255);
    }
    let alpha = (now * ARROW_SPEED * TAU).sin() * 0.5 + 0.5;
    let other = (255.0 * (1.0 - alpha)).round() as u8;
    argb(255, other, other, 255)
}

/// Ближайший playable-спот по маске (`MainMenuInteraction` + AABB).
fn pick_in(
    spots: &[Spot],
    mask: u64,
    origin: [f32; 3],
    direction: [f32; 3],
) -> Option<CampaignLevel> {
    let mut best: Option<(f32, &CampaignLevel)> = None;
    for (index, spot) in spots.iter().enumerate() {
        if mask & (1u64 << index) == 0 {
            continue;
        }
        let Some(t) = crate::scene::ray_aabb(origin, direction, spot.aabb_min, spot.aabb_max)
        else {
            continue;
        };
        if best.is_none_or(|(best_t, _)| t < best_t) {
            best = Some((t, &spot.level));
        }
    }
    best.map(|(_, level)| level.clone())
}

/// AABB меша после поворота 0 и переноса в мировые координаты.
fn mesh_aabb(mesh: &MeshData, translation: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let mut min = [f32::INFINITY; 3];
    let mut max = [f32::NEG_INFINITY; 3];
    for group in &mesh.groups {
        for p in &group.positions {
            for axis in 0..3 {
                let value = p[axis] + translation[axis];
                min[axis] = min[axis].min(value);
                max[axis] = max[axis].max(value);
            }
        }
    }
    if !min[0].is_finite() {
        return (translation, translation);
    }
    (min, max)
}

/// Имя без `.png` в нижнем регистре.
fn texture_stem(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    lower.strip_suffix(".png").unwrap_or(&lower).to_string()
}

/// Найти альтернативную текстуру по суффиксу `_d`/`_e`; `None` — обычную
/// (первую без `_d`/`_e`), как `HeroGateFrontEndConstructor.findTexture`.
fn find_alternative(groups: &[MeshGroup], suffix: Option<char>) -> Option<String> {
    for group in groups {
        for name in &group.alternative_textures {
            let stem = texture_stem(name);
            match suffix {
                None => {
                    if !stem.ends_with("_d") && !stem.ends_with("_e") {
                        return Some(name.clone());
                    }
                }
                Some(c) => {
                    if stem.ends_with(&format!("_{c}")) {
                        return Some(name.clone());
                    }
                }
            }
        }
    }
    None
}

/// Альтернативные текстуры меша: база/`_D`/`_E` (первая найденная).
fn spot_textures(mesh: &MeshData) -> SpotTextures {
    SpotTextures {
        base: find_alternative(&mesh.groups, None)
            .or_else(|| mesh.groups.iter().find_map(|g| g.texture.clone())),
        decayed: find_alternative(&mesh.groups, Some('d')),
        highlight: find_alternative(&mesh.groups, Some('e')),
    }
}

impl Frontend {
    /// Тайл существа My Pet Dungeon: `Thing.Creature` уровня на тайле комнаты
    /// HeroGateFrontEnd (в Java `showMpdProgress` берёт тайл `p` и ставит
    /// модель на `FLOOR_HEIGHT`).
    fn mpd_creature_tile(&self) -> Option<[f32; 3]> {
        let room_tiles: std::collections::HashSet<(u16, u16)> = self
            .world
            .rooms
            .iter()
            .filter(|room| {
                self.kwd
                    .rooms_by_terrain_id
                    .as_ref()
                    .and_then(|rooms| rooms.get(&room.terrain_id))
                    .map(|def| def.tile_construction == TileConstruction::HeroGateFrontEnd)
                    .unwrap_or(false)
            })
            .flat_map(|room| room.coordinates.iter().copied())
            .collect();
        let things = self.kwd.things.as_ref()?;
        for thing in things {
            let ok_assets::kwd::things::Thing::KeeperCreature(creature) = thing else {
                continue;
            };
            // Thing-координаты беззнаковые на карте; отрицательные
            // отсекаются (за картой).
            let tile = (
                u16::try_from(creature.base.pos_x).ok()?,
                u16::try_from(creature.base.pos_y).ok()?,
            );
            if room_tiles.contains(&tile) {
                return Some([f32::from(tile.0), FLOOR_HEIGHT, f32::from(tile.1)]);
            }
        }
        None
    }

    /// Загрузить `FrontEnd3DLevel.kwd`, каталоги уровня и мир, построить
    /// базовую сцену и список уровней кампании.
    ///
    /// `Err` — только если сам уровень/мир/`Meshes.WAD` недоступны: меню в
    /// этом случае показывает прежний fallback.
    pub fn load(dk2_root: impl AsRef<Path>) -> Result<Self, String> {
        let root = dk2_root.as_ref();
        let relative = Path::new(MAPS_SUBDIR).join("FrontEnd3DLevel.kwd");
        let map_path = resolve_real_file_name(root, &relative)
            .map_err(|e| format!("{}: {e}", root.join(relative).display()))?;
        let mut kwd = KwdFile::load(&map_path)
            .map_err(|e| format!("{}: {e}", map_path.display()))?;
        kwd.load_level_set(root)
            .map_err(|e| format!("FrontEnd3DLevel: каталоги уровня: {e}"))?;
        let world = World::new(&kwd, &[KEEPER1_ID])
            .ok_or_else(|| "FrontEnd3DLevel: World::new вернул None (нет MAP/TERRAIN)".to_string())?;

        let textures = match TextureCache::open(root) {
            Ok(cache) => Some(cache),
            Err(error) => {
                log::warn!("фронтенд: TextureCache недоступен: {error}");
                None
            }
        };
        let meshes_path = root.join(MESHES_WAD);
        let mut meshes = MeshCache::open(&meshes_path)
            .map_err(|e| format!("{}: {e}", meshes_path.display()))?;

        // Комната HeroGateFrontEnd (`room_def.tile_construction`).
        let room = world
            .rooms
            .iter()
            .find(|room| {
                // Как `KwdFile.getRoomByTerrain`, с откатом на room id.
                kwd.rooms_by_terrain_id
                    .as_ref()
                    .and_then(|rooms| rooms.get(&room.terrain_id))
                    .or_else(|| {
                        kwd.rooms
                            .as_ref()
                            .and_then(|rooms| rooms.get(&room.room_id))
                    })
                    .map(|def| def.tile_construction == TileConstruction::HeroGateFrontEnd)
                    .unwrap_or(false)
            })
            .ok_or_else(|| "FrontEnd3DLevel: нет комнаты HeroGateFrontEnd".to_string())?;

        // Порт `TreeSet<Point>`: сначала y, затем x.
        let mut coordinates = room.coordinates.clone();
        coordinates.sort_by_key(|&(x, y)| (y, x));
        let map_tile = coordinates.get(10).copied().ok_or_else(|| {
            format!(
                "FrontEnd3DLevel: HeroGateFrontEnd {} тайлов, нужен 11-й",
                coordinates.len()
            )
        })?;
        let base_translation = [f32::from(map_tile.0), FLOOR_HEIGHT, f32::from(map_tile.1)];

        // Базовая сцена мира — один раз (порт `MapViewController.load`).
        let eye = [
            base_translation[0],
            base_translation[1] + 8.0,
            base_translation[2] + 8.0,
        ];
        let base_scene = crate::scene::build_frontend_scene(
            &world,
            &kwd,
            textures.as_ref(),
            &mut meshes,
            eye,
            &[],
        );

        let spots = build_spots(&mut meshes, base_translation);
        if spots.is_empty() {
            log::warn!("фронтенд: ни один меш уровня не найден в Meshes.WAD");
        }

        Ok(Self {
            kwd,
            world,
            textures,
            meshes: RefCell::new(meshes),
            base_scene,
            base_translation,
            spots,
            playable_mask: Cell::new(0),
            highlight_start: Cell::new(None),
            arrows_visible: Cell::new(true),
        })
    }

    /// Собрать кадр: базовая сцена + уровни, стрелки текущего уровня,
    /// подсветка `_E` (мигание 8 с) и подъём наведённого уровня.
    ///
    /// `hover` — индекс `Spot` (см. [`Frontend::spot_index`]). `now` —
    /// секунды с произвольной точки; первый вызов запускает мигание.
    pub fn scene(&self, progress: &CampaignProgress, hover: Option<usize>, now: f32) -> Scene {
        let next = progress.next_playable_level();
        let started = match self.highlight_start.get() {
            Some(started) => started,
            None => {
                self.highlight_start.set(Some(now));
                now
            }
        };
        let elapsed = (now - started).max(0.0);

        let mut extras = Vec::new();
        let mut mask = 0u64;
        for (index, spot) in self.spots.iter().enumerate() {
            if spot.level.kind == LevelType::Secret && !secret_visible(&spot.level, progress) {
                continue;
            }
            let playable = is_playable(&spot.level, next);
            if playable {
                mask |= 1u64 << index;
            }
            let texture =
                self.texture_override(spot, level_texture(&spot.level, progress, next, elapsed));
            let mut translation = self.base_translation;
            let hovered = hover == Some(index) && playable;
            if hovered {
                translation[1] += HOVER_LIFT;
            }
            extras.push(crate::scene::FrontendModel {
                name: spot.mesh.clone(),
                rotation: 0.0,
                translation,
                texture,
                tint: None,
                unlit: false,
            });
            if spot.level.level == next && self.arrows_visible.get() {
                if let Some(arrow) = &spot.arrow {
                    extras.push(crate::scene::FrontendModel {
                        name: arrow.clone(),
                        rotation: 0.0,
                        translation: self.base_translation,
                        texture: None,
                        tint: Some(arrow_tint(now, hovered)),
                        // Не tagged: `unlit` в `FrontendModel` включает
                        // аддитивный TFACTOR-оверлей, а стрелке нужен только
                        // диффузный цвет.
                        unlit: false,
                    });
                }
            }
        }
        self.playable_mask.set(mask);

        // `showMpdProgress`: герой My Pet Dungeon у стола, по последнему
        // пройденному уровню MPD (6 -> 1, первый пройденный побеждает).
        let mut mpd_creature = "";
        for i in (1..=6u8).rev() {
            let mpd_level = CampaignLevel::new(LevelType::MPD, i);
            if progress.level_status(&mpd_level) != LevelStatus::Completed {
                continue;
            }
            mpd_creature = MPD_CREATURES[usize::from(i) - 1];
            break;
        }
        if !mpd_creature.is_empty() {
            // Существо стоит на тайле (p) комнаты HeroGateFrontEnd, повёрнутое
            // на 90 градусов, на высоте пола (масштаб 0.8 в модели не
            // выражается отдельным полем).
            if let Some(resource) = self
                .kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.values().find(|def| def.name == mpd_creature))
                .and_then(|def| {
                    def.animation(ok_assets::kwd::creatures::animation_type::IDLE_1)
                })
            {
                if let Some(translation) = self.mpd_creature_tile() {
                    extras.push(crate::scene::FrontendModel {
                        name: resource.name.clone(),
                        rotation: std::f32::consts::FRAC_PI_2,
                        translation,
                        texture: None,
                        tint: None,
                        unlit: false,
                    });
                }
            }
        }

        // Основание карты (`3dmap_level21`).
        extras.push(crate::scene::FrontendModel {
            name: "3dmap_level21".to_string(),
            rotation: 0.0,
            translation: self.base_translation,
            texture: None,
            tint: None,
            unlit: false,
        });

        let mut scene = self.base_scene.clone();
        let mut meshes = self.meshes.borrow_mut();
        crate::scene::append_frontend_models(
            &mut scene,
            &mut meshes,
            self.textures.as_ref(),
            &extras,
        );
        scene
    }

    /// Ближайший playable-уровень под лучом (порт `MainMenuInteraction`).
    ///
    /// Маска playable обновляется в [`Frontend::scene`]; до первого кадра
    /// возвращается `None`.
    pub fn pick(&self, origin: [f32; 3], direction: [f32; 3]) -> Option<CampaignLevel> {
        pick_in(&self.spots, self.playable_mask.get(), origin, direction)
    }

    /// Уровень по индексу спота.
    pub fn spot_level(&self, index: usize) -> Option<&CampaignLevel> {
        self.spots.get(index).map(|spot| &spot.level)
    }

    /// Индекс спота для уровня (для `hover`).
    pub fn spot_index(&self, level: &CampaignLevel) -> Option<usize> {
        self.spots.iter().position(|spot| &spot.level == level)
    }

    /// Число спотов.
    pub fn spot_count(&self) -> usize {
        self.spots.len()
    }

    /// Playable ли спот по последнему [`Frontend::scene`].
    pub fn is_spot_playable(&self, index: usize) -> bool {
        index < 64 && self.playable_mask.get() & (1u64 << index) != 0
    }

    /// Позиция стола кампании (`[x, FLOOR_HEIGHT, y]`).
    pub fn base_translation(&self) -> [f32; 3] {
        self.base_translation
    }

    /// Заново запустить 8-секундное мигание `_E` (вход на выбор уровня,
    /// порт `startHighlightBlink`).
    pub fn restart_highlight(&self, now: f32) {
        self.highlight_start.set(Some(now));
    }

    /// Включить/выключить стрелки текущего уровня (`showArrows`/`hideArrows`).
    pub fn set_arrows_visible(&self, visible: bool) {
        self.arrows_visible.set(visible);
    }

    /// KWD фронтенда (для меню/эффектов).
    pub fn kwd(&self) -> &KwdFile {
        &self.kwd
    }

    /// Кеш EngineTextures фронтенда (для отрисовки сцены).
    pub fn textures(&self) -> Option<&TextureCache> {
        self.textures.as_ref()
    }

    /// Мир фронтенда (комнаты, тайлы).
    pub fn world(&self) -> &World {
        &self.world
    }

    /// Текстура для меша с учётом статуса; `_D`/`_E` откатываются к базовой.
    fn texture_override(&self, spot: &Spot, kind: LevelTexture) -> Option<String> {
        let primary = match kind {
            LevelTexture::Base => &spot.textures.base,
            LevelTexture::Decayed => &spot.textures.decayed,
            LevelTexture::Highlight => &spot.textures.highlight,
        };
        self.resolve_texture(primary)
            .or_else(|| self.resolve_texture(&spot.textures.base))
    }

    /// Имя из EngineTextures (базовое, если кеша/записи нет).
    fn resolve_texture(&self, name: &Option<String>) -> Option<String> {
        let name = name.as_ref()?;
        let cache = self.textures.as_ref()?;
        cache.has(name).then(|| name.clone())
    }
}

/// Создать споты 1..=20 (вариации 6/11/15), секретные 1..=5 и меши стрелок
/// текущего уровня.
fn build_spots(meshes: &mut MeshCache, translation: [f32; 3]) -> Vec<Spot> {
    let mut spots = Vec::new();
    for level in 1..=20u8 {
        let variants: &[&str] = match level {
            6 => &["a", "b"],
            11 => &["a", "b", "c"],
            15 => &["a", "b"],
            _ => &[""],
        };
        for variation in variants {
            let campaign = if variation.is_empty() {
                CampaignLevel::new(LevelType::Level, level)
            } else {
                CampaignLevel::with_variation(LevelType::Level, level, *variation)
            };
            let mesh = format!("3dmap_level{level}{variation}");
            let arrow = format!("3dmaplevel{level}{variation}_arrows");
            add_spot(meshes, &mut spots, campaign, mesh, Some(arrow), translation);
        }
    }
    for level in 1..=5u8 {
        add_spot(
            meshes,
            &mut spots,
            CampaignLevel::new(LevelType::Secret, level),
            format!("Secret_Level{level}"),
            None,
            translation,
        );
    }
    spots
}

/// Добавить спот, если меш уровня есть в Meshes.WAD; AABB — по вершинам.
fn add_spot(
    meshes: &mut MeshCache,
    spots: &mut Vec<Spot>,
    level: CampaignLevel,
    mesh: String,
    arrow: Option<String>,
    translation: [f32; 3],
) {
    let (aabb_min, aabb_max, textures) = {
        let Some(mesh_data) = meshes.get(&mesh) else {
            log::warn!("фронтенд: нет меша {mesh}");
            return;
        };
        let (min, max) = mesh_aabb(mesh_data, translation);
        (min, max, spot_textures(mesh_data))
    };
    let arrow = arrow.filter(|name| {
        if meshes.get(name).is_some() {
            true
        } else {
            log::warn!("фронтенд: нет меша стрелки {name}");
            false
        }
    });
    spots.push(Spot {
        level,
        mesh,
        arrow,
        aabb_min,
        aabb_max,
        textures,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(number: u8) -> CampaignLevel {
        CampaignLevel::new(LevelType::Level, number)
    }

    fn test_spot(level: CampaignLevel, z0: f32, z1: f32) -> Spot {
        Spot {
            level,
            mesh: String::new(),
            arrow: None,
            aabb_min: [-1.0, 0.0, z0],
            aabb_max: [1.0, 2.0, z1],
            textures: SpotTextures::default(),
        }
    }

    #[test]
    fn ray_hits_nearest_playable_aabb() {
        let origin = [0.0, 1.0, -5.0];
        let direction = [0.0, 0.0, 1.0];
        let spots = vec![
            test_spot(level(1), 0.0, 1.0),
            test_spot(level(2), 3.0, 4.0),
        ];
        // Оба playable — ближайший (по t) уровень 1.
        assert_eq!(pick_in(&spots, 0b11, origin, direction), Some(level(1)));
        // Уровень 1 не playable — ближайший уровень 2.
        assert_eq!(pick_in(&spots, 0b10, origin, direction), Some(level(2)));
        // Ничего не playable.
        assert_eq!(pick_in(&spots, 0b00, origin, direction), None);
        // Луч в обратную сторону не задевает AABB.
        assert_eq!(pick_in(&spots, 0b11, origin, [0.0, 0.0, -1.0]), None);
    }

    #[test]
    fn aabb_follows_mesh_translation() {
        let group = MeshGroup {
            positions: vec![[-1.0, 0.0, -2.0], [1.0, 3.0, 2.0]],
            ..MeshGroup::default()
        };
        let mesh = MeshData {
            groups: vec![group],
        };
        let (min, max) = mesh_aabb(&mesh, [10.0, 1.0, 20.0]);
        assert_eq!(min, [9.0, 1.0, 18.0]);
        assert_eq!(max, [11.0, 4.0, 22.0]);
    }

    #[test]
    fn playability_and_highlight_follow_next_level() {
        assert!(is_playable(&level(1), 1));
        assert!(!is_playable(&level(2), 1));
        assert!(is_playable(&level(2), 2));
        assert!(!is_playable(&level(0), 5));
        assert!(highlighted_levels(5).is_empty());
        assert!(highlighted_levels(6).contains(&7));
        assert!(highlighted_levels(6).contains(&8));
        assert!(!highlighted_levels(6).contains(&9));
        assert!(highlighted_levels(17).contains(&18));
    }

    #[test]
    fn progress_drives_decay_and_highlight() {
        let mut progress = CampaignProgress::new("test.properties");
        let first = level(1);
        assert_eq!(progress.next_playable_level(), 1);
        assert_eq!(
            level_texture(&first, &progress, 1, 0.0),
            LevelTexture::Base
        );
        progress.mark_completed(&first);
        assert_eq!(progress.next_playable_level(), 2);
        assert_eq!(
            level_texture(&first, &progress, 2, 0.0),
            LevelTexture::Decayed
        );
        assert_eq!(
            level_texture(&level(2), &progress, 2, 0.0),
            LevelTexture::Base
        );

        // Пройдены 1..5 — активный уровень 6, подсвечиваются 7 и 8.
        for number in 2..=5 {
            progress.mark_completed(&level(number));
        }
        assert_eq!(progress.next_playable_level(), 6);
        assert_eq!(
            level_texture(&level(7), &progress, 6, 0.0),
            LevelTexture::Highlight
        );
        // sin(0.375 * 2 * TAU) == -1: мигание показывает обычную текстуру.
        assert_eq!(
            level_texture(&level(7), &progress, 6, 0.375),
            LevelTexture::Base
        );
        // Через 8 с подсветка больше не мигает.
        assert_eq!(
            level_texture(&level(7), &progress, 6, 8.0),
            LevelTexture::Highlight
        );
        // Не подсвеченный уровень остаётся обычным.
        assert_eq!(
            level_texture(&level(10), &progress, 6, 0.0),
            LevelTexture::Base
        );
    }

    #[test]
    fn discovered_secret_is_visible() {
        let mut progress = CampaignProgress::new("test.properties");
        let secret = CampaignLevel::new(LevelType::Secret, 1);
        assert!(!secret_visible(&secret, &progress));
        progress.set_secret_level_status(&secret, SecretLevelStatus::Discovered);
        assert!(secret_visible(&secret, &progress));
        progress.set_secret_level_status(&secret, SecretLevelStatus::InProgress);
        assert!(secret_visible(&secret, &progress));
        progress.set_secret_level_status(&secret, SecretLevelStatus::NotDiscovered);
        assert!(!secret_visible(&secret, &progress));
    }

    /// Secret 5 не требует статуса: виден ровно в полнолуние.
    #[test]
    fn secret_five_follows_full_moon_only() {
        let progress = CampaignProgress::new("test.properties");
        let secret5 = CampaignLevel::new(LevelType::Secret, 5);
        assert_eq!(
            secret_visible(&secret5, &progress),
            crate::full_moon::is_full_moon_now()
        );
    }

    #[test]
    fn alternative_textures_pick_base_decay_highlight() {
        let group = MeshGroup {
            alternative_textures: vec![
                "T_Map1_D.png".to_string(),
                "T_Map1_E.png".to_string(),
                "T_Map1.png".to_string(),
            ],
            ..MeshGroup::default()
        };
        let mesh = MeshData {
            groups: vec![group],
        };
        let textures = spot_textures(&mesh);
        assert_eq!(textures.base.as_deref(), Some("T_Map1.png"));
        assert_eq!(textures.decayed.as_deref(), Some("T_Map1_D.png"));
        assert_eq!(textures.highlight.as_deref(), Some("T_Map1_E.png"));
    }

    #[test]
    fn arrow_tint_is_white_to_red_or_solid() {
        assert_eq!(arrow_tint(0.0, true), argb(255, 0, 0, 255));
        // sin(0.5 * 1.5 * TAU) = sin(0.75 * TAU) = -1 -> белый.
        assert_eq!(arrow_tint(0.5, false), argb(255, 255, 255, 255));
    }
}


