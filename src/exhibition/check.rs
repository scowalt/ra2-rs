//! Focused integration exercise of native Exhibition UI, shared physics and cleanup.
use super::*;
use bevy::{
    camera::RenderTarget,
    input::{ButtonState, mouse::MouseButtonInput},
    time::TimeUpdateStrategy,
};
#[derive(Resource)]
struct Capture(Handle<Image>);
#[derive(Default)]
struct Check {
    stage: usize,
    frames: usize,
    release: Option<Entity>,
    position: Vec3,
    received: f32,
    watch: Option<(Entity, f32)>,
    rise: f32,
    picker_step: usize,
    chosen_bot: Option<usize>,
    mode_case: usize,
    mode_step: usize,
    mode_wait: usize,
    camera_step: usize,
    intro_step: usize,
    damage_step: usize,
    frozen: Vec<(Entity, Transform)>,
    /// Strikes drawn before the arranged collision, and frames since its first new one.
    impact: Option<(u64, usize)>,
    /// Points after the first contact of the arranged collision that scored.
    opening: Option<[f32; 4]>,
    /// Frames spent waiting for the dropped robot to strike sparks.
    sparks: Option<usize>,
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
                .after(crate::frontend::FrontendSetup),
        )
        .add_systems(
            Update,
            run.after(crate::legacy_ui::Paint)
                .after(crate::gameplay::numbers::project),
        );
    }
}
fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    cameras: Query<Entity, Or<(With<MatchCamera>, With<crate::frontend::MenuCamera>)>>,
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
    let mut capture = world.spawn(bevy::render::view::screenshot::Screenshot::image(image));
    capture.observe(bevy::render::view::screenshot::save_to_disk(format!(
        "logs/exhibition-{name}.png"
    )));
    if name == "battle" {
        capture.observe(|captured: On<bevy::render::view::screenshot::ScreenshotCaptured>| {
            // Inspect GPU output too: healthy physics and correct CPU widget
            // state do not detect a black scene or a stale overlay buffer.
            let image = &captured.image;
            let bytes = image.data.as_ref().expect("Captured GPU pixels");
            let width = image.width() as usize;
            let height = image.height() as usize;
            assert_eq!(bytes.len(), width * height * 4);
            let mut lit = 0;
            let mut sampled = 0;
            for y in height / 5..height * 4 / 5 {
                for x in width / 5..width * 4 / 5 {
                    let at = (y * width + x) * 4;
                    if bytes[at..at + 3].iter().copied().max().unwrap() > 30 { lit += 1; }
                    sampled += 1;
                }
            }
            assert!(lit > sampled / 3, "Battle camera was covered by a black/stale UI buffer: {lit}/{sampled} visible scene pixels");
            info!("PASS: GPU battle scene visible through transparent HUD ({lit}/{sampled} pixels)");
        });
    }
}
fn click(world: &mut World, name: &str) -> Entity {
    let output = world.resource::<legacy_ui::Output>();
    let hit = output
        .hits
        .iter()
        .rev()
        .find(|h| h.name == name)
        .unwrap_or_else(|| panic!("Missing Exhibition control {name}"));
    let rect = hit.rect.intersect(hit.clip);
    assert!(!rect.is_empty(), "Clipped Exhibition control {name}");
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
    window
}
fn function_key(world: &mut World, key_code: KeyCode, state: ButtonState) {
    let window = world
        .query_filtered::<Entity, With<Window>>()
        .single(world)
        .unwrap();
    world.write_message(bevy::input::keyboard::KeyboardInput {
        key_code,
        logical_key: bevy::input::keyboard::Key::Unidentified(
            bevy::input::keyboard::NativeKey::Unidentified,
        ),
        state,
        text: None,
        repeat: false,
        window,
    });
}
fn expect_reminder(world: &World, open: bool) {
    let reminder = world.resource::<crate::controls_reminder::ControlsReminder>();
    assert_eq!(reminder.is_open(), open, "Native controls reminder");
}
fn run(world: &mut World, mut check: Local<Check>) {
    check.frames += 1;
    if let Some((entity, initial)) = check.watch
        && let Some(pose) = world.get::<Transform>(entity)
    {
        check.rise = check.rise.max(pose.translation.y - initial);
    }
    if let Some(window) = check.release.take() {
        world.write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Released,
            window,
        });
    }
    watch_impact(world, &mut check);
    if check.stage == 0 && std::env::var_os("RA2_CHECK_MODES_ONLY").is_some() {
        check.stage = 35;
        check.mode_case = std::env::var("RA2_CHECK_START")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        world.resource_mut::<Navigation>().page = Page::Exhibition;
    }
    if check.frames < 12 {
        return;
    }
    if check.stage >= 35 {
        check.frames = 0;
        modes(world, &mut check);
        return;
    }
    check.frames = 0;
    if std::env::var_os("RA2_CHECK_DEFAULT_MATCH").is_some() {
        match check.stage {
            0 => world.resource_mut::<Navigation>().page = Page::Exhibition,
            1 => {
                let mut session = world.resource_mut::<Session>();
                let mut broken = session.library[session.selected[0].unwrap()].clone();
                std::sync::Arc::make_mut(&mut broken.robot).components[1].definition =
                    "Components/missing-part.txt".into();
                let index = session.library.len();
                session.library.push(broken);
                session.selected[0] = Some(index);
                check.release = Some(click(world, "start game button"));
            }
            2 => {
                let error = world
                    .resource::<Session>()
                    .error
                    .as_ref()
                    .expect("missing component");
                assert!(error.contains("missing-part.txt"), "{error}");
                assert_eq!(
                    world.resource::<legacy_ui::State>().values.get("text box"),
                    Some(error)
                );
                shot(world, "start-error");
                check.release = Some(click(world, "ok button"));
            }
            3 => {
                let mut session = world.resource_mut::<Session>();
                assert!(session.error.is_none());
                session.library.pop();
                session.selected[0] = Some(0);
                check.release = Some(click(world, "start game button"));
            }
            _ => {
                let session = world.resource::<Session>();
                assert_eq!(
                    world.resource::<Navigation>().page,
                    Page::Match,
                    "Default match failed: {:?}",
                    session.error
                );
                assert_eq!(session.robots.len(), 2);
                info!("PASS: Exhibition start error, dismissal and default Deathmatch");
                world.write_message(AppExit::Success);
            }
        }
        check.stage += 1;
        return;
    }
    match check.stage {
        0 => world.resource_mut::<Navigation>().page = Page::Exhibition,
        1 => {
            assert_eq!(
                world
                    .resource::<Session>()
                    .selected
                    .iter()
                    .flatten()
                    .count(),
                2
            );
            shot(world, "gametype");
            check.release = Some(click(world, "arena button"));
        }
        2 => {
            shot(world, "arena");
            check.release = Some(click(world, "robots button"));
        }
        3 => {
            shot(world, "robots");
            check.release = Some(click(world, "p1/change robot button"));
        }
        4 => {
            assert_eq!(world.resource::<Session>().picker, Some(1));
            match check.picker_step {
                0 => {
                    assert!(
                        world.resource::<legacy_ui::State>().choices["team dropdown"].len() > 1,
                        "Only one team loaded"
                    );
                    check.release = Some(click(world, "Down Button"));
                }
                1 => {
                    assert_eq!(
                        world.resource::<legacy_ui::State>().popup.as_deref(),
                        Some("team dropdown")
                    );
                    shot(world, "teams-dropdown");
                    let session = world.resource::<Session>();
                    let label = crate::content::robots::teams(&session.library)
                        .into_iter()
                        .find(|(e, _)| e.team_key == "AI/Team0")
                        .unwrap()
                        .1;
                    let index = world.resource::<legacy_ui::State>().choices["team dropdown"]
                        .iter()
                        .position(|s| s == &label)
                        .unwrap();
                    check.release = Some(click(world, &format!("choice:team dropdown:{index}")));
                }
                2 => {
                    assert_eq!(world.resource::<Session>().picker_team, "AI/Team0");
                    let cells = &world.resource::<legacy_ui::State>().cells["robots grid"];
                    let key = cells[cells.len().saturating_sub(1).min(1)].key.clone();
                    check.chosen_bot = key.strip_prefix("robot:").unwrap().parse().ok();
                    check.release = Some(click(world, &key));
                }
                3 => {
                    assert_eq!(world.resource::<Session>().picker_bot, check.chosen_bot);
                    shot(world, "select-robot");
                    check.release = Some(click(world, "ok button"));
                }
                _ => unreachable!(),
            }
            check.picker_step += 1;
            if check.picker_step < 4 {
                return;
            }
        }
        5 => check.release = Some(click(world, "start game button")),
        6 => {
            if matches!(world.resource::<Session>().phase, Phase::Introduction(_)) {
                let s = world.resource::<Session>();
                let position = world
                    .get::<Transform>(s.robots[0].bodies[0])
                    .unwrap()
                    .translation;
                if check.intro_step == 0 {
                    assert!(s.presentation.shots.len() >= 5);
                    assert_eq!(s.presentation.cues.len(), 4);
                    check.position = position;
                    check.intro_step = 1;
                    return;
                }
                assert!(
                    position.abs_diff_eq(check.position, 1e-5),
                    "Robot moved before countdown"
                );
                assert!(s.robots.iter().all(|r| r.damage.health.received == 0.));
                assert!(
                    !world
                        .get::<RapierConfiguration>(s.context)
                        .unwrap()
                        .physics_pipeline_active
                );
                shot(world, "introduction");
                check.release = Some(click(world, "skip button"));
                info!("PASS: native introduction shots/voices, frozen physics and Skip");
                return;
            }
            let session = world.resource::<Session>();
            assert_eq!(
                world.resource::<Navigation>().page,
                Page::Match,
                "Arena load failed: {:?}",
                session.error
            );
            assert_eq!(session.robots.len(), 2);
            assert_eq!(session.hazards_runtime.len(), 3);
            assert!(
                session
                    .robots
                    .iter()
                    .all(|r| r.document.is_some() && r.damage.shell.is_some())
            );
            assert!(
                world
                    .resource::<legacy_ui::Output>()
                    .regions
                    .contains_key("countdown group"),
                "Native countdown is hidden"
            );
            shot(world, "countdown");
        }
        7 => {
            if !matches!(world.resource::<Session>().phase, Phase::Playing) {
                return;
            }
            let body = world.resource::<Session>().robots[0].bodies[0];
            check.position = world.get::<Transform>(body).unwrap().translation;
            info!("Exhibition check player start {:?}", check.position);
            world
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyW);
        }
        8 => {
            use crate::gameplay::camera::Mode as CameraMode;
            let mode = world.resource::<Session>().follow.mode;
            match check.camera_step {
                0 => {
                    assert_eq!(mode, CameraMode::Automatic);
                    function_key(world, KeyCode::F2, ButtonState::Pressed);
                    check.camera_step = 1;
                    return;
                }
                1 => {
                    assert_eq!(mode, CameraMode::Player);
                    assert_eq!(
                        world
                            .resource::<legacy_ui::State>()
                            .values
                            .get("camera textbox")
                            .map(String::as_str),
                        Some("Player Camera")
                    );
                    function_key(world, KeyCode::F2, ButtonState::Released);
                    function_key(world, KeyCode::F2, ButtonState::Pressed);
                    check.camera_step = 2;
                    return;
                }
                2 => {
                    assert_eq!(mode, CameraMode::Automatic);
                    assert_eq!(
                        world
                            .resource::<legacy_ui::State>()
                            .values
                            .get("camera textbox")
                            .map(String::as_str),
                        Some("Automatic Camera")
                    );
                    function_key(world, KeyCode::F2, ButtonState::Released);
                    check.camera_step = 3;
                    info!("PASS: F2 cycles Automatic / Player and updates the native HUD");
                    function_key(world, KeyCode::F1, ButtonState::Pressed);
                    return;
                }
                3 => {
                    // The robot keeps driving on W behind the open reminder.
                    expect_reminder(world, true);
                    shot(world, "controls-reminder");
                    function_key(world, KeyCode::F1, ButtonState::Released);
                    function_key(world, KeyCode::F1, ButtonState::Pressed);
                    check.camera_step = 4;
                    return;
                }
                4 => {
                    expect_reminder(world, false);
                    function_key(world, KeyCode::F1, ButtonState::Released);
                    check.camera_step = 5;
                    info!("PASS: F1 shows and hides the native controls reminder");
                }
                _ => {}
            }
            if check.frames == 0 {
                // Allow native drive input before moving assemblies into the collision exercise.
                assert!(
                    world
                        .resource::<legacy_ui::Output>()
                        .regions
                        .contains_key("time group"),
                    "Native timer is hidden"
                );
                shot(world, "battle");
                check.frames = 12;
                check.stage += 1;
                return;
            }
        }
        9 => {
            let body = world.resource::<Session>().robots[0].bodies[0];
            let position = world.get::<Transform>(body).unwrap().translation;
            info!("Exhibition check player after drive {position:?}");
            assert!(
                position.distance(check.position) > 0.1,
                "Native controls did not move the player: {position:?} / {:?}",
                check.position
            );
            world
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::KeyW);
            // The opponent is computer driven. Without power it can neither drive nor fire,
            // so it stands still until the player hits it.
            cut_power(&mut world.resource_mut::<Session>().robots[1]);
            // Arrange a collision between native robots; do not inject HP or points.
            let assemblies = world
                .resource::<Session>()
                .robots
                .iter()
                .map(|r| r.bodies.clone())
                .collect::<Vec<_>>();
            for (i, bodies) in assemblies.iter().enumerate() {
                let origin = world.get::<Transform>(bodies[0]).unwrap().translation;
                let destination = Vec3::new(if i == 0 { -2. } else { 1.5 }, origin.y, 0.);
                for &body in bodies {
                    world.get_mut::<Transform>(body).unwrap().translation += destination - origin;
                    *world.get_mut::<Velocity>(body).unwrap() = Velocity {
                        linear: Vec3::X * if i == 0 { 16. } else { 0. },
                        angular: Vec3::ZERO,
                    };
                }
            }
            check.received = world.resource::<Session>().robots[1].damage.health.received;
            let strikes = world.resource::<crate::effects::Effects>().report().strikes;
            check.impact = Some((strikes, 0));
        }
        10 if std::env::var_os("RA2_CHECK_DAMAGE_MESSAGES_ONLY").is_some() => {
            world.resource_mut::<Navigation>().page = Page::Pause;
            check.stage = 22;
            return;
        }
        10..=14 => {}
        15 => {
            let effects = world.resource::<crate::effects::Effects>().report();
            assert!(
                check.impact.is_some_and(|(_, frames)| frames > 30),
                "The collision produced no effects: {effects:?}"
            );
            assert!(
                effects.marks > 0,
                "No chassis mark after a collision: {effects:?}"
            );
            info!(
                "PASS: a real collision drew particles and chassis marks; worst effects frame {:.3} ms, {effects:?}",
                effects.worst_ms
            );
            let session = world.resource::<Session>();
            for r in &session.robots {
                info!(
                    "Collision check robot {}: pose {:?}, velocity {:?}, HP {}, score {:?}",
                    r.id,
                    world.get::<Transform>(r.bodies[0]),
                    world.get::<Velocity>(r.bodies[0]),
                    r.damage.health.received,
                    session.score
                );
            }
            assert!(
                session.robots[1].damage.health.received > check.received,
                "No damage between two native articulated robots"
            );
            assert!(
                session.score[0] > 0.,
                "Opponent damage was not attributed to player"
            );
            assert!(
                session
                    .robots
                    .iter()
                    .any(|r| r.damage.shell.as_ref().unwrap().revision > 0),
                "Collision did not dent the chassis"
            );
            // Only the first contact is one-sided. It can spin the opponent, whose weapon may
            // then swing into the player and score.
            let opening = check.opening.expect("No contact scored");
            assert!(
                opening[1] < opening[0] * 0.25,
                "AFK recoil mirrored attacker points: {opening:?}"
            );
            let numbers = &world.resource::<legacy_ui::State>().floating_text;
            assert!(
                numbers.iter().any(|n| n.color[1] > n.color[0]),
                "No green player-inflicted damage"
            );
            assert!(
                numbers.iter().any(|n| n.color[0] > n.color[1]),
                "No red received damage"
            );
            assert!(
                world
                    .query_filtered::<&Text, With<crate::legacy_ui::floating::DamageLabel>>()
                    .iter(world)
                    .count()
                    > 0,
                "GPU damage text pool missing"
            );
            shot(world, "damage");
            // Left open, so the results check that the end of the match closes it.
            function_key(world, KeyCode::F1, ButtonState::Pressed);
            function_key(world, KeyCode::F1, ButtonState::Released);
            // Exercise detachment and KO through the same scripted damage queue as hazards.
            let mut session = world.resource_mut::<Session>();
            let robot = &mut session.robots[1];
            let parts = &robot.document.as_ref().unwrap().components;
            // The wheel breaks off. A motor on the chassis stays on.
            for class in ["Wheel", "SpinMotor"] {
                let part = parts.iter().position(|c| c.class == class).unwrap();
                robot.damage.pending.push((part, 100000., Vec3::ZERO, None));
            }
        }
        16 => {
            expect_reminder(world, true);
            assert!(
                !world.resource::<Session>().robots[1]
                    .damage
                    .fragments
                    .is_empty(),
                "Broken wheel did not detach"
            );
            let robot = &world.resource::<Session>().robots[1];
            let parts = &robot.document.as_ref().unwrap().components;
            let motor = parts.iter().position(|c| c.class == "SpinMotor").unwrap();
            let health = &robot.damage.health;
            assert!(
                health.operational(motor) && health.parts[motor].fraction() == 0.,
                "A worn-out motor on the chassis broke off"
            );
            queue_knockout(&mut world.resource_mut::<Session>().robots[1]);
        }
        17 => {
            assert_eq!(world.resource::<Session>().phase, Phase::Finished(Some(0)));
            assert_eq!(world.resource::<Navigation>().page, Page::Results);
            expect_reminder(world, false);
            shot(world, "results");
            let effects = world.resource::<crate::effects::Effects>().report();
            assert!(
                effects.shrapnel > 0 && effects.smoke > 0,
                "The wreck throws no shrapnel or smoke: {effects:?}"
            );
            info!(
                "PASS: the wreck smokes on the results page; worst effects frame {:.3} ms",
                effects.worst_ms
            );
            check.release = Some(click(world, "continue button"));
        }
        18 => {
            assert_eq!(world.resource::<Navigation>().page, Page::Exhibition);
            assert!(world.resource::<Session>().robots.is_empty());
            assert_eq!(
                world
                    .query::<&crate::gameplay::RobotOwner>()
                    .iter(world)
                    .count(),
                0,
                "Robot or detached debris leaked on scene exit"
            );
            check.release = Some(click(world, "start game button"));
        }
        19 => {
            assert_eq!(world.resource::<Session>().robots.len(), 2);
            world.resource_mut::<Navigation>().page = Page::Pause;
        }
        20 => {
            shot(world, "pause");
            check.release = Some(click(world, "options button"));
        }
        21 => {
            assert_eq!(world.resource::<Navigation>().page, Page::Settings);
            shot(world, "pause-options");
            assert_eq!(
                world.resource::<Session>().robots.len(),
                2,
                "Settings from pause discarded the match"
            );
            assert!(world.resource::<Time<Virtual>>().is_paused());
            check.release = Some(click(world, "cancel button"));
        }
        22 => {
            if !damage_messages(world, &mut check) {
                return;
            }
            assert_eq!(world.resource::<Navigation>().page, Page::Pause);
            world.resource_mut::<Navigation>().page = Page::Match;
            world.resource_mut::<Session>().phase = Phase::Playing;
            watch_hazard(world, &mut check, arena::Kind::Spikes);
        }
        23..=27 => {}
        28 => {
            assert!(
                check.rise > 0.1,
                "Native spike zone did not fire its slider: {}",
                check.rise
            );
            watch_hazard(world, &mut check, arena::Kind::Saw);
        }
        29..=32 => {}
        33 => {
            assert!(
                check.rise > 0.1,
                "Native saw zone did not raise the saw: {}",
                check.rise
            );
            match check.sparks {
                None => {
                    shot(world, "hazards");
                    check.watch = None;
                    drop_upside_down(world, 0);
                    check.sparks = Some(0);
                    return;
                }
                Some(waited) => {
                    let effects = world.resource::<crate::effects::Effects>().report();
                    if effects.sparks < 8 {
                        assert!(
                            waited < 40,
                            "Metal on the floor struck no sparks: {effects:?}"
                        );
                        check.sparks = Some(waited + 1);
                        // Look again on the next frame.
                        check.frames = 11;
                        return;
                    }
                    shot(world, "effects-sparks");
                }
            }
            world.resource_mut::<Navigation>().page = Page::Main;
        }
        34 => {
            assert!(world.resource::<Session>().robots.is_empty());
            assert_eq!(
                world
                    .query::<&crate::gameplay::RobotOwner>()
                    .iter(world)
                    .count(),
                0
            );
            info!(
                "PASS: native Exhibition UI/countdown/timer/controls, two-robot HP/points/dents, detachment, KO/results, replay, pause/options, native spikes/saw and full cleanup"
            );
            if std::env::var_os("RA2_CHECK_CONTACTS_ONLY").is_some() {
                world.write_message(AppExit::Success);
            }
            world.resource_mut::<Navigation>().page = Page::Exhibition;
        }
        _ => unreachable!(),
    }
    check.stage += 1;
}

