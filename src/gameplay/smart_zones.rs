//! SmartZones: an opponent inside the zone's volume holds down the controls that
//! the zone is connected to. The original AI scripts did this for computer
//! players only; here it belongs to the robot, whoever drives it.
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
        let inputs =
            smart_zone::resolve(robot, i, &catalog.zone_triggers.triggers(&robot.name, name));
        let Some(hull) = Collider::convex_hull(&points) else {
            continue;
        };
        debug!("SmartZone {name} of {} presses {inputs:?}", robot.name);
        zones.push(Zone {
            component: i,
            body,
            hull,
            presses: smart_zone::press(robot, &inputs),
            occupied: false,
        });
    }
    zones
}
fn pose(t: &Transform) -> Pose {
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
    fn touches(&self, collider: &Collider, at: Pose) -> bool {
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
/// Runs after every source of player and AI commands and before the actuators.
/// The result is rebuilt each step, so a control never stays pressed.
#[allow(clippy::type_complexity)]
pub(crate) fn update(
    mut host: ResMut<crate::garage::Garage>,
    mut battle: Option<ResMut<crate::battle::Session>>,
    poses: Query<&Transform, With<RobotBody>>,
    loose: Query<(&Transform, &Collider, &RigidBody, &RapierContextEntityLink), Without<RobotBody>>,
) {
    // A client shows what the host replicates; only the host decides.
    if battle.as_ref().is_some_and(|s| s.network && !s.authority) {
        return;
    }
    let mode = battle.as_ref().map(|s| s.mode);
    let occupied: Vec<Vec<bool>> = instances(&host, battle.as_deref())
        .enumerate()
        .map(|(index, robot)| {
            let test_robot = index == 0;
            robot
                .zones
                .iter()
                .map(|zone| {
                    if !robot.running
                        || !robot.controllable()
                        || !robot.damage.health.operational(zone.component)
                    {
                        return false;
                    }
                    let Some(body) = robot.bodies.get(zone.body).and_then(|e| poses.get(*e).ok())
                    else {
                        return false;
                    };
                    let probe = Probe::new(&zone.hull, body);
                    let side = |id: u32| mode.map_or(id as usize, |m| m.side(id as usize - 1));
                    if test_robot {
                        // Nobody else is here. Loose obstacles stand in for opponents.
                        return loose.iter().any(|(at, collider, kind, context)| {
                            context.0 == robot.context
                                && *kind == RigidBody::Dynamic
                                && probe.touches(collider, pose(at))
                        });
                    }
                    battle.iter().flat_map(|s| s.robots.iter()).any(|other| {
                        other.running
                            && other.id != robot.id
                            && side(other.id) != side(robot.id)
                            && probe.touches_robot(other, &poses)
                    })
                })
                .collect()
        })
        .collect();
    for (robot, occupied) in instances_mut(&mut host, battle.as_deref_mut()).zip(occupied) {
        if robot.zones.is_empty() {
            continue;
        }
        robot.automatic.clear();
        for (zone, occupied) in robot.zones.iter_mut().zip(occupied) {
            zone.occupied = occupied;
            if occupied {
                robot
                    .automatic
                    .resize(zone.presses.len(), Command::default());
                for (total, press) in robot.automatic.iter_mut().zip(&zone.presses) {
                    *total = total.merge(*press);
                }
            }
        }
    }
}
#[cfg(test)]
impl Zone {
    /// Middle of the volume in the carrying body's frame.
    pub fn center(&self) -> Vec3 {
        self.hull.raw.compute_local_aabb().center()
    }
}
