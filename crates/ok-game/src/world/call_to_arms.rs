//! Призыв к оружию: `CallToArmsSystem` и компонент `CallToArms`
//! (OpenKeeper, GPL-3.0-or-later).
//!
//! Java-система живёт на ECS: знамя — объект с `CallToArms`, `Owner`,
//! `Position` и (после начала содержания) `Mana`; существа получают
//! `FollowTarget` и состояние `CALL_TO_ARMS`. В Rust знамёна хранятся
//! отдельно от `Thing.Object`, чтобы не попадать в загрузку карты, а
//! существо получает `call_to_arms` и состояние `AiState::CallToArms`.
//!
//! Перенесено:
//! - заклинание по эффекту CREATE_OBJECT для знамени, проверки каста — общие
//!   (`check_keeper_spell_cast` в `spells.rs`);
//! - подъём/замена знамени, время до содержания
//!   (`mana_cost / mana_drain`), время взмаха по кадрам/фпс ресурса;
//! - списание стоимости заклинания при сотворении;
//! - ежесекундное содержание `Mana(-upkeep)`, улучшенная цена
//!   `UPGRADED_CALL_TO_ARMS_COST_PERCENTAGE` и снятие при нехватке маны;
//! - вызов существ раз в секунду, пропуск рабочих, Рогатых жнецов и
//!   занятых состояний; поход к знамени и возврат в `IDLE`;
//! - снятие по `cancelCallToArms` (`Slapped`) и удаление после анимации.
//!
//! Сотворение повторяет `GameWorldController.castKeeperSpell`
//! (Java-строки 1734+) и `KeeperSpellCastValidator`: заклинание должно быть
//! открыто (`isDiscovered`), пройти `checkCastRule`/`checkTargetRule`,
//! перезарядиться (`isRecharged`, `KeeperSpellCast`) и оплатиться
//! (`manaCost <= mana - mana_loose`). Последнее сотворение хранится в
//! `WorldMana` (в Rust нет отдельной ECS-сущности `KeeperSpellCast`), поэтому
//! запись живёт столько же, сколько контроллер маны.
//!
//! Представление и рука используют обычный WorldObject, а отдельная запись
//! хранит только правила призыва, удержание и фазу анимации.

use ok_assets::kwd::art::{ArtResource, ArtResourceData};
use ok_assets::kwd::catalog2::{KeeperSpell, ShotProcessType};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::combat::java_distance;
use super::pay::misc_value;
use super::{AiState, CreatureCondition, GameEvent, GameEventType, World, WorldCreatureId, WorldObject, WorldObjectId};
use crate::navigation::{room_accessible, JavaRandom, PathFinder, Point};

/// `ObjectsController.OBJECT_CALL_TO_ARMS_ID`.
pub const OBJECT_CALL_TO_ARMS_ID: u8 = 10;
/// `CallToArms.UP`.
const UP: f64 = -1.0;
/// `CallToArmsSystem.BUSY_STATES` в доступных Rust состояниях.
const BUSY_STATES: &[AiState] = &[
    AiState::CallToArms,
    AiState::EnteringDungeon,
    AiState::Fight,
    AiState::MeleeAttack,
    AiState::Flee,
    AiState::CastSpell,
    AiState::Stunned,
];

/// Идентификатор знамени. Индексы стабильны, удалённое знамя остаётся
/// `None` на своём месте, как и у объектов в `World`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WorldBannerId(pub(super) usize);

/// Порт компонента `CallToArms`.
#[derive(Debug, Clone, Copy)]
pub struct WorldBanner {
    pub owner_id: u8,
    /// Тайл, на котором стоит знамя.
    pub position: Point,
    /// `CallToArms.waveTime`: когда знамя поднялось и начинает махать.
    pub wave_time: f64,
    /// `CallToArms.upkeepTime`: когда начинается содержание.
    pub upkeep_time: f64,
    /// `CallToArms.callTime`: когда существа будут позваны в следующий раз.
    pub call_time: f64,
    /// `CallToArms.calls`.
    pub calls: u32,
    /// `CallToArms.removeTime`; `-1` — знамя поднято.
    pub remove_time: f64,
    /// `Mana.manaGeneration`; 0 — компонента `Mana` нет.
    pub mana_generation: i32,
}

impl WorldBanner {
    /// `CallToArms.isUp`.
    pub fn is_up(&self) -> bool {
        self.remove_time == UP
    }
}

/// Links a stable map/hand object to the simulation. Missing Position while
/// held is represented by an empty object slot, not removal of this link.
#[derive(Debug, Clone, Copy)]
pub(super) struct BannerObject {
    banner: WorldBannerId,
    phase_start: f64,
}

impl World {
    /// Все знамёна, включая опускающиеся.
    pub fn banners(&self) -> impl Iterator<Item = (WorldBannerId, &WorldBanner)> {
        self.banners
            .iter()
            .enumerate()
            .filter_map(|(index, banner)| Some((WorldBannerId(index), banner.as_ref()?)))
    }

    pub fn banner(&self, id: WorldBannerId) -> Option<&WorldBanner> {
        self.banners.get(id.0)?.as_ref()
    }

    /// Java finds the spell by its catalogue effect rather than by an id.
    pub fn call_to_arms_spell(kwd: &KwdFile) -> Option<&KeeperSpell> {
        kwd.keeper_spells.as_ref()?.values().find(|spell| {
            Self::is_call_to_arms_shot(kwd, spell.shot_type_id, spell.shot_data1)
        })
    }

    pub(super) fn is_call_to_arms_shot(kwd: &KwdFile, shot: u8, data1: i32) -> bool {
        data1 == i32::from(OBJECT_CALL_TO_ARMS_ID)
            && kwd.shots.as_ref().and_then(|shots| shots.get(&shot))
                .and_then(|shot| shot.parsed_process_type()) == Some(ShotProcessType::CreateObject)
    }

