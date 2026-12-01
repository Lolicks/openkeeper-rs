//! Интеграционная проверка `PlayerManaControl` на переменных Alcatraz.
//!
//! Оригинал: `toniarts.openkeeper.game.controller.player.PlayerManaControl`,
//! Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.

mod common;

use ok_assets::kwd::variables::MiscType;
use ok_game::keeper::{Keeper, KEEPER1_ID};
use ok_game::player_mana::PlayerManaControl;

#[test]
fn alcatraz_mana_settings_match_original() {
    let Some((kwd, _config)) = common::load_alcatraz() else {
        return;
    };
    let settings = &kwd.vars.variables;

    // MAXIMUM_MANA_THRESHOLD: обычная переменная, значение остаётся целым.
    let threshold = settings
        .get(&MiscType::MaximumManaThreshold.value())
        .expect("MAXIMUM_MANA_THRESHOLD must be defined");
    assert_eq!(threshold.get_value(), 200_000.0);

    // Пять fixed-point переменных делятся на 4096 при чтении.
    for misc_type in [
        MiscType::DefaultTorchLightRadiusTiles,
        MiscType::DefaultTorchLightHeightTiles,
    ] {
        let variable = settings
            .get(&misc_type.value())
            .unwrap_or_else(|| panic!("{misc_type:?} must be defined"));
        assert_eq!(variable.get_value(), 1.5, "{misc_type:?}");
    }

    // CLAIM_TILE_HEALTH: 825, конверсия не применяется.
    let claim = settings
        .get(&MiscType::ClaimTileHealth.value())
        .expect("CLAIM_TILE_HEALTH must be defined");
    assert_eq!(claim.get_value(), 825.0);

    // Контроллер берёт максимум маны из настроек уровня.
    let player = kwd
        .players
        .as_ref()
        .expect("Players.kld must be loaded")
        .get(&(KEEPER1_ID as u8))
        .expect("Keeper 1 must exist");
    let mut keeper = Keeper::from_player(player);
    let control = PlayerManaControl::new(&mut keeper, settings);

    assert_eq!(keeper.max_mana(), 200_000);
    assert_eq!(keeper.mana(), 0);

    control.add_mana(&mut keeper, 500);
    assert_eq!(keeper.mana(), 500);

    control.add_mana(&mut keeper, 1_000_000);
    assert_eq!(keeper.mana(), 200_000);
}
