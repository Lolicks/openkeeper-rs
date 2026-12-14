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

use super::pay::misc_value;
use super::{GameEvent, GameEventType, World};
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
    fn is_treasury(&self, kwd: &KwdFile, room_index: u32) -> bool {
        let room = &self.rooms[room_index as usize];
        kwd.rooms_by_terrain_id.as_ref().and_then(|rooms| rooms.get(&room.terrain_id)).is_some_and(|def| {
            def.tile_construction == TileConstruction::Normal && def.name.eq_ignore_ascii_case("Treasury")
        })
    }

    /// `FiveByFiveRotatedController` (в `RoomControllerFactory` — единственная
    /// комната с такой раскладкой) — Сердце Подземелья.
    fn is_dungeon_heart(&self, kwd: &KwdFile, room_index: u32) -> bool {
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
    /// (`TreasuryController.construct` для одного инстанса).
    pub(super) fn register_treasury_room(&mut self, kwd: &KwdFile, room_index: u32) {
        if self.treasuries.rooms.contains_key(&room_index) {
            return;
        }
        let gold_per_tile = misc_value(kwd, MiscType::MaxGoldPerTreasuryTile) as i32;
        let Some(room) = self.rooms.get(room_index as usize).cloned() else {
            return;
        };
        let treasury = Treasury::new(room.coordinates.len(), gold_per_tile);
        if let Some(gold) = self.treasuries.gold.get_mut(&room.owner_id) {
            gold.set_gold_max(gold.gold_max() + treasury.max_capacity());
        }
        self.treasuries.rooms.insert(room_index, treasury);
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

    /// Порт продажи комнаты: `GameWorldController.sellRoomTiles` и
    /// `sellTile` (Java GameWorldController.java:625-638, 689-711).
    ///
    /// Возвращает выручку `room.getCost() * ROOM_SELL_VALUE_PERCENTAGE_OF_COST
    /// / 100` за каждый проданный тайл. Цена комнаты берётся из каталога
    /// (`Room.cost`); если определения нет, выручка равна нулю, как при
    /// `cost == 0`. Сама выручка сразу распределяется по Сокровищницам игрока,
    /// остаток падает кучей на проданном тайле (`returnSaleRevenue`,
    /// Java GameWorldController.java:755-766).
    pub fn sell_room(&mut self, kwd: &KwdFile, room_index: u32, player_id: u8) -> Option<i32> {
        let room = self.rooms.get(room_index as usize)?.clone();
        if room.destroyed || room.owner_id != player_id {
            return None;
        }
        let &(x, y) = room.coordinates.first()?;
        if !self.is_sellable(kwd, x, y, player_id) {
            return None;
        }
        // Java `kwdFile.getRoomByTerrain(tile.getTerrainId())`.
        let cost = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .or_else(|| {
                kwd
                    .rooms
                    .as_ref()
                    .and_then(|rooms| rooms.get(&room.room_id))
            })
            .map_or(0, |definition| i32::from(definition.cost));
        // `sellTile`: `(int) (cost * (percentage / 100))` — цена процента
        // плавающая, произведение округляется к нулю при приведении.
        let percentage = misc_value(kwd, MiscType::RoomSellValuePercentageOfCost);
        let revenue_per_tile = (f64::from(cost) * (percentage / 100.0)) as i32;
        let placeable_on_land = kwd
            .rooms_by_terrain_id
            .as_ref()
            .and_then(|rooms| rooms.get(&room.terrain_id))
            .is_some_and(|def| def.flags & room_flag::PLACEABLE_ON_LAND != 0);

        // `sellTile`: местность проданного тайла превращается в destroyed-тип
        // (комнаты на суше), мостовые тайлы возвращаются жидкости под ними.
        for &(x, y) in &room.coordinates {
            // `GameWorldController.sellTile`: `ROOM_SOLD` на каждый тайл.
            self.emit_game_event(GameEvent::new(GameEventType::RoomSold).about_room(
                room_index,
                room.room_id,
                Some((x, y)),
            ));
            // `entityData.removeComponent(tile.getEntityId(), WoodenBridgeDecay.class)`.
            self.remove_wooden_bridge_decay(x, y);
            if placeable_on_land {
                let destroyed = self
                    .tile(x, y)
                    .and_then(|tile| self.terrain(kwd, tile))
                    .map(|terrain| terrain.destroyed_type_terrain_id);
                if let Some(destroyed) = destroyed.filter(|&id| {
                    kwd.terrain_tiles
                        .as_ref()
                        .is_some_and(|terrains| terrains.contains_key(&id))
                }) {
                    self.change_terrain(kwd, x, y, destroyed);
                }
            } else {
                self.remove_bridge(kwd, (x, y));
            }
            self.mark_dirty(kwd, x, y);
        }

        // `CasinoController.remove`: переключатель и колёса рулетки.
        self.remove_casino_objects(room_index);
        // `RoomPrisonerControl.destroy`: пленники тюрьмы на свободе.
        self.remove_prison(room_index);
        // `RoomTortureeControl.destroy`: жертвы Пыточной на свободе.
        self.remove_torture_chamber(room_index);
        // `AbstractRoomController.remove`/`removeObjects` и кровати логова:
        // как `removeSoldRoomInstances` в Java, кровати сначала отделяются
        // (`detachLairs`), а `reattach_lairs` после перезагрузки комнат
        // возвращает их в уцелевшее логово или удаляет. Комната продаётся
        // целиком, но её логово могло занимать часть уцелевшей комнаты
        // Логова: кровати тогда перевешиваются на свободные тайлы.
        self.remove_room_furniture_objects_with(room_index, kwd, true);
        // `removeSoldRoomInstances` → `removeRoomInstance` и
        // `RoomGoldControl.destroy` (золото комнаты).
        self.detach_gold_room(kwd, room_index, true);
        // `RoomFoodControl.destroy`: куры инкубатора выпускаются перед
        // снятием записи; `RoomCrateControl.destroy`: ящики мастерской
        // остаются в мире, запись хранилища снимается.
        self.free_hatchery_chickens(kwd, room_index);
        // Комната больше не существует в реестрах комнат.
        self.lairs.remove(&room_index);
        self.destroy_library_storage(room_index);
        self.hatcheries.remove(&room_index);
        self.workshops.remove(&room_index);
        // Доступность для исследований снимается только если комнат этого
        // типа у хранителя не осталось (`PlayerRoomControl.onSold`).
        if !self
            .rooms
            .iter()
            .any(|other| other.room_id == room.room_id && other.owner_id == player_id && !other.destroyed)
        {
            self.research
                .set_room_owned(player_id, room.room_id, false);
        }

        // `returnSaleRevenue`: на каждый проданный тайл — в Сокровищницы,
        // остаток — новыми кучами по `MAX_GOLD_PILE_OUTSIDE_TREASURY` на этом же тайле.
        let max_pile = misc_value(kwd, MiscType::MaxGoldPileOutsideTreasury) as i32;
        let mut revenue = 0;
        for &(x, y) in &room.coordinates {
            let left = self.add_gold(kwd, player_id, None, revenue_per_tile);
            if left > 0 {
                self.add_loose_gold_pile_new((x, y), left, max_pile);
            }
            revenue += revenue_per_tile;
        }
        Some(revenue)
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
    use ok_assets::kwd::creatures::{Creature, CreatureAttributes};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::things::{thing_creature_flag, CreatureThing, KeeperCreature, Thing};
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

    /// E2: свободная куча золота на тайле Сердца поглощается хранилищем.
    #[test]
    fn loose_gold_on_dungeon_heart_is_absorbed() {
        let (kwd, mut world) = heart_world(0);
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

        // 2 тайла × 100 золота × 50 % = 100.
        world.take_game_events();
        assert_eq!(world.sell_room(&kwd, room, PLAYER), Some(100));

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
        // `sellTile`: местность стала destroyed-типом, владелец нейтрал.
        assert_eq!(world.tile(2, 2).unwrap().terrain_id, ROCK);
        assert_eq!(world.tile(3, 2).unwrap().owner_id, NEUTRAL);
        // Повторная продажа уже разрушенной комнаты невозможна.
        assert_eq!(world.sell_room(&kwd, room, PLAYER), None);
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

        assert_eq!(world.sell_room(&kwd, room, PLAYER), Some(2));
        let loose: i32 = world.objects().filter_map(|(_, object)| object.loose_gold).sum();
        assert_eq!(loose, 2);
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

        assert!(world.sell_room(&kwd, lair_room, PLAYER).is_some());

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

    /// Кровать проданной комнаты перевешивается в уцелевшую часть того же
    /// логова (`detachLairs` + `reattachLairs`): у существ ссылка на кровать
    /// сохраняется.
    #[test]
    fn selling_part_of_lair_reattaches_bed_to_surviving_room() {
        const LAIR_TERRAIN_2: u8 = LAIR_TERRAIN + 1;
        const SOLD_TILE: (u16, u16) = (2, 2);
        const SURVIVING_TILE: (u16, u16) = (3, 2);
        // Левая колонка Логова продаётся, правая остаётся: два инстанса
        // одного типа комнаты рядом.
        let layout = |x: u16, y: u16| {
            if x == 0 || y == 0 || x == 6 || y == 5 {
                (ROCK, NEUTRAL)
            } else if (2..=3).contains(&x) && (1..=3).contains(&y) {
                if x == 2 {
                    (LAIR_TERRAIN, PLAYER)
                } else {
                    (LAIR_TERRAIN_2, PLAYER)
                }
            } else {
                (FLOOR, PLAYER)
            }
        };
        let lair = Room {
            room_id: 2,
            name: "Lair".into(),
            terrain_id: LAIR_TERRAIN,
            tile_construction: TileConstruction::Normal,
            flags: room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
            ..Room::default()
        };
        let mut kwd = {
            let (kwd, _) =
                build_world(7, 6, layout, vec![lair], vec![player(PLAYER, 0)], &[]);
            kwd
        };
        // Второй террейн Логова (правая комната): тот же room id.
        if let Some(terrains) = kwd.terrain_tiles.as_mut() {
            let mut terrain = terrains.get(&LAIR_TERRAIN).cloned().expect("lair terrain");
            terrain.terrain_id = LAIR_TERRAIN_2;
            terrains.insert(LAIR_TERRAIN_2, terrain);
        }
        kwd.rooms_by_terrain_id
            .as_mut()
            .expect("rooms by terrain")
            .insert(LAIR_TERRAIN_2, kwd.rooms.as_ref().expect("rooms")[&2].clone());
        kwd.creatures = Some(
            [(
                1,
                ok_assets::kwd::creatures::Creature {
                    creature_id: 1,
                    lair_object_id: BED,
                    ..Default::default()
                },
            )]
            .into(),
        );
        kwd.objects = Some(
            [(
                BED,
                GameObject {
                    object_id: BED,
                    ..GameObject::default()
                },
            )]
            .into(),
        );
        kwd.things = Some(vec![ok_assets::kwd::things::Thing::KeeperCreature(
            ok_assets::kwd::things::KeeperCreature {
                player_id: PLAYER,
                base: ok_assets::kwd::things::CreatureThing {
                    creature_id: 1,
                    pos_x: 2,
                    pos_y: 2,
                    level: 1,
                    initial_health: 100,
                    ..ok_assets::kwd::things::CreatureThing::default()
                },
                ..ok_assets::kwd::things::KeeperCreature::default()
            },
        )]);
        let mut world = World::new(&kwd, &[PLAYER]).expect("world");
        let id = WorldCreatureId(0);
        let sold = world.tile(SOLD_TILE.0, SOLD_TILE.1).unwrap().room_id.expect("left lair");
        let surviving = world
            .tile(SURVIVING_TILE.0, SURVIVING_TILE.1)
            .unwrap()
            .room_id
            .expect("right lair");
        assert_ne!(sold, surviving);
        // Кровать стоит в продаваемой комнате.
        let def = kwd.creatures.as_ref().and_then(|defs| defs.get(&1)).cloned().expect("def");
        let mut rng = crate::navigation::JavaRandom::new(0);
        let bed = world
            .add_bed(&kwd, id, &def, sold, SOLD_TILE, &mut rng)
            .expect("bed");
        world.creatures[id.0].sleep.as_mut().expect("sleep").lair = Some(bed);

        assert!(world.sell_room(&kwd, sold, PLAYER).is_some());

        assert!(world.object(bed).is_some(), "кровать перевешена, не удалена");
        assert_eq!(world.creatures[id.0].sleep.expect("sleep").lair, Some(bed));
        let surviving_beds: Vec<(u16, u16)> = world
            .lair(surviving)
            .map(|lair| lair.beds().map(|(tile, _)| tile).collect())
            .unwrap_or_default();
        assert_eq!(surviving_beds, vec![SOLD_TILE]);
    }
}