    /// Keep the public tile-based casting entry point on the normal spell path.
    pub fn cast_call_to_arms(
        &mut self,
        kwd: &KwdFile,
        owner_id: u8,
        position: Point,
        now: f64,
    ) -> Option<WorldBannerId> {
        let spell = Self::call_to_arms_spell(kwd)?;
        self.cast_keeper_spell(kwd, owner_id, i16::from(spell.keeper_spell_id), position,
            super::spells::KeeperSpellTarget::NONE, now)?.banner_id()
    }

    /// ObjectsController + CallToArmsSystem.raise, after the cast was paid.
    pub(super) fn raise_call_to_arms(
        &mut self,
        kwd: &KwdFile,
        owner_id: u8,
        origin: [f32; 2],
        now: f64,
    ) -> Option<WorldBannerId> {
        let position = crate::movement::position_tile(origin)?;
        let initial_upkeep_delay = Self::call_to_arms_spell(kwd).map_or(0, |spell| {
            let drain = i32::from(spell.mana_drain);
            if drain > 0 { i32::from(spell.mana_cost) / drain } else { 0 }
        });
        // Старое знамя того же хранителя опускается, а время содержания
        // нового не сдвигается: перемещение знамени не покупает время.
        let old = self.banners.iter().enumerate().find_map(|(index, banner)| {
            let banner = banner.as_ref()?;
            (banner.owner_id == owner_id && banner.is_up()).then_some(index)
        });
        if let Some(index) = old {
            let id = WorldBannerId(index);
            if self.call_to_arms_object(id).is_some_and(|object| self.object(object).is_none()) {
                // Casting while the old banner is held pays for the spell but
                // discards the new object, just as Java raise().
                return Some(id);
            }
        }
        let upkeep_time = if let Some(index) = old {
            let old_banner = self.banners[index].expect("banner exists");
            self.take_down(kwd, index, now, 2);
            old_banner.upkeep_time
        } else {
            now + f64::from(initial_upkeep_delay)
        };

        let wave_time = now + self.banner_resource_seconds(kwd, 0);
        let id = WorldBannerId(self.banners.len());
        self.banners.push(Some(WorldBanner {
            owner_id,
            position,
            wave_time,
            upkeep_time,
            call_time: now,
            calls: 0,
            remove_time: UP,
            mana_generation: 0,
        }));

        let object_type = OBJECT_CALL_TO_ARMS_ID;
        let position = [origin[0], super::FLOOR_HEIGHT, origin[1]];
        let object = self.push_object(WorldObject {
            object_id: object_type,
            owner_id,
            position,
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: super::object_health(kwd, object_type),
            damage: 0,
            regeneration: super::object_regeneration(kwd, object_type),
            regeneration_time: None,
            decay: None,
        });
        self.banner_objects.insert(object, BannerObject { banner: id, phase_start: now });

        // `raise`: существа, шедшие к старому знамени, идут к новому.
        if let Some(old) = old {
            for creature in &mut self.creatures {
                if creature.call_to_arms == Some(WorldBannerId(old)) {
                    creature.call_to_arms = Some(id);
                }
            }
        }
        Some(id)
    }

    pub(super) fn call_to_arms_object(&self, banner: WorldBannerId) -> Option<WorldObjectId> {
        self.banner_objects.iter().find_map(|(&object, link)| (link.banner == banner).then_some(object))
    }

    /// The Java HUD uses Position and ADDITIONAL_RESOURCE_1 for its
    /// indicator; an active banner in hand or still rising does not qualify.
    pub fn raised_call_to_arms_position(&self, player: u8) -> Option<[f32; 2]> {
        self.banners().find_map(|(id, banner)| {
            if banner.owner_id != player || !banner.is_up() {
                return None;
            }
            let object = self.object(self.call_to_arms_object(id)?)?;
            (object.additional_mesh == Some(0)).then_some([object.position[0], object.position[2]])
        })
    }

    /// An animation clock local to this banner's current mesh phase;
    /// also identifies banners as dynamic even if an asset is a static mesh.
    pub fn call_to_arms_animation_time(&self, object: WorldObjectId) -> Option<f32> {
        let link = self.banner_objects.get(&object)?;
        Some((self.game_time - link.phase_start).max(0.0) as f32)
    }

    pub(super) fn pause_held_banner(&mut self, object: WorldObjectId) -> bool {
        let Some(link) = self.banner_objects.get(&object) else { return false };
        if let Some(banner) = self.banners[link.banner.0].as_mut() {
            banner.mana_generation = 0;
        }
        true
    }

    pub(super) fn restore_held_banner(
        &mut self, object_id: WorldObjectId, object: WorldObject, tile: Point
    ) {
        let Some(link) = self.banner_objects.get(&object_id) else { return };
        if let Some(banner) = self.banners[link.banner.0].as_mut() {
            banner.position = tile;
            self.objects[object_id.0] = Some(object);
        }
    }

    pub(super) fn forget_banner_object(&mut self, object: WorldObjectId) {
        if let Some(link) = self.banner_objects.remove(&object) {
            self.banners[link.banner.0] = None;
        }
    }

    pub(super) fn slap_banner_object(&mut self, kwd: &KwdFile, object: WorldObjectId) -> bool {
        let Some(link) = self.banner_objects.get(&object) else { return false };
        let index = link.banner.0;
        if self.banners[index].is_some_and(|banner| banner.is_up()) {
            self.take_down(kwd, index, self.game_time, 3);
        }
        true
    }

