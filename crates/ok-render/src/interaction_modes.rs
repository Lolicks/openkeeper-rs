//! U16: модель режимов взаимодействия — порт `PlayerInteractionState`
//! (`view/PlayerInteractionState.java`), клиентская часть без jME/GUI.
//!
//! Java-состояние (`InteractionState`) состоит из типа (`NONE`, `ROOM`,
//! `SELL`, `SPELL`, `TRAP`, `DOOR`, `STUFF_IN_HAND`) и id предмета. Здесь тот
//! же тип — [`InteractionKind`] из [`crate::cursor`] (состав 1:1), плюс
//! переходы по командам выбора. Проверка клика/рамки повторяет
//! `RoomPlacementValidator`, `TrapPlacementValidator`,
//! `DoorPlacementValidator` и `InteractionSelectionHandler.getColorIndicator`
//! только чтением мира: ok-game не меняется.
//!
//! Цена и значок — данные для `CursorIcon.update`: значение `Price` и
//! [`CursorIconKind`] отдаются вместе с [`InteractionFeedback`], чтобы рендер
//! не повторял правила.
//!
//! В `scene.rs` это подключено: выбор режима идёт с кнопок HUD
//! (`select(type, id)`), `validate` проверяет клики постройки/двери/ловушки и
//! цвет рамки, а `App::cursor_icon_commands` рисует значок режима,
//! `I-No_Go` и цифры цены у руки (`CursorIcon.update`).

use ok_assets::kwd::catalog::room_flag;
use ok_assets::kwd::catalog2::door_flag;
use ok_assets::kwd::terrain::terrain_flag;
use ok_assets::kwd::variables::MiscType;
use ok_assets::kwd::KwdFile;
use ok_game::tile_selection::{PendingTaggedTiles, SelectionColor, SelectionDrag, TileRect, TileSelection};
use ok_game::world::{TileState, World};

pub use crate::cursor::{CursorIconKind, InteractionKind, Price, PriceKind};

/// `TrapPlacementValidator.WORKSHOP_ROOM_ID`.
///
/// В ok-game константа лежит в приватном `world::map_info`, поэтому здесь
/// повторена как часть публичного контракта этого модуля.
pub const WORKSHOP_ROOM_ID: u8 = 10;

/// Тайл/точка в координатах карты (как `Point`/`Vector2f` в Java).
pub type TilePoint = (i32, i32);

/// Что проверяет клик: одиночный тайл или протянутая рамка.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionTarget {
    /// Клик по тайлу: двери, ловушки, продажа, заклинание.
    Point(TilePoint),
    /// A drag with the real mouse-down and release tiles.
    Drag { start: TilePoint, end: TilePoint },
}

impl InteractionTarget {
    /// Pointed tile or actual mouse-down tile.
    pub const fn point(self) -> TilePoint {
        self.endpoints().0
    }

    pub const fn endpoints(self) -> (TilePoint, TilePoint) {
        match self {
            Self::Point(point) => (point, point),
            Self::Drag { start, end } => (start, end),
        }
    }

    /// Bounding rectangle for overlays, tag orders and room sales.
    pub fn rect(self) -> TileRect {
        let (start, end) = self.endpoints();
        TileRect::between(start, end)
    }

    pub const fn drag(start: TilePoint, end: TilePoint) -> Self {
        Self::Drag { start, end }
    }
}

/// Mouse-release actions, sharing the exact origin with the preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReleaseAction {
    Tag,
    Build { start: TilePoint, end: TilePoint, room_id: u8 },
    Sell { start: TilePoint, end: TilePoint },
    None,
}

pub(crate) fn release_drag_selection(
    drag: &mut SelectionDrag,
    world: &World,
    pending: &PendingTaggedTiles,
    end: TilePoint,
    player_id: u8,
) -> Option<TileSelection> {
    drag.release(
        end,
        player_id,
        |origin| to_world_point(origin).is_some_and(|(x, y)| world.is_selected(x, y, player_id)),
        |origin| pending.is_pending_tagged(origin, |point| world.is_visible_at(point)),
    )
}

pub(crate) fn room_drag_tags(world: &World, target: InteractionTarget) -> bool {
    to_world_point(target.point()).is_some_and(|(x, y)| world.is_highlightable(x, y))
}

/// Команда выбора режима/предмета.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InteractionAction {
    SelectRoom(u8),
    SelectDoor(u8),
    SelectTrap(u8),
    SelectSpell(u8),
    SelectSell,
    StuffInHand,
    /// ПКМ в Java сбрасывает состояние в `NONE`.
    Cancel,
}

/// Java `PlayerInteractionState.InteractionState`: тип + id предмета.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct InteractionState {
    mode: InteractionKind,
    item_id: i32,
}

impl InteractionState {
    pub const fn none() -> Self {
        Self {
            mode: InteractionKind::None,
            item_id: 0,
        }
    }

    pub const fn new(mode: InteractionKind, item_id: i32) -> Self {
        Self { mode, item_id }
    }

    pub const fn room(id: u8) -> Self {
        Self::new(InteractionKind::Room, id as i32)
    }

    pub const fn door(id: u8) -> Self {
        Self::new(InteractionKind::Door, id as i32)
    }

    pub const fn trap(id: u8) -> Self {
        Self::new(InteractionKind::Trap, id as i32)
    }

    pub const fn spell(id: u8) -> Self {
        Self::new(InteractionKind::Spell, id as i32)
    }

    pub const fn sell() -> Self {
        Self::new(InteractionKind::Sell, 0)
    }

    pub const fn stuff_in_hand() -> Self {
        Self::new(InteractionKind::StuffInHand, 0)
    }

    pub const fn mode(self) -> InteractionKind {
        self.mode
    }

    pub const fn item_id(self) -> i32 {
        self.item_id
    }

    pub const fn is_none(self) -> bool {
        matches!(self.mode, InteractionKind::None)
    }

    /// Значок рядом с рукой (`CursorIcon.getIcon`).
    pub fn icon(self) -> Option<CursorIconKind> {
        self.mode.icon()
    }

