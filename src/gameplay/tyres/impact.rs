//! Scenery contacts after CCD has shortened one body's travel. The last CCD
//! substep updates the broad phase but leaves the old contact points in place.
use super::*;
use bevy_rapier3d::rapier::{dynamics::IntegrationParameters, geometry::Collider};

/// From this height of its normal a surface is a floor and not a ramp.
const LEVEL: f32 = 0.999;

#[derive(Default)]
pub(super) struct Impact {
    pub blocked: BTreeSet<Entity>,
    /// Stopped by a ramp. Its hinges have the same gap to close as at a wall, but the wheels
    /// still drive on the floor and the ramp.
    pub on_ramp: BTreeSet<Entity>,
    pub impulses: BTreeMap<Entity, ExternalImpulse>,
}

struct Point {
    at: Vec3,
    normal: Vec3,
    distance: f32,
}

impl Point {
    fn reaches_wall(&self, velocity: Velocity, center: Vec3, slop: f32) -> bool {
        let speed = velocity.linear_velocity_at_point(self.at, center);
        let approach = -speed.dot(self.normal);
        approach > 0. && self.distance <= approach * crate::STEP as f32 + slop
    }
}

impl Impact {
    #[allow(clippy::too_many_arguments)]
    pub fn check(
        &mut self,
        sim: &RapierContextSimulation,
        entity: Entity,
        body: &Collider,
        wall: &Collider,
        velocity: Velocity,
        mass: &ReadWorldMassProperties,
        friction: f32,
        refreshed: bool,
    ) {
        let solver = &sim.integration_parameters;
        let slop = solver.allowed_linear_error();
        if velocity.linear.xz().length() * crate::STEP as f32 <= slop {
            return;
        }
        let mut manifolds = Vec::new();
        let _ = sim.query_dispatcher().contact_manifolds(
            &body.position().inv_mul(wall.position()),
            body.shape(),
            wall.shape(),
            spawn::CONTACT_RANGE,
            &mut manifolds,
            &mut None,
        );
        let mut near = Vec::new();
        let mut extra = Vec::new();
        let prediction = solver.prediction_distance();
        for manifold in manifolds {
            let pose = manifold
                .subshape_pos1()
                .map_or(*body.position(), |p| *body.position() * p);
            let normal = -(pose.rotation * manifold.local_n1);
            if !normal.is_normalized() || normal.y < -0.4 || normal.y >= LEVEL {
                continue;
            }
            for contact in &manifold.points {
                let point = Point {
                    at: pose * contact.local_p1,
                    normal,
                    distance: contact.dist,
                };
                if contact.dist > spawn::CONTACT_RANGE
                    || !point.reaches_wall(velocity, mass.center_of_mass, slop)
                {
                    continue;
                }
                if normal.y > 0.4 {
                    if contact.dist < prediction {
                        self.on_ramp.insert(entity);
                    }
                } else if contact.dist < prediction {
                    near.push(point);
                } else if refreshed {
                    extra.push(point);
                }
            }
        }
        if near.is_empty() {
            return;
        }
        self.blocked.insert(entity);
        if extra.is_empty() {
            return;
        }
        // The leading edge can spin a recessed point away from the wall
        // even while the center of mass keeps approaching.
        let after = |j: ExternalImpulse| Velocity {
            linear: velocity.linear + mass.effective_inv_mass * j.impulse,
            angular: velocity.angular + mass.effective_world_inv_inertia * j.torque_impulse,
        };
        let hit = |points: &[Point], v| resolve(points, v, mass, friction, solver);
        let first = after(hit(&near, velocity));
        extra.retain(|p| p.reaches_wall(first, mass.center_of_mass, slop));
        if extra.is_empty() {
            return;
        }
        // Rapier solves the leading edge after this impulse, so each hit
        // changes the other. Start with what stops the recessed points now.
        // A leading edge that swings them in faster leaves that extra speed
        // for their own contact on the next step.
        let mut trailing = hit(&extra, velocity);
        for _ in 0..solver.num_solver_iterations + spawn::EXTRA_SOLVER_ITERATIONS {
            let leading = hit(&near, after(trailing));
            let next = hit(&extra, after(leading));
            if next.impulse.length_squared() >= trailing.impulse.length_squared() {
                break;
            }
            trailing = next;
        }
        *self.impulses.entry(entity).or_default() += trailing;
    }
}

