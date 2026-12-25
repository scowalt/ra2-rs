//! Offscreen GPU check of the experimental parts: flame, cannonball, hovercraft and
//! magnet in a match, the flame in Test Robot, and the parts list before and after
//! `cheatbot2`. The robots are original ones with a part added in memory.
use crate::{
    battle::{MatchCamera, Phase, Session},
    editor::{Dialog, Editor, Mode, catalog::Catalog},
    frontend::{MenuCamera, Navigation, Page},
    gameplay::RobotInstance,
    legacy_ui,
};
use arena_core::{
    Model,
    device::HOVER_HEIGHT,
    robot::{ControlBinding, Controller, MountPlacement, RobotComponent, RobotDefinition},
};
use bevy::{
    camera::RenderTarget,
    input::{ButtonState, keyboard::KeyboardInput, mouse::MouseButtonInput},
    prelude::*,
    render::view::screenshot::{Screenshot, save_to_disk},
    time::TimeUpdateStrategy,
};
use bevy_rapier3d::prelude::Velocity;
use ra2_formats::components::normalize;
use std::sync::Arc;

/// Adds a part so that its own frame ends up at `at` in the robot's frame.
pub(crate) fn fit(
    robot: &mut RobotDefinition,
    catalog: &Catalog,
    reference: &str,
    at: Mat4,
) -> usize {
    let asset = &catalog.components[&normalize(reference)];
    let own_mount = crate::editor::default_socket(&asset.model);
    let socket = asset
        .model
        .attachments
        .iter()
        .find(|a| a.properties.get("id").and_then(|i| i.parse().ok()) == Some(own_mount))
        .map_or(Mat4::IDENTITY, |a| a.transform);
    let (_, rotation, position) = (at * socket).to_scale_rotation_translation();
    robot.components.push(RobotComponent {
        parent: Some(0),
        parent_mount: 0,
        own_mount,
        mounting: MountPlacement {
            position,
            rotation: rotation.normalize(),
            ..default()
        },
        class: asset.definition.value("base").into(),
        definition: asset.reference.clone(),
        settings: default(),
    });
    robot.components.len() - 1
}
fn visible_bounds(model: &Model) -> (Vec3, Vec3) {
    model
        .objects
        .iter()
        .filter(|o| o.visible)
        .flat_map(|o| o.positions())
        .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(a, b), p| {
            (a.min(p), b.max(p))
        })
}
fn hull(robot: &RobotDefinition) -> (Vec3, Vec3) {
    visible_bounds(robot.chassis.model.as_ref().unwrap())
}
fn power(robot: &mut RobotDefinition, catalog: &Catalog) {
    for (class, reference) in [
        ("AirTank", "Components\\airtank.txt"),
        ("Battery", "Components\\battery1.txt"),
    ] {
        if !robot.components.iter().any(|c| c.class == class) {
            fit(
                robot,
                catalog,
                reference,
                Mat4::from_translation(Vec3::Y * 0.1),
            );
        }
    }
}
/// The part in the robot's nose, pointing forward: its outlet at half the hull's
/// height, or its underside on the hull's floor when that is higher.
pub(crate) fn arm(robot: &mut RobotDefinition, catalog: &Catalog, reference: &str) -> usize {
    power(robot, catalog);
    let (min, max) = hull(robot);
    let model = &catalog.components[&normalize(reference)].model;
    let (low, high) = visible_bounds(model);
    let front: Vec<_> = model
        .objects
        .iter()
        .filter(|o| o.visible)
        .flat_map(|o| o.positions())
        .filter(|p| p.z > high.z - 0.02)
        .map(|p| p.y)
        .collect();
    let outlet = front.iter().sum::<f32>() / front.len() as f32;
    let height = ((min.y + max.y) * 0.5 - outlet).max(min.y - low.y);
    let at = Vec3::new((min.x + max.x) * 0.5, height, min.z + high.z - 0.15);
    fit(
        robot,
        catalog,
        reference,
        Mat4::from_translation(at) * Mat4::from_rotation_y(std::f32::consts::PI),
    )
}
/// Above and across a small hull, for a part whose aim does not matter.
#[cfg(test)]
pub(crate) fn roof() -> Mat4 {
    Mat4::from_translation(Vec3::Y * 0.6)
}
/// Scout's hull and electronics on one stock hovercraft engine, without wheels.
/// The engine hangs below the middle of the hull, or 20 cm behind it.
pub(crate) fn hover_robot(catalog: &Catalog, center: bool) -> (RobotDefinition, usize) {
    let path = catalog.root.join("AI/Team0/Bot0.bot");
    let mut robot = ra2_formats::bot::decode(&std::fs::read(path).unwrap()).unwrap();
    let mut index = 0;
    robot.components.retain(|c| {
        index += 1;
        index == 1
            || (c.parent == Some(0) && matches!(c.class.as_str(), "ControlBoard" | "Battery"))
    });
    robot.bindings.clear();
    robot.controllers.clear();
    robot.name = "Hover Scout".into();
    power(&mut robot, catalog);
    let (min, max) = hull(&robot);
    let middle = (min + max) * 0.5 + Vec3::Z * if center { 0. } else { 0.2 };
    let engine = fit(
        &mut robot,
        catalog,
        "Components\\hovercraft.txt",
        Mat4::from_translation(middle.with_y(min.y)),
    );
    (robot, engine)
}
fn control(robot: &mut RobotDefinition, name: &str, kind: u32, keys: &[i32]) -> [i32; 2] {
    let position = (0..)
        .map(|i| [i % 4, i / 4])
        .find(|p| !robot.controllers.iter().any(|c| c.position == *p))
        .unwrap();
    robot.controllers.push(Controller {
        name: format!("Name: {name}"),
        position,
        kind,
        keys: keys.iter().map(|k| vec![0, 0, *k, 0]).collect(),
    });
    position
}
fn wire(robot: &mut RobotDefinition, component: usize, controller: [i32; 2], actions: &[&str]) {
    for (key, action) in actions.iter().enumerate() {
        robot.bindings.push(ControlBinding {
            component,
            action: (*action).into(),
            controller,
            key,
        });
    }
}
/// Space.
pub(crate) fn wire_button(robot: &mut RobotDefinition, component: usize, action: &str) {
    let position = control(robot, "Device", 4, &[57]);
    wire(robot, component, position, &[action]);
}
/// W/S and A/D.
pub(crate) fn wire_hover(robot: &mut RobotDefinition, engine: usize) {
    let forward = control(robot, "Forward", 1, &[17, 31]);
    wire(robot, engine, forward, &["Forward", "Backward"]);
    let turn = control(robot, "LeftRight", 1, &[30, 32]);
    wire(robot, engine, turn, &["Left", "Right"]);
}

