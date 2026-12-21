//! Hand-viewport: поднятое существо рисуется у курсора отдельно от мира.
//!
//! Порт `KeeperHandState` (353-369) и `InHandLoaderCreatureModelContainer`:
//! для каждого `InHand`-существа создаётся `CreatureViewControl` сразу с
//! `Creature.AnimationType.IN_HAND`. `KeeperHandState.updateHand` ставит
//! модель в `queueNode` с масштабом 500 и поворотом `-QUARTER_PI` вокруг
//! `(-1, 1, 0)`, а `setPosition(x, y)` переносит её к курсору.
//!
//! `CreatureViewSystem` поднятое существо не видит: `GameWorldController
//! .putToKeeperHand` снимает у него `Position` (и `CreatureAi`). Поэтому
//! мировая сцена не должна рисовать существо с флагом `hand_carried`;
//! вместо неё интегратор строит [`HandViewModel`].

use std::f32::consts::FRAC_PI_4;

use ok_assets::kwd::art::ArtResource;
use ok_assets::kwd::KwdFile;
use ok_game::world::WorldCreatureId;
use ok_game::World;

use crate::creature_view;

/// `KeeperHandState.CURSOR_ITEM_SIZE`: размер иконки предмета в руке.
pub const CURSOR_ITEM_SIZE: f32 = 32.0;
/// `KeeperHandState.CURSOR_ITEMS_INLINE`: иконок в строке.
pub const CURSOR_ITEMS_INLINE: usize = 4;
/// `KeeperHandState.CURSOR_ITEMS_LINES`: строк очереди.
pub const CURSOR_ITEMS_LINES: usize = 2;
/// Java Picture anchors at the bottom left (Y up); D3D uses top left.
fn queue_icon_rect(cursor: [f32; 2], index: usize) -> [f32; 4] {
    let row = (index / CURSOR_ITEMS_INLINE).min(CURSOR_ITEMS_LINES - 1);
    let column = index - row * CURSOR_ITEMS_INLINE;
    [cursor[0] + 75.0 + column as f32 * CURSOR_ITEM_SIZE,
        cursor[1] + (row as f32 - 1.0) * CURSOR_ITEM_SIZE,
        CURSOR_ITEM_SIZE, CURSOR_ITEM_SIZE]
}

pub(crate) fn queue_icon_commands<'a>(
    cursor: [f32; 2],
    items: impl ExactSizeIterator<Item = Option<&'a str>>,
) -> Vec<ok_ui::DrawCommand> {
    const COUNT: usize = CURSOR_ITEMS_INLINE * CURSOR_ITEMS_LINES;
    let overflow = items.len() > COUNT;
    let mut commands: Vec<_> = items.take(COUNT).enumerate().filter_map(|(index, name)| {
        let name = name.filter(|name| !name.is_empty())?;
        let path = format!("Textures/{}.png", name.replace('\\', "/"));
        Some(crate::hud_assets::hud_image(queue_icon_rect(cursor, index), path))
    }).collect();
    if overflow {
        commands.push(crate::hud_assets::hud_image(queue_icon_rect(cursor, COUNT),
            "Textures/GUI/Creatures/more_creatures.png"));
    }
    commands
}

/// `KeeperHandState.HAND_CAMERA_DISTANCE`: параллельная камера руки.
pub const HAND_CAMERA_DISTANCE: f32 = 10_000.0;
/// `KeeperHandState.HAND_CAMERA_FAR_PLANE`.
pub const HAND_CAMERA_FAR_PLANE: f32 = HAND_CAMERA_DISTANCE * 2.0;
/// `KeeperHandState`: `queueNode.setLocalScale(500)`.
pub const HAND_MODEL_SCALE: f32 = 500.0;
/// `KeeperHandState`: ось `queueNode.setLocalRotation`.
pub const HAND_MODEL_ROTATION_AXIS: [f32; 3] = [-1.0, 1.0, 0.0];
/// `KeeperHandState`: угол `queueNode.setLocalRotation`
/// (`-FastMath.QUARTER_PI`).
pub const HAND_MODEL_ROTATION_ANGLE: f32 = -FRAC_PI_4;

