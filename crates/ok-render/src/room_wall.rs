//! Стены комнат: порт `RoomConstructor.getWallSpatial`,
//! `createWallEnd` и `createWallMiddle`.
//!
//! Оригинал: `toniarts.openkeeper.view.map.construction.RoomConstructor`,
//! Copyright (C) 2014-2015 OpenKeeper, GPL-3.0-or-later.
//!
//! Стена строится на SOLID-тайле, соседнем с тайлом комнаты. Модели берутся
//! из `Room.complete_resource` с суффиксами 4..8:
//! - конец секции — две модели (4/5 или 6), повёрнутые на PI и сдвинутые
//!   на ±TILE_WIDTH/4 и -3*TILE_WIDTH/4;
//! - середина — модель 7/8 (чередование по индексу в секции), повёрнутая
//!   на PI и сдвинутая на тайл в сторону стены.
//!
//! Поворот всей стены на `WallDirection.angle()` делает `MapViewController`,
//! поэтому здесь он сразу складывается с локальным поворотом PI.

use ok_assets::kwd::catalog::{Room, TileConstruction};
use ok_game::world::{RoomInstance, WallDirection, WallSection};

use std::f32::consts::{FRAC_PI_2, PI};

/// Порт `WALL_INDEXES = {7, 8}`.
const WALL_INDEXES: [u8; 2] = [7, 8];

/// Один кусок стены комнаты: модель, поворот вокруг Y и смещение
/// относительно SOLID-тайла, на котором стоит стена.
#[derive(Debug, Clone)]
pub struct WallPiece {
    pub model: String,
    pub rotation: f32,
    pub translation: [f32; 3],
}

/// Порт `RoomConstructor.getWallSpatial(Point, WallDirection)`.
///
/// `p` — тайл комнаты, `direction` — сторона, в которую смотрит стена
/// (та же `WallDirection`, что и у секции).
pub fn build_wall(
    instance: &RoomInstance,
    room: &Room,
    p: (u16, u16),
    direction: WallDirection,
) -> Vec<WallPiece> {
    let Some(resource) = room.complete_resource.as_ref() else {
        return Vec::new();
    };
    let name = resource.name.as_str();

    // R8: у HeroGate-комнат свои стены (`HeroGateConstructor.constructWall`,
    // `HeroGateThreeByOneConstructor.constructWall`). В Java они строятся
    // один раз на комнату; здесь тот же набор воспроизводится по вызову на
    // тайл, поскольку рендер обходит SOLID-тайлы.
    match room.tile_construction {
        TileConstruction::HeroGate => {
            return build_hero_gate_wall(instance, name, p, direction);
        }
        TileConstruction::HeroGateThreeByOne => {
            return build_hero_gate_three_by_one_wall(instance, name, p, direction);
        }
        // `HeroGateFrontEndConstructor.getWallSpatial` возвращает null.
        TileConstruction::HeroGateFrontEnd => return Vec::new(),
        _ => {}
    }

    for section in &instance.wall_sections {
        if section.direction != direction {
            continue;
        }
        let Some(index) = section.coordinates.iter().position(|&c| c == p) else {
            continue;
        };
        let section_size = section.coordinates.len();
        if index == 0 || index == section_size - 1 {
            return create_wall_end(
                name,
                direction,
                index == 0,
                index == section_size - 1,
            );
        }
        // Порт `resource + getWallIndex(index)`: 7, 8, 7, 8...
        let wall_index = WALL_INDEXES[index % WALL_INDEXES.len()];
        return create_wall_middle(&format!("{name}{wall_index}"), direction);
    }

    Vec::new()
}

/// A room wall replaces the solid terrain side only when all of its pieces are
/// available. Gate constructors deliberately omit some faces to leave openings.
pub(crate) fn replaces_terrain_side(
    room: &Room,
    pieces: &[WallPiece],
    mut has_mesh: impl FnMut(&str) -> bool,
) -> bool {
    if pieces.is_empty() {
        return matches!(
            room.tile_construction,
            TileConstruction::HeroGate
                | TileConstruction::HeroGateFrontEnd
                | TileConstruction::HeroGateThreeByOne
        );
    }
    pieces.iter().all(|piece| has_mesh(&piece.model))
}

