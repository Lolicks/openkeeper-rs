//! Интеграционная проверка `PlayerGoldControl` и `PlayerStatsControl`
//! на реальных данных Alcatraz.
//!
//! Оригиналы: `toniarts.openkeeper.game.controller.player.PlayerGoldControl`,
//! `PlayerStatsControl`, Copyright (C) 2014-2016 OpenKeeper, GPL-3.0-or-later.

mod common;

use ok_game::keeper::{Keeper, KEEPER1_ID};
use ok_game::player_gold::PlayerGoldControl;
use ok_game::player_stats::PlayerStatsControl;

#[test]
fn alcatraz_keeper_gold_flow() {
    let Some((kwd, _config)) = common::load_alcatraz() else {
        return;
    };
    let player = kwd
        .players
        .as_ref()
        .expect("Players.kld must be loaded")
        .get(&(KEEPER1_ID as u8))
        .expect("Keeper 1 must exist");
    let mut keeper = Keeper::from_player(player);
    let mut control = PlayerGoldControl::new();

    // Вместимость в игре задаёт GameWorldController по комнатам; здесь
    // проверяем те же ограничения, что и в Java-контроллере.
    control.set_gold_max(300);

    control.add_gold(&mut keeper, 100);
    assert_eq!(keeper.gold(), 100);
    assert_eq!(keeper.gold_mined(), 100);

    control.add_gold(&mut keeper, 250);
    assert_eq!(keeper.gold(), 300);
    assert_eq!(keeper.gold_mined(), 350);

    assert!(control.sub_gold(&mut keeper, 300));
    assert_eq!(keeper.gold(), 0);
    assert!(!control.sub_gold(&mut keeper, 1));
}

#[test]
fn alcatraz_stats_use_creature_ids() {
    let Some((kwd, _config)) = common::load_alcatraz() else {
        return;
    };
    let creatures = kwd
        .creatures
        .as_ref()
        .expect("Creatures.kld must be loaded");
    assert!(creatures.len() >= 2, "Alcatraz must reference creatures");

    let mut values = creatures.values();
    let first = values.next().expect("first creature").clone();
    let second = values.next().expect("second creature").clone();
    assert_ne!(first.creature_id, second.creature_id);

    let mut stats = PlayerStatsControl::new();
    stats.creature_slapped(&first);
    stats.creature_picked_up(&second);
    stats.creature_dropped(&first);
    stats.pay_day();

    // Java `Creature.equals` сравнивает только `creatureId`, поэтому копия
    // объекта с тем же id попадает в тот же ключ.
    let first_copy = first.clone();
    assert!(stats.has_slapped_creature(&first_copy));
    assert!(stats.has_dropped_creature(&first_copy));
    assert!(!stats.has_picked_up_creature(&first_copy));
    assert!(stats.has_picked_up_creature(&second));
    assert_eq!(stats.pay_days(), 1);
}
