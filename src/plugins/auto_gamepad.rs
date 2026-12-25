//! Map the local player's keyboard controls to unused gamepad inputs.
mod pad;

use super::while_on;
use crate::{
    battle::Session,
    frontend::{Navigation, Page},
    gamepad::{self, Pads},
    garage::Garage,
    touch,
};
use arena_core::robot::RobotDefinition;
use bevy::prelude::*;
use pad::{Axis, Binding, Source};
use ra2_formats::bot_input::{BotInput, JOYSTICK_INPUTS};

pub(super) const ID: &str = "auto-gamepad";

pub(super) fn add(app: &mut App) {
    app.add_systems(PreUpdate, while_on(ID, map.after(gamepad::update)));
}

/// Native joystick code of a pad input used by the automatic mapping.
fn code(source: Source) -> usize {
    match source {
        Source::Button(b) => match b {
            pad::Button::LeftTrigger => 4,
            pad::Button::RightTrigger => 5,
            pad::Button::South => 16,
            pad::Button::East => 17,
            pad::Button::West => 18,
            pad::Button::North => 19,
            pad::Button::LeftBumper => 20,
            pad::Button::RightBumper => 21,
        },
        Source::Positive(a) => match a {
            Axis::RightX => 6,
            Axis::RightY => 9,
            Axis::DPadX => 49,
            Axis::DPadY => 48,
        },
        Source::Negative(a) => match a {
            Axis::RightX => 7,
            Axis::RightY => 8,
            Axis::DPadX => 51,
            Axis::DPadY => 50,
        },
    }
}

/// Native joystick codes the robot's wiring listens to.
fn claimed(robot: &RobotDefinition) -> Vec<usize> {
    robot
        .controllers
        .iter()
        .flat_map(|c| &c.keys)
        .filter_map(|record| match BotInput::parse(record)? {
            BotInput::Joystick(input) => Some(input.code()),
            BotInput::Key(_) => None,
        })
        .collect()
}

#[derive(Default)]
struct Mapping {
    hash: u64,
    name: String,
    drive: Option<touch::DriveMap>,
    bindings: Vec<Binding>,
    claimed: Vec<usize>,
}

fn map(
    mut pads: ResMut<Pads>,
    nav: Res<Navigation>,
    session: Option<Res<Session>>,
    garage: Option<Res<Garage>>,
    mut mapping: Local<Mapping>,
) {
    let player = match nav.page {
        Page::Match => session.as_ref().and_then(|s| s.robot(s.local_slot?)),
        Page::Workshop => garage.as_deref().map(|g| &g.instance),
        _ => return,
    };
    if pads.connected().next().is_none() {
        return;
    }
    let mut missing = [0.0_f32; JOYSTICK_INPUTS];
    for levels in pads.connected() {
        for (peak, &level) in missing.iter_mut().zip(levels) {
            *peak = peak.max(level);
        }
    }
    pads.missing = Some(missing);
    let Some(player) = player else { return };
    let Some(robot) = &player.document else {
        return;
    };
    let rig = player.rig.as_ref();
    let s = &mut *mapping;
    let hash = touch::signature(robot) ^ u64::from(rig.is_some());
    if s.hash != hash || s.name != robot.name {
        s.hash = hash;
        s.name = robot.name.clone();
        s.drive = rig.and_then(|rig| touch::DriveMap::new(robot, rig));
        s.claimed = claimed(robot);
        let driven = s.drive.as_ref().map(|d| d.codes()).unwrap_or_default();
        let specs: Vec<_> = touch::specs(robot)
            .into_iter()
            .filter(|spec| !driven.contains(&spec.code))
            .collect();
        s.bindings = pad::bindings(&specs, |source| s.claimed.contains(&code(source)));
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
    let mut keys = std::mem::take(&mut pads.keys);
    // A stick axis bound in the Workshop no longer drives the robot automatically.
    let free = |axis: [usize; 2]| f32::from(!axis.iter().any(|code| s.claimed.contains(code)));
    let (free_x, free_y) = (free([0, 1]), free([2, 3]));
    for levels in pads.connected() {
        let forward = (levels[3] - levels[2]) * free_y;
        let turn = (levels[1] - levels[0]) * free_x;
        if let Some(drive) = s.drive.as_mut()
            && (forward != 0.0 || turn != 0.0)
        {
            keys.extend(drive.levels(forward, turn));
        }
        for b in &s.bindings {
            let level = levels[code(b.source)];
            if level > 0.0 {
                keys.push((b.code, level));
            }
        }
    }
    pads.keys = keys;
}

#[cfg(test)]
mod tests;