    fn set_banner_mesh(&mut self, object: WorldObjectId, mesh: u8, now: f64) {
        if let Some(placed) = self.objects.get_mut(object.0).and_then(Option::as_mut) {
            if placed.additional_mesh != Some(mesh) {
                placed.additional_mesh = Some(mesh);
                if let Some(link) = self.banner_objects.get_mut(&object) {
                    link.phase_start = now;
                }
            }
        }
    }

    /// `ObjectsController.cancelCallToArms`: снять поднятые знамёна
    /// хранителя, которые уже успели взмахнуть.
    pub fn cancel_call_to_arms(&mut self, kwd: &KwdFile, owner_id: u8, now: f64) -> bool {
        let mut removed = false;
        for index in 0..self.banners.len() {
            let Some(banner) = self.banners[index].as_ref() else {
                continue;
            };
            if banner.owner_id == owner_id && banner.is_up() && now >= banner.wave_time
                && self.call_to_arms_object(WorldBannerId(index)).is_none_or(|id| self.object(id).is_some())
            {
                self.take_down(kwd, index, now, 3);
                removed = true;
            }
        }
        removed
    }

    /// `CallToArmsSystem.processTick`; в GameLoopManager идёт после
    /// `ManaCalculatorLogic` и перед `CreatureAiSystem`.
    pub(super) fn tick_call_to_arms(&mut self, kwd: &KwdFile, now: f64, rng: &mut JavaRandom) {
        for index in 0..self.banners.len() {
            let Some(banner) = self.banners[index] else {
                continue;
            };
            let object_id = self.call_to_arms_object(WorldBannerId(index));
            if !banner.is_up() {
                if now >= banner.remove_time {
                    if let Some(object) = object_id {
                        self.remove_object(kwd, object);
                    }
                    self.banners[index] = None;
                }
                continue;
            }
            if let Some(object) = object_id {
                if self.object(object).is_none() {
                    continue; // The banner is in the keeper's hand.
                }
                if now >= banner.wave_time {
                    self.set_banner_mesh(object, 0, banner.wave_time);
                }
            }

            if now >= banner.upkeep_time {
                let upkeep = self.call_to_arms_upkeep(kwd, banner.owner_id);
                let mana = self
                    .keeper(banner.owner_id)
                    .map_or(0, |keeper| keeper.mana());
                if self.keeper(banner.owner_id).is_none() || mana < upkeep {
                    self.take_down(kwd, index, now, 3);
                    continue;
                }
                if let Some(banner) = self.banners[index].as_mut() {
                    banner.mana_generation = if upkeep > 0 { -upkeep } else { 0 };
                }
            }

            let Some(banner) = self.banners[index] else {
                continue;
            };
            if now >= banner.call_time {
                let calls = banner.calls.wrapping_add(1);
                if let Some(banner) = self.banners[index].as_mut() {
                    banner.calls = calls;
                    banner.call_time = now + 1.0;
                }
                // `calls % 3 == 0`: событие призыва (эффект знамени у
                // подписчиков). Java шлёт его о сущности знамени всем; в порте
                // у события сразу позиция знамени, владелец ищется по ней.
                if calls % 3 == 0 {
                    let position = object_id.and_then(|id| self.object(id)).map_or(
                        [f32::from(banner.position.0), super::FLOOR_HEIGHT, f32::from(banner.position.1)],
                        |object| object.position,
                    );
                    let event = GameEvent::new(GameEventType::CallToArms);
                    self.emit_game_event(if let Some(object) = object_id {
                        event.about_object(object, OBJECT_CALL_TO_ARMS_ID, position)
                    } else {
                        event.at_position(position)
                    });
                }
                self.call_creatures(kwd, index, banner.owner_id, now, rng);
            }
        }
    }

    /// `CallToArmsSystem.answerCallToArms` + `CreatureState.CALL_TO_ARMS`.
    pub(super) fn answer_call_to_arms(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &ok_assets::kwd::creatures::Creature,
        banner_id: WorldBannerId,
        now: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let Some(banner) = self.banner(banner_id) else {
            return false;
        };
        if !banner.is_up() {
            return false;
        }
        let tile = self.call_to_arms_tile(kwd, banner.position);
        let destination = [f32::from(tile.0), f32::from(tile.1)];
        let order = self.navigate_creature_to_work(kwd, id, destination, None, None, now);
        if !matches!(
            order,
            super::CreatureOrder::Moving | super::CreatureOrder::AtWorkPosition
        ) {
            return false;
        }
        self.creatures[id.0].call_to_arms = Some(banner_id);
        self.change_state(kwd, id, def, AiState::CallToArms, now, rng);
        true
    }

