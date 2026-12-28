//! Chassis hits on real robots: which internal parts suffer, and what it costs them.
use super::*;
use crate::{
    battle::Session,
    garage::{
        Garage,
        tests::{native_garage, press_native_keys},
    },
};

const SCOUT: &str = "AI/Team0/Bot0.bot";
const CRUSH: &str = "Teams/Team0/Bot0.bot";
const WALRUS: &str = "Teams/Team0/Bot5.bot";

fn settled(path: &str) -> (App, RobotDefinition) {
    let (mut app, robot) = native_garage(path);
    for _ in 0..240 {
        app.update();
    }
    (app, robot)
}
/// Move the robot from the garage into a battle, which Exhibition, events and
/// multiplayer hosts share.
fn into_battle(app: &mut App) {
    let mut garage = app.world_mut().resource_mut::<Garage>();
    let context = garage.context;
    let robot = std::mem::replace(
        &mut garage.instance,
        RobotInstance::new(0, context, default()),
    );
    app.insert_resource(Session {
        context,
        robots: vec![robot],
        ..default()
    });
}
fn robot(app: &App) -> &RobotInstance {
    app.world()
        .get_resource::<Session>()
        .map_or(&app.world().resource::<Garage>().instance, |s| &s.robots[0])
}
fn robot_mut(app: &mut App) -> &mut RobotInstance {
    if app.world().contains_resource::<Session>() {
        &mut app
            .world_mut()
            .resource_mut::<Session>()
            .into_inner()
            .robots[0]
    } else {
        &mut app
            .world_mut()
            .resource_mut::<Garage>()
            .into_inner()
            .instance
    }
}
#[test]
#[ignore = "requires original Scout, garage and interface assets (RA2_GAME_DIR)"]
fn pending_critical_hits_disable_the_test_robot_only_on_the_third_hit() {
    let (mut app, _) = settled(SCOUT);
    let assets =
        crate::legacy_ui::assets::LegacyAssets::load(&crate::test_assets::game_dir()).unwrap();
    let chassis = robot(&app).bodies[0];
    let armor = robot(&app).damage.health.parts[0].current;
    for (amount, dot, controllable) in [
        (armor, "green dot", true),
        (41., "yellow dot", true),
        (41., "red dot", true),
        (41., "red dot", false),
    ] {
        let point = app.world().get::<Transform>(chassis).unwrap().translation;
        robot_mut(&mut app)
            .damage
            .pending
            .push((0, amount, point, None));
        app.update();
        let garage = app.world().resource::<Garage>();
        assert_eq!(garage.controllable(), controllable);
        let mut state = crate::legacy_ui::State::default();
        crate::garage::bind_ui(garage, &mut state, &assets);
        let panel = &state.slots["content slot"];
        for name in ["green dot", "yellow dot", "red dot"] {
            assert_eq!(panel.find(name).unwrap().flag("Visible"), name == dot);
        }
    }
}

/// Throw the robot sideways at a wall until its chassis takes a hit.
fn slam_chassis_into_wall(app: &mut App) {
    let bodies = robot(app).bodies.clone();
    let context = robot(app).context;
    let position = app.world().get::<Transform>(bodies[0]).unwrap().translation;
    app.world_mut().spawn((
        RigidBody::Fixed,
        Collider::cuboid(10., 4., 0.2),
        Transform::from_translation(position - Vec3::Z * 3.),
        CollisionGroups::new(Group::GROUP_1, Group::ALL),
        RapierContextEntityLink(context),
    ));
    let before = robot(app).damage.health.parts[0].current;
    for _ in 0..20 {
        for body in &bodies {
            app.world_mut().get_mut::<Velocity>(*body).unwrap().linear = Vec3::NEG_Z * 20.;
        }
        for _ in 0..60 {
            app.update();
            if robot(app).damage.health.parts[0].current < before {
                return;
            }
        }
        for body in &bodies {
            app.world_mut()
                .get_mut::<Transform>(*body)
                .unwrap()
                .translation
                .z += 1.5;
        }
    }
    panic!("the chassis never hit the wall");
}

