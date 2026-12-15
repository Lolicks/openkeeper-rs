//! Порты визуальных систем такта без урона:
//! `OnFireSystem` (пламя горящих существ) и `SpecialIdleEffectSystem`
//! (искры спецпредметов). Все только порождают эффекты через
//! `GameEventService.emitEffect` — в порте это очередь
//! `GeneratedEffect` в мире, рисует их `ok-render`.
//!
//! Третья система файла — `EffectGeneratorsController`: скриптованные
//! генераторы уровня из KWD-вещей `Thing.EffectGenerator`.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::KwdFile;

use super::events::GeneratedEffect;
use super::library::LibraryItem;
use super::{World, FLOOR_HEIGHT};
use crate::movement::position_tile;
use crate::navigation::JavaRandom;

/// Порт `OnFireSystem.FIRE_FLAME_EFFECT_ID` («Fire Flame Effect»).
pub(super) const FIRE_FLAME_EFFECT_ID: u16 = 88;
/// Порт `OnFireSystem.FLAMES_PER_TICK`.
const FLAMES_PER_TICK: usize = 3;
/// Порт `SpecialIdleEffectSystem.IDLE_EFFECT`.
pub(super) const SPECIAL_IDLE_EFFECT_ID: u16 = 204;

/// Состояние одного генератора эффектов уровня (порт вложенного
/// `EffectGeneratorsController.Generator` поверх `Thing.EffectGenerator`).
///
/// В Java вещь несёт не один `effect_id`, а четыре слота `effectIds`
/// (включая пустые нули): на каждой попытке равномерно выбирается слот,
/// позиция — случайная точка прямоугольника `[pos, pos + size)` с шагом
/// 1/4096 тайла. Поэтому единого поля эффекта здесь нет.
#[derive(Debug, Clone, Copy)]
pub(crate) struct EffectGeneratorState {
    /// `Thing.EffectGenerator.id` (в файле — один байт без знака; в Java
    /// `short`). Триггер `TOGGLE_EFFECT_GENERATOR` адресует генератор
    /// именно по этому сохранённому значению, без поправок.
    pub(crate) id: i32,
    /// Начало прямоугольника испускания: `[posX, FLOOR_HEIGHT, posY]`
    /// (в Java испускание всегда на высоте пола).
    pub(crate) position: [f32; 3],
    /// Размер прямоугольника в тайлах (`width`/`height` вещи).
    pub(crate) width: u16,
    pub(crate) height: u16,
    /// Четыре слота эффектов вещи, ноль — пустой слот.
    pub(crate) effect_ids: [u16; 4],
    /// `frequency` вещи: секунды между успешными испусканиями.
    pub(crate) interval: f32,
    /// Следующий срок испускания (`nextEmission` в Java, секунды игрового
    /// времени); стартует с нуля, как поле `double` без инициализатора.
    pub(crate) next_time: f64,
    /// Per-generator флаг из `setEnabled`; по умолчанию включён.
    pub(crate) enabled: bool,
}

impl World {
    /// Регистрация генераторов уровня при загрузке (порт конструктора
    /// `EffectGeneratorsController`, GameController.java:173-175):
    /// вещи `Thing.EffectGenerator` из KWD в порядке файла, первый
    /// генератор с данным `id` побеждает (`putIfAbsent`), дубли молча
    /// пропускаются. Вызывается из `World::new` после загрузки существ.
    pub(super) fn load_effect_generators(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else {
            return;
        };
        for thing in things {
            let ok_assets::kwd::things::Thing::EffectGenerator(generator) = thing else {
                continue;
            };
            let id = i32::from(generator.id);
            if self.effect_generators.iter().any(|state| state.id == id) {
                continue;
            }
            self.effect_generators.push(EffectGeneratorState {
                id,
                position: [generator.pos_x as f32, FLOOR_HEIGHT, generator.pos_y as f32],
                width: generator.width,
                height: generator.height,
                effect_ids: generator.effect_ids,
                interval: f32::from(generator.frequency),
                next_time: 0.0,
                enabled: true,
            });
        }
    }

