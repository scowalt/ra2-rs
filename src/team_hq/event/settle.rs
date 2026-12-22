//! What a finished event changes in a team's season record, and which events the calendar offers.
use super::{
    run::{EventRun, Stage},
    spec::EventSpec,
};
use ra2_formats::{league::SEASON_EVENTS, season::Season};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Open,
    Completed,
}

/// The schedule of a season, or the first nine catalogue events when none is saved yet.
fn schedule(season: &Season) -> Vec<usize> {
    season
        .schedule
        .clone()
        .filter(|ids| !ids.is_empty())
        .unwrap_or_else(|| (0..SEASON_EVENTS).collect())
}

/// The season's events that the catalogue holds, in schedule order.
pub fn calendar(season: &Season, catalog: usize) -> Vec<(usize, Availability)> {
    schedule(season)
        .into_iter()
        .filter(|&id| id < catalog)
        .map(|id| {
            let state = if season.completed.contains(&id) {
                Availability::Completed
            } else {
                Availability::Open
            };
            (id, state)
        })
        .collect()
}

/// Every event of the season is played, and the season is still to be closed.
pub fn season_over(season: &Season, catalog: usize) -> bool {
    let calendar = calendar(season, catalog);
    !calendar.is_empty()
        && calendar
            .iter()
            .all(|(_, state)| *state == Availability::Completed)
}

