//! Порт `KeeperAiBattles` и `KeeperAiInvasions` — OpenKeeper,
//! GPL-3.0-or-later.
//!
//! Битвы: взгляд на атаку раз в 10 с (взвешивание угрозы, очередь
//! ответов), ответы переносом существ рукой, флаг Призыва к оружию
//! по угрозе, боевые заклинания, отступление раненых в логово.
//! Вторжения: готовое войско копает до 8 тоннелей до земли врага,
//! останавливаясь у неё, затем прорывается и ведёт флаг к Сердцу.

use ok_assets::kwd::catalog::Ai;
use ok_assets::kwd::catalog2::keeper_spell_flag;
use ok_assets::kwd::KwdFile;

use crate::keeper::KEEPER1_ID;
use crate::movement::position_tile;
use crate::navigation::{JavaRandom, PathFinder, Point};
use super::keeper_ai::{KeeperAiState, KeeperAiTask};
use super::research_work::AiState;
use super::{World, WorldCreatureId};

/// `KeeperAiEnemy.BREACH_POINTS`.
pub const BREACH_POINTS: usize = 8;
/// `KeeperAiInvasions.TUNNELS_MASK`.
const TUNNELS_MASK: i32 = 0xf;
/// `KeeperAiBattles.ROOM_LAIR` / `ROOM_PRISON`.
const ROOM_LAIR: u8 = 2;
const ROOM_PRISON: u8 = 11;
/// `KeeperAiBattles.SPELL_CALL_TO_ARMS`.
const SPELL_CALL_TO_ARMS: i16 = 3;
/// `KeeperAiBattles.CALL_TO_ARMS_THREAT_TILES`.
const CALL_TO_ARMS_THREAT_TILES: f32 = 12.0;
/// `KeeperAiBattles.CALL_TO_ARMS_EVERY_SECONDS`.
const CALL_TO_ARMS_EVERY_SECONDS: i32 = 10;
/// `KeeperAiBattles.LEAVE_ALONE_AFTER_DROP_SECONDS`.
const LEAVE_ALONE_AFTER_DROP_SECONDS: f64 = 75.0;
/// `KeeperAiBattles.PIT_FIGHTER_RETREAT_HEALTH_PERCENTAGE`.
const PIT_FIGHTER_RETREAT_HEALTH_PERCENTAGE: i32 = 50;
/// `KeeperAiBattles.ATTACK_ENEMY_THREAT_TILES` / `ATTACK_OWN_THREAT_TILES` / `ATTACK_DROP_TILES`.
const ATTACK_ENEMY_THREAT_TILES: f32 = 10.0;
const ATTACK_OWN_THREAT_TILES: f32 = 4.0;
const ATTACK_DROP_TILES: f32 = 5.0;
/// `KeeperAiBattles.BATTLE_SPELL_ROLL`.
const BATTLE_SPELL_ROLL: u32 = 4;
/// `KeeperAiBattles.BATTLE_SPELL_MANA_STEP`.
const BATTLE_SPELL_MANA_STEP: i32 = 2499;
/// `KeeperAiBattles.BATTLE_SPELL_TARGET_ROLL`.
const BATTLE_SPELL_TARGET_ROLL: u32 = 75;
/// `KeeperAiBattles.LOOK_FOR_ATTACK_EVERY_SECONDS`.
const LOOK_FOR_ATTACK_EVERY_SECONDS: i32 = 10;
/// `KeeperAiInvasions.ROOM_DEFENCE_TILES`.
const ROOM_DEFENCE_TILES: f32 = 5.0;
/// `KeeperAiInvasions.RALLY_FROM_HEART`.
const RALLY_FROM_HEART: i32 = 2;
/// `KeeperAiInvasions.RALLY_GATHER_TILES` / `RALLY_STEP_TILES` / `RALLY_DROP_TILES`.
const RALLY_GATHER_TILES: f32 = 10.0;
const RALLY_STEP_TILES: usize = 2;
const RALLY_DROP_TILES: i32 = 5;
/// Комнаты-мосты, из которых и к которым не копают (`BRIDGES`).
const BRIDGE_ROOMS: [u8; 3] = [8, 17, 22];

/// Порт `KeeperAiEnemy`: что компьютерный хранитель сделал против врага.
#[derive(Debug, Clone)]
pub struct KeeperAiEnemyState {
    pub tunnels_left: i32,
    pub invaded: bool,
    pub breached: bool,
    pub breach_tiles: [Option<Point>; BREACH_POINTS],
    pub breach_targets: [Option<Point>; BREACH_POINTS],
}

impl Default for KeeperAiEnemyState {
    fn default() -> Self {
        Self {
            tunnels_left: 0,
            invaded: false,
            breached: false,
            breach_tiles: [None; BREACH_POINTS],
            breach_targets: [None; BREACH_POINTS],
        }
    }
}

/// Центр комнаты как тайл (`RoomInstance.center` даёт `(i32, i32)`).
fn centre_point(room: &super::RoomInstance) -> Option<Point> {
    room.center()
        .and_then(|(x, y)| u16::try_from(x).ok().zip(u16::try_from(y).ok()))
}

fn is_within(position: [f32; 2], centre: [f32; 2], tiles: f32) -> bool {
    let dx = position[0] - centre[0];
    let dy = position[1] - centre[1];
    dx * dx + dy * dy < tiles * tiles
}

fn dist_sq(a: Point, b: Point) -> i32 {
    let dx = i32::from(a.0) - i32::from(b.0);
    let dy = i32::from(a.1) - i32::from(b.1);
    dx * dx + dy * dy
}

impl World {
    /// `KeeperAiBattles.applyChanges`: метки «только что брошен» при
    /// создании и приземлении из падения.
    pub(super) fn ai_apply_changes(&mut self) {
        let now = self.game_time;
        for creature in &mut self.creatures {
            if creature.ai_was_falling && !creature.falling && !creature.removed {
                creature.ai_dropped_at = Some(now);
            }
            creature.ai_was_falling = creature.falling;
        }
    }

