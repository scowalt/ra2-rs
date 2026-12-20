//! Geometry of the event bracket: a name written on a line for each entrant, and connectors from
//! each group to the line of its winner.
use super::run::{Entrant, EventRun, FIELD, Stage};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Player,
    Eliminated,
    Open,
    Pending,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub entrant: Option<Entrant>,
    pub x: f32,
    pub center: f32,
    pub width: f32,
    pub tone: Tone,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// `[x, y, width, height]` of an axis-aligned segment.
    pub rect: [f32; 4],
    pub player: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    /// Each label is a name written on a line of `width` at height `center`.
    pub labels: Vec<Label>,
    pub lines: Vec<Line>,
}

pub const GAP: f32 = 14.;

fn slots(run: &EventRun, column: usize) -> Vec<Option<Entrant>> {
    let places = FIELD / run.bots.pow(column as u32);
    (0..places)
        .map(|slot| {
            if column == 0 {
                run.rounds[0].groups.iter().flatten().nth(slot).copied()
            } else {
                run.rounds
                    .get(column - 1)
                    .and_then(|round| round.winners.get(slot))
                    .copied()
                    .flatten()
            }
        })
        .collect()
}

fn tone(run: &EventRun, column: usize, entrant: Option<Entrant>) -> Tone {
    let Some(entrant) = entrant else {
        return Tone::Pending;
    };
    if entrant == Entrant::Player {
        return Tone::Player;
    }
    let beaten = run.rounds.get(column).is_some_and(|round| {
        round
            .groups
            .iter()
            .zip(&round.winners)
            .any(|(group, winner)| {
                winner.is_some() && group.contains(&entrant) && *winner != Some(entrant)
            })
    });
    let decided = column == run.total_rounds && run.stage != Stage::Won;
    if beaten && !decided {
        Tone::Eliminated
    } else {
        Tone::Open
    }
}

/// Column 0 lists the sixteen entrants, each later column the winners of the round before it.
pub fn layout(run: &EventRun, width: f32, height: f32) -> Layout {
    let columns = run.total_rounds + 1;
    let step = width / columns as f32;
    let label_width = step - GAP;
    let row = height / FIELD as f32;
    let mut out = Layout::default();
    let mut previous: Vec<f32> = vec![];
    let mut before: Vec<Option<Entrant>> = vec![];
    for column in 0..columns {
        let x = column as f32 * step;
        let entrants = slots(run, column);
        let centers: Vec<f32> = if column == 0 {
            (0..FIELD).map(|i| (i as f32 + 1.) * row - 3.).collect()
        } else {
            previous
                .chunks(run.bots)
                .map(|children| children.iter().sum::<f32>() / children.len() as f32)
                .collect()
        };
        for (entrant, &center) in entrants.iter().zip(&centers) {
            out.labels.push(Label {
                entrant: *entrant,
                x,
                center,
                width: label_width,
                tone: tone(run, column, *entrant),
            });
        }
        if column > 0 {
            let from = x - GAP;
            let joint = from + GAP / 2.;
            for (index, (children, parent)) in previous.chunks(run.bots).zip(&centers).enumerate() {
                let first = index * run.bots;
                let mut carries_player = false;
                for (offset, child) in children.iter().enumerate() {
                    let player = before.get(first + offset) == Some(&Some(Entrant::Player));
                    carries_player |= player;
                    out.lines.push(Line {
                        rect: [from, *child, GAP / 2., 1.],
                        player,
                    });
                }
                let (top, bottom) = children
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(lo, hi), y| (lo.min(*y), hi.max(*y)));
                out.lines.push(Line {
                    rect: [joint, top, 1., bottom - top + 1.],
                    player: false,
                });
                out.lines.push(Line {
                    rect: [joint, *parent, GAP / 2., 1.],
                    player: carries_player && entrants[index] == Some(Entrant::Player),
                });
            }
        }
        previous = centers;
        before = entrants;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_hq::event::run::MatchResult;

    fn run(bots: usize, rounds: usize) -> EventRun {
        let ai: Vec<_> = (0..15).map(|t| (t, 0)).collect();
        EventRun::start(0, 0, bots, rounds, &ai, 3).unwrap()
    }
    fn win() -> MatchResult {
        MatchResult::Won {
            points: 1,
            kills: 0,
            seconds: 10.,
        }
    }

    #[test]
    fn a_one_versus_one_bracket_halves_each_column_down_to_the_champion() {
        let layout = layout(&run(2, 4), 700., 368.);
        let per_column = |c: usize| {
            layout
                .labels
                .iter()
                .filter(|l| (l.x - c as f32 * 140.).abs() < 0.1)
                .count()
        };
        assert_eq!([0, 1, 2, 3, 4].map(per_column), [16, 8, 4, 2, 1]);
        assert!(
            layout
                .labels
                .iter()
                .all(|l| l.width > 100. && l.center > 0. && l.center < 368.)
        );
        assert_eq!(
            layout
                .labels
                .iter()
                .filter(|l| l.tone == Tone::Player)
                .count(),
            1
        );
        assert_eq!(
            layout
                .labels
                .iter()
                .filter(|l| l.tone == Tone::Pending)
                .count(),
            15
        );
        assert_eq!(layout.lines.len(), (8 + 4 + 2 + 1) * 4);
    }

    #[test]
    fn a_four_bot_bracket_has_three_columns_and_joins_four_to_one() {
        let layout = layout(&run(4, 2), 600., 368.);
        let columns = |x: f32| {
            layout
                .labels
                .iter()
                .filter(|l| (l.x - x).abs() < 0.1)
                .count()
        };
        assert_eq!([columns(0.), columns(200.), columns(400.)], [16, 4, 1]);
        assert_eq!(layout.lines.len(), (4 + 1) * 6);
    }

    #[test]
    fn a_parent_sits_midway_between_its_children() {
        let layout = layout(&run(2, 4), 700., 320.);
        let at = |x: f32| -> Vec<f32> {
            layout
                .labels
                .iter()
                .filter(|l| (l.x - x).abs() < 0.1)
                .map(|l| l.center)
                .collect()
        };
        let (first, second) = (at(0.), at(140.));
        assert_eq!(second[0], (first[0] + first[1]) / 2.);
        assert_eq!(second[7], (first[14] + first[15]) / 2.);
    }

    #[test]
    fn played_rounds_fill_winners_and_dim_the_beaten() {
        let mut run = run(2, 4);
        run.finish_match(win());
        let layout = layout(&run, 700., 368.);
        assert_eq!(
            layout
                .labels
                .iter()
                .filter(|l| l.tone == Tone::Pending)
                .count(),
            4 + 2 + 1
        );
        assert_eq!(
            layout
                .labels
                .iter()
                .filter(|l| l.tone == Tone::Eliminated)
                .count(),
            8
        );
        assert_eq!(
            layout
                .labels
                .iter()
                .filter(|l| l.tone == Tone::Player)
                .count(),
            2
        );
    }

    #[test]
    fn only_the_players_path_is_highlighted() {
        let mut run = run(2, 4);
        let before = layout(&run, 700., 368.);
        assert_eq!(before.lines.iter().filter(|l| l.player).count(), 1);
        run.finish_match(win());
        let after = layout(&run, 700., 368.);
        assert_eq!(after.lines.iter().filter(|l| l.player).count(), 3);
    }
}
