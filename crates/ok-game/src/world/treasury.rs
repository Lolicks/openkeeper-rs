//! Золото в Сокровищнице: `TreasuryController`, `RoomGoldControl` и учёт
//! золота хранителя из `GameWorldController` (`addGold`, `substractGold`
//! с тайлом, `initPlayerMoney`) (OpenKeeper, GPL-3.0-or-later).
//!
//! Куча золота хранится как сумма на тайле, без объекта мира: её вид
//! (`addRoomGold`, `StoredGoldVisuals`) на логику не влияет.
//!
//! Не перенесены: рассыпание куч при продаже или перестройке комнаты
//! (`destroy`) и доставка золота рабочими. Золото Сердца Подземелья
//! (`FiveByFiveRotatedController`) входит в общий учёт: стартовое золото
//! хранителя (`initPlayerMoney`) кладётся в Сердце, захват комнаты
//! (`PlayerGoldControl.onCaptured/onCapturedByEnemy`) переносит вместимость и
//! золото, а `substractGold` без тайла поровну вычитает из всех Сокровищниц.
//!
//! E8 [low], порядок обхода: Java `GameWorldController.addGold` берёт
//! `mapController.getRoomControllers()` (`HashMap<EntityId, IRoomController>`),
//! а `substractGold` — его `keySet()`. Rust хранит Сокровищницы в `BTreeMap`
//! по номеру комнаты, то есть обходит их по возрастанию номера. Для
//! последовательно созданных комнат это совпадает с порядком `HashMap`; на
//! суммы порядок не влияет, потому что обход идёт до нулевого остатка.
//! Отличие возможно лишь при коллизиях `EntityId.hashCode`, поэтому пункт
//! задокументирован, а не воспроизводит таблицу `HashMap`.

use std::collections::BTreeMap;

use ok_assets::kwd::catalog::{room_flag, TileConstruction};
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::decay::surrounding_tiles;
use super::pay::misc_value;
use super::{GameEvent, GameEventType, World, WorldObjectId};
use crate::keeper::{Keeper, KEEPER1_ID};
use crate::navigation::{room_accessible, Point};
use crate::player_gold::PlayerGoldControl;
use crate::room::{IRoomController, ObjectType};

/// `FiveByFiveRotatedController.getNumberOfAccessibleTiles`: у Сердца
/// Подземелья доступны только 16 тайлов по периметру 5×5, центральные 3×3 —
/// нет. Вместимость золота считается по ним, а не по всем тайлам комнаты.
const DUNGEON_HEART_GOLD_TILES: i32 = 16;

/// Порог `HashMap.TREEIFY_THRESHOLD` и наименьшая таблица для деревьев.
const TREEIFY_THRESHOLD: usize = 8;
const MIN_TREEIFY_CAPACITY: usize = 64;

/// Порт локального класса `Sale` (Java GameWorldController.java:768-775):
/// накопители процесса продажи по тайлам.
#[derive(Default)]
struct Sale {
    /// `soldTiles`.
    sold_tiles: Vec<Point>,
    /// `updatableTiles` — тайлы для `updateRooms` после удаления инстансов.
    updatable_tiles: Vec<Point>,
    /// `soldInstances` — уникальные индексы проданных инстансов.
    sold_instances: Vec<u32>,
    /// `roomCoordinates` — координаты удалённых инстансов.
    room_coordinates: Vec<Point>,
    /// `moneyToReturnByPoint` — выручка каждого проданного тайла.
    money_to_return_by_point: Vec<(Point, i32)>,
}

/// Порт `RoomGoldControl` Сокровищницы: по куче на тайл.
///
/// `objectsByCoordinate` — `HashMap<Point, …>`: тайл, куча которого
/// опустела, остаётся в нём ключом с пустым списком, а `removeGold` обходит
/// кучи в порядке корзин этой таблицы. Порядок повторяется здесь.
#[derive(Debug, Clone)]
pub struct Treasury {
    /// `MAX_GOLD_PER_TREASURY_TILE` на момент постройки.
    gold_per_tile: i32,
    /// Ключи `objectsByCoordinate` в порядке добавления; `None` — пустой список.
    piles: Vec<(Point, Option<i32>)>,
    /// Размер таблицы `HashMap`.
    table: usize,
    /// `Storage.currentCapacity`: золото в комнате.
    used_capacity: i32,
    /// `Storage.maxCapacity`: все тайлы комнаты, умноженные на `gold_per_tile`.
    max_capacity: i32,
}

impl Treasury {
    fn new(tiles: usize, gold_per_tile: i32) -> Self {
        Self {
            gold_per_tile,
            piles: Vec::new(),
            table: 16,
            used_capacity: 0,
            max_capacity: tiles as i32 * gold_per_tile,
        }
    }

    /// `FiveByFiveRotatedController.construct`: вместимость Сердца —
    /// `MAX_GOLD_PER_DUNGEON_HEART_TILE * 16`, независимо от числа тайлов.
    fn heart(gold_per_tile: i32) -> Self {
        Self {
            gold_per_tile,
            piles: Vec::new(),
            table: 16,
            used_capacity: 0,
            max_capacity: DUNGEON_HEART_GOLD_TILES * gold_per_tile,
        }
    }

    pub fn used_capacity(&self) -> i32 {
        self.used_capacity
    }

    pub fn max_capacity(&self) -> i32 {
        self.max_capacity
    }

    /// Capacity of an individual pile, which differs between the Heart
    /// and an ordinary Treasury.
    pub fn gold_per_tile(&self) -> i32 {
        self.gold_per_tile
    }

    /// Кучи золота: тайл и сумма, в порядке появления тайлов.
    pub fn piles(&self) -> impl Iterator<Item = (Point, i32)> + '_ {
        self.piles.iter().filter_map(|&(tile, gold)| Some((tile, gold?)))
    }

    /// Корзина `HashMap` для `Point.hashCode` = `31 * x + y`.
    fn bucket((x, y): Point, table: usize) -> usize {
        let hash = 31 * u32::from(x) + u32::from(y);
        ((hash ^ (hash >> 16)) as usize) & (table - 1)
    }

    /// Номера записей в порядке обхода `HashMap.values()`.
    fn hash_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.piles.len()).collect();
        order.sort_by_key(|&i| Self::bucket(self.piles[i].0, self.table));
        order
    }

    /// `HashMap.put` нового ключа: рост таблицы на девятом элементе корзины
    /// маленькой таблицы и при превышении порога загрузки.
    fn insert_key(&mut self, tile: Point) {
        if self.table < MIN_TREEIFY_CAPACITY {
            let bucket = Self::bucket(tile, self.table);
            let crowded = self.piles.iter().filter(|&&(p, _)| Self::bucket(p, self.table) == bucket).count();
            if crowded >= TREEIFY_THRESHOLD {
                self.table *= 2;
            }
        }
        self.piles.push((tile, None));
        if self.piles.len() > self.table * 3 / 4 {
            self.table *= 2;
        }
    }

    /// `putGold`: добавить на тайл сколько влезет, вернуть остаток.
    fn put_gold(&mut self, mut sum: i32, tile: Point) -> i32 {
        let index = self.piles.iter().position(|&(p, _)| p == tile);
        let stored = index.and_then(|i| self.piles[i].1).unwrap_or(0);
        if stored < self.gold_per_tile {
            let to_store = sum.min(self.gold_per_tile - stored);
            sum -= to_store;
            self.used_capacity += to_store;
            let index = index.unwrap_or_else(|| {
                self.insert_key(tile);
                self.piles.len() - 1
            });
            self.piles[index].1 = Some(stored + to_store);
        }
        sum
    }

    /// `RoomGoldControl.removeGold`: вернуть то, что взять не удалось.
    /// Ошибка оригинала перенесена: тайл, к которому подошло существо, не
    /// учитывается, кучи берутся в порядке корзин `HashMap`.
    fn remove_gold(&mut self, mut amount: i32) -> i32 {
        for index in self.hash_order() {
            let Some(gold) = self.piles[index].1 else { continue };
            let taken = gold.min(amount);
            amount -= taken;
            let remaining = gold - taken;
            self.used_capacity -= taken;
            // Опустевшая куча уходит из списка тайла, ключ остаётся
            self.piles[index].1 = (remaining > 0).then_some(remaining);
            if amount == 0 {
                break;
            }
        }
        amount
    }
}

/// Порт `IRoomController` для `PlayerGoldControl.onCaptured`/
/// `onCapturedByEnemy`: у хранилища золота есть только вместимость `GOLD`.
impl IRoomController for Treasury {
    fn can_store_gold(&self) -> bool {
        true
    }

    fn get_max_capacity(&self, object_type: ObjectType) -> i32 {
        if object_type == ObjectType::Gold {
            self.max_capacity
        } else {
            0
        }
    }

    fn get_used_capacity(&self, object_type: ObjectType) -> i32 {
        if object_type == ObjectType::Gold {
            self.used_capacity
        } else {
            0
        }
    }
}

/// Сокровищницы по номеру комнаты и `PlayerGoldControl` игроков.
#[derive(Default)]
pub(super) struct Treasuries {
    pub(super) rooms: BTreeMap<u32, Treasury>,
    pub(super) gold: BTreeMap<u8, PlayerGoldControl>,
}

impl Treasuries {
    /// Все хранилища в порядке `HashMap`/реестра: номер комнаты и данные.
    pub(super) fn iter(&self) -> impl Iterator<Item = (u32, &Treasury)> + '_ {
        self.rooms.iter().map(|(&index, treasury)| (index, treasury))
    }

    /// `IRoomController.hasObjectControl(ObjectType.GOLD)`: у комнаты есть
    /// хранилище золота. В порте это обычные Сокровищницы
    /// (`TreasuryController`) и Сердце Подземелья (`FiveByFiveRotatedController`).
    pub(super) fn has_gold_control(&self, room_index: u32) -> bool {
        self.rooms.contains_key(&room_index)
    }

    /// `IRoomObjectControl.isFullCapacity`: `currentCapacity >= maxCapacity`.
    pub(super) fn is_gold_full(&self, room_index: u32) -> bool {
        self.rooms
            .get(&room_index)
            .is_some_and(|treasury| treasury.used_capacity >= treasury.max_capacity)
    }
}

