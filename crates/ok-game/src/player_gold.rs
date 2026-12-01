//! Порт `PlayerGoldControl` (`toniarts.openkeeper.game.controller.player`).
//!
//! Java-контроллер хранит ссылку на `Keeper`; в Rust владение остаётся у
//! вызывающего кода, поэтому методы принимают `&mut Keeper`, как и
//! `PlayerManaControl`. Логика, ограничения и уведомления повторяют оригинал.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::sync::{Arc, Mutex};

use crate::keeper::Keeper;
use crate::room::{IRoomController, ObjectType};

/// Порт `PlayerGoldListener`.
pub trait PlayerGoldListener: Send {
    /// Порт `onGoldChange`.
    fn on_gold_change(&mut self, keeper_id: i16, gold: i32);
}

/// Ссылка на слушателя: Java хранит объект, Rust — разделяемую ссылку,
/// чтобы `remove_listener` мог найти его по идентичности.
pub type PlayerGoldListenerRef = Arc<Mutex<dyn PlayerGoldListener>>;

/// Порт `PlayerGoldControl`.
#[derive(Default)]
pub struct PlayerGoldControl {
    gold_max: i32,
    listeners: Vec<PlayerGoldListenerRef>,
}

impl PlayerGoldControl {
    /// Порт конструктора `PlayerGoldControl(Keeper)`.
    ///
    /// Ссылка на `Keeper` в Rust не сохраняется: владение внешнее, поэтому
    /// конструктор не принимает аргументов.
    pub fn new() -> Self {
        Self::default()
    }

    /// Порт `addGold`: отрицательные значения игнорируются, золото не
    /// превышает `goldMax`, а добытое золото растёт на всю запрошенную сумму.
    pub fn add_gold(&mut self, keeper: &mut Keeper, value: i32) {
        if value < 0 {
            return;
        }

        // Java int-арифметика переполняется по модулю 2^32; повторяем.
        keeper.set_gold(keeper.gold().wrapping_add(value).min(self.gold_max));
        keeper.set_gold_mined(keeper.gold_mined().wrapping_add(value));
        self.update_listeners(keeper);
    }

    /// Порт `subGold`: списывает только положительную сумму, если золота
    /// достаточно.
    pub fn sub_gold(&mut self, keeper: &mut Keeper, value: i32) -> bool {
        if keeper.gold() >= value && value > 0 {
            keeper.set_gold(keeper.gold() - value);
            self.update_listeners(keeper);
            return true;
        }
        false
    }

    fn update_listeners(&self, keeper: &Keeper) {
        let keeper_id = keeper.id();
        let gold = keeper.gold();

        for listener in &self.listeners {
            listener
                .lock()
                .expect("player gold listener mutex poisoned")
                .on_gold_change(keeper_id, gold);
        }
    }

    /// Порт `addListener`.
    pub fn add_listener(&mut self, listener: PlayerGoldListenerRef) {
        self.listeners.push(listener);
    }

    /// Порт `removeListener`: удаляет первое вхождение, как `ArrayList.remove`.
    pub fn remove_listener(&mut self, listener: &PlayerGoldListenerRef) {
        if let Some(index) = self
            .listeners
            .iter()
            .position(|current| Arc::ptr_eq(current, listener))
        {
            self.listeners.remove(index);
        }
    }

    /// Порт `setGoldMax`.
    pub fn set_gold_max(&mut self, gold_max: i32) {
        self.gold_max = gold_max;
    }

    /// Порт `getGoldMax`.
    pub fn gold_max(&self) -> i32 {
        self.gold_max
    }

    /// Порт `isFullCapacity`.
    pub fn is_full_capacity(&self, keeper: &Keeper) -> bool {
        keeper.gold() >= self.gold_max
    }

    /// Порт `onBuild`: вместимость добавляет `GameWorldController`.
    pub fn on_build(&mut self, _keeper: &mut Keeper, _room: &dyn IRoomController) {
        // В оригинале пусто.
    }

