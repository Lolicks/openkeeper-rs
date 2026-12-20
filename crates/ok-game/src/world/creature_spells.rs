//! Заклинания существ: порт `CreaturesController.setSpells`,
//! `CreatureController.executeAttack` (ветка заклинания),
//! `castSupportSpell`, `castCorpseSpell`, `releaseCastShot` и состояния
//! `CAST_SPELL`
//! (`CreatureState.CAST_SPELL`, OpenKeeper, GPL-3.0-or-later).
//!
//! Модуль объявлен в `creatures.rs` (`#[path]`, как `possessed`), потому
//! что `world.rs` принадлежит другому агенту; методы поэтому `pub(crate)`,
//! а не `pub(super)` уровня `world`. При переносе объявления в `world.rs`
//! пути `super::super::` ниже станут `super::`, а видимость можно сузить.
//!
//! Вызывающие места в запрещённых этому агенту файлах (`combat.rs`,
//! `dig_work.rs`) подключает координатор: вызов
//! `creature_cast_attack_spell` — в `executeAttack` вне ближней дальности,
//! `creature_cast_support_spell` — в начале `FIGHT.update` до атаки,
//! а `is_within_attack_distance` в `combat.rs` должен учитывать
//! `is_within_attack_distance_with_spells`, иначе `executeAttack` на
//! заклинательной дистанции недостижим (подробно — в отчёте агента).

use ok_assets::kwd::catalog2::{creature_spell_flag, CreatureSpell as CatalogSpell, ShotCollideType};
use ok_assets::kwd::creatures::{animation_type, Creature};
use ok_assets::kwd::KwdFile;

use super::super::combat::java_distance;
use super::super::hunger::animation_seconds;
use super::super::research_work::AiState;
use super::super::surroundings::Sensed;
use super::{CreatureCastTarget, CreatureCondition, CreatureSpellSlot, World, WorldCreature, WorldCreatureId};
use crate::movement::position_tile;
use crate::navigation::JavaRandom;

/// `CreatureController.ATTACK_WORK_MODIFIER`: перезарядка заклинания
/// делится на него (`isAttackRecharged(Attack)`).
const ATTACK_WORK_MODIFIER: f64 = 0.8;
/// `Creature.FightStyle.SUPPORT` (сырое значение).
const FIGHT_STYLE_SUPPORT: u8 = 4;
/// `CreatureSpell.AlternativeShot` (сырые значения): условие поддержки.
const ALT_HEAL: u8 = 2;
const ALT_ARMOUR: u8 = 3;
const ALT_INVULNERABLE: u8 = 4;
const ALT_INVISIBLE: u8 = 5;

impl WorldCreature {
    /// `CreatureSpells`: доступные по уровню заклинания существа.
    pub(crate) fn spellbook(&self) -> &[CreatureSpellSlot] {
        &self.spellbook
    }
}

/// Готово ли заклинание: `attackStartTime + rechargeTime / 0.8 < gameTime`.
/// Свежее заклинание хранит `-inf`, поэтому готово всегда.
fn spell_is_ready(recharge_until: f64, time: f64) -> bool {
    recharge_until < time
}

/// `CreatureController.isFighting`: состояние боя по `CreatureAi`
/// (в Rust — `recorded_state`, состояние на конец прошлого такта).
fn is_fighting(creature: &WorldCreature) -> bool {
    matches!(
        creature.recorded_state,
        Some(AiState::Fight | AiState::MeleeAttack | AiState::CastSpell)
    )
}

/// `CreatureController.isCaptive`: пленник, пытаемый или боец Арены.
fn is_captive(creature: &WorldCreature) -> bool {
    creature.imprisoned || creature.tortured_info.is_some() || creature.is_combat_pit_fighter()
}

