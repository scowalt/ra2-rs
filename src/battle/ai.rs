//! Computer players use the same controller and actuator path as human players.
use super::{Phase, Session, ai_controls, ai_tactics};
use crate::{
    frontend::{Navigation, Page},
    gameplay::RobotBody,
};
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use std::{collections::BTreeMap, f32::consts::PI};

pub(super) struct Brain {
    body: Entity,
    tactics: ai_tactics::Tactics,
    controls: ai_controls::AiControls,
    obstacles: Vec<ai_tactics::Rect>,
    scan_timer: f32,
    /// How far to keep away from the arena's collision lines.
    radius: f32,
    /// The point of its way that the robot drives to, looked up as often as the original does.
    leg: Option<Vec2>,
    leg_timer: f32,
    pace: arena_core::route::Pace,
    /// `None` when the way is clear and it charges.
    throttle: Option<f32>,
    /// Whether the robot drives away from the edge of a tabletop, and for how long it
    /// does not look again.
    avoids_edge: bool,
    edge_timer: f32,
    stuck: StuckPolicy,
}

/// The arena scripts have z the other way round.
const SCRIPT_AXES: Vec3 = Vec3::new(1.0, 1.0, -1.0);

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

/// `net` is given in a network match. Alone against the computer, the player drives the first robot.
pub(crate) fn computer_drives(net: Option<&crate::multiplayer::Multiplayer>, robot: u32) -> bool {
    net.map_or(robot != 1, |net| net.computer_drives(robot as usize - 1))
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
) {
    if (session.network && (!session.authority || session.net_waiting || session.net_paused))
        || (!session.network && nav.page != Page::Match)
        || session.phase != Phase::Playing
    {
        if session.robots.is_empty() || session.phase == Phase::Setup {
            brains.clear();
            facing_cache.clear();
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
    // The original looks at the middle of a chassis.
    let middles: BTreeMap<u32, Vec3> = session
        .robots
        .iter()
        .filter_map(|robot| {
            let height = robot.document.as_ref()?.chassis.height;
            Some((robot.id, positions.get(&robot.id)? + Vec3::Y * height * 0.5))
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
    let network = session.network.then_some(&*net);
    for robot in &mut session.robots {
        if !computer_drives(network, robot.id) || !robot.running {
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
        let brain = brains.entry(robot.id).or_insert_with(|| {
            let [radius, top_speed, throttle] =
                native_handling(&bindings(&catalog), &document.name);
            Brain {
                body,
                tactics: ai_tactics::Tactics::new(robot.id as u64),
                controls: ai_controls::AiControls::new(ai_controls::WiringAnalysis::facing(
                    document,
                    rig,
                    facing_cache[&body],
                )),
                obstacles: Vec::new(),
                scan_timer: 0.0,
                radius,
                leg: None,
                leg_timer: 0.0,
                pace: arena_core::route::Pace::new(top_speed, throttle / 100.0),
                throttle: None,
                avoids_edge: false,
                edge_timer: 0.0,
                stuck: StuckPolicy::default(),
            }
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
        let world = ai_tactics::World {
            me,
            robots: &robots,
            bounds,
            objective,
            obstacles: &brain.obstacles,
            hazards: &hazards,
            radius: 0.6,
        };
        let decision = brain.tactics.decide(&world, crate::STEP as f32);
        let forward = Vec2::from_array(me.forward).normalize_or_zero();
        let mut direction = Vec2::from_array(decision.direction).normalize_or_zero();
        let location = Vec2::from_array(me.position);
        let self_position = positions.get(&robot.id).copied().unwrap_or(Vec3::ZERO);
        let target = decision.target.and_then(|id| positions.get(&id).copied());
        let waiting = brain.stuck.update(
            decision.target.zip(target.map(|p| Vec2::new(p.x, p.z))),
            location,
            decision.tactic == ai_tactics::Tactic::Recover,
            session.immobility_countdown[robot.id as usize - 1] > 0,
            crate::STEP as f32,
        );
        let velocity = velocities.get(body).map_or(Vec2::ZERO, |v| v.linear.xz());
        let mut throttle = None;
        let mut charges = false;
        brain.leg_timer -= crate::STEP as f32;
        if let Some(to) = decision.destination {
            if brain.leg_timer <= 0.0 {
                brain.leg_timer = 0.125;
                let from = middles.get(&robot.id).copied().unwrap_or(self_position);
                let end = Vec2::from_array(to);
                let height = decision.target.and_then(|id| middles.get(&id));
                let to = Vec3::new(to[0], height.map_or(from.y, |p| p.y), to[1]);
                let next = session.arena_state.routes.next(
                    from * SCRIPT_AXES,
                    to * SCRIPT_AXES,
                    brain.radius,
                );
                brain.leg = next.map(|p| p * SCRIPT_AXES.xz());
                if let Some(leg) = brain.leg {
                    let way = leg - location;
                    let heading = forward.angle_to(way);
                    let speed = velocity.dot(forward);
                    let throttle = brain.pace.throttle(way.length(), heading, speed);
                    let clear = leg.distance(end) < 0.01;
                    let charge = clear && (way.length() < 3.0 || heading.abs() <= 0.35);
                    brain.throttle = (!charge).then_some(throttle);
                }
            }
            if let Some(leg) = brain.leg {
                direction = (leg - location).normalize_or_zero();
                throttle = brain.throttle;
                charges = throttle.is_none();
            }
        } else {
            brain.leg_timer = 0.0;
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
        let mut intent = ai_controls::Intent {
            forward: if direction == Vec2::ZERO {
                0.0
            } else if let Some(throttle) = throttle {
                throttle
            } else if dot < -0.5 && reverse_allowed {
                -0.5
            } else if dot < -0.5 {
                0.0
            } else {
                dot.max(0.25)
            } * f32::from(!waiting),
            turn: if waiting { 0.0 } else { turn },
            fire: false,
        };
        brain.edge_timer -= crate::STEP as f32;
        if mode == arena_core::match_rules::Mode::TableTop
            && let Some(edge) = session.arena_state.routes.edge
        {
            let script = SCRIPT_AXES.xz();
            let near = edge.near(location * script, velocity.project_onto(forward) * script);
            // The original looks once a second, and all the time while it charges.
            if brain.edge_timer <= 0.0 || charges && near && !brain.avoids_edge {
                brain.edge_timer = 1.0;
                brain.avoids_edge = near;
            }
            if brain.avoids_edge {
                let (ahead, turn) = edge.avoid(location * script, forward * script);
                intent.forward = ahead;
                intent.turn = (-turn / 1.5).clamp(-1.0, 1.0);
            }
        }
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
    if let Some(nose) = native_nose(&bindings(catalog), &robot.name) {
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

fn bindings(catalog: &crate::editor::catalog::Catalog) -> String {
    std::fs::read_to_string(catalog.root.join("AI/Bindings.py")).unwrap_or_default()
}

/// What the bindings say about a robot after its name.
fn binding<'a>(bindings: &'a str, robot_name: &str) -> Option<&'a str> {
    bindings
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("list.append("))
        .find_map(|line| {
            let (name, rest) = line.split_once('"')?.1.split_once('"')?;
            name.eq_ignore_ascii_case(robot_name).then_some(rest)
        })
}

fn setting<'a>(binding: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = binding.split_once(&format!("'{name}'"))?;
    rest.split_once(':')?.1.split([',', '}']).next()
}

/// The scripts measure a heading the other way round: a nose of -90 degrees is
/// the chassis's left side, which is a yaw of +90 degrees here.
fn native_nose(bindings: &str, robot_name: &str) -> Option<f32> {
    let nose = setting(binding(bindings, robot_name)?, "nose");
    Some(nose.map_or(0.0, |nose| -radians(nose).unwrap_or(0.0)))
}

/// Radius, top speed and full throttle, with the defaults of `AI/__init__.py`.
fn native_handling(bindings: &str, robot_name: &str) -> [f32; 3] {
    let binding = binding(bindings, robot_name).unwrap_or_default();
    [("radius", 1.0), ("topspeed", 4.0), ("throttle", 100.0)].map(|(name, default)| {
        setting(binding, name)
            .and_then(|value| value.trim().parse().ok())
            .filter(|value: &f32| value.is_finite() && *value > 0.0)
            .unwrap_or(default)
    })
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
    use super::{StuckPolicy, native_handling, native_nose, weapon_intent};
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
    fn a_robot_is_driven_as_its_binding_asks_for() {
        let bindings = r#"
    list.append( ("BEAR", "Chopper", { 'radius':1.4, 'topspeed' : 9.0, 'throttle': 110 }) )
    #list.append( ("EMERGENCY", "Flipper", { 'radius':1.2 }) )
    list.append( ("EMERGENCY", "Flipper", { 'topspeed': 12.0, 'radius' : 1.5 }) )
    list.append( ("Scout", "Rammer") )
"#;
        let handling = |name| native_handling(bindings, name);
        assert_eq!(handling("Bear"), [1.4, 9.0, 110.0]);
        assert_eq!(handling("EMERGENCY"), [1.5, 12.0, 100.0]);
        assert_eq!(handling("Scout"), [1.0, 4.0, 100.0]);
        assert_eq!(handling("A new one"), [1.0, 4.0, 100.0]);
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
