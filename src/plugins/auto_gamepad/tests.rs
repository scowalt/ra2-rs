use super::*;
use crate::{
    battle::{self, Phase},
    gamepad::{
        GamepadPlugin, label,
        tests::{joystick_record, pads, set, wired},
    },
    gameplay::{RobotBody, RobotInstance},
    garage::tests::{enable_player_input, garage_with, native_garage},
    multiplayer::{
        Multiplayer,
        prediction::{levels, tests::client_with_pad},
        world,
    },
    plugins::tests::install,
    settings::EngineSettings,
};
use arena_core::health::PartHealth;
use ra2_formats::bot_input::JoystickInput;

fn switch(app: &mut App, enabled: bool) {
    let mut settings = app.world_mut().resource_mut::<EngineSettings>();
    if enabled {
        settings.plugins.insert(ID.into());
    } else {
        settings.plugins.remove(ID);
    }
    app.update();
}

#[test]
fn client_keeps_wired_trigger_and_releases_only_the_extra_inputs() {
    let robot = wired(&[
        (4, &[joystick_record(0, 5)], &["Fire"]),
        (4, &[BotInput::Key(57).record()], &["Fire"]),
        (4, &[joystick_record(1, 17)], &["Fire"]),
    ]);
    let (mut app, pad) = client_with_pad(robot);
    install(&mut app, ID, false);
    set(&mut app, pad, GamepadButton::RightTrigger2, 1.);
    set(&mut app, pad, GamepadButton::East, 1.);
    assert_eq!(levels(app.world()), [255, 0, 0]);
    switch(&mut app, true);
    assert_eq!(levels(app.world()), [255, 0, 255]);
    set(&mut app, pad, GamepadButton::South, 1.);
    for enabled in [false, true, false] {
        switch(&mut app, enabled);
        for _ in 0..3 {
            app.update();
        }
        let sent = levels(app.world());
        println!("Automatic Gamepad {enabled}: client levels {sent:?}");
        assert_eq!(
            sent,
            if enabled {
                [255, 255, 255]
            } else {
                [255, 0, 0]
            }
        );
    }
    assert_eq!(app.world().resource::<Pads>().pressed, None);
    let second = app.world_mut().spawn(Gamepad::default()).id();
    switch(&mut app, true);
    assert_eq!(levels(app.world()), [255, 255, 0]);
    set(&mut app, second, GamepadButton::East, 1.);
    switch(&mut app, false);
    assert_eq!(levels(app.world()), [255, 0, 255]);
}

#[test]
fn a_held_trigger_drives_a_keyboard_only_robot_only_while_enabled() {
    let (mut app, [pad]) = pads();
    let mut robot = wired(&[(4, &[BotInput::Key(57).record()], &["Spin Clockwise"])]);
    let mut board = robot.components[0].clone();
    board.class = "ControlBoard".into();
    robot.components.push(board);
    let mut player = RobotInstance::new(1, Entity::PLACEHOLDER, default());
    player.bodies.push(
        app.world_mut()
            .spawn((RobotBody, Transform::default()))
            .id(),
    );
    player.damage.health.parts = vec![PartHealth::new(100., true); robot.components.len()];
    player.document = Some(robot);
    app.insert_resource(Session {
        phase: Phase::Playing,
        robots: vec![player],
        ..default()
    })
    .insert_resource(Navigation {
        page: Page::Match,
        back: Page::Main,
    })
    .insert_resource(crate::config::Config::load(std::path::Path::new("@embedded")).unwrap())
    .init_resource::<crate::editor::catalog::Catalog>()
    .init_resource::<Assets<Mesh>>()
    .init_resource::<Assets<Image>>()
    .init_resource::<Assets<StandardMaterial>>()
    .init_resource::<ButtonInput<KeyCode>>()
    .add_systems(Update, battle::lifecycle);
    install(&mut app, ID, false);
    set(&mut app, pad, GamepadButton::RightTrigger2, 1.);
    let drive = |app: &App| app.world().resource::<Session>().robots[0].commands[1].drive;
    assert_eq!(drive(&app), 0.);
    switch(&mut app, true);
    assert_eq!(drive(&app), 1.);
    switch(&mut app, false);
    assert_eq!(drive(&app), 0.);
    app.world_mut().resource_mut::<Session>().network = true;
    app.init_resource::<Multiplayer>()
        .init_resource::<Time<Real>>()
        .init_resource::<world::AuthoritativeInputs>()
        .add_systems(FixedUpdate, world::controls);
    app.world_mut().resource_mut::<Multiplayer>().host = true;
    for enabled in [false, true, false] {
        switch(&mut app, enabled);
        app.world_mut().run_schedule(FixedUpdate);
        assert_eq!(drive(&app), f32::from(enabled));
    }
}

