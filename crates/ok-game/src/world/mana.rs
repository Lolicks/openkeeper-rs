//! Мана хранителей: `ManaCalculatorLogic`, компонент `Mana` и
//! `PlayerManaControl` (OpenKeeper, GPL-3.0-or-later).
//!
//! Раз в секунду игрового времени система пересчитывает приход и расход
//! маны по сущностям с `Mana` + `Owner` и передаёт суммы в
//! `PlayerManaControl.updateMana`. Источники, как в оригинале:
//!
//! - каждый тайл карты (`MapTileController`): `Terrain.mana_gain`, у моста
//!   уровня — `BRIDGE_MANA_GAIN` (Rust уже хранит это в `TileState.mana_gain`);
//! - объект Сердца Подземелья (`ObjectsController`):
//!   `DUNGEON_HEART_MANA_GENERATION_INCREASE_PER_SECOND`;
//! - ловушка уровня (`TrapsController`): `Mana(-trap.getManaUsage())`, если
//!   она не blueprint (`number_of_shots != 0`) и `mana_usage > 0`;
//! - знамя Призыва к оружию после `upkeepTime`: `Mana(-upkeep)`;
//! - бес (`CreaturesController`): `MANA_GENERATION_IMP = -7`; загруженный
//!   `Thing.DeadBody` даёт его до `DEAD_BODY_DIES_AFTER_SECONDS`;
//! - вселённое существо (`CreatureController.startPossession`):
//!   `Mana(-possessionManaCost)`, возвращается в `endPossession`;
//! - вызванный Жнец (`SummonedReaperSystem.payUpkeep`): `Mana(-manaDrain)`
//!   после бесплатных 50 секунд, снимается при уходе.
//!
//! `ManaCalculatorLogic.tick` прибавляет `tpf` к `float`-счётчику и делает
//! не больше одного обновления за такт (`if`, не `while`). Снимок источников
//! сравнивается со снимком прошлой секунды в порядке `EntitySet`:
//! добавленные, удалённые, изменившиеся. Поэтому изменения, отменённые до
//! границы секунды, не видны — как и в Java, где `applyChanges` вызывается
//! только на границе.
//!
//! Не перенесено: бонус `DUNGEON_HEART_MAX_MANA_INCREASE`, удаление ловушек
//! (см. `traps.rs`), а также удаление трупов `DeathSystem` (сущности существ
//! в Rust не исчезают). Расход маны вселённого существа и вызванного Жнеца
//! меняет `Mana.manaGeneration` через `start_possession_mana`/
//! `start_reaper_mana`; сами PossessedSystem и SummonedReaperSystem ещё не
//! перенесены, поэтому вызывать эти методы будет их будущий порт.
//! Поэтому загруженный мёртвый бес перестаёт быть источником после распада,
//! но сама сущность остаётся в мире.
//! Порядок обновления контроллеров в Java — обход `HashMap`, здесь —
//! возрастание id; на значения это не влияет, но меняет порядок слушателей.

use std::collections::{BTreeMap, BTreeSet};

use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::catalog2::{keeper_spell_flag, KeeperSpell, KeeperSpellTargetRule};
use ok_assets::kwd::terrain::{terrain_flag, Terrain};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::pay::misc_value;
use super::{CreatureCondition, World, WorldCreatureId, WorldObjectId};
use crate::keeper::KEEPER1_ID;
use crate::map_data::BRIDGE_MANA_GAIN;
use crate::player_mana::PlayerManaControl;

/// `CreaturesController.MANA_GENERATION_IMP`: бес тратит 7 маны в секунду.
pub(super) const MANA_GENERATION_IMP: i32 = -7;

/// `Mana` тайла при загрузке: у моста уровня `BRIDGE_MANA_GAIN` заменяет
/// `Terrain.mana_gain` (`MapData.createMapTile`).
pub(super) fn tile_mana_gain(kwd: &KwdFile, terrain: &Terrain) -> i32 {
    if terrain.has_flag(terrain_flag::ROOM)
        && kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&terrain.terrain_id))
            .is_some_and(|room| !room.has_flag(room_flag::PLACEABLE_ON_LAND))
    {
        BRIDGE_MANA_GAIN
    } else {
        i32::from(terrain.mana_gain)
    }
}

/// `KeeperSpellCost.getManaCost(int baseCost, boolean createsWorker, ...)`.
///
/// Create Imp дорожает с каждым бесом сверх бесплатных: каждый бес за
/// пределами `free_imps` прибавляет базовую цену ещё раз. При
/// `imp_count <= free_imps` множитель равен 1 (E13).
pub fn keeper_spell_mana_cost(
    base_cost: i32,
    creates_worker: bool,
    imp_count: i32,
    free_imps: i32,
) -> i32 {
    if !creates_worker {
        return base_cost;
    }
    // Java `Math.max(0, impCount - freeImps) + 1` в int-арифметике.
    base_cost.wrapping_mul(imp_count.wrapping_sub(free_imps).max(0).wrapping_add(1))
}

/// `KeeperSpellCost.getManaCost(KeeperSpell, int impCount, int freeImps)`.
pub fn keeper_spell_cost(spell: &KeeperSpell, imp_count: i32, free_imps: i32) -> i32 {
    keeper_spell_mana_cost(
        spell.mana_cost,
        spell.flags & keeper_spell_flag::CREATE_WORKER != 0,
        imp_count,
        free_imps,
    )
}