    /// Переход состояния по команде.
    pub const fn apply(self, action: InteractionAction) -> Self {
        match action {
            InteractionAction::SelectRoom(id) => Self::room(id),
            InteractionAction::SelectDoor(id) => Self::door(id),
            InteractionAction::SelectTrap(id) => Self::trap(id),
            InteractionAction::SelectSpell(id) => Self::spell(id),
            InteractionAction::SelectSell => Self::sell(),
            InteractionAction::StuffInHand => Self::stuff_in_hand(),
            InteractionAction::Cancel => Self::none(),
        }
    }

    /// Id в диапазоне каталога (`u8`); `None` — id недопустим.
    pub fn item_u8(self) -> Option<u8> {
        u8::try_from(self.item_id).ok()
    }
}

/// Почему действие невозможно. Для комнат подробный `RoomPlacementFailure`
/// лежит в приватном `ok_game::world::map_info`, поэтому структурный отказ
/// сводится к [`Self::RoomRejected`]/[`Self::BridgeRejected`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InteractionFailure {
    None,
    InvalidItem,
    OutOfBounds,
    InvalidTerrain,
    Blocked,
    Occupied,
    NotBetweenWalls,
    NoWorkshop,
    NotEnoughGold,
    RoomRejected,
    BridgeRejected,
    NotSellable,
}

impl InteractionFailure {
    pub const fn is_valid(self) -> bool {
        matches!(self, Self::None)
    }
}

/// Данные для `CursorIcon.update`: значок и цена.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CursorData {
    pub icon: Option<CursorIconKind>,
    pub possible: bool,
    pub price: Option<Price>,
}

/// Результат проверки клика/рамки: цвет индикатора, значок и цена.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InteractionFeedback {
    pub state: InteractionState,
    pub target: InteractionTarget,
    pub failure: InteractionFailure,
    pub icon: Option<CursorIconKind>,
    pub price: Option<Price>,
}

impl InteractionFeedback {
    /// `ColorIndicator.BLUE` в Java — действие возможно.
    pub const fn valid(&self) -> bool {
        self.failure.is_valid()
    }

    /// `CursorIcon.update(..., possible, price)`.
    pub const fn possible(&self) -> bool {
        self.valid()
    }

    /// Порт `InteractionSelectionHandler.getColorIndicator`.
    pub const fn selection_color(&self) -> SelectionColor {
        SelectionColor::from_valid(self.valid())
    }

    /// Готовые данные для значка/цены курсора.
    pub const fn cursor_data(&self) -> CursorData {
        CursorData {
            icon: self.icon,
            possible: self.possible(),
            price: self.price,
        }
    }
}

/// Событие выбора режима и/или показанной цены.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionEvent {
    /// Порт `onInteractionStateChange` (выбор режима/предмета).
    SelectionChanged {
        previous: InteractionState,
        current: InteractionState,
    },
    /// Цена у курсора изменилась.
    PriceChanged {
        mode: InteractionKind,
        previous: Option<Price>,
        current: Option<Price>,
    },
}

/// Текущий режим и последняя показанная цена.
#[derive(Debug, Clone, Default)]
pub struct InteractionModes {
    state: InteractionState,
    shown_price: Option<Price>,
}

impl InteractionModes {
    pub const fn new() -> Self {
        Self {
            state: InteractionState::none(),
            shown_price: None,
        }
    }

    pub const fn with_state(state: InteractionState) -> Self {
        Self {
            state,
            shown_price: None,
        }
    }

    pub const fn state(&self) -> InteractionState {
        self.state
    }

    pub const fn shown_price(&self) -> Option<Price> {
        self.shown_price
    }

    /// Применить команду. Событие — только при реальной смене состояния
    /// (Java вызывает `onInteractionStateChange` и на повторный выбор).
    pub fn select(&mut self, action: InteractionAction) -> Option<InteractionEvent> {
        let previous = self.state;
        let current = previous.apply(action);
        if current == previous {
            return None;
        }
        self.state = current;
        self.shown_price = None;
        Some(InteractionEvent::SelectionChanged { previous, current })
    }

    /// ПКМ: сброс в `NONE`.
    pub fn cancel(&mut self) -> Option<InteractionEvent> {
        self.select(InteractionAction::Cancel)
    }

    /// Сравнить цену с показанной и вернуть событие только при изменении.
    pub fn observe_price(&mut self, price: Option<Price>) -> Option<InteractionEvent> {
        if price == self.shown_price {
            return None;
        }
        let previous = self.shown_price;
        self.shown_price = price;
        Some(InteractionEvent::PriceChanged {
            mode: self.state.mode(),
            previous,
            current: price,
        })
    }

    /// Java PlayerInteractionState.onLeftMouseButtonReleased.
    pub(crate) fn release_action(
        &self,
        world: &World,
        kwd: &KwdFile,
        player_id: u8,
        target: InteractionTarget,
    ) -> ReleaseAction {
        match self.state.mode() {
            InteractionKind::None => ReleaseAction::Tag,
            InteractionKind::Room if room_drag_tags(world, target) => ReleaseAction::Tag,
            InteractionKind::Room => {
                let Some(room_id) = self.state.item_u8() else { return ReleaseAction::None };
                if room_id == 0 || !self.validate(world, kwd, player_id, target).valid() {
                    return ReleaseAction::None;
                }
                let (start, end) = target.endpoints();
                ReleaseAction::Build { start, end, room_id }
            }
            InteractionKind::Sell => {
                let origin = target.point();
                if sellable_device_at(world, player_id, origin) {
                    ReleaseAction::Sell { start: origin, end: origin }
                } else {
                    let rect = target.rect();
                    ReleaseAction::Sell { start: rect.min, end: rect.max }
                }
            }
            _ => ReleaseAction::None,
        }
    }