/// Turn Status Messages off through the real Options screen in a match that shows all three
/// indicators, then on again. Returns true once the match is back on the pause menu.
fn damage_messages(world: &mut World, check: &mut Check) -> bool {
    let store = std::env::temp_dir().join(format!(
        "ra2-exhibition-check-{}/settings.ron",
        std::process::id()
    ));
    match check.damage_step {
        0 => {
            // OK saves preferences. Keep the check away from the player's own file.
            world.insert_resource(crate::settings::SettingsStore(store));
            world.resource_mut::<Navigation>().page = Page::Match;
            world.resource_mut::<Session>().phase = Phase::Playing;
            let body = world.resource::<Session>().robots[0].bodies[0];
            let y = world.get::<Transform>(body).unwrap().translation.y;
            check.position = Vec3::new(-9., y, -9.);
            move_robot(world, 0, check.position);
        }
        1 => {
            // The player's robot is idle: wait for its real immobility warning, holding the
            // computer opponent in the opposite corner so that it cannot push the player.
            assert_eq!(world.resource::<Session>().phase, Phase::Playing);
            if world.resource::<Session>().immobility_countdown[0] == 0 {
                move_robot(world, 1, Vec3::new(9., check.position.y, 9.));
                return false;
            }
            hit_both(world);
        }
        2 | 7 => {
            let shown = check.damage_step == 2;
            let session = world.resource::<Session>();
            assert_eq!(session.phase, Phase::Playing);
            assert!(session.immobility_countdown[0] > 0, "Count-out stopped");
            assert!(
                session
                    .robots
                    .iter()
                    .all(|r| !r.damage.health.numbers.is_empty()),
                "Damage stopped"
            );
            let output = world.resource::<legacy_ui::Output>();
            assert!(output.regions.contains_key("time group"));
            assert_eq!(output.regions.contains_key("status0/armor bar"), shown);
            assert_eq!(
                !world
                    .resource::<legacy_ui::State>()
                    .floating_text
                    .is_empty(),
                shown
            );
            assert_eq!(
                world
                    .query_filtered::<&Visibility, With<immobility_marker::Marker>>()
                    .iter(world)
                    .any(|v| *v == Visibility::Visible),
                shown
            );
            shot(
                world,
                if shown {
                    "damage-messages-on"
                } else {
                    "damage-messages-off"
                },
            );
            world.resource_mut::<Navigation>().page = Page::Pause;
        }
        3 | 8 => check.release = Some(click(world, "options button")),
        4 => check.release = Some(click(world, "settings/damage_messages/off")),
        9 => check.release = Some(click(world, "settings/damage_messages/on")),
        5 | 10 => {
            let choice = if check.damage_step == 5 { "off" } else { "on" };
            shot(world, &format!("damage-messages-options-{choice}"));
            check.release = Some(click(world, "ok button"));
        }
        6 | 11 => {
            let enabled = check.damage_step == 11;
            assert_eq!(world.resource::<Navigation>().page, Page::Pause);
            for settings in [
                world.resource::<crate::settings::EngineSettings>().clone(),
                world.resource::<crate::settings::SettingsStore>().load(),
            ] {
                assert_eq!(settings.damage_messages, enabled);
            }
            if enabled {
                std::fs::remove_dir_all(store.parent().unwrap()).unwrap();
                info!(
                    "PASS: Status Messages off hides status bars, damage numbers and immobility warnings while damage and count-out continue"
                );
                if std::env::var_os("RA2_CHECK_DAMAGE_MESSAGES_ONLY").is_some() {
                    world.write_message(AppExit::Success);
                    return false;
                }
                return true;
            }
            world.resource_mut::<Navigation>().page = Page::Match;
            hit_both(world);
        }
        _ => unreachable!(),
    }
    check.damage_step += 1;
    false
}

