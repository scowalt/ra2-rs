//! Jointless powered parts: Flamethrower, Cannon, Hovercraft and Magnet.
//! Rates and masses come from CFZ/GMF. The force and damage laws below are our
//! calibration for this solver: the original Havok numbers were not recovered.
use crate::{
    Vec3,
    mechanism::{Command, Reservoir},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Flamethrower,
    Cannon,
    Hovercraft,
    Magnet,
}
impl DeviceKind {
    pub fn of(class: &str) -> Option<Self> {
        [
            ("Flamethrower", Self::Flamethrower),
            ("Cannon", Self::Cannon),
            ("Hovercraft", Self::Hovercraft),
            ("Magnet", Self::Magnet),
        ]
        .into_iter()
        .find_map(|(name, kind)| class.eq_ignore_ascii_case(name).then_some(kind))
    }
    /// Works for as long as its control is held, not once per press.
    pub fn held(self) -> bool {
        matches!(self, Self::Flamethrower | Self::Magnet)
    }
}
/// The cannon model carries its ball as a disabled body at the muzzle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    pub radius: f32,
    pub mass: f32,
}
#[derive(Clone, Debug)]
pub struct RigDevice {
    pub component: usize,
    /// Rig body carrying the part; the frame of the vectors below.
    pub body: usize,
    pub kind: DeviceKind,
    pub outlet: Vec3,
    pub axis: Vec3,
    pub up: Vec3,
    /// From the middle of the part forward to its outlet. A cannon's ball waits in
    /// front of the solid barrel, so the outlet itself can be behind a wall.
    pub depth: f32,
    /// Half the height of the front face along `up`. The stock magnet's pole plate is
    /// almost as tall as a robot.
    pub half_face: f32,
    pub electricity: f32,
    pub air: f32,
    pub power: f32,
    /// Absent on community "sound chip" parts, which only play their sound.
    pub ball: Option<Ball>,
}

/// A button's "Fire burst" lasts at least this long.
pub const FLAME_BURST: f32 = 0.5;
/// Time to refill the firing chamber at the full CFZ air rate.
pub const CANNON_RECHARGE: f32 = 1.;
/// Air used to float, as a share of the CFZ rate; thrust and turning use the rest.
pub const HOVER_IDLE_DEMAND: f32 = 0.25;

/// 120 float additions of 1/120 do not reach exactly 1.
const FULL: f32 = 0.9999;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceState {
    /// Cannon chamber, 0..=1.
    pub charge: f32,
    burst: f32,
    armed: bool,
    demand: f32,
    /// Work done in this step, 0..=1.
    pub output: f32,
    /// One ball left the barrel in this step.
    pub shot: bool,
}
impl DeviceState {
    /// A chamber cannot start full without a tank to fill it from.
    pub fn new(device: &RigDevice, pneumatic: &Reservoir) -> Self {
        Self {
            charge: f32::from(device.air <= 0. || pneumatic.capacity > 0.),
            ..Default::default()
        }
    }
    /// Share of the CFZ rates requested in this step. The caller pays for it from
    /// the shared reservoirs, then reports what arrived through [`Self::supply`].
    pub fn step(&mut self, device: &RigDevice, command: Command, dt: f32) -> f32 {
        self.shot = false;
        self.demand = match device.kind {
            DeviceKind::Flamethrower => {
                self.burst = if command.fire {
                    FLAME_BURST
                } else {
                    (self.burst - dt).max(0.)
                };
                if self.burst > 0. {
                    1.
                } else {
                    command.drive.clamp(0., 1.)
                }
            }
            DeviceKind::Magnet => command.drive.clamp(0., 1.),
            DeviceKind::Cannon => {
                self.armed = command.fire && self.charge >= FULL;
                f32::from(self.charge < FULL)
            }
            DeviceKind::Hovercraft => {
                HOVER_IDLE_DEMAND
                    + (1. - HOVER_IDLE_DEMAND)
                        * command.drive.abs().max(command.steer.abs()).min(1.)
            }
        };
        self.demand
    }
    pub fn supply(&mut self, device: &RigDevice, fraction: f32, dt: f32) {
        let fraction = fraction.clamp(0., 1.);
        self.output = 0.;
        match device.kind {
            DeviceKind::Cannon => {
                self.shot = std::mem::take(&mut self.armed);
                self.charge = if self.shot {
                    0.
                } else {
                    (self.charge + self.demand * fraction * dt / CANNON_RECHARGE).min(1.)
                };
            }
            // The cushion itself does not depend on how much thrust is requested.
            DeviceKind::Hovercraft => self.output = fraction,
            _ => self.output = self.demand * fraction,
        }
    }
    /// Broken, detached or uncontrolled. The chamber keeps its air.
    pub fn idle(&mut self) {
        *self = Self {
            charge: self.charge,
            ..Default::default()
        };
    }
}
/// What a network client can show from the replicated command and reserves.
pub fn presented_output(device: &RigDevice, command: Command, electric: f32, air: f32) -> f32 {
    if device.electricity > 0. && electric <= 0. || device.air > 0. && air <= 0. {
        return 0.;
    }
    match device.kind {
        DeviceKind::Cannon => 0.,
        DeviceKind::Hovercraft => 1.,
        _ => command.drive.clamp(0., 1.),
    }
}

