//! The event list in its two sizes. The original ships Events.txt, whose larger events put four
//! robots in a match, and Events_2Player.txt, which plays the same events two robots at a time
//! over more rounds. The Event Size option picks the list a newly entered event is taken from.
use super::{
    run::{EventRun, FIELD},
    spec::{EventSpec, parse},
};
use bevy::prelude::warn;
use std::path::Path;

#[derive(Default)]
pub struct EventCatalogue {
    four: Vec<EventSpec>,
    /// Holds the same events as `four`, in the same places.
    two: Vec<EventSpec>,
}

fn fits(spec: &EventSpec) -> bool {
    spec.bots.checked_pow(spec.rounds as u32) == Some(FIELD)
}

impl EventCatalogue {
    /// An event keeps its four-robot form when the two-robot list lacks it, names another event
    /// there because a mod changed only one of the files, or gives it rounds that do not fit the
    /// field. So an ID always means the same event, and the option never makes one unplayable.
    pub fn new(four: Vec<EventSpec>, two: &[EventSpec]) -> Self {
        let two = four
            .iter()
            .map(|event| {
                two.get(event.id)
                    .filter(|small| small.name == event.name && fits(small))
                    .unwrap_or(event)
                    .clone()
            })
            .collect();
        Self { four, two }
    }

    pub fn load(root: &Path) -> Self {
        let read = |file: &str| {
            std::fs::read(root.join(file))
                .map_err(|e| e.to_string())
                .and_then(|bytes| parse(&bytes))
                .inspect_err(|e| warn!("Native event catalogue {file}: {e}"))
                .unwrap_or_default()
        };
        Self::new(read("Events.txt"), &read("Events_2Player.txt"))
    }

    pub fn len(&self) -> usize {
        self.four.len()
    }

    /// The event as the calendar shows it: its name, artwork and arena do not depend on the size.
    pub fn get(&self, id: usize) -> Option<&EventSpec> {
        self.four.get(id)
    }

    /// The form of an event that a team entering it now plays.
    pub fn offered(&self, id: usize, event_size: usize) -> Option<&EventSpec> {
        if event_size == 2 {
            self.two.get(id)
        } else {
            self.four.get(id)
        }
    }

