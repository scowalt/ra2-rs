//! SmartZones and powered parts from the original CFZ/GMF on original robots.
use super::*;
use crate::{
    battle::{Phase, Session},
    config::GarageConfig,
    device_check::{fit, hover_robot},
    editor::catalog::Catalog,
    garage::{Garage, tests::garage_with},
    test_assets,
};
use arena_core::{device::*, smart_zone};
use bevy::ecs::system::RunSystemOnce;

const SECOND: usize = 120;
fn catalog() -> Catalog {
    Catalog::load(&test_assets::game_dir(), &mut Default::default()).unwrap()
}
fn run(app: &mut App, steps: usize) {
    for _ in 0..steps {
        app.update();
    }
}
/// Two robots facing each other, `gap` metres between their starting points.
/// The first one is robot 1, at the garage start, looking along -Z.
fn duel(first: RobotDefinition, second: RobotDefinition, gap: f32) -> App {
    duel_as([1, 2], first, second, gap)
}
/// The person drives robot 1 and the computer robot 2, whichever of them stands first.
fn duel_as(ids: [u32; 2], first: RobotDefinition, second: RobotDefinition, gap: f32) -> App {
    let mut app = garage_with(first);
    app.world_mut().resource_mut::<Garage>().instance.id = ids[0];
    app.update();
    let (context, mut placement) = {
        let g = app.world().resource::<Garage>();
        (g.context, g.placement.unwrap())
    };
    placement.translation += Vec3::NEG_Z * gap;
    placement.rotation = Quat::from_rotation_y(std::f32::consts::PI);
    let opponent = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  catalog: Res<Catalog>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                let mut robot = RobotInstance::new(ids[1], context, GarageConfig::default());
                robot.group = Group::GROUP_3;
                robot.placement = Some(placement);
                spawn::robot(
                    &mut commands,
                    &mut robot,
                    &second,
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
    let first = std::mem::replace(
        &mut app.world_mut().resource_mut::<Garage>().instance,
        RobotInstance::new(0, context, GarageConfig::default()),
    );
    app.insert_resource(Session {
        context,
        phase: Phase::Playing,
        robots: vec![first, opponent],
        ..default()
    });
    run(&mut app, SECOND);
    app
}
fn robot(app: &App, index: usize) -> &RobotInstance {
    &app.world().resource::<Session>().robots[index]
}
fn root(app: &App, index: usize) -> Transform {
    *app.world()
        .get::<Transform>(robot(app, index).bodies[0])
        .unwrap()
}
fn velocity(app: &App, index: usize) -> Vec3 {
    app.world()
        .get::<Velocity>(robot(app, index).bodies[0])
        .unwrap()
        .linear
}
/// Moves a whole assembly without changing its pose.
fn shift(app: &mut App, index: usize, by: Vec3) {
    for body in robot(app, index).bodies.clone() {
        app.world_mut()
            .get_mut::<Transform>(body)
            .unwrap()
            .translation += by;
        *app.world_mut().get_mut::<Velocity>(body).unwrap() = Velocity::zero();
    }
}
fn command(app: &mut App, component: usize, command: Command) {
    app.world_mut().resource_mut::<Session>().robots[0].commands[component] = command;
}
const HOLD: Command = Command {
    drive: 1.,
    steer: 0.,
    fire: false,
};
const FIRE: Command = Command {
    drive: 0.,
    steer: 0.,
    fire: true,
};
/// A stock robot with one experimental part on its roof, pointing at its nose.
fn armed(path: &str, part: &str) -> (RobotDefinition, usize) {
    let catalog = catalog();
    let mut robot = test_assets::robot(path);
    let index = crate::device_check::arm(&mut robot, &catalog, part);
    (robot, index)
}
fn hp(app: &App, index: usize) -> f32 {
    robot(app, index).damage.health.received
}
fn reserves(app: &App) -> [f32; 2] {
    let rig = robot(app, 0).rig.as_ref().unwrap();
    [rig.electrical.remaining, rig.pneumatic.remaining]
}
const TARGET: &str = "AI/Team2/Bot0.bot";

#[test]
#[ignore = "requires original robots and AI scripts (RA2_GAME_DIR)"]
fn stock_zones_press_the_controls_of_the_original_scripts() {
    let catalog = catalog();
    let root = test_assets::game_dir();
    let mut files = vec![];
    crate::content::scan(&root, &mut files).unwrap();
    files.sort();
    let mut table = std::collections::BTreeMap::new();
    for path in files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("bot")))
    {
        let robot = ra2_formats::bot::decode(&std::fs::read(path).unwrap()).unwrap();
        for part in &robot.components {
            if part.class != "SmartZone" {
                continue;
            }
            let zone = &part.settings["zone"];
            let inputs =
                smart_zone::resolve(&robot, catalog.ai_scripts.triggers(&robot.name, zone));
            let controls: Vec<_> = inputs
                .iter()
                .map(|&(c, _)| {
                    robot.controllers[c]
                        .name
                        .trim_start_matches("Name: ")
                        .to_string()
                })
                .collect();
            let presses = smart_zone::press(&robot, &inputs);
            let parts: Vec<_> = presses
                .iter()
                .enumerate()
                .filter(|(_, c)| c.fire || c.drive != 0. || c.steer != 0.)
                .map(|(i, c)| {
                    format!(
                        "{} {}",
                        robot.components[i].class,
                        if c.fire { "fires" } else { "runs" }
                    )
                })
                .collect();
            println!(
                "ZONE | {} | {zone} | {} | {}",
                robot.name,
                controls.join(" + "),
                parts.join(", ")
            );
            assert_eq!(controls.is_empty(), parts.is_empty(), "{}", robot.name);
            table.insert(robot.name.clone(), controls);
        }
    }
    let fire = [
        "ALARM",
        "MiniBerg",
        "Iceberg",
        "Mud Runner",
        "Stinger",
        "DEADBEAT",
        "Raptor",
        "Grog, The Warrior",
        "Wide Load",
        "Flame Chopper",
        "Bushido",
        "JACKPOT!",
    ];
    let flip = [
        "Scout",
        "Sentinel",
        "BackSlash",
        "FlapJack",
        "Hanky Panky",
        "EMERGENCY",
    ];
    // These turn the whole robot, or have no control that the scripts know.
    let nothing = [
        "Forkie",
        "Atom Smasher",
        "Little Metal Friend",
        "SaberTooth",
        "Arc Pounder",
    ];
    for (names, controls) in [
        (&fire[..], &["Fire"][..]),
        (&flip, &["Flip"]),
        (&nothing, &[]),
        (&["BEAR"], &["LeftPaw", "RightPaw"]),
        (&["The Boxer"], &["JabLeft", "JabRight"]),
    ] {
        for name in names {
            assert_eq!(
                table
                    .get(*name)
                    .unwrap_or_else(|| panic!("no zone on {name}")),
                controls,
                "{name}"
            );
        }
    }
}

