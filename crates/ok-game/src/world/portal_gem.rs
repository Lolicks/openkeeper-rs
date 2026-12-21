//! In-world ending used by the DK2 WIN_GAME action when the level has a portal gem.
//! Reference: OpenKeeper contribution scottyhutch/b504608d (PortalGemDropSystem,
//! PortalGemReaper, ReaperAi.fetchPortalGem); the pinned Java tree ends the UI
//! session but has no gem-fetch implementation. No level-name or movie lookup.
use super::{
    research_work::AiState, CreatureOrder, SpawnKind, World, WorldCreatureId, WorldObjectId,
};
use crate::movement::{position_tile, RouteRequest};
use crate::navigation::{JavaRandom, Navigable, PathFinder, Point};
use ok_assets::kwd::{catalog::object_flag, creatures::creature_flag, KwdFile};

#[derive(Clone, Copy, Debug)]
pub(super) struct GemFetch {
    player: u8,
    reaper: WorldCreatureId,
    gem: WorldObjectId,
    collected_at: Option<f64>,
}

impl World {
    pub fn portal_gem_fetcher(&self, player: u8) -> Option<WorldCreatureId> {
        let fetch = self.portal_gem_fetch?;
        (fetch.player == player && self.creature(fetch.reaper).is_some_and(|c| !c.removed))
            .then_some(fetch.reaper)
    }

    pub fn portal_gem_collected_by(&self, id: WorldCreatureId) -> bool {
        self.portal_gem_fetch
            .is_some_and(|f| f.reaper == id && f.collected_at.is_some())
    }

    /// DK2 holds the praying/pickup animation for 13 game seconds before
    /// emitting the beams (OpenKeeper 0f7986ec, SummonedReaperSystem).
    pub fn portal_gem_beams_ready(&self, id: WorldCreatureId) -> bool {
        self.portal_gem_fetch
            .filter(|f| f.reaper == id)
            .and_then(|f| f.collected_at)
            .is_some_and(|start| self.game_time >= start + 13.0)
    }

    pub(super) fn is_gem_fetcher(&self, id: WorldCreatureId) -> bool {
        self.portal_gem_fetch.is_some_and(|f| f.reaper == id)
    }

    fn level_gem_type(kwd: &KwdFile) -> Option<u8> {
        kwd.objects
            .as_ref()?
            .iter()
            .find(|(_, d)| d.flags & object_flag::OBJECT_TYPE_LEVEL_GEM != 0)
            .map(|(&id, _)| id)
    }

    pub(super) fn drop_attached_portal_gem(
        &mut self,
        kwd: &KwdFile,
        carrier: WorldCreatureId,
    ) -> Option<WorldObjectId> {
        if !self.portal_gem_creatures.contains(&carrier) {
            return None;
        }
        let kind = Self::level_gem_type(kwd)?;
        let creature = self.creature(carrier).filter(|c| c.has_map_position())?;
        let owner = creature.owner_id;
        let position = creature.position();
        self.portal_gem_creatures.remove(&carrier);
        Some(self.place_level_gem(kwd, kind, owner, position))
    }

    pub(crate) fn claim_level_result(&mut self, kwd: &KwdFile, player: u8, win: bool) -> bool {
        let first = self
            .keeper_mut(player)
            .is_some_and(|k| k.claim_result_with(win));
        if first && win {
            self.call_reaper_for_gem(kwd, player);
        }
        first
    }

