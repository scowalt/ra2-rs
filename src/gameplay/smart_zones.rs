//! SmartZones: an opponent inside the zone's volume holds down the controls that
//! the zone is connected to. As in the original, where only the AI scripts read the
//! zones, this works for robots that the computer drives.
use super::*;
use crate::editor::catalog::Catalog;
use arena_core::{robot::RobotAssembly, smart_zone};
use bevy_rapier3d::{parry, rapier::math::Pose};
use ra2_formats::assembly::ResolvedComponent;

pub(crate) struct Zone {
    pub component: usize,
    body: usize,
    /// Hull of the invisible zone mesh in the carrying body's frame.
    hull: Collider,
    /// Commands while somebody is inside, for every component.
    pub presses: Vec<Command>,
    pub alternate: Option<Vec<Command>>,
    pub occupied: bool,
}
pub(crate) fn build(
    robot: &RobotDefinition,
    rig: &Rig,
    assembly: &RobotAssembly,
    models: &[ResolvedComponent],
    catalog: &Catalog,
) -> Vec<Zone> {
    let mut zones = vec![];
    for (i, part) in robot.components.iter().enumerate() {
        if part.class != "SmartZone" {
            continue;
        }
        let body = rig.component_bodies[i];
        let frame = rig.bodies[body].frame.inverse() * assembly.parts[i].transform;
        let points: Vec<_> = models[i]
            .model
            .objects
            .iter()
            .flat_map(|o| o.positions())
            .map(|p| frame.transform_point3(p))
            .collect();
        let name = part.settings.get("zone").map_or("", String::as_str);
        let inputs = smart_zone::resolve(robot, catalog.zone_triggers.triggers(&robot.name, name));
        let Some(hull) = Collider::convex_hull(&points) else {
            continue;
        };
        debug!("SmartZone {name} of {} presses {inputs:?}", robot.name);
        zones.push(Zone {
            component: i,
            body,
            hull,
            presses: smart_zone::press(robot, &inputs),
            alternate: None,
            occupied: false,
        });
    }
    zones
}
pub(crate) fn pose(t: &Transform) -> Pose {
    Pose::from_parts(t.translation, t.rotation)
}
/// One zone in the world. Its box rejects most shapes before the exact test.
pub(crate) struct Probe<'a> {
    hull: &'a Collider,
    pose: Pose,
    bounds: parry::bounding_volume::Aabb,
}
impl<'a> Probe<'a> {
    pub fn new(hull: &'a Collider, body: &Transform) -> Self {
        let pose = pose(body);
        Self {
            hull,
            pose,
            bounds: hull.raw.compute_aabb(&pose),
        }
    }
    pub fn touches(&self, collider: &Collider, at: Pose) -> bool {
        use parry::bounding_volume::BoundingVolume;
        self.bounds.intersects(&collider.raw.compute_aabb(&at))
            && parry::query::intersection_test(
                &self.pose,
                self.hull.raw.as_ref(),
                &at,
                collider.raw.as_ref(),
            )
            .is_ok_and(|hit| hit.intersecting)
    }
    pub fn touches_body(&self, parts: &damage::BodyParts, body: &Transform) -> bool {
        parts.solids.iter().any(|s| {
            self.touches(
                &s.collider,
                pose(body) * Pose::from_parts(s.position, s.rotation),
            )
        })
    }
    fn touches_robot(
        &self,
        robot: &RobotInstance,
        poses: &Query<&Transform, With<RobotBody>>,
    ) -> bool {
        robot
            .bodies
            .iter()
            .zip(&robot.damage.bodies)
            .any(|(entity, parts)| {
                poses
                    .get(*entity)
                    .is_ok_and(|body| self.touches_body(parts, body))
            })
    }
}
/// For each zone of the robot, whether `inside` finds somebody in it. Only a working zone on a
/// robot that can act notices anything.
pub(crate) fn occupied(
    robot: &RobotInstance,
    poses: &Query<&Transform, With<RobotBody>>,
    inside: impl Fn(&Probe) -> bool,
) -> Vec<bool> {
    robot
        .zones
        .iter()
        .map(|zone| {
            robot.running
                && robot.controllable()
                && robot.damage.health.operational(zone.component)
                && robot
                    .bodies
                    .get(zone.body)
                    .and_then(|e| poses.get(*e).ok())
                    .is_some_and(|body| inside(&Probe::new(&zone.hull, body)))
        })
        .collect()
}
pub(crate) fn opponent_inside(
    battle: &crate::battle::Session,
    robot: &RobotInstance,
    probe: &Probe,
    poses: &Query<&Transform, With<RobotBody>>,
) -> bool {
    let side = |id: u32| battle.mode.side(id as usize - 1);
    battle.robots.iter().any(|other| {
        other.running
            && other.id != robot.id
            && side(other.id) != side(robot.id)
            && probe.touches_robot(other, poses)
    })
}
pub(crate) fn set_occupied(robot: &mut RobotInstance, seen: &[bool]) {
    for (zone, &occupied) in robot.zones.iter_mut().zip(seen) {
        zone.occupied = occupied;
    }
}
/// Replaces the previous automatic commands without touching manual inputs.
pub(crate) fn apply(robot: &mut RobotInstance, presses: impl Fn(&Zone) -> &[Command]) {
    robot.automatic.clear();
    for zone in robot.zones.iter().filter(|z| z.occupied) {
        let commands = presses(zone);
        robot.automatic.resize(commands.len(), Command::default());
        for (total, press) in robot.automatic.iter_mut().zip(commands) {
            *total = total.merge(*press);
        }
    }
}
fn hold(robot: &mut RobotInstance, seen: &[bool]) {
    set_occupied(robot, seen);
    apply(robot, |zone| &zone.presses);
}
/// Runs after every source of player and AI commands and before the actuators.
/// The result is rebuilt each step, so a control never stays pressed.
pub(crate) fn update(
    mut garage: ResMut<crate::garage::Garage>,
    mut battle: Option<ResMut<crate::battle::Session>>,
    net: Option<Res<crate::multiplayer::Multiplayer>>,
    poses: Query<&Transform, With<RobotBody>>,
) {
    // A client shows what the host replicates; only the host decides.
    if battle.as_ref().is_some_and(|s| s.network && !s.authority) {
        return;
    }
    let nobody = |robot: &RobotInstance| vec![false; robot.zones.len()];
    // A person drives in Test Robot.
    let quiet = nobody(&garage);
    hold(&mut garage, &quiet);
    let Some(battle) = &mut battle else {
        return;
    };
    let net = net.as_deref().filter(|_| battle.network);
    let seen: Vec<_> = battle
        .robots
        .iter()
        .map(|robot| {
            if crate::battle::computer_drives(net, robot.id) {
                occupied(robot, &poses, |probe| {
                    opponent_inside(battle, robot, probe, &poses)
                })
            } else {
                nobody(robot)
            }
        })
        .collect();
    for (robot, seen) in battle.robots.iter_mut().zip(seen) {
        hold(robot, &seen);
    }
}
#[cfg(test)]
impl Zone {
    /// Middle of the volume in the carrying body's frame.
    pub fn center(&self) -> Vec3 {
        self.hull.raw.compute_local_aabb().center()
    }
}