/// Одна модель hand-viewport для существа в руке.
///
/// Поля повторяют данные, которые `KeeperHandState` передаёт сцене:
/// анимация `IN_HAND` из KWD, позиция у курсора, масштаб и поворот.
#[derive(Debug, Clone, PartialEq)]
pub struct HandViewModel {
    /// Существо мира, если модель собрана через [`HandViewModel::from_world`].
    pub creature: Option<WorldCreatureId>,
    /// `getInHandMesh()`: `Creature.getAnimation(IN_HAND)`.
    pub model: ArtResource,
    /// Тип анимации, выбранный существующим [`creature_view`]
    /// (`Creature.AnimationType.IN_HAND`).
    pub animation: u8,
    /// `CreatureViewControl.isStopAnimation`: `IN_HAND` повторяется.
    pub repeat: bool,
    /// `KeeperHandState.setPosition`: позиция курсора в экранных пикселях
    /// (как `MouseEvent.getX/getY` в `PlayerInteractionState:720`).
    pub cursor: [f32; 2],
    /// `queueNode.setLocalScale(500)`.
    pub scale: f32,
    /// `queueNode` rotation `(-1, 1, 0)` на `-QUARTER_PI`, кватернион
    /// `(x, y, z, w)`.
    pub rotation: [f32; 4],
    /// `InHand.index`: 0 — верхний предмет очереди (следующий на сброс).
    pub index: i32,
    /// `InHand.playerId`: чей hand-viewport строит модель.
    pub player_id: u8,
}

/// KeeperHandState only draws an object model if getInHandMesh() is present.
/// An icon, world mesh, or a gold cursor is not a substitute for that clip.
#[cfg(any(windows, test))]
pub(crate) fn held_object_resource(kwd: &KwdFile, id: u8) -> Option<&ArtResource> {
    let art = kwd.objects.as_ref()?.get(&id)?.in_hand_mesh_resource.as_ref()?;
    (!art.name.is_empty() && !matches!(art.data, ok_assets::kwd::art::ArtResourceData::None)).then_some(art)
}

impl HandViewModel {
    /// Модель руки по `creature_id`.
    ///
    /// `None`, если у существа нет `animation_type::IN_HAND`: Java в этом
    /// случае тоже не создаёт `itemNode` (`getInHandMesh() == null`).
    pub fn from_creature(
        kwd: &KwdFile,
        creature_id: i16,
        cursor: [f32; 2],
        player_id: u8,
        index: i32,
    ) -> Option<Self> {
        // Выбор анимации — через существующий `creature_view`, а не
        // отдельная копия правил `InHandLoader`.
        let animation = creature_view::hand_view_animation();
        let model = kwd
            .creatures
            .as_ref()?
            .get(&creature_id)?
            .animation(animation)?
            .clone();
        Some(Self {
            creature: None,
            model,
            animation,
            repeat: creature_view::hand_view_repeats(),
            cursor,
            scale: HAND_MODEL_SCALE,
            rotation: hand_model_rotation(),
            index,
            player_id,
        })
    }

    /// Worldless hand model: held creatures are absent from the visible map rows.
    pub fn from_visual(
        creature: &ok_game::scene_entities::CreatureVisual, kwd: &KwdFile,
        cursor: [f32; 2], player_id: u8, index: i32,
    ) -> Option<Self> {
        if !creature.animation.hand_carried { return None; }
        let mut model = Self::from_creature(kwd, creature.creature_id, cursor, player_id, index)?;
        model.creature = Some(creature.id);
        Some(model)
    }

    /// Модель руки для существа мира. `None`, если существо не в руке:
    /// `InHandLoader` подписан только на `InHand`-сущности.
    pub fn from_world(
        world: &World,
        kwd: &KwdFile,
        id: WorldCreatureId,
        cursor: [f32; 2],
        player_id: u8,
        index: i32,
    ) -> Option<Self> {
        let creature = world.creature(id)?;
        if !creature.hand_carried() {
            return None;
        }
        Self::from_creature(kwd, creature.creature_id, cursor, player_id, index).map(
            |mut model| {
                model.creature = Some(id);
                model
            },
        )
    }
}

