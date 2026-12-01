//! Состояния `CreatureViewSystem` и проигрывание KMF в `CreatureViewControl`.

use std::collections::HashMap;

use ok_assets::kwd::art::{art_resource_flag, ArtResource, ArtResourceData};
use ok_assets::kwd::creatures::animation_type as animation;
use ok_assets::kwd::KwdFile;
use ok_game::world::{CreatureCondition, WorldCreature, WorldCreatureId};
use ok_game::World;

use crate::mesh_cache::{AnimationInfo, MeshCache, MeshData};

const CLIP_FPS: f32 = 30.0;

#[derive(Default)]
pub(crate) struct CreatureViews(HashMap<WorldCreatureId, CreatureView>);

struct CreatureView {
    animation: u8,
    clip_time: f64,
    last_position: [f32; 2],
}

impl CreatureViews {
    /// Как в `CreatureViewSystem`, состояние меняется в конце такта логики,
    /// а не в момент, когда отдельный такт движения удалил `Navigation`.
    pub(crate) fn observe(&mut self, world: &World) {
        self.0.retain(|id, _| world.creature(*id).is_some());
        for (id, creature) in world.creatures() {
            let animation = target_animation(creature);
            let view = self.0.entry(id).or_insert(CreatureView {
                animation,
                clip_time: 0.0,
                last_position: creature.pose.position,
            });
            if view.animation != animation {
                view.animation = animation;
                view.clip_time = 0.0;
            }
        }
    }

    pub(crate) fn advance(&mut self, world: &World, kwd: &KwdFile, dt: f32) {
        let Some(definitions) = &kwd.creatures else {
            return;
        };
        for (id, creature) in world.creatures() {
            let Some(view) = self.0.get_mut(&id) else {
                continue;
            };
            let position = creature.pose.position;
            let speed = if view.animation == animation::WALK {
                definitions
                    .get(&creature.creature_id)
                    .and_then(|def| def.animation(view.animation))
                    .map_or(1.0, |resource| {
                        walk_speed(
                            &resource.data,
                            position[0] - view.last_position[0],
                            position[1] - view.last_position[1],
                            dt,
                            world.logic_ticks_per_second(),
                        )
                    })
            } else {
                1.0
            };
            view.last_position = position;
            view.clip_time += f64::from(dt * speed);
        }
    }

    pub(crate) fn mesh(
        &self,
        id: WorldCreatureId,
        creature: &WorldCreature,
        kwd: &KwdFile,
        meshes: &mut MeshCache,
    ) -> Option<MeshData> {
        let view = self.0.get(&id)?;
        let resource = kwd
            .creatures
            .as_ref()?
            .get(&creature.creature_id)?
            .animation(view.animation)?;
        let Some(main) = meshes.animation_info(&resource.name) else {
            return meshes.get(&resource.name).cloned();
        };
        let start = companion(
            resource,
            art_resource_flag::HAS_START_ANIMATION,
            "Start",
            meshes,
        );
        let end = companion(
            resource,
            art_resource_flag::HAS_END_ANIMATION,
            "End",
            meshes,
        );
        let repeat = matches!(view.animation, animation::WALK | animation::DIG | animation::RESEARCHING);
        let (part, frame) = clip_pose(
            view.clip_time,
            start.as_ref().map_or(0, |(_, frames)| *frames),
            main,
            end.as_ref().map_or(0, |(_, frames)| *frames),
            repeat,
        );
        let name = match part {
            ClipPart::Start => &start.as_ref()?.0,
            ClipPart::Main => &resource.name,
            ClipPart::End => &end.as_ref()?.0,
        };
        meshes.get_frame(name, frame as f32)
    }
}

fn target_animation(creature: &WorldCreature) -> u8 {
    if creature.navigation().is_some() {
        animation::WALK
    } else {
        match creature.condition {
            CreatureCondition::Dead => animation::DEATH_POSE,
            CreatureCondition::Unconscious => animation::DIE,
            CreatureCondition::Mobile if creature.dig_work().is_some() => animation::DIG,
            CreatureCondition::Mobile if creature.research_work().is_some() => {
                animation::RESEARCHING
            }
            CreatureCondition::Mobile => animation::IDLE_1,
        }
    }
}

