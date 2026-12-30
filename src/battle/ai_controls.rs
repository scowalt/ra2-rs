//! Wiring-aware input generation for a robot AI.
//!
//! Construct [`WiringAnalysis`] once from the same document and resolved rig used
//! by the simulation, then keep one [`AiControls`] per robot. Call
//! [`AiControls::samples`] exactly once per control tick and pass its result to
//! `arena_core::mechanism::Controls::evaluate` in the same order. Both controls
//! instances must start at their default state and advance together. Rebuild the
//! analysis and reset both instances when the document or rig changes.
//!
//! This module infers wheel drives from rigid-body ownership and joint axes. Other
//! actuators are treated as weapons; no claim is made that geometry can distinguish
//! a weapon from a self-righting mechanism. Shared wires and unavailable actions
//! are resolved as a best-effort compromise, not bypassed with direct commands.

use arena_core::{
    Vec3,
    device::DeviceKind,
    mechanism::{ActuatorKind, Command, Controls, Rig},
    robot::RobotDefinition,
};

/// Requested chassis motion and weapon use. Motion is clamped to -1..=1;
/// positive turn means left. `fire` is a sustained request: edge-triggered
/// weapons are retriggered after their estimated stroke and return time.
#[derive(Clone, Copy, Debug, Default)]
pub struct Intent {
    pub forward: f32,
    pub turn: f32,
    pub fire: bool,
}

#[derive(Clone, Copy, Debug)]
struct Wheel {
    component: usize,
    forward_sign: f32,
    side: f32,
    /// Distance in front of the middle of the chassis.
    along: f32,
}

/// Immutable wiring and geometry derived from one robot and its resolved rig.
#[derive(Clone)]
pub struct WiringAnalysis {
    robot: RobotDefinition,
    wheels: Vec<Wheel>,
    steering: Vec<(usize, f32)>,
    /// One key drives the fixed wheels of the two sides apart.
    tank: bool,
    /// Hovercraft engines: forward and turn are direct commands.
    hovers: Vec<usize>,
    weapons: Vec<usize>,
    slots: Vec<(usize, usize)>,
    /// The slots that move the robot.
    drive_slots: Vec<(usize, usize)>,
    reload_ticks: Vec<u32>,
    continuous: Vec<bool>,
    /// Weapons that work while their control is held (flamethrower, magnet).
    held: Vec<bool>,
    side_scale: f32,
    /// Share of a forward request that a hovercraft engine can deliver: it only
    /// pushes along the chassis's own front, so -1 with the nose at the back.
    hover_share: f32,
}

impl WiringAnalysis {
    /// Analyze actual component bindings and rigid bodies. Invalid bindings and
    /// degenerate joint axes are ignored, as in the native control evaluator.
    #[cfg(test)]
    pub fn new(robot: &RobotDefinition, rig: &Rig) -> Self {
        Self::facing(robot, rig, Self::front(robot, rig))
    }

    /// Yaw of the side that a player drives by and that the camera follows: the
    /// Workshop's front, unless that side is across wheels which only roll along Z.
    pub fn front(robot: &RobotDefinition, rig: &Rig) -> f32 {
        let front = robot.front();
        if !Self::facing(robot, rig, front).drives() && Self::facing(robot, rig, 0.0).drives() {
            0.0
        } else {
            front
        }
    }

    /// Analyze bindings for a robot that drives and fights with `nose` in
    /// front, measured as yaw from the chassis's -Z side.
    pub fn facing(robot: &RobotDefinition, rig: &Rig, nose: f32) -> Self {
        let forward = arena_core::Quat::from_rotation_y(nose) * Vec3::NEG_Z;
        let left = Vec3::Y.cross(forward);
        let mut wheels = Vec::new();
        let mut steering = Vec::new();
        let mut weapons = Vec::new();
        let mut reload_ticks = vec![DEFAULT_RELOAD_TICKS; robot.components.len()];
        let mut continuous = vec![false; robot.components.len()];
        for joint in &rig.joints {
            if joint.component >= robot.components.len() {
                continue;
            }
            if joint.kind == ActuatorKind::Steering {
                if !steering.iter().any(|&(i, _)| i == joint.component) {
                    let sign = joint.axis.dot(Vec3::Y);
                    if sign.is_finite() && sign.abs() > 0.05 {
                        steering.push((joint.component, sign.signum()));
                    }
                }
                continue;
            }
            let wheel_body = robot
                .components
                .iter()
                .enumerate()
                .filter(|(_, c)| c.class.eq_ignore_ascii_case("Wheel"))
                .flat_map(|(i, _)| {
                    rig.component_bodies
                        .get(i)
                        .copied()
                        .into_iter()
                        .chain(rig.objects.get(i).into_iter().flatten().copied())
                        .map(move |body| (i, body))
                })
                .find(|&(_, body)| descendant(rig, joint.child, body));
            if joint.kind == ActuatorKind::Spin
                && let Some((wheel, body)) = wheel_body
            {
                // Rolling without slip makes the centre velocity opposite to
                // the contact point velocity ω × (-up): v = ω × up.
                let tangent = joint.axis.cross(Vec3::Y).dot(forward);
                if tangent.is_finite() && tangent.abs() > 0.05 {
                    let position = rig
                        .bodies
                        .get(body)
                        .map_or(joint.anchor, |b| b.frame.w_axis.truncate());
                    let side = position.dot(left);
                    wheels.push(Wheel {
                        component: joint.component,
                        forward_sign: tangent.signum() * rig.drive_sign(wheel),
                        side: if side.is_finite() { side } else { 0.0 },
                        along: position.dot(forward),
                    });
                    continue;
                }
            }
            if matches!(joint.kind, ActuatorKind::Burst | ActuatorKind::BurstPiston) {
                let duration = 1.5 + (joint.stop - joint.start).abs() / joint.return_speed.max(0.1);
                if duration.is_finite() {
                    reload_ticks[joint.component] = (duration * CONTROL_HZ).ceil().max(1.0) as u32;
                }
            }
            if joint.kind != ActuatorKind::Passive && !weapons.contains(&joint.component) {
                weapons.push(joint.component);
            }
            if joint.kind == ActuatorKind::Spin {
                continuous[joint.component] = true;
            }
        }
        // Cannon and other directly controlled components need not have a joint.
        for binding in &robot.bindings {
            if let Some(part) = robot.components.get(binding.component)
                && matches!(binding.action.as_str(), "Fire" | "Fire burst" | "Activate")
                && !part.class.eq_ignore_ascii_case("Wheel")
                // Wiring on a zone is an output of the zone, not a weapon to fire.
                && !part.class.eq_ignore_ascii_case("SmartZone")
                && !weapons.contains(&binding.component)
            {
                weapons.push(binding.component);
            }
        }
        for cannon in rig.devices.iter().filter(|d| d.kind == DeviceKind::Cannon) {
            // A press before the chamber is full is lost, so leave a margin.
            reload_ticks[cannon.component] =
                (arena_core::device::CANNON_RECHARGE * CONTROL_HZ * 1.25) as u32;
        }
        let hovers: Vec<usize> = rig
            .devices
            .iter()
            .filter(|d| d.kind == DeviceKind::Hovercraft)
            .map(|d| d.component)
            .collect();
        let held = robot
            .components
            .iter()
            .map(|c| DeviceKind::of(&c.class).is_some_and(DeviceKind::held))
            .collect();
        let mut slots = Vec::new();
        let mut drive_slots = Vec::new();
        for b in &robot.bindings {
            if b.component >= robot.components.len() {
                continue;
            }
            if let Some(i) = robot
                .controllers
                .iter()
                .position(|c| c.position == b.controller)
                && b.key < robot.controllers[i].keys.len()
            {
                let slot = (i, b.key);
                if !slots.contains(&slot) {
                    slots.push(slot);
                }
                let drives = wheels.iter().any(|w| w.component == b.component)
                    || steering.iter().any(|&(c, _)| c == b.component)
                    || hovers.contains(&b.component);
                if drives && !drive_slots.contains(&slot) {
                    drive_slots.push(slot);
                }
            }
        }
        // A robot can turn like a tank and have steered wheels as well, as BEAR does.
        let steered = |w: &Wheel| steering.iter().any(|&(i, _)| i == w.component);
        let fixed: Vec<Wheel> = wheels.iter().copied().filter(|w| !steered(w)).collect();
        let push = |w: &Wheel, (c, key): (usize, usize)| {
            let mut command = Command::default();
            for b in robot.bindings.iter().filter(|b| {
                b.component == w.component
                    && b.key == key
                    && b.controller == robot.controllers[c].position
            }) {
                command.apply(&robot.components[b.component].class, &b.action, 1.0, false);
            }
            command.drive * w.forward_sign
        };
        let tank = slots.iter().any(|&slot| {
            fixed.iter().any(|w| push(w, slot) > 0.0) && fixed.iter().any(|w| push(w, slot) < 0.0)
        });
        // A tank pivot drives the pair equally in opposite directions, even
        // when the chassis origin is closer to one axle than the other.
        let midpoint = match fixed.as_slice() {
            [a, b] if tank => (a.side + b.side) * 0.5,
            _ => 0.0,
        };
        for w in &mut wheels {
            if steered(w) || !steering.is_empty() && !tank {
                w.side = 0.0;
            } else {
                w.side -= midpoint;
            }
        }
        // Wheels that steer behind the fixed axle swing the tail, not the nose.
        let axle = fixed.iter().map(|w| w.along).sum::<f32>() / fixed.len() as f32;
        for (component, sign) in &mut steering {
            if wheels
                .iter()
                .any(|w| w.component == *component && w.along < axle)
            {
                *sign = -*sign;
            }
        }
        let side_scale = wheels.iter().map(|w| w.side.abs()).fold(0.0_f32, f32::max);
        Self {
            robot: robot.clone(),
            wheels,
            steering,
            tank,
            hovers,
            weapons,
            slots,
            drive_slots,
            reload_ticks,
            continuous,
            held,
            side_scale,
            hover_share: nose.cos(),
        }
    }