/// `opponent_ids` lists the AI team of each place in the season's opponent scores.
pub fn settle(season: &mut Season, spec: &EventSpec, run: &EventRun, opponent_ids: &[usize]) {
    let tally = &run.tally;
    season.total_events = season.total_events.saturating_add(1);
    season.wins = season.wins.saturating_add(tally.wins);
    season.losses = season.losses.saturating_add(tally.losses);
    season.kills = season.kills.saturating_add(tally.kills);
    season.event_points = tally.points;
    season.points = season.points.saturating_add(tally.points);
    season.highest_score = season.highest_score.max(tally.best_match);
    for (team, earned) in run.ai_points() {
        if let Some(score) = opponent_ids
            .iter()
            .position(|&id| id == team)
            .and_then(|place| season.opponents.get_mut(place))
        {
            *score = score.saturating_add(earned);
        }
    }
    season.current_rank = season.place();
    if let Some(seconds) = tally.fastest_win {
        season.fastest_win = season.fastest_win.min(seconds);
    }
    if run.stage == Stage::Won {
        season.events_won = season.events_won.saturating_add(1);
        season.prizes.push(spec.trophy.clone().into_bytes());
    }
    season.schedule = Some(schedule(season));
    if !season.completed.contains(&spec.id) {
        season.completed.push(spec.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_hq::event::run::MatchResult;
    use ra2_formats::teams::Team;

    fn spec(id: usize) -> EventSpec {
        let events = crate::team_hq::event::spec::parse(
            format!(
                "0\nA\n<text>a</text>\n4\n{}UI\\teamhq\\events\\trophies\\Cup.tga\nUI\\teamhq\\events\\ev.bmp\nBox\nArenas\\box\\p.bmp\n2\n1\n1\n",
                "m.gmf\nPrize\n".repeat(5)
            )
            .as_bytes(),
        )
        .unwrap();
        EventSpec {
            id,
            ..events[0].clone()
        }
    }
    fn ids() -> Vec<usize> {
        (0..15).collect()
    }
    fn run(wins: usize) -> EventRun {
        let ai: Vec<_> = (0..15).map(|t| (t, 0)).collect();
        let mut run = EventRun::start(0, 1, 2, 4, &ai, 1).unwrap();
        for n in 0..wins {
            run.finish_match(MatchResult::Won {
                points: 50,
                kills: 1,
                seconds: 100. - n as f32 * 10.,
            });
        }
        if wins < 4 {
            run.finish_match(MatchResult::Lost {
                points: 7,
                kills: 0,
                winner: None,
            });
        }
        run
    }

    #[test]
    fn a_new_season_offers_the_first_nine_events() {
        let all_open: Vec<_> = (0..9).map(|id| (id, Availability::Open)).collect();
        let mut season = Team::empty().season().unwrap();
        assert_eq!(calendar(&season, 25), all_open);
        assert_eq!(calendar(&season, 4).len(), 4);
        season.schedule = Some(vec![]);
        assert_eq!(calendar(&season, 25), all_open);
    }

    #[test]
    fn the_calendar_keeps_the_schedule_order_and_marks_the_played_events() {
        let mut season = Team::empty().season().unwrap();
        season.schedule = Some(vec![20, 3, 17]);
        season.completed = vec![3];
        assert_eq!(
            calendar(&season, 25),
            [
                (20, Availability::Open),
                (3, Availability::Completed),
                (17, Availability::Open)
            ]
        );
        assert!(!season_over(&season, 25));
        season.completed.extend([17, 20]);
        assert!(season_over(&season, 25));
    }

    #[test]
    fn an_event_missing_from_the_catalogue_does_not_keep_a_season_open() {
        let mut season = Team::empty().season().unwrap();
        season.schedule = Some(vec![20, 3]);
        season.completed = vec![3];
        assert!(season_over(&season, 10));
        assert!(!season_over(&season, 0), "no catalogue, no season");
    }

    #[test]
    fn a_win_updates_statistics_the_trophy_list_and_the_schedule() {
        let mut season = Team::empty().season().unwrap();
        settle(&mut season, &spec(3), &run(4), &ids());
        assert_eq!(season.total_events, 1);
        assert_eq!((season.wins, season.losses, season.events_won), (4, 0, 1));
        assert_eq!(
            (season.points, season.highest_score, season.kills),
            (100, 50, 4)
        );
        assert_eq!(season.fastest_win, 70.);
        assert_eq!(
            season.prizes,
            [b"UI\\teamhq\\events\\trophies\\Cup.tga".to_vec()]
        );
        assert_eq!(season.event_points, 100);
        assert_eq!(season.schedule, Some((0..9).collect()));
        assert_eq!(season.completed, [3]);
    }

    #[test]
    fn a_loss_earns_no_trophy_and_keeps_better_records() {
        let mut season = Team::empty().season().unwrap();
        season.highest_score = 500;
        season.fastest_win = 30.;
        season.events_won = 2;
        settle(&mut season, &spec(0), &run(2), &ids());
        assert_eq!((season.wins, season.losses, season.events_won), (2, 1, 2));
        assert_eq!(season.highest_score, 500);
        assert_eq!(season.fastest_win, 30.);
        assert!(season.prizes.is_empty());
        assert_eq!(season.points, 30);
    }

    #[test]
    fn the_player_and_the_ai_teams_score_in_the_same_settlement() {
        let mut season = Team::empty().season().unwrap();
        season.points = 5;
        season.opponents[3] = 1000;
        let run = run(4);
        settle(&mut season, &spec(3), &run, &ids());
        assert_eq!(season.points, 105);
        assert_eq!(
            season.opponents.iter().sum::<u32>(),
            1000 + 7 * 10 + 3 * 20 + 30
        );
        let earned = run.ai_points();
        for (place, score) in season.opponents.iter().enumerate() {
            let before = if place == 3 { 1000 } else { 0 };
            assert_eq!(*score, before + earned.get(&place).copied().unwrap_or(0));
        }
    }

    #[test]
    fn scores_follow_the_season_places_of_the_ai_teams_not_their_ids() {
        let mut season = Team::empty().season().unwrap();
        let reversed: Vec<usize> = (0..15).rev().collect();
        let run = run(2);
        settle(&mut season, &spec(0), &run, &reversed);
        for (team, earned) in run.ai_points() {
            assert_eq!(season.opponents[14 - team], earned);
        }
    }

    #[test]
    fn nine_settled_events_end_the_season_and_keep_its_points_until_it_is_closed() {
        let mut season = Team::empty().season().unwrap();
        for id in 0..9 {
            assert!(!season_over(&season, 25));
            settle(&mut season, &spec(id), &run(1), &ids());
        }
        assert!(season_over(&season, 25));
        assert_eq!((season.points, season.event_points), (90, 10));
        assert_eq!(season.seasons_played, 0);
        settle(&mut season, &spec(8), &run(1), &ids());
        assert_eq!(season.completed.len(), 9);
    }

    #[test]
    fn settling_writes_the_current_rank_and_leaves_the_best_final_rank_alone() {
        let mut season = Team::empty().season().unwrap();
        assert_eq!((season.current_rank, season.best_rank), (16, 16));
        let run = run(4);
        settle(&mut season, &spec(3), &run, &ids());
        assert_eq!(season.current_rank, season.place());
        assert!(season.current_rank < 16);
        assert_eq!(season.best_rank, 16);
        season.points = 0;
        season.opponents = vec![1000; 15];
        settle(&mut season, &spec(4), &run, &ids());
        assert_eq!(season.current_rank, 16);
    }
}
