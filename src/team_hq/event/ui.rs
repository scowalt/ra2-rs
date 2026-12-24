//! Event bracket and results screens, bound onto the original event_bracket and event_winner windows.
use super::{
    bench,
    bracket::{self, Tone},
    flow::{self, Event},
    run::Entrant,
    season_end,
    spec::EventSpec,
};
use crate::{
    battle::{Announcer, Scene, Session},
    frontend::{Navigation, Page},
    legacy_ui::{
        self, State, UiEvent,
        assets::LegacyAssets,
        controls::{Controls, node, set},
        widgets::{image, text, visible, widget},
    },
    team_hq::{Headquarters, data::NativeData},
};
use bevy::prelude::*;
use ra2_formats::gib::Widget;
use std::sync::Arc;

const BUTTON_ROW: f32 = 56.;

#[allow(clippy::too_many_arguments)]
pub fn capture(
    mut hq: ResMut<Headquarters>,
    mut event: ResMut<Event>,
    session: Res<Session>,
    nav: Res<Navigation>,
    data: Option<Res<NativeData>>,
) {
    if nav.page != Page::Results || session.network || session.after_match != Page::Event {
        return;
    }
    let Some(data) = data else {
        return;
    };
    if let Err(error) = flow::capture(&mut hq, &data, &mut event, &session) {
        event.message = Some(error);
        event.touch();
    }
}

#[allow(clippy::too_many_arguments)]
pub fn input(
    mut hq: ResMut<Headquarters>,
    mut event: ResMut<Event>,
    mut events: ResMut<legacy_ui::Events>,
    mut state: ResMut<State>,
    mut nav: ResMut<Navigation>,
    mut session: ResMut<Session>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
    mut announcer: ResMut<Announcer>,
    options: Res<crate::Options>,
    catalog: Res<crate::editor::catalog::Catalog>,
    mut assets: ResMut<LegacyAssets>,
    data: Option<Res<NativeData>>,
    mut draft: ResMut<crate::frontend::Draft>,
    settings: Res<crate::settings::EngineSettings>,
    mut previous: Local<Option<Page>>,
) {
    flow::restore(&mut event, &mut session, &nav);
    // A season whose last event is played opens its results before Team HQ, also after a restart.
    if nav.page == Page::TeamHQ
        && *previous != Some(Page::TeamHQ)
        && let (Some(data), Ok(team)) = (&data, hq.team())
        && season_end::due(&hq, data, team)
    {
        open_season_end(&mut event, &mut state, team);
        nav.page = Page::Event;
    }
    let arrived = nav.page == Page::Event && *previous != Some(Page::Event);
    *previous = Some(nav.page);
    if nav.page != Page::Event {
        return;
    }
    let Some(data) = data else {
        return;
    };
    if arrived {
        if let Err(error) = flow::arrive(&mut hq, &data, &mut event, session.error.is_some()) {
            event.message = Some(error);
            event.touch();
        }
        for line in event.announce() {
            announcer.say(Scene::Bracket, format!("Sounds/announcers/{line}.wav"));
        }
    }
    for ui_event in std::mem::take(&mut events.0) {
        let UiEvent::Activate { name, owner, .. } = ui_event else {
            continue;
        };
        sounds.play("Sounds/button_click.wav");
        event.touch();
        if event.message.is_some() || session.error.is_some() {
            if name == "ok button" || name == "cancel button" {
                event.message = None;
                session.error = None;
            }
            continue;
        }
        if event.help {
            event.help = name != "close button";
            continue;
        }
        let result = match name.as_str() {
            "Help button" if event.run.is_some() => {
                event.help = true;
                Ok(())
            }
            "Options button" => {
                nav.back = nav.page;
                nav.page = Page::Settings;
                draft.0 = settings.clone();
                Ok(())
            }
            "MainMenu button" | "main menu button" => {
                nav.page = Page::Main;
                Ok(())
            }
            "play button" if event.run.as_ref().is_some_and(|run| run.finished()) => {
                flow::save_or_settle(&mut hq, &data, &mut event)
            }
            "play button" if event.run.is_some() => flow::play(
                &mut event,
                &hq,
                &data,
                &mut session,
                &options,
                &catalog,
                &mut assets,
            ),
            "Less" | "Down" if state.cells.contains_key(&owner) => {
                let row = state.scroll.entry(owner).or_default();
                *row = if name == "Less" {
                    row.saturating_sub(1)
                } else {
                    row.saturating_add(1)
                };
                Ok(())
            }
            "continue button" if event.ceremony.is_some() => {
                season_end::advance(&mut hq, &data, &mut event).map(|closed| {
                    if closed {
                        return_to_hq(&mut hq, &mut event, &mut nav);
                    }
                })
            }
            "continue button" if season_end::due(&hq, &data, event.team) => {
                let team = event.team;
                open_season_end(&mut event, &mut state, team);
                Ok(())
            }
            "continue button" => {
                return_to_hq(&mut hq, &mut event, &mut nav);
                Ok(())
            }
            "repair button" => flow::repair(&mut hq, &data, &mut event),
            "repair all button" => flow::repair_all(&mut hq, &data, &mut event),
            "finished button" => flow::finish_repairs(&mut hq, &data, &mut event),
            "later button" => {
                let left = flow::leave(&mut hq, &data, &mut event);
                if left.is_ok() && event.finished.is_none() {
                    return_to_hq(&mut hq, &mut event, &mut nav);
                }
                left
            }
            "forfeit button" if event.run.is_some() => {
                event.forfeiting = true;
                Ok(())
            }
            "no button" | "cancel button" => {
                event.forfeiting = false;
                Ok(())
            }
            "yes button" if event.forfeiting => {
                if let Some(run) = event.run.as_mut() {
                    run.forfeit();
                }
                flow::save_or_settle(&mut hq, &data, &mut event)
            }
            _ => {
                if let Some(component) = name.strip_prefix("repair:") {
                    event.selected = component.parse().ok();
                }
                Ok(())
            }
        };
        if let Err(error) = result {
            event.message = Some(error);
        }
    }
}

