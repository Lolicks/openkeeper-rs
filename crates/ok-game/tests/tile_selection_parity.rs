use std::time::Duration;

use ok_assets::kwd::{terrain::{terrain_flag, Terrain}, BridgeTerrainType, GameMap, KwdFile, Tile};
use ok_game::{level_simulation::LevelSimulation, tile_selection::{TileRect, TileSelection}, World};

#[test]
fn matches_selection_trace() {
    let kwd = KwdFile {
        terrain_tiles: Some([
            (1, terrain_flag::SOLID | terrain_flag::TAGGABLE),
            (2, terrain_flag::SOLID),
            (3, terrain_flag::OWNABLE | terrain_flag::TAGGABLE),
            (4, 0),
        ].into_iter().map(|(terrain_id, flags)| (terrain_id, Terrain {
            terrain_id,
            flags,
            starting_health: 8,
            max_health: 8,
            destroyed_type_terrain_id: 4,
            ..Terrain::default()
        })).collect()),
        map: Some(GameMap {
            width: 4,
            height: 2,
            tiles: [1, 2, 3, 4, 4, 1, 1, 4].into_iter().map(|terrain_id| Tile {
                terrain_id,
                player_id: 3,
                bridge: BridgeTerrainType::None,
                unknown: 0,
            }).collect(),
        }),
        ..KwdFile::default()
    };
    let mut world = World::new(&kwd, &[3, 4]).unwrap();
    let mut clock = LevelSimulation::new(&world, 0);
    let mut seconds = 0;
    for line in include_str!("fixtures/tile_selection.trace").lines() {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        let n = |i: usize| fields[i].parse::<i32>().unwrap();
        let tags = |world: &World| {
            let selected = |player| {
                let mut points = Vec::new();
                for x in 0..world.width {
                    for y in 0..world.height {
                        if world.tile(x, y).unwrap().is_selected(player) {
                            points.push(format!("{x},{y}"));
                        }
                    }
                }
                if points.is_empty() { "-".to_owned() } else { points.join(";") }
            };
            format!("{}|{}", selected(3), selected(4))
        };
        match fields[0] {
            "tag" | "clear" => {
                let before = tags(&world);
                clock.queue_tile_selection(TileSelection {
                    // Deliberately pass the real mouse start last.
                    tiles: TileRect::between((n(4), n(5)), (n(2), n(3))),
                    player_id: n(1) as u8,
                    select: fields[0] == "tag",
                });
                assert_eq!(tags(&world), before);
                seconds += 1;
                clock.advance_to(&mut world, &kwd, Duration::from_secs(seconds), |_, _| {});
            }
            "owner" => world.tile_mut(n(2) as u16, n(3) as u16).unwrap().owner_id = n(1) as u8,
            "destroy" => world.apply_terrain_damage(&kwd, n(1) as u16, n(2) as u16, 8),
            _ => panic!("{line}"),
        }
        assert_eq!(tags(&world), *fields.last().unwrap(), "{line}");
        if seconds == 1 {
            assert_eq!(world.drain_dirty_tiles(), [(0, 0), (1, 1)]);
        }
    }
}
