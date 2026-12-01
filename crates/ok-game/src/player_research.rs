//! Порт `PlayerResearchControl` (`toniarts.openkeeper.game.controller.player`).
//!
//! Решение о размещении книги принимает вызывающий код (в Java — задача
//! `Research`). Открытие/улучшение предмета приходит отдельно от хранилища.
//!
//! Оригинал: Copyright (C) 2014-2019 OpenKeeper, GPL-3.0-or-later.

use std::sync::{Arc, Mutex};

use ok_assets::kwd::variables::{ResearchOrder, ResearchOrderType};

use crate::keeper::Keeper;
use crate::researchable::{ResearchableEntity, ResearchableType};

/// Срез `PlayerResearchableEntityListener`, используемый этим контроллером.
pub trait PlayerResearchListener: Send {
    fn on_research_status_changed(&mut self, keeper_id: i16, entity: &ResearchableEntity);
}

pub type PlayerResearchListenerRef = Arc<Mutex<dyn PlayerResearchListener>>;

/// Порт `PlayerResearchControl`. Состоянием игрока и таблицей KWD владеет вызывающий код.
#[derive(Default)]
pub struct PlayerResearchControl {
    listeners: Vec<PlayerResearchListenerRef>,
}

impl PlayerResearchControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// Выбирает цель после заполнения списков доступных предметов игрока.
    pub fn initialize(&self, keeper: &mut Keeper, order: &[ResearchOrder]) {
        set_next_research_target(keeper, order);
    }

    pub fn is_anything_to_research(&self, keeper: &Keeper) -> bool {
        keeper.current_research().is_some()
    }

    /// Добавляет очки. Возвращает готовый результат при каждом достижении
    /// порога, но не завершает исследование: книге ещё может не найтись места.
    ///
    /// # Panics
    /// Если текущей цели нет (как и `research` в Java).
    pub fn research<'a>(
        &self,
        keeper: &'a mut Keeper,
        order: &[ResearchOrder],
        amount: i32,
    ) -> Option<&'a ResearchableEntity> {
        let keeper_id = keeper.id();
        let entity = keeper
            .current_research_mut()
            .expect("research requires a current target");
        let points = Self::get_research_points(order, entity);
        let progress = entity.research().wrapping_add(amount);
        entity.set_research(progress);
        if progress >= points {
            return Some(entity);
        }

        for listener in &self.listeners {
            listener
                .lock()
                .expect("player research listener mutex poisoned")
                .on_research_status_changed(keeper_id, entity);
        }
        None
    }

    /// После размещения книги сбрасывает очки и выбирает следующую цель.
    /// Открытие и улучшение здесь не отмечаются: их сообщит хранилище.
    ///
    /// # Panics
    /// Если текущей цели нет, как и в Java.
    pub fn complete_research(&self, keeper: &mut Keeper, order: &[ResearchOrder]) {
        keeper
            .current_research_mut()
            .expect("complete research requires a current target")
            .set_research(0);
        set_next_research_target(keeper, order);
    }

    /// Берёт очки из первой совпавшей записи KWD, а не из каталога предметов.
    pub fn get_research_points(order: &[ResearchOrder], entity: &ResearchableEntity) -> i32 {
        order
            .iter()
            .find(|step| {
                step.type_id == i32::from(entity.id())
                    && researchable_type(step) == entity.researchable_type()
            })
            .map_or(i32::MAX, |step| step.research_points)
    }

    pub fn add_listener(&mut self, listener: PlayerResearchListenerRef) {
        self.listeners.push(listener);
    }

    pub fn remove_listener(&mut self, listener: &PlayerResearchListenerRef) {
        if let Some(index) = self
            .listeners
            .iter()
            .position(|current| Arc::ptr_eq(current, listener))
        {
            self.listeners.remove(index);
        }
    }
}

fn researchable_type(step: &ResearchOrder) -> Option<ResearchableType> {
    Some(match step.order_type()? {
        ResearchOrderType::Room => ResearchableType::Room,
        ResearchOrderType::Door => ResearchableType::Door,
        ResearchOrderType::Trap => ResearchableType::Trap,
        ResearchOrderType::Spell => ResearchableType::Spell,
    })
}

