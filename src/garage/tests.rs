use super::*;
use arena_core::robot::RobotDefinition;
use bevy::time::TimeUpdateStrategy;
use std::time::Duration;

pub(crate) fn native_garage(path: &str) -> (App, RobotDefinition) {
    let robot = crate::test_assets::robot(path);
    (garage_with(robot.clone()), robot)
}
pub(crate) fn enable_player_input(app: &mut App) {
    app.init_resource::<legacy_ui::Events>()
        .init_resource::<legacy_ui::State>()
        .insert_resource(legacy_ui::Output::new(
            default(),
            Entity::PLACEHOLDER,
            Entity::PLACEHOLDER,
        ))
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(Update, update);
}

/// The same garage for a robot that a test has rebuilt or wired differently.
pub(crate) fn garage_with(robot: RobotDefinition) -> App {
    let root = crate::test_assets::game_dir();
    let catalog = crate::editor::catalog::Catalog::load(
        &root,
        &mut legacy_ui::assets::LegacyAssets::default(),
    )
    .unwrap();
    let mut editor = Editor {
        mode: Mode::Test,
        ..Default::default()
    };
    editor.document.load(robot);
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin));
    app.insert_resource(Time::<Fixed>::from_seconds(crate::STEP))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            crate::STEP,
        )))
        .insert_resource(TimestepMode::Fixed {
            dt: crate::STEP as f32,
            substeps: 1,
        })
        .add_plugins(crate::gameplay::physics::plugin(FixedUpdate));
    app.insert_resource(editor)
        .insert_resource(Navigation {
            page: Page::Workshop,
            back: Page::Main,
        })
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .insert_resource(catalog);
    let context = app
        .world_mut()
        .spawn((
            GarageContext,
            arena_runtime::physics::simulation(),
            RapierConfiguration::new(1.0),
        ))
        .id();
    let camera = app.world_mut().spawn_empty().id();
    app.insert_resource(Garage {
        instance: RobotInstance {
            active: true,
            running: true,
            ..RobotInstance::new(0, context, crate::config::GarageConfig::default())
        },
        camera,
        target: default(),
        obstacles: vec![],
        environment: vec![],
        reset: false,
        obstacle: 0,
        loaded_obstacle: 0,
        yaw: 0.0,
        pitch: 0.0,
        distance: 4.0,
        hud_time: 0.0,
    });
    app.add_systems(
        Startup,
        |mut commands: Commands,
         mut garage: ResMut<Garage>,
         editor: Res<Editor>,
         catalog: Res<crate::editor::catalog::Catalog>,
         mut meshes: ResMut<Assets<Mesh>>,
         mut materials: ResMut<Assets<StandardMaterial>>,
         mut images: ResMut<Assets<Image>>| {
            garage.placement = Some(environment::start(&catalog).unwrap());
            spawn::robot(
                &mut commands,
                &mut garage,
                &editor.document.robot,
                &catalog,
                &mut meshes,
                &mut materials,
                &mut images,
            )
            .unwrap();
            garage.environment = environment::environment(
                &mut commands,
                &garage,
                &catalog,
                &mut meshes,
                &mut materials,
                &mut images,
            )
            .unwrap();
        },
    )
    .add_systems(
        FixedUpdate,
        (
            smart_zones::update,
            drive::motors,
            devices::fire,
            damage::capture,
            tyres::contacts,
            devices::forces,
        )
            .chain()
            .before(PhysicsSet::SyncBackend),
    )
    .add_systems(FixedUpdate, damage::contacts.after(PhysicsSet::Writeback));
    app
}

#[test]
#[ignore = "requires original wheel definitions and models"]
fn native_wheel_contacts_are_smooth_for_every_wheel_variant() {
    let root = crate::test_assets::game_dir();
    let catalog = crate::editor::catalog::Catalog::load(
        &root,
        &mut legacy_ui::assets::LegacyAssets::default(),
    )
    .unwrap();
    let mut count = 0;
    for asset in catalog
        .components
        .values()
        .filter(|a| a.definition.value("base") == "Wheel")
    {
        let (_, centre, rotation, shape) = arena_runtime::robot::wheel_collider(&asset.model)
            .unwrap_or_else(|| panic!("No smooth tyre for {}", asset.key));
        let cylinder = shape.raw.as_round_cylinder().unwrap();
        let radius = cylinder.inner_shape.radius + cylinder.border_radius;
        let half_width = cylinder.inner_shape.half_height + cylinder.border_radius;
        let visible: Vec<_> = asset
            .model
            .objects
            .iter()
            .filter(|o| o.visible && !o.faces.is_empty())
            .flat_map(|o| o.positions())
            .map(|p| rotation.inverse() * (p - centre))
            .collect();
        let radial = visible
            .iter()
            .map(|p| Vec2::new(p.x, p.z).length())
            .reduce(f32::max)
            .unwrap();
        let axial = visible.iter().map(|p| p.y.abs()).reduce(f32::max).unwrap();
        assert!(
            (radius - radial).abs() < 1e-5,
            "{}: tyre radius inflated",
            asset.key
        );
        assert!(
            (half_width - axial).abs() < 1e-5,
            "{}: tyre width inflated",
            asset.key
        );
        let sensor = asset
            .model
            .object(asset.definition.value("contact"))
            .unwrap();
        let sensor_radius = sensor
            .positions()
            .map(|p| rotation.inverse() * (p - centre))
            .map(|p| Vec2::new(p.x, p.z).length())
            .reduce(f32::max)
            .unwrap();
        println!(
            "Smooth wheel {} radius={radius:.4} width={:.4} old_sensor_radius={sensor_radius:.4} grip={} resistance={}",
            asset.name(),
            half_width * 2.,
            asset.definition.value("grip"),
            asset.definition.value("resistance")
        );
        count += 1;
    }
    assert!(count >= 9);
}

#[test]
#[ignore = "requires native C.R.U.S.H. and Scout wheel geometry"]
fn native_wheels_rest_at_visible_tyre_height_without_polygon_colliders() {
    for path in ["Teams/Team0/Bot0.bot", "AI/Team0/Bot0.bot"] {
        let (mut app, robot) = native_garage(path);
        for _ in 0..360 {
            app.update();
        }
        let world = app.world();
        let garage = world.resource::<Garage>();
        let rig = garage.rig.as_ref().unwrap();
        let catalog = world.resource::<crate::editor::catalog::Catalog>();
        let frozen = catalog.freeze(&robot).unwrap();
        let floor = garage
            .environment
            .iter()
            .find_map(|e| world.get::<Collider>(*e))
            .unwrap()
            .raw
            .compute_local_aabb()
            .mins
            .y;
        let mut cylinders = 0;
        for entity in &garage.bodies {
            if let Some(compound) = world
                .get::<Collider>(*entity)
                .and_then(|c| c.raw.as_compound())
            {
                cylinders += compound
                    .shapes()
                    .iter()
                    .filter(|(_, s)| s.as_round_cylinder().is_some())
                    .count();
            }
        }
        let mut wheels = 0;
        for (i, c) in robot
            .components
            .iter()
            .enumerate()
            .filter(|(_, c)| c.class == "Wheel")
        {
            let asset = &catalog.components[&ra2_formats::components::normalize(&c.definition)];
            let mut bottom = f32::INFINITY;
            for (n, object) in asset
                .model
                .objects
                .iter()
                .enumerate()
                .filter(|(_, o)| o.visible)
            {
                let body = rig.objects[i][n];
                let transform = world
                    .get::<Transform>(garage.bodies[body])
                    .unwrap()
                    .to_matrix()
                    * rig.bodies[body].frame.inverse()
                    * frozen.assembly.parts[i].transform;
                for p in object.positions() {
                    bottom = bottom.min(transform.transform_point3(p).y);
                }
            }
            let gap = bottom - floor;
            println!("VISIBLE TYRE {} part {i} floor gap={gap:.5}m", robot.name);
            // Small gaps between a smooth circle and the original polygon edges are
            // unavoidable; the oversized native contact sensor must not lift it.
            assert!(
                (-0.005..0.02).contains(&gap),
                "wheel floats above its visible tyre: {gap}"
            );
            wheels += 1;
        }
        assert_eq!(cylinders, wheels, "expected exactly one cylinder per wheel");
    }
}

pub(crate) fn press_native_keys(app: &mut App, robot: &RobotDefinition, keys: &[i32]) {
    apply_key_levels(app, robot, |code| f32::from(keys.contains(&code)));
}

#[test]
#[ignore = "requires original Little Metal Friend and garage assets (RA2_GAME_DIR)"]
fn little_metal_friend_holds_its_arms_between_hooks() {
    let (mut app, robot) = native_garage("AI/Team6/Bot2.bot");
    app.update();
    let garage = app.world().resource::<Garage>();
    let chassis = garage.bodies[0];
    let rig = garage.rig.as_ref().unwrap();
    let arms = [8, 12].map(|hammer| garage.bodies[rig.component_bodies[hammer]]);
    let poses = |app: &App| {
        let rotation = |body| app.world().get::<Transform>(body).unwrap().rotation;
        arms.map(|arm| rotation(chassis).inverse() * rotation(arm))
    };
    let mut swing = |keys: &[i32], steps| {
        let start = poses(&app);
        press_native_keys(&mut app, &robot, keys);
        let mut peak = [0_f32; 2];
        for _ in 0..steps {
            app.update();
            for (i, pose) in poses(&app).into_iter().enumerate() {
                peak[i] = peak[i].max(start[i].angle_between(pose));
            }
        }
        println!("keys {keys:?}: peak arm swing {peak:?} rad");
        peak
    };
    let turn_left = [30];
    let both_hooks = [16, 18];
    swing(&[], 120);
    assert!(swing(&turn_left, 120).into_iter().all(|a| a < 0.05));
    assert!(swing(&both_hooks, 40).into_iter().all(|a| a > 0.3));
    assert!(swing(&[], 120).into_iter().all(|a| a < 0.05));
}

fn apply_key_levels(app: &mut App, robot: &RobotDefinition, level: impl Fn(i32) -> f32) {
    let samples: Vec<_> = robot
        .controllers
        .iter()
        .map(|c| {
            c.keys
                .iter()
                .map(|k| k.get(k.len().saturating_sub(2)).copied().map_or(0., &level))
                .collect()
        })
        .collect();
    let mut g = app.world_mut().resource_mut::<Garage>();
    g.commands = g.controls.evaluate(robot, &samples);
}

#[test]
#[ignore = "native wheel collision and tank steering calibration"]
fn native_tank_turning_profile() {
    for path in [
        "AI/Team0/Bot0.bot",
        "Teams/Team0/Bot0.bot",
        "AI/Team0/Bot2.bot",
        "Teams/Team0/Bot5.bot",
    ] {
        for smooth in [false, true] {
            let (mut app, robot) = native_garage(path);
            app.world_mut()
                .resource_mut::<Garage>()
                .tuning
                .smooth_wheel_contacts = smooth;
            app.update();
            // A steering axle needs forward motion. Use an open plane so that
            // these measurements cannot include a collision with the garage wall.
            let environment = app.world().resource::<Garage>().environment.clone();
            let floor = environment
                .iter()
                .find_map(|e| app.world().get::<Collider>(*e))
                .unwrap()
                .raw
                .compute_local_aabb()
                .mins
                .y;
            let context = app.world().resource::<Garage>().context;
            for entity in environment {
                app.world_mut().despawn(entity);
            }
            app.world_mut().spawn((
                RigidBody::Fixed,
                Collider::cuboid(100., 0.5, 100.),
                Transform::from_xyz(0., floor - 0.5, 0.),
                Friction::coefficient(0.3),
                CollisionGroups::new(Group::GROUP_1, Group::ALL),
                RapierContextEntityLink(context),
            ));
            for _ in 0..240 {
                app.update();
            }
            let body = app.world().resource::<Garage>().bodies[0];
            for key in [30, 32] {
                let steering = robot.components.iter().any(|c| c.class == "Steering");
                let keys = if steering { vec![17, key] } else { vec![key] };
                press_native_keys(&mut app, &robot, &keys);
                let mut previous =
                    app.world().get::<Transform>(body).unwrap().rotation * Vec3::NEG_Z;
                let mut yaw = 0_f32;
                let mut min_y = f32::INFINITY;
                let mut max_y = f32::NEG_INFINITY;
                let mut tilt = 1_f32;
                for _ in 0..240 {
                    app.update();
                    let t = app.world().get::<Transform>(body).unwrap();
                    let forward = t.rotation * Vec3::NEG_Z;
                    yaw += previous
                        .cross(forward)
                        .y
                        .atan2(previous.x * forward.x + previous.z * forward.z);
                    previous = forward;
                    min_y = min_y.min(t.translation.y);
                    max_y = max_y.max(t.translation.y);
                    tilt = tilt.min((t.rotation * Vec3::Y).dot(Vec3::Y));
                }
                println!(
                    "TURN {} smooth={smooth} key={key} yaw={yaw:.3}rad bounce={:.4}m up={tilt:.3}",
                    robot.name,
                    max_y - min_y
                );
                assert!(yaw.is_finite() && min_y > -1.);
                if smooth && steering {
                    let world = app.world();
                    let g = world.resource::<Garage>();
                    let rig = g.rig.as_ref().unwrap();
                    for j in rig
                        .joints
                        .iter()
                        .filter(|j| j.kind == ActuatorKind::Steering)
                    {
                        let joint = world.get::<ImpulseJoint>(g.bodies[j.child]).unwrap();
                        let position = drive::joint_position(
                            world.get::<Transform>(g.bodies[j.parent]).unwrap(),
                            world.get::<Transform>(g.bodies[j.child]).unwrap(),
                            joint.data.as_ref(),
                            false,
                        );
                        assert!(
                            position.abs() < 0.68,
                            "steering knuckle escaped its limits: {position}"
                        );
                    }
                }
                if smooth {
                    assert!(yaw.abs() > 0.5, "{}: turn stalled", robot.name);
                    assert!(
                        if key == 30 { yaw > 0. } else { yaw < 0. },
                        "{}: reversed steering",
                        robot.name
                    );
                    assert!(tilt > 0.85, "{}: turn tips chassis", robot.name);
                }
            }
        }
    }
}

