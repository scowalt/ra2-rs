//! Computer players use the same controller and actuator path as human players.
use super::{
    Phase, Session, ai_controls,
    ai_invert::Invert,
    ai_tactics::{self, Tactic},
};
use crate::{
    frontend::{Navigation, Page},
    gameplay::RobotBody,
};
use ai_controls::AiControls;
use arena_core::route::{self, Driver, Handling};
use bevy::prelude::*;
use bevy_rapier3d::prelude::Velocity;
use std::{collections::BTreeMap, f32::consts::PI};

pub(crate) struct ComputerPlayers;
impl Plugin for ComputerPlayers {
    fn build(&self, app: &mut App) {
        app.add_systems(
            FixedUpdate,
            (plan, act)
                .chain()
                .after(crate::multiplayer::world::controls)
                .before(crate::gameplay::smart_zones::update)
                .before(crate::gameplay::drive::motors),
        );
    }
}

pub(crate) struct Course {
    pub robot: u32,
    pub forward: Vec2,
    pub steers: bool,
    pub plan: Plan,
    pub tactic: Tactic,
    pub target: Option<u32>,
    pub destination: Option<Vec2>,
    pub direction: Vec2,
    pub waiting: bool,
    pub throttle: f32,
    pub turn: f32,
}

#[derive(Default)]
pub(crate) struct Drivers {
    pub courses: Vec<Course>,
    by_robot: BTreeMap<u32, Brain>,
    facing: BTreeMap<Entity, f32>,
}