impl World {
    /// Сокровищница комнаты с данным номером.
    pub fn treasury(&self, room_index: u32) -> Option<&Treasury> {
        self.treasuries.rooms.get(&room_index)
    }

    /// Сокровищницы по возрастанию номера комнаты.
    pub fn treasuries(&self) -> impl Iterator<Item = (u32, &Treasury)> + '_ {
        self.treasuries.rooms.iter().map(|(&index, treasury)| (index, treasury))
    }

    /// `PlayerGoldControl.getGoldMax`.
    pub fn gold_max(&self, player_id: u8) -> i32 {
        self.treasuries.gold.get(&player_id).map_or(0, PlayerGoldControl::gold_max)
    }

    /// `RoomControllerFactory`: обычная комната «Treasury» хранит золото.
    pub(super) fn is_treasury(&self, kwd: &KwdFile, room_index: u32) -> bool {
        let room = &self.rooms[room_index as usize];
        kwd.rooms_by_terrain_id.as_ref().and_then(|rooms| rooms.get(&room.terrain_id)).is_some_and(|def| {
            def.tile_construction == TileConstruction::Normal && def.name.eq_ignore_ascii_case("Treasury")
        })
    }

    /// `FiveByFiveRotatedController` (в `RoomControllerFactory` — единственная
    /// комната с такой раскладкой) — Сердце Подземелья.
    pub(super) fn is_dungeon_heart(&self, kwd: &KwdFile, room_index: u32) -> bool {
        let room = &self.rooms[room_index as usize];
        kwd.rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .is_some_and(|def| def.tile_construction == TileConstruction::FiveByFiveRotated)
    }

    /// `TreasuryController.construct` и `FiveByFiveRotatedController.construct`:
    /// хранилища золота комнат.
    pub(super) fn init_treasuries(&mut self, kwd: &KwdFile) {
        let gold_per_tile = misc_value(kwd, MiscType::MaxGoldPerTreasuryTile) as i32;
        let heart_gold_per_tile = misc_value(kwd, MiscType::MaxGoldPerDungeonHeartTile) as i32;
        for &player in &self.players {
            self.treasuries.gold.insert(player, PlayerGoldControl::new());
        }
        for index in 0..self.rooms.len() as u32 {
            let treasury = if self.is_dungeon_heart(kwd, index) {
                // Как `getGoldPerObject()`/`getNumberOfAccessibleTiles()` в
                // `FiveByFiveRotatedController.construct`.
                Treasury::heart(heart_gold_per_tile)
            } else if self.is_treasury(kwd, index) {
                let room = &self.rooms[index as usize];
                Treasury::new(room.coordinates.len(), gold_per_tile)
            } else {
                continue;
            };
            if let Some(gold) = self.treasuries.gold.get_mut(&self.rooms[index as usize].owner_id) {
                gold.set_gold_max(gold.gold_max() + treasury.max_capacity());
            }
            self.treasuries.rooms.insert(index, treasury);
        }
    }

    /// Регистрация хранилища свежепостроенной Сокровищницы
    /// (`TreasuryController.construct` для одного инстанса). `add_capacity`
    /// ложно для перезагрузки после продажи/разрушения: там вместимость
    /// возвращает `restoreGoldCapacity` по уцелевшим координатам, а не
    /// регистрация комнаты (иначе она начислилась бы дважды).
    pub(super) fn register_treasury_room(&mut self, kwd: &KwdFile, room_index: u32, add_capacity: bool) {
        if self.treasuries.rooms.contains_key(&room_index) {
            return;
        }
        let gold_per_tile = misc_value(kwd, MiscType::MaxGoldPerTreasuryTile) as i32;
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        let treasury = Treasury::new(room.coordinates.len(), gold_per_tile);
        if add_capacity {
            if let Some(gold) = self.treasuries.gold.get_mut(&room.owner_id) {
                gold.set_gold_max(gold.gold_max() + treasury.max_capacity());
            }
        }
        self.treasuries.rooms.insert(room_index, treasury);
    }

    /// The surviving treasury keeps its piles when construction expands it.
    pub(super) fn resize_treasury_room(&mut self, kwd: &KwdFile, room_index: u32, tiles: usize) {
        // The heart has a fixed number of usable gold tiles and uses another layout.
        if !self.is_treasury(kwd, room_index) {
            return;
        }
        let Some(treasury) = self.treasuries.rooms.get_mut(&room_index) else {
            return;
        };
        let max = tiles as i32 * treasury.gold_per_tile;
        let extra = max - treasury.max_capacity;
        treasury.max_capacity = max;
        let owner = self.rooms[room_index as usize].owner_id;
        if let Some(gold) = self.treasuries.gold.get_mut(&owner) {
            gold.set_gold_max(gold.gold_max() + extra);
        }
    }

    /// `GameWorldController.initPlayerMoney`: стартовое золото хранителя
    /// кладётся в Сердце Подземелья, остаток — по Сокровищницам. Заодно
    /// заполняется `Keeper.dungeonHeartLocation` (порт
    /// `PlayerRoomControl.onBuild`).
    pub(super) fn init_player_money(&mut self, kwd: &KwdFile) {
        let mut hearts: BTreeMap<u8, Point> = BTreeMap::new();
        for index in 0..self.rooms.len() as u32 {
            if !self.is_dungeon_heart(kwd, index) {
                continue;
            }
            let room = &self.rooms[index as usize];
            let Some(center) = room.center() else { continue };
            hearts
                .entry(room.owner_id)
                .or_insert((center.0 as u16, center.1 as u16));
        }
        for (&player, &(x, y)) in &hearts {
            if let Some(keeper) = self.research.keeper_mut(player) {
                keeper.set_dungeon_heart_location(Some((i32::from(x), i32::from(y))));
            }
        }

        // Только хранители (`KEEPER1_ID` и выше) и только при наличии Сердца.
        let starts: Vec<(u8, i32, Point)> = hearts
            .iter()
            .filter_map(|(&player, &heart)| {
                let starting_gold = self
                    .keeper(player)
                    .and_then(Keeper::player)
                    .map_or(0, |player| player.starting_gold);
                (starting_gold > 0 && i16::from(player) >= KEEPER1_ID)
                    .then_some((player, starting_gold, heart))
            })
            .collect();
        for (player, starting_gold, heart) in starts {
            let left = self.add_gold(kwd, player, Some(heart), starting_gold);
            if left > 0 {
                self.add_gold(kwd, player, None, left);
            }
        }
    }

    /// `RoomGoldControl.addItem`: сначала на заданный тайл, затем по тайлам
    /// комнаты (порядок `TreeSet`: y, затем x). Возвращает остаток.
    fn treasury_add_item(&mut self, kwd: &KwdFile, room: u32, mut sum: i32, at: Option<Point>) -> i32 {
        let accessible: Vec<Point> = self.rooms[room as usize]
            .coordinates
            .iter()
            .copied()
            .filter(|&tile| room_accessible(self, kwd, None, tile, room))
            .collect();
        let at = at.filter(|&tile| room_accessible(self, kwd, None, tile, room));
        let Some(treasury) = self.treasuries.rooms.get_mut(&room) else { return sum };
        if let Some(tile) = at {
            sum = treasury.put_gold(sum, tile);
        }
        if sum > 0 {
            for tile in accessible {
                sum = treasury.put_gold(sum, tile);
                if sum == 0 {
                    break;
                }
            }
        }
        sum
    }

    /// `GameWorldController.addGold`: золото на тайл (в комнату на нём, чья
    /// бы она ни была) или по сокровищницам игрока. Хранителю начисляется
    /// то, что поместилось. Возвращает остаток.
    pub fn add_gold(&mut self, kwd: &KwdFile, player_id: u8, at: Option<Point>, sum: i32) -> i32 {
        let mut left = sum;
        if let Some(tile) = at {
            let room = self.tile(tile.0, tile.1).and_then(|t| t.room_id);
            if let Some(room) = room.filter(|room| self.treasuries.rooms.contains_key(room)) {
                left = self.treasury_add_item(kwd, room, sum, Some(tile));
            }
        } else {
            let rooms: Vec<u32> = self.treasuries.rooms.keys().copied().collect();
            for room in rooms {
                if self.rooms[room as usize].owner_id != player_id {
                    continue;
                }
                left = self.treasury_add_item(kwd, room, left, None);
                if left == 0 {
                    break;
                }
            }
        }
        self.player_gold(player_id, |gold, keeper| gold.add_gold(keeper, sum - left));
        left
    }

    /// The amount in this actual bound room and tile, not all the room's gold.
    pub fn stored_gold_at(&self, room_index: u32, tile: Point) -> Option<i32> {
        if self.tile(tile.0, tile.1)?.room_id != Some(room_index)
            || self.rooms.get(room_index as usize)?.destroyed
        {
            return None;
        }
        self.treasury(room_index)?.piles()
            .find_map(|(point, amount)| (point == tile && amount > 0).then_some(amount))
    }

    pub fn is_stored_gold_pickable(&self, player: u8, room_index: u32, tile: Point) -> bool {
        self.rooms.get(room_index as usize).is_some_and(|room| room.owner_id == player)
            && self.is_visible_for(player, tile.0, tile.1)
            && self.hand_catalog.object_flags(super::STORED_GOLD_OBJECT_ID)
                .is_some_and(|flags| flags & ok_assets::kwd::catalog::object_flag::CAN_BE_PICKED_UP != 0)
            && self.stored_gold_at(room_index, tile)
                .is_some_and(|amount| self.keeper(player).is_some_and(|keeper| keeper.gold() >= amount))
    }

    /// GameWorldController.putToKeeperHand removes the targeted room object
    /// and debits that exact amount. Unlike the HUD button, this takes the
    /// whole clicked pile, with no withdrawals from its neighbours.
    pub fn take_stored_gold_for_hand(&mut self, player: u8, room_index: u32, tile: Point) -> Option<super::HandObject> {
        if !self.is_stored_gold_pickable(player, room_index, tile) {
            return None;
        }
        let storage = self.treasuries.rooms.get_mut(&room_index)?;
        let (_, entry) = storage.piles.iter_mut().find(|(point, _)| *point == tile)?;
        let amount = entry.take()?;
        storage.used_capacity -= amount;
        let max_gold = storage.gold_per_tile();
        self.player_gold(player, |gold, keeper| {
            gold.sub_gold(keeper, amount);
        });
        let mut object = self.hand_gold_object(amount, max_gold);
        object.object_id = super::STORED_GOLD_OBJECT_ID;
        object.owner_id = player;
        object.position = [f32::from(tile.0), super::FLOOR_HEIGHT, f32::from(tile.1)];
        self.emit_game_event(
            super::GameEvent::new(super::GameEventType::PickedUp)
                .about_object_type(object.object_id, object.position),
        );
        Some(object.into())
    }

    /// `GameWorldController.substractGold(amount, playerId, p)`: золото из
    /// сокровищницы игрока на тайле. Возвращает то, что взять не удалось.
    /// Как в оригинале, золото хранителя уменьшается, только если его
    /// хватает (`subGold`), иначе остаётся прежним.
    pub(super) fn substract_gold_at(&mut self, amount: i32, player_id: u8, tile: Point) -> i32 {
        let Some(room) = self.tile(tile.0, tile.1).and_then(|t| t.room_id) else { return amount };
        if self.rooms[room as usize].owner_id != player_id {
            return amount;
        }
        let Some(treasury) = self.treasuries.rooms.get_mut(&room) else { return amount };
        let left = treasury.remove_gold(amount);
        self.player_gold(player_id, |gold, keeper| {
            gold.sub_gold(keeper, amount - left);
        });
        left
    }

    /// `GameWorldController.substractGold(amount, playerId)`: золото
    /// вычитается поровну из всех хранилищ игрока. Возвращает остаток,
    /// который взять не удалось.
    pub fn substract_gold(&mut self, amount: i32, player_id: u8) -> i32 {
        // Если у игрока вообще нет золота, комнаты не обходим.
        if self.keeper(player_id).is_none_or(|keeper| keeper.gold() == 0) {
            return amount;
        }

        let mut rooms: Vec<u32> = self
            .treasuries
            .rooms
            .keys()
            .copied()
            .filter(|&room| self.rooms[room as usize].owner_id == player_id)
            .collect();
        let mut money_left = amount;
        while money_left > 0 && !rooms.is_empty() {
            // `Math.ceil((float) moneyToSubstract / playersTreasuries.size())`.
            let mut gold_to_remove =
                (money_left + rooms.len() as i32 - 1) / rooms.len() as i32;
            let mut index = 0;
            while index < rooms.len() {
                let room = rooms[index];
                // `goldToRemove = Math.min(moneyToSubstract, goldToRemove)`.
                gold_to_remove = money_left.min(gold_to_remove);
                let Some(treasury) = self.treasuries.rooms.get_mut(&room) else {
                    rooms.remove(index);
                    continue;
                };
                // `moneyToSubstract -= goldToRemove - control.removeGold(goldToRemove)`.
                let cannot_remove = treasury.remove_gold(gold_to_remove);
                money_left -= gold_to_remove - cannot_remove;
                // `if (control.getCurrentCapacity() == 0) iter.remove()`.
                if treasury.used_capacity() == 0 {
                    rooms.remove(index);
                } else {
                    index += 1;
                }
                if money_left == 0 {
                    break;
                }
            }
        }

        // `playerControllers.get(playerId).getGoldControl().subGold(...)`.
        self.player_gold(player_id, |gold, keeper| {
            gold.sub_gold(keeper, amount - money_left);
        });
        money_left
    }

    /// `RoomListener.onCapturedByEnemy`/`onCaptured` для
    /// `PlayerGoldControl`: старый владелец теряет вместимость и
    /// хранящееся в комнате золото, новый — получает. Само золото остаётся
    /// в комнате (`Treasury.used_capacity` не меняется).
    pub(super) fn apply_room_captured_gold(&mut self, room_index: u32, owner: u8, player_id: u8) {
        let Some(treasury) = self.treasuries.rooms.get(&room_index).cloned() else {
            return;
        };
        self.player_gold(owner, |gold, keeper| {
            gold.on_captured_by_enemy(keeper, &treasury);
        });
        self.player_gold(player_id, |gold, keeper| {
            gold.on_captured(keeper, &treasury);
        });
    }

    /// Общая часть `GameWorldController.removeRoomInstance` (Java
    /// GameWorldController.java:869-879) и `RoomGoldControl.destroy`
    /// (RoomGoldControl.java:111-134): снять с хранителя вместимость и
    /// хранимое золото, убрать хранилище из реестра и рассыпать золото
    /// кучами на тайлах комнаты. `clear_tiles` — порт
    /// `removeRoomInstances`: у проданной комнаты тайлы больше на неё не
    /// ссылаются (`MapTileController.setRoomId(null)`).
    pub(super) fn detach_gold_room(&mut self, _kwd: &KwdFile, room_index: u32, clear_tiles: bool) -> bool {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return false;
        };
        // Комната может и не хранить золото; тогда снимать с хранителя нечего.
        if let Some(treasury) = self.treasuries.rooms.remove(&room_index) {
            // `substractGoldCapacityFromPlayer` + `playerGoldControl.subGold(...)`.
            let owner = room.owner_id;
            self.player_gold(owner, |gold, keeper| {
                gold.sub_gold(keeper, treasury.used_capacity());
                gold.set_gold_max(gold.gold_max() - treasury.max_capacity());
            });
            // `RoomGoldControl.destroy`: старое золото удалено, вместо него —
            // новые кучи по `getGoldPerObject()` каждая, без слияния.
            let gold_per_tile = treasury.gold_per_tile;
            let piles: Vec<(Point, i32)> = treasury.piles().collect();
            for (tile, amount) in piles {
                self.add_loose_gold_pile_new(tile, amount, gold_per_tile);
            }
        }
        if let Some(room) = self.rooms.get_mut(room_index as usize) {
            room.destroyed = true;
        }
        if clear_tiles {
            for (x, y) in room.coordinates {
                if let Some(tile) = self.tile_mut(x, y) {
                    tile.room_id = None;
                }
            }
        }
        true
    }

    /// Порт `KeeperDefeatSystem.ruinHeartRoom` (Java KeeperDefeatSystem.java:
    /// 215-229). Золото и вместимость Сердца снимаются с `PlayerGoldControl`,
    /// сама комната помечается разрушенной, а её золото остаётся на полу.
    pub(super) fn ruin_heart_room(&mut self, kwd: &KwdFile, player_id: u8) -> bool {
        let Some((x, y)) = self
            .keeper(player_id)
            .and_then(Keeper::dungeon_heart_location)
        else {
            return false;
        };
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            return false;
        };
        let Some(room_index) = self.tile(x, y).and_then(|tile| tile.room_id) else {
            return false;
        };
        if !self.is_dungeon_heart(kwd, room_index) {
            return false;
        }
        // Сердце остаётся комнатой на карте (Java `room.destroy()`), поэтому
        // тайлы сохраняют `roomId`. Даже без GOLD-контрола комната руинится.
        let _ = self.detach_gold_room(kwd, room_index, false);
        if let Some(room) = self.rooms.get_mut(room_index as usize) {
            room.destroyed = true;
        }
        true
    }

    /// Порт продажи по тайлам: `GameWorldController.sellTiles` +
    /// `sellRoomTiles` + `sellTile` (Java GameWorldController.java:650-666,
    /// 689-711) и `removeSoldRoomInstances` + `restoreGoldCapacity` +
    /// `returnSaleRevenue` (716-752, 755-766).
    ///
    /// Каждый sellable-тайл списка меняется по одному: террейн тайла
    /// становится destroyed-типом (мосты возвращаются жидкости), `ROOM_SOLD`
    /// публикуется на каждый тайл. Инстансы проданных тайлов удаляются,
    /// уцелевшие комнатные тайлы `updateRooms`/`loadRoom` пересобирает в
    /// новые инстансы, кровати логова возвращаются, вместимость золота
    /// восстанавливается, и выручка каждого тайла
    /// `(int) (cost * (percentage / 100))` распределяется по Сокровищницам,
    /// остаток падает кучей на проданном тайле. Продажа последнего тайла
    /// оставляет ни одного уцелевшего — комната исчезает целиком.
    ///
    /// Возвращает проданные тайлы (`changedTiles` Java).
    pub fn sell_tiles(&mut self, kwd: &KwdFile, tiles: &[(i32, i32)], player_id: u8) -> Vec<Point> {
        let mut sale = Sale::default();
        for &(x, y) in tiles {
            let (Ok(tx), Ok(ty)) = (u16::try_from(x), u16::try_from(y)) else {
                continue;
            };
            // `sellTiles`: `mapController.isSellable(tile, playerId)`.
            if !self.is_sellable(kwd, tx, ty, player_id) {
                continue;
            }
            self.sell_tile(kwd, tx, ty, &mut sale);
        }
        if sale.sold_tiles.is_empty() {
            return Vec::new();
        }
        // (owner, тип комнаты) удалённых инстансов — до снятия реестров,
        // для пересчёта доступности исследований после перезагрузки.
        let sold_instances: Vec<u32> = sale.sold_instances.clone();
        let destroyed_rooms: Vec<(u8, u8)> = sold_instances
            .iter()
            .filter_map(|&index| {
                self.rooms
                    .get(index as usize)
                    .map(|room| (room.owner_id, room.room_id))
            })
            .collect();

        let detached_beds = self.remove_sold_room_instances(kwd, &mut sale);
        // `mapController.updateRooms(sale.updatableTiles)`: `loadRoom` по
        // каждому тайлу; уцелевшие тайлы комнат собираются новыми инстансами.
        for &(x, y) in &sale.updatable_tiles {
            self.reload_room_after_removal(kwd, x, y);
        }
        // `reattachLairs`: кровати возвращаются в уцелевшее логово или
        // удаляются, если их тайлы тоже проданы.
        self.reattach_lairs(&detached_beds, kwd);
        // `restoreGoldCapacity(sale.roomCoordinates)`.
        let room_coordinates = sale.room_coordinates.clone();
        self.restore_gold_capacity(kwd, room_coordinates.clone());
        // `loadRoom` в Java строит контроллер комнаты (`construct`): мебель
        // и регистрации хранилищ уцелевших комнат перестраиваются здесь.
        let mut new_instances: Vec<u32> = Vec::new();
        for &(x, y) in &room_coordinates {
            if let Some(instance) = self.tile(x, y).and_then(|tile| tile.room_id) {
                if !new_instances.contains(&instance) {
                    new_instances.push(instance);
                }
            }
        }
        self.reconstruct_destroyed_rooms(kwd, &new_instances);
        // Доступность для исследований снимается только если комнат этого
        // типа у хранителя не осталось (`PlayerRoomControl.onSold`).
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
        // Keep authored sale order: an early tile can fill the remaining
        // Treasury capacity, changing the next tile's overflow amount.
        for (tile, value) in sale.money_to_return_by_point {
            self.return_sale_revenue(kwd, tile, player_id, value);
        }
        sale.sold_tiles
    }

    /// Порт `GameWorldController.sellTile` (Java
    /// GameWorldController.java:689-711): меняет террейн только этого тайла
    /// и копит долю продажи в `Sale`.
    fn sell_tile(&mut self, kwd: &KwdFile, x: u16, y: u16, sale: &mut Sale) {
        let Some(tile) = self.tile(x, y).cloned() else {
            return;
        };
        let Some(room_index) = tile.room_id else {
            return;
        };
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        sale.sold_tiles.push((x, y));
        // `entityData.removeComponent(tile.getEntityId(), WoodenBridgeDecay.class)`.
        self.remove_wooden_bridge_decay(x, y);
        // `GameWorldController.sellTile`: `ROOM_SOLD` на каждый тайл.
        self.emit_game_event(GameEvent::new(GameEventType::RoomSold).about_room(
            room_index,
            room.room_id,
            Some((x, y)),
        ));
        // Java `kwdFile.getRoomByTerrain(tile.getTerrainId())`.
        let room_def = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&tile.terrain_id))
            .cloned();
        let placeable_on_land = room_def
            .as_ref()
            .is_some_and(|def| def.flags & room_flag::PLACEABLE_ON_LAND != 0);
        if placeable_on_land {
            // Местность проданного тайла превращается в destroyed-тип
            // (комнаты на суше), мостовые тайлы возвращаются жидкости.
            let destroyed = self
                .tile(x, y)
                .and_then(|tile| self.terrain(kwd, tile))
                .map(|terrain| terrain.destroyed_type_terrain_id);
            if let Some(destroyed) = destroyed.filter(|&id| {
                kwd.terrain_tiles
                    .as_ref()
                    .is_some_and(|terrains| terrains.contains_key(&id))
            }) {
                self.remove_land_room_terrain(kwd, (x, y), destroyed);
            }
        } else {
            self.remove_bridge(kwd, (x, y));
        }
        self.mark_dirty(kwd, x, y);
        // `(int) (cost * (percentage / 100))` — цена процента плавающая,
        // произведение округляется к нулю при приведении.
        let cost = room_def.map_or(0, |def| i32::from(def.cost));
        let percentage = misc_value(kwd, MiscType::RoomSellValuePercentageOfCost);
        let revenue_per_tile = (cost as f32 * (percentage as f32 / 100.0)) as i32;
        sale.money_to_return_by_point.push(((x, y), revenue_per_tile));
        // `sale.soldInstances.add(tile.getRoomId())` — до смены террейна.
        if !sale.sold_instances.contains(&room_index) {
            sale.sold_instances.push(room_index);
        }
        for p in surrounding_tiles(self, (x, y), true) {
            if !sale.updatable_tiles.contains(&p) {
                sale.updatable_tiles.push(p);
            }
        }
    }

    /// Порт `GameWorldController.removeSoldRoomInstances` (Java
    /// GameWorldController.java:716-731): у каждого проданного инстанса
    /// окрестности координат идут в `updatableTiles`, сами координаты — в
    /// `roomCoordinates`, кровати отделяются (`detachLairs`) и инстанс
    /// удаляется (`removeRoomInstance` + `MapController.removeRoomInstances`,
    /// рассыпающий хранимое золото кучами).
    fn remove_sold_room_instances(&mut self, kwd: &KwdFile, sale: &mut Sale) -> Vec<WorldObjectId> {
        let mut detached_beds: Vec<WorldObjectId> = Vec::new();
        for &room_index in &sale.sold_instances {
            let Some(room) = self.rooms.get(room_index as usize).cloned() else {
                continue;
            };
            for point in &room.coordinates {
                for p in surrounding_tiles(self, *point, true) {
                    if !sale.updatable_tiles.contains(&p) {
                        sale.updatable_tiles.push(p);
                    }
                }
            }
            sale.room_coordinates
                .extend(room.coordinates.iter().copied());
            // `detachLairs`: кровати переживают продажу, если их тайлы
            // остались комнатой (`reattach_lairs` после перезагрузки).
            let beds = self.detach_lair_items(room_index);
            self.remove_room_instance(kwd, room_index, &beds);
            detached_beds.extend(beds);
        }
        detached_beds
    }

    /// Порт `GameWorldController.sellTrap` (Java
    /// GameWorldController.java:641-660): своя ловушка на тайле продаётся
    /// по `TrapSellRules.getSellValue`; выручка сразу возвращается игроку.
    /// `true` — ловушка продана.
    pub fn sell_trap(&mut self, kwd: &KwdFile, tile: Point, player_id: u8) -> bool {
        // Только сущности на тайле, не все ловушки карты; `TrapSellRules
        // .isSellable`: ловушку продаёт только владелец.
        let Some(index) = self
            .traps
            .iter()
            .position(|trap| !trap.removed && trap.point == Some(tile) && trap.owner_id == player_id)
        else {
            return false;
        };
        let trap_id = self.traps[index].trap_id;
        let gold_cost = kwd
            .traps
            .as_ref()
            .and_then(|traps| traps.get(&trap_id))
            .map_or(0, |definition| i32::from(definition.gold_cost));
        let percentage = misc_value(kwd, MiscType::TrapSellValuePercentageOfCost);
        let sale_value = Self::trap_sell_value(gold_cost, percentage);
        // `trapsController.createController(entityId).remove()`: ловушка
        // снимается без эффекта смерти (он у `HealthSystem`), мана и угроза
        // уходят вместе с сущностью.
        let trap = &mut self.traps[index];
        trap.removed = true;
        trap.mana_generation = 0;
        trap.threat = 0;
        self.mark_tag_changed(tile);
        self.return_sale_revenue(kwd, tile, player_id, sale_value);
        true
    }

    /// Порт `GameWorldController.sellDoor` (Java
    /// GameWorldController.java:667-677) и `DoorsController.sellDoor`
    /// (DoorsController.java:218-233): своя дверь на тайле снимается;
    /// выручка — `goldCost * (int) ROOM_SELL_VALUE_PERCENTAGE_OF_COST / 100`
    /// в целочисленной арифметике (оригинал не использует переменную
    /// `DOOR_SELL_VALUE_PERCENTAGE_OF_COST`). `true` — дверь продана.
    pub fn sell_door(&mut self, kwd: &KwdFile, tile: Point, player_id: u8) -> bool {
        // Только сущности на тайле; владелец должен совпадать.
        let Some((id, door_id)) = self
            .doors_at(tile)
            .find(|(_, door)| door.owner_id == player_id)
            .map(|(id, door)| (id, door.door_id))
        else {
            return false;
        };
        let gold_cost = kwd
            .doors
            .as_ref()
            .and_then(|doors| doors.get(&door_id))
            .map_or(0, |definition| i32::from(definition.gold_cost));
        let percentage = misc_value(kwd, MiscType::RoomSellValuePercentageOfCost) as i32;
        let sale_value = gold_cost * percentage / 100;
        self.remove_door(id);
        self.return_sale_revenue(kwd, tile, player_id, sale_value);
        true
    }

    /// Порт `TrapSellRules.getSellValue` (Java TrapSellRules.java:49-51):
    /// `(int) (goldCost * (sellValuePercentage / 100))`.
    fn trap_sell_value(gold_cost: i32, sell_value_percentage: f64) -> i32 {
        (gold_cost as f32 * (sell_value_percentage as f32 / 100.0)) as i32
    }

    /// Порт `GameWorldController.returnSaleRevenue` (Java
    /// GameWorldController.java:755-766): выручка в Сокровищницы, остаток —
    /// кучей на тайле продажи.
    fn return_sale_revenue(&mut self, kwd: &KwdFile, tile: Point, player_id: u8, value: i32) {
        let max_pile = misc_value(kwd, MiscType::MaxGoldPileOutsideTreasury) as i32;
        let left = self.add_gold(kwd, player_id, None, value);
        if left > 0 {
            self.spawn_distinct_gold_pile(tile, left, Some(max_pile));
        }
    }


    /// `GameWorldController.addGoldCapacityToPlayer` (Java
    /// GameWorldController.java:349-355): команда хранителя получает
    /// вместимость хранилища комнаты. После `destroyRoomTiles` комната
    /// перезагружается (`load_room`) новым инстансом, а в порте хранилище
    /// строится только при загрузке мира. Поэтому оно создаётся здесь
    /// заново, как `TreasuryController.construct`/
    /// `FiveByFiveRotatedController.construct`: по числу тайлов или
    /// периметру Сердца.
    ///
    /// В Java `restoreGoldCapacity` вызывается для координат уничтоженных
    /// комнат, а у перезагруженного инстанса `getGoldMax` уже равен нулю
    /// (`removeRoomInstance` его вычел), поэтому повторное начисление
    /// вместимости даёт ровно одно хранилище на инстанс.
    pub(super) fn add_gold_capacity_to_player(&mut self, kwd: &KwdFile, room_index: u32) {
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        let capacity = if self.is_dungeon_heart(kwd, room_index) {
            // `FiveByFiveRotatedController.construct`.
            let heart_gold_per_tile = misc_value(kwd, MiscType::MaxGoldPerDungeonHeartTile) as i32;
            let treasury = Treasury::heart(heart_gold_per_tile);
            let capacity = treasury.max_capacity();
            self.treasuries.rooms.insert(room_index, treasury);
            capacity
        } else if self.is_treasury(kwd, room_index) {
            // `TreasuryController.construct`.
            let gold_per_tile = misc_value(kwd, MiscType::MaxGoldPerTreasuryTile) as i32;
            let treasury = Treasury::new(room.coordinates.len(), gold_per_tile);
            let capacity = treasury.max_capacity();
            self.treasuries.rooms.insert(room_index, treasury);
            capacity
        } else {
            return;
        };
        self.player_gold(room.owner_id, |gold, _keeper| {
            gold.set_gold_max(gold.gold_max() + capacity);
        });
    }

    /// `playerControllers.get(playerId).getGoldControl()` вместе с хранителем.
    fn player_gold(&mut self, player_id: u8, change: impl FnOnce(&mut PlayerGoldControl, &mut Keeper)) {
        let Some(gold) = self.treasuries.gold.get_mut(&player_id) else { return };
        let Some(keeper) = self.research.keeper_mut(player_id) else { return };
        change(gold, keeper);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use ok_assets::kwd::catalog::{room_flag, GameObject, Player, Room, TileConstruction};
    use ok_assets::kwd::catalog2::{door_flag, Door, Trap};
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{
        thing_creature_flag, CreatureThing, KeeperCreature, Thing, TrapThing,
    };
    use ok_assets::kwd::variables::{MiscType, MiscVariable};
    use ok_assets::kwd::{BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile};

    use super::*;
    use crate::level_simulation::LevelSimulation;
    use crate::world::{AiState, GameEventEntity, WorldCreatureId, WorldObject, WorldObjectId};

    const ROCK: u8 = 1;
    const FLOOR: u8 = 2;
    const HEART: u8 = 3;
    const TREASURY: u8 = 4;
    const TREASURY2: u8 = 5;
    const LAIR_TERRAIN: u8 = 6;

    const NEUTRAL: u8 = 2;
    const PLAYER: u8 = 3;
    const OTHER: u8 = 4;
    const GOLD_PER_TILE: i32 = 1000;
    const BED: u8 = 100;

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

    fn terrain(terrain_id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            // Проданная/разрушенная ownable-земля становится скалой.
            destroyed_type_terrain_id: ROCK,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    fn heart_room_def() -> Room {
        Room {
            room_id: 5,
            name: "Dungeon Heart".into(),
            terrain_id: HEART,
            tile_construction: TileConstruction::FiveByFiveRotated,
            flags: room_flag::PLACEABLE_ON_LAND,
            ..Room::default()
        }
    }

    fn treasury_def(terrain_id: u8, room_id: u8) -> Room {
        Room {
            room_id,
            name: "Treasury".into(),
            terrain_id,
            tile_construction: TileConstruction::Normal,
            // `Room.cost` для проверки выручки от продажи.
            cost: 100,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
            ..Room::default()
        }
    }

    /// Собирает синтетический уровень: `layout(x, y) -> (terrain_id, owner)`.
    fn build_world(
        width: u16,
        height: u16,
        layout: impl Fn(u16, u16) -> (u8, u8),
        rooms: Vec<Room>,
        players: Vec<Player>,
        vars: &[(MiscType, f32)],
    ) -> (KwdFile, World) {
        let terrains: BTreeMap<u8, Terrain> = [
            (ROCK, terrain(ROCK, terrain_flag::SOLID)),
            (FLOOR, terrain(FLOOR, terrain_flag::OWNABLE)),
            (HEART, terrain(HEART, terrain_flag::ROOM | terrain_flag::OWNABLE)),
            (
                TREASURY,
                terrain(TREASURY, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ),
            (
                TREASURY2,
                terrain(TREASURY2, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ),
            (
                LAIR_TERRAIN,
                terrain(LAIR_TERRAIN, terrain_flag::ROOM | terrain_flag::OWNABLE),
            ),
        ]
        .into();

        let mut tiles = Vec::with_capacity(width as usize * height as usize);
        for y in 0..height {
            for x in 0..width {
                let (terrain_id, player_id) = layout(x, y);
                tiles.push(Tile {
                    terrain_id,
                    player_id,
                    bridge: BridgeTerrainType::None,
                    unknown: 0,
                });
            }
        }

        let player_ids: Vec<u8> = players.iter().map(|player| player.player_id).collect();
        let mut kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                ..LevelInfo::default()
            }),
            map: Some(GameMap {
                width: u32::from(width),
                height: u32::from(height),
                tiles,
            }),
            terrain_tiles: Some(terrains),
            rooms: Some(rooms.iter().map(|room| (room.room_id, room.clone())).collect()),
            rooms_by_terrain_id: Some(
                rooms
                    .iter()
                    .map(|room| (room.terrain_id, room.clone()))
                    .collect(),
            ),
            players: Some(players.into_iter().map(|player| (player.player_id, player)).collect()),
            ..KwdFile::default()
        };
        for &(kind, value) in vars {
            set_var(&mut kwd, kind, value);
        }
        let world = World::new(&kwd, &player_ids).expect("world");
        (kwd, world)
    }

    fn player(player_id: u8, starting_gold: i32) -> Player {
        Player {
            player_id,
            starting_gold,
            ..Player::default()
        }
    }

    /// Координаты инстанса комнаты для продажи по тайлам (`sell_tiles`).
    fn room_tiles(world: &World, room_index: u32) -> Vec<(i32, i32)> {
        world.rooms[room_index as usize]
            .coordinates
            .iter()
            .map(|&(x, y)| (i32::from(x), i32::from(y)))
            .collect()
    }

    /// 7×7: Сердце 5×5 в центре, скала по краю.
    fn heart_world(starting_gold: i32) -> (KwdFile, World) {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 6 || y == 6 {
                (ROCK, NEUTRAL)
            } else if (1..=5).contains(&x) && (1..=5).contains(&y) {
                (HEART, PLAYER)
            } else {
                (FLOOR, PLAYER)
            }
        };
        build_world(
            7,
            7,
            layout,
            vec![heart_room_def()],
            vec![player(PLAYER, starting_gold)],
            &[
                (MiscType::MaxGoldPerDungeonHeartTile, GOLD_PER_TILE as f32),
                (MiscType::MaxGoldPerTreasuryTile, GOLD_PER_TILE as f32),
            ],
        )
    }

    fn heart_room(world: &World) -> u32 {
        world.tile(3, 3).unwrap().room_id.expect("heart room")
    }

    fn spawn_gold(world: &mut World, x: u16, y: u16, amount: i32) -> WorldObjectId {
        world.push_object(WorldObject {
            object_id: 1,
            owner_id: NEUTRAL,
            position: [f32::from(x), crate::world::FLOOR_HEIGHT, f32::from(y)],
            rotation: 0.0,
            additional_mesh: None,
            library_item: None,
            loose_gold: Some(amount),
            loose_gold_max: None,
            health: None,
            damage: 0,
            regeneration: 0,
            regeneration_time: None,
            decay: None,
        })
    }

    /// E1: стартовое золото уровня кладётся в Сердце, а его вместимость
    /// (`MAX_GOLD_PER_DUNGEON_HEART_TILE * 16`) входит в `goldMax`.
    #[test]
    fn captured_heart_with_custom_id_registers_the_new_keepers_center() {
        let (mut kwd, _) = heart_world(0);
        let heart = kwd.rooms_by_terrain_id.as_mut().unwrap().values_mut()
            .find(|room| room.tile_construction == TileConstruction::FiveByFiveRotated).unwrap();
        heart.room_id = 73;
        let other = PLAYER + 1;
        let mut world = World::new(&kwd, &[PLAYER, other]).unwrap();
        let index = world.rooms.iter().position(|room| room.room_id == 73).unwrap() as u32;
        let center = world.rooms[index as usize].center();
        assert_eq!(world.keeper(other).unwrap().dungeon_heart_location(), None);
        world.transfer_room(&kwd, index, other);
        assert_eq!(world.keeper(other).unwrap().dungeon_heart_location(), center);
    }

    #[test]
    fn starting_gold_goes_to_dungeon_heart_and_counts_in_gold_max() {
        let (_kwd, world) = heart_world(2500);
        let heart = heart_room(&world);

        assert_eq!(world.rooms[heart as usize].room_id, 5);
        assert_eq!(world.gold_max(PLAYER), 16 * GOLD_PER_TILE);
        assert_eq!(world.treasury(heart).unwrap().max_capacity(), 16 * GOLD_PER_TILE);
        assert_eq!(world.treasury(heart).unwrap().used_capacity(), 2500);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 2500);
        assert_eq!(
            world.keeper(PLAYER).unwrap().dungeon_heart_location(),
            Some((3, 3))
        );
    }

    #[test]
    fn keeper_hand_withdraws_the_clicked_pile_and_not_the_neighbour() {
        use ok_assets::kwd::catalog::{GameObject, object_flag};
        let (mut kwd, _) = heart_world(2500);
        kwd.objects = Some([(super::super::STORED_GOLD_OBJECT_ID, GameObject {
            object_id: super::super::STORED_GOLD_OBJECT_ID,
            flags: object_flag::CAN_BE_PICKED_UP | object_flag::OBJECT_TYPE_GOLD,
            ..Default::default()
        })].into());
        let mut world = World::new(&kwd, &[PLAYER, PLAYER + 1]).unwrap();
        let room = heart_room(&world);
        let starting: Vec<_> = world.treasury(room).unwrap().piles().collect();
        // Click a non-first pile, so removing from the room in hash order
        // would take the wrong pile and amount.
        let &(click, amount) = starting.last().unwrap();
        let &(neighbor, neighbor_amount) = starting.first().unwrap();
        assert_ne!(click, neighbor);
        assert!(world.is_stored_gold_pickable(PLAYER, room, click));
        assert!(world.take_stored_gold_for_hand(PLAYER + 1, room, click).is_none());
        assert!(world.take_stored_gold_for_hand(PLAYER, room + 1, click).is_none());
        let held = world.take_stored_gold_for_hand(PLAYER, room, click).unwrap();
        assert_eq!(held.object.loose_gold, Some(amount));
        assert_eq!(held.object.object_id, super::super::STORED_GOLD_OBJECT_ID);
        assert_eq!(world.stored_gold_at(room, click), None);
        assert_eq!(world.stored_gold_at(room, neighbor), Some(neighbor_amount));
        assert!(world.take_stored_gold_for_hand(PLAYER, room, click).is_none());
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 2500 - amount);
        assert!(world.drop_hand_object_at_for_player(held, click, PLAYER));
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 2500);
        assert_eq!(world.stored_gold_at(room, click), Some(amount));
    }

    /// E2: свободная куча золота на тайле Сердца поглощается хранилищем.
    #[test]
    fn loose_gold_on_dungeon_heart_is_absorbed() {
        let (mut kwd, mut world) = heart_world(0);
        use ok_assets::kwd::catalog::{GameObject, object_flag};
        kwd.objects = Some([(1, GameObject { object_id: 1,
            flags: object_flag::PLACEABLE | object_flag::OBJECT_TYPE_GOLD, ..GameObject::default() })].into());
        let heart = heart_room(&world);
        spawn_gold(&mut world, 3, 3, 400);

        world.tick_loose_objects(&kwd);

        assert_eq!(world.treasury(heart).unwrap().used_capacity(), 400);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 400);
        assert!(world.objects().all(|(_, object)| object.loose_gold.is_none()));
    }

    /// E3: захват Сокровищницы с золотом переносит вместимость и золото от
    /// старого владельца новому (`onCapturedByEnemy`/`onCaptured`).
    #[test]
    fn capturing_treasury_moves_capacity_and_gold_between_players() {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 6 || y == 4 {
                (ROCK, NEUTRAL)
            } else if (x == 2 || x == 3) && y == 2 {
                (TREASURY, PLAYER)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let (kwd, mut world) = build_world(
            7,
            5,
            layout,
            vec![treasury_def(TREASURY, 1)],
            vec![player(PLAYER, 0), player(OTHER, 0)],
            &[(MiscType::MaxGoldPerTreasuryTile, GOLD_PER_TILE as f32)],
        );
        let room = world.tile(2, 2).unwrap().room_id.expect("treasury");

        assert_eq!(world.gold_max(PLAYER), 2 * GOLD_PER_TILE);
        assert_eq!(world.gold_max(OTHER), 0);
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 500), 0);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 500);

        world.transfer_room(&kwd, room, OTHER);

        assert_eq!(world.rooms[room as usize].owner_id, OTHER);
        assert_eq!(world.gold_max(PLAYER), 0);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 0);
        assert_eq!(world.gold_max(OTHER), 2 * GOLD_PER_TILE);
        assert_eq!(world.keeper(OTHER).unwrap().gold(), 500);
        // Золото остаётся в комнате, меняется только владелец.
        assert_eq!(world.treasury(room).unwrap().used_capacity(), 500);
    }

    /// E6: `substractGold` поровну обходит все Сокровищницы владельца.
    #[test]
    fn substract_gold_is_taken_evenly_from_all_treasuries() {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 8 || y == 4 {
                (ROCK, NEUTRAL)
            } else if x == 2 && y == 2 {
                (TREASURY, PLAYER)
            } else if x == 6 && y == 2 {
                (TREASURY2, PLAYER)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let (kwd, mut world) = build_world(
            9,
            5,
            layout,
            vec![treasury_def(TREASURY, 1), treasury_def(TREASURY2, 7)],
            vec![player(PLAYER, 0)],
            &[(MiscType::MaxGoldPerTreasuryTile, 100.0)],
        );
        let first = world.tile(2, 2).unwrap().room_id.expect("first treasury");
        let second = world.tile(6, 2).unwrap().room_id.expect("second treasury");

        assert_eq!(world.add_gold(&kwd, PLAYER, None, 150), 0);
        assert_eq!(world.treasury(first).unwrap().used_capacity(), 100);
        assert_eq!(world.treasury(second).unwrap().used_capacity(), 50);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 150);

        // 120 = 60 из первой + 50 из второй + 10 ещё из первой.
        assert_eq!(world.substract_gold(120, PLAYER), 0);
        assert_eq!(world.treasury(first).unwrap().used_capacity(), 30);
        assert_eq!(world.treasury(second).unwrap().used_capacity(), 0);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 30);

        // Недостача возвращается, а взятое списывается у игрока.
        assert_eq!(world.substract_gold(100, PLAYER), 70);
        assert_eq!(world.treasury(first).unwrap().used_capacity(), 0);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 0);
    }

    /// E4: продажа Сокровищницы снимает вместимость и золото хранителя,
    /// убирает хранилище из реестра и рассыпает хранимое золото кучами на
    /// тайлах комнаты (`GameWorldController.removeRoomInstance` +
    /// `RoomGoldControl.destroy`).
    #[test]
    fn selling_treasury_removes_capacity_and_scatters_stored_gold() {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 6 || y == 4 {
                (ROCK, NEUTRAL)
            } else if (x == 2 || x == 3) && y == 2 {
                (TREASURY, PLAYER)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let (kwd, mut world) = build_world(
            7,
            5,
            layout,
            vec![treasury_def(TREASURY, 1)],
            vec![player(PLAYER, 0)],
            &[
                (MiscType::MaxGoldPerTreasuryTile, GOLD_PER_TILE as f32),
                (MiscType::RoomSellValuePercentageOfCost, 50.0),
            ],
        );
        let room = world.tile(2, 2).unwrap().room_id.expect("treasury");
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 1500), 0);
        assert_eq!(world.gold_max(PLAYER), 2 * GOLD_PER_TILE);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 1500);

        // Продажа обоих тайлов: 2 × 100 золота × 50 % = 100.
        let tiles = room_tiles(&world, room);
        world.take_game_events();
        let sold = world.sell_tiles(&kwd, &tiles, PLAYER);
        assert_eq!(sold, vec![(2, 2), (3, 2)]);

        // U34: `sellTile` публикует `ROOM_SOLD` на каждый тайл.
        let events = world.take_game_events();
        assert_eq!(events.len(), 2);
        assert!(events
            .iter()
            .all(|event| event.event_type == GameEventType::RoomSold));
        assert!(events
            .iter()
            .all(|event| event.entity == Some(GameEventEntity::Room(room))));
        assert!(events.iter().all(|event| event.subject_id == 1));
        let mut sold_tiles: Vec<_> = events.iter().filter_map(|event| event.tile).collect();
        sold_tiles.sort_unstable();
        assert_eq!(sold_tiles, vec![(2, 2), (3, 2)]);

        assert!(world.rooms[room as usize].destroyed);
        assert!(world.treasury(room).is_none());
        assert!(world.treasuries().next().is_none());
        assert_eq!(world.gold_max(PLAYER), 0);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 0);
        // Рассыпанное золото комнаты + выручка, которой некуда поместиться.
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 1500 + 100);
        assert_eq!(world.tile(2, 2).unwrap().room_id, None);
        assert_eq!(world.tile(3, 2).unwrap().room_id, None);
        // Java sellTile calls setTerrainId alone, even for synthetic rock.
        assert_eq!(world.tile(2, 2).unwrap().terrain_id, ROCK);
        assert_eq!(world.tile(3, 2).unwrap().owner_id, PLAYER);
        // Повторная продажа уже разрушенной комнаты невозможна.
        assert_eq!(world.sell_tiles(&kwd, &tiles, PLAYER), Vec::new());
    }

    #[test]
    fn room_sale_overflow_is_one_distinct_pile_per_tile_above_nominal_size() {
        let layout = |x, y| match (x, y) {
            (2 | 3 | 5, 2) => (TREASURY, PLAYER),
            _ => (FLOOR, PLAYER),
        };
        let mut def = treasury_def(TREASURY, 1);
        def.cost = 1_000;
        let (kwd, mut world) = build_world(7, 5, layout, vec![def], vec![player(PLAYER, 0)], &[
            (MiscType::MaxGoldPerTreasuryTile, 100.0),
            (MiscType::MaxGoldPileOutsideTreasury, 100.0),
            (MiscType::RoomSellValuePercentageOfCost, 50.0),
        ]);
        // There's room for the first 50 of the 500 gold returned for the
        // first tile. The pre-existing loose pile is not part of the sale.
        assert_eq!(world.add_gold(&kwd, PLAYER, Some((5, 2)), 50), 0);
        let old = spawn_gold(&mut world, 2, 2, 60);
        assert_eq!(world.sell_tiles(&kwd, &[(2, 2), (3, 2)], PLAYER), [(2, 2), (3, 2)]);

        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 100);
        assert_eq!(world.object(old).unwrap().loose_gold, Some(60));
        let refunded: Vec<_> = world.objects().filter_map(|(id, object)| {
            if id == old { return None; }
            Some((crate::movement::position_tile([object.position[0], object.position[2]])?,
                object.loose_gold?, object.loose_gold_max, object.owner_id))
        }).collect();
        assert_eq!(refunded, [
            ((2, 2), 450, Some(100), NEUTRAL),
            ((3, 2), 500, Some(100), NEUTRAL),
        ]);
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(world.keeper(PLAYER).unwrap().gold() + loose, 50 + 60 + 1_000);
    }

    /// M7: выручка — `(int)(cost * (pct / 100))` в плавающей арифметике:
    /// cost 3 при 33.4% даёт 1 за тайл (целочисленная формула дала бы 0).
    #[test]
    fn sell_revenue_uses_float_percentage() {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 6 || y == 4 {
                (ROCK, NEUTRAL)
            } else if (x == 2 || x == 3) && y == 2 {
                (TREASURY, PLAYER)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let mut def = treasury_def(TREASURY, 1);
        def.cost = 3;
        let (kwd, mut world) = build_world(
            7,
            5,
            layout,
            vec![def],
            vec![player(PLAYER, 0)],
            &[
                (MiscType::MaxGoldPerTreasuryTile, GOLD_PER_TILE as f32),
                (MiscType::RoomSellValuePercentageOfCost, 33.4),
            ],
        );
        let room = world.tile(2, 2).unwrap().room_id.expect("treasury");
        let tiles = room_tiles(&world, room);

        world.sell_tiles(&kwd, &tiles, PLAYER);
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 2);
    }

    #[test]
    fn room_and_trap_refunds_use_java_float_at_an_integer_boundary() {
        let layout = |x: u16, y: u16| if (x, y) == (2, 2) {
            (TREASURY, PLAYER)
        } else {
            (FLOOR, PLAYER)
        };
        let mut def = treasury_def(TREASURY, 1);
        def.cost = 100;
        let (kwd, mut world) = build_world(
            5, 5, layout, vec![def], vec![player(PLAYER, 0)],
            &[
                (MiscType::RoomSellValuePercentageOfCost, 29.0),
                (MiscType::MaxGoldPileOutsideTreasury, 500.0),
            ],
        );
        assert_eq!(world.sell_tiles(&kwd, &[(2, 2)], PLAYER), vec![(2, 2)]);
        assert_eq!(world.objects().filter_map(|(_, object)| object.loose_gold).sum::<i32>(), 29);
        assert_eq!(World::trap_sell_value(100, 29.0), 29);
    }

    /// OD-1 A: продажа одного тайла Сокровищницы 3×3 оставляет 8 тайлов
    /// комнатой: старый инстанс разрушен, уцелевшие тайлы `updateRooms`
    /// пересобирает в новый инстанс, вместимость уменьшается на долю тайла,
    /// хранимое золото сохраняется кучами, выручка продаёт только один тайл
    /// (`sellTile` + `removeSoldRoomInstances` + `restoreGoldCapacity`).
    #[test]
    fn selling_one_treasury_tile_keeps_the_rest_of_the_room() {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 6 || y == 5 {
                (ROCK, NEUTRAL)
            } else if (2..=4).contains(&x) && (2..=4).contains(&y) {
                (TREASURY, PLAYER)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let (kwd, mut world) = build_world(
            7,
            6,
            layout,
            vec![treasury_def(TREASURY, 1)],
            vec![player(PLAYER, 0)],
            &[
                (MiscType::MaxGoldPerTreasuryTile, GOLD_PER_TILE as f32),
                (MiscType::RoomSellValuePercentageOfCost, 50.0),
                (MiscType::MaxGoldPileOutsideTreasury, 500.0),
            ],
        );
        let old_room = world.tile(2, 2).unwrap().room_id.expect("treasury");
        // 2000 золота хранится в казне (вместимость 9 × 1000).
        assert_eq!(world.add_gold(&kwd, PLAYER, None, 2000), 0);
        assert_eq!(world.gold_max(PLAYER), 9 * GOLD_PER_TILE);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 2000);
        world.take_game_events();

        // Один тайл × 100 золота × 50 % = 50.
        let sold = world.sell_tiles(&kwd, &[(2, 2)], PLAYER);
        assert_eq!(sold, vec![(2, 2)]);

        // `sellTile`: ROOM_SOLD только на проданный тайл.
        let events = world.take_game_events();
        assert_eq!(
            events
                .iter()
                .filter(|event| event.event_type == GameEventType::RoomSold)
                .count(),
            1
        );

        // Старый инстанс разрушен; уцелевшие 8 тайлов — новый инстанс.
        assert!(world.rooms[old_room as usize].destroyed);
        let new_room = world.tile(3, 3).unwrap().room_id.expect("surviving instance");
        assert_ne!(new_room, old_room);
        assert_eq!(world.rooms[new_room as usize].coordinates.len(), 8);
        // The destroyed terrain replaces only the type, not its owner.
        let sold_tile = world.tile(2, 2).unwrap();
        assert_eq!(sold_tile.terrain_id, ROCK);
        assert_eq!(sold_tile.owner_id, PLAYER);
        assert_eq!(sold_tile.room_id, None);
        // Уцелевшие тайлы ссылаются на новый инстанс.
        assert_eq!(world.tile(4, 4).unwrap().room_id, Some(new_room));

        // Вместимость: 8 тайлов × 1000. Хранимое золото рассыпано кучами,
        // выручка 50 ушла в новый инстанс.
        assert_eq!(world.gold_max(PLAYER), 8 * GOLD_PER_TILE);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 50);
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 2000);
        assert_eq!(world.treasury(new_room).unwrap().used_capacity(), 50);
    }

    /// E22: `ruinHeartRoom` помечает комнату Сердца разрушенной, снимает её
    /// золото/вместимость с хранителя и убирает хранилище из реестра.
    #[test]
    fn ruined_heart_room_is_destroyed_and_loses_its_gold() {
        let (kwd, mut world) = heart_world(2500);
        let heart = heart_room(&world);
        assert_eq!(world.gold_max(PLAYER), 16 * GOLD_PER_TILE);
        assert_eq!(world.treasury(heart).unwrap().used_capacity(), 2500);

        assert!(world.ruin_heart_room(&kwd, PLAYER));

        assert!(world.rooms[heart as usize].destroyed);
        assert!(world.treasury(heart).is_none());
        assert_eq!(world.gold_max(PLAYER), 0);
        assert_eq!(world.keeper(PLAYER).unwrap().gold(), 0);
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 2500);
    }

    /// E7: при захвате кровать логова переходит новому владельцу
    /// (`RoomLairControl.captured`).
    #[test]
    fn captured_lair_bed_changes_owner() {
        const LAIR_RECT: (u16, u16, u16, u16) = (5, 1, 2, 2);

        let creature = Creature {
            creature_id: 1,
            lair_object_id: BED,
            attributes: CreatureAttributes {
                width: 0.75,
                hp: 100,
                speed: 2.0,
                time_awake: 600,
                time_sleep: 3,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        };
        let lair = Room {
            room_id: 2,
            name: "Lair".into(),
            terrain_id: LAIR_TERRAIN,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
            ..Room::default()
        };
        let layout = |x: u16, y: u16| {
            let (x0, y0, w, h) = LAIR_RECT;
            if x == 0 || y == 0 || x == 8 || y == 5 {
                (ROCK, NEUTRAL)
            } else if (x0..x0 + w).contains(&x) && (y0..y0 + h).contains(&y) {
                (LAIR_TERRAIN, PLAYER)
            } else {
                (FLOOR, PLAYER)
            }
        };

        let kwd = {
            let (mut kwd, _) = build_world(
                9,
                6,
                layout,
                vec![lair],
                vec![player(PLAYER, 0)],
                &[],
            );
            kwd.creatures = Some([(1, creature)].into());
            kwd.objects = Some(
                [(
                    BED,
                    GameObject {
                        object_id: BED,
                        width: 0.0,
                        flags: 0,
                        ..GameObject::default()
                    },
                )]
                .into(),
            );
            kwd.things = Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: PLAYER,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 2,
                    pos_y: 3,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]);
            kwd
        };
        // Перестраиваем мир уже с существом и кроватью в каталоге.
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let lair_room = world.tile(5, 1).unwrap().room_id.expect("lair");
        let mut simulation = LevelSimulation::new(&world, 21);
        simulation.advance_to(
            &mut world,
            &kwd,
            Duration::from_nanos(300 * 1_000_000_000 / 30),
            |_, _| {},
        );

        let beds: Vec<WorldObjectId> = world
            .objects()
            .filter(|(_, object)| object.object_id == BED)
            .map(|(id, _)| id)
            .collect();
        assert_eq!(beds.len(), 1, "существо должно поставить одну кровать");
        let bed = beds[0];
        assert_eq!(world.object(bed).unwrap().owner_id, PLAYER);

        world.transfer_room(&kwd, lair_room, OTHER);

        assert_eq!(world.object(bed).unwrap().owner_id, OTHER);
    }

    /// E8: Сокровищницы обходятся по возрастанию номера комнаты (`BTreeMap`),
    /// как `HashMap` последовательно созданных сущностей в Java.
    #[test]
    fn treasuries_are_visited_in_ascending_room_index_order() {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 8 || y == 4 {
                (ROCK, NEUTRAL)
            } else if x == 2 && y == 2 {
                (TREASURY, PLAYER)
            } else if x == 6 && y == 2 {
                (TREASURY2, PLAYER)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let (_kwd, world) = build_world(
            9,
            5,
            layout,
            vec![treasury_def(TREASURY, 1), treasury_def(TREASURY2, 7)],
            vec![player(PLAYER, 0)],
            &[(MiscType::MaxGoldPerTreasuryTile, 100.0)],
        );
        let first = world.tile(2, 2).unwrap().room_id.expect("first treasury");
        let second = world.tile(6, 2).unwrap().room_id.expect("second treasury");
        assert!(first < second);
        assert_eq!(
            world
                .treasuries()
                .map(|(index, _)| index)
                .collect::<Vec<_>>(),
            vec![first, second]
        );
    }

    /// Продажа логова удаляет кровать вместе с комнатой (`detachLairs` +
    /// `removeLair` при продаже всей комнаты): спящее существо теряет
    /// кровать (`has_lair` ложно) и просыпается в `sleeping_update`.
    #[test]
    fn selling_lair_removes_bed_and_wakes_sleeping_creature() {
        const LAIR_RECT: (u16, u16, u16, u16) = (5, 1, 2, 2);

        let creature = Creature {
            creature_id: 1,
            lair_object_id: BED,
            attributes: CreatureAttributes {
                width: 0.75,
                hp: 100,
                speed: 2.0,
                time_awake: 600,
                time_sleep: 3,
                ..CreatureAttributes::default()
            },
            ..Creature::default()
        };
        let lair = Room {
            room_id: 2,
            name: "Lair".into(),
            terrain_id: LAIR_TERRAIN,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
            ..Room::default()
        };
        let layout = |x: u16, y: u16| {
            let (x0, y0, w, h) = LAIR_RECT;
            if x == 0 || y == 0 || x == 8 || y == 5 {
                (ROCK, NEUTRAL)
            } else if (x0..x0 + w).contains(&x) && (y0..y0 + h).contains(&y) {
                (LAIR_TERRAIN, PLAYER)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let kwd = {
            let (mut kwd, _) = build_world(
                9,
                6,
                layout,
                vec![lair],
                vec![player(PLAYER, 0)],
                &[],
            );
            kwd.creatures = Some([(1, creature)].into());
            kwd.objects = Some(
                [(
                    BED,
                    GameObject {
                        object_id: BED,
                        width: 0.0,
                        flags: 0,
                        ..GameObject::default()
                    },
                )]
                .into(),
            );
            kwd.things = Some(vec![Thing::KeeperCreature(KeeperCreature {
                player_id: PLAYER,
                base: CreatureThing {
                    creature_id: 1,
                    pos_x: 2,
                    pos_y: 3,
                    level: 1,
                    initial_health: 100,
                    flags: thing_creature_flag::WILL_FIGHT,
                    ..CreatureThing::default()
                },
                ..KeeperCreature::default()
            })]);
            kwd
        };
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let lair_room = world.tile(5, 1).unwrap().room_id.expect("lair");
        let mut simulation = LevelSimulation::new(&world, 21);
        simulation.advance_to(
            &mut world,
            &kwd,
            Duration::from_nanos(300 * 1_000_000_000 / 30),
            |_, _| {},
        );
        let beds: Vec<WorldObjectId> = world
            .objects()
            .filter(|(_, object)| object.object_id == BED)
            .map(|(id, _)| id)
            .collect();
        assert_eq!(beds.len(), 1, "существо должно поставить одну кровать");
        let bed = beds[0];

        let id = WorldCreatureId(0);
        let def = kwd
            .creatures
            .as_ref()
            .and_then(|defs| defs.get(&1))
            .cloned()
            .expect("creature definition");
        let mut rng = crate::navigation::JavaRandom::new(0);
        world.sleep(&kwd, id, &def, 10.0, &mut rng);
        assert_eq!(world.creatures[id.0].ai_state, Some(AiState::Sleeping));
        assert!(world.has_lair(id));

        assert!(world
            .sell_tiles(
                &kwd,
                &room_tiles(&world, lair_room),
                PLAYER
            )
            .len()
            == 4);

        assert!(world.object(bed).is_none(), "кровать логова удалена с комнатой");
        assert!(world.lair(lair_room).is_none(), "реестр логова снят");
        assert!(!world.has_lair(id), "без кровати логова больше нет");
        assert_eq!(world.creatures[id.0].sleep.as_ref().expect("sleep").lair, None);
        assert_eq!(world.creatures[id.0].lair_work, None);

        // Спящий без кровати просыпается обычным путём (`sleeping_update`
        // переводит его в IDLE; дальше `idle_enter` может сразу дать работу).
        world.sleeping_update(&kwd, id, &def, 11.0, &mut rng);
        assert_ne!(world.creatures[id.0].ai_state, Some(AiState::Sleeping));
    }

    /// OD-1 B: продажа ловушки — `TrapSellRules.getSellValue`:
    /// `(int) (200 * (50 / 100))` = 100. Ловушка снимается без эффекта
    /// смерти, мана и угроза уходят вместе с ней, тайл освобождается.
    #[test]
    fn selling_a_trap_returns_its_percentage_and_frees_the_tile() {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 5 || y == 4 {
                (ROCK, NEUTRAL)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let kwd = {
            let (mut kwd, _) = build_world(
                6,
                5,
                layout,
                vec![],
                vec![player(PLAYER, 0)],
                &[(MiscType::TrapSellValuePercentageOfCost, 50.0)],
            );
            kwd.traps = Some(BTreeMap::from([(
                1,
                Trap {
                    gold_cost: 200,
                    mana_usage: 5,
                    ..Trap::default()
                },
            )]));
            kwd.things = Some(vec![Thing::Trap(TrapThing {
                pos_x: 2,
                pos_y: 2,
                trap_id: 1,
                player_id: PLAYER,
                // Построенная ловушка: Mana есть, чертеж — нет.
                number_of_shots: 1,
                ..TrapThing::default()
            })]);
            kwd
        };
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        assert_eq!(world.traps().len(), 1);
        assert!(world.traps()[0].mana_generation < 0, "построенная ловушка платит ману");
        world.take_game_events();

        assert!(world.sell_trap(&kwd, (2, 2), PLAYER));
        // Чужую ловушку не продаём.
        assert!(!world.sell_trap(&kwd, (2, 2), OTHER));

        let trap = &world.traps()[0];
        assert!(trap.removed);
        assert_eq!(trap.mana_generation, 0);
        assert_eq!(trap.threat, 0);
        // Тайл свободен для новой ловушки: снятая ловушка не занимает его.
        assert_eq!(
            world.validate_trap_placement(&kwd, (2, 2), PLAYER, 1, true, 200),
            super::super::map_info::TrapPlacementFailure::None,
        );
        // Нет Сокровищницы — вся выручка кучей на тайле продажи.
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 100);
    }

    /// OD-1 B: продажа ловушки-чертежа — `TrapSellRules`: чертёж возвращает
    /// столько же, сколько построенная ловушка.
    #[test]
    fn selling_a_blueprint_trap_returns_the_same_as_armed() {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 5 || y == 4 {
                (ROCK, NEUTRAL)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let kwd = {
            let (mut kwd, _) = build_world(
                6,
                5,
                layout,
                vec![],
                vec![player(PLAYER, 0)],
                &[(MiscType::TrapSellValuePercentageOfCost, 50.0)],
            );
            kwd.traps = Some(BTreeMap::from([(
                1,
                Trap {
                    gold_cost: 200,
                    ..Trap::default()
                },
            )]));
            kwd.things = Some(vec![Thing::Trap(TrapThing {
                pos_x: 3,
                pos_y: 2,
                trap_id: 1,
                player_id: PLAYER,
                // number_of_shots == 0 — чертёж.
                number_of_shots: 0,
                ..TrapThing::default()
            })]);
            kwd
        };
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        assert!(world.traps()[0].blueprint);

        assert!(world.sell_trap(&kwd, (3, 2), PLAYER));
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 100);
    }

    /// OD-1 B: продажа двери — `DoorsController.sellDoor`:
    /// `300 * (int) ROOM_SELL_VALUE_PERCENTAGE_OF_COST / 100` = 150
    /// в целочисленной арифметике (не доля плавающая); дверь снята.
    #[test]
    fn selling_a_door_returns_the_room_percentage_share() {
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 5 || y == 4 {
                (ROCK, NEUTRAL)
            } else {
                (FLOOR, PLAYER)
            }
        };
        let kwd = {
            let (mut kwd, _) = build_world(
                6,
                5,
                layout,
                vec![],
                vec![player(PLAYER, 0)],
                &[(MiscType::RoomSellValuePercentageOfCost, 50.0)],
            );
            kwd.doors = Some(BTreeMap::from([(
                1,
                Door {
                    door_id: 1,
                    gold_cost: 300,
                    // Баррикаде стены не нужны.
                    flags: door_flag::IS_BARRICADE,
                    ..Door::default()
                },
            )]));
            kwd
        };
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = world
            .add_door_blueprint(&kwd, (2, 2), 1, PLAYER)
            .expect("barricade blueprint");
        assert!(world.build_door(id));
        world.take_game_events();

        assert!(world.sell_door(&kwd, (2, 2), PLAYER));
        // Чужую дверь не продаём.
        assert!(!world.sell_door(&kwd, (2, 2), OTHER));

        assert!(world.door(id).is_none(), "дверь снята");
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 150);
    }

}