    /// Свои существа на карте под контролем игрока, по порядку id
    /// (`getCreatures`).
    pub(super) fn ai_creatures(&self, player_id: u8) -> Vec<WorldCreatureId> {
        self.creatures
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.owner_id == player_id
                    && c.control_id == player_id
                    && !c.hand_carried
                    && !c.removed
                    && c.health.is_some()
            })
            .map(|(index, _)| WorldCreatureId(index))
            .collect()
    }

    /// Пленники игрока (`getPrisoners`).
    pub(super) fn ai_prisoners(&self, player_id: u8) -> Vec<WorldCreatureId> {
        self.creatures
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.owner_id != player_id
                    && c.control_id == player_id
                    && !c.hand_carried
                    && !c.removed
                    && c.health.is_some()
            })
            .map(|(index, _)| WorldCreatureId(index))
            .collect()
    }

    pub(super) fn ai_is_fighting_creature(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        matches!(
            creature.ai_state,
            Some(AiState::Fight | AiState::MeleeAttack | AiState::Flee)
        ) && creature.attack_target.is_some()
    }

    /// `isFighting(playerId)`.
    pub(super) fn ai_is_fighting(&self, player_id: u8) -> bool {
        self.ai_creatures(player_id)
            .into_iter()
            .any(|id| self.ai_is_fighting_creature(id))
    }

    fn ai_threat_around(&self, player_id: u8, centre: [f32; 2], tiles: f32) -> i32 {
        self.ai_creatures(player_id)
            .into_iter()
            .filter(|&id| is_within(self.creatures[id.0].pose.position, centre, tiles))
            .map(|id| self.creatures[id.0].threat)
            .sum()
    }

    pub(super) fn ai_heart_drop_tile(&self, player_id: u8) -> Option<Point> {
        self.ai_heart_point(player_id)
            .map(|heart| (heart.0 + 2, heart.1))
    }

    /// Перенос существа рукой на тайл (`carry`): поднять и бросить.
    pub(super) fn ai_carry(&mut self, player_id: u8, creature: WorldCreatureId, tile: Point) -> bool {
        let Some(from) = position_tile(self.creatures[creature.0].pose.position) else {
            return false;
        };
        let taken = self.take_hand_creature_at(from, player_id);
        if taken != Some(creature) {
            if let Some(other) = taken {
                self.drop_hand_creature_at_for_player(other, from, player_id);
            }
            return false;
        }
        let dropped = self.drop_hand_creature_at_for_player(creature, tile, player_id);
        dropped && !self.creatures[creature.0].hand_carried
    }

    /// Свободный свой тайл ближе всего к месту (`getNearestOwnOpenTile`):
    /// своя земля, не скала, не заблокирован построенной дверью.
    pub(super) fn ai_nearest_own_open_tile(&self, kwd: &KwdFile, player_id: u8, place: Point, tiles: i32) -> Option<Point> {
        let door_tiles: std::collections::HashSet<Point> = self
            .doors()
            .filter(|door| !door.blueprint)
            .map(|door| door.point)
            .collect();
        let mut nearest: Option<Point> = None;
        let mut nearest_distance = i32::MAX;
        for y in i32::from(place.1) - tiles..=i32::from(place.1) + tiles {
            for x in i32::from(place.0) - tiles..=i32::from(place.0) + tiles {
                let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                    continue;
                };
                let Some(tile) = self.tile(x, y) else { continue };
                let distance = dist_sq((x, y), place);
                if distance >= nearest_distance || tile.owner_id != player_id {
                    continue;
                }
                let solid = self
                    .tile(x, y)
                    .and_then(|t| self.terrain(kwd, t))
                    .is_some_and(|terrain| terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID));
                if solid || door_tiles.contains(&(x, y)) {
                    continue;
                }
                nearest = Some((x, y));
                nearest_distance = distance;
            }
        }
        nearest
    }

    /// `KeeperAiBattles.isLeftAlone`.
    pub(super) fn ai_is_left_alone(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        let now = self.game_time;
        now > LEAVE_ALONE_AFTER_DROP_SECONDS
            && (creature.falling
                || creature
                    .ai_dropped_at
                    .is_some_and(|at| now - at < LEAVE_ALONE_AFTER_DROP_SECONDS))
    }

    pub(super) fn ai_is_helpless(&self, id: WorldCreatureId) -> bool {
        let c = &self.creatures[id.0];
        c.condition == super::CreatureCondition::Dead
            || c.condition == super::CreatureCondition::Unconscious
            || c.hand_carried
            || c.imprisoned
            || c.tortured
            || c.hauled_by.is_some()
            || c.falling
            || c.fall_recovery.is_some()
            || c.combat_pit_fighter
            || c.ai_state == Some(AiState::Stunned)
            || c.recuperating.is_some()
    }

    pub(super) fn ai_is_resting(&self, id: WorldCreatureId) -> bool {
        let c = &self.creatures[id.0];
        if c.ai_state == Some(AiState::Sleeping) {
            return true;
        }
        if let Some(work) = c.lair_work {
            match work {
                super::LairWork::Claim { .. } | super::LairWork::Sleep { .. } => return true,
                _ => {}
            }
        }
        c.eat_work.is_some() || c.pay_work.is_some()
    }

    /// `KeeperAiBattles.callToArms`.
    pub(super) fn ai_battle_call_to_arms(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        tps: i32,
    ) -> bool {
        if state.call_to_arms || state.cannot_attack_ticks > 0 {
            return false;
        }
        let Some(spell) = kwd
            .keeper_spells
            .as_ref()
            .and_then(|spells| spells.get(&(SPELL_CALL_TO_ARMS as u8)))
        else {
            return false;
        };
        let spell_cost = i32::from(spell.mana_cost);
        for fighter in self.ai_creatures(player_id) {
            if !self.ai_is_fighting_creature(fighter) {
                continue;
            }
            let Some(target) = self.creatures[fighter.0].attack_target else {
                continue;
            };
            let opponent_owner = match target {
                super::surroundings::Sensed::Creature(index) => self.creatures.get(index).map(|c| c.owner_id),
                super::surroundings::Sensed::Door(door_id) => self.door(door_id).map(|d| d.owner_id),
                super::surroundings::Sensed::Trap(index) => self.traps.get(index).map(|t| t.owner_id),
                super::surroundings::Sensed::Object(object_id) => {
                    self.object(object_id).map(|o| o.owner_id)
                }
            };
            let Some(opponent_owner) = opponent_owner else {
                continue;
            };
            let position = self.creatures[fighter.0].pose.position;
            let Some(tile) = position_tile(position) else {
                continue;
            };
            let threat = self.ai_threat_around(opponent_owner, position, CALL_TO_ARMS_THREAT_TILES);
            if threat <= i32::from(ai.place_call_to_arms_where_threat_value_is_greater_than) {
                continue;
            }
            let lava = self
                .tile(tile.0, tile.1)
                .and_then(|t| self.terrain(kwd, t))
                .is_some_and(|terrain| {
                    terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::LAVA)
                });
            if lava {
                continue;
            }
            let mana = self.keeper(player_id).map_or(0, |keeper| keeper.mana());
            let tick_now = (self.game_time * f64::from(tps)).round() as i32;
            let heart_tile = self.ai_heart_drop_tile(player_id);
            let available = self
                .keeper(player_id)
                .and_then(|keeper| {
                    keeper.available_researchable(crate::researchable::ResearchableType::Spell, SPELL_CALL_TO_ARMS)
                })
                .is_some_and(|entity| entity.is_discovered());
            let reachable = match (heart_tile, self.ai_walker(kwd, player_id)) {
                (Some(from), Some(walker)) => {
                    let agent = self.creature_agent(kwd, walker);
                    PathFinder::new(self, kwd, agent).is_reachable(from, tile)
                }
                _ => false,
            };
            if mana > spell_cost
                && tick_now % (CALL_TO_ARMS_EVERY_SECONDS * tps) == 0
                && available
                && reachable
            {
                self.cast_keeper_spell(
                    kwd,
                    player_id,
                    SPELL_CALL_TO_ARMS,
                    tile,
                    super::spells::KeeperSpellTarget::NONE,
                    self.game_time,
                );
                if self.keeper(player_id).map_or(false, |keeper| keeper.mana() < mana) {
                    state.call_to_arms = true;
                    state.call_to_arms_tile = Some(tile);
                    state.call_to_arms_ticks = i32::from(ai.remove_call_to_arms_after_seconds);
                    return true;
                }
            }
        }
        false
    }

    fn ai_walker(&self, kwd: &KwdFile, player_id: u8) -> Option<&super::WorldCreature> {
        self.ai_walker_id(kwd, player_id)
            .map(|id| &self.creatures[id.0])
    }

    /// Существо, с которым ИИ спрашивает дорогу (`getWalker`).
    fn ai_walker_id(&self, kwd: &KwdFile, player_id: u8) -> Option<WorldCreatureId> {
        let creatures = self.ai_creatures(player_id);
        // Первое существо, не умеющее ходить по воде или лаве.
        for &id in &creatures {
            let creature = &self.creatures[id.0];
            let flags = kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id))
                .map(|def| def.flags)
                .unwrap_or(0);
            if flags & ok_assets::kwd::creatures::creature_flag::CAN_WALK_ON_WATER == 0
                || flags & ok_assets::kwd::creatures::creature_flag::CAN_WALK_ON_LAVA == 0
            {
                return Some(id);
            }
        }
        creatures.first().copied()
    }

    /// `KeeperAiBattles.castBattleSpell`.
    pub(super) fn ai_cast_battle_spell(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        rng: &mut JavaRandom,
    ) -> bool {
        for fighter in self.ai_creatures(player_id) {
            if !self.ai_is_fighting_creature(fighter) {
                continue;
            }
            if i32::from(ai.use_spells_in_battle) > rng.next_int(BATTLE_SPELL_ROLL) as i32 {
                continue;
            }
            let defensive = (rng.next_int(BATTLE_SPELL_ROLL) as i32) < i32::from(ai.spell_style);
            let Some(spell) = self.ai_battle_spell(kwd, player_id, ai, defensive, rng) else {
                return false;
            };
            let opponent_owner = self.creatures[fighter.0]
                .attack_target
                .and_then(|target| match target {
                    super::surroundings::Sensed::Creature(index) => {
                        self.creatures.get(index).map(|c| c.owner_id)
                    }
                    super::surroundings::Sensed::Door(door_id) => self.door(door_id).map(|d| d.owner_id),
                    super::surroundings::Sensed::Trap(index) => self.traps.get(index).map(|t| t.owner_id),
                    super::surroundings::Sensed::Object(object_id) => {
                        self.object(object_id).map(|o| o.owner_id)
                    }
                });
            if !defensive && opponent_owner.is_none() {
                return false;
            }
            let fighter_position = self.creatures[fighter.0].pose.position;
            let target_player = if defensive { player_id } else { opponent_owner.expect("opponent") };
            let mut target: Option<WorldCreatureId> = None;
            for candidate in self.ai_creatures(target_player) {
                let creature = &self.creatures[candidate.0];
                let health_ok = !defensive
                    || (creature
                        .health
                        .is_some_and(|h| h.current < h.maximum / 2)
                        && creature.condition != super::CreatureCondition::Unconscious);
                if is_within(creature.pose.position, fighter_position, ATTACK_DROP_TILES) && health_ok {
                    target = Some(candidate);
                    if rng.next_int(100) as i32 > BATTLE_SPELL_TARGET_ROLL as i32 {
                        break;
                    }
                }
            }
            let Some(target) = target else {
                return false;
            };
            let Some(tile) = position_tile(self.creatures[target.0].pose.position) else {
                return false;
            };
            let spell_target = self.keeper_spell_target(kwd, target);
            let mana = self.keeper(player_id).map_or(0, |keeper| keeper.mana());
            self.cast_keeper_spell(
                kwd,
                player_id,
                spell.keeper_spell_id as i16,
                tile,
                spell_target.unwrap_or_default(),
                self.game_time,
            );
            if self.keeper(player_id).map_or(false, |keeper| keeper.mana() < mana) {
                return true;
            }
            return false;
        }
        false
    }

    fn ai_battle_spell(
        &self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        defensive: bool,
        rng: &mut JavaRandom,
    ) -> Option<ok_assets::kwd::catalog2::KeeperSpell> {
        let Some(spells) = kwd.keeper_spells.as_ref() else {
            return None;
        };
        let mut sorted: Vec<&ok_assets::kwd::catalog2::KeeperSpell> = spells.values().collect();
        sorted.sort_by_key(|spell| spell.keeper_spell_id);
        let mut last: Option<ok_assets::kwd::catalog2::KeeperSpell> = None;
        for spell in sorted {
            let flag_ok = if defensive {
                spell.flags & keeper_spell_flag::DEFENSIVE != 0
            } else {
                spell.flags & keeper_spell_flag::ATTACKING != 0
            };
            let discovered = self
                .keeper(player_id)
                .and_then(|keeper| {
                    keeper.available_researchable(
                        crate::researchable::ResearchableType::Spell,
                        spell.keeper_spell_id as i16,
                    )
                })
                .is_some_and(|entity| entity.is_discovered());
            if flag_ok
                && spell.flags & keeper_spell_flag::DONT_CAST_ON_CREATURES == 0
                && discovered
            {
                last = Some(spell.clone());
                let bound = (i32::from(spell.mana_cost) / BATTLE_SPELL_MANA_STEP
                    + if defensive { 1 } else { 2 })
                .max(1);
                if BATTLE_SPELL_ROLL as i32 - i32::from(ai.spells_power_preference)
                    <= rng.next_int(bound as u32) as i32
                {
                    return Some(spell.clone());
                }
            }
        }
        if defensive { last } else { None }
    }

    /// `KeeperAiBattles.liftCallToArms`.
    pub(super) fn ai_lift_call_to_arms(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        tps: i32,
    ) {
        if !state.call_to_arms {
            return;
        }
        let mut reason = state.call_to_arms_ticks == 0;
        if !reason {
            let Some(flag) = state.call_to_arms_tile else {
                reason = true;
                return;
            };
            let centre = [f32::from(flag.0), f32::from(flag.1)];
            let range = f32::from(ai.remove_call_to_arms_if_less_than_enemy_creatures_within_tiles);
            let mut enemies = 0;
            for other_id in self.keeper_ids() {
                if other_id == player_id
                    || !self
                        .keeper(player_id)
                        .is_some_and(|keeper| keeper.is_enemy(i16::from(other_id)))
                {
                    continue;
                }
                for enemy in self.ai_creatures(other_id) {
                    if is_within(self.creatures[enemy.0].pose.position, centre, range) {
                        enemies += 1;
                    }
                }
                if let Some(heart) = self.ai_heart_point(other_id) {
                    if is_within(
                        [f32::from(heart.0), f32::from(heart.1)],
                        centre,
                        range,
                    ) {
                        enemies += 1;
                    }
                }
            }
            if enemies < i32::from(ai.remove_call_to_arms_if_less_than_enemy_creatures) {
                reason = true;
            }
        }
        if !reason {
            let fighters = self
                .ai_creatures(player_id)
                .into_iter()
                .filter(|&id| !self.creatures[id.0].worker)
                .count() as i32;
            if fighters < i32::from(ai.remove_call_to_arms_if_total_creatures_less_than) {
                reason = true;
            }
        }
        if reason {
            self.cancel_call_to_arms(kwd, player_id, self.game_time);
            state.call_to_arms = false;
            state.call_to_arms_ticks = 0;
            state.cannot_attack_ticks =
                i32::from(ai.wait_seconds_after_previous_attack_before_attacking_again) * tps;
        }
    }

    fn keeper_ids(&self) -> Vec<u8> {
        self.players.iter().copied().collect()
    }

    /// `KeeperAiBattles.retreatInjured`.
    pub(super) fn ai_retreat_injured(
        &mut self,
        _kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        creature_level: i32,
    ) -> bool {
        let retreat_health = i32::from(ai.if_creature_health_is_percentage_and_not_in_own_room_move_to_lair_or_temple);
        for creature_id in self.ai_creatures(player_id) {
            let creature = &self.creatures[creature_id.0];
            let Some(health) = creature.health else { continue };
            let reason = if creature.combat_pit_fighter {
                if health.current < health.maximum * PIT_FIGHTER_RETREAT_HEALTH_PERCENTAGE / 100 {
                    true
                } else if creature_level > 0 && i32::from(creature.level) >= creature_level {
                    true
                } else {
                    false
                }
            } else if health.current < retreat_health * health.maximum / 100
                && !self.ai_is_helpless(creature_id)
            {
                if self.ai_is_fighting_creature(creature_id) {
                    true
                } else {
                    !self.ai_is_left_alone(creature_id)
                        && creature.ai_state != Some(AiState::Sleeping)
                        && position_tile(creature.pose.position).is_some_and(|tile| {
                            self.tile(tile.0, tile.1).and_then(|t| t.room_id).is_none()
                        })
                }
            } else {
                false
            };
            if !reason {
                continue;
            }
            let lair_tile = self
                .rooms
                .iter()
                .filter(|room| room.room_id == ROOM_LAIR && room.owner_id == player_id && !room.destroyed)
                .find_map(|room| centre_point(room).or_else(|| room.coordinates.first().copied()));
            let tile = match lair_tile.or_else(|| self.ai_heart_drop_tile(player_id)) {
                Some(tile) => tile,
                None => continue,
            };
            if self.ai_carry(player_id, creature_id, tile) {
                return true;
            }
        }
        false
    }

    /// `KeeperAiBattles.lookForAttack`.
    pub(super) fn ai_look_for_attack(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        tps: i32,
        rng: &mut JavaRandom,
    ) {
        if state.attack_look_ticks > 0 || state.attacks >= state.attack_needs.len() as i32 {
            return;
        }
        let mut place: Option<Point> = None;
        for creature in self.ai_creatures(player_id) {
            if self.ai_is_fighting_creature(creature) {
                place = position_tile(self.creatures[creature.0].pose.position);
                break;
            }
        }
        if place.is_none() {
            for other_id in self.keeper_ids() {
                if place.is_some()
                    || !self
                        .keeper(player_id)
                        .is_some_and(|keeper| keeper.is_enemy(i16::from(other_id)))
                {
                    continue;
                }
                for enemy in self.ai_creatures(other_id) {
                    let target_owner = self.creatures[enemy.0].attack_target.and_then(|target| {
                        match target {
                            super::surroundings::Sensed::Creature(index) => {
                                self.creatures.get(index).map(|c| c.owner_id)
                            }
                            super::surroundings::Sensed::Door(door_id) => {
                                self.door(door_id).map(|d| d.owner_id)
                            }
                            super::surroundings::Sensed::Trap(index) => self.traps.get(index).map(|t| t.owner_id),
                            super::surroundings::Sensed::Object(object_id) => {
                                self.object(object_id).map(|o| o.owner_id)
                            }
                        }
                    });
                    if target_owner == Some(player_id) {
                        place = position_tile(self.creatures[enemy.0].pose.position);
                        break;
                    }
                }
            }
        }
        if let Some(place) = place {
            state.attack_look_ticks = LOOK_FOR_ATTACK_EVERY_SECONDS * tps;
            self.ai_weigh_up_attack(kwd, player_id, ai, state, place, rng);
        }
    }

    /// `KeeperAiBattles.weighUpAttack`.
    pub(super) fn ai_weigh_up_attack(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        place: Point,
        rng: &mut JavaRandom,
    ) {
        let has_prison = self.room_type_count(player_id, ROOM_PRISON) > 0;
        let position = [f32::from(place.0), f32::from(place.1)];
        let mut enemy_threat = 0;
        let mut own_threat = 0;
        for other_id in self.keeper_ids() {
            let is_enemy = self
                .keeper(player_id)
                .is_some_and(|keeper| keeper.is_enemy(i16::from(other_id)));
            if is_enemy {
                if has_prison {
                    let imprison_pct = i32::from(ai.attempt_to_imprison_percentage_of_enemy_creatures);
                    for enemy in self.ai_creatures(other_id) {
                        let imprison = (rng.next_int(100) as i32) < imprison_pct;
                        let bit = no_prisoner_bit(player_id);
                        let creature = &mut self.creatures[enemy.0];
                        if imprison {
                            creature.no_prisoner_mask &= !bit;
                        } else {
                            creature.no_prisoner_mask |= bit;
                        }
                    }
                }
                let threat = self.ai_threat_around(other_id, position, ATTACK_ENEMY_THREAT_TILES);
                enemy_threat += threat;
                if threat > 0 {
                    state.attacker_id = other_id;
                }
            }
            let is_ally = self
                .keeper(player_id)
                .is_some_and(|keeper| keeper.is_ally(i16::from(other_id)));
            if is_ally {
                own_threat += self.ai_threat_around(other_id, position, ATTACK_OWN_THREAT_TILES);
            }
        }
        let need = i32::from(ai.threat_value_of_dropped_creatures_is_percentage_of_enemy_threat_value)
            * enemy_threat
            / 100
            - own_threat;
        let drop_tile = self.ai_nearest_own_open_tile(kwd, player_id, place, ATTACK_DROP_TILES as i32);
        let attack = ((state.first_attack + state.attacks) as usize)
            % state.attack_needs.len();
        if drop_tile.is_some() && need >= 0 {
            state.attack_needs[attack] = need;
            state.attack_tiles[attack] = drop_tile;
            state.attacks += 1;
        } else if drop_tile.is_none()
            && need > 0
            && ai.pull_creatures_from_fight_if_outnumbered_and_unable_to_drop_reinforcements
        {
            state.attack_needs[attack] = -own_threat;
            state.attack_tiles[attack] = Some(place);
            state.attacks += 1;
        }
    }

    /// `KeeperAiBattles.respondToAttack`.
    pub(super) fn ai_respond_to_attack(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        state: &mut KeeperAiState,
    ) -> bool {
        if state.attacks == 0 {
            return false;
        }
        let attack = state.first_attack as usize;
        let retreat = state.attack_needs[attack] < 0;
        let attack_tile = state.attack_tiles[attack];
        let centre = attack_tile.map(|tile| [f32::from(tile.0), f32::from(tile.1)]);
        let mut picked: Option<WorldCreatureId> = None;
        for candidate in self.ai_creatures(player_id) {
            let creature = &self.creatures[candidate.0];
            let Some(health) = creature.health else { continue };
            let horny = kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id))
                .is_some_and(|def| def.has_flag(ok_assets::kwd::creatures::creature_flag::IS_HORNY));
            if horny {
                continue;
            }
            if self.ai_is_helpless(candidate)
                || creature.ai_state == Some(AiState::CallToArms)
                || creature.falling
            {
                continue;
            }
            let ok = if retreat {
                !self.ai_is_left_alone(candidate)
                    && centre.is_some_and(|centre| {
                        is_within(creature.pose.position, centre, ATTACK_DROP_TILES)
                    })
            } else {
                !creature.worker
                    && health.current * 2 > health.maximum
                    && !self.ai_is_fighting_creature(candidate)
                    && !self.ai_is_resting(candidate)
            };
            if ok {
                picked = Some(candidate);
                break;
            }
        }
        let Some(picked) = picked else {
            self.ai_end_attack(state);
            return true;
        };
        let threat = self.creatures[picked.0].threat;
        if retreat {
            if let Some(heart) = self.ai_heart_drop_tile(player_id) {
                self.ai_carry(player_id, picked, heart);
            }
            state.attack_needs[attack] += threat;
            if state.attack_needs[attack] >= 0 {
                self.ai_end_attack(state);
            }
        } else {
            let mut tile = state.attack_tiles[attack];
            let lost_land = tile.is_some_and(|tile| {
                self.tile(tile.0, tile.1).map_or(true, |t| t.owner_id != player_id)
            });
            if lost_land {
                if let Some(current) = tile {
                    let span = self.width.max(self.height) as i32;
                    tile = self.ai_nearest_own_open_tile(kwd, player_id, current, span);
                    state.attack_tiles[attack] = tile;
                }
            }
            if let Some(tile) = tile {
                self.ai_carry(player_id, picked, tile);
            }
            state.attack_needs[attack] -= threat;
            if state.attack_needs[attack] < 1 || tile.is_none() {
                self.ai_end_attack(state);
            }
        }
        true
    }

    fn ai_end_attack(&self, state: &mut KeeperAiState) {
        let attack = state.first_attack as usize;
        state.attack_needs[attack] = 0;
        state.attack_tiles[attack] = None;
        state.first_attack = ((state.first_attack + 1) as usize % state.attack_needs.len()) as i32;
        state.attacks -= 1;
    }
}

