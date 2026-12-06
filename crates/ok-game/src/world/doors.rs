//! Состояние дверей для `DoorsController` и `PositionSystem`.

use std::collections::HashMap;

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::KwdFile;

use super::{GameEvent, GameEventType, World};
use crate::movement::Health;
use crate::navigation::{offset, Point, CARDINAL};

const LOCKED: u8 = 1;
const BLUEPRINT: u8 = 2;
const IS_BARRICADE: u32 = 0x0040;

/// Ссылка на дверь не переиспользуется после её удаления.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorldDoorId(usize);

#[derive(Debug, Clone, Copy)]
enum Support {
    EastWest,
    NorthSouth,
    Free,
}

impl Support {
    fn stands(self, world: &World, kwd: &KwdFile, point: Point) -> bool {
        let walls = match self {
            Self::EastWest => [(-1, 0), (1, 0)],
            Self::NorthSouth => [(0, -1), (0, 1)],
            Self::Free => return true,
        };
        walls.into_iter().all(|(dx, dy)| {
            offset(point, dx, dy)
                .and_then(|(x, y)| world.tile(x, y))
                .is_some_and(|tile| World::has_flag(kwd, tile.terrain_id, terrain_flag::SOLID))
        })
    }
}

#[derive(Debug)]
pub struct WorldDoor {
    pub point: Point,
    pub door_id: u8,
    pub owner_id: u8,
    pub locked: bool,
    pub blueprint: bool,
    /// Порт компонента `Health`: у чертежа его нет (`DoorsController.loadDoor`
    /// вызывает `setBuilt` только для построенной двери). `maximum` — из
    /// каталога `Door.health`.
    pub health: Option<Health>,
    /// `Door.healthGain`: `Regeneration.ownLandHealthIncrease`.
    pub health_gain: i32,
    /// Каталог `Door.health`: из него создаётся `Health` при постройке.
    build_health: i32,
    /// Порт `Regeneration.timeOnOwnLand`: последняя целая секунда на своей
    /// земле; `None` — счётчик сброшен.
    regeneration_time: Option<f64>,
    /// `Damage`: накопленный урон, который применит `HealthSystem`.
    damage: i32,
    /// Дверь не поворачивается, когда теряет стену с одной из сторон.
    support: Support,
    /// Порт `DoorsController.loadDoor`: поворот модели по стенам
    /// (`0` — восток-запад, `-HALF_PI` — север-юг). Считается по стенам
    /// ДО проверки `IS_BARRICADE`, поэтому баррикада тоже получает поворот.
    rotation: f32,
}

impl WorldDoor {
    /// `DoorAttackTarget.isBreakable`: построенная дверь с оставшимся здоровьем.
    pub(super) fn is_breakable(&self) -> bool {
        !self.blueprint && self.health.is_some_and(|health| health.current > 0)
    }

    fn stands(&self, world: &World, kwd: &KwdFile) -> bool {
        world
            .tile(self.point.0, self.point.1)
            .is_some_and(|tile| tile.owner_id == self.owner_id)
            && self.support.stands(world, kwd, self.point)
    }

    /// Порт `DoorsController.loadDoor`: поворот модели в позиции.
    /// Дверь между стенами север-юг повёрнута на `-FastMath.HALF_PI`,
    /// иначе — 0 (восток-запад).
    pub fn rotation(&self) -> f32 {
        self.rotation
    }
}

#[derive(Default)]
pub(super) struct WorldDoors {
    entries: Vec<Option<WorldDoor>>,
    by_tile: HashMap<Point, Vec<WorldDoorId>>,
}

impl World {
    pub(super) fn load_doors(&mut self, kwd: &KwdFile) {
        let Some(things) = &kwd.things else { return };
        for thing in things {
            let Thing::Door(door) = thing else { continue };
            let (Ok(x), Ok(y)) = (u16::try_from(door.pos_x), u16::try_from(door.pos_y)) else {
                continue;
            };
            self.insert_door(
                kwd,
                (x, y),
                door.door_id,
                door.player_id,
                door.flag == LOCKED,
                door.flag == BLUEPRINT,
            );
        }
    }

