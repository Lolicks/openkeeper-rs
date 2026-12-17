use super::*;
use ok_assets::kwd::art::Color;
use ok_assets::kwd::terrain::Terrain;
use ok_assets::kwd::variables::MiscVariable;
use ok_assets::kwd::{BridgeTerrainType, GameMap, Tile};
use std::collections::BTreeMap;

fn fixture(row: &[&str]) -> KwdFile {
    let terrain_id = row[1].parse().unwrap();
    let real = Terrain {
        terrain_id,
        flags: u32::from_str_radix(row[2], 16).unwrap(),
        gold_value: row[3].parse().unwrap(),
        light_height: 1.5,
        terrain_light: Color { red: 11, green: 22, blue: 33, alpha: 255 },
        ..Terrain::default()
    };
    let rock = Terrain {
        terrain_id: 1,
        flags: terrain_flag::SOLID | terrain_flag::TERRAIN_LIGHT,
        light_height: 0.5,
        ..Terrain::default()
    };
    let mut terrains = BTreeMap::from([(1, rock), (terrain_id, real)]);
    if row[4] != "absent" {
        let flags = match row[4] {
            "lit" => terrain_flag::TERRAIN_LIGHT,
            "dark" => 0,
            _ => panic!("unknown placeholder"),
        };
        terrains.insert(38, Terrain {
            terrain_id: 38,
            flags,
            light_height: 2.5,
            ..Terrain::default()
        });
    }
    let mut kwd = KwdFile {
        map: Some(GameMap {
            width: 1,
            height: 1,
            tiles: vec![Tile {
                terrain_id,
                player_id: 2,
                bridge: BridgeTerrainType::None,
                unknown: 0,
            }],
        }),
        terrain_tiles: Some(terrains),
        ..KwdFile::default()
    };
    for (id, value) in [(236, 121), (237, 102), (238, 108)] {
        kwd.vars.variables.insert(id, MiscVariable::with_raw(id, value, 0, 0));
    }
    kwd
}

#[test]
fn claim_scan_matches_java_light_trace() {
    let trace = include_str!("../../tests/fixtures/claim_scan_light.trace");
    let mut count = 0;
    for line in trace.lines().filter(|line| !line.starts_with('#') && !line.is_empty()) {
        let row: Vec<_> = line.split_whitespace().collect();
        let kwd = fixture(&row);
        let mut world = ok_game::World::new(&kwd, &[2, 3]).unwrap();
        world.enable_fog_of_war(&kwd, 3);
        let fog = world.fog_of_war_mut().unwrap();
        fog.clear();
        if row[5] == "1" {
            fog.explore(0, 0);
        }
        if row[6] == "1" {
            fog.perceive(0, 0);
        }
        let lights = if row[7] == "1" {
            collect_static_lights(&world, &kwd)
        } else {
            collect_static_lights_with_gamma(&world, &kwd, false)
        };
        count += 1;
        if row[8] == "-" {
            assert!(lights.is_empty(), "{line}: {lights:?}");
            continue;
        }
        assert_eq!(lights.len(), 1, "{line}");
        let light = lights[0];
        let rgb = [8usize, 9, 10].map(|i| row[i].parse::<f32>().unwrap() / 255.0);
        assert_eq!(light.color, rgb, "{line}");
        assert_eq!(light.position, [0.0, row[11].parse::<f32>().unwrap(), 0.0], "{line}");
        assert_eq!(light.intensity, 0.4, "{line}");
        assert_eq!(light.radius, 1.125, "{line}");
        assert_eq!(light.flags & LIGHT_FLAG_YIELDS_TO_TORCHES != 0, row[12] == "1", "{line}");
    }
    assert!(count >= 14);
}

#[test]
fn claim_scan_missing_variables_default_to_zero() {
    let mut kwd = KwdFile::default();
    assert_eq!(claim_scan_light_color(&kwd, true), [0.0; 3]);
    kwd.vars.variables.insert(237, MiscVariable::with_raw(237, 22, 0, 0));
    assert_eq!(claim_scan_light_color(&kwd, true), [0.0, 9.0 / 255.0, 0.0]);
    assert_eq!(claim_scan_light_color(&kwd, false), [0.0, 22.0 / 255.0, 0.0]);
}