fn cut_power(robot: &mut crate::gameplay::RobotInstance) {
    let rig = robot.rig.as_mut().unwrap();
    rig.electrical.remaining = 0.;
    rig.pneumatic.remaining = 0.;
}

pub(crate) fn queue_knockout(robot: &mut crate::gameplay::RobotInstance) {
    let armor = robot.damage.health.parts[0].maximum;
    for amount in [armor, 41., 41., 41.] {
        robot.damage.pending.push((0, amount, Vec3::ZERO, None));
    }
}

fn hit_both(world: &mut World) {
    for slot in 0..2 {
        let body = world.resource::<Session>().robots[slot].bodies[0];
        let point = world.get::<Transform>(body).unwrap().translation;
        world.resource_mut::<Session>().robots[slot]
            .damage
            .pending
            .push((0, 25., point, None));
    }
}

/// Screenshots the arranged collision while its sparks and debris are in the air.
fn watch_impact(world: &mut World, check: &mut Check) {
    let Some((before, frames)) = &mut check.impact else {
        return;
    };
    let score = world.resource::<Session>().score;
    if check.opening.is_none() && score.iter().any(|points| *points > 0.) {
        check.opening = Some(score);
    }
    let effects = world.resource::<crate::effects::Effects>().report();
    if effects.strikes == *before {
        return;
    }
    *frames += 1;
    match *frames {
        4 => {
            // Wheels are rubber, so a ram may throw debris without sparks.
            assert!(
                effects.sparks + effects.shrapnel > 0,
                "No particles from a real collision: {effects:?}"
            );
            shot(world, "effects-impact");
        }
        20 => shot(world, "effects-debris"),
        _ => {}
    }
}