/// Puts the opponent's hull into the first zone of robot 1, or far away.
fn enter_zone(app: &mut App, inside: bool) {
    let target = if inside {
        root(app, 0).translation + root(app, 0).rotation * zone_side(app) * 1.5
    } else {
        root(app, 0).translation + root(app, 0).rotation * zone_side(app) * 6.
    };
    let by = (target - root(app, 1).translation).with_y(0.);
    shift(app, 1, by);
}
/// Horizontal direction from the hull to its zone.
fn zone_side(app: &App) -> Vec3 {
    let r = robot(app, 0);
    r.zones[0].center().with_y(0.).normalize()
}
fn striking(app: &App) -> bool {
    robot(app, 0).states.iter().any(|s| s.burst_time > 0.)
}

#[test]
#[ignore = "requires original robots and garage (RA2_GAME_DIR)"]
fn hammer_strikes_only_while_an_opponent_is_in_its_zone() {
    let mut app = duel_as(
        [2, 1],
        test_assets::robot("AI/Team13/Bot2.bot"),
        test_assets::robot(TARGET),
        5.,
    );
    enter_zone(&mut app, false);
    run(&mut app, SECOND);
    assert!(!robot(&app, 0).zones[0].occupied);
    assert!(!striking(&app), "the hammer fired at nobody");
    let before = hp(&app, 1);
    let mut strikes = 0;
    let mut seen = 0;
    let mut active = false;
    for _ in 0..10 * SECOND {
        enter_zone(&mut app, true);
        app.update();
        strikes += usize::from(striking(&app) && !active);
        active = striking(&app);
        seen += usize::from(robot(&app, 0).zones[0].occupied);
    }
    println!(
        "ZONE HAMMER: {strikes} strikes in 10 s, {:.0} HP",
        hp(&app, 1) - before
    );
    // Each blow makes the robot hop, which lifts the zone off the opponent for a moment.
    assert!(seen > 5 * SECOND, "in the zone for {seen} of 1200 steps");
    assert!(strikes >= 2, "it must fire again after returning");
    assert!(hp(&app, 1) > before, "the hammer hit nothing");
    enter_zone(&mut app, false);
    app.update();
    let r = robot(&app, 0);
    assert!(!r.zones[0].occupied && r.automatic.is_empty());
    run(&mut app, 8 * SECOND);
    assert!(!striking(&app), "the control stayed pressed");
}