/// Идентификатор сущности с компонентами `Mana` + `Owner`.
///
/// Java использует `EntityId`; Rust хранит тайлы, объекты и существ в разных
/// коллекциях, поэтому вид сущности закодирован в старших битах.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ManaSourceId(u64);

impl ManaSourceId {
    fn tile(index: usize) -> Self {
        Self(index as u64)
    }

    fn object(id: WorldObjectId) -> Self {
        Self((1u64 << 32) | id.0 as u64)
    }

    fn creature(index: usize) -> Self {
        Self((2u64 << 32) | index as u64)
    }

    fn trap(index: usize) -> Self {
        Self((3u64 << 32) | index as u64)
    }

    fn banner(index: usize) -> Self {
        Self((4u64 << 32) | index as u64)
    }

    #[cfg(test)]
    fn synthetic(id: u32) -> Self {
        Self(u64::from(id))
    }
}

/// `Mana.manaGeneration` + `Owner.ownerId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ManaSource {
    owner: u8,
    generation: i32,
}

/// Порт `ManaCalculatorLogic` без ECS: накопление, снимок источников и
/// суммы прихода/расхода по хранителям.
#[derive(Default)]
struct ManaCalculator {
    /// `tick` — `float` в Java.
    tick: f32,
    sources: BTreeMap<ManaSourceId, ManaSource>,
    /// `manaGains`: только игроки с контроллером маны.
    gains: BTreeMap<u8, i32>,
    losses: BTreeMap<u8, i32>,
    players: BTreeSet<u8>,
}

impl ManaCalculator {
    /// Конструктор `ManaCalculatorLogic` + `processAddedEntities` текущего
    /// набора сущностей.
    fn new(players: BTreeSet<u8>, initial: BTreeMap<ManaSourceId, ManaSource>) -> Self {
        let mut calculator = Self {
            players,
            ..Self::default()
        };
        for source in initial.values() {
            calculator.add_generation(source.owner, source.generation);
        }
        calculator.sources = initial;
        calculator
    }

    /// `processTick`: не больше одного обновления за такт.
    fn advance_tick(&mut self, tpf: f32) -> bool {
        self.tick += tpf;
        if self.tick >= 1.0 {
            self.tick -= 1.0;
            true
        } else {
            false
        }
    }

    /// `updateManaSources`: `EntitySet.applyChanges` — добавленные, удалённые,
    /// затем изменившиеся.
    fn update_sources(&mut self, current: BTreeMap<ManaSourceId, ManaSource>) {
        let previous = std::mem::take(&mut self.sources);
        for (&id, source) in &current {
            if !previous.contains_key(&id) {
                self.add_generation(source.owner, source.generation);
            }
        }
        for (&id, source) in &previous {
            if !current.contains_key(&id) {
                self.remove_generation(source.owner, source.generation);
            }
        }
        for (&id, source) in &current {
            let Some(old) = previous.get(&id) else {
                continue;
            };
            if old != source {
                // Java сначала прибавляет новое, затем вычитает старое.
                self.add_generation(source.owner, source.generation);
                self.remove_generation(old.owner, old.generation);
            }
        }
        self.sources = current;
    }

    /// `addManaGenerationToPlayer`.
    fn add_generation(&mut self, player: u8, generation: i32) {
        self.change_generation(player, generation, true);
    }

    /// `removeManaGenerationFromPlayer`.
    fn remove_generation(&mut self, player: u8, generation: i32) {
        self.change_generation(player, generation, false);
    }

    fn change_generation(&mut self, player: u8, generation: i32, add: bool) {
        if generation == 0 || !self.players.contains(&player) {
            return;
        }
        let (map, value) = if generation < 0 {
            (&mut self.losses, generation.wrapping_neg())
        } else {
            (&mut self.gains, generation)
        };
        let entry = map.entry(player).or_default();
        *entry = if add {
            entry.wrapping_add(value)
        } else {
            entry.wrapping_sub(value)
        };
    }

    fn gain(&self, player: u8) -> i32 {
        self.gains.get(&player).copied().unwrap_or(0)
    }

    fn loose(&self, player: u8) -> i32 {
        self.losses.get(&player).copied().unwrap_or(0)
    }
}

/// Контроллеры маны игроков и калькулятор `ManaCalculatorLogic`.
#[derive(Default)]
pub(super) struct WorldMana {
    controls: BTreeMap<u8, PlayerManaControl>,
    calculator: ManaCalculator,
    /// `KeeperSpellCast`: время последнего сотворения заклинания. Java хранит
    /// его отдельной ECS-сущностью; здесь запись живёт в контроллере маны.
    spell_casts: BTreeMap<(u8, i16), f64>,
    /// `Possessed.manaDrain` вселённых существ: сколько вернуть при выходе.
    possession_drains: BTreeMap<usize, i32>,
    /// `SummonedReaper.manaDrain`, когда Жнец уже платит содержание.
    reaper_drains: BTreeMap<usize, i32>,
}

impl WorldMana {
    fn new(
        controls: BTreeMap<u8, PlayerManaControl>,
        initial: BTreeMap<ManaSourceId, ManaSource>,
    ) -> Self {
        let players = controls.keys().copied().collect();
        Self {
            controls,
            calculator: ManaCalculator::new(players, initial),
            ..Self::default()
        }
    }

