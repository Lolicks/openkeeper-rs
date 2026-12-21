//! Факелы на стенах: порт `TorchPlacement` и `MapViewController.addTorch`.
//!
//! Направление и позиция зависят от чётности координат тайла, модель —
//! `Torch1` (или модель комнаты), высота — стена/комната (`light_height`,
//! `torch_height`, fallback 1.5).

use std::collections::HashMap;

use ok_assets::kwd::art::ArtResource;
use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::KwdFile;
use ok_game::world::{find_wall_furniture_tiles, RoomInstance, WallDirection};

/// Порт `LightConstants.DEFAULT_TORCH_LIGHT_HEIGHT_TILES_FALLBACK`.
const DEFAULT_TORCH_LIGHT_HEIGHT: f32 = 1.5;

/// Направление взгляда на стену из `MapViewController` (NORTH — y - 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TorchDirection {
    North,
    West,
    South,
    East,
}

impl TorchDirection {
    fn neighbour(self) -> (i32, i32) {
        match self {
            Self::North => (0, -1),
            Self::West => (-1, 0),
            Self::South => (0, 1),
            Self::East => (1, 0),
        }
    }

    /// Порт `addTorch`: `angleY` и смещение от центра тайла.
    fn placement(self) -> (f32, (f32, f32)) {
        match self {
            Self::North => (-std::f32::consts::FRAC_PI_2, (0.0, -0.5)),
            Self::West => (0.0, (-0.5, 0.0)),
            Self::South => (std::f32::consts::FRAC_PI_2, (0.0, 0.5)),
            Self::East => (std::f32::consts::PI, (0.5, 0.0)),
        }
    }
}

const ALL: [TorchDirection; 4] = [
    TorchDirection::North,
    TorchDirection::West,
    TorchDirection::South,
    TorchDirection::East,
];
const HORIZONTAL: [TorchDirection; 2] = [TorchDirection::North, TorchDirection::South];
const VERTICAL: [TorchDirection; 2] = [TorchDirection::West, TorchDirection::East];

/// Порт `TorchPlacement.getTorchDirections(x, y)`.
fn base_directions(x: u16, y: u16) -> Vec<TorchDirection> {
    let horizontal = !x.is_multiple_of(2);
    let vertical = y.is_multiple_of(2);
    match (horizontal, vertical) {
        (true, true) => ALL.to_vec(),
        (true, false) => HORIZONTAL.to_vec(),
        (false, true) => VERTICAL.to_vec(),
        (false, false) => Vec::new(),
    }
}

/// Порт `TorchPlacement.getTorchDirections(x, y, roomInstance)`.
fn torch_directions(
    x: u16,
    y: u16,
    room: Option<&RoomInstance>,
    kwd: &KwdFile,
) -> Vec<TorchDirection> {
    let base = base_directions(x, y);
    let Some(room) = room else {
        return base;
    };
    // Torture Chamber и Casino: факелы между настенной мебелью.
    if room.room_id != 12 && room.room_id != 15 {
        return base;
    }
    let Some(room_def) = kwd
        .rooms_by_terrain_id
        .as_ref()
        .and_then(|rooms| rooms.get(&room.terrain_id))
    else {
        return base;
    };

    let mut x_parity: Option<u16> = None;
    let mut y_parity: Option<u16> = None;
    for ((px, py), direction) in find_wall_furniture_tiles(room, room_def) {
        if matches!(direction, WallDirection::North | WallDirection::South) {
            x_parity = Some(px & 1);
        } else {
            y_parity = Some(py & 1);
        }
    }

    let mut directions = Vec::with_capacity(4);
    for direction in ALL {
        let north_or_south =
            matches!(direction, TorchDirection::North | TorchDirection::South);
        let parity = if north_or_south { x_parity } else { y_parity };
        if let Some(parity) = parity {
            let value = if north_or_south { x } else { y };
            if value & 1 != parity {
                directions.push(direction);
            }
        }
    }
    directions
}

/// Порт `TorchPlacement.hasTorches`.
fn has_torches(terrain: &Terrain) -> bool {
    if !terrain.has_flag(terrain_flag::TORCH) {
        return false;
    }
    if terrain.has_flag(terrain_flag::IMPENETRABLE) {
        return true;
    }
    !(has_resource(&terrain.side_resource) && has_resource(&terrain.top_resource))
}

fn has_resource(resource: &Option<ArtResource>) -> bool {
    resource
        .as_ref()
        .map(|r| !r.name.is_empty())
        .unwrap_or(false)
}