pub(super) fn no_prisoner_bit(player_id: u8) -> u32 {
    if player_id >= 32 {
        0
    } else {
        1u32 << player_id
    }
}

impl World {
    fn ai_enemy_entry(&mut self, player_id: u8, enemy_id: u8, ai: &Ai) -> KeeperAiEnemyState {
        self.keeper_ai_enemies
            .entry((player_id, enemy_id))
            .or_insert_with(|| KeeperAiEnemyState {
                tunnels_left: i32::from(ai.breach_at_points_simultaneously) & TUNNELS_MASK,
                ..Default::default()
            })
            .clone()
    }

    fn ai_store_enemy(&mut self, player_id: u8, enemy_id: u8, enemy: KeeperAiEnemyState) {
        self.keeper_ai_enemies.insert((player_id, enemy_id), enemy);
    }

    fn ai_total_threat(&self, player_id: u8) -> i32 {
        self.ai_creatures(player_id)
            .into_iter()
            .map(|id| self.creatures[id.0].threat)
            .sum()
    }

    /// `KeeperAiInvasions.isArmyReady` (без побочных level-up в
    /// отдельных вызовах — как в Java они здесь же).
    pub(super) fn ai_is_army_ready(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        creature_level: i32,
    ) -> bool {
        let fighters: Vec<WorldCreatureId> = self
            .ai_creatures(player_id)
            .into_iter()
            .filter(|&id| !self.creatures[id.0].worker)
            .collect();
        if fighters.len() as i32 <= i32::from(ai.attack_when_number_of_creatures_is_at_least) {
            return false;
        }
        let below: Vec<WorldCreatureId> = fighters
            .iter()
            .copied()
            .filter(|&id| i32::from(self.creatures[id.0].level) < creature_level)
            .collect();
        if (below.len() as i32) <= creature_level && below.len() < fighters.len() {
            for &id in &below {
                let level = i32::from(self.creatures[id.0].level);
                self.level_up_creature(kwd, id, level + 1, 0);
            }
        }
        fighters
            .iter()
            .all(|&id| i32::from(self.creatures[id.0].level) >= creature_level)
    }

