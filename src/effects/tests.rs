use super::*;
use crate::{
    gameplay::{
        damage::{BodyParts, Solid},
        surface::Shell,
    },
    multiplayer::world,
};
use arena_core::{
    JointKind,
    effects::Mark,
    health::PartHealth,
    mechanism::{ActuatorKind, RigJoint},
};
use arena_net::session::{Control, decode, encode};
use bevy::time::TimeUpdateStrategy;
use decals::tests::{plate, strike};
use std::time::Duration;

/// One match robot with a flat plate for a chassis, on screen.
fn scene() -> App {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1. / 60.,
        )))
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<Image>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Catalog>()
        .init_resource::<EngineSettings>()
        .insert_resource(Navigation {
            page: Page::Match,
            back: Page::Main,
        })
        .add_plugins(EffectsPlugin);
    let camera = |app: &mut App, is_active| {
        app.world_mut()
            .spawn((
                Camera {
                    is_active,
                    ..default()
                },
                Transform::from_xyz(0., 3., 4.).looking_at(Vec3::ZERO, Vec3::Y),
            ))
            .id()
    };
    let battle_camera = camera(&mut app, true);
    let garage_camera = camera(&mut app, false);
    let context = app.world_mut().spawn_empty().id();
    let mut garage = Garage::simulation(RobotInstance::new(0, context, default()));
    garage.camera = garage_camera;
    app.insert_resource(garage);
    let robot = robot(&mut app, context);
    app.insert_resource(battle::Session {
        robots: vec![robot],
        camera: battle_camera,
        ..default()
    });
    app.update();
    app
}
fn robot(app: &mut App, context: Entity) -> RobotInstance {
    let body = app
        .world_mut()
        .spawn((RobotBody, Transform::from_xyz(1., 0.5, 0.)))
        .id();
    let mut robot = RobotInstance::new(1, context, default());
    robot.layer = battle::LAYER;
    robot.bodies = vec![body];
    robot.damage.health.parts = vec![PartHealth::new(400., true)];
    robot.damage.shell = Some(Shell::new(&plate()).unwrap());
    robot.damage.bodies = vec![BodyParts::default()];
    robot
}
fn hit(app: &mut App, x: f32, hp: f32) {
    let s = strike(Vec3::new(x, 0.05, 0.), hp, Mark::Batter);
    app.world_mut().resource_mut::<battle::Session>().robots[0]
        .damage
        .strike(s);
    app.update();
}
fn report(app: &App) -> Report {
    app.world().resource::<Effects>().report()
}
fn entities(app: &mut App) -> usize {
    app.world_mut().query::<Entity>().iter(app.world()).count()
}
fn mesh_changes(app: &App) -> bevy::ecs::change_detection::Tick {
    use bevy::ecs::change_detection::DetectChanges;
    app.world().resource_ref::<Assets<Mesh>>().last_changed()
}
fn mark_meshes(app: &mut App) -> Vec<(Entity, Vec<[f32; 3]>)> {
    let found: Vec<_> = app
        .world_mut()
        .query::<(&Name, &ChildOf, &Mesh3d)>()
        .iter(app.world())
        .filter(|(name, ..)| name.as_str() == "Chassis marks")
        .map(|(_, parent, mesh)| (parent.parent(), mesh.0.clone()))
        .collect();
    let meshes = app.world().resource::<Assets<Mesh>>();
    found
        .into_iter()
        .map(|(parent, handle)| {
            let positions = meshes
                .get(&handle)
                .unwrap()
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap()
                .to_vec();
            (parent, positions)
        })
        .collect()
}

