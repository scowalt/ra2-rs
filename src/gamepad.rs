//! Read the joystick inputs saved in Wiring and capture new bindings.
use arena_input::pad;
use bevy::{
    input::{
        InputSystems,
        gamepad::{Gamepad, GamepadAxis, GamepadButton},
    },
    prelude::*,
};
use ra2_formats::bot_input::{JOYSTICK_INPUTS, JoystickInput};

/// How a pad produces the level of one native joystick input.
enum Reading {
    Positive(GamepadAxis),
    Negative(GamepadAxis),
    Button(GamepadButton),
    /// Level of the first button while the opposite one is up.
    Hat(GamepadButton, GamepadButton),
}
use Reading::{Button, Hat, Negative, Positive};

/// Native joystick code, label and source of every pad input. The codes are the ones DirectInput
/// reports for an Xbox pad, which is what the original game stores: down is +Y, the triggers are
/// the two halves of Z.
const INPUTS: [(usize, &str, Reading); 24] = [
    (0, "L Stick Right", Positive(GamepadAxis::LeftStickX)),
    (1, "L Stick Left", Negative(GamepadAxis::LeftStickX)),
    (2, "L Stick Down", Negative(GamepadAxis::LeftStickY)),
    (3, "L Stick Up", Positive(GamepadAxis::LeftStickY)),
    (4, "Pad LT", Button(GamepadButton::LeftTrigger2)),
    (5, "Pad RT", Button(GamepadButton::RightTrigger2)),
    (6, "R Stick Right", Positive(GamepadAxis::RightStickX)),
    (7, "R Stick Left", Negative(GamepadAxis::RightStickX)),
    (8, "R Stick Down", Negative(GamepadAxis::RightStickY)),
    (9, "R Stick Up", Positive(GamepadAxis::RightStickY)),
    (16, "Pad A", Button(GamepadButton::South)),
    (17, "Pad B", Button(GamepadButton::East)),
    (18, "Pad X", Button(GamepadButton::West)),
    (19, "Pad Y", Button(GamepadButton::North)),
    (20, "Pad LB", Button(GamepadButton::LeftTrigger)),
    (21, "Pad RB", Button(GamepadButton::RightTrigger)),
    (22, "Pad Back", Button(GamepadButton::Select)),
    (23, "Pad Start", Button(GamepadButton::Start)),
    (24, "Pad L3", Button(GamepadButton::LeftThumb)),
    (25, "Pad R3", Button(GamepadButton::RightThumb)),
    (
        48,
        "D-Pad Up",
        Hat(GamepadButton::DPadUp, GamepadButton::DPadDown),
    ),
    (
        49,
        "D-Pad Right",
        Hat(GamepadButton::DPadRight, GamepadButton::DPadLeft),
    ),
    (
        50,
        "D-Pad Down",
        Hat(GamepadButton::DPadDown, GamepadButton::DPadUp),
    ),
    (
        51,
        "D-Pad Left",
        Hat(GamepadButton::DPadLeft, GamepadButton::DPadRight),
    ),
];

/// Level 0..=1 of every native joystick input of one pad.
pub(crate) type Levels = [f32; JOYSTICK_INPUTS];

fn read(pad: &Gamepad) -> Levels {
    let mut levels = [0.0; JOYSTICK_INPUTS];
    for (code, _, reading) in &INPUTS {
        let raw = match *reading {
            Positive(axis) => pad.get(axis).unwrap_or(0.0),
            Negative(axis) => -pad.get(axis).unwrap_or(0.0),
            Button(button) => pad.get(button).unwrap_or(0.0),
            Hat(on, off) => f32::from(pad.pressed(on)) - f32::from(pad.pressed(off)),
        };
        levels[*code] = pad::dead_zone(raw).max(0.0);
    }
    levels
}

#[derive(Resource, Default)]
pub(crate) struct Pads {
    devices: Vec<(Entity, Option<Levels>)>,
    pub pressed: Option<JoystickInput>,
    /// Extra levels last for one frame. They never count as new presses in Wiring.
    pub keys: Vec<(i32, f32)>,
    pub missing: Option<Levels>,
}

