//! The end of a season: the Golden Sawblade for first place or the final standings for any other,
//! then the next season. Nothing is written before the window closes. A season that is over when
//! Team HQ opens gets no window and no trophy, as in the original (0x4fffa0): its last event was
//! forfeited, or the game was closed on the way.
use super::{flow::seed, season_messages::SeasonMessages, settle};
use crate::{
    legacy_ui::{State, assets::LegacyAssets, widgets::widget},
    team_hq::{
        Headquarters,
        data::{self, NativeData},
    },
};
use ra2_formats::{
    league::{Finish, GOLDEN_SAWBLADE, draw_schedule},
    season::Season,
};
use std::sync::Arc;

pub const GRID: &str = "results grid";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ceremony {
    Standings,
    GoldenSawblade,
}
impl Ceremony {
    /// The one window that a finished season opens (original 0x46e2f5 to 0x46e42a).
    pub fn of(season: &Season) -> Self {
        match season.place() {
            1 => Self::GoldenSawblade,
            _ => Self::Standings,
        }
    }
}

pub fn due(hq: &Headquarters, data: &NativeData, team: usize) -> bool {
    hq.teams
        .records
        .get(team)
        .and_then(|record| record.season())
        .is_some_and(|season| settle::season_over(&season, data.events.len()))
}

/// Starts the next season.
pub fn close(
    hq: &mut Headquarters,
    data: &NativeData,
    team: usize,
    ceremony: Option<Ceremony>,
) -> Result<(), String> {
    let mut db = hq.teams.clone();
    let record = &mut db.records[team];
    let mut season = record
        .season()
        .ok_or("This team's season record cannot be read")?;
    if ceremony == Some(Ceremony::GoldenSawblade) {
        season.prizes.push(GOLDEN_SAWBLADE.into());
    }
    season.close(draw_schedule(data.events.len(), seed()));
    record.set_season(&season)?;
    hq.persist(db)
}

fn ordinal(n: u32) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// The words are this port's own where the original's are not installed.
fn message(season: &Season, originals: Option<&SeasonMessages>) -> String {
    let place = season.place();
    let finish = Finish::of(place);
    if let Some(originals) = originals {
        return originals.of(finish).into();
    }
    let words = match finish {
        Finish::Contender => format!(
            "You finished {}, right behind the leaders. The Golden Sawblade went to another team, but it was close. Go and get it next season!",
            ordinal(place)
        ),
        Finish::Midfield => format!(
            "You finished {}. A solid season with some good fights in it, but the Golden Sawblade takes more event wins.",
            ordinal(place)
        ),
        Finish::Backmarker => format!(
            "You finished {}. Your robots spent more time in pieces than in the finals. Back to the workshop before next season!",
            ordinal(place)
        ),
        Finish::Bottom => format!(
            "You finished {}, at the bottom of the table. The other teams send their thanks for the easy points. It can only get better next season.",
            ordinal(place)
        ),
    };
    format!("<text font fg_mcn16>{words}</text>")
}

