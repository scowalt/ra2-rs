use super::{Phase, Session, ai};
use crate::{
    config::GarageConfig,
    frontend::{Navigation, Page},
    gameplay::{RobotBody, RobotInstance, damage::BodyParts, drive},
    garage::{Garage, tests::native_garage},
};
use bevy::ecs::system::RunSystemOnce;
use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

fn start_ai(app: &mut App) {
    app.world_mut().resource_mut::<Navigation>().page = Page::Match;
    app.init_resource::<crate::multiplayer::Multiplayer>()
        .add_systems(FixedUpdate, ai::update.before(drive::motors));
}

/// The control systems of a multiplayer host, in the order the game runs them.
pub(crate) fn start_hosting(app: &mut App) {
    app.world_mut().resource_mut::<Navigation>().page = Page::Match;
    app.add_systems(
        FixedUpdate,
        (crate::multiplayer::world::controls, ai::update)
            .chain()
            .before(drive::motors),
    );
}

#[test]
#[ignore = "requires original Scout and garage assets (RA2_GAME_DIR)"]
fn scout_ai_drives_toward_opponent_headlessly() {
    check_approach("AI/Team0/Bot0.bot", "front", Vec2::new(0., 1.));
}

/// Bridge of Doom with a parked C.R.U.S.H. at `opponent` and a computer robot at `start`.
fn on_the_bridge_arena(path: &str, start: Vec3, opponent: Vec3) -> (App, [Entity; 2]) {
    let (mut app, _) = native_garage(path);
    app.update();
    let arena = crate::content::arenas::load(&crate::test_assets::game_dir())
        .unwrap()
        .into_iter()
        .find(|a| a.key == "bridge")
        .unwrap();
    let garage: Vec<Entity> = app
        .world_mut()
        .query::<(Entity, &Name)>()
        .iter(app.world())
        .filter(|(_, name)| name.as_str() == "Garage walls and floor")
        .map(|(entity, _)| entity)
        .collect();
    for entity in garage {
        app.world_mut().despawn(entity);
    }
    let robots = [("Teams/Team0/Bot0.bot", opponent), (path, start)]
        .map(|(path, at)| (crate::test_assets::robot(path), at));
    let session = app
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
                let loaded = super::arena::spawn(
                    &mut commands,
                    context,
                    true,
                    &arena,
                    &catalog,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
                .unwrap();
                let robots = std::array::from_fn::<_, 2, _>(|i| {
                    let (document, at) = &robots[i];
                    let mut robot =
                        RobotInstance::new(i as u32 + 1, context, GarageConfig::default());
                    robot.group = Group::from_bits_retain(2 << i);
                    let centre = Vec3::new(0., at.y, 0.);
                    robot.placement =
                        Some(Transform::from_translation(*at).looking_at(centre, Vec3::Y));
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
                });
                Session {
                    context,
                    phase: Phase::Playing,
                    robots: robots.into(),
                    arena_state: loaded.state,
                    hazards_runtime: loaded.traps,
                    environment: loaded.entities,
                    ..default()
                }
            },
        )
        .unwrap();
    let bodies = [0, 1].map(|i| session.robots[i].bodies[0]);
    app.insert_resource(session);
    for _ in 0..120 {
        app.update();
    }
    start_ai(&mut app);
    (app, bodies)
}
const PIT: f32 = -1.3;

fn check_bridge_crossing(path: &str) {
    let (mut app, bodies) = on_the_bridge_arena(
        path,
        Vec3::new(8.0, -0.72, -6.5),
        Vec3::new(-7.9, -0.72, 6.4),
    );
    for tick in 0..20 * crate::STEP.recip() as usize {
        app.update();
        let [opponent, me] = bodies.map(|b| app.world().get::<Transform>(b).unwrap().translation);
        assert!(me.y > PIT, "{path} fell off at {me} after {tick} steps");
        if me.distance(opponent) < 2.8 {
            return;
        }
    }
    let end = app.world().get::<Transform>(bodies[1]).unwrap();
    panic!("{path} did not cross: {}", end.translation);
}

macro_rules! bridge_test {
    ($name:ident, $path:literal) => {
        #[test]
        #[ignore = "requires original robots and Bridge of Doom (RA2_GAME_DIR)"]
        fn $name() {
            check_bridge_crossing($path);
        }
    };
}
bridge_test!(scout_crosses_the_bridge, "AI/Team0/Bot0.bot");
// Its wedge scrapes the floor and used to jam under the ramp.
bridge_test!(flapjack_crosses_the_bridge, "AI/Team8/Bot0.bot");
bridge_test!(razor_crosses_the_bridge, "AI/Team10/Bot1.bot");

#[test]
#[ignore = "requires original robots and Bridge of Doom (RA2_GAME_DIR)"]
fn scout_leaves_the_pit_and_drives_onto_the_bridge() {
    let (mut app, bodies) = on_the_bridge_arena(
        "AI/Team0/Bot0.bot",
        Vec3::new(0.0, -2.23, 3.0),
        Vec3::new(0.0, -0.18, 0.0),
    );
    let mut last = Vec3::ZERO;
    for _ in 0..40 * crate::STEP.recip() as usize {
        app.update();
        last = app.world().get::<Transform>(bodies[1]).unwrap().translation;
        if last.x.abs() < 3.0 && last.z.abs() < 2.6 && last.y > -0.5 {
            return;
        }
    }
    panic!("Scout did not reach the bridge: {last}");
}

/// The player stands beside a flame corner or in it. A robot that comes out of the
/// pit has to attack, and must not stop between the flames and the edge. The count-out
/// begins to show after 5 s; a robot that is stuck has to be free soon after that.
fn check_attack_at_the_flames(path: &str, opponent: Vec2) {
    let (mut app, bodies) = on_the_bridge_arena(
        path,
        Vec3::new(0.0, -2.23, 3.0),
        Vec3::new(opponent.x, -0.72, opponent.y),
    );
    let second = crate::STEP.recip() as usize;
    let (mut anchor, mut since, mut touched) = (Vec3::ZERO, 0, false);
    for tick in 0..35 * second {
        app.world_mut().resource_mut::<Session>().immobility[0] = default();
        app.update();
        let [player, me] = bodies.map(|b| app.world().get::<Transform>(b).unwrap().translation);
        let close = me.distance(player) < 2.6;
        touched |= close;
        // Pushing against the player is no standstill.
        if close || me.distance(anchor) > 0.3 {
            (anchor, since) = (me, tick);
        }
        assert!(
            tick - since < 9 * second,
            "{path} stands still at {me} after {} s",
            tick / second
        );
    }
    assert!(touched, "{path} never reached the player");
}

#[test]
#[ignore = "requires original robots and Bridge of Doom (RA2_GAME_DIR)"]
fn sabertooth_attacks_a_player_beside_the_flames() {
    check_attack_at_the_flames("AI/Team1/Bot1.bot", Vec2::new(4.5, 9.0));
}
#[test]
#[ignore = "requires original robots and Bridge of Doom (RA2_GAME_DIR)"]
fn sabertooth_attacks_a_player_in_the_flames() {
    check_attack_at_the_flames("AI/Team1/Bot1.bot", Vec2::new(6.7, 11.5));
}
// In this fight one of its wheels ends up over the edge of the pit.
#[test]
#[ignore = "requires original robots and Bridge of Doom (RA2_GAME_DIR)"]
fn stinger_frees_itself_from_the_edge_of_the_pit() {
    check_attack_at_the_flames("AI/Team13/Bot0.bot", Vec2::new(4.5, -9.0));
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
