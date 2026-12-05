//! Порт загрузки ловушек `TrapsController` и оплаты выстрела `TrapSystem`
//! (OpenKeeper, GPL-3.0-or-later).
//!
//! Ловушки уровня создаются из `Thing.Trap` с владельцем и компонентом
//! `Mana(-trap.getManaUsage())`, если они не blueprint (`number_of_shots != 0`)
//! и `manaUsage > 0` (`TrapsController.loadTrap` -> `setArmed`). Взведённая
//! ловушка платит эту ману каждый час, пока стоит. Перед выстрелом
//! `TrapSystem.payForShot` списывает `manaCostToFire`, если у ловушки есть
//! `REQUIRE_MANA`; добрый игрок не платит, а без маны выстрела нет.
//! Для рендера дополнительно хранятся позиция тайла, blueprint и hidden
//! (`TrapViewState`); сам поиск цели, стрельба и лечение ловушки не
//! перенесены, поэтому `pay_for_shot` вызывается будущим `TrapSystem`.

use ok_assets::kwd::catalog2::trap_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::KwdFile;

use super::World;
use crate::navigation::Point;

/// Порт загруженной `Thing.Trap` (`TrapsController.loadTrap`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldTrap {
    pub trap_id: u8,
    pub owner_id: u8,
    /// `numberOfShots != 0`: blueprint не получает `Mana`.
    pub armed: bool,
    /// `Mana(-trap.getManaUsage())`; 0 — компонента `Mana` нет.
    pub mana_generation: i32,
    /// Порт `Position`: центр тайла на полу (`WorldUtils.pointToVector3f`).
    /// `None` — координаты вещи не помещаются в тайл (вне карты).
    pub point: Option<Point>,
    /// `TrapViewState.blueprint`: `number_of_shots == 0`.
    pub blueprint: bool,
    /// `TrapViewState.hidden`: `Trap.TrapFlag.INVISIBLE`.
    pub hidden: bool,
}

impl World {
    /// Порт `TrapsController.loadTraps`/`loadTrap`/`setArmed` в части маны.
    pub(super) fn load_traps(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else {
            return;
        };
        let Some(definitions) = &kwd.traps else {
            return;
        };
        for thing in things {
            let Thing::Trap(trap) = thing else {
                continue;
            };
            // `levelInfo.getPlayer(trap.getPlayerId()) == null`
            if !self.players.contains(&trap.player_id) {
                continue;
            }
            let Some(definition) = definitions.get(&trap.trap_id) else {
                continue;
            };
            // `TrapsController.loadTrap`: blueprint = `numberOfShots == 0`,
            // hidden = `TrapFlag.INVISIBLE` (ловушка видна только владельцу,
            // пока не раскрыта).
            let blueprint = trap.number_of_shots == 0;
            let armed = !blueprint;
            let point = match (u16::try_from(trap.pos_x), u16::try_from(trap.pos_y)) {
                (Ok(x), Ok(y)) => Some((x, y)),
                _ => None,
            };
            let mana_generation = if armed && definition.mana_usage > 0 {
                -i32::from(definition.mana_usage)
            } else {
                0
            };
            self.traps.push(WorldTrap {
                trap_id: trap.trap_id,
                owner_id: trap.player_id,
                armed,
                mana_generation,
                point,
                blueprint,
                hidden: definition.flags & trap_flag::INVISIBLE != 0,
            });
        }
    }

    /// `TrapsController.setArmed`/`armTrap`: взведённая ловушка получает
    /// `Mana(-manaUsage)` (или теряет её при снятии с взвода).
    pub fn set_trap_armed(&mut self, kwd: &KwdFile, index: usize, armed: bool) -> bool {
        let Some(trap) = self.traps.get(index) else {
            return false;
        };
        let Some(definition) = kwd
            .traps
            .as_ref()
            .and_then(|traps| traps.get(&trap.trap_id))
        else {
            return false;
        };
        let mana_generation = if armed && definition.mana_usage > 0 {
            -i32::from(definition.mana_usage)
        } else {
            0
        };
        let trap = &mut self.traps[index];
        trap.armed = armed;
        trap.mana_generation = mana_generation;
        true
    }

