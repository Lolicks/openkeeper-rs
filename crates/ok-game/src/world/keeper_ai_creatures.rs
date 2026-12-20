//! Порт `KeeperAiCreatures` — OpenKeeper, GPL-3.0-or-later.
//!
//! Компьютерный хранитель вне битв: отвечает на ухудшение
//! настроения существ (еда, жалованье, логово, работа, жертва
//! вздорных), бросает существ в Тренировочную/Арену, освобождает
//! место исследователю, кладёт руку, поднимает праздных на работу,
//! шлёпает праздных и решает судьбу пленников.
//!
//! Стек руки ИИ хранит поднятых существ в порядке подбора.


use ok_assets::kwd::catalog::Ai;
use ok_assets::kwd::creatures::job_type;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use crate::movement::position_tile;
use crate::navigation::{JavaRandom, Point};

use super::keeper_ai::KeeperAiState;
use super::mood::{CreatureMood, REASON_NO_FOOD, REASON_NO_LAIR, REASON_NO_WORK};
use super::pay::misc_value;
use super::research_work::AiState;
use super::{World, WorldCreatureId};

const ROOM_TREASURY: u8 = 1;
const ROOM_LAIR: u8 = 2;
const ROOM_PORTAL: u8 = 3;
const ROOM_HATCHERY: u8 = 4;
const ROOM_LIBRARY: u8 = 6;
const ROOM_TRAINING_ROOM: u8 = 7;
const ROOM_WORKSHOP: u8 = 10;
const ROOM_PRISON: u8 = 11;
const ROOM_TORTURE_CHAMBER: u8 = 12;
const ROOM_TEMPLE: u8 = 13;
const ROOM_COMBAT_PIT: u8 = 16;
const ROOM_HERO_PORTAL: u8 = 25;
/// `KeeperAiCreatures.RESEARCHERS_WANTED`.
const RESEARCHERS_WANTED: usize = 2;
/// `KeeperAiCreatures.PICK_UP_IDLE_CHANCE_PERCENTAGE`.
const PICK_UP_IDLE_CHANCE_PERCENTAGE: u32 = 10;
/// `KeeperAiCreatures.FALLBACK_DROP_TILES`.
const FALLBACK_DROP_TILES: i32 = 5;
/// `KeeperAiCreatures.SLAP_CHANCE` / `SLAP_HEALTH_PERCENTAGE`.
const SLAP_CHANCE: u32 = 100;
const SLAP_HEALTH_PERCENTAGE: i32 = 50;
/// `KeeperAiCreatures.PRISONER_CHANCE_PERCENTAGE`.
const PRISONER_CHANCE_PERCENTAGE: u32 = 5;
/// `KeeperAiCreatures.PIT_SHARE_*`.
const PIT_SHARE_NUMERATOR: i32 = 3;
const PIT_SHARE_DENOMINATOR: i32 = 4;
/// `AI.ImprisonedCreatureFatePolicy`.
const FATE_TORTURE: u8 = 0;
const FATE_PLACE_IN_PIT: u8 = 2;
const FATE_SACRIFICE: u8 = 3;
/// `AI.CreatureDisposalPolicy.SACRIFICE`.
const DISPOSAL_SACRIFICE: u8 = 1;

/// Комната работы (`JOB_ROOMS`).
fn job_room(job: u32) -> Option<u8> {
    Some(match job {
        job_type::RESEARCH => ROOM_LIBRARY,
        job_type::TRAIN => ROOM_TRAINING_ROOM,
        job_type::MANUFACTURE => ROOM_WORKSHOP,
        job_type::TORTURE => ROOM_TORTURE_CHAMBER,
        _ => return None,
    })
}

/// Тайл комнаты для ИИ: `RoomInstance.getReferenceTile()` (не геометрический
/// центр — у Порталов, Сердца и ворот героев он другой).
fn centre_point(room: &super::RoomInstance) -> Option<Point> {
    room.reference_tile()
}

impl World {
    fn ai_room_index(&self, player_id: u8, room_id: u8) -> Option<u32> {
        self.rooms
            .iter()
            .enumerate()
            .find(|(_, room)| {
                room.room_id == room_id && room.owner_id == player_id && !room.destroyed
            })
            .map(|(index, _)| index as u32)
    }

