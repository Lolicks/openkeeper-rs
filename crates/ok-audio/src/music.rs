//! Уровень музыки DK II и таблица треков уровня.
//!
//! Порт `toniarts.openkeeper.game.sound.MusicLevel` и
//! `SoundState.MUSIC_TRACKS`. Игровые события каждый апдейт запрашивают
//! уровень; побеждает наибольший запрос с прошлого апдейта. Уровень
//! превращается в интенсивность 0..100, которая выбирает сегмент музыки по
//! property-ссылкам (`SoundSequencer`). После апдейта уровень выше
//! [`LEVEL_ONE`] откатывается к нему, поэтому музыка остаётся тихой после боя;
//! только [`MusicLevel::set`] возвращает [`SILENT`].

/// Музыки нет, только ambience (начальное состояние уровня).
pub const SILENT: i32 = 0;
/// Любой бой.
pub const LEVEL_ONE: i32 = 1;
/// Угроза боя выше `MUSIC_LEVEL_TWO_THREAT_THRESHOLD`.
pub const LEVEL_TWO: i32 = 2;
/// Угроза боя выше `MUSIC_LEVEL_THREE_THREAT_THRESHOLD`.
pub const LEVEL_THREE: i32 = 3;
/// Угроза боя выше `MUSIC_LEVEL_FOUR_THREAT_THRESHOLD` или Рогатый жнец.
pub const LEVEL_FOUR: i32 = 4;

/// `MusicLevel.INTENSITY_PER_LEVEL`.
pub const INTENSITY_PER_LEVEL: i32 = 20;

/// `SoundState.MUSIC_TRACKS`: трек уровня -> событие категории `MUSIC`.
/// Трек 2 (событие 344) в данных отсутствует — как в Java.
pub const MUSIC_TRACKS: [u32; 4] = [343, 343, 344, 345];

/// Событие `MUSIC` для soundtrack уровня (`0` — без музыки).
pub fn music_track_for_level(level: u8) -> u32 {
    MUSIC_TRACKS.get(level as usize).copied().unwrap_or(0)
}

/// Порт `MusicLevel`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MusicLevel {
    level: i32,
    intensity: i32,
}

impl MusicLevel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Запросить хотя бы указанный уровень.
    pub fn raise(&mut self, level: i32) {
        self.level = self.level.max(level);
    }

    /// Принудительно задать уровень.
    pub fn set(&mut self, level: i32) {
        self.level = level;
    }

    pub fn level(&self) -> i32 {
        self.level
    }

    /// Опубликовать запрошенный уровень как интенсивность и дать ему затухнуть.
    pub fn update(&mut self) {
        self.intensity = self.level * INTENSITY_PER_LEVEL;
        if self.level > LEVEL_ONE {
            self.level = LEVEL_ONE;
        }
    }

    /// Интенсивность 0..100, безопасна для чтения из звукового потока.
    pub fn intensity(&self) -> i32 {
        self.intensity
    }
}

/// Порт `MusicLevelState.update`: уровень музыки от того, что происходит в
/// игре. Бой с участием игрока (или его союзников) поднимает уровень один,
/// суммарная угроза врагов, которые сражаются с игроком или отбиваются от
/// него, — уровни два–четыре по порогам; Рогатый жнец сразу поднимает до
/// четвёртого.
pub struct MusicLevelState {
    thresholds: [i32; 3],
}

impl MusicLevelState {
    /// `thresholds` из `MUSIC_LEVEL_TWO/THREE/FOUR_THREAT_THRESHOLD`
    /// (по умолчанию 100/500/1500).
    pub fn new(thresholds: [i32; 3]) -> Self {
        Self { thresholds }
    }

    /// `MusicLevelState.update`, без аргументов: `is_ally`/`is_enemy` хранителя
    /// и таблица существ передаются снаружи.
    /// `creatures` — в порядке номеров существ; `attack_target` хранит номер
    /// цели (индекса в этом списке), `is_ally`/`is_enemy` — отношения
    /// хранителя-наблюдателя с игроком существа.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &self,
        level: &mut MusicLevel,
        creatures: &[(
            i16,          // ownerId
            i32,          // threat
            bool,         // CreatureAi.getCreatureState() == FIGHT
            Option<usize>, // AttackTarget.entityId как номер существа
            bool,         // флаг IS_HORNY
        )],
        is_ally: impl Fn(i16) -> bool,
        is_enemy: impl Fn(i16) -> bool,
    ) {
        let mut fighting = false;
        let mut enemies: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for (index, &(owner, _, state_fighting, target, horny)) in creatures.iter().enumerate() {
            if horny {
                level.raise(LEVEL_FOUR);
            }
            if !state_fighting {
                continue;
            }
            let Some(target_index) = target else {
                continue;
            };
            let Some(&(target_owner, _, target_fighting, _, _)) = creatures.get(target_index) else {
                continue;
            };
            if is_ally(owner) && is_enemy(target_owner) {
                fighting = true;
                // Как в DK II: к угрозе идут только враги, что отбиваются.
                if target_fighting {
                    enemies.insert(target_index);
                }
            } else if is_enemy(owner) && is_ally(target_owner) {
                fighting = true;
                enemies.insert(index);
            }
        }
        if fighting {
            level.raise(LEVEL_ONE + self.threat_level(&enemies, creatures));
        }
    }

    fn threat_level(
        &self,
        enemies: &std::collections::HashSet<usize>,
        creatures: &[(i16, i32, bool, Option<usize>, bool)],
    ) -> i32 {
        let threat: i32 = enemies
            .iter()
            .filter_map(|&index| creatures.get(index))
            .map(|creature| creature.1)
            .sum();
        let mut level = 0;
        while level < self.thresholds.len() && threat >= self.thresholds[level] {
            level += 1;
        }
        level as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_silent() {
        let mut level = MusicLevel::new();
        level.update();
        assert_eq!(level.intensity(), 0);
    }

    #[test]
    fn highest_request_wins_and_decays_to_level_one() {
        let mut level = MusicLevel::new();
        level.raise(LEVEL_THREE);
        level.raise(LEVEL_TWO);
        level.update();
        assert_eq!(level.intensity(), 60);
        level.update();
        assert_eq!(level.intensity(), 20);
        level.update();
        assert_eq!(level.intensity(), 20);
    }

    #[test]
    fn only_set_silences_the_music() {
        let mut level = MusicLevel::new();
        level.raise(LEVEL_FOUR);
        level.update();
        assert_eq!(level.intensity(), 80);
        level.set(SILENT);
        level.update();
        assert_eq!(level.intensity(), 0);
    }

    #[test]
    fn music_tracks_match_sound_state() {
        assert_eq!(music_track_for_level(0), 343);
        assert_eq!(music_track_for_level(1), 343);
        assert_eq!(music_track_for_level(2), 344);
        assert_eq!(music_track_for_level(3), 345);
        assert_eq!(music_track_for_level(4), 0);
    }
}
