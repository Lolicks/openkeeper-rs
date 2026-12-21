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
use crate::movement::position_tile;

/// `ObjectsController.OBJECT_TIME_TO_LIVE`: срок жизни вольной курицы и
/// предметов, выпавших из комнаты (`AbstractRoomObjectControl
/// .addNoRoomDecay`).
pub const OBJECT_TIME_TO_LIVE: f64 = 60.0;

/// Порт контрола `FlashTileControl`: тайлы, игрок и остаток времени
/// мигания в секундах.
#[derive(Debug, Clone, PartialEq)]
pub struct FlashControl {
    pub points: Vec<(u16, u16)>,
    pub player_id: u8,
    pub time: f32,
}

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
        // `FlashTileControl.updateControl`: таймер мигания тайлов идёт вместе
        // с контролами карты в каждом такте (`MapController` наследует
        // `Node` с контролами, jME обновляет их до логики сцены).
        self.tick_flash_controls();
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

    /// Порт `MapController.addControl(new FlashTileControl(points, playerId,
    /// time))`: мигание тайлов с таймером в секундах.
    pub fn add_flash_control(&mut self, points: Vec<(u16, u16)>, player_id: u8, time: f32) {
        self.flash_controls.push(FlashControl {
            points,
            player_id,
            time,
        });
    }

    /// Порт `FlashTileControl.updateControl`: `time < 0` — снять мигание
    /// (`unFlashTiles`) и убрать контроль; иначе вычесть `tpf`.
    /// Отдельный `tpf` не нужен: такт логики уже прошёл
    /// (`advance_logic_time`), шаг такта — 1 / `logic_ticks_per_second`.
    fn tick_flash_controls(&mut self) {
        if self.flash_controls.is_empty() {
            return;
        }
        let tpf = 1.0 / f32::from(self.logic_ticks_per_second().max(1));
        let mut expired = Vec::new();
        self.flash_controls.retain_mut(|control| {
            if control.time < 0.0 {
                expired.push((
                    std::mem::take(&mut control.points),
                    control.player_id,
                ));
                return false;
            }
            control.time -= tpf;
            true
        });
        // `unFlashTiles`: гасит только ещё мигающие тайлы; тайла за картой
        // нет (`getMapData().getTile(point)` вернул бы null) — пропуск.
        // Погасшие тайлы меняются — рендер получает их через
        // `onTileFlash`-эквивалент (dirty-тайлы).
        for (points, player_id) in expired {
            for (x, y) in points {
                let Some(tile) = self.tile_mut(x, y) else {
                    continue;
                };
                if tile.is_flashed(player_id) {
                    tile.set_flashed(false, player_id);
                    self.mark_tag_changed((x, y));
                }
            }
        }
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

        // Владельцы и типы уничтоженных инстансов — для пересчёта
        // доступности комнат после перезагрузки (`notifyOnSold` в Java).
        let destroyed_rooms: Vec<(u8, u8)> = destroyed_instances
            .iter()
            .filter_map(|&index| {
                self.rooms
                    .get(index as usize)
                    .map(|room| (room.owner_id, room.room_id))
            })
            .collect();
        let room_coordinates =
            self.remove_destroyed_room_instances(kwd, &destroyed_instances, &mut updatable_tiles);
        // `mapController.updateRooms(updatableTiles)`: loadRoom по каждому тайлу.
        for &(x, y) in &updatable_tiles {
            self.reload_room_after_removal(kwd, x, y);
        }
        // Новые инстансы на прежних координатах (уцелевшие части комнат).
        let mut new_instances: Vec<u32> = Vec::new();
        for &(x, y) in &room_coordinates {
            if let Some(instance) = self.tile(x, y).and_then(|tile| tile.room_id) {
                if !new_instances.contains(&instance) {
                    new_instances.push(instance);
                }
            }
        }
        self.restore_gold_capacity(kwd, room_coordinates);
        // Java `loadRoom` сразу строит контроллер комнаты (`construct`:
        // мебель и хранилища-`Storage`); в порте `load_room` строит только
        // инстанс, поэтому мебель и хранилища уцелевших комнат
        // перестраиваются здесь. После `restore_gold_capacity`:
        // регистрация Сокровищницы в `register_built_room` видит готовое
        // хранилище и не начисляет вместимость золота второй раз.
        self.reconstruct_destroyed_rooms(kwd, &new_instances);
        // Доступность типа комнаты снимается, только если комнат этого
        // типа у хранителя не осталось (ни разрушенных, ни перезагруженных).
        let mut checked: Vec<(u8, u8)> = Vec::new();
        for (owner, room_id) in destroyed_rooms {
            if checked.contains(&(owner, room_id)) {
                continue;
            }
            checked.push((owner, room_id));
            let remains = self
                .rooms
                .iter()
                .any(|room| room.room_id == room_id && room.owner_id == owner && !room.destroyed);
            if !remains {
                self.research.set_room_owned(owner, room_id, false);
            }
        }
    }

    /// Перестройка мебели и хранилищ перезагруженных комнат:
    /// `AbstractRoomController.construct` для одного инстанса
    /// (`construct_single_room_furniture` в `keeper_ai.rs`) плюс
    /// регистрации хранилищ по типам комнат. `pub(super)` — вызывается
    /// и портом продажи (`sellRoomTiles`).
    pub(super) fn reconstruct_destroyed_rooms(&mut self, kwd: &KwdFile, new_instances: &[u32]) {
        for &room_index in new_instances {
            self.construct_single_room_furniture(kwd, room_index);
            // Хранилища золота создаёт `restore_gold_capacity`
            // (`restoreGoldCapacity` в Java идёт после `updateRooms`), здесь
            // они не регистрируются повторно.
            self.register_built_room_with(kwd, room_index, false);
        }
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
                self.remove_land_room_terrain(kwd, point, destroyed);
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

    /// Selling or destroying a land room uses MapTileController.setTerrainId,
    /// not alterTerrain: keep the cell's current resources, owner and health.
    pub(super) fn remove_land_room_terrain(&mut self, kwd: &KwdFile, point: (u16, u16), terrain: u8) {
        if let Some(tile) = self.tile_mut(point.0, point.1) {
            let old = tile.terrain_id;
            tile.set_terrain_id(terrain);
            self.refresh_adjacent_room_wall_sections(kwd, point, old, terrain);
        }
    }

    /// Порт `GameWorldController.removeBridge`: мост отдаётся воде или лаве.
    /// Мана тайла становится маной жидкости.
    pub(super) fn remove_bridge(&mut self, kwd: &KwdFile, (x, y): (u16, u16)) {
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
            self.remove_room_instance(kwd, room_index, &[]);
        }
        room_coordinates
    }

    /// Порт `GameWorldController.removeRoomInstance` (Java
    /// GameWorldController.java:869-879) и `MapController.removeRoomInstances`
    /// (MapController.java:411-438): хранитель теряет вместимость и хранимое
    /// золото комнаты, тайлы больше на неё не ссылаются, а золото рассыпается
    /// кучами; мебель и кровати комнаты удаляются вместе с ней
    /// (`AbstractRoomController.removeObjects` и `RoomLairControl.destroy`).
    ///
    /// `kept_beds` — порт `detachLairs` при продаже (`removeSoldRoomInstances`
    /// отделяет кровати до удаления инстанса): эти кровати не удаляются,
    /// вызывающий вернёт их `reattach_lairs`. Путь разрушения (распад) кровати
    /// не отделяет и передаёт пустой список.
    pub(super) fn remove_room_instance(
        &mut self,
        kwd: &KwdFile,
        room_index: u32,
        kept_beds: &[WorldObjectId],
    ) {
        self.forget_portal_acquisition(room_index);
        // `CasinoController.remove`: переключатель и колёса рулетки.
        self.remove_casino_objects(room_index);
        // `RoomPrisonerControl.destroy`: пленники тюрьмы на свободе.
        self.remove_prison(room_index);
        self.release_combat_pit_fighters(room_index);
        // `RoomTortureeControl.destroy`: жертвы Пыточной на свободе.
        self.remove_torture_chamber(room_index);
        // `AbstractRoomController.remove` (мебель пола/стен) +
        // `RoomLairControl.destroy` (кровати логова). Отделённые кровати
        // (`kept_beds`) живут до решения вызывающего.
        self.remove_room_furniture_objects_keeping(room_index, kwd, kept_beds);
        // `AbstractLibraryStorageControl.destroy`: книги выпускаются на
        // пол, иначе запись библиотеки осталась бы сиротой под старым
        // индексом и книги считались бы хранимыми.
        self.destroy_library_storage(room_index);
        // `RoomFoodControl.destroy`: куры инкубатора выпускаются с
        // распадом; `RoomCrateControl.destroy`: ящики мастерской
        // остаются в мире, запись хранилища снимается.
        self.free_hatchery_chickens(kwd, room_index);
        self.hatcheries.remove(&room_index);
        self.workshops.remove(&room_index);
        self.sacrifice_histories.remove(&room_index);
        self.graveyard_decompose.remove(&room_index);
        // `removeRoomInstances` снимает `roomId` с тайлов и сигналит комнате.
        self.detach_gold_room(kwd, room_index, true);
    }

    /// Порт `AbstractRoomController.removeObjects` (Java
    /// AbstractRoomController.java:404-420) и `RoomLairControl.destroy`
    /// (Java RoomLairControl.java:121-126, `removeAllObjects`): мебель пола
    /// и стен комнаты удаляется из мира вместе с комнатой, кровати логова —
    /// тоже. Отдельных списков мебели у комнат в порте нет (кроме реестров
    /// логова, библиотеки и инкубатора), поэтому мебель определяется как в
    /// `room_furniture_tiles`/`furniture_at`: объект из списка `objects`
    /// определения комнаты, стоящий на её тайле. Кучи золота и хранимые
    /// предметы библиотеки не мебель и остаются в мире.
    ///
    /// Как `GameWorldController.removeLair` (Java GameWorldController.java:
    /// 904-915): существо, чья кровать (`CreatureSleep.lairObjectId`) удалена,
    /// теряет ссылку на неё, а задачи `ClaimLair`/`GoToSleep` этой комнаты
    /// снимаются; без кровати `has_lair` ложно, и спящий просыпается в
    /// `sleeping_update`.
    ///
    /// Кровати комнаты: реестр логова (`objectsByCoordinate`) и кровати, на
    /// которые ссылаются существа и которые стоят на её тайлах. Это набор
    /// `detachAllItems` в Java (реестр) вместе с кроватями существ.
    pub(super) fn room_lair_beds(&self, room_index: u32) -> Vec<WorldObjectId> {
        let Some(room) = self.rooms.get(room_index as usize) else {
            return Vec::new();
        };
        let mut beds: Vec<WorldObjectId> = self
            .lairs
            .get(&room_index)
            .map(|lair| lair.beds().map(|(_, bed)| bed).collect())
            .unwrap_or_default();
        for creature in &self.creatures {
            if let Some(bed) = creature.sleep.and_then(|sleep| sleep.lair) {
                if !beds.contains(&bed)
                    && self.object(bed).is_some_and(|object| {
                        position_tile([object.position[0], object.position[2]])
                            .is_some_and(|tile| room.coordinates.contains(&tile))
                    })
                {
                    beds.push(bed);
                }
            }
        }
        beds
    }

    pub(super) fn remove_room_furniture_objects_keeping(
        &mut self,
        room_index: u32,
        kwd: &KwdFile,
        kept_beds: &[WorldObjectId],
    ) {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        // Кровати логова: реестр комнаты (`objectsByCoordinate`) и кровати,
        // на которые ссылаются существа и которые стоят на тайлах комнаты.
        // Отданные вызывающему (`kept_beds`) не трогаются вовсе.
        let beds: Vec<WorldObjectId> = self
            .room_lair_beds(room_index)
            .into_iter()
            .filter(|bed| !kept_beds.contains(bed))
            .collect();
        for creature in &mut self.creatures {
            let bed_removed = creature.sleep.is_some_and(|sleep| {
                sleep.lair.is_some_and(|bed| beds.contains(&bed))
            });
            if bed_removed {
                if let Some(sleep) = creature.sleep.as_mut() {
                    sleep.lair = None;
                }
            }
            let work_removed = match creature.lair_work {
                Some(super::LairWork::Claim { room: claimed, .. }) => claimed == room_index,
                Some(super::LairWork::Sleep { tile, .. }) => {
                    bed_removed || room.coordinates.contains(&tile)
                }
                None => false,
            };
            if work_removed {
                creature.lair_work = None;
            }
        }
        self.lairs.remove(&room_index);
        self.remove_room_furniture(kwd, &room, kept_beds, &beds);
    }

    pub(super) fn remove_room_furniture(
        &mut self,
        kwd: &KwdFile,
        room: &super::RoomInstance,
        kept_beds: &[WorldObjectId],
        removed_beds: &[WorldObjectId],
    ) {
        let mut furniture_ids: Vec<u8> = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .map(|def| def.objects[0..6].iter().copied().filter(|&id| id != 0).collect())
            .unwrap_or_default();
        if Self::is_prison_room(kwd, room) {
            furniture_ids.extend([super::OBJECT_PRISON_DOOR_ID, super::OBJECT_PRISON_DOORBAR_ID]);
        }
        if Self::is_torture_room(kwd, room) {
            furniture_ids.push(super::OBJECT_TORTURE_WHEEL_ID);
        }
        if super::graveyard::is_graveyard_room(kwd, room) {
            furniture_ids.push(super::graveyard::OBJECT_CRYPT_ID);
        }
        let targets: Vec<WorldObjectId> = self
            .objects()
            .filter(|&(id, object)| {
                if object.loose_gold.is_some() || object.library_item.is_some() {
                    return false;
                }
                // Отданные кровати живут до решения вызывающего
                // (`reattachLairs`/`removeLair`), даже если id объекта
                // совпадает с мебелью комнаты.
                if kept_beds.contains(&id) {
                    return false;
                }
                removed_beds.contains(&id)
                    || (furniture_ids.contains(&object.object_id)
                        && position_tile([object.position[0], object.position[2]])
                            .is_some_and(|tile| room.coordinates.contains(&tile)))
            })
            .map(|(id, _)| id)
            .collect();
        for id in targets {
            self.spinning.remove(&id);
            self.dummy_recoils.remove(&id);
            self.remove_object(kwd, id);
        }
    }

    /// `GameWorldController.reattachLairs`: кровать возвращается в логово под
    /// её тайлом; если там нет `LAIR`-хранилища, кровать удаляется
    /// (`removeLair`). Ищется комната на тайле кровати, а не на прежних
    /// координатах.
    pub(super) fn reattach_lairs(&mut self, beds: &[WorldObjectId], kwd: &KwdFile) {
        for &bed in beds {
            let Some(object) = self.object(bed).cloned() else { continue };
            let (Ok(x), Ok(y)) = (
                u16::try_from(object.position[0].round() as i32),
                u16::try_from(object.position[2].round() as i32),
            ) else {
                self.remove_lair_object(kwd, bed);
                continue;
            };
            let room = self.tile(x, y).and_then(|tile| tile.room_id);
            let room = room.filter(|&room| self.lairs.contains_key(&room));
            match room {
                Some(room) => {
                    let owner = self.rooms[room as usize].owner_id;
                    if let Some(object) = self.objects.get_mut(bed.0).and_then(Option::as_mut) {
                        object.owner_id = owner;
                    }
                    if let Some(lair) = self.lairs.get_mut(&room) {
                        lair.move_bed(bed, (x, y));
                    }
                }
                None => self.remove_lair_object(kwd, bed),
            }
        }
    }

    /// `GameWorldController.removeLair`: кровать удаляется из мира, а
    /// существо, спавшее на ней, теряет `lairObjectId` (Java выходит из
    /// цикла после первой найденной ссылки).
    fn remove_lair_object(&mut self, kwd: &KwdFile, bed: WorldObjectId) {
        for creature in &mut self.creatures {
            if creature.sleep.is_some_and(|sleep| sleep.lair == Some(bed)) {
                if let Some(sleep) = creature.sleep.as_mut() {
                    sleep.lair = None;
                }
                break;
            }
        }
        self.spinning.remove(&bed);
        self.dummy_recoils.remove(&bed);
        self.remove_object(kwd, bed);
    }

    /// Порт `GameWorldController.restoreGoldCapacity` (Java
    /// GameWorldController.java:744-752): каждой новой комнате на прежних
    /// координатах возвращается вместимость золота. `pub(super)` — вызывается
    /// и портом продажи (`sellRoomTiles`).
    pub(super) fn restore_gold_capacity(&mut self, kwd: &KwdFile, room_coordinates: Vec<(u16, u16)>) {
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

#[cfg(test)]
mod tests {
    use ok_assets::kwd::catalog::{room_flag, GameObject, Room, TileConstruction};
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{CreatureThing, KeeperCreature, Thing};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::world::{LairWork, WorldCreatureId, WorldObject};

    const OWNER: u8 = 3;
    const FLOOR: u8 = 1;
    const ROCK: u8 = 3;
    const LAIR_TERRAIN: u8 = 16;
    const BED: u8 = 100;
    const FURNITURE: u8 = 101;
    const OTHER_OBJECT: u8 = 102;

    fn test_terrain(terrain_id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            destroyed_type_terrain_id: ROCK,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    /// Карта 9×6: скала по краю, Логово на (2..=4, 2..=3) с напольной мебелью
    /// FURNITURE в определении комнаты, существо хранителя в центре логова.
    fn fixture() -> (KwdFile, World) {
        let lair = Room {
            room_id: 2,
            terrain_id: LAIR_TERRAIN,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
            objects: [FURNITURE, 0, 0, 0, 0, 0, 0, 0],
            ..Room::default()
        };
        let kwd = KwdFile {
            level: Some(LevelInfo { ticks_per_sec: 30, ..LevelInfo::default() }),
            map: Some(GameMap {
                width: 9,
                height: 6,
                tiles: (0..6)
                    .flat_map(|z| {
                        (0..9).map(move |x| {
                            let edge = x == 0 || z == 0 || x == 8 || z == 5;
                            let in_lair = (2..=4).contains(&x) && (2..=3).contains(&z);
                            Tile {
                                terrain_id: if edge {
                                    ROCK
                                } else if in_lair {
                                    LAIR_TERRAIN
                                } else {
                                    FLOOR
                                },
                                player_id: OWNER,
                                bridge: BridgeTerrainType::None,
                                unknown: 0,
                            }
                        })
                    })
                    .collect(),
            }),
            terrain_tiles: Some(
                [
                    (FLOOR, terrain_flag::OWNABLE),
                    (ROCK, terrain_flag::SOLID),
                    (LAIR_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
                ]
                .map(|(terrain_id, flags)| (terrain_id, test_terrain(terrain_id, flags)))
                .into(),
            ),
            rooms: Some([(2, lair.clone())].into()),
            rooms_by_terrain_id: Some([(LAIR_TERRAIN, lair)].into()),
            objects: Some(
                [BED, FURNITURE, OTHER_OBJECT]
                    .map(|object_id| {
                        (object_id, GameObject { object_id, ..GameObject::default() })
                    })
                    .into(),
            ),
            creatures: Some(
                [(
                    1,
                    Creature {
                        creature_id: 1,
                        lair_object_id: BED,
                        attributes: CreatureAttributes {
                            width: 0.75,
                            hp: 100,
                            speed: 2.0,
                            time_sleep: 10,
                            ..CreatureAttributes::default()
                        },
                        ..Creature::default()
                    },
                )]
                .into(),
            ),
            things: Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: OWNER,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 3,
                    pos_y: 2,
                    level: 1,
                    initial_health: 100,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[OWNER]).expect("world");
        (kwd, world)
    }

    fn spawn_object(world: &mut World, object_id: u8, x: u16, y: u16) -> WorldObjectId {
        world.push_object(WorldObject {
            object_id,
            owner_id: OWNER,
            position: [f32::from(x), 0.0, f32::from(y)],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: None,
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        })
    }

    /// Разрушение комнаты через путь распада (`destroy_room_tiles`):
    /// мебель комнаты и кровать логова удаляются из мира, существо теряет
    /// кровать и задачу логова, прочий объект на тайле комнаты остаётся.
    #[test]
    fn destroying_room_removes_its_furniture_and_beds() {
        let (kwd, mut world) = fixture();
        let room = world.tile(3, 2).and_then(|tile| tile.room_id).expect("lair room");
        let id = WorldCreatureId(0);
        let bed = spawn_object(&mut world, BED, 3, 2);
        let furniture = spawn_object(&mut world, FURNITURE, 2, 2);
        let other = spawn_object(&mut world, OTHER_OBJECT, 3, 2);
        world.creatures[id.0].sleep.as_mut().expect("sleep").lair = Some(bed);
        world.creatures[id.0].lair_work = Some(LairWork::Claim {
            room,
            tile: (3, 2),
            started: false,
            executed: false,
        });
        assert!(world.has_lair(id));

        world.destroy_room_tiles(&kwd, &[(3, 2)]);

        assert!(world.object(bed).is_none(), "кровать логова удалена с комнатой");
        assert!(world.object(furniture).is_none(), "мебель комнаты удалена с ней");
        assert!(world.object(other).is_some(), "прочий объект — не мебель комнаты");
        assert!(!world.has_lair(id));
        assert_eq!(world.creatures[id.0].sleep.as_ref().expect("sleep").lair, None);
        assert_eq!(world.creatures[id.0].lair_work, None);
    }

    /// H1: частичное разрушение перезагружает уцелевшую часть комнаты
    /// новым инстансом, и хранилища перестраиваются под ним; полное
    /// разрушение не оставляет сиротских записей.
    #[test]
    fn partial_destroy_reconstructs_surviving_room_storage() {
        let (kwd, mut world) = fixture();
        let old = world.tile(3, 2).and_then(|tile| tile.room_id).expect("lair room");
        assert!(world.lair(old).is_some());

        world.destroy_room_tiles(&kwd, &[(3, 2)]);

        let new = world.tile(2, 2).and_then(|tile| tile.room_id).expect("surviving room");
        assert_ne!(new, old);
        assert_eq!(world.rooms[new as usize].coordinates.len(), 5);
        assert!(world.rooms[old as usize].destroyed);
        assert!(world.lair(old).is_none(), "старое хранилище снято");
        let lair = world.lair(new).expect("хранилище перестроено");
        assert_eq!(lair.max_capacity(), 5);

        // Полное разрушение: ни инстанса, ни хранилища не остаётся.
        let (kwd, mut world) = fixture();
        let all: Vec<(u16, u16)> = (2..=4).flat_map(|x| (2..=3).map(move |y| (x, y))).collect();
        world.destroy_room_tiles(&kwd, &all);
        assert!(world.tile(2, 2).unwrap().room_id.is_none());
        assert!(world.lairs.is_empty(), "сиротских хранилищ логова нет");
    }
}
