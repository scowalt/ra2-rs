//! Rules of a competition season: standings, its end, the trophy and the league tier.
//! Everything here was read from the original executable, except where a comment says otherwise.
use crate::season::Season;

pub const SEASON_EVENTS: usize = 9;
/// The original adds this path to the prize list as it is, without the `UI\` of event trophies.
pub const GOLDEN_SAWBLADE: &str = r"teamhq\golden_sawblade.tga";

/// The original names three tiers but leaves every team in the first one and saves no tier in
/// Teams.txt. Promotion is this port's rule: each Golden Sawblade moves the team up one tier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum League {
    Amateur,
    SemiProfessional,
    Professional,
}
impl League {
    fn after(titles: usize) -> Self {
        match titles {
            0 => Self::Amateur,
            1 => Self::SemiProfessional,
            _ => Self::Professional,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Amateur => "Amateur",
            Self::SemiProfessional => "Semi-Professional",
            Self::Professional => "Professional",
        }
    }
    pub fn next(self) -> Option<Self> {
        match self {
            Self::Amateur => Some(Self::SemiProfessional),
            Self::SemiProfessional => Some(Self::Professional),
            Self::Professional => None,
        }
    }
}

/// The groups of final places that get their own end-of-season message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    Champion,
    Contender,
    Midfield,
    Backmarker,
    Bottom,
}
impl Finish {
    pub fn of(place: u32) -> Self {
        match place {
            0..=1 => Self::Champion,
            2..=4 => Self::Contender,
            5..=9 => Self::Midfield,
            10..=13 => Self::Backmarker,
            _ => Self::Bottom,
        }
    }
}

/// Place in the league: one more than the number of opponents with more points.
pub fn place(points: u32, opponents: &[u32]) -> u32 {
    opponents.iter().filter(|&&score| score > points).count() as u32 + 1
}

/// SplitMix64: one well-mixed number for each seed.
pub fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

/// Nine different events of a catalogue of `events`, in random order.
pub fn draw_schedule(events: usize, seed: u64) -> Vec<usize> {
    let mut ids: Vec<usize> = (0..events).collect();
    let count = SEASON_EVENTS.min(events);
    for i in 0..count {
        let pick = mix(seed ^ mix(i as u64)) % (events - i) as u64;
        ids.swap(i, i + pick as usize);
    }
    ids.truncate(count);
    ids
}

impl Season {
    pub fn place(&self) -> u32 {
        place(self.points, &self.opponents)
    }
    pub fn league(&self) -> League {
        let titles = self
            .prizes
            .iter()
            .filter(|prize| prize.eq_ignore_ascii_case(GOLDEN_SAWBLADE.as_bytes()))
            .count();
        League::after(titles)
    }
    /// Ends the season on its final standings and starts the next one with `schedule`.
    pub fn close(&mut self, schedule: Vec<usize>) {
        let place = self.place();
        if Finish::of(place) == Finish::Champion {
            self.prizes.push(GOLDEN_SAWBLADE.into());
        }
        // Only final places count, so a first season has no earlier best place to keep.
        self.best_rank = if self.seasons_played > 0 && self.best_rank > 0 {
            self.best_rank.min(place)
        } else {
            place
        };
        self.seasons_played = self.seasons_played.saturating_add(1);
        self.points = 0;
        self.opponents.fill(0);
        self.current_rank = self.place();
        self.completed.clear();
        self.schedule = Some(schedule);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::Team;

    fn played(points: u32, opponents: [u32; 15]) -> Season {
        Season {
            points,
            opponents: opponents.to_vec(),
            schedule: Some((0..9).collect()),
            completed: (0..9).collect(),
            ..Team::empty().season().unwrap()
        }
    }

    #[test]
    fn a_tie_shares_the_better_place() {
        assert_eq!(place(50, &[0, 50, 60, 70]), 3);
        assert_eq!(place(0, &[0; 15]), 1);
        assert_eq!(place(0, &[1; 15]), 16);
    }

    #[test]
    fn final_places_fall_into_the_groups_of_the_original_messages() {
        let groups: Vec<_> = (1..=16).map(Finish::of).collect();
        let count = |f| groups.iter().filter(|&&g| g == f).count();
        assert_eq!(count(Finish::Champion), 1);
        assert_eq!(count(Finish::Contender), 3);
        assert_eq!(count(Finish::Midfield), 5);
        assert_eq!(count(Finish::Backmarker), 4);
        assert_eq!(count(Finish::Bottom), 3);
    }

    #[test]
    fn every_schedule_holds_nine_different_events_from_the_whole_catalogue() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..200 {
            let schedule = draw_schedule(25, seed);
            let unique: std::collections::BTreeSet<_> = schedule.iter().copied().collect();
            assert_eq!((schedule.len(), unique.len()), (9, 9));
            assert!(unique.iter().all(|&id| id < 25));
            seen.extend(unique);
        }
        assert_eq!(seen.len(), 25);
        assert_eq!(draw_schedule(25, 7), draw_schedule(25, 7));
        assert_ne!(draw_schedule(25, 7), draw_schedule(25, 8));
        assert_eq!(draw_schedule(4, 1).len(), 4);
        assert!(draw_schedule(0, 1).is_empty());
    }

    #[test]
    fn first_place_earns_the_golden_sawblade_and_a_promotion() {
        let mut season = played(400, [100; 15]);
        season.close(vec![3, 1, 2]);
        assert_eq!(season.prizes, [GOLDEN_SAWBLADE.as_bytes().to_vec()]);
        assert_eq!(season.league(), League::SemiProfessional);
        assert_eq!((season.seasons_played, season.best_rank), (1, 1));
        assert_eq!((season.points, season.opponents.clone()), (0, vec![0; 15]));
        assert_eq!(season.schedule, Some(vec![3, 1, 2]));
        assert!(season.completed.is_empty());
    }

    #[test]
    fn other_places_earn_no_trophy_and_stay_in_the_tier() {
        let mut season = played(100, [200; 15]);
        season.prizes = vec![br"UI\teamhq\events\trophies\Cup.tga".to_vec()];
        season.close(vec![1]);
        assert_eq!(season.prizes.len(), 1);
        assert_eq!(season.league(), League::Amateur);
        assert_eq!((season.seasons_played, season.best_rank), (1, 16));
    }

    #[test]
    fn two_titles_reach_the_top_tier_and_a_bad_season_does_not_relegate() {
        let mut season = played(400, [100; 15]);
        let mut tiers = vec![season.league()];
        for points in [400, 400, 400, 0] {
            season.points = points;
            season.opponents.fill(100);
            season.close(vec![]);
            tiers.push(season.league());
        }
        assert_eq!(
            tiers,
            [
                League::Amateur,
                League::SemiProfessional,
                League::Professional,
                League::Professional,
                League::Professional
            ]
        );
        assert_eq!(tiers[0].next(), Some(tiers[1]));
        assert_eq!(tiers[2].next(), None);
    }

    #[test]
    fn best_rank_is_the_best_final_place_of_the_seasons_played() {
        let mut season = played(100, [200; 15]);
        season.best_rank = 1;
        season.close(vec![]);
        assert_eq!(
            season.best_rank, 16,
            "no season was finished before this one"
        );
        season.opponents = vec![200, 200, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        season.points = 100;
        season.close(vec![]);
        assert_eq!(season.best_rank, 3);
        season.opponents.fill(200);
        season.close(vec![]);
        assert_eq!(season.best_rank, 3);
    }
}
