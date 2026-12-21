//! Owned data for dynamic scene draws, captured from the simulation without
//! exposing its world to the renderer.

mod creature_visual;
pub use creature_visual::{AnimInput, DigKindView, FallPhase, CreatureVisual, CreatureVisuals, animation_seconds, has_animation};

use crate::{
    movement::{position_tile, Health},
    world::{AiState, CreatureCondition, CreatureMood, CreatureTaskKind, World, WorldCreature, WorldCreatureId, FLOOR_HEIGHT, OBJECT_TORTURE_WHEEL_ID},
};

#[derive(Debug, Clone, Copy)]
pub struct SceneCreature {
    pub id: WorldCreatureId,
    pub creature_id: i16,
    pub owner_id: u8,
    pub condition: CreatureCondition,
    pub position: [f32; 3],
    pub rotation: f32,
    pub height: f32,
    pub falling: bool,
    pub tortured: bool,
    /// A possessed body/flower is hidden, but the light remains enabled.
    pub hidden_body: bool,
    pub flower: Option<SceneFlower>,
}

#[derive(Debug, Clone, Copy)]
pub struct SceneMapCreature {
    pub id: WorldCreatureId,
    pub owner_id: u8,
    pub position: [f32; 2],
    pub possessed: bool,
    pub minimap_visible: bool,
    pub full_map_visible: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct SceneFlower {
    pub center: [f32; 3],
    pub health: Health,
    pub mood: Option<CreatureMood>,
    pub activity: Option<FlowerActivity>,
    pub objective: Option<u8>,
    pub level: u8,
    pub experience: f32,
}

/// Activity center icons of CreatureFlowerControl, not the creature's tooltip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowerActivity {
    Fighting, Fear, Unconscious, Stunned, Rest, Torture, Prison,
    TakeCrate, TakeGold, Claim, Reinforce, Dig, Library, Workshop, Hungry,
    Training, Temple, Guarding, Casino, Sulk, Leaving,
}

#[derive(Debug, Clone, Copy)]
pub struct SceneShot {
    pub render_id: Option<u64>,
    pub owner_id: Option<u8>,
    pub shot_id: u8,
    pub position: [f32; 3],
    pub rotation: f32,
    pub velocity: [f32; 3],
    pub rendered_since: f64,
    pub visible: bool,
}

impl SceneShot {
    pub fn position_at(&self, subtick: f32) -> [f32; 3] {
        std::array::from_fn(|axis| self.position[axis] + self.velocity[axis] * subtick)
    }
}

#[derive(Debug, Default)]
pub struct SceneEntities {
    pub creatures: Vec<SceneCreature>,
    pub map_creatures: Vec<SceneMapCreature>,
    pub possessed_marker:Option<WorldCreatureId>,
    pub flying_shots: Vec<SceneShot>,
    pub transient_shots: Vec<SceneShot>,
    pub game_time: f64,
    pub logic_hz: u16,
}

impl SceneEntities {
    pub fn capture(world: &World, viewer: u8) -> Self {
        let mut result = Self::default();
        result.observe(world, viewer);
        result
    }

    /// Reuse the renderer's row allocations and capture only scalar state.
    /// The World already contains the viewer's fog mask.
    pub fn observe(&mut self, world: &World, viewer: u8) {
        self.game_time = world.game_time();
        self.logic_hz = world.logic_ticks_per_second();
        let possessing = world.keeper(viewer).is_some_and(|keeper| keeper.is_possession());
        let possessed_marker = world.creatures().find_map(|(id, creature)| {
            (creature.possessed_movement().is_some() && (possessing || creature.owner_id == viewer))
                .then_some(id)
        });
        self.possessed_marker=possessed_marker;
        self.map_creatures.clear();
        self.map_creatures.extend(world.creatures().filter(|(_, c)| !c.hand_carried())
            .filter_map(|(id, c)| {
                let [x, z] = c.pose.position;
                let minimap_visible = c.owner_id == viewer
                    || position_tile(c.pose.position).is_some_and(|(x, y)| world.is_explored(x, y));
                // FullscreenMapOverlay uses the integer tile under the entity,
                // not the rounded position used by MinimapMarkerPainter.
                let full_map_visible = u16::try_from(x as i32).ok()
                    .zip(u16::try_from(z as i32).ok())
                    .is_some_and(|(x, y)| world.is_explored(x, y));
                (minimap_visible || full_map_visible).then_some(SceneMapCreature {
                    id, owner_id: c.owner_id, position: c.pose.position,
                    possessed: possessed_marker == Some(id), minimap_visible, full_map_visible,
                })
            }));
        self.creatures.clear();
        self.creatures.extend(world.visible_creatures().map(|(id, creature)| SceneCreature {
            id,
            creature_id: creature.creature_id,
            owner_id: creature.owner_id,
            condition: creature.condition,
            position: creature.position(),
            rotation: creature.pose.rotation,
            height: creature.height,
            falling: creature.is_falling(),
            tortured: creature.is_tortured(),
            hidden_body: possessing && creature.possessed_movement().is_some(),
            flower: creature.health.map(|health| flower(world, id, creature, health)),
        }));
        self.flying_shots.clear();
        self.flying_shots.extend(world.shots().iter().map(|shot| SceneShot {
            render_id: Some(shot.render_id), owner_id: Some(shot.owner_id),
            shot_id: shot.shot_id,
            position: shot.position,
            rotation: shot.rotation,
            velocity: shot.velocity,
            rendered_since: shot.rendered_since,
            visible: shot_visible(world, shot.position),
        }));
        self.transient_shots.clear();
        self.transient_shots.extend(world.shot_visuals().iter().map(|shot| SceneShot {
            render_id: None, owner_id: None,
            shot_id: shot.shot_id,
            position: shot.position,
            rotation: 0.0,
            velocity: [0.0; 3],
            rendered_since: shot.rendered_since,
            visible: shot_visible(world, shot.position),
        }));
    }