    pub(super) fn ai_has_spells_to_research(&self, player_id: u8) -> bool {
        self.keeper(player_id).is_some_and(|keeper| {
            keeper
                .available_researchables(crate::researchable::ResearchableType::Spell)
                .iter()
                .any(|spell| !spell.is_discovered())
        })
    }

    fn ai_enemy_rooms(&self, owner: u8) -> Vec<Point> {
        // Комнаты владельца без мостов, Сердце первым, центры комнат.
        let mut rooms: Vec<&super::RoomInstance> = self
            .rooms
            .iter()
            .filter(|room| {
                room.owner_id == owner
                    && !room.destroyed
                    && !BRIDGE_ROOMS.contains(&room.room_id)
            })
            .collect();
        rooms.sort_by_key(|room| if room.room_id == 5 { 0 } else { 1 });
        rooms
            .into_iter()
            .filter_map(|room| centre_point(room).or_else(|| room.coordinates.first().copied()))
            .collect()
    }

    fn ai_heart_room_point(&self, owner: u8) -> Option<Point> {
        self.rooms
            .iter()
            .filter(|room| room.room_id == 5 && room.owner_id == owner && !room.destroyed)
            .find_map(|room| centre_point(room).or_else(|| room.coordinates.first().copied()))
    }

    fn ai_breach_room_point(
        &self,
        enemy_id: u8,
        policy: u8,
        rng: &mut JavaRandom,
    ) -> Option<Point> {
        match policy {
            0 => self.ai_heart_room_point(enemy_id),
            1 => {
                let rooms = self.ai_enemy_rooms(enemy_id);
                if rooms.is_empty() {
                    None
                } else {
                    Some(rooms[rng.next_int(rooms.len() as u32) as usize])
                }
            }
            _ => {
                let weakest = policy == 2;
                let mut found: Option<Point> = None;
                let mut found_threat = if weakest { i32::MAX } else { 0 };
                for point in self.ai_enemy_rooms(enemy_id) {
                    let centre = [f32::from(point.0), f32::from(point.1)];
                    let threat = self.ai_threat_around(enemy_id, centre, ROOM_DEFENCE_TILES);
                    if (weakest && threat < found_threat) || (!weakest && threat > found_threat) {
                        found_threat = threat;
                        found = Some(point);
                    }
                }
                found
            }
        }
    }