#[test]
#[ignore = "requires original robots and garage (RA2_GAME_DIR)"]
fn zones_ignore_teammates_dead_robots_and_need_a_control_board() {
    let mut app = duel_as(
        [2, 1],
        test_assets::robot("AI/Team13/Bot2.bot"),
        test_assets::robot(TARGET),
        5.,
    );
    let occupied = |app: &mut App| {
        enter_zone(app, true);
        app.update();
        app.update();
        robot(app, 0).zones[0].occupied
    };
    assert!(occupied(&mut app));
    app.world_mut().resource_mut::<Session>().mode = arena_core::match_rules::Mode::Teams;
    assert!(!occupied(&mut app), "slots 1 and 2 are one team");
    app.world_mut().resource_mut::<Session>().mode = arena_core::match_rules::Mode::BattleRoyal;
    app.world_mut().resource_mut::<Session>().robots[1].running = false;
    assert!(!occupied(&mut app), "a defeated robot is not a target");
    app.world_mut().resource_mut::<Session>().robots[1].running = true;
    assert!(occupied(&mut app));
    let board = robot(&app, 0)
        .document
        .as_ref()
        .unwrap()
        .components
        .iter()
        .position(|c| c.class == "ControlBoard")
        .unwrap();
    app.world_mut().resource_mut::<Session>().robots[0]
        .damage
        .health
        .parts[board]
        .current = 0.;
    assert!(!occupied(&mut app), "no control board, no reaction");
}

#[test]
#[ignore = "requires original robots and garage (RA2_GAME_DIR)"]
fn zones_do_nothing_for_a_robot_that_a_person_drives() {
    let mut app = duel(
        test_assets::robot("AI/Team13/Bot2.bot"),
        test_assets::robot(TARGET),
        5.,
    );
    for _ in 0..3 * SECOND {
        enter_zone(&mut app, true);
        app.update();
        let r = robot(&app, 0);
        assert!(!r.zones[0].occupied && r.automatic.is_empty() && !striking(&app));
    }
}

#[test]
#[ignore = "requires the Cassius and Firestorm packs in RA2_GAME_DIR"]
fn community_zones_never_guess_flip_and_manual_fire_still_works() {
    for (name, key) in [("Cassius", 28), ("Firestorm", 57)] {
        let bot = test_assets::robot(&format!("Robot Designs/{name}.bot"));
        let mut app = duel_as([2, 1], bot.clone(), test_assets::robot(TARGET), 5.);
        enter_zone(&mut app, true);
        app.update();
        let r = robot(&app, 0);
        assert!(r.zones.iter().any(|z| z.occupied), "{name}");
        assert!(
            !r.automatic.iter().any(|c| c.fire) && !striking(&app),
            "{name}"
        );
        println!("{name} | computer | sensor fire: {}", striking(&app));

        let mut app = duel(bot, test_assets::robot(TARGET), 5.);
        enter_zone(&mut app, true);
        app.update();
        assert!(!striking(&app), "{name}");
        println!("{name} | player | sensor fire: {}", striking(&app));
        let mut session = app.world_mut().resource_mut::<Session>();
        let r = &mut session.robots[0];
        let doc = r.document.as_ref().unwrap();
        let samples: Vec<_> = doc
            .controllers
            .iter()
            .map(|c| {
                c.keys
                    .iter()
                    .map(|k| f32::from(k[k.len() - 2] == key))
                    .collect()
            })
            .collect();
        r.commands = r.controls.evaluate(doc, &samples);
        app.update();
        assert!(striking(&app), "{name}");
        println!("{name} | player | manual fire: {}", striking(&app));
    }
}

