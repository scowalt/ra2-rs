//! The motor turns the physical wheel in air. On the ground, a separate
//! pass pushes the chassis and the wheel rolls with the surface.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// A short loss of support must not switch a rolling wheel back to motor RPM.
/// 508080 clears the contact flag after 0.2 s. This never grants propulsion.
#[derive(Clone, Copy, Default)]
pub(crate) struct Rolling(Option<(Vec3, f32)>);

impl Rolling {
    fn update(&mut self, normal: Option<Vec3>) -> Option<Vec3> {
        self.0 = match (normal, self.0) {
            (Some(n), _) => Some((n, 0.)),
            (None, Some((n, age))) if age + crate::STEP as f32 <= 0.2 => {
                Some((n, age + crate::STEP as f32))
            }
            _ => None,
        };
        self.0.map(|(n, _)| n)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Tread {
    pub component: usize,
    /// Drive point fixed in the chassis, independent of the rotating sensor.
    pub mount: Vec3,
    pub axle: Vec3,
    pub center: Vec3,
    pub ground_reach: f32,
    pub steered: bool,
    pub rolling: Rolling,
    pub grip: f32,
    pub resistance: f32,
}
impl Tread {
    pub fn material(&self) -> Friction {
        // The original driven wheel material is 0.3. On a steering knuckle
        // Rapier's isotropic friction also fights the steering hinge, so
        // keep the fork's separate lateral and rolling response there.
        if self.grip > 0. && !self.steered {
            Friction::coefficient(0.3)
        } else {
            Friction {
                coefficient: 0.,
                combine_rule: CoefficientCombineRule::Min,
            }
        }
    }
}
#[derive(Component, Default, Clone)]
pub(crate) struct Tyres(pub Vec<Tread>);

/// The non-spinning drive frame at a registered wheel, in world coordinates.
#[derive(Clone, Copy)]
struct Wheel {
    arm: Vec3,
    axle: Vec3,
    normal: Vec3,
    thrust: f32,
    resistance: f32,
}

/// Native 4856f0. The wheel pass runs at 60 Hz. Only impulses scale with the
/// fraction of a pass; stored forces and torques integrate over elapsed time.
fn action(
    velocity: Velocity,
    properties: &ReadWorldMassProperties,
    up: Vec3,
    wheels: &[Wheel],
    registered: usize,
    gravity: f32,
) -> ExternalImpulse {
    const DT: f32 = crate::STEP as f32;
    const PASS: f32 = 60. * DT;
    let mass = properties.effective_inv_mass.x.recip();
    let inverse = properties.effective_world_inv_inertia;
    let share = mass / registered as f32;
    let mut live = velocity;
    let mut impulse = ExternalImpulse::default();
    let mut force = Vec3::ZERO;
    let mut moment = 0.;
    for wheel in wheels {
        // Reflecting the original coordinates reverses the cross product.
        let forward = wheel.axle.cross(wheel.normal).normalize_or_zero();
        let slip = live.linear + live.angular.cross(wheel.arm);
        let push = forward * wheel.thrust;
        force += push - forward * (0.5 * share * slip.dot(forward));
        moment += wheel.arm.cross(push).dot(up);

        // Lateral grip uses the saved centre speed but the direction of
        // slip after the preceding wheels' impulses (485a06..485b9f).
        let side = slip.dot(wheel.axle);
        if side != 0. {
            let speed = velocity.linear.dot(wheel.axle).abs().copysign(side);
            let lateral = wheel.axle * (-speed * wheel.resistance * share * PASS);
            let twist = wheel.arm.cross(lateral);
            impulse.impulse += lateral;
            impulse.torque_impulse += twist;
            live.linear += lateral / mass;
            live.angular += inverse * twist;
        }
    }
    let grounded = !wheels.is_empty();
    force -= velocity.linear * mass * if grounded { 1. } else { 0.1 };
    force.y -= 2. * gravity * velocity.linear.length();
    impulse.impulse += force * DT;
    if moment.abs() > 145. {
        // The moment is measured around chassis up but applied around world Y.
        impulse.torque_impulse += Vec3::Y * (moment * DT);
    } else if grounded {
        let brake = -up * (live.angular.dot(up) * 0.05 * share * wheels.len() as f32 * PASS);
        impulse.torque_impulse += brake;
        live.angular += inverse * brake;
    }
    // 485df8 tests the entry speed, independently of the neutral brake.
    if grounded && velocity.angular.length_squared() > 100. {
        let excess = live.angular - live.angular.normalize_or_zero() * 10.;
        impulse.torque_impulse -= excess * (0.1 * mass * PASS);
    }
    impulse
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn contacts(
    mut commands: Commands,
    host: Res<crate::garage::Garage>,
    battle: Option<Res<crate::battle::Session>>,
    contexts: Query<(
        &RapierConfiguration,
        &RapierContextSimulation,
        &RapierContextColliders,
        &RapierRigidBodySet,
    )>,
    mut tyres: Query<&mut Tyres>,
    bodies: Query<(
        &Transform,
        Option<&Velocity>,
        Option<&ReadWorldMassProperties>,
    )>,
    mut impulses: Query<&mut ExternalImpulse>,
    mut joints: Query<(&drive::Motor, &mut ImpulseJoint, &mut Friction)>,
) {
    for garage in instances(&host, battle.as_deref()).filter(|r| r.running) {
        let Ok((configuration, sim, colliders, rigids)) = contexts.get(garage.context) else {
            continue;
        };
        if !configuration.physics_pipeline_active
            || matches!(configuration.simulation_mode, SimulationMode::CollisionOnly)
        {
            continue;
        }
        let Some((&root, rig)) = garage.bodies.first().zip(garage.rig.as_ref()) else {
            continue;
        };
        let Ok((chassis, Some(&velocity), Some(properties))) = bodies.get(root) else {
            continue;
        };
        if properties.effective_inv_mass.x <= 0. {
            continue;
        }
        let mut records = Vec::new();
        for (&entity, parts) in garage.bodies.iter().zip(&garage.damage.bodies) {
            let Ok(treads) = tyres.get(entity) else {
                continue;
            };
            for (index, &tread) in treads.0.iter().enumerate() {
                if garage.damage.health.operational(tread.component)
                    && parts.solids.iter().any(|s| s.component == tread.component)
                {
                    records.push((entity, index, tread));
                }
            }
        }
        if records.is_empty() {
            continue;
        }
        records.sort_unstable_by_key(|(_, _, t)| t.component);
        // Edge support when the centre ray misses a narrow ramp. Multiple
        // triangles or supporting bodies still give just one push per wheel.
        let mut patches = BTreeMap::new();
        let mut touching = BTreeSet::new();
        for pair in sim.contact_pairs(colliders, rigids) {
            let (Some(a), Some(b)) = (pair.collider1(), pair.collider2()) else {
                continue;
            };
            for manifold in pair.manifolds() {
                if !manifold.points().any(|c| c.dist() < 0.025) {
                    continue;
                }
                for (wheel, other, subshape, up) in [
                    (a, b, manifold.subshape1(), -manifold.normal()),
                    (b, a, manifold.subshape2(), manifold.normal()),
                ] {
                    let Some(body) = garage.bodies.iter().position(|e| *e == wheel) else {
                        continue;
                    };
                    let Some(solid) = garage.damage.bodies[body].solids.get(subshape as usize)
                    else {
                        continue;
                    };
                    if !records
                        .iter()
                        .any(|&(e, _, t)| e == wheel && t.component == solid.component)
                    {
                        continue;
                    }
                    touching.insert(wheel);
                    if up.y < 0.4 {
                        continue;
                    }
                    let patch = patches
                        .entry((wheel, solid.component))
                        .or_insert((other, Vec3::ZERO));
                    if patch.0 == other {
                        patch.1 += up;
                    }
                }
            }
        }
        // Native Wheel has a separate ground sensor (507f90/507ff0). Its
        // contact mesh sets the ray length, not the visible cylinder radius.
        let predicate =
            |e, _: &bevy_rapier3d::rapier::geometry::Collider| !garage.bodies.contains(&e);
        let filter = QueryFilter::default()
            .exclude_sensors()
            .predicate(&predicate);
        RapierQueryPipeline::new_scoped(
            &sim.broad_phase,
            colliders,
            rigids,
            &filter,
            sim.query_dispatcher(),
            |pipeline| {
                for &(entity, _, tread) in &records {
                    let Ok((pose, _, _)) = bodies.get(entity) else {
                        continue;
                    };
                    if (pose.rotation * tread.axle).y.abs() > 0.4 {
                        continue;
                    }
                    if let Some((other, hit)) = pipeline.cast_ray_and_get_normal(
                        pose.transform_point(tread.center),
                        Vec3::NEG_Y,
                        tread.ground_reach,
                        true,
                    ) && hit.normal.y > 0.4
                    {
                        patches.insert((entity, tread.component), (other, hit.normal));
                    }
                }
            },
        );
        // Never retain the other entity: a missed ray cannot exert a
        // reaction on a platform that has moved away.
        let mut rolling = Vec::new();
        for &(entity, index, tread) in &records {
            let hit = patches.get(&(entity, tread.component)).copied();
            let mut tyres = tyres.get_mut(entity).unwrap();
            if let Some(normal) = tyres.0[index].rolling.update(hit.map(|(_, n)| n)) {
                rolling.push((entity, tread, hit.map(|(e, _)| e), normal));
            } else if touching.contains(&entity)
                && let Ok((_, mut joint, _)) = joints.get_mut(entity)
            {
                // A tyre against a wall is not a freely spinning airborne motor.
                joint.data.as_mut().set_motor_max_force(JointAxis::AngX, 0.);
            }
        }
        let connected = garage.damage.connected_properties();
        let gravity = configuration.gravity.length();
        let mut wheels = Vec::new();
        let mut sums = BTreeMap::<Entity, ExternalImpulse>::new();
        for &(entity, tread, other, normal) in &rolling {
            let Ok((motor, mut joint, mut friction)) = joints.get_mut(entity) else {
                continue;
            };
            let spec = &rig.joints[motor.0];
            let Ok((parent, parent_velocity, parent_mass)) = bodies.get(garage.bodies[spec.parent])
            else {
                continue;
            };
            let data = joint.data.as_ref();
            let axle = parent.rotation * data.local_basis1() * Vec3::X;
            let normal = normal.normalize_or_zero();
            let arm = chassis.transform_point(tread.mount) - properties.center_of_mass;
            if other.is_some() {
                wheels.push(Wheel {
                    arm,
                    axle,
                    normal,
                    thrust: garage
                        .wheel_thrust
                        .get(motor.0)
                        .copied()
                        .unwrap_or_default()
                        * rig.drive_sign(tread.component)
                        * tread.grip,
                    resistance: tread.resistance,
                });
            }
            let material = tread.material();
            if *friction != material {
                *friction = material;
            }
            if tread.grip <= 0. {
                continue;
            }
            let Ok((_, Some(spin), Some(wheel_mass))) = bodies.get(entity) else {
                continue;
            };
            let Some(&(_, radius)) = garage.damage.bodies[spec.child]
                .wheels
                .iter()
                .find(|(id, _)| *id == tread.component)
            else {
                continue;
            };
            // Only physical spin follows travel at the pivot. Its torque
            // budget does not limit the chassis force above.
            let point = parent.transform_point(data.local_anchor1());
            let centre_velocity = parent_velocity.zip(parent_mass).map_or_else(
                || velocity.linear_velocity_at_point(point, properties.center_of_mass),
                |(v, p)| v.linear_velocity_at_point(point, p.center_of_mass),
            );
            let ground = other
                .and_then(|e| bodies.get(e).ok())
                .and_then(|(_, v, p)| v.zip(p));
            let ground_velocity = ground.map_or(Vec3::ZERO, |(v, p)| {
                v.linear_velocity_at_point(point - normal * radius, p.center_of_mass)
            });
            let tangent = axle.cross(normal);
            let speed = (centre_velocity - ground_velocity).dot(tangent.normalize_or_zero())
                / (radius * tangent.length().max(0.001));
            let inv = axle.dot(wheel_mass.effective_world_inv_inertia * axle)
                + ground.map_or(0., |(_, p)| axle.dot(p.effective_world_inv_inertia * axle));
            if inv > 0. {
                let load = gravity * crate::STEP as f32
                    / (connected.effective_inv_mass.x * rolling.len() as f32).max(0.00001);
                let limit = tread.grip * load * radius;
                let torque = axle * ((speed - spin.angular.dot(axle)) / inv).clamp(-limit, limit);
                sums.entry(entity).or_default().torque_impulse += torque;
                if let Some((other, _)) = other.zip(ground) {
                    sums.entry(other).or_default().torque_impulse -= torque;
                }
                joint.data.as_mut().set_motor_max_force(JointAxis::AngX, 0.);
            }
        }
        let mut push = action(
            velocity,
            properties,
            chassis.rotation * Vec3::Y,
            &wheels,
            records.len(),
            gravity,
        );
        // Preserve the fork's separate Rapier pitch/roll damping.
        if !wheels.is_empty() {
            // A cached wheel normal can lean by a degree before Parry updates it.
            // Cancel that much creeping, never more than the current speed.
            let drift = 1_f32.to_radians().sin() * gravity * crate::STEP as f32;
            push.impulse -= velocity.linear.with_y(0.).clamp_length_max(drift)
                / connected.effective_inv_mass.x.max(0.00001);
            let damping = crate::STEP as f32 / connected.effective_inv_mass.x.max(0.00001);
            for axis in [Vec3::X, Vec3::Z] {
                let inv = axis.dot(connected.effective_world_inv_inertia * axis);
                push.torque_impulse -=
                    axis * (velocity.angular.dot(axis) * damping / (1. + damping * inv));
            }
        }
        *sums.entry(root).or_default() += push;
        for (entity, impulse) in sums {
            if let Ok(mut existing) = impulses.get_mut(entity) {
                *existing += impulse;
            } else {
                commands.entity(entity).insert(impulse);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wheel(thrust: f32) -> Wheel {
        Wheel {
            arm: Vec3::X,
            axle: Vec3::NEG_X,
            normal: Vec3::Y,
            thrust,
            resistance: 0.5,
        }
    }

    fn step(linear: Vec3, angular: Vec3, up: Vec3, wheels: &[Wheel]) -> ExternalImpulse {
        let properties = ReadWorldMassProperties {
            center_of_mass: Vec3::ZERO,
            effective_inv_mass: Vec3::splat(1. / 200.),
            effective_world_inv_inertia: Mat3::from_diagonal(Vec3::splat(1. / 50.)),
        };
        action(
            Velocity { linear, angular },
            &properties,
            up,
            wheels,
            2,
            12.,
        )
    }

    #[test]
    fn brief_support_loss_keeps_rolling_but_airborne_wheels_spin_freely() {
        let mut rolling = Rolling::default();
        assert_eq!(rolling.update(None), None);
        assert_eq!(rolling.update(Some(Vec3::Y)), Some(Vec3::Y));
        for _ in 0..23 {
            assert_eq!(rolling.update(None), Some(Vec3::Y));
        }
        assert_eq!(rolling.update(None), None);
    }

    #[test]
    fn drive_applies_the_local_moment_once_about_world_up() {
        let tipped = Wheel {
            normal: Vec3::Z,
            ..wheel(2520.)
        };
        let push = step(Vec3::ZERO, Vec3::ZERO, Vec3::Z, &[tipped]);
        assert!(push.impulse.abs_diff_eq(21. * Vec3::Y, 1e-5));
        assert!(push.torque_impulse.abs_diff_eq(21. * Vec3::Y, 1e-5));
    }

    #[test]
    fn neutral_depends_on_net_torque_and_supported_fraction() {
        let yaw = |wheels: &[Wheel]| {
            step(Vec3::ZERO, 2. * Vec3::Y, Vec3::Y, wheels)
                .torque_impulse
                .y
        };
        assert_eq!(yaw(&[wheel(145.)]), -5.);
        assert_eq!(yaw(&[wheel(-145.)]), -5.);
        assert_eq!(yaw(&[wheel(2520.), wheel(-2510.)]), -10.);
        assert!((yaw(&[wheel(-146.)]) + 146. / 120.).abs() < 1e-6);
    }

    #[test]
    fn excess_spin_brake_sees_live_rotation_but_not_stored_drive_torque() {
        let yaw = |speed: f32, wheels: &[Wheel]| {
            step(Vec3::ZERO, speed * Vec3::Y, Vec3::Y, wheels)
                .torque_impulse
                .y
        };
        assert_eq!(yaw(12., &[]), 0.);
        assert!((yaw(10., &[wheel(2520.)]) - 21.).abs() < 1e-5);
        assert!((yaw(12., &[wheel(2520.)]) - 1.).abs() < 1e-5);
        // Neutral removes 60 N m s, leaving 10.8 rad/s for the second brake.
        assert!((yaw(12., &[wheel(0.); 2]) + 68.).abs() < 1e-4);
    }

    #[test]
    fn lateral_impulses_change_the_next_slip_not_the_saved_centre_speed() {
        let pair = [1., 2.].map(|z| Wheel {
            arm: Vec3::Z * z,
            ..wheel(0.)
        });
        let push = step(Vec3::X, Vec3::ZERO, Vec3::Y, &pair);
        // The first impulse reverses slip at the second point. Equal and
        // opposite impulses leave just air drag and a couple, then braking.
        assert!((push.impulse.x + 200. / 120.).abs() < 1e-5);
        assert!((push.torque_impulse.y - 22.5).abs() < 1e-5);
    }
}
