//! Порт `PlayerManaControl` (`toniarts.openkeeper.game.controller.player`).
//!
//! Java-контроллер хранит ссылку на `Keeper`; в Rust владение остаётся у
//! вызывающего кода, поэтому методы принимают `&mut Keeper`. Так несколько
//! контроллеров игрока смогут работать с одним `Keeper` без `Rc<RefCell<_>>`.
//!
//! Оригинал: Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use ok_assets::kwd::variables::{MiscType, MiscVariable};

use crate::keeper::Keeper;

/// Порт `PlayerManaListener`.
pub trait PlayerManaListener: Send {
    /// Порт `onManaChange`.
    fn on_mana_change(&mut self, keeper_id: i16, mana: i32, mana_loose: i32, mana_gain: i32);
}

/// Ссылка на слушателя: Java хранит объект, Rust — разделяемую ссылку,
/// чтобы `removeListener` мог найти его по идентичности.
pub type PlayerManaListenerRef = Arc<Mutex<dyn PlayerManaListener>>;

/// Порт `PlayerManaControl`.
pub struct PlayerManaControl {
    listeners: Vec<PlayerManaListenerRef>,
}

impl PlayerManaControl {
    /// Порт конструктора `PlayerManaControl(Keeper, Map<MiscType, MiscVariable>)`:
    /// выставляет `maxMana` из `MAXIMUM_MANA_THRESHOLD`.
    pub fn new(keeper: &mut Keeper, game_settings: &BTreeMap<i32, MiscVariable>) -> Self {
        let max_mana = game_settings
            .get(&MiscType::MaximumManaThreshold.value())
            .expect("MAXIMUM_MANA_THRESHOLD must be defined in level variables")
            .get_value();
        // Java `(int) float` — усечение к нулю.
        keeper.set_max_mana(max_mana as i32);

        Self {
            listeners: Vec::new(),
        }
    }

    /// Порт `updateMana`: запоминает приход/расход, применяет разницу и
    /// уведомляет слушателей.
    pub fn update_mana(&mut self, keeper: &mut Keeper, gain: i32, loose: i32) {
        keeper.set_mana_gain(gain);
        keeper.set_mana_loose(loose);

        // Java int-арифметика переполняется по модулю 2^32; повторяем.
        let delta = keeper.mana_gain().wrapping_sub(keeper.mana_loose());
        self.add_mana(keeper, delta);

        self.update_listeners(keeper);
    }

    /// Порт `addMana`: не опускает ману ниже нуля и не поднимает выше
    /// `maxMana`. Слушатели здесь не уведомляются — это делает `updateMana`.
    pub fn add_mana(&self, keeper: &mut Keeper, value: i32) {
        let value = keeper.mana().wrapping_add(value).max(0);
        keeper.set_mana(value.min(keeper.max_mana()));
    }

    fn update_listeners(&self, keeper: &Keeper) {
        let keeper_id = keeper.id();
        let mana = keeper.mana();
        let mana_loose = keeper.mana_loose();
        let mana_gain = keeper.mana_gain();

        for listener in &self.listeners {
            listener
                .lock()
                .expect("player mana listener mutex poisoned")
                .on_mana_change(keeper_id, mana, mana_loose, mana_gain);
        }
    }

    /// Порт `addListener`.
    pub fn add_listener(&mut self, listener: PlayerManaListenerRef) {
        self.listeners.push(listener);
    }

    /// Порт `removeListener`: удаляет первое вхождение, как `ArrayList.remove`.
    pub fn remove_listener(&mut self, listener: &PlayerManaListenerRef) {
        if let Some(index) = self
            .listeners
            .iter()
            .position(|current| Arc::ptr_eq(current, listener))
        {
            self.listeners.remove(index);
        }
    }

