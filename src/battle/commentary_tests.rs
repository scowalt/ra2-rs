//! Which recordings a running match asks for, seen through the sounds it emits.
use super::*;
use arena_core::health::PartHealth;

fn arena(robots: u32, mode: Mode) -> App {
    let mut document = arena_core::editor::Workshop::new().robot;
    let mut board = document.components[0].clone();
    board.class = "ControlBoard".into();
    document.components.push(board);
    let mut app = App::new();
    let mut session = Session {
        phase: Phase::Playing,
        mode,
        remaining: 300.,
        ..default()
    };
    session.arena_state.ringout_y = -10.;
    for id in 1..=robots {
        let mut robot = RobotInstance::new(id, Entity::PLACEHOLDER, default());
        let body = (
            RobotBody,
            crate::gameplay::RobotOwner(id),
            Transform::default(),
        );
        robot.bodies.push(app.world_mut().spawn(body).id());
        robot.damage.health.parts = vec![PartHealth::new(100., true); 2];
        robot.document = Some(document.clone());
        session.robots.push(robot);
    }
    app.insert_resource(session)
        .insert_resource(Navigation {
            page: Page::Match,
            back: Page::Main,
        })
        .add_systems(Update, step);
    app
}
/// Plays on with every robot moving, and returns the announcer's lines.
fn play(app: &mut App, seconds: f32) -> Vec<String> {
    let mut lines = vec![];
    for tick in 0..(seconds / crate::STEP as f32) as usize {
        let bodies: Vec<_> = {
            let session = app.world().resource::<Session>();
            session.robots.iter().map(|r| r.bodies[0]).collect()
        };
        for body in bodies {
            let mut pose = app.world_mut().get_mut::<Transform>(body).unwrap();
            pose.translation.x = (tick / 60 % 2) as f32;
        }
        app.update();
        let mut session = app.world_mut().resource_mut::<Session>();
        lines.extend(
            std::mem::take(&mut session.sound_events)
                .into_iter()
                .filter_map(|(path, _)| {
                    let name = path.strip_prefix("Sounds/announcers/")?;
                    Some(name.trim_end_matches(".wav").to_string())
                }),
        );
    }
    lines
}
fn said(lines: &[String], moment: Moment) -> bool {
    matches!(lines, [line] if moment.lines().contains(&line.as_str()))
}
fn session(app: &mut App) -> Mut<'_, Session> {
    app.world_mut().resource_mut::<Session>()
}

#[test]
fn only_an_opponents_heavy_hit_is_worth_a_remark() {
    let mut app = arena(2, Mode::Deathmatch);
    assert!(play(&mut app, 10.).is_empty());
    let [own, opponent] = {
        let s = session(&mut app);
        [s.robots[0].bodies[0], s.robots[1].bodies[0]]
    };
    for (source, amount) in [(own, 90.), (Entity::PLACEHOLDER, 90.), (opponent, 20.)] {
        let impact = (source, 0, amount, Vec3::ZERO);
        session(&mut app).robots[0].damage.impacts.push(impact);
        assert!(play(&mut app, 1.).is_empty());
    }
    let impact = (opponent, 0, commentary::HEAVY_HIT, Vec3::ZERO);
    session(&mut app).robots[0].damage.impacts.push(impact);
    assert!(said(&play(&mut app, 1.), Moment::HeavyHit));
}

#[test]
fn a_flip_a_lost_part_and_a_stalled_robot_are_called() {
    let mut app = arena(2, Mode::Deathmatch);
    play(&mut app, 10.);
    let body = session(&mut app).robots[0].bodies[0];
    let mut pose = app.world_mut().get_mut::<Transform>(body).unwrap();
    pose.rotation = Quat::from_rotation_z(std::f32::consts::PI);
    assert!(said(&play(&mut app, 5.), Moment::Flipped));

    let mut app = arena(2, Mode::Deathmatch);
    play(&mut app, 10.);
    session(&mut app).robots[1].damage.detached_roots.push(3);
    assert!(said(&play(&mut app, 5.), Moment::PartLost));

    let mut app = arena(2, Mode::Deathmatch);
    play(&mut app, 10.);
    for _ in 0..(6. / crate::STEP) as usize {
        app.update();
    }
    let lines: Vec<_> = play(&mut app, crate::STEP as f32 * 1.5);
    assert!(said(&lines, Moment::Immobilized), "{lines:?}");
}

#[test]
fn the_last_half_minute_is_called_once() {
    let mut app = arena(2, Mode::Deathmatch);
    session(&mut app).remaining = 45.;
    assert!(play(&mut app, 14.).is_empty());
    assert!(said(&play(&mut app, 25.), Moment::LowTime));
}

#[test]
fn a_robot_that_drops_out_is_called_and_the_battle_goes_on() {
    let mut app = arena(3, Mode::BattleRoyal);
    play(&mut app, 10.);
    session(&mut app).robots[2].damage.health.parts[0].current = 0.;
    assert!(said(&play(&mut app, 5.), Moment::KnockedOut));
    assert_eq!(session(&mut app).phase, Phase::Playing);
}

#[test]
fn a_match_ending_knockout_is_called_after_the_closing_announcement() {
    let mut app = arena(2, Mode::Deathmatch);
    play(&mut app, 10.);
    session(&mut app).robots[1].damage.health.parts[0].current = 0.;
    let lines = play(&mut app, 5.);
    assert_eq!(session(&mut app).phase, Phase::Finished(Some(0)));
    assert!(lines[0].starts_with("End_"), "{lines:?}");
    assert!(said(&lines[1..], Moment::KnockedOut), "{lines:?}");

    // Time running out is not a knockout.
    let mut app = arena(2, Mode::Deathmatch);
    session(&mut app).remaining = 10.;
    session(&mut app).score[0] = 50.;
    let lines = play(&mut app, 11.);
    assert_eq!(session(&mut app).phase, Phase::Finished(Some(0)));
    assert!(lines.len() == 1 && lines[0].starts_with("End_"));
}