/// Поворот `queueNode` из `KeeperHandState` в кватернион `(x, y, z, w)`.
///
/// Java: `rotation.fromAngleAxis(-QUARTER_PI, new Vector3f(-1, 1, 0))`.
pub fn hand_model_rotation() -> [f32; 4] {
    let axis = HAND_MODEL_ROTATION_AXIS;
    let length = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let half = HAND_MODEL_ROTATION_ANGLE * 0.5;
    let (sin, cos) = half.sin_cos();
    let k = sin / length;
    [axis[0] * k, axis[1] * k, axis[2] * k, cos]
}

/// Порт `CreatureViewSystem`: поднятое существо скрыто из мира.
///
/// Java `GameWorldController.putToKeeperHand` снимает `Position`, поэтому
/// мировая сцена его не рисует. В Rust сущность остаётся с флагом
/// `WorldCreature::hand_carried`; интегратор проверяет его перед мировой
/// отрисовкой и строит [`HandViewModel`] вместо неё.
#[allow(unused_imports)] // API для интегратора появится в `scene`.
pub(crate) use crate::creature_view::hidden_in_world;

/// Ready-to-draw geometry for the current hand item, not part of the world scene.
#[cfg(windows)]
pub(crate) struct HandOverlay {
    pub(crate) batches: Vec<HandBatch>,
    pub(crate) unique: bool,
    bounds: [f32; 4],
}

#[cfg(windows)]
pub(crate) struct HandBatch {
    pub(crate) texture: Option<String>,
    pub(crate) alpha_blend: bool,
    pub(crate) alpha_additive: bool,
    pub(crate) double_sided: bool,
    pub(crate) vertices: Vec<HandVertex>,
    depth: f32,
}

#[cfg(windows)]
impl HandOverlay {
    pub(crate) fn from_mesh(
        cursor: [f32; 2],
        mesh: crate::mesh_cache::MeshData,
        unique: bool,
    ) -> Option<Self> {
        let project = crate::hand_projection::HandProjection::new(
            cursor, hand_model_rotation(), HAND_MODEL_SCALE,
            HAND_CAMERA_DISTANCE, 1.0, HAND_CAMERA_FAR_PLANE,
        );
        let mut batches: Vec<_> = mesh.groups.into_iter().filter_map(|group| {
            let vertices = hand_group_vertices(&group, project);
            let (min, max) = vertex_extent(&vertices)?;
            Some(HandBatch {
                texture: group.texture,
                alpha_blend: group.alpha_blend,
                alpha_additive: group.alpha_additive,
                double_sided: group.double_sided,
                vertices,
                depth: (min[2] + max[2]) * 0.5,
            })
        }).collect();
        if batches.is_empty() {
            return None;
        }
        // Opaque first; larger Z for transparent meshes is farther away.
        batches.sort_by(|a, b| match (a.alpha_blend, b.alpha_blend) {
            (true, true) => b.depth.total_cmp(&a.depth),
            (a, b) => a.cmp(&b),
        });
        let (min, max) = batches.iter().filter_map(|batch| vertex_extent(&batch.vertices))
            .reduce(|(min, max), (low, high)| (
                std::array::from_fn(|axis| min[axis].min(low[axis])),
                std::array::from_fn(|axis| max[axis].max(high[axis])),
            ))?;
        let bounds = [min[0], min[1], max[0] - min[0], max[1] - min[1]];
        Some(Self { batches, unique, bounds })
    }

    /// Physical window coordinates [x, y, width, height] (before viewport clipping).
    #[allow(dead_code)] // The tooltip-layout integration uses this rect.
    pub(crate) fn screen_bounds(&self) -> [f32; 4] {
        self.bounds
    }
}