    fn ai_start_room_point(
        &self,
        player_id: u8,
        policy: u8,
        breach_point: Point,
        rng: &mut JavaRandom,
    ) -> Option<Point> {
        match policy & 3 {
            0 => {
                let heart = self.ai_heart_point(player_id)?;
                let mut furthest: Option<Point> = None;
                let mut furthest_distance = 0;
                for point in self.ai_enemy_rooms(player_id) {
                    let distance = dist_sq(point, heart);
                    if distance > furthest_distance {
                        furthest_distance = distance;
                        furthest = Some(point);
                    }
                }
                furthest
            }
            1 => {
                let rooms = self.ai_enemy_rooms(player_id);
                if rooms.is_empty() {
                    None
                } else {
                    Some(rooms[rng.next_int(rooms.len() as u32) as usize])
                }
            }
            2 => self.ai_heart_room_point(player_id),
            _ => self.ai_nearest_room_point(player_id, breach_point),
        }
    }

    fn ai_nearest_room_point(&self, owner: u8, point: Point) -> Option<Point> {
        self.ai_enemy_rooms(owner)
            .into_iter()
            .min_by_key(|&candidate| dist_sq(candidate, point))
    }

    fn ai_start_dig(
        &self,
        state: &mut KeeperAiState,
        start: Point,
        target: Point,
    ) {
        state.current = Some(start);
        state.target = Some(target);
        state.task = KeeperAiTask::DigPath;
        state.next_task = KeeperAiTask::Finish;
        state.task_ticks = 0;
    }

