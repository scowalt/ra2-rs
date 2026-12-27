use super::*;
use crate::battle::{
    ai_controls::tests::{car, component, joint},
    immobility::Immobility,
};

struct Bench {
    app: App,
    body: Entity,
}

fn bench(binding_args: &str) -> Bench {
    use arena_core::{
        Vec3,
        mechanism::ActuatorKind,
        robot::{ControlBinding, Controller},
    };
    let (mut document, mut rig) = car(false, true);
    document.name = "Dummy".into();
    let spare = document.components.len();
    document.components.push(component("BurstPiston"));
    document.controllers.push(Controller {
        name: String::new(),
        position: [9, 0],
        kind: 4,
        keys: vec![vec![]],
    });
    document.bindings.push(ControlBinding {
        component: spare,
        action: "Fire".into(),
        controller: [9, 0],
        key: 0,
    });
    rig.component_bodies.push(2);
    rig.objects.push(vec![]);
    rig.joints
        .push(joint(spare, 2, Vec3::Y, ActuatorKind::BurstPiston));
    let names = ["Forward", "LeftRight", "Flip", "Spare"];
    for (control, name) in document.controllers.iter_mut().zip(names) {
        control.name = format!("Name: {name}");
    }
    let mut app = App::new();
    let mut session = Session {
        phase: Phase::Playing,
        ..default()
    };
    for (id, z) in [(1, -8.), (2, 0.)] {
        let mut robot = RobotInstance::new(id, Entity::PLACEHOLDER, default());
        let body = app
            .world_mut()
            .spawn((RobotBody, Transform::from_xyz(0., 0.3, z)));
        robot.bodies.push(body.id());
        robot.damage.health.parts =
            vec![arena_core::health::PartHealth::new(100., true); document.components.len()];
        robot.document = Some(document.clone());
        robot.rig = Some(rig.clone());
        robot.running = true;
        session.robots.push(robot);
    }
    let body = session.robots[1].bodies[0];
    let scripts = ra2_formats::ai_scripts::AiScripts::parse(
        &format!("list.append( (\"Dummy\", {binding_args}) )"),
        [
            "class Flipper(AI.SuperAI):\n self.trigger = 'Flip'\n def InvertHandler(self):",
            "class Rammer(AI.SuperAI):\n def Activate(self, active):",
        ],
    );
    app.insert_resource(session)
        .insert_resource(Navigation {
            page: Page::Match,
            back: Page::Main,
        })
        .init_resource::<crate::multiplayer::Multiplayer>()
        .insert_resource(crate::editor::catalog::Catalog {
            ai_scripts: scripts,
            ..default()
        })
        .add_systems(Update, (ai::plan, ai::act).chain());
    Bench { app, body }
}

impl Bench {
    fn roll(&mut self, upside_down: bool) {
        let mut pose = self
            .app
            .world_mut()
            .get_mut::<Transform>(self.body)
            .unwrap();
        pose.rotation = Quat::from_rotation_z(if upside_down {
            std::f32::consts::PI
        } else {
            0.
        });
    }

    fn tick(&mut self) -> (f32, f32, bool) {
        // Rounding leaves the timer just above zero after 15 physics steps.
        const STEPS_PER_SCRIPT_TICK: usize = 16;
        for _ in 0..STEPS_PER_SCRIPT_TICK {
            self.app.update();
        }
        let battle = self.app.world().resource::<Session>();
        assert!(battle.robots[0].commands.is_empty(), "the player's robot");
        let held = battle.robots[1].controls.snapshot().previous;
        assert_eq!(held[3], [0.], "no script names this weapon");
        (
            held[0][0] - held[0][1],
            held[1][1] - held[1][0],
            held[2][0] > 0.5,
        )
    }
}

#[test]
fn a_robot_with_its_own_handler_strikes_every_eighth_tick_until_it_is_upright() {
    let mut bench = bench("\"Flipper\", {}");
    bench.roll(true);
    for tick in 0..80 {
        assert_eq!(bench.tick(), (0., 0., tick % 8 == 1), "tick {tick}");
    }
    bench.roll(false);
    assert_eq!(bench.tick(), (0., 0., false));
    for tick in 81..88 {
        let (throttle, turn, strikes) = bench.tick();
        assert!(throttle > 0.5 && turn == 0. && !strikes, "tick {tick}");
    }
}

#[test]
fn a_robot_without_one_drives_about_as_in_the_original() {
    // Throttle, turn and ticks: `Forward` and `LeftRight` of the original's scripts for
    // Lil' Dog, run by the game's own Python. Every eighth tick it thinks.
    let original = [
        (0., 0., 1),
        (1., -1., 4),
        (0., -1., 3),
        (0., 0., 1),
        (-1., -1., 4),
        (1., 0., 3),
        (0., 0., 1),
        (-1., 0., 4),
        (1., 1., 3),
        (0., 0., 1),
        (0., 1., 4),
        (-1., 1., 3),
        (0., 0., 1),
        (1., -1., 4),
        (0., -1., 3),
    ];
    let mut bench = bench("\"Rammer\", {}");
    bench.roll(true);
    for (throttle, turn, ticks) in original {
        for _ in 0..ticks {
            assert_eq!(bench.tick(), (throttle, turn, false));
        }
    }
}

