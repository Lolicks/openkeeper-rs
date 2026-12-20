//! Optional headless campaign check; proprietary DK2 data is not in this repo.
//! DK2_ROOT=<game directory> cargo test -p ok-game --test campaign_gold_delivery -- --ignored

use std::path::PathBuf;
use std::time::Duration;

use ok_assets::kwd::KwdFile;
use ok_game::level_simulation::LevelSimulation;
use ok_game::tile_selection::{TileRect, TileSelection};
use ok_game::{TriggerEvent, World};

#[test]
#[ignore = "requires the user's original Level1 and catalog files via DK2_ROOT"]
fn level1_workers_mine_carry_deposit_and_drop_only_the_excess() {
    const PLAYER: u8 = 3;
    let root = PathBuf::from(std::env::var_os("DK2_ROOT").expect("set DK2_ROOT"));
    let map = ok_assets::kwd::resolve_real_file_name(&root, std::path::Path::new("Data/Editor/Maps/level1.kwd")).unwrap();
    let mut kwd = KwdFile::load(map).expect("original Level1");
    kwd.load_level_set(&root).expect("complete Level1 catalogs");
    let players = kwd.players.as_ref().unwrap().keys().copied().collect::<Vec<_>>();
    let mut world = World::new(&kwd, &players).unwrap();
    let mut sim = LevelSimulation::local_session(&world, 42, PLAYER);
    let initial_seams: i32 = world.tiles.iter().map(|t| t.gold).sum();
    assert_eq!(world.keeper(PLAYER).unwrap().gold(), 0);

    let mut marked = false;
    let mut hauled = false;
    let mut portal_hint = false;
    for second in 0..=300 {
        sim.advance_to(&mut world, &kwd, Duration::from_secs(second), |_, w| {
            hauled |= w.creatures().any(|(id, c)| {
                c.worker && c.owner_id == PLAYER && c.gold > 0 && w.gold_work_target(id).is_some()
            });
        });
        for event in sim.take_trigger_events() {
            match event {
                // Simulate the renderer acknowledging completion of a camera flyby.
                TriggerEvent::FollowCameraPath { player_id: PLAYER, .. } => sim.transition_end(),
                TriggerEvent::PlaySpeech { player_id: PLAYER, speech_id: 9, .. } => {
                    portal_hint = true;
                }
                _ => {}
            }
        }
        if !marked && world.tiles.iter().any(|t| t.gold > 0 && t.is_flashed(PLAYER)) {
            // Normal user input only: tag the mining area north of the Heart,
            // including the intervening earth. No teleporting imps or editing money.
            sim.queue_tile_selection(TileSelection {
                tiles: TileRect::between((11, 18), (18, 25)),
                select: true,
                player_id: PLAYER,
            });
            marked = true;
        }
        let bank = world.keeper(PLAYER).unwrap().gold();
        let stored: i32 = world.treasuries().filter(|(i, _)| world.rooms[*i as usize].owner_id == PLAYER)
            .map(|(_, t)| t.used_capacity()).sum();
        assert_eq!(bank, stored, "balance must equal physical storage at {second}s");
        let loose: i32 = world.objects().filter_map(|(_, o)| o.loose_gold).sum();
        if marked && hauled && portal_hint && bank == 16_000 && loose > 0 {
            let carried: i32 = world.creatures().filter(|(_, c)| c.worker && c.owner_id == PLAYER)
                .map(|(_, c)| c.gold).sum();
            let remaining: i32 = world.tiles.iter().map(|t| t.gold).sum();
            assert_eq!(initial_seams - remaining, stored + loose + carried);
            let (room, tile, pile) = world.treasuries()
                .filter(|(i, _)| world.rooms[*i as usize].owner_id == PLAYER)
                .find_map(|(room, storage)| storage.piles().next().map(|(tile, pile)| (room, tile, pile)))
                .expect("visible stored gold");
            let held = world.take_stored_gold_for_hand(PLAYER, room, tile)
                .expect("real catalog permits the hand to pick up stored gold");
            assert_eq!(held.loose_gold, Some(pile));
            assert_eq!(world.keeper(PLAYER).unwrap().gold(), bank - pile);
            assert!(world.take_stored_gold_for_hand(PLAYER, room, tile).is_none());
            assert!(world.drop_hand_object_at_for_player(held, tile, PLAYER));
            assert_eq!(world.keeper(PLAYER).unwrap().gold(), bank);
            assert_eq!(world.stored_gold_at(room, tile), Some(pile));
            return;
        }
    }
    panic!("timed out: marked={marked}, hauled={hauled}, portal_hint={portal_hint}, bank={}", world.keeper(PLAYER).unwrap().gold());
}
