//! Event bracket and results screens, bound onto the original event_bracket and event_winner windows.
use super::{
    bench, bracket,
    flow::{self, Event},
    run::Entrant,
    season_end::{self, Ceremony},
    spec::EventSpec,
};
use crate::{
    battle::Session,
    frontend::{Navigation, Page},
    legacy_ui::{
        self, State, UiEvent,
        assets::LegacyAssets,
        controls::{node, set},
        widgets::{image, text, visible, widget},
    },
    shutdown::ExitRequest,
    team_hq::{Headquarters, data::NativeData},
};
use bevy::{prelude::*, window::WindowCloseRequested};
use ra2_formats::gib::Widget;
use std::sync::Arc;

pub fn capture(mut event: ResMut<Event>, session: Res<Session>, nav: Res<Navigation>) {
    if nav.page == Page::Results && !session.network && session.after_match == Page::Event {
        flow::capture(&mut event, &session);
    }
}

/// In the frame that asks the program to close, before it is gone.
pub fn quit(
    mut requests: MessageReader<ExitRequest>,
    mut closed: MessageReader<WindowCloseRequested>,
    mut hq: ResMut<Headquarters>,
    mut event: ResMut<Event>,
    mut session: ResMut<Session>,
    data: Option<Res<NativeData>>,
) {
    let asked = requests.read().count() + closed.read().count() > 0;
    if let Some(data) = data.filter(|_| asked)
        && let Err(error) = flow::quit(&mut hq, &data, &mut event, &mut session)
    {
        error!("The event could not be saved: {error}");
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
    options: Res<crate::Options>,
    catalog: Res<crate::editor::catalog::Catalog>,
    mut assets: ResMut<LegacyAssets>,
    data: Option<Res<NativeData>>,
    mut draft: ResMut<crate::frontend::Draft>,
    settings: Res<crate::settings::EngineSettings>,
    mut previous: Local<Option<Page>>,
) {
    flow::restore(&mut event, &mut session, &nav);
    if nav.page == Page::TeamHQ
        && *previous != Some(Page::TeamHQ)
        && let (Some(data), Ok(team)) = (&data, hq.team())
        && season_end::due(&hq, data, team)
        && let Err(error) = season_end::close(&mut hq, data, team, None)
    {
        warn!("The season could not be closed: {error}");
    }
    let arrived = nav.page == Page::Event && *previous != Some(Page::Event);
    *previous = Some(nav.page);
    if nav.page != Page::Event {
        return;
    }
    let Some(data) = data else {
        return;
    };
    if arrived && let Err(error) = flow::arrive(&mut hq, &data, &mut event) {
        event.message = Some(error);
        event.touch();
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
                flow::leave(&mut hq, &data, &mut event).map(|()| nav.page = Page::Main)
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
                season_end::close(&mut hq, &data, event.team, event.ceremony)
                    .map(|()| return_to_hq(&mut hq, &mut event, &mut nav))
            }
            "continue button" if season_end::due(&hq, &data, event.team) => {
                let team = event.team;
                if let Some(season) = hq.teams.records[team].season() {
                    state.scroll.remove(season_end::GRID);
                    event.end_season(team, Ceremony::of(&season));
                }
                Ok(())
            }
            "continue button" => {
                return_to_hq(&mut hq, &mut event, &mut nav);
                Ok(())
            }
            "repair button" => {
                flow::repair(&mut event);
                Ok(())
            }
            "finished button" => flow::finish_repairs(&mut hq, &data, &mut event),
            "later button" => {
                let left = flow::leave(&mut hq, &data, &mut event);
                if left.is_ok() && event.finished.is_none() {
                    return_to_hq(&mut hq, &mut event, &mut nav);
                }
                left
            }
            "forfeit button" => {
                if let Some(run) = event.run.as_mut() {
                    run.forfeit();
                }
                flow::save_or_settle(&mut hq, &data, &mut event)
                    .map(|()| return_to_hq(&mut hq, &mut event, &mut nav))
            }
            _ => {
                if let Some(row) = name.strip_prefix("repair:").and_then(|n| n.parse().ok()) {
                    event.row = row;
                }
                Ok(())
            }
        };
        if let Err(error) = result {
            event.message = Some(error);
        }
    }
}

fn return_to_hq(hq: &mut Headquarters, event: &mut Event, nav: &mut Navigation) {
    event.finished = None;
    event.ceremony = None;
    hq.tab = 2;
    hq.slot_selected = false;
    hq.revision += 1;
    nav.page = Page::TeamHQ;
}

