//! Порт `KeeperAiTraps` — OpenKeeper, GPL-3.0-or-later.
//!
//! Компьютерный хранитель с Мастерской ставит двери и ловушки в
//! коридорах по краю прямоугольника вокруг своих комнат.

use ok_assets::kwd::catalog::Ai;
use ok_assets::kwd::catalog2::door_flag;
use ok_assets::kwd::KwdFile;

use crate::navigation::{JavaRandom, Point};

use super::World;

/// `KeeperAiTraps.ROOM_WORKSHOP`.
const ROOM_WORKSHOP: u8 = 10;
/// `KeeperAiTraps.TRAP_BOULDER`.
const TRAP_BOULDER: u8 = 2;
/// `KeeperAiTraps.BOX_GROWTH_ROLL` / `BOX_GROWTH_LEAST`.
const BOX_GROWTH_ROLL: u32 = 10;
const BOX_GROWTH_LEAST: i32 = -2;
/// `KeeperAiTraps.TILES_APART`.
const TILES_APART_SQ: i32 = 9;
/// `KeeperAiTraps.LONG_CORRIDOR_TILES`.
const LONG_CORRIDOR_TILES: i32 = 4;
/// `KeeperAiTraps.DOOR_ROLL` / `BOULDER_ROLL` / `TRAP_ROLL`.
const DOOR_ROLL: u32 = 4;
const BOULDER_ROLL: u32 = 4;
const TRAP_ROLL: u32 = 5;
/// `KeeperAiTraps.DOOR_USAGE_STEP_PERCENTAGE`.
const DOOR_USAGE_STEP_PERCENTAGE: u32 = 50;
/// `AI.DoorUsagePolicy`: BEST=0, WORST=1, RANDOM=2.
const DOOR_USAGE_WORST: u8 = 1;
const DOOR_USAGE_RANDOM: u8 = 2;

fn centre_point(room: &super::RoomInstance) -> Option<Point> {
    room.center()
        .and_then(|(x, y)| u16::try_from(x).ok().zip(u16::try_from(y).ok()))
}

impl World {
    /// `KeeperAiTraps.placeTrapsAndDoors`.
    pub(super) fn ai_place_traps_and_doors(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        mut actions: i32,
        rng: &mut JavaRandom,
    ) -> i32 {
        if self.room_type_count(player_id, ROOM_WORKSHOP) == 0
            || rng.next_int(100) >= u32::from(ai.chance_of_looking_to_use_traps_and_doors)
        {
            return actions;
        }
        let mut min_x = i32::MAX;
        let mut min_y = i32::MAX;
        let mut max_x = 0;
        let mut max_y = 0;
        let mut any = false;
        for room in self.rooms.iter().filter(|room| room.owner_id == player_id) {
            let Some(centre) = centre_point(room) else {
                continue;
            };
            any = true;
            min_x = min_x.min(i32::from(centre.0));
            min_y = min_y.min(i32::from(centre.1));
            max_x = max_x.max(i32::from(centre.0));
            max_y = max_y.max(i32::from(centre.1));
        }
        if !any {
            return actions;
        }
        let growth = rng.next_int(BOX_GROWTH_ROLL) as i32 + BOX_GROWTH_LEAST;
        let width = i32::from(self.width);
        let height = i32::from(self.height);
        let clamp = |value: i32, size: i32| value.clamp(1, (size - 2).max(1));
        min_x = clamp(min_x - growth, width);
        min_y = clamp(min_y - growth, height);
        max_x = clamp(max_x + growth, width);
        max_y = clamp(max_y + growth, height);
        let mut edge: Vec<(i32, i32)> = Vec::new();
        edge.push((min_x, min_y));
        for y in min_y..=max_y {
            edge.push((max_x, y));
        }
        for x in min_x..=max_x {
            edge.push((x, min_y));
        }
        for x in min_x..=max_x {
            edge.push((x, max_y));
        }
        for tile in edge {
            if actions == 0 {
                break;
            }
            if self.ai_is_corridor(kwd, player_id, tile)
                && !self.ai_has_trap_or_door_near(player_id, tile)
            {
                actions = self.ai_place_trap_or_door(kwd, player_id, ai, tile, actions, rng);
            }
        }
        actions
    }

