//! Read-only card facts, independent of the viewer and command validation.
use std::collections::BTreeMap;

use ok_assets::kwd::{creatures::creature_flag, KwdFile};

use crate::{
    player_research::PlayerResearchControl,
    researchable::ResearchableType,
    world::{map_info::WORKSHOP_ROOM_ID, CreatureCondition, CreatureMood, WorldCreature, WorldCreatureId, OBJECT_HEART_ID},
    World,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardScope {
    All,
    Creatures,
    Rooms,
    Spells,
    Workshop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CreatureCardCounts {
    pub id: i16,
    pub total: i32,
    pub idle: i32,
    pub busy: i32,
    pub fight: i32,
    pub work: i32,
    pub happy: i32,
    pub unhappy: i32,
    pub angry: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResearchCardFacts {
    pub id: i16,
    pub discovered: bool,
    pub upgraded: bool,
    pub affordable: bool,
    pub spell_mana_cost: Option<i32>,
    pub research: i32,
    pub research_goal: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CreatureCardTarget {
    pub id: WorldCreatureId,
    pub card_type: i16,
    pub position: [f32; 2],
    pub held: bool,
    pub idle: bool,
    pub busy: bool,
    pub fighting: bool,
    pub working: bool,
    pub mood: u8,
}

/// Immutable owned facts. Catalog names, pictures and editor order stay in
/// the viewer's shared immutable KWD; no entity or world references cross.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeeperCardsSnapshot {
    pub workers: Option<CreatureCardCounts>,
    pub creatures: Vec<CreatureCardCounts>,
    pub targets: Vec<CreatureCardTarget>,
    pub rooms: Vec<ResearchCardFacts>,
    pub spells: Vec<ResearchCardFacts>,
    pub doors: Vec<ResearchCardFacts>,
    pub traps: Vec<ResearchCardFacts>,
    /// PlayerState.hasWorkshop drives the manufacture card tint, not gold.
    pub has_workshop: bool,
    pub spell_recharge: Vec<(i16, f32)>,
}

/// Side-panel facts captured together with the cards; the window only
/// lays them out and supplies pointer-local text.
#[derive(Clone, Debug)]
pub struct HudPanelSnapshot {
    pub gold: i32,
    pub mana: i32,
    pub mana_gain: i32,
    pub mana_loose: i32,
    pub heart_health_percent: i32,
    pub pay_day_days: i32,
    pub pay_day_cost: i32,
    pub pay_day_clock: Option<(i32, i32)>,
    pub battle_centers: Box<[[f32; 2]]>,
    pub call_to_arms: Option<[f32; 2]>,
    pub heart_tile: Option<(i32, i32)>,
}

impl HudPanelSnapshot {
    pub fn capture(world: &World, player: u8) -> Option<Self> {
        let keeper = world.keeper(player)?;
        let heart_health_percent = world.objects()
            .filter(|(_, object)| object.object_id == OBJECT_HEART_ID && object.owner_id == player)
            .filter_map(|(_, object)| object.health)
            .find_map(|health| (health.maximum > 0).then(|| {
                (i64::from(health.current) * 100 / i64::from(health.maximum)).clamp(0, 100) as i32
            }))
            .unwrap_or(0);
        Some(Self {
            gold: keeper.gold(),
            mana: keeper.mana(),
            mana_gain: keeper.mana_gain(),
            mana_loose: keeper.mana_loose(),
            heart_health_percent,
            pay_day_days: world.pay_days(player),
            pay_day_cost: world.pay_day_cost(player),
            pay_day_clock: world.pay_day_clock(player),
            battle_centers: world.player_battles(player).iter().map(|battle| battle.center).collect(),
            call_to_arms: world.raised_call_to_arms_position(player),
            heart_tile: keeper.dungeon_heart_location(),
        })
    }
}

impl KeeperCardsSnapshot {
    pub fn capture(world: &World, kwd: &KwdFile, player: u8, scope: CardScope) -> Option<Self> {
        world.keeper(player)?;
        let mut snapshot = Self::default();
        if matches!(scope, CardScope::All | CardScope::Creatures) {
            (snapshot.workers, snapshot.creatures) = creature_cards(world, kwd, player);
            snapshot.targets = world.creatures().filter(|(_, c)| c.owner_id == player)
                .map(|(id, c)| CreatureCardTarget {
                    id, card_type: card_type_id(kwd, c.creature_id), position: c.pose.position,
                    held: c.hand_carried(), idle: c.is_idle(), busy: c.is_busy(),
                    fighting: c.is_fighting(), working: c.is_working(), mood: creature_mood_state(c, kwd),
                }).collect();
        }
        if matches!(scope, CardScope::All | CardScope::Rooms) {
            snapshot.rooms = research_cards(world, kwd, player, ResearchableType::Room);
        }
        if matches!(scope, CardScope::All | CardScope::Spells) {
            snapshot.spells = research_cards(world, kwd, player, ResearchableType::Spell);
            snapshot.spell_recharge = spell_recharge(world, kwd, player);
        }
        if matches!(scope, CardScope::All | CardScope::Workshop) {
            snapshot.doors = research_cards(world, kwd, player, ResearchableType::Door);
            snapshot.traps = research_cards(world, kwd, player, ResearchableType::Trap);
            snapshot.has_workshop = world.room_type_count(player, WORKSHOP_ROOM_ID) > 0;
        }
        Some(snapshot)
    }
}

pub fn card_type_id(kwd: &KwdFile, id: i16) -> i16 {
    kwd.creatures.as_ref().and_then(|defs| defs.get(&id))
        .filter(|def| def.has_flag(creature_flag::IS_UNIQUE))
        .map_or(id, |def| def.clone_creature_id)
}

pub fn creature_mood_state(creature: &WorldCreature, kwd: &KwdFile) -> u8 {
    let Some(mood) = creature.mood() else { return 0 };
    let threshold = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature.creature_id))
        .map_or(0, |def| CreatureMood::runtime_threshold(i32::from(def.attributes.unhappy_threshold)));
    mood.state(threshold)
}

pub fn creature_cards(world: &World, kwd: &KwdFile, player: u8) -> (Option<CreatureCardCounts>, Vec<CreatureCardCounts>) {
    let mut worker = None;
    let mut cards = BTreeMap::new();
    for (_, creature) in world.creatures().filter(|(_, creature)| creature.owner_id == player) {
        let id = card_type_id(kwd, creature.creature_id);
        let init = || CreatureCardCounts { id, ..Default::default() };
        if kwd.imp_id == Some(id) {
            let count = worker.get_or_insert_with(init);
            if !creature.hand_carried() && creature.condition != CreatureCondition::Dead {
                count.total += 1;
                if creature.is_idle() {
                    count.idle += 1;
                } else if creature.attack_target().is_some() {
                    count.fight += 1;
                } else {
                    count.busy += 1;
                }
            }
        } else {
            let count = cards.entry(id).or_insert_with(init);
            // In-hand creatures retain the card but do not contribute counts.
            if !creature.hand_carried() {
                count.total += 1;
                count.idle += i32::from(creature.is_idle());
                count.busy += i32::from(creature.is_busy());
                count.fight += i32::from(creature.is_fighting());
                count.work += i32::from(creature.is_working());
                let mood = creature_mood_state(creature, kwd);
                count.happy += i32::from(mood == 0);
                count.unhappy += i32::from(mood == 1);
                count.angry += i32::from(mood == 2);
            }
        }
    }
    (worker, cards.into_values().collect())
}

fn research_cards(world: &World, kwd: &KwdFile, player: u8, kind: ResearchableType) -> Vec<ResearchCardFacts> {
    let Some(keeper) = world.keeper(player) else { return Vec::new() };
    let mana = keeper.mana().wrapping_sub(keeper.mana_loose());
    keeper.available_researchables(kind).iter().filter_map(|entity| {
        let id = u8::try_from(entity.id()).ok()?;
        let discovered = entity.is_discovered();
        let spell_mana_cost = (kind == ResearchableType::Spell).then(|| {
            let spell = kwd.keeper_spells.as_ref()?.get(&id)?;
            Some(world.keeper_spell_cost(kwd, player, spell))
        }).flatten();
        let affordable = match kind {
            ResearchableType::Room => kwd.rooms.as_ref().and_then(|defs| defs.get(&id))
                .map_or(0, |room| i32::from(room.cost)) <= keeper.gold(),
            ResearchableType::Door => kwd.doors.as_ref().and_then(|defs| defs.get(&id))
                .map_or(0, |door| i32::from(door.gold_cost)) <= keeper.gold(),
            ResearchableType::Trap => kwd.traps.as_ref().and_then(|defs| defs.get(&id))
                .map_or(0, |trap| i32::from(trap.gold_cost)) <= keeper.gold(),
            ResearchableType::Spell => discovered && spell_mana_cost.unwrap_or(0) <= mana,
        };
        Some(ResearchCardFacts {
            id: entity.id(),
            discovered,
            affordable,
            spell_mana_cost,
            upgraded: entity.is_upgraded(),
            research: entity.research(),
            research_goal: PlayerResearchControl::get_research_points(&kwd.vars.research_order, entity),
        })
    }).collect()
}

pub fn spell_recharge(world: &World, kwd: &KwdFile, player: u8) -> Vec<(i16, f32)> {
    let now = world.game_time();
    world.spell_casts.iter().filter(|((owner, _), _)| *owner == player)
        .filter_map(|(&(_, id), &cast_time)| {
            let period = f64::from(World::keeper_spell(kwd, id)?.recharge_time);
            if period <= 0.0 { return None; }
            let left = (period - (now - cast_time)).max(0.0);
            (left > 0.0).then(|| (id, (left / period) as f32))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::researchable::ResearchableEntity;
    use ok_assets::kwd::{
        catalog::Room,
        terrain::{terrain_flag, Terrain},
        BridgeTerrainType, GameMap, Tile,
    };

    #[test]
    fn workshop_hud_tracks_live_owned_workshops_including_last_sale() {
        use ok_assets::kwd::{catalog::room_flag, LevelInfo};
        use std::time::Duration;

        let workshop = Room {
            room_id: WORKSHOP_ROOM_ID, terrain_id: 2,
            flags: room_flag::BUILDABLE | room_flag::PLACEABLE_ON_LAND,
            ..Room::default()
        };
        let tile = |terrain_id, player_id| Tile {
            terrain_id, player_id, bridge: BridgeTerrainType::None, unknown: 0,
        };
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 20, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 4, height: 2,
                tiles: vec![tile(1, 3), tile(2, 3), tile(1, 3), tile(2, 4),
                            tile(1, 3), tile(1, 3), tile(1, 3), tile(1, 4)],
            }),
            terrain_tiles: Some([
                (1, Terrain { terrain_id: 1, flags: terrain_flag::OWNABLE, ..Default::default() }),
                (2, Terrain { terrain_id: 2, flags: terrain_flag::OWNABLE | terrain_flag::ROOM,
                    destroyed_type_terrain_id: 1, ..Default::default() }),
            ].into()),
            rooms: Some([(WORKSHOP_ROOM_ID, workshop.clone())].into()),
            rooms_by_terrain_id: Some([(2, workshop)].into()),
            ..Default::default()
        };
        let mut world = World::new(&kwd, &[3, 4]).unwrap();
        let has_workshop = |world: &World, player| {
            KeeperCardsSnapshot::capture(world, &kwd, player, CardScope::Workshop).unwrap().has_workshop
        };
        assert!(has_workshop(&world, 3));
        assert!(has_workshop(&world, 4));

        let mut sim = crate::level_simulation::LevelSimulation::local_session(&world, 0, 3);
        sim.queue_room_sell((1, 0), (1, 0), 3);
        sim.advance_to(&mut world, &kwd, Duration::from_millis(500), |_, _| {});
        assert!(!has_workshop(&world, 3), "selling the last Workshop must shade only its owner");
        assert!(has_workshop(&world, 4));
        assert!(!KeeperCardsSnapshot::capture(&world, &kwd, 3, CardScope::All).unwrap().has_workshop);
    }

    #[test]
    fn owner_card_snapshot_survives_pickup_and_new_research() {
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 4, height: 3,
                tiles: vec![Tile {
                    terrain_id: 1, player_id: 3, bridge: BridgeTerrainType::None, unknown: 0,
                }; 12],
            }),
            terrain_tiles: Some([(1, Terrain {
                terrain_id: 1, flags: terrain_flag::OWNABLE, ..Default::default()
            })].into()),
            rooms: Some([(7, Room { room_id: 7, cost: 50, ..Default::default() })].into()),
            ..Default::default()
        };
        let mut world = World::new(&kwd, &[3]).unwrap();
        let creature = world.push_test_creature([1.0, 1.0], 3, false, true);
        let entity = ResearchableEntity::new(7, ResearchableType::Room);
        assert!(world.keeper_mut(3).unwrap().add_available_researchable(entity));

        let before = KeeperCardsSnapshot::capture(&world, &kwd, 3, CardScope::All).unwrap();
        assert_eq!(before.creatures.len(), 1);
        assert_eq!(before.creatures[0].total, 1);
        assert!(!before.rooms[0].discovered);
        assert!(!before.rooms[0].affordable);
        assert_eq!(world.take_hand_creature_by_id(3, creature), Some(creature));
        world.keeper_mut(3).unwrap().available_researchable_mut(ResearchableType::Room, 7)
            .unwrap().set_discovered(true);
        let after = KeeperCardsSnapshot::capture(&world, &kwd, 3, CardScope::All).unwrap();
        let rooms = KeeperCardsSnapshot::capture(&world, &kwd, 3, CardScope::Rooms).unwrap();
        assert_eq!(after.creatures[0].id, before.creatures[0].id);
        assert_eq!(after.creatures[0].total, 0);
        assert_eq!(before.creatures[0].total, 1);
        assert!(after.rooms[0].discovered);
        assert!(!before.rooms[0].discovered);
        assert_eq!(after.rooms, rooms.rooms);
        assert!(rooms.creatures.is_empty());
    }
}