    fn insert_door(
        &mut self,
        kwd: &KwdFile,
        point: Point,
        door_id: u8,
        owner_id: u8,
        locked: bool,
        blueprint: bool,
    ) -> Option<WorldDoorId> {
        let definition = kwd.doors.as_ref()?.get(&door_id)?;
        if !self.players.contains(&owner_id) {
            return None;
        }
        // Порт `DoorsController.loadDoor`: поворот считается по стенам до
        // проверки `IS_BARRICADE` — баррикада между N/S стенами тоже
        // повёрнута на -HALF_PI.
        let between_east_west = Support::EastWest.stands(self, kwd, point);
        let between_north_south = Support::NorthSouth.stands(self, kwd, point);
        let rotation = if !between_east_west && between_north_south {
            -std::f32::consts::FRAC_PI_2
        } else {
            0.0
        };
        let support = if definition.flags & IS_BARRICADE != 0 {
            // Баррикаде стены не нужны, но поворот по ним уже вычислен.
            Support::Free
        } else if !between_east_west && between_north_south {
            Support::NorthSouth
        } else {
            Support::EastWest
        };
        let door = WorldDoor {
            point,
            door_id,
            owner_id,
            locked,
            blueprint,
            // `setBuilt` в Java: Health(door.health, door.health); у чертежа
            // компонента нет, но значение каталога запоминается для постройки.
            health: (!blueprint).then_some(Health {
                current: i32::from(definition.health),
                maximum: i32::from(definition.health),
            }),
            health_gain: i32::from(definition.health_gain),
            build_health: i32::from(definition.health),
            regeneration_time: None,
            damage: 0,
            support,
            rotation,
        };
        if !door.stands(self, kwd) {
            return None;
        }
        let id = WorldDoorId(self.doors.entries.len());
        self.doors.entries.push(Some(door));
        self.doors.by_tile.entry(point).or_default().push(id);
        Some(id)
    }

    pub fn door(&self, id: WorldDoorId) -> Option<&WorldDoor> {
        self.doors.entries.get(id.0)?.as_ref()
    }

    /// Все живые двери в порядке создания (для рендера).
    pub fn doors(&self) -> impl Iterator<Item = &WorldDoor> {
        self.doors.entries.iter().filter_map(Option::as_ref)
    }

    pub(super) fn door_mut(&mut self, id: WorldDoorId) -> Option<&mut WorldDoor> {
        self.doors.entries.get_mut(id.0)?.as_mut()
    }

    pub fn doors_at(&self, point: Point) -> impl Iterator<Item = (WorldDoorId, &WorldDoor)> {
        self.doors
            .by_tile
            .get(&point)
            .into_iter()
            .flatten()
            .filter_map(|&id| Some((id, self.door(id)?)))
    }

    pub fn blocking_door(&self, point: Point, player_id: u8) -> Option<WorldDoorId> {
        let (id, door) = self
            .doors_at(point)
            .find(|(_, door)| !door.blueprint)?;
        (door.locked || door.owner_id != player_id).then_some(id)
    }

    /// Создать чертёж после проверки стоимости и прочих условий строительства.
    pub fn add_door_blueprint(
        &mut self,
        kwd: &KwdFile,
        point: Point,
        door_id: u8,
        owner_id: u8,
    ) -> Option<WorldDoorId> {
        if self.doors.by_tile.contains_key(&point) {
            return None;
        }
        self.insert_door(kwd, point, door_id, owner_id, false, true)
    }

    pub fn build_door(&mut self, id: WorldDoorId) -> bool {
        let Some(Some(door)) = self.doors.entries.get_mut(id.0) else {
            return false;
        };
        let was_blueprint = std::mem::replace(&mut door.blueprint, false);
        if was_blueprint {
            // `DoorsController.buildDoor` → `setBuilt`: здоровье из каталога.
            door.health = Some(Health {
                current: door.build_health,
                maximum: door.build_health,
            });
        }
        let point = door.point;
        if was_blueprint {
            // Признак блокировки изменился: тайл обновится в рендере. Кэш
            // достижимости, как и в Java, живёт до конца логического такта.
            self.mark_tag_changed(point);
        }
        was_blueprint
    }

    pub fn toggle_door_lock(&mut self, id: WorldDoorId, player_id: u8) -> bool {
        let Some(Some(door)) = self.doors.entries.get_mut(id.0) else {
            return false;
        };
        if door.blueprint || door.owner_id != player_id {
            return false;
        }
        door.locked = !door.locked;
        let point = door.point;
        self.mark_tag_changed(point);
        true
    }

    /// `EntityController.setDamage` для двери: урон копится в `Damage` и
    /// применяется в `HealthSystem`. Множитель `scaleDamage` для двери — 128.
    pub fn damage_door(&mut self, id: WorldDoorId, amount: i32) -> bool {
        let Some(door) = self.door_mut(id) else {
            return false;
        };
        door.damage = door.damage.wrapping_add(amount);
        true
    }