/// Порт `RoomConstructor.createWallEnd`.
fn create_wall_end(
    resource: &str,
    direction: WallDirection,
    first: bool,
    last: bool,
) -> Vec<WallPiece> {
    let flipped = direction == WallDirection::East || direction == WallDirection::North;
    let quarter = 0.25;
    let back = -0.75;
    let move_first = [if flipped { -quarter } else { quarter }, 0.0, back];
    let move_second = [if flipped { quarter } else { -quarter }, 0.0, back];

    // Порядок сортировки заставляет менять местами концевые куски.
    let first_piece = if first {
        if flipped {
            5
        } else {
            4
        }
    } else {
        6
    };
    let second_piece = if last {
        if flipped {
            4
        } else {
            5
        }
    } else {
        6
    };

    vec![
        load_wall_part(&format!("{resource}{first_piece}"), direction, move_first),
        load_wall_part(
            &format!("{resource}{second_piece}"),
            direction,
            move_second,
        ),
    ]
}

/// Порт `RoomConstructor.loadWallPart`: модель поворачивается на PI,
/// затем сдвигается в локальных координатах стены.
fn load_wall_part(model: &str, direction: WallDirection, offset: [f32; 3]) -> WallPiece {
    let (translation, rotation) = compose_wall_transform(direction, offset);
    WallPiece {
        model: model.to_string(),
        rotation,
        translation,
    }
}

/// Порт `RoomConstructor.createWallMiddle`.
fn create_wall_middle(model: &str, direction: WallDirection) -> Vec<WallPiece> {
    // Java returns the moved Spatial itself, not a child of a rotated
    // wrapper as for wall ends. handleSide rotates its orientation in
    // place; it does not rotate its existing local translation.
    vec![WallPiece {
        model: model.to_string(),
        rotation: direction.angle() + PI,
        translation: room_offset(direction),
    }]
}

/// Вектор от SOLID-тайла к тайлу комнаты: модели gate-стен в Java ставятся
/// прямо в тайл комнаты (`moveSpatial(part, p)`).
fn room_offset(direction: WallDirection) -> [f32; 3] {
    match direction {
        WallDirection::East => [1.0, 0.0, 0.0],
        WallDirection::West => [-1.0, 0.0, 0.0],
        WallDirection::North => [0.0, 0.0, -1.0],
        WallDirection::South => [0.0, 0.0, 1.0],
    }
}

fn find_section(
    instance: &RoomInstance,
    p: (u16, u16),
    direction: WallDirection,
) -> Option<(&WallSection, usize)> {
    for section in &instance.wall_sections {
        if section.direction != direction {
            continue;
        }
        if let Some(index) = section.coordinates.iter().position(|&c| c == p) {
            return Some((section, index));
        }
    }
    None
}

