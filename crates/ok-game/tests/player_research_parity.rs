//! То же наблюдаемое поведение проверяет Java-тест в `.github/parity`.

use std::sync::{Arc, Mutex};

use ok_assets::kwd::variables::{ResearchOrder, ResearchOrderType};
use ok_game::player_research::{PlayerResearchListener, PlayerResearchListenerRef};
use ok_game::researchable::{ResearchableEntity, ResearchableType};
use ok_game::{Keeper, PlayerResearchControl};

fn snapshot(entity: Option<&ResearchableEntity>) -> String {
    match entity {
        Some(entity) => format!(
            "{}:{}:{}:{}:{}",
            entity.researchable_type().unwrap(),
            entity.id(),
            entity.research(),
            entity.is_discovered(),
            entity.is_upgraded(),
        ),
        None => "-".into(),
    }
}

struct TraceListener(Arc<Mutex<Vec<String>>>);

impl PlayerResearchListener for TraceListener {
    fn on_research_status_changed(&mut self, keeper_id: i16, entity: &ResearchableEntity) {
        self.0
            .lock()
            .unwrap()
            .push(format!("progress {keeper_id} {}", snapshot(Some(entity))));
    }
}

#[test]
fn matches_player_research_trace() {
    use ResearchableType::{Door, Room, Spell, Trap};

    let order = [
        (99, 2, 1),                                // неизвестный тип
        (ResearchOrderType::Spell as i32, 65_545, 1), // не short: это не id 9
        (ResearchOrderType::Spell as i32, 44, 1),     // недоступен игроку
        (ResearchOrderType::Spell as i32, 8, 10),
        (ResearchOrderType::Spell as i32, 9, 4),
        (ResearchOrderType::Door as i32, 2, 3),
        (ResearchOrderType::Room as i32, 2, 2),
        (ResearchOrderType::Trap as i32, 5, 2),
        (ResearchOrderType::Spell as i32, 9, 90), // первая совпавшая запись задаёт порог
    ]
    .map(|(kind, type_id, research_points)| ResearchOrder {
        r#type: kind,
        type_id,
        research_points,
    });
    let mut keeper = Keeper::with_ai(false, 3);
    let unlisted = ResearchableEntity::new(3, Room);
    for entity in [
        ResearchableEntity::player_spell(9, false),
        ResearchableEntity::player_spell(8, true),
        ResearchableEntity::new(2, Room),
        ResearchableEntity::new(2, Door),
        ResearchableEntity::new(5, Trap),
        unlisted.clone(),
    ] {
        assert!(keeper.add_available_researchable(entity));
    }

    let trace = Arc::new(Mutex::new(vec![format!(
        "unlisted {}",
        PlayerResearchControl::get_research_points(&order, &unlisted)
    )]));
    let record = |event: &str, entity: Option<&ResearchableEntity>| {
        trace
            .lock()
            .unwrap()
            .push(format!("{event} {}", snapshot(entity)));
    };
    let mut control = PlayerResearchControl::new();
    let listener: PlayerResearchListenerRef = Arc::new(Mutex::new(TraceListener(Arc::clone(&trace))));
    control.add_listener(Arc::clone(&listener));
    control.add_listener(Arc::clone(&listener));
    control.remove_listener(&listener); // первое вхождение, остаётся одно
    control.initialize(&mut keeper, &order);
    record("next", keeper.current_research());
    record("tick", control.research(&mut keeper, &order, 3));

    for (kind, id, points) in [
        (Spell, 9, 1),
        (Door, 2, 3),
        (Room, 2, 2),
        (Trap, 5, 2),
        (Spell, 8, 10),
        (Spell, 9, 4),
    ] {
        record("tick", control.research(&mut keeper, &order, points));
        if kind == Spell && id == 9 && points == 1 {
            // Пока книга не помещается, прогресс продолжает расти.
            record("tick", control.research(&mut keeper, &order, 3));
        }
        control.complete_research(&mut keeper, &order);
        record("next", keeper.current_research());
        let item = keeper.available_researchable_mut(kind, id).unwrap();
        record("reset", Some(item));
        // Эмулируем отложенное событие хранилища, не игровой таск или ECS.
        if item.is_discovered() {
            item.set_upgraded(true);
        } else {
            item.set_discovered(true);
        }
        record("stored", Some(item));
    }

    assert!(!control.is_anything_to_research(&keeper));
    let expected: Vec<&str> = include_str!("fixtures/player_research.trace").lines().collect();
    let trace = trace.lock().unwrap();
    assert_eq!(trace.iter().map(String::as_str).collect::<Vec<_>>(), expected);
}
