//! Shared native in-match HUD and results. Entry menus remain in their own modules.
use super::*;
use crate::{
    editor::panels::{patch, text},
    legacy_ui::{State, UiEvent, assets::LegacyAssets, widgets::*},
    multiplayer::chat,
};
use std::sync::Arc;

fn immobilized_sprite(position: &str) -> ra2_formats::gib::Widget {
    ra2_formats::gib::Widget {
        kind: "Image".into(),
        fields: [
            ("Name", "immobilized sprite"),
            ("_Filename", "common/immobile.tga"),
            ("_Alpha", "true"),
            ("Size", "78 0 24 0"),
            ("Position", position),
            ("ChildOrder", "100"),
        ]
        .into_iter()
        .map(|(key, value)| (key.into(), vec![value.into()]))
        .collect(),
        wrapped: None,
        children: vec![],
    }
}

/// The names of everybody who watched, in the free space between the buttons of
/// `common/matchresults.gib`. A result cell belongs to a robot, so all four can be taken.
fn spectator_line<'a>(
    assets: &LegacyAssets,
    names: impl Iterator<Item = &'a str>,
) -> Option<ra2_formats::gib::Widget> {
    const NAME: &str = "Spectator [TextBox]";
    let names = names.collect::<Vec<_>>();
    if names.is_empty() {
        return None;
    }
    let cell = assets.widget("common/result_cell.gib").ok()?;
    let mut line = cell.find(NAME)?.clone();
    patch(&mut line, NAME, "Position", "122 0 397 0");
    patch(&mut line, NAME, "Size", "300 0 16 0");
    patch(&mut line, NAME, "Editable", "false");
    patch(&mut line, NAME, "ChildOrder", "100");
    text(
        &mut line,
        NAME,
        &format!("Spectators: {}", names.join(", ")),
    );
    Some(line)
}
/// Without a keyboard, chat needs a button. So does the menu for a spectator, because the
/// touch controls that have one only appear while driving.
fn touch_buttons(root: &mut ra2_formats::gib::Widget, assets: &LegacyAssets, spectator: bool) {
    let controls = legacy_ui::controls::Controls(assets);
    let mut buttons = vec![("chat button", "Chat", 446.)];
    if spectator {
        buttons.push(("menu button", "Menu", 510.));
    }
    for (name, caption, x) in buttons {
        if let Ok(mut button) = controls.button(name, caption, [x, 10., 56., 32.]) {
            legacy_ui::controls::set(&mut button, "ChildOrder", 100);
            root.children.push(button);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn input(
    mut s: ResMut<Session>,
    mut events: ResMut<legacy_ui::Events>,
    mut nav: ResMut<Navigation>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
    mut draft: ResMut<crate::frontend::Draft>,
    settings: Res<crate::settings::EngineSettings>,
    mut network: ResMut<crate::multiplayer::Multiplayer>,
    mut state: ResMut<State>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    let playing = nav.page == Page::Match && s.network;
    if playing && state.focused.is_empty() && keys.any_just_pressed(chat::OPEN) {
        state.focused = chat::FIELD.into();
    }
    if !matches!(nav.page, Page::Match | Page::Results) {
        return;
    }
    for event in std::mem::take(&mut events.0) {
        match &event {
            UiEvent::Value { name, value } if name == chat::FIELD => {
                network.chat.draft.clone_from(value);
            }
            UiEvent::Submit(name) if name == chat::FIELD => {
                let message = std::mem::take(&mut network.chat.draft);
                network.say(message);
            }
            _ => {}
        }
        if let UiEvent::Activate { name, .. } = event {
            sounds.play("Sounds/button_click.wav");
            if let Some(slot) = (0..4).find(|slot| name == status_card(*slot)) {
                s.watch(slot);
            }
            match name.as_str() {
                "chat button" => state.focused = chat::FIELD.into(),
                "menu button" => {
                    nav.back = nav.page;
                    nav.page = Page::Pause;
                }

                "continue button" => {
                    if s.network {
                        network.return_lobby();
                    } else {
                        nav.page = s.after_match;
                    }
                }
                "Quit Session button" | "main menu button" => nav.page = Page::Main,
                "options button" => {
                    nav.back = nav.page;
                    nav.page = Page::Settings;
                    draft.0 = settings.clone();
                }
                "skip button" if !s.network && matches!(s.phase, Phase::Introduction(_)) => {
                    s.begin_countdown()
                }
                "ok button" | "cancel button" => {
                    s.error = None;
                    network.error = None;
                }
                _ => {}
            }
        }
    }
}
/// Runs after [`input`], which still needs the draft of a message that was just sent.
pub(crate) fn chat_keys(
    nav: Res<Navigation>,
    state: Res<State>,
    keys: Res<ButtonInput<KeyCode>>,
    mut network: ResMut<crate::multiplayer::Multiplayer>,
) {
    let focused = nav.page == Page::Match && state.focused == chat::FIELD;
    network.bypass_change_detection().chat.track(focused, &keys);
}
/// The parts of `common/statusmeters.gib` that go dark with a robot that was taken out.
const DARKENED: [&str; 6] = [
    "main background",
    "battery bar",
    "air bar",
    "red dot",
    "yellow dot",
    "green dot",
];
fn status_card(slot: usize) -> String {
    format!("player{} status", slot + 1)
}
/// Opacity steps of a fading message: each one repaints the interface.
const FADE_STEPS: f32 = 16.;

/// What the interface was last built from.
#[derive(PartialEq)]
pub(crate) struct Built {
    page: Page,
    revision: u64,
    network: u64,
    damage_messages: bool,
    typing: bool,
    /// Messages on screen, with their opacity.
    chat: Vec<(String, u8)>,
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn bind(
    s: Res<Session>,
    nav: Res<Navigation>,
    mut state: ResMut<State>,
    assets: Res<LegacyAssets>,
    poses: Query<&Transform, With<RobotBody>>,
    settings: Res<crate::settings::EngineSettings>,
    mut last: Local<Option<Built>>,
    network: Res<crate::multiplayer::Multiplayer>,
    time: Res<Time<bevy::time::Real>>,
) {
    let page = if nav.page == Page::Settings {
        nav.back
    } else {
        nav.page
    };
    if !matches!(page, Page::Match | Page::Results) {
        *last = None;
        return;
    }
    if last.as_ref().is_none_or(|last| last.page != page) {
        state.focused.clear();
        state.popup = None;
    }
    let chat_visible = s.network && page == Page::Match;
    let typing = chat_visible && state.focused == chat::FIELD;
    let built = Built {
        page,
        revision: s.revision,
        network: if s.network { network.revision } else { 0 },
        damage_messages: settings.damage_messages,
        typing,
        chat: if chat_visible {
            network
                .chat
                .log
                .recent(time.elapsed())
                .map(|(text, opacity)| (text.into(), (opacity * FADE_STEPS).ceil() as u8))
                .collect()
        } else {
            vec![]
        },
    };
    if last.as_ref() == Some(&built) {
        return;
    }
    state.rebuild();
    let mut root = widget(&assets, "common/gamewindow.gib");
    state.visibility.insert("chat group".into(), typing);
    state
        .visibility
        .insert("chat displaybox".into(), chat_visible);
    if chat_visible {
        state
            .values
            .insert(chat::FIELD.into(), network.chat.draft.clone());
        if let Some(font) = assets.font("fg_mcn14")
            && let Some(display) = root.as_ref().and_then(|w| w.find("chat displaybox"))
            && let [width, _, height, _] = display.numbers("Size")[..]
        {
            let messages = built
                .chat
                .iter()
                .map(|(text, step)| (text.as_str(), *step as f32 / FADE_STEPS));
            state.values.insert(
                "chat displaybox".into(),
                chat::display(font, Vec2::new(width, height), messages),
            );
        }
        if cfg!(mobile)
            && let Some(root) = &mut root
        {
            touch_buttons(root, &assets, s.local_slot.is_none());
        }
    }
    if s.local_slot.is_none()
        && let Some(root) = &mut root
    {
        // Room for the robot's name in front of the camera's.
        patch(root, "camera textbox", "Size", "300 0 16 0");
    }
    *last = Some(built);
    state.root = root.map(Arc::new);
    state.visibility.insert(
        "skip group".into(),
        matches!(s.phase, Phase::Introduction(_)),
    );
    state.visibility.insert(
        "countdown group".into(),
        matches!(s.phase, Phase::Countdown(_)),
    );
    state.visibility.insert(
        "time group".into(),
        s.minutes != 0 && matches!(s.phase, Phase::Playing | Phase::Finished(_)),
    );
    state.values.insert(
        "count number".into(),
        if let Phase::Countdown(t) = s.phase {
            format!("{}", t.ceil() as u32)
        } else {
            String::new()
        },
    );
    let seconds = s.remaining.ceil() as u32;
    state.values.insert(
        "time".into(),
        format!("{}:{:02}", seconds / 60, seconds % 60),
    );
    let camera = super::camera::label(&s);
    let watched = s
        .robot(s.watched)
        .filter(|_| s.local_slot.is_none() && !matches!(s.phase, Phase::Introduction(_)))
        .and_then(|r| r.document.as_ref());
    state.values.insert(
        "camera textbox".into(),
        match watched {
            Some(robot) => format!("Watching {} - {camera}", robot.name),
            None => camera.into(),
        },
    );
    // Spectators pick a robot on its card. With Status Messages off, only the name is left of it.
    let picking = s.local_slot.is_none() && page == Page::Match;
    for slot in 0..4 {
        let present = s.robot(slot).is_some();
        state.visibility.insert(
            status_card(slot),
            present && (settings.damage_messages || picking),
        );
        if present && picking {
            state.interactive.insert(status_card(slot));
        }
    }
    for robot in s
        .robots
        .iter()
        .filter(|_| settings.damage_messages || picking)
    {
        let i = robot.id as usize - 1;
        if let Some(mut card) = widget(&assets, "common/statusmeters.gib") {
            text(
                &mut card,
                "name",
                robot.document.as_ref().map_or("", |r| r.name.as_str()),
            );
            text(&mut card, "points", &format!("{:.0}", s.score[i]));
            critical_hit_meter(&mut card, robot.damage.health.critical_hits);
            for (key, fraction, width) in [
                (
                    "battery bar",
                    robot.rig.as_ref().map_or(0., |r| r.electrical.fraction()),
                    52.,
                ),
                (
                    "air bar",
                    robot.rig.as_ref().map_or(0., |r| r.pneumatic.fraction()),
                    52.,
                ),
                (
                    "armor bar",
                    robot
                        .damage
                        .health
                        .parts
                        .first()
                        .map_or(0., |p| p.fraction()),
                    26.,
                ),
            ] {
                patch(
                    &mut card,
                    key,
                    "Size",
                    &format!("{} 0 4 0", width * fraction),
                );
            }
            // The original darkens the card of a player who left, and keeps the name, the
            // points and the armour as bright as before.
            if s.network && !robot.in_arena() {
                for key in DARKENED {
                    patch(&mut card, key, "_ForeColor", "0.3 0.3 0.3 1");
                }
            }
            if !settings.damage_messages {
                let Some(name) = card.find("name").cloned() else {
                    continue;
                };
                card = name;
            }
            rename(&mut card, &format!("status{i}/"));
            state.slots.insert(status_card(i), Arc::new(card));
        }
    }
    if s.network && !s.authority {
        state.disabled.insert("continue button".into());
    }
    if page == Page::Results
        && let Some(mut results) = widget(&assets, "common/matchresults.gib")
    {
        for i in 0..4 {
            let Some(robot) = s.robot(i) else {
                visible(&mut results, &format!("result slot {}", i + 1), false);
                continue;
            };
            if let Some(mut cell) = widget(&assets, "common/result_cell.gib") {
                if let Some(entry) = s.selected[i].and_then(|n| s.library.get(n)) {
                    text(&mut cell, "bot name", &entry.robot.name);
                    text(&mut cell, "team name", &entry.team);
                    image(&mut cell, "team logo", &entry.logo);
                    image(
                        &mut cell,
                        "bot preview",
                        &format!("exhibition/bot-{}.tga", s.selected[i].unwrap()),
                    );
                }
                text(&mut cell, "points", &format!("{:.0}", s.score[i]));
                visible(&mut cell, "winner text", s.winners[i]);
                let dead = robot
                    .bodies
                    .first()
                    .and_then(|e| poses.get(*e).ok())
                    .is_none_or(|p| defeated(robot, p.translation));
                if robot.damage.health.critical_hits == arena_core::health::CRITICAL_HITS_TO_DESTROY
                {
                    text(&mut cell, "immobilized text", "DESTROYED");
                }
                visible(
                    &mut cell,
                    "immobilized text",
                    !s.counted_out[i] && (dead || s.eliminated[i]),
                );
                if s.counted_out[i] {
                    cell.children.push(immobilized_sprite("389 0 57 0"));
                }
                visible(&mut cell, "Spectator [TextBox]", false);
                rename(&mut cell, &format!("result{i}/"));
                state
                    .slots
                    .insert(format!("result slot {}", i + 1), Arc::new(cell));
            }
        }
        if !s.network {
            // The original has only Continue here (0x487dff). Leaving another way would drop the
            // result of an event match.
            visible(&mut results, "Quit Session button", false);
        }
        if s.network
            && let Some(line) = spectator_line(&assets, network.spectators().map(|(_, name)| name))
        {
            results.children.push(line);
        }
        state.dialogs.push(Arc::new(results));
    }
    if let Some(error) = s.error.as_ref().or(if s.network {
        network.error.as_ref()
    } else {
        None
    }) && let Some(mut dialog) = widget(&assets, "common/messagebox.gib")
    {
        state.values.insert("text box".into(), error.clone());
        text(&mut dialog, "caption bar", "Exhibition");
        for name in ["yes button", "no button", "cancel button"] {
            visible(&mut dialog, name, false);
        }
        visible(&mut dialog, "ok button", true);
        state.dialogs.push(Arc::new(dialog));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_lasts_three_minutes_unless_the_player_chooses_otherwise() {
        let session = Session::default();
        assert_eq!((session.minutes, session.remaining), (3, 180.));
        assert_eq!(crate::team_hq::event::flow::EVENT_MINUTES, 3);
    }

    fn network_match_ui() -> App {
        let assets = LegacyAssets::load(&crate::test_assets::game_dir()).unwrap();
        let mut app = App::new();
        let mut staying = RobotInstance::new(1, Entity::PLACEHOLDER, default());
        staying.bodies.push(
            app.world_mut()
                .spawn((RobotBody, Transform::default()))
                .id(),
        );
        let leaver = RobotInstance::new(2, Entity::PLACEHOLDER, default());
        app.insert_resource(Session {
            network: true,
            robots: vec![staying, leaver],
            phase: Phase::Playing,
            ..default()
        })
        .insert_resource(Navigation {
            page: Page::Match,
            back: Page::Main,
        })
        .insert_resource(assets)
        .init_resource::<State>()
        .init_resource::<crate::settings::EngineSettings>()
        .init_resource::<crate::multiplayer::Multiplayer>()
        .init_resource::<Time<bevy::time::Real>>()
        .add_systems(Update, bind);
        app
    }

    #[test]
    #[ignore = "requires the original interface (RA2_GAME_DIR)"]
    fn critical_hits_change_the_meter_and_the_final_result() {
        let mut app = network_match_ui();
        for (hits, dot) in [(0, "green"), (1, "yellow"), (2, "red"), (3, "red")] {
            let mut session = app.world_mut().resource_mut::<Session>();
            session.robots[0].damage.health.critical_hits = hits;
            session.revision += 1;
            app.update();
            let frame = legacy_ui::layout::compose(
                app.world().resource::<LegacyAssets>(),
                app.world().resource::<State>(),
                800,
                600,
            );
            for color in ["green", "yellow", "red"] {
                assert_eq!(
                    frame.regions.contains_key(&format!("status0/{color} dot")),
                    color == dot
                );
            }
        }
        app.world_mut().resource_mut::<Navigation>().page = Page::Results;
        app.update();
        let cell = &app.world().resource::<State>().slots["result slot 1"];
        let label = cell.find("result0/immobilized text").unwrap();
        assert!(label.flag("Visible"));
        assert_eq!(label.children[0].value("_Text"), "DESTROYED");
    }

    #[test]
    #[ignore = "requires the original interface (RA2_GAME_DIR)"]
    fn the_card_of_a_robot_taken_out_of_a_network_match_goes_dark() {
        let mut app = network_match_ui();
        app.update();
        let tint = |slot, part| {
            let card = &app.world().resource::<State>().slots[&status_card(slot)];
            card.find(&format!("status{slot}/{part}"))
                .unwrap()
                .value("_ForeColor")
                .to_owned()
        };
        for part in DARKENED {
            assert_eq!(tint(0, part), "1 1 1 1", "{part}");
            assert_eq!(tint(1, part), "0.3 0.3 0.3 1", "{part}");
        }
        assert_eq!(tint(1, "armor bar"), "1 1 1 1");
    }

    #[test]
    fn no_limit_hides_the_clock_and_only_elimination_ends_the_duel() {
        use arena_core::health::PartHealth;
        let mut app = App::new();
        let mut session = Session {
            minutes: 0,
            remaining: 0.,
            phase: Phase::Playing,
            ..default()
        };
        session.arena_state.ringout_y = -10.;
        let mut document = arena_core::editor::Workshop::new().robot;
        let mut board = document.components[0].clone();
        board.class = "ControlBoard".into();
        document.components.push(board);
        for id in 1..=2 {
            let mut robot = RobotInstance::new(id, Entity::PLACEHOLDER, default());
            robot.document = Some(document.clone());
            robot.damage.health.parts = vec![PartHealth::new(100., true); 2];
            robot.bodies.push(
                app.world_mut()
                    .spawn((RobotBody, Transform::default()))
                    .id(),
            );
            session.robots.push(robot);
        }
        app.insert_resource(session)
            .insert_resource(Navigation {
                page: Page::Match,
                back: Page::Main,
            })
            .init_resource::<LegacyAssets>()
            .init_resource::<State>()
            .init_resource::<crate::settings::EngineSettings>()
            .init_resource::<crate::multiplayer::Multiplayer>()
            .init_resource::<Time<bevy::time::Real>>()
            .add_systems(Update, (crate::battle::step, bind).chain());
        app.update();
        for damage in [100., 41., 41., 41.] {
            assert_eq!(app.world().resource::<Session>().phase, Phase::Playing);
            assert!(!app.world().resource::<State>().visibility["time group"]);
            app.world_mut().resource_mut::<Session>().robots[1]
                .damage
                .health
                .apply(0, damage, Vec3::ZERO);
            app.update();
        }
        assert_eq!(
            app.world().resource::<Session>().phase,
            Phase::Finished(Some(0))
        );
    }

    #[test]
    fn damage_messages_off_hides_status_bars_but_keeps_the_timer_and_results() {
        let assets = std::env::var_os("RA2_GAME_DIR").map_or_else(LegacyAssets::default, |root| {
            LegacyAssets::load(std::path::Path::new(&root)).unwrap()
        });
        let native = assets.widget("common/gamewindow.gib").is_ok();
        let mut app = App::new();
        app.insert_resource(Session {
            robots: [1, 2]
                .map(|id| RobotInstance::new(id, Entity::PLACEHOLDER, default()))
                .into(),
            phase: Phase::Playing,
            score: [40., 15., 0., 0.],
            ..default()
        })
        .insert_resource(Navigation {
            page: Page::Match,
            back: Page::Main,
        })
        .insert_resource(assets)
        .init_resource::<State>()
        .init_resource::<crate::settings::EngineSettings>()
        .init_resource::<crate::multiplayer::Multiplayer>()
        .init_resource::<Time<bevy::time::Real>>()
        .add_systems(Update, bind);
        // The match revision never changes here: the setting alone must redraw the HUD.
        for enabled in [true, false, true] {
            app.world_mut()
                .resource_mut::<crate::settings::EngineSettings>()
                .damage_messages = enabled;
            app.update();
            let state = app.world().resource::<State>();
            assert_eq!(state.visibility["player1 status"], enabled);
            assert_eq!(state.visibility["player2 status"], enabled);
            assert!(!state.visibility["player3 status"]);
            assert!(state.visibility["time group"]);
            if native {
                let frame = legacy_ui::layout::compose(
                    app.world().resource::<LegacyAssets>(),
                    state,
                    800,
                    600,
                );
                assert_eq!(frame.regions.contains_key("status0/armor bar"), enabled);
                assert!(frame.regions.contains_key("time group"));
            }
        }
        app.world_mut()
            .resource_mut::<crate::settings::EngineSettings>()
            .damage_messages = false;
        app.world_mut().resource_mut::<Navigation>().page = Page::Results;
        app.update();
        if native {
            let frame = legacy_ui::layout::compose(
                app.world().resource::<LegacyAssets>(),
                app.world().resource::<State>(),
                800,
                600,
            );
            assert!(frame.regions.contains_key("result0/points"));
            let button = |name| frame.hits.iter().any(|hit| hit.name == name);
            assert!(button("continue button") && !button("Quit Session button"));
        }
        assert_eq!(app.world().resource::<Session>().score, [40., 15., 0., 0.]);
    }

    #[test]
    fn spectators_pick_a_robot_by_name_with_damage_messages_off() {
        let Some(root) = std::env::var_os("RA2_GAME_DIR") else {
            return;
        };
        let mut app = App::new();
        app.insert_resource(Session {
            network: true,
            local_slot: None,
            robots: [1, 2]
                .map(|id| {
                    let mut robot = RobotInstance::new(id, Entity::PLACEHOLDER, default());
                    // Only a robot in the arena can be watched.
                    robot.bodies.push(Entity::PLACEHOLDER);
                    robot
                })
                .into(),
            phase: Phase::Playing,
            ..default()
        })
        .insert_resource(Navigation {
            page: Page::Match,
            back: Page::Main,
        })
        .insert_resource(LegacyAssets::load(std::path::Path::new(&root)).unwrap())
        .insert_resource(crate::settings::EngineSettings {
            damage_messages: false,
            ..default()
        })
        .init_resource::<State>()
        .init_resource::<legacy_ui::Events>()
        .init_resource::<crate::ui_sound::Sounds>()
        .insert_resource(crate::frontend::Draft(default()))
        .init_resource::<ButtonInput<KeyCode>>()
        .init_resource::<crate::multiplayer::Multiplayer>()
        .init_resource::<Time<bevy::time::Real>>()
        .add_systems(Update, (input, bind).chain());
        app.update();
        let compose = |app: &App| {
            legacy_ui::layout::compose(
                app.world().resource::<LegacyAssets>(),
                app.world().resource::<State>(),
                800,
                600,
            )
        };
        let frame = compose(&app);
        let card = |name: &str| frame.hits.iter().any(|hit| hit.name == name);
        assert!(card("player1 status") && card("player2 status"));
        assert!(!card("player3 status"));
        assert!(frame.regions.contains_key("status1/name"));
        for hidden in ["points", "battery bar", "air bar", "armor bar"] {
            assert!(!frame.regions.contains_key(&format!("status1/{hidden}")));
        }
        app.world_mut()
            .resource_mut::<legacy_ui::Events>()
            .0
            .push(UiEvent::Activate {
                name: "player2 status".into(),
                owner: String::new(),
                point: Vec2::ZERO,
                double: false,
            });
        app.update();
        assert_eq!(app.world().resource::<Session>().watched, 1);
        // Someone who drives sees no card at all.
        let mut session = app.world_mut().resource_mut::<Session>();
        session.local_slot = Some(0);
        session.revision += 1;
        app.update();
        let frame = compose(&app);
        assert!(!frame.regions.contains_key("status1/name"));
        assert!(!frame.hits.iter().any(|hit| hit.name == "player2 status"));
    }
}