pub const FLAME_REACH: f32 = 2.5;
/// Centre ray plus a ring at this slope from the axis.
pub const FLAME_SPREAD: f32 = 0.16;
pub const FLAME_RAYS: usize = 7;
pub const FLAME_PERIOD: f32 = 0.25;
/// All rays together, per period: the damage of the original arena flame hazard.
pub const FLAME_DAMAGE: f32 = 25.;
/// Unit directions of the flame's rays around `axis`.
pub fn flame_rays(axis: Vec3) -> [Vec3; FLAME_RAYS] {
    let side = axis.any_orthonormal_vector();
    let up = axis.cross(side);
    std::array::from_fn(|i| {
        if i == 0 {
            return axis;
        }
        let (sin, cos) =
            ((i - 1) as f32 * std::f32::consts::TAU / (FLAME_RAYS - 1) as f32).sin_cos();
        (axis + (side * cos + up * sin) * FLAME_SPREAD).normalize()
    })
}

/// Muzzle speed relative to the barrel, m/s.
pub const BALL_SPEED: f32 = 30.;
/// A ball is parked again after this time.
pub const BALL_LIFETIME: f32 = 5.;

pub const MAGNET_REACH: f32 = 2.5;
/// Pull on metal touching the pole, N. Within about a metre it beats the grip of a
/// stock middleweight's stopped wheels; further out it only steers rolling robots.
pub const MAGNET_FORCE: f32 = 8000.;
/// Pull of a fully powered pole on metal at `offset`, toward the pole. It fades
/// to nothing at the reach and at right angles to the axis.
pub fn magnet_pull(axis: Vec3, offset: Vec3) -> Vec3 {
    let distance = offset.length();
    if !distance.is_finite() || distance >= MAGNET_REACH {
        return Vec3::ZERO;
    }
    let direction = offset.try_normalize().unwrap_or(axis);
    let facing = direction.dot(axis).max(0.);
    -direction * MAGNET_FORCE * (1. - distance / MAGNET_REACH).powf(1.5) * facing
}

/// Clearance under the engine, m.
pub const HOVER_HEIGHT: f32 = 0.35;
/// The cushion is lost above this height.
pub const HOVER_REACH: f32 = 1.;
/// Maximum lift per CFZ `power` unit, N. The stock engine (14) carries 430 kg.
pub const HOVER_LIFT: f32 = 300.;
/// Maximum thrust per CFZ `power` unit, N.
pub const HOVER_THRUST: f32 = 150.;
pub const HOVER_TURN_SPEED: f32 = 2.5;
/// How far the cushion's centre of pressure can move to keep the robot level, m.
pub const HOVER_CUSHION_RADIUS: f32 = 0.4;
/// Spring and damper of one engine carrying `mass`, limited by its power.
pub fn hover_lift(mass: f32, power: f32, height: f32, climb: f32, gravity: f32) -> f32 {
    const FREQUENCY: f32 = 9.;
    if height >= HOVER_REACH {
        return 0.;
    }
    let acceleration =
        gravity + FREQUENCY * FREQUENCY * (HOVER_HEIGHT - height) - 1.6 * FREQUENCY * climb;
    (mass * acceleration).clamp(0., power * HOVER_LIFT)
}
/// Thrust toward the commanded speed. The `power` value is also the top speed in
/// m/s. Sideways drift decays slowly, so a hovercraft slides through its turns.
pub fn hover_thrust(mass: f32, power: f32, command: f32, forward: f32, sideways: f32) -> [f32; 2] {
    let limit = power * HOVER_THRUST;
    [
        (mass * 2.5 * (command * power - forward)).clamp(-limit, limit),
        (mass * -1.5 * sideways).clamp(-limit, limit),
    ]
}
/// Torque of one engine that carries `inertia`: yaw toward the commanded rate and
/// a push back upright. `spin` is the world angular velocity, `up` the robot's.
pub fn hover_torque(inertia: Vec3, power: f32, steer: f32, up: Vec3, spin: Vec3) -> Vec3 {
    const RIGHTING: f32 = 7.;
    let limit = power * HOVER_LIFT * HOVER_CUSHION_RADIUS;
    let tilt = up.cross(Vec3::Y) * RIGHTING * RIGHTING - spin.with_y(0.) * 1.6 * RIGHTING;
    let level = (inertia * tilt).with_y(0.).clamp_length_max(limit);
    let yaw = (inertia.y * 6. * (steer * HOVER_TURN_SPEED - spin.y)).clamp(-limit, limit);
    level + Vec3::Y * yaw
}

