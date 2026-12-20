//! Порт спецпредметов (`GameWorldController.activateSpecial`) —
//! OpenKeeper, GPL-3.0-or-later.
//!
//! Спецпредмет на своей земле при клике исполняет эффект и
//! расходуется, вместо подъёма в руку. Известные эффекты:
//! уровень +1 всем своим, раскрыть карту, Claim стен, разрушение
//! чужих стен, золото, мана, оглушение чужих бесов, бесы 5 уровня,
//! счастье своим, гнев чужим, полное лечение; «найти скрытую землю»
//! только уведомляет слушателей (в порту — событие, без подсветки).

use ok_assets::kwd::catalog::object_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::movement::position_tile;

use super::events::{GameEvent, GameEventType};
use super::mood::CreatureMood;
use super::pay::misc_value;
use super::research_work::AiState;
use super::{SpawnKind, World, WorldCreatureId, WorldObjectId};

/// `ObjectsController.OBJECT_SPECIAL_*_ID`.
const SPECIAL_INCREASE_LEVEL: u8 = 117;
const SPECIAL_REVEAL_MAP: u8 = 118;
const SPECIAL_MAKE_SAFE: u8 = 119;
const SPECIAL_DESTROY_WALLS: u8 = 120;
const SPECIAL_INCREASE_GOLD: u8 = 121;
const SPECIAL_MANA_BOOST: u8 = 122;
const SPECIAL_STUN_IMPS: u8 = 123;
const SPECIAL_RECEIVE_IMPS: u8 = 124;
const SPECIAL_MAKE_HAPPY: u8 = 125;
const SPECIAL_MAKE_UNHAPPY: u8 = 126;
const SPECIAL_HEAL_ALL: u8 = 128;
pub const SPECIAL_LOCATE_HIDDEN_LAND: u8 = 129;
const RECEIVE_IMPS_LEVEL: u8 = 5;
const MAX_CREATURE_LEVEL: u8 = 10;

impl World {
    /// Является ли объект спецпредметом (`ObjectFlag.OBJECT_TYPE_SPECIAL`).
    pub(super) fn object_is_activatable_special(&self, id: WorldObjectId) -> bool {
        let Some(object) = self.object(id) else {
            return false;
        };
        self.hand_catalog
            .object_flags
            .get(&object.object_id)
            .is_some_and(|flags| flags & object_flag::OBJECT_TYPE_SPECIAL != 0)
    }

    /// Порт `GameWorldController.activateSpecialOnOwnLand`: эффект и
    /// расход при активации на своей земле.
    pub(super) fn activate_special_object(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        object: WorldObjectId,
    ) -> bool {
        let Some(def) = self.object(object).cloned() else {
            return false;
        };
        let is_special = kwd
            .objects
            .as_ref()
            .and_then(|objects| objects.get(&def.object_id))
            .is_some_and(|object_def| object_def.has_flag(object_flag::OBJECT_TYPE_SPECIAL));
        if !is_special {
            return false;
        }
        let Some(tile) = position_tile([def.position[0], def.position[2]]) else {
            return false;
        };
        // Порядок Java: сначала своя земля, потом эффект по типу.
        if self.tile(tile.0, tile.1).is_none_or(|t| t.owner_id != player_id) {
            return false;
        }
        if !self.activate_special_effect(kwd, player_id, def.object_id, def.position) {
            return false;
        }
        self.emit_game_event(
            GameEvent::new(GameEventType::SpecialActivated)
                .about_object(object, def.object_id, def.position),
        );
        // ObjectsController.remove also frees a stored special's shared shelf slot.
        let storage_room = self.libraries.iter().find_map(|(&room, storage)|
            storage.special_objects().any(|id| id == object).then_some(room));
        if let Some(room) = storage_room {
            self.release_library_item(room, object);
        }
        self.remove_object(kwd, object);
        true
    }