    pub fn remove_door(&mut self, id: WorldDoorId) -> bool {
        let Some(door) = self.doors.entries.get_mut(id.0).and_then(Option::take) else {
            return false;
        };
        if let Some(ids) = self.doors.by_tile.get_mut(&door.point) {
            ids.retain(|&other| other != id);
            if ids.is_empty() {
                self.doors.by_tile.remove(&door.point);
            }
        }
        // Дверь больше не блокирует тайл.
        self.mark_tag_changed(door.point);
        // `DOOR_DESTROYED` в Java — условие триггера, которое опрашивает
        // `DoorTriggerControl`; в порте дополнительно сообщаем шиной.
        self.emit_game_event(
            GameEvent::new(GameEventType::DoorDestroyed).about_door(id, door.door_id, door.point),
        );
        // N15: кэш достижимости живёт до `World::begin_navigation_tick`,
        // как `NavigationService.processTick` в Java. Немедленный сброс здесь
        // давал расхождение: изменение двери внутри такта не должно быть
        // видно кэшу до следующего такта.
        true
    }

    /// `HealthSystem.calculateHealthChange` для двери: урон из `Damage`,
    /// затем `Regeneration` раз в секунду на своей земле (у существа — каждый
    /// такт, у двери — раз в секунду). Счётчик сбрасывается на чужой земле.
    pub(super) fn tick_door_health(&mut self, elapsed: f64) {
        let mut destroyed: Vec<WorldDoorId> = Vec::new();
        for index in 0..self.doors.entries.len() {
            let Some(door) = self.doors.entries[index].as_ref() else { continue };
            let Some(health) = door.health else { continue };
            let (current, maximum) = (health.current, health.maximum);
            let (point, owner_id, health_gain, damage) =
                (door.point, door.owner_id, door.health_gain, door.damage);
            let mut regeneration_time = door.regeneration_time;
            let own_land = self
                .tile(point.0, point.1)
                .is_some_and(|tile| tile.owner_id == owner_id);
            let mut delta = damage.wrapping_neg();
            if current != maximum {
                if own_land && health_gain > 0 {
                    match regeneration_time {
                        None => regeneration_time = Some(elapsed),
                        Some(last) if elapsed - last >= 1.0 => {
                            regeneration_time = Some(elapsed);
                            delta = delta.wrapping_add(health_gain);
                        }
                        _ => {}
                    }
                } else if !own_land {
                    regeneration_time = None;
                }
            }
            if damage == 0 && delta == 0 && regeneration_time == door.regeneration_time {
                continue;
            }
            let Some(door) = self.doors.entries[index].as_mut() else { continue };
            door.regeneration_time = regeneration_time;
            door.damage = 0;
            let Some(health) = door.health.as_mut() else { continue };
            let total = health.current.wrapping_add(delta);
            if total <= 0 {
                health.current = 0;
                // Java `HealthSystem.processHealthDepleted`: не-существо
                // (дверь) удаляется сразу, без `DeathSystem`.
                destroyed.push(WorldDoorId(index));
            } else {
                health.current = total.min(health.maximum);
            }
        }
        for id in destroyed {
            // Кэш достижимости сбросит `World::begin_navigation_tick`
            // в начале следующего такта (N15).
            self.remove_door(id);
        }
    }

