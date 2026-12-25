//! Computer robots know the floors of an arena: they go round a pit or over its bridge, brake
//! before an edge, find their way out of a pit and don't stay in a trap. The original's robots
//! know only the lines and points of the arena script, and drive into pits.
mod floors;

use super::while_on;
use crate::{
    battle::{
        Session,
        ai::{self, Course, Courses},
        ai_tactics::{Rect, Tactic},
        arena::Zone,
    },
    gameplay::{RobotBody, damage::BodyParts},
};
use arena_core::match_rules::Mode;
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use floors::Floors;
use std::{collections::BTreeMap, f32::consts::FRAC_PI_2};

pub(super) const ID: &str = "smart-driving";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        while_on(ID, steer.after(ai::plan).before(ai::act)),
    );
}

/// Seconds that a robot needs to change its course.
const REACTION: f32 = 0.4;
/// Metres of floor that a robot looks at before it creeps on.
const AHEAD: f32 = 0.8;
/// Metres of floor that a robot looks at before it turns that way.
const OUTLOOK: f32 = 2.2;
/// Metres from an edge at which the wheels are about to leave the floor.
const BRINK: f32 = 0.3;
/// Metres beside a trap that are as bad as the trap.
const SINGED: f32 = 0.6;
/// Seconds that a robot fights on in a trap before it gets out.
const ENDURANCE: f32 = 3.0;
/// Seconds that a robot which wants to move may stand before it frees itself.
const PATIENCE: f32 = 1.5;

/// The arena's floors, as the robots know them.
#[derive(Default)]
struct Ground {
    age: f32,
    /// Where the parts of the arena were when `floors` was built.
    parts: Vec<(Entity, Transform)>,
    floors: Option<Floors>,
}
impl Ground {
    /// Table tops tilt and trapdoors open, so look again every second.
    fn look(
        &mut self,
        meshes: &[(Entity, Vec<[Vec3; 3]>)],
        arena: impl Fn(Entity) -> Option<Transform>,
    ) -> Option<&Floors> {
        self.age -= crate::STEP as f32;
        let same = |parts: &[(Entity, Transform)]| {
            parts.len() == meshes.len() && parts.iter().zip(meshes).all(|(a, b)| a.0 == b.0)
        };
        if self.age <= 0.0 || !same(&self.parts) {
            self.age = 1.0;
            let parts: Vec<_> = meshes
                .iter()
                .map(|(part, _)| (*part, arena(*part).unwrap_or_default()))
                .collect();
            let still = same(&self.parts)
                && parts.iter().zip(&self.parts).all(|((_, now), (_, then))| {
                    now.translation.distance(then.translation) < 0.05
                        && now.rotation.angle_between(then.rotation) < 0.01
                });
            if !still {
                let triangles: Vec<_> = meshes
                    .iter()
                    .filter_map(|(part, triangles)| Some((arena(*part)?, triangles)))
                    .flat_map(|(at, triangles)| {
                        let world = move |t: &[Vec3; 3]| t.map(|v| at.transform_point(v));
                        triangles.iter().map(world)
                    })
                    .collect();
                self.floors = Floors::new(&triangles);
                self.parts = parts;
            }
        }
        self.floors.as_ref()
    }
}

/// What a robot remembers of its way.
struct Memory {
    body: Entity,
    /// Room that the middle of the robot needs beside a wall or an edge.
    radius: f32,
    looks_in: f32,
    /// Where to drive first when the straight way is not clear.
    detour: Option<Vec2>,
    /// Seconds spent in or right beside a trap. They count for less on the way through.
    heat: f32,
    /// Seconds that the robot stands although it wants to move.
    stalled: f32,
    /// Seconds since the robot began to free itself, and where that was.
    freeing: f32,
    stuck_at: Vec2,
    /// A car turns round by backing away with its wheels the other way. They take a while to
    /// swing over, so it keeps at it until it is in line.
    backs: bool,
}