    /// The form a run was entered in, whatever the option says now.
    pub fn of_run(&self, run: &EventRun) -> Option<&EventSpec> {
        [&self.four, &self.two]
            .into_iter()
            .filter_map(|events| events.get(run.event))
            .find(|spec| (spec.bots, spec.rounds) == (run.bots, run.total_rounds))
            .or_else(|| self.get(run.event))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team_hq::event::spec::MatchType;

    fn event(id: usize, name: &str, rounds: usize, bots: usize) -> String {
        format!(
            "{id}\n{name}\nAbout\n{rounds}\n{}UI\\t.tga\nUI\\e.bmp\nBox\nArenas\\box\\b.bmp\n{bots}\n1\n0\n",
            (0..=rounds)
                .map(|n| format!("m.gmf\n{bots} robots, {n} won\n"))
                .collect::<String>()
        )
    }
    fn specs(events: &[(&str, usize, usize)]) -> Vec<EventSpec> {
        let text: String = events
            .iter()
            .enumerate()
            .map(|(id, &(name, rounds, bots))| event(id, name, rounds, bots))
            .collect();
        parse(text.as_bytes()).unwrap()
    }
    fn shape(spec: Option<&EventSpec>) -> (usize, usize) {
        spec.map(|s| (s.bots, s.rounds)).unwrap()
    }
    fn entered(spec: &EventSpec) -> EventRun {
        let ai: Vec<_> = (0..15).map(|team| (team, 0)).collect();
        EventRun::start(spec.id, 0, spec.bots, spec.rounds, &ai, 7).unwrap()
    }

    #[test]
    fn the_event_size_picks_the_form_of_a_new_event_and_a_run_keeps_its_own() {
        let events = EventCatalogue::new(
            specs(&[("Duel", 4, 2), ("Rumble", 2, 4)]),
            &specs(&[("Duel", 4, 2), ("Rumble", 4, 2)]),
        );
        assert_eq!(shape(events.offered(0, 4)), (2, 4));
        assert_eq!(shape(events.offered(0, 2)), (2, 4));
        assert_eq!(shape(events.offered(1, 4)), (4, 2));
        assert_eq!(shape(events.offered(1, 2)), (2, 4));
        for size in [2, 4] {
            let spec = events.offered(1, size).unwrap();
            let kept = events.of_run(&entered(spec)).unwrap();
            assert_eq!((kept.bots, kept.rounds), (spec.bots, spec.rounds));
            assert_eq!(kept.prize(1).text, format!("{size} robots, 1 won"));
        }
        assert!(events.offered(2, 2).is_none() && events.get(2).is_none());
    }

    #[test]
    fn an_event_without_a_two_robot_form_keeps_four_robots() {
        let four = specs(&[("Rumble", 2, 4), ("Modded Rumble", 2, 4)]);
        let missing = EventCatalogue::new(four.clone(), &[]);
        let renamed = EventCatalogue::new(four, &specs(&[("Rumble", 4, 2), ("Rumble Two", 4, 2)]));
        assert_eq!(shape(missing.offered(0, 2)), (4, 2));
        assert_eq!(shape(missing.offered(1, 2)), (4, 2));
        assert_eq!(shape(renamed.offered(0, 2)), (2, 4));
        assert_eq!(shape(renamed.offered(1, 2)), (4, 2));
        let unfit = EventCatalogue::new(specs(&[("Rumble", 2, 4)]), &specs(&[("Rumble", 3, 2)]));
        assert_eq!(shape(unfit.offered(0, 2)), (4, 2));
        assert_eq!(missing.len(), 2);
    }

    #[test]
    fn a_missing_two_robot_file_falls_back_to_events_txt() {
        let root = std::env::temp_dir().join(format!("ra2-event-size-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("Events.txt"), event(0, "Rumble", 2, 4)).unwrap();
        assert_eq!(
            shape(EventCatalogue::load(&root).offered(0, 2)),
            (4, 2),
            "without the file"
        );
        std::fs::write(root.join("Events_2Player.txt"), "0\nRumble\n").unwrap();
        assert_eq!(
            shape(EventCatalogue::load(&root).offered(0, 2)),
            (4, 2),
            "with a truncated file"
        );
        std::fs::write(root.join("Events_2Player.txt"), event(0, "Rumble", 4, 2)).unwrap();
        assert_eq!(shape(EventCatalogue::load(&root).offered(0, 2)), (2, 4));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[ignore = "requires original native season assets"]
    fn the_original_lists_hold_the_same_events_in_two_sizes() {
        let events = EventCatalogue::load(&crate::test_assets::game_dir());
        assert_eq!(events.len(), 25);
        let mut resized = vec![];
        for id in 0..events.len() {
            let four = events.offered(id, 4).unwrap();
            let two = events.offered(id, 2).unwrap();
            assert_eq!((two.bots, two.rounds), (2, 4), "{}", two.name);
            assert_eq!(
                (&two.name, &two.preview, &two.arena, &two.trophy),
                (&four.name, &four.preview, &four.arena, &four.trophy)
            );
            assert_eq!(two.match_type, four.match_type);
            assert_eq!(two.prizes.len(), 5);
            if four.bots == 4 {
                assert_eq!(four.rounds, 2);
                resized.push(id);
            } else {
                assert_eq!(two.prizes, four.prizes);
            }
            for spec in [four, two] {
                let kept = events.of_run(&entered(spec)).unwrap();
                assert_eq!(kept.prizes, spec.prizes, "{}", spec.name);
            }
        }
        assert_eq!(resized, [2, 3, 5, 10, 13, 15, 16, 19, 21, 22, 23]);
        assert_eq!(
            events.offered(3, 2).unwrap().match_type,
            MatchType::KingOfHill
        );
    }
}
