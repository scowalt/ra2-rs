//! Typed view of the season fields in a native team record. Fields without a known meaning stay in
//! `Team::lines` and are never rewritten, so an unedited record encodes to the same bytes.
use crate::teams::Team;

const IN_EVENT: usize = 4;
const STATS: usize = 5;
const PRIZE_COUNT: usize = 15;
const FIRST_PRIZE: usize = 16;
const OPPONENTS: usize = 15;

#[derive(Clone, Debug, PartialEq)]
pub struct Season {
    pub seasons_played: u32,
    pub current_rank: u32,
    pub best_rank: u32,
    pub total_events: u32,
    pub wins: u32,
    pub losses: u32,
    pub events_won: u32,
    pub highest_score: u32,
    pub fastest_win: f32,
    pub prizes: Vec<Vec<u8>>,
    /// Event IDs remaining this season. `None` when the record has no schedule yet.
    pub schedule: Option<Vec<usize>>,
    pub opponents: Vec<u32>,
    pub kills: u32,
    pub points: u32,
    pub league: usize,
}

fn text(team: &Team, at: usize) -> Option<&str> {
    std::str::from_utf8(team.lines.get(at)?).ok()
}
fn number(team: &Team, at: usize) -> Option<u32> {
    text(team, at)?.trim().parse().ok()
}
fn join<T: ToString>(values: &[T]) -> Vec<u8> {
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(" ")
        .into_bytes()
}

