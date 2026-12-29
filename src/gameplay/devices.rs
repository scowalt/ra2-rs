//! Flamethrower, Cannon, Hovercraft and Magnet in the physics world. The laws are
//! pure functions in `arena_core::device`; energy is shared with the motors in
//! `drive`, HP and scoring go through the common damage path.
use super::*;
use arena_core::{device::*, health::ContactMaterial};
use std::collections::BTreeMap;

/// A part of the scenery that a magnet attracts.
#[derive(Component)]
pub(crate) struct Magnetic;
/// Far below every arena. A cannonball waits here without gravity.
const PARKED: Vec3 = Vec3::new(0., -1000., 0.);
pub(crate) struct Device {
    pub state: DeviceState,
    /// The cannon's only ball, reused by every shot. Also in `damage.fragments`.
    pub ball: Option<Entity>,
    /// Time since the last shot, while its ball is out.
    flight: Option<f32>,
    ball_velocity: Vec3,
    /// Places where the ball hit something hard; the battle plays the sound.
    pub thuds: Vec<Vec3>,
    /// Shots since the last sound. Parts without a ball count too.
    pub shots: u8,
    burn: f32,
    /// Free distance along the axis, or clearance under a hovercraft.
    pub reach: f32,
    /// Output to show and hear, also on network clients.
    pub shown: f32,
    pub flash: f32,
    pub visuals: Vec<Entity>,
}
impl Device {
    pub fn new(spec: &RigDevice, rig: &Rig) -> Self {
        Self {
            state: DeviceState::new(spec, &rig.pneumatic),
            ball: None,
            flight: None,
            ball_velocity: Vec3::ZERO,
            thuds: vec![],
            shots: 0,
            burn: 0.,
            reach: match spec.kind {
                DeviceKind::Hovercraft => HOVER_HEIGHT,
                _ => FLAME_REACH,
            },
            shown: 0.,
            flash: 0.,
            visuals: vec![],
        }
    }
    pub fn flying(&self) -> bool {
        self.flight.is_some()
    }
}
fn park(ball: Entity) -> Transform {
    // Separate places, so that parked balls never touch each other.
    Transform::from_translation(PARKED + Vec3::X * (ball.index_u32() % 512) as f32 * 2.)
}
pub(crate) fn spawn(
    commands: &mut Commands,
    garage: &mut RobotInstance,
    rig: &Rig,
    catalog: &crate::editor::catalog::Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) {
    garage.devices = rig.devices.iter().map(|d| Device::new(d, rig)).collect();
    for (spec, device) in rig.devices.iter().zip(&mut garage.devices) {
        device.visuals = device_effects::spawn(
            commands,
            spec,
            garage.bodies[spec.body],
            garage.layer,
            catalog,
            meshes,
            materials,
            images,
        );
        // A cannon lost in an earlier event round has no ball either.
        let Some(ball) = spec
            .ball
            .filter(|_| garage.damage.health.operational(spec.component))
        else {
            continue;
        };
        let entity = commands
            .spawn((
                Name::new(format!("Cannonball {}", spec.component)),
                RobotBody,
                RobotOwner(garage.id),
                RigidBody::Dynamic,
                GravityScale(0.),
                Collider::ball(ball.radius),
                ColliderMassProperties::Mass(ball.mass),
                Velocity::zero(),
                ExternalImpulse::default(),
                ReadWorldMassProperties::default(),
                Ccd::enabled(),
                Sleeping::disabled(),
                // Its own robot never stops it.
                CollisionGroups::new(garage.group, Group::ALL & !garage.group),
                RapierContextEntityLink(garage.context),
            ))
            .id();
        commands.entity(entity).insert((
            park(entity),
            Friction::coefficient(0.5),
            Restitution::coefficient(0.1),
            Mesh3d(meshes.add(Sphere::new(ball.radius))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: Color::srgb(0.09, 0.09, 0.1),
                metallic: 0.6,
                perceptual_roughness: 0.45,
                ..default()
            })),
            bevy::camera::visibility::RenderLayers::layer(garage.layer),
        ));
        if garage.layer == crate::battle::LAYER {
            commands
                .entity(entity)
                .insert((bevy::light::NotShadowCaster, bevy::light::NotShadowReceiver));
        }
        device.ball = Some(entity);
        garage.damage.fragments.push(entity);
    }
}
fn working(robot: &RobotInstance, spec: &RigDevice) -> bool {
    robot.running && robot.damage.health.operational(spec.component)
}
/// Shots and ball reuse. Runs before `damage::capture`, so that a point-blank hit
/// already has the ball's speed.
#[allow(clippy::type_complexity)]
pub(crate) fn fire(
    mut host: ResMut<crate::garage::Garage>,
    mut battle: Option<ResMut<crate::battle::Session>>,
    bodies: Query<
        (&Transform, &Velocity, &ReadWorldMassProperties),
        (With<RobotBody>, Without<GravityScale>),
    >,
    mut balls: Query<
        (
            &mut Transform,
            &mut Velocity,
            &mut GravityScale,
            &mut ReadWorldMassProperties,
        ),
        With<RobotBody>,
    >,
    mut impulses: Query<&mut ExternalImpulse>,
    contexts: Query<(
        &RapierContextSimulation,
        &RapierContextColliders,
        &RapierRigidBodySet,
    )>,
    robots: Query<(), With<RobotOwner>>,
) {
    let client = battle.as_ref().is_some_and(|s| s.network && !s.authority);
    let dt = crate::STEP as f32;
    for robot in instances_mut(&mut host, battle.as_deref_mut())
        .filter(|r| r.active && !(client && r.id > 0) && !r.devices.is_empty())
    {
        let running = robot.running;
        let RobotInstance {
            rig: Some(rig),
            devices,
            bodies: owned,
            context,
            ..
        } = robot
        else {
            continue;
        };
        for (spec, device) in rig.devices.iter().zip(devices) {
            if device.state.shot && device.shots < 4 {
                device.shots += 1;
            }
            let Some(ball) = spec.ball else {
                continue;
            };
            if device.state.shot
                && running
                && let Ok((pose, velocity, properties)) = bodies.get(owned[spec.body])
            {
                let muzzle = pose.transform_point(spec.outlet);
                let axis = pose.rotation * spec.axis;
                let carried = velocity.linear_velocity_at_point(muzzle, properties.center_of_mass);
                if let Ok(mut impulse) = impulses.get_mut(owned[spec.body]) {
                    *impulse += ExternalImpulse::at_point(
                        -axis * ball.mass * BALL_SPEED,
                        muzzle,
                        properties.center_of_mass,
                    );
                }
                device.flash = 1.;
                // Absent in the prediction world, which only needs the recoil.
                if let Some((mut at, mut motion, mut gravity, mut properties)) =
                    device.ball.and_then(|e| balls.get_mut(e).ok())
                {
                    // A barrel against a wall has its muzzle behind that wall.
                    let middle = muzzle - axis * spec.depth;
                    let free = contexts
                        .get(*context)
                        .ok()
                        .and_then(|(sim, colliders, rigids)| {
                            let predicate = |e, _: &bevy_rapier3d::rapier::geometry::Collider| {
                                !robots.contains(e)
                            };
                            RapierQueryPipeline::new_scoped(
                                &sim.broad_phase,
                                colliders,
                                rigids,
                                &QueryFilter::default()
                                    .exclude_sensors()
                                    .predicate(&predicate),
                                sim.query_dispatcher(),
                                |world| {
                                    world.cast_ray(middle, axis, spec.depth + ball.radius, true)
                                },
                            )
                        })
                        .map_or(spec.depth, |(_, wall)| (wall - ball.radius).max(0.));
                    let muzzle = middle + axis * free;
                    *at = Transform::from_translation(muzzle);
                    // Physics updates this only after the step. Damage reads it now,
                    // and a kilometre of lever arm would make the ball weightless.
                    properties.center_of_mass = muzzle;
                    *motion = Velocity {
                        linear: carried + axis * BALL_SPEED,
                        angular: Vec3::ZERO,
                    };
                    gravity.0 = 1.;
                    device.flight = Some(0.);
                    device.ball_velocity = motion.linear;
                }
                continue;
            }
            let Some(flight) = &mut device.flight else {
                continue;
            };
            *flight += dt;
            let expired = *flight > BALL_LIFETIME;
            if let Some(entity) = device.ball
                && let Ok((mut at, mut motion, mut gravity, _)) = balls.get_mut(entity)
            {
                // Rolling and gravity change the velocity slowly, an impact at once.
                if motion.linear.distance(device.ball_velocity) > 4. && device.thuds.len() < 4 {
                    device.thuds.push(at.translation);
                }
                device.ball_velocity = motion.linear;
                if expired {
                    *at = park(entity);
                    *motion = Velocity::zero();
                    gravity.0 = 0.;
                    device.flight = None;
                }
            }
        }
    }
}
/// Nearest solid of these robots along a ray: robot index in the iterator, hit
/// component and point.
pub(crate) fn nearest_solid<'a>(
    robots: impl Iterator<Item = &'a RobotInstance>,
    poses: &Query<&Transform>,
    origin: Vec3,
    direction: Vec3,
    distance: f32,
) -> Option<(usize, usize, Vec3)> {
    let mut nearest = None;
    let mut best = distance;
    for (robot, r) in robots.enumerate().filter(|(_, r)| r.running) {
        for (body, parts) in r.damage.bodies.iter().enumerate() {
            let Some(pose) = r.bodies.get(body).and_then(|e| poses.get(*e).ok()) else {
                continue;
            };
            for solid in &parts.solids {
                let position = pose.transform_point(solid.position);
                let rotation = pose.rotation * solid.rotation;
                if let Some(distance) = solid
                    .collider
                    .cast_ray(position, rotation, origin, direction, best, false)
                {
                    best = distance;
                    nearest = Some((robot, solid.component, origin + direction * distance));
                }
            }
        }
    }
    nearest
}
/// The points of a tall pole plate that attract: its ends and its middle.
fn poles(spec: &RigDevice, body: &Transform) -> [Vec3; 3] {
    [-1., 0., 1.].map(|at| body.transform_point(spec.outlet + spec.up * spec.half_face * at))
}
/// Metal of an opponent closest to one of the poles, with that pole. One robot is
/// pulled at one point, however many parts it has.
fn nearest_metal(
    robot: &RobotInstance,
    poses: &Query<&Transform>,
    poles: &[Vec3],
) -> Option<(Entity, Vec3, Vec3)> {
    let mut nearest = None;
    let mut best = MAGNET_REACH;
    for (entity, parts) in robot.bodies.iter().zip(&robot.damage.bodies) {
        let Ok(pose) = poses.get(*entity) else {
            continue;
        };
        for solid in &parts.solids {
            if solid.profile.material == ContactMaterial::Rubber
                || (solid.component == 0 && robot.damage.plastic_hull)
            {
                continue;
            }
            for &pole in poles {
                let hit = solid.collider.project_point_with_max_dist(
                    pose.transform_point(solid.position),
                    pose.rotation * solid.rotation,
                    pole,
                    true,
                    best,
                );
                if let Some(hit) = hit
                    && hit.point.distance(pole) < best
                {
                    best = hit.point.distance(pole);
                    nearest = Some((*entity, hit.point, pole));
                }
            }
        }
    }
    nearest
}
/// Impulses for this step, collected first: one body can get several.
#[derive(Default)]
struct Pushes(BTreeMap<Entity, ExternalImpulse>);
impl Pushes {
    fn force(
        &mut self,
        body: Entity,
        force: Vec3,
        point: Vec3,
        masses: &Query<(&Velocity, &ReadWorldMassProperties)>,
    ) {
        if let Ok((_, properties)) = masses.get(body) {
            *self.0.entry(body).or_default() += ExternalImpulse::at_point(
                force * crate::STEP as f32,
                point,
                properties.center_of_mass,
            );
        }
    }
}
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn forces(
    mut host: ResMut<crate::garage::Garage>,
    mut battle: Option<ResMut<crate::battle::Session>>,
    contexts: Query<(
        &RapierConfiguration,
        &RapierContextSimulation,
        &RapierContextColliders,
        &RapierRigidBodySet,
    )>,
    poses: Query<&Transform>,
    masses: Query<(&Velocity, &ReadWorldMassProperties)>,
    robots: Query<(), With<RobotOwner>>,
    scenery: Query<(Entity, &Transform, &Collider, &RapierContextEntityLink), With<Magnetic>>,
    mut impulses: Query<&mut ExternalImpulse>,
) {
    let client = battle.as_ref().is_some_and(|s| s.network && !s.authority);
    let mut pushes = Pushes::default();
    // (victim, component, HP, point, attacker)
    let mut burns: Vec<(u32, usize, f32, Vec3, Entity, Vec3)> = vec![];
    let mut reaches = vec![];
    for robot in instances(&host, battle.as_deref())
        .filter(|r| r.running && !r.devices.is_empty() && !(client && r.id > 0))
    {
        let (Some(rig), Ok((configuration, sim, colliders, rigids))) =
            (&robot.rig, contexts.get(robot.context))
        else {
            continue;
        };
        if !configuration.physics_pipeline_active {
            continue;
        }
        let gravity = configuration.gravity.length();
        let ray = |origin, direction, distance, own: bool| {
            let predicate = |e, _: &bevy_rapier3d::rapier::geometry::Collider| {
                if own {
                    !robot.bodies.contains(&e)
                } else {
                    !robots.contains(e)
                }
            };
            let filter = QueryFilter::default()
                .exclude_sensors()
                .predicate(&predicate);
            RapierQueryPipeline::new_scoped(
                &sim.broad_phase,
                colliders,
                rigids,
                &filter,
                sim.query_dispatcher(),
                |pipeline| pipeline.cast_ray(origin, direction, distance, true),
            )
        };
        let engines = rig
            .devices
            .iter()
            .zip(&robot.devices)
            .filter(|(spec, d)| spec.kind == DeviceKind::Hovercraft && d.state.output > 0.)
            .count() as f32;
        for (index, (spec, device)) in rig.devices.iter().zip(&robot.devices).enumerate() {
            let output = device.state.output;
            let body = robot.bodies[spec.body];
            let Ok(pose) = poses.get(body) else {
                continue;
            };
            if output <= 0. || !working(robot, spec) {
                continue;
            }
            let outlet = pose.transform_point(spec.outlet);
            let axis = pose.rotation * spec.axis;
            match spec.kind {
                DeviceKind::Flamethrower => {
                    let others = || {
                        instances(&host, battle.as_deref())
                            .filter(|r| r.id != robot.id && r.context == robot.context)
                    };
                    let mut reach = FLAME_REACH;
                    // Rays per victim and part, with one of the points.
                    let mut hits = BTreeMap::<(u32, usize), (u32, Vec3)>::new();
                    let burning = device.burn + crate::STEP as f32 >= FLAME_PERIOD;
                    for (i, direction) in flame_rays(axis).into_iter().enumerate() {
                        if i > 0 && !burning {
                            break;
                        }
                        // Walls stop a flame; other robots stop it by burning.
                        let free = ray(outlet, direction, FLAME_REACH, false)
                            .map_or(FLAME_REACH, |(_, distance)| distance);
                        let hit = nearest_solid(others(), &poses, outlet, direction, free);
                        if i == 0 {
                            reach = hit.map_or(free, |(_, _, p)| p.distance(outlet));
                        }
                        if burning && let Some((victim, component, point)) = hit {
                            let id = others().nth(victim).unwrap().id;
                            hits.entry((id, component)).or_insert((0, point)).0 += 1;
                        }
                    }
                    for ((id, component), (rays, point)) in hits {
                        let hp = FLAME_DAMAGE * output * rays as f32 / FLAME_RAYS as f32;
                        burns.push((id, component, hp, point, robot.bodies[0], axis));
                    }
                    reaches.push((robot.id, index, reach));
                }
                DeviceKind::Magnet => {
                    let poles = poles(spec, pose);
                    let mut pull = |target: Entity, point: Vec3, pole: Vec3| {
                        let force = magnet_pull(axis, point - pole) * output;
                        pushes.force(target, force, point, &masses);
                        // Along the same line, so angular momentum is kept as well.
                        pushes.force(body, -force, pole, &masses);
                    };
                    for other in instances(&host, battle.as_deref()).filter(|r| {
                        r.id != robot.id && r.context == robot.context && !r.bodies.is_empty()
                    }) {
                        if let Some((target, point, pole)) = nearest_metal(other, &poses, &poles) {
                            pull(target, point, pole);
                        }
                    }
                    for (target, at, collider, context) in &scenery {
                        if context.0 != robot.context {
                            continue;
                        }
                        let near = poles
                            .iter()
                            .filter_map(|&pole| {
                                let hit = collider.project_point_with_max_dist(
                                    at.translation,
                                    at.rotation,
                                    pole,
                                    true,
                                    MAGNET_REACH,
                                )?;
                                Some((hit.point, pole))
                            })
                            .min_by(|a, b| a.0.distance(a.1).total_cmp(&b.0.distance(b.1)));
                        if let Some((point, pole)) = near {
                            pull(target, point, pole);
                        }
                    }
                }
                DeviceKind::Hovercraft => {
                    let whole = robot.damage.connected_properties();
                    let root = robot.bodies[0];
                    let (Ok(chassis), Ok((velocity, _))) = (poses.get(root), masses.get(root))
                    else {
                        continue;
                    };
                    let inverse = whole.effective_inv_mass.x;
                    let up = pose.rotation * spec.up;
                    if inverse <= 0. || up.y < 0.3 {
                        continue;
                    }
                    // Start inside the engine: its skirt may touch the ground.
                    const INSIDE: f32 = 0.1;
                    let Some((ground, distance)) = ray(
                        outlet + Vec3::Y * INSIDE,
                        Vec3::NEG_Y,
                        HOVER_REACH + INSIDE,
                        true,
                    ) else {
                        reaches.push((robot.id, index, HOVER_REACH));
                        continue;
                    };
                    let height = distance - INSIDE;
                    reaches.push((robot.id, index, height.max(0.)));
                    let mass = 1. / inverse / engines;
                    let motion = velocity.linear_velocity_at_point(
                        whole.center_of_mass,
                        masses.get(root).unwrap().1.center_of_mass,
                    );
                    let lift =
                        Vec3::Y * hover_lift(mass, spec.power, height, motion.y, gravity) * output;
                    // The cushion spreads under the hull and carries an engine that
                    // is not exactly below the centre of mass.
                    let point = outlet
                        + (whole.center_of_mass - outlet)
                            .with_y(0.)
                            .clamp_length_max(HOVER_CUSHION_RADIUS);
                    pushes.force(body, lift, point, &masses);
                    if robots.contains(ground) {
                        pushes.force(ground, -lift, outlet - Vec3::Y * height, &masses);
                    }
                    let command = robot.command(spec.component);
                    // The Workshop heading turns the whole robot: its nose is always -Z.
                    let forward = (chassis.rotation * Vec3::NEG_Z)
                        .with_y(0.)
                        .normalize_or_zero();
                    let side = Vec3::Y.cross(forward);
                    let [thrust, slip] = hover_thrust(
                        mass,
                        spec.power,
                        command.drive,
                        motion.dot(forward),
                        motion.dot(side),
                    );
                    pushes.force(
                        root,
                        (forward * thrust + side * slip) * output,
                        whole.center_of_mass,
                        &masses,
                    );
                    let inertia = whole
                        .effective_world_inv_inertia
                        .diagonal()
                        .map(|v| if v > 0. { 1. / v / engines } else { 0. });
                    let torque = hover_torque(
                        inertia,
                        spec.power,
                        command.steer,
                        chassis.rotation * Vec3::Y,
                        velocity.angular,
                    );
                    pushes.0.entry(root).or_default().torque_impulse +=
                        torque * output * crate::STEP as f32;
                }
                DeviceKind::Cannon => {}
            }
        }
    }
    for (entity, push) in pushes.0 {
        if let Ok(mut impulse) = impulses.get_mut(entity) {
            *impulse += push;
        }
    }
    for robot in instances_mut(&mut host, battle.as_deref_mut()) {
        for device in &mut robot.devices {
            device.burn = if device.state.output > 0. {
                (device.burn + crate::STEP as f32) % FLAME_PERIOD
            } else {
                0.
            };
        }
        for &(id, component, hp, point, source, direction) in &burns {
            if id == robot.id {
                robot
                    .damage
                    .pending
                    .push((component, hp, point, Some(source)));
                if component == 0
                    && let Some(Ok(pose)) = robot.bodies.first().map(|e| poses.get(*e))
                {
                    robot.damage.scorch(pose, point, direction);
                }
            }
        }
        for &(id, index, reach) in &reaches {
            if id == robot.id {
                robot.devices[index].reach = reach;
            }
        }
    }
}
