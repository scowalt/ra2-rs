//! A competition event in progress: a seeded single-elimination field of sixteen entrants.
//! Pure state with no Bevy types, so every transition is unit-tested.

use arena_core::repair::{BENCH_SECONDS, Wear};
use ra2_formats::league::mix;
use std::collections::BTreeMap;

pub const FIELD: usize = 16;

/// Team points for winning every round of an event, whatever its size (original 0x46c461, 0x46cb70).
const EVENT_POINTS: u32 = 160;

/// Team points for winning one round. The rounds of an event share `EVENT_POINTS` equally.
pub fn round_points(total_rounds: usize) -> u32 {
    EVENT_POINTS / total_rounds as u32
}

/// Team points the player's match score is worth on top of the round (original 0x46c439, 0x46cbce).
pub fn score_bonus(match_points: u32) -> u32 {
    match_points / 200
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entrant {
    Player,
    Ai { team: usize, bot: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Round {
    pub groups: Vec<Vec<Entrant>>,
    pub winners: Vec<Option<Entrant>>,
}
impl Round {
    fn new(field: Vec<Entrant>, bots: usize) -> Self {
        let groups: Vec<_> = field.chunks(bots).map(<[Entrant]>::to_vec).collect();
        Self {
            winners: vec![None; groups.len()],
            groups,
        }
    }
    pub fn player_group(&self) -> Option<usize> {
        self.groups
            .iter()
            .position(|g| g.contains(&Entrant::Player))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Round { round: usize },
    Eliminated { round: usize },
    Won,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MatchResult {
    Won {
        points: u32,
        kills: u32,
        seconds: f32,
    },
    Lost {
        points: u32,
        kills: u32,
        winner: Option<usize>,
    },
    Draw,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tally {
    pub wins: u32,
    pub losses: u32,
    pub points: u32,
    pub best_match: u32,
    pub kills: u32,
    pub fastest_win: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EventRun {
    pub event: usize,
    pub slot: usize,
    pub bots: usize,
    pub total_rounds: usize,
    pub seed: u64,
    pub rounds: Vec<Round>,
    pub stage: Stage,
    pub in_match: bool,
    pub tally: Tally,
    /// Damage the player's robot starts its next match with.
    pub wear: Wear,
    /// Seconds left on the repair clock. The bench opens when a round is won and closes for good
    /// when the player finishes or the next match starts.
    pub bench: Option<u32>,
}

impl EventRun {
    /// `ai_bots[team]` is the robot slot each AI team sends, and every AI team enters.
    pub fn start(
        event: usize,
        slot: usize,
        bots: usize,
        total_rounds: usize,
        ai_bots: &[(usize, usize)],
        seed: u64,
    ) -> Result<Self, String> {
        if bots.checked_pow(total_rounds as u32) != Some(FIELD) || ai_bots.len() != FIELD - 1 {
            return Err("This event does not fit a sixteen-team bracket".into());
        }
        let mut field: Vec<_> = std::iter::once(Entrant::Player)
            .chain(ai_bots.iter().map(|&(team, bot)| Entrant::Ai { team, bot }))
            .collect();
        for i in (1..field.len()).rev() {
            field.swap(i, mix(seed ^ mix(i as u64)) as usize % (i + 1));
        }
        Ok(Self {
            event,
            slot,
            bots,
            total_rounds,
            seed,
            rounds: vec![Round::new(field, bots)],
            stage: Stage::Round { round: 0 },
            in_match: false,
            tally: Tally::default(),
            wear: Wear::default(),
            bench: None,
        })
    }
    pub fn rounds_won(&self) -> usize {
        match self.stage {
            Stage::Round { round } | Stage::Eliminated { round } => round,
            Stage::Won => self.total_rounds,
        }
    }
    pub fn finished(&self) -> bool {
        !matches!(self.stage, Stage::Round { .. })
    }
    pub fn round(&self) -> Option<&Round> {
        match self.stage {
            Stage::Round { round } => self.rounds.get(round),
            _ => None,
        }
    }
    pub fn opponents(&self) -> Vec<Entrant> {
        self.round()
            .and_then(|r| r.player_group().map(|g| &r.groups[g]))
            .map(|g| {
                g.iter()
                    .copied()
                    .filter(|e| *e != Entrant::Player)
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn heading(&self) -> String {
        match self.stage {
            Stage::Round { round } if round + 1 == self.total_rounds => "FINAL MATCH".into(),
            Stage::Round { round } => format!("ROUND {}", round + 1),
            Stage::Eliminated { round } => format!("ELIMINATED IN ROUND {}", round + 1),
            Stage::Won => "EVENT WON".into(),
        }
    }
    /// What the announcer says when the bracket opens on the current round. The "head to" lines
    /// are about the match ahead: "The winner of this match will head to round two!"
    pub fn announcement(&self) -> Vec<String> {
        let Stage::Round { round } = self.stage else {
            return vec![];
        };
        let number = round + 1;
        let mut lines = vec![format!("Event_Round{number}")];
        if number + 1 == self.total_rounds {
            lines.push("Event_HeadToFinal".into());
        } else if number < self.total_rounds {
            lines.push(format!("Event_HeadToRound{}", number + 1));
        }
        lines
    }
    pub fn begin_match(&mut self) -> Result<(), String> {
        if self.round().is_none() {
            return Err("This event is over".into());
        }
        self.in_match = true;
        self.bench = None;
        Ok(())
    }
    /// A repair is all or nothing: one that needs more time than the clock shows is refused.
    pub fn repair(&mut self, component: usize) -> Result<(), String> {
        let remaining = self.bench.as_mut().ok_or("The repair bench is closed")?;
        let repair = self
            .wear
            .repairs()
            .into_iter()
            .find(|repair| repair.component == component)
            .ok_or("Select a part to repair")?;
        *remaining = remaining
            .checked_sub(repair.seconds)
            .ok_or("There is not enough time left for this repair")?;
        self.wear.repair(component);
        Ok(())
    }
    /// Works down the list and passes over what no longer fits the clock.
    pub fn repair_all(&mut self) -> Result<(), String> {
        let remaining = self.bench.as_mut().ok_or("The repair bench is closed")?;
        for repair in self.wear.repairs() {
            if let Some(left) = remaining.checked_sub(repair.seconds) {
                *remaining = left;
                self.wear.repair(repair.component);
            }
        }
        Ok(())
    }
    /// A match left unfinished, or interrupted by quitting the game, counts as a loss.
    pub fn abandon_match(&mut self) {
        if self.in_match {
            self.finish_match(MatchResult::Lost {
                points: 0,
                kills: 0,
                winner: None,
            });
        }
    }
    pub fn finish_match(&mut self, result: MatchResult) {
        self.in_match = false;
        self.bench = None;
        let Stage::Round { round } = self.stage else {
            return;
        };
        match result {
            MatchResult::Draw => {}
            MatchResult::Won {
                points,
                kills,
                seconds,
            } => {
                self.tally.wins += 1;
                self.tally.points += round_points(self.total_rounds) + score_bonus(points);
                self.tally.best_match = self.tally.best_match.max(points);
                self.tally.kills += kills;
                self.tally.fastest_win = Some(
                    self.tally
                        .fastest_win
                        .map_or(seconds, |fastest| fastest.min(seconds)),
                );
                self.resolve_round(round, Fate::Advances);
                self.stage = if round + 1 == self.total_rounds {
                    Stage::Won
                } else {
                    let next = self.rounds[round]
                        .winners
                        .iter()
                        .flatten()
                        .copied()
                        .collect::<Vec<_>>();
                    self.rounds.push(Round::new(next, self.bots));
                    self.bench = Some(BENCH_SECONDS);
                    Stage::Round { round: round + 1 }
                };
            }
            MatchResult::Lost {
                points,
                kills,
                winner,
            } => {
                self.tally.losses += 1;
                // The original adds the bonus of the lost match once for each round it then draws
                // without the player, so an early loss counts it more often and a lost final never.
                let undrawn = (self.total_rounds - round - 1) as u32;
                self.tally.points += score_bonus(points) * undrawn;
                self.tally.best_match = self.tally.best_match.max(points);
                self.tally.kills += kills;
                self.resolve_round(round, Fate::Beaten(winner));
                self.stage = Stage::Eliminated { round };
                self.complete_bracket();
            }
        }
    }
    pub fn forfeit(&mut self) {
        self.in_match = false;
        self.bench = None;
        if let Stage::Round { round } = self.stage {
            self.resolve_round(round, Fate::Beaten(None));
            self.stage = Stage::Eliminated { round };
            self.complete_bracket();
        }
    }
    /// Once the player is out, the rounds that remain are drawn the same way, so every round of
    /// the event has its winners.
    fn complete_bracket(&mut self) {
        for round in self.rounds.len()..self.total_rounds {
            let field: Vec<_> = self.rounds[round - 1]
                .winners
                .iter()
                .flatten()
                .copied()
                .collect();
            self.rounds.push(Round::new(field, self.bots));
            self.resolve_round(round, Fate::Beaten(None));
        }
    }
    /// Matches between AI teams have no simulation: a seeded draw picks each winner. When the
    /// player is beaten, or forfeits, an opponent of the player's group takes the match.
    fn resolve_round(&mut self, round: usize, fate: Fate) {
        let seed = self.seed;
        let record = &mut self.rounds[round];
        for (index, group) in record.groups.iter().enumerate() {
            let draw = mix(seed ^ mix(((round as u64) << 32) | (index as u64 + 1))) as usize;
            record.winners[index] = if group.contains(&Entrant::Player) {
                match fate {
                    Fate::Advances => Some(Entrant::Player),
                    Fate::Beaten(preferred) => {
                        let opponents: Vec<_> = group
                            .iter()
                            .copied()
                            .filter(|e| *e != Entrant::Player)
                            .collect();
                        let pick = preferred
                            .filter(|&i| i < opponents.len())
                            .unwrap_or(draw % opponents.len());
                        Some(opponents[pick])
                    }
                }
            } else {
                Some(group[draw % group.len()])
            };
        }
    }
    /// Points each AI team earned for the rounds it won, by AI team ID.
    pub fn ai_points(&self) -> BTreeMap<usize, u32> {
        let mut earned = BTreeMap::new();
        let winners = self.rounds.iter().flat_map(|round| &round.winners);
        for winner in winners.flatten() {
            if let Entrant::Ai { team, .. } = winner {
                *earned.entry(*team).or_insert(0) += round_points(self.total_rounds);
            }
        }
        earned
    }
}

#[derive(Clone, Copy)]
enum Fate {
    Advances,
    Beaten(Option<usize>),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct<const N: usize>(
        left: [(usize, f32); N],
    ) -> std::collections::BTreeMap<usize, arena_core::repair::PartWear> {
        left.map(|(component, left)| {
            let internal = 0.;
            (component, arena_core::repair::PartWear { left, internal })
        })
        .into()
    }
    fn ai() -> Vec<(usize, usize)> {
        (0..15).map(|team| (team, team % 3)).collect()
    }
    fn run(bots: usize, rounds: usize, seed: u64) -> EventRun {
        EventRun::start(7, 2, bots, rounds, &ai(), seed).unwrap()
    }
    fn full_bracket(bots: usize, rounds: usize) -> u32 {
        (0..rounds)
            .map(|r| (FIELD / bots.pow(r as u32 + 1)) as u32)
            .sum::<u32>()
            * round_points(rounds)
    }
    fn win() -> MatchResult {
        MatchResult::Won {
            points: 40,
            kills: 1,
            seconds: 90.,
        }
    }

    #[test]
    fn the_field_holds_the_player_and_every_ai_team_once() {
        let run = run(2, 4, 99);
        let field: Vec<_> = run.rounds[0].groups.iter().flatten().copied().collect();
        assert_eq!(field.len(), 16);
        assert_eq!(field.iter().filter(|e| **e == Entrant::Player).count(), 1);
        for team in 0..15 {
            assert!(field.contains(&Entrant::Ai {
                team,
                bot: team % 3
            }));
        }
        assert!(run.rounds[0].groups.iter().all(|g| g.len() == 2));
        assert_eq!(run.opponents().len(), 1);
        assert_ne!(run.rounds[0], self::run(2, 4, 100).rounds[0]);
        assert_eq!(run.rounds[0], self::run(2, 4, 99).rounds[0]);
    }

    #[test]
    fn brackets_that_do_not_fill_sixteen_places_are_refused() {
        assert!(EventRun::start(0, 0, 2, 3, &ai(), 1).is_err());
        assert!(EventRun::start(0, 0, 4, 2, &ai()[..14], 1).is_err());
        assert!(EventRun::start(0, 0, 3, 2, &ai(), 1).is_err());
    }

    #[test]
    fn winning_every_round_wins_the_event_with_the_final_prize() {
        let mut run = run(2, 4, 5);
        let sizes = [16, 8, 4, 2];
        for (round, size) in sizes.into_iter().enumerate() {
            assert_eq!(run.stage, Stage::Round { round });
            assert_eq!(run.rounds_won(), round);
            assert_eq!(run.round().unwrap().groups.len() * 2, size);
            assert_eq!(
                run.heading(),
                if round == 3 {
                    "FINAL MATCH".into()
                } else {
                    format!("ROUND {}", round + 1)
                }
            );
            run.begin_match().unwrap();
            assert!(run.in_match);
            run.finish_match(win());
            assert!(!run.in_match);
        }
        assert_eq!(run.stage, Stage::Won);
        assert_eq!(run.rounds_won(), 4);
        assert!(run.finished());
        assert_eq!(
            run.tally,
            Tally {
                wins: 4,
                losses: 0,
                points: 160,
                best_match: 40,
                kills: 4,
                fastest_win: Some(90.)
            }
        );
        assert!(run.begin_match().is_err());
        let winners: Vec<_> = run
            .rounds
            .iter()
            .map(|r| r.winners.iter().flatten().count())
            .collect();
        assert_eq!(winners, [8, 4, 2, 1]);
        assert_eq!(run.rounds[3].winners[0], Some(Entrant::Player));
    }

    #[test]
    fn the_announcer_opens_each_round_and_names_the_one_after_it() {
        let rounds = |bots, total| {
            let mut run = run(bots, total, 5);
            let mut heard = vec![];
            for _ in 0..total {
                heard.push(run.announcement().join(" "));
                run.finish_match(win());
            }
            assert!(run.announcement().is_empty());
            heard
        };
        assert_eq!(
            rounds(2, 4),
            [
                "Event_Round1 Event_HeadToRound2",
                "Event_Round2 Event_HeadToRound3",
                "Event_Round3 Event_HeadToFinal",
                "Event_Round4",
            ]
        );
        assert_eq!(
            rounds(4, 2),
            ["Event_Round1 Event_HeadToFinal", "Event_Round2"]
        );
    }

    #[test]
    fn a_four_bot_event_is_two_rounds_of_groups_of_four() {
        let mut run = run(4, 2, 11);
        assert_eq!(run.round().unwrap().groups.len(), 4);
        assert_eq!(run.opponents().len(), 3);
        run.begin_match().unwrap();
        run.finish_match(win());
        assert_eq!(run.stage, Stage::Round { round: 1 });
        assert_eq!(run.round().unwrap().groups.len(), 1);
        assert_eq!(run.heading(), "FINAL MATCH");
        assert!(run.round().unwrap().groups[0].contains(&Entrant::Player));
        run.begin_match().unwrap();
        run.finish_match(win());
        assert_eq!(run.stage, Stage::Won);
    }

    #[test]
    fn a_loss_eliminates_the_player_in_that_round_and_keeps_the_prize_index() {
        let mut run = run(2, 4, 5);
        run.begin_match().unwrap();
        run.finish_match(win());
        run.begin_match().unwrap();
        run.finish_match(MatchResult::Lost {
            points: 12,
            kills: 0,
            winner: None,
        });
        assert_eq!(run.stage, Stage::Eliminated { round: 1 });
        assert_eq!(run.rounds_won(), 1);
        assert_eq!(
            run.tally,
            Tally {
                wins: 1,
                losses: 1,
                points: 40,
                best_match: 40,
                kills: 1,
                fastest_win: Some(90.)
            }
        );
        assert!(run.round().is_none() && run.opponents().is_empty());
        let round = &run.rounds[1];
        assert_eq!(round.winners.iter().flatten().count(), 4);
        let beaten_by = round.winners[round.player_group().unwrap()].unwrap();
        assert!(matches!(beaten_by, Entrant::Ai { .. }));
        assert!(round.groups[round.player_group().unwrap()].contains(&beaten_by));
        assert_eq!(run.heading(), "ELIMINATED IN ROUND 2");
        run.finish_match(win());
        assert_eq!(run.stage, Stage::Eliminated { round: 1 });
    }

    #[test]
    fn a_draw_leaves_the_round_to_be_replayed() {
        let mut run = run(2, 4, 5);
        run.begin_match().unwrap();
        run.finish_match(MatchResult::Draw);
        assert_eq!(run.stage, Stage::Round { round: 0 });
        assert!(!run.in_match);
        assert_eq!(run.tally, Tally::default());
    }

    #[test]
    fn forfeiting_eliminates_at_the_current_round_without_counting_a_loss() {
        let mut run = run(2, 4, 5);
        run.begin_match().unwrap();
        run.finish_match(win());
        run.forfeit();
        assert_eq!(run.stage, Stage::Eliminated { round: 1 });
        assert_eq!(run.rounds_won(), 1);
        assert_eq!((run.tally.wins, run.tally.losses), (1, 0));
    }

    #[test]
    fn an_abandoned_match_is_a_loss_and_an_idle_run_is_untouched() {
        let mut idle = run(2, 4, 5);
        idle.abandon_match();
        assert_eq!(idle.stage, Stage::Round { round: 0 });
        let mut started = run(2, 4, 5);
        started.begin_match().unwrap();
        started.abandon_match();
        assert_eq!(started.stage, Stage::Eliminated { round: 0 });
        assert_eq!(started.tally.losses, 1);
    }

    #[test]
    fn every_round_won_but_the_last_opens_the_bench_until_the_next_match() {
        let mut run = run(2, 4, 5);
        for _ in 0..3 {
            assert_eq!(run.bench, None);
            run.begin_match().unwrap();
            run.finish_match(win());
            assert_eq!(run.bench, Some(1800));
            run.begin_match().unwrap();
        }
        run.finish_match(win());
        assert_eq!((run.stage, run.bench), (Stage::Won, None));
    }

    #[test]
    fn repairs_spend_the_clock_and_one_that_does_not_fit_changes_nothing() {
        let mut run = run(2, 4, 5);
        assert!(run.repair(1).is_err());
        run.finish_match(win());
        run.wear.parts = direct([(0, 0.75), (1, 0.), (4, 0.25)]);
        run.repair(1).unwrap();
        assert_eq!(run.bench, Some(600));
        let before = run.clone();
        assert_eq!(
            run.repair(4),
            Err("There is not enough time left for this repair".into())
        );
        assert!(run.repair(1).is_err() && run.repair(9).is_err());
        assert_eq!(run, before);
        run.repair(0).unwrap();
        assert_eq!(run.bench, Some(300));
        assert_eq!(run.wear.parts, direct([(4, 0.25)]));
        run.forfeit();
        assert_eq!(run.bench, None);
    }

    #[test]
    fn repairing_all_fixes_everything_when_the_clock_allows_it() {
        let mut run = run(2, 4, 5);
        run.wear.parts = direct([(0, 0.75), (1, 0.), (4, 0.75)]);
        assert!(run.repair_all().is_err(), "The bench is closed");
        assert_eq!(run.wear.parts.len(), 3);
        run.bench = Some(1800);
        run.repair_all().unwrap();
        assert_eq!((run.bench, &run.wear), (Some(0), &Wear::default()));
    }

    #[test]
    fn repairing_all_goes_down_the_list_and_passes_over_what_does_not_fit() {
        let mut run = run(2, 4, 5);
        run.bench = Some(1800);
        run.wear.parts = direct([(0, 0.8), (1, 0.), (2, 0.), (4, 0.9)]);
        run.repair_all().unwrap();
        assert_eq!(run.bench, Some(240));
        assert_eq!(run.wear.parts, direct([(2, 0.)]));
        let before = run.clone();
        run.repair_all().unwrap();
        assert_eq!(run, before);
    }

    #[test]
    fn ai_matches_resolve_the_same_way_for_the_same_seed() {
        let play = |seed| {
            let mut run = run(2, 4, seed);
            run.begin_match().unwrap();
            run.finish_match(win());
            run.rounds[0].winners.clone()
        };
        assert_eq!(play(3), play(3));
        assert_ne!(play(3), play(4));
        for winners in [play(3), play(4)] {
            assert!(winners.iter().all(Option::is_some));
        }
    }

    #[test]
    fn both_event_sizes_are_worth_160_points_shared_over_their_rounds() {
        for (bots, rounds, each) in [(2, 4, 40), (4, 2, 80)] {
            assert_eq!(round_points(rounds), each);
            let mut run = run(bots, rounds, 5);
            for won in 1..=rounds {
                run.finish_match(win());
                assert_eq!(run.tally.points, each * won as u32);
            }
            assert_eq!(run.tally.points, 160);
        }
    }

    #[test]
    fn each_full_200_points_of_the_match_score_add_a_team_point() {
        let scored = |points| MatchResult::Won {
            points,
            kills: 0,
            seconds: 60.,
        };
        for (bots, rounds) in [(2, 4), (4, 2)] {
            let mut run = run(bots, rounds, 5);
            let mut bonus = 0;
            for (points, extra) in [(199, 0), (1016, 5), (200, 1), (1999, 9)]
                .into_iter()
                .take(rounds)
            {
                run.finish_match(scored(points));
                bonus += extra;
            }
            assert_eq!(run.stage, Stage::Won);
            assert_eq!(run.tally.points, 160 + bonus);
        }
    }

    #[test]
    fn a_lost_match_adds_its_bonus_once_for_each_round_after_it() {
        for (bots, rounds) in [(2, 4), (4, 2)] {
            for lost in 0..rounds {
                let mut run = run(bots, rounds, 5);
                for _ in 0..lost {
                    run.finish_match(win());
                }
                run.finish_match(MatchResult::Lost {
                    points: 450,
                    kills: 0,
                    winner: None,
                });
                let after = (rounds - 1 - lost) as u32;
                assert_eq!(
                    run.tally.points,
                    lost as u32 * round_points(rounds) + 2 * after
                );
                let ai: u32 = run.ai_points().values().sum();
                assert_eq!(
                    ai + lost as u32 * round_points(rounds),
                    full_bracket(bots, rounds)
                );
            }
        }
    }

    #[test]
    fn the_player_earns_points_for_each_round_won_and_keeps_them_on_forfeit() {
        let mut run = run(2, 4, 5);
        run.finish_match(win());
        run.finish_match(win());
        assert_eq!(run.tally.points, 80);
        run.forfeit();
        assert_eq!(run.stage, Stage::Eliminated { round: 2 });
        assert_eq!(run.tally.points, 80);
        let mut beaten = self::run(4, 2, 5);
        beaten.finish_match(MatchResult::Lost {
            points: 99,
            kills: 0,
            winner: Some(1),
        });
        assert_eq!(beaten.tally.points, 0);
        assert_eq!(beaten.tally.best_match, 99);
    }

    #[test]
    fn ai_teams_earn_the_points_of_every_round_they_win() {
        let mut run = run(2, 4, 5);
        assert!(run.ai_points().is_empty());
        run.finish_match(win());
        let first = run.ai_points();
        assert_eq!(first.len(), 7);
        assert!(first.values().all(|&points| points == 40));
        run.finish_match(win());
        let both = run.ai_points();
        assert_eq!(both.values().sum::<u32>(), 7 * 40 + 3 * 40);
        assert!(both.values().any(|&points| points == 80));
        run.finish_match(MatchResult::Lost {
            points: 0,
            kills: 0,
            winner: None,
        });
        assert_eq!(
            run.ai_points().values().sum::<u32>(),
            full_bracket(2, 4) - 80
        );
    }

    #[test]
    fn the_robot_that_beat_the_player_takes_the_match_and_its_points() {
        let mut run = run(4, 2, 9);
        let opponents = run.opponents();
        run.finish_match(MatchResult::Lost {
            points: 0,
            kills: 0,
            winner: Some(2),
        });
        let round = &run.rounds[0];
        assert_eq!(
            round.winners[round.player_group().unwrap()],
            Some(opponents[2])
        );
        let Entrant::Ai { team, .. } = opponents[2] else {
            unreachable!()
        };
        assert!(run.ai_points()[&team] >= 80);
        assert_eq!(run.ai_points().values().sum::<u32>(), full_bracket(4, 2));
    }

    #[test]
    fn every_round_has_its_winners_once_the_player_is_out_and_the_ai_points_add_up() {
        let lose = MatchResult::Lost {
            points: 0,
            kills: 0,
            winner: None,
        };
        for (bots, rounds) in [(2, 4), (4, 2)] {
            let total = full_bracket(bots, rounds);
            let mut ends = vec![];
            for wins in 0..=rounds {
                let mut played = run(bots, rounds, 40 + wins as u64);
                for _ in 0..wins {
                    played.finish_match(win());
                }
                if wins < rounds {
                    let mut forfeited = played.clone();
                    played.begin_match().unwrap();
                    played.finish_match(lose);
                    forfeited.forfeit();
                    ends.push(forfeited);
                    let mut abandoned = run(bots, rounds, 80 + wins as u64);
                    for _ in 0..wins {
                        abandoned.finish_match(win());
                    }
                    abandoned.begin_match().unwrap();
                    abandoned.abandon_match();
                    ends.push(abandoned);
                }
                ends.push(played);
            }
            for end in ends {
                assert!(end.finished());
                assert_eq!(end.rounds.len(), rounds);
                for (n, round) in end.rounds.iter().enumerate() {
                    assert_eq!(round.groups.len() * bots.pow(n as u32 + 1), FIELD);
                    assert!(round.winners.iter().all(Option::is_some));
                    if n > 0 {
                        let field: Vec<_> = end.rounds[n - 1]
                            .winners
                            .iter()
                            .flatten()
                            .copied()
                            .collect();
                        assert_eq!(round.groups.concat(), field);
                    }
                    let with_player = round.player_group().is_some();
                    assert_eq!(
                        with_player,
                        n <= end.rounds_won().min(rounds - 1),
                        "{:?}",
                        end.stage
                    );
                }
                let ai: u32 = end.ai_points().values().sum();
                assert_eq!(ai + end.tally.points, total, "{:?}", end.stage);
                assert_eq!(
                    end.tally.points,
                    end.rounds_won() as u32 * round_points(rounds)
                );
            }
        }
    }
}