fn bracket_widget(layout: &bracket::Layout, logo: impl Fn(Entrant) -> String) -> Widget {
    let at = |rect: Rect| {
        let size = rect.size();
        [rect.min.x, rect.min.y, size.x, size.y]
    };
    let mut children = vec![];
    for line in &layout.lines {
        let mut line = node("Rectangle", "bracket line", at(*line), vec![]);
        set(&mut line, "Filled", "true");
        set(&mut line, "FillColor", "0 0 0 1");
        children.push(line);
    }
    let mut frame = node("Rectangle", "bracket frame", at(layout.frame), vec![]);
    set(&mut frame, "BorderWidth", "2");
    set(&mut frame, "BorderColor", "0 0 1 1");
    children.push(frame);
    for slot in &layout.slots {
        let mut picture = node("Image", "bracket slot", at(slot.rect), vec![]);
        let file = slot.entrant.map_or("teamhq/questionmark.bmp".into(), &logo);
        set(&mut picture, "_Filename", file);
        children.push(picture);
    }
    let mut group = node("Group", "bracket content", [0.; 4], children);
    set(&mut group, "Size", "1 1 1 1");
    group
}

fn dialog(state: &mut State, assets: &LegacyAssets, caption: &str, message: &str) {
    let Some(mut window) = widget(assets, "common/messagebox.gib") else {
        return;
    };
    state.values.insert("caption bar".into(), caption.into());
    state.values.insert("text box".into(), message.into());
    for (name, show) in [
        ("yes button", false),
        ("no button", false),
        ("ok button", true),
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
    settings: Res<crate::settings::EngineSettings>,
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
    // An option can change what a page offers.
    if *last == Some(stamp) && !settings.is_changed() {
        return;
    }
    if last.is_none() {
        state.scroll.remove(bench::LIST);
    }
    *last = Some(stamp);
    state.rebuild();
    let Some(data) = data else {
        return;
    };
    let logo = |entrant| {
        let team = match entrant {
            Entrant::Player => hq.teams.records.get(event.team),
            Entrant::Ai { team, .. } => data.opponent(team),
        };
        team.map(|team| team.logo()).unwrap_or_default()
    };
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
            let layout = bracket::layout(run, region.width(), region.height());
            state.attachments.push((
                "bracket group".into(),
                Arc::new(bracket_widget(&layout, logo)),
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
    if let Some(message) = event.message.as_ref().or(session.error.as_ref()) {
        dialog(&mut state, &assets, "Competition Event", message);
    }
}

#[cfg(test)]
mod tests {
    use super::super::flow::tests::{Sandbox, data, enter_event};
    use super::*;
    use crate::battle::Phase;

    /// The event page with a team that has this many events behind it, in first place.
    fn page(sandbox: &Sandbox, completed: usize) -> App {
        let mut hq = sandbox.hq(9);
        let mut season = hq.teams.records[0].season().unwrap();
        season.points = 9000;
        season.schedule = Some((0..9).collect());
        season.completed = (0..completed).collect();
        hq.teams.records[0].set_season(&season).unwrap();
        let event = enter_event(&mut hq, completed);
        let mut app = App::new();
        app.insert_resource(hq)
            .insert_resource(event)
            .insert_resource(data(9))
            .insert_resource(Navigation {
                page: Page::Event,
                back: Page::Main,
            })
            .insert_resource(crate::frontend::Draft(default()))
            .init_resource::<Session>()
            .init_resource::<legacy_ui::Events>()
            .init_resource::<State>()
            .init_resource::<crate::ui_sound::Sounds>()
            .init_resource::<crate::Options>()
            .init_resource::<crate::editor::catalog::Catalog>()
            .init_resource::<LegacyAssets>()
            .init_resource::<crate::settings::EngineSettings>()
            .add_systems(Update, input);
        app.update();
        app
    }
    fn press(app: &mut App, button: &str) -> Page {
        let mut events = app.world_mut().resource_mut::<legacy_ui::Events>();
        events.0.push(UiEvent::Activate {
            name: button.into(),
            owner: String::new(),
            point: Vec2::ZERO,
            double: false,
        });
        app.update();
        app.world().resource::<Navigation>().page
    }

    #[test]
    fn reopening_the_bench_shows_the_selected_repair() {
        use arena_core::repair::PartWear;

        let sandbox = Sandbox::new("reopen-repairs");
        let mut app = page(&sandbox, 0);
        app.add_systems(Update, bind.after(input));
        let mut list = node("ListBox", "repairs list", [0., 0., 292., 18.], vec![]);
        set(&mut list, "Columns", 2);
        set(&mut list, "RowHeight", 18);
        app.world_mut()
            .resource_mut::<LegacyAssets>()
            .widgets
            .insert("teamhq/repairs.gib".into(), Arc::new(list));
        let mut event = app.world_mut().resource_mut::<Event>();
        let run = event.run.as_mut().unwrap();
        run.bench = Some(1800);
        let damage = PartWear {
            left: 0.95,
            internal: 0.,
        };
        run.wear.parts.extend([(0, damage), (1, damage)]);
        app.update();

        let visible_repair = |app: &App| {
            let state = app.world().resource::<State>();
            let assets = app.world().resource::<LegacyAssets>();
            legacy_ui::layout::compose(assets, state, 292, 18)
                .hits
                .into_iter()
                .find(|hit| hit.kind == "Cell")
                .unwrap()
                .name
        };
        app.world_mut()
            .resource_mut::<State>()
            .scroll
            .insert("repairs list".into(), 1);
        press(&mut app, "repair:1");
        assert_eq!(visible_repair(&app), "repair:1");
        assert_eq!(press(&mut app, "Options button"), Page::Settings);
        app.world_mut().resource_mut::<Navigation>().page = Page::Event;
        app.update();
        assert_eq!(visible_repair(&app), "repair:1");
        assert_eq!(press(&mut app, "MainMenu button"), Page::Main);

        let mut event = app.world_mut().resource_mut::<Event>();
        let run = event.run.take().unwrap();
        event.show(0, run);
        app.world_mut().resource_mut::<Navigation>().page = Page::Event;
        app.update();
        assert_eq!(
            app.world().resource::<Event>().picked().unwrap().component,
            0
        );
        assert_eq!(visible_repair(&app), "repair:0");
    }

    #[test]
    fn a_forfeit_goes_straight_back_to_team_hq_without_a_question_or_a_prize() {
        let sandbox = Sandbox::new("forfeit");
        let mut app = page(&sandbox, 3);
        assert_eq!(press(&mut app, "forfeit button"), Page::TeamHQ);
        let world = app.world();
        assert_eq!(world.resource::<Headquarters>().tab, 2);
        assert!(world.resource::<Event>().finished.is_none());
        let season = sandbox.season();
        assert_eq!(season.completed, [0, 1, 2, 3]);
        assert_eq!((season.total_events, season.losses), (1, 0));
    }

    #[test]
    fn a_ninth_event_forfeited_in_first_place_starts_the_next_season_without_a_sawblade() {
        let sandbox = Sandbox::new("forfeit-ninth");
        let mut app = page(&sandbox, 8);
        assert_eq!(press(&mut app, "forfeit button"), Page::TeamHQ);
        app.update();
        assert_eq!(app.world().resource::<Navigation>().page, Page::TeamHQ);
        let season = sandbox.season();
        assert_eq!((season.seasons_played, season.best_rank), (1, 1));
        assert!(season.completed.is_empty() && season.prizes.is_empty());
    }

    #[test]
    fn a_ninth_event_played_in_first_place_shows_only_the_golden_sawblade() {
        for (points, window) in [(9000, Ceremony::GoldenSawblade), (0, Ceremony::Standings)] {
            let sandbox = Sandbox::new(&format!("ninth-{points}"));
            let mut app = page(&sandbox, 8);
            let mut event = app.world_mut().resource_mut::<Event>();
            event.run.as_mut().unwrap().forfeit();
            assert_eq!(press(&mut app, "play button"), Page::Event);
            let mut hq = app.world_mut().resource_mut::<Headquarters>();
            let mut season = hq.teams.records[0].season().unwrap();
            season.points = points;
            hq.teams.records[0].set_season(&season).unwrap();

            assert_eq!(press(&mut app, "continue button"), Page::Event);
            assert_eq!(app.world().resource::<Event>().ceremony, Some(window));
            assert_eq!(press(&mut app, "continue button"), Page::TeamHQ);
            let season = sandbox.season();
            assert_eq!(season.seasons_played, 1);
            let sawblades = usize::from(window == Ceremony::GoldenSawblade);
            assert_eq!(season.prizes.len(), sawblades);
        }
    }

    /// A program that is asked to close during the first match of an event.
    fn closed(name: &str, ask: impl FnOnce(&mut World)) -> u32 {
        let sandbox = Sandbox::new(name);
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        event.run.as_mut().unwrap().begin_match().unwrap();
        let robot = |id| crate::gameplay::RobotInstance::new(id, Entity::PLACEHOLDER, default());
        let mut app = App::new();
        app.insert_resource(hq)
            .insert_resource(event)
            .insert_resource(data(9))
            .insert_resource(Session {
                phase: Phase::Playing,
                robots: [1, 2].map(robot).into(),
                after_match: Page::Event,
                ..default()
            })
            .add_message::<ExitRequest>()
            .add_message::<WindowCloseRequested>()
            .add_systems(PostUpdate, quit);
        ask(app.world_mut());
        app.update();
        sandbox.season().losses
    }

    #[test]
    fn the_quit_button_and_the_window_button_lose_the_match_in_the_same_frame() {
        assert_eq!(closed("open", |_| {}), 0);
        let asked = closed("quit-button", |world| {
            world.write_message(ExitRequest);
        });
        assert_eq!(asked, 1);
        let asked = closed("window-button", |world| {
            let window = Entity::PLACEHOLDER;
            world.write_message(WindowCloseRequested { window });
        });
        assert_eq!(asked, 1);
    }
}