/// Порт `MapViewController.getTorchTerrain`: террейн соседа берётся через
/// fog-aware `getTerrain` (`World::render_terrain`), а не из сырого тайла.
fn torch_terrain<'a>(
    kwd: &'a KwdFile,
    world: &ok_game::map_scene_snapshot::MapSceneSnapshot,
    x: i32,
    y: i32,
) -> Option<&'a Terrain> {
    let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
        return None;
    };
    let terrain = world.render_terrain(kwd, x, y)?;
    if has_torches(terrain) {
        Some(terrain)
    } else {
        None
    }
}

/// Готовый факел: модель, мировая позиция и поворот.
///
/// `model` — пустая строка, когда у комнаты нет модели факела, но свет всё
/// равно ставится (Java `name == null`, `addTorchLight` безусловен).
#[derive(Debug, Clone)]
pub struct TorchPlacement {
    pub model: String,
    pub position: [f32; 3],
    pub rotation: f32,
}

impl TorchPlacement {
    /// Есть ли у факела модель (иначе — только источник света).
    pub fn has_model(&self) -> bool {
        !self.model.is_empty()
    }
}

/// Layout depends on terrain, room geometry and fog, not on the camera or
/// animation clocks. Rebuilt with the static scene. Keep lights in the
/// original tile space and models/flames in terrain-deformed world space.
#[derive(Default)]
pub(crate) struct TorchLayout {
    pub(crate) lights: Vec<TorchPlacement>,
    pub(crate) models: Vec<TorchPlacement>,
}

impl TorchLayout {
    pub(crate) fn new(lights: Vec<TorchPlacement>, deform: impl Fn([f32; 3]) -> [f32; 3]) -> Self {
        let models = lights.iter().filter(|t| t.has_model()).map(|t| TorchPlacement {
            position: deform(t.position),
            ..t.clone()
        }).collect();
        Self { lights, models }
    }
}

/// Порт `AmbienceState.hasTorch`: на полу `p` (не сплошном) есть стена-сосед с
/// флагом `TORCH`; у комнаты должен быть свой ресурс факела.
pub fn has_torch(world: &ok_game::map_scene_snapshot::MapSceneSnapshot, kwd: &KwdFile, p: (i32, i32)) -> bool {
    let (Ok(px), Ok(py)) = (u16::try_from(p.0), u16::try_from(p.1)) else {
        return false;
    };
    let Some(floor) = world.render_terrain(kwd, px, py) else {
        return false;
    };
    if floor.has_flag(terrain_flag::SOLID) {
        return false;
    }
    let room = world
        .tile(px, py)
        .and_then(|tile| tile.room_id)
        .and_then(|index| world.rooms.get(index as usize));
    for direction in torch_directions(px, py, room, kwd) {
        let (dx, dy) = direction.neighbour();
        let Some(wall) = torch_terrain(kwd, world, i32::from(px) + dx, i32::from(py) + dy) else {
            continue;
        };
        if !wall.has_flag(terrain_flag::TORCH) {
            continue;
        }
        // У комнаты может не быть факелов.
        if floor.has_flag(terrain_flag::ROOM) {
            let room = kwd
                .rooms_by_terrain_id
                .as_ref()
                .and_then(|rooms| rooms.get(&floor.terrain_id));
            return room.is_some_and(|room| room.torch.is_some());
        }
        return true;
    }
    false
}

/// The CLI diagnostic has its own offline world; only game rendering uses the live projection.
pub fn build(world: &ok_game::World, kwd: &KwdFile) -> Vec<TorchPlacement> {
    build_from_snapshot(&ok_game::map_scene_snapshot::MapSceneSnapshot::new(world, kwd, 3), kwd)
}