    /// `KeeperSpellCastValidator.findLastCast`: время последнего сотворения
    /// или `None`, если заклинание ещё не творили.
    pub(super) fn spell_cast_time(&self, player_id: u8, spell_id: i16) -> Option<f64> {
        self.spell_casts.get(&(player_id, spell_id)).copied()
    }

    /// `entityData.setComponent(lastCast, new KeeperSpellCast(...))`.
    pub(super) fn record_spell_cast(&mut self, player_id: u8, spell_id: i16, game_time: f64) {
        self.spell_casts.insert((player_id, spell_id), game_time);
    }

    /// `CreatureController.startPossession`: `Mana(manaGeneration - manaDrain)`.
    fn add_possession_drain(&mut self, creature_id: usize, mana_drain: i32) -> bool {
        if self.possession_drains.contains_key(&creature_id) {
            return false;
        }
        self.possession_drains.insert(creature_id, mana_drain);
        true
    }

    /// `CreatureController.endPossession`: вернуть `possessed.manaDrain`.
    fn remove_possession_drain(&mut self, creature_id: usize) -> Option<i32> {
        self.possession_drains.remove(&creature_id)
    }

    /// `SummonedReaperSystem.payUpkeep`: первый платный такт.
    fn add_reaper_drain(&mut self, creature_id: usize, mana_drain: i32) -> bool {
        if self.reaper_drains.contains_key(&creature_id) {
            return false;
        }
        self.reaper_drains.insert(creature_id, mana_drain);
        true
    }

    /// `SummonedReaperSystem.leave`: снять содержание Жнеца.
    fn remove_reaper_drain(&mut self, creature_id: usize) -> Option<i32> {
        self.reaper_drains.remove(&creature_id)
    }


}

impl World {
    /// `PlayerController` + `TreasuryController.construct`: контроллеры маны
    /// создаются только хранителям (не доброму и не нейтральному игроку).
    pub(super) fn init_mana(&mut self, kwd: &KwdFile) {
        // В настоящем уровне переменная есть; синтетические KWD без неё
        // оставляют мир без контроллеров маны, как и до порта.
        if !kwd
            .vars
            .variables
            .contains_key(&MiscType::MaximumManaThreshold.value())
        {
            return;
        }
        let players: Vec<u8> = self
            .players
            .iter()
            .copied()
            .filter(|&player| i16::from(player) >= KEEPER1_ID)
            .collect();
        let mut controls = BTreeMap::new();
        for player in players {
            if let Some(keeper) = self.research.keeper_mut(player) {
                controls.insert(player, PlayerManaControl::new(keeper, &kwd.vars.variables));
            }
        }
        let initial = self.mana_sources(kwd);
        self.mana = WorldMana::new(controls, initial);
    }

    /// Снимок сущностей с `Mana` + `Owner` на границе секунды.
    fn mana_sources(&self, kwd: &KwdFile) -> BTreeMap<ManaSourceId, ManaSource> {
        let mut sources = BTreeMap::new();
        for tile in &self.tiles {
            // Zero generation can neither add to nor subtract from a keeper's
            // totals. Changes to/from zero appear as an addition/removal.
            if tile.mana_gain == 0 {
                continue;
            }
            sources.insert(
                ManaSourceId::tile(tile.index),
                ManaSource {
                    owner: tile.owner_id,
                    generation: i32::from(tile.mana_gain),
                },
            );
        }

        // `ObjectsController.loadObject`: `Mana` есть только у Сердца.
        let heart_generation =
            misc_value(kwd, MiscType::DungeonHeartManaGenerationIncreasePerSecond) as i32;
        for (id, object) in self.objects() {
            if object.object_id == super::OBJECT_HEART_ID {
                sources.insert(
                    ManaSourceId::object(id),
                    ManaSource {
                        owner: object.owner_id,
                        generation: heart_generation,
                    },
                );
            }
        }

        // `TrapsController.loadTrap`/`setArmed`: `Mana` есть только у
        // взведённой ловушки с расходом.
        for (index, trap) in self.traps.iter().enumerate() {
            if !trap.removed && trap.mana_generation != 0 {
                sources.insert(
                    ManaSourceId::trap(index),
                    ManaSource {
                        owner: trap.owner_id,
                        generation: trap.mana_generation,
                    },
                );
            }
        }

        // `CreatureComponent` + `Mana`: у беса отрицательный источник,
        // у вселённого/вызванного существа — цена содержания. Загруженный
        // `DeadBody` несёт `Mana` до распада в `DeathSystem`; убитое
        // существо теряет компонент сразу (`HealthSystem.processDeath`).
        let dead_body_decay =
            f64::from(misc_value(kwd, MiscType::DeadBodyDiesAfterSeconds) as i32);
        for (id, creature) in self.creatures() {
            if creature.mana_generation == 0 {
                continue;
            }
            let loaded_corpse = creature
                .dead_body_since
                .is_some_and(|since| self.game_time - since < dead_body_decay);
            if creature.condition != CreatureCondition::Dead || loaded_corpse {
                sources.insert(
                    ManaSourceId::creature(id.0),
                    ManaSource {
                        owner: creature.owner_id,
                        generation: creature.mana_generation,
                    },
                );
            }
        }

        // `CallToArmsSystem`: `Mana(-upkeep)` появляется только после
        // `upkeepTime` и исчезает при снятии знамени.
        for (index, banner) in self.banners.iter().enumerate() {
            let Some(banner) = banner else { continue };
            if banner.mana_generation != 0 {
                sources.insert(
                    ManaSourceId::banner(index),
                    ManaSource {
                        owner: banner.owner_id,
                        generation: banner.mana_generation,
                    },
                );
            }
        }

        sources
    }