#[allow(clippy::too_many_arguments)]
fn steer(
    session: Res<Session>,
    mut courses: ResMut<Courses>,
    poses: Query<&Transform, With<RobotBody>>,
    velocities: Query<&Velocity, With<RobotBody>>,
    arena: Query<&Transform, Without<RobotBody>>,
    mut ground: Local<Ground>,
    mut memories: Local<BTreeMap<u32, Memory>>,
) {
    if courses.0.is_empty() {
        return;
    }
    let state = &session.arena_state;
    let part = |part: Entity| arena.get(part).ok().copied();
    let Some(floors) = ground.look(state.ai_obstacles.meshes(), part) else {
        return;
    };
    let zones = session.hazards_runtime.iter().flat_map(|trap| &trap.zones);
    let traps: Vec<Rect> = zones.map(area).collect();
    let hill = state
        .king
        .as_ref()
        .filter(|_| session.mode == Mode::KingOfHill);
    let robot = |id: u32| session.robots.iter().find(|robot| robot.id == id);
    let place = |id: u32| {
        let pose = poses.get(*robot(id)?.bodies.first()?).ok()?;
        Some(pose.translation)
    };
    for course in &mut courses.0 {
        let (Some(robot), Some(at)) = (robot(course.robot), place(course.robot)) else {
            continue;
        };
        let body = robot.bodies[0];
        let known = memories.get(&robot.id).is_some_and(|m| m.body == body);
        if !known {
            let radius = reach(&robot.bodies, &robot.damage.bodies, &poses).clamp(0.8, 1.8);
            memories.insert(
                robot.id,
                Memory {
                    body,
                    radius,
                    looks_in: 0.0,
                    detour: None,
                    heat: 0.0,
                    stalled: 0.0,
                    freeing: 0.0,
                    stuck_at: Vec2::ZERO,
                    backs: false,
                },
            );
        }
        let Some(memory) = memories.get_mut(&robot.id) else {
            continue;
        };
        let target = course.target.and_then(place);
        // Off the hill, the hill comes first.
        let goal = match (course.destination, hill, target) {
            (Some(_), Some(hill), _) => Some(((hill.min + hill.max) * 0.5).with_y(hill.min.y)),
            (Some(_), None, target) => target,
            (None, ..) => None,
        };
        let velocity = velocities.get(body).map_or(Vec2::ZERO, |v| v.linear.xz());
        let counting_out = session.immobility_countdown[robot.id as usize - 1] > 0;
        memory.steer(course, floors, &traps, at, goal, velocity, counting_out);
    }
}

impl Memory {
    #[allow(clippy::too_many_arguments)]
    fn steer(
        &mut self,
        course: &mut Course,
        floors: &Floors,
        traps: &[Rect],
        at: Vec3,
        goal: Option<Vec3>,
        velocity: Vec2,
        counting_out: bool,
    ) {
        let (step, location, radius) = (crate::STEP as f32, at.xz(), self.radius);
        let trapped = traps.iter().any(|&trap| inside(trap, location, SINGED));
        let passing = self.detour.is_some() && self.heat <= ENDURANCE;
        self.heat = match (trapped, passing) {
            (false, _) => 0.0,
            (_, true) => self.heat + step / 3.0,
            _ => self.heat + step,
        };
        let leaves = self.heat > ENDURANCE;
        self.looks_in -= step;
        if self.looks_in <= 0.0 {
            self.looks_in = 0.25;
            self.detour = if leaves {
                floors.refuge(at, radius, traps)
            } else {
                goal.and_then(|goal| floors.detour(at, goal, radius, traps))
            };
        }
        // A robot that is stuck has to get free first.
        let detour = self
            .detour
            .filter(|_| course.tactic != Tactic::Recover && (leaves || goal.is_some()));
        let forward = course.forward;
        let falls = |by: Vec2| !floors.carries(at, location + by, BRINK);
        let (way, to_go) = if let Some(next) = detour {
            (next - location).normalize_and_length()
        } else {
            // A place beside the target is no use when there is an edge in between.
            let staged = course
                .destination
                .filter(|&to| goal.is_none() || floors.carries(at, to, radius));
            let to = staged.or(goal.map(|goal| goal.xz()));
            let (way, to_go) = to.map_or((course.direction, OUTLOOK), |to| {
                (to - location).normalize_and_length()
            });
            // It meets an opponent before it is where the opponent is, so one at an edge is no danger.
            let clear = if goal.is_some() && staged.is_none() {
                (to_go - radius).max(0.0)
            } else {
                to_go
            };
            (floors.clear_way(at, way, clear.min(OUTLOOK), radius), to_go)
        };
        let backs_off = matches!(course.tactic, Tactic::Recover | Tactic::Flee);
        let (mut throttle, mut turn) = if way == Vec2::ZERO {
            (0.0, 0.0)
        } else if course.steers && !backs_off {
            let heading = forward.angle_to(way).abs();
            self.backs = if self.backs {
                heading > 0.3 && !falls(-forward * AHEAD)
            } else {
                heading > FRAC_PI_2 || falls(forward * AHEAD)
            };
            // A car only turns while it rolls.
            let pace = if self.backs { -2.0 } else { 2.0 };
            follow(forward, way, to_go, velocity, pace)
        } else if detour.is_some() {
            follow(forward, way, to_go, velocity, 0.4)
        } else {
            head(forward, way, backs_off, course.robot)
        };
        let fights = goal.is_some_and(|goal| goal.distance(at) < 2.6);
        let stands = velocity.length() < 0.1 && throttle.abs().max(turn.abs()) > 0.2;
        self.stalled = if stands && !fights {
            self.stalled + step
        } else {
            0.0
        };
        if self.freeing == 0.0 {
            self.stuck_at = location;
        }
        let stuck = counting_out || self.stalled > PATIENCE;
        // Once begun, it goes back and forward until it is a metre away.
        let freeing = self.freeing > 0.0 && self.freeing < 4.0;
        self.freeing = if (stuck || freeing)
            && location.distance(self.stuck_at) < 1.0
            && course.tactic != Tactic::Idle
        {
            self.freeing + step
        } else {
            0.0
        };
        if velocity.length() > 0.3 && falls(velocity * REACTION) {
            throttle = -velocity.normalize().dot(forward);
            // A turn takes the power from half of the wheels.
            turn *= 1.0 - throttle.abs();
        } else if self.freeing > 0.0 {
            // Like the original: 2 s back, 2 s forward, with more and more power. First straight
            // on, because a turn can give all of it to a wheel that hangs over an edge. When
            // that does not help, with a turn, once to each side.
            let power = (0.5 + 0.4 * (self.freeing % 2.0)).min(1.0);
            let first = if (self.freeing / 2.0) as u32 % 2 == 0 {
                -1.0
            } else {
                1.0
            };
            // It may rock towards an edge, but not roll over it.
            let rolls = velocity.dot(forward) * first > 0.2;
            let side = if rolls && falls(forward * first * AHEAD) {
                -first
            } else {
                first
            };
            throttle = side * power;
            turn = [0.0, 1.0, -1.0][(self.freeing / 4.0) as usize % 3];
        } else if floors.brink(at, BRINK) && falls(forward * AHEAD) != falls(-forward * AHEAD) {
            // Like the original on a tabletop: straight off the edge with full power.
            throttle = if falls(forward * AHEAD) { -1.0 } else { 1.0 };
            turn = 0.0;
        } else if throttle != 0.0 && falls(forward * throttle.signum() * AHEAD) {
            let back = -throttle.signum();
            throttle = if !falls(forward * back * AHEAD) {
                back * 0.5
            } else if turn.abs() < 0.3 {
                // Edges on both sides and nowhere to turn: standing still loses.
                -back * 0.25
            } else {
                0.0
            };
            if course.steers {
                turn = -turn;
            }
        }
        // The core gives up on an opponent for a while when it gets no nearer. Here there may be
        // a way after all.
        let active = !(course.waiting && fights) || trapped || self.freeing > 0.0;
        (course.throttle, course.turn) = if active { (throttle, turn) } else { (0.0, 0.0) };
    }
}