// 559720 resolves the approach points on each body before solving hinges.
// Leave the points inside Rapier's prediction distance to its contact solver.
fn resolve(
    points: &[Point],
    mut velocity: Velocity,
    mass: &ReadWorldMassProperties,
    friction: f32,
    solver: &IntegrationParameters,
) -> ExternalImpulse {
    let mut sum = ExternalImpulse::default();
    let inv = mass.effective_world_inv_inertia;
    let linear = mass.effective_inv_mass.x;
    for _ in 0..solver.num_solver_iterations + spawn::EXTRA_SOLVER_ITERATIONS {
        let mut changed = false;
        for &Point { at, normal, .. } in points {
            let r = at - mass.center_of_mass;
            let v = velocity.linear_velocity_at_point(at, mass.center_of_mass);
            let vn = v.dot(normal);
            if vn >= -0.001 {
                continue;
            }
            // 540820 interpolates between stopping normal motion and stopping
            // the whole point, up to the two materials' friction cone.
            let response = |j: Vec3| linear * j + (inv * r.cross(j)).cross(r);
            let base = normal * (-vn / normal.dot(response(normal)));
            let k = Mat3::from_cols(response(Vec3::X), response(Vec3::Y), response(Vec3::Z));
            let stop = k.inverse() * -v;
            let slide = stop - base;
            let cost = stop.reject_from_normalized(normal).length() - friction * slide.dot(normal);
            let limit = friction * base.length();
            let impulse = base + slide * if cost > limit { limit / cost } else { 1. };
            let torque = r.cross(impulse);
            velocity.linear += linear * impulse;
            velocity.angular += inv * torque;
            sum.impulse += impulse;
            sum.torque_impulse += torque;
            changed = true;
        }
        if !changed {
            break;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trailing_impulse(height: f32, gap: f32) -> f32 {
        use bevy_rapier3d::rapier::{
            geometry::{ColliderBuilder, SharedShape},
            math::Pose,
        };

        let wall = ColliderBuilder::cuboid(1., 1., 0.5)
            .translation(Vec3::NEG_Z)
            .build();
        let tooth = |y, distance| {
            let center = Vec3::new(0., y, -0.45 + distance);
            (Pose::from_translation(center), SharedShape::ball(0.05))
        };
        let body =
            ColliderBuilder::compound(vec![tooth(height, 0.005), tooth(-height, gap)]).build();
        let mass = ReadWorldMassProperties {
            center_of_mass: Vec3::ZERO,
            effective_inv_mass: Vec3::splat(0.01),
            effective_world_inv_inertia: Mat3::from_diagonal(Vec3::splat(0.25)),
        };
        let mut impact = Impact::default();
        impact.check(
            &RapierContextSimulation::default(),
            Entity::PLACEHOLDER,
            &body,
            &wall,
            Velocity::linear(Vec3::NEG_Z * 15.),
            &mass,
            0.,
            true,
        );
        assert!(impact.blocked.contains(&Entity::PLACEHOLDER));
        impact.impulses.values().map(|j| j.impulse.z).sum()
    }

    // Each tooth has effective mass 1 / (0.01 + 0.1² * 0.25) = 80 kg.
    // Stopping the leading tooth leaves 3 m/s at the center and 30 rad/s
    // of pitch, so the trailing tooth closes at 6 m/s (50 mm per tick).
    #[test]
    fn a_trailing_tooth_must_reach_the_wall_this_step() {
        assert_eq!(trailing_impulse(0.1, 0.095), 0.);
    }

    #[test]
    fn a_trailing_tooth_hits_at_its_remaining_speed() {
        let mass = ReadWorldMassProperties {
            center_of_mass: Vec3::ZERO,
            effective_inv_mass: Vec3::splat(0.01),
            effective_world_inv_inertia: Mat3::from_diagonal(Vec3::splat(0.25)),
        };
        let after_leading_hit = Velocity {
            linear: Vec3::NEG_Z * 3.,
            angular: Vec3::X * 30.,
        };
        let tooth = Point {
            at: Vec3::NEG_Y * 0.1,
            normal: Vec3::Z,
            distance: 0.035,
        };
        let impulse = resolve(
            &[tooth],
            after_leading_hit,
            &mass,
            0.,
            &IntegrationParameters::default(),
        )
        .impulse
        .z;
        assert!((impulse - 80. * 6.).abs() < 0.01, "{impulse} N·s");
    }

    // Two teeth on the wall share the 100 kg * 15 m/s that stops the body.
    // 80 kg * 6 m/s would leave the trailing tooth closing at 2.16 m/s,
    // because the leading tooth then takes 912 N·s instead of 1200.
    #[test]
    fn both_teeth_stop_when_they_hit_in_one_step() {
        let impulse = trailing_impulse(0.1, 0.035);
        assert!((impulse - 750.).abs() < 0.01, "{impulse} N·s");
    }

    // At ±0.3 m the leading hit swings the trailing tooth in at 20.8 m/s.
    // Before that hit, 15 / (0.01 + 0.3² * 0.25) N·s already stops it.
    #[test]
    fn a_tooth_swung_into_the_wall_keeps_its_extra_speed() {
        let impulse = trailing_impulse(0.3, 0.035);
        assert!((impulse - 15. / 0.0325).abs() < 0.01, "{impulse} N·s");
    }

    #[test]
    fn a_ramp_stops_the_hull_but_is_not_a_wall() {
        use bevy_rapier3d::rapier::geometry::ColliderBuilder;

        for (degrees, on_ramp, blocked) in [
            (0_f32, false, false),
            (17., true, false),
            (90., false, true),
        ] {
            let angle = degrees.to_radians();
            let normal = Quat::from_rotation_x(angle) * Vec3::Y;
            let surface = ColliderBuilder::cuboid(1., 0.5, 1.)
                .rotation(Vec3::X * angle)
                .translation(normal * -0.5)
                .build();
            let center = normal * 0.055;
            let body = ColliderBuilder::ball(0.05).translation(center).build();
            let mass = ReadWorldMassProperties {
                center_of_mass: center,
                effective_inv_mass: Vec3::splat(0.01),
                effective_world_inv_inertia: Mat3::from_diagonal(Vec3::splat(0.25)),
            };
            let mut impact = Impact::default();
            let entity = Entity::PLACEHOLDER;
            impact.check(
                &RapierContextSimulation::default(),
                entity,
                &body,
                &surface,
                Velocity::linear(Vec3::NEG_Z * 15. - Vec3::Y),
                &mass,
                0.,
                true,
            );
            assert_eq!(impact.on_ramp.contains(&entity), on_ramp, "{degrees}°");
            assert_eq!(impact.blocked.contains(&entity), blocked, "{degrees}°");
            assert!(impact.impulses.is_empty());
        }
    }

    #[test]
    fn a_low_wall_contact_stops_the_point_not_the_whole_chassis() {
        let mass = ReadWorldMassProperties {
            center_of_mass: Vec3::Y,
            effective_inv_mass: Vec3::splat(0.005),
            effective_world_inv_inertia: Mat3::from_diagonal(Vec3::splat(0.02)),
        };
        let velocity = Velocity::linear(Vec3::NEG_Z * 20.);
        let point = Point {
            at: Vec3::NEG_Z,
            normal: Vec3::Z,
            distance: 0.,
        };
        let impulse = resolve(
            &[point],
            velocity,
            &mass,
            0.,
            &IntegrationParameters::default(),
        );
        let after = Velocity {
            linear: velocity.linear + mass.effective_inv_mass * impulse.impulse,
            angular: mass.effective_world_inv_inertia * impulse.torque_impulse,
        };
        let contact = after.linear_velocity_at_point(Vec3::NEG_Z, mass.center_of_mass);
        assert!(contact.z.abs() < 0.001);
        assert!(after.linear.z < 0. && after.angular.x < 0.);
        assert_eq!(impulse.impulse.y, 0.);
    }
}