#[cfg(test)]
mod tests {
    use super::*;
    fn device(kind: DeviceKind) -> RigDevice {
        RigDevice {
            component: 1,
            body: 0,
            kind,
            outlet: Vec3::ZERO,
            axis: Vec3::Z,
            up: Vec3::Y,
            depth: 0.,
            half_face: 0.,
            electricity: 0.,
            air: 100.,
            power: 14.,
            ball: None,
        }
    }
    const TANK: Reservoir = Reservoir {
        capacity: 800.,
        remaining: 800.,
        max_rate: 120.,
        waste: 0.,
    };
    const FIRE: Command = Command {
        drive: 0.,
        steer: 0.,
        fire: true,
    };
    const HOLD: Command = Command {
        drive: 1.,
        steer: 0.,
        fire: false,
    };
    const DT: f32 = 1. / 120.;
    /// Seconds of output while `command` is given once, then released.
    fn output_after(d: &RigDevice, command: Command, supply: f32) -> f32 {
        let mut s = DeviceState::new(d, &TANK);
        let mut time = 0.;
        for tick in 0..240 {
            s.step(d, if tick == 0 { command } else { default() }, DT);
            s.supply(d, supply, DT);
            time += s.output * DT;
        }
        time
    }
    fn default<T: Default>() -> T {
        T::default()
    }
    #[test]
    fn flame_burns_while_held_and_a_tap_gives_a_minimum_burst() {
        let d = device(DeviceKind::Flamethrower);
        assert!((output_after(&d, HOLD, 1.) - DT).abs() < 1e-4);
        assert!((output_after(&d, FIRE, 1.) - FLAME_BURST).abs() < 0.02);
        assert_eq!(output_after(&d, FIRE, 0.), 0., "no air, no flame");
        let mut s = DeviceState::new(&d, &TANK);
        for _ in 0..240 {
            assert_eq!(s.step(&d, HOLD, DT), 1.);
            s.supply(&d, 0.5, DT);
            assert_eq!(s.output, 0.5);
        }
        s.step(&d, default(), DT);
        s.supply(&d, 1., DT);
        assert_eq!(s.output, 0.);
    }
    fn shots(tank: &Reservoir, supply: f32, seconds: usize, command: Command) -> usize {
        let d = device(DeviceKind::Cannon);
        let mut s = DeviceState::new(&d, tank);
        (0..120 * seconds)
            .filter(|_| {
                s.step(&d, command, DT);
                s.supply(&d, supply, DT);
                s.shot
            })
            .count()
    }
    #[test]
    fn cannon_shoots_once_per_full_chamber() {
        assert_eq!(shots(&TANK, 1., 4, FIRE), 4);
        assert_eq!(shots(&TANK, 0.5, 4, FIRE), 2, "half the air, half the rate");
        assert_eq!(shots(&TANK, 0., 4, FIRE), 1, "only the chambered shot");
        assert_eq!(shots(&default(), 0., 4, FIRE), 0, "no tank at all");
        assert_eq!(shots(&TANK, 1., 4, HOLD), 0, "a level is not a trigger");
    }
    #[test]
    fn an_idle_device_does_nothing_and_keeps_its_chamber() {
        let d = device(DeviceKind::Cannon);
        let mut s = DeviceState::new(&d, &TANK);
        s.step(&d, FIRE, DT);
        s.idle();
        assert!(!s.shot && s.output == 0. && s.charge == 1.);
        let m = device(DeviceKind::Magnet);
        let mut s = DeviceState::new(&m, &TANK);
        s.step(&m, HOLD, DT);
        s.supply(&m, 1., DT);
        assert_eq!(s.output, 1.);
        s.idle();
        assert_eq!(s.output, 0.);
    }
    #[test]
    fn hovercraft_floats_without_input_and_uses_more_air_to_move() {
        let d = device(DeviceKind::Hovercraft);
        let mut s = DeviceState::new(&d, &TANK);
        assert_eq!(s.step(&d, default(), DT), HOVER_IDLE_DEMAND);
        s.supply(&d, 1., DT);
        assert_eq!(s.output, 1.);
        let turn = Command {
            steer: -1.,
            ..default()
        };
        assert_eq!(s.step(&d, turn, DT), 1.);
        s.supply(&d, 0., DT);
        assert_eq!(s.output, 0., "no air, no cushion");
    }
    #[test]
    fn clients_show_only_powered_devices() {
        let d = device(DeviceKind::Flamethrower);
        assert_eq!(presented_output(&d, HOLD, 0., 5.), 1.);
        assert_eq!(presented_output(&d, HOLD, 5., 0.), 0.);
        assert_eq!(presented_output(&d, default(), 5., 5.), 0.);
        let h = device(DeviceKind::Hovercraft);
        assert_eq!(presented_output(&h, default(), 0., 5.), 1.);
    }
    #[test]
    fn flame_cone_surrounds_its_axis() {
        for axis in [Vec3::Z, Vec3::NEG_X, Vec3::new(0.6, 0., 0.8)] {
            let rays = flame_rays(axis);
            assert!(rays.iter().all(|r| (r.length() - 1.).abs() < 1e-5));
            assert!(rays.iter().all(|r| r.dot(axis) > 0.98));
            let mean = rays.iter().sum::<Vec3>().normalize();
            assert!(mean.abs_diff_eq(axis, 1e-4));
        }
    }
    #[test]
    fn magnet_pull_fades_with_distance_and_angle() {
        let pull = |v| magnet_pull(Vec3::Z, v).length();
        assert_eq!(pull(Vec3::ZERO), MAGNET_FORCE);
        assert!(pull(Vec3::Z * 0.5) > pull(Vec3::Z));
        assert_eq!(pull(Vec3::Z * MAGNET_REACH), 0.);
        assert_eq!(pull(Vec3::X), 0.);
        assert_eq!(pull(Vec3::NEG_Z), 0.);
        assert!(pull(Vec3::new(0.5, 0., 0.5)) < pull(Vec3::Z * 0.5_f32.sqrt()));
        assert!(magnet_pull(Vec3::Z, Vec3::Z).z < 0., "it pulls, not pushes");
    }
    #[test]
    fn hover_lift_settles_at_its_clearance_and_respects_the_engine_power() {
        let mass = 300.;
        assert!((hover_lift(mass, 14., HOVER_HEIGHT, 0., 9.81) - mass * 9.81).abs() < 0.1);
        assert!(hover_lift(mass, 14., 0., 0., 9.81) > mass * 9.81);
        assert_eq!(hover_lift(mass, 14., HOVER_REACH, 0., 9.81), 0.);
        let limit = hover_lift(900., 14., 0., 0., 9.81);
        assert_eq!(limit, 14. * HOVER_LIFT);
        assert!(limit < 900. * 9.81, "900 kg must be too heavy");
        // A dropped 300 kg robot comes to rest at the clearance.
        let (mut height, mut climb) = (0.9_f32, 0.);
        for _ in 0..600 {
            climb += (hover_lift(mass, 14., height, climb, 9.81) / mass - 9.81) * DT;
            height += climb * DT;
        }
        assert!((height - HOVER_HEIGHT).abs() < 0.005, "{height}");
    }
    #[test]
    fn hover_thrust_and_torque_push_toward_the_command() {
        assert_eq!(hover_thrust(300., 14., 0., 0., 0.), [0., 0.]);
        assert!(hover_thrust(300., 14., 1., 0., 0.)[0] > 0.);
        assert!(hover_thrust(300., 14., -1., 0., 0.)[0] < 0.);
        assert!(hover_thrust(300., 14., 0., 0., 2.)[1] < 0.);
        assert_eq!(hover_thrust(300., 14., 1., 14., 0.)[0], 0.);
        let inertia = Vec3::splat(40.);
        assert!(hover_torque(inertia, 14., 1., Vec3::Y, Vec3::ZERO).y > 0.);
        let tilted = Vec3::new(0.3, 1., 0.).normalize();
        let torque = hover_torque(inertia, 14., 0., tilted, Vec3::ZERO);
        let moved = (tilted + torque.normalize().cross(tilted) * 0.1).normalize();
        assert!(moved.y > tilted.y, "torque must bring the robot upright");
        assert!(torque.length() <= 14. * HOVER_LIFT * HOVER_CUSHION_RADIUS + 0.01);
    }
}
