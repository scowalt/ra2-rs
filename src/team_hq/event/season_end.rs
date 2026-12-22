//! The end of a season: final standings, the Golden Sawblade for the winner, then the next season.
//! Nothing is written before the last window closes, so a season left halfway is shown again.
use super::{
    flow::{Event, seed},
    settle,
};
use crate::{
    legacy_ui::{State, assets::LegacyAssets, widgets::widget},
    team_hq::{
        Headquarters,
        data::{self, NativeData},
    },
};
use ra2_formats::{
    league::{Finish, draw_schedule},
    season::Season,
};
use std::sync::Arc;

pub const GRID: &str = "results grid";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ceremony {
    Standings,
    GoldenSawblade,
}

pub fn due(hq: &Headquarters, data: &NativeData, team: usize) -> bool {
    hq.teams
        .records
        .get(team)
        .and_then(|record| record.season())
        .is_some_and(|season| settle::season_over(&season, data.events.len()))
}

/// Moves to the next window. Returns true once the season is closed and saved.
pub fn advance(
    hq: &mut Headquarters,
    data: &NativeData,
    event: &mut Event,
) -> Result<bool, String> {
    let mut db = hq.teams.clone();
    let record = &mut db.records[event.team];
    let mut season = record
        .season()
        .ok_or("This team's season record cannot be read")?;
    if event.ceremony == Some(Ceremony::Standings) && Finish::of(season.place()) == Finish::Champion
    {
        event.ceremony = Some(Ceremony::GoldenSawblade);
        return Ok(false);
    }
    season.close(draw_schedule(data.events.len(), seed()));
    record.set_season(&season)?;
    hq.persist(db)?;
    event.ceremony = None;
    Ok(true)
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

/// The original has a message for each of these groups. The words here are this port's own.
fn message(season: &Season) -> String {
    let place = season.place();
    let words = match Finish::of(place) {
        Finish::Champion => {
            let promotion = season.league().next().map_or(String::new(), |league| {
                format!(" Next season you move up to the {} League.", league.name())
            });
            format!("First place! Nobody scored more team points than you this season.{promotion}")
        }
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
    state.values.insert("message".into(), message(&season));
    let Some(blank) = widget(assets, "teamhq/sresults_cell.gib") else {
        return;
    };
    state
        .cells
        .insert(GRID.into(), data::standings(team, &season, data, &blank));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_hq::event::{
        flow::{
            save_or_settle,
            tests::{Sandbox, data},
        },
        run::{EventRun, MatchResult},
        store,
    };
    use ra2_formats::{
        league::{GOLDEN_SAWBLADE, League},
        teams::Teams,
    };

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
    fn ceremony() -> Event {
        let mut event = Event::default();
        event.end_season(0);
        event
    }
    fn shown(hq: &Headquarters, data: &NativeData, event: &Event, assets: &LegacyAssets) -> State {
        let mut state = State::default();
        bind(
            event.ceremony.unwrap(),
            hq,
            data,
            event.team,
            assets,
            &mut state,
        );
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
        let mut event = ceremony();
        let before_close = std::fs::read(sandbox.0.join("Teams/Teams.txt")).unwrap();
        assert!(due(&sandbox.hq(25), &data, 0), "also after a restart");
        assert_eq!(
            std::fs::read(sandbox.0.join("Teams/Teams.txt")).unwrap(),
            before_close
        );
        assert_eq!(advance(&mut hq, &data, &mut event), Ok(true));
        assert_eq!(event.ceremony, None);
        let after = sandbox.season();
        check_new_season(&after, 25);
        assert_eq!((after.seasons_played, after.best_rank), (1, 16));
        assert_eq!(after.league(), League::Amateur);
        assert!(after.prizes.is_empty());
        assert_eq!(after.total_events, 9);
        assert!(!due(&hq, &data, 0));
    }

    #[test]
    fn a_won_season_shows_the_golden_sawblade_and_records_it_once() {
        let sandbox = Sandbox::new("season-won");
        let data = data(25);
        let mut hq = sandbox.hq(25);
        play_season(&mut hq, &data, true);
        assert_eq!(sandbox.season().place(), 1);
        let mut event = ceremony();
        assert_eq!(advance(&mut hq, &data, &mut event), Ok(false));
        assert_eq!(event.ceremony, Some(Ceremony::GoldenSawblade));
        assert_eq!(sandbox.season().prizes.len(), 9, "event trophies only");
        sandbox.block("Teams/Teams.tmp");
        assert!(advance(&mut hq, &data, &mut event).is_err());
        assert_eq!(event.ceremony, Some(Ceremony::GoldenSawblade));
        sandbox.unblock("Teams/Teams.tmp");
        assert_eq!(advance(&mut hq, &data, &mut event), Ok(true));
        let after = sandbox.season();
        check_new_season(&after, 25);
        assert_eq!(after.prizes.len(), 10);
        assert_eq!(after.prizes[9], GOLDEN_SAWBLADE.as_bytes());
        assert_eq!((after.seasons_played, after.best_rank), (1, 1));
        assert_eq!(after.league(), League::SemiProfessional);
    }

    #[test]
    fn each_final_place_gets_its_own_message() {
        let mut season = ra2_formats::teams::Team::empty().season().unwrap();
        let mut messages = std::collections::BTreeSet::new();
        for better in 0..=15 {
            season.opponents = (0..15).map(|i| u32::from(i < better)).collect();
            messages.insert(message(&season));
            if better > 0 {
                let place = format!("finished {}", ordinal(better + 1));
                assert!(message(&season).contains(&place), "{place}");
            }
        }
        assert_eq!(messages.len(), 16);
        season.opponents.fill(0);
        assert!(message(&season).contains("move up to the Semi-Professional League"));
        season.prizes = vec![GOLDEN_SAWBLADE.into(); 2];
        assert!(!message(&season).contains("move up"));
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
        let shown = |hq: &Headquarters, event: &Event| shown(hq, &data, event, &assets);

        play_season(&mut hq, &data, false);
        let mut event = ceremony();
        let state = shown(&hq, &event);
        let lost = sandbox.season().place();
        assert!(lost > 1);
        assert!(state.values["message"].contains(&ordinal(lost)));
        let rows = &state.cells[GRID];
        assert_eq!(rows.len(), 16);
        assert_eq!(rows.iter().filter(|r| r.selected).count(), 1);
        assert!(rows[lost as usize - 1].selected);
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
        assert_eq!(advance(&mut hq, &data, &mut event), Ok(true));
        check_new_season(&sandbox.season(), 25);

        play_season(&mut hq, &data, true);
        let mut event = ceremony();
        let state = shown(&hq, &event);
        assert!(state.values["message"].contains("First place"));
        assert!(state.cells[GRID][0].selected);
        assert_eq!(advance(&mut hq, &data, &mut event), Ok(false));
        let state = shown(&hq, &event);
        assert_eq!(state.root.as_ref().unwrap().name(), "golden saw window");
        let frame = crate::legacy_ui::layout::compose(&assets, &state, 800, 600);
        assert!(frame.hits.iter().any(|h| h.name == "continue button"));
        assert_eq!(advance(&mut hq, &data, &mut event), Ok(true));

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
