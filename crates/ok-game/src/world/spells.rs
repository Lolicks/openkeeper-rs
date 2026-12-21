//! Заклинания хранителя: книга, проверка сотворения, оплата и перезарядка.
//!
//! Порт `KeeperSpellCastValidator`, `KeeperSpellCost`,
//! `GameWorldController.castKeeperSpell` и части `PlayerScreenController`
//! (иконка заклинания и флаг `castable` у курсора). Состояние книги
//! (открытие/улучшение) хранится в `Keeper::available_spells` и меняется
//! `PlayerSpellControl`/`WorldResearch`; здесь только читается.
//!
//! Порядок проверок повторяет Java:
//! 1. заклинание, хранитель и тайл существуют;
//! 2. заклинание открыто (`isDiscovered`);
//! 3. `checkPlayerMana` — `manaCost <= mana - mana_loose`;
//! 4. `checkCastRule` по тайлу;
//! 5. `checkTargetRule` по цели-существу;
//! 6. `isRecharged` — с последнего сотворения прошло `rechargeTime`.
//!
//! Только после всех проверок списывается мана, записывается время
//! перезарядки (`KeeperSpellCast`) и публикуется `SHOT_LAUNCH`, затем
//! `ShotsController.createShot` выстрела заклинания (урон + `process` у
//! [`super::shots`]); Призыв к оружию идёт своим путём в
//! [`super::call_to_arms`]. Отдельно проверяется правило жнеца
//! (`ReaperSummoner.checkReaperRule`).
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::art::ArtResource;
use ok_assets::kwd::catalog2::{
    KeeperSpell, KeeperSpellCastRule, KeeperSpellTargetRule, ShotProcessType,
};
use ok_assets::kwd::creatures::creature_flag;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

use super::events::{GameEvent, GameEventType, ThingFlag};
use super::{World, WorldBannerId, WorldCreatureId, NEUTRAL_PLAYER_ID};
use crate::keeper::Keeper;
use crate::movement::position_tile;
use crate::navigation::Point;

/// Высота точки каста: `WorldUtils.vector2fToVector3` кладёт её на
/// `TILE_HEIGHT / 2` (тайл = 1), а не на пол.
pub const SPELL_CAST_HEIGHT: f32 = 0.5;

/// Почему `KeeperSpellCastValidator.isValidCast`/`isRecharged` отклонили каст.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeeperSpellCastFailure {
    /// `KwdFile.getKeeperSpellById` вернул `null`.
    UnknownSpell,
    /// Нет хранителя с таким id (в Java `players.get(playerId) == null`).
    UnknownKeeper,
    /// Нет тайла по координатам.
    UnknownTile,
    /// `researchableEntity == null || !isDiscovered()`.
    Undiscovered,
    /// `checkPlayerMana` не прошёл.
    NotEnoughMana,
    /// `checkCastRule` не прошёл.
    CastRule,
    /// `checkTargetRule` не прошёл.
    TargetRule,
    /// `isRecharged` вернул `false`.
    NotRecharged,
    /// `ReaperSummoner.checkReaperRule`: у хранителя уже есть Рогатый жнец.
    ReaperAlreadySummoned,
}

impl KeeperSpellCastFailure {
    /// Стабильное имя причины — для API/подсказок без привязки к варианту.
    pub fn reason(self) -> &'static str {
        match self {
            Self::UnknownSpell => "unknown spell",
            Self::UnknownKeeper => "unknown keeper",
            Self::UnknownTile => "unknown tile",
            Self::Undiscovered => "spell is not discovered",
            Self::NotEnoughMana => "not enough mana",
            Self::CastRule => "cast rule",
            Self::TargetRule => "target rule",
            Self::NotRecharged => "not recharged",
            Self::ReaperAlreadySummoned => "reaper already summoned",
        }
    }
}

/// Identity passed from the cursor to the simulation. Do not derive an entity
/// again from cursor coordinates: overlaps and removals change the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpellEntity {
    Creature(WorldCreatureId),
    Object(super::WorldObjectId),
    Door(super::WorldDoorId),
    Trap(usize),
    StoredGold { room: u32, tile: Point },
}

/// Порт аргументов `checkTargetRule`: цель-существо и её владелец.
///
/// Java передаёт `Creature`, `Owner.controlId` и два флага (`chicken`,
/// `IS_HORNY`). В Rust куры не являются `WorldCreature`, поэтому флаг
/// передаётся вызывающим кодом; для существ мира его заполняет
/// [`World::keeper_spell_target`].
///
/// `tile` — тайл цели: `GameWorldController.castKeeperSpell` при
/// `target != null` заменяет им тайл каста до `checkCastRule`. Для существ
/// мира его заполняет [`World::keeper_spell_target`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeeperSpellTarget {
    /// Цель — существо (`creature != null`).
    pub creature: bool,
    /// `Owner.controlId`; `None` — владельца нет.
    pub owner_id: Option<i16>,
    /// `CreatureState.CHICKEN`.
    pub chicken: bool,
    /// `Creature.CreatureFlag.IS_HORNY`.
    pub horny: bool,
    /// Тайл цели (`entityPositionLookup.getEntityLocation(target)`).
    pub tile: Option<Point>,
    /// Существо-цель (`EntityId target` в Java) для `createShot`.
    pub entity: Option<SpellEntity>,
}

impl KeeperSpellTarget {
    /// Каста на тайл без существа (`target == null` в Java).
    pub const NONE: Self = Self {
        creature: false,
        owner_id: None,
        chicken: false,
        horny: false,
        tile: None,
        entity: None,
    };

