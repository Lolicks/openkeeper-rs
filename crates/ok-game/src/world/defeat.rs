//! Фундамент `KeeperDefeatSystem` (OpenKeeper, GPL-3.0-or-later).
//!
//! При уничтожении Сердца Подземелья хранитель помечается побеждённым
//! (`HealthSystem::remove_object`), после чего его земля уходит нейтралу:
//! ownable-тайлы становятся разрушенной местностью, комнаты (кроме Сердца)
//! меняют владельца на `NEUTRAL_PLAYER_ID`.
//!
//! Уничтожение Сердца: `heartDestroyed` (`getKiller` + `setDestroyed`),
//! `ruinHeartRoom` (золото/вместимость и разрушение комнаты) и `abandonLand`.
//! `sendCreaturesAway` (Java KeeperDefeatSystem.java:262-304) выполняется
//! через 5 «ходов» (секунд) после поражения: рабочие получают урон, равный
//! здоровью, прочие уходят из подземелья. `lastKeeperWins` проверяет
//! последнего выжившего (`checkLastKeeperStanding`), иначе последнее Сердце
//! оставляет Portal Gem (object 28).
//!
//! Итог хранителя фиксируется через `Keeper::claim_result_with`.
//! Обычные существа побеждённого идут к порталу и падают только у входа;
//! без портала остаются в мире и ищут выход после блуждания.

use ok_assets::kwd::lev_flag;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::KwdFile;

use super::{CreatureCondition, World, WorldCreatureId, NEUTRAL_PLAYER_ID};
use crate::keeper::{GOOD_PLAYER_ID, KEEPER1_ID};
use crate::navigation::JavaRandom;
use crate::world::research_work::AiState;
use crate::world::MoodTask;

/// Порт `KwdFile.ROOM_DUNGEON_HEART_ID`.
const ROOM_DUNGEON_HEART_ID: u8 = 5;

/// Порт `KeeperDefeatSystem.OBJECT_PORTAL_GEM_ID`.
const OBJECT_PORTAL_GEM_ID: u8 = 28;

/// Порт `KeeperDefeatSystem.TURNS_BEFORE_CREATURES_GO`.
const TURNS_BEFORE_CREATURES_GO: f64 = 5.0;

/// Порт компонента `KeeperDefeated` (`game.component.KeeperDefeated`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeeperDefeated {
    pub player_id: u8,
    /// Игровое время поражения (`gameTimer.getGameTime()`).
    pub time: f64,
    /// Существ побеждённого больше нет: обрабатывать нечего.
    pub creatures_gone: bool,
}

impl World {
    /// Компонент `KeeperDefeated` хранителя, если Сердце уже уничтожено.
    pub fn keeper_defeated(&self, player_id: u8) -> Option<&KeeperDefeated> {
        self.defeats.get(&player_id)
    }

    /// Порт параметра `lastKeeperWins` конструктора `KeeperDefeatSystem`.
    /// `GameLoopManager` передаёт `true`, когда игра идёт из лобби; в порте
    /// значение по умолчанию — false. Лобби задаёт его явно.
    pub fn last_keeper_wins(&self) -> bool {
        self.last_keeper_wins
    }

    pub fn set_last_keeper_wins(&mut self, last_keeper_wins: bool) {
        self.last_keeper_wins = last_keeper_wins;
    }

    /// Порт `KeeperDefeatSystem.processTick` (Java KeeperDefeatSystem.java:
    /// 119-154) в части `KeeperDefeated`: раз в такт, начиная с
    /// `(TURNS_BEFORE_CREATURES_GO - 0.5) / ticksPerSec` после поражения,
    /// существа побеждённого хранителя уводятся из мира. Когда уходить
    /// больше некому, ставится `creaturesGone`.
    ///
    /// Вызывать после `HealthSystem` (`tick_health`) и до `DeathSystem`
    /// (`tick_death`), как в `GameLoopManager`.
    pub fn tick_defeat(&mut self, kwd: &KwdFile, time: f64) {
        let delay = (TURNS_BEFORE_CREATURES_GO - 0.5) / f64::from(self.logic_ticks_per_second());
        let due: Vec<u8> = self
            .defeats
            .values()
            .filter(|defeat| !defeat.creatures_gone && time - defeat.time >= delay)
            .map(|defeat| defeat.player_id)
            .collect();
        for player_id in due {
            // Java's Owner + CreatureComponent set includes corpses,
            // unconscious creatures and those still falling into a portal.
            if self.creatures.iter().any(|c| c.owner_id == player_id && !c.removed) {
                self.send_creatures_away(kwd, player_id, time);
            } else if let Some(defeat) = self.defeats.get_mut(&player_id) {
                defeat.creatures_gone = true;
            }
        }
    }

