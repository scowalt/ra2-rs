//! Optional SmartZone controls shared by both driver types.
#[cfg(test)]
mod tests;

use crate::gameplay::{RobotInstance, smart_zones};
use arena_core::{
    robot::RobotDefinition,
    smart_zone::{self, Input},
};
use ra2_formats::ai_scripts::ZoneTriggers;

fn inputs(robot: &RobotDefinition, zone: usize, scripts: &ZoneTriggers) -> Vec<Input> {
    let wired: Vec<_> = robot
        .bindings
        .iter()
        .filter(|b| b.component == zone && b.action == "Activate")
        .filter_map(|b| {
            let c = robot
                .controllers
                .iter()
                .position(|c| c.position == b.controller)?;
            (b.key < robot.controllers[c].keys.len()).then_some((c, b.key))
        })
        .collect();
    if !wired.is_empty() {
        return wired;
    }
    let Some(name) = robot.components[zone]
        .settings
        .get("zone")
        .map(|n| n.trim())
        .filter(|n| !n.is_empty())
    else {
        return vec![];
    };
    let same: Vec<_> = smart_zone::named(robot, name).collect();
    if !same.is_empty() {
        return same;
    }
    let robot_name = robot.name.trim().to_lowercase();
    if let Some(binding) = scripts
        .bindings()
        .iter()
        .rfind(|b| b.robot.to_lowercase() == robot_name)
        && binding.zone.trim().eq_ignore_ascii_case(name)
    {
        return smart_zone::resolve(robot, &binding.triggers);
    }
    let lists: Vec<_> = scripts
        .defaults()
        .filter(|(zone, _)| zone.trim().eq_ignore_ascii_case(name))
        .map(|(_, triggers)| triggers)
        .collect();
    let majority = lists
        .iter()
        .rev()
        .max_by_key(|a| lists.iter().filter(|b| b == a).count());
    smart_zone::resolve(robot, majority.copied().unwrap_or_default())
}

pub(super) fn prepare(robot: &mut RobotInstance, scripts: &ZoneTriggers) {
    let Some(doc) = &robot.document else { return };
    for zone in &mut robot.zones {
        zone.alternate
            .get_or_insert_with(|| smart_zone::press(doc, &inputs(doc, zone.component, scripts)));
    }
}

pub(super) fn press(robot: &mut RobotInstance, scripts: &ZoneTriggers) {
    prepare(robot, scripts);
    smart_zones::apply(robot, |zone| zone.alternate.as_deref().unwrap_or_default());
}