pub fn bind(
    ceremony: Ceremony,
    hq: &Headquarters,
    data: &NativeData,
    team: usize,
    assets: &LegacyAssets,
    state: &mut State,
) {
    let file = match ceremony {
        Ceremony::Standings => "teamhq/season_results.gib",
        Ceremony::GoldenSawblade => "teamhq/golden_sawblade.gib",
    };
    state.root = widget(assets, file).map(Arc::new);
    if ceremony == Ceremony::GoldenSawblade {
        return;
    }
    let team = &hq.teams.records[team];
    let Some(season) = team.season() else {
        return;
    };
    let message = message(&season, data.season_messages.as_ref());
    state.values.insert("message".into(), message);
    let Some(blank) = widget(assets, "teamhq/sresults_cell.gib") else {
        return;
    };
    let mut rows = data::standings(team, &season, data, &blank);
    // The original doesn't mark the player's row.
    for row in &mut rows {
        row.selected = false;
    }
    state.cells.insert(GRID.into(), rows);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_hq::event::{
        flow::{
            Event, save_or_settle,
            tests::{Sandbox, data},
        },
        run::{EventRun, MatchResult},
        season_messages, store,
    };
    use ra2_formats::teams::Teams;

    /// Plays every open event of the season on disk: the player wins or forfeits all of them.
    fn play_season(hq: &mut Headquarters, data: &NativeData, win: bool) {
        for played in 0..9 {
            assert!(!due(hq, data, 0));
            let season = hq.teams.records[0].season().unwrap();
            assert_eq!(season.completed.len(), played);
            let id = settle::calendar(&season, data.events.len())
                .into_iter()
                .find(|(_, state)| *state == settle::Availability::Open)
                .unwrap()
                .0;
            let spec = data.events.offered(id, 2).unwrap();
            let ai: Vec<_> = data.opponent_ids.iter().map(|&team| (team, 0)).collect();
            let mut run =
                EventRun::start(id, 0, spec.bots, spec.rounds, &ai, 7 + id as u64).unwrap();
            let mut db = hq.teams.clone();
            db.records[0].set_robot_in_event(Some(0)).unwrap();
            store::save(&hq.root, 0, &run).unwrap();
            hq.persist(db).unwrap();
            if win {
                for _ in 0..spec.rounds {
                    run.finish_match(MatchResult::Won {
                        points: 40,
                        kills: 1,
                        seconds: 80.,
                    });
                }
            } else {
                run.forfeit();
            }
            let mut event = Event::default();
            event.show(0, run);
            save_or_settle(hq, data, &mut event).unwrap();
        }
        assert!(due(hq, data, 0));
    }
    /// Continue in the results window of the last event, then in the window that follows.
    fn finish(hq: &mut Headquarters, data: &NativeData) -> Ceremony {
        let ceremony = Ceremony::of(&hq.teams.records[0].season().unwrap());
        close(hq, data, 0, Some(ceremony)).unwrap();
        ceremony
    }
    fn shown(
        hq: &Headquarters,
        data: &NativeData,
        ceremony: Ceremony,
        assets: &LegacyAssets,
    ) -> State {
        let mut state = State::default();
        bind(ceremony, hq, data, 0, assets, &mut state);
        state
    }
    fn check_new_season(season: &Season, catalogue: usize) {
        assert_eq!((season.points, season.opponents.clone()), (0, vec![0; 15]));
        assert!(season.completed.is_empty());
        let schedule: std::collections::BTreeSet<_> =
            season.schedule.clone().unwrap().into_iter().collect();
        assert_eq!(schedule.len(), 9);
        assert!(schedule.iter().all(|&id| id < catalogue));
    }

    #[test]
    fn a_season_that_is_not_won_shows_its_standings_and_starts_the_next_one() {
        let sandbox = Sandbox::new("season-lost");
        let data = data(25);
        let mut hq = sandbox.hq(25);
        play_season(&mut hq, &data, false);
        let before = sandbox.season();
        assert_eq!((before.points, before.place()), (0, 16));
        assert_eq!(finish(&mut hq, &data), Ceremony::Standings);
        let after = sandbox.season();
        check_new_season(&after, 25);
        assert_eq!((after.seasons_played, after.best_rank), (1, 16));
        assert!(after.prizes.is_empty());
        assert_eq!(after.total_events, 9);
        assert!(!due(&hq, &data, 0));
    }

    #[test]
    fn the_standings_do_not_mark_the_players_row() {
        let sandbox = Sandbox::new("season-row");
        let hq = sandbox.hq(9);
        let mut assets = LegacyAssets::default();
        let row = crate::legacy_ui::controls::node("Group", "row", [0.; 4], vec![]);
        let file = "teamhq/sresults_cell.gib";
        assets.widgets.insert(file.into(), Arc::new(row));
        let state = shown(&hq, &data(9), Ceremony::Standings, &assets);
        let rows = &state.cells[GRID];
        assert_eq!(rows.len(), 16);
        assert!(rows.iter().all(|row| !row.selected));
    }

    #[test]
    fn the_original_words_replace_ours_when_they_are_installed() {
        let sandbox = Sandbox::new("season-words");
        let mut hq = sandbox.hq(9);
        let mut season = hq.teams.records[0].season().unwrap();
        season.opponents.fill(100);
        hq.teams.records[0].set_season(&season).unwrap();
        let mut data = data(9);
        let words = |data: &NativeData| {
            let state = shown(&hq, data, Ceremony::Standings, &LegacyAssets::default());
            state.values["message"].clone()
        };
        assert!(words(&data).contains("You finished 16th"));
        data.season_messages = SeasonMessages::find(&season_messages::tests::executable());
        assert_eq!(words(&data), "<text font fg_mcn16>bottom</text>");
    }

    #[test]
    fn a_won_season_shows_only_the_golden_sawblade_and_records_it_once() {
        let sandbox = Sandbox::new("season-won");
        let data = data(25);
        let mut hq = sandbox.hq(25);
        play_season(&mut hq, &data, true);
        assert_eq!(sandbox.season().place(), 1);
        let sawblade = Some(Ceremony::GoldenSawblade);
        sandbox.block("Teams/Teams.tmp");
        assert!(close(&mut hq, &data, 0, sawblade).is_err());
        assert!(due(&hq, &data, 0));
        assert_eq!(sandbox.season().prizes.len(), 9, "event trophies only");
        sandbox.unblock("Teams/Teams.tmp");
        assert_eq!(finish(&mut hq, &data), Ceremony::GoldenSawblade);
        let after = sandbox.season();
        check_new_season(&after, 25);
        assert_eq!(after.prizes.len(), 10);
        assert_eq!(after.prizes[9], GOLDEN_SAWBLADE.as_bytes());
        assert_eq!((after.seasons_played, after.best_rank), (1, 1));
    }

    #[test]
    fn each_final_place_gets_its_own_message() {
        let mut season = ra2_formats::teams::Team::empty().season().unwrap();
        let mut messages = std::collections::BTreeSet::new();
        for better in 1..=15 {
            season.opponents = (0..15).map(|i| u32::from(i < better)).collect();
            messages.insert(message(&season, None));
            let place = format!("finished {}", ordinal(better + 1));
            assert!(message(&season, None).contains(&place), "{place}");
        }
        assert_eq!(messages.len(), 15);
        assert_eq!(
            [1, 2, 3, 4, 11, 12, 13, 16].map(ordinal),
            ["1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "16th"]
        );
    }

    /// Plays two whole seasons of the original catalogue on a copy of the original Teams.txt: the
    /// first without a single win, the second with nothing but wins.
    #[test]
    #[ignore = "requires original native season assets"]
    fn original_assets_carry_two_seasons_through_their_results_windows() {
        let original = crate::test_assets::game_dir();
        let bytes = std::fs::read(original.join("Teams/Teams.txt")).unwrap();
        let sandbox = Sandbox::new("season-original");
        std::fs::write(sandbox.0.join("Teams/Teams.txt"), &bytes).unwrap();
        let data = NativeData::load(&original);
        assert_eq!((data.events.len(), data.opponents.len()), (25, 15));
        let assets = LegacyAssets::load(&original).unwrap();
        let mut hq = sandbox.hq(25);

        play_season(&mut hq, &data, false);
        let state = shown(&hq, &data, Ceremony::Standings, &assets);
        let lost = sandbox.season().place();
        assert!(lost > 1);
        let season = hq.teams.records[0].season().unwrap();
        let words = message(&season, data.season_messages.as_ref());
        assert_eq!(state.values["message"], words);
        let rows = &state.cells[GRID];
        assert_eq!(rows.len(), 16);
        assert!(rows.iter().all(|row| !row.selected));
        let mut names: Vec<_> = data.opponents.iter().map(|t| t.name()).collect();
        names.push(hq.teams.records[0].name());
        let mut last = u32::MAX;
        for (place, row) in rows.iter().enumerate() {
            let template = row.template.as_ref().unwrap();
            let read = |name: &str| {
                let mut found = String::new();
                template.find(name).unwrap().visit(&mut |w| {
                    if w.kind == "Text" {
                        found = w.value("_Text").into();
                    }
                });
                found
            };
            assert_eq!(read("rank"), (place + 1).to_string());
            let points: u32 = read("points").parse().unwrap();
            assert!(points <= last);
            last = points;
            let name = read("league team name");
            let at = names.iter().position(|n| *n == name).unwrap();
            names.remove(at);
        }
        assert!(names.is_empty(), "every team is listed once");
        let frame = crate::legacy_ui::layout::compose(&assets, &state, 800, 600);
        assert!(frame.hits.iter().any(|h| h.name == "continue button"));
        assert!(frame.regions.contains_key("message"));
        assert!(frame.scroll_limits[GRID] > 0);
        assert_eq!(finish(&mut hq, &data), Ceremony::Standings);
        check_new_season(&sandbox.season(), 25);

        play_season(&mut hq, &data, true);
        let state = shown(&hq, &data, Ceremony::GoldenSawblade, &assets);
        assert_eq!(state.root.as_ref().unwrap().name(), "golden saw window");
        let frame = crate::legacy_ui::layout::compose(&assets, &state, 800, 600);
        assert!(frame.hits.iter().any(|h| h.name == "continue button"));
        assert_eq!(finish(&mut hq, &data), Ceremony::GoldenSawblade);

        let season = sandbox.season();
        check_new_season(&season, 25);
        assert_eq!((season.seasons_played, season.best_rank), (2, 1));
        assert_eq!((season.total_events, season.events_won), (18, 9));
        assert_eq!(season.prizes.last().unwrap(), GOLDEN_SAWBLADE.as_bytes());
        assert!(assets.image(&data::ui_path(GOLDEN_SAWBLADE)).is_some());

        let saved = std::fs::read(sandbox.0.join("Teams/Teams.txt")).unwrap();
        let (before, after) = (
            Teams::decode(&bytes).unwrap(),
            Teams::decode(&saved).unwrap(),
        );
        assert_eq!(after.encode(), saved);
        assert_eq!(before.active, after.active);
        for team in 1..16 {
            assert_eq!(before.records[team].lines, after.records[team].lines);
        }
        assert_eq!(before.records[0].lines[..5], after.records[0].lines[..5]);
    }
}