    /// `CreatureState.CALL_TO_ARMS.update`: существо идёт к знамени, а
    /// оказавшись рядом — ждёт. `exit` снимает `call_to_arms`.
    pub(super) fn call_to_arms_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &ok_assets::kwd::creatures::Creature,
        now: f64,
        rng: &mut JavaRandom,
    ) {
        if self.should_flee_or_attack(kwd, id, def, now, rng) {
            return;
        }
        let Some(banner_id) = self.creatures[id.0].call_to_arms else {
            self.change_state(kwd, id, def, AiState::Idle, now, rng);
            return;
        };
        let Some(banner) = self.banner(banner_id).filter(|banner| banner.is_up()) else {
            self.change_state(kwd, id, def, AiState::Idle, now, rng);
            return;
        };
        if self.call_to_arms_object(banner_id).is_some_and(|object| self.object(object).is_none()) {
            return; // Keep following the same entity, but wait while it is held.
        }
        // `heedCallToArms`: пока существо идёт, оно ничего не переназначает
        // (`if (!isStopped()) return true`).
        if !self.creatures[id.0].stopped_or_at_walk_end() {
            return;
        }
        let Some(ours) = crate::movement::position_tile(self.creatures[id.0].pose.position) else {
            self.change_state(kwd, id, def, AiState::Idle, now, rng);
            return;
        };
        let dx = ours.0.abs_diff(banner.position.0);
        let dy = ours.1.abs_diff(banner.position.1);
        if dx.max(dy) > 2 {
            let tile = self.call_to_arms_tile(kwd, banner.position);
            let destination = [f32::from(tile.0), f32::from(tile.1)];
            let order = self.navigate_creature_to_work(kwd, id, destination, None, None, now);
            if matches!(
                order,
                super::CreatureOrder::Unreachable
                    | super::CreatureOrder::Unavailable
                    | super::CreatureOrder::WaitingForRetry
            ) {
                // `CreatureController.heedCallToArms`: пути к знамени нет
                // (`createNavigation` вернул true) — событие владельцу.
                let owner_id = self.creatures[id.0].owner_id;
                self.emit_game_event(
                    GameEvent::new(GameEventType::CallToArmsUnreachable).to_player(owner_id),
                );
                self.change_state(kwd, id, def, AiState::Idle, now, rng);
            }
        } else {
            // `heedCallToArms`: `navigateToRandomPointAroundTarget(banner, 2)` —
            // у знамени существо топчется по соседним тайлам, а не стоит.
            self.navigate_to_random_point_around_banner(kwd, id, banner.position, now, rng);
        }
    }

    /// `CreatureController.navigateToRandomPointAroundTarget(target, 2)`.
    /// Знамя не движется (`Navigation` у него нет), поэтому отправной точкой
    /// служит сам тайл знамени; `p != ourPosition` отсекает текущий тайл.
    fn navigate_to_random_point_around_banner(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        banner: Point,
        now: f64,
        rng: &mut JavaRandom,
    ) {
        let Some(ours) = crate::movement::position_tile(self.creatures[id.0].pose.position) else {
            return;
        };
        let destination = {
            let agent = self.creature_agent(kwd, &self.creatures[id.0]);
            PathFinder::new(self, kwd, agent).find_random_accessible_tile(banner, 2, rng)
        };
        let Some(destination) = destination else {
            return;
        };
        if destination == ours {
            return;
        }
        let plane = [f32::from(destination.0), f32::from(destination.1)];
        self.navigate_creature_to_work(kwd, id, plane, None, None, now);
    }

    /// `CreatureController.isNearCallToArms`: бой можно начинать, только
    /// если все поднятые знамёна своего хранителя не дальше переменной
    /// `CALL_TO_ARMS_FIGHT_DISTANCE_TILES`.
    pub(super) fn is_near_call_to_arms(&self, kwd: &KwdFile, id: WorldCreatureId) -> bool {
        let Some(creature) = self.creatures.get(id.0) else {
            return true;
        };
        let limit = misc_value(kwd, MiscType::CallToArmsFightDistanceTiles) as f32;
        for banner in self.banners.iter().flatten() {
            if banner.owner_id != creature.owner_id || !banner.is_up() {
                continue;
            }
            let position = [f32::from(banner.position.0), f32::from(banner.position.1)];
            if java_distance(creature.pose.position, position) > limit {
                return false;
            }
        }
        true
    }

    /// `CreatureController.getCallToArmsTile`: сам тайл знамени или
    /// ближайший доступный тайл его комнаты (например, край Сердца
    /// Подземелья вместо недоступной середины).
    fn call_to_arms_tile(&self, kwd: &KwdFile, banner: Point) -> Point {
        let Some(room_id) = self.tile(banner.0, banner.1).and_then(|tile| tile.room_id) else {
            return banner;
        };
        let Some(room) = self.rooms.get(room_id as usize) else {
            return banner;
        };
        if room_accessible(self, kwd, None, banner, room_id) {
            return banner;
        }
        let distance = |tile: &(u16, u16)| tile.0.abs_diff(banner.0).max(tile.1.abs_diff(banner.1));
        room.coordinates
            .iter()
            .filter(|&&tile| room_accessible(self, kwd, None, tile, room_id))
            .min_by_key(|tile| distance(tile))
            .copied()
            .unwrap_or(banner)
    }

    fn call_creatures(
        &mut self,
        kwd: &KwdFile,
        banner_index: usize,
        owner_id: u8,
        now: f64,
        rng: &mut JavaRandom,
    ) {
        let Some(definitions) = kwd.creatures.as_ref() else {
            return;
        };
        for index in 0..self.creatures.len() {
            let creature = &self.creatures[index];
            // `BUSY_STATES` Java дополнительно содержит IMPRISONED, TORTURED,
            // PICKED_UP, FALLEN/GETTING_UP, UNCONSCIOUS и DEAD. В Rust это
            // флаги существа. `None` в ai_state не равнозначно отсутствию
            // CreatureAi в Java: у обычного нового существа это deferred Idle.
            if creature.removed
                || creature.owner_id != owner_id
                || creature.possessed_movement.is_some()
                || creature.frozen.is_some()
                || creature.hauled_by.is_some()
                || creature.worker
                || creature.imprisoned
                || creature.tortured
                || creature.hand_carried
                || creature.falling
                || creature.condition != CreatureCondition::Mobile
                || creature
                    .ai_state
                    .is_some_and(|state| BUSY_STATES.contains(&state))
            {
                continue;
            }
            let Some(def) = definitions.get(&creature.creature_id) else {
                continue;
            };
            if def.has_flag(ok_assets::kwd::creatures::creature_flag::IS_HORNY) {
                continue;
            }
            let def = def.clone();
            let id = WorldCreatureId(index);
            // `answerCallToArms` сам выставляет `call_to_arms` и состояние;
            // при недоступном пути оно просто повторит попытку через секунду.
            let _ = self.answer_call_to_arms(kwd, id, &def, WorldBannerId(banner_index), now, rng);
        }
    }

    fn call_to_arms_upkeep(&self, kwd: &KwdFile, owner_id: u8) -> i32 {
        let Some(spell) = Self::call_to_arms_spell(kwd) else {
            return 0;
        };
        let keeper = self.keeper(owner_id);
        let upgraded = keeper.is_some_and(|keeper| {
            keeper
                .available_spells()
                .iter()
                .any(|known| known.id() == i16::from(spell.keeper_spell_id) && known.is_upgraded())
        });
        if upgraded {
            let percentage = misc_value(kwd, MiscType::UpgradedCallToArmsCostPercentage) as i32;
            i32::from(spell.mana_drain) * percentage / 100
        } else {
            i32::from(spell.mana_drain)
        }
    }

    fn take_down(&mut self, kwd: &KwdFile, index: usize, now: f64, resource: usize) {
        let duration = self.banner_resource_seconds(kwd, resource);
        if let Some(banner) = self.banners[index].as_mut() {
            banner.remove_time = now + duration;
            banner.mana_generation = 0;
        }
        if let Some(object) = self.call_to_arms_object(WorldBannerId(index)) {
            self.set_banner_mesh(object, (resource - 1) as u8, now);
        }
        // Компонент `Mana` удаляется сразу, а знамя остаётся до конца
        // анимации; сама запись исчезает в `tick_call_to_arms`.
    }

    fn banner_resource_seconds(&self, kwd: &KwdFile, index: usize) -> f64 {
        let Some(object) = kwd
            .objects
            .as_ref()
            .and_then(|objects| objects.get(&OBJECT_CALL_TO_ARMS_ID))
        else {
            return 0.0;
        };
        let resource: Option<&ArtResource> = if index == 0 {
            object.mesh_resource.as_ref()
        } else {
            object.additional_resources.get(index - 1)
        };
        resource_seconds(resource)
    }
}