#[test]
#[ignore = "requires a local RA2 installation"]
fn native_robot_drives_in_isolated_garage_without_mutating_editor() {
    let (mut app, robot) = native_garage("AI/Team0/Bot0.bot");
    let original = ra2_formats::bot::encode(&robot).unwrap();
    for _ in 0..240 {
        app.update();
    }
    let body = app.world().resource::<Garage>().bodies[0];
    let start = app.world().get::<Transform>(body).unwrap().translation;
    assert!(
        (-0.2..2.0).contains(&start.y),
        "robot escaped floor {start:?}"
    );
    let samples = robot
        .controllers
        .iter()
        .map(|c| {
            c.keys
                .iter()
                .map(|k| f32::from(k.get(k.len().saturating_sub(2)) == Some(&17)))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    {
        let mut g = app.world_mut().resource_mut::<Garage>();
        g.commands = g.controls.evaluate(&robot, &samples);
    }
    for _ in 0..240 {
        app.update();
    }
    let end = app.world().get::<Transform>(body).unwrap().translation;
    let remaining = app
        .world()
        .resource::<Garage>()
        .rig
        .as_ref()
        .unwrap()
        .electrical
        .remaining;
    let capacity = app
        .world()
        .resource::<Garage>()
        .rig
        .as_ref()
        .unwrap()
        .electrical
        .capacity;
    println!("Native drive: {start:?} -> {end:?}, battery {remaining}/{capacity}");
    assert!(
        Vec2::new(end.x - start.x, end.z - start.z).length() > 0.2,
        "native wiring did not drive the robot"
    );
    assert!(remaining < capacity && remaining > 0.0);
    let states = app
        .world()
        .resource::<Garage>()
        .bodies
        .iter()
        .map(|e| app.world().get::<Transform>(*e).unwrap().translation)
        .collect::<Vec<_>>();
    assert!(states.iter().all(|p| p.is_finite() && p.y > -1.0));
    assert_eq!(
        ra2_formats::bot::encode(&app.world().resource::<Editor>().document.robot).unwrap(),
        original
    );
    let before_turn = app.world().get::<Transform>(body).unwrap().rotation;
    let turn_samples = robot
        .controllers
        .iter()
        .map(|c| {
            c.keys
                .iter()
                .map(|k| f32::from(k.get(k.len().saturating_sub(2)) == Some(&30)))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    {
        let mut g = app.world_mut().resource_mut::<Garage>();
        g.commands = g.controls.evaluate(&robot, &turn_samples);
    }
    let mut turned = 0_f32;
    for _ in 0..180 {
        app.update();
        turned = turned
            .max(before_turn.angle_between(app.world().get::<Transform>(body).unwrap().rotation));
    }
    // A near-complete revolution can end close to the initial orientation.
    assert!(turned > 0.15, "differential steering did not turn");
    let actuator = app.world().resource::<Garage>().bodies[1];
    let before_fire = app.world().get::<Transform>(actuator).unwrap().rotation;
    let fire_samples = robot
        .controllers
        .iter()
        .map(|c| {
            c.keys
                .iter()
                .map(|k| f32::from(k.get(k.len().saturating_sub(2)) == Some(&57)))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    {
        let mut g = app.world_mut().resource_mut::<Garage>();
        g.commands = g.controls.evaluate(&robot, &fire_samples);
    }
    for _ in 0..36 {
        app.update();
    }
    let after_fire = app.world().get::<Transform>(actuator).unwrap().rotation;
    assert!(
        before_fire.angle_between(after_fire) > 0.1,
        "burst weapon did not fire"
    );
    // Without electrical supply the same wired inputs cannot power a motor.
    // Passive tyre torque is applied externally against the ground.
    {
        let mut g = app.world_mut().resource_mut::<Garage>();
        g.rig.as_mut().unwrap().electrical.remaining = 0.0;
    }
    for _ in 0..3 {
        app.update();
    }
    {
        let w = app.world_mut();
        let mut q = w.query::<(&drive::Motor, &ImpulseJoint)>();
        for (_, j) in q.iter(w) {
            assert!(
                j.data
                    .as_ref()
                    .motor(JointAxis::AngX)
                    .is_none_or(|m| m.max_force == 0.0)
            );
        }
    }
    println!(
        "GARAGE PHYSICS PASSED: native motors/wiring, wheel traction, supply depletion, isolated world, editor document unchanged"
    );
}

#[test]
#[ignore = "requires a local RA2 installation"]
fn native_strikers_hold_the_configured_pose_without_joint_frame_correction() {
    for path in [
        "AI/Team2/Bot2.bot",
        "AI/Team3/Bot1.bot",
        "AI/Team13/Bot2.bot",
        "AI/Team6/Bot1.bot",
        "Teams/Team0/Bot0.bot",
        "AI/Team5/Bot2.bot",
    ] {
        let (mut app, robot) = native_garage(path);
        let context = app.world().resource::<Garage>().context;
        app.world_mut()
            .get_mut::<RapierConfiguration>(context)
            .unwrap()
            .gravity = Vec3::ZERO;
        app.update();
        let bodies = app.world().resource::<Garage>().bodies.clone();
        app.world_mut()
            .entity_mut(bodies[0])
            .insert(RigidBody::Fixed);
        let initial: Vec<_> = bodies
            .iter()
            .map(|&e| *app.world().get::<Transform>(e).unwrap())
            .collect();
        let rig = app.world().resource::<Garage>().rig.as_ref().unwrap();
        for j in rig.joints.iter().filter(|j| j.kind == ActuatorKind::Burst) {
            let stroke: f32 = robot.components[j.component].settings["stop_angle"]
                .parse()
                .unwrap();
            assert_eq!(j.start, 0.0);
            assert!((j.stop - stroke).abs() < 0.00001);
        }
        for _ in 0..90 {
            app.update();
        }
        for (&entity, before) in bodies.iter().zip(initial) {
            let after = app.world().get::<Transform>(entity).unwrap();
            assert!(
                before.rotation.angle_between(after.rotation) < 0.015,
                "{}: solver reoriented body {:?}: {:?} -> {:?}",
                robot.name,
                entity,
                before.rotation,
                after.rotation
            );
            assert!(
                before.translation.distance(after.translation) < 0.01,
                "{}: solver moved body {:?}",
                robot.name,
                entity
            );
        }
        println!("{}: native rest pose held by solver", robot.name);
    }
}

#[test]
#[ignore = "native calibration measurements"]
fn native_actuation_profile() {
    for path in [
        "AI/Team0/Bot0.bot",
        "Teams/Team0/Bot0.bot",
        "AI/Team13/Bot2.bot",
        "Teams/Team0/Bot4.bot",
        "Teams/Team0/Bot5.bot",
    ] {
        let (mut app, robot) = native_garage(path);
        for _ in 0..120 {
            app.update();
        }
        let bodies = app.world().resource::<Garage>().bodies.clone();
        let start = app.world().get::<Transform>(bodies[0]).unwrap().translation;
        let samples: Vec<_> = robot
            .controllers
            .iter()
            .map(|c| {
                c.keys
                    .iter()
                    .map(|k| f32::from(k[k.len() - 2] == 17))
                    .collect()
            })
            .collect();
        {
            let mut g = app.world_mut().resource_mut::<Garage>();
            g.commands = g.controls.evaluate(&robot, &samples);
        }
        for _ in 0..240 {
            app.update();
        }
        let end = app.world().get::<Transform>(bodies[0]).unwrap().translation;
        assert!(
            end.z - start.z < -1.,
            "{}: W should drive forward with the native wiring: {:?}",
            robot.name,
            end - start
        );
        println!(
            "PROFILE {} drive delta={:?} distance={} velocity={:?}",
            robot.name,
            end - start,
            (end - start).length(),
            app.world().get::<Velocity>(bodies[0]).unwrap()
        );
        let rig = app.world().resource::<Garage>().rig.as_ref().unwrap();
        println!(
            "Mass sum={} supply={:?} air={:?}",
            rig.bodies.iter().map(|b| b.mass).sum::<f32>(),
            rig.electrical,
            rig.pneumatic
        );
        for (i, j) in rig.joints.iter().enumerate() {
            println!(
                "Joint {i} {j:?} saved={:?}",
                robot.components[j.component].settings
            );
        }
        // Remove the room as well: lifting a tall weapon into its ceiling
        // would measure an obstructed strike instead of the configured stroke.
        let environment = app.world().resource::<Garage>().environment.clone();
        for entity in environment {
            app.world_mut().despawn(entity);
        }
        // Fix the chassis and remove gravity to measure a complete unobstructed stroke.
        let context = app.world().resource::<Garage>().context;
        app.world_mut()
            .get_mut::<RapierConfiguration>(context)
            .unwrap()
            .gravity = Vec3::ZERO;
        app.world_mut()
            .entity_mut(bodies[0])
            .insert(RigidBody::Fixed);
        for &body in &bodies {
            app.world_mut()
                .get_mut::<Transform>(body)
                .unwrap()
                .translation
                .y += 5.;
            *app.world_mut().get_mut::<Velocity>(body).unwrap() = Velocity::zero();
        }
        for _ in 0..5 {
            app.update();
        }
        let samples: Vec<_> = robot
            .controllers
            .iter()
            .map(|c| {
                c.keys
                    .iter()
                    .map(|k| f32::from(k[k.len() - 2] == 57))
                    .collect()
            })
            .collect();
        {
            let mut g = app.world_mut().resource_mut::<Garage>();
            g.commands = g.controls.evaluate(&robot, &samples);
        }
        let mut peaks = std::collections::BTreeMap::<usize, f32>::new();
        let mut endpoint = std::collections::BTreeMap::<usize, f32>::new();
        let mut completed = std::collections::BTreeMap::<usize, f32>::new();
        for step in 0..180 {
            app.update();
            let world = app.world();
            let g = world.resource::<Garage>();
            let rig = g.rig.as_ref().unwrap();
            for (i, j) in
                rig.joints.iter().enumerate().filter(|(_, j)| {
                    matches!(j.kind, ActuatorKind::Burst | ActuatorKind::BurstPiston)
                })
            {
                let joint = world.get::<ImpulseJoint>(bodies[j.child]).unwrap();
                let angle = drive::joint_position(
                    world.get::<Transform>(bodies[j.parent]).unwrap(),
                    world.get::<Transform>(bodies[j.child]).unwrap(),
                    joint.data.as_ref(),
                    j.kind == ActuatorKind::BurstPiston,
                );
                let progress = (angle - j.start) / (j.stop - j.start);
                assert!(
                    (-0.03..=1.04).contains(&progress),
                    "{} joint {i}: escaped signed stroke: {progress}",
                    robot.name
                );
                let peak = peaks.entry(i).or_default();
                *peak = peak.max(progress);
                let time = step as f32 * crate::STEP as f32;
                if progress >= 0.95 {
                    endpoint.entry(i).or_insert(time);
                }
                if step > 2 && g.states[i].burst_time <= 0. {
                    completed.entry(i).or_insert(time);
                }
            }
        }
        let rig = app.world().resource::<Garage>().rig.as_ref().unwrap();
        for (i, j) in rig
            .joints
            .iter()
            .enumerate()
            .filter(|(_, j)| matches!(j.kind, ActuatorKind::Burst | ActuatorKind::BurstPiston))
        {
            assert!(
                peaks[&i] > 0.95,
                "{} joint {i}: incomplete strike {}",
                robot.name,
                peaks[&i]
            );
            let out = endpoint[&i];
            let cycle = completed[&i];
            assert!(
                out < 0.6 && cycle < 1.5,
                "{} joint {i}: slow stroke {out}, full cycle {cycle}",
                robot.name
            );
            if j.kind == ActuatorKind::Burst {
                assert!(
                    cycle - out > out,
                    "{} joint {i}: return should be slower than strike",
                    robot.name
                );
            }
            println!(
                "CYCLE {} joint {i}: strike {out:.3}s, return {:.3}s, peak {:.3}",
                robot.name,
                cycle - out,
                peaks[&i]
            );
        }
    }
}

#[test]
#[ignore = "requires original Walrus assets"]
fn native_walrus_completes_150_piston_cycles_without_exhausting_air() {
    let (mut app, robot) = native_garage("Teams/Team0/Bot5.bot");
    let original = ra2_formats::bot::encode(&robot).unwrap();
    app.update();
    let context = app.world().resource::<Garage>().context;
    app.world_mut()
        .get_mut::<RapierConfiguration>(context)
        .unwrap()
        .gravity = Vec3::ZERO;
    let bodies = app.world().resource::<Garage>().bodies.clone();
    app.world_mut()
        .entity_mut(bodies[0])
        .insert(RigidBody::Fixed);
    for &body in &bodies {
        app.world_mut()
            .get_mut::<Transform>(body)
            .unwrap()
            .translation
            .y += 5.;
    }
    for _ in 0..5 {
        app.update();
    }
    let (motor, spec) = app
        .world()
        .resource::<Garage>()
        .rig
        .as_ref()
        .unwrap()
        .joints
        .iter()
        .enumerate()
        .find(|(_, j)| j.kind == ActuatorKind::BurstPiston)
        .map(|(i, j)| (i, j.clone()))
        .unwrap();
    let initial_air = app
        .world()
        .resource::<Garage>()
        .rig
        .as_ref()
        .unwrap()
        .pneumatic
        .remaining;
    let mut longest = 0.;
    for cycle in 0..150 {
        let samples: Vec<_> = robot
            .controllers
            .iter()
            .map(|c| {
                c.keys
                    .iter()
                    .map(|k| f32::from(k[k.len() - 2] == 57))
                    .collect()
            })
            .collect();
        {
            let mut g = app.world_mut().resource_mut::<Garage>();
            g.commands = g.controls.evaluate(&robot, &samples);
        }
        let mut reached: f32 = 0.;
        let mut complete = false;
        for step in 0..180 {
            app.update();
            let w = app.world();
            let joint = w.get::<ImpulseJoint>(bodies[spec.child]).unwrap();
            let position = drive::joint_position(
                w.get::<Transform>(bodies[spec.parent]).unwrap(),
                w.get::<Transform>(bodies[spec.child]).unwrap(),
                joint.data.as_ref(),
                true,
            );
            reached = reached.max(position);
            if step > 2 && w.resource::<Garage>().states[motor].burst_time <= 0. {
                assert!(
                    position.abs() < 0.05,
                    "Walrus did not retract on cycle {cycle}: {position}"
                );
                longest = f32::max(longest, step as f32 * crate::STEP as f32);
                complete = true;
                break;
            }
        }
        assert!(complete, "Walrus cycle {cycle} timed out");
        assert!(
            reached > spec.stop - 0.06,
            "Walrus cycle {cycle} only extended {reached} of {}",
            spec.stop
        );
        let release: Vec<_> = robot
            .controllers
            .iter()
            .map(|c| vec![0.; c.keys.len()])
            .collect();
        {
            let mut g = app.world_mut().resource_mut::<Garage>();
            g.commands = g.controls.evaluate(&robot, &release);
        }
        app.update();
    }
    let remaining = app
        .world()
        .resource::<Garage>()
        .rig
        .as_ref()
        .unwrap()
        .pneumatic
        .remaining;
    assert!(remaining > 0. && remaining < initial_air);
    assert!(
        longest < 0.6,
        "Burst piston was too slow: {longest}s per cycle"
    );
    assert_eq!(
        ra2_formats::bot::encode(&app.world().resource::<Editor>().document.robot).unwrap(),
        original
    );
    println!(
        "WALRUS 150 CYCLES PASSED: air {initial_air} -> {remaining}; longest complete cycle {longest:.3}s"
    );
}

#[test]
#[ignore = "requires native articulated robot models"]
fn native_burst_physics_goals_match_editor_end_poses() {
    for path in [
        "Teams/Team0/Bot0.bot",
        "Teams/Team0/Bot4.bot",
        "AI/Team2/Bot2.bot",
        "AI/Team3/Bot1.bot",
        "AI/Team13/Bot2.bot",
    ] {
        let (mut app, robot) = native_garage(path);
        let context = app.world().resource::<Garage>().context;
        app.world_mut()
            .get_mut::<RapierConfiguration>(context)
            .unwrap()
            .gravity = Vec3::ZERO;
        app.update();
        let world = app.world();
        let garage = world.resource::<Garage>();
        let rig = garage.rig.as_ref().unwrap();
        let catalog = world.resource::<crate::editor::catalog::Catalog>();
        let start = catalog.freeze(&robot).unwrap();
        for joint in rig.joints.iter().filter(|j| j.kind == ActuatorKind::Burst) {
            let mut end_robot = robot.clone();
            let part = &mut end_robot.components[joint.component];
            let angle: f32 = part.settings["start_angle"].parse().unwrap();
            part.settings
                .insert("start_angle".into(), (angle + joint.stop).to_string());
            let end = catalog.freeze(&end_robot).unwrap();
            let socket = rig.attachment_bodies[joint.component]
                .iter()
                .position(|&b| b == joint.child)
                .unwrap();
            let native_start = (start.assembly.parts[joint.component].transform
                * start.models[joint.component].model.attachments[socket].transform)
                .to_scale_rotation_translation()
                .1;
            let native_end = (end.assembly.parts[joint.component].transform
                * end.models[joint.component].model.attachments[socket].transform)
                .to_scale_rotation_translation()
                .1;
            let data = world
                .get::<ImpulseJoint>(garage.bodies[joint.child])
                .unwrap();
            let parent = world.get::<Transform>(garage.bodies[joint.parent]).unwrap();
            let axis = parent.rotation * data.data.as_ref().local_basis1() * Vec3::X;
            let actual = Quat::from_axis_angle(axis, joint.stop);
            let expected = native_end * native_start.inverse();
            assert!(
                actual.angle_between(expected) < 0.001,
                "{}: physical stroke has the wrong sign or axis",
                robot.name
            );
        }
    }
}

#[cfg(feature = "anusai-tests")]
#[test]
#[ignore = "requires user's ANUSAI robot; read only"]
fn anusai_test_bot_wheels_respond_to_native_wiring() {
    let (mut app, robot) = native_garage(crate::test_assets::TEST_BOT);
    let original = ra2_formats::bot::encode(&robot).unwrap();
    for _ in 0..240 {
        app.update();
    }
    let body = app.world().resource::<Garage>().bodies[0];
    let start = app.world().get::<Transform>(body).unwrap().translation;
    press_native_keys(&mut app, &robot, &[17]);
    let mut spin = 0_f32;
    for _ in 0..240 {
        app.update();
        let g = app.world().resource::<Garage>();
        for j in g
            .rig
            .as_ref()
            .unwrap()
            .joints
            .iter()
            .filter(|j| j.kind == ActuatorKind::Spin)
        {
            let p = app.world().get::<Velocity>(g.bodies[j.parent]).unwrap();
            let c = app.world().get::<Velocity>(g.bodies[j.child]).unwrap();
            spin = spin.max((c.angular - p.angular).length());
        }
    }
    let end = app.world().get::<Transform>(body).unwrap().translation;
    println!("ANUSAI TEST_BOT {start:?} -> {end:?}, max wheel spin {spin}");
    assert!(spin > 1., "wired wheel is stalled");
    assert!((end - start).xz().length() > 0.2, "robot did not drive");
    assert_eq!(
        ra2_formats::bot::encode(&app.world().resource::<Editor>().document.robot).unwrap(),
        original
    );
}

#[test]
#[ignore = "requires native robot and garage assets"]
fn garage_wall_impacts_damage_hp_but_resting_contacts_do_not() {
    let (mut app, _) = native_garage("Teams/Team0/Bot0.bot");
    for _ in 0..360 {
        app.update();
    }
    assert_eq!(
        app.world().resource::<Garage>().damage.health.received,
        0.,
        "initial drop/rest caused damage"
    );
    let g = app.world().resource::<Garage>();
    let entities = g.bodies.clone();
    let context = g.context;
    let position = app
        .world()
        .get::<Transform>(entities[0])
        .unwrap()
        .translation;
    app.world_mut().spawn((
        RigidBody::Fixed,
        Collider::cuboid(10., 2., 0.2),
        Transform::from_translation(position - Vec3::Z * 3.),
        CollisionGroups::new(Group::GROUP_1, Group::ALL),
        RapierContextEntityLink(context),
    ));
    for e in entities {
        app.world_mut().get_mut::<Velocity>(e).unwrap().linear = Vec3::NEG_Z * 16.;
    }
    let mut shown = false;
    for _ in 0..360 {
        app.update();
        shown |= app
            .world()
            .resource::<Garage>()
            .damage
            .health
            .numbers
            .iter()
            .any(|n| n.age >= 0.15 && n.amount.round() > 0.);
    }
    let g = app.world().resource::<Garage>();
    let damage = g.damage.health.received;
    println!("Wall impact actual HP lost {damage:.2}; number displayed={shown}");
    // Every accepted impact is also described for the effects, on the struck body's surface.
    assert!(!g.damage.strikes.is_empty());
    let shell = g.damage.shell.as_ref().unwrap();
    let (min, max) = shell.geometry.bounds;
    let mut hull_marks = 0;
    for strike in &g.damage.strikes {
        assert!(strike.valid(), "{strike:?}");
        if strike.component == 0 {
            assert_eq!(strike.body, 0);
            let outside = (min - strike.point).max(strike.point - max).max_element();
            assert!(
                outside < 0.35,
                "not on the hull: {strike:?} {min:?} {max:?}"
            );
            hull_marks += usize::from(strike.mark.is_some());
        }
    }
    assert!(hull_marks > 0, "no chassis strike: {:?}", g.damage.strikes);
    assert!(damage >= 5., "collision did not damage HP");
    assert!(shown);
    for _ in 0..360 {
        app.update();
    }
    let after = app.world().resource::<Garage>().damage.health.received;
    assert!(
        (after - damage).abs() < 0.01,
        "persistent/resting contact repeats damage"
    );
}

#[test]
#[ignore = "requires native robot parts"]
fn garage_destroyed_wheel_detaches_once_without_mutating_blueprint() {
    for path in ["Teams/Team0/Bot0.bot", "AI/Team0/Bot2.bot"] {
        let (mut app, robot) = native_garage(path);
        for _ in 0..240 {
            app.update();
        }
        let wheel = robot
            .components
            .iter()
            .position(|c| c.class == "Wheel")
            .unwrap();
        let saved = ra2_formats::bot::encode(&robot).unwrap();
        let mass_before = app
            .world()
            .resource::<Garage>()
            .rig
            .as_ref()
            .unwrap()
            .bodies
            .iter()
            .map(|b| b.mass)
            .sum::<f32>();
        app.world_mut()
            .resource_mut::<Garage>()
            .damage
            .pending
            .push((wheel, 100000., Vec3::ZERO, None));
        for _ in 0..10 {
            app.update();
        }
        let g = app.world().resource::<Garage>();
        assert_eq!(g.damage.health.parts[wheel].current, 0.);
        assert!(!g.damage.health.operational(wheel));
        assert_eq!(g.damage.fragments.len(), 1);
        let fragment = g.damage.fragments[0];
        assert_eq!(
            app.world().get::<RigidBody>(fragment),
            Some(&RigidBody::Dynamic)
        );
        assert!(app.world().get::<Collider>(fragment).is_some());
        let mass_after = g
            .bodies
            .iter()
            .chain(&g.damage.fragments)
            .filter(|e| app.world().get::<Collider>(**e).is_some())
            .filter_map(|e| app.world().get::<ColliderMassProperties>(*e))
            .map(|m| match m {
                ColliderMassProperties::Mass(m) => *m,
                ColliderMassProperties::MassProperties(m) => m.mass,
                _ => 0.,
            })
            .sum::<f32>();
        println!("Detached wheel {wheel}; mass before {mass_before:.3} after {mass_after:.3}");
        assert!((mass_before - mass_after).abs() < 0.1);
        assert_eq!(
            ra2_formats::bot::encode(&app.world().resource::<Editor>().document.robot).unwrap(),
            saved
        );
    }
}

#[test]
#[ignore = "requires native articulated C.R.U.S.H. assembly"]
fn garage_broken_arm_drops_its_whole_branch_and_preserves_other_joints() {
    let (mut app, robot) = native_garage("Teams/Team0/Bot0.bot");
    for _ in 0..240 {
        app.update();
    }
    // The hammer's arm, on the output of the motor that is fixed to the chassis.
    let motor = robot
        .components
        .iter()
        .position(|c| c.class == "BurstMotor");
    let root = robot
        .components
        .iter()
        .position(|c| c.parent == motor)
        .unwrap();
    let children: Vec<_> = robot
        .components
        .iter()
        .enumerate()
        .filter(|(_, c)| c.parent == Some(root))
        .map(|(i, _)| i)
        .collect();
    assert!(!children.is_empty());
    press_native_keys(&mut app, &robot, &[57]);
    for _ in 0..6 {
        app.update();
    }
    let g = app.world().resource::<Garage>();
    let before: Vec<_> = children
        .iter()
        .map(|&i| g.damage.health.parts[i].current)
        .collect();
    let before_joints = g
        .rig
        .as_ref()
        .unwrap()
        .joints
        .iter()
        .filter(|j| j.component != root)
        .map(|j| g.bodies[j.child])
        .collect::<Vec<_>>();
    app.world_mut()
        .resource_mut::<Garage>()
        .damage
        .pending
        .push((root, 10000., Vec3::ZERO, None));
    app.update();
    {
        let fragment = app.world().resource::<Garage>().damage.fragments[0];
        assert!(
            app.world()
                .get::<Velocity>(fragment)
                .unwrap()
                .angular
                .length()
                > 0.1,
            "detachment lost the moving hammer's rotation"
        );
    }
    for _ in 0..11 {
        app.update();
    }
    let g = app.world().resource::<Garage>();
    assert_eq!(
        g.damage.fragments.len(),
        1,
        "a single broken mount created multiple fragments"
    );
    for (&child, hp) in children.iter().zip(before) {
        assert_eq!(g.damage.health.parts[child].current, hp);
        assert!(!g.damage.health.parts[child].attached);
        assert!(
            !g.damage
                .bodies
                .iter()
                .flat_map(|b| &b.solids)
                .any(|s| s.component == child)
        );
    }
    for e in before_joints {
        assert!(
            app.world().get::<ImpulseJoint>(e).is_some(),
            "unrelated joint was broken"
        );
    }
    println!(
        "Broken arm {root}: one rigid fragment, {} intact children; unrelated joints preserved",
        children.len()
    );
}

#[cfg(feature = "anusai-tests")]
#[test]
#[ignore = "requires ANUSAI New Robot; read only"]
fn anusai_new_robot_accelerates_without_flipping_in_place() {
    for key in [17, 31] {
        let (mut app, robot) = native_garage(crate::test_assets::NEW_ROBOT);
        let saved = ra2_formats::bot::encode(&robot).unwrap();
        app.update();
        let g = app.world().resource::<Garage>();
        let context = g.context;
        let environment = g.environment.clone();
        let floor = environment
            .iter()
            .find_map(|e| app.world().get::<Collider>(*e))
            .unwrap()
            .raw
            .compute_local_aabb()
            .mins
            .y;
        for e in environment {
            app.world_mut().despawn(e);
        }
        app.world_mut().spawn((
            RigidBody::Fixed,
            Collider::cuboid(1000., 0.5, 1000.),
            Transform::from_xyz(0., floor - 0.5, 0.),
            Friction::coefficient(0.3),
            CollisionGroups::new(Group::GROUP_1, Group::ALL),
            RapierContextEntityLink(context),
        ));
        for _ in 0..240 {
            app.update();
        }
        let g = app.world().resource::<Garage>();
        let body = g.bodies[0];
        let start = *app.world().get::<Transform>(body).unwrap();
        let props = app.world().get::<ReadMassProperties>(body).unwrap();
        println!(
            "NEW ROBOT {} key={key} mass {:.3}, hull COM {:?}, inertia {:?}",
            robot.name,
            g.rig
                .as_ref()
                .unwrap()
                .bodies
                .iter()
                .map(|b| b.mass)
                .sum::<f32>(),
            props.local_center_of_mass,
            props.principal_inertia
        );
        let mut minimum_up = 1_f32;
        let mut max_speed = 0_f32;
        let mut max_spin = 0_f32;
        for step in 0..960 {
            if step == 0 {
                press_native_keys(&mut app, &robot, &[key]);
            }
            if step == 360 {
                press_native_keys(&mut app, &robot, &[if key == 17 { 31 } else { 17 }]);
            }
            app.update();
            let pose = app.world().get::<Transform>(body).unwrap();
            let v = app.world().get::<Velocity>(body).unwrap();
            minimum_up = minimum_up.min((pose.rotation * Vec3::Y).y);
            max_speed = max_speed.max(v.linear.xz().length());
            max_spin = max_spin.max(v.angular.length());
            if step % 120 == 0 {
                println!(
                    "ACCEL {:.2}s position {:?} velocity {:?} up {:.3}",
                    step as f32 / 120.,
                    pose.translation,
                    v,
                    (pose.rotation * Vec3::Y).y
                );
            }
        }
        let end = app.world().get::<Transform>(body).unwrap().translation;
        println!(
            "ACCEL RESULT key={key} displacement {:.3} speed {max_speed:.3} spin {max_spin:.3} minimum_up {minimum_up:.3}",
            (end - start.translation).xz().length()
        );
        assert!(
            minimum_up > 0.8,
            "fast four-wheel robot flipped on launch/reversal"
        );
        assert!(max_speed > 8., "stability change made a fast robot slow");
        assert!(
            (end - start.translation).xz().length() > 15.,
            "robot failed to drive across arena-sized distance"
        );
        assert_eq!(
            ra2_formats::bot::encode(&app.world().resource::<Editor>().document.robot).unwrap(),
            saved
        );
    }
}

#[test]
#[ignore = "requires native garage and C.R.U.S.H."]
fn driven_wheel_hit_damages_the_wheel_without_denting_the_hull() {
    check_driven_wall("Teams/Team0/Bot0.bot", 31, WallHit::Wheel);
}

#[test]
#[ignore = "requires native garage and Scout"]
fn driven_robots_take_damage_against_original_shared_wall_floor_mesh() {
    check_driven_wall("AI/Team0/Bot0.bot", 31, WallHit::Hull);
}

#[cfg(feature = "anusai-tests")]
#[test]
#[ignore = "requires ANUSAI New Robot"]
fn anusai_driven_wall_hit() {
    check_driven_wall(crate::test_assets::NEW_ROBOT, 17, WallHit::Hull);
}

enum WallHit {
    Wheel,
    Hull,
}

fn check_driven_wall(file: &str, key: i32, hit: WallHit) {
    let (mut app, robot) = native_garage(file);
    for _ in 0..240 {
        app.update();
    }
    let body = app.world().resource::<Garage>().bodies[0];
    app.world_mut()
        .resource_mut::<Garage>()
        .tuning
        .impact_damage_scale *= 3.;
    press_native_keys(&mut app, &robot, &[key]);
    let initial_positions = app
        .world()
        .resource::<Garage>()
        .damage
        .shell
        .as_ref()
        .unwrap()
        .geometry
        .positions
        .clone();
    let mut speed = 0_f32;
    let mut popup = false;
    for _ in 0..720 {
        app.update();
        speed = speed.max(
            app.world()
                .get::<Velocity>(body)
                .unwrap()
                .linear
                .xz()
                .length(),
        );
        popup |= app
            .world()
            .resource::<Garage>()
            .damage
            .health
            .numbers
            .iter()
            .any(|n| n.age >= 0.15 && n.amount >= 0.5);
    }
    let g = app.world().resource::<Garage>();
    println!(
        "DRIVEN WALL {} speed {speed:.3} received {:.3} hull {:.3}/{:.3} popup {popup}",
        robot.name,
        g.damage.health.received,
        g.damage.health.parts[0].current,
        g.damage.health.parts[0].maximum
    );
    assert!(
        g.damage.health.received >= 1.,
        "real garage wall impact did not damage {}",
        robot.name
    );
    assert!(popup, "no damage number for real garage wall hit");
    let shell = g.damage.shell.as_ref().unwrap();
    let hull = &g.damage.health.parts[0];
    match hit {
        WallHit::Wheel => {
            let wheel_damaged =
                robot
                    .components
                    .iter()
                    .zip(&g.damage.health.parts)
                    .any(|(part, hp)| {
                        part.class.eq_ignore_ascii_case("Wheel") && hp.current < hp.maximum
                    });
            assert!(wheel_damaged, "no wheel lost HP");
            assert_eq!(hull.current, hull.maximum);
            assert_eq!(shell.revision, 0);
            assert_eq!(shell.geometry.positions, initial_positions);
        }
        WallHit::Hull => {
            assert!(hull.current < hull.maximum, "hull was not damaged");
            assert!(shell.revision > 0, "wall impact did not dent hull");
            assert_ne!(shell.geometry.positions, initial_positions);
        }
    }
    assert!(!shell.meshes.is_empty());
    let assets = app.world().resource::<Assets<Mesh>>();
    for handle in &shell.meshes {
        let mesh = assets.get(handle).unwrap();
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        assert_eq!(positions.len(), shell.geometry.triangles.len() * 3);
        assert!(positions.iter().all(|p| Vec3::from_array(*p).is_finite()));
        for (triangle, actual) in shell
            .geometry
            .triangles
            .iter()
            .zip(positions.as_chunks::<3>().0)
        {
            assert_eq!(
                triangle
                    .nodes
                    .map(|i| shell.geometry.positions[i].to_array()),
                *actual
            );
        }
    }
    press_native_keys(&mut app, &robot, &[]);
    for _ in 0..360 {
        app.update();
    }
    let received = app.world().resource::<Garage>().damage.health.received;
    for _ in 0..360 {
        app.update();
    }
    assert!(
        (app.world().resource::<Garage>().damage.health.received - received).abs() < 0.001,
        "resting against wall kept causing damage"
    );
    assert_eq!(
        ra2_formats::bot::encode(&app.world().resource::<Editor>().document.robot).unwrap(),
        ra2_formats::bot::encode(&robot).unwrap()
    );
}

#[test]
#[ignore = "requires native garage and C.R.U.S.H."]
fn garage_wall_damage_speed_sweep() {
    check_wall_speeds("Teams/Team0/Bot0.bot");
}

#[cfg(feature = "anusai-tests")]
#[test]
#[ignore = "requires ANUSAI New Robot"]
fn anusai_garage_wall_damage_speed_sweep() {
    check_wall_speeds(crate::test_assets::NEW_ROBOT);
}

fn launch_at_garage_wall(app: &mut App, speed_z: f32) {
    use bevy_rapier3d::rapier::{math::Pose, parry::bounding_volume::Aabb};

    let leading_edge = |aabb: Aabb| {
        if speed_z < 0. {
            -aabb.mins.z
        } else {
            aabb.maxs.z
        }
    };
    let g = app.world().resource::<Garage>();
    let bodies = g.bodies.clone();
    let wall = g
        .environment
        .iter()
        .filter_map(|e| app.world().get::<Collider>(*e))
        .map(|c| leading_edge(c.raw.compute_local_aabb()))
        .reduce(f32::max)
        .unwrap();
    let front = bodies
        .iter()
        .filter_map(|e| {
            let c = app.world().get::<Collider>(*e)?;
            let t = app.world().get::<Transform>(*e)?;
            let pose = Pose::from_parts(t.translation, t.rotation);
            Some(leading_edge(c.raw.compute_aabb(&pose)))
        })
        .reduce(f32::max)
        .unwrap();
    // Keep the run-up short so passive tyre drag doesn't dominate the hit.
    let offset = speed_z.signum() * (wall - front - 0.08);
    for &body in &bodies {
        app.world_mut()
            .get_mut::<Transform>(body)
            .unwrap()
            .translation
            .z += offset;
    }
    app.update();
    assert!(!hitting_garage_wall(app));
    for body in bodies {
        app.world_mut().get_mut::<Velocity>(body).unwrap().linear = Vec3::Z * speed_z;
    }
}

fn check_wall_speeds(file: &str) {
    for speed in [2., 5., 10., 20., 30.] {
        let (mut app, robot) = native_garage(file);
        for _ in 0..240 {
            app.update();
        }
        launch_at_garage_wall(&mut app, speed);
        let mut peak = 0_f32;
        for _ in 0..420 {
            app.update();
            let h = &app.world().resource::<Garage>().damage.health;
            peak = h.numbers.iter().map(|n| n.amount).fold(peak, f32::max);
        }
        let h = &app.world().resource::<Garage>().damage.health;
        println!(
            "WALL SWEEP {} speed {speed:.1} peak {peak:.3} total {:.3}",
            robot.name, h.received
        );
        if speed <= 5. {
            assert_eq!(h.received, 0., "light wall contact damaged the robot");
            assert_eq!(peak, 0.);
        } else {
            assert!(peak >= 10., "wall damage disappeared");
        }
        assert!(
            peak <= 2. * speed,
            "{}: wall damage outside calibrated native order at {speed}: {peak}",
            robot.name
        );
        if speed == 20. {
            assert!(
                (20. ..30.).contains(&peak),
                "fast wall strike should be a few tens of HP"
            );
        }
        assert!(
            h.parts[0].current > 0.,
            "a single wall strike destroyed the hull"
        );
    }
}

#[test]
#[ignore = "requires native practice arena display groups"]
fn garage_display_walls_doors_and_fence_align_with_collision_shell() {
    let (mut app, _) = native_garage("AI/Team0/Bot0.bot");
    app.update();
    let root = &app
        .world()
        .resource::<crate::editor::catalog::Catalog>()
        .root;
    let raw = ra2_formats::ModelImporters::with_ra2()
        .decode(&std::fs::read(root.join("Arenas/practice arena/practice_arena.gmf")).unwrap())
        .unwrap()
        .model;
    let model = ra2_formats::scene::display_groups(&raw).unwrap();
    let flatten_again = ra2_formats::scene::display_groups(&model).unwrap();
    for (a, b) in model.objects.iter().zip(&flatten_again.objects) {
        assert_eq!(a.transform, b.transform, "group transform applied twice");
    }
    let bounds = |name: &str| {
        let p = model.object(name).unwrap().positions().collect::<Vec<_>>();
        (
            p.iter().copied().reduce(Vec3::min).unwrap(),
            p.iter().copied().reduce(Vec3::max).unwrap(),
        )
    };
    let (shell_min, shell_max) = bounds("h_box");
    let (wall_min, wall_max) = bounds("building");
    let (door_min, door_max) = bounds("Plane05");
    let (_, fence_max) = bounds("fence");
    println!(
        "ALIGNED garage shell {shell_min:?}..{shell_max:?}; walls {wall_min:?}..{wall_max:?}; door {door_min:?}..{door_max:?}; fence {fence_max:?}"
    );
    assert!((wall_max.z - shell_max.z).abs() < 0.03);
    assert!((wall_min.z - shell_min.z).abs() < 0.03);
    assert!(
        (door_min.z - shell_min.z).abs() < 0.25,
        "door rendered metres in front of collision"
    );
    assert!((fence_max.x - shell_max.x).abs() < 0.03);
    let g = app.world().resource::<Garage>();
    let collider = g
        .environment
        .iter()
        .find_map(|e| app.world().get::<Collider>(*e))
        .unwrap();
    for (direction, expected) in [
        (Vec3::Z, shell_max.z),
        (Vec3::NEG_Z, -shell_min.z),
        (Vec3::X, shell_max.x),
        (Vec3::NEG_X, -shell_min.x),
    ] {
        let distance = collider
            .cast_ray(Vec3::ZERO, Quat::IDENTITY, Vec3::Y, direction, 100., false)
            .unwrap();
        assert!((distance - expected).abs() < 0.001);
    }
}

#[test]
#[ignore = "requires native Scout and practice arena"]
fn forward_heading_rotates_whole_garage_robot_and_preserves_wiring() {
    for heading in [
        0.,
        std::f32::consts::FRAC_PI_2,
        std::f32::consts::PI,
        std::f32::consts::TAU,
    ] {
        let (mut app, robot) = native_garage("AI/Team0/Bot0.bot");
        app.world_mut()
            .resource_mut::<Editor>()
            .document
            .robot
            .heading = heading;
        app.update();
        let body = app.world().resource::<Garage>().bodies[0];
        let initial = *app.world().get::<Transform>(body).unwrap();
        let expected = Quat::from_rotation_y(heading);
        assert!(
            initial.rotation.abs_diff_eq(expected, 0.001)
                || initial.rotation.abs_diff_eq(-expected, 0.001)
        );
        for _ in 0..240 {
            app.update();
        }
        let start = app.world().get::<Transform>(body).unwrap().translation;
        press_native_keys(&mut app, &robot, &[17]);
        for _ in 0..90 {
            app.update();
        }
        let delta = app.world().get::<Transform>(body).unwrap().translation - start;
        println!("HEADING {heading:.3}, driven Scout {delta:?}");
        assert!(
            delta.dot(expected * Vec3::NEG_Z) > 0.4,
            "heading does not agree with forward drive"
        );
        let mut result = app.world().resource::<Editor>().document.robot.clone();
        result.heading = robot.heading;
        assert_eq!(
            ra2_formats::bot::encode(&result).unwrap(),
            ra2_formats::bot::encode(&robot).unwrap()
        );
    }
}

fn check_stick_turns(path: &str, ticks: usize, check: impl Fn(f32, f32)) -> f32 {
    let mut peak_tilt = 0_f32;
    for direction in [-1., 1.] {
        let (mut app, robot) = native_garage(path);
        for _ in 0..240 {
            app.update();
        }
        let garage = app.world().resource::<Garage>();
        let body = garage.bodies[0];
        let rotation = |app: &App| app.world().get::<Transform>(body).unwrap().rotation;
        let start = rotation(&app);
        let tilt = (start * Vec3::Y).angle_between(Vec3::Y).to_degrees();
        let mut stick = crate::touch::DriveMap::new(&robot, garage.rig.as_ref().unwrap()).unwrap();
        let levels = stick.levels(0., direction);
        apply_key_levels(&mut app, &robot, |code| {
            levels
                .iter()
                .find(|(key, _)| *key == code)
                .map_or(0., |&(_, level)| level)
        });
        let mut last = (start * Vec3::NEG_Z).xz();
        let mut turn = 0.;
        for _ in 0..ticks {
            app.update();
            let orientation = rotation(&app);
            peak_tilt = peak_tilt.max((orientation * Vec3::Y).angle_between(Vec3::Y));
            let nose = (orientation * Vec3::NEG_Z).xz();
            // acos rounds small changes to zero before they can accumulate.
            turn -= last.perp_dot(nose).atan2(last.dot(nose)).to_degrees();
            last = nose;
        }
        println!("{path} turn {direction}: {turn:.2} degrees");
        check(tilt, direction * turn);
    }
    peak_tilt.to_degrees()
}

#[test]
#[ignore = "requires community Backstabber and its parts in RA2_GAME_DIR"]
fn a_fast_pivot_does_not_throw_the_robot_onto_its_side() {
    let peak = check_stick_turns("Robot Designs/Backstabber.bot", 240, |_, turn| {
        assert!(turn > 360., "Backstabber turned {turn:.2} degrees");
    });
    assert!(peak < 80., "Backstabber tilted {peak:.2} degrees");
}

#[test]
#[ignore = "requires community Magma and its parts in RA2_GAME_DIR"]
fn a_tank_pivot_survives_brief_wheel_lift() {
    let peak = check_stick_turns("Robot Designs/Magma.bot", 240, |_, turn| {
        assert!(turn > 720., "Magma turned {turn:.2} degrees");
    });
    assert!(peak < 80., "Magma tilted {peak:.2} degrees");
}

#[test]
#[ignore = "requires community Magma and its parts in RA2_GAME_DIR"]
fn magma_stays_upright_through_a_left_turn_and_release() {
    let (mut app, robot) = native_garage("Robot Designs/Magma.bot");
    for _ in 0..360 {
        app.update();
    }
    let body = app.world().resource::<Garage>().bodies[0];
    let rotation = |app: &App| app.world().get::<Transform>(body).unwrap().rotation;
    let mut last = (rotation(&app) * Vec3::NEG_Z).xz();
    let mut yaw = 0.;
    let mut peak = 0_f32;
    press_native_keys(&mut app, &robot, &[203]);
    for tick in 0..600 {
        if tick == 240 {
            press_native_keys(&mut app, &robot, &[]);
        }
        app.update();
        let orientation = rotation(&app);
        peak = peak.max((orientation * Vec3::Y).angle_between(Vec3::Y).to_degrees());
        if tick < 240 {
            let nose = (orientation * Vec3::NEG_Z).xz();
            yaw -= last.perp_dot(nose).atan2(last.dot(nose)).to_degrees();
            last = nose;
        }
    }
    assert!(yaw > 720., "Magma turned {yaw:.2} degrees");
    assert!(peak < 80., "Magma tilted {peak:.2} degrees");
}

#[test]
#[ignore = "requires community 101 and its locking track motors in RA2_GAME_DIR"]
fn locked_tracks_start_flat_and_drive_a_pivot_without_rolling_over() {
    let peak = check_stick_turns("Robot Designs/101 - Rob.bot", 240, |tilt, turn| {
        assert!(tilt < 5., "tracks started tilted {tilt:.2} degrees");
        assert!(turn > 720., "tracks turned {turn:.2} degrees");
    });
    assert!(peak < 10., "tracks tilted {peak:.2} degrees");
}

#[test]
#[ignore = "requires community Infernal Contraption and its parts in RA2_GAME_DIR"]
fn offset_components_stay_balanced_during_a_fast_pivot() {
    let peak = check_stick_turns("Robot Designs/Infernal Contraption.bot", 240, |_, turn| {
        assert!(turn > 720., "turned {turn:.2} degrees");
    });
    assert!(peak < 15., "tilted {peak:.2} degrees");
}

#[test]
#[ignore = "requires community Widow's Revenge and its parts in RA2_GAME_DIR"]
fn a_robot_resting_on_its_unpowered_club_can_turn_both_ways() {
    check_stick_turns("Robot Designs/Widow's Revenge.bot", 150, |tilt, turn| {
        assert!(tilt > 5., "expected the tilted start");
        assert!(
            turn > 5.,
            "stuck or turned the wrong way: {turn:.2} degrees"
        );
    });
}

#[test]
#[ignore = "requires community Elvis and its parts in RA2_GAME_DIR"]
fn elvis_turns_slowly_instead_of_sticking_or_spinning_on_its_hull() {
    check_stick_turns("Robot Designs/Elvis.bot", 150, |_, turn| {
        assert!((5.0..45.0).contains(&turn), "turned {turn:.2} degrees");
    });
}

#[test]
#[ignore = "requires community Enderbot and Rick and their parts in RA2_GAME_DIR"]
fn wide_drive_wheels_do_not_brake_a_pivot_turn() {
    check_stick_turns("Robot Designs/Enderbot.bot", 240, |_, turn| {
        assert!(turn > 360., "Enderbot turned {turn:.2} degrees");
    });
    check_stick_turns("Robot Designs/Rick.bot", 240, |_, turn| {
        assert!(turn > 90., "Rick turned {turn:.2} degrees");
    });
}

#[test]
#[ignore = "requires community Trickster, Sterilizer and The Predator in RA2_GAME_DIR"]
fn low_chassis_turns_do_not_run_away_on_their_wheels() {
    for name in ["Trickster", "Sterilizer"] {
        check_stick_turns(&format!("Robot Designs/{name}.bot"), 150, |_, turn| {
            assert!(
                (1.0..40.0).contains(&turn),
                "{name} turned {turn:.2} degrees"
            );
        });
    }
    check_stick_turns("Robot Designs/The Predator.bot", 150, |_, turn| {
        assert!(
            (5.0..80.0).contains(&turn),
            "The Predator turned {turn:.2} degrees"
        );
    });
}

#[test]
#[ignore = "requires community Leveller 2 and its parts in RA2_GAME_DIR"]
fn a_smaller_wheel_proxy_keeps_the_hull_in_the_turn() {
    check_stick_turns("Robot Designs/Leveller 2.bot", 240, |_, turn| {
        assert!((5.0..65.0).contains(&turn), "turned {turn:.2} degrees");
    });
}

#[test]
#[ignore = "requires community Steg-O-Saw-Us and its parts in RA2_GAME_DIR"]
fn a_grounded_burst_arm_does_not_prop_the_wheels_off_the_floor() {
    check_stick_turns("Robot Designs/Steg-O-Saw-Us.bot", 150, |_, turn| {
        assert!((5.0..50.0).contains(&turn), "turned {turn:.2} degrees");
    });
}

#[test]
#[ignore = "requires community Wheelosaurus and its parts in RA2_GAME_DIR"]
fn wheelosaurus_drives_on_its_discs_without_somersaulting() {
    let (mut app, robot) = native_garage("Robot Designs/Wheelosaur-azer-us.bot");
    for _ in 0..240 {
        app.update();
    }
    let garage = app.world().resource::<Garage>();
    let body = garage.bodies[0];
    let mut stick = crate::touch::DriveMap::new(&robot, garage.rig.as_ref().unwrap()).unwrap();
    let pose = |app: &App| *app.world().get::<Transform>(body).unwrap();
    let start = pose(&app);
    let ahead = stick.nose(start.rotation).xz().normalize();
    let mut steer = arena_input::Steer::default();
    for tick in 0..360 {
        let nose = stick.nose(pose(&app).rotation).xz();
        let target = if tick < 240 { ahead } else { Vec2::ZERO };
        let levels = stick.drive_levels(nose.to_array(), target.to_array(), &mut steer);
        apply_key_levels(&mut app, &robot, |code| {
            levels
                .iter()
                .find(|(k, _)| *k == code)
                .map_or(0., |&(_, v)| v)
        });
        app.update();
        let current = pose(&app);
        assert!(
            (current.rotation * Vec3::Y).y > 0.,
            "flipped at tick {tick}"
        );
        if tick == 239 {
            assert!((current.translation - start.translation).xz().dot(ahead) > 1.);
        }
    }
}

#[test]
#[ignore = "requires community robots and their parts in RA2_GAME_DIR"]
fn only_direct_wheel_mounts_register_for_traction() {
    for (path, driven, stacked, passive) in [
        (
            "Robot Designs/Chaos 2.bot",
            &[21, 24][..],
            &[22, 25][..],
            None,
        ),
        ("Robot Designs/Splinter.bot", &[46, 48], &[47, 49], None),
        (
            "Robot Designs/Infernal Contraption.bot",
            &[66, 70],
            &[78, 79],
            None,
        ),
        ("Robot Designs/Invertabrat.bot", &[14, 16], &[], Some(18)),
        ("AI/Team0/Bot2.bot", &[3, 4, 8, 9], &[], None), // Sentinel has two wheels on one steering unit.
    ] {
        let (mut app, _) = native_garage(path);
        app.update();
        let world = app.world();
        let garage = world.resource::<Garage>();
        let mut treads: Vec<_> = garage
            .bodies
            .iter()
            .flat_map(|&e| &world.get::<tyres::Tyres>(e).unwrap().0)
            .map(|t| t.component)
            .collect();
        treads.sort_unstable();
        assert_eq!(treads, driven, "{path}");
        let mut registered: Vec<_> = garage
            .damage
            .bodies
            .iter()
            .flat_map(|parts| parts.wheels.iter().map(|&(i, _)| i))
            .collect();
        registered.sort_unstable();
        treads.extend(passive);
        assert_eq!(registered, treads, "{path}");
        for &wheel in stacked {
            let body = garage.rig.as_ref().unwrap().component_bodies[wheel];
            let parts = &garage.damage.bodies[body];
            assert!(parts.solids.iter().any(|s| s.component == wheel));
            assert!(parts.masses.iter().any(|&(i, m)| i == wheel && m > 0.));
        }
    }
}

#[test]
#[ignore = "requires native Scout and practice arena"]
fn reversed_wheels_drive_the_robot_backwards_on_the_same_command() {
    let drive = |reversed: bool| {
        let (mut app, robot) = native_garage("AI/Team0/Bot0.bot");
        for _ in 0..240 {
            app.update();
        }
        let mut garage = app.world_mut().resource_mut::<Garage>();
        let body = garage.bodies[0];
        if reversed {
            garage.rig.as_mut().unwrap().reversed_wheels = (0..robot.components.len())
                .filter(|&i| robot.components[i].class == "Wheel")
                .collect();
        }
        let start = *app.world().get::<Transform>(body).unwrap();
        press_native_keys(&mut app, &robot, &[17]);
        for _ in 0..90 {
            app.update();
        }
        let end = app.world().get::<Transform>(body).unwrap().translation;
        (end - start.translation).dot(start.rotation * Vec3::NEG_Z)
    };
    let (up, down) = (drive(false), drive(true));
    println!("CONTACT VECTOR up {up:.3} m, down {down:.3} m");
    assert!(up > 0.4 && down < -0.4, "up {up}, down {down}");
}

#[test]
#[ignore = "requires original robots; measures moving and stationary steering"]
fn native_stationary_and_driving_turns() {
    for file in [
        "Teams/Team0/Bot0.bot",
        "AI/Team0/Bot0.bot",
        "Teams/Team0/Bot5.bot",
        "AI/Team0/Bot2.bot",
    ] {
        for turn in [30, 32] {
            for moving in [false, true] {
                let (mut app, robot) = native_garage(file);
                app.update();
                let g = app.world().resource::<Garage>();
                let context = g.context;
                let env = g.environment.clone();
                let floor = env
                    .iter()
                    .find_map(|e| app.world().get::<Collider>(*e))
                    .unwrap()
                    .raw
                    .compute_local_aabb()
                    .mins
                    .y;
                for e in env {
                    app.world_mut().despawn(e);
                }
                app.world_mut().spawn((
                    RigidBody::Fixed,
                    Collider::cuboid(200., 0.5, 200.),
                    Transform::from_xyz(0., floor - 0.5, 0.),
                    Friction::coefficient(0.5),
                    CollisionGroups::new(Group::GROUP_1, Group::ALL),
                    RapierContextEntityLink(context),
                ));
                for _ in 0..240 {
                    app.update();
                }
                let body = app.world().resource::<Garage>().bodies[0];
                if moving {
                    press_native_keys(&mut app, &robot, &[17]);
                    for _ in 0..240 {
                        app.update();
                    }
                }
                let start = *app.world().get::<Transform>(body).unwrap();
                let start_speed = app
                    .world()
                    .get::<Velocity>(body)
                    .unwrap()
                    .linear
                    .xz()
                    .length();
                let mut keys = vec![turn];
                if moving || robot.components.iter().any(|c| c.class == "Steering") {
                    keys.push(17);
                }
                press_native_keys(&mut app, &robot, &keys);
                let mut previous = start.rotation * Vec3::NEG_Z;
                let mut yaw = 0_f32;
                let mut up = 1_f32;
                for _ in 0..360 {
                    app.update();
                    let t = app.world().get::<Transform>(body).unwrap();
                    let f = t.rotation * Vec3::NEG_Z;
                    yaw += previous
                        .cross(f)
                        .y
                        .atan2(previous.x * f.x + previous.z * f.z);
                    previous = f;
                    up = up.min((t.rotation * Vec3::Y).y);
                }
                let v = app.world().get::<Velocity>(body).unwrap();
                let distance = (app.world().get::<Transform>(body).unwrap().translation
                    - start.translation)
                    .xz()
                    .length();
                println!(
                    "MOVING TURN {} moving={moving} key={turn} yaw={yaw:.3} initial_speed={start_speed:.2} end_speed={:.2} distance={distance:.2} up={up:.3}",
                    robot.name,
                    v.linear.xz().length()
                );
                assert!(
                    if turn == 30 { yaw > 0.8 } else { yaw < -0.8 },
                    "{}: steering stalled or reversed (moving={moving}): {yaw}",
                    robot.name
                );
                assert!(up > 0.9, "{}: steering tipped chassis", robot.name);
                if moving {
                    assert!(start_speed > 1., "moving test did not accelerate");
                    assert!(v.linear.xz().length() > 0.3, "turning stopped the robot");
                }
            }
        }
    }
}

#[test]
#[ignore = "requires Bamm Bamm and the original garage assets"]
fn bamm_bamm_rests_on_its_hull_and_wheels_not_its_arm() {
    let (mut app, _) = native_garage("Robot Designs/Bamm Bamm.bot");
    for _ in 0..300 {
        app.update();
    }
    let mut load = [0.; 3];
    for _ in 0..60 {
        app.update();
        let world = app.world();
        let g = world.resource::<Garage>();
        let context = world.entity(g.context);
        let sim = context.get::<RapierContextSimulation>().unwrap();
        let colliders = context.get::<RapierContextColliders>().unwrap();
        let bodies = context.get::<RapierRigidBodySet>().unwrap();
        for pair in sim.contact_pairs(colliders, bodies) {
            for (entity, sign) in [(pair.collider1(), -1.), (pair.collider2(), 1.)] {
                let Some(i) = g.bodies.iter().position(|&e| Some(e) == entity) else {
                    continue;
                };
                let group = if i == 0 {
                    0
                } else if g.damage.bodies[i].wheels.is_empty() {
                    2
                } else {
                    1
                };
                for m in pair.solver_manifolds() {
                    let up = (sign * m.normal().y).max(0.);
                    load[group] += up * m.points().map(|c| c.impulse()).sum::<f32>();
                }
            }
        }
    }
    let [hull, wheels, arm] = load;
    // In the original the hull supports more weight than either wheel and
    // both wheels together support more than the two arm bodies.
    assert!(
        hull > wheels * 0.5 && wheels > arm,
        "floor impulses: {load:?}"
    );
}

#[test]
#[ignore = "requires community wheel models and their original designs"]
fn registered_drive_points_match_the_original_wheel_spans() {
    // Wheel records at 4dc052, before the ground contact pass. Spans do not
    // depend on the chassis mass centre or which direction the robot faces.
    for (name, span) in [
        ("Iron-Awe 6", 1.345547),
        ("Eric", 1.269799),
        ("Infernal Contraption", 1.005589),
    ] {
        let (mut app, _) = native_garage(&format!("Robot Designs/{name}.bot"));
        app.update();
        let world = app.world();
        let mounts = world
            .resource::<Garage>()
            .bodies
            .iter()
            .flat_map(|&body| &world.get::<tyres::Tyres>(body).unwrap().0)
            .map(|t| t.mount.x)
            .collect::<Vec<_>>();
        assert_eq!(mounts.len(), 2, "{name}");
        let actual = (mounts[0] - mounts[1]).abs();
        assert!((actual - span).abs() < 0.001, "{name}: {actual} m");
    }
}

#[test]
#[ignore = "requires native Scout; grounded thrust comes from power, not free-spin RPM"]
fn grounded_turn_does_not_depend_on_motor_rpm() {
    let turn = |speed_scale: f32| {
        let (mut app, robot) = native_garage("AI/Team0/Bot0.bot");
        for _ in 0..240 {
            app.update();
        }
        let mut garage = app.world_mut().resource_mut::<Garage>();
        let body = garage.bodies[0];
        for joint in &mut garage.rig.as_mut().unwrap().joints {
            if joint.kind == ActuatorKind::Spin {
                joint.speed *= speed_scale;
            }
        }
        press_native_keys(&mut app, &robot, &[30]);
        for _ in 0..30 {
            app.update();
        }
        app.world().get::<Velocity>(body).unwrap().angular.y
    };
    let normal = turn(1.);
    let slow = turn(0.01);
    assert!(
        normal > 0. && (normal - slow).abs() < 0.01,
        "{normal} vs {slow}"
    );
}

#[test]
#[ignore = "requires native Scout; ground sensor and wheel material regression"]
fn powered_wheels_need_ground_and_grip_to_accelerate_the_assembly() {
    for airborne in [false, true] {
        let (mut app, robot) = native_garage("AI/Team0/Bot0.bot");
        for _ in 0..240 {
            app.update();
        }
        let g = app.world().resource::<Garage>();
        let bodies = g.bodies.clone();
        let context = g.context;
        if airborne {
            app.world_mut()
                .get_mut::<RapierConfiguration>(context)
                .unwrap()
                .gravity = Vec3::ZERO;
            for entity in &bodies {
                app.world_mut()
                    .get_mut::<Transform>(*entity)
                    .unwrap()
                    .translation
                    .y += 10.;
            }
        } else {
            for entity in &bodies {
                for tread in &mut app.world_mut().get_mut::<tyres::Tyres>(*entity).unwrap().0 {
                    tread.grip = 0.;
                }
            }
        }
        for _ in 0..30 {
            app.update();
        }
        for entity in &bodies {
            *app.world_mut().get_mut::<Velocity>(*entity).unwrap() = Velocity::zero();
        }
        press_native_keys(&mut app, &robot, &[17]);
        for _ in 0..240 {
            app.update();
        }
        let mut momentum = Vec3::ZERO;
        let mut mass = 0_f32;
        let mut spin = 0_f32;
        for entity in &bodies {
            let m = app.world().get::<ReadMassProperties>(*entity).unwrap().mass;
            let velocity = app.world().get::<Velocity>(*entity).unwrap();
            momentum += velocity.linear * m;
            mass += m;
            spin = spin.max(velocity.angular.length());
        }
        let speed = (momentum / mass).xz().length();
        println!(
            "TRACTION airborne={airborne} centre-of-mass speed={speed:.6}, wheel spin={spin:.3}"
        );
        assert!(spin > 1., "motor did not run in traction test");
        assert!(speed < 0.05, "ungrounded/slippery tyres applied propulsion");
    }
}

#[test]
#[ignore = "requires native C.R.U.S.H.; wheel rotation versus actual travel"]
fn grounded_wheels_stop_with_robot_after_release_and_against_wall() {
    for blocked in [false, true] {
        let (mut app, robot) = native_garage("Teams/Team0/Bot0.bot");
        app.update();
        let g = app.world().resource::<Garage>();
        let context = g.context;
        let bodies = g.bodies.clone();
        if !blocked {
            let env = g.environment.clone();
            let floor = env
                .iter()
                .find_map(|e| app.world().get::<Collider>(*e))
                .unwrap()
                .raw
                .compute_local_aabb()
                .mins
                .y;
            for e in env {
                app.world_mut().despawn(e);
            }
            app.world_mut().spawn((
                RigidBody::Fixed,
                Collider::cuboid(200., 0.5, 200.),
                Transform::from_xyz(0., floor - 0.5, 0.),
                Friction::coefficient(0.5),
                CollisionGroups::new(Group::GROUP_1, Group::ALL),
                RapierContextEntityLink(context),
            ));
        }
        for _ in 0..240 {
            app.update();
        }
        press_native_keys(&mut app, &robot, &[17]);
        for _ in 0..if blocked { 840 } else { 240 } {
            app.update();
        }
        if !blocked {
            press_native_keys(&mut app, &robot, &[]);
            for _ in 0..1200 {
                app.update();
            }
        }
        let root_velocity = app.world().get::<Velocity>(bodies[0]).unwrap();
        let mut spin = 0_f32;
        let g = app.world().resource::<Garage>();
        for j in
            g.rig.as_ref().unwrap().joints.iter().filter(|j| {
                j.kind == ActuatorKind::Spin && !g.damage.bodies[j.child].wheels.is_empty()
            })
        {
            let parent = app.world().get::<Velocity>(bodies[j.parent]).unwrap();
            let child = app.world().get::<Velocity>(bodies[j.child]).unwrap();
            spin = spin.max((child.angular - parent.angular).length());
        }
        println!(
            "WHEEL STOP blocked={blocked}, chassis speed {:.5}, wheel spin {spin:.5}",
            root_velocity.linear.xz().length()
        );
        assert!(
            root_velocity.linear.xz().length() < 0.1,
            "fixture did not stop"
        );
        assert!(spin < 0.3, "stopped robot's wheels kept rotating");
    }
}

#[test]
#[ignore = "requires native C.R.U.S.H.; visible axle angle versus wheel travel"]
fn wheel_rotation_matches_travel_in_reverse_and_tank_turns() {
    let (mut app, robot) = native_garage("Teams/Team0/Bot0.bot");
    app.update();
    let g = app.world().resource::<Garage>();
    let context = g.context;
    let env = g.environment.clone();
    let floor = env
        .iter()
        .find_map(|e| app.world().get::<Collider>(*e))
        .unwrap()
        .raw
        .compute_local_aabb()
        .mins
        .y;
    for e in env {
        app.world_mut().despawn(e);
    }
    app.world_mut().spawn((
        RigidBody::Fixed,
        Collider::cuboid(200., 0.5, 200.),
        Transform::from_xyz(0., floor - 0.5, 0.),
        Friction::coefficient(0.5),
        CollisionGroups::new(Group::GROUP_1, Group::ALL),
        RapierContextEntityLink(context),
    ));
    for _ in 0..240 {
        app.update();
    }
    let g = app.world().resource::<Garage>();
    let wheels = g
        .rig
        .as_ref()
        .unwrap()
        .joints
        .iter()
        .filter(|j| j.kind == ActuatorKind::Spin && !g.damage.bodies[j.child].wheels.is_empty())
        .map(|j| {
            (
                g.bodies[j.child],
                g.bodies[j.parent],
                g.damage.bodies[j.child].wheels[0].1,
            )
        })
        .collect::<Vec<_>>();
    let sample = |app: &App, child, parent| {
        let joint = app
            .world()
            .get::<ImpulseJoint>(child)
            .unwrap()
            .data
            .as_ref();
        let p = app.world().get::<Transform>(parent).unwrap();
        let c = app.world().get::<Transform>(child).unwrap();
        (
            p.transform_point(joint.local_anchor1()),
            p.rotation * joint.local_basis1() * Vec3::X,
            drive::joint_position(p, c, joint, false),
            p.rotation,
        )
    };
    for keys in [
        &[17][..],
        &[31][..],
        &[30][..],
        &[32][..],
        &[17, 30][..],
        &[17, 32][..],
    ] {
        press_native_keys(&mut app, &robot, keys);
        for _ in 0..120 {
            app.update();
        }
        let mut previous = wheels
            .iter()
            .map(|(c, p, _)| sample(&app, *c, *p))
            .collect::<Vec<_>>();
        let mut actual = vec![0_f32; wheels.len()];
        let mut expected = actual.clone();
        for _ in 0..120 {
            app.update();
            for (i, (child, parent, radius)) in wheels.iter().enumerate() {
                let now = sample(&app, *child, *parent);
                let before = previous[i];
                let axis = (now.1 + before.1).normalize();
                let forward = axis.cross(Vec3::Y).normalize();
                let parent_angle = (now.3 * before.3.inverse()).to_scaled_axis().dot(axis);
                actual[i] += (now.2 - before.2 + std::f32::consts::PI)
                    .rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI
                    + parent_angle;
                expected[i] += (now.0 - before.0).dot(forward) / radius;
                previous[i] = now;
            }
        }
        for (i, (a, e)) in actual.iter().zip(&expected).enumerate() {
            println!("ROLLING keys{keys:?} wheel{i}: measured angle {a:.3}, travel/radius {e:.3}");
            assert!(
                (a - e).abs() < 0.5 + e.abs() * 0.05,
                "wheel angle does not match ground travel"
            );
        }
    }
}

#[cfg(feature = "anusai-tests")]
#[test]
#[ignore = "requires user's native TEST_BOT; read only"]
fn anusai_piston_spikes_damage_afk_hull_without_taxing_attacker_hull() {
    use bevy::ecs::system::RunSystemOnce;
    let (mut app, robot) = native_garage(crate::test_assets::TEST_BOT);
    let saved = ra2_formats::bot::encode(&robot).unwrap();
    assert!(robot.name.eq_ignore_ascii_case("TEST_BOT"));
    app.update();
    let (context, ground, environment) = {
        let g = app.world().resource::<Garage>();
        (g.context, g.placement.unwrap(), g.environment.clone())
    };
    for entity in environment {
        app.world_mut().despawn(entity);
    }
    app.world_mut().spawn((
        RigidBody::Fixed,
        Collider::cuboid(100., 0.5, 100.),
        Transform::from_xyz(0., ground.translation.y - 0.5, 0.),
        Friction::coefficient(0.5),
        CollisionGroups::new(Group::GROUP_1, Group::ALL),
        RapierContextEntityLink(context),
    ));
    for _ in 0..180 {
        app.update();
    }
    let (parent, child, stop) = {
        let g = app.world().resource::<Garage>();
        let rig = g.rig.as_ref().unwrap();
        let j = rig
            .joints
            .iter()
            .find(|j| {
                j.kind == ActuatorKind::BurstPiston
                    && g.damage.bodies[j.child]
                        .solids
                        .iter()
                        .any(|s| s.profile.piercing > 0.)
            })
            .expect("Native piston has no piercing output");
        (g.bodies[j.parent], g.bodies[j.child], j.stop)
    };
    let joint = app.world().get::<ImpulseJoint>(child).unwrap();
    let direction = app.world().get::<Transform>(parent).unwrap().rotation
        * joint.data.as_ref().local_basis1()
        * Vec3::X
        * stop.signum();
    let direction = Vec3::new(direction.x, 0., direction.z).normalize();
    let target = robot.clone();
    let mut placement = ground;
    placement.translation += direction * 8.;
    let opponent = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  catalog: Res<crate::editor::catalog::Catalog>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                let mut r = RobotInstance::new(1, context, default());
                r.group = Group::GROUP_3;
                r.placement = Some(placement);
                spawn::robot(
                    &mut commands,
                    &mut r,
                    &target,
                    &catalog,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
                .unwrap();
                r.active = true;
                r.running = true;
                r
            },
        )
        .unwrap();
    app.insert_resource(crate::battle::Session {
        robots: vec![opponent],
        ..default()
    });
    for _ in 0..180 {
        app.update();
    }
    let (tip, centre) = {
        let g = app.world().resource::<Garage>();
        let mut end = f32::NEG_INFINITY;
        let mut centre = Vec3::ZERO;
        let mut count = 0.;
        for (body, parts) in g.bodies.iter().zip(&g.damage.bodies) {
            let pose = app.world().get::<Transform>(*body).unwrap();
            for s in parts.solids.iter().filter(|s| s.profile.piercing > 0.) {
                let world =
                    pose.to_matrix() * Mat4::from_rotation_translation(s.rotation, s.position);
                let aabb =
                    s.collider
                        .raw
                        .compute_aabb(&bevy_rapier3d::rapier::math::Pose::from_parts(
                            world.w_axis.truncate(),
                            Quat::from_mat4(&world),
                        ));
                let c = (aabb.mins + aabb.maxs) * 0.5;
                let half = (aabb.maxs - aabb.mins) * 0.5;
                end = end.max(c.dot(direction) + half.dot(direction.abs()));
                centre += c;
                count += 1.;
            }
        }
        (end, centre / count)
    };
    let (bodies, shift) = {
        let r = &app.world().resource::<crate::battle::Session>().robots[0];
        let root = app.world().get::<Transform>(r.bodies[0]).unwrap();
        let hull = r.damage.bodies[0]
            .solids
            .iter()
            .find(|s| s.component == 0)
            .unwrap();
        let world =
            root.to_matrix() * Mat4::from_rotation_translation(hull.rotation, hull.position);
        let aabb = hull
            .collider
            .raw
            .compute_aabb(&bevy_rapier3d::rapier::math::Pose::from_parts(
                world.w_axis.truncate(),
                Quat::from_mat4(&world),
            ));
        let c = (aabb.mins + aabb.maxs) * 0.5;
        let half = (aabb.maxs - aabb.mins) * 0.5;
        let near = c.dot(direction) - half.dot(direction.abs());
        let delta = centre - c;
        let lateral = delta - direction * delta.dot(direction);
        (
            r.bodies.clone(),
            Vec3::new(lateral.x, 0., lateral.z) + direction * (tip + 0.18 - near),
        )
    };
    for body in bodies {
        app.world_mut()
            .get_mut::<Transform>(body)
            .unwrap()
            .translation += shift;
        *app.world_mut().get_mut::<Velocity>(body).unwrap() = Velocity::zero();
    }
    for _ in 0..30 {
        app.update();
    }
    let snapshots = app
        .world()
        .resource::<Garage>()
        .bodies
        .iter()
        .chain(&app.world().resource::<crate::battle::Session>().robots[0].bodies)
        .map(|e| (*e, *app.world().get::<Transform>(*e).unwrap()))
        .collect::<Vec<_>>();
    let before = [
        app.world().resource::<Garage>().damage.health.parts[0].current,
        app.world().resource::<crate::battle::Session>().robots[0]
            .damage
            .health
            .parts[0]
            .current,
    ];
    let mut tagged = false;
    for _ in 0..3 {
        press_native_keys(&mut app, &robot, &[]);
        for (e, t) in &snapshots {
            *app.world_mut().get_mut::<Transform>(*e).unwrap() = *t;
            *app.world_mut().get_mut::<Velocity>(*e).unwrap() = Velocity::zero();
        }
        for _ in 0..30 {
            app.update();
        }
        press_native_keys(&mut app, &robot, &[57]);
        for _ in 0..150 {
            app.update();
            tagged |= app.world().resource::<crate::battle::Session>().robots[0]
                .damage
                .health
                .numbers
                .iter()
                .any(|n| n.source == Some(0));
        }
        press_native_keys(&mut app, &robot, &[]);
        for _ in 0..120 {
            app.update();
        }
    }
    let own = &app.world().resource::<Garage>().damage.health;
    let other = &app.world().resource::<crate::battle::Session>().robots[0]
        .damage
        .health;
    let loss = [
        before[0] - own.parts[0].current,
        before[1] - other.parts[0].current,
    ];
    println!(
        "TEST_BOT 3 native space-button strokes: hull loss attacker={} AFK={}, all-part HP {} vs {}, source-tagged={tagged}",
        loss[0], loss[1], own.received, other.received
    );
    assert!(loss[1] > 5., "Piston spikes did not damage AFK hull");
    assert!(
        loss[0] < loss[1] * 0.1 + 0.5,
        "Attacker hull still taxed for weapon contact: {loss:?}"
    );
    assert!(tagged, "Hit lost its source for green damage feedback");
    assert!(
        own.received < other.received * 0.5,
        "Total weapon/attachment HP still mirrors target HP: {} vs {}",
        own.received,
        other.received
    );
    assert_eq!(
        ra2_formats::bot::encode(&app.world().resource::<Editor>().document.robot).unwrap(),
        saved
    );
}

#[test]
#[ignore = "requires native CRUSH and Stingray models; read only"]
fn crush_hammer_contact_does_not_mirror_hp_into_the_tool() {
    use bevy::ecs::system::RunSystemOnce;
    let (mut app, _) = native_garage("Teams/Team0/Bot0.bot");
    app.update();
    let (context, mut placement, root) = {
        let g = app.world().resource::<Garage>();
        (g.context, g.placement.unwrap(), g.bodies[0])
    };
    let target = crate::test_assets::robot("Teams/Team0/Bot1.bot");
    assert_eq!(target.name.to_ascii_lowercase(), "sting ray");
    placement.translation.x += 8.;
    let opponent = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  catalog: Res<crate::editor::catalog::Catalog>,
                  mut meshes: ResMut<Assets<Mesh>>,
                  mut materials: ResMut<Assets<StandardMaterial>>,
                  mut images: ResMut<Assets<Image>>| {
                let mut r = RobotInstance::new(1, context, default());
                r.group = Group::GROUP_3;
                r.placement = Some(placement);
                spawn::robot(
                    &mut commands,
                    &mut r,
                    &target,
                    &catalog,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )
                .unwrap();
                r.active = true;
                r.running = true;
                r
            },
        )
        .unwrap();
    app.insert_resource(crate::battle::Session {
        robots: vec![opponent],
        ..default()
    });
    for _ in 0..180 {
        app.update();
    }
    // Real native compound shapes and HP, aligned for an isolated head strike.
    // Inject velocity, never HP: this exercises the full Rapier -> HP path.
    let bounds = |world: &World, body: Entity, s: &damage::Solid| {
        let pose = world.get::<Transform>(body).unwrap();
        let world = pose.to_matrix() * Mat4::from_rotation_translation(s.rotation, s.position);
        s.collider
            .raw
            .compute_aabb(&bevy_rapier3d::rapier::math::Pose::from_parts(
                world.w_axis.truncate(),
                Quat::from_mat4(&world),
            ))
    };
    let (head, head_bounds) = {
        let g = app.world().resource::<Garage>();
        g.bodies
            .iter()
            .zip(&g.damage.bodies)
            .find_map(|(b, p)| {
                p.solids
                    .iter()
                    .find(|s| s.tool)
                    .map(|s| (*b, bounds(app.world(), *b, s)))
            })
            .expect("CRUSH has no weapon collision")
    };
    assert_ne!(head, root);
    let (others, shift) = {
        let r = &app.world().resource::<crate::battle::Session>().robots[0];
        let hull = r.damage.bodies[0]
            .solids
            .iter()
            .find(|s| s.component == 0)
            .unwrap();
        let aabb = bounds(app.world(), r.bodies[0], hull);
        let hc = (head_bounds.mins + head_bounds.maxs) * 0.5;
        let tc = (aabb.mins + aabb.maxs) * 0.5;
        (
            r.bodies.clone(),
            Vec3::new(
                head_bounds.maxs.x + 0.002 - aabb.mins.x,
                hc.y - tc.y,
                hc.z - tc.z,
            ),
        )
    };
    for e in others {
        app.world_mut().get_mut::<Transform>(e).unwrap().translation += shift;
        *app.world_mut().get_mut::<Velocity>(e).unwrap() = Velocity::zero();
    }
    let own = app.world().resource::<Garage>().bodies.clone();
    for e in own {
        *app.world_mut().get_mut::<Velocity>(e).unwrap() = Velocity::linear(Vec3::X * 8.);
    }
    let before = [
        app.world().resource::<Garage>().damage.health.received,
        app.world().resource::<crate::battle::Session>().robots[0]
            .damage
            .health
            .received,
    ];
    for _ in 0..12 {
        app.update();
        if app.world().resource::<crate::battle::Session>().robots[0]
            .damage
            .health
            .received
            > before[1]
        {
            break;
        }
    }
    let g = app.world().resource::<Garage>();
    let target = &app.world().resource::<crate::battle::Session>().robots[0];
    let loss = [
        g.damage.health.received - before[0],
        target.damage.health.received - before[1],
    ];
    println!(
        "CRUSH hammer -> passive Stingray: total HP loss attacker={} target={}",
        loss[0], loss[1]
    );
    assert!(loss[1] > 1., "Hammer missed: {loss:?}");
    assert!(
        loss[0] < loss[1] * 0.5,
        "Hammer damage still mirrored: {loss:?}"
    );
    assert!(
        target
            .damage
            .health
            .numbers
            .iter()
            .any(|n| n.source == Some(0))
    );
}

#[test]
#[ignore = "requires Iron-Awe 6 and its community parts in RA2_GAME_DIR"]
fn community_iron_awe_flipper_mass_stays_near_the_chassis() {
    let (mut app, robot) = native_garage("Robot Designs/Iron-Awe 6.bot");
    for _ in 0..360 {
        app.update();
    }
    let world = app.world();
    let garage = world.resource::<Garage>();
    let flipper = robot
        .components
        .iter()
        .position(|c| {
            c.definition
                .eq_ignore_ascii_case(r"Components\shockmantainvisibleflipper.txt")
        })
        .unwrap();
    let arm = garage.bodies[garage.rig.as_ref().unwrap().component_bodies[flipper]];
    let chassis = garage.bodies[0];
    let centre = |body| {
        world
            .get::<ReadWorldMassProperties>(body)
            .unwrap()
            .center_of_mass
    };
    let distance = centre(arm).distance(centre(chassis));
    let mass = world.get::<ReadMassProperties>(arm).unwrap().mass;
    // In the original, the 45 kg flipper and 2 kg motor output settle 0.513 m from the chassis centre.
    assert!((mass - 47.).abs() < 0.001, "arm mass {mass} kg");
    assert!((distance - 0.513).abs() < 0.1, "arm offset {distance} m");
    let up = world.get::<Transform>(chassis).unwrap().rotation * Vec3::Y;
    let tilt = up.angle_between(Vec3::Y).to_degrees();
    assert!(tilt < 5., "chassis tilted {tilt} degrees at rest");
}

#[test]
#[ignore = "requires a community robot and its parts; RA2_COMMUNITY_BOT selects it"]
fn community_robot_drives_and_spins_in_garage() {
    let path = std::env::var("RA2_COMMUNITY_BOT")
        .unwrap_or_else(|_| "Robot Designs/Hypno-Disc.bot".into());
    let (mut app, robot) = native_garage(&path);
    for _ in 0..240 {
        app.update();
    }
    let body = app.world().resource::<Garage>().bodies[0];
    let start = app.world().get::<Transform>(body).unwrap().translation;
    let garage = app.world().resource::<Garage>();
    let rig = garage.rig.as_ref().unwrap();
    let keys = std::env::var("RA2_COMMUNITY_KEYS").ok().map(|k| {
        k.split(',')
            .map(|k| k.parse().unwrap())
            .collect::<Vec<i32>>()
    });
    let weapon = std::env::var("RA2_COMMUNITY_WEAPON").map_or(57, |key| key.parse().unwrap());
    let mut stick = crate::touch::DriveMap::new(&robot, rig).expect("no drive stick");
    let mut steer = arena_input::Steer::default();
    let want = stick
        .nose(app.world().get::<Transform>(body).unwrap().rotation)
        .xz()
        .normalize();
    if keys.is_none() {
        assert!(
            crate::touch::specs(&robot).iter().any(|s| s.code == weapon)
                && !stick.codes().contains(&weapon),
            "no weapon button for key {weapon}"
        );
    }
    let joints: Vec<_> = rig
        .joints
        .iter()
        .filter(|j| j.kind == ActuatorKind::Spin && garage.damage.bodies[j.child].wheels.is_empty())
        .cloned()
        .collect();
    assert!(!joints.is_empty(), "no non-wheel spinner");
    let mut spin = vec![0_f32; joints.len()];
    let mut samples = 0;
    // World up in the chassis frame ignores yaw, so turning on the spot is not tilt.
    let rest = app
        .world()
        .get::<Transform>(body)
        .unwrap()
        .rotation
        .inverse()
        * Vec3::Y;
    let (mut tilt, mut rise) = (0_f32, 0_f32);
    for frame in 0..480 {
        if let Some(keys) = &keys {
            press_native_keys(&mut app, &robot, keys);
        } else {
            let nose = stick
                .nose(app.world().get::<Transform>(body).unwrap().rotation)
                .xz();
            let direction = if frame < 120 { Vec2::ZERO } else { want };
            let levels = stick.drive_levels(nose.to_array(), direction.to_array(), &mut steer);
            apply_key_levels(&mut app, &robot, |code| {
                if code == weapon {
                    return 1.;
                }
                levels
                    .iter()
                    .filter(|(k, _)| *k == code)
                    .map(|(_, v)| *v)
                    .fold(0., f32::max)
            });
        }
        app.update();
        let t = app.world().get::<Transform>(body).unwrap();
        tilt = tilt.max(
            (t.rotation.inverse() * Vec3::Y)
                .angle_between(rest)
                .to_degrees(),
        );
        rise = rise.max(t.translation.y - start.y);
        if frame >= 120 {
            samples += 1;
            let g = app.world().resource::<Garage>();
            for (i, j) in joints.iter().enumerate() {
                let p = app.world().get::<Velocity>(g.bodies[j.parent]).unwrap();
                let c = app.world().get::<Velocity>(g.bodies[j.child]).unwrap();
                spin[i] += (c.angular - p.angular).length();
            }
        }
        // End the drive on the flat starting area before a fast robot hits the wall.
        if samples >= 120 && (t.translation - start).xz().length() >= 4. {
            break;
        }
        if frame % 60 == 59 {
            println!(
                "t={:.1}s pos={:.2} up={:.2}",
                (frame + 1) as f32 / 120.0,
                t.translation,
                t.rotation * Vec3::Y
            );
        }
    }
    let end = app.world().get::<Transform>(body).unwrap().translation;
    for (j, s) in joints.iter().zip(&mut spin) {
        *s /= samples as f32;
        println!("{} {s:.1} rad/s", robot.components[j.component].definition);
    }
    println!("displacement {:.3} m", (end - start).xz().length());
    println!("tilt from rest {tilt:.1} deg, rise {rise:.3} m");
    let forward = (end - start).xz().dot(want);
    println!("forward {forward:.3} m");
    if keys.is_none() {
        assert!(forward > 1., "robot did not drive forward");
    } else {
        assert!((end - start).xz().length() > 0.2, "robot did not drive");
    }
    assert!(spin.iter().any(|s| *s > 20.0), "no weapon spun up");
    // A spinner's own reaction must not lift the robot onto its edge.
    assert!(
        tilt < 5. && rise < 0.05,
        "robot tipped: {tilt:.1} deg, {rise:.3} m"
    );
}

#[test]
fn heavy_servo_arm_holds_against_gravity_and_actuates_to_both_limits() {
    use arena_core::{
        Attachment, Body, CollisionGeometry, Face, JointKind, Material, Model, ModelJoint, Object,
        robot::{ControlBinding, Controller, MountPlacement, RobotComponent},
    };
    use ra2_formats::components::ComponentDefinition;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    let box_model = |name: &str, half: Vec3, center: Vec3, mass: f32| -> Model {
        let [hx, hy, hz] = half.to_array();
        let vertices = [
            [-hx, -hy, -hz],
            [hx, -hy, -hz],
            [hx, hy, -hz],
            [-hx, hy, -hz],
            [-hx, -hy, hz],
            [hx, -hy, hz],
            [hx, hy, hz],
            [-hx, hy, hz],
        ]
        .into_iter()
        .map(|p| Vec3::from_array(p) + center)
        .collect();
        let faces = [
            [0, 1, 2],
            [0, 2, 3],
            [4, 6, 5],
            [4, 7, 6],
            [0, 4, 5],
            [0, 5, 1],
            [3, 2, 6],
            [3, 6, 7],
            [1, 5, 6],
            [1, 6, 2],
            [0, 3, 7],
            [0, 7, 4],
        ]
        .into_iter()
        .map(|v| Face {
            vertices: v,
            material: 0,
            uv: [[0.; 2]; 3],
            normals: [Vec3::Y; 3],
        })
        .collect();
        Model {
            materials: BTreeMap::from([(
                0,
                Material {
                    name: "metal".into(),
                    color: [0.5; 3],
                    ambient: [1.0; 3],
                    alpha: 1.0,
                    additive: false,
                    two_sided: false,
                    texture: None,
                    opacity_texture: None,
                    self_illumination_texture: None,
                    reflection_texture: None,
                    highlight: None,
                    submaterials: BTreeMap::new(),
                },
            )]),
            objects: vec![Object {
                name: name.into(),
                visible: true,
                double_sided: false,
                parent: None,
                transform: Mat4::IDENTITY,
                vertices,
                faces,
                material: 0,
                uv_channels: BTreeMap::new(),
                colors: None,
            }],
            bodies: vec![Body {
                name: name.into(),
                transform: Mat4::IDENTITY,
                mass,
                restitution: 0.0,
                friction: 0.5,
                geometry: CollisionGeometry::Convex,
                proxy: name.into(),
                display_proxy: String::new(),
                use_display_proxy: false,
                disabled: false,
                initially_sleeping: false,
                children: vec![],
            }],
            attachments: vec![Attachment {
                name: "Point01".into(),
                transform: Mat4::IDENTITY,
                properties: BTreeMap::from([("id".into(), "1".into())]),
            }],
            joints: vec![],
        }
    };

    let mut servo = box_model("base", Vec3::splat(0.1), Vec3::ZERO, 2.0);
    let arm_obj = box_model(
        "axle",
        Vec3::new(0.15, 0.2, 0.7),
        Vec3::new(0., 0., -0.5),
        120.0,
    );
    servo.objects.push(arm_obj.objects[0].clone());
    servo.bodies.push(arm_obj.bodies[0].clone());
    servo.joints.push(ModelJoint {
        name: "Hinge01".into(),
        bodies: ["base".into(), "axle".into()],
        pivot: Vec3::ZERO,
        axis: Vec3::NEG_X,
        kind: JointKind::Hinge {
            limited: true,
            friction: 0.0,
            limits: [-0.6, 0.6],
        },
    });

    let mut chassis = box_model(
        "chassis",
        Vec3::new(0.9, 0.25, 0.9),
        Vec3::new(0., 0.25, 0.),
        350.0,
    );
    chassis.bodies.clear();
    let board = box_model("board", Vec3::splat(0.05), Vec3::ZERO, 1.0);
    let battery = box_model("battery", Vec3::splat(0.05), Vec3::ZERO, 5.0);

    let mut catalog = crate::editor::catalog::Catalog::default();
    for (key, def, model) in [
        (
            "components/crusher.txt",
            "base = ServoMotor\nmaster = base\npower = 2 600\nelecmaxinoutrate = -25\nhitpoints = 10000\n",
            servo,
        ),
        (
            "components/board.txt",
            "base = ControlBoard\nhitpoints = 10000\n",
            board,
        ),
        (
            "components/battery.txt",
            "base = Battery\nelectotal = 100000\nelecmaxinoutrate = 10000\nhitpoints = 10000\n",
            battery,
        ),
    ] {
        catalog.components.insert(
            key.into(),
            crate::editor::catalog::ComponentAsset {
                key: key.into(),
                reference: key.into(),
                definition: ComponentDefinition::parse(def),
                model: Arc::new(model),
                source: std::path::PathBuf::from(key),
                preview: String::new(),
            },
        );
    }

    let mut robot = arena_core::editor::Workshop::new().robot;
    robot.name = "HeavyCrusher".into();
    robot.chassis.model = Some(chassis);
    robot.chassis.surface_density = 40.0;
    robot.components = vec![
        RobotComponent {
            parent: None,
            parent_mount: 0,
            own_mount: 0,
            mounting: MountPlacement::default(),
            class: "Chassis".into(),
            definition: String::new(),
            settings: BTreeMap::new(),
        },
        RobotComponent {
            parent: Some(0),
            parent_mount: 0,
            own_mount: 1,
            mounting: MountPlacement {
                position: Vec3::new(0., 1.15, -0.3),
                ..MountPlacement::default()
            },
            class: "ServoMotor".into(),
            definition: "Components\\crusher.txt".into(),
            settings: BTreeMap::new(),
        },
        RobotComponent {
            parent: Some(0),
            parent_mount: 0,
            own_mount: 1,
            mounting: MountPlacement {
                position: Vec3::new(0., 0.2, 0.2),
                ..MountPlacement::default()
            },
            class: "ControlBoard".into(),
            definition: "Components\\board.txt".into(),
            settings: BTreeMap::new(),
        },
        RobotComponent {
            parent: Some(0),
            parent_mount: 0,
            own_mount: 1,
            mounting: MountPlacement {
                position: Vec3::new(0., 0.2, -0.2),
                ..MountPlacement::default()
            },
            class: "Battery".into(),
            definition: "Components\\battery.txt".into(),
            settings: BTreeMap::new(),
        },
    ];
    robot.controllers = vec![Controller {
        name: "Crush".into(),
        position: [0, 0],
        kind: 1,
        keys: vec![vec![0, 0, 45, 0], vec![0, 0, 44, 0]],
    }];
    robot.bindings = vec![
        ControlBinding {
            component: 1,
            action: "Spin Clockwise".into(),
            controller: [0, 0],
            key: 0,
        },
        ControlBinding {
            component: 1,
            action: "Spin Counter-clockwise".into(),
            controller: [0, 0],
            key: 1,
        },
    ];

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin));
    app.insert_resource(Time::<Fixed>::from_seconds(crate::STEP))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            crate::STEP,
        )))
        .insert_resource(TimestepMode::Fixed {
            dt: crate::STEP as f32,
            substeps: 1,
        })
        .add_plugins(RapierPhysicsPlugin::<NoUserData>::default().in_fixed_schedule());
    let mut editor = Editor {
        mode: Mode::Test,
        ..Default::default()
    };
    editor.document.load(robot.clone());
    app.insert_resource(editor)
        .insert_resource(Navigation {
            page: Page::Workshop,
            back: Page::Main,
        })
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<StandardMaterial>>()
        .init_resource::<Assets<Image>>()
        .insert_resource(catalog);
    let context = app
        .world_mut()
        .spawn((
            GarageContext,
            arena_runtime::physics::simulation(),
            RapierConfiguration::new(1.0),
        ))
        .id();
    app.world_mut().spawn((
        RigidBody::Fixed,
        Collider::cuboid(20., 0.5, 20.),
        Transform::from_xyz(0., -0.5, 0.),
        CollisionGroups::new(Group::GROUP_1, Group::ALL),
        RapierContextEntityLink(context),
    ));
    let camera = app.world_mut().spawn_empty().id();
    app.insert_resource(Garage {
        instance: RobotInstance {
            active: true,
            running: true,
            placement: Some(Transform::IDENTITY),
            ..RobotInstance::new(0, context, crate::config::GarageConfig::default())
        },
        camera,
        target: default(),
        obstacles: vec![],
        environment: vec![],
        reset: false,
        obstacle: 0,
        loaded_obstacle: 0,
        yaw: 0.,
        pitch: 0.,
        distance: 4.,
        hud_time: 0.,
    });
    app.add_systems(
        Startup,
        |mut commands: Commands,
         mut garage: ResMut<Garage>,
         editor: Res<Editor>,
         catalog: Res<crate::editor::catalog::Catalog>,
         mut meshes: ResMut<Assets<Mesh>>,
         mut materials: ResMut<Assets<StandardMaterial>>,
         mut images: ResMut<Assets<Image>>| {
            spawn::robot(
                &mut commands,
                &mut garage,
                &editor.document.robot,
                &catalog,
                &mut meshes,
                &mut materials,
                &mut images,
            )
            .unwrap();
        },
    )
    .add_systems(
        FixedUpdate,
        (drive::motors, damage::capture, tyres::contacts)
            .chain()
            .before(PhysicsSet::SyncBackend),
    );

    let measure = |app: &mut App| -> f32 {
        let mut q = app.world_mut().query::<(&drive::Motor, &ImpulseJoint)>();
        let data = *q.iter(app.world()).next().unwrap().1.data.as_ref();
        let g = app.world().resource::<Garage>();
        let j = &g.rig.as_ref().unwrap().joints[0];
        let p = app.world().get::<Transform>(g.bodies[j.parent]).unwrap();
        let c = app.world().get::<Transform>(g.bodies[j.child]).unwrap();
        drive::joint_position(p, c, &data, false)
    };

    for _ in 0..120 {
        app.update();
    }
    let settled = measure(&mut app);
    assert!(
        settled.abs() < 0.15,
        "heavy servo arm sagged under gravity: {settled:.3} rad"
    );
    press_native_keys(&mut app, &robot, &[45]);
    for _ in 0..18 {
        app.update();
    }
    let released = measure(&mut app);
    assert!(released > 0. && released < 0.4, "release angle {released}");
    press_native_keys(&mut app, &robot, &[]);
    for _ in 0..120 {
        app.update();
        let held = measure(&mut app);
        assert!(
            (held - released).abs() < 0.01,
            "servo moved from {released} to {held} after release"
        );
    }
    for _ in 0..120 {
        press_native_keys(&mut app, &robot, &[45]);
        app.update();
    }
    let positive = measure(&mut app);
    assert!(
        positive > 0.4,
        "heavy servo arm did not reach positive limit: {positive:.3} rad"
    );
    for _ in 0..180 {
        press_native_keys(&mut app, &robot, &[44]);
        app.update();
    }
    let negative = measure(&mut app);
    assert!(
        negative < -0.4,
        "heavy servo arm did not reach negative limit: {negative:.3} rad"
    );
}