#[test]
fn driving_about_goes_on_where_it_was() {
    let mut bench = bench("\"Rammer\", {}");
    let mut seen = vec![];
    for tick in 0..32 {
        bench.roll(!(12..20).contains(&tick));
        seen.push(bench.tick());
    }
    assert_eq!(
        seen[12..17],
        [
            (-1., -1., false),
            (1., 0., false),
            (1., 0., false),
            (1., 0., false),
            (0., 0., false),
        ]
    );
    assert!(
        seen[17..24]
            .iter()
            .all(|&(throttle, turn, _)| throttle > 0.5 && turn == 0.)
    );
    assert_eq!(seen[24], (0., 0., false));
    assert_eq!(seen[25..29], [(-1., 0., false); 4]);
    assert_eq!(seen[29..32], [(1., 1., false); 3]);
}

#[test]
fn an_invertible_robot_fights_on_with_its_throttle_reversed() {
    let drive = |script: &str, upside_down: bool| {
        let mut bench = bench(script);
        let mut pose = bench
            .app
            .world_mut()
            .get_mut::<Transform>(bench.body)
            .unwrap();
        pose.translation.x = -3.;
        bench.roll(upside_down);
        (0..12).map(|_| bench.tick()).collect::<Vec<_>>()
    };
    let invertible = "\"Flipper\", { 'invertible': True }";
    let upright = drive(invertible, false);
    let (throttle, turn, _) = upright[1];
    assert!(throttle > 0. && turn > 0., "the opponent is on the right");
    let reversed: Vec<_> = upright.iter().map(|&(t, r, f)| (-t, r, f)).collect();
    assert_eq!(drive(invertible, true), reversed);
    let unknown_class = "\"Nobody\", {}";
    assert_eq!(drive(unknown_class, false), upright);
    assert_eq!(drive(unknown_class, true), upright);
}

#[test]
fn the_edge_of_a_table_comes_before_getting_up() {
    let mut bench = bench("\"Flipper\", {}");
    bench.roll(true);
    let mut battle = bench.app.world_mut().resource_mut::<Session>();
    battle.mode = arena_core::match_rules::Mode::TableTop;
    battle.arena_state.routes.edge = Some(arena_core::route::Edge::Round(10.));
    let place = |bench: &mut Bench, z: f32| {
        let mut pose = bench
            .app
            .world_mut()
            .get_mut::<Transform>(bench.body)
            .unwrap();
        pose.translation.z = z;
    };
    place(&mut bench, 11.);
    assert_eq!(bench.tick(), (0., 0., false));
    for tick in 1..8 {
        let (throttle, _, strikes) = bench.tick();
        assert!(throttle.abs() == 1. && !strikes, "tick {tick}");
    }
    place(&mut bench, 0.);
    assert_eq!(bench.tick(), (0., 0., false));
    assert_eq!(bench.tick(), (0., 0., true));
}

#[test]
fn a_robot_that_was_stuck_before_it_fell_over_does_not_strike_yet() {
    let mut bench = bench("\"Flipper\", {}");
    let warn = |bench: &mut Bench, seconds: u8| {
        let mut battle = bench.app.world_mut().resource_mut::<Session>();
        battle.immobility_countdown[1] = seconds;
    };
    warn(&mut bench, 9);
    for tick in 0..40 {
        match tick {
            4 => bench.roll(true),
            20 => warn(&mut bench, 0),
            28 => warn(&mut bench, 9),
            _ => (),
        }
        let strikes = matches!(tick, 25 | 33);
        assert_eq!(bench.tick().2, strikes, "tick {tick}");
    }
}

/// `Unstuck` in the original: a robot frees itself first, unless its opponent was warned
/// before it. A warning in the same step is not before.
#[test]
fn a_robot_whose_opponent_was_stuck_first_strikes_at_once() {
    let warned_for = |steps: u32| {
        let mut timer = Immobility::default();
        for _ in 0..(crate::STEP.recip() as u32 * 5 + steps) {
            timer.advance(Vec2::ZERO);
        }
        assert_eq!(timer.warned_for(), Some(steps));
        timer
    };
    for (enemy, strikes) in [
        (Some(31), true),
        (Some(30), false),
        (Some(29), false),
        (None, false),
    ] {
        let mut bench = bench("\"Flipper\", {}");
        let mut battle = bench.app.world_mut().resource_mut::<Session>();
        battle.immobility[0] = enemy.map(warned_for).unwrap_or_default();
        battle.immobility[1] = warned_for(30);
        battle.immobility_countdown = [u8::from(enemy.is_some()) * 10, 10, 0, 0];
        for tick in 0..10 {
            if tick == 4 {
                bench.roll(true);
            }
            let strikes = strikes && tick == 9;
            assert_eq!(bench.tick().2, strikes, "{enemy:?}, tick {tick}");
        }
    }
}

