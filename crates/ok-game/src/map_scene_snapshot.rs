//! Read-only map and scene projection. The simulation is the only writer.
//! Old published views remain valid; a changed tile copies only its slab.
use std::{collections::BTreeMap, sync::Arc};

use ok_assets::kwd::{terrain::{terrain_flag, Terrain}, KwdFile};

use crate::{
    level_simulation::LevelPhase,
    navigation::Point,
    tile_selection::TileIndex,
    world::{DoorViewState, RoomInstance, TileState, World, WorldDoorId, WorldObject, WorldObjectId, WorldTrap},
};

const SLAB: usize = 256;

#[derive(Debug, Clone)]
struct MapTile {
    state: TileState,
    visible: bool,
    explored: bool,
    perceived: bool,
    render_terrain: u8,
    blocked: bool,
}

impl MapTile {
    fn new(world: &World, state: &TileState) -> Self {
        let (x, y) = (state.x, state.y);
        Self {
            state: state.clone(),
            visible: world.is_visible(x, y),
            explored: world.is_explored(x, y),
            perceived: world.is_perceived(x, y),
            render_terrain: world.render_terrain_id(x, y).unwrap_or(state.terrain_id),
            blocked: world.is_block((i32::from(x), i32::from(y))),
        }
    }

    fn changes_geometry(&self, other: &Self) -> bool {
        let (a, b) = (&self.state, &other.state);
        self.render_terrain != other.render_terrain
            || self.visible != other.visible
            || self.explored != other.explored
            || self.perceived != other.perceived
            || (a.terrain_id, a.owner_id, a.room_id, a.bridge, a.random_texture_index)
                != (b.terrain_id, b.owner_id, b.room_id, b.bridge, b.random_texture_index)
            || (a.selected_by, a.flashed_by) != (b.selected_by, b.flashed_by)
    }
}

/// Event facts at the exact phase: never infer consecutive events from the
/// coalescing latest-frame slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapTileChange {
    pub tile: Point,
    pub old_terrain: u8,
    pub terrain: u8,
    pub old_owner: u8,
    pub owner: u8,
    pub explored: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SceneDoor {
    pub id: WorldDoorId,
    pub point: Point,
    pub door_id: u8,
    pub owner_id: u8,
    pub view: DoorViewState,
    rotation: f32,
}

impl SceneDoor {
    pub fn rotation(&self) -> f32 { self.rotation }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SceneGoldPile {
    pub room_index: u32,
    pub tile: Point,
    pub amount: i32,
    pub capacity: i32,
    pub owner: u8,
}

/// A single immutable projection for terrain, static geometry and dynamic
/// map objects. It has no tick methods, mutable entities or simulation state.
#[derive(Debug, Clone)]
pub struct MapSceneSnapshot {
    pub width: u16,
    pub height: u16,
    pub rooms: Arc<[RoomInstance]>,
    pub geometry_revision: u64,
    pub dungeon_heart: Option<TileIndex>,
    chunks: Arc<[Arc<[MapTile]>]>,
    level_variables: Arc<BTreeMap<i32, i32>>,
    objects: Arc<[(WorldObjectId, SceneObject)]>,
    doors: Arc<[SceneDoor]>,
    traps: Arc<[WorldTrap]>,
    gold: Arc<[SceneGoldPile]>,
    logic_time: f64,
    logic_hz: u16,
}

#[derive(Debug, Clone)]
struct SceneObject {
    // Reuse the object's scalar model/position value; never retain its ECS slot.
    object: WorldObject,
    is_crate: bool,
    banner_time: Option<f32>,
}

impl MapSceneSnapshot {
    pub fn new(world: &World, _kwd: &KwdFile, viewer: u8) -> Self {
        Self {
            width: world.width,
            height: world.height,
            rooms: world.rooms.clone().into(),
            geometry_revision: 0,
            dungeon_heart: world.keeper(viewer).and_then(|k| k.dungeon_heart_location()),
            chunks: world.tiles.chunks(SLAB)
                .map(|chunk| chunk.iter().map(|tile| MapTile::new(world, tile)).collect::<Arc<[_]>>())
                .collect(),
            level_variables: Arc::new(world.map_snapshot_variables()),
            objects: Self::capture_objects(world),
            doors: Self::capture_doors(world),
            traps: world.traps().into(),
            gold: Self::capture_gold(world),
            logic_time: world.logic_time(),
            logic_hz: world.logic_ticks_per_second(),
        }
    }

    pub fn start(world: &mut World, kwd: &KwdFile, viewer: u8) -> Self {
        world.track_map_snapshot_writes();
        Self::new(world, kwd, viewer)
    }

