//! Распад объектов по сроку: `DecaySystem` и `WoodenBridgeDecaySystem`
//! (OpenKeeper, GPL-3.0-or-later).
//!
//! `DecaySystem` (Java DecaySystem.java:37-108) — первая система такта
//! логики. Она ведёт собственные часы (`GameTimeCounter.timeElapsed`,
//! сумма `tpf`) и для каждой сущности с компонентами `Decay` и `Position`
//! проверяет `timeElapsed - startTime >= duration`.
//!
//! Часы системы в порте общие с тактом (`World.game_time`,
//! `advance_logic_time`): `GameTimeController` и `GameTimeCounter` стартуют
//! с нуля и получают один и тот же `tpf` раз за такт, поэтому их значения
//! равны, а сроки, поставленные от `gameTimer.getGameTime`
//! (`ShotEntityFactory.java:59`, `ObjectsController.java:348`), истекают в
//! тот же такт. Истёк срок: компонент
//! снимается, затем `decay()`: при наличии `Health` ставится урон
//! `maxHealth * 2` (`HealthSystem` идёт позже в том же такте), иначе
//! сущность удаляется сразу.
//!
//! В порте сущность мира с `Decay`/`Position`/`Health`/`ObjectComponent` —
//! это `WorldObject` (поле `decay`). Тайлы с `WoodenBridgeDecay` и
//! `MapTile` тикает `WoodenBridgeDecaySystem` (Java
//! WoodenBridgeDecaySystem.java:82-95): срок хранится в
//! `World.wooden_bridge_decay`, по истечении вызывается
//! `GameWorldController.destroyRoomTiles` (Java GameWorldController.java:
//! 778-880).

use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::pay::misc_value;
use super::{World, WorldObjectId};

/// `ObjectsController.OBJECT_TIME_TO_LIVE`: срок жизни вольной курицы и
/// предметов, выпавших из комнаты (`AbstractRoomObjectControl
/// .addNoRoomDecay`).
pub const OBJECT_TIME_TO_LIVE: f64 = 60.0;

impl World {
    /// Порт `entityData.setComponent(entity, new Decay(...))`: срок распада
    /// объекта мира. Повторный вызов заменяет прежний срок (как `setComponent`).
    pub fn add_decay(&mut self, id: WorldObjectId, start: f64, duration: f64) {
        let Some(object) = self.objects.get_mut(id.0).and_then(Option::as_mut) else {
            return;
        };
        object.decay = Some(super::Decay { start_time: start, duration });
    }

    /// Порт `entityData.removeComponent(entity, Decay.class)`.
    pub fn remove_decay(&mut self, id: WorldObjectId) {
        if let Some(object) = self.objects.get_mut(id.0).and_then(Option::as_mut) {
            object.decay = None;
        }
    }

    /// Есть ли у объекта мира компонент `Decay`.
    pub fn has_decay(&self, id: WorldObjectId) -> bool {
        self.object(id).is_some_and(|object| object.decay.is_some())
    }

    /// Порт `DecaySystem.processTick` (Java DecaySystem.java:51-70):
    /// `timeElapsed += tpf`, затем распад истёкших. Идёт первой в такте
    /// (`GameLoopManager`), до `HealthSystem`, поэтому урон от распада
    /// применяется в этом же такте.
    pub(super) fn tick_decay(&mut self, kwd: &KwdFile) {
        let now = self.game_time;
        // `decayEntities.applyChanges()` + обход в порядке EntityId: сроки
        // снимаются всем истёкшим до вызова decay() (Java снимает компонент
        // внутри цикла, но EntitySet не меняется до applyChanges).
        let expired: Vec<WorldObjectId> = self
            .objects()
            .filter(|(_, object)| {
                object
                    .decay
                    .is_some_and(|decay| now - decay.start_time >= decay.duration)
            })
            .map(|(id, _)| id)
            .collect();
        for id in expired {
            self.remove_decay(id);
            self.decay_object(kwd, id);
        }
    }