impl World {
    /// `CreaturesController.setSpells`: перестроить список заклинаний
    /// существа по определению из каталога и его текущему уровню.
    /// Заклинание доступно при `levelAvailable <= level`
    /// (`Creature.Spell.isAvailableAt`); запись ищется в
    /// `KwdFile.creature_spells` по `creatureSpellId`.
    ///
    /// Как в оригинале, уже имеющиеся заклинания сохраняют свой ход
    /// перезарядки и порядок, недоступные удаляются, новые добавляются
    /// в порядке слотов определения готовыми к касту. В оригинале
    /// дубликат id слота роняет `Collectors.toMap`; здесь первый слот
    /// побеждает (определения с дублями в каталогах не встречаются).
    /// Дистанция слота в Java копируется из каталога при создании
    /// (`new CreatureSpell(id, owner, recharge, range)`), поэтому здесь
    /// она каждый раз берётся из каталога по id.
    pub(crate) fn set_spells(&mut self, kwd: &KwdFile, id: WorldCreatureId) {
        let Some(creature) = self.creatures.get(id.0) else {
            return;
        };
        let (creature_id, level) = (creature.creature_id, creature.level);
        let Some(def) = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&creature_id))
        else {
            return;
        };
        let Some(catalog) = &kwd.creature_spells else {
            self.creatures[id.0].spellbook.clear();
            return;
        };
        let mut available: Vec<u8> = Vec::new();
        for slot in &def.spells {
            if slot.level_available <= level
                && catalog.contains_key(&slot.creature_spell_id)
                && !available.contains(&slot.creature_spell_id)
            {
                available.push(slot.creature_spell_id);
            }
        }
        let owned = std::mem::take(&mut self.creatures[id.0].spellbook);
        let mut book: Vec<CreatureSpellSlot> = Vec::with_capacity(available.len());
        for slot in owned {
            if available.contains(&slot.spell_id)
                && !book.iter().any(|owned| owned.spell_id == slot.spell_id)
            {
                book.push(slot);
            }
        }
        for spell_id in available {
            if !book.iter().any(|owned| owned.spell_id == spell_id) {
                book.push(CreatureSpellSlot {
                    spell_id,
                    recharge_until: f64::NEG_INFINITY,
                });
            }
        }
        self.creatures[id.0].spellbook = book;
    }

    /// Запись каталога `CreatureSpell` по id заклинания.
    fn catalog_spell(kwd: &KwdFile, spell_id: u8) -> Option<&CatalogSpell> {
        kwd.creature_spells.as_ref()?.get(&spell_id)
    }

    /// `CreatureController.isInRange(range, target)`: в пределах дальности
    /// или остановились на одном тайле с целью.
    fn spell_in_range(&self, id: WorldCreatureId, target: WorldCreatureId, range: f32) -> bool {
        let creature = &self.creatures[id.0];
        let other = &self.creatures[target.0];
        range >= java_distance(creature.pose.position, other.pose.position)
            || (creature.navigation().is_none()
                && position_tile(creature.pose.position)
                    .is_some_and(|tile| Some(tile) == position_tile(other.pose.position)))
    }

    /// Начать каст выбранного заклинания: запустить перезарядку слота,
    /// запомнить отложенный выстрел (`CastShot`) и перейти в `CAST_SPELL`.
    #[allow(clippy::too_many_arguments)]
    fn begin_cast(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
        spell_id: u8,
        target: CreatureCastTarget,
        recharge_time: f64,
    ) -> bool {
        {
            let creature = &mut self.creatures[id.0];
            let Some(slot) = creature
                .spellbook
                .iter_mut()
                .find(|slot| slot.spell_id == spell_id)
            else {
                return false;
            };
            slot.recharge_until = time + recharge_time / ATTACK_WORK_MODIFIER;
            creature.cast_pending = Some((spell_id, target));
        }
        self.change_state(kwd, id, def, AiState::CastSpell, time, rng);
        self.creatures[id.0].state_started_at = time;
        true
    }

    /// Ветка заклинания `CreatureController.executeAttack`: вне ближней
    /// дальности выбирается готовое атакующее заклинание (`IS_ATTACKING`)
    /// в дальности от цели с наибольшими боевыми очками
    /// (`getPreferredAttackSpell`) и начинается каст. Ближний бой в
    /// оригинале всегда предпочтительнее — эту проверку делает вызывающий
    /// (`combat.rs`, вне мешающей ветки), сама функция её не повторяет.
    pub(crate) fn creature_cast_attack_spell(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        target: WorldCreatureId,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        if self
            .creatures
            .get(target.0)
            .is_none_or(|creature| creature.removed)
        {
            return false;
        }
        self.cast_attack_spell_in_range(kwd, id, def, CreatureCastTarget::Creature(target), time, rng)
    }

    pub(crate) fn creature_cast_attack_spell_at_trap(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        trap: usize,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        self.cast_attack_spell_in_range(kwd, id, def, CreatureCastTarget::Trap(trap), time, rng)
    }

    fn cast_attack_spell_in_range(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        target: CreatureCastTarget,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let mut preferred: Option<(u8, u16, f64)> = None;
        for slot in &self.creatures[id.0].spellbook {
            if !spell_is_ready(slot.recharge_until, time) {
                continue;
            }
            let Some(catalog) = Self::catalog_spell(kwd, slot.spell_id) else {
                continue;
            };
            if catalog.flags & creature_spell_flag::IS_ATTACKING == 0 {
                continue;
            }
            let in_range = match target {
                CreatureCastTarget::Creature(target) => self.spell_in_range(id, target, catalog.range),
                CreatureCastTarget::Trap(index) => self.trap_position_tile(index)
                    .is_some_and(|point| self.trap_attack_in_range(id, point, catalog.range)),
            };
            if in_range && preferred.is_none_or(|(_, points, _)| catalog.combat_points > points) {
                // On ties keep the first available slot, as the Java stable ordering does.
                preferred = Some((slot.spell_id, catalog.combat_points, f64::from(catalog.recharge_time)));
            }
        }
        let Some((spell_id, _, recharge_time)) = preferred else {
            return false;
        };
        self.begin_cast(kwd, id, def, time, rng, spell_id, target, recharge_time)
    }

    /// Порт `CreatureController.castCorpseSpell`: первое готовое
    /// оборонительное (`IS_DEFENSIVE`) заклинание, чей выстрел сталкивается
    /// с трупами (`DEAD_BODIES`, как Raise Dead), кастится на ближайший
    /// ощущаемый труп в дальности заклинания. Труп — обычное существо
    /// (`condition == Dead`, без `removed`), поэтому цель кладётся в тот же
    /// `cast_pending`, что и у атакующих заклинаний. Видимость `pub(crate)`,
    /// как у соседних кастов: модуль объявлен под `creatures`, и
    /// `pub(super)` здесь не достал бы до `combat.rs`.
    pub(crate) fn creature_cast_corpse_spell(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let mut chosen: Option<(u8, WorldCreatureId, f64)> = None;
        for slot in &self.creatures[id.0].spellbook {
            if !spell_is_ready(slot.recharge_until, time) {
                continue;
            }
            let Some(catalog) = Self::catalog_spell(kwd, slot.spell_id) else {
                continue;
            };
            if catalog.flags & creature_spell_flag::IS_DEFENSIVE == 0 {
                continue;
            }
            let Some(shot) = kwd
                .shots
                .as_ref()
                .and_then(|shots| shots.get(&catalog.shot_type_id))
            else {
                continue;
            };
            if shot.parsed_collide_type() != Some(ShotCollideType::DeadBodies) {
                continue;
            }
            let Some(corpse) = self.nearest_dead_body(kwd, id, catalog.range) else {
                continue;
            };
            chosen = Some((slot.spell_id, corpse, f64::from(catalog.recharge_time)));
            break;
        }
        let Some((spell_id, corpse, recharge_time)) = chosen else {
            return false;
        };
        self.begin_cast(kwd, id, def, time, rng, spell_id, CreatureCastTarget::Creature(corpse), recharge_time)
    }

    /// `getNearestDeadBody`: ближайший ощущаемый труп не дальше `range`
    /// (граница включительно, как `<= nearestDistance` в Java).
    fn nearest_dead_body(&self, kwd: &KwdFile, id: WorldCreatureId, range: f32) -> Option<WorldCreatureId> {
        let mut nearest = None;
        let mut nearest_distance = range;
        for entity in self.sensed_entities(kwd, id) {
            let Sensed::Creature(index) = entity else {
                continue;
            };
            let creature = &self.creatures[index];
            if creature.removed || creature.condition != CreatureCondition::Dead {
                continue;
            }
            let distance = java_distance(self.creatures[id.0].pose.position, creature.pose.position);
            if distance <= nearest_distance {
                nearest_distance = distance;
                nearest = Some(WorldCreatureId(index));
            }
        }
        nearest
    }

    /// Порт `CreatureController.castSupportSpell`: последнее готовое
    /// заклинание с флагом `CREATURE` кастится на своё существо, которому
    /// оно нужно (`getSupportSpellTarget`); без цели перезарядка не
    /// запускается.
    pub(crate) fn creature_cast_support_spell(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) -> bool {
        let mut chosen: Option<(u8, f64)> = None;
        for slot in &self.creatures[id.0].spellbook {
            if !spell_is_ready(slot.recharge_until, time) {
                continue;
            }
            let Some(catalog) = Self::catalog_spell(kwd, slot.spell_id) else {
                continue;
            };
            if catalog.flags & creature_spell_flag::CREATURE != 0 {
                chosen = Some((slot.spell_id, f64::from(catalog.recharge_time)));
            }
        }
        let Some((spell_id, recharge_time)) = chosen else {
            return false;
        };
        let Some(catalog) = Self::catalog_spell(kwd, spell_id).cloned() else {
            return false;
        };
        let Some(target) = self.support_spell_target(kwd, id, &catalog) else {
            return false;
        };
        self.begin_cast(kwd, id, def, time, rng, spell_id, CreatureCastTarget::Creature(target), recharge_time)
    }

    /// `getSupportSpellTarget`: заклинание только на себя требует, чтобы
    /// кастер сам сражался и нуждался; остальные идут на ближайшее из
    /// своих ощущаемых бойцов в дальности с меньше чем четвертью здоровья.
    /// Кастер сам — первый кандидат и для чужих заклинаний.
    fn support_spell_target(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        catalog: &CatalogSpell,
    ) -> Option<WorldCreatureId> {
        if catalog.flags & creature_spell_flag::CAST_ON_SELF != 0 {
            return (is_fighting(&self.creatures[id.0]) && self.support_spell_needed(id, catalog))
                .then_some(id);
        }
        if self.is_support_spell_target(id, id, catalog) {
            return Some(id);
        }
        let mut nearest: Option<WorldCreatureId> = None;
        let mut nearest_distance = f32::MAX;
        for entity in self.sensed_entities(kwd, id) {
            let Sensed::Creature(index) = entity else {
                continue;
            };
            let target = WorldCreatureId(index);
            let distance = java_distance(
                self.creatures[id.0].pose.position,
                self.creatures[index].pose.position,
            );
            if distance < nearest_distance
                && distance <= catalog.range
                && self.is_support_spell_target(id, target, catalog)
            {
                nearest_distance = distance;
                nearest = Some(target);
            }
        }
        nearest
    }

    /// `isSupportSpellTarget`: своё, не дальше четверти здоровья,
    /// сражающееся, не недееспособное и не пленник существо, которому
    /// заклинание нужно.
    fn is_support_spell_target(
        &self,
        id: WorldCreatureId,
        target: WorldCreatureId,
        catalog: &CatalogSpell,
    ) -> bool {
        let creature = &self.creatures[target.0];
        let Some(health) = creature.health else {
            return false;
        };
        creature.owner_id == self.creatures[id.0].owner_id
            && health.current < health.maximum / 4
            && is_fighting(creature)
            && !creature.is_incapacitated()
            && !is_captive(creature)
            && self.support_spell_needed(target, catalog)
    }

    /// `isSupportSpellNeeded` по `CreatureSpell.AlternativeShot`.
    fn support_spell_needed(&self, target: WorldCreatureId, catalog: &CatalogSpell) -> bool {
        let creature = &self.creatures[target.0];
        match catalog.alternative_shot {
            ALT_HEAL => creature
                .health
                .is_some_and(|health| health.current < health.maximum / 2),
            ALT_ARMOUR => is_fighting(creature) && creature.armour.is_none(),
            ALT_INVULNERABLE => is_fighting(creature) && creature.invulnerable.is_none(),
            ALT_INVISIBLE => is_fighting(creature) && creature.invisible.is_none(),
            _ => false,
        }
    }

    /// `getPreferredAttackDistance`: у `SUPPORT` — кратчайшая дальность
    /// всех его атакующих заклинаний независимо от перезарядки, иначе
    /// дальность ближнего боя.
    pub(crate) fn preferred_attack_distance(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
    ) -> f32 {
        let melee_range = self.creatures[id.0].melee.range;
        if def.fight_style != FIGHT_STYLE_SUPPORT {
            return melee_range;
        }
        let mut shortest: Option<f32> = None;
        for slot in &self.creatures[id.0].spellbook {
            let Some(catalog) = Self::catalog_spell(kwd, slot.spell_id) else {
                continue;
            };
            if catalog.flags & creature_spell_flag::IS_ATTACKING != 0 {
                shortest =
                    Some(shortest.map_or(catalog.range, |range: f32| range.min(catalog.range)));
            }
        }
        shortest.unwrap_or(melee_range)
    }

    /// `getPossibleAttackDistance`: наибольшая дальность из ближнего боя
    /// и готовых атакующих заклинаний.
    pub(crate) fn possible_attack_distance(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        time: f64,
    ) -> f32 {
        let mut distance = self.creatures[id.0].melee.range;
        for slot in &self.creatures[id.0].spellbook {
            if !spell_is_ready(slot.recharge_until, time) {
                continue;
            }
            let Some(catalog) = Self::catalog_spell(kwd, slot.spell_id) else {
                continue;
            };
            if catalog.flags & creature_spell_flag::IS_ATTACKING != 0 {
                distance = distance.max(catalog.range);
            }
        }
        distance
    }

    /// `isWithinAttackDistance` оригинала: цель в пределах
    /// `max(preferred, possible)`. Заменяет собой одноимённый метод
    /// `combat.rs` при подключении координатором.
    pub(crate) fn is_within_attack_distance_with_spells(
        &self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        target: WorldCreatureId,
        time: f64,
    ) -> bool {
        let needed = self
            .preferred_attack_distance(kwd, id, def)
            .max(self.possible_attack_distance(kwd, id, time));
        self.spell_in_range(id, target, needed)
    }

    /// `getShotDelay`: выстрел уходит в конце каста не позже
    /// `shotDelay` слота определения, обрезанного длительностью
    /// анимации `CAST_SPELL`; без слота — сразу.
    fn shot_delay_seconds(def: &Creature, spell_id: u8) -> f64 {
        let cast_time = animation_seconds(def, animation_type::CAST_SPELL);
        def.spells
            .iter()
            .find(|slot| slot.creature_spell_id == spell_id)
            .map_or(0.0, |slot| f64::from(slot.shot_delay).min(cast_time))
    }

    /// `getShotPosition`: начало выстрела перед существом (`-shotOffset.y`
    /// по направлению к цели) на высоте `shotOffset.z` от ног.
    fn shot_position(
        &self,
        def: &Creature,
        id: WorldCreatureId,
        spell_id: u8,
        target_position: [f32; 3],
    ) -> [f32; 3] {
        let base = self.creatures[id.0].position();
        let Some(slot) = def
            .spells
            .iter()
            .find(|slot| slot.creature_spell_id == spell_id)
        else {
            return base;
        };
        let forward = [
            target_position[0] - base[0],
            0.0,
            target_position[2] - base[2],
        ];
        let length_squared = forward[0] * forward[0] + forward[2] * forward[2];
        let mut result = base;
        if length_squared > 0.0 {
            let length = length_squared.sqrt();
            result[0] += forward[0] / length * -slot.shot_offset[1];
            result[2] += forward[2] / length * -slot.shot_offset[1];
        }
        result[1] += slot.shot_offset[2];
        result
    }

    /// `releaseCastShot`: по истечении задержки каста летящий выстрел
    /// уходит к цели (`fireShot`), иначе мгновенный (`createShot`), а
    /// атакующее (без флага `CREATURE`) заклинание дополнительно бьёт
    /// целью на `shotData1`. Летящий выстрел в самого кастера, как в
    /// Java, всегда мгновенный.
    pub(crate) fn release_cast_shot(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
    ) {
        let Some((spell_id, target)) = self.creatures[id.0].cast_pending else {
            return;
        };
        let release_time =
            self.creatures[id.0].state_started_at + Self::shot_delay_seconds(def, spell_id);
        if time < release_time {
            return;
        }
        self.creatures[id.0].cast_pending = None;
        let target_position = match target {
            CreatureCastTarget::Creature(target) => self.creature(target)
                .filter(|creature| !creature.removed)
                .map(|creature| creature.position()),
            CreatureCastTarget::Trap(trap) => self.trap_shot_position(trap),
        };
        let Some(target_position) = target_position else { return };
        let Some(catalog) = Self::catalog_spell(kwd, spell_id).cloned() else {
            return;
        };
        let (owner_id, position) = {
            let creature = &self.creatures[id.0];
            (creature.owner_id, creature.position())
        };
        let shot_data1 = catalog.shot_data1 as i32;
        let shot_data2 = catalog.shot_data2 as i32;
        let origin = self.shot_position(def, id, spell_id, target_position);
        let shooter = Some(super::super::ShotSource::Creature(id));
        let damage_fallback = catalog.flags & creature_spell_flag::CREATURE == 0;
        match target {
            CreatureCastTarget::Creature(target) => {
                let flying_on_caster = target == id
                    && kwd.shots.as_ref().and_then(|shots| shots.get(&catalog.shot_type_id))
                        .is_some_and(|shot| shot.speed > 0.0);
                if flying_on_caster || !self.fire_shot(
                    kwd, catalog.shot_type_id, shot_data1, shot_data2,
                    owner_id, origin, Some(target), shooter, catalog.range,
                ) {
                    self.create_shot(
                        kwd, catalog.shot_type_id, shot_data1, shot_data2,
                        owner_id, position, Some(target), shooter,
                    );
                    if damage_fallback {
                        self.set_damage(target, shot_data1);
                    }
                }
            }
            CreatureCastTarget::Trap(trap) => {
                if !self.fire_shot_at(
                    kwd, catalog.shot_type_id, shot_data1, shot_data2,
                    owner_id, origin, None, Some(trap), shooter, catalog.range,
                ) {
                    self.create_shot_at(
                        kwd, catalog.shot_type_id, shot_data1, shot_data2,
                        owner_id, position, None, Some(trap), shooter,
                    );
                    if damage_fallback {
                        self.damage_positioned_trap(trap, shot_data1);
                    }
                }
            }
        }
    }

    /// `CreatureState.CAST_SPELL.update`: страх прерывает каст, выстрел
    /// уходит по задержке, по концу анимации `CAST_SPELL` — обратно
    /// в `FIGHT`. Выход из состояния без выпуска отменяет отложенный
    /// выстрел (`CAST_SPELL.exit`), см. `change_state` в `research_work.rs`.
    pub(crate) fn cast_spell_update(
        &mut self,
        kwd: &KwdFile,
        id: WorldCreatureId,
        def: &Creature,
        time: f64,
        rng: &mut JavaRandom,
    ) {
        if self.is_scared(kwd, id) {
            self.creatures[id.0].cast_pending = None;
            self.change_state(kwd, id, def, AiState::BackOff, time, rng);
            return;
        }
        self.release_cast_shot(kwd, id, def, time);
        let cast_time = animation_seconds(def, animation_type::CAST_SPELL);
        if cast_time < time - self.creatures[id.0].state_started_at {
            self.change_state(kwd, id, def, AiState::Fight, time, rng);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog2::{
        creature_spell_flag, CreatureSpell as CatalogSpell, Shot, ShotCollideType, ShotDamageType,
        ShotProcessType,
    };
    use ok_assets::kwd::creatures::CreatureSpellSlot as DefSpellSlot;
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::navigation::JavaRandom;
    use crate::world::AiState;

    const WIDTH: u16 = 8;
    const HEIGHT: u16 = 3;
    /// Атакующее заклинание: доступно с 3 уровня.
    const ATTACK_SPELL: u8 = 10;
    /// Лечащее заклинание поддержки: доступно с 1 уровня.
    const HEAL_SPELL: u8 = 20;

    /// Карта 8x3, существа заданы `starts` вида (владелец, x, z) уровня 1.
    /// Определение 1: ближняя дальность 1, слоты 10 (ур. 3) и 20 (ур. 1).
    fn fixture(starts: &[(u8, u16, u16)]) -> (KwdFile, World) {
        let def = Creature {
            creature_id: 1,
            melee_damage: 10,
            melee_range: 1.0,
            melee_recharge: 1.0,
            fight_style: 1,
            spells: vec![
                DefSpellSlot {
                    creature_spell_id: ATTACK_SPELL,
                    level_available: 3,
                    shot_delay: 0.5,
                    ..DefSpellSlot::default()
                },
                DefSpellSlot {
                    creature_spell_id: HEAL_SPELL,
                    level_available: 1,
                    ..DefSpellSlot::default()
                },
            ],
            attributes: CreatureAttributes {
                width: 0.75,
                height: 0.75,
                hp: 100,
                speed: 2.0,
                run_speed: 3.0,
                distance_can_see: 10.0,
                distance_can_hear: 10.0,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        };
        let attack = CatalogSpell {
            creature_spell_id: ATTACK_SPELL,
            range: 6.0,
            flags: creature_spell_flag::IS_ATTACKING,
            combat_points: 5,
            recharge_time: 8.0,
            shot_type_id: 1,
            shot_data1: 15,
            ..CatalogSpell::default()
        };
        let heal = CatalogSpell {
            creature_spell_id: HEAL_SPELL,
            range: 6.0,
            flags: creature_spell_flag::CREATURE | creature_spell_flag::CAST_ON_OTHERS,
            recharge_time: 4.0,
            shot_type_id: 2,
            shot_data1: 30,
            alternative_shot: ALT_HEAL,
            ..CatalogSpell::default()
        };
        let flying_shot = Shot {
            shot_id: 1,
            flags: ok_assets::kwd::catalog2::shot_flag::MOVE_TOWARDS_TARGET,
            speed: 2.0,
            health: 10,
            collide_type: ShotCollideType::EnemyCreatures.value(),
            damage_type: ShotDamageType::HitThing.value(),
            ..Shot::default()
        };
        let mut heal_shot = Shot {
            shot_id: 2,
            health: 5,
            collide_type: ShotCollideType::OwnCreatures.value(),
            damage_type: ShotDamageType::None.value(),
            ..Shot::default()
        };
        heal_shot.process_type = ShotProcessType::ModifyHealth.value();
        let things: Vec<Thing> = starts
            .iter()
            .map(|&(owner, x, z)| {
                Thing::KeeperCreature(KeeperCreature {
                    player_id: owner,
                    base: CreatureThing {
                        creature_id: 1,
                        pos_x: i32::from(x),
                        pos_y: i32::from(z),
                        level: 1,
                        initial_health: 100,
                        flags: thing_creature_flag::WILL_FIGHT,
                        ..CreatureThing::default()
                    },
                    ..KeeperCreature::default()
                })
            })
            .collect();
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(WIDTH),
                height: u32::from(HEIGHT),
                tiles: (0..HEIGHT)
                    .flat_map(|_| {
                        (0..WIDTH).map(|_| Tile {
                            terrain_id: 1,
                            player_id: 3,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(BTreeMap::from([(
                1,
                Terrain {
                    terrain_id: 1,
                    flags: terrain_flag::OWNABLE,
                    ..Terrain::default()
                },
            )])),
            creatures: Some(BTreeMap::from([(1, def)])),
            creature_spells: Some(BTreeMap::from([(ATTACK_SPELL, attack), (HEAL_SPELL, heal)])),
            shots: Some(BTreeMap::from([(1, flying_shot), (2, heal_shot)])),
            things: Some(things),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3, 4]).expect("world");
        (kwd, world)
    }

    fn trap_fixture(distance: u16) -> (KwdFile, World) {
        use ok_assets::kwd::art::{ArtResource, ArtResourceData};
        use ok_assets::kwd::catalog2::{shot_flag, Trap};
        use ok_assets::kwd::things::TrapThing;

        let (mut kwd, _) = fixture(&[(3, 1, 1)]);
        let def = kwd.creatures.as_mut().unwrap().get_mut(&1).unwrap();
        def.shot_delay = 0.5;
        def.animations.insert(animation_type::CAST_SPELL, Some(ArtResource {
            name: "Cast".into(),
            flags: 0,
            type_raw: 0,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::AnimatingMesh { frames: 30, fps: 30, start_dist: 0, end_dist: 0 },
        }));
        let shot = kwd.shots.as_mut().unwrap().get_mut(&1).unwrap();
        shot.flags |= shot_flag::DIE_WHEN_HIT_THING;
        shot.speed = 0.0;
        shot.process_type = ShotProcessType::InstantaneousHit.value();
        kwd.traps = Some(BTreeMap::from([(1, Trap { trap_id: 1, health: 50, ..Trap::default() })]));
        kwd.things.as_mut().unwrap().push(Thing::Trap(TrapThing {
            pos_x: i32::from(1 + distance), pos_y: 1, number_of_shots: 1,
            trap_id: 1, player_id: 4, ..TrapThing::default()
        }));
        let mut world = World::new(&kwd, &[3, 4]).expect("world");
        world.begin_gold_lookup_tick();
        (kwd, world)
    }

    #[test]
    fn visible_trap_melee_respects_normal_windup_and_wins_over_a_ready_spell() {
        let (kwd, mut world) = trap_fixture(1);
        let attacker = WorldCreatureId(0);
        world.level_up_creature(&kwd, attacker, 3, 0);
        let mut rng = JavaRandom::new(0);
        let def = &kwd.creatures.as_ref().unwrap()[&1];
        let damage = world.creatures[attacker.0].melee.damage;

        assert!(world.attack_visible_trap(&kwd, attacker, def, 10.0, &mut rng));
        assert_eq!(world.creatures[attacker.0].ai_state, Some(AiState::MeleeAttack));
        assert_eq!(world.creatures[attacker.0].cast_pending, None);
        assert_eq!(world.traps[0].health, 50);
        world.melee_attack_update(&kwd, attacker, def, 10.49, &mut rng);
        assert_eq!(world.traps[0].health, 50);
        world.melee_attack_update(&kwd, attacker, def, 10.5, &mut rng);
        assert_eq!(world.traps[0].health, 50 - damage);
    }

    #[test]
    fn visible_trap_outside_melee_range_receives_the_delayed_spell_shot() {
        let (kwd, mut world) = trap_fixture(3);
        let attacker = WorldCreatureId(0);
        world.level_up_creature(&kwd, attacker, 3, 0);
        let mut rng = JavaRandom::new(0);
        let def = &kwd.creatures.as_ref().unwrap()[&1];

        assert!(world.attack_visible_trap(&kwd, attacker, def, 10.0, &mut rng));
        assert_eq!(world.creatures[attacker.0].ai_state, Some(AiState::CastSpell));
        assert_eq!(world.creatures[attacker.0].cast_pending, Some((ATTACK_SPELL, CreatureCastTarget::Trap(0))));
        assert!(world.creatures[attacker.0].melee.started_at.is_none());
        world.release_cast_shot(&kwd, attacker, def, 10.49);
        assert!(world.shots().is_empty());
        world.release_cast_shot(&kwd, attacker, def, 10.5);
        assert_eq!(world.shots()[0].target_trap, Some(0));
        assert_eq!(world.traps[0].health, 50);
        world.tick_shots(&kwd, 1.0 / 30.0);
        assert_eq!(world.traps[0].health, 35);
    }

    fn spell_ids(world: &World, id: WorldCreatureId) -> Vec<u8> {
        world.creatures[id.0]
            .spellbook()
            .iter()
            .map(|slot| slot.spell_id)
            .collect()
    }

    /// `setSpells` при загрузке и повышении уровня: фильтр по уровню,
    /// сохранение перезарядки уже имеющегося заклинания.
    #[test]
    fn set_spells_filters_by_level_and_keeps_recharge() {
        let (kwd, mut world) = fixture(&[(3, 1, 1)]);
        let id = WorldCreatureId(0);
        // Спавн на 1 уровне: только лечащее заклинание.
        assert_eq!(spell_ids(&world, id), vec![HEAL_SPELL]);

        world.creatures[id.0].spellbook[0].recharge_until = 42.0;
        world.level_up_creature(&kwd, id, 3, 0);

        assert_eq!(spell_ids(&world, id), vec![HEAL_SPELL, ATTACK_SPELL]);
        assert_eq!(world.creatures[id.0].spellbook[0].recharge_until, 42.0);
        assert_eq!(
            world.creatures[id.0].spellbook[1].recharge_until,
            f64::NEG_INFINITY
        );
    }

    /// Атакующее заклинание выбирается напрямую вместо ближнего боя на
    /// дистанции заклинания, перезарядка блокирует повторный каст, а
    /// завершение каста выпускает летящий выстрел.
    #[test]
    fn attack_spell_casts_instead_of_melee_and_recharges() {
        let (kwd, mut world) = fixture(&[(3, 1, 1), (4, 4, 1)]);
        let caster = WorldCreatureId(0);
        let enemy = WorldCreatureId(1);
        world.level_up_creature(&kwd, caster, 3, 0);
        let def = kwd.creatures.as_ref().unwrap().get(&1).unwrap().clone();
        let mut rng = JavaRandom::new(0);

        // Дистанция 3 > ближней 1, но внутри дальности заклинания 6.
        assert!(world.creature_cast_attack_spell(&kwd, caster, &def, enemy, 10.0, &mut rng));
        assert_eq!(world.creatures[caster.0].ai_state, Some(AiState::CastSpell));
        assert_eq!(
            world.creatures[caster.0].cast_pending,
            Some((ATTACK_SPELL, CreatureCastTarget::Creature(enemy)))
        );
        assert!(world.creatures[caster.0].melee.started_at.is_none());
        let slot = world.creatures[caster.0]
            .spellbook()
            .iter()
            .find(|slot| slot.spell_id == ATTACK_SPELL)
            .expect("attack spell");
        assert_eq!(slot.recharge_until, 10.0 + 8.0 / ATTACK_WORK_MODIFIER);
        // Перезарядка блокирует немедленный повторный каст.
        assert!(!world.creature_cast_attack_spell(&kwd, caster, &def, enemy, 10.0, &mut rng));

        // Анимации CAST_SPELL нет: выстрел уходит сразу, состояние — в FIGHT.
        world.cast_spell_update(&kwd, caster, &def, 10.1, &mut rng);
        assert_eq!(world.creatures[caster.0].ai_state, Some(AiState::Fight));
        assert_eq!(world.creatures[caster.0].cast_pending, None);
        let shots = world.shots();
        assert_eq!(shots.len(), 1);
        assert_eq!(shots[0].shot_id, 1);
    }

    /// Поддерживающее заклинание лечит союзника ниже четверти здоровья:
    /// каст по `castSupportSpell`, лечение — выстрелом `ModifyHealth`.
    #[test]
    fn support_spell_heals_ally_below_threshold() {
        let (kwd, mut world) = fixture(&[(3, 1, 1), (3, 2, 1)]);
        let caster = WorldCreatureId(0);
        let ally = WorldCreatureId(1);
        world.begin_gold_lookup_tick();
        world.creatures[ally.0].health.as_mut().unwrap().current = 20;
        // `isFighting` в Java смотрит `CreatureAi` — в Rust это `recorded_state`.
        world.creatures[ally.0].recorded_state = Some(AiState::Fight);
        world.creatures[caster.0].recorded_state = Some(AiState::Fight);
        let def = kwd.creatures.as_ref().unwrap().get(&1).unwrap().clone();
        let mut rng = JavaRandom::new(0);

        assert!(world.creature_cast_support_spell(&kwd, caster, &def, 10.0, &mut rng));
        assert_eq!(world.creatures[caster.0].ai_state, Some(AiState::CastSpell));
        assert_eq!(
            world.creatures[caster.0].cast_pending,
            Some((HEAL_SPELL, CreatureCastTarget::Creature(ally)))
        );

        world.cast_spell_update(&kwd, caster, &def, 10.1, &mut rng);
        assert_eq!(world.creatures[caster.0].ai_state, Some(AiState::Fight));
        world.tick_health(&kwd, 10.1, 0.0);
        assert_eq!(world.creature(ally).unwrap().health.unwrap().current, 50);
    }

    /// `castCorpseSpell`: готовое оборонительное заклинание с выстрелом
    /// `DEAD_BODIES` кастится на ближайший труп в дальности; вне дальности
    /// и живому существу каст не начинается, перезарядка не тратится.
    #[test]
    fn corpse_spell_casts_raise_dead_on_corpse_in_range() {
        const CORPSE_SPELL: u8 = 30;

        let (mut kwd, mut world) = fixture(&[(3, 1, 1), (4, 3, 1)]);
        let caster = WorldCreatureId(0);
        let corpse = WorldCreatureId(1);
        kwd.creature_spells.as_mut().unwrap().insert(
            CORPSE_SPELL,
            CatalogSpell {
                creature_spell_id: CORPSE_SPELL,
                range: 5.0,
                flags: creature_spell_flag::IS_DEFENSIVE,
                recharge_time: 8.0,
                shot_type_id: 3,
                ..CatalogSpell::default()
            },
        );
        kwd.shots.as_mut().unwrap().insert(
            3,
            Shot {
                shot_id: 3,
                collide_type: ShotCollideType::DeadBodies.value(),
                ..Shot::default()
            },
        );
        world.creatures[caster.0].spellbook.push(CreatureSpellSlot {
            spell_id: CORPSE_SPELL,
            recharge_until: f64::NEG_INFINITY,
        });
        let def = kwd.creatures.as_ref().unwrap().get(&1).unwrap().clone();
        let mut rng = JavaRandom::new(0);
        world.begin_gold_lookup_tick();

        // Живой «труп» на месте ещё не труп.
        assert!(!world.creature_cast_corpse_spell(&kwd, caster, &def, 10.0, &mut rng));

        // Труп дальше дальности заклинания (6 > 5).
        world.creatures[corpse.0].condition = CreatureCondition::Dead;
        world.creatures[corpse.0].health = None;
        world.creatures[corpse.0].dead_body_since = Some(0.0);
        world.creatures[corpse.0].pose.position = [7.0, 1.0];
        assert!(!world.creature_cast_corpse_spell(&kwd, caster, &def, 10.0, &mut rng));
        assert_eq!(world.creatures[caster.0].cast_pending, None);

        // Труп в дальности: каст с целью-трупом и перезарядкой слота.
        world.creatures[corpse.0].pose.position = [3.0, 1.0];
        assert!(world.creature_cast_corpse_spell(&kwd, caster, &def, 10.0, &mut rng));
        assert_eq!(world.creatures[caster.0].ai_state, Some(AiState::CastSpell));
        assert_eq!(world.creatures[caster.0].cast_pending, Some((CORPSE_SPELL, CreatureCastTarget::Creature(corpse))));
        let slot = world.creatures[caster.0]
            .spellbook()
            .iter()
            .find(|slot| slot.spell_id == CORPSE_SPELL)
            .expect("corpse spell");
        assert_eq!(slot.recharge_until, 10.0 + 8.0 / ATTACK_WORK_MODIFIER);
    }
}