    /// The side to put in front, given the one a script names: `nose`, or the
    /// robot's own front. Scripts name robots, so a player's robot can share a name
    /// with one built sideways. Turn sideways only if nothing drives it otherwise.
    pub fn usable_nose(robot: &RobotDefinition, rig: &Rig, nose: f32) -> f32 {
        let backwards = nose.cos() < -0.99;
        let own = Self::facing(robot, rig, 0.0);
        if !backwards && own.drives() {
            0.0
        } else {
            nose
        }
    }

    /// Whether a wheel or a hovercraft engine can move the robot along its front.
    pub fn drives(&self) -> bool {
        !self.wheels.is_empty() || !self.hovers.is_empty() && self.hover_share.abs() > 0.5
    }

    /// The original's AI scripts drive every robot with its analog controls `Forward` and
    /// `LeftRight` (`Throttle` and `Turn` in `AI/__init__.py`). `None` for a robot that
    /// lacks them, or whose first key there drives it backwards or turns it right.
    fn named_controls(&self) -> Option<[usize; 2]> {
        let control = |name: &str| {
            self.robot.controllers.iter().position(|c| {
                let own = c.name.strip_prefix("Name: ").unwrap_or(&c.name);
                own.trim() == name && c.kind == 1 && c.keys.len() == 2
            })
        };
        // How far the first key of a control pushes the robot forward and to the left.
        let push = |control: usize| {
            let mut samples = vec![vec![]; self.robot.controllers.len()];
            samples[control] = vec![1.0];
            let out = Controls::default().evaluate(&self.robot, &samples);
            let (mut forward, mut left) = (0.0, 0.0);
            for wheel in &self.wheels {
                let drive = out[wheel.component].drive * wheel.forward_sign;
                forward += drive;
                left -= drive * wheel.side;
            }
            for &(i, sign) in &self.steering {
                left += out[i].steer * sign;
            }
            for &i in &self.hovers {
                forward += out[i].drive * self.hover_share;
                left += out[i].steer;
            }
            (forward, left)
        };
        let named = [control("Forward")?, control("LeftRight")?];
        (push(named[0]).0 > 0.0 && push(named[1]).1 > 0.0).then_some(named)
    }

    /// Car-like chassis: turning needs the wheels to roll. A robot that also turns
    /// like a tank is not one.
    pub fn has_steering(&self) -> bool {
        !self.steering.is_empty() && !self.tank
    }
    /// Number of wheel joints whose direction could be inferred.
    #[cfg(test)]
    pub fn wheel_count(&self) -> usize {
        self.wheels.len()
    }
    /// Component indices identified as weapon or auxiliary actuators.
    #[cfg(test)]
    pub fn weapons(&self) -> &[usize] {
        &self.weapons
    }
}

fn descendant(rig: &Rig, ancestor: usize, body: usize) -> bool {
    if ancestor >= rig.bodies.len() || body >= rig.bodies.len() {
        return false;
    }
    let mut pending = vec![ancestor];
    let mut visited = vec![false; rig.bodies.len()];
    while let Some(current) = pending.pop() {
        if current == body {
            return true;
        }
        if visited[current] {
            continue;
        }
        visited[current] = true;
        for j in &rig.joints {
            if j.parent == current && j.child < visited.len() && !visited[j.child] {
                pending.push(j.child);
            }
        }
    }
    false
}

const CONTROL_HZ: f32 = 120.0;
// Directly controlled cannons lack a RigJoint from which to estimate a cycle.
const DEFAULT_RELOAD_TICKS: u32 = 120;

/// Stateful input generator. Clone together with the simulation controls for
/// deterministic rollback; do not use a single instance for multiple robots.
#[derive(Clone)]
pub struct AiControls {
    analysis: WiringAnalysis,
    controls: Controls,
    /// The drive and turn controls to press directly, instead of solving for them.
    named: Option<[usize; 2]>,
    cooldown: Vec<u32>,
    cached: Option<Cached>,
}

#[derive(Clone)]
struct Cached {
    forward: f32,
    turn: f32,
    fire: bool,
    spin_up: bool,
    ready: Vec<bool>,
    samples: Vec<Vec<f32>>,
}

impl AiControls {
    pub fn steers(&self) -> bool {
        self.analysis.has_steering()
    }

    pub fn new(analysis: WiringAnalysis) -> Self {
        let cooldown = vec![0; analysis.robot.components.len()];
        Self {
            analysis,
            controls: Controls::default(),
            named: None,
            cooldown,
            cached: None,
        }
    }

    /// For a computer player: drives with the controls that the original's AI scripts
    /// press, where the robot has them.
    pub fn computer(analysis: WiringAnalysis) -> Self {
        Self {
            named: analysis.named_controls(),
            ..Self::new(analysis)
        }
    }

