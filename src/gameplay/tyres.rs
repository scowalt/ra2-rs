//! The motor turns the physical wheel in air. On the ground, a separate
//! pass pushes the chassis and the wheel rolls with the surface.
mod drag;
mod impact;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

/// A short loss of support must not switch a rolling wheel back to motor RPM.
#[derive(Clone, Copy, Default)]
struct RollingGrace {
    contact: Option<(Vec3, f32)>,
    unloaded: bool,
}

impl RollingGrace {
    const SECONDS: f32 = 0.2;

    fn update(&mut self, normal: Option<Vec3>) -> Option<Vec3> {
        self.contact = match (normal, self.contact) {
            (Some(n), _) => Some((n, 0.)),
            (None, Some((n, age))) if age + crate::STEP as f32 <= Self::SECONDS => {
                Some((n, age + crate::STEP as f32))
            }
            _ => None,
        };
        self.contact.map(|(n, _)| n)
    }
}

// 540846 combines the two bodies' material coefficients, not drive grip.
pub(super) fn material(coefficient: f32) -> Friction {
    Friction {
        coefficient,
        combine_rule: CoefficientCombineRule::GeometricMean,
    }
}

#[derive(Clone)]
pub(crate) struct Tread {
    pub component: usize,
    /// Drive point fixed in the chassis, independent of the rotating sensor.
    pub mount: Vec3,
    pub axle: Vec3,
    pub center: Vec3,
    pub ground_reach: f32,
    pub sensor: Option<Collider>,
    pub steered: bool,
    pub listens: bool,
    pub friction: f32,
    pub grip: f32,
    pub resistance: f32,
}
impl Tread {
    pub fn material(&self) -> Friction {
        // Keep Rapier's average for the smooth rolling cylinder. On a
        // knuckle isotropic friction would also fight the steering hinge.
        if self.grip > 0. && !self.steered {
            Friction::coefficient(self.friction)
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

pub(super) const PASS_HZ: u8 = 60;
const STEPS: u8 = (1. / (crate::STEP * PASS_HZ as f64)) as u8;

/// The two registrations (414d66, 507ed6) have independent one-second
/// timers. The last admitted row wins, even when it carries no impulse.
#[derive(Clone, Default)]
struct Listener {
    cooldown: [u8; 2],
    pending: Option<Vec3>,
    normal: Option<Vec3>,
}

impl Listener {
    fn contact(&mut self, normal: Vec3) {
        if let Some(slot) = self.cooldown.iter_mut().find(|t| **t == 0) {
            *slot = PASS_HZ;
            self.pending = Some(normal);
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Drive {
    phase: u8,
    listeners: BTreeMap<usize, Listener>,
    rolling: BTreeMap<usize, RollingGrace>,
    recovering: BTreeSet<usize>,
    previous: Option<Vec3>,
    wall_lift: bool,
    ramp_lift: bool,
    stored: ExternalForce,
    active: ExternalForce,
}

impl Drive {
    fn begin_step(&mut self) -> bool {
        let phase = self.phase;
        self.phase = (phase + 1) % (2 * STEPS);
        if !phase.is_multiple_of(STEPS) {
            return false;
        }
        self.active = self.stored;
        for listener in self.listeners.values_mut() {
            for t in &mut listener.cooldown {
                *t = t.saturating_sub(1);
            }
            // 4dc86b copies the wheel normal after both passes of a frame.
            if phase == 0 {
                listener.normal = listener.pending;
            }
        }
        true
    }

    // The original integrates the accumulated moment after moving the bodies
    // (52ac98). Spreading it over solver iterations lets static friction
    // cancel a slow turn before the chassis moves.
    fn turn_impulse(&self) -> Vec3 {
        if self.phase.is_multiple_of(STEPS) {
            self.active.torque / PASS_HZ as f32
        } else {
            Vec3::ZERO
        }
    }

    fn normal(&self, component: usize) -> Vec3 {
        self.listeners
            .get(&component)
            .and_then(|s| s.normal)
            .unwrap_or(Vec3::Y)
    }
}

/// The non-spinning drive frame at a registered wheel, in world coordinates.
#[derive(Clone, Copy)]
struct Wheel {
    arm: Vec3,
    axle: Vec3,
    normal: Vec3,
    thrust: f32,
    resistance: f32,
}

/// 4856f0 changes slip and braking velocities immediately. Thrust, torque
/// and drag stay in the force accumulator until the next pass.
fn action(
    velocity: Velocity,
    properties: &ReadWorldMassProperties,
    up: Vec3,
    wheels: &[Wheel],
    registered: usize,
    gravity: f32,
) -> (ExternalImpulse, ExternalForce) {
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
            let lateral = wheel.axle * (-speed * wheel.resistance * share);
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
    let mut stored = ExternalForce { force, ..default() };
    if moment.abs() > 145. {
        // The moment is measured around chassis up but applied around world Y.
        stored.torque = Vec3::Y * moment;
    } else if grounded {
        let brake = -up * (live.angular.dot(up) * 0.05 * share * wheels.len() as f32);
        impulse.torque_impulse += brake;
        live.angular += inverse * brake;
    }
    // 485df8 tests the entry speed, independently of the neutral brake.
    if grounded && velocity.angular.length_squared() > 100. {
        let excess = live.angular - live.angular.normalize_or_zero() * 10.;
        impulse.torque_impulse -= excess * (0.1 * mass);
    }
    (impulse, stored)
}

fn support_normals<'a>(
    pair: &'a ContactPairView<'_>,
    body: Entity,
) -> impl Iterator<Item = f32> + 'a {
    let first = pair.collider1() == Some(body);
    pair.solver_manifolds().filter_map(move |manifold| {
        let normal = manifold.normal();
        let up = if first { -normal.y } else { normal.y };
        (up >= 0.4 && manifold.points().any(|c| c.impulse() > 0.)).then_some(up)
    })
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn contacts(
    mut commands: Commands,
    mut host: ResMut<crate::garage::Garage>,
    mut battle: Option<ResMut<crate::battle::Session>>,
    mut forces: Query<&mut ExternalForce, With<RobotBody>>,
    contexts: Query<(
        &RapierConfiguration,
        &RapierContextSimulation,
        &RapierContextColliders,
        &RapierRigidBodySet,
    )>,
    tyres: Query<&Tyres>,
    bodies: Query<(
        &Transform,
        Option<&Velocity>,
        Option<&ReadWorldMassProperties>,
    )>,
    mut impulses: Query<&mut ExternalImpulse>,
    mut joints: Query<(&drive::Motor, &mut ImpulseJoint, &mut Friction)>,
    scenery: drag::Scenery,
) {
    for mut force in &mut forces {
        *force = default();
    }
    for garage in instances_mut(&mut host, battle.as_deref_mut()).filter(|r| r.running) {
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
            if let Some(full) = parts.spinner_friction
                && let Ok((_, joint, mut friction)) = joints.get_mut(entity)
                && let Ok((pose, Some(speed), Some(mass))) = bodies.get(entity)
            {
                let powered = joint
                    .data
                    .as_ref()
                    .motor(JointAxis::AngX)
                    .is_some_and(|m| m.max_force > 0.);
                let material = if powered {
                    full
                } else {
                    drag::coasting_friction(
                        entity,
                        full,
                        pose,
                        speed,
                        mass,
                        sim.contact_pairs_with(colliders, rigids, entity),
                        &scenery,
                    )
                };
                friction.set_if_neq(material);
            }
            for tread in &treads.0 {
                if garage.damage.health.operational(tread.component)
                    && parts.solids.iter().any(|s| s.component == tread.component)
                {
                    records.push((entity, tread));
                }
            }
        }
        if records.is_empty() {
            continue;
        }
        records.sort_unstable_by_key(|(_, t)| t.component);
        let drive = &mut garage.drive;
        let scan = drive.begin_step();
        let solver = &sim.integration_parameters;
        // A recycled floor manifold may not include the new wall yet. Never
        // spend the impact's momentum before Rapier can record the hit.
        let refreshed = drive
            .previous
            .replace(chassis.translation)
            .is_some_and(|last| {
                !solver.contact_recycling
                    || last.distance(chassis.translation) > solver.contact_recycle_distance()
            });
        let mut impact = impact::Impact::default();
        let mut hull_supported = false;
        let mut ramp_hit = false;
        // Edge support when the centre ray misses a narrow ramp. Multiple
        // triangles or supporting bodies still give just one push per wheel.
        let mut patches = BTreeMap::new();
        let mut touching = BTreeSet::new();
        for pair in sim.contact_pairs(colliders, rigids) {
            let (Some(a), Some(b)) = (pair.collider1(), pair.collider2()) else {
                continue;
            };
            for (entity, other, body, wall) in [
                (a, b, pair.raw.collider1, pair.raw.collider2),
                (b, a, pair.raw.collider2, pair.raw.collider1),
            ] {
                if let Some(i) = garage.bodies.iter().position(|&e| e == entity)
                    && let Ok((surface, RigidBody::Fixed)) = scenery.get(other)
                    && let Ok((_, Some(speed), Some(mass))) = bodies.get(entity)
                    && mass.effective_inv_mass.x > 0.
                {
                    // A pivot can lift every tyre while the floor still carries the hull.
                    // Keep pitch and roll drag, not drive or braking, on that contact.
                    if entity == root {
                        for up in support_normals(&pair, root) {
                            hull_supported = true;
                            ramp_hit |= up < impact::FLOOR_NORMAL_Y;
                        }
                    }
                    impact.check(
                        sim,
                        entity,
                        &colliders.colliders[body],
                        &colliders.colliders[wall],
                        *speed,
                        mass,
                        (rig.bodies[i].friction * surface.coefficient).sqrt(),
                        refreshed,
                    );
                }
            }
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
                    let Some((_, tread)) = records
                        .iter()
                        .find(|(e, t)| *e == wheel && t.component == solid.component)
                    else {
                        continue;
                    };
                    touching.insert(wheel);
                    if up.y < 0.4 {
                        continue;
                    }
                    if scan && tread.listens {
                        let listener = drive.listeners.entry(tread.component).or_default();
                        for _ in manifold.points().filter(|c| c.dist() < 0.025) {
                            listener.contact(up);
                        }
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
        let mut overlaps = BTreeSet::new();
        drive.wall_lift |= !impact.blocked.is_empty();
        RapierQueryPipeline::new_scoped(
            &sim.broad_phase,
            colliders,
            rigids,
            &filter,
            sim.query_dispatcher(),
            |pipeline| {
                for &(entity, tread) in &records {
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
                if drive.wall_lift && patches.is_empty() {
                    for &(entity, tread) in &records {
                        if let Some(sensor) = &tread.sensor
                            && let Ok((pose, _, _)) = bodies.get(entity)
                            && pipeline
                                .intersect_shape(pose.translation, pose.rotation, sensor)
                                .next()
                                .is_some()
                        {
                            overlaps.insert(tread.component);
                        }
                    }
                }
            },
        );
        // A wheel can leave the floor and meet the wall with its sensor
        // (545b50, 546110). That enables drive, not a new floor reaction.
        let landed = velocity.linear.y <= 0. && !patches.is_empty();
        if impact.blocked.is_empty() && landed {
            drive.wall_lift = false;
        }
        // A ramp can unload the tyres between drive passes without opening a hinge gap.
        drive.ramp_lift = ramp_hit || (drive.ramp_lift && !landed);
        let lifted = drive.wall_lift && patches.is_empty();
        let mut rolling = Vec::new();
        for &(entity, tread) in &records {
            let hit = patches.get(&(entity, tread.component)).copied();
            let grace = drive.rolling.entry(tread.component).or_default();
            // Only carry drive that was available on the last supported pass.
            // Losing the last axle must not restart an already raised one.
            if !drive.wall_lift || (scan && !patches.is_empty()) {
                grace.unloaded = drive.wall_lift && hit.is_none();
            }
            let sensor = overlaps.contains(&tread.component);
            if let Some(normal) = grace.update(hit.map(|(_, n)| n).or(sensor.then_some(Vec3::Y))) {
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
        let thrust = |motor: usize, tread: &Tread| {
            garage.wheel_thrust.get(motor).copied().unwrap_or_default()
                * rig.drive_sign(tread.component)
                * tread.grip
        };
        // Opposed drives keep the original separation window (507f90,
        // 50808e) even if a whole side lifts during the turn.
        let pivoting = rolling.iter().any(|(_, _, hit, _)| hit.is_none()) && {
            let axes = records.iter().filter_map(|&(entity, tread)| {
                let (motor, _, _) = joints.get(entity).ok()?;
                Some(rig.joints[motor.0].axis * thrust(motor.0, tread))
            });
            axes.clone()
                .any(|axis| axes.clone().any(|other| axis.dot(other) < 0.))
        };
        // Rays may still reach the floor after every tyre loses its load.
        // Keep passive braking, but don't accelerate on the way up.
        let airborne = (drive.wall_lift || drive.ramp_lift || !drive.recovering.is_empty())
            && !pivoting
            && !records.iter().any(|&(entity, _)| {
                sim.contact_pairs_with(colliders, rigids, entity)
                    .any(|pair| support_normals(&pair, entity).next().is_some())
            });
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
            let driving = other.is_some() || pivoting || overlaps.contains(&tread.component);
            // After a wall hit, a cached floor normal can still brake a rolling
            // wheel. It cannot supply fresh thrust into the wall from midair.
            if driving || (lifted && !drive.rolling[&tread.component].unloaded) {
                wheels.push(Wheel {
                    arm,
                    axle,
                    normal: drive.normal(tread.component),
                    thrust: if driving && !airborne {
                        thrust(motor.0, tread)
                    } else {
                        0.
                    },
                    resistance: tread.resistance,
                });
            }
            let material = tread.material();
            if *friction != material {
                *friction = material;
            }
            if spec.limits.is_some() {
                // A locked tread still drives the chassis, but the track
                // housing does not spin at the speed of the belt.
                joint.data.as_mut().set_motor_max_force(JointAxis::AngX, 0.);
                continue;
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
            let ground_inv =
                ground.map_or(0., |(_, p)| axle.dot(p.effective_world_inv_inertia * axle));
            let inv = axle.dot(wheel_mass.effective_world_inv_inertia * axle) + ground_inv;
            if inv > 0. {
                let load = gravity * crate::STEP as f32
                    / (connected.effective_inv_mass.x * rolling.len() as f32).max(0.00001);
                let limit = tread.grip * load * radius;
                let error = speed - spin.angular.dot(axle);
                // A rigid differential pair can roll through a turn without
                // scrubbing a second axle. On a wide wheel, correcting to the
                // inboard pivot can increase slip at the actual drive point.
                let mut correction = error / inv;
                if records.len() == 2
                    && rolling.len() == 2
                    && data.locked_axes().contains(JointAxesMask::LIN_Y)
                    && touching.contains(&entity)
                {
                    let patch = chassis.transform_point(tread.mount) - normal * radius;
                    let surface = ground.map_or(Vec3::ZERO, |(v, p)| {
                        v.linear_velocity_at_point(patch, p.center_of_mass)
                    });
                    let slip =
                        spin.linear_velocity_at_point(patch, wheel_mass.center_of_mass) - surface;
                    if error * slip.dot(tangent) < 0. {
                        correction = 0.;
                    }
                }
                let torque = axle * correction.clamp(-limit, limit);
                sums.entry(entity).or_default().torque_impulse += torque;
                // Adding an impulse component to fixed scenery changes body
                // insertion order when prediction rebuilds the same scene.
                if ground_inv > 0.
                    && let Some(other) = other
                {
                    sums.entry(other).or_default().torque_impulse -= torque;
                }
                joint.data.as_mut().set_motor_max_force(JointAxis::AngX, 0.);
            }
        }
        for &entity in &garage.bodies {
            let Ok((motor, mut joint, _)) = joints.get_mut(entity) else {
                continue;
            };
            let was_recovering = drive.recovering.contains(&motor.0);
            let wall = impact.blocked.contains(&entity) || impact.blocked.contains(&joint.parent);
            let stopped = if wall {
                &impact.blocked
            } else {
                &impact.on_ramp
            };
            let child = stopped.contains(&entity);
            let collision = drive::JointImpact {
                child,
                tool_strike: wall
                    && child
                    && refreshed
                    && garage.damage.bodies[rig.joints[motor.0].child]
                        .wheels
                        .is_empty(),
                // A second contact can change the parent's velocity, but it
                // doesn't close the hinge gap left by CCD.
                parent: stopped.contains(&joint.parent),
            };
            if !collision.child
                && !collision.parent
                && !was_recovering
                && joint.data.as_ref().softness() == spawn::JOINT_SOFTNESS
            {
                continue;
            }
            if let Ok((parent, Some(speed), Some(mass))) = bodies.get(joint.parent)
                && let Ok((child, _, _)) = bodies.get(entity)
            {
                // A wall stops the travel along the floor. A ramp also stops the
                // climb and the pitch, which move every hinge in its own direction.
                let travel = if wall {
                    speed.linear.with_y(0.)
                } else {
                    let hinge = parent.transform_point(joint.data.as_ref().local_anchor1());
                    speed.linear_velocity_at_point(hinge, mass.center_of_mass)
                };
                if drive::recover_joint(
                    joint.data.as_mut(),
                    parent,
                    child,
                    travel,
                    solver,
                    collision,
                    was_recovering,
                ) {
                    drive.recovering.insert(motor.0);
                } else {
                    drive.recovering.remove(&motor.0);
                }
            }
        }
        for (entity, impulse) in impact.impulses {
            *sums.entry(entity).or_default() += impulse;
        }
        let mut push = ExternalImpulse::default();
        if scan {
            (push, drive.stored) = action(
                velocity,
                properties,
                chassis.rotation * Vec3::Y,
                &wheels,
                records.len(),
                gravity,
            );
        }
        if let Ok(mut force) = forces.get_mut(root) {
            if wheels.is_empty() {
                drive.active = default();
                drive.stored = default();
                *force = action(velocity, properties, Vec3::Y, &[], records.len(), gravity).1;
            } else {
                force.force = drive.active.force;
                push.torque_impulse += drive.turn_impulse();
            }
        }
        if !wheels.is_empty() && (!patches.is_empty() || pivoting) {
            // A cached wheel normal can lean by a degree before Parry updates it.
            // Cancel that much creeping, never more than the current speed.
            let drift = 1_f32.to_radians().sin() * gravity * crate::STEP as f32;
            push.impulse -= velocity.linear.with_y(0.).clamp_length_max(drift)
                / connected.effective_inv_mass.x.max(0.00001);
        }
        // Releasing the key cuts motor torque, not the climb caused by
        // the wall. Keep pitch and roll drag through either part of the lift
        // without restoring floor friction.
        let wall_reaction = lifted
            && (velocity.linear.y > 0.
                || records.iter().any(|&(entity, _)| {
                    joints.get(entity).is_ok_and(|(_, joint, _)| {
                        joint
                            .data
                            .as_ref()
                            .motor(JointAxis::AngX)
                            .is_some_and(|m| m.max_force > 0.)
                    })
                }));
        if !wheels.is_empty() || wall_reaction || hull_supported {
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

    fn step(
        linear: Vec3,
        angular: Vec3,
        up: Vec3,
        wheels: &[Wheel],
    ) -> (ExternalImpulse, ExternalForce) {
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
        let mut rolling = RollingGrace::default();
        assert_eq!(rolling.update(None), None);
        assert_eq!(rolling.update(Some(Vec3::Y)), Some(Vec3::Y));
        for _ in 0..23 {
            assert_eq!(rolling.update(None), Some(Vec3::Y));
        }
        assert_eq!(rolling.update(None), None);
    }

    #[test]
    fn contacts_publish_after_both_passes_and_rearm_independently() {
        let mut drive = Drive::default();
        let pass = |d: &mut Drive, rows: &[Vec3]| {
            assert!(d.begin_step());
            for &normal in rows {
                d.listeners.entry(1).or_default().contact(normal);
            }
            assert!(!d.begin_step());
            d.normal(1)
        };
        assert_eq!(pass(&mut drive, &[Vec3::Z]), Vec3::Y);
        assert_eq!(pass(&mut drive, &[Vec3::X, Vec3::Y]), Vec3::Y);
        for _ in 2..PASS_HZ {
            assert_eq!(pass(&mut drive, &[Vec3::Y]), Vec3::X);
        }
        assert_eq!(pass(&mut drive, &[Vec3::Y, Vec3::Z]), Vec3::X);
        assert_eq!(pass(&mut drive, &[Vec3::NEG_X]), Vec3::X);
        assert_eq!(pass(&mut drive, &[]), Vec3::NEG_X);
    }

    #[test]
    fn stored_force_waits_one_pass_and_lasts_two_rapier_steps() {
        let mut drive = Drive::default();
        assert!(drive.begin_step());
        drive.stored.force = Vec3::X;
        assert!(!drive.begin_step());
        assert_eq!(drive.active.force, Vec3::ZERO);
        assert!(drive.begin_step());
        drive.stored = default();
        assert_eq!(drive.active.force, Vec3::X);
        assert!(!drive.begin_step());
        assert_eq!(drive.active.force, Vec3::X);
        assert!(drive.begin_step());
        assert_eq!(drive.active.force, Vec3::ZERO);
    }

    #[test]
    fn steering_delivers_one_pass_of_torque_just_before_the_next_drive_read() {
        let mut drive = Drive::default();
        assert!(drive.begin_step());
        drive.stored.torque = Vec3::Y * 2520.;
        assert!(!drive.begin_step());
        assert_eq!(drive.turn_impulse(), Vec3::ZERO);
        for _ in 0..2 {
            assert!(drive.begin_step());
            assert_eq!(drive.turn_impulse(), Vec3::ZERO);
            assert!(!drive.begin_step());
            assert_eq!(drive.turn_impulse(), Vec3::Y * 42.);
        }
        drive.stored = default();
        assert!(drive.begin_step());
        assert!(!drive.begin_step());
        assert_eq!(drive.turn_impulse(), Vec3::ZERO);
    }

    #[test]
    fn drive_applies_the_local_moment_once_about_world_up() {
        let tipped = Wheel {
            normal: Vec3::Z,
            ..wheel(2520.)
        };
        let (kick, stored) = step(Vec3::ZERO, Vec3::ZERO, Vec3::Z, &[tipped]);
        assert_eq!(kick, ExternalImpulse::default());
        assert_eq!(stored.force, 2520. * Vec3::Y);
        assert_eq!(stored.torque, 2520. * Vec3::Y);
    }

    #[test]
    fn neutral_depends_on_net_torque_and_supported_fraction() {
        let yaw = |wheels: &[Wheel]| {
            let (kick, stored) = step(Vec3::ZERO, 2. * Vec3::Y, Vec3::Y, wheels);
            (kick.torque_impulse.y, stored.torque.y)
        };
        assert_eq!(yaw(&[wheel(145.)]), (-10., 0.));
        assert_eq!(yaw(&[wheel(-145.)]), (-10., 0.));
        assert_eq!(yaw(&[wheel(2520.), wheel(-2510.)]), (-20., 0.));
        assert_eq!(yaw(&[wheel(-146.)]), (0., -146.));
    }

    #[test]
    fn excess_spin_brake_sees_live_rotation_but_not_stored_drive_torque() {
        let yaw = |speed: f32, wheels: &[Wheel]| {
            step(Vec3::ZERO, speed * Vec3::Y, Vec3::Y, wheels)
                .0
                .torque_impulse
                .y
        };
        assert_eq!(yaw(12., &[]), 0.);
        assert_eq!(yaw(10., &[wheel(2520.)]), 0.);
        assert_eq!(yaw(12., &[wheel(2520.)]), -40.);
        // Neutral removes 120 N m s, leaving 9.6 rad/s for the second brake.
        assert!((yaw(12., &[wheel(0.); 2]) + 112.).abs() < 1e-4);
    }

    #[test]
    fn lateral_impulses_change_the_next_slip_not_the_saved_centre_speed() {
        let pair = [1., 2.].map(|z| Wheel {
            arm: Vec3::Z * z,
            ..wheel(0.)
        });
        let (push, stored) = step(Vec3::X, Vec3::ZERO, Vec3::Y, &pair);
        // The first impulse reverses slip at the second point. Equal and
        // opposite impulses leave just air drag and a couple, then braking.
        assert_eq!(push.impulse.x, 0.);
        assert_eq!(stored.force.x, -200.);
        assert_eq!(push.torque_impulse.y, 40.);
    }
}
