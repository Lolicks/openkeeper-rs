//! Порт `BattleSystem` — OpenKeeper, GPL-3.0-or-later.
//!
//! Сражающиеся существа группируются в битвы (вкладка Battle):
//! присоединяются к ближайшей в радиусе 5 тайлов или начинают новую
//! (не более 8 одновременно), остаются минимум 4 с, уходят, если
//! перестали сражаться, сразу — при смерти или взятии в руку.
//! Центр битвы — среднее позиций участников, владельцы — множество
//! владельцев участников. Бой Арены (`CombatPitFighter`)
//! битвой не считается.

use super::research_work::AiState;
use super::{World, WorldCreatureId};

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    fn fixture() -> (KwdFile, World) {
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 100,
                height: 5,
                tiles: (0..5)
                    .flat_map(|_| {
                        (0..100).map(|_| Tile {
                            terrain_id: 1,
                            player_id: 3,
                            bridge: BridgeTerrainType::None,
                            unknown: 0,
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [(1, Terrain { terrain_id: 1, flags: terrain_flag::OWNABLE, ..Terrain::default() })]
                    .into_iter()
                    .collect(),
            ),
            creatures: Some(
                [(
                    2,
                    Creature {
                        creature_id: 2,
                        attributes: CreatureAttributes {
                            width: 0.75,
                            hp: 100,
                            speed: 2.0,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3, 4]).expect("world");
        (kwd, world)
    }

    fn fighter(world: &mut World, kwd: &KwdFile, owner: u8, pos: [f32; 2], target: WorldCreatureId) -> WorldCreatureId {
        let id = world.spawn_creature(kwd, 2, owner, pos, 1, crate::world::SpawnKind::Place).expect("spawn");
        world.creatures[id.0].ai_state = Some(AiState::Fight);
        world.creatures[id.0].attack_target = Some(target);
        id
    }

    #[test]
    fn fighters_join_one_battle_and_leave_after_time() {
        let (kwd, mut world) = fixture();
        let a = fighter(&mut world, &kwd, 3, [2.0, 2.0], WorldCreatureId(1));
        let b = fighter(&mut world, &kwd, 4, [4.0, 2.0], a);
        world.creatures[a.0].attack_target = Some(b);
        world.tick_battles(0.0);
        assert_eq!(world.battles().len(), 1);
        assert_eq!(world.battles()[0].center, [3.0, 2.0]);
        assert_eq!(world.battles()[0].player_ids, vec![3, 4]);
        assert_eq!(world.player_battles(3).len(), 1);
        // Перестали сражаться: до leaveTime (4 с) остаются в битве.
        world.creatures[a.0].ai_state = Some(AiState::Idle);
        world.creatures[b.0].ai_state = Some(AiState::Idle);
        world.tick_battles(3.9);
        assert_eq!(world.battles().len(), 1);
        // По истечении битва пустеет и удаляется.
        world.tick_battles(4.0);
        assert!(world.battles().is_empty());
        assert!(world.creatures[a.0].battle_member.is_none());
    }

    #[test]
    fn eighth_battle_takes_everyone_else() {
        let (kwd, mut world) = fixture();
        let mut targets = Vec::new();
        for i in 0..9 {
            let pos = [2.0 + i as f32 * 10.0, 2.0];
            let id = world.spawn_creature(&kwd, 2, 3, pos, 1, crate::world::SpawnKind::Place).expect("spawn");
            world.creatures[id.0].ai_state = Some(AiState::Fight);
            targets.push(id);
        }
        for (i, id) in targets.iter().enumerate() {
            world.creatures[id.0].attack_target =
                Some(targets[(i + 1) % targets.len()]);
        }
        world.tick_battles(0.0);
        // Девять далёких бойцов: восемь битв, девятый — в ближайшую.
        assert_eq!(world.battles().len(), 8);
        let members: usize = world
            .creatures
            .iter()
            .filter(|c| c.battle_member.is_some())
            .count();
        assert_eq!(members, 9);
    }

    #[test]
    fn hand_carried_leaves_at_once() {
        let (kwd, mut world) = fixture();
        let a = fighter(&mut world, &kwd, 3, [2.0, 2.0], WorldCreatureId(1));
        let b = fighter(&mut world, &kwd, 4, [3.0, 2.0], a);
        world.creatures[a.0].attack_target = Some(b);
        world.tick_battles(0.0);
        assert_eq!(world.battles().len(), 1);
        world.creatures[a.0].hand_carried = true;
        world.tick_battles(0.1);
        assert!(world.creatures[a.0].battle_member.is_none());
    }
}

/// `BattleSystem.MAX_BATTLES`.
const MAX_BATTLES: usize = 8;
/// `BattleSystem.JOIN_DISTANCE_SQUARED` (5 * 5).
const JOIN_DISTANCE_SQUARED: f32 = 25.0;
/// `BattleSystem.MIN_TIME_IN_BATTLE`.
const MIN_TIME_IN_BATTLE: f64 = 4.0;

/// Порт компонента `BattleMember`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BattleMember {
    pub battle_id: u64,
    pub leave_time: f64,
}

/// Порт компонента `Battle`: центр и владельцы участников.
#[derive(Debug, Clone, PartialEq)]
pub struct Battle {
    pub id: u64,
    /// Центр битвы (x, z карты).
    pub center: [f32; 2],
    /// Владельцы участников (без повторов, по возрастанию).
    pub player_ids: Vec<u8>,
}

impl World {
    /// Порт `BattleSystem.processTick`.
    pub(super) fn tick_battles(&mut self, time: f64) {
        // Уход: мёртвые/взятые/без ИИ — сразу, остальные по сроку.
        let to_leave: Vec<usize> = self
            .creatures
            .iter()
            .enumerate()
            .filter_map(|(index, creature)| {
                let member = creature.battle_member?;
                let gone = creature.removed
                    || creature.hand_carried()
                    || creature.ai_state.is_none();
                (gone || (!self.creature_is_fighting(creature) && time >= member.leave_time))
                    .then_some(index)
            })
            .collect();
        for index in to_leave {
            self.creatures[index].battle_member = None;
        }
        // Битвы без участников исчезают; центры и владельцы пересчитываются.
        let mut members: Vec<(u64, WorldCreatureId)> = Vec::new();
        for (index, creature) in self.creatures.iter().enumerate() {
            if let Some(member) = creature.battle_member {
                members.push((member.battle_id, WorldCreatureId(index)));
            }
        }
        self.battles.retain(|battle| {
            members.iter().any(|(battle_id, _)| *battle_id == battle.id)
        });
        self.refresh_battle_centres(&members);

        // Присоединение сражающихся без битвы.
        let fighters: Vec<WorldCreatureId> = self
            .creatures
            .iter()
            .enumerate()
            .filter(|(_, creature)| {
                creature.battle_member.is_none() && self.creature_is_fighting(creature)
            })
            .map(|(index, _)| WorldCreatureId(index))
            .collect();
        for id in fighters {
            self.join_battle(id, time);
        }
        // Центры после присоединений — как `updateBattle` в `joinBattle`.
        let members: Vec<(u64, WorldCreatureId)> = self
            .creatures
            .iter()
            .enumerate()
            .filter_map(|(index, creature)| {
                creature
                    .battle_member
                    .map(|member| (member.battle_id, WorldCreatureId(index)))
            })
            .collect();
        self.refresh_battle_centres(&members);
    }

    /// `BattleSystem.isFighting`: состояние FIGHT, не боец Арены,
    /// цель атаки — существо.
    fn creature_is_fighting(&self, creature: &super::WorldCreature) -> bool {
        if creature.removed || creature.hand_carried {
            return false;
        }
        if creature.ai_state != Some(AiState::Fight) {
            return false;
        }
        if creature.is_combat_pit_fighter() {
            return false;
        }
        creature
            .attack_target
            .is_some_and(|target| self.creature(target).is_some())
    }

    fn refresh_battle_centres(&mut self, members: &[(u64, WorldCreatureId)]) {
        for battle in &mut self.battles {
            let mut center = [0.0f32; 2];
            let mut owners: Vec<u8> = Vec::new();
            let mut count = 0usize;
            for &(battle_id, id) in members {
                if battle_id != battle.id {
                    continue;
                }
                let creature = &self.creatures[id.0];
                center[0] += creature.pose.position[0];
                center[1] += creature.pose.position[1];
                count += 1;
                if !owners.contains(&creature.owner_id) {
                    owners.push(creature.owner_id);
                }
            }
            if count > 0 {
                battle.center = [center[0] / count as f32, center[1] / count as f32];
                owners.sort_unstable();
                battle.player_ids = owners;
            }
        }
    }

    /// `BattleSystem.joinBattle`.
    fn join_battle(&mut self, id: WorldCreatureId, time: f64) {
        let position = self.creatures[id.0].pose.position;
        let mut nearest: Option<u64> = None;
        let mut nearest_distance = f32::MAX;
        for battle in &self.battles {
            let dx = battle.center[0] - position[0];
            let dz = battle.center[1] - position[1];
            let distance = dx * dx + dz * dz;
            if distance < nearest_distance {
                nearest_distance = distance;
                nearest = Some(battle.id);
            }
        }
        let battle_id = match nearest {
            Some(existing)
                if nearest_distance <= JOIN_DISTANCE_SQUARED || self.battles.len() >= MAX_BATTLES =>
            {
                existing
            }
            _ => {
                let id_new = self.next_battle_id;
                self.next_battle_id += 1;
                self.battles.push(Battle {
                    id: id_new,
                    center: position,
                    player_ids: Vec::new(),
                });
                id_new
            }
        };
        self.creatures[id.0].battle_member = Some(BattleMember {
            battle_id,
            leave_time: time + MIN_TIME_IN_BATTLE,
        });
    }

    /// Все битвы по возрастанию id (`EntityId` в оригинале).
    pub fn battles(&self) -> &[Battle] {
        &self.battles
    }

    /// Порт `PlayerScreenController.getPlayerBattles`: битвы, где есть
    /// существа игрока, по возрастанию id.
    pub fn player_battles(&self, player_id: u8) -> Vec<&Battle> {
        let mut battles: Vec<&Battle> = self
            .battles
            .iter()
            .filter(|battle| battle.player_ids.contains(&player_id))
            .collect();
        battles.sort_by_key(|battle| battle.id);
        battles
    }
}