    /// Keep non-workers in the world until they reach a portal; without
    /// one, retry after wandering. This is distinct from the actual portal
    /// fall emitted by Leave.executeTask after arriving.
    fn send_creatures_away(&mut self, kwd: &KwdFile, player_id: u8, time: f64) {
        let mut workers = Vec::new();
        let mut leaving = Vec::new();
        for (index, creature) in self.creatures.iter().enumerate() {
            if creature.owner_id != player_id || creature.removed {
                continue;
            }
            // Java: `CreatureImprisoned` проверяется до ветки рабочего.
            if creature.imprisoned {
                continue;
            }
            if creature.worker {
                if creature.health.is_some_and(|health| health.current > 0) {
                    workers.push((WorldCreatureId(index), creature.health.unwrap().current));
                }
                continue;
            }
            if creature.hand_carried
                || creature.tortured
                || creature.condition != CreatureCondition::Mobile
                || creature.falling || creature.fall_recovery.is_some()
                || creature.hauled_by.is_some() || creature.slap_started_at.is_some()
                || matches!(creature.ai_state, Some(
                    AiState::EnteringDungeon | AiState::Stunned | AiState::MeleeAttack
                    | AiState::CastSpell | AiState::Chicken
                ))
                || (creature.ai_state == Some(AiState::Wander) && !creature.stopped_or_at_walk_end())
                || creature.mood_work.is_some_and(|work| matches!(work.task, MoodTask::Leave { .. }))
            {
                continue;
            }
            leaving.push(WorldCreatureId(index));
        }
        // `EntityController.setDamage` копится в `Damage` до `HealthSystem`.
        for (id, health) in workers {
            self.set_damage(id, health);
        }
        let mut rng = JavaRandom::new((time.to_bits().rotate_right(22) ^ u64::from(player_id)) as i64);
        for id in leaving {
            let creature = &mut self.creatures[id.0];
            creature.exit_state();
            creature.clear_tasks();
            creature.stop_navigation();
            creature.ai_state = Some(AiState::Wander);
            creature.recorded_state = Some(AiState::Wander);
            creature.state_started_at = time;
            if self.assign_leave_task(kwd, id, false) {
                let creature = &mut self.creatures[id.0];
                creature.ai_state = Some(AiState::Work);
                creature.recorded_state = Some(AiState::Work);
                if let Some(work) = creature.mood_work {
                    self.navigate_to_mood_work(kwd, id, work, time);
                }
            } else {
                self.navigate_to_random_point(kwd, id, time, &mut rng);
            }
        }
    }

    /// Порт `KeeperDefeatSystem.heartDestroyed` (Java KeeperDefeatSystem.java:
    /// 176-195). `killer_id` — владелец атакующего Сердце, 0 если неизвестен
    /// (`getKiller`, строки 204-213). Как и в Java, повторное уничтожение
    /// уже побеждённого хранителя ничего не делает.
    ///
    /// Время поражения берётся из `HealthSystem.timeElapsed` — того же
    /// тикового счётчика, что и `gameTimer.getGameTime()` в Java.
    pub(super) fn heart_destroyed(&mut self, kwd: &KwdFile, owner_id: u8, killer_id: u8) {
        let time = self.game_time;
        self.heart_destroyed_at(kwd, owner_id, killer_id, time);
    }

    fn heart_destroyed_at(
        &mut self,
        kwd: &KwdFile,
        owner_id: u8,
        killer_id: u8,
        time: f64,
    ) {
        // Java: `keeper == null || keeper.isDestroyed()` — выход.
        let Some(keeper) = self.keeper(owner_id) else {
            return;
        };
        if keeper.is_destroyed() {
            return;
        }
        let keeper_is_ai = Self::keeper_is_ai(keeper, self.last_keeper_wins);
        // `getKiller` возвращает 0, если внешнего атакующего нет.
        let killer_id = if killer_id == owner_id { 0 } else { killer_id };
        if let Some(keeper) = self.research.keeper_mut(owner_id) {
            keeper.set_destroyed(i16::from(killer_id));
        }
        if !keeper_is_ai { self.claim_level_result(kwd, owner_id, false); }
        // `entityData.setComponent(..., KeeperDefeated(playerId, time, false))`.
        self.defeats.insert(
            owner_id,
            KeeperDefeated {
                player_id: owner_id,
                time,
                creatures_gone: false,
            },
        );
        // Keeper.isDestroyed виден правилам захвата (`MapInformation`).
        self.set_player_destroyed(owner_id, true);
        // Java: `ruinHeartRoom`, затем `abandonLand`.
        self.ruin_heart_room(kwd, owner_id);
        self.abandon_land(kwd, owner_id);
        if self.last_keeper_wins {
            self.check_last_keeper_standing(kwd);
        } else {
            self.check_portal_gem(kwd, owner_id);
        }
    }