    /// Порт `DecaySystem.decay` (Java DecaySystem.java:72-81): с `Health` —
    /// урон `maxHealth * 2` через `EntityController.setDamage` (HealthSystem
    /// применит его позже в этом такте), без него — `removeEntity` сразу.
    fn decay_object(&mut self, kwd: &KwdFile, id: WorldObjectId) {
        let health = self.object(id).and_then(|object| object.health);
        match health {
            Some(health) => {
                // `health.maxHealth * 2` в int-арифметике.
                self.set_object_damage(id, health.maximum.wrapping_mul(2));
            }
            None => self.remove_decayed_object(kwd, id),
        }
    }

    /// Порт `WoodenBridgeDecaySystem.processTick` (Java
    /// WoodenBridgeDecaySystem.java:82-95): снять истёкшие сроки и разрушить
    /// их тайлы через `destroy_room_tiles`. Идёт сразу после `DecaySystem`.
    pub(super) fn tick_wooden_bridge_decay(&mut self, kwd: &KwdFile) {
        let now = self.game_time;
        let expired: Vec<(u16, u16)> = self
            .wooden_bridge_decay
            .iter()
            .filter(|&(_, &end)| end <= now)
            .map(|(&tile, _)| tile)
            .collect();
        if expired.is_empty() {
            return;
        }
        for tile in &expired {
            self.wooden_bridge_decay.remove(tile);
        }
        self.destroy_room_tiles(kwd, &expired);
    }

    /// Порт `WoodenBridgeDecaySystem.initializeExistingBridges` (Java
    /// WoodenBridgeDecaySystem.java:59-80): для тайлов комнаты 8 (Wooden
    /// Bridge) с мостом над лавой ставится срок `gameTime + lifetime`.
    /// Вызывается при создании мира и при постройке тайлов моста
    /// (`GameWorldController.buildRoomTiles`, Java GameWorldController.java:
    /// 541-544).
    pub fn init_wooden_bridge_decay(&mut self, kwd: &KwdFile) {
        let lifetime = misc_value(kwd, MiscType::WoodBridgeLifeOnLavaSeconds);
        let now = self.game_time;
        let bridge_terrain_ids: Vec<u8> = kwd
            .rooms_by_terrain_id
            .as_ref()
            .map(|rooms| {
                rooms
                    .iter()
                    .filter(|(_, room)| room.room_id == WOODEN_BRIDGE_ROOM_ID)
                    .map(|(&terrain_id, _)| terrain_id)
                    .collect()
            })
            .unwrap_or_default();
        if bridge_terrain_ids.is_empty() {
            return;
        }
        // Обход как у Java: x во внешнем цикле, y во внутреннем.
        for x in 0..self.width {
            for y in 0..self.height {
                let is_decaying = self.tile(x, y).is_some_and(|tile| {
                    bridge_terrain_ids.contains(&tile.terrain_id)
                        && tile.bridge == ok_assets::kwd::BridgeTerrainType::Lava
                });
                if !is_decaying {
                    continue;
                }
                // `entityData.getComponent(tile.getEntityId(), WoodenBridgeDecay.class) == null`
                self.wooden_bridge_decay
                    .entry((x, y))
                    .or_insert(now + lifetime);
            }
        }
    }

    /// Порт `WoodenBridgeDecaySystem` для одного тайла
    /// (`GameWorldController.buildRoomTiles`, Java GameWorldController.java:
    /// 541-544).
    pub fn add_wooden_bridge_decay(&mut self, kwd: &KwdFile, x: u16, y: u16) {
        let lifetime = misc_value(kwd, MiscType::WoodBridgeLifeOnLavaSeconds);
        self.wooden_bridge_decay
            .insert((x, y), self.game_time + lifetime);
    }

    /// Порт `entityData.removeComponent(tile.getEntityId(), WoodenBridgeDecay.class)`
    /// (Java GameWorldController.java:694, 816).
    pub fn remove_wooden_bridge_decay(&mut self, x: u16, y: u16) {
        self.wooden_bridge_decay.remove(&(x, y));
    }

    /// Есть ли у тайла компонент `WoodenBridgeDecay`.
    pub fn has_wooden_bridge_decay(&self, x: u16, y: u16) -> bool {
        self.wooden_bridge_decay.contains_key(&(x, y))
    }
}

/// room id деревянного моста (`WoodenBridgeDecaySystem.WOODEN_BRIDGE_ROOM_ID`).
pub(super) const WOODEN_BRIDGE_ROOM_ID: u8 = 8;