// Проверки каста Призыва к оружию — общие `World::check_keeper_spell_cast`
// из `spells.rs`; дублей правил здесь больше нет.

fn resource_seconds(resource: Option<&ArtResource>) -> f64 {    match resource.map(|resource| &resource.data) {
        Some(ArtResourceData::AnimatingMesh { frames, fps, .. }) if *fps > 0 => {
            f64::from(*frames) / f64::from(*fps)
        }
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::researchable::{ResearchableEntity, ResearchableType};
    use ok_assets::kwd::art::{ArtResourceData, ArtResourceType};
    use ok_assets::kwd::catalog::GameObject;
    use ok_assets::kwd::catalog2::{KeeperSpell, Shot};
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::Terrain;
    use ok_assets::kwd::things::{CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::variables::MiscVariable;
    use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};
    use std::collections::BTreeMap;

    #[allow(clippy::field_reassign_with_default)] // Как в читателях KWD: поля по одному.
    fn world_with_banner_data() -> (World, KwdFile) {
        let mut kwd = KwdFile::default();
        kwd.map = Some(GameMap {
            width: 8,
            height: 8,
            tiles: (0..64)
                .map(|_| Tile {
                    terrain_id: 1,
                    player_id: 3,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                })
                .collect(),
        });
        kwd.terrain_tiles = Some(BTreeMap::from([(
            1,
            Terrain {
                terrain_id: 1,
                ..Default::default()
            },
        )]));
        kwd.level = Some(LevelInfo {
            ticks_per_sec: 10,
            ..Default::default()
        });
        kwd.creatures = Some(BTreeMap::from([(
            1,
            Creature {
                attributes: CreatureAttributes {
                    hp: 100,
                    speed: 10.0,
                    distance_can_see: 10.0,
                    distance_can_hear: 10.0,
                    ..Default::default()
                },
                ..Default::default()
            },
        )]));
        kwd.things = Some(vec![Thing::KeeperCreature(KeeperCreature {
            base: CreatureThing {
                creature_id: 1,
                level: 1,
                initial_health: 100,
                ..Default::default()
            },
            player_id: 3,
            ..Default::default()
        })]);

        let mut shots = BTreeMap::new();
        shots.insert(
            1,
            Shot {
                process_type: 2,
                ..Default::default()
            },
        );
        kwd.shots = Some(shots);

        let mut spells = BTreeMap::new();
        spells.insert(
            3,
            KeeperSpell {
                keeper_spell_id: 3,
                shot_data1: i32::from(OBJECT_CALL_TO_ARMS_ID),
                // Java uses bonus data even when an absent bonus shot
                // definition falls back to the normal CREATE_OBJECT shot.
                bonus_shot_data1: i32::from(OBJECT_CALL_TO_ARMS_ID),
                shot_type_id: 1,
                mana_cost: 100,
                mana_drain: 5,
                // `KeeperSpellCastValidator` требует допустимые правила.
                cast_rule: 5,   // `CastRule.ANYWHERE`
                target_rule: 5, // `TargetRule.ALL`
                recharge_time: 5.0,
                ..Default::default()
            },
        );
        kwd.keeper_spells = Some(spells);

        let mut objects = BTreeMap::new();
        objects.insert(
            OBJECT_CALL_TO_ARMS_ID,
            GameObject {
                mesh_resource: Some(ArtResource {
                    name: "banner".into(),
                    flags: 0,
                    type_raw: 6,
                    r#type: Some(ArtResourceType::AnimatingMesh),
                    sometimes_one: 0,
                    start_af: None,
                    end_af: None,
                    unknown_n: None,
                    data: ArtResourceData::AnimatingMesh {
                        frames: 10,
                        fps: 10,
                        start_dist: 0,
                        end_dist: 0,
                    },
                }),
                ..Default::default()
            },
        );
        kwd.objects = Some(objects);

        kwd.vars.variables.insert(
            MiscType::MaximumManaThreshold.value(),
            MiscVariable {
                value: 10_000.0,
                ..Default::default()
            },
        );
        kwd.vars.variables.insert(
            MiscType::UpgradedCallToArmsCostPercentage.value(),
            MiscVariable {
                value: 50.0,
                ..Default::default()
            },
        );
        kwd.vars.variables.insert(
            MiscType::CallToArmsFightDistanceTiles.value(),
            MiscVariable {
                value: 4.0,
                ..Default::default()
            },
        );

        let mut world = World::new(&kwd, &[3]).expect("world");
        if let Some(keeper) = world.research.keeper_mut(3) {
            keeper.set_mana(1000);
            keeper.add_available_researchable(ResearchableEntity::player_spell(3, true));
        }
        (world, kwd)
    }

    #[test]
    fn cast_and_upkeep_create_banner_mana_source() {
        let (mut world, kwd) = world_with_banner_data();
        let id = world
            .cast_call_to_arms(&kwd, 3, (2, 2), 10.0)
            .expect("banner");
        let banner = world.banner(id).unwrap();
        assert!(banner.is_up());
        assert_eq!(banner.mana_generation, 0);
        // 100 маны / 5 в секунду = 20 секунд до начала содержания.
        assert_eq!(banner.upkeep_time, 30.0);
        assert_eq!(world.keeper(3).unwrap().mana(), 900);

        // Samый первый тик зовёт существ, но знамя ещё не платит.
        world.tick_call_to_arms(&kwd, 10.0, &mut JavaRandom::new(0));
        assert_eq!(world.banner(id).unwrap().calls, 1);
        assert_eq!(world.banner(id).unwrap().mana_generation, 0);

        // На границе содержания появляется Mana(-5).
        world.tick_call_to_arms(&kwd, 30.0, &mut JavaRandom::new(0));
        let banner = world.banner(id).unwrap();
        assert_eq!(banner.mana_generation, -5);
        assert!(banner.is_up());

        // Источник знамени виден калькулятору на ближайшей границе секунды.
        world.tick_mana(&kwd, 1.0);
        assert_eq!(world.keeper(3).unwrap().mana(), 895);

        world.tick_call_to_arms(&kwd, 60.0, &mut JavaRandom::new(0));
        world.tick_call_to_arms(&kwd, 90.0, &mut JavaRandom::new(0));
        assert_eq!(world.banner(id).unwrap().calls, 4);

        // `calls % 3 == 0`: событие призыва на третьем и (пока) только нём.
        let events: Vec<_> = world
            .take_game_events()
            .into_iter()
            .filter(|event| event.event_type == GameEventType::CallToArms)
            .collect();
        assert_eq!(events.len(), 1, "один призыв из четырёх вызовов");
        assert_eq!(events[0].position, Some([2.0, super::super::FLOOR_HEIGHT, 2.0]));
    }

    #[test]
    fn banner_object_keeps_identity_and_position_through_hand_and_cancel() {
        use ok_assets::kwd::catalog::object_flag;
        let (_, mut kwd) = world_with_banner_data();
        kwd.objects.as_mut().unwrap().get_mut(&OBJECT_CALL_TO_ARMS_ID).unwrap().flags =
            object_flag::CAN_BE_PICKED_UP | object_flag::CAN_BE_SLAPPED;
        kwd.terrain_tiles.as_mut().unwrap().get_mut(&1).unwrap().flags =
            ok_assets::kwd::terrain::terrain_flag::OWNABLE;
        let mut world = World::new(&kwd, &[3]).unwrap();
        let keeper = world.research.keeper_mut(3).unwrap();
        keeper.set_mana(1000);
        keeper.add_available_researchable(ResearchableEntity::player_spell(3, true));
        assert!(world.cast_keeper_spell_at_position(&kwd, 3, 3,
            super::super::spells::KeeperSpellTarget::NONE, [2.25, 2.125], 0.0));
        let (banner, _) = world.banners().next().expect("raised");
        let object = world.call_to_arms_object(banner).expect("object");
        assert_eq!(world.object(object).unwrap().position,
            [2.25, super::super::FLOOR_HEIGHT, 2.125]);

        let mut rng = JavaRandom::new(0);
        world.tick_call_to_arms(&kwd, 25.0, &mut rng);
        assert_eq!(world.banner(banner).unwrap().mana_generation, -5);
        assert_eq!(world.object(object).unwrap().additional_mesh, Some(0));
        assert_eq!(world.raised_call_to_arms_position(3), Some([2.25, 2.125]));
        let held = world.take_hand_object_by_id(3, object).expect("pick up flag");
        assert_eq!(world.visible_objects().filter(|(_, item)| item.object_id == OBJECT_CALL_TO_ARMS_ID).count(), 0);
        assert_eq!(world.banner(banner).unwrap().mana_generation, 0);
        assert_eq!(world.raised_call_to_arms_position(3), None);
        let calls = world.banner(banner).unwrap().calls;
        assert!(world.cast_keeper_spell_at_position(&kwd, 3, 3,
            super::super::spells::KeeperSpellTarget::NONE, [3.5, 3.25], 26.0));
        world.tick_call_to_arms(&kwd, 26.0, &mut rng);
        assert_eq!(world.banners().count(), 1);
        assert_eq!(world.banner(banner).unwrap().calls, calls);
        assert!(world.drop_hand_object_at_position_for_player(&kwd, held, (3, 4), [3.25, 3.8], None, 3));
        assert_eq!(world.banner(banner).unwrap().position, (3, 4));
        assert_eq!(world.object(object).unwrap().position, [3.25, super::super::FLOOR_HEIGHT, 3.8]);

        assert!(world.slap_object(&kwd, object, 3));
        assert!(!world.banner(banner).unwrap().is_up());
        world.tick_call_to_arms(&kwd, 30.0, &mut rng);
        assert!(world.banner(banner).is_none());
        assert!(world.object(object).is_none());
    }

    #[test]
    fn catalogue_creates_banner_without_assuming_spell_id_three() {
        let (mut world, mut kwd) = world_with_banner_data();
        let spells = kwd.keeper_spells.as_mut().unwrap();
        let mut original = spells.remove(&3).unwrap();
        original.keeper_spell_id = 8;
        let mut other = original.clone();
        other.keeper_spell_id = 3;
        other.shot_type_id = 2;
        spells.insert(3, other);
        spells.insert(8, original);
        kwd.shots.as_mut().unwrap().insert(2, Shot::default());
        world.research.keeper_mut(3).unwrap()
            .add_available_researchable(ResearchableEntity::player_spell(8, true));

        let target = super::super::spells::KeeperSpellTarget::NONE;
        assert!(world.cast_keeper_spell(&kwd, 3, 3, (2, 2), target, 0.0).unwrap().banner_id().is_none());
        assert_eq!(world.banners().count(), 0);
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_some());
        assert_eq!(world.banners().count(), 1);
    }

    #[test]
    fn banner_is_taken_down_when_keeper_cannot_pay() {
        let (mut world, kwd) = world_with_banner_data();
        world.research.keeper_mut(3).expect("keeper").set_mana(100);
        let id = world
            .cast_call_to_arms(&kwd, 3, (2, 2), 0.0)
            .expect("banner");
        world.tick_call_to_arms(&kwd, 20.0, &mut JavaRandom::new(0));
        assert_eq!(world.banner(id).unwrap().mana_generation, 0);
        assert!(!world.banner(id).unwrap().is_up());
    }

    #[test]
    fn cancel_slaps_banner_and_removes_it_after_animation() {
        let (mut world, kwd) = world_with_banner_data();
        let id = world
            .cast_call_to_arms(&kwd, 3, (2, 2), 0.0)
            .expect("banner");
        world.tick_call_to_arms(&kwd, 0.0, &mut JavaRandom::new(0));
        assert!(world.cancel_call_to_arms(&kwd, 3, 1.0));
        assert!(!world.banner(id).unwrap().is_up());
        world.tick_call_to_arms(&kwd, 2.0, &mut JavaRandom::new(0));
        assert!(world.banner(id).is_none());
    }

    #[test]
    fn upgraded_spell_reduces_upkeep() {
        let (mut world, kwd) = world_with_banner_data();
        {
            let keeper = world.research.keeper_mut(3).expect("keeper");
            assert!(keeper.remove_available_researchable(ResearchableType::Spell, 3));
            let mut spell = ResearchableEntity::player_spell(3, true);
            spell.set_upgraded(true);
            assert!(keeper.add_available_researchable(spell));
        }
        let id = world
            .cast_call_to_arms(&kwd, 3, (2, 2), 0.0)
            .expect("banner");
        world.tick_call_to_arms(&kwd, 20.0, &mut JavaRandom::new(0));
        assert_eq!(world.banner(id).unwrap().mana_generation, -2);
    }

    #[test]
    fn banner_calls_a_free_creature() {
        let (mut world, kwd) = world_with_banner_data();
        let creature = world.creatures().next().expect("creature").0;
        let id = world
            .cast_call_to_arms(&kwd, 3, (2, 2), 0.0)
            .expect("banner");
        world.tick_call_to_arms(&kwd, 0.0, &mut JavaRandom::new(0));

        assert_eq!(
            world.creature(creature).unwrap().ai_state(),
            Some(AiState::CallToArms)
        );
        assert_eq!(world.creature(creature).unwrap().call_to_arms, Some(id));
        assert_eq!(world.banner(id).unwrap().calls, 1);
    }

    /// `CallToArmsSystem.BUSY_STATES`: пленные, пытаемые, несомые и падающие
    /// существа не получают приказ (Java исключает их состояния).
    #[test]
    fn banner_skips_creatures_in_busy_states() {
        let (mut world, kwd) = world_with_banner_data();
        let free = world.creatures().next().expect("creature").0;
        let imprisoned = world.push_test_creature([1.0, 0.0], 3, false, false);
        let tortured = world.push_test_creature([2.0, 0.0], 3, false, false);
        let hand_carried = world.push_test_creature([3.0, 0.0], 3, false, false);
        let falling = world.push_test_creature([4.0, 0.0], 3, false, false);
        world.creatures[imprisoned.0].imprisoned = true;
        world.creatures[tortured.0].tortured = true;
        world.creatures[hand_carried.0].hand_carried = true;
        world.creatures[falling.0].falling = true;

        let stunned = world.push_test_creature([2.0, 2.0], 3, false, false);
        world.creatures[stunned.0].ai_state = Some(AiState::Stunned);
        let possessed = world.push_test_creature([2.0, 2.0], 3, false, false);
        world.set_possessed_movement(possessed, [0.0, 0.0], 0.0, 0.0);

        let id = world
            .cast_call_to_arms(&kwd, 3, (2, 2), 0.0)
            .expect("banner");
        world.tick_call_to_arms(&kwd, 0.0, &mut JavaRandom::new(0));

        assert_eq!(
            world.creature(free).unwrap().ai_state(),
            Some(AiState::CallToArms)
        );
        for busy in [imprisoned, tortured, hand_carried, falling, stunned, possessed] {
            assert_ne!(
                world.creature(busy).unwrap().ai_state(),
                Some(AiState::CallToArms),
                "занятое существо не должно отвечать на призыв"
            );
            assert_eq!(world.creature(busy).unwrap().call_to_arms, None);
        }
        assert_eq!(world.banner(id).unwrap().calls, 1);
    }

    /// `heedCallToArms`: в пределах 2 тайлов от знамени существо ходит по
    /// случайному соседнему тайлу (`navigateToRandomPointAroundTarget`).
    #[test]
    fn creature_near_banner_mills_around_instead_of_standing() {
        let (mut world, kwd) = world_with_banner_data();
        let id = world.creatures().next().expect("creature").0;
        world
            .cast_call_to_arms(&kwd, 3, (2, 2), 0.0)
            .expect("banner");
        world.tick_call_to_arms(&kwd, 0.0, &mut JavaRandom::new(0));
        assert_eq!(
            world.creature(id).unwrap().ai_state(),
            Some(AiState::CallToArms)
        );

        // Существо стоит на тайле знамени без пути.
        world.creatures[id.0].pose.position = [2.0, 2.0];
        world.creatures[id.0].stop_navigation();
        assert!(world.creature(id).unwrap().navigation().is_none());

        let def = kwd
            .creatures
            .as_ref()
            .unwrap()
            .get(&world.creatures[id.0].creature_id)
            .unwrap()
            .clone();
        world.call_to_arms_update(&kwd, id, &def, 1.0, &mut JavaRandom::new(0));

        let route = world
            .creature(id)
            .unwrap()
            .navigation()
            .expect("путь вокруг знамени");
        assert_ne!(route.target, (2, 2));
        assert!(
            route.target.0.abs_diff(2).max(route.target.1.abs_diff(2)) <= 2,
            "цель должна быть не дальше 2 тайлов от знамени"
        );
    }

    /// E9: `GameWorldController.castKeeperSpell` требует `isDiscovered`.
    #[test]
    fn undiscovered_spell_cannot_be_cast() {
        let (mut world, kwd) = world_with_banner_data();
        {
            let keeper = world.research.keeper_mut(3).expect("keeper");
            assert!(keeper.remove_available_researchable(ResearchableType::Spell, 3));
            assert!(keeper.add_available_researchable(ResearchableEntity::player_spell(3, false)));
        }
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_none());
        assert_eq!(world.keeper(3).unwrap().mana(), 1000);
    }

    /// E9: `KeeperSpellCastValidator.isRecharged` — повторный каст только
    /// после `recharge_time`.
    #[test]
    fn spell_must_recharge_between_casts() {
        let (mut world, kwd) = world_with_banner_data();
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_some());
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 4.9).is_none());
        assert_eq!(world.keeper(3).unwrap().mana(), 900);
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 5.0).is_some());
        assert_eq!(world.keeper(3).unwrap().mana(), 800);
        // Старое знамя опускается, но запись живёт до конца анимации.
        assert_eq!(
            world.banners().filter(|(_, banner)| banner.is_up()).count(),
            1
        );
    }

    /// E9: `KeeperSpellCastValidator.checkCastRule` — своя/вражеская земля,
    /// SOLID и `NONE`.
    #[test]
    fn cast_rule_restricts_where_call_to_arms_can_be_cast() {
        let (mut world, mut kwd) = world_with_banner_data();
        let spells = kwd.keeper_spells.as_mut().expect("spells");
        spells.get_mut(&3).unwrap().cast_rule = 1; // `OWN_LAND`
        world.tile_mut(2, 2).unwrap().owner_id = 4;
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_none());
        world.tile_mut(2, 2).unwrap().owner_id = 3;
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_some());

        let (mut world, mut kwd) = world_with_banner_data();
        let spells = kwd.keeper_spells.as_mut().expect("spells");
        spells.get_mut(&3).unwrap().cast_rule = 3; // `ENEMY_LAND`
        world.tile_mut(2, 2).unwrap().owner_id = 3;
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_none());
        world.tile_mut(2, 2).unwrap().owner_id = 4;
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_some());

        let (mut world, mut kwd) = world_with_banner_data();
        let spells = kwd.keeper_spells.as_mut().expect("spells");
        spells.get_mut(&3).unwrap().cast_rule = 4; // `ANY_LAND`
        kwd.terrain_tiles
            .as_mut()
            .unwrap()
            .get_mut(&1)
            .unwrap()
            .flags |= ok_assets::kwd::terrain::terrain_flag::SOLID;
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_none());

        let (mut world, mut kwd) = world_with_banner_data();
        let spells = kwd.keeper_spells.as_mut().expect("spells");
        spells.get_mut(&3).unwrap().cast_rule = 0; // `NONE`
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_none());
    }

    /// E9: `TargetRule.NONE` отклоняет каст (Призыв бросается на тайл).
    #[test]
    fn target_rule_none_rejects_cast() {
        let (mut world, mut kwd) = world_with_banner_data();
        kwd.keeper_spells
            .as_mut()
            .unwrap()
            .get_mut(&3)
            .unwrap()
            .target_rule = 0;
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_none());
    }

    /// E10: `KeeperSpellCastValidator.checkPlayerMana` сравнивает
    /// `cost <= mana - mana_loose`, а не `mana >= cost`.
    #[test]
    fn cast_mana_check_accounts_for_mana_loose() {
        let (mut world, kwd) = world_with_banner_data();
        {
            let keeper = world.research.keeper_mut(3).expect("keeper");
            keeper.set_mana(130);
            keeper.set_mana_loose(30);
        }
        // 100 <= 130 - 30 — ровно хватает.
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_some());
        assert_eq!(world.keeper(3).unwrap().mana(), 30);

        let (mut world, kwd) = world_with_banner_data();
        {
            let keeper = world.research.keeper_mut(3).expect("keeper");
            keeper.set_mana(130);
            keeper.set_mana_loose(31);
        }
        // 100 > 99 — не хватает.
        assert!(world.cast_call_to_arms(&kwd, 3, (2, 2), 0.0).is_none());
        assert_eq!(world.keeper(3).unwrap().mana(), 130);
    }
}