#[test]
fn a_strike_throws_sparks_and_marks_the_chassis_under_it() {
    let mut app = scene();
    hit(&mut app, 0.2, 60.);
    let r = report(&app);
    assert_eq!((r.strikes, r.marks), (1, 1));
    assert_eq!(
        r.sparks,
        strike(Vec3::ZERO, 60., Mark::Batter).burst().sparks
    );
    assert!(r.shrapnel > 0);
    let root = app.world().resource::<battle::Session>().robots[0].bodies[0];
    let marks = mark_meshes(&mut app);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].0, root);
    for p in &marks[0].1 {
        assert!((p[0] - 0.2).abs() < 0.4 && p[1] > 0.05, "{p:?}");
    }
    assert!(
        app.world().resource::<battle::Session>().robots[0]
            .damage
            .strikes
            .is_empty()
    );
}

#[test]
fn combat_spawns_nothing_more_and_quiet_frames_leave_the_meshes_alone() {
    let mut app = scene();
    hit(&mut app, 0.2, 60.);
    let before = entities(&mut app);
    for i in 0..300 {
        hit(&mut app, (i % 40) as f32 * 0.04 - 0.8, 200.);
    }
    assert_eq!(entities(&mut app), before);
    let r = report(&app);
    assert_eq!(r.marks, decals::MAX_MARKS);
    assert!(r.sparks <= particles::SPARKS && r.shrapnel <= particles::SHRAPNEL);
    for _ in 0..400 {
        app.update();
    }
    assert_eq!(report(&app).sparks, 0);
    let changed = mesh_changes(&app);
    for _ in 0..30 {
        app.update();
    }
    assert_eq!(mesh_changes(&app), changed);
    // A dent moves the marks with the skin.
    let old = mark_meshes(&mut app)[0].1.clone();
    {
        let mut session = app.world_mut().resource_mut::<battle::Session>();
        let shell = session.robots[0].damage.shell.as_mut().unwrap();
        for p in &mut shell.geometry.positions {
            p.y -= 0.03;
        }
        shell.revision += 1;
    }
    app.update();
    let dented = &mark_meshes(&mut app)[0].1;
    assert!((old[0][1] - dented[0][1] - 0.03).abs() < 1e-4);
}

#[test]
fn switching_the_option_off_removes_everything_and_draws_nothing() {
    let mut app = scene();
    hit(&mut app, 0.2, 60.);
    app.world_mut().resource_mut::<EngineSettings>().effects = false;
    app.update();
    hit(&mut app, -0.3, 600.);
    let r = report(&app);
    assert_eq!((r.sparks, r.shrapnel, r.smoke, r.marks), (0, 0, 0, 0));
    assert!(mark_meshes(&mut app).is_empty());
    assert!(
        app.world().resource::<battle::Session>().robots[0]
            .damage
            .strikes
            .is_empty()
    );
    let hidden = app
        .world_mut()
        .query_filtered::<&Visibility, With<ParticleVisual>>()
        .iter(app.world())
        .all(|v| *v == Visibility::Hidden);
    assert!(hidden);
}

#[test]
fn particles_freeze_when_the_host_pauses_and_leave_with_the_scene() {
    let mut app = scene();
    hit(&mut app, 0.2, 60.);
    let sparks = report(&app).sparks;
    app.world_mut().resource_mut::<battle::Session>().net_paused = true;
    for _ in 0..120 {
        app.update();
    }
    assert_eq!(report(&app).sparks, sparks);
    let camera = app.world().resource::<battle::Session>().camera;
    app.world_mut().get_mut::<Camera>(camera).unwrap().is_active = false;
    app.update();
    let r = report(&app);
    assert_eq!(
        (r.sparks, r.marks),
        (0, 1),
        "marks stay while the robot exists"
    );
    app.world_mut()
        .resource_mut::<battle::Session>()
        .robots
        .clear();
    app.update();
    assert_eq!(report(&app).marks, 0);
    assert!(mark_meshes(&mut app).is_empty());
}

