//! Порт `PlayerStatsControl` (`toniarts.openkeeper.game.controller.player`).
//!
//! В Java ключ карт — `Creature`, у которого `equals`/`hashCode` определены
//! по `creatureId`. В Rust ключом служит тот же id, поэтому поведение
//! совпадает: разные объекты с одинаковым id — один и тот же ключ.
//!
//! Оригинал: Copyright (C) 2014-2016 OpenKeeper, GPL-3.0-or-later.

use std::collections::HashMap;

use ok_assets::kwd::creatures::Creature;

/// Порт `PlayerStatsControl`.
#[derive(Debug, Clone, Default)]
pub struct PlayerStatsControl {
    pay_days: i32,
    slaps_map: HashMap<u8, i32>,
    pick_ups_map: HashMap<u8, i32>,
    drops_map: HashMap<u8, i32>,
}

impl PlayerStatsControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// Порт `hasSlapped()`.
    pub fn has_slapped(&self) -> bool {
        !self.slaps_map.is_empty()
    }

    /// Порт `hasSlapped(Creature)`.
    pub fn has_slapped_creature(&self, creature: &Creature) -> bool {
        self.slaps_map.contains_key(&creature.creature_id)
    }

    /// Порт `payDay`: считает день выплаты игрока.
    pub fn pay_day(&mut self) {
        // Java int переполняется по модулю 2^32; повторяем.
        self.pay_days = self.pay_days.wrapping_add(1);
    }

    /// Порт `getPayDays`.
    pub fn pay_days(&self) -> i32 {
        self.pay_days
    }

    /// Порт `creatureSlapped`.
    pub fn creature_slapped(&mut self, creature: &Creature) {
        self.creature_slapped_id(creature.creature_id);
    }

    /// `creatureSlapped` без загруженного `Creature` — для мирового состояния.
    pub fn creature_slapped_id(&mut self, creature_id: u8) {
        let count = self.slaps_map.get(&creature_id).copied().unwrap_or(0);
        // Java `Integer` тоже переполняется при инкременте.
        self.slaps_map.insert(creature_id, count.wrapping_add(1));
    }

    /// Сколько раз существо получало шлепок у этого игрока.
    pub fn slap_count(&self, creature_id: u8) -> i32 {
        self.slaps_map.get(&creature_id).copied().unwrap_or(0)
    }

    /// Порт `hasPickedUp()`.
    pub fn has_picked_up(&self) -> bool {
        !self.pick_ups_map.is_empty()
    }

    /// Порт `hasPickedUp(Creature)`.
    pub fn has_picked_up_creature(&self, creature: &Creature) -> bool {
        self.pick_ups_map.contains_key(&creature.creature_id)
    }

    /// Порт `creaturePickedUp`.
    pub fn creature_picked_up(&mut self, creature: &Creature) {
        self.creature_picked_up_id(creature.creature_id);
    }

    /// `creaturePickedUp` без загруженного `Creature` — как `creature_slapped_id`.
    pub fn creature_picked_up_id(&mut self, creature_id: u8) {
        let count = self.pick_ups_map.get(&creature_id).copied().unwrap_or(0);
        self.pick_ups_map.insert(creature_id, count.wrapping_add(1));
    }

    /// Порт `hasDropped()`.
    pub fn has_dropped(&self) -> bool {
        !self.drops_map.is_empty()
    }

    /// Порт `hasDropped(Creature)`.
    pub fn has_dropped_creature(&self, creature: &Creature) -> bool {
        self.drops_map.contains_key(&creature.creature_id)
    }

    /// Порт `creatureDropped`.
    pub fn creature_dropped(&mut self, creature: &Creature) {
        self.creature_dropped_id(creature.creature_id);
    }

    /// `creatureDropped` без загруженного `Creature`.
    pub fn creature_dropped_id(&mut self, creature_id: u8) {
        let count = self.drops_map.get(&creature_id).copied().unwrap_or(0);
        self.drops_map.insert(creature_id, count.wrapping_add(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creature(id: u8) -> Creature {
        Creature {
            creature_id: id,
            ..Creature::default()
        }
    }

    #[test]
    fn pay_days_start_at_zero_and_increment() {
        let mut stats = PlayerStatsControl::new();
        assert_eq!(stats.pay_days(), 0);

        stats.pay_day();
        stats.pay_day();
        assert_eq!(stats.pay_days(), 2);
    }

    #[test]
    fn slap_pickup_and_drop_maps_are_independent() {
        let mut stats = PlayerStatsControl::new();
        let imp = creature(3);

        assert!(!stats.has_slapped());
        assert!(!stats.has_slapped_creature(&imp));
        assert!(!stats.has_picked_up());
        assert!(!stats.has_picked_up_creature(&imp));
        assert!(!stats.has_dropped());
        assert!(!stats.has_dropped_creature(&imp));

        stats.creature_slapped(&imp);
        assert!(stats.has_slapped());
        assert!(stats.has_slapped_creature(&imp));
        assert!(!stats.has_picked_up());
        assert!(!stats.has_dropped());

        stats.creature_picked_up(&imp);
        assert!(stats.has_picked_up());
        assert!(stats.has_picked_up_creature(&imp));
        assert!(!stats.has_dropped());

        stats.creature_dropped(&imp);
        assert!(stats.has_dropped());
        assert!(stats.has_dropped_creature(&imp));
    }

    #[test]
    fn creature_identity_uses_creature_id() {
        let mut stats = PlayerStatsControl::new();
        let imp = creature(3);
        // Java `Creature.equals` сравнивает только `creatureId`, поэтому
        // другой объект с тем же id — тот же ключ.
        let same_imp = creature(3);
        let other = creature(4);

        stats.creature_slapped(&imp);
        assert!(stats.has_slapped_creature(&same_imp));
        assert!(!stats.has_slapped_creature(&other));

        // Повторный слэп увеличивает счётчик того же ключа, а не создаёт
        // второй. Проверяем через отсутствие новых ключей у другого id.
        stats.creature_slapped(&same_imp);
        stats.creature_slapped(&other);
        assert!(stats.has_slapped_creature(&imp));
        assert!(stats.has_slapped_creature(&other));
    }
}