    /// Generate native input levels indexed by controller and key, each in 0..=1.
    /// The internal native evaluator advances once; the caller must evaluate the
    /// returned samples once as well, including when the robot is disabled.
    /// Call at the simulation fixed rate of 120 Hz. Cooldowns are conservative
    /// estimates; physical actuator state and available resources are not observed.
    #[cfg(test)]
    pub fn samples(&mut self, intent: Intent) -> Vec<Vec<f32>> {
        self.samples_with_spin(intent, intent.fire)
    }

    /// The spinner may be started before the opponent enters striking range.
    pub fn samples_with_spin(&mut self, intent: Intent, spin_up: bool) -> Vec<Vec<f32>> {
        let mut samples = self.begin_step();
        let robot = &self.analysis.robot;
        let forward = finite_unit(intent.forward);
        let turn = finite_unit(intent.turn);
        let side_scale = self.analysis.side_scale;
        let ready: Vec<bool> = self
            .analysis
            .weapons
            .iter()
            .map(|&i| self.cooldown[i] == 0)
            .collect();
        if let Some(cache) = &self.cached
            && cache.forward == forward
            && cache.turn == turn
            && cache.fire == intent.fire
            && cache.spin_up == spin_up
            && cache.ready == ready
        {
            let samples = cache.samples.clone();
            self.track_commands(&samples);
            return samples;
        }
        let mut desired = vec![Command::default(); robot.components.len()];
        let mut weights = vec![0.0_f32; robot.components.len()];
        if let Some([drive, steer]) = self.named {
            samples[drive] = vec![forward.max(0.0), (-forward).max(0.0)];
            samples[steer] = vec![turn.max(0.0), (-turn).max(0.0)];
        } else {
            for wheel in &self.analysis.wheels {
                let side = if side_scale > 1e-5 {
                    wheel.side / side_scale
                } else {
                    0.0
                };
                desired[wheel.component].drive =
                    (forward - turn * side).clamp(-1.0, 1.0) * wheel.forward_sign;
                weights[wheel.component] = 1.0;
            }
            for &(i, sign) in &self.analysis.steering {
                desired[i].steer = turn * sign;
                weights[i] = 1.0;
            }
            for &i in &self.analysis.hovers {
                desired[i].drive = forward * self.analysis.hover_share;
                desired[i].steer = turn;
                weights[i] = 1.0;
            }
        }
        for &i in &self.analysis.weapons {
            if self.analysis.held[i] {
                desired[i].drive = f32::from(intent.fire);
                weights[i] = 0.6;
                continue;
            }
            let active = if self.analysis.continuous[i] {
                spin_up
            } else {
                intent.fire
            };
            let positive = robot.bindings.iter().any(|binding| {
                binding.component == i
                    && matches!(
                        binding.action.as_str(),
                        "Spin Clockwise"
                            | "On Clockwise"
                            | "On/Off Clockwise"
                            | "Forward"
                            | "Extend"
                    )
            });
            let negative = robot.bindings.iter().any(|binding| {
                binding.component == i
                    && matches!(
                        binding.action.as_str(),
                        "Spin Counter-clockwise"
                            | "On Counter-clockwise"
                            | "On/Off Counter-clockwise"
                            | "Backward"
                            | "Retract"
                    )
            });
            desired[i].drive = if active && positive {
                1.0
            } else if active && negative {
                -1.0
            } else {
                0.0
            };
            desired[i].fire = active && self.cooldown[i] == 0;
            weights[i] = 0.6;
        }
        self.descend(&mut samples, &desired, &weights, forward, turn);
        if self.named.is_none() && self.press_pair(&mut samples, &desired, &weights, forward, turn)
        {
            self.descend(&mut samples, &desired, &weights, forward, turn);
        }
        let before = self.controls.snapshot();
        self.track_commands(&samples);
        // A repeated level is safe to reuse only after all edge/latch state is stable.
        self.cached = if before == self.controls.snapshot() {
            Some(Cached {
                forward,
                turn,
                fire: intent.fire,
                spin_up,
                ready,
                samples: samples.clone(),
            })
        } else {
            None
        };
        samples
    }

    pub fn press(&mut self, keys: &[arena_core::smart_zone::Input]) -> Vec<Vec<f32>> {
        let mut samples = self.begin_step();
        for &(controller, key) in keys {
            samples[controller][key] = 1.0;
        }
        self.track_commands(&samples);
        self.cached = None;
        samples
    }

    fn begin_step(&mut self) -> Vec<Vec<f32>> {
        for remaining in &mut self.cooldown {
            *remaining = remaining.saturating_sub(1);
        }
        let controllers = &self.analysis.robot.controllers;
        controllers
            .iter()
            .map(|c| vec![0.0; c.keys.len()])
            .collect()
    }

    fn track_commands(&mut self, samples: &[Vec<f32>]) {
        let commands = self.controls.evaluate(&self.analysis.robot, samples);
        for &i in &self.analysis.weapons {
            if commands[i].fire {
                self.cooldown[i] = self.analysis.reload_ticks[i];
            }
        }
    }

    /// Levels worth trying on a key of controller `ci` for this request.
    fn levels(&self, ci: usize, forward: f32, turn: f32) -> Vec<f32> {
        let mut levels = vec![0.0, 1.0];
        if self.analysis.robot.controllers[ci].kind != 2 {
            for level in [
                forward.abs(),
                turn.abs(),
                (forward + turn).abs().min(1.0),
                (forward - turn).abs().min(1.0),
            ] {
                if !levels.contains(&level) {
                    levels.push(level);
                }
            }
        }
        levels
    }

    /// Coordinate descent evaluates the complete native wiring each time. This
    /// respects shared bindings, switch latches and action-level toggles.
    fn descend(
        &self,
        samples: &mut [Vec<f32>],
        desired: &[Command],
        weights: &[f32],
        forward: f32,
        turn: f32,
    ) {
        for _ in 0..3 {
            let mut changed = false;
            for &(ci, key) in &self.analysis.slots {
                if self.named.is_some_and(|named| named.contains(&ci)) {
                    continue;
                }
                let original = samples[ci][key];
                let mut best = original;
                let mut best_score = self.score(samples, desired, weights);
                for level in self.levels(ci, forward, turn) {
                    samples[ci][key] = level;
                    let s = self.score(samples, desired, weights);
                    if s + 1e-5 < best_score {
                        best_score = s;
                        best = level;
                    }
                }
                samples[ci][key] = best;
                changed |= (best - original).abs() > 1e-5;
            }
            if !changed {
                break;
            }
        }
    }

    /// Driving forward in a full turn stops the wheels of one side. With separate
    /// Forward and turn keys that takes both at once, and neither helps alone.
    /// Returns whether a pair of drive keys came closer to the request.
    fn press_pair(
        &self,
        samples: &mut [Vec<f32>],
        desired: &[Command],
        weights: &[f32],
        forward: f32,
        turn: f32,
    ) -> bool {
        // A real gain, not a cheaper way to do the same.
        const GAIN: f32 = 0.01;
        let mut best_score = self.score(samples, desired, weights) - GAIN;
        if best_score <= 0.0 {
            return false;
        }
        let mut best = None;
        let slots = &self.analysis.drive_slots;
        for (n, &(ca, ka)) in slots.iter().enumerate() {
            for &(cb, kb) in &slots[n + 1..] {
                let original = (samples[ca][ka], samples[cb][kb]);
                for a in self.levels(ca, forward, turn) {
                    for b in self.levels(cb, forward, turn) {
                        samples[ca][ka] = a;
                        samples[cb][kb] = b;
                        let s = self.score(samples, desired, weights);
                        if s < best_score {
                            best_score = s;
                            best = Some([(ca, ka, a), (cb, kb, b)]);
                        }
                    }
                }
                samples[ca][ka] = original.0;
                samples[cb][kb] = original.1;
            }
        }
        for (c, k, level) in best.into_iter().flatten() {
            samples[c][k] = level;
        }
        best.is_some()
    }