    /// `TrapSystem.payForShot`: списывает `manaCostToFire` перед выстрелом.
    /// Возвращает `false`, если у владельца не хватает маны — тогда ловушка
    /// не стреляет и повторяет попытку. Добрый игрок не платит (DK II даёт
    /// ему бесконечную ману).
    pub fn trap_pay_for_shot(&mut self, kwd: &KwdFile, index: usize) -> bool {
        let Some(trap) = self.traps.get(index) else {
            return false;
        };
        let Some(definition) = kwd
            .traps
            .as_ref()
            .and_then(|traps| traps.get(&trap.trap_id))
        else {
            return false;
        };
        // `!REQUIRE_MANA || ownerId == Player.GOOD_PLAYER_ID`.
        if definition.flags & trap_flag::REQUIRE_MANA == 0
            || i16::from(trap.owner_id) == crate::keeper::GOOD_PLAYER_ID
        {
            return true;
        }
        let owner_id = trap.owner_id;
        let Some(keeper) = self.keeper(owner_id) else {
            return true;
        };
        let mana_cost = definition.mana_cost_to_fire as i32;
        if keeper.mana() < mana_cost {
            return false;
        }
        self.add_keeper_mana(owner_id, -mana_cost);
        true
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog2::{trap_flag, Trap};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{Thing, TrapThing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;

    const PLAYER: u8 = 3;
    const GOOD: u8 = 1;

    fn fixture(player_id: u8, number_of_shots: u8, flags: u32) -> KwdFile {
        KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: 1,
                    player_id,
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
            things: Some(vec![Thing::Trap(TrapThing {
                trap_id: 1,
                player_id,
                number_of_shots,
                ..Default::default()
            })]),
            traps: Some(BTreeMap::from([(
                1,
                Trap {
                    mana_usage: 5,
                    mana_cost_to_fire: 40,
                    flags,
                    ..Default::default()
                },
            )])),
            ..Default::default()
        }
    }

    /// E12: `setArmed` даёт ловушке `Mana(-manaUsage)`; blueprint её не имеет.
    #[test]
    fn arming_trap_sets_and_clears_mana_usage() {
        let kwd = fixture(PLAYER, 0, 0);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        assert_eq!(world.traps()[0].mana_generation, 0);
        assert!(world.set_trap_armed(&kwd, 0, true));
        assert!(world.traps()[0].armed);
        assert_eq!(world.traps()[0].mana_generation, -5);
        assert!(world.set_trap_armed(&kwd, 0, false));
        assert_eq!(world.traps()[0].mana_generation, 0);
        assert!(!world.set_trap_armed(&kwd, 9, true));
    }

    /// E12: `TrapSystem.payForShot` списывает `manaCostToFire`; без маны
    /// выстрела нет, добрый игрок не платит.
    #[test]
    fn firing_trap_pays_mana_to_fire() {
        let kwd = fixture(PLAYER, 1, trap_flag::REQUIRE_MANA);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        world
            .research
            .keeper_mut(PLAYER)
            .expect("хранитель")
            .set_mana(100);

        assert!(world.trap_pay_for_shot(&kwd, 0));
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 60);

        // 60 < 40? Нет, хватает; повторно тратим и проверяем нехватку.
        assert!(world.trap_pay_for_shot(&kwd, 0));
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 20);
        assert!(!world.trap_pay_for_shot(&kwd, 0));
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 20);
    }

    #[test]
    fn trap_without_require_mana_or_owned_by_good_does_not_pay() {
        let kwd = fixture(PLAYER, 1, 0);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        world
            .research
            .keeper_mut(PLAYER)
            .expect("хранитель")
            .set_mana(100);
        assert!(world.trap_pay_for_shot(&kwd, 0));
        assert_eq!(world.keeper(PLAYER).unwrap().mana(), 100);

        let good = fixture(GOOD, 1, trap_flag::REQUIRE_MANA);
        let mut world = World::new(&good, &[GOOD]).unwrap();
        world
            .research
            .keeper_mut(GOOD)
            .expect("хранитель")
            .set_mana(0);
        assert!(world.trap_pay_for_shot(&good, 0));
        assert_eq!(world.keeper(GOOD).unwrap().mana(), 0);
    }
}
