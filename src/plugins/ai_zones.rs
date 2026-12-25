//! Let computer drivers use the same extra bindings as SmartZones for Players.
#[cfg(test)]
mod tests;

use super::{while_on, zone_bindings};
use crate::{
    battle::{Session, computer_drives},
    editor::catalog::Catalog,
    gameplay::{drive, smart_zones},
    multiplayer::Multiplayer,
};
use bevy::prelude::*;

pub(super) const ID: &str = "ai-zones";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        while_on(ID, react.after(smart_zones::update).before(drive::motors)),
    );
}

fn react(
    mut battle: Option<ResMut<Session>>,
    net: Option<Res<Multiplayer>>,
    catalog: Res<Catalog>,
) {
    let Some(battle) = &mut battle else { return };
    if battle.network && !battle.authority {
        return;
    }
    let net = net.as_deref().filter(|_| battle.network);
    for robot in &mut battle.robots {
        if computer_drives(net, robot.id) && robot.zones.iter().any(|z| z.occupied) {
            zone_bindings::press(robot, &catalog.zone_triggers);
        }
    }
}