fn open_season_end(event: &mut Event, state: &mut State, team: usize) {
    state.scroll.remove(season_end::GRID);
    event.end_season(team);
}

fn return_to_hq(hq: &mut Headquarters, event: &mut Event, nav: &mut Navigation) {
    event.finished = None;
    event.forfeiting = false;
    hq.tab = 2;
    hq.slot_selected = false;
    hq.revision += 1;
    nav.page = Page::TeamHQ;
}

fn entrant_name(entrant: Entrant, data: &NativeData, hq: &Headquarters, event: &Event) -> String {
    match entrant {
        Entrant::Player => hq
            .teams
            .records
            .get(event.team)
            .map(|team| team.name())
            .unwrap_or_default(),
        Entrant::Ai { team, .. } => data
            .opponent(team)
            .map(|team| team.name())
            .unwrap_or_else(|| format!("Team {team}")),
    }
}

fn fit(assets: &LegacyAssets, font: &str, text: &str, width: f32) -> String {
    let Some(font) = assets.font(font) else {
        return text.into();
    };
    if font.measure(text) <= width {
        return text.into();
    }
    let mut cut: String = text.into();
    while !cut.is_empty() && font.measure(&format!("{cut}...")) > width {
        cut.pop();
    }
    format!("{}...", cut.trim_end())
}

fn rule(index: usize, rect: [f32; 4], color: &str) -> Widget {
    let [x, y, width, height] = rect;
    let mut line = node(
        "Rectangle",
        &format!("bracket line {index}"),
        [
            x.round(),
            y.round(),
            width.round().max(1.),
            height.round().max(1.),
        ],
        vec![],
    );
    set(&mut line, "Filled", "true");
    set(&mut line, "FillColor", color);
    set(&mut line, "BorderWidth", "0");
    line
}

fn bracket_widget(
    layout: &bracket::Layout,
    assets: &LegacyAssets,
    name: impl Fn(Entrant) -> String,
) -> Widget {
    let controls = Controls(assets);
    let mut children = vec![];
    for (index, line) in layout.lines.iter().enumerate() {
        children.push(rule(
            index,
            line.rect,
            if line.player {
                "1 0.85 0.2 1"
            } else {
                "0.8 0.8 0.86 1"
            },
        ));
    }
    let font = "fg_mcn14";
    for (index, label) in layout.labels.iter().enumerate() {
        let (ink, rule_color) = match label.tone {
            Tone::Player => ("1 0.85 0.2 1", "1 0.85 0.2 1"),
            Tone::Eliminated => ("0.55 0.55 0.6 1", "0.45 0.45 0.5 1"),
            Tone::Open => ("0.96 0.96 0.96 1", "0.8 0.8 0.86 1"),
            Tone::Pending => ("0.6 0.6 0.65 1", "0.5 0.5 0.56 1"),
        };
        children.push(rule(
            1000 + index,
            [label.x, label.center, label.width, 1.],
            rule_color,
        ));
        let Some(entrant) = label.entrant else {
            continue;
        };
        let caption = fit(assets, font, &name(entrant), label.width - 4.);
        let mut text = controls.label(
            &format!("bracket entrant {index}"),
            &caption,
            label.x + 2.,
            (label.center - 3.).round(),
        );
        set(&mut text, "_Font", font);
        set(&mut text, "_ForeColor", ink);
        children.push(text);
    }
    let mut group = node("Group", "bracket content", [0., 0., 0., 0.], children);
    set(&mut group, "Size", "1 1 1 1");
    group
}