    /// Порт `EffectGeneratorsController.setEnabled` (через
    /// `GameController.setEffectGeneratorEnabled`): переключает генератор
    /// по сохранённому `id` напрямую, отсутствующий `id` игнорируется,
    /// срок следующего испускания не сдвигается. Из ветки
    /// `TOGGLE_EFFECT_GENERATOR` в `triggers_logic.rs` вызывается именно
    /// этот метод (видимость `pub(crate)`: `triggers_logic` — модуль
    /// корня крейта через `#[path]`, `pub(super)` туда не достаёт).
    pub(crate) fn set_effect_generator_enabled(&mut self, id: i32, enabled: bool) {
        if let Some(generator) = self
            .effect_generators
            .iter_mut()
            .find(|generator| generator.id == id)
        {
            generator.enabled = enabled;
        }
    }

    /// Текущий per-generator флаг по сохранённому `id` (`None` — генератора
    /// с таким `id` нет); чтение для триггерных тестов и диагностики.
    #[cfg(test)]
    pub(crate) fn effect_generator_enabled(&self, id: i32) -> Option<bool> {
        self.effect_generators
            .iter()
            .find(|generator| generator.id == id)
            .map(|generator| generator.enabled)
    }

    /// Порт `EffectGeneratorsController.processTick`.
    ///
    /// Случайность — `fast_math` мира (в Java отдельный
    /// `RandomGenerator.getDefault()` контроллера): порядок бросков
    /// сохранён — слот эффекта, смещения по прямоугольнику, `yaw`.
    /// Пустой слот и отсутствующий/сплошной тайл срок не двигают: попытка
    /// повторяется следующим тактом. После успешного испускания срок —
    /// `now + frequency` (не `+= frequency`), поэтому задержанный такт
    /// даёт не более одного эффекта на генератор.
    ///
    /// Дополнительно к Java: общий `effect_generators_enabled` мира
    /// работает мастер-выключателем и гасит все генераторы сразу.
    pub(super) fn tick_effect_generators(&mut self, kwd: &KwdFile) {
        if !self.effect_generators_enabled {
            return;
        }
        let now = self.game_time;
        let mut emissions = Vec::new();
        for index in 0..self.effect_generators.len() {
            // Снимок копируемых полей: броски идут через `self.fast_math`,
            // а срок правится в реестре после успешной попытки.
            let generator = self.effect_generators[index];
            if !generator.enabled || now <= generator.next_time {
                continue;
            }
            // `slot < getEffectIds().size() ? get(slot) : 0`: в порте
            // `effect_ids` всегда длины 4 (KWD даёт ровно четыре), поэтому
            // слот 0..3 всегда валиден.
            let effect_id = generator.effect_ids[self.fast_math.next_int(4) as usize];
            if effect_id == 0 {
                continue;
            }
            let offset = |tiles: u16, rng: &mut JavaRandom| {
                if tiles == 0 {
                    0.0
                } else {
                    // Native placement uses 1/4096-tile steps.
                    rng.next_int(u32::from(tiles) * 4096) as f32 / 4096.0
                }
            };
            let x = generator.position[0] + offset(generator.width, &mut self.fast_math);
            let z = generator.position[2] + offset(generator.height, &mut self.fast_math);
            let Some((tile_x, tile_y)) = position_tile([x, z]) else {
                continue;
            };
            if self.tile(tile_x, tile_y).is_none() || self.is_solid(kwd, tile_x, tile_y) {
                continue;
            }
            let yaw = self.fast_math.next_int(2048) as f32 * std::f32::consts::TAU / 2048.0;
            emissions.push(GeneratedEffect {
                effect_id,
                position: [x, FLOOR_HEIGHT, z],
                yaw,
            });
            self.effect_generators[index].next_time = now + f64::from(generator.interval);
        }
        for emission in emissions {
            self.emit_generated_effect(emission.effect_id, emission.position, emission.yaw);
        }
    }