#[test]
#[ignore = "requires original Scout and garage assets (RA2_GAME_DIR)"]
fn wall_hits_on_a_worn_chassis_weaken_the_internals_nearest_the_impact() {
    for battle in [false, true] {
        let (mut app, _) = settled(SCOUT);
        if battle {
            into_battle(&mut app);
        }
        slam_chassis_into_wall(&mut app);
        assert!(
            robot(&app)
                .damage
                .health
                .parts
                .iter()
                .all(|p| p.internal == 0.),
            "an intact chassis let the first hit through"
        );

        let chassis = &mut robot_mut(&mut app).damage.health.parts[0];
        chassis.current = chassis.maximum * 0.5;
        robot_mut(&mut app).damage.impacts.clear();
        let received = robot(&app).damage.health.received;
        for _ in 0..60 {
            app.update();
        }
        slam_chassis_into_wall(&mut app);

        let r = robot(&app);
        let health = &r.damage.health;
        let inverse = app
            .world()
            .get::<Transform>(r.bodies[0])
            .unwrap()
            .to_matrix()
            .inverse();
        let point = r
            .damage
            .impacts
            .iter()
            .rfind(|(_, part, _, _)| *part == 0)
            .map(|(_, _, _, point)| inverse.transform_point3(*point))
            .unwrap();
        let mut reached = r
            .damage
            .internals
            .iter()
            .filter(|i| health.parts[i.component].damageable)
            .map(|i| {
                (
                    i.position.distance(point),
                    health.parts[i.component].internal,
                )
            })
            .collect::<Vec<_>>();
        reached.sort_by(|a, b| a.0.total_cmp(&b.0));
        println!("battle {battle}: (distance, HP lost) {reached:.2?}");
        assert!(
            reached[0].1 > 0.,
            "the nearest internal part was not damaged"
        );
        assert!(
            reached[0].1 > reached.last().unwrap().1,
            "damage ignores the distance from the impact"
        );
        let scored: f32 = r.damage.impacts.iter().map(|(_, _, hp, _)| hp).sum();
        assert!(
            (health.received - received - scored).abs() < 0.01,
            "internal damage was counted as a hit"
        );
        for (i, part) in health.parts.iter().enumerate().skip(1) {
            if !r.damage.internals.iter().any(|p| p.component == i) {
                assert_eq!(
                    part.internal, 0.,
                    "part {i} is carried by another part, not by the chassis"
                );
            }
            assert!(health.operational(i));
        }
        assert!(r.damage.fragments.is_empty());
    }
}

/// Peak chassis speed and hammer speed of a robot whose internals lost all their HP.
fn output(path: &str, key: i32, lost: bool) -> (f32, f32) {
    let (mut app, document) = settled(path);
    if lost {
        let damage = &mut robot_mut(&mut app).damage;
        for internal in &damage.internals {
            let part = &mut damage.health.parts[internal.component];
            part.internal = part.maximum;
        }
    }
    let r = robot(&app);
    let chassis = r.bodies[0];
    let weapon = r
        .rig
        .as_ref()
        .unwrap()
        .joints
        .iter()
        .find(|j| j.kind == ActuatorKind::Burst)
        .map(|j| r.bodies[j.child]);
    press_native_keys(&mut app, &document, &[key]);
    let (mut speed, mut swing) = (0_f32, 0_f32);
    for _ in 0..90 {
        app.update();
        let velocity = |e| *app.world().get::<Velocity>(e).unwrap();
        speed = speed.max(velocity(chassis).linear.xz().length());
        if let Some(weapon) = weapon {
            swing = swing.max((velocity(weapon).angular - velocity(chassis).angular).length());
        }
    }
    (speed, swing)
}

#[test]
#[ignore = "requires original Scout, C.R.U.S.H. and garage assets (RA2_GAME_DIR)"]
fn worn_out_internals_slow_a_robot_down_but_never_stop_it() {
    const DRIVE: i32 = 31;
    const FIRE: i32 = 57;
    let (intact, worn) = (output(SCOUT, DRIVE, false).0, output(SCOUT, DRIVE, true).0);
    println!("Scout drive: intact {intact:.2} m/s, worn out {worn:.2} m/s");
    assert!(worn < intact * 0.9, "worn out motors drive like new ones");
    assert!(worn > intact * 0.25, "worn out motors no longer drive");

    let (intact, worn) = (output(CRUSH, FIRE, false).1, output(CRUSH, FIRE, true).1);
    println!("C.R.U.S.H. hammer: intact {intact:.2} rad/s, worn out {worn:.2} rad/s");
    assert!(worn < intact * 0.9, "a worn out hammer hits like a new one");
    assert!(worn > intact * 0.25, "a worn out hammer no longer fires");
}

