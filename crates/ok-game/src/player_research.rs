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

/// Порт `PlayerSpellListener` (часть `PlayerResearchableEntityListener`).
/// Java вызывает `onEntityAdded` и при открытии, и при улучшении.
pub trait PlayerSpellListener: Send {
    fn on_entity_added(&mut self, keeper_id: i16, spell: &ResearchableEntity);
    fn on_entity_removed(&mut self, keeper_id: i16, spell: &ResearchableEntity);
}

pub type PlayerSpellListenerRef = Arc<Mutex<dyn PlayerSpellListener>>;

/// Порт `PlayerSpellControl` (`game/controller/player`).
///
/// Хранит открытие/улучшение заклинаний в списке `Keeper::available_spells`.
/// Состояние исследования живёт в `Keeper`, а книга создаётся в мире
/// (`WorldResearch` / `PlayerSpellbookSystem`): при появлении книги
/// [`on_research_results_added`](Self::on_research_results_added) открывает
/// заклинание, при повторной — улучшает; при исчезновении книги снимается
/// улучшение, затем открытие.
#[derive(Default)]
pub struct PlayerSpellControl {
    listeners: Vec<PlayerSpellListenerRef>,
}

impl PlayerSpellControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// Порт `setSpellDiscovered(KeeperSpell, boolean)`.
    pub fn set_spell_discovered(&self, keeper: &mut Keeper, spell_id: i16, discovered: bool) {
        let keeper_id = keeper.id();
        let Some(spell) = keeper.available_researchable_mut(ResearchableType::Spell, spell_id)
        else {
            return;
        };
        spell.set_discovered(discovered);
        for listener in &self.listeners {
            listener
                .lock()
                .expect("player spell listener mutex poisoned")
                .on_entity_added(keeper_id, spell);
        }
    }

    /// Порт `onResearchResultsAdded`: первая книга открывает заклинание,
    /// следующая — улучшает.
    pub fn on_research_results_added(&self, keeper: &mut Keeper, spell_id: i16) {
        let keeper_id = keeper.id();
        let Some(spell) = keeper.available_researchable_mut(ResearchableType::Spell, spell_id)
        else {
            return;
        };
        if spell.is_discovered() {
            spell.set_upgraded(true);
        } else {
            spell.set_discovered(true);
        }
        for listener in &self.listeners {
            listener
                .lock()
                .expect("player spell listener mutex poisoned")
                .on_entity_added(keeper_id, spell);
        }
    }

    /// Порт `onResearchResultsRemoved`: сначала снимается улучшение, затем
    /// открытие.
    pub fn on_research_results_removed(&self, keeper: &mut Keeper, spell_id: i16) {
        let keeper_id = keeper.id();
        let Some(spell) = keeper.available_researchable_mut(ResearchableType::Spell, spell_id)
        else {
            return;
        };
        if spell.is_upgraded() {
            spell.set_upgraded(false);
        } else {
            spell.set_discovered(false);
        }
        for listener in &self.listeners {
            listener
                .lock()
                .expect("player spell listener mutex poisoned")
                .on_entity_removed(keeper_id, spell);
        }
    }

    /// Порт `isAvailable(KeeperSpell)`.
    pub fn is_available(keeper: &Keeper, spell_id: i16) -> bool {
        keeper
            .available_researchable(ResearchableType::Spell, spell_id)
            .is_some_and(ResearchableEntity::is_discovered)
    }

    pub fn add_listener(&mut self, listener: PlayerSpellListenerRef) {
        self.listeners.push(listener);
    }

    pub fn remove_listener(&mut self, listener: &PlayerSpellListenerRef) {
        if let Some(index) = self
            .listeners
            .iter()
            .position(|current| Arc::ptr_eq(current, listener))
        {
            self.listeners.remove(index);
        }
    }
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
                    && !(entity.is_upgraded()
                        || (entity.is_discovered() && Some(*entity) == current))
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
        assert!(
            keeper.add_available_researchable(ResearchableEntity::new(3, ResearchableType::Room))
        );

        let completed = control.research(&mut keeper, &order, 1).unwrap();
        assert_eq!(completed.research(), 3);
        assert_eq!(keeper.available_rooms()[0].research(), 0);
        control.complete_research(&mut keeper, &order);
        assert!(!control.is_anything_to_research(&keeper));

        // Как в Java, при следующем initialize прежняя цель уже не исключается.
        control.initialize(&mut keeper, &order);
        assert!(control.is_anything_to_research(&keeper));
    }

    /// D-03: `CurrentResearch::Available` обязан разрешаться в тот же элемент,
    /// что лежит в списке игрока, а не в его копию. Тогда прогресс, записанный
    /// через контроллер, список или `current_research`, — одно и то же поле;
    /// после удаления из списка Java удерживает ссылку (`Detached`) до смены
    /// цели, и новый элемент с тем же id начинает с нуля.
    #[test]
    fn available_target_shares_state_with_list_and_detaches_on_removal() {
        let order = [step(ResearchOrderType::Room, 3, 10)];
        let mut keeper = Keeper::default();
        keeper.add_available_researchable(ResearchableEntity::new(3, ResearchableType::Room));
        let control = PlayerResearchControl::new();
        control.initialize(&mut keeper, &order);

        // Available разрешается в элемент списка, а не в копию.
        assert!(std::ptr::eq(
            keeper.current_research().unwrap(),
            &keeper.available_rooms()[0]
        ));

        // Прогресс, добавленный контроллером, виден и через список, и через
        // current_research.
        assert!(control.research(&mut keeper, &order, 4).is_none());
        assert_eq!(keeper.available_rooms()[0].research(), 4);
        assert_eq!(keeper.current_research().unwrap().research(), 4);

        // Запись через список (путь книги/доступности) видна через цель.
        keeper
            .available_researchable_mut(ResearchableType::Room, 3)
            .unwrap()
            .set_research(5);
        assert_eq!(keeper.current_research().unwrap().research(), 5);

        // Запись через current_research попадает в элемент списка.
        keeper.current_research_mut().unwrap().set_research(6);
        assert_eq!(keeper.available_rooms()[0].research(), 6);

        // Как в Java, удаление из списка не сбрасывает цель: тот же объект
        // остаётся текущим вместе с накопленным прогрессом.
        assert!(keeper.remove_available_researchable(ResearchableType::Room, 3));
        assert!(keeper.available_rooms().is_empty());
        assert_eq!(keeper.current_research().unwrap().research(), 6);

        // Дальнейшее исследование продвигает отсоединённую цель, а не
        // добавленную заново запись с тем же id.
        assert!(control.research(&mut keeper, &order, 2).is_none());
        assert_eq!(keeper.current_research().unwrap().research(), 8);
        assert!(
            keeper.add_available_researchable(ResearchableEntity::new(3, ResearchableType::Room))
        );
        assert_eq!(keeper.available_rooms()[0].research(), 0);
        assert_eq!(keeper.current_research().unwrap().research(), 8);

        // complete_research сбрасывает отсоединённую цель; как в Java, новая
        // запись равна прежней цели (id и тип), поэтому второй раз не выбирается.
        control.complete_research(&mut keeper, &order);
        assert!(!control.is_anything_to_research(&keeper));
        assert_eq!(keeper.available_rooms()[0].research(), 0);

        // После повторного initialize список снова становится источником цели.
        control.initialize(&mut keeper, &order);
        let current = keeper.current_research().unwrap();
        assert_eq!(current.id(), 3);
        assert_eq!(current.research(), 0);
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

    struct SpellRecorder(Vec<String>);

    impl PlayerSpellListener for SpellRecorder {
        fn on_entity_added(&mut self, keeper_id: i16, spell: &ResearchableEntity) {
            self.0.push(format!("added {keeper_id} {}", spell.id()));
        }

        fn on_entity_removed(&mut self, keeper_id: i16, spell: &ResearchableEntity) {
            self.0.push(format!("removed {keeper_id} {}", spell.id()));
        }
    }

    #[test]
    fn spellbook_discovers_upgrades_and_removes_books() {
        let mut keeper = Keeper::with_ai(false, 3);
        keeper.add_available_researchable(ResearchableEntity::player_spell(8, false));
        let mut control = PlayerSpellControl::new();
        let recorder = Arc::new(Mutex::new(SpellRecorder(Vec::new())));
        control.add_listener(recorder.clone());

        control.on_research_results_added(&mut keeper, 8);
        let spell = keeper
            .available_researchable(ResearchableType::Spell, 8)
            .unwrap();
        assert!(spell.is_discovered());
        assert!(!spell.is_upgraded());
        assert!(PlayerSpellControl::is_available(&keeper, 8));

        control.on_research_results_added(&mut keeper, 8);
        let spell = keeper
            .available_researchable(ResearchableType::Spell, 8)
            .unwrap();
        assert!(spell.is_discovered());
        assert!(spell.is_upgraded());

        control.on_research_results_removed(&mut keeper, 8);
        let spell = keeper
            .available_researchable(ResearchableType::Spell, 8)
            .unwrap();
        assert!(spell.is_discovered());
        assert!(!spell.is_upgraded());

        control.on_research_results_removed(&mut keeper, 8);
        let spell = keeper
            .available_researchable(ResearchableType::Spell, 8)
            .unwrap();
        assert!(!spell.is_discovered());
        assert!(!spell.is_upgraded());
        assert!(!PlayerSpellControl::is_available(&keeper, 8));

        control.set_spell_discovered(&mut keeper, 8, true);
        assert!(PlayerSpellControl::is_available(&keeper, 8));

        // Неизвестный id ничего не меняет и не уведомляет.
        control.on_research_results_added(&mut keeper, 99);
        control.set_spell_discovered(&mut keeper, 99, true);

        assert_eq!(
            recorder.lock().unwrap().0,
            vec![
                "added 3 8",
                "added 3 8",
                "removed 3 8",
                "removed 3 8",
                "added 3 8",
            ]
        );
    }
}