    /// `ManaCalculatorLogic.processTick` в порядке `GameLoopManager`: после
    /// `ChickenSpawnSystem`, до `PossessedSystem`/`CreatureAiSystem`.
    /// `PlayerManaControl.addMana`: списание/начисление по правилам
    /// хранителя. Без контроллера (синтетический KWD) остаётся прямое
    /// изменение, чтобы не терять ману при отсутствии переменных уровня.
    pub fn add_keeper_mana(&mut self, player_id: u8, value: i32) {
        let World { mana, research, .. } = self;
        if let Some(control) = mana.controls.get(&player_id) {
            if let Some(keeper) = research.keeper_mut(player_id) {
                control.add_mana(keeper, value);
                return;
            }
        }
        if let Some(keeper) = research.keeper_mut(player_id) {
            keeper.set_mana(keeper.mana().wrapping_add(value).max(0));
        }
    }

    /// `PlayerCreatureControl.getImpCount`: сколько у игрока живых бесов.
    /// `PlayerCreatureSystem` ведёт множество `CreatureComponent + Health +
    /// Owner`, поэтому трупы без `Health` (до распада) и удалённые
    /// (`removed`) сущности не считаются — как в `keeper_imp_count`.
    pub fn imp_count(&self, kwd: &KwdFile, player_id: u8) -> i32 {
        self.keeper_imp_count(kwd, player_id)
    }

    /// `GameWorldController.castKeeperSpell`: цена заклинания с множителем
    /// Create Imp по числу бесов и `MINIMUM_IMP_THRESHOLD` (E13).
    pub fn keeper_spell_cost(&self, kwd: &KwdFile, player_id: u8, spell: &KeeperSpell) -> i32 {
        let free_imps = misc_value(kwd, MiscType::MinimumImpThreshold) as i32;
        keeper_spell_cost(spell, self.imp_count(kwd, player_id), free_imps)
    }

    /// `CreatureController.startPossession` / `CreatureComponent
    /// .posessionManaCost`: цена вселения в секунду с поправкой на улучшенное
    /// заклинание `UPGRADED_POSSESSION_COST_PERCENTAGE`.
    pub fn possession_mana_drain(&self, kwd: &KwdFile, id: WorldCreatureId) -> i32 {
        let Some(creature) = self.creatures.get(id.0) else {
            return 0;
        };
        let mut mana_drain = creature.possession_mana_cost;
        let upgraded = self.keeper(creature.owner_id).is_some_and(|keeper| {
            keeper.available_spells().iter().any(|known| {
                known.is_upgraded()
                    && kwd
                        .keeper_spells
                        .as_ref()
                        .and_then(|spells| spells.get(&(known.id() as u8)))
                        .and_then(|spell| spell.parsed_target_rule())
                        == Some(KeeperSpellTargetRule::Posession)
            })
        });
        if upgraded {
            let percentage =
                misc_value(kwd, MiscType::UpgradedPossessionCostPercentage) as i32;
            mana_drain = mana_drain.wrapping_mul(percentage) / 100;
        }
        mana_drain
    }

    /// `CreatureController.startPossession`: `Mana(manaGeneration - manaDrain)`.
    /// Java возбуждает `Possessed`, поэтому повторный вызов игнорируется.
    pub fn start_possession_mana(&mut self, id: WorldCreatureId, mana_drain: i32) -> bool {
        if !self.mana.add_possession_drain(id.0, mana_drain) {
            return false;
        }
        let creature = &mut self.creatures[id.0];
        creature.mana_generation = creature.mana_generation.wrapping_sub(mana_drain);
        true
    }

    /// `CreatureController.endPossession`: вернуть `possessed.manaDrain`.
    pub fn end_possession_mana(&mut self, id: WorldCreatureId) -> bool {
        let Some(mana_drain) = self.mana.remove_possession_drain(id.0) else {
            return false;
        };
        let creature = &mut self.creatures[id.0];
        creature.mana_generation = creature.mana_generation.wrapping_add(mana_drain);
        true
    }

    /// `Possessed.manaDrain` вселённого существа из `start_possession_mana`;
    /// `None` — вселения через заклинание не было. Для проверки маны в
    /// `PossessedSystem` (`world/possessed.rs`).
    pub(super) fn possession_drain(&self, id: WorldCreatureId) -> Option<i32> {
        self.mana.possession_drains.get(&id.0).copied()
    }

    /// `PossessedSystem.processTick`: контроллера маны у владельца нет или
    /// `PlayerManaControl.hasEnoughMana(manaDrain)` ложно — вселение
    /// прекращается. Без хранителя контроллера быть не может.
    pub(super) fn has_enough_possession_mana(&self, player_id: u8, mana_drain: i32) -> bool {
        let Some(control) = self.mana.controls.get(&player_id) else {
            return false;
        };
        let Some(keeper) = self.keeper(player_id) else {
            return false;
        };
        control.has_enough_mana(keeper, mana_drain)
    }