/// Throttle and turn towards a direction that is clear.
fn head(forward: Vec2, direction: Vec2, backs_off: bool, robot: u32) -> (f32, f32) {
    let ahead = forward.dot(direction).clamp(-1.0, 1.0);
    let mut turn = (forward.y * direction.x - forward.x * direction.y).clamp(-1.0, 1.0);
    if !backs_off && ahead < -0.8 && turn.abs() < 0.25 {
        turn = if robot % 2 == 0 { 1.0 } else { -1.0 };
    }
    let throttle = if ahead < -0.5 {
        if backs_off { -0.5 } else { 0.0 }
    } else {
        ahead.max(0.25)
    };
    (throttle, turn)
}

/// Throttle and turn that keep a robot on its way round an edge or a wall, `to_go` metres before
/// the next turn. It holds a speed, slows down in time and goes no slower than `slowest`. With a
/// negative one it backs away instead.
fn follow(forward: Vec2, way: Vec2, to_go: f32, velocity: Vec2, slowest: f32) -> (f32, f32) {
    let heading = -forward.angle_to(way);
    let turn = (heading * 2.0).clamp(-1.0, 1.0);
    let pace = if slowest < 0.0 {
        slowest
    } else {
        let fastest = (2.0 + 0.6 * to_go).min(6.0);
        (fastest * (1.0 - 2.0 * heading.abs())).max(slowest)
    };
    let throttle = (pace - velocity.dot(forward)) * 2.0;
    (throttle.clamp(-1.0, 1.0), turn * slowest.signum())
}

/// How far a robot reaches from the middle of its chassis, lengthwise or sideways.
fn reach(
    bodies: &[Entity],
    parts: &[BodyParts],
    poses: &Query<&Transform, With<RobotBody>>,
) -> f32 {
    let pose = |body: &Entity| poses.get(*body).map(Transform::to_matrix).ok();
    let Some(chassis) = bodies.first().and_then(pose) else {
        return 0.0;
    };
    let corners = bodies.iter().zip(parts).flat_map(|(body, parts)| {
        let body = pose(body).map(|body| chassis.inverse() * body);
        parts.solids.iter().flat_map(move |solid| {
            let shape = Mat4::from_rotation_translation(solid.rotation, solid.position);
            let corners = solid.collider.raw.compute_local_aabb().vertices();
            corners
                .into_iter()
                .filter_map(move |corner| Some((body? * shape).transform_point3(corner)))
        })
    });
    corners.fold(0.0, |reach, corner| {
        reach.max(corner.xz().abs().max_element())
    })
}

fn area(zone: &Zone) -> Rect {
    Rect {
        min: zone.min.xz().to_array(),
        max: zone.max.xz().to_array(),
    }
}

fn inside(area: Rect, point: Vec2, margin: f32) -> bool {
    point.cmpge(Vec2::from(area.min) - margin).all()
        && point.cmple(Vec2::from(area.max) + margin).all()
}

#[cfg(test)]
mod tests;
