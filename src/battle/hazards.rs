//! Native hazard state machines over common rigid bodies and original particle textures.
use super::arena::{Joint, Zone};
use super::*;
use crate::content::arenas::Hazard;
pub(crate) use crate::content::arenas::HazardKind as Kind;
use crate::gameplay::device_effects::{flame_material, flame_texture, glow};
use arena_core::effects::{Debris, Strike};
#[derive(Component)]
pub(crate) struct HazardVisual;
pub(crate) struct Trap {
    pub kind: Kind,
    pub entity: Entity,
    pub min: Vec3,
    pub max: Vec3,
    pub spec: Hazard,
    pub joints: Vec<Joint>,
    pub zones: Vec<Zone>,
    pub buttons: Vec<Zone>,
    pub clock: f32,
    pub occupied: bool,
    pub active: bool,
    pub sound_position: Vec3,
    pub hit_sound: String,
    damage_clock: f32,
    phase: u8,
    phase_clock: f32,
    cooldown: f32,
    zap_time: f32,
    pub zapping: Vec<u32>,
    pub fx: Vec<Entity>,
    pub index: usize,
    button_occupied: bool,
}
impl Trap {
    pub fn new(
        spec: Hazard,
        joints: Vec<Joint>,
        zones: Vec<Zone>,
        buttons: Vec<Zone>,
        position: Vec3,
        hit_sound: String,
        index: usize,
    ) -> Self {
        let entity = joints.first().map_or(Entity::PLACEHOLDER, |j| j.entity);
        let (min, max) = zones
            .first()
            .map_or((position, position), |z| (z.min, z.max));
        Self {
            kind: spec.kind,
            entity,
            min,
            max,
            spec,
            joints,
            zones,
            buttons,
            clock: 0.,
            occupied: false,
            active: false,
            sound_position: position,
            hit_sound,
            damage_clock: 0.,
            phase: 0,
            phase_clock: 0.,
            cooldown: 0.,
            zap_time: 0.,
            zapping: vec![],
            fx: vec![],
            index,
            button_occupied: false,
        }
    }
    pub fn loop_sound(&self) -> Option<&'static str> {
        match self.kind {
            Kind::Flame if self.active => Some("Sounds/flame_thrower.wav"),
            Kind::Electricity if self.active => Some("Sounds/zap_loop.wav"),
            Kind::Rotator => Some("Sounds/hzd_rotclaw_loop.wav"),
            Kind::PitSlider if self.active => Some("Sounds/hzd_trapfloor_loop.wav"),
            _ => None,
        }
    }
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn effects(
    commands: &mut Commands,
    root: Entity,
    trap: &mut Trap,
    catalog: &crate::editor::catalog::Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<(), String> {
    let flame = trap.kind == Kind::Flame;
    let texture = if flame {
        Some(flame_texture(catalog, images)?)
    } else {
        None
    };
    let mesh = if flame {
        meshes.add(Rectangle::new(1., 1.))
    } else {
        meshes.add(Cylinder::new(0.025, 1.).mesh().resolution(5))
    };
    let material = materials.add(if flame {
        flame_material(texture)
    } else {
        glow(
            Color::srgb(0.15, 0.5, 1.),
            LinearRgba::rgb(0.4, 0.8, 3.),
            None,
        )
    });
    for _ in 0..16 {
        trap.fx.push(
            commands
                .spawn((
                    HazardVisual,
                    ChildOf(root),
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::default(),
                    Visibility::Hidden,
                    RenderLayers::layer(LAYER),
                ))
                .id(),
        );
    }
    Ok(())
}
fn motor(joint: &Joint, query: &mut Query<&mut ImpulseJoint>, speed: f32, force: f32, hold: bool) {
    if let Ok(mut target) = query.get_mut(joint.entity) {
        let axis = if joint.linear {
            JointAxis::LinX
        } else {
            JointAxis::AngX
        };
        let data = target.data.as_mut();
        data.set_motor_model(axis, MotorModel::AccelerationBased);
        if hold {
            data.set_motor_position(axis, 0., 400., 80.);
        } else {
            data.set_motor_velocity(axis, speed, 40.);
        }
        data.set_motor_max_force(axis, force * joint.force_scale);
    }
}
/// Whether any part of the robot reaches into a zone, as the original's `ZoneEvent` reports
/// it for every body. Only `Electricity` ignores all but the chassis.
fn on_zone(
    robot: &RobotInstance,
    zones: &[Zone],
    chassis_only: bool,
    poses: &Query<&Transform>,
) -> bool {
    zones.iter().any(|zone| {
        let probe = zone.probe();
        robot
            .bodies
            .iter()
            .zip(&robot.damage.bodies)
            .take(if chassis_only { 1 } else { usize::MAX })
            .any(|(entity, parts)| {
                poses
                    .get(*entity)
                    .is_ok_and(|body| probe.touches_body(parts, body))
            })
    })
}
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn tick(
    mut commands: Commands,
    mut session: ResMut<Session>,
    poses: Query<&Transform>,
    contexts: Query<(
        &RapierContextSimulation,
        &RapierContextColliders,
        &RapierRigidBodySet,
    )>,
    mut joints: Query<&mut ImpulseJoint>,
    mut impulses: Query<&mut ExternalImpulse>,
    velocities: Query<&Velocity>,
) {
    if !matches!(session.phase, Phase::Playing)
        || session.network && (!session.authority || session.net_paused || session.net_waiting)
    {
        return;
    }
    let dt = crate::STEP as f32;
    let context = session.context;
    let mut sounds = vec![];
    session.trap_strikes.clear();
    let Session {
        robots,
        hazards_runtime,
        arena_state,
        trap_strikes,
        ..
    } = &mut *session;
    for spring in &arena_state.springs {
        if let (Ok(pose), Ok(mut impulse)) =
            (poses.get(spring.entity), impulses.get_mut(spring.entity))
        {
            let rotation = (spring.rest * pose.rotation.inverse()).to_scaled_axis();
            // Convert Havok angular-dashpot strength to this solver's force units.
            let stiffness = spring.strength * spring.mass * 0.1;
            let velocity = velocities
                .get(spring.entity)
                .map_or(Vec3::ZERO, |v| v.angular);
            impulse.torque_impulse += (rotation * stiffness
                - velocity * 2. * stiffness.sqrt() * spring.mass.sqrt() * (spring.damping / 0.08))
                * dt;
        }
    }
    for trap in hazards_runtime {
        let chassis_only = trap.kind == Kind::Electricity;
        let members = robots
            .iter()
            .filter(|r| r.running && on_zone(r, &trap.zones, chassis_only, &poses))
            .map(|r| r.id)
            .collect::<std::collections::BTreeSet<_>>();
        let occupied = !members.is_empty();
        let entering = occupied && !trap.occupied;
        let button = robots
            .iter()
            .any(|r| r.running && on_zone(r, &trap.buttons, false, &poses));
        let button_enter = button && !trap.button_occupied;
        trap.clock += dt;
        trap.phase_clock += dt;
        trap.cooldown = (trap.cooldown - dt).max(0.);
        trap.damage_clock += dt;
        match trap.kind {
            Kind::Spikes => {
                if entering {
                    trap.clock = 0.;
                }
                let cycle = trap.clock % 2.5;
                if occupied && cycle >= 1. && cycle - dt < 1. {
                    for joint in &trap.joints {
                        if let Ok(mut impulse) = impulses.get_mut(joint.entity) {
                            impulse.impulse += joint.axis * trap.spec.power * dt;
                        }
                    }
                    sounds.push(("Sounds/hzd_spike_fire.wav".into(), trap.sound_position));
                }
            }
            Kind::Saw => {
                for joint in &trap.joints {
                    motor(
                        joint,
                        &mut joints,
                        if occupied { 2. } else { -2. },
                        2000.,
                        false,
                    );
                }
            }
            Kind::PitSlider => {
                trap.active = trap.clock >= trap.spec.delay && trap.clock < trap.spec.delay + 16.;
                for joint in &trap.joints {
                    motor(
                        joint,
                        &mut joints,
                        if trap.clock >= trap.spec.delay {
                            (joint.limits[1] - joint.limits[0]).signum() * trap.spec.speed
                        } else {
                            0.
                        },
                        trap.spec.power,
                        false,
                    );
                }
            }
            Kind::Rotator => {
                trap.active = true;
                for j in &trap.joints {
                    motor(j, &mut joints, -2., 1000., false);
                }
            }
            Kind::Hammer | Kind::HellRaiser | Kind::Smasher => {
                if entering {
                    trap.phase = 1;
                    trap.phase_clock = 0.;
                    sounds.push((
                        match trap.kind {
                            Kind::HellRaiser => "Sounds/hellraiser_trigger.wav",
                            Kind::Smasher => "Sounds/hzd_comp_fire.wav",
                            _ => "Sounds/hzd_hammer_fire.wav",
                        }
                        .into(),
                        trap.sound_position,
                    ));
                }
                let out_time = if trap.kind == Kind::Smasher { 2.5 } else { 1.5 };
                let back_time = if trap.kind == Kind::Smasher { 3.5 } else { 3. };
                if trap.phase == 1
                    && (trap.phase_clock >= out_time
                        || (!occupied && trap.kind != Kind::HellRaiser))
                {
                    trap.phase = 2;
                    trap.phase_clock = 0.;
                }
                if trap.phase == 2 && trap.phase_clock >= back_time {
                    trap.phase = if occupied && trap.kind != Kind::HellRaiser {
                        1
                    } else {
                        0
                    };
                    trap.phase_clock = 0.;
                    if trap.phase == 1 {
                        sounds.push((
                            if trap.kind == Kind::Smasher {
                                "Sounds/hzd_comp_fire.wav"
                            } else {
                                "Sounds/hzd_hammer_fire.wav"
                            }
                            .into(),
                            trap.sound_position,
                        ));
                    }
                }
                let (speed, force) = match (trap.kind, trap.phase) {
                    (Kind::HellRaiser, 1) => (80., 1500.),
                    (Kind::HellRaiser, 2) => (-4., 200.),
                    (Kind::Smasher, 1) => (95., 15000.),
                    (Kind::Smasher, 2) => (-12., 700.),
                    (_, 1) => (95., 1200.),
                    (_, 2) => (-3., 300.),
                    _ => (0., 20000.),
                };
                // The script gives a smasher's second arm negative speeds, but both arms can
                // only turn the positive way from rest.
                for j in &trap.joints {
                    motor(j, &mut joints, speed, force, trap.phase == 0);
                }
            }
            Kind::TrapDoor => {
                if entering && trap.phase == 0 {
                    trap.phase = 1;
                    sounds.push(("Sounds/hzd_trapdoor.wav".into(), trap.sound_position));
                    trap_strikes.push(trap.kind);
                    for &(e, group) in &arena_state.debris {
                        if group == trap.index {
                            commands.entity(e).insert(RigidBody::Dynamic);
                        }
                    }
                    for j in &trap.joints {
                        motor(j, &mut joints, 0., 0., false);
                        if let Ok(mut impulse) = impulses.get_mut(j.entity) {
                            impulse.torque_impulse += j.axis * 300.;
                        }
                    }
                } else if trap.phase == 0 {
                    for j in &trap.joints {
                        motor(j, &mut joints, 0., 20000., true);
                    }
                }
            }
            Kind::Flame => {
                if entering {
                    trap.clock = 0.;
                }
                trap.active = occupied;
                if occupied && trap.damage_clock >= 0.25 {
                    let origin = trap.spec.location + Vec3::Y * trap.spec.ray_offset;
                    let direction = trap.spec.velocity.normalize_or_zero();
                    if let Some((robot, part, point)) = crate::gameplay::devices::nearest_solid(
                        robots.iter(),
                        &poses,
                        origin,
                        direction,
                        trap.spec.velocity.length() * trap.clock.min(1.),
                    ) {
                        let r = &mut robots[robot];
                        r.damage.pending.push((part, 25., point, None));
                        trap_strikes.push(trap.kind);
                        if part == 0
                            && let Some(Ok(pose)) = r.bodies.first().map(|e| poses.get(*e))
                        {
                            r.damage.scorch(pose, point, direction);
                        }
                    }
                }
            }
            Kind::Electricity => {
                if trap.cooldown <= 0.
                    && (members.len() == 1 || button_enter)
                    && !members.is_empty()
                {
                    trap.zapping = members.iter().copied().collect();
                    trap.zap_time = 3.;
                    trap.cooldown = 5.;
                    sounds.push(("Sounds/zap_charge2.wav".into(), trap.spec.location));
                }
                trap.zap_time = (trap.zap_time - dt).max(0.);
                trap.active = trap.zap_time > 0.;
                if trap.active && trap.damage_clock >= 0.25 {
                    for r in robots
                        .iter_mut()
                        .filter(|r| r.running && trap.zapping.contains(&r.id))
                    {
                        if let Some(&body) = r.bodies.first()
                            && let Ok(p) = poses.get(body)
                        {
                            r.damage.pending.push((0, 25., p.translation, None));
                            trap_strikes.push(trap.kind);
                            if let Some(shell) = &r.damage.shell {
                                // The arc walks the roof so successive ticks do not stack.
                                let (min, max) = shell.geometry.bounds;
                                let size = max - min;
                                let mut at = (min + max) * 0.5;
                                at.x += size.x * 0.3 * (trap.clock * 23.).sin();
                                at.z += size.z * 0.3 * (trap.clock * 37.).sin();
                                at.y = max.y;
                                r.damage.strike(Strike {
                                    component: 0,
                                    body: 0,
                                    point: at,
                                    outward: (p.rotation.inverse() * Vec3::Y).normalize_or(Vec3::Y),
                                    hp: 6.,
                                    sparks: true,
                                    debris: Debris::Metal,
                                    mark: None,
                                    broke: false,
                                });
                            }
                            if members.contains(&r.id)
                                && let Ok(mut impulse) = impulses.get_mut(body)
                            {
                                let inverse = r.damage.connected_properties().effective_inv_mass.x;
                                if inverse > 0. {
                                    impulse.impulse += Vec3::Y * 115. / inverse * dt;
                                }
                            }
                        }
                    }
                }
            }
        }
        if trap.damage_clock >= 0.25 {
            if matches!(
                trap.kind,
                Kind::Saw
                    | Kind::Spikes
                    | Kind::Hammer
                    | Kind::HellRaiser
                    | Kind::Smasher
                    | Kind::Rotator
            ) && let Ok((simulation, colliders, bodies)) = contexts.get(context)
            {
                let trap_bodies = trap.joints.iter().map(|j| j.entity).collect::<Vec<_>>();
                let mut hit = std::collections::BTreeSet::new();
                for pair in simulation
                    .contact_pairs(colliders, bodies)
                    .filter(|p| p.has_any_active_contact())
                {
                    let (Some(a), Some(b)) = (pair.collider1(), pair.collider2()) else {
                        continue;
                    };
                    let other = if trap_bodies.contains(&a) {
                        b
                    } else if trap_bodies.contains(&b) {
                        a
                    } else {
                        continue;
                    };
                    if let Some(r) = robots
                        .iter_mut()
                        .find(|r| r.running && r.bodies.contains(&other))
                        && hit.insert(r.id)
                        && let Some(point) = r
                            .bodies
                            .first()
                            .and_then(|e| poses.get(*e).ok())
                            .map(|p| p.translation - Vec3::Y * 0.3)
                    {
                        if matches!(trap.kind, Kind::Saw | Kind::Rotator) {
                            r.damage.pending.push((0, 3., point, None));
                        }
                        // Hammers and presses only strike on the way out.
                        if !matches!(trap.kind, Kind::Hammer | Kind::Smasher) || trap.phase == 1 {
                            trap_strikes.push(trap.kind);
                        }
                        sounds.push((trap.hit_sound.clone(), point));
                    }
                }
            }
            trap.damage_clock %= 0.25;
        }
        trap.occupied = occupied;
        trap.button_occupied = button;
    }
    session.sound_events.extend(sounds);
}
/// Reuse small fixed pools; no particle physics or per-frame entity churn.
pub(crate) fn animate(
    session: Res<Session>,
    nav: Res<Navigation>,
    camera: Query<&Transform, (With<MatchCamera>, Without<HazardVisual>)>,
    poses: Query<&Transform, (With<RobotBody>, Without<HazardVisual>)>,
    mut fx: Query<(&mut Transform, &mut Visibility), With<HazardVisual>>,
) {
    let Ok(camera) = camera.get(session.camera) else {
        return;
    };
    for trap in &session.hazards_runtime {
        for (i, e) in trap.fx.iter().enumerate() {
            if let Ok((mut pose, mut visible)) = fx.get_mut(*e) {
                *visible = if trap.active
                    && matches!(
                        nav.page,
                        Page::Match | Page::Pause | Page::Results | Page::Settings
                    ) {
                    Visibility::Visible
                } else {
                    Visibility::Hidden
                };
                if trap.kind == Kind::Flame {
                    let t = (trap.clock * 1.6 + i as f32 / 16.) % 1.;
                    let size = 0.2 + 0.55 * t;
                    pose.translation = trap.spec.location
                        + trap.spec.velocity * t * trap.clock.min(1.)
                        + Vec3::new((i as f32 * 2.3).sin(), 0., (i as f32 * 1.7).cos()) * t * 0.18;
                    pose.rotation = camera.rotation;
                    pose.scale = Vec3::splat(size * (1. - t * 0.5));
                } else if !trap.zapping.is_empty() {
                    let target = trap.zapping[(i / 4) % trap.zapping.len()];
                    if let Some(p) = session
                        .robots
                        .iter()
                        .find(|r| r.id == target)
                        .and_then(|r| r.bodies.first())
                        .and_then(|e| poses.get(*e).ok())
                    {
                        let from = trap.spec.location + Vec3::Y * 0.2;
                        let to = p.translation + Vec3::Y * 0.3;
                        let phase = (i % 4) as f32 / 4.;
                        let step = (to - from) / 4.;
                        let jitter = Vec3::Y * (trap.clock * 60. + i as f32).sin() * 0.12;
                        pose.translation = from + (to - from) * phase + step * 0.5 + jitter;
                        pose.rotation = Quat::from_rotation_arc(Vec3::Y, step.normalize_or_zero());
                        pose.scale = Vec3::new(1., step.length(), 1.);
                    }
                }
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::{
        damage::{BodyParts, Solid},
        surface::Shell,
    };
    use arena_core::{Face, Model, Object, effects::Mark};

    /// A 2 m square skin at y = 0.25 and a box that is both the trap zone and the hull.
    fn model() -> Model {
        let corner = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        let object = |name: &str, vertices: Vec<Vec3>, faces| Object {
            name: name.into(),
            visible: true,
            double_sided: false,
            parent: None,
            transform: Mat4::IDENTITY,
            vertices,
            faces,
            material: 0,
            uv_channels: Default::default(),
            colors: None,
        };
        let face = |vertices| Face {
            vertices,
            material: 0,
            uv: [[0.; 2]; 3],
            normals: [Vec3::Y; 3],
        };
        Model {
            objects: vec![
                object(
                    "zone",
                    vec![corner(-5., -5., -5.), corner(5., 5., 5.)],
                    vec![],
                ),
                object(
                    "skin",
                    vec![
                        corner(-1., 0.25, -1.),
                        corner(1., 0.25, -1.),
                        corner(1., 0.25, 1.),
                        corner(-1., 0.25, 1.),
                    ],
                    vec![face([0, 2, 1]), face([0, 3, 2])],
                ),
            ],
            ..Default::default()
        }
    }

    /// What a second in a trap leaves on the robot, and how often the trap reported a strike.
    fn a_second_in(kind: Kind) -> (Vec<Strike>, usize) {
        let mut app = App::new();
        app.add_systems(Update, tick);
        let body = app.world_mut().spawn(Transform::default()).id();
        let context = app.world_mut().spawn_empty().id();
        let model = model();
        let mut robot = RobotInstance::new(1, context, Default::default());
        robot.running = true;
        robot.bodies = vec![body];
        robot.damage.shell = Some(Shell::new(&model).unwrap());
        robot.damage.bodies = vec![BodyParts {
            solids: vec![Solid {
                component: 0,
                tool: false,
                profile: Default::default(),
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
                collider: Collider::cuboid(1., 0.25, 1.),
            }],
            ..Default::default()
        }];
        let trap = Trap::new(
            Hazard {
                key: "trap".into(),
                kind,
                joints: vec![],
                zones: vec![],
                buttons: vec![],
                power: 0.,
                delay: 0.,
                speed: 0.,
                location: Vec3::new(0., 0., -2.),
                velocity: Vec3::Z * 4.,
                ray_offset: 0.,
            },
            vec![],
            vec![Zone::from_object(&model, "zone").unwrap()],
            vec![],
            Vec3::ZERO,
            String::new(),
            0,
        );
        app.insert_resource(Session {
            robots: vec![robot],
            hazards_runtime: vec![trap],
            phase: Phase::Playing,
            context,
            ..Default::default()
        });
        let mut reports = 0;
        for _ in 0..120 {
            app.update();
            let session = app.world().resource::<Session>();
            assert!(session.trap_strikes.iter().all(|&k| k == kind));
            reports += session.trap_strikes.len();
        }
        let strikes = app.world().resource::<Session>().robots[0]
            .damage
            .strikes
            .clone();
        (strikes, reports)
    }

    /// Who a trap notices with a robot whose parts reach 1 m along x from their body,
    /// for a zone that ends at x = 5.
    fn noticed(kind: Kind, bodies: &[f32]) -> (bool, Vec<u32>) {
        let mut app = App::new();
        app.add_systems(Update, tick);
        let context = app.world_mut().spawn_empty().id();
        let model = model();
        let mut robot = RobotInstance::new(1, context, Default::default());
        robot.running = true;
        for &x in bodies {
            let body = app.world_mut().spawn(Transform::from_xyz(x, 0., 0.)).id();
            robot.bodies.push(body);
            robot.damage.bodies.push(BodyParts {
                solids: vec![Solid {
                    component: 0,
                    tool: false,
                    profile: Default::default(),
                    position: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    collider: Collider::cuboid(1., 0.25, 1.),
                }],
                ..Default::default()
            });
        }
        let spec = Hazard {
            key: "trap".into(),
            kind,
            joints: vec![],
            zones: vec![],
            buttons: vec![],
            power: 0.,
            delay: 0.,
            speed: 0.,
            location: Vec3::ZERO,
            velocity: Vec3::Y,
            ray_offset: 0.,
        };
        let zone = Zone::from_object(&model, "zone").unwrap();
        let trap = Trap::new(
            spec,
            vec![],
            vec![zone],
            vec![],
            Vec3::ZERO,
            String::new(),
            0,
        );
        app.insert_resource(Session {
            robots: vec![robot],
            hazards_runtime: vec![trap],
            phase: Phase::Playing,
            context,
            ..Default::default()
        });
        app.update();
        let trap = &app.world().resource::<Session>().hazards_runtime[0];
        (trap.occupied, trap.zapping.clone())
    }

    #[test]
    fn any_part_over_the_plate_sets_off_a_hazard_but_only_the_chassis_draws_electricity() {
        let (edge, clear) = (5.9, 6.1);
        for kind in [Kind::Spikes, Kind::Saw, Kind::Hammer, Kind::Flame] {
            assert!(noticed(kind, &[edge]).0, "{kind:?} ignored the front");
            assert!(noticed(kind, &[clear, edge]).0, "{kind:?} ignored a wheel");
            assert!(!noticed(kind, &[clear]).0, "{kind:?} fired at nobody");
        }
        assert_eq!(noticed(Kind::Electricity, &[edge]).1, [1]);
        assert!(noticed(Kind::Electricity, &[clear, edge]).1.is_empty());
    }

    #[test]
    fn flames_scorch_the_side_they_lick_and_electricity_sparks_across_the_roof() {
        let (flames, reports) = a_second_in(Kind::Flame);
        assert!(!flames.is_empty());
        assert!((3..=4).contains(&reports), "{reports} flames in a second");
        for s in &flames {
            assert!(
                s.valid() && !s.sparks && s.mark == Some(Mark::Fire),
                "{s:?}"
            );
            assert!(
                (s.point.z + 1.).abs() < 1e-3 && s.outward.z < -0.99,
                "{s:?}"
            );
        }
        let (zaps, reports) = a_second_in(Kind::Electricity);
        assert!(zaps.len() >= 3);
        assert_eq!(reports, zaps.len());
        let (_, reports) = a_second_in(Kind::TrapDoor);
        assert_eq!(reports, 1, "the blocks fall once");
        for s in &zaps {
            assert!(s.valid() && s.sparks && s.mark.is_none(), "{s:?}");
            assert!(
                (s.point.y - 0.25).abs() < 1e-6 && s.outward == Vec3::Y,
                "{s:?}"
            );
        }
        assert_ne!(zaps[0].point, zaps[1].point);
    }
}