fn hitting_garage_wall(app: &App) -> bool {
    let world = app.world();
    let garage = world.resource::<Garage>();
    let context = world.entity(garage.context);
    let sim = context.get::<RapierContextSimulation>().unwrap();
    let colliders = context.get::<RapierContextColliders>().unwrap();
    let bodies = context.get::<RapierRigidBodySet>().unwrap();
    let sideways = |normal: Vec3| normal.y.abs() < 0.5;
    sim.contact_pairs(colliders, bodies).any(|pair| {
        [pair.collider1(), pair.collider2()]
            .into_iter()
            .flatten()
            .any(|e| garage.environment.contains(&e))
            && pair
                .solver_manifolds()
                .any(|m| sideways(m.normal()) && m.points().any(|c| c.impulse() > 0.))
    })
}

struct StraightDrive<'a> {
    robot: &'a RobotDefinition,
    stick: crate::touch::DriveMap,
    steer: arena_input::Steer,
    body: Entity,
    start: Vec3,
    rest_up: Vec3,
    want: Vec2,
}

impl<'a> StraightDrive<'a> {
    fn new(app: &App, robot: &'a RobotDefinition) -> Self {
        let garage = app.world().resource::<Garage>();
        let body = garage.bodies[0];
        let start = app.world().get::<Transform>(body).unwrap();
        let stick = crate::touch::DriveMap::new(robot, garage.rig.as_ref().unwrap())
            .expect("no drive stick");
        Self {
            robot,
            want: stick.nose(start.rotation).xz().normalize(),
            stick,
            steer: default(),
            body,
            start: start.translation,
            rest_up: start.rotation.inverse() * Vec3::Y,
        }
    }

