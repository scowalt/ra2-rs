mod overturned;

use super::{Phase, Session, ai};
use crate::{
    config::GarageConfig,
    frontend::{Navigation, Page},
    gameplay::{RobotBody, RobotInstance, damage::BodyParts},
    garage::{Garage, tests::native_garage},
};
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

fn start_ai(app: &mut App) {
    app.world_mut().resource_mut::<Navigation>().page = Page::Match;
    app.init_resource::<crate::multiplayer::Multiplayer>()
        .add_plugins(ai::ComputerPlayers);
}

/// The control systems of a multiplayer host, in the order the game runs them.
pub(crate) fn start_hosting(app: &mut App) {
    app.world_mut().resource_mut::<Navigation>().page = Page::Match;
    app.add_systems(FixedUpdate, crate::multiplayer::world::controls)
        .add_plugins(ai::ComputerPlayers);
}

#[test]
#[ignore = "requires original Scout and garage assets (RA2_GAME_DIR)"]
fn idle_computer_players_do_not_change_a_garage_crash() {
    let crash = |computers| {
        let (mut app, robot) = native_garage("AI/Team0/Bot0.bot");
        app.init_resource::<Session>()
            .init_resource::<crate::multiplayer::Multiplayer>();
        if computers {
            app.add_plugins(ai::ComputerPlayers);
        }
        let second = crate::STEP.recip() as usize;
        for _ in 0..2 * second {
            app.update();
        }
        crate::garage::tests::press_native_keys(&mut app, &robot, &[31]);
        for _ in 0..6 * second {
            app.update();
        }
        let scout = app.world().resource::<Garage>();
        let damage = scout.damage.health.received;
        assert!(damage > 0., "Scout never hit the wall");
        (
            damage,
            *app.world().get::<Transform>(scout.bodies[0]).unwrap(),
        )
    };
    assert_eq!(crash(false), crash(true));
}

#[test]
#[ignore = "requires original Scout and garage assets (RA2_GAME_DIR)"]
fn scout_ai_drives_toward_opponent_headlessly() {
    check_approach("AI/Team0/Bot0.bot", "front", Vec2::new(0., 1.));
}

/// Most of the original's robots do it at the first try (docs/NATIVE_ROUTE_AUDIT.md). FlapJack
/// and Ronin are wedges, which jam under a ramp whose edge hovers over the floor.
#[test]
#[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
fn robots_beside_the_pit_take_the_bridge() {
    for path in [
        "AI/Team1/Bot0.bot",
        "AI/Team3/Bot2.bot",
        "AI/Team8/Bot0.bot",
        "AI/Team12/Bot1.bot",
    ] {
        travels(
            path,
            "bridge",
            Vec2::new(-9., 3.),
            Vec2::new(9., 3.),
            0.,
            60,
        );
    }
}

#[test]
#[ignore = "requires original Sentinel (RA2_GAME_DIR)"]
fn sentinel_turns_through_a_right_angle_in_six_metres() {
    use super::ai_controls::{AiControls, Intent, WiringAnalysis};
    let mut d = duel("AI/Team0/Bot2.bot", Vec2::Y);
    let mut session = d.app.world_mut().resource_mut::<Session>();
    let bot = &mut session.robots[1];
    let mut controls =
        AiControls::computer(WiringAnalysis::new(&d.robot, bot.rig.as_ref().unwrap()));
    let samples = controls.samples(Intent {
        forward: 0.55,
        turn: -1.,
        fire: false,
    });
    bot.commands = bot.controls.evaluate(&d.robot, &samples);
    let mut last = d.start.translation.xz();
    let mut distance = 0.;
    for _ in 0..(4. / crate::STEP) as usize {
        d.app.update();
        let pose = d.app.world().get::<Transform>(d.body).unwrap();
        distance += last.distance(pose.translation.xz());
        last = pose.translation.xz();
        if distance >= 6. {
            // Both Parking Lot starts in the original gave 126–127° at this distance.
            let forward = |pose: &Transform| (pose.rotation * Vec3::NEG_Z).xz();
            let yaw = forward(&d.start).angle_to(forward(pose)).to_degrees();
            assert!(
                (90.0..150.0).contains(&yaw),
                "turned {yaw}° in {distance} m"
            );
            return;
        }
    }
    panic!("only travelled {distance} m");
}