#[test]
fn automatic_codes_and_the_input_table_agree() {
    use pad::Button as B;
    for (source, name) in [
        (Source::Button(B::LeftTrigger), "Pad LT"),
        (Source::Button(B::RightTrigger), "Pad RT"),
        (Source::Button(B::South), "Pad A"),
        (Source::Button(B::East), "Pad B"),
        (Source::Button(B::West), "Pad X"),
        (Source::Button(B::North), "Pad Y"),
        (Source::Button(B::LeftBumper), "Pad LB"),
        (Source::Button(B::RightBumper), "Pad RB"),
        (Source::Positive(Axis::RightX), "R Stick Right"),
        (Source::Negative(Axis::RightX), "R Stick Left"),
        (Source::Positive(Axis::RightY), "R Stick Up"),
        (Source::Negative(Axis::RightY), "R Stick Down"),
        (Source::Positive(Axis::DPadX), "D-Pad Right"),
        (Source::Negative(Axis::DPadX), "D-Pad Left"),
        (Source::Positive(Axis::DPadY), "D-Pad Up"),
        (Source::Negative(Axis::DPadY), "D-Pad Down"),
    ] {
        assert_eq!(label(JoystickInput::new(0, code(source)).unwrap()), name);
    }
}

fn drive_with_stick(stick: Vec2) -> (Vec3, f32) {
    let (app, _) = native_garage("Teams/Team0/Bot0.bot");
    drive(app, stick, false)
}

fn drive(mut app: App, stick: Vec2, wired: bool) -> (Vec3, f32) {
    enable_player_input(&mut app);
    app.add_plugins(GamepadPlugin);
    install(&mut app, ID, false);
    let pad = app.world_mut().spawn(Gamepad::default()).id();
    for _ in 0..240 {
        app.update();
    }
    let body = app.world().resource::<Garage>().bodies[0];
    let start = *app.world().get::<Transform>(body).unwrap();
    {
        let mut g = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
        g.analog_mut().set(GamepadAxis::LeftStickX, stick.x);
        g.analog_mut().set(GamepadAxis::LeftStickY, stick.y);
    }
    let drives = |app: &App| {
        app.world()
            .resource::<Garage>()
            .commands
            .iter()
            .map(|c| c.drive)
            .collect::<Vec<_>>()
    };
    app.update();
    let off = drives(&app);
    switch(&mut app, true);
    let on = drives(&app);
    switch(&mut app, false);
    assert_eq!(drives(&app), off);
    assert!(on.iter().any(|&level| level != 0.));
    if wired {
        assert_eq!(on, off, "the stick is already wired");
    } else {
        assert!(off.iter().all(|&level| level == 0.));
    }
    switch(&mut app, true);
    for _ in 0..60 {
        app.update();
    }
    let end = *app.world().get::<Transform>(body).unwrap();
    let nose = start.rotation * Vec3::NEG_Z;
    let travel = (end.translation - start.translation).dot(nose);
    let yaw = (end.rotation * start.rotation.inverse())
        .to_euler(EulerRot::YXZ)
        .0;
    (Vec3::new(travel, 0.0, 0.0), yaw)
}

#[test]
#[ignore = "requires native robot and garage assets"]
fn left_stick_forward_drives_the_robot_nose_first() {
    let (travel, _) = drive_with_stick(Vec2::new(0.0, 1.0));
    assert!(travel.x > 0.2, "robot moved {} along its nose", travel.x);
}

#[test]
#[ignore = "requires native robot and garage assets"]
fn left_stick_right_turns_the_robot_clockwise_from_above() {
    let (_, yaw) = drive_with_stick(Vec2::new(1.0, 0.0));
    assert!(yaw < -0.2, "yaw changed by {yaw}");
}

#[test]
#[ignore = "requires native robot and garage assets"]
fn a_stick_bound_in_the_workshop_replaces_the_automatic_drive() {
    // W, S, A, D become the left stick turned upside down: the automatic mapping would drive
    // the other way, so the direction shows which of the two was used.
    let mut robot = crate::test_assets::robot("Teams/Team0/Bot0.bot");
    for record in robot.controllers.iter_mut().flat_map(|c| &mut c.keys) {
        let code = match BotInput::parse(record) {
            Some(BotInput::Key(17)) => 2,
            Some(BotInput::Key(31)) => 3,
            Some(BotInput::Key(30)) => 0,
            Some(BotInput::Key(32)) => 1,
            _ => continue,
        };
        *record = joystick_record(0, code);
    }
    let robot = ra2_formats::bot::decode(&ra2_formats::bot::encode(&robot).unwrap()).unwrap();
    let (travel, _) = drive(garage_with(robot), Vec2::new(0.0, 1.0), true);
    assert!(travel.x < -0.2, "robot moved {} along its nose", travel.x);
}