#[test]
fn only_motors_below_half_health_smoke() {
    use ActuatorKind::*;
    let smoke = |kind, left: f32| {
        let mut app = scene();
        let robot = &mut app.world_mut().resource_mut::<battle::Session>().robots[0];
        robot.rig = Some(arena_core::mechanism::Rig {
            joints: vec![joint(1, kind)],
            ..default()
        });
        robot.damage.bodies[0].solids = vec![solid(1)];
        robot.damage.health.parts.push(PartHealth::new(400., true));
        // The chassis is worn out every time and must stay clean.
        robot.damage.health.parts[0].current = -400.;
        robot.damage.health.parts[1].internal = 400. * (1. - left);
        for _ in 0..120 {
            app.update();
        }
        report(&app).smoke
    };
    for motor in [Spin, Servo, Burst, Steering] {
        assert!(smoke(motor, 0.) > 0, "{motor:?}");
        assert!(smoke(motor, 0.5) > 0, "{motor:?}");
        assert_eq!(smoke(motor, 0.51), 0, "{motor:?}");
    }
    for other in [Piston, BurstPiston, Passive] {
        assert_eq!(smoke(other, 0.), 0, "{other:?}");
    }
}
fn joint(component: usize, kind: ActuatorKind) -> RigJoint {
    RigJoint {
        component,
        parent: 0,
        child: 0,
        anchor: Vec3::ZERO,
        axis: Vec3::X,
        child_rotation: Quat::IDENTITY,
        kind,
        motion: JointKind::Hinge {
            limited: false,
            friction: 0.,
            limits: [0.; 2],
        },
        limits: None,
        speed: 0.,
        return_speed: 0.,
        force: 0.,
        burst_force: 0.,
        electricity: 0.,
        air: 0.,
        start: 0.,
        stop: 0.,
    }
}
fn solid(component: usize) -> Solid {
    Solid {
        component,
        tool: false,
        profile: default(),
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        collider: Collider::ball(0.1),
    }
}

#[test]
fn a_guest_given_the_hosts_strikes_draws_the_same_marks() {
    let mut host = scene();
    let (network, mut sent) = world::strike_probe();
    host.insert_resource(network);
    // The host forwards even with its own effects switched off.
    host.world_mut().resource_mut::<EngineSettings>().effects = false;
    host.world_mut().resource_mut::<battle::Session>().network = true;
    hit(&mut host, 0.2, 60.);
    hit(&mut host, -0.4, 20.);
    let messages = sent();
    assert_eq!(messages.len(), 2);

    let mut reference = scene();
    hit(&mut reference, 0.2, 60.);
    hit(&mut reference, -0.4, 20.);
    let mut guest = scene();
    // A guest that had drawn other marks before still gets identical new ones.
    hit(&mut guest, 0.6, 30.);
    {
        let mut effects = guest.world_mut().resource_mut::<Effects>();
        effects.marks.clear();
    }
    {
        let mut session = guest.world_mut().resource_mut::<battle::Session>();
        session.network = true;
        session.authority = false;
        for strikes in messages {
            let message = Control::Strikes { epoch: 1, strikes };
            let Control::Strikes { strikes, .. } = decode(&encode(&message).unwrap()).unwrap()
            else {
                panic!("wrong message")
            };
            world::receive_strikes(&mut session, strikes);
        }
        // Nothing from the wire may index outside the guest's robot.
        let good = strike(Vec3::ZERO, 5., Mark::Batter);
        world::receive_strikes(
            &mut session,
            vec![
                (3, good),
                (0, Strike { body: 9, ..good }),
                (
                    0,
                    Strike {
                        component: 9,
                        ..good
                    },
                ),
            ],
        );
        assert_eq!(session.robots[0].damage.strikes.len(), 2);
    }
    guest.update();
    let marks = |app: &App| {
        let effects = app.world().resource::<Effects>();
        let chassis = effects.marks.values().next().unwrap();
        chassis.marks.vertices().cloned().collect::<Vec<_>>()
    };
    assert_eq!(marks(&guest), marks(&reference));
    assert_eq!(report(&guest).marks, 2);
}