#[test]
#[ignore = "requires original Sentinel (RA2_GAME_DIR)"]
fn sentinel_charges_only_after_losing_its_flipper() {
    let mut d = duel("AI/Team0/Bot2.bot", Vec2::Y);
    start_ai(&mut d.app);
    // Component 7 drives the steering axle. The binding tracks the wedge, not its motor.
    let throttle = |app: &App| app.world().resource::<Session>().robots[1].commands[7].drive;
    for _ in 0..20 {
        d.app.update();
    }
    let approach = throttle(&d.app);
    assert!((0.5..0.6).contains(&approach), "approach: {approach}");
    d.app.world_mut().resource_mut::<Session>().robots[1]
        .damage
        .health
        .disconnect(&d.robot, 11);
    for _ in 0..20 {
        d.app.update();
    }
    assert_eq!(throttle(&d.app), 1.);
}

#[test]
#[ignore = "requires original Sentinel and Parking Lot (RA2_GAME_DIR)"]
fn sentinel_turns_to_reach_opponents_on_either_side() {
    for side in [-1., 1.] {
        travels(
            "AI/Team0/Bot2.bot",
            "parkinglot",
            Vec2::new(0., 2.),
            Vec2::new(0., -6.),
            side * std::f32::consts::FRAC_PI_2,
            10,
        );
    }
}

/// Arc Pounder has two strong wheels. Without steering against it, it spun on for good.
#[test]
#[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
fn a_strong_robot_does_not_circle_on_its_way() {
    let (from, to) = (Vec2::new(9.6, 9.4), Vec2::new(-9.8, -10.));
    for aside in [-0.3, 0., 0.3] {
        travels("AI/Team14/Bot0.bot", "box", from, to, aside, 45);
    }
}

#[test]
#[ignore = "requires community Magma and Bridge of Doom (RA2_GAME_DIR)"]
fn magma_drives_up_the_bridge_without_turning_over() {
    for wait in [327, 360, 361, 364, 368, 376, 394, 405] {
        check_bridge_launch(wait);
    }
}

fn check_bridge_launch(wait: usize) {
    let path = "Robot Designs/Magma.bot";
    let (mut app, loaded) = enter(path, "bridge", false);
    let start = loaded.starts[1];
    let (chassis, robot) = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  mut garage: ResMut<Garage>,
                  catalog: Res<crate::editor::catalog::Catalog>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                let robot = garage.document.take().unwrap();
                garage.instance.clear(&mut commands);
                garage.placement = Some(start);
                garage.id = 1;
                crate::gameplay::spawn::robot(
                    &mut commands,
                    &mut garage,
                    &robot,
                    &catalog,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
                .unwrap();
                garage.active = true;
                garage.running = true;
                (garage.bodies[0], robot)
            },
        )
        .unwrap();
    for _ in 1..wait {
        app.update();
    }
    let pose = |app: &App| *app.world().get::<Transform>(chassis).unwrap();
    let up = pose(&app).rotation.inverse() * Vec3::Y;
    let mut peak = 0_f32;
    crate::garage::tests::press_native_keys(&mut app, &robot, &[200]);
    for tick in 1..=600 {
        if tick == 136 {
            crate::garage::tests::press_native_keys(&mut app, &robot, &[]);
        }
        app.update();
        let p = pose(&app);
        if tick == 90 {
            assert!(
                app.world().resource::<Garage>().damage.health.received > 0.,
                "Magma took no ramp damage after waiting {wait} ticks"
            );
        }
        if tick == 150 {
            assert!(
                p.translation.x < 0.,
                "Magma did not cross the bridge centre after waiting {wait} ticks"
            );
        }
        peak = peak.max((p.rotation * up).angle_between(Vec3::Y).to_degrees());
    }
    assert!(
        peak < 80.,
        "Magma tilted {peak:.2}° after waiting {wait} ticks"
    );
}

