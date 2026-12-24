//! End-to-end exercise of competition events on the real UI, match runtime and Teams.txt.
//! Run it on a copy of the game's Teams folder: it plays events and rewrites Teams.txt.
use super::{
    flow::Event,
    run::{Entrant, Stage, round_points},
    showcase::{self, DisplayedPrize, ShowcaseCamera},
};
use crate::{
    battle::{MatchCamera, Phase, Session},
    frontend::{MenuCamera, Navigation, Page},
    legacy_ui::{self, Output},
    team_hq::Headquarters,
};
use bevy::{
    camera::RenderTarget,
    input::{ButtonState, mouse::MouseButtonInput},
    prelude::*,
    time::TimeUpdateStrategy,
};
use ra2_formats::{season::Season, teams::Teams};
use std::sync::Arc;

#[derive(Resource)]
struct Capture(Handle<Image>);

#[derive(Resource)]
struct Scores {
    points: u32,
    opponents: Vec<u32>,
}

/// The component the player lost in the first match.
#[derive(Resource)]
struct Lost(usize);

#[derive(Resource)]
struct Baseline {
    arena: usize,
    mode: arena_core::match_rules::Mode,
    minutes: u32,
    hazards: bool,
    weight: Option<u32>,
}

type Action = Arc<dyn Fn(&mut World) + Send + Sync>;
type Test = Arc<dyn Fn(&mut World) -> bool + Send + Sync>;
#[derive(Clone)]
enum Step {
    Click(String),
    Shot(&'static str),
    Wait(usize),
    Run(Action),
    Until(&'static str, Test),
}

#[derive(Default)]
struct Check {
    script: Vec<Step>,
    cursor: usize,
    wait: usize,
    stuck: usize,
    release: Option<Entity>,
}

pub(crate) struct CheckPlugin;
impl Plugin for CheckPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f64(1. / 60.),
        ))
        .add_systems(
            Startup,
            setup
                .after(crate::battle::setup)
                .after(crate::frontend::FrontendSetup)
                .after(showcase::setup),
        )
        .add_systems(
            Update,
            run.after(legacy_ui::Paint)
                .after(crate::gameplay::numbers::project),
        );
    }
}
type Cameras = Or<(With<MatchCamera>, With<MenuCamera>, With<ShowcaseCamera>)>;
fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    cameras: Query<Entity, Cameras>,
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
    commands.insert_resource(Capture(image));
}

fn shot(world: &mut World, name: &str) {
    let image = world.resource::<Capture>().0.clone();
    let directory = std::env::var("RA2_EVENT_SHOTS").unwrap_or_else(|_| "logs/event".into());
    std::fs::create_dir_all(&directory).expect("screenshot directory");
    world
        .spawn(bevy::render::view::screenshot::Screenshot::image(image))
        .observe(bevy::render::view::screenshot::save_to_disk(format!(
            "{directory}/{name}.png"
        )));
}
fn press(world: &mut World, name: &str) -> Option<Entity> {
    let output = world.resource::<Output>();
    let hit = output.hits.iter().rev().find(|h| h.name == name)?;
    let rect = hit.rect.intersect(hit.clip);
    if rect.is_empty() {
        return None;
    }
    let point = output.origin + rect.center() * output.scale;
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
    Some(window)
}

fn release(world: &mut World) {
    let window = world
        .query_filtered::<Entity, With<Window>>()
        .single(world)
        .unwrap();
    world.write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: ButtonState::Released,
        window,
    });
}

