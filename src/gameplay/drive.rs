//! Fixed-step actuation, electricity and pneumatic budgets. No edits to the workshop robot.
use super::*;
use arena_core::device::DeviceKind;
#[derive(Component)]
pub(crate) struct Motor(pub usize);
pub(crate) fn motors(
    mut host: ResMut<crate::garage::Garage>,
    mut battle: Option<ResMut<crate::battle::Session>>,
    mut joints: Query<(Entity, &Motor, &mut ImpulseJoint)>,
    poses: Query<&Transform, With<RobotBody>>,
) {
    let client = battle.as_ref().is_some_and(|s| s.network && !s.authority);
    for garage in instances_mut(&mut host, battle.as_deref_mut())
        .filter(|r| r.active && !(client && r.id > 0))
    {
        motors_for(garage, &mut joints, &poses);
    }
}
pub(crate) fn motors_for(
    garage: &mut RobotInstance,
    joints: &mut Query<(Entity, &Motor, &mut ImpulseJoint)>,
    poses: &Query<&Transform, With<RobotBody>>,
) {
    let requested: Vec<_> = (0..garage.commands.len())
        .map(|i| garage.command(i))
        .collect();
    let controllable = garage.running && garage.controllable();
    let RobotInstance {
        tuning,
        bodies,
        rig,
        states,
        wheel_thrust,
        devices,
        commands,
        damage,
        document,
        ..
    } = garage;
    wheel_thrust.clear();
    let Some(rig) = rig else {
        return;
    };
    wheel_thrust.resize(rig.joints.len(), 0.);
    let dt = crate::STEP as f32;
    // Rapier clamps each body to π/4 of rotation per step. A motor aimed above
    // that never settles and pushes its full torque into the chassis.
    let max_spin = 0.9 * std::f32::consts::FRAC_PI_4 / dt;
    let supplies = damage
        .supplies
        .iter()
        .filter(|s| damage.health.operational(s.component))
        .map(|s| (s, damage.health.parts[s.component].effectiveness()));
    rig.electrical.connect(
        supplies
            .clone()
            .map(|(s, output)| (s.electricity, s.electric_rate, output)),
    );
    rig.pneumatic
        .connect(supplies.map(|(s, output)| (s.air, s.air_rate, output)));
    let mut measured = vec![None; rig.joints.len()];
    let mut axes = rig.joints.iter().map(|j| j.axis).collect::<Vec<_>>();
    for (_, Motor(i), joint) in joints.iter().filter(|(e, _, _)| bodies.contains(e)) {
        let spec = &rig.joints[*i];
        if let Ok([parent, child]) = poses.get_many([bodies[spec.parent], bodies[spec.child]]) {
            axes[*i] = parent.rotation * joint.data.as_ref().local_basis1() * Vec3::X;
            measured[*i] = Some(joint_position(
                parent,
                child,
                joint.data.as_ref(),
                matches!(spec.kind, ActuatorKind::Piston | ActuatorKind::BurstPiston),
            ));
        }
    }
    let has_control = controllable;
    let targets = rig
        .joints
        .iter()
        .enumerate()
        .map(|(i, j)| {
            if !has_control || !damage.health.operational(j.component) {
                return (None, 0., 0.);
            }
            let output = damage.health.parts[j.component].effectiveness();
            let (position, velocity, activity) = states[i].step(
                &j.slowed(output),
                requested.get(j.component).copied().unwrap_or_default(),
                dt,
                measured[i],
            );
            // A burst piston's activity is its share of full speed. Counted against
            // the slowed speed, a worn piston would use more air for each stroke.
            let share = if j.kind == ActuatorKind::BurstPiston {
                output
            } else {
                1.
            };
            (position, velocity, activity * share)
        })
        .collect::<Vec<_>>();
    let mut electric: f32 = rig
        .joints
        .iter()
        .zip(&targets)
        .map(|(j, t)| j.electricity * t.2)
        .sum();
    let mut air: f32 = rig
        .joints
        .iter()
        .zip(&targets)
        .map(|(j, t)| j.air * t.2)
        .sum();
    // Powered parts without joints compete for the same battery and air tank.
    let works = |component| has_control && damage.health.operational(component);
    for (spec, device) in rig.devices.iter().zip(devices.iter_mut()) {
        if works(spec.component) {
            let command = requested.get(spec.component).copied().unwrap_or_default();
            // A worn cannon refills slower, but uses no more air for a shot.
            let share = match spec.kind {
                DeviceKind::Cannon => damage.health.parts[spec.component].effectiveness(),
                _ => 1.,
            };
            let demand = device.state.step(spec, command, dt) * share;
            electric += spec.electricity * demand;
            air += spec.air * demand;
        } else {
            device.state.idle();
        }
    }
    // Demand above the rated output never slows a robot with intact supplies. Worn
    // ones deliver less than rated, and then the motors share what is left.
    let e = if electric > 0. && rig.electrical.max_rate <= 0. {
        0.
    } else if electric > 0.0 {
        rig.electrical
            .consume(electric.min(rig.electrical.rated()), dt)
    } else {
        f32::from(rig.electrical.remaining > 0.0 && rig.electrical.max_rate > 0.0)
    };
    let a = if air > 0. && rig.pneumatic.max_rate <= 0. {
        0.
    } else if air > 0.0 {
        rig.pneumatic.consume(air.min(rig.pneumatic.rated()), dt)
    } else {
        f32::from(rig.pneumatic.remaining > 0.0 && rig.pneumatic.max_rate > 0.0)
    };
    for (spec, device) in rig.devices.iter().zip(devices.iter_mut()) {
        if works(spec.component) {
            let supply =
                if spec.electricity > 0. { e } else { 1. } * if spec.air > 0. { a } else { 1. };
            let output = damage.health.parts[spec.component].effectiveness();
            device.state.supply(spec, supply * output, dt);
        }
    }
    for command in commands.iter_mut() {
        command.fire = false;
    }
    let wheel_radii: Vec<_> = rig
        .joints
        .iter()
        .map(|j| {
            if j.kind == ActuatorKind::Spin && damage.health.operational(j.component) {
                damage.bodies[j.child]
                    .wheels
                    .iter()
                    .filter(|(i, _)| damage.health.operational(*i))
                    .map(|(_, r)| *r)
                    .reduce(f32::max)
            } else {
                None
            }
        })
        .collect();
    // A drive motor without a control is an idler. It takes no share of the budget.
    let wheel_drives = rig
        .joints
        .iter()
        .zip(&wheel_radii)
        .filter(|(j, radius)| {
            radius.is_some() && document.as_ref().is_none_or(|d| d.wired(j.component))
        })
        .count()
        .max(1) as f32;
    // Opposed wheel commands used for tank steering cancel the pitch
    // reaction. Preserve their differential torque instead of weakening turns.
    let mut reaction = Vec3::ZERO;
    let mut demand = 0_f32;
    for (i, j) in rig
        .joints
        .iter()
        .enumerate()
        .filter(|(i, _)| wheel_radii[*i].is_some())
    {
        let drive = targets[i].1 / j.speed.abs().max(0.001);
        reaction += axes[i] * drive;
        demand += drive.abs();
    }
    let coherence = if demand > 0. {
        reaction.length() / demand
    } else {
        0.
    };
    let connected_mass: f32 = damage
        .bodies
        .iter()
        .flat_map(|b| &b.masses)
        .map(|(_, m)| m)
        .sum();
    for (_, Motor(i), mut joint) in joints.iter_mut().filter(|(e, _, _)| bodies.contains(e)) {
        let spec = &rig.joints[*i];
        let (position, velocity, activity) = targets[*i];
        let linear = matches!(spec.kind, ActuatorKind::Piston | ActuatorKind::BurstPiston);
        let axis = if linear {
            JointAxis::LinX
        } else {
            JointAxis::AngX
        };
        let health = damage.health.parts.get(spec.component);
        let enabled = damage.health.operational(0) && health.is_some_and(|p| p.alive());
        let supply = if !has_control || !enabled {
            0.0
        } else {
            (if spec.electricity > 0.0 { e } else { 1.0 }) * (if spec.air > 0.0 { a } else { 1.0 })
        };
        let effectiveness = health.map_or(0., |p| p.effectiveness());
        if wheel_radii[*i].is_some() {
            let drive = requested.get(spec.component).map_or(0., |c| c.drive);
            wheel_thrust[*i] = motor_push(spec.force, drive, supply, effectiveness);
        }
        let data = joint.data.as_mut();
        if spec.kind == ActuatorKind::Servo {
            if activity == 0. && supply > 0. {
                // 480e20 locks at the measured angle once, not the target the arm
                // was still chasing. Resume from there on the next command.
                if data.limits(axis).is_none_or(|l| l.min != l.max)
                    && let Some(angle) = measured[*i]
                {
                    data.set_limits(axis, [angle, angle]);
                    states[*i].position = angle;
                }
                data.set_motor_max_force(axis, 0.);
                continue;
            }
            if let Some(limits) = spec.limits {
                data.set_limits(axis, limits);
            } else {
                data.raw.limit_axes.remove(axis.into());
            }
        }
        if spec.kind == ActuatorKind::Spin {
            data.set_motor_model(
                axis,
                if wheel_radii[*i].is_some() {
                    MotorModel::ForceBased
                } else {
                    MotorModel::AccelerationBased
                },
            );
        }
        let burst = matches!(spec.kind, ActuatorKind::Burst | ActuatorKind::BurstPiston);
        if burst {
            let target = position.unwrap_or(spec.start);
            let error = target - measured[*i].unwrap_or(spec.start);
            let striking = states[*i].burst_time > 0. && !states[*i].returning;
            let speed = velocity.abs()
                * if striking {
                    tuning.strike_speed_scale
                } else {
                    1.
                };
            data.set_motor_velocity(
                axis,
                (error * if striking { 60. } else { 20. }).clamp(-speed, speed),
                tuning.motor_damping * if striking { 1.5 } else { 1. },
            );
            if let Some(limits) = spec.limits {
                // A blade below the tires must be able to give against the
                // capped return motor instead of lifting both wheels clear.
                let lock = states[*i].burst_time <= 0.
                    && !damage.bodies[spec.child].ground_arm
                    && error.abs() < 0.05;
                data.set_limits(
                    axis,
                    if lock {
                        [spec.start, spec.start]
                    } else {
                        limits
                    },
                );
            }
        } else if let Some(position) = position {
            data.set_motor_position(axis, position, tuning.servo_stiffness, tuning.servo_damping);
        } else if wheel_radii[*i].is_some() {
            // Wheel control uses a torque response, independent of the tyre's
            // inertia. A mass-normalized gain makes small wheels stall in turns.
            data.set_motor_velocity(axis, velocity, tuning.wheel_motor_damping);
        } else {
            // Above Rapier's rotation limit the motor never settles. Even just
            // below it, steering a heavy disc can lift the chassis. Use the
            // fastest stock spinner (Z-Tek) as the weapon speed ceiling.
            const MAX_WEAPON_SPEED: f32 = 36.0;
            let speed = if spec.kind == ActuatorKind::Spin {
                velocity.clamp(-MAX_WEAPON_SPEED, MAX_WEAPON_SPEED)
            } else {
                velocity.clamp(-max_spin, max_spin)
            };
            data.set_motor_velocity(axis, speed, tuning.motor_damping);
        }
        let native_torque = if burst && !states[*i].returning && activity > 0. {
            spec.burst_force * tuning.strike_force_scale
        } else {
            spec.force
        };
        let torque = (native_torque * tuning.motor_force_scale).min(wheel_radii[*i].map_or(
            f32::INFINITY,
            |radius| {
                connected_mass * tuning.wheel_drive_acceleration * radius
                    / (wheel_drives * coherence.max(0.001))
            },
        ));
        data.set_motor_max_force(
            axis,
            if spec.kind == ActuatorKind::Passive {
                0.
            } else {
                torque * supply * effectiveness * if position.is_some() { 1. } else { activity }
            },
        );
    }
}

