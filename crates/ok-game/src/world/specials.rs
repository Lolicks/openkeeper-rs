//! Порт спецпредметов (`GameWorldController.activateSpecial`) —
//! OpenKeeper, GPL-3.0-or-later.
//!
//! Спецпредмет на своей земле при клике исполняет эффект и
//! расходуется, вместо подъёма в руку. Известные эффекты:
//! уровень +1 всем своим, раскрыть карту, Claim стен, разрушение
//! чужих стен, золото, мана, заморозка чужих бесов, бесы 5 уровня,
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
const SPECIAL_LOCATE_HIDDEN_LAND: u8 = 129;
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
        self.objects[object.0] = None;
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
                // Туман в порту один на локального игрока.
                if let Some(fog) = self.fog_of_war_mut() {
                    fog.reveal_all();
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
            SPECIAL_LOCATE_HIDDEN_LAND => {
                // Слушателей в порту нет; событие SPECIAL_ACTIVATED уже летит.
            }
            _ => return false,
        }
        true
    }

    /// `GameWorldController.makeSafe`.
    fn special_make_safe(&mut self, kwd: &KwdFile, player_id: u8) {
        let mut claims: Vec<(u16, u16, u8)> = Vec::new();
        for y in 0..self.height {
            for x in 0..self.width {
                let Some(tile) = self.tile(x, y).cloned() else {
                    continue;
                };
                if tile.owner_id != super::NEUTRAL_PLAYER_ID {
                    continue;
                }
                let Some(terrain) = self.terrain(kwd, &tile).cloned() else {
                    continue;
                };
                if terrain.max_health_type_terrain_id == 0 {
                    continue;
                }
                let solid = terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID);
                let ownable_ok = !terrain
                    .has_flag(ok_assets::kwd::terrain::terrain_flag::OWNABLE)
                    || tile.health < tile.max_health;
                if !solid || !ownable_ok {
                    continue;
                }
                if !self.is_claimable_tile_state(kwd, &tile, &terrain, player_id) {
                    continue;
                }
                claims.push((x, y, terrain.max_health_type_terrain_id));
            }
        }
        for (x, y, terrain_id) in claims {
            if let Some(tile) = self.tile_mut(x, y) {
                tile.terrain_id = terrain_id;
                tile.owner_id = player_id;
                if let Some(new_terrain) = kwd
                    .terrain_tiles
                    .as_ref()
                    .and_then(|terrains| terrains.get(&terrain_id))
                {
                    tile.max_health = i32::from(new_terrain.max_health);
                    tile.health = i32::from(new_terrain.starting_health);
                }
                tile.room_id = None;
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
        let mut changes: Vec<(u16, u16, u8)> = Vec::new();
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
                    changes.push((x, y, unclaimed));
                }
            }
        }
        for (x, y, terrain_id) in changes {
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
            self.mark_dirty(kwd, x, y);
        }
    }

    /// `GameWorldController.stunEnemyImps`: чужие бесы — в STUNNED
    /// (в порту заморозкой на длительность выстрела Freeze; в Java
    /// состояние постоянное до внешнего снятия).
    fn special_stun_imps(&mut self, kwd: &KwdFile, player_id: u8) {
        let Some(imp) = kwd.imp() else { return };
        let imp_id = imp.creature_id;
        let duration = kwd
            .shots
            .as_ref()
            .and_then(|shots| {
                shots
                    .values()
                    .find(|shot| {
                        shot.parsed_process_type()
                            == Some(ok_assets::kwd::catalog2::ShotProcessType::Freeze)
                    })
                    .map(|shot| f64::from(shot.data1))
            })
            .unwrap_or(5.0);
        let now = self.game_time;
        for index in 0..self.creatures.len() {
            let creature = &mut self.creatures[index];
            if creature.owner_id == player_id
                || creature.creature_id != imp_id
                || creature.removed
                || creature.health.is_none()
            {
                continue;
            }
            creature.frozen = Some(super::creatures::Frozen {
                start_time: now,
                duration,
            });
            creature.exit_state();
            creature.clear_tasks();
            creature.stop_navigation();
            creature.ai_state = Some(AiState::Stunned);
            creature.state_started_at = now;
        }
    }
}