    pub fn has_shots(&self) -> bool {
        !self.flying_shots.is_empty() || !self.transient_shots.is_empty()
    }
}

pub fn shot_visible(world: &World, [x, _, z]: [f32; 3]) -> bool {
    position_tile([x, z]).is_some_and(|(x, y)| world.is_visible(x, y))
}

fn flower(
    world: &World, id: WorldCreatureId, creature: &WorldCreature, health: Health,
) -> SceneFlower {
    let tile = position_tile(creature.pose.position);
    let mut center = creature.position();
    center[1] += creature.height;
    if let Some((x, y)) = tile.filter(|_| creature.is_tortured()) {
        let wall_wheel = world.objects().find_map(|(_, object)| {
            (object.object_id == OBJECT_TORTURE_WHEEL_ID && object.position[1] > FLOOR_HEIGHT
                && position_tile([object.position[0], object.position[2]]) == Some((x, y)))
                .then_some(object.position)
        });
        if let Some(wheel) = wall_wheel {
            let towards = [f32::from(x) - wheel[0], f32::from(y) - wheel[2]];
            let length = towards[0].hypot(towards[1]);
            if length > 0.0 {
                const WALL_WHEEL_DISTANCE: f32 = 0x1C2 as f32 / 4096.0;
                center[0] += towards[0] / length * WALL_WHEEL_DISTANCE;
                center[2] += towards[1] / length * WALL_WHEEL_DISTANCE;
            }
        }
    }
    let experience = if creature.experience_to_next_level > 0 {
        (creature.experience as f32 / creature.experience_to_next_level as f32).clamp(0.0, 1.0)
    } else { 0.0 };
    SceneFlower {
        center, health, mood: creature.mood().copied(),
        activity: flower_activity(creature, world.gold_work_target(id).is_some()),
        objective: creature.player_objective(), level: creature.level, experience,
    }
}