    pub fn observe(
        &mut self, world: &mut World, _kwd: &KwdFile, viewer: u8,
        dirty_tiles: &[Point], phase: LevelPhase,
    ) -> Vec<MapTileChange> {
        let mut written = world.take_map_snapshot_writes();
        written.extend_from_slice(dirty_tiles);
        written.sort_unstable();
        written.dedup();
        let mut changes = Vec::new();
        let mut geometry_changed = false;
        let mut room_geometry_may_change = false;

        for (x, y) in written {
            let Some(state) = world.tile(x, y) else { continue };
            let index = usize::from(y) * usize::from(self.width) + usize::from(x);
            let next = MapTile::new(world, state);
            let old = &self.chunks[index / SLAB][index % SLAB];
            let geometry = old.changes_geometry(&next);
            if !geometry && (old.state.health, old.state.max_health, old.state.gold, old.state.mana_gain)
                == (state.health, state.max_health, state.gold, state.mana_gain)
            {
                continue;
            }
            geometry_changed |= geometry;
            room_geometry_may_change |=
                (old.state.terrain_id, old.state.room_id) != (state.terrain_id, state.room_id);
            if (old.state.terrain_id, old.state.owner_id) != (state.terrain_id, state.owner_id) {
                changes.push(MapTileChange {
                    tile: (x, y),
                    old_terrain: old.state.terrain_id, terrain: state.terrain_id,
                    old_owner: old.state.owner_id, owner: state.owner_id, explored: next.explored,
                });
            }
            Arc::make_mut(&mut Arc::make_mut(&mut self.chunks)[index / SLAB])[index % SLAB] = next;
        }
        // Preserve the producer's dirty-list order for one-shot terrain effects.
        if changes.len() > 1 {
            let order: BTreeMap<_, _> = dirty_tiles.iter().enumerate()
                .fold(BTreeMap::new(), |mut map, (i, &p)| { map.entry(p).or_insert(i); map });
            changes.sort_by_key(|cue| order.get(&cue.tile).copied().unwrap_or(usize::MAX));
        }

        if matches!(phase, LevelPhase::Logic(_)) {
            let room_index_changed = self.rooms.len() != world.rooms.len() ||
                self.rooms.iter().zip(&world.rooms).any(|(a, b)|
                    (a.room_id, a.owner_id, a.destroyed, a.coordinates.len())
                        != (b.room_id, b.owner_id, b.destroyed, b.coordinates.len()));
            if room_geometry_may_change || room_index_changed || self.rooms.iter().zip(&world.rooms)
                .any(|(a, b)| (a.health, a.max_health) != (b.health, b.max_health))
            {
                self.rooms = world.rooms.clone().into();
            }
            let doors = Self::capture_doors(world);
            geometry_changed |= self.doors.len() != doors.len()
                || self.doors.iter().zip(doors.iter()).any(|(a, b)| (a.id, a.point) != (b.id, b.point));
            self.doors = doors;
            geometry_changed |= room_index_changed;
            self.traps = world.traps().into();
            self.gold = Self::capture_gold(world);
            self.dungeon_heart = world.keeper(viewer).and_then(|k| k.dungeon_heart_location());
        }
        self.logic_time = world.logic_time();
        self.objects = Self::capture_objects(world);
        geometry_changed |= !dirty_tiles.is_empty();
        if geometry_changed {
            self.geometry_revision = self.geometry_revision.wrapping_add(1);
        }
        changes
    }

    fn capture_objects(world: &World) -> Arc<[(WorldObjectId, SceneObject)]> {
        world.visible_objects().map(|(id, object)| (id, SceneObject {
            object: object.clone(),
            is_crate: world.has_crate_component(id),
            banner_time: world.call_to_arms_animation_time(id),
        })).collect()
    }

    fn capture_doors(world: &World) -> Arc<[SceneDoor]> {
        world.door_views().filter_map(|(id, view)| {
            let door = world.door(id)?;
            Some(SceneDoor { id, view, point: door.point, door_id: door.door_id,
                owner_id: door.owner_id, rotation: door.rotation() })
        }).collect()
    }

    fn capture_gold(world: &World) -> Arc<[SceneGoldPile]> {
        world.treasuries().flat_map(|(room_index, storage)| {
            storage.piles().filter_map(move |(tile, amount)| {
                let room = world.rooms.get(room_index as usize).filter(|room| !room.destroyed)?;
                if amount <= 0 || world.tile(tile.0, tile.1)?.room_id != Some(room_index)
                    || !world.is_visible(tile.0, tile.1)
                {
                    return None;
                }
                Some(SceneGoldPile { room_index, tile, amount,
                    capacity: storage.gold_per_tile(), owner: room.owner_id })
            })
        }).collect()
    }

    fn at(&self, x: u16, y: u16) -> Option<&MapTile> {
        if x >= self.width || y >= self.height { return None; }
        let index = usize::from(y) * usize::from(self.width) + usize::from(x);
        self.chunks.get(index / SLAB)?.get(index % SLAB)
    }