    /// Проверить клик по текущему режиму золотом хранителя.
    pub fn validate(
        &self,
        world: &World,
        kwd: &KwdFile,
        player_id: u8,
        target: InteractionTarget,
    ) -> InteractionFeedback {
        let gold = world.keeper(player_id).map_or(0, |keeper| keeper.gold());
        self.validate_with_gold(world, kwd, player_id, gold, target)
    }

    /// Проверка с явным золотом — для тестов и для цены комнаты, которую
    /// Java считает с `Integer.MAX_VALUE`.
    pub fn validate_with_gold(
        &self,
        world: &World,
        kwd: &KwdFile,
        player_id: u8,
        available_gold: i32,
        target: InteractionTarget,
    ) -> InteractionFeedback {
        let state = self.state;
        let (failure, price) = match state.mode() {
            InteractionKind::Room => {
                validate_room(state, world, kwd, player_id, available_gold, target)
            }
            InteractionKind::Door => {
                validate_door(state, world, kwd, player_id, available_gold, target)
            }
            InteractionKind::Trap => {
                validate_trap(state, world, kwd, player_id, available_gold, target)
            }
            InteractionKind::Sell => validate_sell(world, kwd, player_id, target),
            // Java не красит SPELL/STUFF_IN_HAND/NONE в красный.
            InteractionKind::Spell | InteractionKind::StuffInHand | InteractionKind::None => {
                (InteractionFailure::None, None)
            }
        };
        InteractionFeedback {
            state,
            target,
            failure,
            icon: state.icon(),
            price,
        }
    }
}

/// Порт `RoomPlacementValidator.validate`. Стоимость считается всегда
/// (`Integer.MAX_VALUE`), чтобы цена показывалась и при нехватке золота
/// (`InteractionSelectionHandler.getRoomCost`).
fn validate_room(
    state: InteractionState,
    world: &World,
    kwd: &KwdFile,
    player_id: u8,
    available_gold: i32,
    target: InteractionTarget,
) -> (InteractionFailure, Option<Price>) {
    let Some(room_id) = state.item_u8() else {
        return (InteractionFailure::InvalidItem, None);
    };
    let Some(room) = kwd.rooms.as_ref().and_then(|rooms| rooms.get(&room_id)) else {
        return (InteractionFailure::InvalidItem, None);
    };
    if !room.has_flag(room_flag::BUILDABLE) {
        return (InteractionFailure::InvalidItem, None);
    }

    let rect = target.rect();
    if rect.min.0 < 0
        || rect.min.1 < 0
        || rect.max.0 >= i32::from(world.width)
        || rect.max.1 >= i32::from(world.height)
    {
        return (InteractionFailure::OutOfBounds, None);
    }

    let (start, end) = target.endpoints();
    let placement = world.validate_room_placement(
        kwd,
        (start.0 as f32, start.1 as f32),
        (end.0 as f32, end.1 as f32),
        player_id,
        room_id,
        i32::MAX,
    );
    if !placement.is_valid() {
        let bridge = room.has_flag(room_flag::PLACEABLE_ON_WATER)
            || room.has_flag(room_flag::PLACEABLE_ON_LAVA);
        return (
            if bridge {
                InteractionFailure::BridgeRejected
            } else {
                InteractionFailure::RoomRejected
            },
            None,
        );
    }

    let cost = placement.plots.len() as i64 * i64::from(room.cost);
    let price = Price::cost(cost, available_gold);
    let failure = if cost > i64::from(available_gold) {
        InteractionFailure::NotEnoughGold
    } else {
        InteractionFailure::None
    };
    (failure, price)
}

/// Порт `DoorPlacementValidator.validate` (порядок проверок 1:1).
fn validate_door(
    state: InteractionState,
    world: &World,
    kwd: &KwdFile,
    player_id: u8,
    available_gold: i32,
    target: InteractionTarget,
) -> (InteractionFailure, Option<Price>) {
    let Some(door_id) = state.item_u8() else {
        return (InteractionFailure::InvalidItem, None);
    };
    let Some(door) = kwd.doors.as_ref().and_then(|doors| doors.get(&door_id)) else {
        return (InteractionFailure::InvalidItem, None);
    };
    let Some(point) = to_world_point(target.point()) else {
        return (InteractionFailure::OutOfBounds, None);
    };
    let Some(tile) = world.tile(point.0, point.1) else {
        return (InteractionFailure::OutOfBounds, None);
    };
    if !is_own_floor(world, kwd, tile, player_id) {
        return (InteractionFailure::InvalidTerrain, None);
    }
    if occupied_at(world, point) {
        return (InteractionFailure::Occupied, None);
    }

    let x = i32::from(point.0);
    let y = i32::from(point.1);
    let barricade = door.flags & door_flag::IS_BARRICADE != 0;
    if !barricade
        && !is_between_walls_east_and_west(world, kwd, x, y)
        && !is_between_walls_north_and_south(world, kwd, x, y)
    {
        return (InteractionFailure::NotBetweenWalls, None);
    }

    let price = Price::cost(i64::from(door.gold_cost), available_gold);
    let failure = if i32::from(door.gold_cost) > available_gold {
        InteractionFailure::NotEnoughGold
    } else {
        InteractionFailure::None
    };
    (failure, price)
}

/// Порт `TrapPlacementValidator.validate` (порядок проверок 1:1).
fn validate_trap(
    state: InteractionState,
    world: &World,
    kwd: &KwdFile,
    player_id: u8,
    available_gold: i32,
    target: InteractionTarget,
) -> (InteractionFailure, Option<Price>) {
    let Some(trap_id) = state.item_u8() else {
        return (InteractionFailure::InvalidItem, None);
    };
    let Some(trap) = kwd.traps.as_ref().and_then(|traps| traps.get(&trap_id)) else {
        return (InteractionFailure::InvalidItem, None);
    };
    if world.room_type_count(player_id, WORKSHOP_ROOM_ID) == 0 {
        return (InteractionFailure::NoWorkshop, None);
    }
    let Some(point) = to_world_point(target.point()) else {
        return (InteractionFailure::OutOfBounds, None);
    };
    let Some(tile) = world.tile(point.0, point.1) else {
        return (InteractionFailure::OutOfBounds, None);
    };
    if !is_own_floor(world, kwd, tile, player_id) {
        return (InteractionFailure::InvalidTerrain, None);
    }
    if occupied_at(world, point) {
        return (InteractionFailure::Occupied, None);
    }

    let price = Price::cost(i64::from(trap.gold_cost), available_gold);
    let failure = if i32::from(trap.gold_cost) > available_gold {
        InteractionFailure::NotEnoughGold
    } else {
        InteractionFailure::None
    };
    (failure, price)
}