    /// Порт `hasEnoughMana`: учитывает текущую ману, приход и расход.
    pub fn has_enough_mana(&self, keeper: &Keeper, mana_drain: i32) -> bool {
        keeper
            .mana()
            .wrapping_sub(mana_drain)
            .wrapping_add(keeper.mana_gain())
            .wrapping_sub(keeper.mana_loose())
            > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keeper::{Keeper, KEEPER1_ID};

    #[derive(Default)]
    struct RecordingListener {
        calls: Vec<(i16, i32, i32, i32)>,
    }

    impl PlayerManaListener for RecordingListener {
        fn on_mana_change(
            &mut self,
            keeper_id: i16,
            mana: i32,
            mana_loose: i32,
            mana_gain: i32,
        ) {
            self.calls.push((keeper_id, mana, mana_loose, mana_gain));
        }
    }

    fn settings(max_mana: i32) -> BTreeMap<i32, MiscVariable> {
        let mut settings = BTreeMap::new();
        settings.insert(
            MiscType::MaximumManaThreshold.value(),
            MiscVariable::with_raw(
                MiscType::MaximumManaThreshold.value(),
                max_mana,
                0,
                0,
            ),
        );
        settings
    }

    #[test]
    fn constructor_sets_max_mana_from_settings() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        assert_eq!(keeper.max_mana(), 0);

        let _control = PlayerManaControl::new(&mut keeper, &settings(200_000));
        assert_eq!(keeper.max_mana(), 200_000);
    }

    #[test]
    fn add_mana_clamps_to_zero_and_max() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let control = PlayerManaControl::new(&mut keeper, &settings(100));

        control.add_mana(&mut keeper, 50);
        assert_eq!(keeper.mana(), 50);

        control.add_mana(&mut keeper, -100);
        assert_eq!(keeper.mana(), 0);

        control.add_mana(&mut keeper, 1_000);
        assert_eq!(keeper.mana(), 100);
    }

    #[test]
    fn update_mana_applies_delta_and_notifies_listeners() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerManaControl::new(&mut keeper, &settings(100));
        control.add_mana(&mut keeper, 90);

        let listener = Arc::new(Mutex::new(RecordingListener::default()));
        control.add_listener(listener.clone());

        // 90 + 30 - 5 = 115, но максимум 100.
        control.update_mana(&mut keeper, 30, 5);

        assert_eq!(keeper.mana(), 100);
        assert_eq!(keeper.mana_gain(), 30);
        assert_eq!(keeper.mana_loose(), 5);
        assert_eq!(
            listener.lock().unwrap().calls,
            vec![(KEEPER1_ID, 100, 5, 30)]
        );
    }

    #[test]
    fn add_mana_does_not_notify_listeners() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerManaControl::new(&mut keeper, &settings(100));

        let listener = Arc::new(Mutex::new(RecordingListener::default()));
        control.add_listener(listener.clone());

        control.add_mana(&mut keeper, 10);
        assert_eq!(keeper.mana(), 10);
        assert!(listener.lock().unwrap().calls.is_empty());
    }

    #[test]
    fn removed_listener_is_not_notified() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let mut control = PlayerManaControl::new(&mut keeper, &settings(100));

        let first_recording = Arc::new(Mutex::new(RecordingListener::default()));
        let second_recording = Arc::new(Mutex::new(RecordingListener::default()));
        let first: PlayerManaListenerRef = first_recording.clone();
        let second: PlayerManaListenerRef = second_recording.clone();
        control.add_listener(first.clone());
        control.add_listener(second.clone());

        control.remove_listener(&first);
        control.update_mana(&mut keeper, 1, 0);

        assert!(first_recording.lock().unwrap().calls.is_empty());
        assert_eq!(second_recording.lock().unwrap().calls.len(), 1);
    }

    #[test]
    fn has_enough_mana_matches_java_formula() {
        let mut keeper = Keeper::with_ai(false, KEEPER1_ID);
        let control = PlayerManaControl::new(&mut keeper, &settings(100));
        control.add_mana(&mut keeper, 100);
        keeper.set_mana_gain(10);
        keeper.set_mana_loose(5);

        // 100 - 100 + 10 - 5 = 5 > 0.
        assert!(control.has_enough_mana(&keeper, 100));
        // 100 - 105 + 10 - 5 = 0, не больше нуля.
        assert!(!control.has_enough_mana(&keeper, 105));
        // 100 - 106 + 10 - 5 = -1.
        assert!(!control.has_enough_mana(&keeper, 106));
    }
}
