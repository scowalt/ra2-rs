//! Computer players use the same controller and actuator path as human players.
use super::{Phase, Session, ai_controls, ai_floors::Floors, ai_tactics};
use crate::{
    frontend::{Navigation, Page},
    gameplay::RobotBody,
};
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use std::{collections::BTreeMap, f32::consts::PI};

/// Seconds that a robot needs to change its course.
const REACTION: f32 = 0.4;
/// Half the width of the lane that the tactics look along.
const TACTICAL_RADIUS: f32 = 0.6;
/// Metres of floor that a robot looks at before it creeps on.
const AHEAD: f32 = 0.8;
/// Seconds that a robot fights on in a danger before it gets out.
const ENDURANCE: f32 = 3.0;

/// The arena's floors, as the computer robots know them.
#[derive(Default)]
pub(crate) struct Ground {
    age: f32,
    /// Where the parts of the arena were when `floors` was built.
    poses: Vec<Transform>,
    floors: Option<Floors>,
}
impl Ground {
    /// Table tops tilt and trapdoors open, so look again every second.
    fn look(
        &mut self,
        geometry: &super::ai_obstacles::Geometry,
        arena: impl Fn(Entity) -> Option<Transform>,
    ) -> Option<&Floors> {
        self.age -= crate::STEP as f32;
        if self.age <= 0.0 {
            self.age = 1.0;
            let poses = geometry.poses(&arena);
            let still = poses.len() == self.poses.len()
                && poses.iter().zip(&self.poses).all(|(now, then)| {
                    now.translation.distance(then.translation) < 0.05
                        && now.rotation.angle_between(then.rotation) < 0.01
                });
            if !still {
                self.floors = Floors::new(&geometry.triangles(arena));
                self.poses = poses;
            }
        }
        self.floors.as_ref()
    }
}

pub(super) struct Brain {
    body: Entity,
    tactics: ai_tactics::Tactics,
    controls: ai_controls::AiControls,
    /// Room that the middle of the robot needs beside a wall or a drop.
    radius: f32,
    obstacles: Vec<ai_tactics::Rect>,
    scan_timer: f32,
    /// Where to drive first when the straight way is not clear.
    detour: Option<Vec2>,
    /// Seconds spent in or right beside a danger.
    heat: f32,
    /// Seconds left to free a wheel that hangs over an edge.
    hanging: f32,
    stuck: StuckPolicy,
}

#[derive(Default)]
struct StuckPolicy {
    target: Option<u32>,
    target_position: Vec2,
    best_distance: f32,
    recoveries: u8,
    recovering: bool,
    wait: f32,
}
impl StuckPolicy {
    fn update(
        &mut self,
        target: Option<(u32, Vec2)>,
        position: Vec2,
        recovering: bool,
        counting_out: bool,
        dt: f32,
    ) -> bool {
        let Some((id, target_position)) = target else {
            *self = Self::default();
            return false;
        };
        let distance = position.distance(target_position);
        if self.target != Some(id) || self.target_position.distance(target_position) > 1.5 {
            *self = Self {
                target: Some(id),
                target_position,
                best_distance: distance,
                ..Default::default()
            };
        }
        if distance + 0.75 < self.best_distance {
            self.best_distance = distance;
            self.recoveries = 0;
        }
        if recovering && !self.recovering && self.wait <= 0.0 {
            self.recoveries = self.recoveries.saturating_add(1);
            if self.recoveries >= 3 {
                self.wait = 10.0;
            }
        }
        self.recovering = recovering;
        if self.wait > 0.0 {
            self.wait = (self.wait - dt).max(0.0);
            // Saving energy is not worth being counted out for standing still.
            return !counting_out;
        }
        false
    }
}