    /// Порт `KeeperDefeatSystem.getKeepersStanding` (Java
    /// KeeperDefeatSystem.java:363-375): хранители (`id >= KEEPER1_ID`),
    /// чьи Сердца ещё целы.
    fn keepers_standing(&self) -> Vec<u8> {
        self.players
            .iter()
            .copied()
            .filter(|&player_id| {
                i16::from(player_id) >= KEEPER1_ID
                    && self.keeper(player_id).is_some_and(|keeper| !keeper.is_destroyed())
            })
            .collect()
    }

    /// Порт `KeeperDefeatSystem.checkLastKeeperStanding` (Java
    /// KeeperDefeatSystem.java:306-336). Победа отдаётся только когда
    /// оставшиеся хранители не считают друг друга врагами (союз взаимный);
    /// иначе игра продолжается.
    fn check_last_keeper_standing(&mut self, kwd: &KwdFile) {
        let standing = self.keepers_standing();
        if standing.is_empty() {
            return;
        }
        for (index, &keeper_id) in standing.iter().enumerate() {
            let Some(keeper) = self.keeper(keeper_id) else { continue };
            for &other_id in &standing[index + 1..] {
                let Some(other) = self.keeper(other_id) else { continue };
                if keeper.is_enemy(i16::from(other_id)) || other.is_enemy(i16::from(keeper_id)) {
                    return;
                }
            }
        }
        for keeper_id in standing {
            self.claim_level_result(kwd, keeper_id, true);
        }
    }