    fn step(&mut self, app: &mut App) -> f32 {
        let nose = self
            .stick
            .nose(app.world().get::<Transform>(self.body).unwrap().rotation)
            .xz();
        let levels =
            self.stick
                .drive_levels(nose.to_array(), self.want.to_array(), &mut self.steer);
        apply_key_levels(app, self.robot, |code| {
            levels
                .iter()
                .filter(|(k, _)| *k == code)
                .map(|(_, v)| *v)
                .fold(0., f32::max)
        });
        app.update();
        self.tilt(app)
    }

    fn tilt(&self, app: &App) -> f32 {
        let t = app.world().get::<Transform>(self.body).unwrap();
        (t.rotation.inverse() * Vec3::Y)
            .angle_between(self.rest_up)
            .to_degrees()
    }

    fn forward(&self, app: &App) -> f32 {
        let t = app.world().get::<Transform>(self.body).unwrap();
        (t.translation - self.start).xz().dot(self.want)
    }
}

#[test]
#[ignore = "requires stock Razor, Mud Runner, Backyard Ripper, Devil and Forkie"]
fn stock_drivers_recover_after_a_full_speed_garage_impact() {
    check_wall_recovery(&[
        ("AI/Team10/Bot1.bot", 15.),
        ("AI/Team2/Bot1.bot", 18.),
        ("AI/Team14/Bot2.bot", 10.),
        ("AI/Team4/Bot1.bot", 19.),
        ("Teams/Team0/Bot3.bot", 16.),
    ]);
}