    /// Цель — обычное существо хранителя `owner_id`.
    pub fn creature(owner_id: i16) -> Self {
        Self {
            creature: true,
            owner_id: Some(owner_id),
            chicken: false,
            horny: false,
            tile: None,
            entity: None,
        }
    }
}

/// Результат успешной проверки каста (цена и улучшение книги).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeeperSpellCastCheck {
    /// `KeeperSpellCost.getManaCost`: цена с множителем Create Imp.
    pub mana_cost: i32,
    /// `ResearchableEntity.isUpgraded()` — выбор `bonusShot*`.
    pub upgraded: bool,
}

/// Результат `GameWorldController.castKeeperSpell`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeeperSpellCastOutcome {
    /// Поднято знамя Призыва к оружию существующим эффектом.
    CallToArms(WorldBannerId),
    /// Проверки, оплата и перезарядка прошли; выстрел заклинания создан
    /// (`ShotsController.createShot`).
    ShotCreated { shot_type_id: u8 },
}

impl KeeperSpellCastOutcome {
    /// Знамя Призыва к оружию, если каст создал его.
    pub fn banner_id(self) -> Option<WorldBannerId> {
        match self {
            Self::CallToArms(id) => Some(id),
            Self::ShotCreated { .. } => None,
        }
    }

    /// Тип выстрела, который выбрала бы Java.
    pub fn shot_type_id(self) -> Option<u8> {
        match self {
            Self::CallToArms(_) => None,
            Self::ShotCreated { shot_type_id } => Some(shot_type_id),
        }
    }
}

/// Данные для курсора: иконка заклинания и флаг «здесь можно сотворить».
///
/// Java рисует `keeperSpell.getGuiIcon()` рядом с рукой и накладывает
/// `I-No_Go`, если `canCastSpell` вернул `false`. `castable` намеренно не
/// учитывает перезарядку — так же, как `KeeperSpellCastValidator.isValidCast`
/// в `PlayerInteractionState.canCastSpell`; саму перезарядку проверяет
/// [`World::cast_keeper_spell`].
#[derive(Debug, Clone, PartialEq)]
pub struct KeeperSpellCursorInfo {
    /// `KeeperSpell.gui_icon` (может отсутствовать).
    pub icon: Option<ArtResource>,
    /// `isOnMap && isValidCast`.
    pub castable: bool,
    /// Цена, которую спишет сервер (`KeeperSpellCost.getManaCost`).
    pub mana_cost: i32,
    /// Первая непройденная проверка `isValidCast`, если `castable == false`.
    pub failure: Option<KeeperSpellCastFailure>,
}

impl World {
    /// `KwdFile.getKeeperSpellById(short)`.
    pub fn keeper_spell(kwd: &KwdFile, spell_id: i16) -> Option<&KeeperSpell> {
        let id = u8::try_from(spell_id).ok()?;
        kwd.keeper_spells.as_ref()?.get(&id)
    }

    /// Порт цели существа для `checkTargetRule`: владелец (`controlId`),
    /// курица и `IS_HORNY`.
    pub fn keeper_spell_target(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
    ) -> Option<KeeperSpellTarget> {
        let creature = self.creature(id)?;
        if creature.removed || creature.hand_carried() {
            // The Java position lookup cannot resolve an entity in the hand
            // or one destroyed before the queued cast runs.
            return None;
        }
        let horny = kwd.creatures.as_ref().and_then(|defs| defs.get(&creature.creature_id))
            .is_some_and(|def| def.has_flag(creature_flag::IS_HORNY));
        Some(KeeperSpellTarget {
            creature: true,
            owner_id: Some(i16::from(creature.control_id())),
            // A spell-transformed creature retains its identity and AI state.
            chicken: creature.ai_state() == Some(super::AiState::Chicken),
            horny,
            tile: position_tile(creature.pose.position),
            entity: Some(SpellEntity::Creature(id)),
        })
    }

    pub(super) fn spell_entity_position(&self, entity: SpellEntity) -> Option<[f32; 3]> {
        let tile = match entity {
            SpellEntity::Creature(id) => {
                let c = self.creature(id)?;
                return (!c.removed && !c.hand_carried()).then(|| c.position());
            }
            SpellEntity::Object(id) => return Some(self.object(id)?.position),
            SpellEntity::Door(id) => self.door(id)?.point,
            SpellEntity::Trap(id) => self.trap_position_tile(id)?,
            SpellEntity::StoredGold { room, tile } => {
                self.stored_gold_at(room, tile)?;
                tile
            }
        };
        Some([f32::from(tile.0), super::FLOOR_HEIGHT, f32::from(tile.1)])
    }

    pub fn keeper_spell_entity(&self, kwd: &KwdFile, entity: SpellEntity) -> Option<KeeperSpellTarget> {
        let owner = match entity {
            SpellEntity::Creature(id) => return self.keeper_spell_target(kwd, id),
            SpellEntity::Object(id) => self.object(id)?.owner_id,
            SpellEntity::Door(id) => self.door(id)?.owner_id,
            SpellEntity::Trap(index) => self.traps.get(index)?.owner_id,
            SpellEntity::StoredGold { room, .. } => self.rooms.get(room as usize)?.owner_id,
        };
        let pos = self.spell_entity_position(entity)?;
        Some(KeeperSpellTarget {
            entity: Some(entity), owner_id: Some(i16::from(owner)),
            tile: Some(position_tile([pos[0], pos[2]])?), ..KeeperSpellTarget::NONE
        })
    }

