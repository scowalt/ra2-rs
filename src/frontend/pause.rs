//! Native modal presentation; match and network state remain in their runtimes.
use super::{
    Draft, Navigation, Page,
    ui::{self, Action, Status},
};
use crate::{
    legacy_ui::{
        Events, State, UiEvent,
        assets::LegacyAssets,
        controls::Controls,
        widgets::{patch, text},
    },
    settings::EngineSettings,
};
use bevy::prelude::*;
use std::sync::Arc;
#[derive(Resource, Default)]
pub(crate) struct PauseUi(pub State);

#[allow(
    clippy::too_many_arguments,
    reason = "Pause actions bind existing match and network services"
)]
pub(super) fn input(
    mut events: ResMut<Events>,
    mut nav: ResMut<Navigation>,
    mut draft: ResMut<Draft>,
    mut settings: ResMut<EngineSettings>,
    mut status: ResMut<Status>,
    mut net: ResMut<crate::multiplayer::Multiplayer>,
    mut battle: ResMut<crate::battle::Session>,
    mut exit: MessageWriter<crate::shutdown::ExitRequest>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
) {
    if nav.page != Page::Pause {
        return;
    }
    for event in std::mem::take(&mut events.0) {
        if let UiEvent::Activate { name, .. } = event {
            let action = match name.as_str() {
                "resume button" => Action::Resume,
                "options button" => Action::Settings,
                "quit button" => Action::Quit,
                "end match button" => {
                    if battle.network && net.spectating() && !net.host {
                        net.stop_watching(&mut battle);
                        nav.page = Page::Multiplayer;
                    } else if battle.network {
                        net.return_lobby();
                        nav.page = Page::Multiplayer;
                    } else if battle.after_match == Page::Event {
                        battle.concede();
                        nav.page = Page::Results;
                    } else {
                        nav.page = battle.after_match;
                    }
                    sounds.play("Sounds/button_click.wav");
                    continue;
                }
                "pause match button" if battle.network && battle.authority && net.host => {
                    let tick = net.tick;
                    let paused = !net.paused;
                    net.pause(tick, paused);
                    continue;
                }
                _ => continue,
            };
            sounds.play("Sounds/button_click.wav");
            if ui::dispatch(action, &mut nav, &mut draft, &mut settings, &mut status) {
                exit.write(crate::shutdown::ExitRequest);
            }
        }
    }
}
pub(super) fn sync(
    nav: Res<Navigation>,
    battle: Res<crate::battle::Session>,
    net: Res<crate::multiplayer::Multiplayer>,
    assets: Res<LegacyAssets>,
    mut modal: ResMut<PauseUi>,
    mut last: Local<Option<(bool, bool)>>,
) {
    let active = nav.page == Page::Pause || (nav.page == Page::Settings && nav.back == Page::Pause);
    if !active {
        *last = None;
        return;
    }
    let stamp = (battle.network && battle.authority, net.paused);
    if *last == Some(stamp) {
        return;
    }
    *last = Some(stamp);
    modal.0.rebuild();
    let Ok(dialog) = assets.widget("common/ingame_dialog.gib") else {
        return;
    };
    let mut dialog = (*dialog).clone();
    if battle.network {
        text(&mut dialog, "end match button", "Leave Match");
    }
    if !crate::shutdown::CAN_QUIT {
        crate::legacy_ui::widgets::visible(&mut dialog, "quit button", false);
    }
    if stamp.0 {
        patch(&mut dialog, "in game popup win", "Size", "160 0 246 0");
        patch(&mut dialog, "background group", "Size", "159 0 245 0");
        patch(&mut dialog, "quit button", "Position", "26 0 208 0");
        if let Ok(button) = Controls(&assets).button(
            "pause match button",
            if net.paused {
                "Unpause Match"
            } else {
                "Pause Match"
            },
            [26., 170., 110., 24.],
        ) {
            dialog.children.push(button);
        }
    }
    modal.0.dialogs.push(Arc::new(dialog));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        battle::{Phase, Session},
        gameplay::RobotInstance,
    };

    /// End Match while the player leads by far.
    fn end_match(after_match: Page) -> (Page, Session) {
        let mut app = App::new();
        app.insert_resource(Session {
            robots: [1, 2]
                .map(|id| RobotInstance::new(id, Entity::PLACEHOLDER, default()))
                .into(),
            phase: Phase::Playing,
            score: [2000., 0., 0., 0.],
            after_match,
            ..default()
        })
        .insert_resource(Navigation {
            page: Page::Pause,
            back: Page::Main,
        })
        .insert_resource(Events(vec![UiEvent::Activate {
            name: "end match button".into(),
            owner: String::new(),
            point: Vec2::ZERO,
            double: false,
        }]))
        .insert_resource(Draft(default()))
        .init_resource::<EngineSettings>()
        .init_resource::<Status>()
        .init_resource::<crate::multiplayer::Multiplayer>()
        .init_resource::<crate::ui_sound::Sounds>()
        .add_message::<crate::shutdown::ExitRequest>()
        .add_systems(Update, input);
        app.update();
        let page = app.world().resource::<Navigation>().page;
        (page, app.world_mut().remove_resource().unwrap())
    }

    #[test]
    fn end_match_gives_an_event_match_to_the_opponent_on_the_results_window() {
        let (page, session) = end_match(Page::Event);
        assert_eq!(page, Page::Results);
        assert_eq!(session.phase, Phase::Finished(Some(1)));
        assert_eq!(session.winners, [false, true, false, false]);
        assert_eq!(session.score[0], 2000.);

        let (page, session) = end_match(Page::Exhibition);
        assert_eq!(page, Page::Exhibition);
        assert_eq!(session.phase, Phase::Playing);
    }
}