    /// Порт `OnFireSystem.processTick`/`burn`; сам огонь урона не наносит.
    ///
    /// Истечение `OnFire.endTime` уже снимает `HealthSystem`
    /// (`tick_effect_expiry_and_poison` в `health.rs`), здесь только
    /// порождаются эффекты, пока `on_fire > game_time`: три эффекта 88 за
    /// такт в случайных точках тела существа — `x/z ± width/2` (ширина из
    /// атрибутов существа каталога, у отсутствующего определения 0 как в
    /// Java), `y + rand * height` (`CreatureComponent.height`).
    pub(super) fn tick_on_fire(&mut self, kwd: &KwdFile, rng: &mut JavaRandom) {
        // Такт генераторов эффектов едет вместе с `tick_on_fire` (слот
        // OnFireSystem); в Java у `EffectGeneratorsController` свой
        // `processTick` раньше PositionSystem, порядок эффектов тот же.
        self.tick_effect_generators(kwd);
        let time = self.game_time;
        // Сначала собираем в локальный список: `emit_generated_effect`
        // берёт `&mut self` целиком и с итерацией по `self.creatures`
        // не сочетается.
        let mut flames = Vec::new();
        for creature in &self.creatures {
            if creature.removed {
                continue;
            }
            let Some(end_time) = creature.on_fire else {
                continue;
            };
            if end_time <= time {
                continue;
            }
            let width = kwd
                .creatures
                .as_ref()
                .and_then(|definitions| definitions.get(&creature.creature_id))
                .map_or(0.0, |definition| definition.attributes.width);
            let position = creature.position();
            for _ in 0..FLAMES_PER_TICK {
                flames.push(GeneratedEffect {
                    effect_id: FIRE_FLAME_EFFECT_ID,
                    position: [
                        position[0] + (rng.next_float() - 0.5) * width,
                        position[1] + rng.next_float() * creature.height,
                        position[2] + (rng.next_float() - 0.5) * width,
                    ],
                    yaw: 0.0,
                });
            }
        }
        for flame in flames {
            self.emit_generated_effect(flame.effect_id, flame.position, flame.yaw);
        }
    }