    fn ai_dig_tunnel(
        &mut self,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        enemy_id: u8,
        start: Point,
        target: Point,
    ) {
        let mut enemy = self.ai_enemy_entry(player_id, enemy_id, ai);
        enemy.tunnels_left -= 1;
        let tunnels_left = enemy.tunnels_left;
        self.ai_store_enemy(player_id, enemy_id, enemy);
        self.ai_start_dig(state, start, target);
        state.invasion_target_id = enemy_id;
        if ai.use_call_to_arms == 0 && tunnels_left == 0 && !state.call_to_arms {
            state.rally_tile = Some(start);
        }
    }

    fn ai_break_through(&mut self, player_id: u8, ai: &Ai, state: &mut KeeperAiState, enemy_id: u8) -> bool {
        let mut enemy = self.ai_enemy_entry(player_id, enemy_id, ai);
        for i in 0..BREACH_POINTS {
            if let (Some(start), Some(target)) = (enemy.breach_tiles[i], enemy.breach_targets[i]) {
                enemy.breach_tiles[i] = None;
                enemy.breach_targets[i] = None;
                self.ai_store_enemy(player_id, enemy_id, enemy);
                self.ai_start_dig(state, start, target);
                state.invasion_target_id = 0;
                return true;
            }
        }
        false
    }