fn slab(red: u8, green: u8, blue: u8) -> Light {
    Light {
        radius: 1.0,
        color: Color { red, green, blue, alpha: 255 },
        ..Light::default()
    }
}

#[test]
fn slab_follows_rendered_mesh_not_hidden_terrain() {
    let trace = include_str!("../../tests/fixtures/slab_fog.trace");
    let mut count = 0;
    for line in trace.lines().filter(|line| !line.starts_with('#') && !line.is_empty()) {
        let row: Vec<_> = line.split_whitespace().collect();
        let mut kwd = fixture(&row);
        let owner = row[7].parse().unwrap();
        kwd.map.as_mut().unwrap().tiles[0].player_id = owner;
        for (&id, terrain) in kwd.terrain_tiles.as_mut().unwrap() {
            // Isolate the independent slab-light block from terrain lights.
            terrain.flags &= !terrain_flag::TERRAIN_LIGHT;
            terrain.slab_light = match id {
                1 => slab(0, 0, 103),
                38 if row[4] == "lit" => slab(0, 89, 0),
                38 => Light::default(),
                _ => slab(71, 0, 0),
            };
        }
        let mut world = ok_game::World::new(&kwd, &[2, 3, 4]).unwrap();
        assert_eq!(world.tile(0, 0).unwrap().owner_id, owner, "{line}");
        world.enable_fog_of_war(&kwd, 3);
        let fog = world.fog_of_war_mut().unwrap();
        fog.clear();
        if row[5] == "1" {
            fog.explore(0, 0);
        }
        if row[6] == "1" {
            fog.perceive(0, 0);
        }
        let lights = collect_static_lights(&world, &kwd);
        count += 1;
        if row[8] == "-" {
            assert!(lights.is_empty(), "{line}: {lights:?}");
            continue;
        }
        assert_eq!(lights.len(), 1, "{line}");
        let rgb = [8usize, 9, 10].map(|i| row[i].parse::<f32>().unwrap() / 255.0);
        assert_eq!(lights[0].color, rgb, "{line}");
        assert_eq!(lights[0].intensity, 1.0, "{line}");
        assert_eq!(lights[0].radius, 1.0, "{line}");
    }
    assert!(count >= 8);
}

// CPU hand-off only: this is not a screenshot or a GPU shader comparison.
#[test]
fn claim_scan_reaches_both_vertex_baking_paths() {
    let kwd = fixture(&["probe", "7", "00000000", "0", "lit"]);
    let mut world = ok_game::World::new(&kwd, &[2, 3]).unwrap();
    world.enable_fog_of_war(&kwd, 3);
    world.fog_of_war_mut().unwrap().clear();
    let batches = [SceneBatch {
        texture: None,
        start: 0,
        count: 1,
        alpha_blend: false,
        alpha_additive: false,
        double_sided: false,
        center: [0.0, 2.5, 0.0],
        tagged: false,
        unlit: false,
        no_depth_test: false,
    }];
    // Exactly at the scan light centre: attenuation saturates, no ambient.
    // The actual terrain is unlit. Exploration must remove the glow.
    for phase in ["hidden", "perceived", "explored"] {
        let fog = world.fog_of_war_mut().unwrap();
        let expected = match phase {
            "perceived" => {
                fog.perceive(0, 0);
                argb(121, 41, 43, 97)
            }
            "explored" => {
                fog.explore(0, 0);
                argb(0, 0, 0, 97)
            }
            _ => argb(0, 0, 0, 97),
        };
        let field = LightField::new(collect_static_lights(&world, &kwd));
        let ambient = AmbientGrid::from_world(&world, &kwd);
        let mut cache = StaticLightCache::default();
        for cached in [false, true, true] {
            let mut vertices = [Vertex {
                x: 0.0,
                y: 2.5,
                z: 0.0,
                color: argb(255, 255, 255, 97),
                u: 0.0,
                v: 0.0,
            }];
            apply_lighting(
                &mut vertices,
                &batches,
                &[&field],
                &ambient,
                cached.then_some(&mut cache),
            );
            assert_eq!(vertices[0].color, expected, "{phase}, cached={cached}");
        }
    }
}
