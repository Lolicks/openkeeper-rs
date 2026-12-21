//! Replaceable pointer observations. A probe never executes an action or
//! grants permissions: queued actions validate again against the live world.
use std::collections::HashSet;

use ok_assets::kwd::{catalog::object_flag, creatures::creature_flag, variables::MiscType, KwdFile};

use crate::{
    hover_tooltip::{self, Hovered, MainTexts},
    level_simulation::LevelSimulation,
    player_hand_input::HandItem,
    tile_selection::TileRect,
    world::{map_info::{DoorPlacementFailure, TrapPlacementFailure, WORKSHOP_ROOM_ID}, KeeperSpellTarget, World},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewTool {
    None,
    Room(u8),
    Door(u8),
    Trap(u8),
    Sell,
    Spell(i16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputProbe {
    pub tile: (u16, u16),
    pub start: (i32, i32),
    pub end: (i32, i32),
    pub hovered: Option<Hovered>,
    pub tool: PreviewTool,
    /// Keep a hover answer for the old top item from validating a new one.
    pub hand_serial: Option<u64>,
}

#[derive(Debug)]
pub struct InputFeedback {
    pub probe: InputProbe,
    pub tooltip: Option<String>,
    pub placement_valid: bool,
    pub cost: Option<i64>,
    pub sale: Option<i32>,
    pub castable: bool,
    pub drop_valid: bool,
    pub pickable: bool,
    pub interactable: bool,
}

impl InputFeedback {
    pub fn capture(
        probe: InputProbe, world: &World, simulation: &LevelSimulation,
        kwd: &KwdFile, texts: &MainTexts, viewer: u8,
    ) -> Self {
        let InputProbe { tile, start, end, tool, .. } = probe;
        let visible_target = probe.hovered.filter(|_| world.is_explored(tile.0, tile.1));
        let gold = world.keeper(viewer).map_or(0, |keeper| keeper.gold());
        let mut result = Self {
            probe,
            tooltip: match visible_target {
                Some(hovered) => hover_tooltip::control_tooltip(world, kwd, texts, hovered, viewer),
                None => hover_tooltip::tile_tooltip(world, kwd, texts, tile, viewer),
            },
            pickable: visible_target.is_some_and(|target| target_is_pickable(world, kwd, viewer, target)),
            interactable: visible_target.is_some_and(|target| target_is_interactable(world, kwd, viewer, target)),
            placement_valid: false,
            cost: None,
            sale: None,
            castable: false,
            drop_valid: false,
        };
        match tool {
            PreviewTool::None => {
                result.placement_valid = true;
                result.drop_valid = simulation.hand_entries(viewer).first()
                    .filter(|item| Some(item.serial) == probe.hand_serial)
                    .is_some_and(|item| match &item.item {
                        HandItem::Creature(id) => world.hand_creature_drop_valid(*id, tile, viewer),
                        HandItem::Object(object) => world.hand_object_drop_valid(object, tile, viewer),
                    });
            }
            PreviewTool::Room(id) => {
                let cost = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&id)).and_then(|room| {
                    let placement = world.validate_room_placement(
                        kwd, (start.0 as f32, start.1 as f32), (end.0 as f32, end.1 as f32),
                        viewer, id, i32::MAX,
                    );
                    placement.is_valid().then(|| placement.plots.len() as i64 * i64::from(room.cost))
                });
                result.placement_valid = cost.is_some_and(|cost| cost <= i64::from(gold));
                result.cost = cost;
            }
            PreviewTool::Door(id) => {
                let geometry = world.validate_door_placement(kwd, start, viewer, id, i32::MAX);
                if geometry == DoorPlacementFailure::None {
                    result.cost = kwd.doors.as_ref().and_then(|doors| doors.get(&id))
                        .map(|door| i64::from(door.gold_cost));
                    result.placement_valid = result.cost.is_some_and(|cost| cost <= i64::from(gold));
                }
            }
            PreviewTool::Trap(id) => {
                let has_workshop = world.room_type_count(viewer, WORKSHOP_ROOM_ID) != 0;
                if world.validate_trap_placement(kwd, start, viewer, id, has_workshop, i32::MAX) == TrapPlacementFailure::None {
                    result.cost = kwd.traps.as_ref().and_then(|traps| traps.get(&id))
                        .map(|trap| i64::from(trap.gold_cost));
                    result.placement_valid = result.cost.is_some_and(|cost| cost <= i64::from(gold));
                }
            }
            PreviewTool::Sell => {
                let origin = as_tile(start);
                result.placement_valid = origin.is_some_and(|(x, y)| world.is_sellable(kwd, x, y, viewer))
                    || origin.is_some_and(|point| sellable_device(world, viewer, point));
                result.sale = Some(sell_value(world, kwd, viewer, TileRect::between(start, end)));
            }
            PreviewTool::Spell(id) => {
                result.placement_valid = true;
                let target = match visible_target {
                    Some(hovered) => world.keeper_spell_entity(kwd, hovered.spell_entity()),
                    None => Some(KeeperSpellTarget::NONE),
                };
                result.castable = target.and_then(|target| {
                    world.keeper_spell_cursor(kwd, viewer, id, tile, target)
                }).is_some_and(|info| info.castable);
            }
        }
        result
    }
}

pub fn target_is_pickable(world: &World, kwd: &KwdFile, viewer: u8, target: Hovered) -> bool {
    match target {
        Hovered::Creature(id) => world.creature(id).is_some_and(|creature| {
            (creature.control_id() == viewer
                || (creature.is_tool() && viewer >= crate::keeper::KEEPER1_ID as u8))
                && creature.turncoat().is_none()
                && kwd.creatures.as_ref().and_then(|defs| defs.get(&creature.creature_id))
                    .is_some_and(|definition| definition.has_flag(creature_flag::CAN_BE_PICKED_UP))
        }),
        Hovered::Object(id) => world.hand_object_view_pickable(viewer, id),
        Hovered::StoredGold { room, tile } => world.is_stored_gold_pickable(viewer, room, tile),
        Hovered::Door(_) | Hovered::Trap(_) => false,
    }
}

pub fn target_is_interactable(world: &World, kwd: &KwdFile, viewer: u8, target: Hovered) -> bool {
    match target {
        Hovered::Creature(id) => world.creature(id).is_some_and(|creature| {
            creature.control_id() == viewer && creature.is_slappable()
        }),
        Hovered::Object(id) => world.object(id).is_some_and(|object| {
            object.owner_id == viewer && kwd.objects.as_ref().and_then(|defs| defs.get(&object.object_id))
                .is_some_and(|definition| definition.flags & object_flag::CAN_BE_SLAPPED != 0)
        }),
        Hovered::Door(id) => world.door(id).is_some_and(|door| door.owner_id == viewer),
        Hovered::Trap(index) => world.traps().get(index).is_some_and(|trap| trap.owner_id == viewer),
        Hovered::StoredGold { .. } => false,
    }
}

/// These immediate click-routing predicates are separate from slow/replaceable
/// hover queries. In particular a quick click still picks up a visible target
/// even before the tooltip response has arrived.
#[derive(Debug, Default)]
pub struct PickTargets {
    pub pickable: HashSet<Hovered>,
    pub interactable: HashSet<Hovered>,
}

impl PickTargets {
    pub fn capture(world: &World, kwd: &KwdFile, viewer: u8) -> Self {
        let mut result = Self::default();
        let mut consider = |target| {
            if target_is_pickable(world, kwd, viewer, target) {
                result.pickable.insert(target);
            }
            if target_is_interactable(world, kwd, viewer, target) {
                result.interactable.insert(target);
            }
        };
        for (id, _) in world.visible_creatures() {
            consider(Hovered::Creature(id));
        }
        for (id, _) in world.visible_objects() {
            consider(Hovered::Object(id));
        }
        for (id, door) in world.doors_with_ids() {
            if world.is_visible(door.point.0, door.point.1) {
                consider(Hovered::Door(id));
            }
        }
        for (index, trap) in world.traps().iter().enumerate() {
            if !trap.removed && trap.is_shown_to(viewer) && trap.point.is_some_and(|(x, y)| world.is_visible(x, y)) {
                consider(Hovered::Trap(index));
            }
        }
        for (index, room) in world.rooms.iter().enumerate() {
            if room.destroyed || room.owner_id != viewer { continue; }
            let room = index as u32;
            if let Some(treasury) = world.treasury(room) {
                for (tile, _) in treasury.piles() {
                    if world.is_visible(tile.0, tile.1) { consider(Hovered::StoredGold { room, tile }); }
                }
            }
        }
        result
    }
}

pub(crate) fn as_tile((x, y): (i32, i32)) -> Option<(u16, u16)> {
    Some((u16::try_from(x).ok()?, u16::try_from(y).ok()?))
}

pub(crate) fn sellable_device(world: &World, viewer: u8, point: (u16, u16)) -> bool {
    world.traps().iter()
        .any(|trap| !trap.removed && trap.owner_id == viewer && trap.point == Some(point))
        || world.doors_at(point).any(|(_, door)| door.owner_id == viewer)
}

fn sell_value(world: &World, kwd: &KwdFile, player: u8, rect: TileRect) -> i32 {
    let percent = kwd.vars.variables.get(&MiscType::RoomSellValuePercentageOfCost.value())
        .map_or(0.0, |setting| setting.value / 100.0);
    let mut value = 0i32;
    for x in rect.min.0.max(0)..=rect.max.0.min(i32::from(world.width) - 1) {
        for y in rect.min.1.max(0)..=rect.max.1.min(i32::from(world.height) - 1) {
            let Some((x, y)) = as_tile((x, y)) else { continue };
            if world.is_sellable(kwd, x, y, player) {
                if let Some(room) = world.tile(x, y).and_then(|tile| {
                    kwd.rooms_by_terrain_id.as_ref()?.get(&tile.terrain_id)
                }) {
                    value = value.wrapping_add((f32::from(room.cost) * percent) as i32);
                }
            }
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::{
        catalog2::{door_flag, Door},
        terrain::{terrain_flag, Terrain},
        BridgeTerrainType, GameMap, Tile,
    };

    #[test]
    fn preview_preserves_price_without_spending_and_checks_the_exact_tile() {
        let kwd = KwdFile {
            map: Some(GameMap { width: 2, height: 1, tiles: vec![
                Tile { terrain_id: 1, player_id: 3, bridge: BridgeTerrainType::None, unknown: 0 },
                Tile { terrain_id: 1, player_id: 4, bridge: BridgeTerrainType::None, unknown: 0 },
            ] }),
            terrain_tiles: Some([(1, Terrain {
                terrain_id: 1, flags: terrain_flag::OWNABLE, ..Default::default()
            })].into()),
            doors: Some([(1, Door {
                door_id: 1, gold_cost: 100, flags: door_flag::IS_BARRICADE, ..Default::default()
            })].into()),
            ..Default::default()
        };
        let world = World::new(&kwd, &[3, 4]).unwrap();
        let player = 3;
        let sim = LevelSimulation::local_session(&world, 0, player);
        let texts = MainTexts::default();
        let probe = InputProbe {
            tile: (0, 0), start: (0, 0), end: (0, 0), hovered: None,
            tool: PreviewTool::Door(1), hand_serial: None,
        };
        let approved = InputFeedback::capture(probe, &world, &sim, &kwd, &texts, player);
        assert_eq!(approved.probe, probe);
        assert_eq!(approved.cost, Some(100));
        assert_eq!(approved.placement_valid, world.keeper(player).unwrap().gold() >= 100);
        let foreign = InputFeedback::capture(InputProbe {
            tile: (1, 0), start: (1, 0), end: (1, 0), ..probe
        }, &world, &sim, &kwd, &texts, player);
        assert_ne!(foreign.probe, probe);
        assert_eq!(foreign.cost, None);
        assert!(!foreign.placement_valid);
        assert!(world.doors().next().is_none(), "a query cannot place the door");
    }
}