fn teams(world: &World) -> Teams {
    let root = &world.resource::<Headquarters>().root;
    Teams::decode(&std::fs::read(root.join("Teams/Teams.txt")).unwrap()).unwrap()
}
fn season(world: &World) -> Season {
    teams(world).records[0].season().expect("season record")
}
fn page(world: &World) -> Page {
    world.resource::<Navigation>().page
}
fn run_of(world: &World) -> super::run::EventRun {
    world
        .resource::<Event>()
        .run
        .clone()
        .expect("an event is in progress")
}
fn shown(world: &World, name: &str) -> String {
    let root = world.resource::<legacy_ui::State>().root.clone().unwrap();
    let mut text = String::new();
    root.find(name).unwrap().visit(&mut |w| {
        if w.kind == "Text" && text.is_empty() {
            text = w.value("_Text").into();
        }
    });
    text
}
/// The Event Size option as the player sets it: from the current page, through the Options window.
fn set_event_size(size: usize) -> Vec<Step> {
    let mut steps = vec![];
    steps.extend(click("Options button"));
    steps.push(on_page(Page::Settings));
    steps.extend(click(&format!("settings/event_size/{size}")));
    steps.extend(look("16b-event-size-option"));
    steps.extend(click("ok button"));
    steps.push(on_page(Page::Event));
    steps.push(act(move |w| {
        let settings = w.resource::<crate::settings::EngineSettings>();
        assert_eq!(settings.event_size, size);
    }));
    steps
}
/// The AI scores in Teams.txt must be exactly what the finished events earned the AI teams, the
/// whole bracket must be scored, and the rank must follow the League tab's rule.
fn expect_scores(world: &mut World) {
    let run = world
        .resource::<Event>()
        .finished
        .as_ref()
        .unwrap()
        .run
        .clone();
    let full: u32 = (0..run.total_rounds)
        .map(|r| (super::run::FIELD / run.bots.pow(r as u32 + 1)) as u32)
        .sum::<u32>()
        * round_points(run.total_rounds);
    let earned = run.ai_points();
    let won = run.rounds_won() as u32 * round_points(run.total_rounds);
    assert_eq!(earned.values().sum::<u32>() + won, full);
    assert!(run.tally.points >= won);
    assert_eq!(shown(world, "team points"), run.tally.points.to_string());
    assert_eq!(run.rounds.len(), run.total_rounds);
    let ids = world
        .resource::<crate::team_hq::data::NativeData>()
        .opponent_ids
        .clone();
    let mut scores = world.remove_resource::<Scores>().unwrap();
    for (team, points) in earned {
        scores.opponents[ids.iter().position(|&id| id == team).unwrap()] += points;
    }
    let s = season(world);
    scores.points += run.tally.points;
    assert_eq!(s.points, scores.points);
    assert_eq!(s.opponents, scores.opponents);
    let rank = 1 + s.opponents.iter().filter(|&&p| p > s.points).count() as u32;
    assert_eq!(s.current_rank, rank);
    assert_eq!(s.best_rank, 16, "no season is finished yet");
    world.insert_resource(scores);
}
/// The results window stands before the arena, with `prizes` prizes in it; every other page on black.
fn expect_showcase(world: &mut World, open: bool, prizes: usize) {
    assert_eq!(world.resource::<crate::frontend::Backdrop>().0, open);
    let shown = world.query::<&DisplayedPrize>().iter(world).count();
    assert_eq!(shown, prizes);
    let mut cameras = world.query_filtered::<&Camera, With<ShowcaseCamera>>();
    assert_eq!(cameras.single(world).unwrap().is_active, open);
}
fn act(f: impl Fn(&mut World) + Send + Sync + 'static) -> Step {
    Step::Run(Arc::new(f))
}
fn until(label: &'static str, f: impl Fn(&mut World) -> bool + Send + Sync + 'static) -> Step {
    Step::Until(label, Arc::new(f))
}
fn click(name: &str) -> [Step; 2] {
    [Step::Click(name.into()), Step::Wait(14)]
}
fn look(name: &'static str) -> [Step; 2] {
    [Step::Wait(16), Step::Shot(name)]
}
fn on_page(want: Page) -> Step {
    until("the expected page", move |w| page(w) == want)
}

/// Starts the match of the current round, skips the introduction and lets `finish` end it.
fn fight(shots: Option<&'static str>, finish: Action) -> Vec<Step> {
    let mut steps = vec![];
    steps.extend(click("play button"));
    steps.push(until("the match scene", |w| page(w) == Page::Match));
    steps.push(act(|w| {
        let mut s = w.resource_mut::<Session>();
        if matches!(s.phase, Phase::Introduction(_)) {
            s.begin_countdown();
        }
    }));
    steps.push(until("play to begin", |w| {
        w.resource::<Session>().phase == Phase::Playing
    }));
    steps.push(Step::Wait(30));
    if let Some(name) = shots {
        steps.push(Step::Shot(name));
        steps.push(Step::Wait(8));
        steps.push(act(press_f1));
        steps.push(until("the controls reminder", reminder_open));
        steps.push(Step::Shot("4b-match-controls-reminder"));
        steps.push(Step::Wait(8));
    }
    steps.push(Step::Run(finish));
    steps.push(until("the results", |w| page(w) == Page::Results));
    steps.push(act(|w| assert!(!reminder_open(w))));
    steps
}
fn press_f1(world: &mut World) {
    let window = world
        .query_filtered::<Entity, With<Window>>()
        .single(world)
        .unwrap();
    for state in [ButtonState::Pressed, ButtonState::Released] {
        world.write_message(bevy::input::keyboard::KeyboardInput {
            key_code: KeyCode::F1,
            logical_key: bevy::input::keyboard::Key::F1,
            state,
            text: None,
            repeat: false,
            window,
        });
    }
}
fn reminder_open(world: &mut World) -> bool {
    world
        .resource::<crate::controls_reminder::ControlsReminder>()
        .is_open()
}
fn knock_out_opponents() -> Action {
    Arc::new(|w| {
        let mut s = w.resource_mut::<Session>();
        for robot in s.robots.iter_mut().skip(1) {
            robot.damage.pending.push((0, 100_000., Vec3::ZERO, None));
        }
    })
}