    /// `KeeperSpellCastValidator.isValidCast` + `isRecharged`, как в
    /// `GameWorldController.castKeeperSpell`.
    pub fn check_keeper_spell_cast(
        &self,
        kwd: &KwdFile,
        player_id: u8,
        spell_id: i16,
        tile: Point,
        target: KeeperSpellTarget,
        now: f64,
    ) -> Result<KeeperSpellCastCheck, KeeperSpellCastFailure> {
        self.validate_keeper_spell_cast(kwd, player_id, spell_id, tile, target, Some(now))
    }

    /// `PlayerInteractionState.canCastSpell` + `keeperSpell.getGuiIcon()`.
    ///
    /// Перезарядка не проверяется: курсор Java показывает `castable` только
    /// по `isValidCast`.
    pub fn keeper_spell_cursor(
        &self,
        kwd: &KwdFile,
        player_id: u8,
        spell_id: i16,
        tile: Point,
        target: KeeperSpellTarget,
    ) -> Option<KeeperSpellCursorInfo> {
        let spell = Self::keeper_spell(kwd, spell_id)?;
        let mana_cost = self.keeper_spell_cost(kwd, player_id, spell);
        // `KeeperSpellCastValidator.isValidCast` = мана + правило местности +
        // правило цели. Открытость заклинания НЕ проверяется (в отличие от
        // настоящего каста), как и перезарядка.
        let failure = if self
            .keeper(player_id)
            .is_none_or(|keeper| !check_player_mana(keeper, mana_cost))
        {
            Some(KeeperSpellCastFailure::NotEnoughMana)
        } else if let Some(tile_state) = self.tile(tile.0, tile.1) {
            let keeper = self.keeper(player_id)?;
            if !check_cast_rule(kwd, tile_state, spell, keeper) {
                Some(KeeperSpellCastFailure::CastRule)
            } else if !check_target_rule(spell, keeper, target) {
                Some(KeeperSpellCastFailure::TargetRule)
            } else {
                None
            }
        } else {
            Some(KeeperSpellCastFailure::UnknownTile)
        };
        Some(KeeperSpellCursorInfo {
            icon: spell.gui_icon.clone().filter(|icon| !icon.is_null()),
            castable: failure.is_none(),
            mana_cost,
            failure,
        })
    }

    /// `GameWorldController.castKeeperSpell`.
    ///
    /// Для Призыва к оружию вызывается уже готовый эффект
    /// [`World::cast_call_to_arms`] (он сам проверяет правила, списывает ману
    /// и запускает перезарядку). Для остальных заклинаний проверки, оплата,
    /// `SHOT_LAUNCH` и создание выстрела выполняются здесь (`create_shot`),
    /// а эффект процесса выстрела применяют системы выстрелов/эффектов.
    /// Origin выстрела — угол тайла каста на полу; дробную позицию курсора
    /// принимает [`World::cast_keeper_spell_at_position`].
    pub fn cast_keeper_spell(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        spell_id: i16,
        tile: Point,
        target: KeeperSpellTarget,
        now: f64,
    ) -> Option<KeeperSpellCastOutcome> {
        self.cast_keeper_spell_at(
            kwd,
            player_id,
            spell_id,
            tile,
            [f32::from(tile.0), SPELL_CAST_HEIGHT, f32::from(tile.1)],
            target,
            now,
        )
    }

    /// `GameWorldController.castKeeperSpell` с дробной позицией каста
    /// (`Vector2f` курсора клиента в Java): `position` — плоские `[x, z]`
    /// в тайловых единицах, выстрел стартует с `[x, SPELL_CAST_HEIGHT, z]`.
    /// Тайл правил выводится округлением позиции. `false`, если каст
    /// отклонён (правила/мана/перезарядка/неизвестный выстрел).
    pub fn cast_keeper_spell_at_position(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        spell_id: i16,
        target: KeeperSpellTarget,
        position: [f32; 2],
        now: f64,
    ) -> bool {
        let Some(tile) = position_tile(position) else {
            return false;
        };
        self.cast_keeper_spell_at(
            kwd,
            player_id,
            spell_id,
            tile,
            [position[0], SPELL_CAST_HEIGHT, position[1]],
            target,
            now,
        )
        .is_some()
    }

    #[allow(clippy::too_many_arguments)]
    fn cast_keeper_spell_at(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        spell_id: i16,
        tile: Point,
        origin: [f32; 3],
        target: KeeperSpellTarget,
        now: f64,
    ) -> Option<KeeperSpellCastOutcome> {
        let spell = Self::keeper_spell(kwd, spell_id)?;

        let check = self
            .validate_keeper_spell_cast(kwd, player_id, spell_id, tile, target, Some(now))
            .ok()?;

        let shot_type_id = if check.upgraded
            && kwd
                .shots
                .as_ref()
                .is_some_and(|shots| shots.contains_key(&spell.bonus_shot_type_id))
        {
            spell.bonus_shot_type_id
        } else {
            spell.shot_type_id
        };
        // Выстрел обязан существовать до списания: иначе каст оплачен,
        // а `ShotCreated` не будет (неизвестный shot id в каталоге).
        if !kwd
            .shots
            .as_ref()
            .is_some_and(|shots| shots.contains_key(&shot_type_id))
        {
            return None;
        }

        // `PlayerManaControl.addMana(-manaCost)`.
        self.add_keeper_mana(player_id, -check.mana_cost);
        // `entityData.setComponent(lastCast, new KeeperSpellCast(...))`.
        self.mana.record_spell_cast(player_id, spell_id, now);
        // `entityData.setComponent(lastCast, new KeeperSpellCast(...))`:
        // слушатель HUD отсчитывает от этого момента перезарядку.
        self.spell_casts.insert((player_id, spell_id), now);

        // `gameEventService.emit(SHOT_LAUNCH, KEEPER_SPELL, ...)`.
        self.emit_keeper_spell_launch(spell, origin);

        // `ShotsController.createShot(shotTypeId, shotData1, shotData2,
        // playerId, position, target, null)`: данные — бонусные при
        // улучшенной книге, позиция — точка каста на полу.
        let (shot_data1, shot_data2) = if check.upgraded {
            (spell.bonus_shot_data1, spell.bonus_shot_data2)
        } else {
            (spell.shot_data1, spell.shot_data2)
        };
        if Self::is_call_to_arms_shot(kwd, shot_type_id, shot_data1) {
            return self.raise_call_to_arms(kwd, player_id, [origin[0], origin[2]], now)
                .map(KeeperSpellCastOutcome::CallToArms);
        }
        // `SIGHT_OF_EVIL` (`ShotsController`): радиус — shot data 1, срок —
        // здоровье выстрела в игровых тактах.
        if kwd
            .shots
            .as_ref()
            .and_then(|shots| shots.get(&shot_type_id))
            .is_some_and(|shot| shot.parsed_process_type() == Some(ShotProcessType::SightOfEvil))
        {
            // Java передаёт int-значение shotData1 как радиус.
            let radius = shot_data1;
            if radius > 0 {
                let duration = kwd
                    .shots
                    .as_ref()
                    .and_then(|shots| shots.get(&shot_type_id))
                    .map_or(0, |shot| i32::from(shot.health));
                self.reveal_sight_of_evil(tile, radius, duration, player_id);
            }
        }
        self.create_addressed_shot(kwd, shot_type_id, shot_data1, shot_data2,
            player_id, origin, target.entity, None);
        Some(KeeperSpellCastOutcome::ShotCreated { shot_type_id })
    }

