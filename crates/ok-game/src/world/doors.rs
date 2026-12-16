//! Состояние дверей для `DoorsController` и `PositionSystem`.

use std::collections::HashMap;

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::KwdFile;

use super::{GameEvent, GameEventType, World};
use crate::movement::{position_tile, Health};
use crate::navigation::{offset, Point, CARDINAL};

const LOCKED: u8 = 1;
const BLUEPRINT: u8 = 2;
const IS_BARRICADE: u32 = 0x0040;

/// Ссылка на дверь не переиспользуется после её удаления.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorldDoorId(usize);

impl WorldDoorId {
    /// Внутренний индекс слота (порядок создания).
    pub fn index(self) -> usize {
        self.0
    }

    /// Ссылка по индексу слота — обратная к [`WorldDoorId::index`].
    pub fn from_index(index: usize) -> Self {
        Self(index)
    }
}

/// Порт компонента `DoorViewState`: визуальное состояние двери
/// (`DoorsController.loadDoor`, `DoorViewSystem`, `DoorViewControl`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorViewState {
    pub door_id: u8,
    pub locked: bool,
    pub blueprint: bool,
    /// `DoorViewSystem`: на тайле двери стоит существо её владельца.
    pub open: bool,
    /// Время логики, когда `open` последний раз изменилось; `None` — дверь
    /// ещё в начальной позе (`DoorViewControl.setSpatial` играет ее конечным
    /// кадром, без анимации).
    pub animation_started_at: Option<f64>,
}