fn enter(path: &str, arena: &str, hazards: bool) -> (App, super::arena::Loaded) {
    let (mut app, _) = native_garage(path);
    app.update();
    let root = crate::test_assets::game_dir();
    let descriptor = crate::content::arenas::load(&root)
        .unwrap()
        .into_iter()
        .find(|a| a.key == arena)
        .unwrap();
    let context = app.world().resource::<Garage>().context;
    let old_environment: Vec<Entity> = app
        .world_mut()
        .query::<(Entity, &Name)>()
        .iter(app.world())
        .filter(|(_, name)| name.as_str() == "Garage walls and floor")
        .map(|(entity, _)| entity)
        .collect();
    for entity in old_environment {
        app.world_mut().despawn(entity);
    }
    let loaded = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  catalog: Res<crate::editor::catalog::Catalog>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                super::arena::spawn(
                    &mut commands,
                    context,
                    hazards,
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
    (app, loaded)
}

pub(crate) fn parked_match(
    arena: &str,
    path: &str,
    start: Vec3,
    opponent: Vec3,
) -> (App, [Entity; 2]) {
    let (mut app, loaded) = enter(path, arena, true);
    let robots = [("Teams/Team0/Bot0.bot", opponent), (path, start)]
        .map(|(path, at)| (crate::test_assets::robot(path), at));
    let robots = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  mut garage: ResMut<Garage>,
                  catalog: Res<crate::editor::catalog::Catalog>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                garage.instance.clear(&mut commands);
                let context = garage.context;
                std::array::from_fn::<_, 2, _>(|i| {
                    let (document, at) = &robots[i];
                    let id = i as u32 + 1;
                    let mut robot = RobotInstance::new(id, context, GarageConfig::default());
                    robot.group = Group::from_bits_retain(2 << i);
                    let centre = Vec3::new(0., at.y, 0.);
                    let placed = Transform::from_translation(*at).looking_at(centre, Vec3::Y);
                    robot.placement = Some(placed);
                    crate::gameplay::spawn::robot(
                        &mut commands,
                        &mut robot,
                        document,
                        &catalog,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                    .unwrap();
                    robot.active = true;
                    robot.running = true;
                    robot
                })
            },
        )
        .unwrap();
    let bodies = [0, 1].map(|i| robots[i].bodies[0]);
    app.insert_resource(Session {
        context: app.world().resource::<Garage>().context,
        phase: Phase::Playing,
        robots: robots.into(),
        arena_state: loaded.state,
        hazards_runtime: loaded.traps,
        environment: loaded.entities,
        ..default()
    });
    for _ in 0..crate::STEP.recip() as usize {
        app.update();
    }
    start_ai(&mut app);
    app.add_systems(
        FixedUpdate,
        (super::arena::tick, super::step)
            .chain()
            .after(PhysicsSet::Writeback)
            .after(crate::gameplay::damage::contacts),
    );
    (app, bodies)
}

fn travels(path: &str, arena: &str, from: Vec2, to: Vec2, aside: f32, seconds: usize) {
    let (mut app, loaded) = enter(path, arena, true);
    let (context, bodies) = {
        let garage = app.world().resource::<Garage>();
        (garage.context, garage.bodies.clone())
    };
    let initial = app.world().get::<Transform>(bodies[0]).unwrap().translation;
    let start = Vec3::new(from.x, initial.y + loaded.starts[0].translation.y, from.y);
    let goal = Vec3::new(to.x, start.y, to.y);
    let facing = Transform::default().looking_to(goal - start, Vec3::Y);
    let turn = Quat::from_rotation_y(aside) * facing.rotation;
    for &body in &bodies {
        let mut pose = app.world_mut().get_mut::<Transform>(body).unwrap();
        pose.translation = start + turn * (pose.translation - initial);
        pose.rotation = turn * pose.rotation;
        *app.world_mut().get_mut::<Velocity>(body).unwrap() = Velocity::zero();
    }
    let target_body = app
        .world_mut()
        .spawn((RobotBody, Transform::from_translation(goal)))
        .id();
    let mut robot = std::mem::replace(
        &mut app.world_mut().resource_mut::<Garage>().instance,
        RobotInstance::new(0, context, GarageConfig::default()),
    );
    robot.id = 2;
    robot.running = true;
    let mut target = RobotInstance::new(1, context, GarageConfig::default());
    target.running = true;
    target.bodies.push(target_body);
    target.damage.bodies.push(BodyParts::default());
    app.insert_resource(Session {
        context,
        phase: Phase::Playing,
        robots: vec![target, robot],
        arena_state: loaded.state,
        hazards_runtime: loaded.traps,
        environment: loaded.entities,
        ..default()
    });
    start_ai(&mut app);
    let mut last = start;
    for step in 0..(crate::STEP.recip() as usize * seconds) {
        app.update();
        last = app.world().get::<Transform>(bodies[0]).unwrap().translation;
        assert!(last.y > start.y - 0.7, "{path} fell to {last}");
        if last.distance(goal) < 3. {
            println!(
                "{path} arrives after {:.1} s",
                step as f32 * crate::STEP as f32
            );
            return;
        }
    }
    panic!("{path} did not arrive, but is at {last}");
}

