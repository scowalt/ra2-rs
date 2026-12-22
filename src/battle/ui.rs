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
        matches!(s.phase, Phase::Playing | Phase::Finished(_)),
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
    state.values.insert(
        "camera textbox".into(),
        if matches!(s.phase, Phase::Introduction(_)) {
            "Arena Introduction".into()
        } else if s.local_slot.is_none()
            && let Some(robot) = s.robot(s.watched).and_then(|r| r.document.as_ref())
        {
            format!("Watching {} - {}", robot.name, s.follow.mode.label())
        } else {
            s.follow.mode.label().into()
        },
    );
    for slot in 0..4 {
        let present = s.robot(slot).is_some();
        state.visibility.insert(status_card(slot), present);
        if present && s.local_slot.is_none() && page == Page::Match {
            state.interactive.insert(status_card(slot));
        }
    }
    for robot in &s.robots {
        let i = robot.id as usize - 1;
        if let Some(mut card) = widget(&assets, "common/statusmeters.gib") {
            text(
                &mut card,
                "name",
                robot.document.as_ref().map_or("", |r| r.name.as_str()),
            );
            text(&mut card, "points", &format!("{:.0}", s.score[i]));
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
            if !s.robots.iter().any(|r| r.id as usize == i + 1) {
                visible(&mut results, &format!("result slot {}", i + 1), false);
                continue;
            }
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
                let dead = s
                    .robots
                    .iter()
                    .find(|r| r.id as usize == i + 1)
                    .and_then(|r| {
                        r.bodies
                            .first()
                            .and_then(|e| poses.get(*e).ok())
                            .map(|p| defeated(r, p.translation))
                    })
                    .unwrap_or(true);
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