/// Total motor force and air used over one second of driving and firing, with the parts
/// `worn` picks at zero HP.
fn effort(path: &str, keys: &[i32], worn: impl Fn(&str) -> bool) -> (f32, f32) {
    let (mut app, document) = settled(path);
    let health = &mut robot_mut(&mut app).damage.health;
    for (part, component) in health.parts.iter_mut().zip(&document.components) {
        if worn(&component.class) {
            part.internal = part.maximum;
        }
    }
    let air = |app: &App| robot(app).rig.as_ref().unwrap().pneumatic.remaining;
    let before = air(&app);
    press_native_keys(&mut app, &document, keys);
    let mut force = 0.;
    for _ in 0..120 {
        app.update();
        let r = robot(&app);
        for joint in &r.rig.as_ref().unwrap().joints {
            let data = &app
                .world()
                .get::<ImpulseJoint>(r.bodies[joint.child])
                .unwrap()
                .data;
            for axis in [JointAxis::AngX, JointAxis::LinX] {
                force += data.as_ref().motor(axis).map_or(0., |m| m.max_force);
            }
        }
    }
    (force, before - air(&app))
}

#[test]
#[ignore = "requires original C.R.U.S.H., Walrus and garage assets (RA2_GAME_DIR)"]
fn worn_batteries_weaken_intact_motors_and_worn_pistons_waste_no_air() {
    let intact = effort(CRUSH, &[31, 57], |_| false).0;
    let worn = effort(CRUSH, &[31, 57], |class| class == "Battery").0;
    println!(
        "C.R.U.S.H. motor force with worn batteries: {:.2}",
        worn / intact
    );
    assert!(
        worn < intact * 0.95,
        "worn batteries still power everything"
    );
    assert!(
        worn > intact * 0.45,
        "worn batteries deliver less than half"
    );

    let intact = effort(WALRUS, &[57], |_| false).1;
    let worn = effort(WALRUS, &[57], |class| class == "BurstPiston").1;
    println!("Walrus air per stroke: intact {intact:.3}, worn {worn:.3}");
    assert!(intact > 0. && worn > 0.);
    assert!(worn < intact * 1.1, "a worn piston wastes air");
}

#[test]
#[ignore = "requires original Scout, C.R.U.S.H., Walrus and garage assets (RA2_GAME_DIR)"]
fn no_hit_tears_a_part_off_the_chassis_but_parts_on_other_parts_still_break_off() {
    for path in [SCOUT, CRUSH, WALRUS] {
        let (mut app, document) = settled(path);
        let point = app
            .world()
            .get::<Transform>(robot(&app).bodies[0])
            .unwrap()
            .translation;
        let on_chassis = |i: &usize| document.components[*i].parent == Some(0);
        let (fixed, carried): (Vec<_>, Vec<_>) =
            (1..document.components.len()).partition(on_chassis);
        let hit = |app: &mut App, parts: &[usize]| {
            robot_mut(app)
                .damage
                .pending
                .extend(parts.iter().map(|&part| (part, 1e6, point, None)));
            app.update();
        };
        for _ in 0..2 {
            hit(&mut app, &fixed);
        }
        let damage = &robot(&app).damage;
        assert!(damage.fragments.is_empty(), "{path}");
        assert!(damage.detached_roots.is_empty(), "{path}");
        for &i in &fixed {
            let part = &damage.health.parts[i];
            let class = &document.components[i].class;
            assert!(damage.health.operational(i), "{path}: {class}");
            let left = if part.damageable { 0. } else { 1. };
            assert_eq!(part.fraction(), left, "{path}: {class}");
        }
        hit(&mut app, &carried);
        let health = &robot(&app).damage.health;
        assert!(
            carried
                .iter()
                .filter(|&&i| health.parts[i].damageable)
                .all(|&i| !health.operational(i)),
            "{path}"
        );
        assert!(!robot(&app).damage.fragments.is_empty(), "{path}");
    }
}