/// Wins the round, but the player loses a wheel, half of another and a quarter of the chassis.
fn win_damaged() -> Action {
    Arc::new(|w| {
        knock_out_opponents()(w);
        let [lost, worn] = wheels(w);
        let root = w.resource::<Session>().robots[0].bodies[0];
        let hull = w.get::<Transform>(root).unwrap().translation;
        let mut s = w.resource_mut::<Session>();
        let damage = &mut s.robots[0].damage;
        for (part, share) in [(lost, 2.), (worn, 0.5), (0, 0.25)] {
            let amount = damage.health.parts[part].maximum * share;
            damage.pending.push((part, amount, hull + Vec3::Y, None));
        }
    })
}
fn wheels(world: &World) -> [usize; 2] {
    let robot = &world.resource::<Session>().robots[0];
    let parts = &robot.document.as_ref().unwrap().components;
    let mut wheels = (0..parts.len()).filter(|&i| parts[i].class == "Wheel");
    std::array::from_fn(|_| wheels.next().unwrap())
}
/// Without repairs the wheel stays off and the rest starts with the HP it had left.
fn win_with_carried_damage() -> Action {
    Arc::new(|w| {
        let [lost, worn] = wheels(w);
        let robot = &w.resource::<Session>().robots[0];
        let parts = &robot.damage.health.parts;
        assert_eq!(robot.damage.detached_roots, [lost]);
        assert!(!parts[lost].attached && parts[worn].attached);
        assert!(parts[worn].fraction() <= 0.5 && parts[0].fraction() <= 0.75);
        assert!(!robot.wear.dents.is_empty());
        knock_out_opponents()(w);
    })
}
fn repairs(world: &World) -> Vec<(String, String)> {
    world.resource::<legacy_ui::State>().cells["repairs list"]
        .chunks(2)
        .map(|row| (row[0].label.clone(), row[1].label.clone()))
        .collect()
}