    fn activate_special_effect(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        object_id: u8,
        position: [f32; 3],
    ) -> bool {
        match object_id {
            SPECIAL_INCREASE_LEVEL => {
                let targets: Vec<WorldCreatureId> = self
                    .creatures
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| {
                        c.owner_id == player_id && !c.removed && c.health.is_some()
                    })
                    .map(|(index, _)| WorldCreatureId(index))
                    .collect();
                for id in targets {
                    let level = self.creatures[id.0].level;
                    let new_level = (level + 1).min(MAX_CREATURE_LEVEL);
                    self.level_up_creature(kwd, id, i32::from(new_level), 0);
                }
            }
            SPECIAL_REVEAL_MAP => {
                if let Some(fog) = self.fog_of_war_for_mut(player_id) {
                    fog.disable();
                }
            }
            SPECIAL_MAKE_SAFE => self.special_make_safe(kwd, player_id),
            SPECIAL_DESTROY_WALLS => self.special_destroy_walls(kwd, player_id),
            SPECIAL_INCREASE_GOLD => {
                let amount = misc_value(kwd, MiscType::SpecialIncreaseGoldAmount) as i32;
                self.add_gold(kwd, player_id, None, amount);
            }
            SPECIAL_MANA_BOOST => {
                let amount = misc_value(kwd, MiscType::SpecialIncreaseManaAmount) as i32;
                self.add_keeper_mana(player_id, amount);
            }
            SPECIAL_STUN_IMPS => self.special_stun_imps(kwd, player_id),
            SPECIAL_RECEIVE_IMPS => {
                let amount = misc_value(kwd, MiscType::SpecialReceiveImpsAmount) as i32;
                if let Some(imp) = kwd.imp() {
                    let imp_id = imp.creature_id;
                    for _ in 0..amount.max(0) {
                        // `GameWorldController.receiveImps`:
                        // `SpawnType.CONJURE` — бесы падают вызванными.
                        self.spawn_creature(
                            kwd,
                            imp_id,
                            player_id,
                            [position[0], position[2]],
                            RECEIVE_IMPS_LEVEL,
                            SpawnKind::Conjure,
                        );
                    }
                }
            }
            SPECIAL_MAKE_HAPPY => {
                for creature in &mut self.creatures {
                    if creature.owner_id == player_id && creature.mood.is_some() {
                        creature.mood = Some(CreatureMood::default());
                    }
                }
            }
            SPECIAL_MAKE_UNHAPPY => {
                for creature in &mut self.creatures {
                    if creature.owner_id != player_id && creature.mood.is_some() {
                        creature.mood = Some(CreatureMood {
                            counters: [CreatureMood::MAX_ANGER; 6],
                        });
                    }
                }
            }
            SPECIAL_HEAL_ALL => {
                for index in 0..self.creatures.len() {
                    let creature = &mut self.creatures[index];
                    if creature.owner_id != player_id || creature.removed {
                        continue;
                    }
                    if let Some(health) = creature.health.as_mut() {
                        health.current = health.maximum;
                    }
                    if creature.condition == super::CreatureCondition::Unconscious {
                        creature.condition = super::CreatureCondition::Mobile;
                        creature.unconscious_since = None;
                        creature.ai_state = None;
                    }
                }
            }
            // GameEventType::SpecialActivated передаётся меню через сцену.
            SPECIAL_LOCATE_HIDDEN_LAND => {}
            _ => return false,
        }
        true
    }

    /// `GameWorldController.makeSafe`.
    fn special_make_safe(&mut self, kwd: &KwdFile, player_id: u8) {
        // Java MapController.alterTerrain also notifies the map view and
        // updates adjacent room walls, visibility and per-tile attributes.
        for x in 0..self.width {
            for y in 0..self.height {
                let Some(tile) = self.tile(x, y) else { continue };
                if tile.owner_id != super::NEUTRAL_PLAYER_ID {
                    continue;
                }
                let Some(terrain) = self.terrain(kwd, tile) else { continue };
                let fortified = terrain.max_health_type_terrain_id;
                if fortified != 0 && self.is_claimable_wall(kwd, x, y, player_id) {
                    self.alter_terrain(kwd, x, y, fortified, player_id);
                }
            }
        }
    }

    /// `GameWorldController.destroyEnemyWalls`.
    fn special_destroy_walls(&mut self, kwd: &KwdFile, player_id: u8) {
        let unclaimed_for = |terrain_id: u8, kwd: &KwdFile| -> Option<u8> {
            kwd.terrain_tiles.as_ref().and_then(|terrains| {
                terrains
                    .values()
                    .find(|candidate| candidate.max_health_type_terrain_id == terrain_id)
                    .map(|candidate| candidate.terrain_id)
            })
        };
        let mut changes: Vec<(u16, u16, u8, u8)> = Vec::new();
        for y in 0..self.height {
            for x in 0..self.width {
                let Some(tile) = self.tile(x, y).cloned() else {
                    continue;
                };
                if tile.owner_id == super::NEUTRAL_PLAYER_ID || tile.owner_id == player_id {
                    continue;
                }
                let Some(terrain) = self.terrain(kwd, &tile) else {
                    continue;
                };
                if !terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID)
                    || !terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::OWNABLE)
                {
                    continue;
                }
                if let Some(unclaimed) = unclaimed_for(tile.terrain_id, kwd) {
                    changes.push((x, y, tile.terrain_id, unclaimed));
                }
            }
        }
        for (x, y, old_terrain_id, terrain_id) in changes {
            if let Some(tile) = self.tile_mut(x, y) {
                tile.terrain_id = terrain_id;
                tile.owner_id = super::NEUTRAL_PLAYER_ID;
                if let Some(new_terrain) = kwd
                    .terrain_tiles
                    .as_ref()
                    .and_then(|terrains| terrains.get(&terrain_id))
                {
                    tile.max_health = i32::from(new_terrain.max_health);
                    tile.health = i32::from(new_terrain.starting_health);
                }
            }
            // `alterTerrain` -> `changeTerrain` -> `updateRoomWalls`: смена
            // террейна пересчитывает стены комнат рядом.
            self.refresh_adjacent_room_wall_sections(kwd, (x, y), old_terrain_id, terrain_id);
            self.mark_dirty(kwd, x, y);
        }
    }

    /// CreaturesController.stunImps transitions the enemy imps to STUNNED.
    /// It does not install a Freeze component or a timed thaw.
    fn special_stun_imps(&mut self, kwd: &KwdFile, player_id: u8) {
        let Some(imp) = kwd.imp() else { return };
        let now = self.game_time;
        for creature in &mut self.creatures {
            if creature.owner_id == player_id || creature.creature_id != imp.creature_id
                || creature.removed || creature.health.is_none() {
                continue;
            }
            creature.exit_state();
            creature.clear_tasks();
            creature.stop_navigation();
            creature.landed_pending_idle = false;
            creature.ai_state = Some(AiState::Stunned);
            creature.recorded_state = Some(AiState::Stunned);
            creature.state_started_at = now;
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};

    const LOCAL: u8 = 3;
    const OTHER: u8 = 4;

    fn special_wall_map() -> (KwdFile, World) {
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 2, height: 1,
                tiles: vec![
                    Tile { terrain_id: 1, player_id: LOCAL, bridge: BridgeTerrainType::None, unknown: 0 },
                    Tile { terrain_id: 2, player_id: super::super::NEUTRAL_PLAYER_ID, bridge: BridgeTerrainType::None, unknown: 0 },
                ],
            }),
            terrain_tiles: Some([
                (1, Terrain { terrain_id: 1, flags: terrain_flag::OWNABLE, ..Terrain::default() }),
                (2, Terrain { terrain_id: 2, flags: terrain_flag::SOLID,
                    max_health_type_terrain_id: 3, ..Terrain::default() }),
                (3, Terrain { terrain_id: 3, flags: terrain_flag::SOLID | terrain_flag::OWNABLE,
                    starting_health: 50, max_health: 50, ..Terrain::default() }),
            ].into()),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[LOCAL, OTHER]).unwrap();
        (kwd, world)
    }

    #[test]
    fn reveal_map_only_disables_fog_for_the_player_activating_it() {
        let (kwd, mut world) = special_wall_map();
        world.enable_fog_of_war(&kwd, LOCAL);
        assert!(world.activate_special_effect(&kwd, OTHER, SPECIAL_REVEAL_MAP, [0.0; 3]));
        assert!(world.fog_of_war().unwrap().is_fog_enabled());
        assert!(world.activate_special_effect(&kwd, LOCAL, SPECIAL_REVEAL_MAP, [0.0; 3]));
        assert!(!world.fog_of_war().unwrap().is_fog_enabled());
    }

    #[test]
    fn stun_imps_has_no_freeze_or_thaw_and_uses_the_stunned_damage_rule() {
        use ok_assets::kwd::creatures::{creature_flag, Creature};
        let (mut kwd, mut world) = special_wall_map();
        kwd.creatures = Some([(1, Creature {
            creature_id: 1,
            flags: creature_flag::IS_WORKER | creature_flag::IS_EVIL,
            ..Creature::default()
        })].into());
        let own = world.push_test_creature([0.0, 0.0], LOCAL, true, true);
        let enemy = world.push_test_creature([0.0, 0.0], OTHER, true, true);

        world.special_stun_imps(&kwd, LOCAL);
        assert_ne!(world.creature(own).unwrap().ai_state(), Some(AiState::Stunned));
        assert!(world.creatures[enemy.0].frozen.is_none());
        world.set_damage(enemy, 10);
        assert_eq!(world.creature(enemy).unwrap().damage(), Some(20));

        world.tick_freeze(1_000.0);
        let mut rng = crate::navigation::JavaRandom::new(1);
        assert!(world.tick_digger(&kwd, enemy, 1_000.0, 1.0, &mut rng).is_none());
        assert_eq!(world.creature(enemy).unwrap().ai_state(), Some(AiState::Stunned));
    }

    #[test]
    fn make_safe_refreshes_terrain_and_marks_the_fortified_wall_dirty() {
        let (kwd, mut world) = special_wall_map();
        world.drain_dirty_tiles();
        world.special_make_safe(&kwd, LOCAL);
        let wall = world.tile(1, 0).unwrap();
        assert_eq!((wall.owner_id, wall.terrain_id, wall.health), (LOCAL, 3, 50));
        assert!(world.drain_dirty_tiles().contains(&(1, 0)));
    }
}