impl World {
    /// Порт `GameWorldController.destroyRoomTiles(Collection<Point>)` (Java
    /// GameWorldController.java:778-795): разрушить тайлы комнат, отменив их
    /// сроки моста, отсоединить уничтоженные инстансы комнат, перезагрузить
    /// комнаты вокруг и вернуть вместимость золота.
    ///
    /// `PlayerActionListener.onSold`/`onRoomSelectionComplete`
    /// (`notifyDestroyedTiles`, Java GameWorldController.java:857-862) в
    /// порте не перенесены: слушателей действий игрока в Rust нет.
    pub fn destroy_room_tiles(&mut self, kwd: &KwdFile, points: &[(u16, u16)]) {
        // `Set<Point> updatableTiles` + `Set<EntityId> destroyedInstances`.
        let mut updatable_tiles: Vec<(u16, u16)> = Vec::new();
        let mut destroyed_instances: Vec<u32> = Vec::new();

        for &point in points {
            self.destroy_room_tile(kwd, point, &mut destroyed_instances, &mut updatable_tiles);
        }
        if destroyed_instances.is_empty() {
            return;
        }

        let room_coordinates =
            self.remove_destroyed_room_instances(kwd, &destroyed_instances, &mut updatable_tiles);
        // `mapController.updateRooms(updatableTiles)`: loadRoom по каждому тайлу.
        for &(x, y) in &updatable_tiles {
            self.load_room(kwd, x, y, None);
        }
        self.restore_gold_capacity(kwd, room_coordinates);
    }

