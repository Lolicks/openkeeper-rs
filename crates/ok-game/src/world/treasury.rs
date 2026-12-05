//! Золото в Сокровищнице: `TreasuryController`, `RoomGoldControl` и учёт
//! золота хранителя из `GameWorldController` (`addGold`, `substractGold`
//! с тайлом, `initPlayerMoney`) (OpenKeeper, GPL-3.0-or-later).
//!
//! Куча золота хранится как сумма на тайле, без объекта мира: её вид
//! (`addRoomGold`, `StoredGoldVisuals`) на логику не влияет.
//!
//! Не перенесены: золото в Сердце подземелья и Казино (у них тоже есть
//! хранилище `GOLD`), поэтому стартовое золото хранителя (`initPlayerMoney`
//! кладёт его в Сердце) не начисляется; рассыпание куч при продаже или
//! перестройке комнаты (`destroy`), захват комнаты (`captured`,
//! `PlayerGoldControl.onCaptured`), вычитание золота без тайла (`substractGold`
//! поровну из всех сокровищниц) и доставка золота рабочими.

use std::collections::BTreeMap;

use ok_assets::kwd::catalog::TileConstruction;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;

use super::pay::misc_value;
use super::World;
use crate::keeper::Keeper;
use crate::navigation::{room_accessible, Point};
use crate::player_gold::PlayerGoldControl;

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

/// Сокровищницы по номеру комнаты и `PlayerGoldControl` игроков.
#[derive(Default)]
pub(super) struct Treasuries {
    rooms: BTreeMap<u32, Treasury>,
    gold: BTreeMap<u8, PlayerGoldControl>,
}

impl Treasuries {
    /// `IRoomController.hasObjectControl(ObjectType.GOLD)`: у комнаты есть
    /// хранилище золота. В порте это только обычные Сокровищницы
    /// (`TreasuryController`); Сердце и Казино пока не заведены.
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

    /// `TreasuryController.construct` и `initPlayerMoney`: хранилища и
    /// вместимость золота игроков в порядке комнат.
    pub(super) fn init_treasuries(&mut self, kwd: &KwdFile) {
        let gold_per_tile = misc_value(kwd, MiscType::MaxGoldPerTreasuryTile) as i32;
        for &player in &self.players {
            self.treasuries.gold.insert(player, PlayerGoldControl::new());
        }
        for index in 0..self.rooms.len() as u32 {
            if !self.is_treasury(kwd, index) {
                continue;
            }
            let room = &self.rooms[index as usize];
            let treasury = Treasury::new(room.coordinates.len(), gold_per_tile);
            if let Some(gold) = self.treasuries.gold.get_mut(&room.owner_id) {
                gold.set_gold_max(gold.gold_max() + treasury.max_capacity);
            }
            self.treasuries.rooms.insert(index, treasury);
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

    /// `playerControllers.get(playerId).getGoldControl()` вместе с хранителем.
    fn player_gold(&mut self, player_id: u8, change: impl FnOnce(&mut PlayerGoldControl, &mut Keeper)) {
        let Some(gold) = self.treasuries.gold.get_mut(&player_id) else { return };
        let Some(keeper) = self.research.keeper_mut(player_id) else { return };
        change(gold, keeper);
    }
}
