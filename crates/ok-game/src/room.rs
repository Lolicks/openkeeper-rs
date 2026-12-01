//! Порт частей `AbstractRoomController` и `IRoomController`
//! (`toniarts.openkeeper.game.controller.room`), а также `RoomListener`
//! (`toniarts.openkeeper.game.listener`).
//!
//! Полный `IRoomController` пока не нужен: переносится только тот срез,
//! который используют контроллеры игрока. Методы и их семантика совпадают
//! с оригиналом; по мере порта комнат трейт будет расширен.
//!
//! Оригинал: Copyright (C) 2014-2017 OpenKeeper, GPL-3.0-or-later.

/// Порт `AbstractRoomController.ObjectType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectType {
    Gold,
    Lair,
    SpellBook,
    Special,
    Researcher,
    Prisoner,
    Torturee,
    Food,
    Trainee,
    Manufacturer,
    Crate,
    Worshipper,
    Guard,
    Gambler,
    Corpse,
}

impl ObjectType {
    /// Порт `ObjectType.ALL` в порядке объявления Java-enum.
    pub const ALL: [ObjectType; 15] = [
        ObjectType::Gold,
        ObjectType::Lair,
        ObjectType::SpellBook,
        ObjectType::Special,
        ObjectType::Researcher,
        ObjectType::Prisoner,
        ObjectType::Torturee,
        ObjectType::Food,
        ObjectType::Trainee,
        ObjectType::Manufacturer,
        ObjectType::Crate,
        ObjectType::Worshipper,
        ObjectType::Guard,
        ObjectType::Gambler,
        ObjectType::Corpse,
    ];

    /// Порт `ObjectType.isOccupiedByCreatures`.
    ///
    /// Для TRAINEE, WORSHIPPER, GUARD и GAMBLER вместимость комнаты — это
    /// количество существ, занятых работой, а не предметов.
    pub const fn is_occupied_by_creatures(self) -> bool {
        matches!(
            self,
            ObjectType::Trainee
                | ObjectType::Worshipper
                | ObjectType::Guard
                | ObjectType::Gambler
        )
    }
}

/// Срез `IRoomController`, необходимый контроллерам игрока.
pub trait IRoomController {
    /// Порт `canStoreGold`: в комнате есть хранилище золота.
    fn can_store_gold(&self) -> bool;

    /// Порт `getMaxCapacity(ObjectType)`: 0, если контроллера типа нет.
    fn get_max_capacity(&self, object_type: ObjectType) -> i32;

    /// Порт `getUsedCapacity(ObjectType)`: 0, если контроллера типа нет.
    fn get_used_capacity(&self, object_type: ObjectType) -> i32;
}

/// Порт `RoomListener`.
///
/// В Java слушатель получает `IRoomController` и хранит ссылку на игрока
/// внутри себя. В Rust владение `Keeper` остаётся у вызывающего кода,
/// поэтому реализации, которым нужен игрок, получают его отдельным
/// аргументом (см. `PlayerGoldControl`).
pub trait RoomListener {
    /// Порт `onBuild`.
    fn on_build(&mut self, room: &dyn IRoomController);

    /// Порт `onCaptured`.
    fn on_captured(&mut self, room: &dyn IRoomController);

    /// Порт `onCapturedByEnemy`.
    fn on_captured_by_enemy(&mut self, room: &dyn IRoomController);

    /// Порт `onSold`.
    fn on_sold(&mut self, room: &dyn IRoomController);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn object_type_order_and_flags_match_java() {
        assert_eq!(ObjectType::ALL.len(), 15);
        assert_eq!(ObjectType::ALL[0], ObjectType::Gold);
        assert_eq!(ObjectType::ALL[14], ObjectType::Corpse);

        let occupied: HashSet<ObjectType> = ObjectType::ALL
            .into_iter()
            .filter(|object_type| object_type.is_occupied_by_creatures())
            .collect();
        assert_eq!(
            occupied,
            HashSet::from([
                ObjectType::Trainee,
                ObjectType::Worshipper,
                ObjectType::Guard,
                ObjectType::Gambler,
            ])
        );
    }

    #[test]
    fn every_object_type_is_unique() {
        let unique: HashSet<ObjectType> = ObjectType::ALL.into_iter().collect();
        assert_eq!(unique.len(), ObjectType::ALL.len());
    }
}