/// Robot 2 is the native robot, settled on the garage floor; robot 1 is a bare target.
pub(crate) struct Duel {
    pub app: App,
    pub robot: arena_core::robot::RobotDefinition,
    pub body: Entity,
    pub start: Transform,
    pub target: Vec3,
}
pub(crate) fn duel(path: &str, offset: Vec2) -> Duel {
    let (mut app, robot) = native_garage(path);
    // Let the native assembly spawn and settle before measuring its movement.
    for _ in 0..240 {
        app.update();
    }
    let (context, body) = {
        let garage = app.world().resource::<Garage>();
        (garage.context, garage.bodies[0])
    };
    let start = *app.world().get::<Transform>(body).unwrap();
    let forward = (start.rotation * Vec3::NEG_Z).with_y(0.).normalize();
    let left = Vec3::Y.cross(forward);
    let target_position = start.translation + (left * offset.x + forward * offset.y) * 4.0;
    let target_body = app
        .world_mut()
        .spawn((RobotBody, Transform::from_translation(target_position)))
        .id();

    // Move the real assembly into the battle session; leave an inactive garage
    // owner so the existing shared motor and contact systems still have it.
    let mut scout = std::mem::replace(
        &mut app.world_mut().resource_mut::<Garage>().instance,
        RobotInstance::new(0, context, GarageConfig::default()),
    );
    scout.id = 2;
    scout.running = true;
    let mut opponent = RobotInstance::new(1, context, GarageConfig::default());
    opponent.running = true;
    opponent.bodies.push(target_body);
    opponent.damage.bodies.push(BodyParts::default());
    app.insert_resource(Session {
        context,
        phase: Phase::Playing,
        robots: vec![opponent, scout],
        ..default()
    });
    Duel {
        app,
        robot,
        body,
        start,
        target: target_position,
    }
}

fn check_approach(path: &str, direction: &str, offset: Vec2) {
    let Duel {
        mut app,
        robot,
        body,
        start,
        target: target_position,
    } = duel(path, offset);
    start_ai(&mut app);

    let initial_distance = start.translation.distance(target_position);
    let mut closest = initial_distance;
    let mut furthest = 0.0_f32;
    let mut final_position = start.translation;
    for _ in 0..(crate::STEP.recip() as usize * 5) {
        app.update();
        let position = app.world().get::<Transform>(body).unwrap().translation;
        assert!(position.is_finite(), "Scout position became non-finite");
        closest = closest.min(position.distance(target_position));
        furthest = furthest.max(position.distance(start.translation));
        final_position = position;
    }
    println!(
        "{} ({path}), {direction}: initial={initial_distance:.3} m closest={closest:.3} m max_displacement={furthest:.3} m final={final_position:?}",
        robot.name,
    );
    assert!(
        furthest > 0.25,
        "{} ({direction}) did not move: {furthest:.3} m",
        robot.name
    );
    assert!(
        closest < initial_distance - 0.25,
        "{} ({direction}) did not approach its opponent: {initial_distance:.3} -> {closest:.3} m; start {:?}, target {target_position:?}, final {final_position:?}, max displacement {furthest:.3} m",
        robot.name,
        start.translation,
    );
}