    pub fn tiles(&self) -> impl Iterator<Item = &TileState> {
        self.chunks.iter().flat_map(|chunk| chunk.iter().map(|t| &t.state))
    }
    pub fn tile(&self, x: u16, y: u16) -> Option<&TileState> { Some(&self.at(x, y)?.state) }
    pub fn is_visible(&self, x: u16, y: u16) -> bool { self.at(x, y).is_some_and(|t| t.visible) }
    pub fn is_visible_at(&self, point: TileIndex) -> bool {
        to_point(point).is_some_and(|(x, y)| self.is_visible(x, y))
    }
    pub fn is_explored_at(&self, point: TileIndex) -> bool {
        to_point(point).is_some_and(|(x, y)| self.is_explored(x, y))
    }
    pub fn is_explored(&self, x: u16, y: u16) -> bool { self.at(x, y).is_some_and(|t| t.explored) }
    pub fn is_perceived(&self, x: u16, y: u16) -> bool { self.at(x, y).is_some_and(|t| t.perceived) }
    pub fn is_block(&self, point: TileIndex) -> bool {
        to_point(point).and_then(|(x, y)| self.at(x, y)).is_none_or(|t| t.blocked)
    }
    pub fn render_terrain_id(&self, x: u16, y: u16) -> Option<u8> { Some(self.at(x, y)?.render_terrain) }
    pub fn render_terrain<'a>(&self, kwd: &'a KwdFile, x: u16, y: u16) -> Option<&'a Terrain> {
        kwd.terrain_tiles.as_ref()?.get(&self.render_terrain_id(x, y)?)
    }
    pub fn terrain<'a>(&self, kwd: &'a KwdFile, tile: &TileState) -> Option<&'a Terrain> {
        kwd.terrain_tiles.as_ref()?.get(&tile.terrain_id)
    }
    fn flag_at(&self, kwd: &KwdFile, x: u16, y: u16, flag: u32) -> bool {
        self.tile(x, y).and_then(|tile| self.terrain(kwd, tile)).is_some_and(|t| t.has_flag(flag))
    }
    pub fn is_solid(&self, kwd: &KwdFile, x: u16, y: u16) -> bool {
        self.flag_at(kwd, x, y, terrain_flag::SOLID)
    }
    pub fn is_water(&self, kwd: &KwdFile, x: u16, y: u16) -> bool {
        self.flag_at(kwd, x, y, terrain_flag::WATER)
    }
    pub fn is_taggable(&self, kwd: &KwdFile, point: TileIndex) -> bool {
        to_point(point).is_some_and(|(x, y)| self.at(x, y)
            .is_some_and(|t| !t.explored || self.flag_at(kwd, x, y, terrain_flag::TAGGABLE)))
    }
    pub fn level_variable(&self, id: i32) -> i32 {
        self.explicit_level_variable(id).unwrap_or(0)
    }
    pub fn explicit_level_variable(&self, id: i32) -> Option<i32> {
        self.level_variables.get(&id).copied()
    }
    pub fn visible_rooms(&self) -> impl Iterator<Item = (usize, &RoomInstance)> {
        self.rooms.iter().enumerate().filter(|(index, room)| {
            room.coordinates.iter().any(|&(x, y)| self.tile(x, y)
                .is_some_and(|tile| tile.room_id == Some(*index as u32) && self.is_visible(x, y)))
        })
    }
    pub fn visible_objects(&self) -> impl Iterator<Item = (WorldObjectId, &WorldObject)> {
        self.objects.iter().map(|(id, object)| (*id, &object.object))
    }
    fn find_object(&self, id: WorldObjectId) -> Option<&SceneObject> {
        self.objects.binary_search_by_key(&id, |(id, _)| *id).ok()
            .map(|i| &self.objects[i].1)
    }
    pub fn object(&self, id: WorldObjectId) -> Option<&WorldObject> { Some(&self.find_object(id)?.object) }
    pub fn has_crate_component(&self, id: WorldObjectId) -> bool {
        self.find_object(id).is_some_and(|o| o.is_crate)
    }
    pub fn call_to_arms_animation_time(&self, id: WorldObjectId) -> Option<f32> {
        self.find_object(id)?.banner_time
    }
    pub fn doors(&self) -> impl Iterator<Item = &SceneDoor> { self.doors.iter() }
    pub fn doors_with_ids(&self) -> impl Iterator<Item = (WorldDoorId, &SceneDoor)> {
        self.doors.iter().map(|d| (d.id, d))
    }
    pub fn door_views(&self) -> impl Iterator<Item = (WorldDoorId, DoorViewState)> + '_ {
        self.doors.iter().map(|d| (d.id, d.view))
    }
    pub fn door(&self, id: WorldDoorId) -> Option<&SceneDoor> {
        self.doors.binary_search_by_key(&id.index(), |d| d.id.index()).ok()
            .map(|i| &self.doors[i])
    }
    pub fn traps(&self) -> &[WorldTrap] { &self.traps }
    pub fn gold_piles(&self) -> &[SceneGoldPile] { &self.gold }
    pub fn logic_time(&self) -> f64 { self.logic_time }
    pub fn logic_ticks_per_second(&self) -> u16 { self.logic_hz }
}

