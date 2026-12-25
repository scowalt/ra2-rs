//! Geometry of the event bracket, as the original's code at 0x46ad60 builds it: a row of boxes for
//! each round from top to bottom, and connectors from each group to the box of its winner.
use super::run::{Entrant, EventRun, FIELD};
use bevy::math::{Rect, Vec2};

/// Least room between two boxes of the first row, and between two rows.
const GAP: Vec2 = Vec2::new(12., 15.);
/// Thickness of a connector.
const LINE: f32 = 4.;
/// How far a connector reaches above and below its horizontal line.
const REACH: f32 = 13.;

#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub rect: Rect,
    /// Nobody while the match that fills it is still to be played.
    pub entrant: Option<Entrant>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    pub slots: Vec<Slot>,
    pub lines: Vec<Rect>,
    /// The frame around the player's box in the round ahead.
    pub frame: Rect,
}

fn entrants(run: &EventRun, row: usize) -> Vec<Option<Entrant>> {
    let winners = |round: usize| run.rounds.get(round).map(|r| r.winners.clone());
    match row.checked_sub(1) {
        None => run.rounds[0]
            .groups
            .iter()
            .flatten()
            .copied()
            .map(Some)
            .collect(),
        Some(round) => {
            winners(round).unwrap_or_else(|| vec![None; FIELD / run.bots.pow(row as u32)])
        }
    }
}

/// The top row holds the sixteen entrants, each row below it the winners of the round before.
pub fn layout(run: &EventRun, width: f32, height: f32) -> Layout {
    let area = Vec2::new(width, height) - 6.;
    let count = Vec2::new(FIELD as f32, run.total_rounds as f32 + 1.);
    let size = ((area - GAP * count) / count).min_element();
    let gap = (area - size * count) / (count - 1.);
    let first = (area.x - size * count.x - gap.x * (count.x - 1.)) * 0.5 + 4.;
    let mut centers: Vec<f32> = (0..FIELD)
        .map(|i| first + size * 0.5 + i as f32 * (size + gap.x))
        .collect();
    let mut layout = Layout {
        slots: vec![],
        lines: vec![],
        frame: Rect::EMPTY,
    };
    for row in 0..=run.total_rounds {
        let top = 3. + row as f32 * (size + gap.y);
        if row > 0 {
            let middle = top - gap.y * 0.5;
            let line = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::new(x0, y0, x1, y1);
            centers = centers
                .chunks(run.bots)
                .map(|group| {
                    let (left, right) = (group[0], group[group.len() - 1]);
                    let center = (left + right) * 0.5;
                    let (above, below) = (middle - LINE * 0.5, middle + LINE * 0.5);
                    layout.lines.extend([
                        line(left, middle - REACH, left + LINE, below),
                        line(right - LINE, middle - REACH, right, below),
                        line(left, above, right, below),
                        line(
                            center - LINE * 0.5,
                            above,
                            center + LINE * 0.5,
                            middle + REACH,
                        ),
                    ]);
                    center
                })
                .collect();
        }
        for (entrant, &center) in entrants(run, row).into_iter().zip(&centers) {
            let rect =
                Rect::from_center_size(Vec2::new(center, top + size * 0.5), Vec2::splat(size));
            // The player is always first, so the last row that holds the player is the round ahead.
            if entrant == Some(Entrant::Player) {
                layout.frame = rect.inflate(3.);
            }
            layout.slots.push(Slot { rect, entrant });
        }
    }
    layout
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_hq::event::run::MatchResult;

    /// The bracket group of the original window at 800x600.
    const GROUP: [f32; 2] = [760., 387.6];

    fn run(bots: usize, rounds: usize) -> EventRun {
        let ai: Vec<_> = (0..15).map(|t| (t, 0)).collect();
        EventRun::start(0, 0, bots, rounds, &ai, 3).unwrap()
    }
    fn draw(run: &EventRun) -> Layout {
        layout(run, GROUP[0], GROUP[1])
    }
    fn rows(layout: &Layout) -> Vec<usize> {
        let mut rows: Vec<(f32, usize)> = vec![];
        for slot in &layout.slots {
            match rows.last_mut() {
                Some((top, count)) if *top == slot.rect.min.y => *count += 1,
                _ => rows.push((slot.rect.min.y, 1)),
            }
        }
        assert!(rows.is_sorted_by(|a, b| a.0 < b.0), "from top to bottom");
        rows.into_iter().map(|(_, count)| count).collect()
    }
    fn win(run: &mut EventRun) {
        run.finish_match(MatchResult::Won {
            points: 1,
            kills: 0,
            seconds: 10.,
        });
    }

    /// Measured in a picture of the original at 800x600, whose bracket group starts at (20, 130).
    #[test]
    fn the_tree_has_the_places_and_sizes_of_the_original() {
        let layout = draw(&run(2, 4));
        assert_eq!(rows(&layout), [16, 8, 4, 2, 1]);
        let near = |rect: Rect, wanted: [f32; 4]| {
            let [x0, y0, x1, y1] = wanted;
            let wanted = Rect::new(x0, y0, x1, y1);
            let off = (rect.min - wanted.min)
                .abs()
                .max((rect.max - wanted.max).abs());
            assert!(off.max_element() < 1.2, "{rect:?} {wanted:?}");
        };
        let at = |x: f32, y: f32| [x - 20., y - 130., x + 15., y - 95.];
        near(layout.slots[0].rect, at(24., 133.5));
        near(layout.slots[15].rect, at(742., 133.5));
        near(layout.slots[16].rect, at(47., 220.));
        near(layout.slots[30].rect, at(383., 479.5));
        near(layout.frame, [1., 1., 42., 42.]);
        near(layout.lines[0], [21., 51., 25., 66.]);
        near(layout.lines[2], [21., 62., 69., 66.]);
        near(layout.lines[3], [43., 62., 47., 77.]);
        assert_eq!(layout.lines.len(), (8 + 4 + 2 + 1) * 4);
    }

    #[test]
    fn a_four_bot_bracket_joins_four_to_one_and_stays_inside_the_group() {
        let layout = draw(&run(4, 2));
        assert_eq!(rows(&layout), [16, 4, 1]);
        assert_eq!(layout.lines.len(), (4 + 1) * 4);
        let group = Rect::new(0., 0., GROUP[0], GROUP[1]);
        for rect in layout.slots.iter().map(|s| s.rect).chain(layout.lines) {
            assert_eq!(group.union(rect), group, "{rect:?}");
        }
    }

    #[test]
    fn played_rounds_show_their_winners_and_the_frame_follows_the_player() {
        let mut run = run(2, 4);
        let filled = |l: &Layout| l.slots.iter().filter(|s| s.entrant.is_some()).count();
        for (round, filled_slots) in [16, 24, 28, 30].into_iter().enumerate() {
            let layout = draw(&run);
            assert_eq!(filled(&layout), filled_slots);
            let ahead = layout
                .slots
                .iter()
                .rfind(|s| s.entrant == Some(Entrant::Player));
            let ahead = ahead.unwrap().rect;
            assert_eq!(layout.frame, ahead.inflate(3.));
            assert!((ahead.min.y - layout.slots[0].rect.min.y - round as f32 * 86.6).abs() < 0.5);
            win(&mut run);
        }
    }
}