fn flower_activity(creature: &WorldCreature, hauling_gold: bool) -> Option<FlowerActivity> {
    use FlowerActivity::*;
    if creature.condition == CreatureCondition::Unconscious {
        return Some(Unconscious);
    }
    if creature.is_tortured() {
        return Some(Torture);
    }
    if creature.is_imprisoned() {
        return Some(Prison);
    }

    Some(match creature.ai_state()? {
        AiState::CastSpell | AiState::Fight | AiState::MeleeAttack => Fighting,
        AiState::Flee => Fear,
        AiState::Stunned => Stunned,
        AiState::Sleeping | AiState::HeroRecuperating => Rest,
        AiState::Work => match creature.current_task_kind() {
            _ if hauling_gold => TakeGold,
            _ if creature.guard_work().is_some() => Guarding,
            _ if creature.gamble_work().is_some() => Casino,
            _ if creature.torture_work().is_some() => Torture,
            CreatureTaskKind::CarryCreatureToLair | CreatureTaskKind::CaptureEnemyCreature
            | CreatureTaskKind::CarryCreatureToJail | CreatureTaskKind::CarryObjectToStorage
            | CreatureTaskKind::CarryCorpseToGraveyard | CreatureTaskKind::RescueCreature
            | CreatureTaskKind::FetchTrapCrate | CreatureTaskKind::DeliverTrapCrate
            | CreatureTaskKind::FetchDoorCrate | CreatureTaskKind::DeliverDoorCrate => TakeCrate,
            CreatureTaskKind::CarryGoldToTreasury => TakeGold,
            CreatureTaskKind::ClaimTile | CreatureTaskKind::ClaimRoom
            | CreatureTaskKind::FetchObject | CreatureTaskKind::FetchCorpse => Claim,
            CreatureTaskKind::RepairWall | CreatureTaskKind::ClaimWall => Reinforce,
            CreatureTaskKind::DigTile => Dig,
            CreatureTaskKind::ClaimLair | CreatureTaskKind::GoToSleep => Rest,
            CreatureTaskKind::Research => Library,
            CreatureTaskKind::Manufacture => Workshop,
            CreatureTaskKind::GoToEat => Hungry,
            CreatureTaskKind::Train => Training,
            CreatureTaskKind::Pray => Temple,
            CreatureTaskKind::Sulk => Sulk,
            CreatureTaskKind::Leave => Leaving,
            _ => return None,
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ok_assets::kwd::{
        catalog2::{shot_flag, Shot}, terrain::{terrain_flag, Terrain},
        BridgeTerrainType, GameMap, KwdFile, LevelInfo, Tile,
    };

    fn fixture() -> (KwdFile, World) {
        let kwd = KwdFile {
            map: Some(GameMap { width: 4, height: 4, tiles: vec![Tile {
                terrain_id: 1, player_id: 2, bridge: BridgeTerrainType::None, unknown: 0,
            }; 16] }),
            level: Some(LevelInfo { ticks_per_sec: 20, ..LevelInfo::default() }),
            terrain_tiles: Some([
                (1, Terrain { terrain_id: 1, ..Terrain::default() }),
                (2, Terrain { terrain_id: 2, name: "Rock".into(),
                    flags: terrain_flag::SOLID, ..Terrain::default() }),
            ].into_iter().collect()),
            shots: Some([(8, Shot {
                shot_id: 8, flags: shot_flag::MOVE_TOWARDS_TARGET, speed: 1.0, health: 20,
                ..Shot::default()
            })].into_iter().collect()),
            ..KwdFile::default()
        };
        let world = World::new(&kwd, &[3, 4]).unwrap();
        (kwd, world)
    }

    #[test]
    fn visual_snapshots_retain_carried_and_fogged_creatures_without_leaking_footsteps() {
        let (kwd, mut world) = fixture();
        let id = world.push_test_creature([1., 2.], 3, false, true);
        let initial = CreatureVisuals::capture(&world, &kwd);
        assert_eq!(initial.logic_hz, 20);
        assert_eq!(initial.get(id).unwrap().visible_tile, Some((1, 2)));
        assert!(!initial.get(id).unwrap().animation.hand_carried);
        assert_eq!(world.take_hand_creature_by_id(3, id), Some(id));
        world.enable_fog_of_war(&kwd, 3);
        world.fog_of_war_mut().unwrap().clear();
        let held = CreatureVisuals::capture(&world, &kwd);
        let carried = held.get(id).expect("hand viewport retains an owned animation record");
        assert!(carried.animation.hand_carried);
        assert_eq!(carried.visible_tile, None);
        assert!(!carried.in_water);
        assert!(SceneEntities::capture(&world, 3).creatures.is_empty());
        // Publishing a new view must not mutate the previous observation.
        assert_eq!(initial.get(id).unwrap().visible_tile, Some((1, 2)));
        assert!(!initial.get(id).unwrap().animation.hand_carried);
    }

    #[test]
    fn scene_rows_own_pose_and_capture_authoritative_fog_before_extrapolation() {
        let (kwd, mut world) = fixture();
        let target = world.push_test_creature([2.0, 1.0], 4, false, true);
        world.tile_mut(2, 1).unwrap().set_selected(true, 3);
        assert!(world.fire_shot(&kwd, 8, 0, 0, 3,
            [0.9, FLOOR_HEIGHT, 1.0], Some(target), None, 10.0));
        let mut view = SceneEntities::capture(&world, 3);
        assert_eq!(view.creatures[0].id, target);
        assert!(view.creatures[0].flower.is_some());
        let frozen = view.creatures[0];
        let capacity = view.creatures.capacity();

        world.enable_fog_of_war(&kwd, 3);
        world.fog_of_war_mut().unwrap().clear();
        view.observe(&world, 3);
        assert!(view.creatures.is_empty());
        assert_eq!(view.creatures.capacity(), capacity);
        assert_eq!(frozen.position, [2.0, FLOOR_HEIGHT, 1.0]);
        assert!(view.has_shots());
        assert!(!view.flying_shots[0].visible);
        world.fog_of_war_mut().unwrap().reveal_script_tiles(&[(1, 1)], true);
        view.observe(&world, 3);
        let shot = view.flying_shots[0];
        assert_eq!(shot.owner_id, Some(3));
        assert!(shot.render_id.is_some());
        assert!(shot.visible);
        assert!(shot.position_at(0.7)[0] >= 1.5);
        assert!(!world.is_visible(2, 1));
        assert_eq!(shot.position, [0.9, FLOOR_HEIGHT, 1.0]);
    }
}