    fn call_reaper_for_gem(&mut self, kwd: &KwdFile, player: u8) {
        if self.portal_gem_fetch.is_some() {
            return;
        }
        let Some(kind) = Self::level_gem_type(kwd) else {
            return;
        };
        let Some((&reaper_type, def)) = kwd
            .creatures
            .iter()
            .flat_map(|v| v.iter())
            .find(|(_, d)| d.has_flag(creature_flag::IS_HORNY))
        else {
            return;
        };
        let loose = self
            .objects()
            .find(|(id, o)| o.object_id == kind && !self.hidden_objects.contains(id))
            .map(|(id, _)| id);
        let gem = loose.or_else(|| {
            let carrier = self
                .creatures()
                .find(|(id, c)| self.portal_gem_creatures.contains(id) && c.has_map_position())
                .map(|(id, _)| id)?;
            self.drop_attached_portal_gem(kwd, carrier)
        });
        let Some(gem) = gem else { return };
        let pos = self.object(gem).unwrap().position;
        let Some(tile) = position_tile([pos[0], pos[2]]) else {
            return;
        };
        let nav = Navigable {
            owner_id: player,
            can_move_diagonally: true,
            can_fly: def.has_flag(creature_flag::CAN_FLY),
            can_walk_on_water: def.has_flag(creature_flag::CAN_WALK_ON_WATER),
            can_walk_on_lava: def.has_flag(creature_flag::CAN_WALK_ON_LAVA),
            can_break_doors: false,
        };

        let existing = self
            .creatures()
            .find(|(_, c)| {
                c.owner_id == player
                    && c.has_map_position()
                    && c.health.is_some()
                    && c.condition == super::CreatureCondition::Mobile
                    && !c.imprisoned
                    && c.tortured_info.is_none()
                    && position_tile(c.pose.position).is_some_and(|p| {
                        PathFinder::new(self, kwd, nav).find_path(p, tile).is_some()
                    })
                    && kwd
                        .creatures
                        .as_ref()
                        .and_then(|defs| defs.get(&c.creature_id))
                        .is_some_and(|d| d.has_flag(creature_flag::IS_HORNY))
                    && !c.summoned_reaper.is_some_and(|r| r.is_leaving())
            })
            .map(|(id, _)| id);
        let id = existing.or_else(|| {
            let entrance = self.gem_entrance(kwd, tile, nav);
            let level = kwd
                .level
                .as_ref()
                .and_then(|l| l.one_shot_horny_lev)
                .unwrap_or(1)
                .max(1);
            self.spawn_creature(
                kwd,
                reaper_type,
                player,
                [f32::from(entrance.0), f32::from(entrance.1)],
                level,
                SpawnKind::Conjure,
            )
        });
        let Some(reaper) = id else { return };
        let creature = &mut self.creatures[reaper.0];
        creature.clear_tasks();
        creature.attack_target = None;
        creature.heart_attack_target = None;
        creature.stop_navigation();
        if creature.summoned_reaper.is_none() {
            self.summon_reaper(reaper, self.game_time, 0.0, 0);
        }
        self.portal_gem_fetch = Some(GemFetch {
            player,
            reaper,
            gem,
            collected_at: None,
        });
    }

    fn gem_entrance(&self, kwd: &KwdFile, tile: Point, movement: Navigable) -> Point {
        let mut rng =
            JavaRandom::new(self.logic_tick as i64 ^ (i64::from(tile.0) << 16) ^ i64::from(tile.1));
        let finder = PathFinder::new(self, kwd, movement);
        for i in 0..500 {
            let dx = rng.next_int(17) as i32 - 8;
            let dy = rng.next_int(17) as i32 - 8;
            if i < 128 && dx * dx + dy * dy < 25 {
                continue;
            }
            let (Ok(x), Ok(y)) = (
                u16::try_from(i32::from(tile.0) + dx),
                u16::try_from(i32::from(tile.1) + dy),
            ) else {
                continue;
            };
            if self.tile(x, y).is_some_and(|t| {
                !Self::has_flag(
                    kwd,
                    t.terrain_id,
                    ok_assets::kwd::terrain::terrain_flag::SOLID,
                )
            }) && !self.creatures().any(|(_, c)| {
                c.has_map_position() && position_tile(c.pose.position) == Some((x, y))
            }) && finder.find_path(tile, (x, y)).is_some()
            {
                return (x, y);
            }
        }
        tile
    }