    /// Порт `KeeperDefeatSystem.checkPortalGem` (Java KeeperDefeatSystem.java:
    /// 338-351): если на уровне включён `HEART_MAKES_GEM` и это был
    /// последний вражеский хранитель, на тайле его Сердца появляется
    /// Portal Gem (object 28) героев.
    fn check_portal_gem(&mut self, kwd: &KwdFile, keeper_id: u8) {
        if !self.is_heart_making_gem(kwd, keeper_id) || self.keepers_standing().len() > 1 {
            return;
        }
        let Some((x, y)) = self
            .keeper(keeper_id)
            .and_then(|keeper| keeper.dungeon_heart_location())
        else {
            return;
        };
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return;
        };
        self.load_portal_gem(kwd, (x, y));
    }

    /// Порт `KeeperDefeatSystem.isHeartMakingGem` (Java KeeperDefeatSystem.java:
    /// 353-357).
    fn is_heart_making_gem(&self, kwd: &KwdFile, keeper_id: u8) -> bool {
        let heart_makes_gem = kwd
            .level
            .as_ref()
            .is_some_and(|level| level.lvl_flags & lev_flag::HEART_MAKES_GEM != 0);
        heart_makes_gem
            && self
                .keeper(keeper_id)
                .is_some_and(|keeper| Self::keeper_is_ai(keeper, self.last_keeper_wins))
            && self
                .keeper(keeper_id)
                .is_some_and(|keeper| keeper.dungeon_heart_location().is_some())
    }

    /// Порт `KeeperDefeatSystem.isAi` (Java KeeperDefeatSystem.java:359-361).
    fn keeper_is_ai(keeper: &crate::keeper::Keeper, last_keeper_wins: bool) -> bool {
        if last_keeper_wins {
            return keeper.is_ai();
        }
        keeper.player().is_some_and(|player| player.ai)
    }

    /// Порт `ObjectsController.loadObject` в объёме Portal Gem: новый объект
    /// на тайле Сердца, владелец — герои (`Player.GOOD_PLAYER_ID`).
    pub(crate) fn load_portal_gem(&mut self, kwd: &KwdFile, tile: (u16, u16)) {
        let position = [
            f32::from(tile.0),
            super::object_position_y(OBJECT_PORTAL_GEM_ID),
            f32::from(tile.1),
        ];
        self.place_level_gem(kwd, OBJECT_PORTAL_GEM_ID, GOOD_PLAYER_ID as u8, position);
    }

    pub(crate) fn place_level_gem(&mut self, kwd: &KwdFile, object_id: u8, owner: u8, position: [f32; 3]) -> super::WorldObjectId {
        let id = super::WorldObjectId(self.objects.len());
        self.objects.push(Some(super::WorldObject {
            object_id,
            owner_id: owner,
            position,
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: super::object_health(kwd, object_id),
            damage: 0,
            regeneration: super::object_regeneration(kwd, object_id),
            regeneration_time: None,
            decay: None,
        }));
        if let Some((x, y)) = crate::movement::position_tile([position[0], position[2]]) {
            self.mark_dirty(kwd, x, y);
        }
        id
    }
    /// Порт `MapController.alterTerrain`: владелец ставится до смены
    /// местности (`changeTerrain` сам делает нейтральным не-ownable тайл),
    /// затем тайл метится изменённым.
    pub fn alter_terrain(
        &mut self,
        kwd: &KwdFile,
        x: u16,
        y: u16,
        terrain_id: u8,
        player_id: u8,
    ) {
        if player_id != 0 {
            if let Some(tile) = self.tile_mut(x, y) {
                tile.owner_id = player_id;
            }
        }
        self.change_terrain(kwd, x, y, terrain_id);
        self.mark_dirty(kwd, x, y);
        // `MapController.notifyTileChange` -> `FogOfWarController
        // .onTileOwnerChanged`.
        self.on_tile_owner_changed(&[(x, y)]);
    }

    /// Порт `KeeperDefeatSystem.abandonLand` (Java KeeperDefeatSystem.java:238-260).
    ///
    /// Для каждого тайла побеждённого: ownable-местность превращается в
    /// `destroyedTypeTerrainId`, владелец — нейтрал; комнаты этого игрока,
    /// кроме Сердца Подземелья, переходят нейтралу.
    pub fn abandon_land(&mut self, kwd: &KwdFile, keeper_id: u8) {
        // Координаты снимаются заранее: ниже мир меняется.
        let tiles: Vec<(u16, u16, u8, Option<u32>)> = self
            .tiles
            .iter()
            .filter(|tile| tile.owner_id == keeper_id)
            .map(|tile| (tile.x, tile.y, tile.terrain_id, tile.room_id))
            .collect();

        let mut rooms: Vec<u32> = Vec::new();
        for (x, y, terrain_id, room_id) in tiles {
            if let Some(room_index) = room_id {
                // Сердце Подземелья пропускается: в Java его руинит
                // `ruinHeartRoom` до `abandonLand`.
                if self.rooms[room_index as usize].room_id != ROOM_DUNGEON_HEART_ID
                    && !rooms.contains(&room_index)
                {
                    rooms.push(room_index);
                }
                continue;
            }
            let Some(terrain) = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&terrain_id)) else {
                continue;
            };
            let terrain_id = if terrain.has_flag(terrain_flag::OWNABLE) {
                terrain.destroyed_type_terrain_id
            } else {
                terrain.terrain_id
            };
            self.alter_terrain(kwd, x, y, terrain_id, NEUTRAL_PLAYER_ID);
        }

        for room_index in rooms {
            self.transfer_room(kwd, room_index, NEUTRAL_PLAYER_ID);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{room_flag, GameObject, Player, Room, TileConstruction};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{ObjectThing, Thing};
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::world::OBJECT_HEART_ID;

    const PLAYER: u8 = 3;
    const KILLER: u8 = 4;
    const LAND: u8 = 1;
    const ROOM_TERRAIN: u8 = 2;
    const HEART_TERRAIN: u8 = 3;
    const ROCK: u8 = 4;

    fn terrain(terrain_id: u8, flags: u32, destroyed: u8) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            destroyed_type_terrain_id: destroyed,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    fn room(room_id: u8, terrain_id: u8) -> Room {
        Room {
            room_id,
            terrain_id,
            // `RoomControllerFactory` делает Сердце `FiveByFiveRotated`.
            tile_construction: if room_id == ROOM_DUNGEON_HEART_ID {
                TileConstruction::FiveByFiveRotated
            } else {
                TileConstruction::Normal
            },
            flags: room_flag::PLACEABLE_ON_LAND,
            ..Room::default()
        }
    }

    fn set_var(kwd: &mut KwdFile, kind: MiscType, value: f32) {
        let variable_id = kind.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value,
                ..Default::default()
            },
        );
    }

    /// Карта 5×3: комната Сердца 3×3 слева, обычная комната-колонка и путь.
    fn land_kwd() -> KwdFile {
        let mut tiles = Vec::new();
        for _ in 0..3i32 {
            for x in 0..5i32 {
                let (terrain_id, player_id) = match x {
                    0..=2 => (HEART_TERRAIN, PLAYER),
                    3 => (ROOM_TERRAIN, PLAYER),
                    _ => (LAND, PLAYER),
                };
                tiles.push(Tile {
                    terrain_id,
                    player_id,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }
        let terrains: BTreeMap<u8, Terrain> = [
            (
                LAND,
                terrain(
                    LAND,
                    terrain_flag::OWNABLE | terrain_flag::ATTACKABLE,
                    ROCK,
                ),
            ),
            (
                ROOM_TERRAIN,
                terrain(
                    ROOM_TERRAIN,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                    ROCK,
                ),
            ),
            (
                HEART_TERRAIN,
                terrain(
                    HEART_TERRAIN,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                    ROCK,
                ),
            ),
            (
                ROCK,
                terrain(
                    ROCK,
                    terrain_flag::SOLID | terrain_flag::ATTACKABLE,
                    ROCK,
                ),
            ),
        ]
        .into_iter()
        .collect();
        let rooms_by_terrain: BTreeMap<u8, Room> = [
            (ROOM_TERRAIN, room(7, ROOM_TERRAIN)),
            (HEART_TERRAIN, room(ROOM_DUNGEON_HEART_ID, HEART_TERRAIN)),
        ]
        .into_iter()
        .collect();
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 5,
                height: 3,
                tiles,
            }),
            terrain_tiles: Some(terrains),
            rooms: Some(rooms_by_terrain.clone()),
            rooms_by_terrain_id: Some(rooms_by_terrain),
            objects: Some(
                [(
                    OBJECT_HEART_ID,
                    GameObject {
                        object_id: OBJECT_HEART_ID,
                        hp: 100,
                        ..GameObject::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            ..KwdFile::default()
        };
        // Сердце: `ObjectsController.loadObject` берёт здоровье из переменной.
        set_var(&mut kwd, MiscType::DungeonHeartObjectHealth, 100.0);
        kwd
    }

    /// Карта 3×3 с полом и одним объектом с `hp = 50` в центре.
    fn object_kwd() -> KwdFile {
        let tiles = (0..9)
            .map(|_| Tile {
                terrain_id: LAND,
                player_id: PLAYER,
                bridge: BridgeTerrainType::None,
                unknown: 0,
            })
            .collect();
        KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: 3,
                height: 3,
                tiles,
            }),
            terrain_tiles: Some(
                [(
                    LAND,
                    terrain(LAND, terrain_flag::OWNABLE, ROCK),
                )]
                .into_iter()
                .collect(),
            ),
            objects: Some(
                [(
                    50,
                    GameObject {
                        object_id: 50,
                        hp: 50,
                        ..GameObject::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            things: Some(vec![Thing::Object(ObjectThing {
                object_id: 50,
                player_id: PLAYER,
                pos_x: 1,
                pos_y: 1,
                ..ObjectThing::default()
            })]),
            ..KwdFile::default()
        }
    }

    #[test]
    fn object_health_is_applied_on_the_next_health_tick() {
        let kwd = object_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = world
            .objects()
            .find(|(_, object)| object.object_id == 50)
            .expect("object")
            .0;
        assert_eq!(world.object(id).unwrap().health.unwrap().current, 50);

        // Урон копится в `Damage`, как в оригинале, до ближайшего тика.
        assert!(world.damage_object(id, 20));
        assert_eq!(world.object(id).unwrap().health.unwrap().current, 50);
        world.tick_health(&kwd, 0.0, 0.0);
        assert_eq!(world.object(id).unwrap().health.unwrap().current, 30);

        // Не-существо удаляется сразу, как `processHealthDepleted`.
        assert!(world.damage_object(id, 30));
        world.tick_health(&kwd, 0.01, 0.01);
        assert!(world.object(id).is_none());
    }

    /// E21/E22: смерть Сердца помечает хранителя побеждённым с известным
    /// убийцей, руинит комнату Сердца и снимает её хранилище из реестра.
    #[test]
    fn destroyed_heart_marks_its_keeper_destroyed_by_the_attacker() {
        let kwd = land_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let heart = world
            .objects()
            .find(|(_, object)| object.object_id == OBJECT_HEART_ID)
            .expect("heart")
            .0;
        let heart_room = world.tile(1, 1).unwrap().room_id.expect("heart room");
        assert_eq!(world.object(heart).unwrap().health.unwrap().current, 100);
        assert!(!world.player_is_destroyed(PLAYER));
        assert!(world.treasury(heart_room).is_some());

        assert!(world.damage_object_by(heart, 100, KILLER));
        world.tick_health(&kwd, 0.0, 0.0);

        assert!(world.object(heart).is_none());
        assert!(world.player_is_destroyed(PLAYER));
        let keeper = world.keeper(PLAYER).expect("keeper");
        assert!(keeper.is_destroyed());
        assert_eq!(keeper.killer_id(), i16::from(KILLER));
        // E21: `claimResult` уже вызван при поражении, повторно — false.
        assert!(!world
            .research
            .keeper_mut(PLAYER)
            .expect("keeper")
            .claim_result());
        // `ruinHeartRoom`: комната разрушена, её хранилище снято.
        assert!(world.rooms[heart_room as usize].destroyed);
        assert!(world.treasury(heart_room).is_none());
        assert_eq!(world.gold_max(PLAYER), 0);
    }

    #[test]
    fn abandoned_land_and_rooms_become_neutral() {
        let kwd = land_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let room_index = world.tile(3, 1).unwrap().room_id.expect("room");

        world.abandon_land(&kwd, PLAYER);

        // Путь: ownable-местность превращается в destroyed-тип, владелец нейтрал.
        let path = world.tile(4, 1).unwrap();
        assert_eq!(path.owner_id, NEUTRAL_PLAYER_ID);
        assert_eq!(path.terrain_id, ROCK);

        // Обычная комната переходит нейтралу.
        assert_eq!(world.tile(3, 1).unwrap().owner_id, NEUTRAL_PLAYER_ID);
        assert_eq!(world.rooms[room_index as usize].owner_id, NEUTRAL_PLAYER_ID);

        // Комнату Сердца Java пропускает (её руинит `ruinHeartRoom`).
        assert_eq!(world.tile(1, 1).unwrap().owner_id, PLAYER);
    }

    fn player(id: u8, ai: bool) -> Player {
        Player {
            player_id: id,
            ai,
            ..Player::default()
        }
    }

    /// E23: поражение записывается в `KeeperDefeated`, через 5 «ходов»
    /// рабочие получают смертельный урон, прочие уходят; после этого
    /// ставится `creaturesGone`.
    #[test]
    fn defeated_keeper_loses_creatures_after_five_turns() {
        let kwd = land_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        world.push_test_creature([0.0, 0.0], PLAYER, true, true);
        world.push_test_creature([4.0, 0.0], PLAYER, false, true);
        let heart = world
            .objects()
            .find(|(_, object)| object.object_id == OBJECT_HEART_ID)
            .expect("heart")
            .0;

        assert!(world.damage_object_by(heart, 100, KILLER));
        world.tick_health(&kwd, 0.0, 0.0);

        let defeat = *world.keeper_defeated(PLAYER).expect("defeat");
        assert_eq!(defeat.player_id, PLAYER);
        assert!(!defeat.creatures_gone);
        world.tick_defeat(&kwd, 0.0);
        assert!(!world.keeper_defeated(PLAYER).unwrap().creatures_gone);

        // 4.5 / 30 тактов — задержка Java; берём с запасом.
        world.tick_defeat(&kwd, 1.0);
        let worker = world
            .creatures()
            .map(|(_, creature)| creature)
            .find(|creature| creature.owner_id == PLAYER && creature.worker)
            .expect("worker");
        assert_eq!(worker.damage(), Some(100));
        let other = world
            .creatures()
            .map(|(_, creature)| creature)
            .find(|creature| creature.owner_id == PLAYER && !creature.worker)
            .expect("other");
        assert!(!other.is_falling());
        assert_eq!(other.ai_state(), Some(AiState::Wander));
        assert!(!world.keeper_defeated(PLAYER).unwrap().creatures_gone);

        // No portal: even after worker damage the wanderer stays in the
        // keeper's entity set, so the defeat continues to be processed.
        world.tick_health(&kwd, 1.0, 1.0);
        world.tick_defeat(&kwd, 1.1);
        assert!(!world.keeper_defeated(PLAYER).unwrap().creatures_gone);
        let remaining: Vec<_> = world.creatures().map(|(id, _)| id).collect();
        for id in remaining { world.remove_creature(&kwd, id); }
        world.tick_defeat(&kwd, 1.2);
        assert!(world.keeper_defeated(PLAYER).unwrap().creatures_gone);
    }

    /// `KeeperDefeatSystem.sendCreaturesAway`: пленные и пытаемые остаются,
    /// пленный рабочий не получает смертельный урон (`CreatureImprisoned`
    /// проверяется до ветки рабочего, `TORTURED` входит в `LEFT_ALONE`).
    #[test]
    fn send_creatures_away_leaves_imprisoned_and_tortured_alone() {
        let kwd = land_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let imprisoned = world.push_test_creature([0.0, 0.0], PLAYER, false, true);
        let tortured = world.push_test_creature([1.0, 0.0], PLAYER, false, true);
        let free = world.push_test_creature([2.0, 0.0], PLAYER, false, true);
        let imprisoned_worker = world.push_test_creature([3.0, 0.0], PLAYER, true, true);
        world.creatures[imprisoned.0].imprisoned = true;
        world.creatures[tortured.0].tortured = true;
        world.creatures[imprisoned_worker.0].imprisoned = true;

        world.send_creatures_away(&kwd, PLAYER, 1.0);

        assert!(!world.creatures[imprisoned.0].falling);
        assert!(!world.creatures[tortured.0].falling);
        assert!(!world.creatures[free.0].falling);
        assert_eq!(world.creature(free).unwrap().ai_state(), Some(AiState::Wander));
        assert_eq!(world.creatures[imprisoned_worker.0].damage, None);
    }

    #[test]
    fn defeated_creature_walks_to_a_portal_instead_of_falling_in_place() {
        use ok_assets::kwd::catalog::TileConstruction;
        let mut kwd = land_kwd();
        kwd.rooms_by_terrain_id.as_mut().unwrap().get_mut(&ROOM_TERRAIN).unwrap()
            .tile_construction = TileConstruction::ThreeByThree;
        kwd.rooms.as_mut().unwrap().get_mut(&ROOM_TERRAIN).unwrap()
            .tile_construction = TileConstruction::ThreeByThree;
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let creature = world.push_test_creature([4.0, 1.0], PLAYER, false, true);

        world.send_creatures_away(&kwd, PLAYER, 1.0);
        let creature = world.creature(creature).unwrap();
        assert_eq!(creature.ai_state(), Some(AiState::Work));
        assert!(!creature.is_falling());
        assert!(creature.mood_work.is_some_and(|work| matches!(work.task, MoodTask::Leave { .. })));
    }

    #[test]
    fn defeat_waits_for_unconscious_and_falling_entities_to_leave() {
        let kwd = land_kwd();
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let unconscious = world.push_test_creature([4.0, 1.0], PLAYER, false, true);
        let falling = world.push_test_creature([4.0, 1.0], PLAYER, false, true);
        world.creatures[unconscious.0].condition = CreatureCondition::Unconscious;
        world.creatures[falling.0].falling = true;
        world.defeats.insert(PLAYER, KeeperDefeated { player_id: PLAYER, time: 0.0, creatures_gone: false });

        world.tick_defeat(&kwd, 1.0);
        assert!(!world.keeper_defeated(PLAYER).unwrap().creatures_gone);
        world.creatures[unconscious.0].condition = CreatureCondition::Mobile;
        world.tick_defeat(&kwd, 2.0);
        assert_eq!(world.creature(unconscious).unwrap().ai_state(), Some(AiState::Wander));
        assert!(!world.keeper_defeated(PLAYER).unwrap().creatures_gone);
    }

    /// E23: lastKeeperWins — последний выживший хранитель получает результат.
    #[test]
    fn last_keeper_standing_wins_in_skirmish() {
        let mut kwd = land_kwd();
        kwd.players = Some(
            [(PLAYER, player(PLAYER, false)), (KILLER, player(KILLER, false))]
                .into_iter()
                .collect(),
        );
        let mut world = World::new(&kwd, &[PLAYER, KILLER]).expect("world");
        world.set_last_keeper_wins(true);
        let heart = world
            .objects()
            .find(|(_, object)| object.object_id == OBJECT_HEART_ID)
            .expect("heart")
            .0;

        assert!(world.damage_object_by(heart, 100, KILLER));
        world.tick_health(&kwd, 0.0, 0.0);

        assert!(world.player_is_destroyed(PLAYER));
        assert!(!world.keeper(KILLER).unwrap().is_destroyed());
        assert_eq!(world.game_result(KILLER), crate::world::GameResult::Won);
        assert_eq!(world.keeper(PLAYER).unwrap().claimed_result(), Some(false));
        // `endGame(keeperId, true)` -> `claimResult` уже вызван победителю.
        assert!(!world
            .research
            .keeper_mut(KILLER)
            .expect("winner")
            .claim_result());
    }

    #[test]
    fn skirmish_rewards_every_survivor_only_for_a_mutual_alliance() {
        use crate::world::GameResult;
        for mutual in [false, true] {
            let kwd = land_kwd();
            let mut world = World::new(&kwd, &[PLAYER, KILLER, 5]).unwrap();
            world.set_last_keeper_wins(true);
            world.keeper_mut(KILLER).unwrap().create_alliance(5);
            if mutual {
                world.keeper_mut(5).unwrap().create_alliance(i16::from(KILLER));
            }
            world.heart_destroyed(&kwd, PLAYER, KILLER);
            let expected = if mutual { GameResult::Won } else { GameResult::None };
            assert_eq!(world.game_result(KILLER), expected);
            assert_eq!(world.game_result(5), expected);
        }
    }

    /// E24: захват комнаты Сердца заполняет `dungeon_heart_location` нового
    /// владельца (`PlayerRoomControl.onCaptured` -> `onBuild`).
    #[test]
    fn captured_heart_sets_dungeon_heart_location() {
        let mut kwd = land_kwd();
        kwd.players = Some(
            [(PLAYER, player(PLAYER, false)), (KILLER, player(KILLER, false))]
                .into_iter()
                .collect(),
        );
        let mut world = World::new(&kwd, &[PLAYER, KILLER]).expect("world");
        let heart_room = world.tile(1, 1).unwrap().room_id.expect("heart room");

        // Загрузка: местоположение уже известно владельцу Сердца.
        assert_eq!(
            world.keeper(PLAYER).unwrap().dungeon_heart_location(),
            Some((1, 1))
        );
        assert_eq!(
            world.keeper(KILLER).unwrap().dungeon_heart_location(),
            None
        );

        world.transfer_room(&kwd, heart_room, KILLER);

        assert_eq!(
            world.keeper(KILLER).unwrap().dungeon_heart_location(),
            Some((1, 1))
        );
    }

    #[test]
    fn lobby_players_not_map_flags_select_last_keeper_wins() {
        let mut kwd = land_kwd();
        kwd.players = Some(
            [(PLAYER, player(PLAYER, false)), (KILLER, player(KILLER, true))]
                .into_iter()
                .collect(),
        );
        kwd.level.as_mut().unwrap().lvl_flags |= ok_assets::kwd::lev_flag::IS_SKIRMISH_LEVEL;
        assert!(!World::new(&kwd, &[PLAYER, KILLER]).unwrap().last_keeper_wins());
        kwd.level.as_mut().unwrap().lvl_flags &= !ok_assets::kwd::lev_flag::IS_SKIRMISH_LEVEL;
        assert!(World::skirmish(&kwd, &format!("{KILLER}:0")).unwrap().last_keeper_wins());
    }

    /// E23: без lastKeeperWins последнее вражеское Сердце оставляет Portal
    /// Gem (object 28) героев на своём тайле.
    #[test]
    fn last_ai_heart_spawns_portal_gem() {
        let mut kwd = land_kwd();
        kwd.players = Some(
            [(PLAYER, player(PLAYER, true)), (KILLER, player(KILLER, false))]
                .into_iter()
                .collect(),
        );
        kwd.level.as_mut().unwrap().lvl_flags |= ok_assets::kwd::lev_flag::HEART_MAKES_GEM;
        if let Some(objects) = kwd.objects.as_mut() {
            objects.insert(
                28,
                GameObject {
                    object_id: 28,
                    ..GameObject::default()
                },
            );
        }
        let mut world = World::new(&kwd, &[PLAYER, KILLER]).expect("world");
        assert!(!world.last_keeper_wins());
        let heart_tile = world
            .keeper(PLAYER)
            .unwrap()
            .dungeon_heart_location()
            .expect("heart location");
        let heart = world
            .objects()
            .find(|(_, object)| object.object_id == OBJECT_HEART_ID)
            .expect("heart")
            .0;

        assert!(world.damage_object_by(heart, 100, KILLER));
        world.tick_health(&kwd, 0.0, 0.0);

        let gem = world
            .objects()
            .find(|(_, object)| object.object_id == 28)
            .expect("portal gem")
            .1;
        assert_eq!(gem.owner_id, GOOD_PLAYER_ID as u8);
        let gem_tile = crate::movement::position_tile([gem.position[0], gem.position[2]]);
        assert_eq!(gem_tile, Some((heart_tile.0 as u16, heart_tile.1 as u16)));
    }
}