/// Порт `handleTorch`/`addTorch` для всех тайлов карты.
pub fn build_from_snapshot(world: &ok_game::map_scene_snapshot::MapSceneSnapshot, kwd: &KwdFile) -> Vec<TorchPlacement> {
    // Тайл → инстанс комнаты (порт `roomCoordinates`).
    let mut room_by_coord: HashMap<(u16, u16), usize> = HashMap::new();
    for (index, room) in world.rooms.iter().enumerate() {
        for &coordinate in &room.coordinates {
            room_by_coord.insert(coordinate, index);
        }
    }

    let mut result = Vec::new();
    for tile in world.tiles() {
        // Java: `torchesEnabled && fogOfWarInformation.isExplored(p)` — на
        // неисследованном тайле факела (и света от него) нет.
        if !world.is_explored(tile.x, tile.y) {
            continue;
        }
        // Террейн — через fog-aware `getTerrain`, как в `handleTile`.
        let Some(terrain) = world.render_terrain(kwd, tile.x, tile.y) else {
            continue;
        };
        // Факелы только на не-SOLID полу.
        if terrain.has_flag(terrain_flag::SOLID) {
            continue;
        }
        let room = room_by_coord
            .get(&(tile.x, tile.y))
            .and_then(|index| world.rooms.get(*index));
        for direction in torch_directions(tile.x, tile.y, room, kwd) {
            let (dx, dy) = direction.neighbour();
            let Some(wall_terrain) =
                torch_terrain(kwd, world, tile.x as i32 + dx, tile.y as i32 + dy)
            else {
                continue;
            };
            if let Some(placement) = add_torch(tile.x, tile.y, direction, wall_terrain, terrain, room, kwd)
            {
                result.push(placement);
            }
            // DKII: не более одного факела на тайл.
            break;
        }
    }
    result
}