    /// Порт `ReaperSummoner.checkReaperRule`: заклинание вызова жнеца
    /// нельзя сотворить, пока у хранителя есть Рогатый жнец.
    fn check_reaper_rule(&self, kwd: &KwdFile, spell: &KeeperSpell, player_id: u8) -> bool {
        let summon_reaper = kwd
            .shots
            .as_ref()
            .and_then(|shots| shots.get(&spell.shot_type_id))
            .is_some_and(|shot| shot.parsed_process_type() == Some(ShotProcessType::SummonReaper));
        if !summon_reaper {
            return true;
        }
        !self.creatures().any(|(_, creature)| {
            creature.owner_id == player_id
                && kwd
                    .creatures
                    .as_ref()
                    .and_then(|defs| defs.get(&creature.creature_id))
                    .is_some_and(|def| def.has_flag(creature_flag::IS_HORNY))
        })
    }

    fn validate_keeper_spell_cast(
        &self,
        kwd: &KwdFile,
        player_id: u8,
        spell_id: i16,
        tile: Point,
        target: KeeperSpellTarget,
        now: Option<f64>,
    ) -> Result<KeeperSpellCastCheck, KeeperSpellCastFailure> {
        let spell =
            Self::keeper_spell(kwd, spell_id).ok_or(KeeperSpellCastFailure::UnknownSpell)?;
        let keeper = self
            .keeper(player_id)
            .ok_or(KeeperSpellCastFailure::UnknownKeeper)?;
        // `castKeeperSpell`: при наличии цели `mapTile` берётся из позиции
        // цели (`entityPositionLookup.getEntityLocation(target)`), а не из
        // переданного тайла каста; цели без тайла каст отменяет целиком
        // (`mapTile == null` — ранний выход до оплаты).
        let rule_tile = if target.creature || target.entity.is_some() {
            target.tile.ok_or(KeeperSpellCastFailure::UnknownTile)?
        } else {
            tile
        };
        let tile_state = self
            .tile(rule_tile.0, rule_tile.1)
            .ok_or(KeeperSpellCastFailure::UnknownTile)?;

        // `getSpellControl().getTypes().get(...) && isDiscovered()`.
        let known = keeper
            .available_spells()
            .iter()
            .find(|known| known.id() == spell_id)
            .filter(|known| known.is_discovered())
            .ok_or(KeeperSpellCastFailure::Undiscovered)?;

        // `KeeperSpellCost.getManaCost` + `checkPlayerMana`.
        let mana_cost = self.keeper_spell_cost(kwd, player_id, spell);
        if !check_player_mana(keeper, mana_cost) {
            return Err(KeeperSpellCastFailure::NotEnoughMana);
        }
        if !check_cast_rule(kwd, tile_state, spell, keeper) {
            return Err(KeeperSpellCastFailure::CastRule);
        }
        if !check_target_rule(spell, keeper, target) {
            return Err(KeeperSpellCastFailure::TargetRule);
        }
        // `ReaperSummoner.checkReaperRule`: только на настоящем касте
        // (курсор Java смотрит лишь `isValidCast`).
        if now.is_some() && !self.check_reaper_rule(kwd, spell, player_id) {
            return Err(KeeperSpellCastFailure::ReaperAlreadySummoned);
        }

        if let Some(now) = now {
            let recharged = self
                .mana
                .spell_cast_time(player_id, spell_id)
                .is_none_or(|cast_time| now - cast_time >= f64::from(spell.recharge_time));
            if !recharged {
                return Err(KeeperSpellCastFailure::NotRecharged);
            }
        }

        Ok(KeeperSpellCastCheck {
            mana_cost,
            upgraded: known.is_upgraded(),
        })
    }

    fn emit_keeper_spell_launch(&mut self, spell: &KeeperSpell, origin: [f32; 3]) {
        let mut event = GameEvent::new(GameEventType::ShotLaunch);
        event.subject_kind = Some(ThingFlag::KeeperSpell);
        event.subject_id = i32::from(spell.keeper_spell_id);
        event = event.at_position(origin);
        self.emit_game_event(event);
    }
}

