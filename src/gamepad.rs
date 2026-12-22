//! Gamepad adapter: reads pads for the joystick slots of a robot's wiring, and turns the rest of
//! the pad into levels of the robot's own keys.
//!
//! A slot bound to a pad input in the Workshop reads exactly that input ([`joystick`]). Keyboard
//! slots get an automatic mapping instead: the left stick drives the chassis through the same
//! wiring analysis as the touch stick, and the remaining keys are assigned to pad inputs by
//! [`arena_input::pad::bindings`]. Inputs that a joystick slot uses are never mapped again. Both
//! are read where keyboard keys are sampled, so the simulation, network and replay see key levels.
use arena_core::{mechanism::Rig, robot::RobotDefinition};
use arena_input::pad::{self, Axis, Binding, Source};
use bevy::{
    input::{
        InputSystems,
        gamepad::{Gamepad, GamepadAxis, GamepadButton},
    },
    prelude::*,
};
use ra2_formats::bot_input::{BotInput, JOYSTICK_INPUTS, JoystickInput};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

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

/// Native joystick code of a pad input used by the automatic mapping.
fn code(source: Source) -> usize {
    match source {
        Source::Button(b) => match b {
            pad::Button::LeftTrigger => 4,
            pad::Button::RightTrigger => 5,
            pad::Button::South => 16,
            pad::Button::East => 17,
            pad::Button::West => 18,
            pad::Button::North => 19,
            pad::Button::LeftBumper => 20,
            pad::Button::RightBumper => 21,
        },
        Source::Positive(a) => match a {
            Axis::RightX => 6,
            Axis::RightY => 9,
            Axis::DPadX => 49,
            Axis::DPadY => 48,
        },
        Source::Negative(a) => match a {
            Axis::RightX => 7,
            Axis::RightY => 8,
            Axis::DPadX => 51,
            Axis::DPadY => 50,
        },
    }
}

/// Level 0..=1 of every native joystick input of one pad.
type Levels = [f32; JOYSTICK_INPUTS];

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

struct State {
    hash: u64,
    name: String,
    drive: Option<crate::touch::DriveMap>,
    bindings: Vec<Binding>,
    /// Native joystick codes used by the robot's own wiring.
    claimed: Vec<usize>,
    seen: bool,
    /// When a frame last found the robot driven.
    driven: Option<Instant>,
    levels: Vec<(i32, f32)>,
    /// Pads by native joystick index. A pad keeps its place while it is disconnected, unless
    /// another one connects in the meantime.
    pads: Vec<(Entity, Option<Levels>)>,
    pressed: Option<JoystickInput>,
}

static STATE: Mutex<State> = Mutex::new(State {
    hash: 0,
    name: String::new(),
    drive: None,
    bindings: Vec::new(),
    claimed: Vec::new(),
    seen: false,
    driven: None,
    levels: Vec::new(),
    pads: Vec::new(),
    pressed: None,
});

/// Native joystick codes the robot's wiring listens to.
fn claimed(robot: &RobotDefinition) -> Vec<usize> {
    robot
        .controllers
        .iter()
        .flat_map(|c| &c.keys)
        .filter_map(|record| match BotInput::parse(record)? {
            BotInput::Joystick(input) => Some(input.code()),
            BotInput::Key(_) => None,
        })
        .collect()
}

/// The network samples controls in fixed steps, and a fast display draws several frames between
/// two of them. The automatic mapping stays alive that long after the last [`demand`].
const DEMAND_LASTS: Duration = Duration::from_millis(100);