/// Порт `HeroGateConstructor.constructWall` (R8).
fn build_hero_gate_wall(
    instance: &RoomInstance,
    name: &str,
    p: (u16, u16),
    direction: WallDirection,
) -> Vec<WallPiece> {
    let Some((section, index)) = find_section(instance, p, direction) else {
        return Vec::new();
    };
    let size = section.coordinates.len();
    let translation = room_offset(direction);

    let (piece, angle) = match direction {
        WallDirection::South => {
            // Java: `piece = (i == 1) ? 5 : 7`.
            (if index == 1 { 5 } else { 7 }, 0.0)
        }
        WallDirection::East => {
            if size == 1 {
                (6, 0.0)
            } else {
                (7, FRAC_PI_2)
            }
        }
        WallDirection::West => {
            if size == 1 {
                (6, PI)
            } else {
                (7, -FRAC_PI_2)
            }
        }
        WallDirection::North => {
            // Java ведёт общий счётчик `south` по всем координатам NORTH-секций:
            // 0 -> кусок 4, 1 -> кусок 8, дальше — continue (ворота строятся
            // на EAST/WEST). Счётчик воспроизводим по порядку секций.
            let mut position = 0usize;
            for s in &instance.wall_sections {
                if s.direction != WallDirection::North {
                    continue;
                }
                for &coordinate in &s.coordinates {
                    if coordinate == p {
                        return match position {
                            0 => vec![WallPiece {
                                model: format!("{name}4"),
                                rotation: PI,
                                translation,
                            }],
                            1 => vec![WallPiece {
                                model: format!("{name}8"),
                                rotation: PI,
                                translation,
                            }],
                            _ => Vec::new(),
                        };
                    }
                    position += 1;
                }
            }
            return Vec::new();
        }
    };

    vec![WallPiece {
        model: format!("{name}{piece}"),
        rotation: angle,
        translation,
    }]
}

/// Порт `HeroGateThreeByOneConstructor.constructWall` (R8).
fn build_hero_gate_three_by_one_wall(
    instance: &RoomInstance,
    name: &str,
    p: (u16, u16),
    direction: WallDirection,
) -> Vec<WallPiece> {
    let Some((section, index)) = find_section(instance, p, direction) else {
        return Vec::new();
    };
    let size = section.coordinates.len();
    let piece = if size == 3 {
        if matches!(direction, WallDirection::East | WallDirection::North) {
            2 - index as i32
        } else {
            index as i32
        }
    } else {
        6
    };
    let angle = match direction {
        WallDirection::North => -FRAC_PI_2,
        WallDirection::South => FRAC_PI_2,
        WallDirection::East => PI,
        WallDirection::West => 0.0,
    };
    let destroyed = if instance.destroyed { "DESTROYED" } else { "" };
    vec![WallPiece {
        model: format!("{name}{piece}{destroyed}"),
        rotation: angle,
        translation: room_offset(direction),
    }]
}

