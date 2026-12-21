//! Owned audiovisual observations from an authoritative presentation boundary.
//! Consumers do not query a mutable world or a newer frame for old events.

use ok_assets::kwd::KwdFile;

use crate::{
    movement::position_tile,
    navigation::Point,
    world::{
        torture_wheel_upside_down, GameEvent, GameEventEntity, GameEventType, GeneratedEffect,
        PresentationEvents, World, WorldDoorId,
    },
};

/// The local scene takes an aggregate post-frame observation. The worker can
/// instead publish the same one-shot projection for each authoritative phase.
#[derive(Debug)]
pub struct PresentationSnapshot {
    pub events: PresentedEvents,
    pub doors: Vec<PresentedDoor>,
}

#[derive(Debug)]
pub struct PresentedEvents {
    pub viewer: u8,
    pub game_time: f64,
    pub gameplay: Vec<PresentedGameEvent>,
    pub effects: Vec<PresentedEffect>,
}

#[derive(Debug)]
pub struct PresentedGameEvent {
    pub event: GameEvent,
    pub tile: Option<Point>,
    /// None is a non-positional event, not an event hidden in fog.
    pub visible: Option<bool>,
    pub landing: Option<LandingSurface>,
    pub torture_trough: Option<TortureTrough>,
    pub live_portal: bool,
    pub effect_terrain_flags: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LandingSurface {
    pub terrain_id: Option<u8>,
    pub in_water: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TortureTrough {
    pub coals: bool,
    pub position: [f32; 2],
    pub terrain_flags: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresentedEffect {
    pub event: GeneratedEffect,
    pub visible: bool,
    pub terrain_flags: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentedDoor {
    pub id: WorldDoorId,
    pub door_id: u8,
    pub point: Point,
    pub visible: bool,
    pub open: bool,
    pub locked: bool,
    pub blueprint: bool,
}

impl PresentationSnapshot {
    pub fn capture(world: &World, kwd: &KwdFile, viewer: u8, batch: PresentationEvents) -> Self {
        Self {
            events: PresentedEvents::capture(world, kwd, viewer, batch),
            doors: capture_presentation_doors(world, viewer),
        }
    }
}

impl PresentedEvents {
    /// Observe the final visibility and terrain for this producer boundary.
    /// Never re-filter these one-shots against a subsequently published view.
    pub fn capture(world: &World, kwd: &KwdFile, viewer: u8, batch: PresentationEvents) -> Self {
        Self {
            viewer,
            game_time: world.game_time(),
            gameplay: batch.gameplay.into_iter()
                .map(|event| PresentedGameEvent::capture(world, kwd, viewer, event))
                .collect(),
            effects: batch.effects.into_iter().map(|event| {
                let visible = position_tile([event.position[0], event.position[2]])
                    .is_some_and(|(x, y)| visible_to(world, viewer, x, y));
                PresentedEffect {
                    event,
                    visible,
                    terrain_flags: terrain_flags_at(world, kwd, event.position),
                }
            }).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.gameplay.is_empty() && self.effects.is_empty()
    }
}

/// Continuous view data; not part of the one-shot event channel.
pub fn capture_presentation_doors(world: &World, viewer: u8) -> Vec<PresentedDoor> {
    world.door_views().filter_map(|(id, view)| {
        let door = world.door(id)?;
        Some(PresentedDoor {
            id, door_id: door.door_id, point: door.point,
            visible: visible_to(world, viewer, door.point.0, door.point.1),
            open: view.open, locked: view.locked, blueprint: view.blueprint,
        })
    }).collect()
}

impl PresentedGameEvent {
    fn capture(world: &World, kwd: &KwdFile, viewer: u8, event: GameEvent) -> Self {
        let tile = event_tile(&event);
        let visible = tile.map(|(x, y)| visible_to(world, viewer, x, y));
        let landing = if event.event_type == GameEventType::CreatureLand {
            tile.map(|(x, y)| LandingSurface {
                terrain_id: world.tile(x, y).map(|tile| tile.terrain_id),
                in_water: world.is_water(kwd, x, y),
            })
        } else { None };
        let torture_trough = if event.event_type == GameEventType::TortureWheel {
            observe_torture_trough(world, kwd, &event)
        } else { None };
        let live_portal = event.event_type == GameEventType::PortalPreparing
            && world.rooms.iter().any(|room| !room.destroyed && i32::from(room.room_id) == event.subject_id);
        let effect_terrain_flags = match event.event_type {
            GameEventType::PortalPreparing | GameEventType::CasinoJackpot | GameEventType::CasinoFireworks =>
                event.position.map_or(0, |position| terrain_flags_at(world, kwd, position)),
            _ => 0,
        };
        Self { event, tile, visible, landing, torture_trough, live_portal, effect_terrain_flags }
    }
}

fn visible_to(world: &World, viewer: u8, x: u16, y: u16) -> bool {
    world.tile(x, y).is_some() && world.is_visible_for(viewer, x, y)
}

pub fn event_tile(event: &GameEvent) -> Option<Point> {
    event.tile.or_else(|| event.position.and_then(|p| position_tile([p[0], p[2]])))
}

pub fn terrain_flags_at(world: &World, kwd: &KwdFile, position: [f32; 3]) -> u32 {
    // Match EffectCatalog::terrain_at, independently of fog's tile rounding.
    let (Ok(x), Ok(y)) = (u16::try_from(position[0].round() as i32),
        u16::try_from(position[2].round() as i32)) else { return 0; };
    world.tile(x, y).and_then(|tile| world.terrain(kwd, tile)).map_or(0, |terrain| terrain.flags)
}

fn observe_torture_trough(world: &World, kwd: &KwdFile, event: &GameEvent) -> Option<TortureTrough> {
    let GameEventEntity::Creature(victim) = event.entity? else { return None; };
    let creature = world.creature(victim)?;
    let tile = position_tile(creature.pose.position)?;
    let (_, trough) = world.objects().find(|(_, object)| {
        matches!(object.object_id, 62 | 63)
            && position_tile([object.position[0], object.position[2]]) == Some(tile)
    })?;
    torture_wheel_upside_down(tile, world.logic_time(), f32::from(world.logic_ticks_per_second()))
        .then(|| TortureTrough {
            coals: trough.object_id == 62,
            position: [trough.position[0], trough.position[2]],
            terrain_flags: terrain_flags_at(world, kwd, trough.position),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::{terrain::{terrain_flag, Terrain}, BridgeTerrainType, GameMap, Tile};

    #[test]
    fn ordered_observations_own_fog_recipient_and_terrain_facts() {
        fn require_send<T: Send>() {}
        require_send::<PresentationSnapshot>();
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 4, height: 3,
                tiles: (0..12).map(|index| Tile {
                    terrain_id: if index == 6 { 2 } else { 1 },
                    player_id: if index == 5 { 3 } else { 2 },
                    bridge: BridgeTerrainType::None, unknown: 0,
                }).collect(),
            }),
            terrain_tiles: Some([
                (1, Terrain { terrain_id: 1, flags: terrain_flag::SOLID | terrain_flag::OWNABLE, ..Terrain::default() }),
                (2, Terrain { terrain_id: 2, flags: terrain_flag::WATER, ..Terrain::default() }),
            ].into()),
            ..KwdFile::default()
        };
        let mut world = World::new(&kwd, &[2, 3]).unwrap();
        world.enable_fog_of_war(&kwd, 3);
        assert!(world.is_visible(1, 1));
        assert!(!world.is_visible(2, 1));
        world.emit_game_event(GameEvent::new(GameEventType::CreatureLand).at_tile((2, 1)));
        world.emit_game_event(GameEvent::new(GameEventType::HandSlap).to_player(3));
        world.emit_generated_effect(7, [1.0, 0.0, 1.0], 0.25);
        world.emit_generated_effect(8, [2.0, 0.0, 1.0], 0.75);
        let drained = world.take_presentation_events();
        let frame = PresentationSnapshot::capture(&world, &kwd, 3, drained);
        world.disable_fog_of_war();
        world.alter_terrain(&kwd, 2, 1, 1, 3);
        assert!(world.is_visible(2, 1));
        assert!(!world.is_water(&kwd, 2, 1));
        assert_eq!(frame.events.gameplay[0].visible, Some(false));
        assert_eq!(frame.events.gameplay[0].landing, Some(LandingSurface { terrain_id: Some(2), in_water: true }));
        assert_eq!(frame.events.gameplay[1].event.player, Some(3));
        assert_eq!(frame.events.gameplay[1].visible, None);
        assert_eq!(frame.events.effects.iter().map(|cue| (cue.event.effect_id, cue.visible)).collect::<Vec<_>>(), [(7, true), (8, false)]);
        assert_eq!(frame.events.effects[1].event.yaw, 0.75);
        assert_eq!(frame.events.effects[1].terrain_flags, terrain_flag::WATER);
        let drained = world.take_presentation_events();
        assert!(drained.gameplay.is_empty() && drained.effects.is_empty());
    }
}