fn script() -> Vec<Step> {
    let mut s = vec![];
    s.push(act(|w| {
        let s = w.resource::<Session>();
        let baseline = Baseline {
            arena: s.arena,
            mode: s.mode,
            minutes: s.minutes,
            hazards: s.hazards,
            weight: s.weight,
        };
        w.insert_resource(baseline);
        w.insert_resource(Scores {
            points: 0,
            opponents: vec![0; 15],
        });
        w.resource_mut::<Navigation>().page = Page::TeamSelect;
    }));
    s.extend(click("team:0"));
    s.extend(click("continue button"));
    s.push(on_page(Page::TeamHQ));
    s.extend(click("events button"));
    s.extend(look("1-events-tab"));
    s.push(act(|w| {
        let s = season(w);
        assert_eq!((s.total_events, s.wins, s.schedule.clone()), (0, 0, None));
        assert_eq!(
            w.resource::<legacy_ui::State>().values["events remaining"],
            "Events remaining: 9"
        );
    }));

    s.extend(click("event:0"));
    s.extend(look("2-join-dialog"));
    s.extend(click("robot:0"));
    s.extend(click("enter event button"));
    s.push(on_page(Page::Event));
    s.extend(look("3-bracket"));
    s.push(act(|w| {
        let run = run_of(w);
        assert_eq!((run.event, run.slot, run.rounds_won()), (0, 0, 0));
        assert_eq!(run.opponents().len(), 1);
        let on_disk = teams(w);
        assert_eq!(on_disk.records[0].robot_in_event(), Some(0));
        let root = &w.resource::<Headquarters>().root;
        assert!(root.join("Teams/Team0/Event.txt").is_file());
        let output = w.resource::<Output>();
        for button in ["play button", "later button", "forfeit button"] {
            assert!(output.hits.iter().any(|h| h.name == button), "{button}");
        }
        let regions = &output.regions;
        assert!(regions.contains_key("bracket group"));
    }));

    s.extend(fight(Some("4-match"), win_damaged()));
    s.extend(look("5-results"));
    s.push(act(|w| {
        assert_eq!(w.resource::<Session>().winners, [true, false, false, false]);
        let run = run_of(w);
        assert_eq!(run.stage, Stage::Round { round: 1 });
        assert_eq!(run.tally.wins, 1);
        assert_eq!(run.tally.kills, 1);
        assert!(!run.in_match);
    }));
    s.extend(click("continue button"));
    s.push(on_page(Page::Event));
    s.extend(look("5b-repairs"));
    s.push(act(|w| {
        assert_eq!(shown(w, "repair time"), "30:00");
        assert_eq!(shown(w, "repairs title"), "Round 1 Repairs");
        let rows = repairs(w);
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!(rows[0].1, "20:00", "the knocked-off wheel comes first");
        assert_eq!(rows[1], ("Chassis".into(), "5:00".into()));
        assert_eq!(rows[2].1, "10:00");
        let ui = w.resource::<legacy_ui::State>();
        assert!(ui.disabled.contains("repair button"));
        assert!(!ui.disabled.contains("repair all button"));
    }));
    s.extend(click("Help button"));
    s.extend(look("5c-repairs-help"));
    s.push(act(|w| assert!(w.resource::<Event>().help)));
    s.extend(click("close button"));

    // Leaving for the main menu and coming back does not give the clock back.
    s.push(act(|w| {
        let lost = *run_of(w)
            .wear
            .parts
            .iter()
            .find(|(_, part)| part.destroyed())
            .unwrap()
            .0;
        w.insert_resource(Lost(lost));
    }));
    s.push(Step::Run(Arc::new(|w| {
        let name = format!("repair:{}", w.resource::<Lost>().0);
        press(w, &name).expect("the lost wheel is listed");
    })));
    s.push(Step::Run(Arc::new(release)));
    s.push(Step::Wait(14));
    s.extend(look("5d-repair-selected"));
    s.extend(click("repair button"));
    s.extend(look("5e-wheel-repaired"));
    s.push(act(|w| {
        assert_eq!(shown(w, "repair time"), "10:00");
        assert_eq!(repairs(w).len(), 2);
    }));
    s.extend(click("MainMenu button"));
    s.push(on_page(Page::Main));
    s.push(act(|w| {
        w.resource_mut::<Navigation>().page = Page::TeamHQ;
    }));
    s.push(Step::Wait(8));
    s.extend(click("event:0"));
    s.push(on_page(Page::Event));
    s.push(Step::Wait(8));
    s.extend(click("repair all button"));
    s.extend(look("5f-all-that-fits-repaired"));
    s.push(act(|w| {
        assert_eq!(shown(w, "repair time"), "5:00");
        let rows = repairs(w);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "10:00");
        let ui = w.resource::<legacy_ui::State>();
        assert!(ui.disabled.contains("repair all button"));
    }));
    s.push(Step::Run(Arc::new(|w| {
        let last = *run_of(w).wear.parts.keys().next().unwrap();
        press(w, &format!("repair:{last}")).expect("the worn wheel is listed");
    })));
    s.push(Step::Run(Arc::new(release)));
    s.push(Step::Wait(14));
    s.extend(click("repair button"));
    s.extend(look("5g-not-enough-time"));
    s.push(act(|w| {
        assert!(w.resource::<Event>().message.is_some());
        assert_eq!(run_of(w).bench, Some(300));
    }));
    s.extend(click("ok button"));
    s.extend(click("finished button"));
    s.extend(look("6-bracket-round-2"));
    s.push(act(|w| {
        let run = run_of(w);
        assert_eq!(run.heading(), "ROUND 2");
        assert_eq!(run.rounds[0].winners.iter().flatten().count(), 8);
        assert!(
            run.rounds[1]
                .groups
                .iter()
                .flatten()
                .any(|e| *e == Entrant::Player)
        );
        let session = w.resource::<Session>();
        assert_eq!(session.after_match, Page::Exhibition);
        assert_eq!(session.minutes, 5);
    }));

    s.extend(click("Help button"));
    s.extend(look("6b-bracket-help"));
    s.push(act(|w| assert!(w.resource::<Event>().help)));
    s.extend(click("close button"));
    s.push(act(|w| {
        assert!(!w.resource::<Event>().help);
        assert_eq!(page(w), Page::Event);
    }));

    s.extend(click("later button"));
    s.push(on_page(Page::TeamHQ));
    s.extend(look("7-events-in-progress"));
    s.push(act(|w| {
        assert_eq!(teams(w).records[0].robot_in_event(), Some(0));
        let ui = w.resource::<legacy_ui::State>();
        assert_eq!(ui.cells["event grid"].len(), 9);
    }));
    s.extend(click("robots button"));
    s.extend(click("robot:0"));
    s.push(Step::Wait(8));
    s.push(act(|w| {
        let ui = w.resource::<legacy_ui::State>();
        assert!(
            ui.disabled.contains("scrap button"),
            "The robot in the event can be scrapped"
        );
        assert!(
            ui.disabled.contains("workshop button"),
            "The robot in the event can be rebuilt"
        );
        assert!(
            ui.disabled.contains("import button"),
            "The robot in the event can be replaced"
        );
    }));
    s.extend(click("events button"));
    s.extend(click("event:3"));
    s.push(act(|w| {
        assert_eq!(page(w), Page::TeamHQ);
        assert_eq!(w.resource::<Event>().run.as_ref().map(|r| r.event), Some(0));
    }));
    s.extend(look("8-other-event-refused"));
    s.extend(click("ok button"));
    s.extend(click("event:0"));
    s.push(on_page(Page::Event));
    s.extend(look("9-resumed-bracket"));
    s.push(act(|w| {
        assert_eq!(run_of(w).stage, Stage::Round { round: 1 });
        assert_eq!(run_of(w).bench, None);
        assert_eq!(run_of(w).wear.parts.len(), 1);
    }));

    s.extend(click("forfeit button"));
    s.extend(look("10-forfeit-confirm"));
    s.extend(click("yes button"));
    s.push(until("the results window", |w| {
        w.resource::<Event>().finished.is_some()
    }));
    s.extend(look("11-event-results"));
    s.push(act(|w| {
        expect_showcase(w, true, 1);
        expect_scores(w);
        let done = w.resource::<Event>().finished.as_ref().unwrap();
        assert_eq!(done.run.stage, Stage::Eliminated { round: 1 });
        assert_eq!(done.team, "The Rookies");
        assert!(
            done.prize.text.contains("won the first round"),
            "{}",
            done.prize.text
        );
        let ui = w.resource::<legacy_ui::State>();
        assert_eq!(ui.values["prize description"], done.prize.text);
        assert_eq!(shown(w, "rounds won"), "1/4");
        let best = done.run.tally.best_match;
        assert_eq!(done.run.tally.points, 40 + best / 200);
        let fastest = done.run.tally.fastest_win.unwrap();
        let s = season(w);
        assert_eq!(
            (s.total_events, s.wins, s.losses, s.events_won, s.kills),
            (1, 1, 0, 0, 1)
        );
        assert_eq!(s.highest_score, best);
        assert_eq!(s.opponents.iter().sum::<u32>(), 560);
        assert_eq!(s.fastest_win, fastest);
        assert!(s.prizes.is_empty());
        assert_eq!(s.schedule, Some((0..9).collect()));
        assert_eq!(s.completed, [0]);
        assert_eq!(teams(w).records[0].robot_in_event(), None);
        let root = &w.resource::<Headquarters>().root;
        assert!(!root.join("Teams/Team0/Event.txt").exists());
    }));
    s.extend(click("continue button"));
    s.push(on_page(Page::TeamHQ));
    s.extend(look("12-events-after-forfeit"));
    s.push(act(|w| {
        expect_showcase(w, false, 0);
        let ui = w.resource::<legacy_ui::State>();
        assert_eq!(ui.values["events remaining"], "Events remaining: 8");
        assert_eq!(
            ui.values["current rank"],
            season(w).current_rank.to_string()
        );
        assert_eq!(ui.cells["event grid"].len(), 9);
    }));

    s.extend(click("event:1"));
    s.extend(click("robot:2"));
    s.extend(click("enter event button"));
    s.push(on_page(Page::Event));
    for round in 0..4 {
        s.extend(fight(
            [
                None,
                Some("12b-round-2-damaged"),
                None,
                Some("13-final-match"),
            ][round],
            match round {
                0 => win_damaged(),
                1 => win_with_carried_damage(),
                _ => knock_out_opponents(),
            },
        ));
        s.extend(click("continue button"));
        s.push(on_page(Page::Event));
        s.push(Step::Wait(8));
        if round == 0 {
            s.extend(look("12a-repairs-skipped"));
        }
        if round < 3 {
            s.extend(click("finished button"));
        }
    }
    s.push(until("the results window", |w| {
        w.resource::<Event>().finished.is_some()
    }));
    s.extend(look("14-event-won"));
    s.push(act(|w| {
        expect_showcase(w, true, 1);
        expect_scores(w);
        let done = w.resource::<Event>().finished.as_ref().unwrap();
        assert_eq!(done.run.stage, Stage::Won);
        assert!(done.run.tally.points >= 160);
        assert_eq!(shown(w, "rounds won"), "4/4");
        assert!(
            done.prize.text.contains("won the event") || done.prize.text.contains("FIRST PLACE"),
            "{}",
            done.prize.text
        );
        let s = season(w);
        assert_eq!((s.total_events, s.wins, s.events_won), (2, 5, 1));
        assert_eq!(
            s.prizes,
            [b"UI\\teamhq\\events\\trophies\\Masters Trophy.tga".to_vec()]
        );
        assert_eq!(s.completed, [0, 1]);
    }));
    s.extend(click("continue button"));
    s.push(on_page(Page::TeamHQ));
    s.extend(click("history button"));
    s.extend(look("15-history-trophy"));
    s.push(act(|w| {
        let s = season(w);
        let ui = w.resource::<legacy_ui::State>();
        assert_eq!(ui.values["current rank"], s.current_rank.to_string());
        assert_eq!(ui.values["total events"], "2");
    }));

    s.extend(click("events button"));
    s.extend(click("event:5"));
    s.extend(click("robot:1"));
    s.extend(click("enter event button"));
    s.push(on_page(Page::Event));
    s.extend(look("16-four-bot-bracket"));
    s.extend(set_event_size(2));
    s.push(act(|w| {
        let run = run_of(w);
        assert_eq!((run.bots, run.total_rounds), (4, 2));
        assert_eq!(run.opponents().len(), 3);
    }));
    for round in 0..2 {
        s.extend(fight(
            (round == 0).then_some("17-four-bot-match"),
            knock_out_opponents(),
        ));
        s.extend(click("continue button"));
        s.push(on_page(Page::Event));
        s.push(Step::Wait(8));
        if round == 0 {
            s.extend(click("finished button"));
        }
    }
    s.push(until("the results window", |w| {
        w.resource::<Event>().finished.is_some()
    }));
    s.extend(look("18-four-bot-won"));
    s.push(act(|w| {
        expect_scores(w);
        assert_eq!(shown(w, "rounds won"), "2/2");
        let s = season(w);
        assert_eq!((s.total_events, s.wins, s.events_won), (3, 7, 2));
        assert_eq!(s.prizes.len(), 2);
        assert_eq!(s.completed, [0, 1, 5]);
    }));
    s.extend(click("continue button"));
    s.push(on_page(Page::TeamHQ));

    s.extend(click("event:4"));
    s.extend(click("robot:4"));
    s.extend(click("enter event button"));
    s.push(on_page(Page::Event));
    s.extend(fight(
        None,
        Arc::new(|w| {
            let mut s = w.resource_mut::<Session>();
            s.robots[0]
                .damage
                .pending
                .push((0, 100_000., Vec3::ZERO, None));
        }),
    ));
    s.extend(look("19-match-lost"));
    s.push(act(|w| {
        assert_eq!(w.resource::<Session>().winners, [false, true, false, false]);
        let done = w.resource::<Event>().finished.as_ref().unwrap();
        assert_eq!(done.run.stage, Stage::Eliminated { round: 0 });
    }));
    s.extend(click("continue button"));
    s.push(on_page(Page::Event));
    s.push(until("the results window", |w| {
        w.resource::<Event>().finished.is_some()
    }));
    s.extend(look("20-event-lost"));
    s.push(act(|w| {
        expect_scores(w);
        let s = season(w);
        assert_eq!(
            (s.total_events, s.wins, s.losses, s.events_won),
            (4, 7, 1, 2)
        );
        assert_eq!(s.prizes.len(), 2);
        assert_eq!(s.completed, [0, 1, 5, 4]);
    }));
    s.extend(click("continue button"));
    s.push(on_page(Page::TeamHQ));

    s.extend(click("event:3"));
    s.extend(click("robot:5"));
    s.extend(click("enter event button"));
    s.push(on_page(Page::Event));
    s.extend(look("20b-two-robot-bracket"));
    s.push(act(|w| {
        let run = run_of(w);
        assert_eq!((run.event, run.bots, run.total_rounds), (3, 2, 4));
        assert_eq!(run.opponents().len(), 1);
    }));
    s.extend(fight(Some("20c-two-robot-match"), knock_out_opponents()));
    s.extend(click("continue button"));
    s.push(on_page(Page::Event));
    s.push(Step::Wait(8));
    s.extend(click("finished button"));
    s.extend(look("20d-two-robot-round-2"));
    s.push(act(|w| {
        let run = run_of(w);
        assert_eq!(run.stage, Stage::Round { round: 1 });
        assert_eq!((run.tally.wins, run.tally.kills), (1, 1));
        assert_eq!(run.tally.points, 40 + run.tally.best_match / 200);
    }));
    s.extend(click("play button"));
    s.push(until("the match scene", |w| page(w) == Page::Match));
    s.push(act(|w| {
        let mut s = w.resource_mut::<Session>();
        if matches!(s.phase, Phase::Introduction(_)) {
            s.begin_countdown();
        }
    }));
    s.push(until("play to begin", |w| {
        w.resource::<Session>().phase == Phase::Playing
    }));
    s.push(Step::Wait(20));
    s.push(act(|w| {
        let s = w.resource::<Session>();
        assert_eq!(s.mode, arena_core::match_rules::Mode::KingOfHill);
        assert_eq!(s.robots.len(), 2);
        w.resource_mut::<Navigation>().page = Page::Pause;
    }));
    s.extend(click("end match button"));
    s.push(on_page(Page::Event));
    s.push(until("the results window", |w| {
        w.resource::<Event>().finished.is_some()
    }));
    s.extend(look("21-end-match-forfeits-the-round"));
    s.push(act(|w| {
        expect_scores(w);
        let done = w.resource::<Event>().finished.as_ref().unwrap();
        assert_eq!(done.run.stage, Stage::Eliminated { round: 1 });
        assert_eq!(done.run.ai_points().values().sum::<u32>(), 14 * 40);
        assert_eq!((done.run.tally.wins, done.run.tally.losses), (1, 1));
        assert_eq!(shown(w, "rounds won"), "1/4");
        assert!(
            done.prize.text.contains("first round"),
            "{}",
            done.prize.text
        );
        let s = season(w);
        assert_eq!(
            (s.total_events, s.wins, s.losses, s.events_won),
            (5, 8, 2, 2)
        );
        assert_eq!(s.completed, [0, 1, 5, 4, 3]);
    }));
    s.extend(click("continue button"));
    s.push(on_page(Page::TeamHQ));
    s.extend(look("22-events-tab-completed"));
    s.extend(click("league button"));
    s.extend(look("23-league-standings"));
    s.push(act(|w| {
        let s = season(w);
        let rank = 1 + s.opponents.iter().filter(|&&p| p > s.points).count();
        let grid = &w.resource::<legacy_ui::State>().cells["league grid"];
        assert_eq!(grid.len(), 16);
        let player = grid.iter().position(|c| c.selected).unwrap();
        assert_eq!(player + 1, rank, "{:?} / {}", s.opponents, s.points);
        assert!(s.opponents.iter().sum::<u32>() > 0);
    }));
    s.push(Step::Wait(30));
    s.push(act(|w| {
        let s = w.resource::<Session>();
        let b = w.resource::<Baseline>();
        assert!(s.robots.is_empty());
        assert_eq!(
            (s.arena, s.mode, s.minutes, s.hazards, s.weight),
            (b.arena, b.mode, b.minutes, b.hazards, b.weight),
            "The Exhibition setup was not restored after the events"
        );
        assert_eq!(s.after_match, Page::Exhibition);
        let ui = w.resource::<legacy_ui::State>();
        assert_eq!(ui.values["events remaining"], "Events remaining: 4");
    }));
    s.extend(two_season_ends());
    s.push(act(|w| {
        info!("PASS: competition events from the Events tab through bracket, matches, resume, forfeit, prizes, two season ends and Teams.txt");
        w.write_message(AppExit::Success);
    }));
    s
}

