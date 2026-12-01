//! Порт `SteeringUtils`, `EntitySteeringFactory` и `MovementSystem` из OpenKeeper
//! (GPL-3.0-or-later). Численные правила следования — gdx-ai 1.8.2 `LinePath`,
//! `FollowPath`, `Arrive`, `ReachOrientation`, `PrioritySteering` (Apache-2.0).

use crate::navigation::{MapPath, Point};
use crate::world::WorldDoorId;

/// Проекция позиции jME на XZ; центры тайлов имеют целые координаты.
pub type PlanePoint = [f32; 2];

pub fn position_tile([x, z]: PlanePoint) -> Option<Point> {
    // Math.round(float) округляет половины в сторону +∞, в том числе -0.5.
    let tile = |v| u16::try_from((f64::from(v) + 0.5).floor() as i32).ok();
    Some((tile(x)?, tile(z)?))
}

fn tile_center((x, y): Point) -> PlanePoint {
    [f32::from(x), f32::from(y)]
}

#[derive(Debug, Clone, Copy)]
pub struct RouteRequest {
    pub target: Point,
    pub face: Option<Point>,
    pub work_position: Option<PlanePoint>,
}

#[derive(Debug, PartialEq)]
pub struct Route {
    pub target: Point,
    pub face: Option<Point>,
    pub waypoints: Vec<PlanePoint>,
}

#[derive(Debug, PartialEq)]
pub enum RoutePlan {
    Unreachable,
    /// Дверь на первом шаге. Контроллер существа должен начать бой.
    AttackDoor(WorldDoorId),
    Navigate(Route),
}

