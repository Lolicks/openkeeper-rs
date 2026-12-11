//! Порты визуальных систем такта без урона:
//! `OnFireSystem` (пламя горящих существ) и `SpecialIdleEffectSystem`
//! (искры спецпредметов). Оба только порождают эффекты через
//! `GameEventService.emitEffect` — в порте это очередь
//! `GeneratedEffect` в мире, рисует их `ok-render`.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use ok_assets::kwd::KwdFile;

use super::events::GeneratedEffect;
use super::library::LibraryItem;
use super::World;
use crate::movement::position_tile;
use crate::navigation::JavaRandom;

/// Порт `OnFireSystem.FIRE_FLAME_EFFECT_ID` («Fire Flame Effect»).
pub(super) const FIRE_FLAME_EFFECT_ID: u16 = 88;
/// Порт `OnFireSystem.FLAMES_PER_TICK`.
const FLAMES_PER_TICK: usize = 3;
/// Порт `SpecialIdleEffectSystem.IDLE_EFFECT`.
pub(super) const SPECIAL_IDLE_EFFECT_ID: u16 = 204;

impl World {
    /// Порт `OnFireSystem.processTick`/`burn`; сам огонь урона не наносит.
    ///
    /// Истечение `OnFire.endTime` уже снимает `HealthSystem`
    /// (`tick_effect_expiry_and_poison` в `health.rs`), здесь только
    /// порождаются эффекты, пока `on_fire > game_time`: три эффекта 88 за
    /// такт в случайных точках тела существа — `x/z ± width/2` (ширина из
    /// атрибутов существа каталога, у отсутствующего определения 0 как в
    /// Java), `y + rand * height` (`CreatureComponent.height`).
    pub(super) fn tick_on_fire(&mut self, kwd: &KwdFile, rng: &mut JavaRandom) {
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

    /// Подключение в `tick_keeper_ai`: даже без компьютерных хранителей
    /// такт эффектов отрабатывает (система вызывается безусловно).
    #[test]
    fn keeper_ai_tick_also_ticks_fire_and_special_effects() {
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
        world.tick_keeper_ai(&kwd, &mut rng);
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
