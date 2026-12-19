//! Gamepad adapter: turns pad input into levels of the robot's own keys.
//!
//! The left stick drives the chassis through the same wiring analysis as the touch stick; the
//! remaining keys are assigned to pad inputs by [`arena_input::pad::bindings`]. The result is
//! read where keyboard keys are sampled, so the simulation, network and replay see key levels.
use arena_core::{mechanism::Rig, robot::RobotDefinition};
use arena_input::pad::{self, Axis, Binding, Source};
use bevy::{
    input::{
        InputSystems,
        gamepad::{Gamepad, GamepadAxis, GamepadButton},
    },
    prelude::*,
};
use std::sync::Mutex;

struct State {
    hash: u64,
    name: String,
    drive: Option<crate::touch::DriveMap>,
    bindings: Vec<Binding>,
    seen: bool,
    levels: Vec<(i32, f32)>,
}

static STATE: Mutex<State> = Mutex::new(State {
    hash: 0,
    name: String::new(),
    drive: None,
    bindings: Vec::new(),
    seen: false,
    levels: Vec::new(),
});

/// Called every frame by code that feeds the robot's controls from keys.
pub fn demand(robot: &RobotDefinition, rig: Option<&Rig>) {
    let hash = crate::touch::signature(robot) ^ u64::from(rig.is_some());
    let Ok(mut s) = STATE.lock() else { return };
    if s.hash != hash || s.name != robot.name {
        s.hash = hash;
        s.name = robot.name.clone();
        s.drive = rig.and_then(|rig| crate::touch::DriveMap::new(robot, rig));
        let driven = s.drive.as_ref().map(|d| d.codes()).unwrap_or_default();
        let specs: Vec<_> = crate::touch::specs(robot)
            .into_iter()
            .filter(|spec| !driven.contains(&spec.code))
            .collect();
        s.bindings = pad::bindings(&specs);
        info!(
            "Gamepad mapping for {}: {}",
            robot.name,
            s.bindings
                .iter()
                .map(|b| format!("{:?} -> {}", b.source, b.name))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    s.seen = true;
}

/// Level 0..=1 of a native key code from the gamepad.
pub fn analog(code: i32) -> f32 {
    STATE
        .lock()
        .map(|s| {
            s.levels
                .iter()
                .filter(|(c, _)| *c == code)
                .map(|(_, l)| *l)
                .fold(0.0, f32::max)
        })
        .unwrap_or(0.0)
}

pub struct GamepadPlugin;

impl Plugin for GamepadPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PreUpdate, update.after(InputSystems));
    }
}

fn raw(pad: &Gamepad, source: Source) -> f32 {
    let axis = |a: GamepadAxis| pad.get(a).unwrap_or(0.0);
    let pair = |plus: GamepadButton, minus: GamepadButton| {
        f32::from(pad.pressed(plus)) - f32::from(pad.pressed(minus))
    };
    match source {
        Source::Button(b) => pad
            .get(match b {
                pad::Button::RightTrigger => GamepadButton::RightTrigger2,
                pad::Button::LeftTrigger => GamepadButton::LeftTrigger2,
                pad::Button::RightBumper => GamepadButton::RightTrigger,
                pad::Button::LeftBumper => GamepadButton::LeftTrigger,
                pad::Button::South => GamepadButton::South,
                pad::Button::East => GamepadButton::East,
                pad::Button::West => GamepadButton::West,
                pad::Button::North => GamepadButton::North,
            })
            .unwrap_or(0.0),
        Source::Positive(a) | Source::Negative(a) => match a {
            Axis::RightX => axis(GamepadAxis::RightStickX),
            Axis::RightY => axis(GamepadAxis::RightStickY),
            Axis::DPadX => pair(GamepadButton::DPadRight, GamepadButton::DPadLeft),
            Axis::DPadY => pair(GamepadButton::DPadUp, GamepadButton::DPadDown),
        },
    }
}

fn update(pads: Query<&Gamepad>) {
    let Ok(mut guard) = STATE.lock() else { return };
    let s = &mut *guard;
    s.levels.clear();
    if !std::mem::take(&mut s.seen) {
        return;
    }
    for pad in &pads {
        let stick = pad.left_stick();
        let (forward, turn) = pad::drive(stick.x, stick.y);
        if let Some(drive) = s.drive.as_mut()
            && (forward != 0.0 || turn != 0.0)
        {
            s.levels.extend(drive.levels(forward, turn));
        }
        for b in &s.bindings {
            let level = pad::level(b.source, raw(pad, b.source));
            if level > 0.0 {
                s.levels.push((b.code, level));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::garage::{Garage, tests::native_garage};

    fn drive_with_stick(stick: Vec2) -> (Vec3, f32) {
        let (mut app, robot) = native_garage("Teams/Team0/Bot0.bot");
        app.add_systems(PreUpdate, update);
        let pad = app.world_mut().spawn(Gamepad::default()).id();
        for _ in 0..240 {
            app.update();
        }
        let body = app.world().resource::<Garage>().bodies[0];
        let start = *app.world().get::<Transform>(body).unwrap();
        {
            let mut g = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
            g.analog_mut().set(GamepadAxis::LeftStickX, stick.x);
            g.analog_mut().set(GamepadAxis::LeftStickY, stick.y);
        }
        let keys = ButtonInput::<KeyCode>::default();
        for _ in 0..60 {
            let rig = app.world().resource::<Garage>().rig.clone();
            demand(&robot, rig.as_ref());
            app.update();
            let samples = crate::editor::controls::samples(&robot, &keys, true);
            let mut g = app.world_mut().resource_mut::<Garage>();
            g.commands = g.controls.evaluate(&robot, &samples);
        }
        let end = *app.world().get::<Transform>(body).unwrap();
        let nose = start.rotation * Vec3::NEG_Z;
        let travel = (end.translation - start.translation).dot(nose);
        let yaw = (end.rotation * start.rotation.inverse())
            .to_euler(EulerRot::YXZ)
            .0;
        (Vec3::new(travel, 0.0, 0.0), yaw)
    }

    #[test]
    #[ignore = "requires native robot and garage assets"]
    fn left_stick_forward_drives_the_robot_nose_first() {
        let (travel, _) = drive_with_stick(Vec2::new(0.0, 1.0));
        assert!(travel.x > 0.2, "robot moved {} along its nose", travel.x);
    }

    #[test]
    #[ignore = "requires native robot and garage assets"]
    fn left_stick_right_turns_the_robot_clockwise_from_above() {
        let (_, yaw) = drive_with_stick(Vec2::new(1.0, 0.0));
        assert!(yaw < -0.2, "yaw changed by {yaw}");
    }
}