    fn score(&self, samples: &[Vec<f32>], desired: &[Command], weights: &[f32]) -> f32 {
        let actual = self
            .controls
            .clone()
            .evaluate(&self.analysis.robot, samples);
        actual
            .iter()
            .zip(desired)
            .zip(weights)
            .zip(&self.analysis.held)
            .map(|(((a, d), w), held)| {
                let drive = a.drive - d.drive;
                let steer = a.steer - d.steer;
                // A held weapon follows the level; the press itself means nothing.
                let fire = f32::from(a.fire != d.fire && !held);
                w * (drive * drive + steer * steer + fire * 2.0)
            })
            .sum::<f32>()
            + samples.iter().flatten().sum::<f32>() * 0.0001
    }
}

fn finite_unit(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use arena_core::{
        JointKind, Mat4, Quat,
        mechanism::{RigBody, RigJoint},
        robot::{ControlBinding, Controller, RobotComponent},
    };

    use std::f32::consts::{FRAC_PI_2, PI};

    pub fn component(class: &str) -> RobotComponent {
        RobotComponent {
            parent: Some(0),
            parent_mount: 0,
            own_mount: 0,
            mounting: Default::default(),
            class: class.into(),
            definition: String::new(),
            settings: Default::default(),
        }
    }
    pub fn joint(component: usize, child: usize, axis: Vec3, kind: ActuatorKind) -> RigJoint {
        RigJoint {
            component,
            parent: 0,
            child,
            anchor: Vec3::ZERO,
            axis,
            child_rotation: Quat::IDENTITY,
            kind,
            motion: JointKind::Slider {
                limits: [-1.0, 1.0],
            },
            limits: None,
            speed: 1.0,
            return_speed: 1.0,
            force: 1.0,
            burst_force: 1.0,
            electricity: 0.0,
            air: 0.0,
            start: 0.0,
            stop: 1.0,
        }
    }
    fn fixture() -> (RobotDefinition, Rig) {
        let mut r = arena_core::editor::Workshop::new().robot;
        r.components.extend([
            component("SpinMotor"),
            component("Wheel"),
            component("SpinMotor"),
            component("Wheel"),
            component("BurstPiston"),
        ]);
        r.controllers = (0..3)
            .map(|i| Controller {
                name: String::new(),
                position: [i, 0],
                kind: 1,
                keys: vec![vec![], vec![]],
            })
            .collect();
        for (c, key, part, action) in [
            (0, 0, 1, "Spin Clockwise"),
            (0, 1, 1, "Spin Counter-clockwise"),
            (1, 0, 3, "Spin Clockwise"),
            (1, 1, 3, "Spin Counter-clockwise"),
            (2, 0, 5, "Fire"),
        ] {
            r.bindings.push(ControlBinding {
                component: part,
                controller: [c, 0],
                key,
                action: action.into(),
            });
        }
        let mut rig = Rig::default();
        rig.bodies = [-1.0, 1.0, 0.0]
            .into_iter()
            .map(|x| RigBody {
                name: String::new(),
                frame: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
                mass: 1.0,
                friction: 0.3,
            })
            .collect();
        rig.component_bodies = vec![0, 0, 0, 0, 1, 2];
        rig.objects = vec![vec![], vec![], vec![0], vec![], vec![1], vec![]];
        // Motors drive opposite-facing wheel axes; their child bodies carry the wheels.
        rig.joints = vec![
            joint(1, 0, Vec3::X, ActuatorKind::Spin),
            joint(3, 1, -Vec3::X, ActuatorKind::Spin),
            joint(5, 2, Vec3::Y, ActuatorKind::BurstPiston),
        ];
        (r, rig)
    }
    #[test]
    fn differential_drive_and_burst_use_native_controls() {
        let (r, rig) = fixture();
        let analysis = WiringAnalysis::new(&r, &rig);
        assert_eq!(analysis.wheel_count(), 2);
        assert_eq!(analysis.weapons(), &[5]);
        let mut ai = AiControls::new(analysis);
        let mut native = Controls::default();
        let out = native.evaluate(
            &r,
            &ai.samples(Intent {
                forward: 1.0,
                turn: 0.0,
                fire: true,
            }),
        );
        assert_eq!((out[1].drive, out[3].drive), (-1.0, 1.0));
        assert!(out[5].fire);
        let out = native.evaluate(
            &r,
            &ai.samples(Intent {
                forward: 0.0,
                turn: 1.0,
                fire: true,
            }),
        );
        assert_eq!((out[1].drive, out[3].drive), (1.0, 1.0));
        assert!(!out[5].fire);
        let out = native.evaluate(
            &r,
            &ai.samples(Intent {
                fire: true,
                ..Default::default()
            }),
        );
        assert!(!out[5].fire);
    }
    #[test]
    fn a_reversed_wheel_gets_the_opposite_command() {
        let (r, mut rig) = fixture();
        rig.reversed_wheels = vec![4];
        let mut ai = AiControls::new(WiringAnalysis::new(&r, &rig));
        let mut native = Controls::default();
        for (forward, turn, drives) in [(1.0, 0.0, (-1.0, -1.0)), (0.0, 1.0, (1.0, -1.0))] {
            let intent = Intent {
                forward,
                turn,
                fire: false,
            };
            let out = native.evaluate(&r, &ai.samples(intent));
            assert_eq!((out[1].drive, out[3].drive), drives);
        }
    }
    #[test]
    fn a_robot_built_sideways_drives_with_its_nose_in_front() {
        let (r, mut rig) = fixture();
        // The nose is the chassis's left side (-X), with a wheel on either side of it.
        rig.joints[0].axis = -Vec3::Z;
        rig.joints[1].axis = Vec3::Z;
        for (body, z) in [(0, 1.0), (1, -1.0)] {
            rig.bodies[body].frame = Mat4::from_translation(Vec3::new(0.0, 0.0, z));
        }
        let blind = WiringAnalysis::new(&r, &rig);
        assert_eq!((blind.wheel_count(), blind.weapons().len()), (0, 3));

        let analysis = WiringAnalysis::facing(&r, &rig, FRAC_PI_2);
        assert_eq!(analysis.wheel_count(), 2);
        assert_eq!(analysis.weapons(), &[5]);
        // A robot that shares its name but drives forwards keeps its own front.
        let (plain, plain_rig) = fixture();
        let mut angled_rig = plain_rig.clone();
        for joint in &mut angled_rig.joints {
            joint.axis = Quat::from_rotation_y(15_f32.to_radians()) * joint.axis;
        }
        for (robot, rig, nose, usable) in [
            (&plain, &angled_rig, FRAC_PI_2, 0.0),
            (&plain, &angled_rig, PI, PI),
            (&r, &rig, FRAC_PI_2, FRAC_PI_2),
            (&plain, &plain_rig, FRAC_PI_2, 0.0),
            (&plain, &plain_rig, PI, PI),
        ] {
            assert_eq!(WiringAnalysis::usable_nose(robot, rig, nose), usable);
        }
        let mut ai = AiControls::new(analysis);
        let mut native = Controls::default();
        let mut drive = |forward, turn| {
            let intent = Intent {
                forward,
                turn,
                fire: false,
            };
            // Spinning up a weapon must leave the wheels alone.
            let out = native.evaluate(&r, &ai.samples_with_spin(intent, true));
            // Travel of each wheel towards -X: axle × up.
            [(0, 1), (1, 3)]
                .map(|(joint, part)| -rig.joints[joint].axis.cross(Vec3::Y).x * out[part].drive)
        };
        assert_eq!(drive(1.0, 0.0), [1.0, 1.0]);
        assert_eq!(drive(-1.0, 0.0), [-1.0, -1.0]);
        // Facing -X, left is +Z: a left turn holds that wheel back.
        assert_eq!(drive(0.0, 1.0), [-1.0, 1.0]);
        assert_eq!(drive(0.0, 0.0), [0.0, 0.0]);
    }
    #[test]
    fn a_full_turn_while_driving_presses_two_keys_at_once() {
        let (mut r, rig) = fixture();
        // Forward and Back on one control, Left and Right on another. The left
        // motor drives forward counter-clockwise, the right one clockwise.
        r.bindings.retain(|b| b.component == 5);
        for (c, key, left, right) in [
            (0, 0, "Counter-clockwise", "Clockwise"),
            (0, 1, "Clockwise", "Counter-clockwise"),
            (1, 0, "Clockwise", "Clockwise"),
            (1, 1, "Counter-clockwise", "Counter-clockwise"),
        ] {
            for (part, way) in [(1, left), (3, right)] {
                r.bindings.push(ControlBinding {
                    component: part,
                    controller: [c, 0],
                    key,
                    action: format!("Spin {way}"),
                });
            }
        }
        let mut ai = AiControls::new(WiringAnalysis::new(&r, &rig));
        let mut native = Controls::default();
        for (forward, turn, wheels) in [
            (1.0, 0.0, [1.0, 1.0]),
            (1.0, 1.0, [0.0, 1.0]),
            (1.0, -1.0, [1.0, 0.0]),
            (-1.0, 1.0, [-1.0, 0.0]),
            (-1.0, -1.0, [0.0, -1.0]),
        ] {
            let out = native.evaluate(
                &r,
                &ai.samples(Intent {
                    forward,
                    turn,
                    fire: false,
                }),
            );
            assert_eq!(
                [-out[1].drive, out[3].drive],
                wheels,
                "forward {forward}, turn {turn}"
            );
        }
    }
    #[test]
    fn switches_and_on_off_actions_release_and_toggle() {
        let (mut r, rig) = fixture();
        r.controllers[0].kind = 2;
        r.bindings[3].action = "On/Off Counter-clockwise".into();
        let mut ai = AiControls::new(WiringAnalysis::new(&r, &rig));
        let mut native = Controls::default();
        let go = Intent {
            forward: 1.0,
            ..Default::default()
        };
        for _ in 0..3 {
            let out = native.evaluate(&r, &ai.samples(go));
            assert_eq!((out[1].drive, out[3].drive), (-1.0, 1.0));
        }
        let out = native.evaluate(&r, &ai.samples(Intent::default()));
        assert_eq!((out[1].drive, out[3].drive), (0.0, 0.0));
    }
    #[test]
    fn heading_picks_the_front_and_invalid_bindings_are_ignored() {
        let (mut r, rig) = fixture();
        r.heading = PI;
        r.bindings.push(ControlBinding {
            component: 999,
            controller: [99, 99],
            key: 100,
            action: "Fire".into(),
        });
        let mut ai = AiControls::new(WiringAnalysis::new(&r, &rig));
        let out = Controls::default().evaluate(
            &r,
            &ai.samples(Intent {
                forward: 1.0,
                turn: f32::NAN,
                fire: false,
            }),
        );
        assert_eq!((out[1].drive, out[3].drive), (1.0, -1.0));
    }
    /// Run with RA2_GAME_DIR pointing at the original game data.
    #[test]
    #[ignore = "requires original RA2 models"]
    fn original_models_produce_wired_drive_signals() {
        use ra2_formats::{
            ModelImporters,
            assembly::{ResolvedComponent, assemble},
            components::{ComponentCatalog, ComponentDefinition, normalize},
        };
        use std::{
            collections::BTreeMap,
            path::{Path, PathBuf},
            sync::Arc,
        };
        fn scan(path: &Path, index: &mut BTreeMap<String, PathBuf>, root: &Path) {
            if path.is_dir() {
                for entry in std::fs::read_dir(path).unwrap().flatten() {
                    scan(&entry.path(), index, root);
                }
            } else if let Ok(relative) = path.strip_prefix(root) {
                index.insert(normalize(&relative.to_string_lossy()), path.to_owned());
            }
        }
        let root = crate::test_assets::game_dir();
        let mut index = BTreeMap::new();
        scan(&root, &mut index, &root);
        let catalog =
            ComponentCatalog::from_cfz(&std::fs::read(root.join("Components.cfz")).unwrap())
                .unwrap();
        let decoder = ModelImporters::with_ra2();
        for path in [
            "AI/Team0/Bot0.bot",
            "AI/Team0/Bot2.bot",
            "AI/Team2/Bot2.bot",
            "Teams/Team0/Bot0.bot",
            "AI/Team13/Bot2.bot",
        ] {
            let robot = ra2_formats::bot::decode(&std::fs::read(root.join(path)).unwrap()).unwrap();
            let mut models = vec![ResolvedComponent {
                key: "chassis".into(),
                model: Arc::new(robot.chassis.model.clone().unwrap()),
                hidden: false,
            }];
            let mut definitions = vec![ComponentDefinition::parse("")];
            for part in robot.components.iter().skip(1) {
                let def = catalog.get(&part.definition).unwrap().clone();
                let key = normalize(&def.model_path().unwrap());
                let model = decoder
                    .decode(&std::fs::read(&index[&key]).unwrap())
                    .unwrap()
                    .model;
                models.push(ResolvedComponent {
                    key,
                    model: Arc::new(model),
                    hidden: part.class == "SmartZone",
                });
                definitions.push(def);
            }
            let assembly = assemble(&robot, &models).unwrap();
            let rig =
                ra2_formats::mechanisms::build(&robot, &assembly, &models, &definitions).unwrap();
            let analysis = WiringAnalysis::new(&robot, &rig);
            assert!(analysis.wheel_count() > 0, "{path}: no wheel drives");
            let mut ai = AiControls::new(analysis.clone());
            let samples = ai.samples(Intent {
                forward: 1.0,
                ..Default::default()
            });
            let commands = Controls::default().evaluate(&robot, &samples);
            assert!(
                analysis.wheels.iter().any(|w| {
                    let joint = rig
                        .joints
                        .iter()
                        .find(|j| j.component == w.component)
                        .unwrap();
                    let traction = joint.axis.cross(Vec3::Y) * commands[w.component].drive;
                    traction.dot(Vec3::NEG_Z) > 0.5
                }),
                "{path}: no forward wheel command"
            );
        }
    }
    #[test]
    fn weapon_with_only_reverse_binding_is_driven() {
        let (mut robot, mut rig) = fixture();
        rig.joints[2].kind = ActuatorKind::Spin;
        let binding = robot
            .bindings
            .iter_mut()
            .find(|binding| binding.component == 5)
            .unwrap();
        binding.action = "Spin Counter-clockwise".into();
        let mut ai = AiControls::new(WiringAnalysis::new(&robot, &rig));
        let mut controls = Controls::default();
        let commands = controls.evaluate(
            &robot,
            &ai.samples(Intent {
                fire: true,
                ..Default::default()
            }),
        );
        assert_eq!(commands[5].drive, -1.0);
    }

    #[test]
    fn spinup_does_not_trigger_short_range_weapon() {
        let (mut robot, mut rig) = fixture();
        robot.components.push(component("SpinMotor"));
        let spin = robot.components.len() - 1;
        robot.controllers.push(Controller {
            name: "spinner".into(),
            position: [6, 0],
            kind: 1,
            keys: vec![vec![]],
        });
        robot.bindings.push(ControlBinding {
            component: spin,
            controller: [6, 0],
            key: 0,
            action: "Spin Clockwise".into(),
        });
        rig.joints.push(joint(spin, 2, Vec3::Y, ActuatorKind::Spin));
        let mut ai = AiControls::new(WiringAnalysis::new(&robot, &rig));
        let mut controls = Controls::default();
        let commands = controls.evaluate(&robot, &ai.samples_with_spin(Intent::default(), true));
        assert!(commands[spin].drive > 0.5);
        assert!(
            !commands[5].fire,
            "distant enemy must not trigger the hammer"
        );
        let commands = controls.evaluate(
            &robot,
            &ai.samples_with_spin(
                Intent {
                    fire: true,
                    ..Default::default()
                },
                true,
            ),
        );
        assert!(commands[5].fire, "nearby enemy should trigger the hammer");
    }

    #[test]
    fn burst_cooldown_tracks_stroke_and_does_not_reset_on_release() {
        let (r, rig) = fixture();
        let mut ai = AiControls::new(WiringAnalysis::new(&r, &rig));
        let mut native = Controls::default();
        let mut fired = Vec::new();
        for tick in 0..600 {
            let want = tick != 30;
            let commands = native.evaluate(
                &r,
                &ai.samples(Intent {
                    fire: want,
                    ..Default::default()
                }),
            );
            if commands[5].fire {
                fired.push(tick);
            }
        }
        // The fixture stroke takes 1.5 + 1/1 = 2.5 seconds.
        assert_eq!(fired, vec![0, 300]);
    }

    #[test]
    fn a_weapon_pressed_by_name_reloads_before_it_fires_on_request() {
        let (r, rig) = fixture();
        let mut ai = AiControls::new(WiringAnalysis::new(&r, &rig));
        let mut native = Controls::default();
        let mut fired = Vec::new();
        for tick in 0..600 {
            let samples = if tick < 10 {
                ai.press(&[(2, 0)])
            } else {
                ai.samples(Intent {
                    fire: true,
                    ..Default::default()
                })
            };
            if native.evaluate(&r, &samples)[5].fire {
                fired.push(tick);
            }
        }
        assert_eq!(fired, vec![0, 300]);
    }

    #[test]
    fn steering_joint_controls_heading_without_tank_mixing() {
        let (mut r, mut rig) = fixture();
        r.components.push(component("Steering"));
        let i = r.components.len() - 1;
        r.controllers.push(Controller {
            name: String::new(),
            position: [4, 0],
            kind: 1,
            keys: vec![vec![], vec![]],
        });
        for (key, action) in [(0, "Left"), (1, "Right")] {
            r.bindings.push(ControlBinding {
                component: i,
                controller: [4, 0],
                key,
                action: action.into(),
            });
        }
        rig.joints
            .push(joint(i, 2, -Vec3::Y, ActuatorKind::Steering));
        let mut ai = AiControls::new(WiringAnalysis::new(&r, &rig));
        let commands = Controls::default().evaluate(
            &r,
            &ai.samples(Intent {
                forward: 1.0,
                turn: 1.0,
                fire: false,
            }),
        );
        assert_eq!((commands[1].drive, commands[3].drive), (-1.0, 1.0));
        assert_eq!(commands[i].steer, -1.0);
    }

    /// Two fixed wheels on `Forward`, and a pair of steered wheels `behind` them.
    /// With `tank`, `LeftRight` also drives the fixed wheels apart.
    pub fn car(behind: bool, tank: bool) -> (RobotDefinition, Rig) {
        let (mut r, mut rig) = fixture();
        r.bindings.retain(|b| b.component == 5);
        r.components
            .extend([component("Steering"), component("Wheel")]);
        let mut wire = |part: usize, controller: i32, actions: [&str; 2]| {
            for (key, action) in actions.into_iter().enumerate() {
                r.bindings.push(ControlBinding {
                    component: part,
                    controller: [controller, 0],
                    key,
                    action: action.into(),
                });
            }
        };
        let (cw, ccw) = ("Spin Clockwise", "Spin Counter-clockwise");
        wire(1, 0, [ccw, cw]);
        wire(3, 0, [cw, ccw]);
        wire(6, 0, ["Backward", "Forward"]);
        if tank {
            wire(1, 1, [cw, ccw]);
            wire(3, 1, [cw, ccw]);
        }
        // Behind the fixed wheels, a left turn takes wheels that point right.
        let turn = if behind {
            ["Right", "Left"]
        } else {
            ["Left", "Right"]
        };
        wire(6, 1, turn);
        // The knuckle, then the hub that carries the steered wheel.
        let z = if behind { 1.0 } else { -1.0 };
        for _ in 0..2 {
            rig.bodies.push(RigBody {
                name: String::new(),
                frame: Mat4::from_translation(Vec3::new(0.0, 0.0, z)),
                mass: 1.0,
                friction: 0.3,
            });
        }
        rig.component_bodies.extend([2, 4]);
        rig.objects.extend([vec![], vec![4]]);
        let mut hub = joint(6, 4, Vec3::X, ActuatorKind::Spin);
        hub.parent = 3;
        rig.joints
            .extend([joint(6, 3, Vec3::Y, ActuatorKind::Steering), hub]);
        (r, rig)
    }

    #[test]
    fn an_offset_drive_pair_pivots_without_pressing_forward_or_reverse() {
        let (mut robot, mut rig) = car(false, true);
        rig.joints.retain(|j| j.component != 6);
        robot.bindings.retain(|b| b.component != 6);
        rig.bodies[0].frame.w_axis.x = -0.4;
        let mut ai = AiControls::new(WiringAnalysis::new(&robot, &rig));
        for turn in [-1., 1.] {
            let samples = ai.samples(Intent {
                turn,
                ..Default::default()
            });
            assert_eq!(samples[0], [0., 0.]);
            assert_eq!(samples[1], [turn.max(0.), (-turn).max(0.)]);
        }
    }

    #[test]
    fn a_car_steers_by_its_own_turn_keys_wherever_its_steered_wheels_are() {
        for (behind, tank) in [(false, false), (true, false), (false, true), (true, true)] {
            let (r, rig) = car(behind, tank);
            let analysis = WiringAnalysis::new(&r, &rig);
            assert_eq!(analysis.has_steering(), !tank);
            for forward in [-1.0_f32, -0.5, 0.0, 0.3, 1.0] {
                for turn in [-1.0_f32, -0.6, 0.3, 1.0] {
                    let samples = AiControls::new(analysis.clone()).samples(Intent {
                        forward,
                        turn,
                        fire: false,
                    });
                    let keys = |level: f32| vec![level.max(0.0), (-level).max(0.0)];
                    assert_eq!(
                        samples[..2],
                        [keys(forward), keys(turn)],
                        "behind {behind}, tank {tank}: forward {forward}, turn {turn}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_computer_player_presses_forward_and_left_right_as_the_original_does() {
        for (behind, tank) in [(false, false), (false, true), (true, true)] {
            let (mut r, rig) = car(behind, tank);
            for (control, name) in r.controllers.iter_mut().zip(["Forward", "LeftRight"]) {
                control.name = format!("Name: {name}");
            }
            // A second pair of drive keys, like SnowJob's TurboForward.
            r.controllers.push(Controller {
                name: "Name: TurboForward".into(),
                position: [9, 0],
                kind: 1,
                keys: vec![vec![], vec![]],
            });
            for (part, key, action) in [
                (1, 0, "Spin Counter-clockwise"),
                (1, 1, "Spin Clockwise"),
                (3, 0, "Spin Clockwise"),
                (3, 1, "Spin Counter-clockwise"),
            ] {
                r.bindings.push(ControlBinding {
                    component: part,
                    controller: [9, 0],
                    key,
                    action: action.into(),
                });
            }
            let analysis = WiringAnalysis::new(&r, &rig);
            for (forward, turn) in [
                (0.3_f32, 0.6_f32),
                (0.3, -1.0),
                (1.0, 0.6),
                (-0.5, 1.0),
                (0.0, 0.3),
                (0.0, 0.0),
            ] {
                let intent = Intent {
                    forward,
                    turn,
                    fire: true,
                };
                let samples = AiControls::computer(analysis.clone()).samples(intent);
                let keys = |level: f32| vec![level.max(0.0), (-level).max(0.0)];
                assert_eq!(samples[..2], [keys(forward), keys(turn)]);
                assert!(samples[2][0] > 0.5, "the weapon still fires");
                assert_eq!(
                    samples[3],
                    [0.0, 0.0],
                    "the scripts name no other drive key"
                );
            }
        }
    }

    #[test]
    fn a_computer_player_falls_back_on_the_wiring_when_the_named_controls_do_not_fit() {
        let (mut r, rig) = fixture();
        let go = Intent {
            forward: 1.0,
            ..Default::default()
        };
        let wheels = |r: &RobotDefinition| {
            let analysis = WiringAnalysis::new(r, &rig);
            let samples = AiControls::computer(analysis).samples(go);
            let out = Controls::default().evaluate(r, &samples);
            (out[1].drive, out[3].drive)
        };
        // One control for each side, with no names or with misleading ones.
        assert_eq!(wheels(&r), (-1.0, 1.0));
        r.controllers[0].name = "Name: Forward".into();
        r.controllers[1].name = "Name: LeftRight".into();
        assert_eq!(wheels(&r), (-1.0, 1.0));
    }

    #[test]
    #[ignore = "requires the original computer robots (RA2_GAME_DIR)"]
    fn every_native_computer_robot_is_driven_by_its_named_controls() {
        let mut robots = 0;
        for path in (0..15).flat_map(|t| (0..3).map(move |b| format!("AI/Team{t}/Bot{b}.bot"))) {
            let (mut app, robot) = crate::garage::tests::native_garage(&path);
            app.update();
            let garage = app.world().resource::<crate::garage::Garage>();
            let catalog = app.world().resource::<crate::editor::catalog::Catalog>();
            let rig = garage.rig.as_ref().unwrap();
            let nose = super::super::ai::combat_nose(&robot, catalog);
            let nose = WiringAnalysis::usable_nose(&robot, rig, nose);
            let ai = AiControls::computer(WiringAnalysis::facing(&robot, rig, nose));
            assert!(ai.named.is_some(), "{path} {}", robot.name);
            robots += 1;
        }
        assert_eq!(robots, 45);
    }

    #[test]
    #[ignore = "requires original BEAR and Sentinel (RA2_GAME_DIR)"]
    fn native_cars_turn_the_way_they_are_told() {
        // Heading change to the left, in degrees, after 1.5 s of one request.
        let turned = |path: &str, forward: f32, turn: f32| {
            let mut d = crate::battle::ai_tests::duel(path, bevy::prelude::Vec2::Y);
            let rig = d.app.world().resource::<super::super::Session>().robots[1]
                .rig
                .clone()
                .unwrap();
            let mut ai = AiControls::new(WiringAnalysis::new(&d.robot, &rig));
            let mut yaw = 0.0;
            for _ in 0..180 {
                let samples = ai.samples(Intent {
                    forward,
                    turn,
                    fire: false,
                });
                let mut session = d.app.world_mut().resource_mut::<super::super::Session>();
                let me = &mut session.robots[1];
                me.commands = me.controls.evaluate(&d.robot, &samples);
                d.app.update();
                let velocity = d
                    .app
                    .world()
                    .get::<bevy_rapier3d::prelude::Velocity>(d.body);
                yaw += velocity.unwrap().angular.y * crate::STEP as f32;
            }
            yaw.to_degrees()
        };
        for turn in [0.6_f32, 1.0, -0.6, -1.0] {
            for (path, forward) in [
                ("AI/Team2/Bot2.bot", 1.0),
                ("AI/Team2/Bot2.bot", 0.3),
                ("AI/Team2/Bot2.bot", 0.0),
                ("AI/Team2/Bot2.bot", -0.5),
                ("AI/Team0/Bot2.bot", 1.0),
                ("AI/Team0/Bot2.bot", 0.3),
            ] {
                let yaw = turned(path, forward, turn);
                println!("{path}: forward {forward}, turn {turn}: {yaw:.0} deg");
                assert!(
                    yaw * turn.signum() > 10.0,
                    "{path}: forward {forward}, turn {turn}: {yaw:.0} deg"
                );
            }
        }
    }

    #[test]
    fn hovercraft_moves_and_a_held_weapon_is_not_blipped() {
        use arena_core::device::RigDevice;
        for (kind, action) in [(1, "Fire"), (4, "Fire burst"), (2, "Fire burst")] {
            let mut r = arena_core::editor::Workshop::new().robot;
            let first = r.components.len();
            r.components.extend([
                component("Hovercraft"),
                component("Flamethrower"),
                component("SmartZone"),
            ]);
            r.controllers = [(1, 2), (1, 2), (kind, 1)]
                .into_iter()
                .enumerate()
                .map(|(i, (kind, keys))| Controller {
                    name: String::new(),
                    position: [i as i32, 0],
                    kind,
                    keys: vec![vec![]; keys],
                })
                .collect();
            for (part, c, key, action) in [
                (first, 0, 0, "Forward"),
                (first, 0, 1, "Backward"),
                (first, 1, 0, "Left"),
                (first, 1, 1, "Right"),
                (first + 1, 2, 0, action),
                (first + 2, 2, 0, "Activate"),
            ] {
                r.bindings.push(ControlBinding {
                    component: part,
                    controller: [c, 0],
                    key,
                    action: action.into(),
                });
            }
            let rig = Rig {
                devices: vec![RigDevice {
                    component: first,
                    body: 0,
                    kind: DeviceKind::Hovercraft,
                    outlet: Vec3::ZERO,
                    axis: Vec3::Z,
                    up: Vec3::Y,
                    depth: 0.,
                    half_face: 0.,
                    electricity: 0.,
                    air: 20.,
                    power: 14.,
                    ball: None,
                }],
                ..Default::default()
            };
            // The engine still pushes along the chassis when the weapon is at the back.
            let mut backwards = AiControls::new(WiringAnalysis::facing(&r, &rig, PI));
            let out = Controls::default().evaluate(
                &r,
                &backwards.samples(Intent {
                    forward: 1.0,
                    turn: 0.0,
                    fire: false,
                }),
            );
            assert_eq!((out[first].drive, out[first].steer), (-1.0, 0.0));
            assert_eq!(WiringAnalysis::usable_nose(&r, &rig, PI), PI);
            assert_eq!(WiringAnalysis::usable_nose(&r, &rig, FRAC_PI_2), 0.0);
            let analysis = WiringAnalysis::new(&r, &rig);
            assert_eq!(analysis.weapons(), &[first + 1], "a zone is not a weapon");
            let mut ai = AiControls::new(analysis);
            let mut native = Controls::default();
            for (forward, turn) in [(1., 0.), (-0.5, 0.), (0., 1.), (0.5, -1.)] {
                let out = native.evaluate(
                    &r,
                    &ai.samples(Intent {
                        forward,
                        turn,
                        fire: false,
                    }),
                );
                assert_eq!((out[first].drive, out[first].steer), (forward, turn));
                assert_eq!(out[first + 1].drive, 0.);
            }
            for _ in 0..400 {
                let out = native.evaluate(
                    &r,
                    &ai.samples(Intent {
                        fire: true,
                        ..Default::default()
                    }),
                );
                assert_eq!(out[first + 1].drive, 1., "{action} on control {kind}");
            }
            let out = native.evaluate(&r, &ai.samples(Intent::default()));
            assert_eq!(out[first + 1].drive, 0.);
        }
    }
    #[test]
    fn steady_inputs_use_cache_and_still_allow_switch_changes() {
        let (mut r, rig) = fixture();
        r.controllers[0].kind = 2;
        let mut ai = AiControls::new(WiringAnalysis::new(&r, &rig));
        let mut native = Controls::default();
        let intent = Intent {
            forward: 1.0,
            ..Default::default()
        };
        for _ in 0..10 {
            native.evaluate(&r, &ai.samples(intent));
        }
        assert!(ai.cached.is_some());
        for _ in 0..120 {
            let out = native.evaluate(&r, &ai.samples(intent));
            assert_eq!((out[1].drive, out[3].drive), (-1.0, 1.0));
            assert!(ai.cached.is_some());
        }
        let out = native.evaluate(&r, &ai.samples(Intent::default()));
        assert_eq!((out[1].drive, out[3].drive), (0.0, 0.0));
    }

    #[test]
    #[ignore = "requires original robot and garage assets"]
    fn native_scout_weapon_actually_moves_under_ai_control() {
        use crate::garage::{Garage, tests::native_garage};
        use bevy::prelude::Transform;
        let (mut app, robot) = native_garage("AI/Team0/Bot0.bot");
        for _ in 0..240 {
            app.update();
        }
        let (rig, bodies) = {
            let garage = app.world().resource::<Garage>();
            (garage.rig.clone().unwrap(), garage.bodies.clone())
        };
        let (joint_index, joint) = rig
            .joints
            .iter()
            .enumerate()
            .find(|(_, joint)| {
                joint.kind == ActuatorKind::Burst
                    && robot.bindings.iter().any(|binding| {
                        binding.component == joint.component && binding.action == "Fire"
                    })
            })
            .expect("Scout must have a wired burst weapon");
        let relative = |app: &bevy::prelude::App| {
            let parent = app.world().get::<Transform>(bodies[joint.parent]).unwrap();
            let child = app.world().get::<Transform>(bodies[joint.child]).unwrap();
            parent.rotation.inverse() * child.rotation
        };
        let initial = relative(&app);
        let mut ai = AiControls::new(WiringAnalysis::new(&robot, &rig));
        let mut largest_angle = 0.0_f32;
        let mut activated = false;
        for _ in 0..240 {
            let samples = ai.samples(Intent {
                fire: true,
                ..Default::default()
            });
            let mut garage = app.world_mut().resource_mut::<Garage>();
            garage.commands = garage.controls.evaluate(&robot, &samples);
            drop(garage);
            app.update();
            activated |= app.world().resource::<Garage>().states[joint_index].burst_time > 0.0;
            largest_angle = largest_angle.max(initial.angle_between(relative(&app)));
        }
        assert!(activated, "AI never triggered the burst actuator");
        assert!(
            largest_angle > 0.05,
            "AI fired but the weapon did not move ({largest_angle})"
        );
    }

    #[test]
    #[ignore = "requires original robot and garage assets"]
    fn native_robots_drive_headlessly() {
        use crate::garage::{Garage, tests::native_garage};
        use bevy::prelude::{Transform, Vec3 as BevyVec3};
        for path in [
            "AI/Team0/Bot0.bot",
            "AI/Team0/Bot2.bot",
            "AI/Team2/Bot2.bot",
        ] {
            let (mut app, robot) = native_garage(path);
            for _ in 0..240 {
                app.update();
            }
            let (body, rig) = {
                let g = app.world().resource::<Garage>();
                (g.bodies[0], g.rig.clone().unwrap())
            };
            let analysis = WiringAnalysis::new(&robot, &rig);
            let mut bench = AiControls::new(analysis.clone());
            let now = std::time::Instant::now();
            for tick in 0..1200 {
                std::hint::black_box(bench.samples(Intent {
                    forward: 0.7,
                    turn: (tick as f32 * 0.01).sin(),
                    fire: true,
                }));
            }
            println!("{path}: 1200 changing samples in {:?}", now.elapsed());
            let mut ai = AiControls::new(analysis);
            let start = *app.world().get::<Transform>(body).unwrap();
            let mut shots = 0;
            for _ in 0..240 {
                let samples = ai.samples(Intent {
                    forward: 1.0,
                    turn: 0.0,
                    fire: true,
                });
                let mut g = app.world_mut().resource_mut::<Garage>();
                g.commands = g.controls.evaluate(&robot, &samples);
                shots += g.commands.iter().filter(|c| c.fire).count();
                drop(g);
                app.update();
            }
            let end = app.world().get::<Transform>(body).unwrap().translation;
            let distance = (end - start.translation).dot(start.rotation * BevyVec3::NEG_Z);
            println!("{path}: distance {distance:.2} m, burst commands {shots}");
            assert!(
                shots > 0 && shots <= 4,
                "{path}: invalid burst frequency {shots}"
            );
            if path == "AI/Team0/Bot2.bot" {
                let before = *app.world().get::<Transform>(body).unwrap();
                for _ in 0..240 {
                    let samples = ai.samples(Intent {
                        forward: 0.7,
                        turn: 1.0,
                        fire: false,
                    });
                    let mut g = app.world_mut().resource_mut::<Garage>();
                    g.commands = g.controls.evaluate(&robot, &samples);
                    drop(g);
                    app.update();
                }
                let after = app.world().get::<Transform>(body).unwrap();
                let from = (before.rotation * BevyVec3::NEG_Z)
                    .with_y(0.0)
                    .normalize_or_zero();
                let to = (after.rotation * BevyVec3::NEG_Z)
                    .with_y(0.0)
                    .normalize_or_zero();
                let left_turn = from.cross(to).y;
                println!("{path}: left turn {left_turn:.3}");
                assert!(
                    left_turn > 0.05,
                    "{path}: steering did not turn left ({left_turn})"
                );
            }
            assert!(
                distance > 0.1,
                "{path}: forward displacement {distance}, start {:?}, end {:?}",
                start.translation,
                end
            );
        }
    }
}
