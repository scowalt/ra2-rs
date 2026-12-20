//! What a finished event changes in a team's season record, and which events the calendar offers.
use super::{
    run::{EventRun, Stage},
    spec::EventSpec,
};
use ra2_formats::season::Season;

pub const DEFAULT_SEASON: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Open,
    Completed,
}

/// A season without a saved schedule offers the first nine catalogue events. A schedule made of
/// events from that set shows the rest of the nine as completed; any other saved schedule is shown
/// as it is, because the events already played are not recorded.
pub fn calendar(schedule: Option<&[usize]>, catalog: usize) -> Vec<(usize, Availability)> {
    let nine = DEFAULT_SEASON.min(catalog);
    match schedule {
        Some(remaining) if !remaining.is_empty() && remaining.iter().all(|&id| id < nine) => (0
            ..nine)
            .map(|id| {
                (
                    id,
                    if remaining.contains(&id) {
                        Availability::Open
                    } else {
                        Availability::Completed
                    },
                )
            })
            .collect(),
        Some(remaining) if !remaining.is_empty() => remaining
            .iter()
            .filter(|&&id| id < catalog)
            .map(|&id| (id, Availability::Open))
            .collect(),
        _ => (0..nine).map(|id| (id, Availability::Open)).collect(),
    }
}

pub fn settle(season: &mut Season, spec: &EventSpec, run: &EventRun) {
    let tally = &run.tally;
    season.total_events = season.total_events.saturating_add(1);
    season.wins = season.wins.saturating_add(tally.wins);
    season.losses = season.losses.saturating_add(tally.losses);
    season.kills = season.kills.saturating_add(tally.kills);
    season.points = season.points.saturating_add(tally.points);
    season.highest_score = season.highest_score.max(tally.best_match);
    if let Some(seconds) = tally.fastest_win {
        season.fastest_win = season.fastest_win.min(seconds);
    }
    if run.stage == Stage::Won {
        season.events_won = season.events_won.saturating_add(1);
        season.prizes.push(spec.trophy.clone().into_bytes());
    }
    let mut remaining = season
        .schedule
        .take()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| (0..DEFAULT_SEASON).collect());
    remaining.retain(|&id| id != spec.id);
    season.schedule = (!remaining.is_empty()).then_some(remaining);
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
            });
        }
        run
    }

    #[test]
    fn a_new_season_offers_the_first_nine_events() {
        let all_open: Vec<_> = (0..9).map(|id| (id, Availability::Open)).collect();
        assert_eq!(calendar(None, 25), all_open);
        assert_eq!(calendar(Some(&[]), 25), all_open);
        assert_eq!(calendar(None, 4).len(), 4);
    }

    #[test]
    fn a_partly_played_season_marks_the_other_events_completed() {
        let calendar = calendar(Some(&[1, 2, 4, 5, 6, 7, 8]), 25);
        assert_eq!(calendar.len(), 9);
        assert_eq!(calendar[0], (0, Availability::Completed));
        assert_eq!(calendar[3], (3, Availability::Completed));
        assert_eq!(calendar[1], (1, Availability::Open));
        assert_eq!(
            super::calendar(Some(&[20, 3, 17]), 25),
            [
                (20, Availability::Open),
                (3, Availability::Open),
                (17, Availability::Open)
            ]
        );
    }

    #[test]
    fn a_win_updates_statistics_the_trophy_list_and_the_schedule() {
        let mut season = Team::empty().season().unwrap();
        settle(&mut season, &spec(3), &run(4));
        assert_eq!(season.total_events, 1);
        assert_eq!((season.wins, season.losses, season.events_won), (4, 0, 1));
        assert_eq!(
            (season.points, season.highest_score, season.kills),
            (200, 50, 4)
        );
        assert_eq!(season.fastest_win, 70.);
        assert_eq!(
            season.prizes,
            [b"UI\\teamhq\\events\\trophies\\Cup.tga".to_vec()]
        );
        assert_eq!(season.schedule, Some(vec![0, 1, 2, 4, 5, 6, 7, 8]));
    }

    #[test]
    fn a_loss_earns_no_trophy_and_keeps_better_records() {
        let mut season = Team::empty().season().unwrap();
        season.highest_score = 500;
        season.fastest_win = 30.;
        season.events_won = 2;
        settle(&mut season, &spec(0), &run(2));
        assert_eq!((season.wins, season.losses, season.events_won), (2, 1, 2));
        assert_eq!(season.highest_score, 500);
        assert_eq!(season.fastest_win, 30.);
        assert!(season.prizes.is_empty());
        assert_eq!(season.points, 107);
    }

    #[test]
    fn finishing_the_last_scheduled_event_starts_the_next_schedule() {
        let mut season = Team::empty().season().unwrap();
        season.schedule = Some(vec![5]);
        settle(&mut season, &spec(5), &run(1));
        assert_eq!(season.schedule, None);
    }
}