/// Forfeits the next open event of the season up to its results window.
fn forfeit_next_event() -> Vec<Step> {
    let mut s = click("events button").to_vec();
    s.push(act(|w| {
        let season = season(w);
        let open = season
            .schedule
            .unwrap()
            .into_iter()
            .find(|id| !season.completed.contains(id))
            .expect("an open event");
        press(w, &format!("event:{open}")).expect("the event's cell");
    }));
    s.push(act(|w| {
        let window = w.query::<(Entity, &Window)>().single(w).unwrap().0;
        w.write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Released,
            window,
        });
    }));
    s.push(Step::Wait(14));
    s.extend(click("robot:0"));
    s.extend(click("enter event button"));
    s.push(on_page(Page::Event));
    s.push(Step::Wait(8));
    s.extend(click("forfeit button"));
    s.extend(click("yes button"));
    s.push(until("the results window", |w| {
        w.resource::<Event>().finished.is_some()
    }));
    s.push(Step::Wait(8));
    s
}
/// Leaves Team HQ, rewrites the scores in Teams.txt to steer the final place, and comes back.
fn set_scores(points: u32, opponents: impl Fn(u32) -> u32 + Send + Sync + 'static) -> Vec<Step> {
    let mut s = click("select team button").to_vec();
    s.push(on_page(Page::TeamSelect));
    s.push(act(move |w| {
        w.resource_mut::<Navigation>().page = Page::Main;
        let mut db = teams(w);
        let mut season = db.records[0].season().unwrap();
        season.points = points;
        season.opponents = (0..15).map(&opponents).collect();
        db.records[0].set_season(&season).unwrap();
        let root = &w.resource::<Headquarters>().root;
        std::fs::write(root.join("Teams/Teams.txt"), db.encode()).unwrap();
    }));
    s.push(Step::Wait(8));
    s.extend(open_team_hq());
    s.push(on_page(Page::TeamHQ));
    s
}
fn open_team_hq() -> Vec<Step> {
    let mut s = vec![act(|w| {
        w.resource_mut::<Navigation>().page = Page::TeamSelect
    })];
    s.push(Step::Wait(8));
    s.extend(click("team:0"));
    s.extend(click("continue button"));
    s
}
fn grid_names(world: &World) -> Vec<(String, String, String, bool)> {
    let state = world.resource::<legacy_ui::State>();
    let text = |cell: &legacy_ui::Cell, name: &str| {
        let mut text = String::new();
        let template = cell.template.clone().unwrap();
        template.find(name).unwrap().visit(&mut |w| {
            if w.kind == "Text" && text.is_empty() {
                text = w.value("_Text").into();
            }
        });
        text
    };
    state.cells["results grid"]
        .iter()
        .map(|cell| {
            (
                text(cell, "rank"),
                text(cell, "league team name"),
                text(cell, "points"),
                cell.selected,
            )
        })
        .collect()
}