/// Called by code that feeds the robot's controls from keys, whenever it does.
pub fn demand(robot: &RobotDefinition, rig: Option<&Rig>) {
    let hash = crate::touch::signature(robot) ^ u64::from(rig.is_some());
    let Ok(mut s) = STATE.lock() else { return };
    if s.hash != hash || s.name != robot.name {
        s.hash = hash;
        s.name = robot.name.clone();
        s.drive = rig.and_then(|rig| crate::touch::DriveMap::new(robot, rig));
        s.claimed = claimed(robot);
        let driven = s.drive.as_ref().map(|d| d.codes()).unwrap_or_default();
        let specs: Vec<_> = crate::touch::specs(robot)
            .into_iter()
            .filter(|spec| !driven.contains(&spec.code))
            .collect();
        s.bindings = pad::bindings(&specs, |source| s.claimed.contains(&code(source)));
        info!(
            "Gamepad mapping for {}: {}",
            robot.name,
            s.bindings
                .iter()
                .map(|b| format!("{:?} -> {}", b.source, b.name))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    s.seen = true;
}

/// Level 0..=1 the automatic mapping gives to a native key code.
pub fn analog(code: i32) -> f32 {
    STATE
        .lock()
        .map(|s| {
            s.levels
                .iter()
                .filter(|(c, _)| *c == code)
                .map(|(_, l)| *l)
                .fold(0.0, f32::max)
        })
        .unwrap_or(0.0)
}

/// Level 0..=1 of a joystick slot. A robot wired for a second or third pad reads any connected
/// pad when that one is missing, so it stays playable on a machine with fewer pads.
pub fn joystick(input: JoystickInput) -> f32 {
    let Ok(s) = STATE.lock() else { return 0.0 };
    match s.pads.get(input.device) {
        Some((_, Some(levels))) => levels[input.code()],
        _ => connected(&s.pads)
            .map(|levels| levels[input.code()])
            .fold(0.0, f32::max),
    }
}

fn connected(pads: &[(Entity, Option<Levels>)]) -> impl Iterator<Item = &Levels> {
    pads.iter().filter_map(|(_, levels)| levels.as_ref())
}

/// The pad input that went down this frame. One held since before does not count, so a stick
/// still deflected from the previous binding is not captured twice.
pub fn just_pressed() -> Option<JoystickInput> {
    STATE.lock().ok()?.pressed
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
        app.add_systems(PreUpdate, update.after(InputSystems));
    }
}

fn update(pads: Query<(Entity, &Gamepad)>) {
    let Ok(mut guard) = STATE.lock() else { return };
    let s = &mut *guard;
    let before = s.pads.clone();
    for (_, levels) in &mut s.pads {
        *levels = None;
    }
    // Bevy keeps the entity of a pad that reconnects. Known pads go first, so that a new one
    // never takes the place of a pad that is still connected.
    let (known, new): (Vec<_>, Vec<_>) = pads
        .iter()
        .partition(|(entity, _)| before.iter().any(|(e, _)| e == entity));
    for (entity, pad) in known.into_iter().chain(new) {
        let place = s
            .pads
            .iter()
            .position(|(e, _)| *e == entity)
            .or_else(|| s.pads.iter().position(|(_, levels)| levels.is_none()));
        let slot = (entity, Some(read(pad)));
        match place {
            Some(place) => s.pads[place] = slot,
            None => s.pads.push(slot),
        }
    }
    s.pressed = s
        .pads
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

    s.levels.clear();
    let now = Instant::now();
    if std::mem::take(&mut s.seen) {
        s.driven = Some(now);
    }
    if s.driven.is_none_or(|at| now - at > DEMAND_LASTS) {
        return;
    }
    // A stick axis bound in the Workshop no longer drives the robot automatically.
    let free = |axis: [usize; 2]| f32::from(!axis.iter().any(|code| s.claimed.contains(code)));
    let (free_x, free_y) = (free([0, 1]), free([2, 3]));
    for levels in connected(&s.pads) {
        let forward = (levels[3] - levels[2]) * free_y;
        let turn = (levels[1] - levels[0]) * free_x;
        if let Some(drive) = s.drive.as_mut()
            && (forward != 0.0 || turn != 0.0)
        {
            s.levels.extend(drive.levels(forward, turn));
        }
        for b in &s.bindings {
            let level = levels[code(b.source)];
            if level > 0.0 {
                s.levels.push((b.code, level));
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::garage::{Garage, tests::native_garage};
    use bevy::input::gamepad::GamepadInput;

    use arena_core::{
        mechanism::{Command, Controls},
        robot::{ControlBinding, Controller},
    };

    /// The adapter keeps one state per process, so tests that feed it pads take turns.
    pub(crate) static PADS: Mutex<()> = Mutex::new(());

    pub(crate) fn pads<const N: usize>() -> (App, [Entity; N]) {
        STATE.lock().unwrap().pads.clear();
        let mut app = App::new();
        app.add_systems(PreUpdate, update);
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

    fn evaluate(robot: &RobotDefinition, controls: &mut Controls) -> Vec<Command> {
        let keys = ButtonInput::<KeyCode>::default();
        controls.evaluate(robot, &crate::editor::controls::samples(robot, &keys, true))
    }

    #[test]
    fn pad_bindings_saved_in_a_bot_drive_analog_switch_and_button_controls() {
        let _turn = PADS.lock().unwrap_or_else(|e| e.into_inner());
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
        let idle = evaluate(&robot, &mut controls);
        assert!(idle.iter().all(|c| c.drive == 0. && !c.fire));

        // No code called `demand`: explicit bindings do not depend on the automatic mapping.
        set(&mut app, pad, GamepadAxis::LeftStickY, 0.575);
        let half = evaluate(&robot, &mut controls)[1].drive;
        assert!((half - 0.5).abs() < 0.001, "half a stick gave {half}");
        set(&mut app, pad, GamepadAxis::LeftStickY, -1.);
        assert_eq!(evaluate(&robot, &mut controls)[1].drive, -1.);
        set(&mut app, pad, GamepadAxis::LeftStickY, 0.1);
        assert_eq!(evaluate(&robot, &mut controls)[1].drive, 0.);

        set(&mut app, pad, GamepadButton::South, 1.);
        assert_eq!(evaluate(&robot, &mut controls)[2].drive, 1.);
        set(&mut app, pad, GamepadButton::South, 0.);
        assert_eq!(evaluate(&robot, &mut controls)[2].drive, 1.);
        set(&mut app, pad, GamepadButton::South, 1.);
        assert_eq!(evaluate(&robot, &mut controls)[2].drive, 0.);

        set(&mut app, pad, GamepadButton::RightTrigger2, 1.);
        assert!(evaluate(&robot, &mut controls)[3].fire);
        assert!(!evaluate(&robot, &mut controls)[3].fire, "fired twice");

        let keys = ButtonInput::<KeyCode>::default();
        let off = crate::editor::controls::samples(&robot, &keys, false);
        assert!(off.iter().flatten().all(|l| *l == 0.));
    }

    #[test]
    fn automatic_mapping_leaves_bound_inputs_to_their_bindings() {
        let _turn = PADS.lock().unwrap_or_else(|e| e.into_inner());
        let space = BotInput::Key(57).record();
        let robot = wired(&[
            (4, &[joystick_record(0, 5)], &["Fire"]),
            (4, &[space], &["Fire"]),
        ]);
        let (mut app, [pad]) = pads();
        let mut fired = |button| {
            demand(&robot, None);
            set(&mut app, pad, button, 1.);
            let levels = evaluate(&robot, &mut Controls::default());
            set(&mut app, pad, button, 0.);
            [levels[1].fire, levels[2].fire]
        };
        assert_eq!(fired(GamepadButton::RightTrigger2), [true, false]);
        assert_eq!(fired(GamepadButton::South), [false, true]);
    }

    #[test]
    fn bindings_tell_pads_apart_and_fall_back_when_a_pad_is_missing() {
        let _turn = PADS.lock().unwrap_or_else(|e| e.into_inner());
        let [first, second, third] =
            [0, 1, 2].map(|device| JoystickInput::new(device, 16).unwrap());
        let (mut app, [_, pad]) = pads();
        set(&mut app, pad, GamepadButton::South, 1.);
        assert_eq!(just_pressed(), Some(second));
        assert_eq!([first, second, third].map(joystick), [0., 1., 1.]);
        app.world_mut().entity_mut(pad).remove::<Gamepad>();
        app.update();
        assert_eq!([first, second, third].map(joystick), [0.; 3]);
    }

    #[test]
    fn a_pad_keeps_its_number_when_others_come_and_go() {
        let _turn = PADS.lock().unwrap_or_else(|e| e.into_inner());
        let [one, two] = [0, 1].map(|device| JoystickInput::new(device, 16).unwrap());
        let mut app = App::new();
        app.add_systems(PreUpdate, update);
        // Bevy reuses freed entities, so a pad that connects later can have a lower index.
        let mut entities = [(); 3].map(|()| app.world_mut().spawn_empty().id());
        entities.sort_by_key(|e| std::cmp::Reverse(e.index_u32()));
        let [first, second, third] = entities;
        let connect = |app: &mut App, pad: Entity| {
            app.world_mut().entity_mut(pad).insert(Gamepad::default());
            app.update();
        };
        STATE.lock().unwrap().pads.clear();
        connect(&mut app, first);
        set(&mut app, first, GamepadButton::South, 1.);
        connect(&mut app, second);
        assert_eq!([one, two].map(joystick), [1., 0.]);

        // The first pad drops out and returns: the second stays the second.
        app.world_mut().entity_mut(first).remove::<Gamepad>();
        app.update();
        set(&mut app, second, GamepadButton::South, 1.);
        assert_eq!(just_pressed(), Some(two));
        assert_eq!([one, two].map(joystick), [1., 1.], "no fallback");
        connect(&mut app, first);
        assert_eq!([one, two].map(joystick), [0., 1.]);

        // A different pad replaces the first for good.
        app.world_mut().entity_mut(first).remove::<Gamepad>();
        app.update();
        connect(&mut app, third);
        set(&mut app, third, GamepadButton::South, 1.);
        assert_eq!(just_pressed(), Some(one));
    }

    #[test]
    fn automatic_mapping_survives_frames_between_fixed_steps_and_then_stops() {
        let _turn = PADS.lock().unwrap_or_else(|e| e.into_inner());
        let robot = wired(&[(4, &[BotInput::Key(57).record()], &["Fire"])]);
        let (mut app, [pad]) = pads();
        // Moves the last demand in time, so a slow machine cannot change the result.
        let shift = |by: fn(Instant) -> Instant| {
            let mut s = STATE.lock().unwrap();
            s.driven = s.driven.map(by);
        };
        demand(&robot, None);
        set(&mut app, pad, GamepadButton::RightTrigger2, 1.);
        assert_eq!(analog(57), 1.);
        shift(|at| at + Duration::from_secs(600));
        app.update();
        app.update();
        assert_eq!(analog(57), 1.);
        shift(|at| at - Duration::from_secs(600) - DEMAND_LASTS);
        app.update();
        assert_eq!(analog(57), 0.);
    }

    #[test]
    fn capture_reports_a_new_press_once_and_ignores_a_resting_or_held_pad() {
        let _turn = PADS.lock().unwrap_or_else(|e| e.into_inner());
        let (mut app, [pad]) = pads();
        assert_eq!(just_pressed(), None);
        set(&mut app, pad, GamepadAxis::LeftStickX, 0.3);
        assert_eq!(just_pressed(), None, "a drifting stick was captured");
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
            let input = just_pressed().unwrap_or_else(|| panic!("{name} was not captured"));
            assert_eq!((input.device, input.code()), (0, *code));
            assert_eq!(label(input), *name);
            app.update();
            assert_eq!(just_pressed(), None, "{name} was captured while held");
        }
    }

    #[test]
    fn labels_name_other_pads_and_inputs_an_xbox_pad_lacks() {
        let name = |device, code| label(JoystickInput::new(device, code).unwrap());
        assert_eq!(name(1, 51), "P2 D-Pad Left");
        assert_eq!(name(0, 11), "-RZ");
        assert_eq!(name(0, 26), "Button 10");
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
        let (app, robot) = native_garage("Teams/Team0/Bot0.bot");
        drive(app, &robot, stick)
    }

    fn drive(mut app: App, robot: &RobotDefinition, stick: Vec2) -> (Vec3, f32) {
        let _turn = PADS.lock().unwrap_or_else(|e| e.into_inner());
        app.add_systems(PreUpdate, update);
        STATE.lock().unwrap().pads.clear();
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
        let keys = ButtonInput::<KeyCode>::default();
        for _ in 0..60 {
            let rig = app.world().resource::<Garage>().rig.clone();
            demand(robot, rig.as_ref());
            app.update();
            let samples = crate::editor::controls::samples(robot, &keys, true);
            let mut g = app.world_mut().resource_mut::<Garage>();
            g.commands = g.controls.evaluate(robot, &samples);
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
        let (app, mut robot) = native_garage("Teams/Team0/Bot0.bot");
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
        let (travel, _) = drive(app, &robot, Vec2::new(0.0, 1.0));
        assert!(travel.x < -0.2, "robot moved {} along its nose", travel.x);
    }
}