/// Порт `InteractionSelectionHandler.getColorIndicator` для `SELL` и
/// `getSellValue` для цены области.
fn validate_sell(
    world: &World,
    kwd: &KwdFile,
    player_id: u8,
    target: InteractionTarget,
) -> (InteractionFailure, Option<Price>) {
    let value = sell_value(world, kwd, player_id, target.rect());
    let failure = if sellable_at(world, kwd, player_id, target.point()) {
        InteractionFailure::None
    } else {
        InteractionFailure::NotSellable
    };
    (failure, Price::sale(value))
}

/// `TrapPlacementValidator.isOwnFloor`: своя земля вне комнат.
fn is_own_floor(world: &World, kwd: &KwdFile, tile: &TileState, player_id: u8) -> bool {
    world.terrain(kwd, tile).is_some_and(|terrain| {
        tile.owner_id == player_id
            && terrain.has_flag(terrain_flag::OWNABLE)
            && !terrain.has_flag(terrain_flag::SOLID)
            && !terrain.has_flag(terrain_flag::ROOM)
    })
}

/// `GameWorldController.getTrapBlockingTiles`: тайл занят дверью/ловушкой.
fn occupied_at(world: &World, point: (u16, u16)) -> bool {
    world.doors_at(point).next().is_some()
        || world.traps().iter().any(|trap| trap.point == Some(point))
}

/// `DoorPlacementValidator.isBetweenWallsEastAndWest`.
fn is_between_walls_east_and_west(world: &World, kwd: &KwdFile, x: i32, y: i32) -> bool {
    is_wall(world, kwd, x - 1, y) && is_wall(world, kwd, x + 1, y)
}

/// `DoorPlacementValidator.isBetweenWallsNorthAndSouth`.
fn is_between_walls_north_and_south(world: &World, kwd: &KwdFile, x: i32, y: i32) -> bool {
    is_wall(world, kwd, x, y - 1) && is_wall(world, kwd, x, y + 1)
}

fn is_wall(world: &World, kwd: &KwdFile, x: i32, y: i32) -> bool {
    let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
        return false;
    };
    world
        .tile(x, y)
        .and_then(|tile| world.terrain(kwd, tile))
        .is_some_and(|terrain| terrain.has_flag(terrain_flag::SOLID))
}

/// `InteractionSelectionHandler.getSellValue`: сумма стоимости своих комнат
/// в рамке с долей `ROOM_SELL_VALUE_PERCENTAGE_OF_COST`.
fn sell_value(world: &World, kwd: &KwdFile, player_id: u8, rect: TileRect) -> i32 {
    let percentage = kwd.vars.variables
        .get(&MiscType::RoomSellValuePercentageOfCost.value())
        .map_or(0.0, |setting| setting.value);
    let min_x = rect.min.0.max(0);
    let min_y = rect.min.1.max(0);
    let max_x = rect.max.0.min(i32::from(world.width) - 1);
    let max_y = rect.max.1.min(i32::from(world.height) - 1);
    let mut value = 0i32;
    for x in min_x..=max_x {
        for y in min_y..=max_y {
            let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                continue;
            };
            if !world.is_sellable(kwd, x, y, player_id) {
                continue;
            }
            let Some(tile) = world.tile(x, y) else {
                continue;
            };
            let cost = kwd
                .rooms_by_terrain_id
                .as_ref()
                .and_then(|rooms| rooms.get(&tile.terrain_id))
                .map_or(0, |room| i32::from(room.cost));
            value = value.wrapping_add((cost as f32 * (percentage / 100.0)) as i32);
        }
    }
    value
}

/// `isSellable` комнаты, либо своя ловушка/дверь на тайле.
fn sellable_at(world: &World, kwd: &KwdFile, player_id: u8, point: TilePoint) -> bool {
    to_world_point(point).is_some_and(|(x, y)| world.is_sellable(kwd, x, y, player_id))
        || sellable_device_at(world, player_id, point)
}

fn sellable_device_at(world: &World, player_id: u8, point: TilePoint) -> bool {
    let Some(point) = to_world_point(point) else {
        return false;
    };
    world
        .traps()
        .iter()
        .any(|trap| !trap.removed && trap.owner_id == player_id && trap.point == Some(point))
        || world
            .doors_at(point)
            .any(|(_, door)| door.owner_id == player_id)
}