macro_rules! approach_test {
    ($name:ident, $path:literal, $direction:literal, $x:expr, $y:expr) => {
        #[test]
        #[ignore = "requires original robot and garage assets (RA2_GAME_DIR)"]
        fn $name() {
            check_approach($path, $direction, Vec2::new($x, $y));
        }
    };
}

approach_test!(scout_ai_left, "AI/Team0/Bot0.bot", "left", 1., 0.);
approach_test!(scout_ai_right, "AI/Team0/Bot0.bot", "right", -1., 0.);
approach_test!(scout_ai_behind, "AI/Team0/Bot0.bot", "behind", 0., -1.);
approach_test!(crush_ai_front, "Teams/Team0/Bot0.bot", "front", 0., 1.);
approach_test!(crush_ai_left, "Teams/Team0/Bot0.bot", "left", 1., 0.);
approach_test!(crush_ai_right, "Teams/Team0/Bot0.bot", "right", -1., 0.);
approach_test!(crush_ai_behind, "Teams/Team0/Bot0.bot", "behind", 0., -1.);
approach_test!(sting_ray_ai_front, "Teams/Team0/Bot1.bot", "front", 0., 1.);
approach_test!(sting_ray_ai_left, "Teams/Team0/Bot1.bot", "left", 1., 0.);
approach_test!(sting_ray_ai_right, "Teams/Team0/Bot1.bot", "right", -1., 0.);
approach_test!(
    sting_ray_ai_behind,
    "Teams/Team0/Bot1.bot",
    "behind",
    0.,
    -1.
);

// Robots built sideways: the original scripts give them a nose of -90 degrees.
approach_test!(lugnut_ai_front, "AI/Team9/Bot1.bot", "front", 0., 1.);
approach_test!(lugnut_ai_left, "AI/Team9/Bot1.bot", "left", 1., 0.);
approach_test!(lugnut_ai_right, "AI/Team9/Bot1.bot", "right", -1., 0.);
approach_test!(lugnut_ai_behind, "AI/Team9/Bot1.bot", "behind", 0., -1.);
approach_test!(tornado_ai_front, "AI/Team13/Bot1.bot", "front", 0., 1.);
approach_test!(tornado_ai_left, "AI/Team13/Bot1.bot", "left", 1., 0.);
approach_test!(tornado_ai_right, "AI/Team13/Bot1.bot", "right", -1., 0.);
approach_test!(tornado_ai_behind, "AI/Team13/Bot1.bot", "behind", 0., -1.);

/// Atom Smasher barely turns towards an opponent almost straight behind it, so
/// its AI keeps deciding that it is stuck. It must still beat the count-out.
#[test]
#[ignore = "requires original robot and garage assets (RA2_GAME_DIR)"]
fn a_stuck_ai_robot_is_not_counted_out() {
    let Duel {
        mut app, target, ..
    } = duel("Teams/Team0/Bot4.bot", Vec2::new(0.28, -0.96));
    let opponent = {
        let mut session = app.world_mut().resource_mut::<Session>();
        // battle::step eliminates a robot without a working control board.
        let document = session.robots[1].document.clone();
        let parts = document.as_ref().unwrap().components.len();
        session.robots[0].document = document;
        session.robots[0].damage.health.parts =
            vec![arena_core::health::PartHealth::new(100., true); parts];
        session.robots[0].bodies[0]
    };
    start_ai(&mut app);
    app.add_systems(FixedUpdate, super::step.after(PhysicsSet::Writeback));
    let second = crate::STEP.recip() as usize;
    for tick in 0..60 * second {
        // The opponent shuffles just enough to stay in the match.
        let shift = Vec3::X * 0.3 * (tick / (4 * second) % 2) as f32;
        app.world_mut()
            .get_mut::<Transform>(opponent)
            .unwrap()
            .translation = target + shift;
        app.update();
        let session = app.world().resource::<Session>();
        assert!(
            !session.counted_out[1],
            "counted out after {} s",
            tick / second
        );
        assert_eq!(session.phase, Phase::Playing);
    }
}