impl Pads {
    pub fn connected(&self) -> impl Iterator<Item = &Levels> {
        self.devices
            .iter()
            .filter_map(|(_, levels)| levels.as_ref())
    }

    pub fn key(&self, code: i32) -> f32 {
        self.keys
            .iter()
            .filter(|(c, _)| *c == code)
            .map(|(_, l)| *l)
            .fold(0., f32::max)
    }

    pub fn joystick(&self, input: JoystickInput) -> f32 {
        self.devices
            .get(input.device)
            .and_then(|(_, levels)| levels.as_ref())
            .or(self.missing.as_ref())
            .map_or(0., |levels| levels[input.code()])
    }
}

/// Name of a joystick slot for the Workshop, e.g. `L Stick Up`, `Pad A` or `P2 D-Pad Left`.
pub fn label(input: JoystickInput) -> String {
    let name = INPUTS
        .iter()
        .find(|(code, ..)| *code == input.code())
        .map_or_else(|| input.native_name(), |(_, name, _)| (*name).into());
    match input.device {
        0 => name,
        n => format!("P{} {name}", n + 1),
    }
}

pub struct GamepadPlugin;

impl Plugin for GamepadPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Pads>()
            .add_systems(PreUpdate, update.after(InputSystems));
    }
}

pub(crate) fn update(pads: Query<(Entity, &Gamepad)>, mut s: ResMut<Pads>) {
    s.keys.clear();
    s.missing = None;
    let before = s.devices.clone();
    for (_, levels) in &mut s.devices {
        *levels = None;
    }
    // Bevy keeps the entity of a pad that reconnects. Known pads go first, so that a new one
    // never takes the place of a pad that is still connected.
    let (known, new): (Vec<_>, Vec<_>) = pads
        .iter()
        .partition(|(entity, _)| before.iter().any(|(e, _)| e == entity));
    for (entity, pad) in known.into_iter().chain(new) {
        let place = s
            .devices
            .iter()
            .position(|(e, _)| *e == entity)
            .or_else(|| s.devices.iter().position(|(_, levels)| levels.is_none()));
        let slot = (entity, Some(read(pad)));
        match place {
            Some(place) => s.devices[place] = slot,
            None => s.devices.push(slot),
        }
    }
    s.pressed = s
        .devices
        .iter()
        .zip(&before)
        .enumerate()
        .filter_map(|(device, ((entity, now), (old, before)))| {
            let (now, before) = (now.as_ref()?, before.as_ref()?);
            (entity == old).then_some((0..JOYSTICK_INPUTS).filter_map(move |code| {
                (now[code] > 0.5 && before[code] <= 0.5)
                    .then(|| Some((now[code], JoystickInput::new(device, code)?)))?
            }))
        })
        .flatten()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, input)| input);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use bevy::input::gamepad::GamepadInput;
    use ra2_formats::bot_input::BotInput;

    use arena_core::{
        mechanism::{Command, Controls},
        robot::{ControlBinding, Controller, RobotDefinition},
    };

    pub(crate) fn pads<const N: usize>() -> (App, [Entity; N]) {
        let mut app = App::new();
        app.add_plugins(GamepadPlugin);
        let pads = [(); N].map(|()| app.world_mut().spawn(Gamepad::default()).id());
        app.update();
        (app, pads)
    }

    /// Sets one stick axis or analog button and runs a frame.
    pub(crate) fn set(app: &mut App, pad: Entity, input: impl Into<GamepadInput>, value: f32) {
        let mut pad = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
        pad.analog_mut().set(input.into(), value);
        app.update();
    }

    pub(crate) fn joystick_record(device: usize, code: usize) -> Vec<i32> {
        BotInput::Joystick(JoystickInput::new(device, code).unwrap()).record()
    }

    /// Kind, input records and the action each input triggers on the control's own motor.
    pub(crate) type Control<'a> = (u32, &'a [Vec<i32>], &'a [&'a str]);

    /// A robot with one motor per control, saved to BOT bytes and read back.
    pub(crate) fn wired(controls: &[Control]) -> RobotDefinition {
        let mut robot = arena_core::editor::Workshop::new().robot;
        robot.chassis.bottom = arena_core::editor::chassis::rectangle(600., 600.);
        robot.chassis.top = robot.chassis.bottom.clone();
        arena_core::editor::chassis::rebuild(&mut robot.chassis).unwrap();
        for (i, (kind, keys, actions)) in controls.iter().enumerate() {
            let mut motor = robot.components[0].clone();
            motor.parent = Some(0);
            motor.class = "SpinMotor".into();
            motor.definition = "Components\\motor.txt".into();
            robot.components.push(motor);
            let position = [i as i32, 0];
            robot.controllers.push(Controller {
                name: format!("Name: {i}"),
                position,
                kind: *kind,
                keys: keys.to_vec(),
            });
            for (key, action) in actions.iter().enumerate() {
                robot.bindings.push(ControlBinding {
                    component: i + 1,
                    action: (*action).into(),
                    controller: position,
                    key,
                });
            }
        }
        let bytes = ra2_formats::bot::encode(&robot).unwrap();
        ra2_formats::bot::decode(&bytes).unwrap()
    }

    fn evaluate(app: &App, robot: &RobotDefinition, controls: &mut Controls) -> Vec<Command> {
        let keys = ButtonInput::<KeyCode>::default();
        controls.evaluate(
            robot,
            &crate::editor::controls::samples(robot, &keys, app.world().get_resource(), true),
        )
    }

    #[test]
    fn pad_bindings_saved_in_a_bot_drive_analog_switch_and_button_controls() {
        let robot = wired(&[
            (
                1,
                &[joystick_record(0, 3), joystick_record(0, 2)],
                &["Spin Clockwise", "Spin Counter-clockwise"],
            ),
            (2, &[joystick_record(0, 16)], &["Spin Clockwise"]),
            (4, &[joystick_record(0, 5)], &["Fire"]),
        ]);
        let mut controls = Controls::default();
        let (mut app, [pad]) = pads();
        let idle = evaluate(&app, &robot, &mut controls);
        assert!(idle.iter().all(|c| c.drive == 0. && !c.fire));

        set(&mut app, pad, GamepadAxis::LeftStickY, 0.575);
        let half = evaluate(&app, &robot, &mut controls)[1].drive;
        assert!((half - 0.5).abs() < 0.001, "half a stick gave {half}");
        set(&mut app, pad, GamepadAxis::LeftStickY, -1.);
        assert_eq!(evaluate(&app, &robot, &mut controls)[1].drive, -1.);
        set(&mut app, pad, GamepadAxis::LeftStickY, 0.1);
        assert_eq!(evaluate(&app, &robot, &mut controls)[1].drive, 0.);

        set(&mut app, pad, GamepadButton::South, 1.);
        assert_eq!(evaluate(&app, &robot, &mut controls)[2].drive, 1.);
        set(&mut app, pad, GamepadButton::South, 0.);
        assert_eq!(evaluate(&app, &robot, &mut controls)[2].drive, 1.);
        set(&mut app, pad, GamepadButton::South, 1.);
        assert_eq!(evaluate(&app, &robot, &mut controls)[2].drive, 0.);

        set(&mut app, pad, GamepadButton::RightTrigger2, 1.);
        assert!(evaluate(&app, &robot, &mut controls)[3].fire);
        assert!(
            !evaluate(&app, &robot, &mut controls)[3].fire,
            "fired twice"
        );

        let keys = ButtonInput::<KeyCode>::default();
        let off =
            crate::editor::controls::samples(&robot, &keys, app.world().get_resource(), false);
        assert!(off.iter().flatten().all(|l| *l == 0.));
    }

    #[test]
    fn bindings_read_only_the_saved_pad() {
        let [first, second, third] =
            [0, 1, 2].map(|device| JoystickInput::new(device, 16).unwrap());
        let (mut app, [_, pad]) = pads();
        set(&mut app, pad, GamepadButton::South, 1.);
        assert_eq!(app.world().resource::<Pads>().pressed, Some(second));
        assert_eq!(
            [first, second, third].map(|input| app.world().resource::<Pads>().joystick(input)),
            [0., 1., 0.]
        );
        app.world_mut().entity_mut(pad).remove::<Gamepad>();
        app.update();
        assert_eq!(
            [first, second, third].map(|input| app.world().resource::<Pads>().joystick(input)),
            [0.; 3]
        );
    }

    #[test]
    fn a_pad_keeps_its_number_when_others_come_and_go() {
        let [one, two] = [0, 1].map(|device| JoystickInput::new(device, 16).unwrap());
        let mut app = App::new();
        app.add_plugins(GamepadPlugin);
        // Bevy reuses freed entities, so a pad that connects later can have a lower index.
        let mut entities = [(); 3].map(|()| app.world_mut().spawn_empty().id());
        entities.sort_by_key(|e| std::cmp::Reverse(e.index_u32()));
        let [first, second, third] = entities;
        let connect = |app: &mut App, pad: Entity| {
            app.world_mut().entity_mut(pad).insert(Gamepad::default());
            app.update();
        };
        connect(&mut app, first);
        set(&mut app, first, GamepadButton::South, 1.);
        connect(&mut app, second);
        assert_eq!(
            [one, two].map(|input| app.world().resource::<Pads>().joystick(input)),
            [1., 0.]
        );

        // The first pad drops out and returns: the second stays the second.
        app.world_mut().entity_mut(first).remove::<Gamepad>();
        app.update();
        set(&mut app, second, GamepadButton::South, 1.);
        assert_eq!(app.world().resource::<Pads>().pressed, Some(two));
        assert_eq!(
            [one, two].map(|input| app.world().resource::<Pads>().joystick(input)),
            [0., 1.]
        );
        connect(&mut app, first);
        assert_eq!(
            [one, two].map(|input| app.world().resource::<Pads>().joystick(input)),
            [0., 1.]
        );

        // A different pad replaces the first for good.
        app.world_mut().entity_mut(first).remove::<Gamepad>();
        app.update();
        connect(&mut app, third);
        set(&mut app, third, GamepadButton::South, 1.);
        assert_eq!(app.world().resource::<Pads>().pressed, Some(one));
    }

    #[test]
    fn capture_reports_a_new_press_once_and_ignores_a_resting_or_held_pad() {
        let (mut app, [pad]) = pads();
        assert_eq!(app.world().resource::<Pads>().pressed, None);
        set(&mut app, pad, GamepadAxis::LeftStickX, 0.3);
        assert_eq!(
            app.world().resource::<Pads>().pressed,
            None,
            "a drifting stick was captured"
        );
        for (code, name, reading) in &INPUTS {
            let mut pad_mut = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
            *pad_mut = Gamepad::default();
            app.update();
            let mut pad_mut = app.world_mut().get_mut::<Gamepad>(pad).unwrap();
            match *reading {
                Positive(axis) => pad_mut.analog_mut().set(axis, 1.),
                Negative(axis) => pad_mut.analog_mut().set(axis, -1.),
                Button(button) => pad_mut.analog_mut().set(button, 1.),
                Hat(button, _) => {
                    pad_mut.digital_mut().press(button);
                    None
                }
            };
            app.update();
            let input = app
                .world()
                .resource::<Pads>()
                .pressed
                .unwrap_or_else(|| panic!("{name} was not captured"));
            assert_eq!((input.device, input.code()), (0, *code));
            assert_eq!(label(input), *name);
            app.update();
            assert_eq!(
                app.world().resource::<Pads>().pressed,
                None,
                "{name} was captured while held"
            );
        }
    }

    #[test]
    fn labels_name_other_pads_and_inputs_an_xbox_pad_lacks() {
        let name = |device, code| label(JoystickInput::new(device, code).unwrap());
        assert_eq!(name(1, 51), "P2 D-Pad Left");
        assert_eq!(name(0, 11), "-RZ");
        assert_eq!(name(0, 26), "Button 10");
    }
}