fn to_world_point((x, y): TilePoint) -> Option<(u16, u16)> {
    Some((u16::try_from(x).ok()?, u16::try_from(y).ok()?))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ok_assets::kwd::catalog::{room_flag, Player, Room};
    use ok_assets::kwd::catalog2::{door_flag, Door, Trap};
    use ok_assets::kwd::terrain::{terrain_flag, Terrain};
    use ok_assets::kwd::variables::MiscVariable;
    use ok_assets::kwd::{BridgeTerrainType, GameMap, LevelInfo, Tile};

    use super::*;

    const PLAYER: u8 = 3;
    const NEUTRAL: u8 = 2;

    const LAND: u8 = 1;
    const ROCK: u8 = 2;
    const TREASURY: u8 = 5;
    const WORKSHOP: u8 = 6;
    const SELL_ROOM_TERRAIN: u8 = 7;

    const BUILDABLE_ROOM_ID: u8 = 7;
    const TREASURY_ROOM_ID: u8 = 9;
    const WORKSHOP_ROOM_TYPE: u8 = super::WORKSHOP_ROOM_ID;

    const TRAP_ID: u8 = 1;
    const DOOR_ID: u8 = 1;
    const BARRICADE_ID: u8 = 2;

    fn terrain(terrain_id: u8, flags: u32) -> Terrain {
        Terrain {
            terrain_id,
            flags,
            starting_health: 100,
            max_health: 100,
            ..Terrain::default()
        }
    }

    fn room(room_id: u8, terrain_id: u8, flags: u32, cost: u16) -> Room {
        Room {
            room_id,
            terrain_id,
            flags,
            cost,
            ..Room::default()
        }
    }

    fn modes(state: InteractionState) -> InteractionModes {
        InteractionModes::with_state(state)
    }

    /// 8×5: своя земля, скалы, стены для двери (3,1)/(5,1), комната продажи
    /// (x=6), Мастерская (x=7), сокровищница (x=0), каталог комнат/дверей/
    /// ловушек и переменная уровня для цены продажи.
    fn test_world() -> (KwdFile, World) {
        let width = 8u16;
        let height = 5u16;
        let layout = |x: u16, y: u16| -> (u8, u8) {
            match (x, y) {
                (0, _) => (TREASURY, PLAYER),
                (7, _) => (WORKSHOP, PLAYER),
                (6, _) => (SELL_ROOM_TERRAIN, PLAYER),
                (3, 1) | (5, 1) => (ROCK, NEUTRAL),
                (4, 1) => (LAND, PLAYER),
                (4, _) => (ROCK, NEUTRAL),
                (2, _) => (ROCK, NEUTRAL),
                (1, _) => (LAND, PLAYER),
                _ => (LAND, PLAYER),
            }
        };

        let mut tiles = Vec::with_capacity(usize::from(width * height));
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

        let terrains: BTreeMap<u8, Terrain> = [
            (
                LAND,
                terrain(LAND, terrain_flag::OWNABLE | terrain_flag::ATTACKABLE),
            ),
            (
                ROCK,
                terrain(ROCK, terrain_flag::SOLID | terrain_flag::ATTACKABLE),
            ),
            (
                TREASURY,
                terrain(
                    TREASURY,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                ),
            ),
            (
                WORKSHOP,
                terrain(
                    WORKSHOP,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                ),
            ),
            (
                SELL_ROOM_TERRAIN,
                terrain(
                    SELL_ROOM_TERRAIN,
                    terrain_flag::OWNABLE | terrain_flag::ROOM | terrain_flag::ATTACKABLE,
                ),
            ),
        ]
        .into_iter()
        .collect();

        let rooms: BTreeMap<u8, Room> = [
            (
                BUILDABLE_ROOM_ID,
                room(
                    BUILDABLE_ROOM_ID,
                    SELL_ROOM_TERRAIN,
                    room_flag::PLACEABLE_ON_LAND | room_flag::BUILDABLE,
                    100,
                ),
            ),
            (
                TREASURY_ROOM_ID,
                room(TREASURY_ROOM_ID, TREASURY, room_flag::PLACEABLE_ON_LAND, 0),
            ),
            (
                WORKSHOP_ROOM_TYPE,
                room(
                    WORKSHOP_ROOM_TYPE,
                    WORKSHOP,
                    room_flag::PLACEABLE_ON_LAND,
                    0,
                ),
            ),
        ]
        .into_iter()
        .collect();
        let rooms_by_terrain: BTreeMap<u8, Room> = [
            (TREASURY, rooms[&TREASURY_ROOM_ID].clone()),
            (WORKSHOP, rooms[&WORKSHOP_ROOM_TYPE].clone()),
            (SELL_ROOM_TERRAIN, rooms[&BUILDABLE_ROOM_ID].clone()),
        ]
        .into_iter()
        .collect();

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
            rooms: Some(rooms),
            rooms_by_terrain_id: Some(rooms_by_terrain),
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
                [
                    (
                        DOOR_ID,
                        Door {
                            door_id: DOOR_ID,
                            gold_cost: 300,
                            health: 100,
                            ..Door::default()
                        },
                    ),
                    (
                        BARRICADE_ID,
                        Door {
                            door_id: BARRICADE_ID,
                            gold_cost: 100,
                            health: 100,
                            flags: door_flag::IS_BARRICADE,
                            ..Door::default()
                        },
                    ),
                ]
                .into_iter()
                .collect(),
            ),
            traps: Some(
                [(
                    TRAP_ID,
                    Trap {
                        trap_id: TRAP_ID,
                        gold_cost: 200,
                        health: 100,
                        ..Trap::default()
                    },
                )]
                .into_iter()
                .collect(),
            ),
            ..KwdFile::default()
        };
        let variable_id = MiscType::RoomSellValuePercentageOfCost.value();
        kwd.vars.variables.insert(
            variable_id,
            MiscVariable {
                variable_id,
                value: 50.0,
                ..Default::default()
            },
        );

        let world = World::new(&kwd, &[PLAYER]).expect("world");
        (kwd, world)
    }

    #[test]
    fn transitions_select_each_mode_and_cancel_returns_to_none() {
        let mut modes = InteractionModes::new();
        let none = InteractionState::none();
        assert_eq!(modes.state(), none);

        assert_eq!(
            modes.select(InteractionAction::SelectRoom(7)),
            Some(InteractionEvent::SelectionChanged {
                previous: none,
                current: InteractionState::room(7),
            })
        );
        assert_eq!(modes.state(), InteractionState::room(7));

        assert_eq!(
            modes.select(InteractionAction::SelectDoor(1)),
            Some(InteractionEvent::SelectionChanged {
                previous: InteractionState::room(7),
                current: InteractionState::door(1),
            })
        );
        assert_eq!(modes.state(), InteractionState::door(1));

        assert_eq!(
            modes.select(InteractionAction::SelectTrap(1)),
            Some(InteractionEvent::SelectionChanged {
                previous: InteractionState::door(1),
                current: InteractionState::trap(1),
            })
        );
        assert_eq!(modes.state(), InteractionState::trap(1));

        assert_eq!(
            modes.select(InteractionAction::SelectSpell(3)),
            Some(InteractionEvent::SelectionChanged {
                previous: InteractionState::trap(1),
                current: InteractionState::spell(3),
            })
        );
        assert_eq!(modes.state(), InteractionState::spell(3));

        assert_eq!(
            modes.select(InteractionAction::SelectSell),
            Some(InteractionEvent::SelectionChanged {
                previous: InteractionState::spell(3),
                current: InteractionState::sell(),
            })
        );
        assert_eq!(modes.state(), InteractionState::sell());

        assert_eq!(
            modes.select(InteractionAction::StuffInHand),
            Some(InteractionEvent::SelectionChanged {
                previous: InteractionState::sell(),
                current: InteractionState::stuff_in_hand(),
            })
        );

        assert!(modes.cancel().is_some());
        assert!(modes.state().is_none());
        // Повторный сброс уже ничего не меняет.
        assert_eq!(modes.cancel(), None);

        // Прямые переходы без контроллера.
        assert_eq!(
            InteractionState::none().apply(InteractionAction::SelectTrap(1)),
            InteractionState::trap(1)
        );
        assert_eq!(
            InteractionState::trap(1).apply(InteractionAction::Cancel),
            InteractionState::none()
        );
    }

    #[test]
    fn price_event_is_emitted_only_when_the_shown_price_changes() {
        let mut modes = InteractionModes::with_state(InteractionState::sell());
        assert_eq!(modes.observe_price(None), None);

        let sale = Price::sale(50);
        assert_eq!(
            modes.observe_price(sale),
            Some(InteractionEvent::PriceChanged {
                mode: InteractionKind::Sell,
                previous: None,
                current: sale,
            })
        );
        assert_eq!(modes.shown_price(), sale);
        assert_eq!(modes.observe_price(sale), None);

        let bigger = Price::sale(75);
        assert_eq!(
            modes.observe_price(bigger),
            Some(InteractionEvent::PriceChanged {
                mode: InteractionKind::Sell,
                previous: sale,
                current: bigger,
            })
        );
    }

    #[test]
    fn cursor_data_combines_icon_possible_and_price() {
        let state = InteractionState::room(BUILDABLE_ROOM_ID);
        let price = Price::cost(200, 150).expect("price");
        let feedback = InteractionFeedback {
            state,
            target: InteractionTarget::drag((1, 0), (1, 1)),
            failure: InteractionFailure::NotEnoughGold,
            icon: state.icon(),
            price: Some(price),
        };
        assert_eq!(feedback.icon, Some(CursorIconKind::PlaceRoom));
        assert!(!feedback.valid());
        assert!(!feedback.possible());
        assert_eq!(feedback.selection_color(), SelectionColor::Red);
        assert_eq!(
            feedback.cursor_data(),
            CursorData {
                icon: Some(CursorIconKind::PlaceRoom),
                possible: false,
                price: Some(price),
            }
        );

        // Заклинание/предмет в руке без значка и цены, но действие возможно
        // (Java красит их в синий).
        for state in [
            InteractionState::spell(1),
            InteractionState::stuff_in_hand(),
        ] {
            let feedback = InteractionFeedback {
                state,
                target: InteractionTarget::Point((0, 0)),
                failure: InteractionFailure::None,
                icon: state.icon(),
                price: None,
            };
            assert_eq!(feedback.cursor_data().icon, None);
            assert!(feedback.possible());
            assert_eq!(feedback.cursor_data().price, None);
        }
    }

    #[test]
    fn door_click_validation_reports_walls_terrain_gold_and_price() {
        let (kwd, world) = test_world();
        let door = modes(InteractionState::door(DOOR_ID));

        // (4,1) между скалами (3,1)/(5,1).
        let ok =
            door.validate_with_gold(&world, &kwd, PLAYER, 1000, InteractionTarget::Point((4, 1)));
        assert!(ok.valid(), "{:?}", ok.failure);
        assert_eq!(ok.icon, Some(CursorIconKind::PlaceDoor));
        assert_eq!(ok.price, Price::cost(300, 1000));
        assert_eq!(ok.selection_color(), SelectionColor::Blue);

        // Не хватает золота: цена остаётся, цвет красный.
        let poor =
            door.validate_with_gold(&world, &kwd, PLAYER, 10, InteractionTarget::Point((4, 1)));
        assert_eq!(poor.failure, InteractionFailure::NotEnoughGold);
        assert_eq!(poor.price, Price::cost(300, 10));

        // Обычной двери нужны две противоположные стены.
        assert_eq!(
            door.validate_with_gold(&world, &kwd, PLAYER, 1000, InteractionTarget::Point((1, 0)))
                .failure,
            InteractionFailure::NotBetweenWalls
        );
        // Скала — не своя земля вне комнат.
        assert_eq!(
            door.validate_with_gold(&world, &kwd, PLAYER, 1000, InteractionTarget::Point((2, 0)))
                .failure,
            InteractionFailure::InvalidTerrain
        );
        // Границы и неизвестный id.
        assert_eq!(
            door.validate_with_gold(
                &world,
                &kwd,
                PLAYER,
                1000,
                InteractionTarget::Point((99, 0))
            )
            .failure,
            InteractionFailure::OutOfBounds
        );
        assert_eq!(
            modes(InteractionState::door(99))
                .validate_with_gold(&world, &kwd, PLAYER, 1000, InteractionTarget::Point((4, 1)))
                .failure,
            InteractionFailure::InvalidItem
        );
    }

    #[test]
    fn trap_click_validation_needs_workshop_own_floor_and_gold() {
        let (kwd, world) = test_world();
        let trap = modes(InteractionState::trap(TRAP_ID));

        let ok =
            trap.validate_with_gold(&world, &kwd, PLAYER, 1000, InteractionTarget::Point((1, 0)));
        assert!(ok.valid(), "{:?}", ok.failure);
        assert_eq!(ok.icon, Some(CursorIconKind::PlaceTrap));
        assert_eq!(ok.price, Price::cost(200, 1000));

        assert_eq!(
            trap.validate_with_gold(&world, &kwd, PLAYER, 10, InteractionTarget::Point((1, 0)))
                .failure,
            InteractionFailure::NotEnoughGold
        );
        // Скала — не своя земля, вне карты — границы, неизвестный id.
        assert_eq!(
            trap.validate_with_gold(&world, &kwd, PLAYER, 1000, InteractionTarget::Point((2, 0)))
                .failure,
            InteractionFailure::InvalidTerrain
        );
        assert_eq!(
            trap.validate_with_gold(
                &world,
                &kwd,
                PLAYER,
                1000,
                InteractionTarget::Point((-1, 0))
            )
            .failure,
            InteractionFailure::OutOfBounds
        );
        assert_eq!(
            modes(InteractionState::trap(99))
                .validate_with_gold(&world, &kwd, PLAYER, 1000, InteractionTarget::Point((1, 0)))
                .failure,
            InteractionFailure::InvalidItem
        );
    }

    #[test]
    fn room_drag_validation_prices_only_the_plottable_tiles() {
        let (kwd, world) = test_world();
        let room = modes(InteractionState::room(BUILDABLE_ROOM_ID));

        let ok = room.validate_with_gold(
            &world,
            &kwd,
            PLAYER,
            1000,
            InteractionTarget::drag((1, 0), (1, 1)),
        );
        assert!(ok.valid(), "{:?}", ok.failure);
        assert_eq!(ok.icon, Some(CursorIconKind::PlaceRoom));
        assert_eq!(ok.price, Price::cost(200, 1000));

        // 200 стоит, 150 — нет.
        let poor = room.validate_with_gold(
            &world,
            &kwd,
            PLAYER,
            150,
            InteractionTarget::drag((1, 0), (1, 1)),
        );
        assert_eq!(poor.failure, InteractionFailure::NotEnoughGold);
        assert_eq!(poor.price, Price::cost(200, 150));

        // Скала не даёт ни одного тайла — цены нет.
        let rock = room.validate_with_gold(
            &world,
            &kwd,
            PLAYER,
            1000,
            InteractionTarget::drag((2, 0), (2, 0)),
        );
        assert_eq!(rock.failure, InteractionFailure::RoomRejected);
        assert_eq!(rock.price, None);

        assert_eq!(
            room.validate_with_gold(
                &world,
                &kwd,
                PLAYER,
                1000,
                InteractionTarget::drag((-1, 0), (0, 0))
            )
            .failure,
            InteractionFailure::OutOfBounds
        );
        assert_eq!(
            modes(InteractionState::room(99))
                .validate_with_gold(
                    &world,
                    &kwd,
                    PLAYER,
                    1000,
                    InteractionTarget::drag((1, 0), (1, 0))
                )
                .failure,
            InteractionFailure::InvalidItem
        );
    }

    #[test]
    fn room_release_preserves_all_drag_directions_and_uses_real_origin_for_fog() {
        let (mut kwd, mut world) = test_world();
        // Give the planning fixture a free room; these checks are about input.
        kwd.rooms.as_mut().unwrap().get_mut(&BUILDABLE_ROOM_ID).unwrap().cost = 0;
        let mode = modes(InteractionState::room(BUILDABLE_ROOM_ID));
        for (start, end) in [
            ((1, 0), (3, 2)), ((3, 2), (1, 0)),
            ((1, 2), (3, 0)), ((3, 0), (1, 2)),
        ] {
            let target = InteractionTarget::drag(start, end);
            assert_eq!(target.point(), start);
            assert_eq!(
                mode.release_action(&world, &kwd, PLAYER, target),
                ReleaseAction::Build { start, end, room_id: BUILDABLE_ROOM_ID }
            );
        }

        world.enable_fog_of_war(&kwd, PLAYER);
        let fog = world.fog_of_war_mut().unwrap().state_mut();
        fog.set_explored(2, 0, false);
        fog.set_explored(3, 0, true);
        assert_eq!(
            mode.release_action(&world, &kwd, PLAYER, InteractionTarget::drag((3, 0), (2, 0))),
            ReleaseAction::Build { start: (3, 0), end: (2, 0), room_id: BUILDABLE_ROOM_ID }
        );
        assert_eq!(
            mode.release_action(&world, &kwd, PLAYER, InteractionTarget::drag((2, 0), (3, 0))),
            ReleaseAction::Tag
        );
        assert_eq!(
            modes(InteractionState::spell(1)).release_action(
                &world, &kwd, PLAYER, InteractionTarget::drag((2, 0), (3, 0))
            ),
            ReleaseAction::None
        );
    }

    #[test]
    fn sale_drag_on_a_device_uses_only_real_start_tile() {
        use ok_assets::kwd::things::{Thing, TrapThing};
        let (mut kwd, _) = test_world();
        kwd.things = Some(vec![Thing::Trap(TrapThing {
            pos_x: 5,
            pos_y: 0,
            trap_id: TRAP_ID,
            player_id: PLAYER,
            ..TrapThing::default()
        })]);
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        world.add_door_blueprint(&kwd, (4, 1), DOOR_ID, PLAYER).unwrap();
        let mode = modes(InteractionState::sell());
        for start in [(4, 1), (5, 0)] {
            let end = (6, 0); // an occupied room, not the clicked device
            let target = InteractionTarget::drag(start, end);
            assert!(mode.validate(&world, &kwd, PLAYER, target).valid());
            assert_eq!(
                mode.release_action(&world, &kwd, PLAYER, target),
                ReleaseAction::Sell { start, end: start }
            );
            let rect = TileRect::between(start, end);
            assert_eq!(
                mode.release_action(&world, &kwd, PLAYER, InteractionTarget::drag(end, start)),
                ReleaseAction::Sell { start: rect.min, end: rect.max }
            );
        }
    }

    #[test]
    fn real_drag_origin_controls_tag_inversion_even_when_end_disagrees() {
        let (_kwd, mut world) = test_world();
        let start = (4, 1);
        let end = (2, 0);
        world.tile_mut(4, 1).unwrap().set_selected(true, PLAYER);
        let mut drag = SelectionDrag::default();
        let pending = PendingTaggedTiles::default();
        drag.press(start);
        let order = release_drag_selection(&mut drag, &world, &pending, end, PLAYER).unwrap();
        assert!(!order.select);
        assert_eq!(order.tiles, TileRect::between(start, end));

        world.tile_mut(4, 1).unwrap().set_selected(false, PLAYER);
        world.tile_mut(2, 0).unwrap().set_selected(true, PLAYER);
        drag.press(start);
        let reverse = release_drag_selection(&mut drag, &world, &pending, end, PLAYER).unwrap();
        assert!(reverse.select);
    }

    #[test]
    fn sale_cursor_displays_fractional_percentage_refund() {
        let (mut kwd, world) = test_world();
        let variable_id = MiscType::RoomSellValuePercentageOfCost.value();
        kwd.vars.variables.get_mut(&variable_id).unwrap().value = 33.5;
        let room = kwd.rooms_by_terrain_id.as_mut().unwrap().get_mut(&SELL_ROOM_TERRAIN).unwrap();
        room.cost = 200;
        let feedback = modes(InteractionState::sell())
            .validate(&world, &kwd, PLAYER, InteractionTarget::Point((6, 0)));
        assert_eq!(feedback.price, Price::sale(67));
    }

    #[test]
    fn selling_rooms_through_the_tool_retires_their_floor_and_wall_instances() {
        use std::time::Duration;

        use ok_game::level_simulation::LevelSimulation;
        use ok_game::world::GameEventType;

        let (mut kwd, _) = test_world();
        kwd.terrain_tiles.as_mut().unwrap()
            .get_mut(&SELL_ROOM_TERRAIN).unwrap().destroyed_type_terrain_id = LAND;
        let mut world = World::new(&kwd, &[PLAYER]).unwrap();
        let mode = modes(InteractionState::sell());
        let mut simulation = LevelSimulation::new(&world, 1);
        let original = world.tile(6, 2).unwrap().room_id.unwrap() as usize;
        assert!(world.visible_rooms().any(|(index, _)| index == original));
        world.drain_dirty_tiles();

        // Sell one interior tile with the actual tool's release decision
        // and simulation queue. The two surviving halves stay visible.
        let ReleaseAction::Sell { start, end } =
            mode.release_action(&world, &kwd, PLAYER, InteractionTarget::Point((6, 2)))
        else {
            panic!("expected a sale command");
        };
        simulation.queue_room_sell(start, end, PLAYER);
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(100), |_, _| {});
        assert_eq!(world.render_terrain_id(6, 2), Some(LAND));
        assert_eq!(world.tile(6, 2).unwrap().room_id, None);
        assert!(world.drain_dirty_tiles().contains(&(6, 2)));
        assert!(world.take_game_events().iter().any(|event| {
            event.event_type == GameEventType::RoomSold && event.tile == Some((6, 2))
        }));
        let visible_slabs: Vec<_> = world.visible_rooms()
            .filter(|(_, room)| room.room_id == BUILDABLE_ROOM_ID)
            .flat_map(|(_, room)| room.coordinates.iter().copied())
            .collect();
        assert_eq!(visible_slabs.len(), 4);
        for point in [(6, 0), (6, 1), (6, 3), (6, 4)] {
            assert!(visible_slabs.contains(&point));
        }
        assert!(world.rooms[original].destroyed);
        assert!(!world.visible_rooms().any(|(index, _)| index == original));

        let area = InteractionTarget::drag((6, 4), (6, 0));
        let ReleaseAction::Sell { start, end } = mode.release_action(&world, &kwd, PLAYER, area)
        else {
            panic!("expected a room sweep");
        };
        simulation.queue_room_sell(start, end, PLAYER);
        simulation.advance_to(&mut world, &kwd, Duration::from_millis(500), |_, _| {});
        assert!((0..5).all(|y| world.render_terrain_id(6, y) == Some(LAND)));
        assert!(world.visible_rooms().all(|(_, room)| room.room_id != BUILDABLE_ROOM_ID));

        // Other terrain-bound instances must not disappear merely because
        // the game marks them destroyed (e.g. the ruined Dungeon Heart).
        let bound = world.tile(0, 0).unwrap().room_id.unwrap() as usize;
        world.rooms[bound].destroyed = true;
        assert!(world.visible_rooms().any(|(index, _)| index == bound));
    }

    #[test]
    fn sell_click_validation_sums_sellable_rooms_in_the_selection() {
        let (kwd, world) = test_world();
        let sell = modes(InteractionState::sell());

        let one =
            sell.validate_with_gold(&world, &kwd, PLAYER, 0, InteractionTarget::Point((6, 0)));
        assert!(one.valid(), "{:?}", one.failure);
        assert_eq!(one.icon, Some(CursorIconKind::Sell));
        assert_eq!(one.price, Price::sale(50));

        let two = sell.validate_with_gold(
            &world,
            &kwd,
            PLAYER,
            0,
            InteractionTarget::drag((6, 0), (6, 1)),
        );
        assert!(two.valid());
        assert_eq!(two.price, Price::sale(100));

        // Скала не продаётся ни как комната, ни как дверь/ловушка.
        let rock =
            sell.validate_with_gold(&world, &kwd, PLAYER, 0, InteractionTarget::Point((2, 0)));
        assert_eq!(rock.failure, InteractionFailure::NotSellable);
        assert_eq!(rock.price, None);
    }

    #[test]
    fn spell_and_stuff_in_hand_are_blue_without_price() {
        let (kwd, world) = test_world();
        for state in [
            InteractionState::spell(1),
            InteractionState::stuff_in_hand(),
        ] {
            let feedback = modes(state).validate_with_gold(
                &world,
                &kwd,
                PLAYER,
                0,
                InteractionTarget::Point((4, 1)),
            );
            assert_eq!(feedback.failure, InteractionFailure::None);
            assert!(feedback.valid());
            assert_eq!(feedback.icon, None);
            assert_eq!(feedback.price, None);
        }
    }
}