#[test]
#[ignore = "requires original Scout, Sting Ray and garage assets (RA2_GAME_DIR)"]
fn native_ai_robots_approach_and_contact_each_other() {
    let (mut app, _) = native_garage("AI/Team0/Bot0.bot");
    // The owner is embedded in the spawned colliders, so set it before Startup.
    app.world_mut().resource_mut::<Garage>().instance.id = 2;
    app.update();
    let (context, mut placement) = {
        let garage = app.world().resource::<Garage>();
        (garage.context, garage.placement.unwrap())
    };
    let mut opponent = crate::test_assets::robot("Teams/Team0/Bot1.bot");
    assert_eq!(opponent.name.to_ascii_lowercase(), "sting ray");
    opponent.heading += std::f32::consts::PI;
    placement.translation += Vec3::NEG_Z * 5.0;
    let opponent = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  catalog: Res<crate::editor::catalog::Catalog>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                let mut robot = RobotInstance::new(3, context, GarageConfig::default());
                robot.group = Group::GROUP_3;
                robot.placement = Some(placement);
                crate::gameplay::spawn::robot(
                    &mut commands,
                    &mut robot,
                    &opponent,
                    &catalog,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
                .unwrap();
                robot.active = true;
                robot.running = true;
                robot
            },
        )
        .unwrap();
    let scout = std::mem::replace(
        &mut app.world_mut().resource_mut::<Garage>().instance,
        RobotInstance::new(0, context, GarageConfig::default()),
    );
    app.insert_resource(Session {
        context,
        robots: vec![scout, opponent],
        ..default()
    });
    for _ in 0..240 {
        app.update();
    }
    let bodies = {
        let session = app.world().resource::<Session>();
        [
            session.robots[0].bodies.clone(),
            session.robots[1].bodies.clone(),
        ]
    };
    let positions = |world: &World| {
        [
            world.get::<Transform>(bodies[0][0]).unwrap().translation,
            world.get::<Transform>(bodies[1][0]).unwrap().translation,
        ]
    };
    let start = positions(app.world());
    let baseline_damage = {
        let robots = &app.world().resource::<Session>().robots;
        [
            robots[0].damage.health.received,
            robots[1].damage.health.received,
        ]
    };
    let initial_distance = start[0].distance(start[1]);
    let mut closest = initial_distance;
    let mut movement = [0.0_f32; 2];
    let mut contact_ticks = 0;
    let mut attributed_damage = [false; 2];
    app.world_mut().resource_mut::<Session>().phase = Phase::Playing;
    start_ai(&mut app);
    for _ in 0..(crate::STEP.recip() as usize * 10) {
        app.update();
        let current = positions(app.world());
        assert!(
            current.iter().all(|p| p.is_finite()),
            "non-finite robot position"
        );
        closest = closest.min(current[0].distance(current[1]));
        for i in 0..2 {
            movement[i] = movement[i].max(current[i].distance(start[i]));
            attributed_damage[i] |= app.world().resource::<Session>().robots[i]
                .damage
                .health
                .numbers
                .iter()
                .any(|n| n.source == Some(if i == 0 { 3 } else { 2 }));
        }
        let world = app.world();
        let simulation = world.get::<RapierContextSimulation>(context).unwrap();
        let colliders = world.get::<RapierContextColliders>(context).unwrap();
        let rigid_bodies = world.get::<RapierRigidBodySet>(context).unwrap();
        if simulation
            .contact_pairs(colliders, rigid_bodies)
            .any(|pair| {
                pair.has_any_active_contact()
                    && pair
                        .collider1()
                        .zip(pair.collider2())
                        .is_some_and(|(a, b)| {
                            (bodies[0].contains(&a) && bodies[1].contains(&b))
                                || (bodies[0].contains(&b) && bodies[1].contains(&a))
                        })
            })
        {
            contact_ticks += 1;
        }
    }
    let robots = &app.world().resource::<Session>().robots;
    let damage = [
        robots[0].damage.health.received - baseline_damage[0],
        robots[1].damage.health.received - baseline_damage[1],
    ];
    println!(
        "Scout vs Sting Ray: initial={initial_distance:.3} m closest={closest:.3} m movement={movement:?} contact_ticks={contact_ticks} HP_loss={damage:?} opponent_attributed={attributed_damage:?}"
    );
    assert!(
        movement.iter().all(|&m| m > 0.25),
        "both AI robots must move: {movement:?}"
    );
    assert!(
        closest < initial_distance - 0.25,
        "robots did not approach: {initial_distance:.3} -> {closest:.3} m"
    );
    assert!(contact_ticks > 0, "robots did not physically contact");
    assert!(
        attributed_damage.iter().any(|&hit| hit),
        "no damage attributed to the opposing robot: HP loss {damage:?}"
    );
}