#[test]
#[ignore = "requires original robots and garage (RA2_GAME_DIR)"]
fn only_the_host_can_trigger_a_scripted_zone_and_only_for_computer_drivers() {
    let mut app = duel_as(
        [2, 1],
        test_assets::robot("AI/Team13/Bot2.bot"),
        test_assets::robot(TARGET),
        5.,
    );
    let mut session = app.world_mut().resource_mut::<Session>();
    session.network = true;
    session.authority = false;
    enter_zone(&mut app, true);
    app.update();
    assert!(!striking(&app), "a guest cannot decide to fire");

    app.init_resource::<crate::multiplayer::Multiplayer>();
    app.world_mut()
        .resource_mut::<crate::multiplayer::Multiplayer>()
        .host = true;
    app.world_mut().resource_mut::<Session>().authority = true;
    enter_zone(&mut app, true);
    app.update();
    assert!(!striking(&app), "a network player owns the second slot");

    app.world_mut().resource_mut::<Session>().network = false;
    enter_zone(&mut app, true);
    app.update();
    assert!(
        striking(&app),
        "the computer drives the second robot offline"
    );
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn flamethrower_burns_the_opponent_for_credit_and_drains_both_supplies() {
    let (robot_, flame) = armed(TARGET, "Components\\flamethrower.txt");
    let mut app = duel(robot_, test_assets::robot(TARGET), 2.4);
    let (before, supply) = (hp(&app, 1), reserves(&app));
    run(&mut app, SECOND);
    assert_eq!(hp(&app, 1), before, "an idle flamethrower burns nothing");
    for _ in 0..2 * SECOND {
        command(&mut app, flame, HOLD);
        app.update();
    }
    let burnt = hp(&app, 1) - before;
    let used = [0, 1].map(|i| supply[i] - reserves(&app)[i]);
    println!(
        "FLAME: {:.1} HP/s, used electricity/air {used:?} in 2 s",
        burnt / 2.
    );
    assert!((100. ..=210.).contains(&burnt), "{burnt}");
    assert!(used.iter().all(|u| (150. ..=260.).contains(u)), "{used:?}");
    let r = robot(&app, 1);
    assert!(r.damage.health.numbers.iter().all(|n| n.source == Some(1)));
    let shooter = robot(&app, 0).bodies[0];
    assert!(r.damage.impacts.iter().any(|i| i.0 == shooter));
    let fire = Some(arena_core::effects::Mark::Fire);
    assert!(r.damage.strikes.iter().any(|s| s.mark == fire));
    // Nothing without air, and nothing beyond the reach of the flame.
    app.world_mut().resource_mut::<Session>().robots[0]
        .rig
        .as_mut()
        .unwrap()
        .pneumatic
        .remaining = 0.;
    let before = hp(&app, 1);
    for _ in 0..SECOND {
        command(&mut app, flame, HOLD);
        app.update();
    }
    assert_eq!(hp(&app, 1), before, "no air, no flame");
    app.world_mut().resource_mut::<Session>().robots[0]
        .rig
        .as_mut()
        .unwrap()
        .pneumatic
        .refill();
    shift(&mut app, 1, Vec3::NEG_Z * 3.);
    run(&mut app, SECOND / 2);
    let before = hp(&app, 1);
    for _ in 0..SECOND {
        command(&mut app, flame, HOLD);
        app.update();
    }
    assert_eq!(hp(&app, 1), before, "the opponent is out of reach");
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn a_wall_and_a_broken_part_stop_the_flame() {
    let (robot_, flame) = armed(TARGET, "Components\\flamethrower.txt");
    let mut app = duel(robot_, test_assets::robot(TARGET), 2.8);
    let context = robot(&app, 0).context;
    let middle = (root(&app, 0).translation + root(&app, 1).translation) * 0.5;
    let wall = app
        .world_mut()
        .spawn((
            RigidBody::Fixed,
            Collider::cuboid(3., 3., 0.02),
            Transform::from_translation(middle),
            // Only rays meet this wall.
            CollisionGroups::new(Group::GROUP_20, Group::GROUP_20),
            RapierContextEntityLink(context),
        ))
        .id();
    let burn = |app: &mut App| {
        let before = hp(app, 1);
        for _ in 0..SECOND {
            command(app, flame, HOLD);
            app.update();
        }
        hp(app, 1) - before
    };
    assert_eq!(burn(&mut app), 0., "the wall must stop the flame");
    app.world_mut().despawn(wall);
    assert!(burn(&mut app) > 0.);
    let mut session = app.world_mut().resource_mut::<Session>();
    let damage = &mut session.robots[0].damage;
    // Only a flamethrower that another part carries can break off.
    damage.health.parts[flame].fixed = false;
    damage.pending.push((flame, 10000., Vec3::ZERO, None));
    run(&mut app, 2);
    assert_eq!(burn(&mut app), 0., "a detached flamethrower still burns");
    assert_eq!(robot(&app, 0).devices[0].state.output, 0.);
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn cannon_hits_recoils_scores_and_reuses_one_ball() {
    let (robot_, cannon) = armed(TARGET, "Components\\cannon1.txt");
    let mut app = duel(robot_, test_assets::robot(TARGET), 4.);
    let ball = robot(&app, 0).devices[0]
        .ball
        .expect("the original has a ball");
    assert_eq!(robot(&app, 0).damage.fragments, [ball]);
    let parked = app.world().get::<Transform>(ball).unwrap().translation;
    assert!(parked.y < -900.);
    let (before, own, supply) = (hp(&app, 1), hp(&app, 0), reserves(&app));
    command(&mut app, cannon, FIRE);
    let (mut speed, mut recoil) = (0_f32, 0_f32);
    for _ in 0..SECOND {
        app.update();
        speed = speed.max(app.world().get::<Velocity>(ball).unwrap().linear.length());
        recoil = recoil.max(velocity(&app, 0).z);
    }
    let damage = hp(&app, 1) - before;
    let mass = 1.
        / robot(&app, 0)
            .damage
            .connected_properties()
            .effective_inv_mass
            .x;
    println!(
        "CANNON: ball {speed:.1} m/s, recoil {recoil:.2} m/s on {mass:.0} kg, damage {damage:.0} HP, own damage {:.0} HP, air {:.0}",
        hp(&app, 0) - own,
        supply[1] - reserves(&app)[1]
    );
    assert!((speed - BALL_SPEED).abs() < 2.);
    assert!(damage > 20., "the ball did not hurt: {damage}");
    assert!(recoil > 0.5, "no recoil: {recoil}");
    let r = robot(&app, 1);
    assert!(r.damage.health.numbers.iter().any(|n| n.source == Some(1)));
    assert!(r.damage.impacts.iter().any(|i| i.0 == ball));
    assert_eq!(hp(&app, 0), own, "the ball hit its own robot");
    // Holding does nothing; the ball comes back for the next shot.
    for _ in 0..5 * SECOND {
        command(&mut app, cannon, HOLD);
        app.update();
    }
    assert!(!robot(&app, 0).devices[0].flying());
    assert!(app.world().get::<Transform>(ball).unwrap().translation.y < -900.);
    command(&mut app, cannon, FIRE);
    run(&mut app, 3);
    assert!(robot(&app, 0).devices[0].flying());
    assert_eq!(robot(&app, 0).damage.fragments, [ball]);
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn worn_parts_work_at_half_output_and_waste_no_air_per_shot() {
    // Output or shots in two seconds, and air used, with the part worn by hull hits.
    let measure = |part: &str, press: Command, worn: bool| {
        let (shooter, index) = armed(TARGET, part);
        let mut app = duel(shooter, test_assets::robot(TARGET), 5.);
        let mut session = app.world_mut().resource_mut::<Session>();
        let health = &mut session.robots[0].damage.health.parts[index];
        health.internal = if worn { health.maximum } else { 0. };
        let air = reserves(&app)[1];
        let (mut work, mut shots) = (0., 0);
        for _ in 0..6 * SECOND {
            command(&mut app, index, press);
            app.update();
            let state = &robot(&app, 0).devices[0].state;
            work += state.output;
            shots += usize::from(state.shot);
        }
        (work, shots, air - reserves(&app)[1])
    };
    let [new, worn] = [false, true].map(|w| measure("components\\flamethrower.txt", HOLD, w).0);
    assert!((worn / new - 0.5).abs() < 0.02, "flame {worn} of {new}");
    let [(_, new, new_air), (_, worn, worn_air)] =
        [false, true].map(|w| measure("components\\cannon1.txt", FIRE, w));
    println!("WORN CANNON: {worn} shots, {worn_air} air; new {new} shots, {new_air} air");
    assert!(worn < new && worn >= new / 2, "{worn} of {new} shots");
    let refill = |air: f32, shots: usize| air / shots as f32;
    assert!((refill(worn_air, worn) / refill(new_air, new) - 1.).abs() < 0.2);
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn parts_lost_in_an_earlier_event_round_stay_dead() {
    let (robot_, cannon) = armed("AI/Team13/Bot2.bot", "Components\\cannon1.txt");
    let zone = robot_
        .components
        .iter()
        .position(|c| c.class == "SmartZone")
        .unwrap();
    let mut app = garage_with(robot_);
    run(&mut app, 2);
    // Carry the losses into a new spawn, as the next round does.
    app.world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  mut garage: ResMut<Garage>,
                  catalog: Res<Catalog>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                for part in [cannon, zone] {
                    garage.damage.health.parts[part].current = 0.;
                }
                let document = garage.document.clone().unwrap();
                garage.wear = garage.worn();
                garage.clear(&mut commands);
                spawn::robot(
                    &mut commands,
                    &mut garage,
                    &document,
                    &catalog,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
                .unwrap();
                garage.active = true;
                garage.running = true;
            },
        )
        .unwrap();
    let position = garage_root(&app).0.translation;
    let context = app.world().resource::<Garage>().context;
    app.world_mut().spawn((
        RigidBody::Dynamic,
        Collider::ball(3.),
        GravityScale(0.),
        CollisionGroups::new(Group::NONE, Group::NONE),
        Transform::from_translation(position),
        RapierContextEntityLink(context),
    ));
    drive_garage(&mut app, cannon, FIRE, SECOND);
    let garage = app.world().resource::<Garage>();
    assert!(
        garage.damage.fragments.is_empty(),
        "a ball without a cannon"
    );
    let device = &garage.devices[0];
    assert!(device.ball.is_none() && !device.state.shot && device.shots == 0);
    assert_eq!(device.shown, 0.);
    assert!(garage_root(&app).0.is_finite());
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn point_blank_cannon_shot_still_hurts() {
    let (robot_, cannon) = armed(TARGET, "Components\\cannon1.txt");
    let mut app = duel(robot_, test_assets::robot(TARGET), 3.);
    // Slide the opponent until the barrel almost touches it.
    let device = robot(&app, 0).rig.as_ref().unwrap().devices[0].clone();
    let distance = move |app: &mut App| {
        let muzzle = root(app, 0).transform_point(device.outlet);
        app.world_mut()
            .run_system_once(move |s: Res<Session>, poses: Query<&Transform>| {
                devices::nearest_solid(s.robots[1..].iter(), &poses, muzzle, Vec3::NEG_Z, 9.)
                    .map(|(_, _, p)| p.distance(muzzle))
            })
            .unwrap()
            .expect("the cannon must aim at the opponent")
    };
    let gap = distance(&mut app);
    shift(&mut app, 1, Vec3::Z * (gap - 0.16));
    println!(
        "CANNON POINT BLANK: {gap:.2} -> {:.2} m",
        distance(&mut app)
    );
    let before = hp(&app, 1);
    command(&mut app, cannon, FIRE);
    run(&mut app, SECOND / 2);
    let damage = hp(&app, 1) - before;
    println!("CANNON POINT BLANK: {damage:.0} HP");
    assert!(damage > 20., "{damage}");
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn a_cannon_against_a_wall_does_not_shoot_through_it() {
    // The ball waits 0.19 m in front of the solid barrel, so a barrel that touches a
    // wall has the resting ball inside or behind it.
    for behind in [-0.1, 0.05, 0.17] {
        let (robot_, cannon) = armed(TARGET, "Components\\cannon1.txt");
        let mut app = garage_with(robot_);
        run(&mut app, SECOND);
        let g = app.world().resource::<Garage>();
        let device = g.rig.as_ref().unwrap().devices[0].clone();
        let bodies = g.bodies.clone();
        let ball = g.devices[0].ball.unwrap();
        let pose = garage_root(&app).0;
        let axis = pose.rotation * device.axis;
        let middle = pose.transform_point(device.outlet) - axis * device.depth;
        let wall = app
            .world_mut()
            .query::<(&Name, &Collider)>()
            .iter(app.world())
            .find(|(name, _)| name.as_str() == "Garage walls and floor")
            .unwrap()
            .1
            .cast_ray(Vec3::ZERO, Quat::IDENTITY, middle, axis, 100., false)
            .expect("the garage has walls");
        for body in bodies {
            let mut world = app.world_mut().entity_mut(body);
            world.get_mut::<Transform>().unwrap().translation +=
                axis * (wall - device.depth + behind);
            *world.get_mut::<Velocity>().unwrap() = Velocity::zero();
        }
        drive_garage(&mut app, cannon, FIRE, 1);
        assert!(app.world().resource::<Garage>().devices[0].flying());
        let mut furthest = f32::MIN;
        for _ in 0..SECOND {
            app.update();
            let at = app.world().get::<Transform>(ball).unwrap().translation;
            furthest = furthest.max((at - middle).dot(axis) - wall);
        }
        println!(
            "CANNON AT WALL {behind}: ball's centre came within {:.3} m",
            -furthest
        );
        assert!(furthest < 0., "the ball passed the wall by {furthest}");
    }
}

fn hover_app(center: bool) -> (App, usize) {
    let (robot, engine) = hover_robot(&catalog(), center);
    let mut app = garage_with(robot);
    run(&mut app, 3 * SECOND);
    (app, engine)
}
fn garage_root(app: &App) -> (Transform, Velocity) {
    let body = app.world().resource::<Garage>().bodies[0];
    (
        *app.world().get::<Transform>(body).unwrap(),
        *app.world().get::<Velocity>(body).unwrap(),
    )
}
/// Clearance under the engine's outlet.
fn clearance(app: &App) -> f32 {
    let g = app.world().resource::<Garage>();
    let floor = g.placement.unwrap().translation.y;
    let spec = &g.rig.as_ref().unwrap().devices[0];
    garage_root(app).0.transform_point(spec.outlet).y - floor
}
fn drive_garage(app: &mut App, component: usize, command: Command, steps: usize) {
    for _ in 0..steps {
        app.world_mut().resource_mut::<Garage>().commands[component] = command;
        app.update();
    }
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn hovercraft_lifts_drives_turns_and_falls_without_air() {
    for center in [true, false] {
        let (mut app, engine) = hover_app(center);
        let height = clearance(&app);
        let level = (garage_root(&app).0.rotation * Vec3::Y).y;
        println!("HOVER center={center}: clearance {height:.3} m, up {level:.4}");
        assert!((height - HOVER_HEIGHT).abs() < 0.08, "{height}");
        assert!(level > 0.99, "it leans: {level}");
        let start = garage_root(&app).0;
        let forward = Command {
            drive: 1.,
            ..default()
        };
        drive_garage(&mut app, engine, forward, SECOND);
        let (end, motion) = garage_root(&app);
        let travel = (end.translation - start.translation).dot(start.rotation * Vec3::NEG_Z);
        println!(
            "HOVER: {travel:.2} m forward in 1 s, {:.2} m/s",
            motion.linear.length()
        );
        assert!(travel > 1., "{travel}");
        let left = Command {
            steer: 1.,
            ..default()
        };
        drive_garage(&mut app, engine, default(), 2 * SECOND);
        drive_garage(&mut app, engine, left, SECOND);
        let spin = garage_root(&app).1.angular.y;
        println!("HOVER: turns left at {spin:.2} rad/s");
        assert!((1.5..=HOVER_TURN_SPEED + 0.2).contains(&spin), "{spin}");
        let mut g = app.world_mut().resource_mut::<Garage>();
        assert!(g.rig.as_ref().unwrap().pneumatic.fraction() < 1.);
        g.rig.as_mut().unwrap().pneumatic.remaining = 0.;
        run(&mut app, 2 * SECOND);
        assert!(clearance(&app) < 0.15, "it floats without air");
    }
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn magnet_pulls_metal_with_an_equal_reaction_and_ignores_plastic() {
    let (robot_, magnet) = armed(TARGET, "Components\\magnet.txt");
    let mut plastic = hover_robot(&catalog(), true).0;
    plastic.chassis.armour = 0;
    plastic.components.truncate(1);
    // Both robots hang in the air: only the magnet acts horizontally.
    let mut app = duel(robot_.clone(), test_assets::robot(TARGET), 3.4);
    let raise = |app: &mut App| {
        for i in 0..2 {
            shift(app, i, Vec3::Y * 3.);
        }
    };
    raise(&mut app);
    let supply = reserves(&app);
    for _ in 0..30 {
        command(&mut app, magnet, HOLD);
        app.update();
    }
    let momentum = |app: &App, i: usize| {
        let world = app.world();
        robot(app, i)
            .bodies
            .iter()
            .filter_map(|e| {
                let mass = world.get::<ReadMassProperties>(*e)?.get().mass;
                Some(world.get::<Velocity>(*e)?.linear * mass)
            })
            .sum::<Vec3>()
            .with_y(0.)
    };
    let (own, other) = (momentum(&app, 0), momentum(&app, 1));
    println!(
        "MAGNET: impulse {:.0} N s in 0.25 s ({:.0} N), sum {:.2}, electricity {:.0}",
        other.length(),
        other.length() / 0.25,
        (own + other).length(),
        supply[0] - reserves(&app)[0]
    );
    assert!(other.z > 20., "no pull toward the magnet: {other:?}");
    assert!((own + other).length() < other.length() * 0.05);
    assert!(supply[0] - reserves(&app)[0] > 100.);
    let mut app = duel(robot_, plastic, 3.4);
    raise(&mut app);
    for _ in 0..30 {
        command(&mut app, magnet, HOLD);
        app.update();
    }
    assert!(momentum(&app, 1).length() < 0.1, "plastic is not metal");
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn magnet_drags_a_standing_opponent() {
    let (robot_, magnet) = armed(TARGET, "Components\\magnet.txt");
    let mut app = duel(robot_, test_assets::robot(TARGET), 3.4);
    let gap = |app: &App| root(app, 0).translation.distance(root(app, 1).translation);
    let start = gap(&app);
    for _ in 0..2 * SECOND {
        command(&mut app, magnet, HOLD);
        app.update();
    }
    println!("MAGNET: gap {start:.2} -> {:.2} m in 2 s", gap(&app));
    assert!(gap(&app) < start - 0.5);
}

#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn a_zone_fires_the_experimental_part_wired_to_it() {
    let catalog = catalog();
    let mut robot_ = test_assets::robot("AI/Team13/Bot2.bot");
    let flame = crate::device_check::arm(&mut robot_, &catalog, "Components\\flamethrower.txt");
    let fire = robot_
        .controllers
        .iter()
        .find(|c| c.name.ends_with("Fire"))
        .unwrap()
        .position;
    robot_.bindings.push(arena_core::robot::ControlBinding {
        component: flame,
        action: "Fire burst".into(),
        controller: fire,
        key: 0,
    });
    let mut app = duel_as([2, 1], robot_, test_assets::robot(TARGET), 5.);
    enter_zone(&mut app, true);
    run(&mut app, 3);
    assert_eq!(robot(&app, 0).devices[0].state.output, 1.);
    enter_zone(&mut app, false);
    run(&mut app, SECOND);
    assert_eq!(robot(&app, 0).devices[0].state.output, 0.);
}

/// RA2_GAME_DIR must be an installation with the community parts and robots.
#[test]
#[ignore = "requires community robots with these parts in RA2_GAME_DIR"]
fn community_robots_use_their_experimental_parts() {
    let root = test_assets::game_dir();
    let catalog = catalog();
    for (file, kind) in [
        ("Robot Designs/Solar Flare.bot", DeviceKind::Flamethrower),
        ("AI/Team16/Bot1.bot", DeviceKind::Flamethrower),
        ("AI/Team125/Bot2.bot", DeviceKind::Cannon),
        ("AI/Team72/Bot0.bot", DeviceKind::Hovercraft),
    ] {
        assert!(root.join(file).is_file(), "{file}");
        let mut document = test_assets::robot(file);
        let name = document.name.clone();
        if let Err(e) = catalog.freeze(&document) {
            // A mod over another base game: some parts lack the mounts that it expects.
            println!("COMMUNITY {name}: {e}; only complete parts on the hull are kept");
            let mounts = |c: &arena_core::robot::RobotComponent| {
                let key = ra2_formats::components::normalize(&c.definition);
                catalog.components.get(&key).is_some_and(|a| {
                    a.model.attachments.iter().any(|a| {
                        a.properties.get("id").and_then(|i| i.parse().ok()) == Some(c.own_mount)
                    })
                })
            };
            document.bindings.clear();
            document
                .components
                .retain(|c| c.parent.is_none() || c.parent == Some(0) && mounts(c));
        }
        let mut app = garage_with(document);
        run(&mut app, 3 * SECOND);
        let g = app.world().resource::<Garage>();
        let rig = g.rig.as_ref().unwrap();
        println!(
            "COMMUNITY {name}: {:?}, balls {}, air {:.0}/{:.0}",
            rig.devices.iter().map(|d| d.kind).collect::<Vec<_>>(),
            g.devices.iter().filter(|d| d.ball.is_some()).count(),
            rig.pneumatic.remaining,
            rig.pneumatic.capacity
        );
        assert!(rig.devices.iter().any(|d| d.kind == kind), "{name}");
        let parts: Vec<_> = rig.devices.iter().map(|d| d.component).collect();
        let start = garage_root(&app).0;
        for _ in 0..SECOND {
            let mut g = app.world_mut().resource_mut::<Garage>();
            for &i in &parts {
                g.commands[i] = Command {
                    drive: 1.,
                    steer: 0.,
                    fire: true,
                };
            }
            app.update();
        }
        let g = app.world().resource::<Garage>();
        let moved = garage_root(&app).0.translation - start.translation;
        println!(
            "COMMUNITY {name}: moved {moved:.2}, clearance {:.2}",
            clearance(&app)
        );
        match kind {
            DeviceKind::Cannon => {
                assert!(g.devices.iter().any(|d| d.flying()), "{name}: no shot");
                assert!(
                    g.devices
                        .iter()
                        .filter(|d| d.ball.is_none())
                        .all(|d| d.shots > 0),
                    "{name}: sound chips stay silent"
                );
            }
            DeviceKind::Hovercraft => {
                let ahead = moved.dot(start.rotation * Vec3::NEG_Z);
                assert!(ahead > 0.5, "{name}: {ahead} m forward");
            }
            _ => assert!(g.devices.iter().any(|d| d.state.output > 0.9), "{name}"),
        }
    }
}
#[test]
#[ignore = "requires original parts, robots and garage (RA2_GAME_DIR)"]
fn computer_player_flies_a_hovercraft_and_holds_a_flamethrower() {
    use crate::battle::ai_controls::{AiControls, Intent, WiringAnalysis};
    let catalog = catalog();
    let (mut robot, engine) = hover_robot(&catalog, true);
    let flame = fit(
        &mut robot,
        &catalog,
        "Components\\flamethrower.txt",
        crate::device_check::roof(),
    );
    crate::device_check::wire_hover(&mut robot, engine);
    crate::device_check::wire_button(&mut robot, flame, "Fire burst");
    let mut app = garage_with(robot.clone());
    run(&mut app, 2 * SECOND);
    let rig = app.world().resource::<Garage>().rig.clone().unwrap();
    let map = crate::touch::DriveMap::new(&robot, &rig).expect("a stick drives a hovercraft");
    assert_eq!(
        map.codes().into_iter().collect::<Vec<_>>(),
        [17, 30, 31, 32]
    );
    let mut ai = AiControls::new(WiringAnalysis::new(&robot, &rig));
    let start = garage_root(&app).0;
    let mut held = 0;
    for _ in 0..SECOND {
        let samples = ai.samples(Intent {
            forward: 1.,
            turn: 0.,
            fire: true,
        });
        let mut g = app.world_mut().resource_mut::<Garage>();
        g.commands = g.controls.evaluate(&robot, &samples);
        held += usize::from(g.commands[flame].drive > 0.9);
        app.update();
    }
    let moved = garage_root(&app).0.translation - start.translation;
    let ahead = moved.dot(start.rotation * Vec3::NEG_Z);
    println!("AI HOVER: {ahead:.2} m forward in 1 s, flame held {held} of {SECOND} steps");
    assert!(ahead > 1.);
    assert_eq!(held, SECOND);
    let (mut turned, mut last) = (0_f32, start.rotation * Vec3::NEG_Z);
    for _ in 0..SECOND {
        let samples = ai.samples(Intent {
            turn: 1.,
            ..default()
        });
        let mut g = app.world_mut().resource_mut::<Garage>();
        g.commands = g.controls.evaluate(&robot, &samples);
        app.update();
        let nose = garage_root(&app).0.rotation * Vec3::NEG_Z;
        turned += last.cross(nose).y.asin();
        last = nose;
    }
    assert!(turned > 0.8, "turned left by {turned}");
}