pub(crate) struct DeviceCheckPlugin;
#[derive(Resource)]
struct Target(Handle<Image>);
#[derive(Default)]
struct Check {
    case: usize,
    step: usize,
    wait: usize,
    release: Option<Entity>,
    before: f32,
    zone: usize,
}
impl Plugin for DeviceCheckPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f64(1. / 60.),
        ))
        .add_systems(
            Startup,
            setup
                .after(crate::battle::setup)
                .after(crate::frontend::FrontendSetup),
        )
        .add_systems(Update, run.after(legacy_ui::Paint));
    }
}
#[allow(clippy::type_complexity)]
fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    cameras: Query<Entity, Or<(With<MatchCamera>, With<MenuCamera>)>>,
) {
    let image = images.add(Image::new_target_texture(
        800,
        600,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    for camera in &cameras {
        commands
            .entity(camera)
            .insert(RenderTarget::Image(image.clone().into()));
    }
    commands.insert_resource(Target(image));
}
fn shot(world: &mut World, name: &str) {
    let image = world.resource::<Target>().0.clone();
    world
        .spawn(Screenshot::image(image))
        .observe(save_to_disk(format!("logs/device-{name}.png")));
}
fn key(world: &mut World, code: KeyCode, down: bool) {
    let mut keys = world.resource_mut::<ButtonInput<KeyCode>>();
    if down {
        keys.press(code);
    } else {
        keys.release(code);
    }
}
fn robot(world: &World, index: usize) -> &RobotInstance {
    &world.resource::<Session>().robots[index]
}
fn root(world: &World, index: usize) -> Transform {
    *world
        .get::<Transform>(robot(world, index).bodies[0])
        .unwrap()
}
fn gap(world: &World) -> f32 {
    root(world, 0)
        .translation
        .distance(root(world, 1).translation)
}
struct Case {
    name: &'static str,
    part: &'static str,
    key: KeyCode,
    /// Between the robots' centres.
    gap: f32,
    /// Frames from the press to the picture, and from there to the last check.
    frames: [usize; 2],
}
const CASES: [Case; 4] = [
    Case {
        name: "flame",
        part: "Components\\flamethrower.txt",
        key: KeyCode::Space,
        gap: 2.2,
        frames: [45, 15],
    },
    Case {
        name: "cannonball",
        part: "Components\\cannon1.txt",
        key: KeyCode::Space,
        gap: 5.5,
        frames: [4, 60],
    },
    Case {
        name: "hovercraft",
        part: "Components\\hovercraft.txt",
        key: KeyCode::KeyW,
        gap: 9.,
        frames: [20, 30],
    },
    Case {
        name: "magnet",
        part: "Components\\magnet.txt",
        key: KeyCode::Space,
        gap: 3.4,
        frames: [30, 60],
    },
];
fn contestant(catalog: &Catalog, case: &Case) -> RobotDefinition {
    if case.name == "hovercraft" {
        let (mut robot, engine) = hover_robot(catalog, true);
        wire_hover(&mut robot, engine);
        return robot;
    }
    let path = catalog.root.join("AI/Team2/Bot0.bot");
    let mut robot = ra2_formats::bot::decode(&std::fs::read(path).unwrap()).unwrap();
    robot.bindings.clear();
    robot.controllers.clear();
    let part = arm(&mut robot, catalog, case.part);
    wire_button(
        &mut robot,
        part,
        match case.name {
            "flame" => "Fire burst",
            "cannonball" => "Fire",
            _ => "Activate",
        },
    );
    robot
}
fn start(world: &mut World, case: &Case) {
    let first = contestant(world.resource::<Catalog>(), case);
    // Without wiring the computer player cannot move the target.
    let mut second = first.clone();
    second.bindings.clear();
    if case.name == "hovercraft" {
        second = contestant(world.resource::<Catalog>(), &CASES[0]);
        second.bindings.clear();
    }
    world.resource_mut::<Navigation>().page = Page::Exhibition;
    let mut s = world.resource_mut::<Session>();
    s.choose_mode(arena_core::match_rules::Mode::Deathmatch);
    for (slot, robot) in [first, second].into_iter().enumerate() {
        let mut entry = s.library[0].clone();
        entry.robot = Arc::new(robot);
        s.selected[slot] = Some(s.library.len());
        s.library.push(entry);
    }
    s.arena = s.arenas.iter().position(|a| a.key == "box").unwrap_or(0);
    s.hazards = false;
    s.after_match = Page::Exhibition;
    s.start = true;
}
/// Robot 1 near the middle of the arena, robot 2 in front of it.
fn place(world: &mut World, gap: f32) {
    world.resource_mut::<Session>().phase = Phase::Playing;
    let ahead = (root(world, 0).rotation * Vec3::NEG_Z)
        .with_y(0.)
        .normalize();
    for (index, target) in [(0, -ahead * gap * 0.4), (1, ahead * gap * 0.6)] {
        let by = (target - root(world, index).translation).with_y(0.);
        for body in robot(world, index).bodies.clone() {
            world.get_mut::<Transform>(body).unwrap().translation += by;
            *world.get_mut::<Velocity>(body).unwrap() = Velocity::zero();
        }
    }
    let follow = &mut world.resource_mut::<Session>().follow;
    follow.cycle();
    follow.orbit(Vec2::new(-125., -22.));
    follow.zoom(3.);
}
fn received(world: &World) -> f32 {
    robot(world, 1).damage.health.received
}
fn during(world: &World, case: &Case) {
    let device = &robot(world, 0).devices[0];
    match case.name {
        "cannonball" => {
            let ball = world
                .get::<Transform>(device.ball.unwrap())
                .unwrap()
                .translation;
            assert!(device.flying(), "no shot");
            assert!(ball.distance(root(world, 0).translation) < 6., "{ball}");
        }
        "hovercraft" => {
            assert!(
                (device.reach - HOVER_HEIGHT).abs() < 0.12,
                "{}",
                device.reach
            );
        }
        _ => assert!(device.shown > 0.9, "{} is off", case.name),
    }
    let visible = device
        .visuals
        .iter()
        .filter(|e| world.get::<Visibility>(**e) != Some(&Visibility::Hidden))
        .count();
    assert_eq!(visible, device.visuals.len(), "{} sprites", case.name);
}
fn after(world: &World, case: &Case, before: f32) {
    let score = world.resource::<Session>().score;
    match case.name {
        "flame" | "cannonball" => {
            assert!(received(world) > before + 20., "{} did not hurt", case.name);
            assert!(score[0] > 0. && score[1] == 0., "{score:?}");
        }
        "hovercraft" => assert!(gap(world) < case.gap - 1.5, "it did not fly forward"),
        _ => assert!(gap(world) < case.gap - 0.05, "no pull: {}", gap(world)),
    }
    info!(
        "PASS: {} in a match: damage {:.0}, score {:?}, gap {:.2} m",
        case.name,
        received(world) - before,
        score,
        gap(world)
    );
}
fn click(world: &mut World, name: &str) -> Entity {
    let output = world.resource::<legacy_ui::Output>();
    let hit = output
        .hits
        .iter()
        .rev()
        .find(|h| h.name == name)
        .unwrap_or_else(|| panic!("Missing control {name}"));
    let point = output.origin + hit.rect.intersect(hit.clip).center() * output.scale;
    press_mouse(world, point)
}
fn press_mouse(world: &mut World, point: Vec2) -> Entity {
    let (window, mut data) = world
        .query::<(Entity, &mut Window)>()
        .single_mut(world)
        .unwrap();
    data.set_cursor_position(Some(point));
    world.write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: ButtonState::Pressed,
        window,
    });
    window
}
fn offered(world: &World) -> Vec<String> {
    world.resource::<legacy_ui::State>().cells["components grid"]
        .iter()
        .map(|c| c.key.clone())
        .collect()
}
fn experimental(world: &World) -> usize {
    let offered = offered(world);
    CASES
        .iter()
        .filter(|c| offered.contains(&format!("component:{}", normalize(c.part))))
        .count()
}
/// Unsorted parts, the experimental ones among them, are at the end of the list.
fn scroll_to_end(world: &mut World) {
    let last = offered(world).len().saturating_sub(5);
    let mut ui = world.resource_mut::<legacy_ui::State>();
    ui.scroll.insert("components grid".into(), last);
    ui.revision += 1;
}
fn show(world: &mut World, mode: Mode) {
    let mut editor = world.resource_mut::<Editor>();
    editor.mode = mode;
    editor.category = "mechanics".into();
    editor.ui_revision += 1;
}
/// Presses the mouse on the zone's outline where no part is in front of it.
fn click_zone(world: &mut World) -> (Entity, usize) {
    let output = world.resource::<legacy_ui::Output>();
    let view = world.resource::<crate::editor::viewport::View>();
    let robot = &world.resource::<Editor>().document.robot;
    let region = output.regions["3d wiring placeholder"];
    let (point, component) = (0..region.width() as usize)
        .step_by(4)
        .flat_map(|x| {
            (0..region.height() as usize)
                .step_by(4)
                .map(move |y| (x, y))
        })
        .find_map(|(x, y)| {
            let point = region.min + Vec2::new(x as f32, y as f32);
            if view.pick(point, region, true).is_some() {
                return None;
            }
            let pick = view.pick_zone(robot, point, region)?;
            Some((output.origin + point * output.scale, pick.component))
        })
        .expect("the zone cannot be reached in the Wiring view");
    (press_mouse(world, point), component)
}
fn workshop(world: &mut World, check: &mut Check) {
    match check.step {
        0 => {
            let robot = contestant(world.resource::<Catalog>(), &CASES[0]);
            world.resource_mut::<Editor>().document.load(robot);
            world.resource_mut::<Navigation>().page = Page::Workshop;
            show(world, Mode::Test);
            check.wait = 60;
        }
        1 => {
            key(world, KeyCode::Space, true);
            check.wait = 40;
        }
        2 => {
            let garage = world.resource::<crate::garage::Garage>();
            assert!(garage.devices[0].shown > 0.9, "no flame in Test Robot");
            shot(world, "garage-flame");
            check.wait = 5;
        }
        3 => {
            key(world, KeyCode::Space, false);
            show(world, Mode::Components);
            check.wait = 30;
        }
        4 => {
            assert_eq!(
                experimental(world),
                0,
                "hidden parts are offered by default"
            );
            check.before = offered(world).len() as f32;
            scroll_to_end(world);
            check.wait = 5;
        }
        5 => {
            shot(world, "workshop-default");
            check.wait = 5;
        }
        6 => {
            show(world, Mode::Overview);
            check.wait = 20;
        }
        7 => {
            check.release = Some(click(world, "bot name textbox"));
            check.wait = 5;
        }
        8 => {
            let window = check.release.take().unwrap();
            world.write_message(MouseButtonInput {
                button: MouseButton::Left,
                state: ButtonState::Released,
                window,
            });
            check.wait = 5;
        }
        9 => {
            let window = world
                .query_filtered::<Entity, With<Window>>()
                .single(world)
                .unwrap();
            let press = |code, logical_key, text: Option<&str>| KeyboardInput {
                key_code: code,
                logical_key,
                state: ButtonState::Pressed,
                text: text.map(Into::into),
                repeat: false,
                window,
            };
            use bevy::input::keyboard::Key;
            for _ in 0..32 {
                world.write_message(press(KeyCode::End, Key::End, None));
                world.write_message(press(KeyCode::Backspace, Key::Backspace, None));
            }
            world.write_message(press(
                KeyCode::KeyC,
                Key::Character("c".into()),
                Some("cheatbot2"),
            ));
            world.write_message(press(KeyCode::Enter, Key::Enter, None));
            check.wait = 10;
        }
        10 => {
            let editor = world.resource::<Editor>();
            assert!(editor.experimental, "the name box did not take the text");
            assert_ne!(editor.document.robot.name, "cheatbot2");
            show(world, Mode::Components);
            check.wait = 30;
        }
        11 => {
            assert_eq!(experimental(world), CASES.len());
            // An installation can hold more parts with the same mark.
            assert!(offered(world).len() >= check.before as usize + CASES.len());
            scroll_to_end(world);
            check.wait = 5;
        }
        12 => {
            shot(world, "workshop-cheatbot2");
            check.wait = 5;
        }
        13 => {
            let path = world.resource::<Catalog>().root.join("AI/Team13/Bot2.bot");
            let robot = ra2_formats::bot::decode(&std::fs::read(path).unwrap()).unwrap();
            let mut editor = world.resource_mut::<Editor>();
            editor.document.load(robot);
            editor.selected_controller = Some(0);
            show(world, Mode::Wiring);
            check.wait = 30;
        }
        14 => {
            shot(world, "workshop-zone");
            let (window, component) = click_zone(world);
            check.release = Some(window);
            check.zone = component;
            check.wait = 5;
        }
        15 => {
            let window = check.release.take().unwrap();
            world.write_message(MouseButtonInput {
                button: MouseButton::Left,
                state: ButtonState::Released,
                window,
            });
            check.wait = 10;
        }
        16 => {
            let editor = world.resource::<Editor>();
            let opened = matches!(editor.dialog, Some(Dialog::Connection));
            assert_eq!(opened, editor.zone_wiring, "a click on the zone");
            assert!(!opened || editor.selected == Some(check.zone));
            shot(world, "workshop-zone-wiring");
            check.wait = 20;
        }
        _ => {
            info!("PASS: Test Robot flame, experimental parts only after cheatbot2, zone wiring");
            world.write_message(AppExit::Success);
        }
    }
}
fn run(world: &mut World, mut check: Local<Check>) {
    if check.wait > 0 {
        check.wait -= 1;
        return;
    }
    let Some(case) = CASES.get(check.case) else {
        workshop(world, &mut check);
        check.step += 1;
        return;
    };
    match check.step {
        0 => {
            check.wait = 12;
            start(world, case);
        }
        1 => {
            let s = world.resource::<Session>();
            assert_eq!(
                world.resource::<Navigation>().page,
                Page::Match,
                "{:?}",
                s.error
            );
            assert_eq!(s.robots.len(), 2);
            place(world, case.gap);
            check.wait = 60;
        }
        2 => {
            check.before = received(world);
            key(world, case.key, true);
            check.wait = case.frames[0] - 1;
        }
        3 => {
            during(world, case);
            shot(world, case.name);
            check.wait = case.frames[1];
        }
        4 => {
            after(world, case, check.before);
            key(world, case.key, false);
            world.resource_mut::<Navigation>().page = Page::Main;
            check.wait = 5;
        }
        _ => {
            assert!(world.resource::<Session>().robots.is_empty());
            assert_eq!(
                world
                    .query::<&crate::gameplay::RobotOwner>()
                    .iter(world)
                    .count(),
                0,
                "a cannonball or a robot leaked"
            );
            check.case += 1;
            check.step = 0;
            return;
        }
    }
    check.step += 1;
}