#[test]
#[ignore = "requires the community S3 and Tanto designs"]
fn a_tool_or_hull_strike_does_not_flip_the_drive_axle_over_the_wall() {
    check_wall_recovery(&[
        ("Robot Designs/S3.bot", 23.),
        ("Robot Designs/Tanto.bot", 22.),
    ]);
}

#[test]
#[ignore = "requires the community Block of Wood and The Termite designs"]
fn a_recessed_contact_does_not_launch_a_robot_stopped_by_its_front_edge() {
    check_wall_recovery(&[
        ("Robot Designs/Block of Wood.bot", 15.),
        ("Robot Designs/The Termite.bot", 19.),
    ]);
}

#[test]
#[ignore = "requires the community Spawn Again, Jagged Knife and Flow designs"]
fn garage_lighting_does_not_flip_robots_at_the_wall() {
    // These robots can still be rocking after a second of coasting. Check
    // the whole impact, not just which side they finish on.
    for (path, speed) in [
        ("Robot Designs/Spawn Again.bot", 16.5),
        ("Robot Designs/Jagged Knife.bot", 24.8),
        ("Robot Designs/Flow.bot", 16.7),
    ] {
        check_wall_impact(path, speed, 240);
    }
}

fn drive_then_coast<'a>(app: &mut App, robot: &'a RobotDefinition) -> StraightDrive<'a> {
    app.update();
    for _ in 0..240 {
        app.update();
    }
    let mut drive = StraightDrive::new(app, robot);
    for _ in 0..240 {
        drive.step(app);
    }
    assert!(!hitting_garage_wall(app));
    press_native_keys(app, robot, &[]);
    drive
}