fn dialog(state: &mut State, assets: &LegacyAssets, caption: &str, message: &str, confirm: bool) {
    let Some(mut window) = widget(assets, "common/messagebox.gib") else {
        return;
    };
    state.values.insert("caption bar".into(), caption.into());
    state.values.insert("text box".into(), message.into());
    for (name, show) in [
        ("yes button", confirm),
        ("no button", confirm),
        ("ok button", !confirm),
        ("cancel button", false),
    ] {
        visible(&mut window, name, show);
    }
    state.dialogs.push(Arc::new(window));
}

fn description(spec: &EventSpec) -> String {
    spec.description.replace(
        "<text font fg_mcn14>",
        "<text font fg_mcn14 color .8 .8 .8 1>",
    )
}

#[allow(clippy::too_many_arguments)]
pub fn bind(
    event: Res<Event>,
    hq: Res<Headquarters>,
    session: Res<Session>,
    nav: Res<Navigation>,
    data: Option<Res<NativeData>>,
    catalog: Res<crate::editor::catalog::Catalog>,
    assets: Res<LegacyAssets>,
    mut state: ResMut<State>,
    mut last: Local<Option<(Page, u64, u64)>>,
) {
    let page = if nav.page == Page::Settings {
        nav.back
    } else {
        nav.page
    };
    if page != Page::Event {
        *last = None;
        return;
    }
    let stamp = (page, event.revision, session.revision);
    if *last == Some(stamp) {
        return;
    }
    *last = Some(stamp);
    state.rebuild();
    let Some(data) = data else {
        return;
    };
    let name = |entrant| entrant_name(entrant, &data, &hq, &event);
    if let Some(ceremony) = event.ceremony {
        season_end::bind(ceremony, &hq, &data, event.team, &assets, &mut state);
    } else if let Some(done) = &event.finished {
        let Some(spec) = data.events.get(done.event) else {
            return;
        };
        let Some(mut window) = widget(&assets, "teamhq/event_winner.gib") else {
            return;
        };
        let won = done.run.rounds_won();
        for (key, value) in [
            ("team name", done.team.clone()),
            ("bot name", done.robot.clone()),
            ("rounds won", format!("{won}/{}", done.run.total_rounds)),
            ("team points", done.run.tally.points.to_string()),
        ] {
            text(&mut window, key, &value);
        }
        image(&mut window, "event img", &spec.preview);
        state
            .values
            .insert("prize description".into(), done.prize.text.clone());
        state.root = Some(Arc::new(window));
    } else if let Some(run) = &event.run {
        let Some(spec) = data.events.of_run(run) else {
            return;
        };
        let window = match run.bench {
            Some(remaining) => {
                bench::window(&assets, &catalog, &hq, &event, run, remaining, &mut state)
            }
            None => widget(&assets, "teamhq/event_bracket.gib"),
        };
        let Some(mut window) = window else {
            return;
        };
        image(&mut window, "event graphic", &spec.preview);
        text(&mut window, "round heading textbox", &run.heading());
        if let Some(arena) =
            flow::find_arena(&session.arenas, spec).and_then(|i| session.arenas.get(i))
        {
            image(&mut window, "background img", &arena.preview);
        }
        state.values.insert("event title".into(), spec.name.clone());
        state
            .values
            .insert("event description".into(), description(spec));
        state.root = Some(Arc::new(window));
        let frame = legacy_ui::layout::compose(&assets, &state, 800, 600);
        if let Some(region) = frame.regions.get("bracket group") {
            let layout = bracket::layout(run, region.width(), region.height() - BUTTON_ROW);
            state.attachments.push((
                "bracket group".into(),
                Arc::new(bracket_widget(&layout, &assets, name)),
            ));
        }
    }
    if event.help {
        let (title, page) = if event.run.as_ref().is_some_and(|run| run.bench.is_some()) {
            ("Repairs Help", "help/help_repairs.gib")
        } else {
            ("Event Help", "help/help_eventbracket.gib")
        };
        legacy_ui::widgets::help(&mut state, &assets, title, page);
    }
    if event.forfeiting {
        dialog(
            &mut state,
            &assets,
            "Forfeit Event?",
            "Forfeit this event? You will be eliminated, and your prize depends on the rounds you have won.",
            true,
        );
    }
    if let Some(message) = event.message.as_ref().or(session.error.as_ref()) {
        dialog(&mut state, &assets, "Competition Event", message, false);
    }
}
