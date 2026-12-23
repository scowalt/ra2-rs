//! Shared native in-match HUD and results. Entry menus remain in their own modules.
use super::*;
use crate::{
    editor::panels::{patch, text},
    legacy_ui::{State, assets::LegacyAssets, widgets::*},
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn input(
    mut s: ResMut<Session>,
    mut events: ResMut<legacy_ui::Events>,
    mut nav: ResMut<Navigation>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
    mut draft: ResMut<crate::frontend::Draft>,
    settings: Res<crate::settings::EngineSettings>,
    mut network: ResMut<crate::multiplayer::Multiplayer>,
) {
    if !matches!(nav.page, Page::Match | Page::Results) {
        return;
    }
    for event in std::mem::take(&mut events.0) {
        if let crate::legacy_ui::UiEvent::Activate { name, .. } = event {
            sounds.play("Sounds/button_click.wav");
            match name.as_str() {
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
#[allow(clippy::too_many_arguments)]
pub(crate) fn bind(
    s: Res<Session>,
    nav: Res<Navigation>,
    mut state: ResMut<State>,
    assets: Res<LegacyAssets>,
    poses: Query<&Transform, With<RobotBody>>,
    settings: Res<crate::settings::EngineSettings>,
    mut last: Local<Option<(Page, u64, bool, String)>>,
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
    let notices = network.match_notices(time.elapsed_secs_f64());
    let stamp = (page, s.revision, settings.damage_messages, notices);
    if last.as_ref() == Some(&stamp) {
        return;
    }
    if last.as_ref().is_none_or(|(p, ..)| *p != page) {
        state.focused.clear();
        state.popup = None;
    }
    let notices = &last.insert(stamp).3;
    state.rebuild();
    state.root = assets.widget("common/gamewindow.gib").ok();
    state.visibility.insert("chat group".into(), false);
    state
        .visibility
        .insert("chat displaybox".into(), !notices.is_empty());
    state.values.insert(
        "chat displaybox".into(),
        format!("<text font fg_mcn14>{notices}</text>"),
    );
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
    state
        .values
        .insert("camera textbox".into(), super::camera::label(&s).into());
    for slot in 0..4 {
        state.visibility.insert(
            format!("player{} status", slot + 1),
            settings.damage_messages && s.robots.iter().any(|r| r.id as usize == slot + 1),
        );
    }
    for robot in s.robots.iter().filter(|_| settings.damage_messages) {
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
            state
                .slots
                .insert(format!("player{} status", i + 1), Arc::new(card));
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
        }
        assert_eq!(app.world().resource::<Session>().score, [40., 15., 0., 0.]);
    }
}
