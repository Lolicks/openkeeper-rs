//! Результат игры для локального хранителя.
//!
//! Порт `GameController.endGame` и итога `KeeperDefeatSystem`:
//! `heartDestroyed` завершает игру побеждённому с `win = false`
//! (Java KeeperDefeatSystem.java:191-193), а `checkLastKeeperStanding`
//! отдаёт победу последнему выжившему (Java KeeperDefeatSystem.java:332-334).
//! В порте сетевого `endGame` нет, поэтому результат выводится из состояния
//! хранителей: `Keeper.isDestroyed` и списка участников уровня.
//!
//! Скриптовый результат (`WIN_GAME`/`LOSE_GAME` триггеров ->
//! `PlayerTriggerControl.winGame/loseGame` -> `GameController.endGame`,
//! `GameController.java:357-372`) хранится на хранителе
//! (`Keeper::claim_result_with`): первый вызов выигрывает (`claimResult`),
//! и зафиксированное значение имеет приоритет над выводом ниже — например,
//! уровень с лимитом времени проигрывает скриптом по таймеру, а не путём
//! уничтожения Сердца. Пути поражения `defeat.rs` зовут бессмысленный
//! `claim_result`, поэтому у них значения нет и работает этот вывод.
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
        // Порт `GameController.endGame` (`GameController.java:357-372`):
        // скриптовое `WIN_GAME`/`LOSE_GAME` фиксирует результат один раз
        // (`Keeper.claimResult`), и он сильнее вывода из Сердец — уровень
        // может проиграть/выиграть по лимиту времени или условию скрипта.
        if let Some(win) = keeper.claimed_result() {
            return if win {
                GameResult::Won
            } else {
                GameResult::Lost
            };
        }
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

    fn claim(world: &mut World, player_id: u8, win: bool) {
        world
            .research
            .keeper_mut(player_id)
            .expect("keeper")
            .claim_result_with(win);
    }

    /// Скриптовый `LOSE_GAME` фиксирует поражение, даже когда противник
    /// позже уничтожен (вывод дал бы победу).
    #[test]
    fn claimed_lose_beats_last_keeper_standing() {
        let mut world = test_world(&[LOCAL, ENEMY]);
        claim(&mut world, LOCAL, false);
        destroy(&mut world, ENEMY);

        assert_eq!(world.game_result(LOCAL), GameResult::Lost);
    }

    /// Скриптовый `WIN_GAME` фиксирует победу при стоящем враге и переживает
    /// последующую гибель собственного Сердца (`claimResult` — один раз).
    #[test]
    fn claimed_win_beats_destruction_and_standing_enemy() {
        let mut world = test_world(&[LOCAL, ENEMY]);
        claim(&mut world, LOCAL, true);
        assert_eq!(world.game_result(LOCAL), GameResult::Won);

        destroy(&mut world, LOCAL);
        assert_eq!(world.game_result(LOCAL), GameResult::Won);
    }

    /// Первый claim побеждает: поздний противоположный результат игнорируется.
    #[test]
    fn first_claim_wins() {
        let mut world = test_world(&[LOCAL, ENEMY]);
        claim(&mut world, LOCAL, false);
        claim(&mut world, LOCAL, true);

        assert_eq!(world.game_result(LOCAL), GameResult::Lost);
    }
}