    /// Порт `onCaptured`: золотая комната приносит свою вместимость и
    /// хранящееся в ней золото. Это золото не считается добытым.
    pub fn on_captured(&mut self, keeper: &mut Keeper, room: &dyn IRoomController) {
        if room.can_store_gold() {
            self.gold_max = self
                .gold_max
                .wrapping_add(room.get_max_capacity(ObjectType::Gold));
            keeper.set_gold(
                keeper
                    .gold()
                    .wrapping_add(room.get_used_capacity(ObjectType::Gold))
                    .min(self.gold_max),
            );
            self.update_listeners(keeper);
        }
    }

    /// Порт `onCapturedByEnemy`: враг забирает вместимость и золото комнаты.
    pub fn on_captured_by_enemy(&mut self, keeper: &mut Keeper, room: &dyn IRoomController) {
        if room.can_store_gold() {
            self.gold_max = self
                .gold_max
                .wrapping_sub(room.get_max_capacity(ObjectType::Gold));
            keeper.set_gold(
                keeper
                    .gold()
                    .wrapping_sub(room.get_used_capacity(ObjectType::Gold))
                    .max(0),
            );
            self.update_listeners(keeper);
        }
    }

    /// Порт `onSold`: вместимость и золото забирает `GameWorldController`.
    pub fn on_sold(&mut self, _keeper: &mut Keeper, _room: &dyn IRoomController) {
        // В оригинале пусто.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keeper::{Keeper, KEEPER1_ID};

    #[derive(Default)]
    struct RecordingListener {
        calls: Vec<(i16, i32)>,
    }

    impl PlayerGoldListener for RecordingListener {
        fn on_gold_change(&mut self, keeper_id: i16, gold: i32) {
            self.calls.push((keeper_id, gold));
        }
    }

    #[derive(Default)]
    struct FakeRoom {
        can_store_gold: bool,
        max_gold: i32,
        used_gold: i32,
    }

    impl IRoomController for FakeRoom {
        fn can_store_gold(&self) -> bool {
            self.can_store_gold
        }

        fn get_max_capacity(&self, object_type: ObjectType) -> i32 {
            if object_type == ObjectType::Gold {
                self.max_gold
            } else {
                0
            }
        }

        fn get_used_capacity(&self, object_type: ObjectType) -> i32 {
            if object_type == ObjectType::Gold {
                self.used_gold
            } else {
                0
            }
        }
    }

    fn gold_room(max_gold: i32, used_gold: i32) -> FakeRoom {
        FakeRoom {
            can_store_gold: true,
            max_gold,
            used_gold,
        }
    }

    #[test]
    fn add_gold_clamps_to_max_and_tracks_mined_income() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerGoldControl::new();
        control.set_gold_max(100);

        // Отрицательное значение игнорируется полностью.
        control.add_gold(&mut keeper, -50);
        assert_eq!(keeper.gold(), 0);
        assert_eq!(keeper.gold_mined(), 0);

        control.add_gold(&mut keeper, 30);
        assert_eq!(keeper.gold(), 30);
        assert_eq!(keeper.gold_mined(), 30);

        // Сверх вместимости золото не растёт, но добытое — растёт.
        control.add_gold(&mut keeper, 90);
        assert_eq!(keeper.gold(), 100);
        assert_eq!(keeper.gold_mined(), 120);
    }

    #[test]
    fn add_gold_with_zero_capacity_keeps_gold_at_zero() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerGoldControl::new();