// The motor keeps whole percentages (4f57b0, 4f5800). It truncates the force
// before the wheel doubles it (4f5780, 485580).
fn motor_push(force: f32, drive: f32, supply: f32, effectiveness: f32) -> f32 {
    let percent = ((drive * 100.).round() * supply).trunc();
    let percent = (percent * effectiveness).trunc();
    2. * (force * percent * 0.7).trunc()
}

/// The original stops each body before solving hinges (52ac1d, 523c51).
/// A tool can hit before its anchors separate. CCD can also shorten just
/// one body's travel, leaving a gap without changing either velocity.
pub(super) fn recover_joint(
    joint: &mut GenericJoint,
    parent: &Transform,
    child: &Transform,
    velocity: Vec3,
    solver: &bevy_rapier3d::rapier::dynamics::IntegrationParameters,
    impact: JointImpact,
    recovering: bool,
) -> bool {
    let basis = parent.rotation * joint.local_basis1();
    let mut offset = basis.inverse()
        * (parent.transform_point(joint.local_anchor1())
            - child.transform_point(joint.local_anchor2()));
    // A piston stroke or suspension travel is not a hinge error.
    for (distance, axis) in offset.as_mut().iter_mut().zip([
        JointAxesMask::LIN_X,
        JointAxesMask::LIN_Y,
        JointAxesMask::LIN_Z,
    ]) {
        if !joint.locked_axes().contains(axis) {
            *distance = 0.;
        }
    }
    let gap = basis * offset;
    let slop = solver.allowed_linear_error();
    let travel = velocity * crate::STEP as f32;
    let direction = travel.normalize_or_zero();
    let lag = gap.dot(direction);
    let compressed = (impact.child && lag > slop) || (impact.parent && lag < -slop);
    let limit = travel.length() + slop;
    // A ramp impulse can turn the hull away from the gap before we see it.
    // Bound the whole gap by one step when its direction no longer matches.
    let clamped = compressed
        && if impact.ramp_impulse {
            gap.length() < limit
        } else {
            lag.abs() < limit && (gap - direction * lag).length() < slop
        };
    let recovering =
        impact.tool_strike || clamped || (recovering && gap.length_squared() > slop * slop);
    let mut softness = spawn::JOINT_SOFTNESS;
    if recovering {
        // Invert Rapier's erp_inv_dt for the original rate of one gap
        // per 60 Hz pass (535a50), rather than once per solver iteration.
        let steps = solver.num_solver_iterations + spawn::EXTRA_SOLVER_ITERATIONS;
        let rate = tyres::PASS_HZ as f32;
        let dt = crate::STEP as f32 / steps as f32;
        softness.natural_frequency = rate / (1. - rate * dt) / std::f32::consts::PI;
    }
    joint.set_softness(softness);
    recovering
}

