//! A Repair All button on the repair bench of an event. The original has Repair Item and Finished.
use super::while_on;
use crate::{
    frontend::{Navigation, Page},
    legacy_ui::{self, Events, State, UiEvent, assets::LegacyAssets, controls::Controls},
    team_hq::{
        Headquarters,
        data::NativeData,
        event::{self, Event, EventRun, save_or_settle},
    },
};
use bevy::prelude::*;
use std::sync::Arc;

pub(super) const ID: &str = "repair-all";
pub(super) const BUTTON: &str = "repair all button";
/// The bench's own group for its buttons. The core attaches nothing to it.
const GROUP: &str = "button grp";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        Update,
        while_on(
            ID,
            (
                press.after(legacy_ui::Input).before(event::ui::input),
                draw.after(event::ui::bind).before(legacy_ui::Paint),
            ),
        ),
    );
}

fn press(
    events: Res<Events>,
    nav: Res<Navigation>,
    data: Option<Res<NativeData>>,
    mut hq: ResMut<Headquarters>,
    mut event: ResMut<Event>,
) {
    let pressed = events
        .0
        .iter()
        .any(|e| matches!(e, UiEvent::Activate { name, .. } if name == BUTTON));
    let Some(data) = data.filter(|_| pressed && nav.page == Page::Event) else {
        return;
    };
    let Some(run) = event.run.as_mut() else {
        return;
    };
    repair_all(run);
    event.selected = None;
    if let Err(error) = save_or_settle(&mut hq, &data, &mut event) {
        event.message = Some(error);
    }
    event.touch();
}

/// Works down the list and passes over what no longer fits the clock.
fn repair_all(run: &mut EventRun) {
    for repair in run.wear.repairs() {
        let _ = run.repair(repair.component);
    }
}