#[test]
#[ignore = "requires the community Black Hole and Nuts designs"]
fn a_coasting_disc_takes_wall_damage_but_nuts_at_the_same_speed_does_not() {
    for (name, disc) in [("Nuts", false), ("Black Hole", true)] {
        let (mut app, robot) = native_garage(&format!("Robot Designs/{name}.bot"));
        let drive = drive_then_coast(&mut app, &robot);
        let mut hit = None;
        for _ in 0..120 {
            let approach = drive.approach(&app);
            app.update();
            if hit.is_none() && hitting_garage_wall(&app) {
                hit = Some(approach);
            }
        }
        let speed = hit.unwrap_or_else(|| panic!("{name} missed the wall"));
        let health = &app.world().resource::<Garage>().damage.health;
        println!(
            "{name}: hit at {speed:.2} m/s, took {:.2} HP",
            health.received
        );
        assert!((6.5..7.5).contains(&speed), "{name} hit at {speed} m/s");
        if disc {
            assert!(
                health.parts[5].current < health.parts[5].maximum,
                "disc took no damage"
            );
            assert_eq!(health.parts[0].current, health.parts[0].maximum);
        } else {
            assert_eq!(health.received, 0.);
        }
    }
}

#[test]
#[ignore = "requires the community Zanzara design"]
fn zanzara_spinner_glances_then_hits_the_wall_once() {
    let (mut app, _) = native_garage("Robot Designs/Zanzara.bot");
    app.update();
    for _ in 0..240 {
        app.update();
    }
    launch_at_garage_wall(&mut app, -8.6202);
    for _ in 0..60 {
        app.update();
    }
    check_spinner_follow_through(&app, 7, 7);
}