#[derive(Clone, Copy, Default)]
pub(super) struct JointImpact {
    pub child: bool,
    pub parent: bool,
    pub ramp_impulse: bool,
    pub tool_strike: bool,
}

/// Feedback uses the same local frames as the solver, so a nonidentity rest
/// orientation measures zero. Comparing raw body quaternions loses that offset.
pub(crate) fn joint_position(
    parent: &Transform,
    child: &Transform,
    joint: &GenericJoint,
    linear: bool,
) -> f32 {
    let frame = parent.rotation * joint.local_basis1();
    if linear {
        return (child.transform_point(joint.local_anchor2())
            - parent.transform_point(joint.local_anchor1()))
        .dot(frame * Vec3::X);
    }
    let relative = (frame.inverse() * child.rotation * joint.local_basis2()).normalize();
    let angle = 2.0 * relative.x.atan2(relative.w);
    (angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wheel_push_matches_stock_motors_in_both_directions() {
        for (force, push) in [(18., 2520.), (14., 1960.), (24., 3360.)] {
            assert_eq!(motor_push(force, 1., 1., 1.), push);
            assert_eq!(motor_push(force, -1., 1., 1.), -push);
        }
        assert_eq!(motor_push(18., 0., 1., 1.), 0.);
        assert_eq!(motor_push(18., 1., 0., 1.), 0.);
    }

    #[test]
    fn wheel_push_truncates_supply_and_damage_separately() {
        let mut motor = arena_core::health::PartHealth::new(100., true);
        motor.current = 99.;
        assert_eq!(motor_push(14., 1., 1., motor.effectiveness()), 1940.);
        motor.current = 80.;
        assert_eq!(motor_push(14., -0.536, 0.81, motor.effectiveness()), -744.);
    }

    #[test]
    fn a_clamped_tool_recovers_without_treating_piston_travel_as_a_gap() {
        let solver = bevy_rapier3d::rapier::dynamics::IntegrationParameters::default();
        let mut joint = GenericJointBuilder::new(JointAxesMask::LOCKED_PRISMATIC_AXES)
            .softness(spawn::JOINT_SOFTNESS)
            .build();
        let parent = Transform::IDENTITY;
        let child = Transform::from_xyz(0.15, 0., -0.08);
        let blocked = JointImpact {
            child: true,
            ..default()
        };
        assert!(!recover_joint(
            &mut joint,
            &parent,
            &child,
            Vec3::X * 20.,
            &solver,
            blocked,
            false
        ));
        let rigid = spawn::JOINT_SOFTNESS.natural_frequency;
        assert_eq!(joint.raw.softness.natural_frequency, rigid);
        assert!(recover_joint(
            &mut joint,
            &parent,
            &child,
            Vec3::Z * 20.,
            &solver,
            blocked,
            false
        ));
        let steps = solver.num_solver_iterations + spawn::EXTRA_SOLVER_ITERATIONS;
        let rate = joint
            .raw
            .softness
            .erp_inv_dt(crate::STEP as f32 / steps as f32);
        assert!((rate - 60.).abs() < 0.0001);
        let aligned = Transform::from_xyz(0.15, 0., 0.);
        assert!(!recover_joint(
            &mut joint,
            &parent,
            &aligned,
            Vec3::ZERO,
            &solver,
            JointImpact::default(),
            true
        ));
        assert_eq!(joint.raw.softness.natural_frequency, rigid);
    }

    #[test]
    fn a_ramp_strike_can_turn_the_hull_but_cannot_open_more_than_one_step_of_travel() {
        let solver = bevy_rapier3d::rapier::dynamics::IntegrationParameters::default();
        let recovers = |offset, ramp_impulse| {
            let mut joint = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES)
                .softness(spawn::JOINT_SOFTNESS)
                .build();
            recover_joint(
                &mut joint,
                &Transform::IDENTITY,
                &Transform::from_translation(offset),
                Vec3::X * 16.,
                &solver,
                JointImpact {
                    parent: true,
                    ramp_impulse,
                    ..default()
                },
                false,
            )
        };
        let gap = Vec3::new(0.095, 0.018, 0.);
        assert!(recovers(gap, true));
        assert!(!recovers(gap, false));
        assert!(!recovers(-gap, true));
        assert!(!recovers(Vec3::new(0.095, 0.12, 0.), true));
    }

    #[test]
    fn a_tool_hit_can_precede_anchor_separation() {
        let solver = bevy_rapier3d::rapier::dynamics::IntegrationParameters::default();
        let mut joint = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES)
            .softness(spawn::JOINT_SOFTNESS)
            .build();
        let hit = JointImpact {
            child: true,
            tool_strike: true,
            ..default()
        };
        assert!(recover_joint(
            &mut joint,
            &Transform::IDENTITY,
            &Transform::IDENTITY,
            Vec3::Z * 24.,
            &solver,
            hit,
            false,
        ));
        assert!(joint.softness().natural_frequency < spawn::JOINT_SOFTNESS.natural_frequency);
    }

    #[test]
    fn feedback_is_relative_to_the_joint_rest_frames() {
        let parent = Transform::from_rotation(Quat::from_rotation_y(0.7));
        let rest = Quat::from_rotation_z(-1.3) * Quat::from_rotation_x(2.1);
        let world = Quat::from_rotation_y(-0.4);
        let joint = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES)
            .local_basis1(parent.rotation.inverse() * world)
            .local_basis2(rest.inverse() * world)
            .build();
        for angle in [0.0, -2.4, 2.4] {
            let child =
                Transform::from_rotation(Quat::from_axis_angle(world * Vec3::X, angle) * rest);
            assert!((joint_position(&parent, &child, &joint, false) - angle).abs() < 0.00001);
        }
    }
}
