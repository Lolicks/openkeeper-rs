use ok_assets::kwd::{
    catalog::Player,
    terrain::{terrain_flag, Terrain},
    things::{ActionPoint, Thing},
    triggers::{
        action_type as a, comparison_type as c, target_type as t, Trigger, TriggerAction,
        TriggerCommon, TriggerGeneric,
    },
    variables::{MiscType, MiscVariable},
    BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile,
};
use ok_game::{level_simulation::LevelSimulation, world::GameResult, TriggerEvent, World};
use std::time::Duration;
fn node(id: u16, next: u16, child: u16, pairs: &[(&str, u32)]) -> TriggerCommon {
    TriggerCommon {
        id,
        id_next: next,
        id_child: child,
        repeat_times: 1,
        data: pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
    }
}
fn act(ty: u32, common: TriggerCommon) -> Trigger {
    Trigger::Action(TriggerAction {
        common,
        action_type: ty,
    })
}
fn cond(ty: u32, common: TriggerCommon) -> Trigger {
    Trigger::Generic(TriggerGeneric {
        common,
        trigger_type: ty,
        comparison: Some(c::EQUAL_TO),
    })
}
fn text(id: u16, next: u16) -> Trigger {
    act(a::DISPLAY_TEXT_STRING, node(id, next, 0, &[("textId", 42)]))
}
fn fixture(who: u8, events: Vec<Trigger>) -> KwdFile {
    let mut k = KwdFile {
        level: Some(LevelInfo {
            ticks_per_sec: 10,
            ..Default::default()
        }),
        map: Some(GameMap {
            width: 1,
            height: 1,
            tiles: vec![Tile {
                terrain_id: 1,
                player_id: 3,
                bridge: BridgeTerrainType::None,
                unknown: 0,
            }],
        }),
        terrain_tiles: Some(
            [(
                1,
                Terrain {
                    terrain_id: 1,
                    flags: terrain_flag::OWNABLE,
                    mana_gain: 10,
                    ..Default::default()
                },
            )]
            .into(),
        ),
        players: Some(
            [3u8, 4u8]
                .map(|p| {
                    (
                        p,
                        Player {
                            player_id: p,
                            trigger_id: if p == who { 1 } else { 0 },
                            ..Default::default()
                        },
                    )
                })
                .into(),
        ),
        things: Some(vec![Thing::ActionPoint(ActionPoint {
            id: 1,
            ..Default::default()
        })]),
        triggers: Some(events),
        ..Default::default()
    };
    let variable_id = MiscType::MaximumManaThreshold.value();
    k.vars.variables.insert(
        variable_id,
        MiscVariable {
            variable_id,
            value: 100.,
            ..Default::default()
        },
    );
    k
}
fn advance(s: &mut LevelSimulation, w: &mut World, k: &KwdFile, ms: u64) -> Vec<TriggerEvent> {
    s.advance_to(w, k, Duration::from_millis(ms), |_, _| {});
    s.take_trigger_events()
}
#[test]
fn campaign_waits_for_script_even_without_opponents() {
    let mut k = fixture(
        3,
        vec![
            cond(t::LEVEL_TIME, node(1, 0, 2, &[("value", 0)])),
            act(a::LOSE_GAME, node(2, 0, 0, &[])),
        ],
    );
    k.players.as_mut().unwrap().remove(&4);
    let mut w = World::new(&k, &[3]).unwrap();
    let mut s = LevelSimulation::local_session(&w, 42, 3);
    assert_eq!(w.game_result(3), GameResult::None);
    advance(&mut s, &mut w, &k, 100);
    assert_eq!(w.game_result(3), GameResult::None);
    advance(&mut s, &mut w, &k, 200);
    assert_eq!(w.game_result(3), GameResult::Lost);
}
#[test]
fn mana_condition_observes_balance_before_income() {
    let k = fixture(
        3,
        vec![
            cond(t::PLAYER_MANA, node(1, 0, 2, &[("flag", 1), ("value", 10)])),
            text(2, 0),
        ],
    );
    let mut w = World::new(&k, &[3, 4]).unwrap();
    let mut s = LevelSimulation::local_session(&w, 42, 3);
    assert!(advance(&mut s, &mut w, &k, 1000).is_empty());
    assert_eq!(w.keeper(3).unwrap().mana(), 10);
    // Condition selected on step 11, child executed on step 12.
    assert!(advance(&mut s, &mut w, &k, 1100).is_empty());
    assert!(matches!(
        advance(&mut s, &mut w, &k, 1200).as_slice(),
        [TriggerEvent::DisplayTextString { text_id: 42, .. }]
    ));
}
fn cinematic(who: u8) -> KwdFile {
    fixture(
        who,
        vec![
            act(
                a::FOLLOW_CAMERA_PATH,
                node(1, 2, 0, &[("actionPointId", 1), ("pathId", 1)]),
            ),
            cond(t::GUI_TRANSITION_ENDS, node(2, 0, 3, &[])),
            text(3, 0),
        ],
    )
}
#[test]
fn camera_holds_branch_across_batched_ticks() {
    let k = cinematic(3);
    let mut w = World::new(&k, &[3, 4]).unwrap();
    let mut s = LevelSimulation::local_session(&w, 42, 3);
    assert!(matches!(
        advance(&mut s, &mut w, &k, 500).as_slice(),
        [TriggerEvent::FollowCameraPath { .. }]
    ));
    assert!(advance(&mut s, &mut w, &k, 1000).is_empty());
    s.transition_end();
    s.transition_end();
    assert!(advance(&mut s, &mut w, &k, 1100).is_empty());
    assert!(matches!(
        advance(&mut s, &mut w, &k, 1200).as_slice(),
        [TriggerEvent::DisplayTextString {
            player_id: 3,
            text_id: 42,
            ..
        }]
    ));
}
#[test]
fn local_messages_only() {
    for who in [3, 4] {
        let k = fixture(
            who,
            vec![
                text(1, 2),
                act(a::PLAY_SPEECH, node(2, 0, 0, &[("speechId", 8)])),
            ],
        );
        let mut w = World::new(&k, &[3, 4]).unwrap();
        let mut s = LevelSimulation::local_session(&w, 42, 3);
        let events = advance(&mut s, &mut w, &k, 100);
        if who == 3 {
            assert!(matches!(
                events.as_slice(),
                [
                    TriggerEvent::DisplayTextString { text_id: 42, .. },
                    TriggerEvent::PlaySpeech { speech_id: 8, .. }
                ]
            ));
        } else {
            assert!(events.is_empty());
        }
    }
}
#[test]
fn session_waits_for_first_period() {
    let k = fixture(0, vec![]);
    let mut w = World::new(&k, &[3]).unwrap();
    let mut s = LevelSimulation::local_session(&w, 42, 3);
    let mut ticks = vec![];
    for (ms, count) in [(0, 0), (1, 0), (99, 0), (100, 1), (199, 1), (200, 2)] {
        s.advance_to(&mut w, &k, Duration::from_millis(ms), |i, _| ticks.push(i));
        assert_eq!(ticks.len(), count, "{ms} ms");
    }
}

#[test]
fn remote_camera_does_not_block_local_session() {
    let k = cinematic(4);
    let mut w = World::new(&k, &[3, 4]).unwrap();
    let mut s = LevelSimulation::local_session(&w, 42, 3);
    assert!(advance(&mut s, &mut w, &k, 500).is_empty());
}
#[test]
fn offline_replay_keeps_recipients_and_never_waits_for_a_renderer() {
    let k = cinematic(4);
    let mut w = World::new(&k, &[3, 4]).unwrap();
    let mut s = LevelSimulation::new(&w, 42);
    assert!(matches!(
        advance(&mut s, &mut w, &k, 500).as_slice(),
        [
            TriggerEvent::FollowCameraPath { player_id: 4, .. },
            TriggerEvent::DisplayTextString { player_id: 4, .. }
        ]
    ));
}