    /// `KeeperAiInvasions.stopTunnel` (вызывается из `digPath`).
    pub(super) fn ai_stop_tunnel(&mut self, kwd: &KwdFile, player_id: u8, ai: &Ai, state: &mut KeeperAiState) -> bool {
        let _ = kwd;
        let Some(p) = state.current else {
            return false;
        };
        let mut enemy_land = false;
        'outer: for x in i32::from(p.0) - 1..=i32::from(p.0) + 1 {
            for y in i32::from(p.1) - 1..=i32::from(p.1) + 1 {
                let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                    continue;
                };
                let owner = self.tile(x, y).map(|t| t.owner_id);
                if let Some(owner) = owner.filter(|owner| *owner != 0) {
                    if self
                        .keeper(player_id)
                        .is_some_and(|keeper| keeper.is_enemy(i16::from(owner)))
                    {
                        enemy_land = true;
                        break 'outer;
                    }
                }
            }
        }
        if !enemy_land {
            return false;
        }
        let enemy_id = state.invasion_target_id;
        if enemy_id != 0 {
            let mut enemy = self.ai_enemy_entry(player_id, enemy_id, ai);
            for i in 0..BREACH_POINTS {
                if enemy.breach_tiles[i].is_none() {
                    enemy.breach_tiles[i] = Some(p);
                    enemy.breach_targets[i] = state.target;
                    break;
                }
            }
            self.ai_store_enemy(player_id, enemy_id, enemy);
        }
        state.invasion_target_id = 0;
        true
    }

    /// `KeeperAiInvasions.planInvasion`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ai_plan_invasion(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        creature_level: i32,
        all_rooms_placed: bool,
        tps: i32,
        rng: &mut JavaRandom,
    ) -> bool {
        if ai.never_attack || state.cannot_attack_ticks > 0 || state.call_to_arms {
            return false;
        }
        let Some(heart) = self.ai_heart_point(player_id) else {
            return false;
        };
        let mut any_enemy = false;
        let mut attacker_id: u8 = 0;
        if self.ai_is_army_ready(kwd, player_id, ai, creature_level)
            && (!ai.require_all_room_types_placed || all_rooms_placed)
        {
            if ai.require_all_keeper_spells_researched && self.ai_has_spells_to_research(player_id) {
                return false;
            }
            if !ai.only_attack_attackers {
                any_enemy = true;
            } else {
                attacker_id = state.attacker_id;
                state.attacker_id = 0;
            }
        }
        if !any_enemy {
            return attacker_id != 0
                && self.ai_invade_attacker(kwd, player_id, ai, state, attacker_id, rng);
        }
        let own_threat = self.ai_total_threat(player_id);
        let mut target: Option<u8> = None;
        let mut target_distance = i32::MAX;
        for enemy_id in self.keeper_ids() {
            if i16::from(enemy_id) < KEEPER1_ID {
                continue;
            }
            let is_enemy = self
                .keeper(player_id)
                .is_some_and(|keeper| keeper.is_enemy(i16::from(enemy_id)));
            let enemy_alive = self
                .keeper(enemy_id)
                .is_some_and(|keeper| !keeper.is_destroyed())
                && self.ai_heart_room_point(enemy_id).is_some();
            if !is_enemy || !enemy_alive {
                continue;
            }
            let enemy = self.ai_enemy_entry(player_id, enemy_id, ai);
            if enemy.tunnels_left == 0 {
                if self.ai_break_through(player_id, ai, state, enemy_id) {
                    let has_breach = self
                        .keeper_ai_enemies
                        .get(&(player_id, enemy_id))
                        .is_some_and(|current| current.breach_tiles.iter().any(|t| t.is_some()));
                    state.cannot_attack_ticks = if has_breach {
                        0
                    } else {
                        i32::from(ai.wait_seconds_after_previous_attack_before_attacking_again) * tps
                    };
                    return true;
                }
                continue;
            }
            let Some(enemy_heart) = self.ai_heart_point(enemy_id) else {
                continue;
            };
            let distance = dist_sq(heart, enemy_heart);
            if self.ai_total_threat(enemy_id)
                * i32::from(ai.total_threat_greater_than_the_enemy)
                / 100
                <= own_threat
                && distance < target_distance
            {
                target = Some(enemy_id);
                target_distance = distance;
            }
        }
        let Some(enemy_id) = target else {
            return false;
        };
        let mut enemy = self.ai_enemy_entry(player_id, enemy_id, ai);
        enemy.invaded = true;
        let (breach, start) = if !enemy.breached {
            enemy.breached = true;
            let breach = self.ai_breach_room_point(enemy_id, ai.first_attempt_to_breach_room, rng);
            let start = breach.and_then(|breach| {
                self.ai_start_room_point(player_id, ai.first_dig_to_enemy_point, breach, rng)
            });
            (breach, start)
        } else {
            let breach = {
                let rooms = self.ai_enemy_rooms(enemy_id);
                if rooms.is_empty() {
                    None
                } else {
                    Some(rooms[rng.next_int(rooms.len() as u32) as usize])
                }
            };
            let start = {
                let rooms = self.ai_enemy_rooms(player_id);
                if rooms.is_empty() {
                    None
                } else {
                    Some(rooms[rng.next_int(rooms.len() as u32) as usize])
                }
            };
            (breach, start)
        };
        self.ai_store_enemy(player_id, enemy_id, enemy);
        match (start, breach) {
            (Some(start), Some(breach)) => {
                self.ai_dig_tunnel(player_id, ai, state, enemy_id, start, breach);
                true
            }
            _ => false,
        }
    }

    fn ai_invade_attacker(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        attacker_id: u8,
        rng: &mut JavaRandom,
    ) -> bool {
        let _ = rng;
        let attacker_alive = self
            .keeper(attacker_id)
            .is_some_and(|keeper| !keeper.is_destroyed());
        if !attacker_alive {
            return false;
        }
        let enemy = self.ai_enemy_entry(player_id, attacker_id, ai);
        if enemy.tunnels_left == 0 {
            return self.ai_break_through(player_id, ai, state, attacker_id);
        }
        let mut enemy = enemy;
        enemy.invaded = true;
        self.ai_store_enemy(player_id, attacker_id, enemy);
        if self.ai_total_threat(player_id)
            < self.ai_total_threat(attacker_id)
                * i32::from(ai.total_threat_greater_than_the_enemy)
                / 100
        {
            return false;
        }
        let Some(heart) = self.ai_heart_point(player_id) else {
            return false;
        };
        let Some(breach) = self.ai_nearest_room_point(attacker_id, heart) else {
            return false;
        };
        let Some(start) = self.ai_nearest_room_point(player_id, breach) else {
            return false;
        };
        let _ = kwd;
        self.ai_dig_tunnel(player_id, ai, state, attacker_id, start, breach);
        true
    }

    /// Тайл флага по пути к врагу (`getRallyTile`), `None` — не сейчас.
    fn ai_rally_tile(
        &self,
        kwd: &KwdFile,
        player_id: u8,
        state: &KeeperAiState,
        policy: u8,
        rng: &mut JavaRandom,
    ) -> Option<Point> {
        let creatures = self.ai_creatures(player_id);
        let walker_id = self.ai_walker_id(kwd, player_id)?;
        let walker_position = self.creatures[walker_id.0].pose.position;
        let Some(walker_tile) = position_tile(walker_position) else {
            return None;
        };
        let enemies: Vec<u8> = self
            .keeper_ai_enemies
            .iter()
            .filter(|(&(owner, _), enemy)| owner == player_id && enemy.invaded)
            .map(|(&(_, enemy_id), _)| enemy_id)
            .collect();
        for enemy_id in enemies {
            let enemy_alive = self
                .keeper(enemy_id)
                .is_some_and(|keeper| !keeper.is_destroyed());
            if !enemy_alive {
                continue;
            }
            let heart_room = self
                .rooms
                .iter()
                .filter(|room| room.room_id == 5 && room.owner_id == enemy_id && !room.destroyed)
                .find_map(|room| centre_point(room).or_else(|| room.coordinates.first().copied()));
            let own_heart = self.ai_heart_point(player_id);
            let (centre, is_heart) = match heart_room {
                Some(centre) => (centre, true),
                None => {
                    let nearest = own_heart
                        .and_then(|heart| self.ai_nearest_room_point(enemy_id, heart))?;
                    (nearest, false)
                }
            };
            let corner = if is_heart {
                (
                    (i32::from(centre.0)
                        + if rng.next_boolean() {
                            -RALLY_FROM_HEART
                        } else {
                            RALLY_FROM_HEART
                        }) as u16,
                    (i32::from(centre.1)
                        + if rng.next_boolean() {
                            -RALLY_FROM_HEART
                        } else {
                            RALLY_FROM_HEART
                        }) as u16,
                )
            } else {
                centre
            };
            // Ближайший достижимый тайл комнаты врага к углу.
            let room_tiles: Vec<Point> = self
                .rooms
                .iter()
                .filter(|room| room.owner_id == enemy_id && !room.destroyed)
                .flat_map(|room| room.coordinates.iter().copied())
                .collect();
            let mut candidates = room_tiles;
            candidates.sort_by_key(|tile| dist_sq(*tile, corner));
            let agent = self.creature_agent(kwd, &self.creatures[walker_id.0]);
            let pathfinder = PathFinder::new(self, kwd, agent);
            let walk_to = candidates
                .iter()
                .copied()
                .find(|tile| pathfinder.is_reachable(walker_tile, *tile));
            let Some(walk_to) = walk_to else {
                continue;
            };
            if policy != 0 {
                return Some(corner);
            }
            if !state.call_to_arms {
                return state.rally_tile;
            }
            let rally = state.rally_tile?;
            let mut fighters = 0;
            let mut near = 0;
            for &id in &creatures {
                let creature = &self.creatures[id.0];
                if !creature.worker {
                    fighters += 1;
                    if is_within(
                        creature.pose.position,
                        [f32::from(rally.0), f32::from(rally.1)],
                        RALLY_GATHER_TILES,
                    ) {
                        near += 1;
                    }
                }
            }
            if let Some(path) = pathfinder.find_path(rally, walk_to) {
                let count = path.points.len();
                if count > 0 && fighters <= near * 5 / 4 {
                    return Some(if count - 1 > RALLY_STEP_TILES {
                        path.points[RALLY_STEP_TILES]
                    } else {
                        corner
                    });
                }
            }
        }
        None
    }

    /// `KeeperAiInvasions.callToArms`.
    pub(super) fn ai_invasion_call_to_arms(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        state: &mut KeeperAiState,
        rng: &mut JavaRandom,
    ) -> bool {
        let policy = ai.use_call_to_arms;
        if state.attacks > 0
            || (state.call_to_arms && policy != 0)
            || state.cannot_attack_ticks > 0
        {
            return false;
        }
        let available = self
            .keeper(player_id)
            .and_then(|keeper| {
                keeper.available_researchable(
                    crate::researchable::ResearchableType::Spell,
                    SPELL_CALL_TO_ARMS,
                )
            })
            .is_some_and(|entity| entity.is_discovered());
        if !available {
            return false;
        }
        let Some(rally) = self.ai_rally_tile(kwd, player_id, state, policy, rng) else {
            return false;
        };
        let mana = self.keeper(player_id).map_or(0, |keeper| keeper.mana());
        self.cast_keeper_spell(
            kwd,
            player_id,
            SPELL_CALL_TO_ARMS,
            rally,
            super::spells::KeeperSpellTarget::NONE,
            self.game_time,
        );
        if self.keeper(player_id).map_or(false, |keeper| keeper.mana() >= mana) {
            return true;
        }
        state.call_to_arms = true;
        state.call_to_arms_tile = Some(rally);
        state.call_to_arms_ticks = i32::from(ai.remove_call_to_arms_after_seconds);
        state.rally_tile = Some(rally);
        if policy == 1 && state.attacks < state.attack_needs.len() as i32 {
            if let Some(drop) = self.ai_nearest_own_open_tile(kwd, player_id, rally, RALLY_DROP_TILES) {
                let need = self.ai_total_threat(player_id) / 2;
                let attack = ((state.first_attack + state.attacks) as usize)
                    % state.attack_needs.len();
                state.attack_needs[attack] = need;
                state.attack_tiles[attack] = Some(drop);
                state.attacks += 1;
            }
        }
        true
    }
}
