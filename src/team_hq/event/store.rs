//! Plain-text sidecar that lets an event be finished later: Teams/Team{id}/Event.txt.
use super::run::{Entrant, EventRun, FIELD, Round, Stage, Tally, round_points};
use arena_core::{
    Vec3,
    repair::{BENCH_SECONDS, PartWear, Wear},
};
use std::path::{Path, PathBuf};

const HEADER: &str = "RA2-RS-EVENT 1";

pub fn path(root: &Path, team: usize) -> PathBuf {
    root.join("Teams")
        .join(format!("Team{team}"))
        .join("Event.txt")
}

fn entrant(e: Entrant) -> String {
    match e {
        Entrant::Player => "P".into(),
        Entrant::Ai { team, bot } => format!("A{team}.{bot}"),
    }
}
fn parse_entrant(token: &str) -> Result<Entrant, String> {
    if token == "P" {
        return Ok(Entrant::Player);
    }
    let (team, bot) = token
        .strip_prefix('A')
        .and_then(|rest| rest.split_once('.'))
        .ok_or("Invalid entrant in the saved event")?;
    Ok(Entrant::Ai {
        team: team
            .parse()
            .map_err(|_| "Invalid team in the saved event")?,
        bot: bot
            .parse()
            .map_err(|_| "Invalid robot in the saved event")?,
    })
}