/// `KeeperSpellCastValidator.checkPlayerMana`: `manaCost <= mana - mana_loose`.
fn check_player_mana(keeper: &Keeper, mana_cost: i32) -> bool {
    mana_cost <= keeper.mana().wrapping_sub(keeper.mana_loose())
}

/// `KeeperSpellCastValidator.checkCastRule`. Ошибка оригинала
/// `OWN_AND_NEUTRAL_LAND` (владелец одновременно игрок и нейтрал) повторена
/// как есть, как и в `call_to_arms.rs`.
fn check_cast_rule(
    kwd: &KwdFile,
    tile: &super::TileState,
    spell: &KeeperSpell,
    keeper: &Keeper,
) -> bool {
    let solid = World::has_flag(kwd, tile.terrain_id, terrain_flag::SOLID);
    let owner = tile.owner_id;
    match spell.parsed_cast_rule() {
        Some(KeeperSpellCastRule::None) => false,
        Some(KeeperSpellCastRule::OwnLand) => !solid && i16::from(owner) == keeper.id(),
        Some(KeeperSpellCastRule::OwnAndNeutralLand) => {
            !solid && i16::from(owner) == keeper.id() && owner == NEUTRAL_PLAYER_ID
        }
        Some(KeeperSpellCastRule::EnemyLand) => !solid && keeper.is_enemy(i16::from(owner)),
        Some(KeeperSpellCastRule::AnyLand) => !solid,
        Some(KeeperSpellCastRule::Anywhere) => true,
        // Неизвестное сырое значение правила каст не пропускает.
        None => false,
    }
}

