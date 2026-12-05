//! Состояние дверей для `DoorsController` и `PositionSystem`.

use std::collections::HashMap;

use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::things::Thing;
use ok_assets::kwd::KwdFile;

use super::World;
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
    /// `Death.startTime`: дверь разрушена и ждёт `DeathSystem`.
    dead_since: Option<f64>,
    /// Дверь не поворачивается, когда теряет стену с одной из сторон.
    support: Support,
}

impl WorldDoor {
    /// `DoorAttackTarget.isBreakable`: построенная дверь с оставшимся здоровьем.
    pub(super) fn is_breakable(&self) -> bool {
        !self.blueprint && self.health.is_some_and(|health| health.current > 0)
    }

    /// Разрушенная дверь (`Health.health == 0`) больше не блокирует путь, но
    /// удаляется только `DeathSystem` (Java `processHealthDepleted`).
    fn is_destroyed(&self) -> bool {
        self.dead_since.is_some()
    }

    fn stands(&self, world: &World, kwd: &KwdFile) -> bool {
        world
            .tile(self.point.0, self.point.1)
            .is_some_and(|tile| tile.owner_id == self.owner_id)
            && self.support.stands(world, kwd, self.point)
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
        let support = if definition.flags & IS_BARRICADE != 0 {
            Support::Free
        } else if !Support::EastWest.stands(self, kwd, point)
            && Support::NorthSouth.stands(self, kwd, point)
        {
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
            dead_since: None,
            support,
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
            .find(|(_, door)| !door.blueprint && !door.is_destroyed())?;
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
        self.invalidate_reachability();
        true
    }

    /// `HealthSystem.calculateHealthChange` для двери: урон из `Damage`,
    /// затем `Regeneration` раз в секунду на своей земле (у существа — каждый
    /// такт, у двери — раз в секунду). Счётчик сбрасывается на чужой земле.
    pub(super) fn tick_door_health(&mut self, elapsed: f64) {
        let mut destroyed = Vec::new();
        for index in 0..self.doors.entries.len() {
            let Some(door) = self.doors.entries[index].as_ref() else { continue };
            if door.dead_since.is_some() {
                continue;
            }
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
                door.dead_since = Some(elapsed);
                destroyed.push(point);
            } else {
                health.current = total.min(health.maximum);
            }
        }
        for point in destroyed {
            self.mark_tag_changed(point);
            self.invalidate_reachability();
        }
    }

    /// `DeathSystem.processTick` для разрушенной двери: удаление через
    /// `DEAD_BODY_DIES_AFTER_SECONDS`.
    pub(super) fn tick_door_death(&mut self, now: f64, decay: f64) {
        let removed: Vec<_> = self
            .doors
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                let door = slot.as_ref()?;
                door.dead_since
                    .is_some_and(|start| now - start >= decay)
                    .then_some(WorldDoorId(index))
            })
            .collect();
        for id in removed {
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