pub(crate) fn update(
    mut session: ResMut<Session>,
    nav: Res<Navigation>,
    net: Res<crate::multiplayer::Multiplayer>,
    catalog: Res<crate::editor::catalog::Catalog>,
    poses: Query<&Transform, With<RobotBody>>,
    velocities: Query<&Velocity, With<RobotBody>>,
    arena_poses: Query<&Transform, Without<RobotBody>>,
    mut brains: Local<BTreeMap<u32, Brain>>,
    mut facing_cache: Local<BTreeMap<Entity, f32>>,
    mut known_ground: Local<Ground>,
) {
    if (session.network && (!session.authority || session.net_waiting || session.net_paused))
        || (!session.network && nav.page != Page::Match)
        || session.phase != Phase::Playing
    {
        if session.robots.is_empty() || session.phase == Phase::Setup {
            brains.clear();
            facing_cache.clear();
            *known_ground = default();
        }
        return;
    }
    let mode = session.mode;
    let robots: Vec<_> = session
        .robots
        .iter()
        .filter_map(|robot| {
            let body = *robot.bodies.first()?;
            let pose = poses.get(body).ok()?;
            let nose = *facing_cache.entry(body).or_insert_with(|| {
                let Some(document) = &robot.document else {
                    return 0.0;
                };
                let nose = combat_nose(document, &catalog);
                robot.rig.as_ref().map_or(nose, |rig| {
                    ai_controls::WiringAnalysis::usable_nose(document, rig, nose)
                })
            });
            let forward = pose.rotation * Quat::from_rotation_y(nose) * Vec3::NEG_Z;
            let health = robot
                .damage
                .health
                .parts
                .first()
                .map_or(0.0, |part| part.fraction());
            Some(ai_tactics::Robot {
                id: robot.id,
                side: mode.side(robot.id as usize - 1),
                position: [pose.translation.x, pose.translation.z],
                forward: [forward.x, forward.z],
                health,
                alive: robot.running,
            })
        })
        .collect();
    let bounds = session
        .arena_state
        .bounds
        .map(|(min, max)| ai_tactics::Rect {
            min: [min.x, min.z],
            max: [max.x, max.z],
        });
    let positions: BTreeMap<u32, Vec3> = session
        .robots
        .iter()
        .filter_map(|robot| {
            poses
                .get(*robot.bodies.first()?)
                .ok()
                .map(|pose| (robot.id, pose.translation))
        })
        .collect();
    let objective = if mode == arena_core::match_rules::Mode::KingOfHill {
        session
            .arena_state
            .king
            .as_ref()
            .map(|zone| ai_tactics::Rect {
                min: [zone.min.x, zone.min.z],
                max: [zone.max.x, zone.max.z],
            })
    } else {
        None
    };
    let hill = session
        .arena_state
        .king
        .as_ref()
        .filter(|_| objective.is_some())
        .map(|zone| ((zone.min + zone.max) * 0.5).with_y(zone.min.y));
    let hazards: Vec<_> = session
        .hazards_runtime
        .iter()
        .flat_map(|trap| {
            trap.zones.iter().map(|zone| ai_tactics::Hazard {
                area: ai_tactics::Rect {
                    min: [zone.min.x, zone.min.z],
                    max: [zone.max.x, zone.max.z],
                },
                dangerous: true,
            })
        })
        .collect();
    let session = &mut *session;
    let geometry = &session.arena_state.ai_obstacles;
    let floors = known_ground.look(geometry, |entity| arena_poses.get(entity).ok().copied());
    let dangers: Vec<_> = hazards.iter().map(|hazard| hazard.area).collect();
    let session_network = session.network;
    for robot in &mut session.robots {
        if (if session_network {
            !net.computer_drives(robot.id as usize - 1)
        } else {
            robot.id == 1
        }) || !robot.running
        {
            continue;
        }
        let Some(me) = robots.iter().find(|other| other.id == robot.id).copied() else {
            continue;
        };
        let (Some(document), Some(rig)) = (&robot.document, &robot.rig) else {
            continue;
        };
        let body = robot.bodies[0];
        if brains
            .get(&robot.id)
            .is_some_and(|brain| brain.body != body)
        {
            brains.remove(&robot.id);
        }
        let brain = brains.entry(robot.id).or_insert_with(|| Brain {
            body,
            tactics: ai_tactics::Tactics::new(robot.id as u64),
            controls: ai_controls::AiControls::new(ai_controls::WiringAnalysis::facing(
                document,
                rig,
                facing_cache[&body],
            )),
            radius: reach(&robot.bodies, &robot.damage.bodies, &poses).clamp(0.8, 1.8),
            obstacles: Vec::new(),
            scan_timer: 0.0,
            detour: None,
            heat: 0.0,
            hanging: 0.0,
            stuck: StuckPolicy::default(),
        });
        brain.scan_timer -= crate::STEP as f32;
        let rescan = brain.scan_timer <= 0.0;
        if rescan {
            brain.scan_timer = 0.25;
            if let Ok(pose) = poses.get(body) {
                brain.obstacles = geometry.nearby(
                    pose.translation,
                    document.chassis.height.max(0.3),
                    8.0,
                    |entity| arena_poses.get(entity).ok().copied(),
                );
            }
        }
        let self_position = positions.get(&robot.id).copied().unwrap_or(Vec3::ZERO);
        let ground = |to: Vec2, margin: f32| {
            floors.is_none_or(|floors| floors.carries(self_position, to, margin))
        };
        let radius = brain.radius;
        let decision = brain.tactics.decide(
            &ai_tactics::World {
                me,
                robots: &robots,
                bounds,
                objective,
                obstacles: &brain.obstacles,
                hazards: &hazards,
                ground: &|to, clearance| ground(to.into(), clearance),
                clearance: radius,
                radius: TACTICAL_RADIUS,
            },
            crate::STEP as f32,
        );
        let forward = Vec2::from_array(me.forward).normalize_or_zero();
        let mut direction = Vec2::from_array(decision.direction).normalize_or_zero();
        let location = Vec2::from_array(me.position);
        let target = decision.target.and_then(|id| positions.get(&id).copied());
        let waiting = brain.stuck.update(
            decision.target.zip(target.map(|p| Vec2::new(p.x, p.z))),
            location,
            decision.tactic == ai_tactics::Tactic::Recover,
            session.immobility_countdown[robot.id as usize - 1] > 0,
            crate::STEP as f32,
        );
        let endangered = dangers
            .iter()
            .any(|&area| inside(area, location, TACTICAL_RADIUS));
        brain.heat = if endangered {
            brain.heat + crate::STEP as f32
        } else {
            0.0
        };
        let leaves = brain.heat > ENDURANCE;
        if rescan {
            // Off the hill, the hill comes first.
            let goal = hill
                .filter(|_| !objective.is_some_and(|area| inside(area, location, 0.0)))
                .or(target);
            brain.detour = floors.and_then(|floors| {
                if leaves {
                    floors.refuge(self_position, radius, &dangers)
                } else {
                    floors.detour(self_position, goal?, radius, &dangers)
                }
            });
        }
        let travelling = matches!(
            decision.tactic,
            ai_tactics::Tactic::Attack | ai_tactics::Tactic::Flank | ai_tactics::Tactic::Avoid
        );
        let detour = brain.detour.filter(|_| travelling);
        let mut to_go = 0.0;
        if let Some(waypoint) = detour {
            (direction, to_go) = (waypoint - location).normalize_and_length();
        } else if decision.tactic == ai_tactics::Tactic::Avoid
            && !leaves
            && let Some((target, floors)) = target.zip(floors)
            && floors.within_reach(self_position, target, radius)
            && super::ai_obstacles::line_clear(location, target.xz(), &brain.obstacles)
        {
            // The tactics turn away from a danger or an edge beside an opponent.
            direction = (target.xz() - location).normalize_or_zero();
        }
        let dot = forward.dot(direction).clamp(-1.0, 1.0);
        let mut turn = (forward.y * direction.x - forward.x * direction.y).clamp(-1.0, 1.0);
        let reverse_allowed = matches!(
            decision.tactic,
            ai_tactics::Tactic::Recover | ai_tactics::Tactic::Flee
        );
        if !reverse_allowed && dot < -0.8 && turn.abs() < 0.25 {
            turn = if robot.id % 2 == 0 { 1.0 } else { -1.0 };
        }
        let velocity = velocities.get(body).map_or(Vec2::ZERO, |v| v.linear.xz());
        let steers = brain.controls.steers();
        let mut drive = if direction == Vec2::ZERO {
            0.0
        } else if detour.is_some() {
            let (drive, towards) = follow(forward, direction, to_go, velocity, steers);
            turn = towards;
            drive
        } else if dot < -0.5 && reverse_allowed {
            -0.5
        } else if dot < -0.5 {
            0.0
        } else {
            dot.max(0.25)
        };
        // A turn can give all the power to a wheel that hangs over the edge.
        let hangs = floors.is_some_and(|floors| floors.at_edge(self_position, radius));
        if !hangs {
            brain.hanging = 0.0;
        } else if decision.tactic == ai_tactics::Tactic::Recover {
            brain.hanging = 2.5;
        }
        brain.hanging -= crate::STEP as f32;
        let falls = |to: Vec2| !ground(location + to, ai_tactics::BRINK);
        let over = velocity.length() > 1.0 && falls(velocity * REACTION);
        if over {
            drive = -velocity.normalize().dot(forward);
        } else if brain.hanging > 0.0 {
            // The wheel on the floor swings the robot round the edge below it. Go on in
            // one direction until both wheels are on the floor, and then drive off.
            let back_falls = falls(-forward * AHEAD);
            drive = if back_falls { 1.0 } else { -1.0 };
            turn = 0.0;
        } else if drive != 0.0 && falls(forward * drive.signum() * AHEAD) {
            let back = -drive.signum();
            drive = if !falls(forward * back * AHEAD) {
                back * 0.5
            } else if turn.abs() < 0.3 {
                // Edges on both sides and nowhere to turn: standing still loses.
                -back * 0.25
            } else {
                0.0
            };
            if steers {
                turn = -turn;
            }
        }
        let active = f32::from(!waiting || endangered);
        let intent = ai_controls::Intent {
            forward: drive * active,
            turn: turn * active,
            fire: false,
        };
        let resources = (rig.electrical.capacity <= 0.0 || rig.electrical.fraction() > 0.08)
            && (rig.pneumatic.capacity <= 0.0 || rig.pneumatic.fraction() > 0.08);
        let (fire, spin_up) = weapon_intent(
            self_position,
            target,
            forward,
            &brain.obstacles,
            resources && !waiting && decision.tactic != ai_tactics::Tactic::Recover,
        );
        let samples = brain
            .controls
            .samples_with_spin(ai_controls::Intent { fire, ..intent }, spin_up);
        let mut commands = robot.controls.evaluate(document, &samples);
        for (command, old) in commands.iter_mut().zip(&robot.commands) {
            command.fire |= old.fire;
        }
        robot.commands = commands;
    }
}