#[test]
#[ignore = "requires the community Carbide design"]
fn carbide_spinner_glances_then_hits_with_a_different_part() {
    let (mut app, robot) = native_garage("Robot Designs/Carbide.bot");
    drive_then_coast(&mut app, &robot);
    for _ in 0..120 {
        app.update();
    }
    check_spinner_follow_through(&app, 15, 8);
}

fn check_spinner_follow_through(app: &App, first: u16, second: u16) {
    let damage = &app.world().resource::<Garage>().damage;
    let [glance, hit] = damage.strikes.as_slice() else {
        panic!(
            "expected a glancing spark then a hit, got {:?}, HP lost {}",
            damage.strikes, damage.health.received
        );
    };
    println!(
        "Glance on part {} at {:.3} HP, lost {:.3} HP on part {}",
        glance.component, glance.hp, damage.health.received, hit.component
    );
    assert_eq!((glance.component, hit.component), (first, second));
    assert!(glance.hp < 10. && glance.sparks && glance.mark.is_none());
    assert!(hit.hp >= 10. && !hit.sparks);
    assert_eq!(damage.impacts.len(), 1);
    assert_eq!(damage.impacts[0].1, usize::from(second));
    assert_eq!(damage.health.received, hit.hp);
}

#[test]
#[ignore = "requires the community Spawn Again design"]
fn spawn_again_stays_upright_after_a_longer_wait() {
    check_wall_impact("Robot Designs/Spawn Again.bot", 16.5, 360);
}

#[test]
#[ignore = "requires the community Jagged Knife design"]
fn jagged_knife_stays_upright_on_the_other_drive_pass() {
    check_wall_impact("Robot Designs/Jagged Knife.bot", 24.8, 239);
}

#[test]
#[ignore = "requires the community Flow design"]
fn flow_stays_upright_when_the_driver_releases_up_before_impact() {
    let hit = check_key_release("Robot Designs/Flow.bot", KeyCode::ArrowUp, 240, 195, 16.7);
    assert!(hit > 195, "Flow hit the wall before release");
}

#[test]
#[ignore = "requires the community Jagged Knife design"]
fn jagged_knife_recovers_when_down_is_released_just_after_contact() {
    let hit = check_key_release(
        "Robot Designs/Jagged Knife.bot",
        KeyCode::ArrowDown,
        180,
        144,
        24.8,
    );
    assert!(hit <= 144, "Jagged Knife missed the powered strike");
}

#[test]
#[ignore = "requires the community Probophobia design"]
fn probophobia_recovers_with_or_without_releasing_down_after_impact() {
    let strike = |hold| {
        check_key_release(
            "Robot Designs/Probophobia.bot",
            KeyCode::ArrowDown,
            240,
            hold,
            17.,
        )
    };
    let hit = strike(184);
    assert!(hit <= 184, "released before the wall strike");
    assert_eq!(strike(240), hit);
}

#[test]
#[ignore = "requires community SnowJob and its parts in RA2_GAME_DIR"]
fn snowjob_stops_on_its_blade_instead_of_rolling_onto_its_roof() {
    let (mut app, robot) = native_garage("AI/Team7/Bot2.bot");
    app.update();
    for _ in 0..240 {
        app.update();
    }
    let mut drive = StraightDrive::new(&app, &robot);
    let start = app.world().get::<Transform>(drive.body).unwrap().rotation;
    let nose = start.inverse() * Vec3::new(drive.want.x, 0., drive.want.y);
    let mut impact = None;
    for _ in 0..240 {
        let approach = drive.approach(&app);
        drive.step(&mut app);
        if impact.is_none() && hitting_garage_wall(&app) {
            impact = Some(approach);
        }
    }
    press_native_keys(&mut app, &robot, &[]);
    for _ in 0..120 {
        app.update();
    }
    let speed = impact.expect("SnowJob missed the door");
    let tilt = drive.tilt(&app);
    println!("SnowJob hit at {speed:.2} m/s and settled at {tilt:.1}°");
    assert!(speed >= 31.);
    assert!(app.world().resource::<Garage>().damage.health.received > 0.);
    let pose = app.world().get::<Transform>(drive.body).unwrap();
    let blade = pose.rotation * nose;
    assert!(
        -blade.y > blade.xz().length(),
        "SnowJob ended at {tilt:.1}°"
    );
}

#[test]
#[ignore = "requires stock SnowJob and its parts in RA2_GAME_DIR"]
fn stock_snowjob_avoids_a_roof_landing_after_an_oblique_wall_hit() {
    for hold in [110, 240] {
        let (mut app, robot) = native_garage("AI/Team7/Bot2.bot");
        app.update();
        for _ in 0..240 {
            app.update();
        }
        let mut drive = StraightDrive::new(&app, &robot);
        drive.want = Vec2::from_angle(-2_f32.to_radians()).rotate(drive.want);
        let mut impact = None;
        for tick in 1..=600 {
            let approach = drive.approach(&app);
            if tick <= hold {
                drive.step(&mut app);
            } else {
                press_native_keys(&mut app, &robot, &[]);
                app.update();
            }
            if impact.is_none() && hitting_garage_wall(&app) {
                impact = Some((tick, approach));
            }
        }
        let (hit, speed) = impact.expect("SnowJob missed the door");
        assert_eq!(hit > hold, hold == 110);
        assert!(speed >= 30., "SnowJob slowed to {speed:.2} m/s");
        assert!(app.world().resource::<Garage>().damage.health.received > 0.);
        let tilt = drive.tilt(&app);
        println!(
            "SnowJob held {hold} ticks, hit at tick {hit} at {speed:.2} m/s, ended at {tilt:.1}°"
        );
        assert!(tilt < 135., "SnowJob ended on its roof at {tilt:.1}°");
    }
}