/// The bench rebuilds its window whenever it changes, which takes this button away again.
fn draw(
    event: Res<Event>,
    nav: Res<Navigation>,
    assets: Res<LegacyAssets>,
    mut state: ResMut<State>,
) {
    let page = if nav.page == Page::Settings {
        nav.back
    } else {
        nav.page
    };
    let Some(run) = event.run.as_ref().filter(|_| page == Page::Event) else {
        return;
    };
    let Some(remaining) = run.bench else {
        return;
    };
    if state.attachments.iter().any(|(group, _)| group == GROUP) {
        return;
    }
    let none_fits = run.wear.repairs().iter().all(|r| r.seconds > remaining);
    let ink = if none_fits { "1 1 1 0.35" } else { "1 1 1 1" };
    // One button and one gap to the left of the original's Repair Item.
    let rect = [-74., 1., 64., 30.];
    let Ok(button) = Controls(&assets).styled_button(BUTTON, "Repair All", "fg_dcn14", ink, rect)
    else {
        return;
    };
    if none_fits {
        state.disabled.insert(BUTTON.into());
    }
    state.attachments.push((GROUP.into(), Arc::new(button)));
    state.revision += 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        battle::Session,
        editor::catalog::Catalog,
        plugins::tests::install,
        settings::EngineSettings,
        team_hq::event::flow_tests::{Sandbox, data, enter_event, play_round},
    };
    use arena_core::repair::{PartWear, Wear};

    fn wear<const N: usize>(left: [(usize, f32); N]) -> Wear {
        Wear {
            parts: left
                .map(|(component, left)| (component, PartWear { left, internal: 0. }))
                .into(),
            ..default()
        }
    }

    #[test]
    fn everything_is_repaired_when_the_clock_allows_it() {
        let ai: Vec<_> = (0..15).map(|team| (team, 0)).collect();
        let mut run = EventRun::start(0, 0, 2, 4, &ai, 5).unwrap();
        run.wear = wear([(0, 0.75), (1, 0.), (4, 0.75)]);
        repair_all(&mut run);
        assert_eq!(run.wear.parts.len(), 3, "the bench is closed");
        run.bench = Some(1800);
        repair_all(&mut run);
        assert_eq!((run.bench, &run.wear), (Some(0), &Wear::default()));
    }

    /// The bench with 30 minutes and more damage than they repair, after a click on the button.
    fn clicked(enabled: bool) -> (Sandbox, App) {
        let sandbox = Sandbox::new(&format!("repair-all-{enabled}"));
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        play_round(&mut hq, &data(9), &mut event).unwrap();
        event.selected = Some(4);
        let run = event.run.as_mut().unwrap();
        assert_eq!(run.bench, Some(1800));
        run.wear = wear([(0, 0.8), (1, 0.), (2, 0.), (4, 0.9)]);
        let mut app = App::new();
        app.insert_resource(hq)
            .insert_resource(event)
            .insert_resource(data(9))
            .insert_resource(Navigation {
                page: Page::Event,
                back: Page::Main,
            })
            .insert_resource(Events(vec![UiEvent::Activate {
                name: BUTTON.into(),
                owner: String::new(),
                point: Vec2::ZERO,
                double: false,
            }]))
            .init_resource::<LegacyAssets>()
            .init_resource::<State>();
        install(&mut app, ID, enabled);
        app.update();
        (sandbox, app)
    }

    #[test]
    fn one_click_goes_down_the_list_passes_over_what_does_not_fit_and_saves() {
        let (sandbox, app) = clicked(true);
        let event = app.world().resource::<Event>();
        let run = event.run.as_ref().unwrap();
        assert_eq!(run.bench, Some(240));
        assert_eq!(run.wear, wear([(2, 0.)]));
        assert_eq!((event.selected, &event.message), (None, &None));
        assert_eq!(sandbox.saved_run(), *run);

        let (_sandbox, app) = clicked(false);
        let run = app.world().resource::<Event>().run.as_ref().unwrap();
        assert_eq!((run.bench, run.wear.parts.len()), (Some(1800), 4));
    }

    #[test]
    #[ignore = "requires the original robots, components and UI"]
    fn the_original_bench_shows_the_button_only_while_the_plugin_is_on() {
        let game = crate::test_assets::game_dir();
        let sandbox = Sandbox::new("repair-all-window");
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        std::fs::copy(
            game.join("Teams/Team0/Bot0.bot"),
            sandbox.0.join("Teams/Team0/Bot0.bot"),
        )
        .unwrap();
        let run = event.run.as_mut().unwrap();
        run.bench = Some(1800);
        run.wear = wear([(0, 0.75)]);
        let mut assets = LegacyAssets::load(&game).unwrap();
        let catalog = Catalog::load(&game, &mut assets).unwrap();
        let mut app = App::new();
        app.insert_resource(hq)
            .insert_resource(event)
            .insert_resource(data(9))
            .insert_resource(assets)
            .insert_resource(catalog)
            .insert_resource(Navigation {
                page: Page::Event,
                back: Page::Main,
            })
            .init_resource::<Session>()
            .init_resource::<Events>()
            .init_resource::<State>()
            .add_systems(Update, event::ui::bind);
        install(&mut app, ID, false);
        let buttons = |app: &mut App| {
            app.update();
            let world = app.world();
            let state = world.resource::<State>();
            let frame = legacy_ui::layout::compose(world.resource(), state, 800, 600);
            ["repair button", "finished button", BUTTON]
                .map(|name| frame.hits.iter().any(|hit| hit.name == name))
        };
        let switch = |app: &mut App, on: bool| {
            let mut settings = app.world_mut().resource_mut::<EngineSettings>();
            settings.plugins = on.then(|| ID.into()).into_iter().collect();
            app.world_mut().resource_mut::<Event>().selected = Some(0);
            app.world_mut().resource_mut::<Event>().touch();
        };
        switch(&mut app, false);
        assert_eq!(buttons(&mut app), [true, true, false]);
        switch(&mut app, true);
        assert_eq!(buttons(&mut app), [true, true, true]);
        assert_eq!(buttons(&mut app), [true, true, true]);
        // Greyed out once nothing fits the clock.
        let mut event = app.world_mut().resource_mut::<Event>();
        event.run.as_mut().unwrap().bench = Some(10);
        event.touch();
        assert_eq!(buttons(&mut app), [true, true, false]);
        assert!(app.world().resource::<State>().disabled.contains(BUTTON));
        // Options applies its switches in the middle of a frame, before the bench is redrawn.
        app.add_systems(
            Update,
            (|mut settings: ResMut<EngineSettings>| settings.plugins.clear())
                .after(event::ui::input)
                .before(event::ui::bind),
        );
        app.update();
        assert!(
            app.world()
                .resource::<State>()
                .attachments
                .iter()
                .all(|(group, _)| group != GROUP)
        );
    }
}