        control.add_gold(&mut keeper, 25);
        assert_eq!(keeper.gold(), 0);
        assert_eq!(keeper.gold_mined(), 25);
    }

    #[test]
    fn sub_gold_requires_positive_value_and_enough_gold() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerGoldControl::new();
        control.set_gold_max(100);
        control.add_gold(&mut keeper, 50);

        assert!(!control.sub_gold(&mut keeper, 0));
        assert!(!control.sub_gold(&mut keeper, -10));
        assert!(!control.sub_gold(&mut keeper, 51));
        assert_eq!(keeper.gold(), 50);

        assert!(control.sub_gold(&mut keeper, 20));
        assert_eq!(keeper.gold(), 30);

        // Можно потратить ровно всё золото.
        assert!(control.sub_gold(&mut keeper, 30));
        assert_eq!(keeper.gold(), 0);
    }

    #[test]
    fn full_capacity_uses_current_gold() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerGoldControl::new();
        assert!(control.is_full_capacity(&keeper)); // 0 >= 0

        control.set_gold_max(10);
        assert!(!control.is_full_capacity(&keeper));

        control.add_gold(&mut keeper, 10);
        assert!(control.is_full_capacity(&keeper));
    }

    #[test]
    fn listeners_receive_changes_and_removal_works() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerGoldControl::new();
        control.set_gold_max(100);

        let first_recording = Arc::new(Mutex::new(RecordingListener::default()));
        let second_recording = Arc::new(Mutex::new(RecordingListener::default()));
        let first: PlayerGoldListenerRef = first_recording.clone();
        let second: PlayerGoldListenerRef = second_recording.clone();
        control.add_listener(first.clone());
        control.add_listener(second.clone());

        control.add_gold(&mut keeper, 10);
        control.sub_gold(&mut keeper, 5);

        assert_eq!(
            first_recording.lock().unwrap().calls,
            vec![(KEEPER1_ID, 10), (KEEPER1_ID, 5)]
        );

        control.remove_listener(&first);
        control.add_gold(&mut keeper, 1);

        assert_eq!(first_recording.lock().unwrap().calls.len(), 2);
        assert_eq!(second_recording.lock().unwrap().calls.len(), 3);
    }

    #[test]
    fn captured_room_adds_capacity_and_stored_gold() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerGoldControl::new();
        let listener = Arc::new(Mutex::new(RecordingListener::default()));
        let listener_ref: PlayerGoldListenerRef = listener.clone();
        control.add_listener(listener_ref);

        // 10 золота уже есть, комната даёт вместимость 100 и 40 золота.
        control.set_gold_max(10);
        keeper.set_gold(10);

        control.on_captured(&mut keeper, &gold_room(100, 40));

        assert_eq!(control.gold_max(), 110);
        assert_eq!(keeper.gold(), 50);
        // Захваченное золото не считается добытым.
        assert_eq!(keeper.gold_mined(), 0);
        assert_eq!(listener.lock().unwrap().calls, vec![(KEEPER1_ID, 50)]);
    }

    #[test]
    fn captured_room_not_storing_gold_changes_nothing() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerGoldControl::new();
        let listener = Arc::new(Mutex::new(RecordingListener::default()));
        let listener_ref: PlayerGoldListenerRef = listener.clone();
        control.add_listener(listener_ref);

        keeper.set_gold(10);
        let room = FakeRoom {
            can_store_gold: false,
            max_gold: 100,
            used_gold: 40,
        };
        control.on_captured(&mut keeper, &room);

        assert_eq!(control.gold_max(), 0);
        assert_eq!(keeper.gold(), 10);
        assert!(listener.lock().unwrap().calls.is_empty());
    }

    #[test]
    fn enemy_capture_removes_capacity_and_gold_but_not_below_zero() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerGoldControl::new();
        control.set_gold_max(200);
        keeper.set_gold(30);

        control.on_captured_by_enemy(&mut keeper, &gold_room(50, 20));
        assert_eq!(control.gold_max(), 150);
        assert_eq!(keeper.gold(), 10);

        // Золота в комнате больше, чем у игрока: остаётся 0.
        control.on_captured_by_enemy(&mut keeper, &gold_room(50, 100));
        assert_eq!(control.gold_max(), 100);
        assert_eq!(keeper.gold(), 0);
    }

    #[test]
    fn build_and_sell_callbacks_are_no_ops() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerGoldControl::new();
        let listener = Arc::new(Mutex::new(RecordingListener::default()));
        let listener_ref: PlayerGoldListenerRef = listener.clone();
        control.add_listener(listener_ref);

        keeper.set_gold(10);
        let room = gold_room(100, 40);
        control.on_build(&mut keeper, &room);
        control.on_sold(&mut keeper, &room);

        assert_eq!(control.gold_max(), 0);
        assert_eq!(keeper.gold(), 10);
        assert!(listener.lock().unwrap().calls.is_empty());
    }
}