    /// Порт `SpecialIdleEffectSystem.processTick`.
    ///
    /// В Java такт системы дедуплицируется по `round(gameTime * tps)`;
    /// здесь вызывается ровно раз за такт логики из `tick_keeper_ai`, а
    /// номер такта — `logic_tick`, поэтому дедупликация та же по сути.
    /// Эффект 204 идёт, когда `(logic_tick + entityId) & 15 == 0` у
    /// объекта спецпредмета (`LibraryItem::Special`, порт состояния
    /// `SPECIAL`; видимых объектов без `ObjectViewState` в мире нет, а
    /// предмет в руке хранителя из `objects` уже снят) и его тайл — не
    /// лава (`IMapInformation.isLava`).
    pub(super) fn tick_special_idle(&mut self, kwd: &KwdFile) {
        let tick = self.logic_tick;
        let mut sparkles = Vec::new();
        for (id, object) in self.objects() {
            if object.library_item != Some(LibraryItem::Special) {
                continue;
            }
            if (tick.wrapping_add(id.0 as u64) & 15) != 0 {
                continue;
            }
            let on_lava = position_tile([object.position[0], object.position[2]])
                .is_some_and(|(x, y)| self.is_lava(kwd, x, y));
            if on_lava {
                continue;
            }
            sparkles.push(GeneratedEffect {
                effect_id: SPECIAL_IDLE_EFFECT_ID,
                position: object.position,
                yaw: 0.0,
            });
        }
        for sparkle in sparkles {
            self.emit_generated_effect(sparkle.effect_id, sparkle.position, sparkle.yaw);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::things::{EffectGenerator as EffectGeneratorThing, Thing};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::world::{
        WorldObject, WorldObjectId, FLOOR_HEIGHT,
    };

    const PLAYER: u8 = 3;
    /// Ширина существа из каталога в фикстуре (`attributes.width`).
    const CREATURE_WIDTH: f32 = 0.8;

    fn terrain(id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id: id,
            flags,
            ..Default::default()
        }
    }

    fn effects_world(width: u16, tile_terrains: Vec<u8>) -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: u32::from(width),
                height: 1,
                tiles: tile_terrains
                    .into_iter()
                    .map(|terrain_id| Tile {
                        terrain_id,
                        player_id: PLAYER,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(BTreeMap::from([
                (1, terrain(1, terrain_flag::OWNABLE)),
                (4, terrain(4, terrain_flag::LAVA)),
            ])),
            creatures: Some(BTreeMap::from([(
                1,
                Creature {
                    creature_id: 1,
                    attributes: CreatureAttributes {
                        width: CREATURE_WIDTH,
                        height: 1.0,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            )])),
            ..Default::default()
        };
        let world = World::new(&kwd, &[PLAYER]).unwrap();
        (kwd, world)
    }

    fn push_special(world: &mut World, x: u16, y: u16) -> WorldObjectId {
        world.push_object(WorldObject {
            object_id: 97,
            owner_id: PLAYER,
            position: [f32::from(x), FLOOR_HEIGHT, f32::from(y)],
            rotation: 0.0,
            additional_mesh: None,
            library_item: Some(LibraryItem::Special),
            loose_gold: None,
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        })
    }

    /// Горящее существо: три пламени 88 за такт внутри тела, после
    /// истечения `on_fire` — ничего.
    #[test]
    fn burning_creature_emits_three_flames_within_its_bounds() {
        let (kwd, mut world) = effects_world(5, vec![1; 5]);
        let creature = world.push_test_creature([2.0, 0.0], PLAYER, false, false);
        world.creatures[creature.0].on_fire = Some(10.0);
        world.game_time = 1.0;
        // Высота из `push_test_creature` — 1.0, позиция на полу.
        let height = world.creature(creature).unwrap().height;

        let mut rng = JavaRandom::new(42);
        world.tick_on_fire(&kwd, &mut rng);
        let effects = world.take_generated_effects();

        assert_eq!(effects.len(), 3);
        for effect in &effects {
            assert_eq!(effect.effect_id, FIRE_FLAME_EFFECT_ID);
            assert_eq!(effect.yaw, 0.0);
            assert!(
                (2.0 - CREATURE_WIDTH / 2.0..=2.0 + CREATURE_WIDTH / 2.0)
                    .contains(&effect.position[0]),
                "пламя x={} вне ±width/2",
                effect.position[0]
            );
            assert!(
                (0.0 - CREATURE_WIDTH / 2.0..=0.0 + CREATURE_WIDTH / 2.0)
                    .contains(&effect.position[2]),
                "пламя z={} вне ±width/2",
                effect.position[2]
            );
            assert!(
                (FLOOR_HEIGHT..=FLOOR_HEIGHT + height).contains(&effect.position[1]),
                "пламя y={} вне высоты тела",
                effect.position[1]
            );
        }
        assert!(world.take_generated_effects().is_empty(), "очередь отдана");

        // Истёкшее и отсутствующее горение пламени не даёт:
        // `endTime == gameTime` в Java уже не горит (`<=`).
        world.game_time = 10.0;
        world.tick_on_fire(&kwd, &mut rng);
        assert!(world.take_generated_effects().is_empty());

        world.creatures[creature.0].on_fire = None;
        world.game_time = 1.0;
        world.tick_on_fire(&kwd, &mut rng);
        assert!(world.take_generated_effects().is_empty());
    }

    /// Слоты OnFireSystem и SpecialIdleEffectSystem: такт эффектов
    /// отрабатывает без компьютерных хранителей (вызывается безусловно).
    #[test]
    fn fire_and_special_effects_tick_on_their_slots() {
        let (kwd, mut world) = effects_world(3, vec![1, 1, 4]);
        let creature = world.push_test_creature([0.0, 0.0], PLAYER, false, false);
        world.creatures[creature.0].on_fire = Some(10.0);
        world.game_time = 1.0;
        // Объект создан после существа, его индекс в `objects` — 0;
        // при `logic_tick == 0` выполняется `(0 + 0) & 15 == 0`.
        let special = push_special(&mut world, 1, 0);
        assert_eq!(special.0, 0);
        world.logic_tick = 0;

        let mut rng = JavaRandom::new(7);
        world.tick_on_fire(&kwd, &mut rng);
        world.tick_special_idle(&kwd);
        let effects = world.take_generated_effects();

        assert_eq!(
            effects
                .iter()
                .filter(|effect| effect.effect_id == FIRE_FLAME_EFFECT_ID)
                .count(),
            3
        );
        assert_eq!(
            effects
                .iter()
                .filter(|effect| effect.effect_id == SPECIAL_IDLE_EFFECT_ID)
                .count(),
            1
        );
    }

    fn generator_thing(
        id: u8,
        frequency: u8,
        pos_x: i32,
        pos_y: i32,
        width: u16,
        height: u16,
        effect_ids: [u16; 4],
    ) -> Thing {
        Thing::EffectGenerator(EffectGeneratorThing {
            id,
            frequency,
            pos_x,
            pos_y,
            width,
            height,
            effect_ids,
            ..Default::default()
        })
    }

    /// Мир 30×30 с вещами-генераторами и двумя террейнами (1 — обычный,
    /// 2 — сплошной) для тестов `EffectGeneratorsController`.
    fn generator_world(things: Vec<Thing>) -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 30,
                height: 30,
                tiles: (0..900)
                    .map(|_| Tile {
                        terrain_id: 1,
                        player_id: PLAYER,
                        bridge: BridgeTerrainType::None,
                        unknown: 0,
                    })
                    .collect(),
            }),
            terrain_tiles: Some(BTreeMap::from([
                (1, terrain(1, terrain_flag::OWNABLE)),
                (2, terrain(2, terrain_flag::SOLID)),
            ])),
            things: Some(things),
            ..Default::default()
        };
        let world = World::new(&kwd, &[PLAYER]).unwrap();
        (kwd, world)
    }

    /// Регистрация из KWD-вещей: первый генератор с `id` побеждает
    /// (`putIfAbsent` в Java), остальные дубли пропускаются.
    #[test]
    fn generators_register_from_things_first_id_wins() {
        let (_kwd, world) = generator_world(vec![
            generator_thing(7, 2, 1, 2, 0, 0, [100, 100, 100, 100]),
            generator_thing(7, 9, 5, 5, 0, 0, [999, 999, 999, 999]),
            generator_thing(0, 0, 3, 4, 0, 0, [200, 200, 200, 200]),
        ]);

        assert_eq!(world.effect_generators.len(), 2);
        let first = &world.effect_generators[0];
        assert_eq!(first.id, 7);
        assert_eq!(first.position, [1.0, FLOOR_HEIGHT, 2.0]);
        assert_eq!(first.effect_ids, [100, 100, 100, 100]);
        assert_eq!(first.interval, 2.0);
        assert_eq!(first.next_time, 0.0);
        assert!(first.enabled);
        assert_eq!(world.effect_generators[1].id, 0);
        assert_eq!(world.effect_generators[1].position, [3.0, FLOOR_HEIGHT, 4.0]);
    }

    /// Каденция Java (`EffectGeneratorsController.java:65-88`):
    /// `nextEmission` стартует с нуля (поле `double` без инициализатора),
    /// условие пропуска — `now <= nextEmission`; после успешного
    /// испускания срок — `now + frequency`. Поэтому при `frequency=2`
    /// первое испускание уже на `t=1` (срок станет 3), ровно в срок
    /// (`t=3`) — тишина, следующее на `t=5` (срок 7); долгая задержка
    /// пачки не даёт. Здесь такт идёт через `tick_on_fire` — хук, на
    /// который повешен вызов в порте.
    #[test]
    fn generator_emits_at_cadence_via_tick_on_fire_hook() {
        let (kwd, mut world) =
            generator_world(vec![generator_thing(7, 2, 1, 0, 0, 0, [100, 100, 100, 100])]);
        let mut rng = JavaRandom::new(7);

        for (time, expected) in [(0.0, 0), (1.0, 1), (3.0, 0), (5.0, 1), (5.01, 0)] {
            world.game_time = time;
            world.tick_on_fire(&kwd, &mut rng);
            let effects = world.take_generated_effects();
            assert_eq!(effects.len(), expected, "time={time}");
            for effect in &effects {
                assert_eq!(effect.effect_id, 100);
                assert_eq!(effect.position, [1.0, FLOOR_HEIGHT, 0.0]);
            }
        }
        assert!((world.effect_generators[0].next_time - 7.0).abs() < 1e-9);

        // Задержанный такт: не более одного испускания на генератор.
        world.game_time = 100.0;
        world.tick_on_fire(&kwd, &mut rng);
        assert_eq!(world.take_generated_effects().len(), 1);
        world.tick_on_fire(&kwd, &mut rng);
        assert!(world.take_generated_effects().is_empty());
    }

    /// Прямоугольник и `yaw`: позиция внутри `[pos, pos+size)` с шагом
    /// 1/4096, высота пола, `yaw` в `[0, 2π)`.
    #[test]
    fn generator_emits_within_configured_rectangle() {
        let (kwd, mut world) =
            generator_world(vec![generator_thing(7, 1, 10, 20, 2, 3, [100, 100, 100, 100])]);
        world.game_time = 1.0;
        world.tick_effect_generators(&kwd);
        let effects = world.take_generated_effects();

        assert_eq!(effects.len(), 1);
        let effect = &effects[0];
        assert_eq!(effect.effect_id, 100);
        assert_eq!(effect.position[1], FLOOR_HEIGHT);
        assert!((10.0..12.0).contains(&effect.position[0]), "x={}", effect.position[0]);
        assert!((20.0..23.0).contains(&effect.position[2]), "z={}", effect.position[2]);
        assert!(
            (0.0..std::f32::consts::TAU).contains(&effect.yaw),
            "yaw={}",
            effect.yaw
        );
    }

    /// Каждый такт — случайный слот из четырёх; нулевая частота потому
    /// испускает раз за такт, пока время идёт (`frequency=0` в Java).
    #[test]
    fn generator_picks_a_random_slot_each_tick() {
        let (kwd, mut world) =
            generator_world(vec![generator_thing(7, 0, 1, 0, 0, 0, [100, 101, 102, 103])]);
        let mut ids = Vec::new();
        for tick in 0..16 {
            world.game_time = 1.0 + f64::from(tick) * 0.1;
            world.tick_effect_generators(&kwd);
            let effects = world.take_generated_effects();
            assert_eq!(effects.len(), 1, "tick={tick}");
            ids.push(effects[0].effect_id);
        }
        assert!(ids.iter().all(|id| (100..=103).contains(id)), "{ids:?}");
    }

    /// Пустые слоты срок не двигают: попытка повторяется следующим
    /// тактом. (В Java слот задаёт очередь `nextInt`; здесь все слоты
    /// после неудачи заполняются одним эффектом — независимо от броска.)
    #[test]
    fn empty_slots_retry_next_tick_without_delay() {
        let (kwd, mut world) =
            generator_world(vec![generator_thing(7, 100, 1, 0, 0, 0, [0, 0, 0, 0])]);
        world.game_time = 1.0;
        world.tick_effect_generators(&kwd);
        assert!(world.take_generated_effects().is_empty());
        assert_eq!(world.effect_generators[0].next_time, 0.0);

        world.effect_generators[0].effect_ids = [200, 200, 200, 200];
        world.game_time = 1.1;
        world.tick_effect_generators(&kwd);
        let effects = world.take_generated_effects();
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].effect_id, 200);
        assert!((world.effect_generators[0].next_time - 101.1).abs() < 1e-9);
    }

    /// Сплошной или отсутствующий тайл попадания срок не двигает.
    #[test]
    fn solid_and_out_of_map_positions_retry_without_advancing_deadline() {
        let (kwd, mut world) = generator_world(vec![
            generator_thing(7, 100, 1, 0, 0, 0, [100, 100, 100, 100]),
            generator_thing(8, 100, 100, 0, 0, 0, [100, 100, 100, 100]),
        ]);
        world.tile_mut(1, 0).unwrap().terrain_id = 2;
        world.game_time = 1.0;
        world.tick_effect_generators(&kwd);
        assert!(world.take_generated_effects().is_empty());
        assert_eq!(world.effect_generators[0].next_time, 0.0);
        assert_eq!(world.effect_generators[1].next_time, 0.0);

        world.tile_mut(1, 0).unwrap().terrain_id = 1;
        world.game_time = 1.2;
        world.tick_effect_generators(&kwd);
        let effects = world.take_generated_effects();
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].position, [1.0, FLOOR_HEIGHT, 0.0]);
    }

    /// Переключение по `id` срок не сдвигает: отключённый генератор
    /// пропускает даже просроченный такт, а включённый снова — сразу
    /// испускает на следующем такте после срока.
    #[test]
    fn disabling_and_reenabling_preserve_pending_emission_time() {
        let (kwd, mut world) =
            generator_world(vec![generator_thing(7, 5, 1, 0, 0, 0, [100, 100, 100, 100])]);
        fn tick(world: &mut World, kwd: &KwdFile, time: f64) -> usize {
            world.game_time = time;
            world.tick_effect_generators(kwd);
            world.take_generated_effects().len()
        }

        assert_eq!(tick(&mut world, &kwd, 1.0), 1);
        world.set_effect_generator_enabled(7, false);
        assert_eq!(tick(&mut world, &kwd, 2.0), 0);
        world.set_effect_generator_enabled(7, true);
        assert_eq!(tick(&mut world, &kwd, 3.0), 0);
        world.set_effect_generator_enabled(7, true);
        assert_eq!(tick(&mut world, &kwd, 6.0), 0);
        assert_eq!(tick(&mut world, &kwd, 6.1), 1);

        world.set_effect_generator_enabled(7, false);
        assert_eq!(tick(&mut world, &kwd, 10.0), 0);
        world.set_effect_generator_enabled(7, true);
        // Срок (11.1) переключением не сдвинут: до него и в него — тишина,
        // сразу после — испускание (`now <= nextEmission` — пропуск).
        assert_eq!(tick(&mut world, &kwd, 10.1), 0);
        assert_eq!(tick(&mut world, &kwd, 11.1), 0);
        assert_eq!(tick(&mut world, &kwd, 11.2), 1);
    }

    /// `id` берётся как сохранён в вещи, включая ноль; отсутствующий
    /// `id` молча игнорируется (порт теста Java с `setEnabled(99, …)`).
    #[test]
    fn toggle_uses_stored_id_including_zero_and_ignores_missing() {
        let (kwd, mut world) = generator_world(vec![
            generator_thing(0, 0, 1, 0, 0, 0, [100, 100, 100, 100]),
            generator_thing(7, 0, 2, 0, 0, 0, [200, 200, 200, 200]),
        ]);
        world.set_effect_generator_enabled(99, false);
        world.set_effect_generator_enabled(0, false);
        world.game_time = 1.0;
        world.tick_effect_generators(&kwd);
        let effects = world.take_generated_effects();
        assert_eq!(effects.len(), 1);
        assert_eq!(effects[0].effect_id, 200);
        assert_eq!(effects[0].position, [2.0, FLOOR_HEIGHT, 0.0]);
    }

    /// Общий мастер-флаг мира гасит все генераторы и не двигает их сроки.
    #[test]
    fn global_enabled_flag_suppresses_all_generators() {
        let (kwd, mut world) =
            generator_world(vec![generator_thing(7, 0, 1, 0, 0, 0, [100, 100, 100, 100])]);
        world.effect_generators_enabled = false;
        world.game_time = 1.0;
        world.tick_effect_generators(&kwd);
        assert!(world.take_generated_effects().is_empty());
        assert_eq!(world.effect_generators[0].next_time, 0.0);

        world.effect_generators_enabled = true;
        world.tick_effect_generators(&kwd);
        assert_eq!(world.take_generated_effects().len(), 1);
    }

    /// Спецпредмет искрит только на тактах `(tick + id) & 15 == 0`
    /// и никогда — на лаве.
    #[test]
    fn special_idle_emits_only_on_due_ticks_and_never_on_lava() {
        let (kwd, mut world) = effects_world(3, vec![1, 1, 4]);
        let normal = push_special(&mut world, 0, 0);
        let on_lava = push_special(&mut world, 2, 0);

        for tick in 0..32u64 {
            world.logic_tick = tick;
            world.tick_special_idle(&kwd);
            let effects = world.take_generated_effects();
            let normal_due = (tick + normal.0 as u64) & 15 == 0;
            let lava_due = (tick + on_lava.0 as u64) & 15 == 0;
            if normal_due {
                assert_eq!(effects.len(), 1, "tick={tick}: обычный спецпредмет");
                assert_eq!(effects[0].effect_id, SPECIAL_IDLE_EFFECT_ID);
                assert_eq!(effects[0].position, [0.0, FLOOR_HEIGHT, 0.0]);
                assert_eq!(effects[0].yaw, 0.0);
            } else {
                assert!(
                    effects.is_empty(),
                    "tick={tick}: не срок (лава в срок: {lava_due})"
                );
            }
        }
        assert!(world.take_generated_effects().is_empty());
    }
}