    fn ai_mood_state_of(&self, kwd: &KwdFile, id: WorldCreatureId) -> u8 {
        let creature = &self.creatures[id.0];
        let Some(mood) = creature.mood.as_ref() else {
            return 0;
        };
        let threshold = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature.creature_id))
            .map_or(0, |def| {
                CreatureMood::runtime_threshold(i32::from(def.attributes.unhappy_threshold))
            });
        mood.state(threshold)
    }

    fn ai_is_idle(&self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        self.creatures[id.0].ai_state == Some(AiState::Idle)
            && self.ai_mood_state_of(kwd, id) == 0
    }

    fn ai_is_free(&self, id: WorldCreatureId) -> bool {
        let creature = &self.creatures[id.0];
        !self.ai_is_left_alone(id)
            && !self.ai_is_resting(id)
            && !self.ai_is_helpless(id)
            && !matches!(
                creature.ai_state,
                Some(AiState::Fight | AiState::MeleeAttack | AiState::Flee | AiState::CastSpell)
            )
    }

    /// `KeeperAiCreatures.answerMoods`.
    pub(super) fn ai_answer_moods(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        rng: &mut JavaRandom,
    ) {
        for id in self.ai_creatures(player_id) {
            if self.creatures[id.0].mood.is_none() {
                continue;
            }
            let state = self.ai_mood_state_of(kwd, id);
            let seen = self.creatures[id.0].ai_mood_seen;
            if state == seen {
                continue;
            }
            self.creatures[id.0].ai_mood_seen = state;
            if state < seen {
                continue;
            }
            if state == 2 && ai.dispose_of_angry_creatures {
                self.ai_dispose_of(kwd, player_id, ai, id, rng);
            } else if state == 2 {
                if ai.try_to_make_angry_ones_happy {
                    let reason = self.creatures[id.0]
                        .mood
                        .map(|mood| mood.dominant_reason())
                        .unwrap_or(0);
                    self.ai_make_happy(kwd, player_id, id, reason);
                }
            } else if ai.try_to_make_unhappy_ones_happy {
                let reason = self.creatures[id.0]
                    .mood
                    .map(|mood| mood.dominant_reason())
                    .unwrap_or(0);
                self.ai_make_happy(kwd, player_id, id, reason);
            }
        }
    }

    /// `KeeperAiCreatures.makeHappy`.
    fn ai_make_happy(&mut self, kwd: &KwdFile, player_id: u8, id: WorldCreatureId, reason: usize) {
        let creature_position = self.creatures[id.0].pose.position;
        let creature_tile = position_tile(creature_position);
        match reason {
            REASON_NO_FOOD => {
                if self.ai_hand_full(player_id) {
                    return;
                }
                let Some(hatchery) = self.ai_room_index(player_id, ROOM_HATCHERY) else {
                    return;
                };
                let chicken = self
                    .chickens()
                    .find(|(_, chicken)| chicken.stored_in == Some(hatchery))
                    .map(|(object_id, _)| object_id);
                let Some(chicken_id) = chicken else {
                    return;
                };
                if let Some(tile) = creature_tile {
                    if let Some(object) = self.take_hand_object_by_id(player_id, chicken_id) {
                        self.drop_hand_object_at_position_for_player(
                            kwd, object, tile, creature_position, Some(id), player_id,
                        );
                    }
                }
            }
            REASON_NO_LAIR => {
                if let Some(lair) = self.ai_room_index(player_id, ROOM_LAIR) {
                    if let Some(tile) = centre_point(&self.rooms[lair as usize])
                        .or_else(|| self.rooms[lair as usize].coordinates.first().copied())
                    {
                        self.ai_carry(player_id, id, tile);
                    }
                }
            }
            REASON_NO_WORK => {
                if self.ai_is_left_alone(id) {
                    return;
                }
                let creature_id = self.creatures[id.0].creature_id;
                let Some(def) = kwd
                    .creatures
                    .as_ref()
                    .and_then(|defs| defs.get(&creature_id))
                else {
                    return;
                };
                for job in &def.happy_jobs {
                    let Some(room_id) = job_room(job.job_type) else {
                        continue;
                    };
                    if let Some(room_index) = self.ai_room_index(player_id, room_id) {
                        if let Some(tile) = centre_point(&self.rooms[room_index as usize])
                            .or_else(|| {
                                self.rooms[room_index as usize].coordinates.first().copied()
                            })
                        {
                            self.ai_carry(player_id, id, tile);
                            return;
                        }
                    }
                }
            }
            _ => {
                if self.ai_hand_full(player_id) || self.ai_room_index(player_id, ROOM_TREASURY).is_none() {
                    return;
                }
                let pay = self.creatures[id.0].pay;
                if pay <= 0 {
                    return;
                }
                let remainder = self.substract_gold(pay, player_id);
                let paid = pay - remainder;
                if paid <= 0 {
                    return;
                }
                let Some(tile) = creature_tile else {
                    return;
                };
                let object = super::WorldObject {
                    object_id: super::OBJECT_GOLD_ID,
                    owner_id: player_id,
                    position: [
                        f32::from(tile.0),
                        super::object_position_y(super::OBJECT_GOLD_ID),
                        f32::from(tile.1),
                    ],
                    rotation: 0.0,
                    additional_mesh: None,
                    library_item: None,
                    loose_gold: Some(paid),
                    loose_gold_max: None,
                    health: super::object_health(kwd, super::OBJECT_GOLD_ID),
                    damage: 0,
                    regeneration: super::object_regeneration(
                        kwd,
                        super::OBJECT_GOLD_ID,
                    ),
                    regeneration_time: None,
                    decay: None,
                };
                self.drop_hand_object_at_position_for_player(
                    kwd, object, tile, creature_position, Some(id), player_id,
                );
            }
        }
    }

    /// `KeeperAiCreatures.disposeOf`.
    fn ai_dispose_of(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        id: WorldCreatureId,
        rng: &mut JavaRandom,
    ) {
        let _ = kwd;
        if ai.disposal_method == DISPOSAL_SACRIFICE {
            if let Some(temple) = self.ai_room_index(player_id, ROOM_TEMPLE) {
                let room = &self.rooms[temple as usize];
                // `TempleController.isSacrificePool` = `insideCoordinates`,
                // в порядке координат (y, x) как в Java-списке.
                let mut pool: Vec<Point> = room
                    .coordinates
                    .iter()
                    .copied()
                    .filter(|p| room.inside_coordinates().contains(p))
                    .collect();
                pool.sort_unstable_by_key(|&(x, y)| (y, x));
                if !pool.is_empty() {
                    // `Utils.getRandomItem(pool)` — общий статический.
                    let tile = pool[rng.next_int(pool.len() as u32) as usize];
                    if self.ai_carry(player_id, id, tile) {
                        return;
                    }
                }
            }
        }
        // Первая найденная комната (Храм, иначе Портал, иначе Портал героев)
        // даёт reference tile; неудачный перенос больше не пробует следующую.
        for room_id in [ROOM_TEMPLE, ROOM_PORTAL, ROOM_HERO_PORTAL] {
            if let Some(room_index) = self.ai_room_index(player_id, room_id) {
                if let Some(tile) = self.rooms[room_index as usize].reference_tile() {
                    self.ai_carry(player_id, id, tile);
                    return;
                }
            }
        }
    }

    /// `KeeperAiCreatures.dropIntoTraining`.
    pub(super) fn ai_drop_into_training(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        creature_level: i32,
        mut actions: i32,
        rng: &mut JavaRandom,
    ) -> i32 {
        let training_max =
            misc_value(kwd, MiscType::TrainingRoomMaxExperienceLevel) as i32;
        let training_room = if self.ai_state_room_id(player_id) == ROOM_TRAINING_ROOM {
            None
        } else {
            self.ai_room_index(player_id, ROOM_TRAINING_ROOM)
        };
        let pit_room = if self.ai_state_room_id(player_id) == ROOM_COMBAT_PIT {
            None
        } else {
            self.ai_room_index(player_id, ROOM_COMBAT_PIT)
        };
        if training_room.is_none() && pit_room.is_none() {
            return actions;
        }
        for id in self.ai_creatures(player_id) {
            if actions == 0 {
                break;
            }
            let creature = &self.creatures[id.0];
            if creature.worker || !self.ai_is_free(id) {
                continue;
            }
            let level = i32::from(creature.level);
            // Как в Java: без проверки на нулевой порог (`experienceToNextLevel`
            // уровня всегда положителен у настоящего существа).
            let near_next = creature.experience
                > creature.experience_to_next_level * PIT_SHARE_NUMERATOR
                    / PIT_SHARE_DENOMINATOR;
            if near_next || (level >= training_max && level < creature_level) {
                let Some(health) = creature.health else { continue };
                if pit_room.is_none()
                    || health.current
                        <= health.maximum * PIT_SHARE_NUMERATOR / PIT_SHARE_DENOMINATOR
                    || creature.is_combat_pit_fighter()
                {
                    continue;
                }
                actions -= 1;
                let pit = pit_room.expect("pit");
                let tiles: Vec<Point> =
                    self.rooms[pit as usize].inside_coordinates().into_iter().collect();
                if !tiles.is_empty() {
                    let tile = tiles[rng.next_int(tiles.len() as u32) as usize];
                    self.ai_carry(player_id, id, tile);
                }
            } else if training_room.is_some() && self.creatures[id.0].train_work.is_none() {
                actions -= 1;
                let room = training_room.expect("training");
                let tiles = &self.rooms[room as usize].coordinates;
                if !tiles.is_empty() {
                    let tile = tiles[rng.next_int(tiles.len() as u32) as usize];
                    self.ai_carry(player_id, id, tile);
                }
            }
        }
        actions
    }

    fn ai_state_room_id(&self, player_id: u8) -> u8 {
        self.keeper_ai
            .get(&player_id)
            .map_or(0, |state| state.room_id)
    }

    /// `KeeperAiCreatures.makeRoomForResearcher`.
    pub(super) fn ai_make_room_for_researcher(&mut self, kwd: &KwdFile, player_id: u8) {
        if self.ai_room_index(player_id, ROOM_LIBRARY).is_none() {
            return;
        }
        let mut researchers = 0usize;
        let mut weakest: Option<WorldCreatureId> = None;
        let mut weakest_threat = i32::MAX;
        for id in self.ai_creatures(player_id) {
            let creature = &self.creatures[id.0];
            if creature.worker {
                continue;
            }
            let Some(def) = kwd
                .creatures
                .as_ref()
                .and_then(|defs| defs.get(&creature.creature_id))
            else {
                continue;
            };
            if def
                .happy_jobs
                .iter()
                .any(|job| job.job_type == job_type::RESEARCH)
            {
                researchers += 1;
            } else if i32::from(def.attributes.threat) <= weakest_threat {
                weakest_threat = i32::from(def.attributes.threat);
                weakest = Some(id);
            }
        }
        let portal = self
            .ai_room_index(player_id, ROOM_PORTAL)
            .or_else(|| self.ai_room_index(player_id, ROOM_HERO_PORTAL));
        let Some(weakest) = weakest else { return };
        let Some(portal) = portal else { return };
        if researchers >= RESEARCHERS_WANTED
            // `PlayerCreatureControl.getTypeCount()`: все живые существа
            // хранителя, кроме бесов (не набор боя: оплата и прочее не важны).
            || self.keeper_creature_count(kwd, player_id) < self.ai_portal_capacity(player_id, kwd)
            || self.ai_is_left_alone(weakest)
            || self.ai_is_helpless(weakest)
        {
            return;
        }
        if let Some(tile) = centre_point(&self.rooms[portal as usize])
            .or_else(|| self.rooms[portal as usize].coordinates.first().copied())
        {
            self.ai_carry(player_id, weakest, tile);
        }
    }

    fn ai_portal_capacity(&self, player_id: u8, kwd: &KwdFile) -> i32 {
        let portals = (self.room_type_count(player_id, ROOM_PORTAL)
            + self.room_type_count(player_id, ROOM_HERO_PORTAL)) as i32;
        if portals == 0 {
            return 0;
        }
        let first = misc_value(kwd, MiscType::CreaturesSupportedByFirstPortal) as i32;
        let additional =
            misc_value(kwd, MiscType::CreaturesSupportedPerAdditionalPortal) as i32;
        first + (portals - 1) * additional
    }

    fn ai_holding(&self, player_id: u8) -> impl DoubleEndedIterator<Item = WorldCreatureId> + '_ {
        self.ai_creature_hands.get(&player_id).into_iter().flatten().copied()
            .filter(move |id| self.creature(*id).is_some_and(|creature| {
                creature.hand_carried && creature.control_id == player_id && !creature.removed
            }))
    }

    fn ai_hand_held(&self, player_id: u8) -> Option<WorldCreatureId> {
        self.ai_holding(player_id).next_back()
    }

    fn ai_hand_full(&self, player_id: u8) -> bool {
        // Match the human hand's fallback when a synthetic level omits the setting.
        let capacity = self.level_variables.get(&MiscType::MaxNumberOfThingsInHand.value())
            .map_or(64, |&size| size.max(0) as usize);
        self.ai_holding(player_id).count() >= capacity
    }

    pub(super) fn ai_take_creature(&mut self, player_id: u8, id: WorldCreatureId) -> bool {
        if self.ai_hand_full(player_id) || self.take_hand_creature_by_id(player_id, id).is_none() {
            return false;
        }
        let hand = self.ai_creature_hands.entry(player_id).or_default();
        hand.retain(|candidate| *candidate != id && self.creatures.get(candidate.0)
            .is_some_and(|creature| creature.hand_carried && creature.control_id == player_id && !creature.removed));
        hand.push(id);
        true
    }

    pub(super) fn ai_drop_held_creature(&mut self, player_id: u8, id: WorldCreatureId, tile: Point) -> bool {
        if !self.drop_hand_creature_at_for_player(id, tile, player_id) {
            return false;
        }
        if let Some(hand) = self.ai_creature_hands.get_mut(&player_id) {
            hand.retain(|candidate| *candidate != id);
        }
        true
    }

    /// `KeeperAiCreatures.emptyHand`.
    pub(super) fn ai_empty_hand(&mut self, kwd: &KwdFile, player_id: u8) -> bool {
        let Some(held) = self.ai_hand_held(player_id) else {
            return false;
        };
        let mut tile = self.ai_heart_drop_tile(player_id);
        let creature_id = self.creatures[held.0].creature_id;
        if let Some(def) = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature_id))
        {
            for job in &def.happy_jobs {
                let Some(room_id) = job_room(job.job_type) else {
                    continue;
                };
                if let Some(room_index) = self.ai_room_index(player_id, room_id) {
                    tile = centre_point(&self.rooms[room_index as usize]).or_else(|| {
                        self.rooms[room_index as usize].coordinates.first().copied()
                    });
                    break;
                }
            }
        }
        let Some(tile) = tile else { return false };
        if self.ai_drop_held_creature(player_id, held, tile) {
            return true;
        }
        if let Some(fallback) = self.ai_nearest_own_open_tile(kwd, player_id, tile, FALLBACK_DROP_TILES)
        {
            if fallback != tile {
                return self.ai_drop_held_creature(player_id, held, fallback);
            }
        }
        false
    }

    fn ai_job_wanted(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        job: u32,
        creature_level: i32,
    ) -> bool {
        match job {
            job_type::RESEARCH => {
                let research = self.ai_has_spells_to_research(player_id);
                if research {
                    self.ai_make_room_for_researcher(kwd, player_id);
                }
                research
            }
            job_type::TRAIN => !self.ai_is_army_ready(kwd, player_id, ai, creature_level),
            job_type::MANUFACTURE => true,
            _ => false,
        }
    }

    /// `KeeperAiCreatures.pickUpIdleCreatures`.
    pub(super) fn ai_pick_up_idle(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        creature_level: i32,
        mut actions: i32,
        rng: &mut JavaRandom,
    ) -> i32 {
        if rng.next_int(100) >= PICK_UP_IDLE_CHANCE_PERCENTAGE
            || actions == 0
            || self.ai_hand_full(player_id)
        {
            return actions;
        }
        for id in self.ai_creatures(player_id) {
            if !self.ai_is_idle(kwd, id) || self.ai_is_left_alone(id) {
                continue;
            }
            let creature_id = self.creatures[id.0].creature_id;
            let Some(def) = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature_id)) else {
                continue;
            };
            let jobs: Vec<u32> = def.happy_jobs.iter().map(|job| job.job_type).collect();
            for job in jobs {
                let Some(room_id) = job_room(job) else { continue };
                if self.ai_room_index(player_id, room_id).is_none() {
                    continue;
                }
                if !self.ai_job_wanted(kwd, player_id, ai, job, creature_level) {
                    continue;
                }
                if self.ai_take_creature(player_id, id) {
                    actions -= 1;
                    break;
                }
            }
            if actions == 0 || self.ai_hand_full(player_id) {
                break;
            }
        }
        actions
    }

    /// `KeeperAiCreatures.slapIdleCreatures`.
    pub(super) fn ai_slap_idle(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        mut actions: i32,
        rng: &mut JavaRandom,
    ) -> i32 {
        for id in self.ai_creatures(player_id) {
            if actions == 0 {
                break;
            }
            let creature = &self.creatures[id.0];
            let Some(health) = creature.health else { continue };
            if self.ai_is_idle(kwd, id)
                && health.current > health.maximum * SLAP_HEALTH_PERCENTAGE / 100
                && creature.slap_started_at.is_none()
                && rng.next_int(SLAP_CHANCE) == 0
            {
                self.slap_creature_by(id, player_id);
                actions -= 1;
            }
        }
        actions
    }

    /// `KeeperAiCreatures.seeToPrisoners`.
    pub(super) fn ai_see_to_prisoners(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        mut actions: i32,
        rng: &mut JavaRandom,
    ) -> i32 {
        let Some(prison) = self.ai_room_index(player_id, ROOM_PRISON) else {
            return actions;
        };
        // `prison.getRoomInstance().hasCoordinate(tile)` проверяет набор
        // координат комнаты, а не `room_id` тайла.
        let prison_tiles: std::collections::HashSet<Point> =
            self.rooms[prison as usize].coordinates.iter().copied().collect();
        let mut prisoner: Option<WorldCreatureId> = None;
        let mut enemy = false;
        for id in self.ai_prisoners(player_id) {
            let creature = &self.creatures[id.0];
            if !creature.imprisoned {
                continue;
            }
            let Some(tile) = position_tile(creature.pose.position) else {
                continue;
            };
            if !prison_tiles.contains(&tile) {
                continue;
            }
            enemy = self
                .keeper(player_id)
                .is_some_and(|keeper| keeper.is_enemy(i16::from(creature.owner_id)));
            if !enemy || rng.next_int(100) < PRISONER_CHANCE_PERCENTAGE {
                prisoner = Some(id);
                break;
            }
        }
        let Some(prisoner) = prisoner else {
            return actions;
        };
        actions -= 1;
        let fate = ai.fate_of_imprisoned_creatures;
        if !enemy {
            self.ai_carry_prisoner(kwd, player_id, prisoner, ROOM_LAIR, false, rng);
        } else if fate == FATE_TORTURE {
            self.ai_carry_prisoner(kwd, player_id, prisoner, ROOM_TORTURE_CHAMBER, true, rng);
        } else if fate == FATE_PLACE_IN_PIT {
            self.ai_carry_prisoner(kwd, player_id, prisoner, ROOM_COMBAT_PIT, false, rng);
        } else if fate == FATE_SACRIFICE {
            self.ai_carry_prisoner(kwd, player_id, prisoner, ROOM_TEMPLE, false, rng);
        }
        actions
    }

    fn ai_carry_prisoner(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        prisoner: WorldCreatureId,
        room_id: u8,
        free_tile: bool,
        rng: &mut JavaRandom,
    ) {
        let _ = kwd;
        if self.ai_is_left_alone(prisoner)
            || self.creatures[prisoner.0].condition == super::CreatureCondition::Dead
        {
            return;
        }
        let Some(room_index) = self.ai_room_index(player_id, room_id) else {
            return;
        };
        let room = &self.rooms[room_index as usize];
        let mut tile = room.reference_tile();
        if free_tile {
            // `getFreeTile`: случайный тайл комнаты, где никто не пытаем
            // (`Utils.getRandomItem` по списку, пустой список — null).
            let tortured_tiles: Vec<Point> = self
                .creatures
                .iter()
                .filter(|c| c.tortured && !c.removed)
                .filter_map(|c| position_tile(c.pose.position))
                .collect();
            let free: Vec<Point> = room
                .coordinates
                .iter()
                .copied()
                .filter(|candidate| !tortured_tiles.contains(candidate))
                .collect();
            tile = if free.is_empty() {
                None
            } else {
                // `Utils.getRandomItem(free)` — общий статический.
                Some(free[rng.next_int(free.len() as u32) as usize])
            };
        } else if room_id == ROOM_TEMPLE {
            // `TempleController.isSacrificePool` = `insideCoordinates`;
            // обход координат по порядку (y, x), первый подходящий.
            let mut coordinates = room.coordinates.clone();
            coordinates.sort_unstable_by_key(|&(x, y)| (y, x));
            if let Some(pool) = coordinates
                .into_iter()
                .find(|p| room.inside_coordinates().contains(p))
            {
                tile = Some(pool);
            }
        }
        if let Some(tile) = tile {
            self.ai_carry(player_id, prisoner, tile);
        }
    }

    /// Состояние для совместимости сигнатур вызывающих мест K1.
    #[allow(dead_code)]
    pub(super) fn ai_state_unused(&self, _state: &KeeperAiState) {}
}