fn set_next_research_target(keeper: &mut Keeper, order: &[ResearchOrder]) {
    let keeper_state: &Keeper = keeper;
    let current = keeper_state.current_research();
    let candidates = || {
        order.iter().filter_map(move |step| {
            let kind = researchable_type(step)?;
            keeper_state
                .available_researchables(kind)
                .iter()
                .find(|entity| i32::from(entity.id()) == step.type_id)
                .map(|entity| (kind, entity))
        })
    };

    // При выборе считаем, что эффект предыдущей книги уже получен, даже
    // если флаги ещё не обновились. Неоткрытое заклинание при этом уже может
    // стать целью улучшения; открытая текущая цель второй раз не улучшается.
    let is_discovered =
        |entity: &ResearchableEntity| entity.is_discovered() || Some(entity) == current;
    let next = candidates()
        .find(|(_, entity)| !is_discovered(entity))
        .or_else(|| {
            candidates().find(|(_, entity)| {
                entity.is_upgradedable()
                    && is_discovered(entity)
                    && !(entity.is_upgraded() || (entity.is_discovered() && Some(*entity) == current))
            })
        })
        .map(|(kind, entity)| (kind, entity.id()));
    keeper.set_current_research(next);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(kind: ResearchOrderType, type_id: i32, research_points: i32) -> ResearchOrder {
        ResearchOrder {
            r#type: kind as i32,
            type_id,
            research_points,
        }
    }

    #[test]
    fn only_spell_can_be_queued_again_before_its_discovery_flag_updates() {
        let order = [step(ResearchOrderType::Spell, 6, 2)];
        let mut keeper = Keeper::default();
        keeper.add_available_researchable(ResearchableEntity::player_spell(6, false));
        let control = PlayerResearchControl::new();
        control.initialize(&mut keeper, &order);
        assert!(control.research(&mut keeper, &order, 2).is_some());
        control.complete_research(&mut keeper, &order);

        let current = keeper.current_research().unwrap();
        assert_eq!(current.id(), 6);
        assert_eq!(current.research(), 0);
        assert!(!current.is_discovered());
        keeper
            .available_researchable_mut(ResearchableType::Spell, 6)
            .unwrap()
            .set_discovered(true);
        assert!(keeper.current_research().unwrap().is_discovered());

        assert!(control.research(&mut keeper, &order, 2).is_some());
        control.complete_research(&mut keeper, &order);
        assert!(!control.is_anything_to_research(&keeper));
        assert!(!keeper.available_spells()[0].is_upgraded());
    }

    #[test]
    fn removed_item_stays_current_without_sharing_progress_with_its_replacement() {
        let order = [step(ResearchOrderType::Room, 3, 3)];
        let mut keeper = Keeper::default();
        keeper.add_available_researchable(ResearchableEntity::new(3, ResearchableType::Room));
        let control = PlayerResearchControl::new();
        control.initialize(&mut keeper, &order);
        assert!(control.research(&mut keeper, &order, 2).is_none());
        assert!(keeper.remove_available_researchable(ResearchableType::Room, 3));
        assert!(keeper.add_available_researchable(ResearchableEntity::new(3, ResearchableType::Room)));

        let completed = control.research(&mut keeper, &order, 1).unwrap();
        assert_eq!(completed.research(), 3);
        assert_eq!(keeper.available_rooms()[0].research(), 0);
        control.complete_research(&mut keeper, &order);
        assert!(!control.is_anything_to_research(&keeper));

        // Как в Java, при следующем initialize прежняя цель уже не исключается.
        control.initialize(&mut keeper, &order);
        assert!(control.is_anything_to_research(&keeper));
    }

    #[test]
    fn thresholds_preserve_int_ids_and_java_int_overflow() {
        let order = [
            step(ResearchOrderType::Door, 65_539, 1),
            step(ResearchOrderType::Room, 3, 1),
            step(ResearchOrderType::Door, 3, i32::MAX - 1),
        ];
        let mut keeper = Keeper::default();
        let door = ResearchableEntity::new(3, ResearchableType::Door);
        let unlisted = ResearchableEntity::new(5, ResearchableType::Trap);
        assert_eq!(
            PlayerResearchControl::get_research_points(&order, &door),
            i32::MAX - 1
        );
        assert_eq!(
            PlayerResearchControl::get_research_points(&order, &unlisted),
            i32::MAX
        );

        keeper.add_available_researchable(door);
        keeper.add_available_researchable(unlisted);
        let control = PlayerResearchControl::new();
        control.initialize(&mut keeper, &order);
        assert_eq!(
            control
                .research(&mut keeper, &order, i32::MAX)
                .unwrap()
                .research(),
            i32::MAX
        );
        assert!(control.research(&mut keeper, &order, 1).is_none());
        assert_eq!(keeper.current_research().unwrap().research(), i32::MIN);
    }
}