fn walk_speed(data: &ArtResourceData, dx: f32, dz: f32, dt: f32, logic_hz: u16) -> f32 {
    let ArtResourceData::AnimatingMesh {
        frames,
        fps,
        start_dist,
        ..
    } = *data
    else {
        return 0.0;
    };
    if start_dist == 0 || dt <= 0.0 {
        return 0.0;
    }
    let (x, z) = (dx.abs(), dz.abs());
    let per_second = fps as f32 * (x.max(z) + x.min(z) / 2.0) * 4096.0 / f32::from(start_dist) / dt;
    let limit = frames as f32 * f32::from(logic_hz) * 4095.0 / 4096.0;
    per_second.min(limit) / CLIP_FPS
}

fn companion(
    resource: &ArtResource,
    flag: u32,
    suffix: &str,
    meshes: &mut MeshCache,
) -> Option<(String, u32)> {
    if resource.flags & flag == 0 {
        return None;
    }
    let name = format!("{}{suffix}", resource.name);
    let frames = meshes.animation_info(&name)?.frames;
    Some((name, frames))
}

#[derive(Debug, PartialEq, Eq)]
enum ClipPart {
    Start,
    Main,
    End,
}

fn duration(frames: u32) -> f64 {
    f64::from(frames as f32 / CLIP_FPS)
}

/// `KmfModelLoader` puts key i at (i + 1)/30. `DefaultPoseTrackEvaluator`
/// uses the next key, holds frame 0 before the first key, and clamps at the end.
fn pose_at(time: f64, frames: u32) -> u32 {
    if frames <= 1 || time < duration(1) {
        return 0;
    }
    let (mut low, mut high) = (0, frames);
    while low < high {
        let mid = low + (high - low) / 2;
        if duration(mid + 1) < time {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low.clamp(1, frames - 1)
}

fn clip_pose(
    time: f64,
    start: u32,
    main: AnimationInfo,
    end: u32,
    repeat: bool,
) -> (ClipPart, u32) {
    if time < duration(start) {
        return (ClipPart::Start, pose_at(time, start));
    }
    let time = time - duration(start);
    let length = duration(main.frames);
    if !repeat && end != 0 && time >= length {
        return (ClipPart::End, pose_at(time - length, end));
    }
    let time = if repeat && length > 0.0 {
        if main.cycle {
            let cycle = time.rem_euclid(2.0 * length);
            cycle.min(2.0 * length - cycle)
        } else {
            time.rem_euclid(length)
        }
    } else {
        time
    };
    (ClipPart::Main, pose_at(time, main.frames))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_uses_jme_key_times_and_never_wraps_an_inactive_clip() {
        assert_eq!(pose_at(duration(1) - 0.001, 5), 0);
        assert_eq!(pose_at(duration(1), 5), 1);
        assert_eq!(pose_at(duration(3), 5), 2);
        assert_eq!(pose_at(20.0, 5), 4);
        let info = AnimationInfo {
            frames: 30,
            cycle: false,
        };
        assert_eq!(clip_pose(0.02, 15, info, 10, true), (ClipPart::Start, 0));
        assert_eq!(clip_pose(1.7, 15, info, 10, false), (ClipPart::End, 5));
        assert_eq!(clip_pose(3.0, 15, info, 10, false), (ClipPart::End, 9));
        assert_eq!(clip_pose(3.0, 15, info, 0, false), (ClipPart::Main, 29));
        assert_eq!(clip_pose(1.51, 15, info, 10, true), (ClipPart::Main, 0));
    }

    #[test]
    fn clamp_cycles_forward_and_back_and_wrap_repeats_forward() {
        let cycle = AnimationInfo {
            frames: 30,
            cycle: true,
        };
        let wrap = AnimationInfo {
            cycle: false,
            ..cycle
        };
        assert_eq!(clip_pose(0.24, 0, cycle, 0, true), (ClipPart::Main, 7));
        assert_eq!(clip_pose(1.76, 0, cycle, 0, true), (ClipPart::Main, 7));
        assert_eq!(clip_pose(1.76, 0, wrap, 0, true), (ClipPart::Main, 22));
    }

    #[test]
    fn walking_plays_to_distance_and_is_capped_by_level_rate() {
        let data = ArtResourceData::AnimatingMesh {
            frames: 25,
            fps: 25,
            start_dist: 4096,
            end_dist: 0,
        };
        assert!((walk_speed(&data, 0.08, -0.04, 0.1, 4) - 25.0 / 30.0).abs() < 0.00001);
        assert_eq!(walk_speed(&data, 0.0, 0.0, 0.1, 4), 0.0);
        assert_eq!(
            walk_speed(&data, 6.0, 0.0, 0.1, 4),
            100.0 * 4095.0 / 4096.0 / 30.0
        );
    }
}