struct Brain {
    body: Entity,
    tactics: ai_tactics::Tactics,
    controls: AiControls,
    obstacles: Vec<ai_tactics::Rect>,
    scan_timer: f32,
    /// The original's scripts run eight times a second. This is the time to the next one.
    tick: f32,
    driver: Driver,
    flipper_weapons: Vec<usize>,
    /// Throttle and turn since the last tick, for a robot that follows its way.
    drive: Option<(f32, f32)>,
    plan: Plan,
    invert: Invert,
    stuck: StuckPolicy,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Plan {
    Fight,
    AvoidEdge,
    Invert,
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

pub(crate) fn starts_as_computer(
    net: Option<&crate::multiplayer::Multiplayer>,
    slot: usize,
) -> bool {
    net.map_or(slot != 0, |net| net.computer_slot(slot))
}

/// `net` is given in a network match. Alone against the computer, the player drives the first robot.
pub(crate) fn computer_drives(net: Option<&crate::multiplayer::Multiplayer>, robot: u32) -> bool {
    net.map_or(robot != 1, |net| net.computer_drives(robot as usize - 1))
}

pub(crate) fn plan(
    mut session: ResMut<Session>,
    nav: Res<Navigation>,
    net: Res<crate::multiplayer::Multiplayer>,
    catalog: Res<crate::editor::catalog::Catalog>,
    poses: Query<&Transform, With<RobotBody>>,
    velocities: Query<&Velocity, With<RobotBody>>,
    arena_poses: Query<&Transform, Without<RobotBody>>,
) {
    let session = &mut *session;
    let Drivers {
        courses,
        by_robot,
        facing,
    } = &mut session.drivers;
    courses.clear();
    if (session.network && (!session.authority || session.net_waiting || session.net_paused))
        || (!session.network && nav.page != Page::Match)
        || session.phase != Phase::Playing
    {
        return;
    }
    let mode = session.mode;
    let robots: Vec<_> = session
        .robots
        .iter()
        .filter_map(|robot| {
            let body = *robot.bodies.first()?;
            let pose = poses.get(body).ok()?;
            let nose = *facing.entry(body).or_insert_with(|| {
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
        session.arena_state.king.as_ref().map(|zone| {
            // Where a robot scores, so that it knows when it is on the hill.
            let (min, max) = zone.reach();
            ai_tactics::Rect {
                min: [min.x, min.z],
                max: [max.x, max.z],
            }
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
    let geometry = &session.arena_state.ai_obstacles;
    let network = session.network.then_some(&*net);
    for robot in &session.robots {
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
        if by_robot
            .get(&robot.id)
            .is_some_and(|brain| brain.body != body)
        {
            by_robot.remove(&robot.id);
        }
        let upside_down = poses.get(body).is_ok_and(|pose| pose.up().y < 0.0);
        let counting_out = session.immobility_countdown[robot.id as usize - 1] > 0;
        let brain = by_robot.entry(robot.id).or_insert_with(|| {
            let handling = native_handling(&bindings(&catalog), &document.name);
            let script = catalog.ai_scripts.overturned(&document.name);
            Brain {
                body,
                tactics: ai_tactics::Tactics::new(robot.id as u64),
                controls: AiControls::computer(ai_controls::WiringAnalysis::facing(
                    document,
                    rig,
                    facing[&body],
                )),
                obstacles: Vec::new(),
                scan_timer: 0.0,
                tick: 0.0,
                driver: Driver::new(handling.drive),
                flipper_weapons: handling.flipper_weapons,
                drive: None,
                plan: Plan::Fight,
                invert: Invert::new(document, script),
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
            counting_out,
            radius: 0.6,
        };
        let decision = brain.tactics.decide(&world, crate::STEP as f32);
        if brain.plan == Plan::Invert {
            brain.tactics.reset_recovery();
            brain.stuck = StuckPolicy::default();
        }
        let forward = Vec2::from_array(me.forward).normalize_or_zero();
        let direction = Vec2::from_array(decision.direction).normalize_or_zero();
        let location = Vec2::from_array(me.position);
        let self_position = positions.get(&robot.id).copied().unwrap_or(Vec3::ZERO);
        let target = decision.target.and_then(|id| positions.get(&id).copied());
        let waiting = brain.stuck.update(
            decision.target.zip(target.map(|p| Vec2::new(p.x, p.z))),
            location,
            decision.tactic == Tactic::Recover,
            counting_out,
            crate::STEP as f32,
        );
        let faces = decision.tactic == ai_tactics::Tactic::Face;
        let first_tick = brain.tick == 0.0;
        brain.tick -= crate::STEP as f32;
        if brain.tick <= 0.0 {
            brain.tick = route::TICK;
            let script = SCRIPT_AXES.xz();
            let velocity = velocities.get(body).copied().unwrap_or_default();
            let ahead = velocity.linear.xz().project_onto(forward);
            let speed = ahead.dot(forward);
            let turning = -velocity.angular.y;
            let previous = brain.drive;
            let routes = &session.arena_state.routes;
            let way = decision.destination.and_then(|to| {
                let from = middles.get(&robot.id).copied().unwrap_or(self_position);
                let height = decision.target.and_then(|id| middles.get(&id));
                let end = Vec3::new(to[0], height.map_or(from.y, |p| p.y), to[1]);
                let radius = brain.driver.handling.radius;
                let next = routes.next(from * SCRIPT_AXES, end * SCRIPT_AXES, radius)? * script;
                // Flipper.LostComponent adds Charge only after the last weapon comes off.
                let armed = brain
                    .flipper_weapons
                    .iter()
                    .any(|&i| robot.damage.health.operational(i));
                let aim = forward.angle_to(end.xz() - location);
                let charges = !armed
                    && (from.distance(end) < 3.0 || aim.abs() <= 0.35)
                    && routes.clear(from * SCRIPT_AXES, end * SCRIPT_AXES, radius);
                let way = if charges { end.xz() } else { next } - location;
                Some((way.length(), forward.angle_to(way), charges))
            });
            let edge = routes
                .edge
                .filter(|_| mode == arena_core::match_rules::Mode::TableTop);
            brain.drive = if let Some(edge) = edge.filter(|_| brain.plan == Plan::AvoidEdge) {
                let (throttle, heading) = edge.avoid(location * script, forward * script);
                Some((throttle, brain.driver.turn(heading, turning)))
            } else if brain.plan == Plan::Invert {
                Some(brain.invert.execute())
            } else if faces {
                let heading = forward.angle_to(direction);
                Some((0.0, brain.driver.turn(heading, turning)))
            } else {
                way.map(|(distance, heading, charges)| {
                    // The first tick only selects a tactic. Don't spend the car's first boost.
                    if first_tick && brain.driver.handling.car {
                        return (0., 0.);
                    }
                    let throttle = if charges {
                        1.0
                    } else {
                        brain.driver.throttle(distance, heading, speed)
                    };
                    (throttle, brain.driver.turn(heading, turning))
                })
            };
            // The original's robots stop turning when they let go of the steering. On our tyres
            // some spin on under power, so steer against a turn that is too fast.
            let excess = turning.abs() / brain.driver.handling.turn_speed - 1.0;
            if excess > 0.0 && brain.plan != Plan::Invert {
                let against = -turning.signum() * excess.min(1.0);
                brain.drive = brain.drive.map(|(throttle, _)| (throttle, against));
            }
            let near = edge.is_some_and(|edge| edge.near(location * script, ahead * script));
            let charges = way.is_some_and(|(.., charges)| charges);
            if brain
                .driver
                .thinks(near && charges && brain.plan == Plan::Fight)
            {
                // `Unstuck` waits while the opponent has been stuck for longer.
                let warned = |id: u32| session.immobility[id as usize - 1].warned_for();
                let enemy_first = decision
                    .target
                    .is_some_and(|enemy| warned(enemy) > warned(robot.id));
                let inverts = brain.invert.wins(upside_down, counting_out && !enemy_first);
                brain.plan = if near {
                    Plan::AvoidEdge
                } else if inverts {
                    Plan::Invert
                } else {
                    Plan::Fight
                };
                brain.drive = brain.drive.map(|_| (0.0, 0.0));
            }
            if let Some(throttle) = brain.driver.throttle_override(previous, speed) {
                brain.drive = brain.drive.map(|(_, turn)| (throttle, turn));
            }
        }
        let dot = forward.dot(direction).clamp(-1.0, 1.0);
        let mut turn = (forward.y * direction.x - forward.x * direction.y).clamp(-1.0, 1.0);
        let reverse_allowed = matches!(decision.tactic, Tactic::Recover | Tactic::Flee);
        if !reverse_allowed && dot < -0.8 && turn.abs() < 0.25 {
            turn = if robot.id % 2 == 0 { 1.0 } else { -1.0 };
        }
        let follows =
            brain.plan != Plan::Fight || faces || decision.destination.is_some() && !waiting;
        let still = faces || brain.plan == Plan::Invert;
        let drive = brain.drive.or(still.then_some((0.0, 0.0)));
        let (throttle, turn) = if let Some((throttle, turn)) = drive.filter(|_| follows) {
            (throttle, -turn)
        } else if waiting || direction == Vec2::ZERO {
            (0.0, if waiting { 0.0 } else { turn })
        } else if dot < -0.5 {
            (if reverse_allowed { -0.5 } else { 0.0 }, turn)
        } else {
            (dot.max(0.25), turn)
        };
        courses.push(Course {
            robot: robot.id,
            forward,
            steers: brain.controls.steers(),
            plan: brain.plan,
            tactic: decision.tactic,
            target: decision.target,
            destination: decision.destination.map(Vec2::from),
            direction,
            waiting,
            throttle,
            turn,
        });
    }
}

pub(crate) fn act(mut session: ResMut<Session>, poses: Query<&Transform, With<RobotBody>>) {
    if session.drivers.courses.is_empty() {
        return;
    }
    let session = &mut *session;
    let positions: BTreeMap<u32, Vec3> = session
        .robots
        .iter()
        .filter_map(|robot| {
            let pose = poses.get(*robot.bodies.first()?).ok()?;
            Some((robot.id, pose.translation))
        })
        .collect();
    for course in &session.drivers.courses {
        let Some(robot) = session.robots.iter_mut().find(|r| r.id == course.robot) else {
            continue;
        };
        let (Some(document), Some(rig)) = (&robot.document, &robot.rig) else {
            continue;
        };
        let Some(brain) = session.drivers.by_robot.get_mut(&robot.id) else {
            continue;
        };
        let resources = (rig.electrical.capacity <= 0.0 || rig.electrical.fraction() > 0.08)
            && (rig.pneumatic.capacity <= 0.0 || rig.pneumatic.fraction() > 0.08);
        let (fire, spin_up) = weapon_intent(
            positions.get(&robot.id).copied().unwrap_or(Vec3::ZERO),
            course.target.and_then(|id| positions.get(&id).copied()),
            course.forward,
            &brain.obstacles,
            resources && !course.waiting && course.tactic != Tactic::Recover,
        );
        let samples = if brain.plan == Plan::Invert
            && let Some(keys) = brain.invert.strikes()
        {
            brain.controls.press(keys)
        } else {
            let mut intent = ai_controls::Intent {
                forward: course.throttle,
                turn: course.turn,
                fire,
            };
            let upside_down = poses.get(brain.body).is_ok_and(|pose| pose.up().y < 0.0);
            // SuperAI reverses both axes. On Rapier tyres a robot on its back still turns
            // the same way, so reversing the turn would steer it away from its opponent.
            if brain.invert.fights_on(upside_down) {
                intent.forward = -intent.forward;
            }
            brain.controls.samples_with_spin(intent, spin_up)
        };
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
pub(super) fn combat_nose(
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
            let start = line.find(['\'', '"'])?;
            let quote = line.as_bytes()[start] as char;
            let (name, rest) = line[start + 1..].split_once(quote)?;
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

fn flipper_weapons(binding: &str) -> Vec<usize> {
    if binding.split('"').nth(1) != Some("Flipper") {
        return Vec::new();
    }
    let Some((_, weapons)) = binding.split_once("'weapons'") else {
        return Vec::new();
    };
    weapons
        .split_once('(')
        .and_then(|(_, ids)| ids.split_once(')'))
        .map(|(ids, _)| {
            ids.split(',')
                .filter_map(|id| id.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

struct NativeHandling {
    drive: Handling,
    flipper_weapons: Vec<usize>,
}

fn native_handling(bindings: &str, robot_name: &str) -> NativeHandling {
    let binding = binding(bindings, robot_name).unwrap_or_default();
    let number = |name, default| {
        setting(binding, name)
            .and_then(|value| value.trim().parse().ok())
            .filter(|value: &f32| value.is_finite() && *value > 0.0)
            .unwrap_or(default)
    };
    let usual = Handling::default();
    let drive = Handling {
        car: setting(binding, "car").is_some_and(|v| v.trim() == "True"),
        radius: number("radius", usual.radius),
        top_speed: number("topspeed", usual.top_speed),
        throttle: number("throttle", usual.throttle * 100.0) / 100.0,
        turn_speed: number("turnspeed", usual.turn_speed),
        turn: number("turn", usual.turn * 100.0) / 100.0,
    };
    NativeHandling {
        drive,
        flipper_weapons: flipper_weapons(binding),
    }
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
    use super::{Handling, StuckPolicy, native_handling, native_nose, weapon_intent};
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
    list.append( ("BEAR", "Chopper", { 'radius':1.4, 'topspeed' : 9.0, 'throttle': 110, 'turnspeed': 1.0, 'turn' : 20 }) )
    #list.append( ("EMERGENCY", "Flipper", { 'radius':1.2 }) )
    list.append( ("EMERGENCY", "Flipper", { 'topspeed': 12.0, 'radius' : 1.5 }) )
    list.append( ("Scout", "Rammer") )
"#;
        let usual = Handling::default();
        let bear = Handling {
            car: false,
            radius: 1.4,
            top_speed: 9.0,
            throttle: 1.1,
            turn_speed: 1.0,
            turn: 0.2,
        };
        let handling = |name| native_handling(bindings, name).drive;
        assert_eq!(handling("Bear"), bear);
        assert_eq!(handling("EMERGENCY").radius, 1.5);
        assert_eq!(handling("Scout"), usual);
        assert_eq!(handling("A new one"), usual);
    }

    #[test]
    fn car_steering_and_flipper_weapons_are_independent() {
        let bindings = r#"
    list.append( ("Sentinel", "Flipper", { 'car': True, 'weapons': (11,) }) )
    list.append( ("BackSlash", "Flipper", { 'weapons': (16, 17) }) )
    list.append( ("BEAR", "Chopper", { 'weapons': (13, 14) }) )
"#;
        let sentinel = native_handling(bindings, "Sentinel");
        let backslash = native_handling(bindings, "BackSlash");
        assert!(sentinel.drive.car);
        assert!(!backslash.drive.car);
        assert_eq!(sentinel.flipper_weapons, [11]);
        assert_eq!(backslash.flipper_weapons, [16, 17]);
        assert!(native_handling(bindings, "BEAR").flipper_weapons.is_empty());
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
        let probe = "list.append(('Infinity NL', 'Probe', {'nose': -math.pi / 2}))";
        assert_eq!(native_nose(probe, "Infinity NL"), Some(FRAC_PI_2));
    }
}
