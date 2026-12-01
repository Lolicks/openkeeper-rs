//! Интеграционная проверка порта `Keeper` на игроках Alcatraz.
//!
//! Оригинал: `toniarts.openkeeper.game.data.Keeper`,
//! Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

mod common;

use ok_assets::kwd::catalog::AiType;
use ok_game::keeper::{
    Keeper, GOOD_PLAYER_ID, KEEPER1_ID, KEEPER2_ID, NEUTRAL_PLAYER_ID,
};

#[test]
fn alcatraz_players_match_catalog() {
    let Some((kwd, _config)) = common::load_alcatraz() else {
        return;
    };

    let players = kwd.players.as_ref().expect("Players.kld must be loaded");
    assert_eq!(players.len(), 4);

    let expected = [
        (GOOD_PLAYER_ID, "Good Player", true, 3000),
        (NEUTRAL_PLAYER_ID, "Neutral Player", true, 3000),
        (KEEPER1_ID, "Keeper 1", false, 10000),
        (KEEPER2_ID, "Keeper 2", false, 10000),
    ];

    for (id, name, ai, starting_gold) in expected {
        let player = players
            .get(&(id as u8))
            .unwrap_or_else(|| panic!("player {} must exist", id));
        assert_eq!(player.player_id as i16, id);
        assert_eq!(player.name, name);
        assert_eq!(player.ai, ai);
        assert_eq!(player.starting_gold, starting_gold);
        assert_eq!(player.ai_attributes.ai_type, AiType::MasterKeeper);
    }
}

#[test]
fn alcatraz_keepers_initialize_like_java() {
    let Some((kwd, _config)) = common::load_alcatraz() else {
        return;
    };

    let players = kwd.players.as_ref().expect("Players.kld must be loaded");
    let mut keepers: Vec<Keeper> = players
        .values()
        .map(Keeper::from_player)
        .collect();

    // Порт `GameController.setupPlayers`: киперы идут по порядку id.
    keepers.sort();
    let ids: Vec<i16> = keepers.iter().map(|keeper| keeper.id()).collect();
    assert_eq!(
        ids,
        vec![GOOD_PLAYER_ID, NEUTRAL_PLAYER_ID, KEEPER1_ID, KEEPER2_ID]
    );

    for keeper in &keepers {
        // Java `Keeper(Player)` не копирует `ai` и `aiType` из Player.
        assert!(!keeper.is_ai(), "keeper {} must not be AI initially", keeper.id());
        assert_eq!(keeper.ai_type(), AiType::MasterKeeper);
        assert_eq!(keeper.gold(), 0);
        assert_eq!(keeper.gold_mined(), 0);
        assert_eq!(keeper.mana(), 0);
        assert_eq!(keeper.max_mana(), 0);
        assert!(!keeper.is_destroyed());
        assert!(keeper.player().is_some());
        assert_eq!(keeper.player().unwrap().player_id as i16, keeper.id());
    }

    // Нейтральный игрок не имеет врагов, киперы враждуют друг с другом.
    let neutral = keepers
        .iter()
        .find(|keeper| keeper.id() == NEUTRAL_PLAYER_ID)
        .unwrap();
    assert!(!neutral.is_enemy(GOOD_PLAYER_ID));
    assert!(!neutral.is_enemy(KEEPER1_ID));

    let keeper1 = keepers
        .iter()
        .find(|keeper| keeper.id() == KEEPER1_ID)
        .unwrap();
    assert!(!keeper1.is_enemy(KEEPER1_ID));
    assert!(keeper1.is_enemy(KEEPER2_ID));
    assert!(!keeper1.is_ally(KEEPER2_ID));
}
