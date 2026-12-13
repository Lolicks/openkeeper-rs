//! Результат игры для локального хранителя.
//!
//! `GameController.endGame`: победа приходит от сценария или от
//! `check_last_keeper_standing` после поражения в режиме с автопобедой.
//! Один только состав участников не определяет результат кампании.
//!
//! Оригинал: Copyright (C) 2014-2026 OpenKeeper, GPL-3.0-or-later.

use super::World;

/// Итог игры с точки зрения одного игрока.
///
/// `None` — игра ещё идёт; `Won` — зафиксирована победа;
/// `Lost` — поражение по сценарию, гибель Сердца или игрок отсутствует.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameResult {
    None,
    Won,
    Lost,
}

impl World {
    /// Результат игры для `local_player`.
    ///
    /// Первый зафиксированный результат важнее последующих изменений мира.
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

        GameResult::None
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
        // В кампании для победы требуется явное событие.
        assert_eq!(world.game_result(ENEMY), GameResult::None);
    }

    #[test]
    fn campaign_waits_for_objective_after_enemy_destruction() {
        let mut world = test_world(&[LOCAL, ENEMY]);
        destroy(&mut world, ENEMY);
        assert_eq!(world.game_result(LOCAL), GameResult::None);
        assert_eq!(world.game_result(ENEMY), GameResult::Lost);
        claim(&mut world, LOCAL, true);
        assert_eq!(world.game_result(LOCAL), GameResult::Won);
    }

    /// Отсутствующего в уровне игрока считать побеждённым (Java `null`).
    #[test]
    fn absent_local_player_is_lost() {
        let world = test_world(&[LOCAL]);

        assert_eq!(world.game_result(ENEMY), GameResult::Lost);
        assert_eq!(world.game_result(LOCAL), GameResult::None);
    }

    #[test]
    fn campaign_with_heroes_does_not_auto_win() {
        let world = test_world(&[LOCAL, 1, 2]);
        assert_eq!(world.game_result(LOCAL), GameResult::None);
    }

    fn claim(world: &mut World, player_id: u8, win: bool) {
        world
            .research
            .keeper_mut(player_id)
            .expect("keeper")
            .claim_result_with(win);
    }

    /// Скриптовый `LOSE_GAME` фиксирует поражение, даже когда противник
    /// позже уничтожен.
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