    pub(super) fn tick_gem_fetch(&mut self, kwd: &KwdFile, id: WorldCreatureId, time: f64) {
        let Some(fetch) = self
            .portal_gem_fetch
            .filter(|f| f.collected_at.is_none() && f.reaper == id)
        else {
            return;
        };
        let Some(object) = self.object(fetch.gem) else {
            return;
        };
        let gem_pos = [object.position[0], object.position[2]];
        let Some(tile) = position_tile(gem_pos) else {
            return;
        };
        let creature = &self.creatures[id.0];
        if creature.falling || creature.health.is_none() || !creature.has_map_position() {
            return;
        }
        let pos = creature.pose.position;
        // The authored pickup is on the gem tile. Only use the reach-across
        // fallback of b504608d when the gem tile really cannot be entered;
        // an adjacent, newly landed Reaper must otherwise walk to the gem.
        let from = position_tile(pos);
        let adjacent = creature.navigation().is_none()
            && (pos[0] - gem_pos[0]).powi(2) + (pos[1] - gem_pos[1]).powi(2) <= 2.25;
        let reach_across = adjacent
            && from.is_some_and(|p| {
                PathFinder::new(self, kwd, self.walking_agent(kwd, creature))
                    .find_path(p, tile)
                    .is_none()
            });
        if from == Some(tile) || reach_across {
            self.remove_object(kwd, fetch.gem);
            self.portal_gem_creatures.insert(id);
            self.portal_gem_fetch.as_mut().unwrap().collected_at = Some(time);
            let c = &mut self.creatures[id.0];
            c.clear_tasks();
            c.stop_navigation();
            c.ai_state = None;
            c.attack_target = None;
            return;
        }
        if creature
            .navigation()
            .is_some_and(|n| n.target.0.abs_diff(tile.0) <= 1 && n.target.1.abs_diff(tile.1) <= 1)
        {
            return;
        }
        let request = |target| RouteRequest {
            target,
            face: None,
            work_position: None,
        };
        if self.navigate_creature(kwd, id, request(tile), time) != CreatureOrder::Moving {
            let mut rng = JavaRandom::new(self.logic_tick as i64);
            let agent = self.walking_agent(kwd, &self.creatures[id.0]);
            let Some(side) =
                PathFinder::new(self, kwd, agent).find_random_accessible_tile(tile, 1, &mut rng)
            else {
                return;
            };
            if self.navigate_creature(kwd, id, request(side), time) != CreatureOrder::Moving {
                return;
            }
        }
        self.creatures[id.0].ai_state = Some(AiState::Wander);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{level_simulation::LevelSimulation, TriggerEvent};
    use ok_assets::kwd::{
        catalog::GameObject,
        creatures::{Creature, CreatureAttributes},
        terrain::Terrain,
        BridgeTerrainType, GameMap, LevelInfo, Tile,
    };
    use std::time::Duration;

    fn fixture() -> (KwdFile, World) {
        let creature = |id, flags| Creature {
            creature_id: id,
            flags,
            attributes: CreatureAttributes {
                hp: 100,
                width: 0.65,
                height: 1.0,
                speed: 2.0,
                run_speed: 3.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let kwd = KwdFile {
            level: Some(LevelInfo {
                ticks_per_sec: 30,
                one_shot_horny_lev: Some(4),
                ..Default::default()
            }),
            map: Some(GameMap {
                width: 17,
                height: 17,
                tiles: vec![
                    Tile {
                        terrain_id: 1,
                        player_id: 3,
                        bridge: BridgeTerrainType::None,
                        unknown: 0
                    };
                    17 * 17
                ],
            }),
            terrain_tiles: Some(
                [(
                    1,
                    Terrain {
                        terrain_id: 1,
                        ..Default::default()
                    },
                )]
                .into(),
            ),
            objects: Some(
                [(
                    57,
                    GameObject {
                        object_id: 57,
                        flags: object_flag::OBJECT_TYPE_LEVEL_GEM,
                        ..Default::default()
                    },
                )]
                .into(),
            ),
            creatures: Some(
                [
                    (22, creature(22, creature_flag::IS_HORNY)),
                    (12, creature(12, creature_flag::GENERATE_DEAD_BODY)),
                ]
                .into(),
            ),
            ..Default::default()
        };
        let world = World::new(&kwd, &[3, 4]).unwrap();
        (kwd, world)
    }

    #[test]
    fn empty_or_lost_map_does_not_invent_a_ritual() {
        let (kwd, mut w) = fixture();
        w.call_reaper_for_gem(&kwd, 3);
        assert_eq!(w.portal_gem_fetcher(3), None);
        let lord = w
            .spawn_creature(&kwd, 12, 4, [8.0, 8.0], 1, SpawnKind::Place)
            .unwrap();
        w.portal_gem_creatures.insert(lord);
        w.process_death(&kwd, lord);
        assert_eq!(w.objects().filter(|(_, o)| o.object_id == 57).count(), 1);
        assert_eq!(w.portal_gem_fetcher(3), None);
        assert_eq!(w.drop_attached_portal_gem(&kwd, lord), None);
    }

    #[test]
    fn result_claim_starts_fetch_once_and_never_on_loss() {
        for win in [false, true] {
            let (kwd, mut w) = fixture();
            w.place_level_gem(&kwd, 57, 4, [5.0, 0.0, 5.0]);
            assert!(w.claim_level_result(&kwd, 3, win));
            assert_eq!(w.portal_gem_fetcher(3).is_some(), win);
            assert!(!w.claim_level_result(&kwd, 3, !win));
            assert_eq!(w.portal_gem_fetcher(3).is_some(), win);
        }
    }

    #[test]
    fn existing_reaper_fetches_once_and_cannot_resume_other_jobs() {
        let (kwd, mut w) = fixture();
        let lord = w
            .spawn_creature(&kwd, 12, 4, [8.4, 8.0], 1, SpawnKind::Place)
            .unwrap();
        let horny = w
            .spawn_creature(&kwd, 22, 3, [8.0, 8.0], 3, SpawnKind::Place)
            .unwrap();
        w.portal_gem_creatures.insert(lord);
        w.call_reaper_for_gem(&kwd, 3);
        w.call_reaper_for_gem(&kwd, 3);
        assert_eq!(w.portal_gem_fetcher(3), Some(horny));
        assert_eq!(w.creatures().count(), 2);
        let (gem, obj) = w.objects().find(|(_, o)| o.object_id == 57).unwrap();
        assert_eq!(obj.owner_id, 4);
        assert_eq!(obj.position[0], 8.4);
        w.tick_gem_fetch(&kwd, horny, 1.0);
        assert!(w.portal_gem_collected_by(horny));
        assert!(w.object(gem).is_none());
        assert!(!w.portal_gem_beams_ready(horny));
        w.game_time = 13.999;
        assert!(!w.portal_gem_beams_ready(horny));
        w.game_time = 14.0;
        assert!(w.portal_gem_beams_ready(horny));
        w.tick_gem_fetch(&kwd, horny, 15.0);
        assert_eq!(w.creatures().count(), 2);
        assert_eq!(w.objects().count(), 0);
    }

    #[test]
    #[ignore = "requires original DK2_ROOT Level1 and catalogs"]
    fn level1_authored_lord_drops_gem_then_script_summons_and_reaper_collects() {
        let root = std::path::PathBuf::from(std::env::var_os("DK2_ROOT").unwrap());
        let map = ok_assets::kwd::resolve_real_file_name(
            &root,
            std::path::Path::new("Data/Editor/Maps/Level1.kwd"),
        )
        .unwrap();
        let mut kwd = KwdFile::load(map).unwrap();
        kwd.load_level_set(&root).unwrap();
        let players = kwd
            .players
            .as_ref()
            .unwrap()
            .keys()
            .copied()
            .collect::<Vec<_>>();
        let mut w = World::new(&kwd, &players).unwrap();
        let mut s = LevelSimulation::local_session(&w, 42, 3);
        // The map itself spawns the Lord and his guard at game start. Inflict only
        // the reported death; never inject a party, object, result, flag or timer.
        let mut killed = None;
        let mut result_at = None;
        let mut arrived_at = None;
        let mut walked = false;
        let mut previous: Option<[f32; 2]> = None;
        let mut entry = None;
        let mut saw_speech = false;
        for ms in (0..=105_000u32).step_by(100) {
            s.advance_to(&mut w, &kwd, Duration::from_millis(ms.into()), |_, _| {});
            for event in s.take_trigger_events() {
                if matches!(event, TriggerEvent::PlaySpeech { speech_id: 27, .. }) {
                    saw_speech = true;
                }
            }
            if s.pending_transition().is_some() {
                s.transition_end();
            }
            if killed.is_none() {
                let lord = w
                    .creatures()
                    .find(|(id, c)| c.trigger_id == Some(85) && w.portal_gem_creatures.contains(id))
                    .map(|(id, _)| id);
                if let Some(lord) = lord {
                    w.process_death(&kwd, lord);
                    assert!(
                        w.objects()
                            .any(|(_, o)| Some(o.object_id) == World::level_gem_type(&kwd)),
                        "physical gem at death"
                    );
                    assert_eq!(w.portal_gem_fetcher(3), None);
                    killed = Some(ms);
                }
            }
            if let Some(reaper) = w.portal_gem_fetcher(3) {
                result_at.get_or_insert(ms);
                entry.get_or_insert((w.creatures[reaper.0].pose.position, killed));
                {
                    let current = w.creatures[reaper.0].pose.position;
                    if let Some(old) = previous {
                        walked |= current != old;
                    }
                    previous = Some(current);
                }
                if w.portal_gem_collected_by(reaper) {
                    arrived_at.get_or_insert(ms);
                }
                if w.portal_gem_beams_ready(reaper) {
                    assert!(walked, "the Reaper physically approached the gem (entry={entry:?}, final={:?}, won={result_at:?}, pickup={arrived_at:?})",w.creatures[reaper.0].pose.position);
                    assert!(saw_speech);
                    assert!(result_at.unwrap() - killed.unwrap() >= 6_000);
                    assert!(ms - arrived_at.unwrap() >= 12_900);
                    return;
                }
            }
        }
        panic!("Ending did not complete: death={killed:?} win={result_at:?} pickup={arrived_at:?} speech={saw_speech}");
    }
}