/// Ends the first season in sixteenth place, after leaving and reopening Team HQ on the way, and
/// the second one in first place.
fn two_season_ends() -> Vec<Step> {
    let mut s = vec![];
    for _ in 0..3 {
        s.extend(forfeit_next_event());
        s.extend(click("continue button"));
        s.push(on_page(Page::TeamHQ));
        s.push(Step::Wait(8));
    }
    s.extend(set_scores(110, |i| 1000 + i));
    s.extend(forfeit_next_event());
    s.push(act(|w| {
        let s = season(w);
        assert_eq!((s.seasons_played, s.completed.len()), (0, 9));
        assert_eq!(s.total_events, 9);
    }));
    s.extend(click("continue button"));
    s.extend(look("24-season-results-last-place"));
    s.push(act(|w| {
        assert_eq!(page(w), Page::Event);
        let rows = grid_names(w);
        assert_eq!(rows.len(), 16);
        let last = &rows[15];
        assert_eq!(
            (last.0.as_str(), last.1.as_str(), last.2.as_str(), last.3),
            ("16", "The Rookies", "110", true)
        );
        assert_eq!(rows.iter().filter(|r| r.3).count(), 1);
        let ui = w.resource::<legacy_ui::State>();
        assert!(ui.values["message"].contains("16th"));
    }));
    for _ in 0..12 {
        s.extend(click("Down"));
    }
    s.extend(look("25-season-results-scrolled"));
    s.push(act(|w| {
        let output = w.resource::<Output>();
        let limit = output.scroll_limits["results grid"];
        assert!(limit > 0);
        assert_eq!(
            w.resource::<legacy_ui::State>().scroll["results grid"],
            limit
        );
        // The game is closed on the results: the season is still open on disk.
        assert_eq!(season(w).seasons_played, 0);
        w.insert_resource(Event::default());
    }));
    s.extend(open_team_hq());
    s.push(on_page(Page::Event));
    s.extend(look("26-season-results-reopened"));
    s.push(act(|w| assert_eq!(grid_names(w).len(), 16)));
    s.extend(click("continue button"));
    s.push(on_page(Page::TeamHQ));
    s.extend(look("27-second-season-schedule"));
    s.push(act(|w| {
        let s = season(w);
        assert_eq!((s.seasons_played, s.best_rank, s.points), (1, 16, 0));
        assert_eq!(s.opponents, [0; 15]);
        assert_eq!(s.prizes.len(), 2);
        let schedule = s.schedule.unwrap();
        let unique: std::collections::BTreeSet<_> = schedule.iter().collect();
        assert_eq!((schedule.len(), unique.len()), (9, 9));
        assert!(schedule.iter().all(|&id| id < 25));
        assert!(s.completed.is_empty());
        let ui = w.resource::<legacy_ui::State>();
        assert_eq!(ui.values["schedule title"], "Event Schedule - Season 2");
        assert_eq!(ui.values["events remaining"], "Events remaining: 9");
        let cells: Vec<_> = ui.cells["event grid"]
            .iter()
            .map(|c| c.key.clone())
            .collect();
        let wanted: Vec<_> = schedule.iter().map(|id| format!("event:{id}")).collect();
        assert_eq!(cells, wanted);
    }));

    for _ in 0..8 {
        s.extend(forfeit_next_event());
        s.extend(click("continue button"));
        s.push(on_page(Page::TeamHQ));
        s.push(Step::Wait(8));
    }
    s.extend(set_scores(5000, |i| i * 10));
    s.extend(forfeit_next_event());
    s.extend(click("continue button"));
    s.extend(look("28-season-results-first-place"));
    s.push(act(|w| {
        let rows = grid_names(w);
        assert_eq!((rows[0].0.as_str(), rows[0].3), ("1", true));
        assert_eq!(
            (rows[0].1.as_str(), rows[0].2.as_str()),
            ("The Rookies", "5000")
        );
        let ui = w.resource::<legacy_ui::State>();
        assert!(ui.values["message"].contains("First place"));
    }));
    s.extend(click("continue button"));
    s.extend(look("29-golden-sawblade"));
    s.push(act(|w| {
        assert_eq!(page(w), Page::Event);
        let root = w.resource::<legacy_ui::State>().root.clone().unwrap();
        assert_eq!(root.name(), "golden saw window");
        assert_eq!(season(w).seasons_played, 1);
    }));
    s.extend(click("continue button"));
    s.push(on_page(Page::TeamHQ));
    s.extend(click("history button"));
    s.extend(look("30-history-golden-sawblade"));
    s.push(act(|w| {
        let s = season(w);
        assert_eq!((s.seasons_played, s.best_rank, s.points), (2, 1, 0));
        assert_eq!(s.total_events, 18);
        assert_eq!(s.prizes.len(), 3);
        assert_eq!(s.prizes[2], br"teamhq\golden_sawblade.tga");
        let ui = w.resource::<legacy_ui::State>();
        assert_eq!(ui.values["best rank"], "1");
        assert_eq!(ui.values["total seasons"], "3");
        assert_eq!(
            ui.cells["prizes grid"].last().unwrap().image,
            "teamhq/golden_sawblade.tga"
        );
    }));
    s.extend(click("league button"));
    s.extend(look("31-semi-professional-league"));
    s.push(act(|w| {
        let ui = w.resource::<legacy_ui::State>();
        assert_eq!(
            ui.values["competition level"],
            "SEMI-PROFESSIONAL LEAGUE STANDINGS"
        );
        assert_eq!(ui.values["season"], "Season 3");
    }));
    s
}

fn run(world: &mut World, mut check: Local<Check>) {
    if check.script.is_empty() {
        check.script = script();
    }
    if let Some(window) = check.release.take() {
        world.write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Released,
            window,
        });
        return;
    }
    if check.wait > 0 {
        check.wait -= 1;
        return;
    }
    let Some(step) = check.script.get(check.cursor).cloned() else {
        return;
    };
    match step {
        Step::Click(name) => match press(world, &name) {
            Some(window) => {
                check.release = Some(window);
                check.cursor += 1;
                check.stuck = 0;
            }
            None => {
                check.stuck += 1;
                assert!(check.stuck < 600, "Control {name} never appeared");
            }
        },
        Step::Shot(name) => {
            shot(world, name);
            check.cursor += 1;
            check.wait = 6;
        }
        Step::Wait(frames) => {
            check.cursor += 1;
            check.wait = frames;
        }
        Step::Run(action) => {
            action(world);
            check.cursor += 1;
        }
        Step::Until(label, test) => {
            if test(world) {
                check.cursor += 1;
                check.stuck = 0;
            } else {
                check.stuck += 1;
                assert!(check.stuck < 3000, "Timed out waiting for {label}");
            }
        }
    }
}