#[cfg(any(windows, test))]
fn vertex_extent(vertices: &[HandVertex]) -> Option<([f32; 3], [f32; 3])> {
    let first = vertices.first()?;
    let mut min = [first.x, first.y, first.z];
    let mut max = min;
    for v in vertices.iter().skip(1) {
        for (i, x) in [v.x, v.y, v.z].into_iter().enumerate() {
            min[i] = min[i].min(x);
            max[i] = max[i].max(x);
        }
    }
    Some((min, max))
}

/// D3D9's XYZRHW + DIFFUSE + TEX1 layout; true vertex depth is retained.
#[cfg(any(windows, test))]
#[repr(C)]
pub(crate) struct HandVertex {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) z: f32,
    pub(crate) rhw: f32,
    pub(crate) color: u32,
    pub(crate) u: f32,
    pub(crate) v: f32,
}

#[cfg(any(windows, test))]
pub(crate) fn hand_group_vertices(
    group: &crate::mesh_cache::MeshGroup,
    project: crate::hand_projection::HandProjection,
) -> Vec<HandVertex> {
    let mut vertices = Vec::with_capacity(group.indices.len());
    for triangle in group.indices.chunks_exact(3) {
        let [a, b, c] = [triangle[0], triangle[1], triangle[2]].map(|index| index as usize);
        let (Some(a_pos), Some(b_pos), Some(c_pos)) = (
            group.positions.get(a),
            group.positions.get(b),
            group.positions.get(c),
        ) else {
            continue;
        };
        for (index, position) in [(a, a_pos), (b, b_pos), (c, c_pos)] {
            let [x, y, z] = project.project(*position);
            let [u, v] = group.uvs.get(index).copied().unwrap_or_default();
            vertices.push(HandVertex { x, y, z, u, v, color: 0xFFFF_FFFF, rhw: 1.0 });
        }
    }
    vertices
}