impl DoorViewState {
    /// Сколько секунд open/close-анимация играет к моменту `now`.
    pub fn animation_elapsed(&self, now: f64) -> Option<f64> {
        self.animation_started_at
            .map(|start| (now - start).max(0.0))
    }
}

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
    /// Порядок создания в мире — порт `EntityId` (сортировка чертежей,
    /// `PlayerManufactureSystem.getBlueprints`).
    pub created_seq: u64,
    pub locked: bool,
    pub blueprint: bool,
    /// Порт `DoorViewState.open`: дверь открыта, пока на её тайле стоит
    /// существо её владельца (`DoorViewSystem`). Только представление:
    /// `blocking_door`/навигация это поле не читают, как в Java.
    pub open: bool,
    /// Время логики, когда `open` последний раз менялось; `None` — дверь
    /// ещё в начальной позе.
    pub animation_started_at: Option<f64>,
    /// Порт `Interaction.interactable`: `DoorsController.loadDoor` ставит
    /// каждой двери `Interaction(true, false, false, false, false)`.
    pub interactable: bool,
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

    /// `DoorViewSystem` следит только за построенными и незапертыми
    /// дверями (`AndFilter locked == false, blueprint == false`).
    fn is_watched(&self) -> bool {
        !self.blueprint && !self.locked
    }

    /// `GameWorldController.canInteract` для двери: владелец, компонент
    /// `Interaction` и `isEntityIncapacitated`.
    pub fn can_interact(&self, player_id: u8) -> bool {
        self.interactable && self.owner_id == player_id && !self.is_incapacitated()
    }

    /// `isEntityIncapacitated`: без `Health`; `Unconscious` и `CreatureFall`
    /// у двери не бывает.
    pub fn is_incapacitated(&self) -> bool {
        self.health.is_none()
    }

    /// View-данные (`DoorViewState`): open/blueprint/locked и тайминг
    /// open/close-анимации.
    pub fn view(&self) -> DoorViewState {
        DoorViewState {
            door_id: self.door_id,
            locked: self.locked,
            blueprint: self.blueprint,
            open: self.open,
            animation_started_at: self.animation_started_at,
        }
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
            // `loadDoors`: сначала игрок уровня проверяется и в loadDoor
            // (insert_door), затем дверь, которая не стоит, падает сразу.
            let Some(id) = self.insert_door(
                kwd,
                (x, y),
                door.door_id,
                door.player_id,
                door.flag == LOCKED,
                door.flag == BLUEPRINT,
            ) else {
                continue;
            };
            // `DoorsController.isStanding`: тайл принадлежит владельцу, а у
            // не-баррикады есть стены с двух сторон (`WorldDoor::stands`).
            if !self.door(id).is_some_and(|door| door.stands(self, kwd)) {
                self.remove_door(id);
            }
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
            // Порядок создания в мире — порт `EntityId` (сортировка
            // чертежей, `PlayerManufactureSystem.getBlueprints`).
            created_seq: self.next_entity_seq(),
            locked,
            blueprint,
            // `DoorsController.loadDoor`: `DoorViewState(doorId, locked,
            // blueprint, false)` — новая дверь закрыта.
            open: false,
            animation_started_at: None,
            interactable: true,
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

    /// Живые двери со стабильными id в порядке создания (порт
    /// `DoorViewState`-набора `WorkshopCameraCycler`).
    pub fn doors_with_ids(&self) -> impl Iterator<Item = (WorldDoorId, &WorldDoor)> {
        self.door_entries()
    }

    /// Живые двери со стабильными id в порядке создания.
    pub(super) fn door_entries(&self) -> impl Iterator<Item = (WorldDoorId, &WorldDoor)> {
        self.doors
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, door)| door.as_ref().map(|door| (WorldDoorId(index), door)))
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

    /// Порт `DoorViewState` для одной двери.
    pub fn door_view(&self, id: WorldDoorId) -> Option<DoorViewState> {
        self.door(id).map(WorldDoor::view)
    }

    /// View-данные всех живых дверей (для рендера `DoorViewControl`).
    pub fn door_views(&self) -> impl Iterator<Item = (WorldDoorId, DoorViewState)> + '_ {
        self.doors
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                entry.as_ref().map(|door| (WorldDoorId(index), door.view()))
            })
    }

    /// Время логики, которым датируется `DoorViewState::animation_started_at`.
    pub fn logic_time(&self) -> f64 {
        self.game_time
    }

    /// `PositionSystem.getBlockingDoor`: `open` не учитывается вовсе — это
    /// визуальное состояние (`DoorViewState`, `DoorViewSystem`: «we don't
    /// really care in logic that is the door open or not»). Блокируют
    /// только запертая дверь и дверь чужого владельца. Запертая дверь всегда
    /// закрыта (`GameWorldController.interact` закрывает её при запирании),
    /// поэтому проверка замка идёт первой.
    pub fn blocking_door(&self, point: Point, player_id: u8) -> Option<WorldDoorId> {
        let (id, door) = self.doors_at(point).find(|(_, door)| !door.blueprint)?;
        if door.locked {
            return Some(id);
        }
        (door.owner_id != player_id).then_some(id)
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

    /// Порт `GameWorldController.interact` для двери: публичное
    /// переключение замка с проверками `canInteract` (владение, `Interaction`,
    /// недееспособность). Запирание закрывает дверь, как в Java
    /// (`!locked ? false : open`), отпирание оставляет open как есть.
    pub fn toggle_door_lock(&mut self, id: WorldDoorId, player_id: u8) -> bool {
        let now = self.game_time;
        let Some(door) = self.door_mut(id) else {
            return false;
        };
        if door.blueprint || !door.can_interact(player_id) {
            return false;
        }
        let was_locked = door.locked;
        door.locked = !was_locked;
        if !was_locked && door.open {
            // `GameWorldController.interact`: `... !doorComponent.locked ?
            // false : doorViewState.open`.
            door.open = false;
            door.animation_started_at = Some(now);
        }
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
        self.emit_game_event(GameEvent::new(GameEventType::DoorDestroyed).about_door(
            id,
            door.door_id,
            door.point,
        ));
        // N15: кэш достижимости живёт до `World::begin_navigation_tick`,
        // как `NavigationService.processTick` в Java. Немедленный сброс здесь
        // давал расхождение: изменение двери внутри такта не должно быть
        // видно кэшу до следующего такта.
        true
    }

    /// Порт `DoorViewSystem.processTick`: дверь открыта, пока на её тайле
    /// стоит существо её владельца; когда существо уходит, дверь закрывается.
    /// Запертые и чертёжные двери системой не наблюдаются и остаются как есть.
    pub fn tick_door_views(&mut self, elapsed: f64) {
        if self.doors.entries.is_empty() {
            return;
        }
        // `IEntityPositionLookup.getEntitiesInLocation`: у вынесенного в руку
        // (`InHand`) существа Java снимает `Position`, поэтому оно не
        // учитывается; удалённых существ в мире нет.
        let occupants: Vec<(Point, u8)> = self
            .creatures
            .iter()
            .filter(|creature| !creature.removed && !creature.hand_carried)
            .filter_map(|creature| {
                let point = position_tile(creature.pose.position)?;
                Some((point, creature.owner_id))
            })
            .collect();
        for index in 0..self.doors.entries.len() {
            let Some(door) = self.doors.entries[index].as_ref() else {
                continue;
            };
            if !door.is_watched() {
                continue;
            }
            let (point, owner_id, open) = (door.point, door.owner_id, door.open);
            let should_be_open = occupants
                .iter()
                .any(|&(other, owner)| other == point && owner == owner_id);
            if open == should_be_open {
                continue;
            }
            let Some(door) = self.doors.entries[index].as_mut() else {
                continue;
            };
            door.open = should_be_open;
            // `DoorViewControl.setState`: при смене open анимация играется
            // с начала; начальная поза (`None`) — конечный кадр.
            door.animation_started_at = Some(elapsed);
        }
    }

    /// `HealthSystem.calculateHealthChange` для двери: урон из `Damage`,
    /// затем `Regeneration` раз в секунду на своей земле (у существа — каждый
    /// такт, у двери — раз в секунду). Счётчик сбрасывается на чужой земле.
    pub(super) fn tick_door_health(&mut self, kwd: &KwdFile, elapsed: f64) {
        let mut destroyed: Vec<WorldDoorId> = Vec::new();
        for index in 0..self.doors.entries.len() {
            let Some(door) = self.doors.entries[index].as_ref() else {
                continue;
            };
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
            let Some(door) = self.doors.entries[index].as_mut() else {
                continue;
            };
            door.regeneration_time = regeneration_time;
            door.damage = 0;
            let Some(health) = door.health.as_mut() else {
                continue;
            };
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
            // `triggerDestroyedEffect`: эффект смерти двери из каталога
            // (`getDestroyedEffectId`), до удаления сущности.
            let effect = self.door(id).and_then(|door| {
                Some((
                    door.point,
                    kwd.doors.as_ref()?.get(&door.door_id)?.death_effect_id,
                ))
            });
            if let Some((point, effect)) = effect {
                if effect != 0 {
                    self.emit_generated_effect(
                        effect,
                        [
                            f32::from(point.0),
                            super::FLOOR_HEIGHT,
                            f32::from(point.1),
                        ],
                        0.0,
                    );
                }
            }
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
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::Terrain;
    use ok_assets::kwd::things::{CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};

    use crate::navigation::{get_cost, Navigable, PathFinder, DOOR_COST};
    use crate::world::NEUTRAL_PLAYER_ID;

    const ROCK: u8 = 1;
    const LAND: u8 = 2;
    const DOOR_ID: u8 = 1;
    const PLAYER: u8 = 3;
    const CREATURE_ID: i16 = 1;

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
    fn door_kwd(door_flags: u32, walls: &[(u16, u16)]) -> KwdFile {
        #[allow(clippy::let_and_return)] // Конструкция KwdFile читается по полям.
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
        
        KwdFile {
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
        }
    }

    fn door_world(door_flags: u32, walls: &[(u16, u16)]) -> (KwdFile, World) {
        let kwd = door_kwd(door_flags, walls);
        let world = World::new(&kwd, &[PLAYER]).expect("world");
        (kwd, world)
    }

    /// Мир с дверью (2, 1) владельца `PLAYER` и одним существом `owner` на
    /// тайле `at`.
    fn door_world_with_creature(owner: u8, at: (i32, i32)) -> (KwdFile, World, WorldDoorId) {
        let mut kwd = door_kwd(0, &[(2, 0), (2, 2)]);
        kwd.creatures = Some(
            [(
                CREATURE_ID,
                Creature {
                    creature_id: CREATURE_ID,
                    attributes: CreatureAttributes {
                        hp: 100,
                        speed: 1.0,
                        ..CreatureAttributes::default()
                    },
                    ..Creature::default()
                },
            )]
            .into_iter()
            .collect(),
        );
        kwd.things = Some(vec![Thing::KeeperCreature(KeeperCreature {
            player_id: owner,
            base: CreatureThing {
                pos_x: at.0,
                pos_y: at.1,
                creature_id: CREATURE_ID,
                level: 1,
                initial_health: 100,
                ..CreatureThing::default()
            },
            ..KeeperCreature::default()
        })]);
        let mut players = vec![PLAYER];
        if owner != PLAYER {
            players.push(owner);
        }
        let mut world = World::new(&kwd, &players).expect("world");
        let id = world
            .insert_door(&kwd, (2, 1), DOOR_ID, PLAYER, false, false)
            .expect("door");
        (kwd, world, id)
    }

    /// Логический такт дверей: `HealthSystem` + хук `DoorViewSystem`.
    fn advance_doors(world: &mut World, kwd: &KwdFile, elapsed: f64) {
        world.game_time = elapsed;
        world.tick_door_health(kwd, elapsed);
        // Слот `DoorViewSystem` в GameLoopManager (после TrainingDummy).
        world.tick_door_views(elapsed);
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

    /// U30: `DoorViewSystem` открывает дверь своему существу на её тайле и
    /// закрывает, когда оно уходит. `DoorViewState` отдаёт open/blueprint/
    /// locked и время начала open/close-анимации.
    #[test]
    fn door_opens_for_owner_creature_and_closes_when_it_leaves() {
        let (kwd, mut world, id) = door_world_with_creature(PLAYER, (2, 1));
        assert_eq!(
            world.door_view(id),
            Some(DoorViewState {
                door_id: DOOR_ID,
                locked: false,
                blueprint: false,
                open: false,
                animation_started_at: None,
            })
        );

        advance_doors(&mut world, &kwd, 1.5);
        let view = world.door_view(id).expect("view");
        assert!(view.open);
        assert!(!view.locked);
        assert!(!view.blueprint);
        assert_eq!(view.animation_started_at, Some(1.5));
        assert_eq!(view.animation_elapsed(2.0), Some(0.5));
        assert_eq!(world.door_views().count(), 1);

        // Существо ушло с тайла (позицию двигает руление).
        world.creatures[0].pose.position = [3.0, 1.0];
        advance_doors(&mut world, &kwd, 2.5);
        assert!(!world.door(id).unwrap().open);
        assert_eq!(world.door(id).unwrap().animation_started_at, Some(2.5));
    }

    #[test]
    fn door_stays_closed_for_foreign_creature() {
        let (kwd, mut world, id) = door_world_with_creature(4, (2, 1));
        advance_doors(&mut world, &kwd, 1.0);
        let door = world.door(id).unwrap();
        assert!(!door.open);
        assert_eq!(door.animation_started_at, None);
    }

    #[test]
    fn auto_open_skips_locked_and_blueprint_doors() {
        let (kwd, mut world, id) = door_world_with_creature(PLAYER, (2, 1));
        assert!(world.toggle_door_lock(id, PLAYER));
        advance_doors(&mut world, &kwd, 1.0);
        assert!(!world.door(id).unwrap().open);

        let (kwd, mut world) = door_world(0, &[(2, 0), (2, 2)]);
        let blueprint = world
            .insert_door(&kwd, (2, 1), DOOR_ID, PLAYER, false, true)
            .expect("blueprint");
        advance_doors(&mut world, &kwd, 1.0);
        assert!(!world.door(blueprint).unwrap().open);
    }

    /// U31: `GameWorldController.interact` запирает дверь и закрывает её,
    /// отпирание сохраняет open; следующая проверка вида снова открывает.
    #[test]
    fn lock_closes_open_door_and_unlock_waits_for_owner() {
        let (kwd, mut world, id) = door_world_with_creature(PLAYER, (2, 1));
        advance_doors(&mut world, &kwd, 1.0);
        assert!(world.door(id).unwrap().open);

        assert!(world.toggle_door_lock(id, PLAYER));
        let door = world.door(id).unwrap();
        assert!(door.locked);
        assert!(!door.open);
        assert_eq!(door.animation_started_at, Some(1.0));

        // Запертая дверь не наблюдается `DoorViewSystem` и остаётся закрытой.
        advance_doors(&mut world, &kwd, 2.0);
        assert!(!world.door(id).unwrap().open);

        // `!locked ? false : open`: отпирание не открывает дверь само.
        assert!(world.toggle_door_lock(id, PLAYER));
        assert!(!world.door(id).unwrap().locked);
        assert!(!world.door(id).unwrap().open);
        advance_doors(&mut world, &kwd, 3.0);
        assert!(world.door(id).unwrap().open);
        assert_eq!(world.door(id).unwrap().animation_started_at, Some(3.0));
    }

    /// U31: `canInteract` — только владелец, при наличии `Interaction`
    /// (`interactable`) и не недееспособная дверь (`Health` есть).
    #[test]
    fn toggle_lock_checks_owner_interaction_and_health() {
        let (_kwd, mut world, id) = door_world_with_creature(PLAYER, (0, 0));
        assert!(!world.toggle_door_lock(id, 4), "чужая дверь");
        assert!(!world.door(id).unwrap().locked);

        world.door_mut(id).unwrap().interactable = false;
        assert!(!world.toggle_door_lock(id, PLAYER), "нет Interaction");
        world.door_mut(id).unwrap().interactable = true;

        assert!(world.toggle_door_lock(id, PLAYER));
        assert!(world.door(id).unwrap().locked);

        world.door_mut(id).unwrap().health = None;
        assert!(
            !world.toggle_door_lock(id, PLAYER),
            "без Health дверь недееспособна"
        );
        assert!(world.door(id).unwrap().locked);

        let (kwd, mut world) = door_world(0, &[(2, 0), (2, 2)]);
        let blueprint = world
            .insert_door(&kwd, (2, 1), DOOR_ID, PLAYER, false, true)
            .expect("blueprint");
        assert!(!world.toggle_door_lock(blueprint, PLAYER));
    }

    /// Java `PositionSystem.getBlockingDoor` состояние open не читает:
    /// открытая чужая дверь по-прежнему блокирует путь (`DOOR_COST` /
    /// недостижима), своя открытая — нет; запертая блокирует всех.
    #[test]
    fn open_door_blocks_foreign_path_but_not_owner() {
        let (kwd, mut world, id) = door_world_with_creature(PLAYER, (2, 1));
        let breaker = Navigable {
            owner_id: 4,
            can_break_doors: true,
            ..Navigable::default()
        };
        let walker = Navigable {
            owner_id: 4,
            ..Navigable::default()
        };

        assert_eq!(world.blocking_door((2, 1), 4), Some(id));
        assert_eq!(world.blocking_door((2, 1), PLAYER), None);
        assert_eq!(
            get_cost(&world, &kwd, &breaker, Some((1, 1)), (2, 1), false),
            Some(DOOR_COST)
        );
        assert!(!PathFinder::new(&world, &kwd, walker).is_reachable((1, 1), (2, 1)));

        advance_doors(&mut world, &kwd, 1.0);
        assert!(world.door(id).unwrap().open);
        // Открытая чужая дверь блокирует: open — только представление.
        assert_eq!(world.blocking_door((2, 1), 4), Some(id));
        assert_eq!(world.blocking_door((2, 1), PLAYER), None);
        assert_eq!(
            get_cost(&world, &kwd, &breaker, Some((1, 1)), (2, 1), false),
            Some(DOOR_COST)
        );
        world.begin_navigation_tick();
        assert!(!PathFinder::new(&world, &kwd, walker).is_reachable((1, 1), (2, 1)));

        // Замок важнее open: запертая дверь блокирует всех.
        assert!(world.toggle_door_lock(id, PLAYER));
        world.door_mut(id).unwrap().open = true;
        assert_eq!(world.blocking_door((2, 1), 4), Some(id));
        assert_eq!(world.blocking_door((2, 1), PLAYER), Some(id));
    }

    /// Мир 5×3 с дверью (2, 1) владельца `PLAYER` и существом-наблюдателем
    /// `PLAYER` на ней же (`distanceCanSee` = 2). `open` открывает дверь
    /// штатным `DoorViewSystem` (своё существо на тайле).
    fn fog_world_with_door(door_flags: u32, open: bool) -> (KwdFile, World) {
        let mut kwd = door_kwd(door_flags, &[(2, 0), (2, 2)]);
        kwd.creatures = Some(
            [(
                CREATURE_ID,
                Creature {
                    creature_id: CREATURE_ID,
                    attributes: CreatureAttributes {
                        hp: 100,
                        speed: 1.0,
                        distance_can_see: 2.0,
                        ..CreatureAttributes::default()
                    },
                    ..Creature::default()
                },
            )]
            .into_iter()
            .collect(),
        );
        kwd.things = Some(vec![Thing::KeeperCreature(KeeperCreature {
            player_id: PLAYER,
            base: CreatureThing {
                pos_x: 2,
                pos_y: 1,
                creature_id: CREATURE_ID,
                level: 1,
                initial_health: 100,
                ..CreatureThing::default()
            },
            ..KeeperCreature::default()
        })]);
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        world
            .insert_door(&kwd, (2, 1), DOOR_ID, PLAYER, false, false)
            .expect("door");
        if open {
            advance_doors(&mut world, &kwd, 1.0);
            assert!(world.doors_at((2, 1)).next().unwrap().1.open);
        }
        (kwd, world)
    }

    fn explored_tiles(world: &World) -> usize {
        (0..world.width)
            .flat_map(|x| (0..world.height).map(move |y| (x, y)))
            .filter(|&(x, y)| world.is_explored(x, y))
            .count()
    }

    /// Включить туман, стереть начальное раскрытие и обновить только из
    /// существ-наблюдателей.
    fn explored_after_observer_update(kwd: &KwdFile, world: &mut World) -> usize {
        world.enable_fog_of_war(kwd, PLAYER);
        world.fog_of_war_mut().expect("fog").clear();
        world.update_fog_of_war(kwd, 0.0);
        explored_tiles(world)
    }

    /// Java `FogOfWarController.updateCreatureVision` пропускает наблюдателя
    /// только на тайле из `closedDoorTiles` (`!DoorViewState.open`); открытая
    /// дверь обзор не отнимает.
    #[test]
    fn fog_skips_observer_on_closed_door_and_keeps_open_door_vision() {
        let (kwd, mut world) = fog_world_with_door(0, false);
        assert_eq!(
            explored_after_observer_update(&kwd, &mut world),
            0,
            "закрытая дверь: наблюдатель пропущен"
        );

        let (kwd, mut world) = fog_world_with_door(0, true);
        assert!(
            explored_after_observer_update(&kwd, &mut world) > 0,
            "открытая дверь: наблюдатель видит"
        );
        assert!(world.is_explored(1, 1));
    }

    /// `closedDoorTiles` пополняется по `!open` без проверки `IS_BARRICADE`,
    /// поэтому закрытая баррикада тоже скрывает наблюдателя, а открытая — нет.
    #[test]
    fn fog_skips_observer_on_closed_barricade_and_open_barricade_does_not() {
        let (kwd, mut world) = fog_world_with_door(IS_BARRICADE, false);
        assert_eq!(explored_after_observer_update(&kwd, &mut world), 0);

        let (kwd, mut world) = fog_world_with_door(IS_BARRICADE, true);
        assert!(explored_after_observer_update(&kwd, &mut world) > 0);
        assert!(world.is_explored(1, 1));
    }
}