pub fn encode(run: &EventRun) -> String {
    let stage = match run.stage {
        Stage::Round { round } => format!("round {round}"),
        Stage::Eliminated { round } => format!("eliminated {round}"),
        Stage::Won => "won".into(),
    };
    // `in_match` is always 0. Earlier builds wrote 1 during a match.
    let mut text = format!(
        "{HEADER}\nevent {}\nslot {}\nbots {}\ntotal_rounds {}\nseed {}\nstage {stage}\nin_match 0\nwins {}\nlosses {}\npoints {}\nbest {}\nkills {}\nfastest {}\n",
        run.event,
        run.slot,
        run.bots,
        run.total_rounds,
        run.seed,
        run.tally.wins,
        run.tally.losses,
        run.tally.points,
        run.tally.best_match,
        run.tally.kills,
        run.tally
            .fastest_win
            .map_or("none".into(), |seconds| seconds.to_string()),
    );
    if let Some(seconds) = run.bench {
        text += &format!("bench {seconds}\n");
    }
    for (component, part) in &run.wear.parts {
        text += &format!("part {component} {} {}\n", part.left, part.internal);
    }
    for (vertex, p) in &run.wear.dents {
        text += &format!("dent {vertex} {} {} {}\n", p.x, p.y, p.z);
    }
    for round in &run.rounds {
        text += "round\n";
        for (group, winner) in round.groups.iter().zip(&round.winners) {
            text += &format!(
                "g {} {}\n",
                winner.map_or("-".into(), entrant),
                group
                    .iter()
                    .map(|e| entrant(*e))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
    }
    text
}

/// The numbers of an optional damage line, such as `part 3 0.25 0`.
fn damage_line<const N: usize>(line: &str) -> Result<(usize, [f32; N]), String> {
    let invalid = "Invalid damage in the saved event";
    let mut numbers = line.split(' ').skip(1);
    let index = numbers.next().and_then(|n| n.parse().ok()).ok_or(invalid)?;
    let values: Vec<f32> = numbers
        .map(|n| n.parse().ok().filter(|v: &f32| v.is_finite()))
        .collect::<Option<_>>()
        .ok_or(invalid)?;
    Ok((index, values.try_into().map_err(|_| invalid)?))
}

pub fn decode(text: &str) -> Result<EventRun, String> {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return Err("Unsupported saved event version".into());
    }
    let mut field = |key: &str| -> Result<String, String> {
        lines
            .next()
            .and_then(|l| l.strip_prefix(key))
            .and_then(|l| l.strip_prefix(' '))
            .map(String::from)
            .ok_or_else(|| format!("The saved event lacks its {key}"))
    };
    let number = |value: String, key: &str| {
        value
            .parse::<u64>()
            .map_err(|_| format!("Invalid {key} in the saved event"))
    };
    let event = number(field("event")?, "event")? as usize;
    let slot = number(field("slot")?, "slot")? as usize;
    let bots = number(field("bots")?, "bots")? as usize;
    let total_rounds = number(field("total_rounds")?, "rounds")? as usize;
    let seed = number(field("seed")?, "seed")?;
    let stage = field("stage")?;
    field("in_match")?;
    let tally = Tally {
        wins: number(field("wins")?, "wins")? as u32,
        losses: number(field("losses")?, "losses")? as u32,
        points: number(field("points")?, "points")? as u32,
        best_match: number(field("best")?, "best score")? as u32,
        kills: number(field("kills")?, "kills")? as u32,
        fastest_win: match field("fastest")?.as_str() {
            "none" => None,
            seconds => Some(seconds.parse().map_err(|_| "Invalid fastest win")?),
        },
    };
    let stage = match stage.split_once(' ') {
        Some(("round", n)) => Stage::Round {
            round: n.parse().map_err(|_| "Invalid round")?,
        },
        Some(("eliminated", n)) => Stage::Eliminated {
            round: n.parse().map_err(|_| "Invalid round")?,
        },
        None if stage == "won" => Stage::Won,
        _ => return Err("Invalid stage in the saved event".into()),
    };
    let mut rounds: Vec<Round> = vec![];
    let mut wear = Wear::default();
    let mut bench = None;
    for line in lines {
        match line.split(' ').next() {
            Some("bench") => {
                let (seconds, []) = damage_line(line)?;
                bench = Some(u32::try_from(seconds).map_err(|_| "Invalid repair time")?);
                continue;
            }
            Some("part") => {
                let (component, [left, internal]) = damage_line(line)?;
                wear.parts.insert(component, PartWear { left, internal });
                continue;
            }
            Some("dent") => {
                let (vertex, position) = damage_line(line)?;
                wear.dents.insert(vertex, Vec3::from_array(position));
                continue;
            }
            _ => {}
        }
        if line == "round" {
            rounds.push(Round {
                groups: vec![],
                winners: vec![],
            });
            continue;
        }
        let mut tokens = line
            .strip_prefix("g ")
            .ok_or("Invalid group in the saved event")?
            .split(' ');
        let winner = match tokens.next() {
            Some("-") => None,
            Some(token) => Some(parse_entrant(token)?),
            None => return Err("Invalid group in the saved event".into()),
        };
        let group = tokens.map(parse_entrant).collect::<Result<Vec<_>, _>>()?;
        let round = rounds.last_mut().ok_or("A group precedes its round")?;
        round.groups.push(group);
        round.winners.push(winner);
    }
    let mut run = EventRun {
        event,
        slot,
        bots,
        total_rounds,
        seed,
        rounds,
        stage,
        in_match: false,
        tally,
        wear,
        bench,
    };
    validate(&run)?;
    // A run saved before the original's point values were known holds fewer points for its rounds.
    let rounds_won = run.rounds_won() as u32 * round_points(run.total_rounds);
    run.tally.points = run.tally.points.max(rounds_won);
    Ok(run)
}

fn validate(run: &EventRun) -> Result<(), String> {
    let invalid = || Err("The saved event does not describe a valid bracket".to_string());
    let fills_field = u32::try_from(run.total_rounds)
        .ok()
        .and_then(|rounds| run.bots.checked_pow(rounds))
        == Some(FIELD);
    if run.slot >= 6 || !(2..=4).contains(&run.bots) || !fills_field {
        return invalid();
    }
    let (current, rounds) = match run.stage {
        Stage::Round { round } => match round.checked_add(1) {
            Some(rounds) => (round, rounds),
            None => return invalid(),
        },
        Stage::Eliminated { round } => (round, run.total_rounds),
        Stage::Won => (run.total_rounds - 1, run.total_rounds),
    };
    let fits = |(n, round): (usize, &Round)| {
        round.winners.len() == round.groups.len()
            && run
                .bots
                .checked_pow(n as u32 + 1)
                .and_then(|places| round.groups.len().checked_mul(places))
                == Some(FIELD)
            && round.groups.iter().all(|g| g.len() == run.bots)
            && round.player_group().is_some() == (n <= current)
    };
    if run.rounds.len() != rounds || !run.rounds.iter().enumerate().all(fits) {
        return invalid();
    }
    let between_rounds = matches!(run.stage, Stage::Round { round: 1.. });
    if run
        .bench
        .is_some_and(|seconds| !between_rounds || seconds > BENCH_SECONDS)
        || run.wear.parts.values().any(|part| {
            let share = 0. ..=1.;
            !share.contains(&part.left) || !share.contains(&part.internal)
        })
    {
        return Err("The saved event does not describe a valid repair bench".into());
    }
    Ok(())
}

pub fn load(root: &Path, team: usize) -> Result<Option<EventRun>, String> {
    match std::fs::read_to_string(path(root, team)) {
        Ok(text) => decode(&text).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}
pub fn save(root: &Path, team: usize, run: &EventRun) -> Result<(), String> {
    crate::team_hq::write_atomic(&path(root, team), encode(run).as_bytes())
}
pub fn remove(root: &Path, team: usize) -> Result<(), String> {
    match std::fs::remove_file(path(root, team)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::run::MatchResult;
    use super::*;

    fn started() -> EventRun {
        let ai: Vec<_> = (0..15).map(|t| (t, t % 3)).collect();
        EventRun::start(3, 4, 2, 4, &ai, 77).unwrap()
    }

    #[test]
    fn every_stage_round_trips() {
        let mut run = started();
        assert_eq!(decode(&encode(&run)).unwrap(), run);
        run.finish_match(MatchResult::Won {
            points: 31,
            kills: 1,
            seconds: 87.25,
        });
        assert_eq!(decode(&encode(&run)).unwrap(), run);
        run.finish_match(MatchResult::Lost {
            points: 0,
            kills: 0,
            winner: None,
        });
        let lost = decode(&encode(&run)).unwrap();
        assert_eq!(lost, run);
        assert!(matches!(lost.stage, Stage::Eliminated { .. }));
        let mut champion = started();
        for _ in 0..4 {
            champion.finish_match(MatchResult::Won {
                points: 1,
                kills: 0,
                seconds: 60.,
            });
        }
        assert_eq!(champion.stage, Stage::Won);
        assert_eq!(decode(&encode(&champion)).unwrap(), champion);
    }

    #[test]
    fn a_run_saved_under_the_guessed_points_is_paid_the_original_ones() {
        for (bots, rounds, each) in [(2, 4, 40), (4, 2, 80)] {
            let ai: Vec<_> = (0..15).map(|t| (t, 0)).collect();
            let mut run = EventRun::start(3, 4, bots, rounds, &ai, 77).unwrap();
            run.finish_match(MatchResult::Won {
                points: 610,
                kills: 1,
                seconds: 87.25,
            });
            assert_eq!(decode(&encode(&run)).unwrap().tally.points, each + 3);
            run.tally.points = 10;
            assert_eq!(decode(&encode(&run)).unwrap().tally.points, each);
        }
    }

    #[test]
    fn a_match_that_an_earlier_build_left_open_is_played_again() {
        let text = encode(&started()).replace("in_match 0", "in_match 1");
        assert_eq!(decode(&text).unwrap(), started());
    }

    #[test]
    fn corrupt_or_foreign_files_are_refused() {
        let text = encode(&started());
        assert!(decode("").is_err());
        assert!(decode(&text.replace(HEADER, "RA2-RS-EVENT 2")).is_err());
        assert!(decode(&text.replace("slot 4", "slot 9")).is_err());
        assert!(decode(&text.replace("stage round 0", "stage round 3")).is_err());
        assert!(decode(&text.replacen("g - ", "g Z ", 1)).is_err());
        assert!(decode(&text.replace("bots 2", "bots 3")).is_err());
        assert!(decode(&text.replace("fastest none", "fastest soon")).is_err());
        assert!(decode(&text[..text.len() / 2]).is_err());
    }

    #[test]
    fn damage_and_the_repair_clock_round_trip_exactly() {
        let mut run = started();
        run.finish_match(MatchResult::Won {
            points: 31,
            kills: 1,
            seconds: 87.25,
        });
        run.wear = Wear {
            parts: [(0, 1. / 3., 0.), (2, 0., 0.25), (11, 0.999_999_9, 1.)]
                .map(|(component, left, internal)| (component, PartWear { left, internal }))
                .into(),
            dents: [
                (0, Vec3::new(-0.1, 1e-7, 0.333_333_34)),
                (941, Vec3::new(2.5, -0., 7.)),
            ]
            .into(),
        };
        run.bench = Some(1234);
        assert_eq!(decode(&encode(&run)).unwrap(), run);
        run.bench = None;
        assert_eq!(decode(&encode(&run)).unwrap(), run);
    }

    #[test]
    fn invalid_damage_and_impossible_benches_are_refused() {
        let mut run = started();
        let first = encode(&run);
        run.finish_match(MatchResult::Won {
            points: 0,
            kills: 0,
            seconds: 1.,
        });
        let half = PartWear {
            left: 0.5,
            internal: 0.,
        };
        run.wear.parts.insert(3, half);
        run.wear.dents.insert(4, Vec3::ONE);
        let text = encode(&run);
        assert!(decode(&text).is_ok());
        for (good, bad) in [
            ("bench 1800", "bench 1801"),
            ("bench 1800", "bench -1"),
            ("bench 1800", "bench 1800 1"),
            ("bench 1800", "bench"),
            ("part 3 0.5 0", "part 3 1.5 0"),
            ("part 3 0.5 0", "part 3 -0.5 0"),
            ("part 3 0.5 0", "part 3 0.5 -1"),
            ("part 3 0.5 0", "part 3 NaN 0"),
            ("part 3 0.5 0", "part 3 0.5"),
            ("part 3 0.5 0", "part x 0.5 0"),
            ("dent 4 1 1 1", "dent 4 1 1"),
            ("dent 4 1 1 1", "dent 4 1 inf 1"),
        ] {
            assert!(text.contains(good));
            assert!(decode(&text.replace(good, bad)).is_err(), "{bad}");
        }
        assert!(decode(&first.replace("round\n", "bench 60\nround\n")).is_err());
    }

    #[test]
    fn the_sidecar_is_written_beside_the_teams_robots_and_removed_on_demand() {
        let root = std::env::temp_dir().join(format!("ra2-event-store-{}", std::process::id()));
        let run = started();
        assert_eq!(load(&root, 2).unwrap(), None);
        save(&root, 2, &run).unwrap();
        assert!(root.join("Teams/Team2/Event.txt").is_file());
        assert_eq!(load(&root, 2).unwrap(), Some(run));
        remove(&root, 2).unwrap();
        remove(&root, 2).unwrap();
        assert_eq!(load(&root, 2).unwrap(), None);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rounds_beyond_the_bracket_are_refused_without_overflowing() {
        let text = encode(&started());
        for stage in [
            "round 18446744073709551615",
            "eliminated 18446744073709551615",
            "round 4",
            "round 99",
            "eliminated 4",
        ] {
            let broken = text.replace("stage round 0", &format!("stage {stage}"));
            assert!(decode(&broken).is_err(), "{stage}");
        }
        let truncating = text.replace("total_rounds 4", "total_rounds 4294967300");
        assert!(decode(&truncating).is_err());
    }
}