#[test]
#[ignore = "requires stock Lil' Dog"]
fn lil_dog_stays_upright_at_the_garage_wall() {
    check_wall_impact("AI/Team11/Bot0.bot", 26., 240);
}

#[test]
#[ignore = "requires the community PlasmaBox 2 design"]
fn plasma_box_stays_upright_at_the_garage_wall() {
    check_wall_impact("Robot Designs/PlasmaBox 2.bot", 20., 240);
}

#[test]
#[ignore = "requires the community PlasmaBox 2 design"]
fn plasma_box_recovers_after_a_short_wait() {
    check_wall_impact("Robot Designs/PlasmaBox 2.bot", 19., 120);
}

fn check_key_release(path: &str, key: KeyCode, wait: usize, hold: usize, speed: f32) -> usize {
    let (mut app, robot) = native_garage(path);
    enable_player_input(&mut app);
    app.update();
    for _ in 0..wait {
        app.update();
    }
    let drive = StraightDrive::new(&app, &robot);
    fn keys(app: &mut App) -> Mut<'_, ButtonInput<KeyCode>> {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>()
    }
    keys(&mut app).press(key);
    let mut peak = 0_f32;
    let mut impact = None;
    for tick in 0..hold + 240 {
        if tick == hold {
            keys(&mut app).release(key);
        }
        let approach = drive.approach(&app);
        app.update();
        keys(&mut app).clear();
        if impact.is_none() && hitting_garage_wall(&app) {
            impact = Some((tick + 1, approach));
        }
        peak = peak.max(drive.tilt(&app));
    }
    let (tick, approach) = impact.unwrap_or_else(|| panic!("{path} missed the wall"));
    drive.check_impact(&app, Some(approach), speed, peak);
    tick
}

fn check_wall_recovery(cases: &[(&str, f32)]) {
    for &(path, speed) in cases {
        let end = check_wall_impact(path, speed, 240);
        assert!(end < 5., "{path} did not recover: {end:.1}°");
    }
}

fn check_wall_impact(path: &str, speed: f32, wait: usize) -> f32 {
    let (mut app, robot) = native_garage(path);
    app.update();
    for _ in 0..wait {
        app.update();
    }
    let mut drive = StraightDrive::new(&app, &robot);
    let mut impact = None;
    let mut peak = 0_f32;
    for tick in 0..360 {
        let approach = drive.approach(&app);
        if tick < 240 {
            drive.step(&mut app);
        } else {
            press_native_keys(&mut app, &robot, &[]);
            app.update();
        }
        if impact.is_none() && hitting_garage_wall(&app) {
            impact = Some(approach);
        }
        peak = peak.max(drive.tilt(&app));
    }
    drive.check_impact(&app, impact, speed, peak)
}

impl StraightDrive<'_> {
    fn approach(&self, app: &App) -> f32 {
        let velocity = app.world().get::<Velocity>(self.body).unwrap();
        velocity.linear.xz().dot(self.want)
    }

    fn check_impact(&self, app: &App, impact: Option<f32>, speed: f32, peak: f32) -> f32 {
        let end = self.tilt(app);
        let name = &self.robot.name;
        let hit = impact.unwrap_or_else(|| panic!("{name} missed the wall"));
        println!("{name}: hit at {hit:.2} m/s, peaked at {peak:.1}°, ended at {end:.1}°");
        assert!(hit >= speed, "{name} slowed to {hit:.2} m/s before contact");
        assert!(app.world().resource::<Garage>().damage.health.received > 0.);
        assert!(peak < 80., "{name} tipped {peak:.1}°");
        end
    }
}

fn community_crusher() -> String {
    std::env::var("RA2_COMMUNITY_BOT").unwrap_or_else(|_| "Robot Designs/Razer.bot".into())
}

#[test]
#[ignore = "requires an imported community crusher/wing robot (e.g. Razer)"]
fn community_robot_stays_upright_when_it_drives_into_the_garage_wall() {
    let (mut app, robot) = native_garage(&community_crusher());
    for _ in 0..240 {
        app.update();
    }
    let mut drive = StraightDrive::new(&app, &robot);
    let mut level = 0_f32;
    let mut steps = 0;
    let mut tilt = loop {
        let tilt = drive.step(&mut app);
        steps += 1;
        if hitting_garage_wall(&app) {
            break tilt;
        }
        level = level.max(tilt);
        assert!(level < 5., "robot tipped while driving: {level:.1} deg");
        assert!(steps < 480, "robot did not reach the wall");
    };
    let reached = drive.forward(&app);
    for _ in 0..120 {
        tilt = tilt.max(drive.step(&mut app));
    }
    press_native_keys(&mut app, &robot, &[]);
    for _ in 0..240 {
        app.update();
        tilt = tilt.max(drive.tilt(&app));
    }
    let end = drive.tilt(&app);
    println!(
        "WALL {} step {steps} at {reached:.2} m: {level:.2} deg before, {tilt:.2} after, {end:.2} at rest, {:.1} HP",
        robot.name,
        app.world().resource::<Garage>().damage.health.received
    );
    assert!(app.world().resource::<Garage>().damage.health.received > 0.);
    assert!(tilt < 90., "robot overturned on impact: {tilt:.1} deg");
    assert!(end < 5., "robot did not settle level: {end:.1} deg");
}

fn double_garage_length(app: &mut App) {
    let shell = *app
        .world()
        .resource::<Garage>()
        .environment
        .iter()
        .find(|e| app.world().get::<Collider>(**e).is_some())
        .unwrap();
    app.world_mut().get_mut::<Transform>(shell).unwrap().scale.z *= 2.;
}

#[test]
#[ignore = "requires an imported community crusher/wing robot (e.g. Razer)"]
fn community_robot_drives_and_actuates_weapons_in_garage() {
    let (mut app, robot) = native_garage(&community_crusher());
    app.update();
    double_garage_length(&mut app);
    for _ in 1..240 {
        app.update();
    }
    let rig = app.world().resource::<Garage>().rig.clone().unwrap();
    let mut drive = StraightDrive::new(&app, &robot);
    let mut tilt = 0_f32;
    for _ in 0..240 {
        tilt = tilt.max(drive.step(&mut app));
        assert!(!hitting_garage_wall(&app), "not enough room to drive");
    }
    let driven = drive.forward(&app);
    println!("DRIVE {} {driven:.2} m, {tilt:.2} deg", robot.name);
    assert_eq!(
        app.world().resource::<Garage>().damage.health.received,
        0.,
        "robot hit something while driving"
    );
    assert!(driven > 1.5, "robot did not drive forward: {driven:.3} m");
    assert!(tilt < 5., "robot tipped while driving: {tilt:.1} deg");
    let (speed, turn) = key_handling(&robot, drive.stick.codes(), 1.);
    assert!(speed > 4., "robot is slow under held keys: {speed:.2} m/s");
    assert!(
        turn > 60.,
        "robot barely turns under held keys: {turn:.0} deg"
    );

    let measure = |app: &mut App, joint_index: usize| -> f32 {
        let mut q = app.world_mut().query::<(&drive::Motor, &ImpulseJoint)>();
        let data = *q
            .iter(app.world())
            .find(|(m, _)| m.0 == joint_index)
            .unwrap()
            .1
            .data
            .as_ref();
        let g = app.world().resource::<Garage>();
        let j = &g.rig.as_ref().unwrap().joints[joint_index];
        let p = app.world().get::<Transform>(g.bodies[j.parent]).unwrap();
        let c = app.world().get::<Transform>(g.bodies[j.child]).unwrap();
        drive::joint_position(p, c, &data, false)
    };

    let keys_for = |component: usize| -> Vec<i32> {
        let mut out = vec![];
        for b in robot.bindings.iter().filter(|b| b.component == component) {
            if let Some(code) = robot
                .controllers
                .iter()
                .find(|c| c.position == b.controller)
                .and_then(|c| c.keys.get(b.key))
                .and_then(|k| k.get(k.len().saturating_sub(2)).copied())
                && !out.contains(&code)
            {
                out.push(code);
            }
        }
        out
    };

    if let Some(servo) = rig
        .joints
        .iter()
        .position(|j| j.kind == ActuatorKind::Servo)
    {
        let rest_servo = measure(&mut app, servo);
        assert!(
            rest_servo.abs() < 0.15,
            "servo weapon sagged before actuation: {rest_servo:.3} rad"
        );
        let keys = keys_for(rig.joints[servo].component);
        assert!(keys.len() >= 2, "servo weapon needs two direction bindings");
        for _ in 0..180 {
            press_native_keys(&mut app, &robot, &[keys[0]]);
            app.update();
        }
        let first = measure(&mut app, servo);
        for _ in 0..180 {
            press_native_keys(&mut app, &robot, &[keys[1]]);
            app.update();
        }
        let second = measure(&mut app, servo);
        assert!(
            (first - second).abs() > 0.7,
            "servo weapon arc too small: first={first:.3}, second={second:.3}"
        );
    }

    let bursts: Vec<_> = rig
        .joints
        .iter()
        .enumerate()
        .filter(|(_, j)| j.kind == ActuatorKind::Burst)
        .map(|(i, _)| i)
        .collect();
    if !bursts.is_empty() {
        let burst_keys: Vec<i32> = bursts
            .iter()
            .flat_map(|&ji| keys_for(rig.joints[ji].component))
            .collect();
        assert!(!burst_keys.is_empty(), "burst joints have no bound keys");
        let mut peaks = vec![0_f32; bursts.len()];
        for f in 0..180 {
            press_native_keys(&mut app, &robot, if f < 20 { &burst_keys } else { &[] });
            app.update();
            for (k, &ji) in bursts.iter().enumerate() {
                peaks[k] = peaks[k].max(measure(&mut app, ji).abs());
            }
        }
        for (k, &ji) in bursts.iter().enumerate() {
            let stroke = (rig.joints[ji].stop - rig.joints[ji].start).abs();
            assert!(
                peaks[k] > 0.9 * stroke,
                "burst joint {ji} did not fire: peak {:.3} of {stroke:.3} rad",
                peaks[k]
            );
            let final_angle = measure(&mut app, ji);
            assert!(
                final_angle.abs() < 0.1,
                "burst joint {ji} did not return: {final_angle:.3} rad"
            );
        }
    }
}

/// The top speed and the largest turn, in degrees, that holding one key for 1.5 s
/// gives. No steering assistance, so a robot that can't be steered by hand shows.
fn key_handling(
    robot: &RobotDefinition,
    keys: impl IntoIterator<Item = i32>,
    level: f32,
) -> (f32, f32) {
    let (mut speed, mut turn) = (0_f32, 0_f32);
    for key in keys {
        let mut app = garage_with(robot.clone());
        for _ in 0..240 {
            app.update();
        }
        let body = app.world().resource::<Garage>().bodies[0];
        apply_key_levels(&mut app, robot, |code| if code == key { level } else { 0. });
        let nose =
            |app: &App| (app.world().get::<Transform>(body).unwrap().rotation * Vec3::NEG_Z).xz();
        let (mut last, mut yaw) = (nose(&app), 0_f32);
        for _ in 0..180 {
            app.update();
            let now = nose(&app);
            yaw += last.angle_to(now);
            last = now;
            let v = app.world().get::<Velocity>(body).unwrap().linear.xz();
            speed = speed.max(v.length());
        }
        turn = turn.max(yaw.abs().to_degrees());
    }
    (speed, turn)
}

/// Scout on skids: its wheels stay a little above the floor, within the reach of
/// their ground sensors, and its hull carries the weight.
fn scout_on_skids() -> (App, RobotDefinition) {
    let (mut app, robot) = native_garage("AI/Team0/Bot0.bot");
    app.update();
    let garage = app.world().resource::<Garage>();
    let wheels: Vec<_> = garage
        .bodies
        .iter()
        .zip(&garage.damage.bodies)
        .filter(|(_, parts)| !parts.wheels.is_empty())
        .map(|(entity, _)| *entity)
        .collect();
    // The floor supports the hull but lets these tyres through.
    for wheel in wheels {
        app.world_mut()
            .entity_mut(wheel)
            .insert(CollisionGroups::new(Group::NONE, Group::NONE));
    }
    for _ in 0..240 {
        app.update();
    }
    (app, robot)
}

#[test]
#[ignore = "requires native Scout"]
fn a_robot_that_stands_on_its_hull_still_turns() {
    let friction = |app: &App| {
        let body = app.world().resource::<Garage>().bodies[0];
        *app.world().get::<Friction>(body).unwrap()
    };
    let (mut app, robot) = scout_on_skids();
    let own = friction(&app);
    press_native_keys(&mut app, &robot, &[17]);
    app.update();
    assert_eq!(friction(&app), own, "a straight run keeps the hull's grip");

    let body = app.world().resource::<Garage>().bodies[0];
    press_native_keys(&mut app, &robot, &[30]);
    let mut turn = 0.;
    for _ in 0..180 {
        app.update();
        turn += app.world().get::<Velocity>(body).unwrap().angular.y / 120.;
    }
    assert_eq!(friction(&app), own, "turning keeps the hull's grip too");
    assert!(
        turn.to_degrees() > 60.,
        "turned {:.0} deg",
        turn.to_degrees()
    );

    app.world_mut().resource_mut::<Garage>().running = false;
    app.update();
    assert_eq!(friction(&app), own, "a robot out of the match brakes fully");
}

#[test]
#[ignore = "requires native SaberTooth, whose wedge rests on the floor"]
fn a_robot_on_its_wheels_keeps_its_hull_friction() {
    let (mut app, robot) = native_garage("AI/Team1/Bot1.bot");
    for _ in 0..240 {
        app.update();
    }
    let body = app.world().resource::<Garage>().bodies[0];
    let own = *app.world().get::<Friction>(body).unwrap();
    press_native_keys(&mut app, &robot, &[30]);
    for _ in 0..60 {
        app.update();
        assert_eq!(*app.world().get::<Friction>(body).unwrap(), own);
    }
}

#[test]
#[ignore = "requires native Big Dog, whose heading arrow points at its chassis's back"]
fn the_stick_leads_with_the_front_that_the_workshop_arrow_shows() {
    let (app, robot) = native_garage("AI/Team11/Bot2.bot");
    let mut app = app;
    app.update();
    assert!((robot.heading - std::f32::consts::PI).abs() < 0.01);
    let garage = app.world().resource::<Garage>();
    let mut map = crate::touch::DriveMap::new(&robot, garage.rig.as_ref().unwrap()).unwrap();
    let pose = *app.world().get::<Transform>(garage.bodies[0]).unwrap();
    assert!(
        map.nose(pose.rotation).z < -0.9,
        "it enters facing its opponent"
    );
    assert_eq!(map.levels(1., 0.), [(17, 1.)], "W is its own Forward key");

    let mut steer = arena_input::Steer::default();
    for pitch in [0_f32, 89., 91., 120.] {
        let rotation = Quat::from_rotation_x(pitch.to_radians()) * pose.rotation;
        let nose = map.nose(rotation).xz();
        assert_eq!(
            map.drive_levels(nose.to_array(), [0., -1.], &mut steer),
            [(17, 1.)],
            "pitching to {pitch}° did not turn the axle around"
        );
    }
    let rolled = map.nose(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2) * pose.rotation);
    assert_eq!(
        map.drive_levels(rolled.xz().to_array(), [0., -1.], &mut steer),
        [(17, 1.)]
    );
    let back = map.nose(Quat::from_rotation_y(std::f32::consts::PI) * pose.rotation);
    assert_eq!(
        map.drive_levels(back.xz().to_array(), [0., -1.], &mut steer),
        map.levels(-1., 0.)
    );
    assert_eq!(garage.instance.front, robot.front(), "the camera agrees");

    // An arrow across the wheels names a side that this robot cannot drive towards.
    let mut sideways = robot.clone();
    sideways.heading = std::f32::consts::FRAC_PI_2;
    let mut app = garage_with(sideways.clone());
    app.update();
    let garage = app.world().resource::<Garage>();
    let mut map = crate::touch::DriveMap::new(&sideways, garage.rig.as_ref().unwrap()).unwrap();
    assert_eq!(
        map.levels(1., 0.),
        [(31, 1.)],
        "its -Z side leads, as built"
    );
    assert_eq!(garage.instance.front, 0., "the camera agrees");
}

#[test]
#[ignore = "requires native C.R.U.S.H.; a drive motor without a control must not brake"]
fn unwired_drive_motors_roll_freely() {
    let wired = crate::test_assets::robot("Teams/Team0/Bot0.bot");
    let mut idling = wired.clone();
    // Its A and D keys use motors 3 and 4 only.
    idling.bindings.retain(|b| ![1, 2].contains(&b.component));
    // Compare equal total thrust: four motors at half power versus two at full.
    let (four, _) = key_handling(&wired, [17], 0.5);
    let (two, _) = key_handling(&idling, [17], 1.);
    let (_, turn) = key_handling(&idling, [30], 1.);
    println!("IDLERS speed {two:.2} of {four:.2} m/s, turn {turn:.0} deg");
    assert!(
        two > 0.8 * four,
        "idle wheels brake: {two:.2} of {four:.2} m/s"
    );
    assert!(turn > 100., "idle wheels stall the turn: {turn:.0} deg");
}