fn watch_hazard(world: &mut World, check: &mut Check, kind: arena::Kind) {
    let session = world.resource::<Session>();
    let trap = session
        .hazards_runtime
        .iter()
        .find(|t| t.kind == kind)
        .unwrap();
    let destination = (trap.min + trap.max) * 0.5;
    let entity = trap.entity;
    let bodies = session.robots[0].bodies.clone();
    check.watch = Some((
        entity,
        world.get::<Transform>(entity).unwrap().translation.y,
    ));
    check.rise = 0.;
    let origin = world.get::<Transform>(bodies[0]).unwrap().translation;
    let shift = Vec3::new(destination.x - origin.x, 0., destination.z - origin.z);
    for body in bodies {
        world.get_mut::<Transform>(body).unwrap().translation += shift;
        *world.get_mut::<Velocity>(body).unwrap() = Velocity::zero();
    }
}

/// Cover real native controls and each mode's runtime objective, beyond pure rule tests.
fn modes(world: &mut World, check: &mut Check) {
    let cases = [
        (Mode::BattleRoyal, "box", "battle royal checkbox"),
        (Mode::Teams, "box", "teams checkbox"),
        (Mode::TableTop, "clawtop", "tabletop checkbox"),
        (Mode::KingOfHill, "king", "kingofhill checkbox"),
        (Mode::TableTop, "flextop", "tabletop checkbox"),
        (Mode::KingOfHill, "hilltop", "kingofhill checkbox"),
        (Mode::Deathmatch, "bridge", "deathmatch checkbox"),
        (Mode::Deathmatch, "compressor", "deathmatch checkbox"),
        (Mode::Deathmatch, "electric", "deathmatch checkbox"),
        (Mode::Deathmatch, "half", "deathmatch checkbox"),
        (Mode::Deathmatch, "skull", "deathmatch checkbox"),
        (Mode::Deathmatch, "parkinglot", "deathmatch checkbox"),
        (Mode::Deathmatch, "octagon", "deathmatch checkbox"),
    ];
    let end = std::env::var("RA2_CHECK_END")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(cases.len())
        .min(cases.len());
    if check.mode_case >= end {
        info!(
            "PASS: five native mode controls, arena filtering, four-player HUD, team victory, tabletop ringout, hill points and final cleanup"
        );
        world.write_message(AppExit::Success);
        return;
    }
    let (mode, key, button) = cases[check.mode_case];
    match check.mode_step {
        0 => {
            world.resource_mut::<Session>().tab = 0;
            world.resource_mut::<Session>().revision += 1;
        }
        1 => {
            check.release = Some(click(world, button));
        }
        2 => {
            let mut s = world.resource_mut::<Session>();
            assert_eq!(s.mode, mode);
            assert!(s.arenas[s.arena].modes.contains(&mode));
            s.tab = 1;
            s.revision += 1;
        }
        3 => {
            let i = world
                .resource::<Session>()
                .arenas
                .iter()
                .position(|a| a.key == key)
                .unwrap();
            check.release = Some(click(world, &format!("arena:{i}")));
        }
        4 => {
            assert_eq!(
                world.resource::<Session>().arenas[world.resource::<Session>().arena].key,
                key
            );
            shot(world, &format!("mode-{}-arena", check.mode_case));
            let mut s = world.resource_mut::<Session>();
            let first = s.selected[0];
            // Use four real robots in the shared runtime, with stable public slot IDs.
            s.selected = [first; 4];
            s.tab = 2;
            s.revision += 1;
        }
        5 => {
            let card = format!("p{}/change robot button", mode.slots() - 1);
            assert!(
                world
                    .resource::<legacy_ui::Output>()
                    .hits
                    .iter()
                    .any(|h| h.name == card),
                "Fourth native robot card missing"
            );
            shot(world, &format!("mode-{}-robots", check.mode_case));
            check.release = Some(click(world, "start game button"));
        }
        6 => {
            if key == "flextop" {
                let s = world.resource::<Session>();
                if check.mode_wait == 0 {
                    assert!(matches!(s.phase, Phase::Introduction(_)));
                    check.frozen = s
                        .robots
                        .iter()
                        .flat_map(|r| r.bodies.iter().copied())
                        .chain(s.arena_state.springs.iter().map(|p| p.entity))
                        .map(|e| (e, *world.get::<Transform>(e).unwrap()))
                        .collect();
                    check.mode_wait = 1;
                    return;
                }
                if !matches!(s.phase, Phase::Playing) {
                    for (e, pose) in &check.frozen {
                        assert_eq!(
                            world.get::<Transform>(*e).unwrap(),
                            pose,
                            "FlexTop moved before GO"
                        );
                    }
                    assert!(
                        !world
                            .get::<RapierConfiguration>(s.context)
                            .unwrap()
                            .physics_pipeline_active
                    );
                    assert_eq!(s.eliminated, [false; 4]);
                    assert!(s.robots.iter().all(|r| r.damage.health.received == 0.));
                    if matches!(s.phase, Phase::Introduction(_)) {
                        shot(world, "flextop-introduction");
                        world.resource_mut::<Session>().begin_countdown();
                    }
                    return;
                }
                assert_eq!(s.eliminated, [false; 4]);
                info!(
                    "PASS: native FlexTop and all four robots stay frozen throughout introduction/countdown; no pre-match elimination"
                );
                check.frozen.clear();
            }
            let mut s = world.resource_mut::<Session>();
            assert_eq!(s.robots.len(), mode.slots(), "{:?}", s.error);
            if mode == Mode::KingOfHill {
                // Computer robots race to the hill, and a contested hill gives no points.
                s.robots.iter_mut().skip(1).for_each(cut_power);
            }
            s.phase = Phase::Playing;
            check.mode_wait = 0;
        }
        7 => {
            check.mode_wait += 1;
            if check.mode_wait < 5 {
                return;
            }
            let s = world.resource::<Session>();
            assert_eq!(world.resource::<Navigation>().page, Page::Match);
            for r in &s.robots {
                let p = world.get::<Transform>(r.bodies[0]).unwrap();
                assert!(p.translation.is_finite() && p.translation.y > s.arena_state.ringout_y);
            }
            for i in 1..=mode.slots() {
                assert!(
                    !world
                        .resource::<legacy_ui::State>()
                        .visibility
                        .get(&format!("player{i} status"))
                        .is_some_and(|v| !*v)
                );
            }
            info!(
                "Arena view {}: player {:?}, camera {:?}",
                key,
                world.get::<Transform>(s.robots[0].bodies[0]),
                world.get::<Transform>(s.camera)
            );
            assert_eq!(
                world.resource::<legacy_ui::State>().values["camera textbox"],
                "Automatic Camera"
            );
            shot(world, &format!("mode-{}-battle", check.mode_case));
            check.mode_wait = 0;
            check.camera_step = 0;
        }
        8 => {
            if !arena_cameras(world, check, key) {
                return;
            }
        }
        9 => {
            let s = world.resource::<Session>();
            let destination = s.arena_state.king.as_ref().map(|z| (z.min + z.max) * 0.5);
            let y = s.arena_state.ringout_y - 2.;
            if mode == Mode::KingOfHill {
                move_robot(world, 0, destination.unwrap());
            } else if mode == Mode::TableTop {
                for slot in 1..4 {
                    move_robot(world, slot, Vec3::new(slot as f32, y, 0.));
                }
            } else {
                let mut s = world.resource_mut::<Session>();
                let start = if mode == Mode::Teams { 2 } else { 1 };
                for r in s.robots.iter_mut().skip(start) {
                    queue_knockout(r);
                }
            }
        }
        10 => {
            check.mode_wait += 1;
            if mode == Mode::KingOfHill {
                if check.mode_wait < 10 {
                    return;
                }
                let mut s = world.resource_mut::<Session>();
                assert!(
                    s.score[0] >= 10.,
                    "Hill did not award exclusive occupancy: {:?}",
                    s.score
                );
                assert_eq!(&s.score[1..], &[0.; 3]);
                s.remaining = 0.;
            }
        }
        11 => {
            let s = world.resource::<Session>();
            assert_eq!(
                world.resource::<Navigation>().page,
                Page::Results,
                "{mode:?} objective did not finish match"
            );
            assert_eq!(
                s.winners,
                if mode == Mode::Teams {
                    [true, true, false, false]
                } else {
                    [true, false, false, false]
                }
            );
            shot(world, &format!("mode-{}-results", check.mode_case));
            world.resource_mut::<Navigation>().page = Page::Exhibition;
        }
        12 => {
            assert!(world.resource::<Session>().robots.is_empty());
            check.mode_case += 1;
            check.mode_step = 0;
            return;
        }
        _ => unreachable!(),
    }
    check.mode_step += 1;
}
/// Press F3 through every static camera, F2 back to the player, then F4 through every watch
/// camera. The match ends on the last one, and the next arena may declare fewer.
fn arena_cameras(world: &mut World, check: &mut Check, key: &str) -> bool {
    let s = world.resource::<Session>();
    let cameras = &s.arenas[s.arena].cameras;
    let fixed = cameras.fixed.iter().map(|c| (KeyCode::F3, c.name.clone()));
    let watch = cameras.watch.iter().map(|c| (KeyCode::F4, c.name.clone()));
    let player = [(KeyCode::F2, "Player Camera".into())];
    let tour = fixed.chain(player).chain(watch).collect::<Vec<_>>();
    if let Some(step) = check.camera_step.checked_sub(1) {
        let (pressed, name) = &tour[step];
        assert_eq!(
            world
                .resource::<legacy_ui::State>()
                .values
                .get("camera textbox"),
            Some(name),
            "{key} {pressed:?}"
        );
        info!(
            "Arena camera {key} {name}: {:?}",
            world.get::<Transform>(s.camera).unwrap()
        );
        let pressed = *pressed;
        shot(world, &format!("camera-{key}-{step}"));
        function_key(world, pressed, ButtonState::Released);
    }
    let Some((next, _)) = tour.get(check.camera_step) else {
        return true;
    };
    function_key(world, *next, ButtonState::Pressed);
    check.camera_step += 1;
    false
}

/// Lands the hull and its parts, not the tyres, on the arena floor.
fn drop_upside_down(world: &mut World, slot: usize) {
    let bodies = world.resource::<Session>().robots[slot].bodies.clone();
    let origin = world.get::<Transform>(bodies[0]).unwrap().translation;
    let turn = Quat::from_rotation_z(std::f32::consts::PI);
    for body in bodies {
        let mut pose = world.get_mut::<Transform>(body).unwrap();
        pose.translation = origin + Vec3::Y * 1.2 + turn * (pose.translation - origin);
        pose.rotation = turn * pose.rotation;
        *world.get_mut::<Velocity>(body).unwrap() = Velocity {
            linear: Vec3::new(3., -7., 0.),
            angular: Vec3::ZERO,
        };
    }
}
fn move_robot(world: &mut World, slot: usize, destination: Vec3) {
    let bodies = world.resource::<Session>().robots[slot].bodies.clone();
    let origin = world.get::<Transform>(bodies[0]).unwrap().translation;
    for body in bodies {
        world.get_mut::<Transform>(body).unwrap().translation += destination - origin;
        *world.get_mut::<Velocity>(body).unwrap() = Velocity::zero();
    }
}
