//! Runs beside `--event-check` and proves on the real game that each plugin's behaviour is there
//! when the plugin is on and nowhere when it is off.
use super::{
    commentary, cut_fades, enhanced_menus, is_on, league_promotion, round_calls, turning_prize,
};
use crate::{
    Options,
    battle::{Announcer, Darkness, Phase, Session},
    frontend::{Navigation, Page},
    legacy_ui::{self, Output, State},
    settings::EngineSettings,
    team_hq::{Headquarters, event::DisplayedPrize},
};
use bevy::prelude::*;
use std::collections::BTreeSet;

#[derive(Resource, Default)]
struct Seen(BTreeSet<&'static str>);

pub(super) struct CheckPlugin;
impl Plugin for CheckPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Seen>()
            .add_systems(Update, watch.after(legacy_ui::Paint))
            .add_systems(Last, judge);
    }
}

/// Everything the event check passes through. SmartZones need a robot that has one.
const WATCHED: [&str; 5] = [
    commentary::ID,
    cut_fades::ID,
    league_promotion::ID,
    round_calls::ID,
    turning_prize::ID,
];

#[allow(clippy::too_many_arguments)]
fn watch(
    mut seen: ResMut<Seen>,
    nav: Res<Navigation>,
    session: Res<Session>,
    announcer: Res<Announcer>,
    darkness: Res<Darkness>,
    hq: Res<Headquarters>,
    state: Res<State>,
    output: Res<Output>,
    prizes: Query<&Transform, With<DisplayedPrize>>,
) {
    let hit = |name| output.hits.iter().any(|hit| hit.name == name);
    let line = |part| announcer.lines().any(|line| line.contains(part));
    let value = |name, part| state.values.get(name).is_some_and(|v| v.contains(part));
    let fighting = matches!(session.phase, Phase::Playing | Phase::Finished(_));
    for (id, shown) in [
        (commentary::ID, fighting && line("/Misc_")),
        (
            cut_fades::ID,
            matches!(session.phase, Phase::Countdown(_)) && darkness.0 > 0.,
        ),
        (
            league_promotion::ID,
            value("competition level", "PROFESSIONAL")
                || value(league_promotion::MESSAGE, "you move up"),
        ),
        (
            "Quick Import",
            nav.page == Page::TeamHQ && !hq.slot_selected && hit("import button"),
        ),
        ("Repair All", hit(enhanced_menus::REPAIR_BUTTON)),
        (round_calls::ID, nav.page == Page::Event && line("/Event_")),
        (
            turning_prize::ID,
            prizes.iter().any(|prize| prize.rotation != Quat::IDENTITY),
        ),
    ] {
        if shown {
            seen.0.insert(id);
        }
    }
}

fn judge(
    mut exits: MessageReader<AppExit>,
    seen: Res<Seen>,
    settings: Res<EngineSettings>,
    options: Res<Options>,
) {
    if !exits.read().any(AppExit::is_success) {
        return;
    }
    let shortcuts = ["Quick Import", "Repair All"].map(|name| (name, enhanced_menus::ID));
    for (name, id) in WATCHED.map(|id| (id, id)).into_iter().chain(shortcuts) {
        let (on, shown) = (is_on(id, &settings, &options), seen.0.contains(name));
        assert_eq!(
            shown, on,
            "{name}: switched on {on}, seen in the game {shown}"
        );
    }
    info!("PASS: plugins seen in the game: {:?}, no others", seen.0);
}