fn to_point((x, y): TileIndex) -> Option<Point> {
    Some((x.try_into().ok()?, y.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};

    fn fixture() -> KwdFile {
        KwdFile {
            map: Some(GameMap { width: 24, height: 32, tiles: vec![Tile {
                terrain_id: 1, player_id: 2, bridge: BridgeTerrainType::None, unknown: 0,
            }; 24 * 32] }),
            terrain_tiles: Some([
                (1, Terrain { terrain_id: 1, flags: terrain_flag::SOLID, ..Terrain::default() }),
                (2, Terrain { terrain_id: 2, flags: terrain_flag::TAGGABLE, ..Terrain::default() }),
            ].into()),
            ..KwdFile::default()
        }
    }

    #[test]
    fn old_view_remains_stable_and_only_the_changed_slab_is_copied() {
        let kwd = fixture();
        let mut world = World::new(&kwd, &[3]).unwrap();
        let mut next = MapSceneSnapshot::start(&mut world, &kwd, 3);
        let previous = next.clone();
        // The write tracker is independent of render dirtiness: changing
        // only health should publish a new value without rebuilding geometry.
        world.tile_mut(2, 2).unwrap().health = 37;
        assert!(next.observe(&mut world, &kwd, 3, &[], LevelPhase::Logic(1)).is_empty());
        assert_ne!(previous.tile(2, 2).unwrap().health, 37);
        assert_eq!(next.tile(2, 2).unwrap().health, 37);
        assert_eq!(next.geometry_revision, previous.geometry_revision);
        assert!(!Arc::ptr_eq(&next.chunks[0], &previous.chunks[0]));
        assert!(Arc::ptr_eq(&next.chunks[1], &previous.chunks[1]));
        assert!(Arc::ptr_eq(&next.chunks[2], &previous.chunks[2]));
    }

    #[test]
    fn geometry_and_pick_agree_with_authoritative_fog_after_reveal_and_conceal() {
        let kwd = fixture();
        let mut world = World::new(&kwd, &[3]).unwrap();
        world.enable_fog_of_war(&kwd, 3);
        let mut map = MapSceneSnapshot::start(&mut world, &kwd, 3);
        assert!(map.is_block((4, 5)));
        assert!(!map.is_explored(4, 5));
        for (tick, reveal) in [(1, true), (2, false)] {
            world.tile_mut(4, 5).unwrap().terrain_id = 2;
            world.reveal_script_tiles_for(3, &[(4, 5)], reveal);
            let dirty = world.drain_dirty_tiles();
            map.observe(&mut world, &kwd, 3, &dirty, LevelPhase::Logic(tick));
            assert_eq!(map.is_block((4, 5)), world.is_block((4, 5)));
            assert_eq!(map.is_explored(4, 5), world.is_explored(4, 5));
            assert_eq!(map.is_taggable(&kwd, (4, 5)), world.is_taggable(&kwd, (4, 5)));
            assert_eq!(map.render_terrain_id(4, 5), world.render_terrain_id(4, 5));
        }
        assert!(map.is_block((-1, 5)));
    }

    #[test]
    fn skipped_display_view_does_not_erase_two_ordered_terrain_changes() {
        let kwd = fixture();
        let mut world = World::new(&kwd, &[3]).unwrap();
        let mut map = MapSceneSnapshot::start(&mut world, &kwd, 3);
        let old = map.clone();
        for p in [(1, 1), (2, 2)] {
            world.tile_mut(p.0, p.1).unwrap().terrain_id = 2;
        }
        let first = map.observe(&mut world, &kwd, 3, &[(2, 2), (1, 1)],
            LevelPhase::Logic(1));
        world.tile_mut(2, 2).unwrap().terrain_id = 1;
        let second = map.observe(&mut world, &kwd, 3, &[(2, 2)], LevelPhase::Logic(2));
        assert_eq!(old.render_terrain_id(2, 2), map.render_terrain_id(2, 2));
        assert_eq!(first.iter().map(|c| c.tile).collect::<Vec<_>>(), [(2, 2), (1, 1)]);
        assert_eq!((first[0].old_terrain, first[0].terrain), (1, 2));
        assert_eq!((second[0].old_terrain, second[0].terrain), (2, 1));
    }
}