/// `KeeperSpellCastValidator.checkTargetRule`.
fn check_target_rule(spell: &KeeperSpell, keeper: &Keeper, target: KeeperSpellTarget) -> bool {
    match spell.parsed_target_rule() {
        Some(KeeperSpellTargetRule::None) => false,
        Some(KeeperSpellTargetRule::Land | KeeperSpellTargetRule::All) => true,
        Some(KeeperSpellTargetRule::AllCreatures) => {
            // Заклинания вроде Chicken нельзя бросать в нейтральных существ.
            target.creature
                && target
                    .owner_id
                    .is_some_and(|owner| owner != i16::from(NEUTRAL_PLAYER_ID))
        }
        Some(KeeperSpellTargetRule::EnemyCreatures) => {
            target.creature && target.owner_id.is_some_and(|owner| keeper.is_enemy(owner))
        }
        Some(KeeperSpellTargetRule::OwnCreatures) => {
            target.creature && target.owner_id == Some(keeper.id())
        }
        Some(KeeperSpellTargetRule::Posession) => {
            target.creature
                && target.owner_id == Some(keeper.id())
                && !target.chicken
                && !target.horny
        }
        // Неизвестное сырое значение правила каст не пропускает.
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::researchable::{ResearchableEntity, ResearchableType};
    use crate::world::OBJECT_CALL_TO_ARMS_ID;
    use ok_assets::kwd::art::{ArtResource, ArtResourceData, ArtResourceType};
    use ok_assets::kwd::catalog2::Shot;
    use ok_assets::kwd::terrain::Terrain;
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};
    use std::collections::BTreeMap;

    fn icon() -> ArtResource {
        ArtResource {
            name: "spell".into(),
            flags: 0,
            type_raw: 1,
            r#type: Some(ArtResourceType::Sprite),
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::Sprite {
                width: 1.0,
                height: 1.0,
                frames: 1,
            },
        }
    }

    #[allow(clippy::field_reassign_with_default)] // Как в читателях KWD: поля по одному.
    fn world_with_spells() -> (World, KwdFile) {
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

        let mut shots = BTreeMap::new();
        // Призыв к оружию: `Shot.ProcessType.CREATE_OBJECT`.
        shots.insert(
            1,
            Shot {
                process_type: 2,
                ..Default::default()
            },
        );
        shots.insert(2, Shot::default());
        kwd.shots = Some(shots);

        let mut spells = BTreeMap::new();
        spells.insert(
            3,
            KeeperSpell {
                keeper_spell_id: 3,
                shot_data1: i32::from(OBJECT_CALL_TO_ARMS_ID),
                shot_type_id: 1,
                mana_cost: 100,
                mana_drain: 5,
                cast_rule: 5,   // ANYWHERE
                target_rule: 5, // ALL
                recharge_time: 5.0,
                ..Default::default()
            },
        );
        spells.insert(
            2,
            KeeperSpell {
                keeper_spell_id: 2,
                shot_type_id: 2,
                mana_cost: 50,
                cast_rule: 5,   // ANYWHERE
                target_rule: 5, // ALL
                recharge_time: 4.0,
                gui_icon: Some(icon()),
                ..Default::default()
            },
        );
        kwd.keeper_spells = Some(spells);

        kwd.vars.variables.insert(
            MiscType::MaximumManaThreshold.value(),
            MiscVariable {
                value: 10_000.0,
                ..Default::default()
            },
        );
        kwd.vars.variables.insert(
            MiscType::MinimumImpThreshold.value(),
            MiscVariable {
                value: 0.0,
                ..Default::default()
            },
        );

        let mut world = World::new(&kwd, &[3]).expect("world");
        let keeper = world.research.keeper_mut(3).expect("keeper");
        keeper.set_mana(1000);
        keeper.add_available_researchable(ResearchableEntity::player_spell(3, true));
        keeper.add_available_researchable(ResearchableEntity::player_spell(2, true));
        (world, kwd)
    }

    fn spell_available(world: &mut World, spell_id: i16, discovered: bool) {
        let keeper = world.research.keeper_mut(3).expect("keeper");
        assert!(keeper.remove_available_researchable(ResearchableType::Spell, spell_id));
        assert!(keeper
            .add_available_researchable(ResearchableEntity::player_spell(spell_id, discovered)));
    }

    #[test]
    fn cast_accepts_and_charges_mana_and_recharge() {
        let (mut world, kwd) = world_with_spells();
        let outcome = world
            .cast_keeper_spell(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 10.0)
            .expect("cast");
        assert_eq!(
            outcome,
            KeeperSpellCastOutcome::ShotCreated { shot_type_id: 2 }
        );
        assert_eq!(world.keeper(3).unwrap().mana(), 950);
        assert_eq!(world.mana.spell_cast_time(3, 2), Some(10.0));

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::ShotLaunch);
        assert_eq!(events[0].subject_kind, Some(ThingFlag::KeeperSpell));
        assert_eq!(events[0].subject_id, 2);
        assert_eq!(events[0].tile, Some((2, 2)));
    }

    #[test]
    fn cast_rejects_undiscovered_spell_without_payment() {
        let (mut world, kwd) = world_with_spells();
        spell_available(&mut world, 2, false);
        assert!(world
            .cast_keeper_spell(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 0.0)
            .is_none());
        assert_eq!(world.keeper(3).unwrap().mana(), 1000);
        assert_eq!(world.mana.spell_cast_time(3, 2), None);
        assert!(world.take_game_events().is_empty());
    }

    #[test]
    fn cast_rejects_insufficient_mana_with_mana_loose() {
        let (mut world, kwd) = world_with_spells();
        {
            let keeper = world.research.keeper_mut(3).expect("keeper");
            keeper.set_mana(80);
            keeper.set_mana_loose(31);
        }
        // 50 > 80 - 31.
        assert!(world
            .cast_keeper_spell(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 0.0)
            .is_none());
        assert_eq!(world.keeper(3).unwrap().mana(), 80);

        world.research.keeper_mut(3).unwrap().set_mana_loose(30);
        // 50 <= 80 - 30 — ровно хватает.
        assert!(world
            .cast_keeper_spell(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 0.0)
            .is_some());
        assert_eq!(world.keeper(3).unwrap().mana(), 30);
    }

    #[test]
    fn cast_rejects_cast_rule_and_target_rule() {
        let (mut world, mut kwd) = world_with_spells();
        kwd.keeper_spells
            .as_mut()
            .unwrap()
            .get_mut(&2)
            .unwrap()
            .cast_rule = KeeperSpellCastRule::OwnLand.value();
        world.tile_mut(2, 2).unwrap().owner_id = 4;
        assert_eq!(
            world
                .check_keeper_spell_cast(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 0.0)
                .unwrap_err(),
            KeeperSpellCastFailure::CastRule
        );
        world.tile_mut(2, 2).unwrap().owner_id = 3;
        assert!(world
            .check_keeper_spell_cast(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 0.0)
            .is_ok());

        // `TargetRule.NONE` отклоняет любой каст.
        kwd.keeper_spells
            .as_mut()
            .unwrap()
            .get_mut(&2)
            .unwrap()
            .target_rule = KeeperSpellTargetRule::None.value();
        assert_eq!(
            world
                .check_keeper_spell_cast(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 0.0)
                .unwrap_err(),
            KeeperSpellCastFailure::TargetRule
        );

        // `OWN_CREATURES` требует своё существо (с тайлом: цель без тайла
        // каст отменяет до правил — `UnknownTile`).
        kwd.keeper_spells
            .as_mut()
            .unwrap()
            .get_mut(&2)
            .unwrap()
            .target_rule = KeeperSpellTargetRule::OwnCreatures.value();
        assert!(world
            .check_keeper_spell_cast(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 0.0)
            .is_err());
        let own = KeeperSpellTarget {
            tile: Some((2, 2)),
            ..KeeperSpellTarget::creature(3)
        };
        assert!(world
            .check_keeper_spell_cast(&kwd, 3, 2, (2, 2), own, 0.0)
            .is_ok());
        let enemy = KeeperSpellTarget {
            tile: Some((2, 2)),
            ..KeeperSpellTarget::creature(4)
        };
        assert!(world
            .check_keeper_spell_cast(&kwd, 3, 2, (2, 2), enemy, 0.0)
            .is_err());
        assert_eq!(
            world
                .check_keeper_spell_cast(&kwd, 3, 2, (2, 2), KeeperSpellTarget::creature(3), 0.0)
                .unwrap_err(),
            KeeperSpellCastFailure::UnknownTile
        );
    }

    /// `GameWorldController.castKeeperSpell`: при цели-существе `checkCastRule`
    /// проверяет тайл цели, а не тайл каста.
    #[test]
    fn cast_rule_uses_target_tile_when_target_is_creature() {
        let (mut world, mut kwd) = world_with_spells();
        kwd.keeper_spells
            .as_mut()
            .unwrap()
            .get_mut(&2)
            .unwrap()
            .cast_rule = KeeperSpellCastRule::OwnLand.value();
        // Тайл каста чужой, тайл цели свой — каст разрешён.
        world.tile_mut(2, 2).unwrap().owner_id = 4;
        world.tile_mut(4, 4).unwrap().owner_id = 3;
        let target = KeeperSpellTarget {
            tile: Some((4, 4)),
            ..KeeperSpellTarget::creature(3)
        };
        assert!(world
            .check_keeper_spell_cast(&kwd, 3, 2, (2, 2), target, 0.0)
            .is_ok());

        // Тайл каста свой, тайл цели чужой — отклонено.
        let target = KeeperSpellTarget {
            tile: Some((2, 2)),
            ..KeeperSpellTarget::creature(3)
        };
        assert_eq!(
            world
                .check_keeper_spell_cast(&kwd, 3, 2, (4, 4), target, 0.0)
                .unwrap_err(),
            KeeperSpellCastFailure::CastRule
        );
    }

    #[test]
    fn cast_must_recharge_between_casts() {
        let (mut world, kwd) = world_with_spells();
        assert!(world
            .cast_keeper_spell(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 0.0)
            .is_some());
        assert!(world
            .cast_keeper_spell(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 3.99)
            .is_none());
        assert_eq!(world.keeper(3).unwrap().mana(), 950);
        assert_eq!(world.mana.spell_cast_time(3, 2), Some(0.0));
        assert_eq!(world.take_game_events().len(), 1);

        assert!(world
            .cast_keeper_spell(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 4.0)
            .is_some());
        assert_eq!(world.keeper(3).unwrap().mana(), 900);
        assert_eq!(world.mana.spell_cast_time(3, 2), Some(4.0));
    }

    #[test]
    fn call_to_arms_cast_uses_existing_effect_once() {
        let (mut world, kwd) = world_with_spells();
        // Призыв к оружию — заклинание id 3: цена и перезарядка — общие,
        // `SHOT_LAUNCH` один и до создания знамени.
        let outcome = world
            .cast_keeper_spell(&kwd, 3, 3, (2, 2), KeeperSpellTarget::NONE, 0.0)
            .expect("call to arms");
        let banner = outcome.banner_id().expect("banner");
        assert!(world.banner(banner).unwrap().is_up());
        assert_eq!(world.keeper(3).unwrap().mana(), 900);
        assert_eq!(world.mana.spell_cast_time(3, 3), Some(0.0));

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::ShotLaunch);
        assert_eq!(events[0].subject_id, 3);
    }

    /// Дробная позиция каста: тайл правил — округление, событие запуска —
    /// в дробной точке на полу.
    #[test]
    fn cast_at_fractional_position_launches_there() {
        let (mut world, kwd) = world_with_spells();
        assert!(world.cast_keeper_spell_at_position(
            &kwd,
            3,
            2,
            KeeperSpellTarget::NONE,
            [2.4, 2.6],
            0.0,
        ));
        assert_eq!(world.keeper(3).unwrap().mana(), 950);
        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].position, Some([2.4, SPELL_CAST_HEIGHT, 2.6]));
        assert_eq!(events[0].tile, Some((2, 3)));
    }

    fn target_object(world: &mut World, tile: (u16, u16)) -> super::super::WorldObjectId {
        world.push_object(super::super::WorldObject {
            object_id: 94, owner_id: 3, position: [f32::from(tile.0), 1.0, f32::from(tile.1)],
            rotation: 0.0, additional_mesh: None, library_item: None, loose_gold: None, loose_gold_max: None,
            health: Some(crate::movement::Health { current: 100, maximum: 100 }),
            damage: 0, regeneration: 0, regeneration_time: None, decay: None,
        })
    }

    #[test]
    fn queued_keeper_cast_uses_noncreature_identity_and_rechecks_target_tile() {
        use crate::level_simulation::{LevelSimulation, PlayerWorldAction};
        use ok_assets::kwd::catalog2::ShotDamageType;
        let (mut world, mut kwd) = world_with_spells();
        let spell = kwd.keeper_spells.as_mut().unwrap().get_mut(&2).unwrap();
        spell.shot_data1 = 13; spell.cast_rule = KeeperSpellCastRule::OwnLand.value();
        let def = kwd.shots.as_mut().unwrap().get_mut(&2).unwrap();
        def.damage_type = ShotDamageType::HitThing.value();
        let item = target_object(&mut world, (2, 3));
        let other = target_object(&mut world, (2, 3));
        let target = SpellEntity::Object(item);
        let reference = world.keeper_spell_entity(&kwd, target).unwrap();
        assert!(!reference.creature);
        world.tile_mut(4, 4).unwrap().owner_id = 4;
        world.tile_mut(2, 3).unwrap().owner_id = 3;
        assert!(world.check_keeper_spell_cast(&kwd, 3, 2, (4, 4), reference, 0.0).is_ok());
        let action = PlayerWorldAction::Cast { player: 3, spell: 2, point: [4.0,4.0], target: Some(target) };
        let mut sim = LevelSimulation::local_session(&world, 0, 3);
        sim.queue_player_action(action);
        sim.advance_to(&mut world, &kwd, std::time::Duration::from_millis(100), |_, _| {});
        assert_eq!(world.object(item).unwrap().health.unwrap().current, 87);
        assert_eq!(world.object(other).unwrap().health.unwrap().current, 100);
        assert_eq!(world.keeper(3).unwrap().mana(), 950);
        let evs = world.take_game_events();
        assert!(evs.iter().any(|e| e.event_type == GameEventType::ShotHit && e.target_kind == Some(ThingFlag::Object)
                    && e.entity == Some(super::super::GameEventEntity::Object(item)) && e.tile == Some((2,3))));

        // Queue a cast over own land, but remove the uniquely selected thing
        // before the tick. It may not become a ground cast or hit its neighbour.
        sim.advance_to(&mut world, &kwd, std::time::Duration::from_secs(5), |_, _| {});
        let old = world.spell_casts.get(&(3,2)).copied();
        world.remove_object(&kwd, item);
        sim.queue_player_action(PlayerWorldAction::Cast { player: 3, spell: 2, point: [2.0,3.0], target: Some(target) });
        sim.advance_to(&mut world, &kwd, std::time::Duration::from_secs(6), |_, _| {});
        assert_eq!(old, world.spell_casts.get(&(3,2)).copied());
        assert_eq!(world.object(other).unwrap().health.unwrap().current, 100);
    }

    #[test]
    fn addressed_door_and_trap_are_not_replaced_by_ground_casts() {
        use ok_assets::kwd::catalog2::{door_flag, Door, Trap, ShotDamageType};
        use ok_assets::kwd::things::{Thing, TrapThing};
        let (mut world, mut kwd) = world_with_spells();
        kwd.doors = Some([(1, Door { door_id: 1, health: 100, flags: door_flag::IS_BARRICADE, ..Door::default() })].into());
        kwd.traps = Some([(1, Trap { trap_id: 1, health: 110, ..Trap::default() })].into());
        kwd.things = Some(vec![Thing::Trap(TrapThing {
            pos_x: 1, pos_y: 1, number_of_shots: 1, trap_id: 1, player_id: 3, ..TrapThing::default()
        })]);
        world.tile_mut(2, 2).unwrap().owner_id = 3; // A door must stand on its owner's land.
        world.load_traps(&kwd);
        let door = world.add_door_blueprint(&kwd, (2, 2), 1, 3).unwrap();
        assert!(world.build_door(door));
        kwd.keeper_spells.as_mut().unwrap().get_mut(&2).unwrap().shot_data1 = 12;
        kwd.shots.as_mut().unwrap().get_mut(&2).unwrap().damage_type = ShotDamageType::HitThing.value();
        for (t, id) in [(0.0, SpellEntity::Door(door)), (5.0, SpellEntity::Trap(0))] {
            let reference = world.keeper_spell_entity(&kwd, id).unwrap();
            assert!(world.cast_keeper_spell_at_position(&kwd, 3, 2, reference, [3.0,3.0], t));
        }
        let events = world.take_game_events();
        assert!(events.iter().any(|e| e.event_type == GameEventType::ShotHit && e.target_kind == Some(ThingFlag::Door) && e.tile == Some((2,2))));
        assert!(events.iter().any(|e| e.event_type == GameEventType::ShotHit && e.target_kind == Some(ThingFlag::Trap) && e.tile == Some((1,1))));
        assert_eq!(world.traps[0].health, 98);
        world.tick_door_health(&kwd, 0.1);
        assert_eq!(world.door(door).unwrap().health.unwrap().current, 88);
    }

    #[test]
    fn lightning_on_water_hits_object_but_creature_only_spell_rejects_it() {
        let (mut world, mut kwd) = world_with_spells();
        let item = target_object(&mut world, (2, 3));
        let reference = world.keeper_spell_entity(&kwd, SpellEntity::Object(item)).unwrap();
        kwd.keeper_spells.as_mut().unwrap().get_mut(&2).unwrap().target_rule = KeeperSpellTargetRule::AllCreatures.value();
        assert_eq!(world.check_keeper_spell_cast(&kwd, 3, 2, (4,4), reference, 0.0), Err(KeeperSpellCastFailure::TargetRule));
        let spell = kwd.keeper_spells.as_mut().unwrap().get_mut(&2).unwrap();
        spell.target_rule = KeeperSpellTargetRule::Land.value();
        spell.shot_data1 = 11;
        kwd.terrain_tiles.as_mut().unwrap().get_mut(&1).unwrap().flags |= terrain_flag::WATER;
        kwd.shots.as_mut().unwrap().get_mut(&2).unwrap().process_type = ShotProcessType::Lightning.value();
        assert!(world.cast_keeper_spell_at_position(&kwd, 3, 2, reference, [4.0,4.0], 0.0));
        assert_eq!(world.object(item).unwrap().damage, 22);
    }

    #[test]
    fn cursor_reports_icon_and_castable_without_recharge() {
        let (mut world, kwd) = world_with_spells();
        let info = world
            .keeper_spell_cursor(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE)
            .expect("cursor info");
        assert_eq!(
            info.icon.as_ref().map(|icon| icon.name.as_str()),
            Some("spell")
        );
        assert!(info.castable);
        assert_eq!(info.mana_cost, 50);
        assert_eq!(info.failure, None);

        // Курсор не учитывает перезарядку, как Java `canCastSpell`.
        assert!(world
            .cast_keeper_spell(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE, 0.0)
            .is_some());
        let info = world
            .keeper_spell_cursor(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE)
            .expect("cursor info");
        assert!(info.castable);

        // Неоткрытое заклинание курсор НЕ блокирует: Java `canCastSpell`
        // зовёт только `isValidCast` (мана, правило местности, правило
        // цели), без проверки `isDiscovered` — её делает настоящий каст.
        spell_available(&mut world, 2, false);
        let info = world
            .keeper_spell_cursor(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE)
            .expect("cursor info");
        assert!(info.castable);
        assert_eq!(info.failure, None);
        assert!(matches!(
            world.validate_keeper_spell_cast(
                &kwd,
                3,
                2,
                (2, 2),
                KeeperSpellTarget::NONE,
                Some(1.0)
            ),
            Err(KeeperSpellCastFailure::Undiscovered)
        ));

        // Нет маны на заклинание (10 < 50) — No-Go.
        world.keeper_mut(3).unwrap().set_mana(10);
        let info = world
            .keeper_spell_cursor(&kwd, 3, 2, (2, 2), KeeperSpellTarget::NONE)
            .expect("cursor info");
        assert!(!info.castable);
        assert_eq!(info.failure, Some(KeeperSpellCastFailure::NotEnoughMana));

        assert!(world
            .keeper_spell_cursor(&kwd, 3, 99, (2, 2), KeeperSpellTarget::NONE)
            .is_none());
    }
}