    /// `SummonedReaperSystem.payUpkeep`: `addManaGeneration(-manaDrain)` при
    /// первом платном такте.
    pub fn start_reaper_mana(&mut self, id: WorldCreatureId, mana_drain: i32) -> bool {
        if !self.mana.add_reaper_drain(id.0, mana_drain) {
            return false;
        }
        let creature = &mut self.creatures[id.0];
        creature.mana_generation = creature.mana_generation.wrapping_sub(mana_drain);
        true
    }

    /// `SummonedReaperSystem.leave`: `addManaGeneration(manaDrain)`.
    pub fn end_reaper_mana(&mut self, id: WorldCreatureId) -> bool {
        let Some(mana_drain) = self.mana.remove_reaper_drain(id.0) else {
            return false;
        };
        let creature = &mut self.creatures[id.0];
        creature.mana_generation = creature.mana_generation.wrapping_add(mana_drain);
        true
    }

    // Java only samples the current sources at a one-second boundary.
    // Build the map lazily: the ordinary logic tick must not traverse the level.
    fn due_mana_sources(&mut self, kwd: &KwdFile, tpf: f32) -> Option<BTreeMap<ManaSourceId, ManaSource>> {
        if self.mana.controls.is_empty() || !self.mana.calculator.advance_tick(tpf) {
            return None;
        }
        Some(self.mana_sources(kwd))
    }