    fn ai_is_corridor(&self, kwd: &KwdFile, player_id: u8, tile: (i32, i32)) -> bool {
        if tile.0 < 1
            || tile.1 < 1
            || tile.0 >= i32::from(self.width) - 1
            || tile.1 >= i32::from(self.height) - 1
        {
            return false;
        }
        let solid = |x: i32, y: i32| -> bool {
            let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                return true;
            };
            self.tile(x, y)
                .and_then(|t| self.terrain(kwd, t))
                .is_some_and(|terrain| {
                    terrain.has_flag(ok_assets::kwd::terrain::terrain_flag::SOLID)
                })
        };
        if solid(tile.0, tile.1) {
            return false;
        }
        let tagged = |x: i32, y: i32| -> bool {
            let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
                return false;
            };
            self.is_selected(x, y, player_id)
        };
        if solid(tile.0 - 1, tile.1) && solid(tile.0 + 1, tile.1) {
            return !tagged(tile.0 - 1, tile.1) && !tagged(tile.0 + 1, tile.1);
        }
        solid(tile.0, tile.1 - 1)
            && solid(tile.0, tile.1 + 1)
            && !tagged(tile.0, tile.1 - 1)
            && !tagged(tile.0, tile.1 + 1)
    }

    fn ai_has_trap_or_door_near(&self, player_id: u8, tile: (i32, i32)) -> bool {
        let near = |point: Point| -> bool {
            let dx = i32::from(point.0) - tile.0;
            let dy = i32::from(point.1) - tile.1;
            dx * dx + dy * dy < TILES_APART_SQ
        };
        self.traps.iter().any(|trap| {
            trap.owner_id == player_id
                && trap.point.is_some_and(|point| near(point))
        })
            || self
                .doors()
                .any(|door| door.owner_id == player_id && near(door.point))
    }

    fn ai_count_corridor_tiles(&self, kwd: &KwdFile, player_id: u8, tile: (i32, i32)) -> i32 {
        let mut tiles = 0;
        for (dx, dy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
            for i in 1..=LONG_CORRIDOR_TILES {
                if self.ai_is_corridor(kwd, player_id, (tile.0 + dx * i, tile.1 + dy * i)) {
                    tiles += 1;
                } else {
                    break;
                }
            }
        }
        tiles
    }

    fn ai_place_trap_or_door(
        &mut self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        tile: (i32, i32),
        mut actions: i32,
        rng: &mut JavaRandom,
    ) -> i32 {
        let gold = self.keeper(player_id).map_or(0, |keeper| keeper.gold());
        if rng.next_int(DOOR_ROLL) < u32::from(ai.door_trap_preference) {
            let Some(door_id) = self.ai_choose_door(kwd, player_id, ai, rng) else {
                return actions;
            };
            self.place_door(kwd, door_id, tile, player_id);
            if self.keeper(player_id).map_or(gold, |keeper| keeper.gold()) < gold {
                actions -= 1;
            }
        } else {
            let Some(trap_id) = self.ai_choose_trap(kwd, player_id, ai, tile, rng) else {
                return actions;
            };
            self.place_trap(kwd, trap_id, tile, player_id);
            if self.keeper(player_id).map_or(gold, |keeper| keeper.gold()) < gold {
                actions -= 1;
            }
        }
        actions
    }

    fn ai_choose_door(
        &self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        rng: &mut JavaRandom,
    ) -> Option<u8> {
        let usage_steps = if ai.door_usage == DOOR_USAGE_WORST {
            2
        } else if ai.door_usage == DOOR_USAGE_RANDOM {
            1
        } else {
            0
        };
        let Some(doors) = kwd.doors.as_ref() else {
            return None;
        };
        let mut sorted: Vec<&ok_assets::kwd::catalog2::Door> = doors.values().collect();
        sorted.sort_by_key(|door| door.door_id);
        let mut chosen: Option<u8> = None;
        for door in sorted {
            if door.flags & door_flag::IS_BARRICADE != 0 {
                continue;
            }
            let discovered = self
                .keeper(player_id)
                .and_then(|keeper| {
                    keeper.available_researchable(
                        crate::researchable::ResearchableType::Door,
                        i16::from(door.door_id),
                    )
                })
                .is_some_and(|entity| entity.is_discovered());
            if !discovered {
                continue;
            }
            chosen = Some(door.door_id);
            if rng.next_int(100) <= usage_steps * DOOR_USAGE_STEP_PERCENTAGE {
                break;
            }
        }
        chosen
    }

    fn ai_choose_trap(
        &self,
        kwd: &KwdFile,
        player_id: u8,
        ai: &Ai,
        tile: (i32, i32),
        rng: &mut JavaRandom,
    ) -> Option<u8> {
        let Some(traps) = kwd.traps.as_ref() else {
            return None;
        };
        let mut sorted: Vec<&ok_assets::kwd::catalog2::Trap> = traps.values().collect();
        sorted.sort_by_key(|trap| trap.trap_id);
        let mut chosen: Option<u8> = None;
        for trap in sorted {
            let discovered = self
                .keeper(player_id)
                .and_then(|keeper| {
                    keeper.available_researchable(
                        crate::researchable::ResearchableType::Trap,
                        i16::from(trap.trap_id),
                    )
                })
                .is_some_and(|entity| entity.is_discovered());
            if !discovered {
                continue;
            }
            if trap.trap_id == TRAP_BOULDER && ai.boulder_traps_on_long_corridors {
                if self.ai_count_corridor_tiles(kwd, player_id, tile) > 0 {
                    return Some(trap.trap_id);
                }
                continue;
            }
            chosen = Some(trap.trap_id);
            let taken = if trap.trap_id == TRAP_BOULDER {
                rng.next_int(BOULDER_ROLL) as i32 > i32::from(ai.trap_use_style)
            } else if trap.parsed_trigger_type()
                == Some(ok_assets::kwd::catalog2::TrapTriggerType::LineOfSight)
            {
                rng.next_int(TRAP_ROLL) as i32 > i32::from(ai.trap_use_style)
            } else {
                (rng.next_int(TRAP_ROLL) as i32) < i32::from(ai.trap_use_style)
            };
            if taken {
                break;
            }
        }
        chosen
    }
}