/// Visibility in PlayerInteractionState.updateCursor after possession/cinematics
/// have hidden the gameplay pointer. A spell makes the whole layer visible.
#[cfg(any(windows, test))]
pub(crate) fn held_model_visible(
    use_cursors: bool,
    reaction: bool,
    over_gui: bool,
    spell: bool,
    hold_cursor: bool,
) -> bool {
    !use_cursors || (!reaction && !over_gui && (spell || hold_cursor))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use ok_assets::kwd::art::ArtResourceData;
    use ok_assets::kwd::creatures::{animation_type, Creature};

    use super::*;

    #[test]
    fn hand_queue_keeps_empty_slots_and_marks_more_than_eight() {
        let commands = queue_icon_commands([200.0, 150.0],
            [Some("Gold"), None, Some("Chicken"), Some("Imp"), Some("A"), Some("B"),
                Some("C"), Some("D"), Some("E")].into_iter());
        assert_eq!(commands.len(), 8);
        assert_eq!(commands[0].rect, [275.0, 118.0, 32.0, 32.0]);
        assert_eq!(commands[1].rect, [339.0, 118.0, 32.0, 32.0]);
        assert_eq!(commands[3].rect, [275.0, 150.0, 32.0, 32.0]);
        let last = commands.last().unwrap();
        assert_eq!(last.rect, [403.0, 150.0, 32.0, 32.0]);
        assert!(matches!(&last.kind, ok_ui::DrawKind::Image { texture, .. }
            if texture == "Textures/GUI/Creatures/more_creatures.png"));
        assert!(queue_icon_commands([0.0; 2], [None].into_iter()).is_empty());
    }


    fn art_resource(name: &str) -> ArtResource {
        ArtResource {
            name: name.into(),
            flags: 0,
            type_raw: 6,
            r#type: Some(ok_assets::kwd::art::ArtResourceType::AnimatingMesh),
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::AnimatingMesh {
                frames: 10,
                fps: 30,
                start_dist: 0,
                end_dist: 0,
            },
        }
    }

    fn kwd_with_in_hand(model: Option<ArtResource>) -> KwdFile {
        let mut animations: HashMap<u8, Option<ArtResource>> = HashMap::new();
        if let Some(model) = model {
            animations.insert(animation_type::IN_HAND, Some(model));
        }
        let creature = Creature {
            creature_id: 7,
            animations,
            ..Creature::default()
        };
        KwdFile {
            creatures: Some([(7, creature)].into_iter().collect()),
            ..KwdFile::default()
        }
    }

    #[test]
    fn gold_and_unmodelled_items_do_not_borrow_world_or_icon_art() {
        use ok_assets::kwd::catalog::GameObject;
        let def = |id, held| GameObject { object_id: id,
            mesh_resource: Some(art_resource("on-floor")),
            in_hand_icon_resource: Some(art_resource("ObjectIcons")),
            in_hand_mesh_resource: held, ..Default::default() };
        let kwd = KwdFile { objects: Some([
            (1, def(1, None)), (3, def(3, Some(art_resource("")))),
            (9, def(9, Some(art_resource("Chicken-swing")))),
            ].into_iter().collect()), ..Default::default() };
        assert!(held_object_resource(&kwd, 1).is_none());
        assert!(held_object_resource(&kwd, 3).is_none());
        assert_eq!(held_object_resource(&kwd, 9).unwrap().name, "Chicken-swing");
    }

    #[test]
    #[ignore = "requires original Objects.kwd and Meshes.WAD"]
    fn actual_chicken_hand_model_is_textured_and_moves_in_the_hand_viewport() {
        let kwd = KwdFile::load(std::env::var_os("OPENKEEPER_TEST_OBJECTS_KWD").expect("Objects.kwd")).unwrap();
        let path = std::env::var_os("OPENKEEPER_TEST_MESHES_WAD").expect("Meshes.WAD");
        let mut meshes = crate::mesh_cache::MeshCache::open(std::path::Path::new(&path)).unwrap();
        for id in [1, 2, 3] { assert!(held_object_resource(&kwd, id).is_none()); }
        let res = held_object_resource(&kwd, 9).expect("Chicken-swing");
        let projection = crate::hand_projection::HandProjection::new([512.,384.], hand_model_rotation(),
            HAND_MODEL_SCALE, HAND_CAMERA_DISTANCE, 1.0, HAND_CAMERA_FAR_PLANE);
        let sample = |meshes: &mut crate::mesh_cache::MeshCache, t| {
            let mesh = creature_view::animated_resource_mesh(res,t,true,meshes,true).unwrap();
            assert!(mesh.groups.iter().any(|g| g.texture.as_ref().is_some_and(|tex| !tex.is_empty())));
            mesh.groups.iter().flat_map(|g| hand_group_vertices(g,projection)).collect::<Vec<_>>()
        };
        let a = sample(&mut meshes,0.);
        let b = sample(&mut meshes,0.33);
        let (lo, hi) = vertex_extent(&a).unwrap();
        assert!((hi[0]-lo[0]) > 8. && (hi[1]-lo[1]) > 8. && lo[2] > 0. && hi[2] < 1.);
        assert!(a.iter().zip(b).any(|(x,y)| (x.x-y.x).abs() + (x.y-y.y).abs() > 0.1));
    }

    #[test]
    fn frozen_hand_observation_outlives_the_world_and_drives_views_and_hand_model() {
        use ok_assets::kwd::{
            creatures::creature_flag, things::{CreatureThing, KeeperCreature, Thing}, terrain::Terrain,
            GameMap, LevelInfo, Tile, BridgeTerrainType,
        };
        use ok_game::scene_entities::CreatureVisuals;
        let mut kwd = kwd_with_in_hand(Some(art_resource("Keeper-Hand")));
        kwd.creatures.as_mut().unwrap().get_mut(&7).unwrap().flags |= creature_flag::CAN_BE_PICKED_UP;
        kwd.map = Some(GameMap { width: 1, height: 1, tiles: vec![Tile {
            terrain_id: 1, player_id: 3, bridge: BridgeTerrainType::None, unknown: 0,
        }] });
        kwd.level = Some(LevelInfo { ticks_per_sec: 20, ..Default::default() });
        kwd.terrain_tiles = Some([(1, Terrain { terrain_id: 1, ..Default::default() })].into());
        kwd.things = Some(vec![Thing::KeeperCreature(KeeperCreature { player_id: 3,
            base: CreatureThing { creature_id: 7, level: 1, initial_health: 100, ..Default::default() },
            ..Default::default() })]);
        let mut world = World::new(&kwd, &[3]).unwrap();
        let id = world.creatures().next().unwrap().0;
        let before = CreatureVisuals::capture(&world, &kwd);
        assert_eq!(world.take_hand_creature_by_id(3, id), Some(id));
        let held = CreatureVisuals::capture(&world, &kwd);
        drop(world);
        let mut views = creature_view::CreatureViews::default();
        views.observe_from(&before, &kwd);
        assert!(!views.is_hidden_in_world(id));
        assert!(HandViewModel::from_visual(before.get(id).unwrap(), &kwd, [3.,4.],3,0).is_none());
        views.observe_from(&held, &kwd);
        views.advance_from(&held, &kwd, 1. / 60.);
        assert!(views.is_hidden_in_world(id));
        let hand = HandViewModel::from_visual(held.get(id).unwrap(), &kwd, [3.,4.],3,0).unwrap();
        assert_eq!((hand.creature, hand.model.name.as_str(), hand.animation),
            (Some(id), "Keeper-Hand", animation_type::IN_HAND));
    }

    #[test]
    fn creature_model_uses_in_hand_animation_and_keeper_hand_transform() {
        let kwd = kwd_with_in_hand(Some(art_resource("Warrior-Hand")));
        let model = HandViewModel::from_creature(&kwd, 7, [320.0, 240.0], 1, 0)
            .expect("IN_HAND model");

        assert_eq!(model.model.name, "Warrior-Hand");
        assert_eq!(model.animation, animation_type::IN_HAND);
        assert_eq!(model.animation, creature_view::hand_view_animation());
        // `CreatureViewControl.isStopAnimation`: IN_HAND не останавливается.
        assert!(model.repeat);
        assert_eq!(model.cursor, [320.0, 240.0]);
        assert_eq!(model.scale, HAND_MODEL_SCALE);
        assert_eq!(model.rotation, hand_model_rotation());
        assert_eq!(model.index, 0);
        assert_eq!(model.player_id, 1);
        // `from_creature` не привязан к существу мира.
        assert_eq!(model.creature, None);
    }

    #[test]
    fn keeper_hand_visibility_follows_cursor_mode() {
        assert!(held_model_visible(true, false, false, false, true));
        assert!(held_model_visible(true, false, false, true, false));
        assert!(!held_model_visible(true, false, false, false, false));
        assert!(!held_model_visible(true, true, false, true, true));
        assert!(!held_model_visible(true, false, true, true, false));
        assert!(held_model_visible(false, false, true, false, false));
    }

    #[test]
    fn hand_group_keeps_depth_uv_and_skips_invalid_triangles() {
        use crate::{hand_projection::HandProjection, mesh_cache::MeshGroup};
        let group = MeshGroup {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 1.0, -1.0]],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2, 0, 1, 100, 0],
            ..MeshGroup::default()
        };
        let project = HandProjection::new([40.0, 50.0], [0.0, 0.0, 0.0, 1.0],
                                          10.0, 100.0, 1.0, 200.0);
        let vertices = hand_group_vertices(&group, project);
        assert_eq!(vertices.len(), 3);
        assert_eq!((vertices[0].x, vertices[0].y), (40.0, 50.0));
        assert_eq!((vertices[1].x, vertices[2].y), (50.0, 40.0));
        assert_eq!((vertices[1].u, vertices[2].v), (1.0, 1.0));
        assert!(vertices[1].z < vertices[0].z && vertices[0].z < vertices[2].z);
        assert!(vertices.iter().all(|v| v.rhw == 1.0 && v.color == u32::MAX));
        let (min, max) = vertex_extent(&vertices).expect("projected model extent");
        assert_eq!([min[0], min[1], max[0] - min[0], max[1] - min[1]],
                   [40.0, 40.0, 10.0, 10.0]);
    }

    #[test]
    #[ignore = "requires original DK2 Meshes.WAD via OPENKEEPER_TEST_MESHES_WAD"]
    fn actual_imp_hand_clip_moves_within_a_real_projected_mesh() {
        use crate::{hand_projection::HandProjection, mesh_cache::MeshCache};
        let path = std::env::var_os("OPENKEEPER_TEST_MESHES_WAD").expect("path to Meshes.WAD");
        let mut meshes = MeshCache::open(std::path::Path::new(&path)).expect("original Meshes.WAD");
        let name = "Imp_Swing(Picked_up)";
        let origin = meshes.local_origin(name).expect("KMF node origin");
        assert!((origin[1] + 0.1295).abs() < 0.001, "Y={}", origin[1]);
        let projection = HandProjection::new([512.0, 384.0], hand_model_rotation(),
            HAND_MODEL_SCALE, HAND_CAMERA_DISTANCE, 1.0, HAND_CAMERA_FAR_PLANE);
        let resource = art_resource(name);
        let make_mesh = |meshes: &mut MeshCache, time, held| {
            creature_view::animated_resource_mesh(&resource, time, true, meshes, held)
                .expect("real hand animation")
        };
        let as_vertices = |mesh: crate::mesh_cache::MeshData| {
            mesh.groups.iter().flat_map(|g| hand_group_vertices(g, projection)).collect::<Vec<_>>()
        };
        let raw_first = as_vertices(make_mesh(&mut meshes, 0.0, false));
        let first = as_vertices(make_mesh(&mut meshes, 0.0, true));
        let later = as_vertices(make_mesh(&mut meshes, 1.0, true));
        let expected = projection.project(origin.map(|x| x * 0.25));
        let origin_projected = projection.project([0.0; 3]);
        assert!((first[0].x - raw_first[0].x - (expected[0] - origin_projected[0])).abs() < 0.001);
        assert!((first[0].y - raw_first[0].y - (expected[1] - origin_projected[1])).abs() < 0.001);
        assert_eq!(first.len(), 187 * 3);
        assert_eq!(first.len(), later.len());
        assert!(first.iter().zip(later).any(|(a,b)| (a.y-b.y).abs() > 1.0));
        let (min, max) = vertex_extent(&first).expect("actual projected bounds");
        assert!(max[0] - min[0] > 20.0 && max[1] - min[1] > 20.0);
        assert!(min[2] > 0.0 && max[2] < 1.0 && max[2] > min[2]);
    }

    #[test]
    fn creature_without_in_hand_animation_has_no_hand_model() {
        let kwd = kwd_with_in_hand(None);
        assert!(HandViewModel::from_creature(&kwd, 7, [0.0, 0.0], 1, 0).is_none());
        // Нет и самого существа в KWD.
        assert!(HandViewModel::from_creature(&kwd, 99, [0.0, 0.0], 1, 0).is_none());
    }

    #[test]
    fn hand_rotation_is_minus_quarter_pi_about_keeper_hand_axis() {
        let q = hand_model_rotation();
        let length = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
        assert!((length - 1.0).abs() < 1e-6);

        // -45° вокруг (-1, 1, 0): q = (sin(π/8)/√2, -sin(π/8)/√2, 0, cos(π/8)).
        let half = HAND_MODEL_ROTATION_ANGLE * 0.5;
        let norm = 2f32.sqrt();
        let sin_half = half.sin();
        let expected = [
            -sin_half / norm,
            sin_half / norm,
            0.0,
            half.cos(),
        ];
        for (actual, expected) in q.into_iter().zip(expected) {
            assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
        }
    }

    #[test]
    fn camera_constants_match_keeper_hand_state() {
        assert_eq!(HAND_CAMERA_DISTANCE, 10_000.0);
        assert_eq!(HAND_CAMERA_FAR_PLANE, 20_000.0);
        assert_eq!(CURSOR_ITEM_SIZE, 32.0);
        assert_eq!(CURSOR_ITEMS_INLINE, 4);
        assert_eq!(CURSOR_ITEMS_LINES, 2);
    }
}