impl Team {
    pub fn robot_in_event(&self) -> Option<usize> {
        text(self, IN_EVENT)?
            .strip_prefix("Robot In Event:")?
            .trim()
            .parse()
            .ok()
    }
    pub fn set_robot_in_event(&mut self, slot: Option<usize>) -> Result<(), String> {
        if slot.is_some_and(|slot| slot >= 6) {
            return Err("A team has six robot slots".into());
        }
        let line = self
            .lines
            .get_mut(IN_EVENT)
            .filter(|l| l.starts_with(b"Robot In Event:"))
            .ok_or("Team record has no Robot In Event line")?;
        *line = format!("Robot In Event: {}", slot.map_or(-1, |slot| slot as i32)).into_bytes();
        Ok(())
    }
    pub fn season(&self) -> Option<Season> {
        let prizes = number(self, PRIZE_COUNT)? as usize;
        let flag = FIRST_PRIZE.checked_add(prizes)?;
        let schedule = if text(self, flag)? == "true" {
            Some(
                text(self, flag + 1)?
                    .split_whitespace()
                    .map(str::parse)
                    .collect::<Result<Vec<_>, _>>()
                    .ok()?,
            )
        } else {
            None
        };
        let end = flag + 1 + usize::from(schedule.is_some());
        let tail = self.lines.len().checked_sub(4)?;
        if tail < end {
            return None;
        }
        let opponents: Vec<u32> = text(self, tail)?
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()
            .ok()?;
        if opponents.len() != OPPONENTS {
            return None;
        }
        Some(Season {
            seasons_played: number(self, STATS)?,
            current_rank: number(self, STATS + 1)?,
            best_rank: number(self, STATS + 2)?,
            total_events: number(self, STATS + 3)?,
            wins: number(self, STATS + 4)?,
            losses: number(self, STATS + 5)?,
            events_won: number(self, STATS + 6)?,
            highest_score: number(self, STATS + 7)?,
            fastest_win: text(self, STATS + 8)?.parse().ok()?,
            prizes: self.lines[FIRST_PRIZE..flag].to_vec(),
            schedule,
            opponents,
            kills: number(self, tail + 1)?,
            points: number(self, tail + 2)?,
            league: text(self, tail + 3)?
                .split_whitespace()
                .next()?
                .parse()
                .ok()?,
        })
    }
    /// Rewrites only the fields that differ from the stored record.
    pub fn set_season(&mut self, season: &Season) -> Result<(), String> {
        let current = self.season().ok_or("Unreadable season record")?;
        if season.opponents.len() != OPPONENTS {
            return Err("A season lists fifteen opponent scores".into());
        }
        if season
            .prizes
            .iter()
            .any(|p| p.iter().any(|&b| b == b'\n' || b == b'\r'))
        {
            return Err("A prize path must not contain line breaks".into());
        }
        let tail = self.lines.len() - 4;
        for (at, old, new) in [
            (STATS, current.seasons_played, season.seasons_played),
            (STATS + 1, current.current_rank, season.current_rank),
            (STATS + 2, current.best_rank, season.best_rank),
            (STATS + 3, current.total_events, season.total_events),
            (STATS + 4, current.wins, season.wins),
            (STATS + 5, current.losses, season.losses),
            (STATS + 6, current.events_won, season.events_won),
            (STATS + 7, current.highest_score, season.highest_score),
            (tail + 1, current.kills, season.kills),
            (tail + 2, current.points, season.points),
        ] {
            if old != new {
                self.lines[at] = new.to_string().into_bytes();
            }
        }
        if current.fastest_win != season.fastest_win {
            if !season.fastest_win.is_finite() {
                return Err("The fastest win must be a finite number".into());
            }
            self.lines[STATS + 8] = season.fastest_win.to_string().into_bytes();
        }
        if current.opponents != season.opponents {
            let trailing_space = self.lines[tail].ends_with(b" ");
            self.lines[tail] = join(&season.opponents);
            if trailing_space {
                self.lines[tail].push(b' ');
            }
        }
        if current.league != season.league {
            self.lines[tail + 3] = season.league.to_string().into_bytes();
        }
        if current.prizes != season.prizes || current.schedule != season.schedule {
            let flag = FIRST_PRIZE + current.prizes.len();
            let end = flag + 1 + usize::from(current.schedule.is_some());
            let mut segment = vec![season.prizes.len().to_string().into_bytes()];
            segment.extend(season.prizes.iter().cloned());
            segment.push(if season.schedule.is_some() {
                b"true".to_vec()
            } else {
                b"false".to_vec()
            });
            if let Some(schedule) = &season.schedule {
                segment.push(join(schedule));
            }
            self.lines.splice(PRIZE_COUNT..end, segment);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::teams::{Teams, decode_opponents};

    fn scheduled() -> Team {
        let mut team = Team::empty();
        team.lines[PRIZE_COUNT] = b"1".to_vec();
        team.lines
            .insert(FIRST_PRIZE, b"UI\\teamhq\\trophy1.tga".to_vec());
        team.lines[FIRST_PRIZE + 1] = b"true".to_vec();
        team.lines
            .insert(FIRST_PRIZE + 2, b"8 7 6 5 4 3 2 1 0".to_vec());
        team
    }

    #[test]
    fn an_untouched_record_survives_a_read_and_write() {
        for team in [Team::empty(), scheduled()] {
            let mut written = team.clone();
            written.set_season(&team.season().unwrap()).unwrap();
            assert_eq!(written.lines, team.lines);
        }
    }

    #[test]
    fn edits_change_only_the_named_lines_and_keep_the_unknown_ones() {
        let team = scheduled();
        let mut season = team.season().unwrap();
        season.total_events += 1;
        season.wins += 3;
        season.fastest_win = 93.5;
        season.kills = 2;
        season.points = 150;
        season
            .prizes
            .push(b"UI\\teamhq\\events\\trophies\\Gold Cup Trophy.tga".to_vec());
        season.schedule = Some(vec![1, 2, 3]);
        let mut edited = team.clone();
        edited.set_season(&season).unwrap();
        assert_eq!(edited.season().unwrap(), season);
        let changed: Vec<_> = (0..edited.lines.len().max(team.lines.len()))
            .filter(|&i| edited.lines.get(i) != team.lines.get(i))
            .collect();
        assert!(changed.contains(&8) && changed.contains(&9) && changed.contains(&13));
        assert_eq!(edited.lines[..5], team.lines[..5]);
        assert_eq!(edited.lines[14], b"true");
        let unknown_tail = |t: &Team| t.lines[t.lines.len() - 6..t.lines.len() - 4].to_vec();
        assert_eq!(unknown_tail(&edited), unknown_tail(&team));
        let mut cleared = edited.clone();
        season.schedule = None;
        season.prizes.clear();
        cleared.set_season(&season).unwrap();
        assert_eq!(cleared.season().unwrap(), season);
        assert_eq!(cleared.lines.len(), Team::empty().lines.len());
    }

    #[test]
    fn opponent_scores_keep_the_trailing_space_of_the_line_they_replace() {
        let mut spaced = Team::empty();
        let mut season = spaced.season().unwrap();
        assert!(spaced.lines[spaced.lines.len() - 4].ends_with(b" "));
        season.opponents[0] = 10;
        season.opponents[14] = 30;
        spaced.set_season(&season).unwrap();
        assert_eq!(
            spaced.lines[spaced.lines.len() - 4],
            b"10 0 0 0 0 0 0 0 0 0 0 0 0 0 30 "
        );
        let mut bare = Team::empty();
        let end = bare.lines.len() - 4;
        bare.lines[end] = b"0 0 0 0 0 0 0 0 0 0 0 0 0 0 0".to_vec();
        bare.set_season(&season).unwrap();
        assert_eq!(bare.lines[end], b"10 0 0 0 0 0 0 0 0 0 0 0 0 0 30");
        assert_eq!(bare.season().unwrap(), season);
    }

    #[test]
    fn robot_in_event_is_a_slot_or_none() {
        let mut team = Team::empty();
        assert_eq!(team.robot_in_event(), None);
        team.set_robot_in_event(Some(3)).unwrap();
        assert_eq!(team.lines[IN_EVENT], b"Robot In Event: 3");
        assert_eq!(team.robot_in_event(), Some(3));
        team.set_robot_in_event(None).unwrap();
        assert_eq!(team.lines[IN_EVENT], b"Robot In Event: -1");
        assert!(team.set_robot_in_event(Some(6)).is_err());
    }

    #[test]
    #[ignore = "requires original native season assets"]
    fn original_records_round_trip_through_the_season_writer() {
        let root = std::env::var_os("RA2_GAME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../RobotArena2")
            });
        let player = std::fs::read(root.join("Teams/Teams.txt")).unwrap();
        let mut db = Teams::decode(&player).unwrap();
        for record in &mut db.records {
            let before = record.lines.clone();
            record.set_season(&record.season().unwrap()).unwrap();
            assert_eq!(record.lines, before);
        }
        assert_eq!(db.encode(), player);
        let ai = std::fs::read(root.join("AI/Teams.txt")).unwrap();
        let records = decode_opponents(&ai);
        assert_eq!(records.len(), 15);
        for (_, mut team) in records {
            let before = team.lines.clone();
            team.set_season(&team.season().unwrap()).unwrap();
            assert_eq!(team.lines, before);
        }
    }
}