/// The counts are those of the original's scripts, run on the same bindings.
#[test]
#[ignore = "requires original computer robots (RA2_GAME_DIR)"]
fn every_original_robot_does_what_its_script_says_upside_down() {
    use arena_core::smart_zone;
    use ra2_formats::ai_scripts::{AiScripts, Overturned};
    let scripts = AiScripts::load(&crate::test_assets::game_dir());
    let (mut fight_on, mut drive_about, mut strike) = (0, 0, 0);
    for path in (0..15).flat_map(|t| (0..3).map(move |b| format!("AI/Team{t}/Bot{b}.bot"))) {
        let robot = crate::test_assets::robot(&path);
        match scripts.overturned(&robot.name) {
            Some(Overturned::FightsOn) => fight_on += 1,
            Some(Overturned::DrivesAbout) => drive_about += 1,
            Some(Overturned::Strikes(controls)) => {
                let found = smart_zone::resolve(&robot, &controls).len();
                assert_eq!(found, controls.len(), "{}: {controls:?}", robot.name);
                strike += 1;
            }
            None => panic!("{path} {} has no script", robot.name),
        }
    }
    assert_eq!((fight_on, drive_about, strike), (5, 19, 21));
}

fn drop_on_its_back(d: &mut Duel) {
    let roll = Quat::from_axis_angle(d.start.rotation * Vec3::Z, std::f32::consts::PI);
    let bodies = d.app.world().resource::<Session>().robots[1].bodies.clone();
    for body in bodies {
        let mut pose = d.app.world_mut().get_mut::<Transform>(body).unwrap();
        pose.translation =
            d.start.translation + Vec3::Y * 0.85 + roll * (pose.translation - d.start.translation);
        pose.rotation = roll * pose.rotation;
        *d.app.world_mut().get_mut::<Velocity>(body).unwrap() = Velocity::zero();
    }
}

#[test]
#[ignore = "requires original computer robots (RA2_GAME_DIR)"]
fn a_robot_on_its_back_swings_its_weapons_at_the_floor() {
    use arena_core::mechanism::ActuatorKind;
    for (path, weapons) in [
        ("AI/Team0/Bot0.bot", 1),
        ("AI/Team1/Bot2.bot", 1),
        ("AI/Team2/Bot2.bot", 2),
        ("AI/Team5/Bot1.bot", 2),
    ] {
        let mut d = duel(path, Vec2::Y * 2.);
        drop_on_its_back(&mut d);
        start_ai(&mut d.app);
        let bot = |app: &App| {
            let bot = &app.world().resource::<Session>().robots[1];
            let joints = bot.rig.as_ref().unwrap().joints.iter().zip(&bot.states);
            joints
                .filter(|(j, _)| matches!(j.kind, ActuatorKind::Burst | ActuatorKind::BurstPiston))
                .map(|(j, state)| (state.burst_time > 0., (state.position - j.start).abs()))
                .collect::<Vec<_>>()
        };
        let mut before = bot(&d.app);
        let (mut strokes, mut swing) = (vec![0; before.len()], vec![0_f32; before.len()]);
        assert_eq!(before.len(), weapons, "{}", d.robot.name);
        for _ in 0..6 * crate::STEP.recip() as usize {
            d.app.update();
            let now = bot(&d.app);
            for (i, (old, new)) in before.iter().zip(&now).enumerate() {
                strokes[i] += usize::from(new.0 && !old.0);
                swing[i] = swing[i].max(new.1);
            }
            before = now;
        }
        println!("{}: {strokes:?} strokes, {swing:?}", d.robot.name);
        assert!(strokes.iter().all(|&n| n >= 2), "{}", d.robot.name);
        assert!(swing.iter().all(|&s| s > 0.1), "{}", d.robot.name);
    }
}

/// In the original, Ronin on its back turned to an opponent 34° aside within half a second
/// and drove through its place after 1.6 s, much as it does upright.
#[test]
#[ignore = "requires original invertible robots (RA2_GAME_DIR)"]
fn an_invertible_robot_reaches_an_opponent_on_either_side_on_its_back() {
    for path in ["AI/Team3/Bot2.bot", "AI/Team10/Bot2.bot"] {
        for side in [-1., 1.] {
            let mut d = duel(path, Vec2::new(side, 1.5));
            drop_on_its_back(&mut d);
            start_ai(&mut d.app);
            let mut closest = f32::INFINITY;
            for _ in 0..5 * crate::STEP.recip() as usize {
                d.app.update();
                let pose = d.app.world().get::<Transform>(d.body).unwrap();
                assert!(pose.up().y < 0., "{} rolled over", d.robot.name);
                closest = closest.min(pose.translation.xz().distance(d.target.xz()));
            }
            println!("{} side {side}: {closest:.2} m", d.robot.name);
            assert!(closest < 1., "{} side {side}: {closest} m", d.robot.name);
        }
    }
}