    /// Слушатель `DoorFallListener`: проверяет изменённую клетку и её соседей.
    pub(super) fn fall_unsupported_doors(&mut self, kwd: &KwdFile, point: Point) {
        let affected = std::iter::once(point).chain(
            CARDINAL
                .into_iter()
                .filter_map(|(dx, dy)| offset(point, dx, dy)),
        );
        let world = &*self;
        let fallen: Vec<_> = affected
            .flat_map(|p| world.doors_at(p))
            .filter_map(|(id, door)| (!door.stands(world, kwd)).then_some(id))
            .collect();
        for id in fallen {
            self.remove_door(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::Player;
    use ok_assets::kwd::catalog2::Door;
    use ok_assets::kwd::terrain::Terrain;
    use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};

    use crate::navigation::{Navigable, PathFinder};
    use crate::world::NEUTRAL_PLAYER_ID;

    const ROCK: u8 = 1;
    const LAND: u8 = 2;
    const DOOR_ID: u8 = 1;
    const PLAYER: u8 = 3;

    fn terrain(terrain_id: u8, flags: u32, max_health_type: u8, destroyed: u8) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            max_health_type_terrain_id: max_health_type,
            destroyed_type_terrain_id: destroyed,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    /// 5×3: тайл двери (2, 1) — своя земля; `walls` — SOLID-скалы.
    fn door_world(door_flags: u32, walls: &[(u16, u16)]) -> (KwdFile, World) {
        let width = 5u16;
        let height = 3u16;
        let mut tiles = Vec::with_capacity(usize::from(width * height));
        for y in 0..height {
            for x in 0..width {
                let solid = walls.contains(&(x, y));
                tiles.push(Tile {
                    terrain_id: if solid { ROCK } else { LAND },
                    player_id: if solid { NEUTRAL_PLAYER_ID } else { PLAYER },
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }
        let terrains: BTreeMap<u8, Terrain> = [
            (ROCK, terrain(ROCK, terrain_flag::SOLID, ROCK, ROCK)),
            (LAND, terrain(LAND, terrain_flag::OWNABLE, LAND, ROCK)),
        ]
        .into_iter()
        .collect();
        let kwd = KwdFile {
            map: Some(GameMap {
                width: u32::from(width),
                height: u32::from(height),
                tiles,
            }),
            terrain_tiles: Some(terrains),
            players: Some(
                [(
                    PLAYER,
                    Player {
                        player_id: PLAYER,
                        ..Player::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            doors: Some(
                [(
                    DOOR_ID,
                    Door {
                        flags: door_flags,
                        health: 100,
                        door_id: DOOR_ID,
                        ..Door::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[PLAYER]).expect("world");
        (kwd, world)
    }

    #[test]
    fn barricade_rotation_uses_walls_before_is_barricade() {
        // N8: баррикада между N/S стенами повёрнута на -HALF_PI, хотя для
        // стоек ей стены не нужны (`Support::Free`).
        let (kwd, mut world) = door_world(IS_BARRICADE, &[(2, 0), (2, 2)]);
        let id = world
            .insert_door(&kwd, (2, 1), DOOR_ID, PLAYER, false, false)
            .expect("barricade between N/S walls");
        let door = world.door(id).expect("door");
        assert!(matches!(door.support, Support::Free));
        assert!(
            (door.rotation() + std::f32::consts::FRAC_PI_2).abs() < 1e-6,
            "rotation={}",
            door.rotation()
        );

        // Баррикада между E/W стенами — поворот 0.
        let (kwd, mut world) = door_world(IS_BARRICADE, &[(1, 1), (3, 1)]);
        let id = world
            .insert_door(&kwd, (2, 1), DOOR_ID, PLAYER, false, false)
            .expect("barricade between E/W walls");
        let door = world.door(id).expect("door");
        assert_eq!(door.rotation(), 0.0);
    }

    #[test]
    fn regular_door_rotation_matches_walls() {
        let (kwd, mut world) = door_world(0, &[(2, 0), (2, 2)]);
        let id = world
            .insert_door(&kwd, (2, 1), DOOR_ID, PLAYER, false, false)
            .expect("door between N/S walls");
        let door = world.door(id).expect("door");
        assert!(matches!(door.support, Support::NorthSouth));
        assert!((door.rotation() + std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }

    /// U34: `remove_door` публикует `DOOR_DESTROYED` — в Java это условие
    /// триггера `DoorTriggerControl`, в порте ещё и событие шины.
    #[test]
    fn removing_door_emits_door_destroyed() {
        let (kwd, mut world) = door_world(0, &[(2, 0), (2, 2)]);
        let id = world
            .insert_door(&kwd, (2, 1), DOOR_ID, PLAYER, false, false)
            .expect("door");
        world.take_game_events();

        assert!(world.remove_door(id));

        let events = world.take_game_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, GameEventType::DoorDestroyed);
        assert_eq!(events[0].subject_kind, Some(super::super::ThingFlag::Door));
        assert_eq!(events[0].subject_id, i32::from(DOOR_ID));
        assert_eq!(
            events[0].entity,
            Some(super::super::GameEventEntity::Door(id))
        );
        assert_eq!(events[0].tile, Some((2, 1)));
    }

    #[test]
    fn reachability_cache_is_cleared_at_tick_start_not_on_remove_door() {
        // N15: Java `NavigationService.processTick` очищает кэш достижимости
        // в начале такта; удаление двери внутри такта кэш не сбрасывает.
        let (kwd, mut world) = door_world(0, &[(2, 0), (2, 2)]);
        let id = world
            .insert_door(&kwd, (2, 1), DOOR_ID, PLAYER, false, false)
            .expect("door in the only passage");
        // Дверь чужая для игрока 4 и он её не ломает — тайл непроходим.
        let other = Navigable {
            owner_id: 4,
            can_break_doors: false,
            ..Navigable::default()
        };
        let finder = PathFinder::new(&world, &kwd, other);
        assert!(!finder.is_reachable((1, 1), (3, 1)));

        assert!(world.remove_door(id));
        // Тот же такт: кэш ещё жив, как в Java.
        let finder = PathFinder::new(&world, &kwd, other);
        assert!(
            !finder.is_reachable((1, 1), (3, 1)),
            "кэш достижимости должен жить до начала следующего такта"
        );

        // Начало следующего такта — единственная точка сброса.
        world.begin_navigation_tick();
        let finder = PathFinder::new(&world, &kwd, other);
        assert!(finder.is_reachable((1, 1), (3, 1)));
    }
}