#[derive(Resource, Default)]
struct CommandsPerStep(Vec<Vec<arena_core::mechanism::Command>>);

fn held_upside_down(path: &str, seconds: usize) -> (Duel, CommandsPerStep) {
    let mut d = duel(path, Vec2::Y * 2.);
    start_ai(&mut d.app);
    d.app.init_resource::<CommandsPerStep>();
    d.app.add_systems(
        FixedUpdate,
        (|battle: Res<Session>, mut seen: ResMut<CommandsPerStep>| {
            seen.0.push(battle.robots[1].commands.clone());
        })
        .after(ai::act)
        .before(crate::gameplay::drive::motors),
    );
    let roll = Quat::from_axis_angle(d.start.rotation * Vec3::Z, std::f32::consts::PI);
    let bodies = d.app.world().resource::<Session>().robots[1].bodies.clone();
    let lying: Vec<_> = bodies
        .iter()
        .map(|&body| {
            let mut pose = *d.app.world().get::<Transform>(body).unwrap();
            pose.translation =
                d.start.translation + roll * (pose.translation - d.start.translation) + Vec3::Y;
            pose.rotation = roll * pose.rotation;
            pose
        })
        .collect();
    for _ in 0..crate::STEP.recip() as usize * seconds {
        for (&body, &pose) in bodies.iter().zip(&lying) {
            *d.app.world_mut().get_mut::<Transform>(body).unwrap() = pose;
            *d.app.world_mut().get_mut::<Velocity>(body).unwrap() = Velocity::zero();
        }
        d.app.update();
    }
    let seen = d
        .app
        .world_mut()
        .remove_resource::<CommandsPerStep>()
        .unwrap();
    (d, seen)
}

/// `InvertHandler` in the original's Flipper.py, Chopper.py and Poker.py. The opponent is far
/// out of a weapon's reach: these robots strike the floor to get back on their wheels.
#[test]
#[ignore = "requires original computer robots (RA2_GAME_DIR)"]
fn an_upside_down_robot_presses_its_own_weapon_controls_once_a_second() {
    for (path, controls) in [
        ("AI/Team0/Bot0.bot", &["Flip"][..]),
        ("AI/Team0/Bot2.bot", &["Flip"]),
        ("AI/Team1/Bot2.bot", &["Fire"]),
        ("AI/Team0/Bot1.bot", &["Fire"]),
        ("AI/Team2/Bot2.bot", &["LeftPaw", "RightPaw"]),
        ("AI/Team5/Bot1.bot", &["JabLeft", "JabRight"]),
    ] {
        let (d, seen) = held_upside_down(path, 4);
        let name = &d.robot.name;
        for (part, component) in d.robot.components.iter().enumerate() {
            let own = d.robot.bindings.iter().any(|wire| {
                let control = d.robot.controllers.iter().find(|c| {
                    controls.contains(&c.name.trim_start_matches("Name: "))
                        && c.position == wire.controller
                });
                wire.component == part && control.is_some()
            });
            let presses: Vec<_> = (0..seen.0.len())
                .filter(|&t| seen.0[t][part].fire)
                .collect();
            let what = format!("{name}, part {part} ({}): {presses:?}", component.class);
            if !own {
                assert!(presses.is_empty(), "{what}: not one of {controls:?}");
                continue;
            }
            // The script chooses what to do at its first tick, and does it from the second.
            assert_eq!(presses.len(), 4, "{what}");
            assert!((14..=18).contains(&presses[0]), "{what}");
            for pair in presses.windows(2) {
                assert!((118..=130).contains(&(pair[1] - pair[0])), "{what}");
            }
        }
        assert!(
            seen.0
                .iter()
                .flatten()
                .all(|c| c.drive == 0. && c.steer == 0.),
            "{name} lets go of the wheels while it strikes"
        );
    }
}
