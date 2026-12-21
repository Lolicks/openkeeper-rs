//! Run with DK2_ROOT set to the original game installation, no level modifications.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ok_assets::kwd::things::objective::{KILL_PLAYER, SEND_TO_ACTION_POINT, WAIT};
use ok_assets::kwd::{resolve_real_file_name, KwdFile};
use ok_game::level_simulation::LevelSimulation;
use ok_game::{TriggerEvent, World};

#[test]
#[ignore = "requires original DK2 Level2 and catalogs via DK2_ROOT"]
fn level2_dwarves_patrol_their_posts_and_waiting_guards_keep_position() {
    let root = PathBuf::from(std::env::var_os("DK2_ROOT").expect("set DK2_ROOT"));
    let map = resolve_real_file_name(&root, Path::new("Data/Editor/Maps/level2.kwd")).unwrap();
    let mut level = KwdFile::load(map).unwrap();
    level.load_level_set(&root).unwrap();
    let players = level.players.as_ref().unwrap().keys().copied().collect::<Vec<_>>();
    let mut world = World::new(&level, &players).unwrap();
    let mut simulation = LevelSimulation::local_session(&world, 42, 3);
    // Level2 contains four posted workers on patrol APs and four held on WAIT.
    // Staggered sampling catches a worker that mills and returns to its own post.
    let mut samples = BTreeMap::new();
    for (_, c) in world.creatures().filter(|(_, c)| c.owner_id == 1 && c.party_id().is_none()) {
        assert!(c.worker);
        samples.insert(c.trigger_id.unwrap(), (c.pose.position, c.hero_objective_kind(), 0.0f32));
    }
    assert_eq!(samples.len(), 8);
    let mut party_paths = BTreeMap::new();
    let mut released = BTreeSet::new();
    for frame in 0..=80 {
        simulation.advance_to(&mut world, &level, Duration::from_millis(frame * 250), |_, _| {});
        for event in simulation.take_trigger_events() {
            if matches!(event, TriggerEvent::FollowCameraPath { player_id: 3, .. }) {
                simulation.transition_end();
            }
        }
        for (_, c) in world.creatures().filter(|(_, c)| c.owner_id == 1) {
            let Some(trigger) = c.trigger_id else { continue };
            if c.party_id().is_none() {
                if let Some((start, initial_goal, max_distance)) = samples.get_mut(&trigger) {
                    // Once a scenario action replaces its WAIT order a guard is free to leave.
                    if *initial_goal == SEND_TO_ACTION_POINT && c.hero_objective_kind() == KILL_PLAYER {
                        released.insert(trigger);
                    }
                    if *initial_goal == SEND_TO_ACTION_POINT || c.hero_objective_kind() == *initial_goal {
                        *max_distance = max_distance.max((c.pose.position[0] - start[0])
                            .hypot(c.pose.position[1] - start[1]));
                    }
                }
            } else if c.hero_party_id() == 1 {
                let (start, max_distance) = party_paths.entry(trigger).or_insert((c.pose.position, 0.0f32));
                *max_distance = max_distance.max((c.pose.position[0] - start[0])
                    .hypot(c.pose.position[1] - start[1]));
            }
        }
    }
    assert_eq!(released.len(), 4, "the script must release all four dwarves to attack");
    assert_eq!(samples.values().filter(|(_, goal, _)| *goal == WAIT).count(), 4);
    assert_eq!(samples.values().filter(|(_, goal, _)| *goal == SEND_TO_ACTION_POINT).count(), 4);
    for (trigger, (_, goal, travelled)) in samples {
        if goal == SEND_TO_ACTION_POINT {
            assert!(travelled > 0.4, "patrolling dwarf {trigger} never moved: {travelled} tiles");
        } else {
            assert!(travelled < 0.1, "waiting dwarf {trigger} abandoned its post: {travelled} tiles");
        }
    }
    assert_eq!(party_paths.len(), 4, "the authored patrol must have spawned");
    for (trigger, (_, travelled)) in party_paths {
        assert!(travelled > 1.0, "member {trigger} never left its party spawn: {travelled} tiles");
    }
}
