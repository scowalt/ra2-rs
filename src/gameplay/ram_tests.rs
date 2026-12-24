//! Robots that ram a wall must not leave it with more energy than they brought.
use super::*;
use crate::{
    battle::{Phase, Session, arena},
    editor::catalog::Catalog,
    garage::{
        Garage,
        tests::{native_garage, press_native_keys},
    },
    test_assets,
};
use bevy::ecs::system::RunSystemOnce;
use bevy_rapier3d::rapier::prelude::{ColliderBuilder, PhysicsWorld, RigidBodyBuilder};

/// The most energy a robot may gain in one step. Motors, gravity and a normal bounce add up to
/// 2.3 kJ in the Octagon; a wall that threw Coal Miner out added up to 11,800 kJ.
const MAX_GAIN: f32 = 5_000.;
const UP: i32 = 17;

/// What happened to a robot that drove straight on until it hit something.
struct Ram {
    /// Largest energy that all bodies together gained in one step, in joules.
    gain: f32,
    /// Speed of the chassis before and after that step.
    speed: [f32; 2],
}

/// Hold W from the middle of the Octagon without hazards.
fn ram(path: &str, heading: f32) -> Ram {
    let descriptor = crate::content::arenas::load(&test_assets::game_dir())
        .unwrap()
        .into_iter()
        .find(|a| a.key == "octagon")
        .unwrap();
    let (mut app, definition) = native_garage(path);
    app.update();
    let garage: Vec<_> = app
        .world_mut()
        .query::<(Entity, &Name)>()
        .iter(app.world())
        .filter(|(_, name)| name.as_str() == "Garage walls and floor")
        .map(|(entity, _)| entity)
        .collect();
    for entity in garage {
        app.world_mut().entity_mut(entity).remove::<Collider>();
    }
    let context = app.world().resource::<Garage>().context;
    let loaded = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  catalog: Res<Catalog>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                arena::spawn(
                    &mut commands,
                    context,
                    false,
                    &descriptor,
                    &catalog,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
            },
        )
        .unwrap()
        .unwrap();

    let bodies = app.world().resource::<Garage>().bodies.clone();
    let root = app.world().get::<Transform>(bodies[0]).unwrap().translation;
    let (low, high) = loaded.state.bounds.unwrap();
    let start = ((low + high) * 0.5).with_y(loaded.starts[0].translation.y + 0.4);
    let turn = Quat::from_rotation_y(heading.to_radians());
    for &body in &bodies {
        let mut body = app.world_mut().entity_mut(body);
        let mut pose = body.get_mut::<Transform>().unwrap();
        pose.translation = start + turn * (pose.translation - root);
        pose.rotation = turn * pose.rotation;
        *body.get_mut::<Velocity>().unwrap() = Velocity::zero();
    }
    for _ in 0..60 {
        app.update();
    }
    press_native_keys(&mut app, &definition, &[UP]);

    let commands = app.world().resource::<Garage>().commands.clone();
    let mut robot = std::mem::replace(
        &mut app.world_mut().resource_mut::<Garage>().instance,
        RobotInstance::new(0, context, default()),
    );
    robot.id = 1;
    robot.commands = commands;
    let masses: Vec<_> = robot
        .rig
        .iter()
        .flat_map(|rig| rig.bodies.iter().map(|b| b.mass))
        .collect();
    app.insert_resource(Session {
        context,
        phase: Phase::Playing,
        robots: vec![robot],
        arena_state: loaded.state,
        environment: loaded.entities,
        ..default()
    });
    let motion = |app: &App| {
        let speed = |body: Entity| app.world().get::<Velocity>(body).unwrap().linear.length();
        let energy: f32 = bodies
            .iter()
            .zip(&masses)
            .map(|(&body, mass)| 0.5 * mass * speed(body).powi(2))
            .sum();
        (energy, speed(bodies[0]))
    };
    let mut worst = Ram {
        gain: 0.,
        speed: [0.; 2],
    };
    let mut last = motion(&app);
    for _ in 0..4 * 120 {
        app.update();
        let next = motion(&app);
        if next.0 - last.0 > worst.gain {
            worst = Ram {
                gain: next.0 - last.0,
                speed: [last.1, next.1],
            };
        }
        last = next;
    }
    worst
}

fn check(path: &str) {
    let mut failures = vec![];
    for heading in (0..360).step_by(15) {
        let Ram { gain, speed } = ram(path, heading as f32);
        if gain > MAX_GAIN {
            failures.push(format!(
                "heading {heading}: {:.0} -> {:.0} m/s, gained {:.0} kJ",
                speed[0],
                speed[1],
                gain / 1000.
            ));
        }
    }
    assert!(failures.is_empty(), "{path}\n{}", failures.join("\n"));
}

#[test]
#[ignore = "requires original Coal Miner and Octagon assets (RA2_GAME_DIR)"]
fn a_wall_does_not_throw_coal_miner_off_its_front_spinner() {
    check("AI/Team4/Bot2.bot");
}
#[test]
#[ignore = "requires original EMERGENCY and Octagon assets (RA2_GAME_DIR)"]
fn a_wall_does_not_throw_emergency_off_its_flipper() {
    check("AI/Team5/Bot2.bot");
}
#[test]
#[ignore = "requires original Ripblade and Octagon assets (RA2_GAME_DIR)"]
fn a_wall_does_not_throw_ripblade_off_its_saw() {
    check("AI/Team14/Bot1.bot");
}

/// The same mechanism without the original's files, so that CI runs it: a heavy chassis
/// behind a light hinged weapon.
#[test]
fn a_wall_does_not_throw_a_chassis_off_its_hinged_weapon() {
    let mut worst = 0_f32;
    for offset in 0..20 {
        let mut world = PhysicsWorld::new();
        world.integration_parameters.dt = crate::STEP as f32;
        world.gravity = Vec3::ZERO;
        let start = 2. + offset as f32 * 0.005;
        let speed = 13.4;
        world.insert_collider(
            ColliderBuilder::cuboid(5., 5., 0.5).translation(Vec3::new(0., 0., -0.5)),
            None,
        );
        let body = |z: f32| {
            RigidBodyBuilder::dynamic()
                .translation(Vec3::new(0., 0., z))
                .linvel(Vec3::new(0., 0., -speed))
                .additional_solver_iterations(spawn::EXTRA_SOLVER_ITERATIONS)
        };
        let chassis = world.insert_body(body(start + 1.));
        world.insert_collider(
            ColliderBuilder::cuboid(0.8, 0.2, 0.8).mass(400.),
            Some(chassis),
        );
        let weapon = world.insert_body(body(start));
        world.insert_collider(
            ColliderBuilder::cuboid(0.3, 0.3, 0.05).mass(45.),
            Some(weapon),
        );
        let joint = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES)
            .local_anchor1(Vec3::new(0., 0., -0.8))
            .local_anchor2(Vec3::new(0., 0., 0.2))
            .local_axis1(Vec3::Z)
            .local_axis2(Vec3::Z)
            .contacts_enabled(false)
            .softness(spawn::JOINT_SOFTNESS)
            .build();
        world.insert_impulse_joint(chassis, weapon, joint.raw);
        for _ in 0..60 {
            world.step();
            worst = worst.max(world.bodies[chassis].linvel().z);
        }
    }
    assert!(
        worst < 13.4,
        "the wall sent the chassis back at {worst:.1} m/s"
    );
}