/// jME: `Spatial.rotate(0, angle, 0)` всей стены после локального
/// `rotate(0, PI, 0)` и `move(offset)`. Итоговый поворот — `angle + PI`,
/// итоговое смещение — `offset`, повёрнутый на `angle`.
fn compose_wall_transform(direction: WallDirection, offset: [f32; 3]) -> ([f32; 3], f32) {
    let angle = direction.angle();
    let (sin_a, cos_a) = angle.sin_cos();
    let rx = offset[0] * cos_a + offset[2] * sin_a;
    let rz = -offset[0] * sin_a + offset[2] * cos_a;
    ([rx, offset[1], rz], angle + PI)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::art::{ArtResource, ArtResourceData};

    fn art(name: &str) -> ArtResource {
        ArtResource {
            name: name.into(),
            flags: 0,
            type_raw: 0,
            r#type: None,
            sometimes_one: 0,
            start_af: None,
            end_af: None,
            unknown_n: None,
            data: ArtResourceData::Sprite {
                width: 1.0,
                height: 1.0,
                frames: 1,
            },
        }
    }

    fn room(name: &str, tile_construction: TileConstruction) -> Room {
        Room {
            name: name.into(),
            complete_resource: Some(art(name)),
            tile_construction,
            ..Room::default()
        }
    }

    fn instance(
        coordinates: &[(u16, u16)],
        wall_sections: Vec<WallSection>,
        destroyed: bool,
    ) -> RoomInstance {
        RoomInstance {
            room_id: 1,
            terrain_id: 1,
            has_thing: false,
            direction: None,
            initial_health: 100,
            coordinates: coordinates.to_vec(),
            owner_id: 1,
            health: 100,
            max_health: 100,
            destroyed,
            wall_sections,
        }
    }

    fn section(direction: WallDirection, coordinates: &[(u16, u16)]) -> WallSection {
        WallSection {
            direction,
            coordinates: coordinates.to_vec(),
        }
    }

    #[test]
    fn normal_wall_middle_stays_anchored_to_room_in_every_direction() {
        let room = room("Lair", TileConstruction::Normal);
        for (direction, solid_to_room, yaw, along_x) in [
            (WallDirection::East, [1.0, 0.0, 0.0], -FRAC_PI_2, false),
            (WallDirection::North, [0.0, 0.0, -1.0], 0.0, true),
            (WallDirection::West, [-1.0, 0.0, 0.0], FRAC_PI_2, false),
            (WallDirection::South, [0.0, 0.0, 1.0], PI, true),
        ] {
            let points = if along_x {
                [(2, 2), (3, 2), (4, 2), (5, 2)]
            } else {
                [(2, 2), (2, 3), (2, 4), (2, 5)]
            };
            let room_instance = instance(&points, vec![section(direction, &points)], false);
            for (p, model) in [(points[1], "Lair8"), (points[2], "Lair7")] {
                let pieces = build_wall(&room_instance, &room, p, direction);
                assert_eq!(pieces.len(), 1);
                assert_eq!(pieces[0].model, model);
                assert_eq!(pieces[0].translation, solid_to_room, "{direction:?} {model}");
                assert_eq!(pieces[0].rotation, PI + yaw);
            }
        }
    }

    #[test]
    fn missing_normal_wall_uses_the_terrain_side_not_a_hole() {
        let room = room("Lair", TileConstruction::Normal);
        let point = (2, 2);
        let direction = WallDirection::North;
        let no_section = instance(&[point], Vec::new(), false);
        let no_pieces = build_wall(&no_section, &room, point, direction);
        assert!(!replaces_terrain_side(&room, &no_pieces, |_| true));

        let wall = instance(&[point], vec![section(direction, &[point])], false);
        let pieces = build_wall(&wall, &room, point, direction);
        assert_eq!(pieces.len(), 2);
        assert!(replaces_terrain_side(&room, &pieces, |_| true));
        // A partially loaded end must not overlap a fallback terrain wall.
        assert!(!replaces_terrain_side(&room, &pieces, |model| model == "Lair5"));
    }

    #[test]
    fn intended_gate_opening_does_not_get_a_terrain_wall() {
        let room = room("FrontGate", TileConstruction::HeroGateFrontEnd);
        let point = (2, 2);
        let direction = WallDirection::North;
        let wall = instance(&[point], vec![section(direction, &[point])], false);
        let pieces = build_wall(&wall, &room, point, direction);
        assert!(pieces.is_empty());
        assert!(replaces_terrain_side(&room, &pieces, |_| false));
    }

    #[test]
    fn hero_gate_three_by_one_wall_uses_section_index() {
        // R8: EAST-секция из 3 — piece = 2 - i, поворот PI.
        let walls = vec![section(WallDirection::East, &[(1, 1), (2, 1), (3, 1)])];
        let gate = room("Gate", TileConstruction::HeroGateThreeByOne);
        let pieces = build_wall(
            &instance(&[(1, 1), (2, 1), (3, 1)], walls.clone(), false),
            &gate,
            (1, 1),
            WallDirection::East,
        );
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].model, "Gate2");
        assert_eq!(pieces[0].rotation, PI);
        // Модель ставится в тайл комнаты (SOLID-тайл на 1 западнее).
        assert_eq!(pieces[0].translation, [1.0, 0.0, 0.0]);

        // Индекс 1 -> piece = 1.
        let pieces = build_wall(
            &instance(&[(1, 1), (2, 1), (3, 1)], walls.clone(), false),
            &gate,
            (2, 1),
            WallDirection::East,
        );
        assert_eq!(pieces[0].model, "Gate1");

        // NORTH-секция из 3 — piece = 2 - i, поворот -HALF_PI.
        let walls = vec![section(WallDirection::North, &[(5, 5), (6, 5), (7, 5)])];
        let pieces = build_wall(
            &instance(&[(5, 5), (6, 5), (7, 5)], walls, false),
            &gate,
            (6, 5),
            WallDirection::North,
        );
        assert_eq!(pieces[0].model, "Gate1");
        assert_eq!(pieces[0].rotation, -FRAC_PI_2);
        assert_eq!(pieces[0].translation, [0.0, 0.0, -1.0]);
    }

    #[test]
    fn hero_gate_three_by_one_destroyed_has_suffix() {
        // R8: `roomInstance.isDestroyed()` -> суффикс DESTROYED.
        let walls = vec![section(WallDirection::West, &[(1, 1)])];
        let gate = room("Gate", TileConstruction::HeroGateThreeByOne);
        let pieces = build_wall(
            &instance(&[(1, 1)], walls, true),
            &gate,
            (1, 1),
            WallDirection::West,
        );
        assert_eq!(pieces[0].model, "Gate6DESTROYED");
        assert_eq!(pieces[0].translation, [-1.0, 0.0, 0.0]);
    }

    #[test]
    fn hero_gate_wall_north_counter_matches_java() {
        // R8: общий счётчик `south`: первая NORTH-координата -> 4, вторая -> 8,
        // остальные пропускаются.
        let walls = vec![
            section(WallDirection::North, &[(0, 0), (1, 0)]),
            section(WallDirection::North, &[(0, 1), (1, 1)]),
        ];
        let gate = room("Gate", TileConstruction::HeroGate);
        let make = |p| {
            build_wall(
                &instance(&[(0, 0), (1, 0), (0, 1), (1, 1)], walls.clone(), false),
                &gate,
                p,
                WallDirection::North,
            )
        };
        assert_eq!(make((0, 0))[0].model, "Gate4");
        assert_eq!(make((0, 0))[0].rotation, PI);
        assert_eq!(make((1, 0))[0].model, "Gate8");
        assert!(make((0, 1)).is_empty());
        assert!(make((1, 1)).is_empty());
    }

    #[test]
    fn hero_gate_wall_south_and_east_pieces() {
        // R8: SOUTH — (i == 1) ? 5 : 7; EAST одиночная -> 6, длинная -> 7.
        let gate = room("Gate", TileConstruction::HeroGate);
        let walls = vec![section(WallDirection::South, &[(0, 0), (0, 1), (0, 2)])];
        let south = build_wall(
            &instance(&[(0, 0), (0, 1), (0, 2)], walls, false),
            &gate,
            (0, 1),
            WallDirection::South,
        );
        assert_eq!(south[0].model, "Gate5");
        assert_eq!(south[0].translation, [0.0, 0.0, 1.0]);

        let walls = vec![section(WallDirection::East, &[(3, 3)])];
        let east = build_wall(
            &instance(&[(3, 3)], walls, false),
            &gate,
            (3, 3),
            WallDirection::East,
        );
        assert_eq!(east[0].model, "Gate6");
        assert_eq!(east[0].translation, [1.0, 0.0, 0.0]);

        let walls = vec![section(WallDirection::East, &[(3, 3), (4, 3)])];
        let east = build_wall(
            &instance(&[(3, 3), (4, 3)], walls, false),
            &gate,
            (3, 3),
            WallDirection::East,
        );
        assert_eq!(east[0].model, "Gate7");
        assert_eq!(east[0].rotation, FRAC_PI_2);
    }

    #[test]
    fn hero_gate_front_end_has_no_walls() {
        // R8: `HeroGateFrontEndConstructor.getWallSpatial` -> null.
        let walls = vec![section(WallDirection::East, &[(1, 1)])];
        let gate = room("FrontGate", TileConstruction::HeroGateFrontEnd);
        let pieces = build_wall(
            &instance(&[(1, 1)], walls, false),
            &gate,
            (1, 1),
            WallDirection::East,
        );
        assert!(pieces.is_empty());
    }
}