impl Route {
    pub(crate) fn plan(
        mut path: MapPath,
        position: PlanePoint,
        mut request: RouteRequest,
        mut door_to_break: impl FnMut(Point) -> Option<WorldDoorId>,
    ) -> RoutePlan {
        if let Some((i, door)) = path
            .points
            .iter()
            .copied()
            .enumerate()
            .skip(1)
            .find_map(|(i, tile)| Some((i, door_to_break(tile)?)))
        {
            if i == 1 {
                return RoutePlan::AttackDoor(door);
            }
            request.target = path.points[i - 1];
            request.face = Some(path.points[i]);
            request.work_position = None;
            path.points.truncate(i);
        }

        let mut waypoints: Vec<_> = path.points.into_iter().map(tile_center).collect();
        if let Some(work) = request.work_position {
            // Последний центр заменяется, иначе путь к рабочей позиции может
            // развернуться на себя. Даже внутри одного тайла нужен отрезок.
            if waypoints.len() > 1 {
                waypoints.pop();
            }
            if let Some(start) = waypoints.first_mut() {
                *start = position;
            } else {
                waypoints.push(position);
            }
            waypoints.push(work);
        }
        RoutePlan::Navigate(Route {
            target: request.target,
            face: request.face,
            waypoints,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct PathRetry {
    pub goal: Point,
    pub failed_at: f64,
}

impl PathRetry {
    pub fn is_waiting(self, goal: Point, now: f64) -> bool {
        self.goal == goal && now - self.failed_at < 5.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    pub position: PlanePoint,
    pub rotation: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct Health {
    pub current: i32,
    pub maximum: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    Land,
    Water,
    Lava,
}

/// `MovementSystem.getMaxSpeed`: не меняет исходное ускорение существа.
pub fn max_speed(
    speed: f32,
    health: Option<Health>,
    worker: bool,
    flying: bool,
    ground: Ground,
) -> f32 {
    let speed = if !worker && health.is_some_and(|h| h.current < h.maximum * 20 / 100) {
        speed * 0.5
    } else {
        speed
    };
    if flying {
        return speed;
    }
    match ground {
        Ground::Land => speed,
        Ground::Water => speed * 0.5,
        Ground::Lava => speed * 1.5,
    }
}

const NEAR_ZERO: f32 = 0.01;
const ANGULAR_LIMIT: f32 = 20.0;
const PATH_OFFSET: f32 = 0.2;
const DECELERATION_RADIUS: f32 = 0.2;
const ARRIVAL_TOLERANCE: f32 = 0.1;

#[derive(Debug)]
struct Segment {
    begin: PlanePoint,
    end: PlanePoint,
    length: f32,
    cumulative: f32,
}

/// Состояние `MovementSystem` для одной активной цели. Тикает отдельно от ИИ.
#[derive(Debug)]
pub struct Steering {
    target: Point,
    segments: Vec<Segment>,
    face_angle: Option<f32>,
    acceleration: f32,
    velocity: PlanePoint,
    angular_velocity: f32,
    /// Собственная поза агента (`SteerableEntity`): Java берёт её из `Position`
    /// при создании руления и дальше только пишет обратно, внешние телепорты
    /// (например, `sleep()` на кровать) перетираются на следующем шаге.
    agent: Option<Pose>,
}

impl Steering {
    pub fn new(route: &Route, base_speed: f32) -> Option<Self> {
        if route.waypoints.len() < 2 && route.face.is_none() {
            return None;
        }
        let mut cumulative = 0.0;
        let segments = route
            .waypoints
            .windows(2)
            .map(|p| {
                let length = len(sub(p[0], p[1]));
                cumulative += length;
                Segment {
                    begin: p[0],
                    end: p[1],
                    length,
                    cumulative,
                }
            })
            .collect();
        let face_angle = route.face.map(|tile| {
            let end = route
                .waypoints
                .last()
                .copied()
                .unwrap_or_else(|| tile_center(route.target));
            vector_angle(sub(tile_center(tile), end))
        });
        Some(Self {
            target: route.target,
            segments,
            face_angle,
            acceleration: base_speed * 4.0,
            velocity: [0.0; 2],
            angular_velocity: 0.0,
            agent: None,
        })
    }

    pub(crate) fn target(&self) -> Point {
        self.target
    }

    /// Позиция агента, по которой Java считает скорость (`getMaxSpeed`).
    pub(crate) fn agent_position(&self) -> Option<PlanePoint> {
        self.agent.map(|agent| agent.position)
    }

    /// Возвращает `false` в тот такт, когда Java снимает компонент `Navigation`.
    pub fn step(&mut self, real_pose: &mut Pose, speed: f32, tpf: f32) -> bool {
        // Агент создаётся из `Position` в первом шаге (processAddedEntities).
        let mut agent = *self.agent.get_or_insert(*real_pose);
        let pose = &mut agent;
        let mut linear = self.follow_path(pose.position, speed);
        let mut angular = 0.0;
        let mut orientation = -pose.rotation;
        if length_squared(linear) <= 0.001 * 0.001 {
            if let Some(face) = self.face_angle {
                linear = [0.0; 2];
                angular = self.orient(face - orientation);
            }
        }
        if linear == [0.0; 2]
            && angular == 0.0
            && length_squared(self.velocity) < NEAR_ZERO
            && self.angular_velocity.abs() < NEAR_ZERO
        {
            return false;
        }

        if linear == [0.0; 2] {
            self.velocity = scale(self.velocity, 0.8);
        }
        self.velocity = limit(add_scaled(self.velocity, linear, tpf), speed);
        pose.position = add_scaled(pose.position, self.velocity, tpf);

        // Vector2.isZero(margin) у libGDX сравнивает квадрат с margin.
        if length_squared(self.velocity) < NEAR_ZERO {
            if angular == 0.0 {
                self.angular_velocity *= 0.7;
            }
            self.angular_velocity = (self.angular_velocity
                + angular.clamp(-ANGULAR_LIMIT, ANGULAR_LIMIT) * tpf)
                .clamp(-ANGULAR_LIMIT, ANGULAR_LIMIT);
            if self.angular_velocity.abs() >= NEAR_ZERO {
                orientation += self.angular_velocity * tpf;
            }
        } else {
            let new_orientation = vector_angle(self.velocity);
            self.angular_velocity = new_orientation - orientation;
            orientation = new_orientation;
        }
        pose.rotation = -orientation;
        self.agent = Some(agent);
        *real_pose = agent;
        true
    }

    fn orient(&self, angle: f32) -> f32 {
        use std::f32::consts::{PI, TAU};
        let mut rotation = angle.abs() % TAU;
        if rotation > PI {
            rotation -= TAU;
        }
        if angle < 0.0 {
            rotation = -rotation;
        }
        let size = rotation.abs();
        if size <= ARRIVAL_TOLERANCE {
            return 0.0;
        }
        let mut desired = ANGULAR_LIMIT;
        if size <= DECELERATION_RADIUS {
            desired *= size / DECELERATION_RADIUS;
        }
        desired *= rotation / size;
        let acceleration = (desired - self.angular_velocity) / 0.001;
        if acceleration.abs() > ANGULAR_LIMIT {
            acceleration * (ANGULAR_LIMIT / acceleration.abs())
        } else {
            acceleration
        }
    }

    fn follow_path(&self, position: PlanePoint, speed: f32) -> PlanePoint {
        let Some(last) = self.segments.last() else {
            return [0.0; 2];
        };
        // LinePath выбирает ближайший отрезок по всему пути; при равном
        // расстоянии остаётся первый, а не последний посещённый.
        let mut nearest = f32::INFINITY;
        let mut distance = 0.0;
        for segment in &self.segments {
            let axis = sub(segment.end, segment.begin);
            let axis_len2 = length_squared(axis);
            let projected = if axis_len2 != 0.0 {
                let t = dot(sub(position, segment.begin), axis) / axis_len2;
                add_scaled(segment.begin, axis, t.clamp(0.0, 1.0))
            } else {
                segment.begin
            };
            let error = length_squared(sub(projected, position));
            if error < nearest {
                nearest = error;
                distance = segment.cumulative - len(sub(projected, segment.end));
            }
        }
        let lookahead = distance + PATH_OFFSET;
        let target_distance = lookahead.min(last.cumulative);
        let segment = self
            .segments
            .iter()
            .find(|s| s.cumulative >= target_distance)
            .unwrap_or(last);
        let target = if segment.length != 0.0 {
            add_scaled(
                segment.end,
                sub(segment.begin, segment.end),
                (segment.cumulative - target_distance) / segment.length,
            )
        } else {
            segment.end
        };
        let to_target = sub(target, position);
        let distance = len(to_target);
        if lookahead <= last.cumulative - DECELERATION_RADIUS {
            return if distance == 0.0 {
                [0.0; 2]
            } else {
                scale(
                    [to_target[0] / distance, to_target[1] / distance],
                    self.acceleration,
                )
            };
        }
        if distance <= ARRIVAL_TOLERANCE {
            return [0.0; 2];
        }
        let speed = if distance <= DECELERATION_RADIUS {
            speed * (distance / DECELERATION_RADIUS)
        } else {
            speed
        };
        let desired = scale(to_target, speed / distance);
        limit(scale(sub(desired, self.velocity), 10.0), self.acceleration)
    }
}

fn vector_angle([x, z]: PlanePoint) -> f32 {
    f64::from(-x).atan2(f64::from(z)) as f32
}

pub(crate) fn distance_squared(a: PlanePoint, b: PlanePoint) -> f32 {
    length_squared(sub(a, b))
}

fn sub(a: PlanePoint, b: PlanePoint) -> PlanePoint {
    [a[0] - b[0], a[1] - b[1]]
}

fn add_scaled(a: PlanePoint, b: PlanePoint, factor: f32) -> PlanePoint {
    [a[0] + b[0] * factor, a[1] + b[1] * factor]
}

fn scale(v: PlanePoint, factor: f32) -> PlanePoint {
    [v[0] * factor, v[1] * factor]
}

fn dot(a: PlanePoint, b: PlanePoint) -> f32 {
    a[0] * b[0] + a[1] * b[1]
}

fn length_squared(v: PlanePoint) -> f32 {
    dot(v, v)
}

fn len(v: PlanePoint) -> f32 {
    length_squared(v).sqrt()
}

fn limit(v: PlanePoint, max: f32) -> PlanePoint {
    let length2 = length_squared(v);
    let max2 = max * max;
    if length2 > max2 {
        scale(v, (max2 / length2).sqrt())
    } else {
        v
    }
}