/// Drive and turn that keep a robot on its way round an edge or a wall, `to_go`
/// metres before the next turn. Like the original, it holds a speed instead of a
/// throttle, and slows down in time.
fn follow(forward: Vec2, direction: Vec2, to_go: f32, velocity: Vec2, steers: bool) -> (f32, f32) {
    // A car only turns while it rolls.
    let slowest = if steers { 2.0 } else { 0.4 };
    let heading = -forward.angle_to(direction);
    let turn = (heading * 2.0).clamp(-1.0, 1.0);
    let speed = velocity.dot(forward);
    let pace = (2.0 + 0.6 * to_go).min(6.0);
    // It turns round by backing away with its wheels the other way, until it is
    // nearly in line.
    let backs = steers && heading.abs() > if speed < -0.2 { 0.3 } else { 1.0 };
    let (pace, turn) = if backs {
        (-slowest, -turn)
    } else {
        ((pace * (1.0 - 2.0 * heading.abs())).max(slowest), turn)
    };
    let drive = (pace - speed) * 2.0;
    (drive.clamp(-1.0, 1.0), turn)
}

/// How far a robot reaches from the middle of its chassis, lengthwise or sideways.
fn reach(
    bodies: &[Entity],
    parts: &[crate::gameplay::damage::BodyParts],
    poses: &Query<&Transform, With<RobotBody>>,
) -> f32 {
    let pose = |body: &Entity| poses.get(*body).map(Transform::to_matrix).ok();
    let Some(chassis) = bodies.first().and_then(pose) else {
        return 0.0;
    };
    let corners = bodies.iter().zip(parts).flat_map(|(body, parts)| {
        let body = pose(body).map(|body| chassis.inverse() * body);
        parts
            .solids
            .iter()
            .zip(std::iter::repeat(body))
            .flat_map(|(solid, body)| {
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

fn inside(area: ai_tactics::Rect, point: Vec2, margin: f32) -> bool {
    point.cmpge(Vec2::from(area.min) - margin).all()
        && point.cmple(Vec2::from(area.max) + margin).all()
}

fn weapon_intent(
    position: Vec3,
    target: Option<Vec3>,
    forward: Vec2,
    obstacles: &[ai_tactics::Rect],
    resources: bool,
) -> (bool, bool) {
    let Some(target) = target.filter(|target| target.is_finite()) else {
        return (false, false);
    };
    if !position.is_finite() || !resources || (target.y - position.y).abs() > 1.0 {
        return (false, false);
    }
    let from = Vec2::new(position.x, position.z);
    let to = Vec2::new(target.x, target.z);
    let delta = to - from;
    let distance = delta.length();
    if !super::ai_obstacles::line_clear(from, to, obstacles) {
        return (false, false);
    }
    let facing = forward.normalize_or_zero().dot(delta.normalize_or_zero());
    (distance <= 2.5 && facing >= 0.35, distance <= 6.0)
}

/// Yaw of the combat-facing side from the chassis's -Z side, in radians.
/// Native bindings explicitly specify it for stock robots. For custom designs,
/// infer front/back only from a clearly offset weapon; a central or sideways
/// weapon leaves the front at the Workshop's heading arrow.
fn combat_nose(
    robot: &arena_core::robot::RobotDefinition,
    catalog: &crate::editor::catalog::Catalog,
) -> f32 {
    if let Ok(bindings) = std::fs::read_to_string(catalog.root.join("AI/Bindings.py"))
        && let Some(nose) = native_nose(&bindings, &robot.name)
    {
        return nose;
    }
    let Ok(frozen) = catalog.freeze(robot) else {
        return robot.front();
    };
    let mut sum = 0.0;
    let mut count = 0;
    for (index, component) in robot.components.iter().enumerate() {
        if !component.class.eq_ignore_ascii_case("weapon") {
            continue;
        }
        if let Some(part) = frozen
            .assembly
            .parts
            .iter()
            .find(|part| part.component == index)
        {
            sum += part.transform.w_axis.z;
            count += 1;
        }
    }
    let offset = if count > 0 { sum / count as f32 } else { 0.0 };
    if offset > 0.12 {
        PI
    } else if offset < -0.12 {
        0.0
    } else {
        robot.front()
    }
}

/// The scripts measure a heading the other way round: a nose of -90 degrees is
/// the chassis's left side, which is a yaw of +90 degrees here.
fn native_nose(bindings: &str, robot_name: &str) -> Option<f32> {
    for line in bindings
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("list.append("))
    {
        let Some((_, tail)) = line.split_once('"') else {
            continue;
        };
        let Some((name, rest)) = tail.split_once('"') else {
            continue;
        };
        if !name.eq_ignore_ascii_case(robot_name) {
            continue;
        }
        if let Some((_, nose)) = rest.split_once("'nose'")
            && let Some((_, value)) = nose.split_once(':')
        {
            let value = value.split([',', '}']).next().unwrap_or("");
            return Some(-radians(value).unwrap_or(0.0));
        }
        return Some(0.0);
    }
    None
}

/// A Python angle as the bindings write it: `math.pi`, `-math.pi / 2` or a number.
fn radians(value: &str) -> Option<f32> {
    let value = value.replace(' ', "");
    let (value, divisor) = match value.split_once('/') {
        Some((value, divisor)) => (value, divisor.parse::<f32>().ok()?),
        None => (value.as_str(), 1.0),
    };
    let angle = match value {
        "math.pi" => PI,
        "-math.pi" => -PI,
        number => number.parse::<f32>().ok()?,
    } / divisor;
    angle.is_finite().then_some(angle)
}

#[cfg(test)]
mod tests {
    use super::{StuckPolicy, follow, native_nose, weapon_intent};
    use crate::battle::ai_tactics::Rect;
    use bevy::prelude::{Vec2, Vec3};
    use std::f32::consts::{FRAC_PI_2, PI};
    #[test]
    fn repeated_failed_recoveries_conserve_resources_until_target_moves() {
        let mut state = StuckPolicy::default();
        let target = Some((1, Vec2::new(5.0, 0.0)));
        for _ in 0..2 {
            assert!(!state.update(target, Vec2::ZERO, true, false, 0.1));
            assert!(!state.update(target, Vec2::ZERO, false, false, 0.1));
        }
        assert!(state.update(target, Vec2::ZERO, true, false, 0.1));
        assert!(state.update(target, Vec2::ZERO, false, false, 0.1));
        // The immobility countdown is showing: move, whatever it costs.
        assert!(!state.update(target, Vec2::ZERO, false, true, 0.1));
        assert!(state.update(target, Vec2::ZERO, false, false, 0.1));
        let moved = Some((1, Vec2::new(7.0, 0.0)));
        assert!(!state.update(moved, Vec2::ZERO, false, false, 0.1));
    }

    #[test]
    fn a_robot_slows_down_for_the_next_turn_and_turns_before_it_drives_on() {
        let ahead = Vec2::NEG_Y;
        let rolling = ahead * 4.0;
        assert_eq!(follow(ahead, ahead, 8.0, rolling, false), (1.0, 0.0));
        assert_eq!(follow(ahead, ahead, 1.0, rolling, false), (-1.0, 0.0));
        let (drive, turn) = follow(ahead, Vec2::NEG_X, 8.0, rolling, false);
        assert_eq!((drive, turn.abs()), (-1.0, 1.0));
        let (drive, other) = follow(ahead, Vec2::X, 8.0, Vec2::ZERO, false);
        assert!(drive > 0.0 && drive < 1.0, "{drive}");
        assert_eq!(other, -turn);
    }

    #[test]
    fn a_car_backs_away_with_its_wheels_the_other_way_until_it_is_in_line() {
        let ahead = Vec2::NEG_Y;
        let aside = Vec2::from_angle(0.7).rotate(ahead);
        let (_, forwards) = follow(ahead, aside, 4.0, ahead, true);
        let (drive, backwards) = follow(ahead, aside, 4.0, -ahead, true);
        assert!(drive < 0.0);
        assert_eq!(backwards, -forwards);
        assert!(follow(ahead, Vec2::Y, 4.0, Vec2::ZERO, true).0 < 0.0);
    }

    #[test]
    fn weapon_use_depends_on_distance_facing_obstacles_and_resources() {
        let at = Vec3::ZERO;
        let forward = Vec2::NEG_Y;
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -12.)), forward, &[], true),
            (false, false)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -4.)), forward, &[], true),
            (false, true)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -1.)), forward, &[], true),
            (true, true)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., 1.)), forward, &[], true),
            (false, true)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 2., -1.)), forward, &[], true),
            (false, false)
        );
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -1.)), forward, &[], false),
            (false, false)
        );
        let wall = Rect {
            min: [-1., -0.6],
            max: [1., -0.4],
        };
        assert_eq!(
            weapon_intent(at, Some(Vec3::new(0., 0., -1.)), forward, &[wall], true),
            (false, false)
        );
    }
    #[test]
    fn reads_original_combat_facing_without_running_python() {
        let bindings = "# list.append( (\"Dummy\", \"Rammer\", {'nose': math.pi}) )\nlist.append( (\"BackSlash\", \"Flipper\", { 'nose' : math.pi, 'weapons': (16, 17) }) )\nlist.append( (\"Scout\", \"Flipper\", {}) )\nlist.append( (\"LugNut\", \"Rammer\", { 'nose' : -math.pi / 2, 'turnspeed' : 1.0 }) )\nlist.append( (\"Odd\", \"Rammer\", { 'nose' : side() }) )\nlist.append( (\"Number\", \"Rammer\", { 'nose': 1.5 }) )\nlist.append( (\"Spaced\", \"Rammer\", { 'nose': - math.pi }) )";
        assert_eq!(native_nose(bindings, "backslash"), Some(-PI));
        assert_eq!(native_nose(bindings, "Scout"), Some(0.0));
        assert_eq!(native_nose(bindings, "LugNut"), Some(FRAC_PI_2));
        assert_eq!(native_nose(bindings, "Number"), Some(-1.5));
        assert_eq!(native_nose(bindings, "Spaced"), Some(PI));
        assert_eq!(native_nose(bindings, "Odd"), Some(0.0));
        assert_eq!(native_nose(bindings, "Dummy"), None);
    }
}