    pub(super) fn tick_mana(&mut self, kwd: &KwdFile, tpf: f32) {
        let Some(current) = self.due_mana_sources(kwd, tpf) else {
            return;
        };
        let World { mana, research, .. } = self;
        mana.calculator.update_sources(current);
        // BTreeMap preserves the original ascending controller update order.
        for (&player, control) in &mut mana.controls {
            let gain = mana.calculator.gain(player);
            let loose = mana.calculator.loose(player);
            let Some(keeper) = research.keeper_mut(player) else {
                continue;
            };
            control.update_mana(keeper, gain, loose);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keeper::Keeper;
    use ok_assets::kwd::catalog2::Trap;
    use ok_assets::kwd::things::{DeadBody, Thing, TrapThing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};

    /// Разбор `id:owner:generation,...`; `-` — пустой набор.
    fn parse_sources(spec: &str) -> BTreeMap<ManaSourceId, ManaSource> {
        let mut sources = BTreeMap::new();
        if spec == "-" {
            return sources;
        }
        for item in spec.split(',') {
            let mut parts = item.split(':');
            let id = parts.next().unwrap().parse::<u32>().unwrap();
            let owner = parts.next().unwrap().parse::<u8>().unwrap();
            let generation = parts.next().unwrap().parse::<i32>().unwrap();
            sources.insert(
                ManaSourceId::synthetic(id),
                ManaSource { owner, generation },
            );
        }
        sources
    }

    /// `id,maxMana:initialMana;...`; `-` — без хранителей.
    fn parse_players(spec: &str) -> (BTreeMap<u8, Keeper>, BTreeMap<u8, PlayerManaControl>) {
        let mut keepers = BTreeMap::new();
        let mut controls = BTreeMap::new();
        if spec == "-" {
            return (keepers, controls);
        }
        for item in spec.split(';') {
            let mut parts = item.split(',');
            let id = parts.next().unwrap().parse::<u8>().unwrap();
            let mut values = parts.next().unwrap().split(':');
            let max_mana = values.next().unwrap().parse::<i32>().unwrap();
            let initial_mana = values.next().unwrap().parse::<i32>().unwrap();
            let mut keeper = Keeper::with_ai(false, i16::from(id));
            keeper.set_max_mana(max_mana);
            keeper.set_mana(initial_mana);
            keepers.insert(id, keeper);
            controls.insert(
                id,
                PlayerManaControl::new(
                    keeper_mut(&mut keepers, id),
                    &BTreeMap::from([(
                        MiscType::MaximumManaThreshold.value(),
                        ok_assets::kwd::variables::MiscVariable::with_raw(
                            MiscType::MaximumManaThreshold.value(),
                            max_mana,
                            0,
                            0,
                        ),
                    )]),
                ),
            );
        }
        (keepers, controls)
    }

    fn keeper_mut(keepers: &mut BTreeMap<u8, Keeper>, id: u8) -> &mut Keeper {
        keepers.get_mut(&id).unwrap()
    }

    fn replay(fields: &[&str]) -> String {
        let (mut keepers, mut controls) = parse_players(fields[1]);
        let steps: Vec<(&str, &str)> = fields[2]
            .split(';')
            .map(|step| step.split_once('/').unwrap())
            .collect();
        let initial = parse_sources(steps[0].1);
        let players = controls.keys().copied().collect();
        let mut calculator = ManaCalculator::new(players, initial);

        let mut trace = Vec::new();
        for (tpf, sources) in steps {
            let tpf = tpf.parse::<f32>().unwrap();
            if calculator.advance_tick(tpf) {
                calculator.update_sources(parse_sources(sources));
                for (&player, control) in controls.iter_mut() {
                    let gain = calculator.gain(player);
                    let loose = calculator.loose(player);
                    control.update_mana(keeper_mut(&mut keepers, player), gain, loose);
                }
            }
            let state: Vec<String> = keepers
                .values()
                .map(|keeper| {
                    format!(
                        "{},{},{}",
                        keeper.mana(),
                        keeper.mana_gain(),
                        keeper.mana_loose()
                    )
                })
                .collect();
            trace.push(if state.is_empty() {
                "-".to_owned()
            } else {
                state.join(";")
            });
        }
        // Java-тест вызывает calculate/update до обновления контроллеров, что
        // уже учтено: `ManaCalculator` хранит приход/расход, а `update_mana`
        // применяет их к `Keeper` только на границе секунды.
        trace.join("/")
    }

    #[test]
    fn mana_matches_java() {
        let mut differences = Vec::new();
        let mut checked = 0;
        for line in include_str!("../../tests/fixtures/mana.trace")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
        {
            let fields: Vec<&str> = line.split('|').collect();
            let actual = replay(&fields);
            checked += 1;
            if actual != fields[3] {
                differences.push(format!("{} | {actual}", fields[0]));
            }
        }
        assert!(checked > 0, "нет сценариев маны");
        assert!(
            differences.is_empty(),
            "Mana trace mismatches (Rust)\n{}",
            differences.join("\n")
        );
    }

    #[test]
    fn bridge_tiles_use_bridge_mana_gain() {
        let mut kwd = KwdFile::default();
        let mut rooms = BTreeMap::new();
        rooms.insert(
            17,
            ok_assets::kwd::catalog::Room {
                room_id: 17,
                ..Default::default()
            },
        );
        rooms.insert(
            10,
            ok_assets::kwd::catalog::Room {
                room_id: 10,
                flags: room_flag::PLACEABLE_ON_LAND,
                ..Default::default()
            },
        );
        kwd.rooms_by_terrain_id = Some(rooms);

        let bridge = Terrain {
            terrain_id: 17,
            flags: terrain_flag::ROOM,
            mana_gain: 0,
            ..Default::default()
        };
        assert_eq!(tile_mana_gain(&kwd, &bridge), BRIDGE_MANA_GAIN);

        let room = Terrain {
            terrain_id: 10,
            flags: terrain_flag::ROOM,
            mana_gain: 6,
            ..Default::default()
        };
        assert_eq!(tile_mana_gain(&kwd, &room), 6);

        let ground = Terrain {
            mana_gain: 4,
            ..Default::default()
        };
        assert_eq!(tile_mana_gain(&kwd, &ground), 4);
    }

    fn world_fixture() -> KwdFile {        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: 1,
                    player_id: 3,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some(BTreeMap::from([(
                1,
                Terrain {
                    terrain_id: 1,
                    flags: terrain_flag::OWNABLE,
                    ..Default::default()
                },
            )])),
            creatures: Some(BTreeMap::from([(
                1,
                ok_assets::kwd::creatures::Creature {
                    creature_id: 1,
                    ..Default::default()
                },
            )])),
            imp_id: Some(1),
            things: Some(vec![
                Thing::Trap(TrapThing {
                    trap_id: 1,
                    player_id: 3,
                    number_of_shots: 1,
                    ..Default::default()
                }),
                // Blueprint: `setArmed` не вызывается, `Mana` нет.
                Thing::Trap(TrapThing {
                    trap_id: 1,
                    player_id: 3,
                    number_of_shots: 0,
                    ..Default::default()
                }),
                Thing::DeadBody(DeadBody {
                    creature_id: 1,
                    player_id: 3,
                    ..Default::default()
                }),
            ]),
            traps: Some(BTreeMap::from([(
                1,
                Trap {
                    mana_usage: 5,
                    ..Default::default()
                },
            )])),
            ..Default::default()
        };
        for (kind, value) in [
            (MiscType::MaximumManaThreshold, 100.0),
            (MiscType::DeadBodyDiesAfterSeconds, 60.0),
        ] {
            let variable_id = kind.value();
            kwd.vars.variables.insert(
                variable_id,
                ok_assets::kwd::variables::MiscVariable {
                    variable_id,
                    value,
                    ..Default::default()
                },
            );
        }
        kwd
    }

    fn heart_fixture() -> KwdFile {
        let room = ok_assets::kwd::catalog::Room {
            room_id: 5,
            terrain_id: 2,
            flags: room_flag::PLACEABLE_ON_LAND,
            ..Default::default()
        };
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 3,
                height: 3,
                tiles: (0..9)
                    .map(|_| Tile {
                        terrain_id: 2,
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(BTreeMap::from([(
                2,
                Terrain {
                    terrain_id: 2,
                    flags: terrain_flag::ROOM | terrain_flag::OWNABLE,
                    ..Default::default()
                },
            )])),
            rooms_by_terrain_id: Some(BTreeMap::from([(2, room)])),
            ..Default::default()
        };
        for (kind, value) in [
            (MiscType::MaximumManaThreshold, 100.0),
            (MiscType::DungeonHeartManaGenerationIncreasePerSecond, 10.0),
        ] {
            let variable_id = kind.value();
            kwd.vars.variables.insert(
                variable_id,
                ok_assets::kwd::variables::MiscVariable {
                    variable_id,
                    value,
                    ..Default::default()
                },
            );
        }
        kwd
    }

    #[test]
    fn mana_scans_only_when_due_and_samples_current_land() {
        let kwd = heart_fixture();
        let mut world = World::new(&kwd, &[3, 4]).unwrap();
        let mut snapshots = 0;
        for tick in 1..=128 {
            // 32 Hz is exactly representable. A change within the second is
            // deliberately superseded before the snapshot boundary.
            if tick == 7 || tick == 38 {
                world.tiles[0].mana_gain = 9;
            }
            if tick == 31 {
                world.tiles[0].mana_gain = 0;
            }
            if tick == 64 {
                world.tiles[0].owner_id = 4;
            }
            if tick == 96 {
                world.tiles[0].mana_gain = 0;
            }
            let sampled = world.due_mana_sources(&kwd, 1.0 / 32.0);
            assert_eq!(sampled.is_some(), tick % 32 == 0);
            if let Some(sources) = sampled {
                snapshots += 1;
                let key = ManaSourceId::tile(world.tiles[0].index);
                assert_eq!(sources.get(&key).copied(),
                    (tick == 64).then_some(ManaSource { owner: 4, generation: 9 }));
                world.mana.calculator.update_sources(sources);
                assert_eq!(world.mana.calculator.gain(4), if tick == 64 { 9 } else { 0 });
            }
        }
        assert_eq!(snapshots, 4);
    }

    #[test]
    fn captured_dungeon_heart_moves_mana_to_new_owner() {
        let kwd = heart_fixture();
        let mut world = World::new(&kwd, &[3, 4]).unwrap();
        let heart = world
            .objects()
            .find(|(_, object)| object.object_id == crate::world::OBJECT_HEART_ID)
            .unwrap()
            .0;
        assert_eq!(world.object(heart).unwrap().owner_id, 3);

        world.change_room_owner(&kwd, 1, 1, 4);
        assert_eq!(world.object(heart).unwrap().owner_id, 4);

        world.tick_mana(&kwd, 1.0);
        assert_eq!(world.keeper(4).unwrap().mana_gain(), 10);
        assert_eq!(world.keeper(3).unwrap().mana_gain(), 0);
    }

    #[test]
    fn world_sources_include_traps_and_loaded_dead_bodies() {
        let kwd = world_fixture();
        let mut world = World::new(&kwd, &[3]).unwrap();

        assert_eq!(world.traps().len(), 2);
        assert_eq!(world.traps()[0].mana_generation, -5);
        assert_eq!(world.traps()[1].mana_generation, 0);
        let corpse = world.creatures().next().unwrap().1;
        assert_eq!(corpse.condition, CreatureCondition::Dead);
        assert_eq!(corpse.dead_body_since, Some(0.0));

        world.tick_mana(&kwd, 1.0);
        let keeper = world.keeper(3).unwrap();
        assert_eq!((keeper.mana(), keeper.mana_gain(), keeper.mana_loose()), (0, 0, 12));

        // `DeathSystem` убирает `Mana` загруженного трупа через 60 с.
        world.game_time = 60.0;
        world.tick_mana(&kwd, 1.0);
        let keeper = world.keeper(3).unwrap();
        assert_eq!((keeper.mana(), keeper.mana_gain(), keeper.mana_loose()), (0, 0, 5));
    }

    /// E11: `CreatureController.startPossession` добавляет `Mana(-manaDrain)`,
    /// а `endPossession` возвращает поток; калькулятор видит источник.
    #[test]
    fn possessed_creature_generates_mana_loss_until_possession_ends() {
        let kwd = possession_fixture();
        let mut world = World::new(&kwd, &[3]).unwrap();
        let creature = world.creatures().next().expect("существо").0;
        world.research.keeper_mut(3).expect("хранитель").set_mana(50);

        let drain = world.possession_mana_drain(&kwd, creature);
        assert_eq!(drain, 20);
        assert!(world.start_possession_mana(creature, drain));
        // Повторное вселение не удваивает расход (Java `Possessed` уже есть).
        assert!(!world.start_possession_mana(creature, drain));

        world.tick_mana(&kwd, 1.0);
        let keeper = world.keeper(3).unwrap();
        assert_eq!((keeper.mana(), keeper.mana_loose()), (30, 20));

        assert!(world.end_possession_mana(creature));
        world.tick_mana(&kwd, 1.0);
        let keeper = world.keeper(3).unwrap();
        assert_eq!((keeper.mana(), keeper.mana_loose()), (30, 0));
        assert!(!world.end_possession_mana(creature));
    }

    /// E11: `SummonedReaperSystem.payUpkeep`/`leave` — `Mana(-manaDrain)`
    /// появляется на платном такте и снимается при уходе Жнеца.
    #[test]
    fn summoned_reaper_generates_mana_loss_while_paying() {
        let kwd = possession_fixture();
        let mut world = World::new(&kwd, &[3]).unwrap();
        let reaper = world.creatures().next().expect("существо").0;
        world.research.keeper_mut(3).expect("хранитель").set_mana(50);

        assert!(world.start_reaper_mana(reaper, 10));
        assert!(!world.start_reaper_mana(reaper, 10));
        world.tick_mana(&kwd, 1.0);
        let keeper = world.keeper(3).unwrap();
        assert_eq!((keeper.mana(), keeper.mana_loose()), (40, 10));

        assert!(world.end_reaper_mana(reaper));
        world.tick_mana(&kwd, 1.0);
        let keeper = world.keeper(3).unwrap();
        assert_eq!((keeper.mana(), keeper.mana_loose()), (40, 0));
    }

    /// E11: улучшенное вселение `UPGRADED_POSSESSION_COST_PERCENTAGE`.
    #[test]
    fn upgraded_possession_reduces_mana_drain() {
        let mut kwd = possession_fixture();
        kwd.keeper_spells = Some(BTreeMap::from([(
            1,
            ok_assets::kwd::catalog2::KeeperSpell {
                keeper_spell_id: 1,
                target_rule: 6, // `TargetRule.POSESSION`
                ..Default::default()
            },
        )]));
        let variable_id = MiscType::UpgradedPossessionCostPercentage.value();
        kwd.vars.variables.insert(
            variable_id,
            ok_assets::kwd::variables::MiscVariable {
                variable_id,
                value: 50.0,
                ..Default::default()
            },
        );
        let mut world = World::new(&kwd, &[3]).unwrap();
        let creature = world.creatures().next().expect("существо").0;
        {
            let keeper = world.research.keeper_mut(3).expect("хранитель");
            let mut spell = crate::researchable::ResearchableEntity::player_spell(1, true);
            spell.set_upgraded(true);
            assert!(keeper.add_available_researchable(spell));
        }
        assert_eq!(world.possession_mana_drain(&kwd, creature), 10);
    }

    /// E13: `KeeperSpellCost.getManaCost` — Create Imp стоит
    /// `base * (max(0, imps - free) + 1)`; прочие заклинания — базу.
    #[test]
    fn create_imp_cost_grows_with_imps_beyond_free_threshold() {
        // Числа из Java-документации: base 1500, 4 бесплатных беса.
        assert_eq!(keeper_spell_mana_cost(1500, true, 4, 4), 1500);
        assert_eq!(keeper_spell_mana_cost(1500, true, 5, 4), 3000);
        assert_eq!(keeper_spell_mana_cost(1500, true, 6, 4), 4500);
        assert_eq!(keeper_spell_mana_cost(1500, true, 3, 4), 1500);
        // Не `CREATE_WORKER` — всегда базовая цена.
        assert_eq!(keeper_spell_mana_cost(1500, false, 9, 4), 1500);

        let spell = KeeperSpell {
            mana_cost: 1500,
            flags: keeper_spell_flag::CREATE_WORKER,
            ..Default::default()
        };
        assert_eq!(keeper_spell_cost(&spell, 5, 4), 3000);
        let other = KeeperSpell {
            mana_cost: 1500,
            ..Default::default()
        };
        assert_eq!(keeper_spell_cost(&other, 9, 4), 1500);
    }

    /// E13: `GameWorldController.castKeeperSpell` берёт число бесов игрока и
    /// `MINIMUM_IMP_THRESHOLD`; удалённые бесы не считаются.
    #[test]
    fn keeper_spell_cost_counts_only_live_imps() {
        let mut kwd = possession_fixture();
        kwd.imp_id = Some(1);
        let variable_id = MiscType::MinimumImpThreshold.value();
        kwd.vars.variables.insert(
            variable_id,
            ok_assets::kwd::variables::MiscVariable {
                variable_id,
                value: 0.0,
                ..Default::default()
            },
        );
        let mut world = World::new(&kwd, &[3]).unwrap();
        let spell = KeeperSpell {
            mana_cost: 1500,
            flags: keeper_spell_flag::CREATE_WORKER,
            ..Default::default()
        };
        assert_eq!(world.imp_count(&kwd, 3), 1);
        assert_eq!(world.keeper_spell_cost(&kwd, 3, &spell), 3000);

        let imp = world.creatures().next().expect("бес").0;
        world.creatures[imp.0].removed = true;
        assert_eq!(world.imp_count(&kwd, 3), 0);
        assert_eq!(world.keeper_spell_cost(&kwd, 3, &spell), 1500);
    }

    fn possession_fixture() -> KwdFile {
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: 1,
                    player_id: 3,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some(BTreeMap::from([(
                1,
                Terrain {
                    terrain_id: 1,
                    flags: terrain_flag::OWNABLE,
                    ..Default::default()
                },
            )])),
            creatures: Some(BTreeMap::from([(
                1,
                ok_assets::kwd::creatures::Creature {
                    creature_id: 1,
                    attributes: ok_assets::kwd::creatures::CreatureAttributes {
                        possession_mana_cost: 20,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )])),
            things: Some(vec![Thing::KeeperCreature(
                ok_assets::kwd::things::KeeperCreature {
                    base: ok_assets::kwd::things::CreatureThing {
                        creature_id: 1,
                        level: 1,
                        initial_health: 100,
                        ..Default::default()
                    },
                    player_id: 3,
                    ..Default::default()
                },
            )]),
            ..Default::default()
        };
        let variable_id = MiscType::MaximumManaThreshold.value();
        kwd.vars.variables.insert(
            variable_id,
            ok_assets::kwd::variables::MiscVariable {
                variable_id,
                value: 100.0,
                ..Default::default()
            },
        );
        kwd
    }
}