/// Порт `MapViewController.addTorch` (без источника света).
fn add_torch(
    tile_x: u16,
    tile_y: u16,
    direction: TorchDirection,
    wall_terrain: &Terrain,
    tile_terrain: &Terrain,
    room: Option<&RoomInstance>,
    kwd: &KwdFile,
) -> Option<TorchPlacement> {
    // Модель `Torch1`, если комната не задаёт свою.
    let mut model = "Torch1".to_string();
    let mut height = wall_terrain.light_height;
    let (angle, offset) = direction.placement();

    if tile_terrain.has_flag(terrain_flag::ROOM) {
        let room_def = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&tile_terrain.terrain_id))?;
        // Java: `name = null`, если у комнаты нет ресурса факела, но свет
        // добавляется всё равно. Пустая строка = модель отсутствует.
        model = room_def
            .torch
            .as_ref()
            .filter(|r| !r.name.is_empty())
            .map(|r| r.name.clone())
            .unwrap_or_default();
        // Флаги TORCH_COLOR_* добавляют полный канал (LightConstants.withBonus).
        let bonus = |channel: u8, flag: u32| -> u8 {
            if room_def.flags & flag != 0 {
                channel.saturating_add(0xFF)
            } else {
                channel
            }
        };
        let red = bonus(room_def.torch_color.red, room_flag::TORCH_COLOR_RED);
        let green = bonus(room_def.torch_color.green, room_flag::TORCH_COLOR_GREEN);
        let blue = bonus(room_def.torch_color.blue, room_flag::TORCH_COLOR_BLUE);
        // Нулевой цвет комнаты = свет по умолчанию (fallback-высота 1.5).
        height = if red == 0 && green == 0 && blue == 0 {
            DEFAULT_TORCH_LIGHT_HEIGHT
        } else {
            room_def.torch_height
        };
        // `room` нужен только для специальных комнат (уже разобран выше).
        let _ = room;
    }

    // `addTorchLight` безусловен: размещение создаётся всегда, даже без
    // модели. Свет собирает scene по позиции/повороту этого размещения.
    Some(TorchPlacement {
        model,
        position: [
            tile_x as f32 + offset.0,
            height,
            tile_y as f32 + offset.1,
        ],
        rotation: angle,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use ok_assets::kwd::art::{ArtResource, ArtResourceData};
    use ok_assets::kwd::catalog::Room;

    fn art_resource(name: &str) -> ArtResource {
        ArtResource {
            name: name.to_string(),
            flags: 0,
            type_raw: 2,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::None,
        }
    }

    fn room(torch: Option<&str>) -> Room {
        Room {
            terrain_id: 7,
            torch: torch.map(art_resource),
            // Нулевой цвет — fallback-высота 1.5 (`DEFAULT_TORCH_LIGHT_HEIGHT...`).
            torch_color: Default::default(),
            ..Room::default()
        }
    }

    fn kwd_with_room(room: Room) -> KwdFile {
        let mut rooms = BTreeMap::new();
        rooms.insert(7u8, room);
        KwdFile {
            rooms_by_terrain_id: Some(rooms),
            ..KwdFile::default()
        }
    }

    #[test]
    fn layout_keeps_light_order_and_prepares_only_deformed_models() {
        let make = |model: &str, x| TorchPlacement {
            model: model.to_owned(), position: [x, 1.5, 3.0], rotation: x,
        };
        let layout = TorchLayout::new(vec![make("Torch1", 1.0), make("", 2.0),
            make("RoomTorch", 3.0)], |[x, y, z]| [x, y + 0.25, z - 0.5]);
        assert_eq!(layout.lights.iter().map(|t| t.position).collect::<Vec<_>>(),
            [[1.0, 1.5, 3.0], [2.0, 1.5, 3.0], [3.0, 1.5, 3.0]]);
        assert_eq!(layout.models.iter().map(|t| (t.model.as_str(), t.position, t.rotation)).collect::<Vec<_>>(),
            [("Torch1", [1.0, 1.75, 2.5], 1.0), ("RoomTorch", [3.0, 1.75, 2.5], 3.0)]);
    }

    /// Isolated CPU workload only: no Direct3D, no inference about game FPS.
    #[test]
    #[ignore = "requires original Level1 data via DK2_ROOT"]
    fn level1_torch_layout_reuses_identical_placements_between_static_rebuilds() {
        use std::hint::black_box;
        use std::time::Instant;
        use std::path::{Path, PathBuf};

        let root = PathBuf::from(std::env::var_os("DK2_ROOT").expect("set DK2_ROOT"));
        let map = ok_assets::kwd::resolve_real_file_name(&root, Path::new("Data/Editor/Maps/Level1.kwd")).unwrap();
        let mut kwd = KwdFile::load(map).unwrap();
        kwd.load_level_set(&root).unwrap();
        let players = kwd.players.as_ref().unwrap().keys().copied().collect::<Vec<_>>();
        let world = ok_game::World::new(&kwd, &players).unwrap();
        let expected = build(&world, &kwd);
        assert!(!expected.is_empty());
        let frames = 60;
        let start = Instant::now();
        for _ in 0..frames {
            black_box(build(&world, &kwd));
            black_box(build(&world, &kwd));
        }
        let previous = start.elapsed();
        let start = Instant::now();
        let layout = TorchLayout::new(build(&world, &kwd), |p| p);
        for _ in 0..frames {
            black_box(&layout.lights);
            black_box(&layout.models);
        }
        let cached = start.elapsed();
        let key = |t: &TorchPlacement| (t.model.clone(), t.position.map(f32::to_bits), t.rotation.to_bits());
        assert_eq!(expected.iter().map(key).collect::<Vec<_>>(), layout.lights.iter().map(key).collect::<Vec<_>>());
        assert_eq!(expected.iter().filter(|t| t.has_model()).map(key).collect::<Vec<_>>(),
            layout.models.iter().map(key).collect::<Vec<_>>());
        eprintln!("Level1: {} tiles, {} torches, {frames} unchanged frames: two placement scans/frame {previous:?}; one rebuild and reuse {cached:?}",
            world.tiles.len(), expected.len());
    }

    #[test]
    fn wall_torch_defaults_to_torch1() {
        let kwd = KwdFile::default();
        let wall = Terrain {
            light_height: 1.75,
            ..Terrain::default()
        };
        let floor = Terrain::default();
        let placement =
            add_torch(2, 3, TorchDirection::North, &wall, &floor, None, &kwd).expect("факел");
        assert_eq!(placement.model, "Torch1");
        assert_eq!(placement.position, [2.0, 1.75, 2.5]);
        assert!((placement.rotation + std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!(placement.has_model());
    }

    #[test]
    fn room_torch_uses_room_resource_name() {
        let kwd = kwd_with_room(room(Some("MyTorch")));
        let wall = Terrain::default();
        let floor = Terrain {
            terrain_id: 7,
            flags: terrain_flag::ROOM,
            ..Terrain::default()
        };
        let placement =
            add_torch(1, 1, TorchDirection::East, &wall, &floor, None, &kwd).expect("факел");
        assert_eq!(placement.model, "MyTorch");
        assert!(placement.has_model());
    }

    #[test]
    fn room_without_torch_resource_still_places_the_light() {
        // Java: `name = null`, модель не ставится, но `addTorchLight`
        // всё равно вызывается. В порте модель — пустая строка.
        let kwd = kwd_with_room(room(None));
        let wall = Terrain::default();
        let floor = Terrain {
            terrain_id: 7,
            flags: terrain_flag::ROOM,
            ..Terrain::default()
        };
        let placement =
            add_torch(1, 1, TorchDirection::West, &wall, &floor, None, &kwd).expect("свет");
        assert!(!placement.has_model());
        assert!(placement.model.is_empty());
        // fallback-высота светлой комнаты.
        assert_eq!(placement.position[1], DEFAULT_TORCH_LIGHT_HEIGHT);
    }
}
