//! Typed view of the season fields in a native team record. Fields without a known meaning stay in
//! `Team::lines` and are never rewritten, so an unedited record encodes to the same bytes.
use crate::{league::SEASON_EVENTS, teams::Team};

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
    /// Every event of the season, played or not. `None` when the record has no schedule yet.
    pub schedule: Option<Vec<usize>>,
    /// The events of the schedule already played, in the order they were played.
    pub completed: Vec<usize>,
    pub opponents: Vec<u32>,
    /// Team points of the latest event only. `points` holds the season's total.
    pub event_points: u32,
    pub points: u32,
    pub kills: u32,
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

/// Earlier builds of this port saved only the events still to play, cleared that list after the
/// ninth, and counted kills on the line of the event points. The original always saves all nine
/// events, and never has a played event without a schedule in a first season.
fn upgrade(stored: &Season) -> Option<Season> {
    let remaining: &[usize] = match &stored.schedule {
        Some(ids) if ids.len() < SEASON_EVENTS && ids.iter().all(|&id| id < SEASON_EVENTS) => ids,
        None if stored.seasons_played == 0 && stored.total_events > 0 => &[],
        _ => return None,
    };
    stored.completed.is_empty().then(|| Season {
        schedule: Some((0..SEASON_EVENTS).collect()),
        completed: (0..SEASON_EVENTS)
            .filter(|id| !remaining.contains(id))
            .collect(),
        event_points: 0,
        kills: stored.event_points,
        ..stored.clone()
    })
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
        let season = self.stored_season()?;
        Some(upgrade(&season).unwrap_or(season))
    }
    /// The first line after the completed events.
    fn schedule_end(&self) -> Option<usize> {
        let flag = FIRST_PRIZE.checked_add(number(self, PRIZE_COUNT)? as usize)?;
        let count = flag + 1 + usize::from(text(self, flag)? == "true");
        (count + 1).checked_add(number(self, count)? as usize)
    }
    fn stored_season(&self) -> Option<Season> {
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
        let count = flag + 1 + usize::from(schedule.is_some());
        let end = self.schedule_end()?;
        let tail = self.lines.len().checked_sub(4)?;
        if tail < end {
            return None;
        }
        let completed = (count + 1..end)
            .map(|at| number(self, at).map(|id| id as usize))
            .collect::<Option<_>>()?;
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
            completed,
            opponents,
            event_points: number(self, tail + 1)?,
            points: number(self, tail + 2)?,
            kills: text(self, tail + 3)?
                .split_whitespace()
                .next()?
                .parse()
                .ok()?,
        })
    }
    /// Rewrites only the fields that differ from the stored record.
    pub fn set_season(&mut self, season: &Season) -> Result<(), String> {
        if self.season().as_ref() == Some(season) {
            return Ok(());
        }
        let current = self.stored_season().ok_or("Unreadable season record")?;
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
            (tail + 1, current.event_points, season.event_points),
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
        if current.kills != season.kills {
            // The original can store two more numbers after the kills.
            let line = &self.lines[tail + 3];
            let rest = line.iter().position(|&b| b == b' ').unwrap_or(line.len());
            let mut kills = season.kills.to_string().into_bytes();
            kills.extend(&line[rest..]);
            self.lines[tail + 3] = kills;
        }
        if (&current.prizes, &current.schedule, &current.completed)
            != (&season.prizes, &season.schedule, &season.completed)
        {
            let end = self.schedule_end().ok_or("Unreadable season record")?;
            let mut segment = vec![season.prizes.len().to_string().into_bytes()];
            segment.extend(season.prizes.iter().cloned());
            segment.push(if season.schedule.is_some() {
                b"true".to_vec()
            } else {
                b"false".to_vec()
            });
            if let Some(schedule) = &season.schedule {
                let mut line = join(schedule);
                line.push(b' ');
                segment.push(line);
            }
            segment.push(season.completed.len().to_string().into_bytes());
            segment.extend(
                season
                    .completed
                    .iter()
                    .map(|id| id.to_string().into_bytes()),
            );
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
        season.completed = vec![4, 0];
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
        season.completed.clear();
        season.seasons_played = 1;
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

    /// Reads the fields after the kill flag in the order of the original's reader (0x4fabf0), which
    /// takes numbers one by one and always expects nine scheduled events.
    fn original_reads(team: &Team) -> (Vec<u32>, Vec<u32>, Vec<u32>, [u32; 3]) {
        let mut lines = team.lines[PRIZE_COUNT..].iter();
        let prizes = std::str::from_utf8(lines.next().unwrap()).unwrap();
        for _ in 0..prizes.parse::<usize>().unwrap() {
            lines.next().unwrap();
        }
        let text: Vec<_> = lines
            .map(|l| String::from_utf8(l.clone()).unwrap())
            .collect();
        let mut words = text.iter().flat_map(|l| l.split_whitespace());
        let scheduled = words.next().unwrap() == "true";
        let mut numbers = words.map(|w| w.parse::<i64>().unwrap());
        let mut take =
            |n: usize| -> Vec<u32> { (0..n).map(|_| numbers.next().unwrap() as u32).collect() };
        let schedule = take(if scheduled { 9 } else { 0 });
        let count = take(1)[0] as usize;
        let completed = take(count);
        assert_eq!(take(1), [u32::MAX], "no event in progress");
        let opponents = take(15);
        let tail = take(3);
        assert!(numbers.next().is_none(), "nothing is left over");
        (schedule, completed, opponents, [tail[0], tail[1], tail[2]])
    }

    #[test]
    fn the_original_reads_back_every_stage_of_a_season() {
        let mut team = Team::empty();
        let mut season = team.season().unwrap();
        let schedule = vec![24, 3, 17, 8, 0, 11, 20, 5, 14];
        season.schedule = Some(schedule.clone());
        season.opponents = (100..115).collect();
        for (played, &event) in schedule.iter().enumerate() {
            season.completed.push(event);
            season.event_points = 30;
            season.points += 30;
            season.kills += 2;
            season.prizes.push(b"UI\\teamhq\\cup.tga".to_vec());
            team.set_season(&season).unwrap();
            assert_eq!(team.season().unwrap(), season);
            let (nine, done, opponents, tail) = original_reads(&team);
            assert_eq!(nine, [24, 3, 17, 8, 0, 11, 20, 5, 14]);
            assert_eq!(done, nine[..=played]);
            assert_eq!(opponents, season.opponents);
            assert_eq!(tail, [30, season.points, season.kills]);
        }
        season.close(crate::league::draw_schedule(25, 9));
        team.set_season(&season).unwrap();
        let (nine, done, opponents, tail) = original_reads(&team);
        assert_eq!(nine.len(), 9);
        assert!(done.is_empty() && opponents.iter().all(|&p| p == 0));
        assert_eq!(tail, [30, 0, 18]);
    }

    #[test]
    fn a_new_schedule_uses_the_line_layout_of_the_original_writer() {
        let mut team = Team::empty();
        let mut season = team.season().unwrap();
        season.schedule = Some(vec![9, 8, 7, 6, 5, 4, 3, 2, 1]);
        season.completed = vec![7, 9];
        team.set_season(&season).unwrap();
        assert_eq!(
            team.lines[PRIZE_COUNT..].join(&b"\n"[..]),
            b"0\ntrue\n9 8 7 6 5 4 3 2 1 \n2\n7\n9\n-1\n0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 \n0\n0\n0"
        );
    }

    #[test]
    fn kills_keep_the_numbers_that_can_follow_them() {
        let mut team = Team::empty();
        let end = team.lines.len() - 1;
        team.lines[end] = b"2 4 -1".to_vec();
        let mut season = team.season().unwrap();
        assert_eq!(season.kills, 2);
        season.kills = 13;
        team.set_season(&season).unwrap();
        assert_eq!(team.lines[end], b"13 4 -1");
    }

    #[test]
    fn a_season_saved_by_an_earlier_build_is_read_as_the_nine_events_it_offered() {
        let mut old = Team::empty();
        old.lines[8] = b"2".to_vec();
        old.lines[FIRST_PRIZE] = b"true".to_vec();
        old.lines.insert(FIRST_PRIZE + 1, b"1 2 4 5 6 7 8".to_vec());
        let tail = old.lines.len() - 4;
        old.lines[tail + 1] = b"5".to_vec();
        let mut season = old.season().unwrap();
        assert_eq!(season.schedule, Some((0..9).collect()));
        assert_eq!(season.completed, [0, 3]);
        assert_eq!((season.kills, season.event_points), (5, 0));

        let mut unedited = old.clone();
        unedited.set_season(&season).unwrap();
        assert_eq!(unedited.lines, old.lines);

        season.completed.push(1);
        season.total_events += 1;
        old.set_season(&season).unwrap();
        assert_eq!(old.season().unwrap(), season);
        assert_eq!(original_reads(&old).1, [0, 3, 1]);
        assert_eq!(original_reads(&old).3, [0, 0, 5]);
    }

    #[test]
    fn a_ninth_event_saved_by_an_earlier_build_leaves_a_season_to_close() {
        let mut old = Team::empty();
        old.lines[8] = b"9".to_vec();
        let season = old.season().unwrap();
        assert_eq!(season.completed.len(), 9);
        old.lines[5] = b"1".to_vec();
        assert_eq!(old.season().unwrap().schedule, None);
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