    /// Порт `GameWorldController.destroyRoomTile` (Java GameWorldController.java:
    /// 797-820): только тайл ROOM-террейна; PLACEABLE_ON_LAND-комната
    /// превращается в destroyed-террейн, мост возвращается жидкости под ним.
    fn destroy_room_tile(
        &mut self,
        kwd: &KwdFile,
        point: (u16, u16),
        destroyed_instances: &mut Vec<u32>,
        updatable_tiles: &mut Vec<(u16, u16)>,
    ) {
        let Some(tile) = self.tile(point.0, point.1).cloned() else {
            return;
        };
        if !Self::has_flag(kwd, tile.terrain_id, terrain_flag::ROOM) {
            return;
        }
        let Some(room_def) = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&tile.terrain_id))
            .cloned()
        else {
            return;
        };
        if let Some(room_id) = tile.room_id {
            if !destroyed_instances.contains(&room_id) {
                destroyed_instances.push(room_id);
            }
        }
        // `entityData.removeComponent(tile.getEntityId(), WoodenBridgeDecay.class)`.
        self.wooden_bridge_decay.remove(&point);

        if room_def.flags & room_flag::PLACEABLE_ON_LAND != 0 {
            // `tile.setTerrainId(terrain.getDestroyedTypeTerrainId())`.
            let destroyed = self
                .terrain(kwd, &tile)
                .map(|terrain| terrain.destroyed_type_terrain_id);
            if let Some(destroyed) = destroyed {
                self.change_terrain(kwd, point.0, point.1, destroyed);
            }
        } else {
            self.remove_bridge(kwd, point);
        }
        // `WorldUtils.getSurroundingTiles(mapData, point, true)`.
        for p in surrounding_tiles(self, point, true) {
            if !updatable_tiles.contains(&p) {
                updatable_tiles.push(p);
            }
        }
    }

    /// Порт `GameWorldController.removeBridge` (Java GameWorldController.java:
    /// 827-833): мост отдаётся воде или лаве под ним, мана тайла становится
    /// маной жидкости.
    fn remove_bridge(&mut self, kwd: &KwdFile, (x, y): (u16, u16)) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
        let liquid_id = if tile.bridge == ok_assets::kwd::BridgeTerrainType::Lava {
            kwd.lava_terrain_id
        } else {
            kwd.water_terrain_id
        };
        let Some(liquid_id) = liquid_id else { return };
        let Some(liquid) = kwd.terrain_tiles.as_ref().and_then(|t| t.get(&liquid_id)) else {
            return;
        };
        let mana_gain = liquid.mana_gain as i16;
        if let Some(map_tile) = self.tile_mut(x, y) {
            // `tile.setTerrainId(liquid.getTerrainId())` меняет только id,
            // атрибуты тайла (здоровье, золото) остаются прежними.
            map_tile.set_terrain_id(liquid_id);
            // `entityData.setComponent(tile.getEntityId(), new Mana(manaGain))`.
            map_tile.mana_gain = mana_gain;
        }
        self.mark_dirty(kwd, x, y);
    }

    /// Порт `GameWorldController.removeDestroyedRoomInstances` (Java
    /// GameWorldController.java:835-851): для каждого уничтоженного инстанса
    /// добавить соседние тайлы его координат к updatable, собрать координаты
    /// и удалить инстанс (`removeRoomInstance` + `mapController
    /// .removeRoomInstances`).
    fn remove_destroyed_room_instances(
        &mut self,
        kwd: &KwdFile,
        destroyed_instances: &[u32],
        updatable_tiles: &mut Vec<(u16, u16)>,
    ) -> Vec<(u16, u16)> {
        let mut room_coordinates: Vec<(u16, u16)> = Vec::new();
        for &room_index in destroyed_instances {
            let Some(room) = self.rooms.get(room_index as usize).cloned() else {
                continue;
            };
            for point in &room.coordinates {
                for p in surrounding_tiles(self, *point, true) {
                    if !updatable_tiles.contains(&p) {
                        updatable_tiles.push(p);
                    }
                }
            }
            room_coordinates.extend(room.coordinates.iter().copied());
            self.remove_room_instance(kwd, room_index);
        }
        room_coordinates
    }

    /// Порт `GameWorldController.removeRoomInstance` (Java
    /// GameWorldController.java:869-879) и `MapController.removeRoomInstances`
    /// (MapController.java:411-438) в части Сокровищницы: хранитель теряет
    /// вместимость и хранимое золото комнаты, тайлы больше на неё не
    /// ссылаются, а золото рассыпается кучами. `RoomController.remove()`
    /// (мебель комнаты) в порте не перенесён: объекты мебели остаются в мире,
    /// как и при продаже (`sell_room`).
    fn remove_room_instance(&mut self, kwd: &KwdFile, room_index: u32) {
        // `CasinoController.remove`: переключатель и колёса рулетки.
        self.remove_casino_objects(room_index);
        // `RoomPrisonerControl.destroy`: пленники тюрьмы на свободе.
        self.remove_prison(room_index);
        // `RoomTortureeControl.destroy`: жертвы Пыточной на свободе.
        self.remove_torture_chamber(room_index);
        // `removeRoomInstances` снимает `roomId` с тайлов и сигналит комнате.
        self.detach_gold_room(kwd, room_index, true);
    }

    /// Порт `GameWorldController.restoreGoldCapacity` (Java
    /// GameWorldController.java:744-752): каждой новой комнате на прежних
    /// координатах возвращается вместимость золота.
    fn restore_gold_capacity(&mut self, kwd: &KwdFile, room_coordinates: Vec<(u16, u16)>) {
        let mut new_instances: Vec<u32> = Vec::new();
        for (x, y) in room_coordinates {
            let Some(instance) = self.tile(x, y).and_then(|tile| tile.room_id) else {
                continue;
            };
            if new_instances.contains(&instance) {
                continue;
            }
            new_instances.push(instance);
            self.add_gold_capacity_to_player(kwd, instance);
        }
    }
}

/// Порт `WorldUtils.getSurroundingTiles(mapData, point, diagonal)`: сам тайл,
/// стороны N, E, S, W и (при `diagonal`) углы NW, NE, SW, SE, только
/// существующие на карте. Порядок как в Java.
pub(super) fn surrounding_tiles(
    world: &World,
    point: (u16, u16),
    diagonal: bool,
) -> Vec<(u16, u16)> {
    let (x, y) = (i32::from(point.0), i32::from(point.1));
    let mut tiles = Vec::with_capacity(if diagonal { 9 } else { 5 });
    let mut add = |x: i32, y: i32| {
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return;
        };
        if world.tile(x, y).is_some() {
            tiles.push((x, y));
        }
    };
    add(x, y);
    add(x, y - 1); // North
    add(x + 1, y); // East
    add(x, y + 1); // South
    add(x - 1, y); // West
    if diagonal {
        add(x - 1, y - 1); // NW
        add(x + 1, y - 1); // NE
        add(x - 1, y + 1); // SW
        add(x + 1, y + 1); // SE
    }
    tiles
}
