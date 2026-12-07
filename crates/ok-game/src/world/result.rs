//! Результат игры для локального хранителя.
//!
//! Порт `GameController.endGame` и итога `KeeperDefeatSystem`:
//! `heartDestroyed` завершает игру побеждённому с `win = false`
//! (Java KeeperDefeatSystem.java:191-193), а `checkLastKeeperStanding`
//! отдаёт победу последнему выжившему (Java KeeperDefeatSystem.java:332-334).
//! В порте сетевого `endGame` нет, поэтому результат выводится из состояния
//! хранителей: `Keeper.isDestroyed` и списка участников уровня.
//!
//! `Keeper.claimResult` здесь не используется: он лишь не даёт выставить
//! результат дважды, а сам результат не хранит.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use super::World;
use crate::keeper::KEEPER1_ID;

/// Итог игры с точки зрения одного игрока.
///
/// `None` — игра ещё идёт; `Won` — локальный хранитель остался последним;
/// `Lost` — его Сердце уничтожено (или его нет в уровне).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameResult {
    None,
    Won,
    Lost,
}

impl World {
    /// Результат игры для `local_player`.
    ///
    /// Как `endGame` в Java:
    /// - `Lost`, если локального хранителя нет (`LevelInfo.getPlayer`
    ///   вернул `null`) или он помечен `destroyed` после гибели Сердца;
    /// - `Won`, если все прочие не-нейтральные хранители уничтожены или
    ///   отсутствуют в уровне — последний выживший, как
    ///   `checkLastKeeperStanding` (Java KeeperDefeatSystem.java:306-336);
    /// - `None` иначе.
    ///
    /// Нейтральный (id 2) и герой (id 1) хранителями не считаются; их
    /// победа или поражение на результат не влияют.
    pub fn game_result(&self, local_player: u8) -> GameResult {
        // Java: `keeper == null` — игрока нет; `keeper.isDestroyed()` —
        // побеждён `heartDestroyed`/`setDestroyed`.
        let Some(keeper) = self.keeper(local_player) else {
            return GameResult::Lost;
        };
        if keeper.is_destroyed() {
            return GameResult::Lost;
        }

        // Порт `getKeepersStanding`: хранители с id >= KEEPER1_ID, чьи
        // Сердца целы. Отсутствующий хранитель (`keeper(...)` == None)
        // также не может стоять.
        let opponent_standing = self.players.iter().copied().any(|player_id| {
            player_id != local_player
                && i16::from(player_id) >= KEEPER1_ID
                && self
                    .keeper(player_id)
                    .is_some_and(|other| !other.is_destroyed())
        });

        if opponent_standing {
            GameResult::None
        } else {
            GameResult::Won
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, Tile};

    use super::*;

    const LOCAL: u8 = 3;
    const ENEMY: u8 = 4;
    const ROCK: u8 = 1;

    /// Минимальный мир: одна скала, участники задаются списком id.
    fn test_world(players: &[u8]) -> World {
        let terrains: BTreeMap<u8, Terrain> = [(
            ROCK,
            Terrain {
                terrain_id: ROCK,
                flags: terrain_flag::SOLID,
                ..Terrain::default()
            },
        )]
        .into_iter()
        .collect();
        let kwd = KwdFile {
            map: Some(GameMap {
                width: 1,
                height: 1,
                tiles: vec![Tile {
                    terrain_id: ROCK,
                    player_id: 0,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                }],
            }),
            terrain_tiles: Some(terrains),
            ..KwdFile::default()
        };
        World::new(&kwd, players).expect("world")
    }

    fn destroy(world: &mut World, player_id: u8) {
        world
            .research
            .keeper_mut(player_id)
            .expect("keeper")
            .set_destroyed(0);
    }

    /// Пока жив хотя бы один противник, игра идёт.
    #[test]
    fn none_while_another_keeper_stands() {
        let world = test_world(&[LOCAL, ENEMY]);

        assert_eq!(world.game_result(LOCAL), GameResult::None);
        assert_eq!(world.game_result(ENEMY), GameResult::None);
    }

    /// Гибель локального Сердца — поражение, даже если враг тоже побеждён.
    #[test]
    fn lost_when_local_keeper_destroyed() {
        let mut world = test_world(&[LOCAL, ENEMY]);
        destroy(&mut world, LOCAL);

        assert_eq!(world.game_result(LOCAL), GameResult::Lost);
        // Для выжившего противника это последний враг — победа.
        assert_eq!(world.game_result(ENEMY), GameResult::Won);
    }

    /// Последний выживший хранитель получает победу.
    #[test]
    fn won_when_all_other_keepers_destroyed() {
        let mut world = test_world(&[LOCAL, ENEMY]);
        destroy(&mut world, ENEMY);

        assert_eq!(world.game_result(LOCAL), GameResult::Won);
        assert_eq!(world.game_result(ENEMY), GameResult::Lost);
    }

    /// Отсутствующего в уровне игрока считать побеждённым (Java `null`).
    #[test]
    fn absent_local_player_is_lost() {
        let world = test_world(&[LOCAL]);

        assert_eq!(world.game_result(ENEMY), GameResult::Lost);
        // Прочих хранителей нет — локальный остался последним.
        assert_eq!(world.game_result(LOCAL), GameResult::Won);
    }

    /// Герой и нейтрал не являются хранителями и не мешают победе.
    #[test]
    fn neutral_and_good_players_are_not_opponents() {
        let world = test_world(&[LOCAL, 1, 2]);

        assert_eq!(world.game_result(LOCAL), GameResult::Won);
    }
}
