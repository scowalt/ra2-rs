//! Moves a competition event between Team HQ, the shared match runtime and Teams.txt.
use super::{
    run::{Entrant, EventRun, MatchResult},
    season_end::Ceremony,
    settle::{self, Availability},
    spec::{EventSpec, Prize},
    store,
};
use crate::{
    battle::{self, Phase, Session},
    content::{arenas::Arena, robots::Entry},
    frontend::{Navigation, Page},
    team_hq::{Dialog, Headquarters, data::NativeData, robot_path},
};
use arena_core::{match_rules::Mode, repair::Repair, robot::RobotDefinition};
use bevy::prelude::*;
use ra2_formats::teams::Team;
use std::path::{Path, PathBuf};

pub const EVENT_MINUTES: u32 = 5;

pub struct Finished {
    pub run: EventRun,
    pub event: usize,
    pub team: String,
    pub robot: String,
    pub prize: Prize,
}

struct Exhibition {
    arena: usize,
    mode: Mode,
    selected: [Option<usize>; 4],
    minutes: u32,
    weight: Option<u32>,
    hazards: bool,
    started: bool,
}

#[derive(Resource, Default)]
pub struct Event {
    pub team: usize,
    pub run: Option<EventRun>,
    pub finished: Option<Finished>,
    pub ceremony: Option<Ceremony>,
    pub forfeiting: bool,
    /// The run holds something that its file does not. A won round is one until the bench closes.
    pub unsaved: bool,
    pub help: bool,
    /// The row picked on the repair bench. It stays when a repair takes its part off the list.
    pub row: usize,
    pub message: Option<String>,
    pub revision: u64,
    exhibition: Option<Exhibition>,
}
impl Event {
    pub fn show(&mut self, team: usize, run: EventRun) {
        *self = Self {
            team,
            run: Some(run),
            revision: self.revision + 1,
            ..Self::default()
        };
    }
    pub fn end_season(&mut self, team: usize) {
        *self = Self {
            team,
            ceremony: Some(Ceremony::Standings),
            revision: self.revision + 1,
            ..Self::default()
        };
    }
    pub fn touch(&mut self) {
        self.revision += 1;
    }
    /// The repair in the picked row, or in the last one when the list has become shorter.
    pub fn picked(&self) -> Option<Repair> {
        let repairs = self.run.as_ref()?.wear.repairs();
        repairs.get(self.row).or(repairs.last()).copied()
    }
}

/// The saved run of a team, when its robot is marked in the event and the event is still on the
/// team's calendar. A run the calendar no longer offers could not be resumed or left, so it is
/// ignored and the robot stays free.
pub fn active_run(root: &Path, team: usize, record: &Team, catalogue: usize) -> Option<EventRun> {
    let run = store::load(root, team)
        .inspect_err(|e| warn!("Saved event for team {team}: {e}"))
        .ok()
        .flatten()
        .filter(|run| record.robot_in_event() == Some(run.slot))?;
    let offered =
        settle::calendar(&record.season()?, catalogue).contains(&(run.event, Availability::Open));
    if !offered {
        warn!(
            "Saved event {} of team {team} is not on its calendar; ignoring it",
            run.event
        );
    }
    offered.then_some(run)
}

pub fn robot(root: &Path, team: usize, slot: usize) -> Result<RobotDefinition, String> {
    std::fs::read(robot_path(root, team, slot))
        .map_err(|e| e.to_string())
        .and_then(|bytes| ra2_formats::bot::decode(&bytes))
}

pub fn robot_name(root: &Path, team: usize, slot: usize) -> String {
    robot(root, team, slot)
        .map(|robot| robot.name)
        .unwrap_or_default()
}

fn ai_path(root: &Path, team: usize, slot: usize) -> PathBuf {
    root.join("AI").join(format!("Team{team}/Bot{slot}.bot"))
}

/// Each AI team sends the robot of the player's weight class, else its first robot.
fn ai_bots(
    data: &NativeData,
    library: &[Entry],
    root: &Path,
    weight: u32,
) -> Result<Vec<(usize, usize)>, String> {
    data.opponent_ids
        .iter()
        .zip(&data.opponents)
        .map(|(&id, team)| {
            let robots: Vec<_> = team
                .robots()
                .into_iter()
                .filter_map(|slot| {
                    let path = ai_path(root, id, slot);
                    library
                        .iter()
                        .find(|e| e.path == path)
                        .map(|e| (slot, e.robot.weight_class))
                })
                .collect();
            robots
                .iter()
                .find(|(_, class)| *class == weight)
                .or(robots.first())
                .map(|(slot, _)| (id, *slot))
                .ok_or_else(|| format!("{} has no playable robot", team.name()))
        })
        .collect()
}

pub fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}

pub fn enter(
    hq: &mut Headquarters,
    data: &NativeData,
    event_size: usize,
    session: &Session,
    event: &mut Event,
    nav: &mut Navigation,
) -> Result<(), String> {
    let Some(Dialog::Event(id)) = hq.dialog else {
        return Ok(());
    };
    let spec = data
        .events
        .offered(id, event_size)
        .ok_or("Unknown competition event")?;
    let team = hq.team()?;
    let record = &hq.teams.records[team];
    if !hq.slot_selected || !record.robots().contains(&hq.slot) {
        return Err("Select a robot to enter this event".into());
    }
    if hq.active_event(team).is_some() {
        return Err("Finish or forfeit your current event first".into());
    }
    let season = record
        .season()
        .ok_or("This team's season record cannot be read")?;
    let calendar = settle::calendar(&season, data.events.len());
    if !calendar.contains(&(id, Availability::Open)) {
        return Err("This event is not on your schedule".into());
    }
    let robot = robot(&hq.root, team, hq.slot)?;
    let ai = ai_bots(data, &session.library, &hq.root, robot.weight_class)?;
    let run = EventRun::start(id, hq.slot, spec.bots, spec.rounds, &ai, seed())?;
    let mut db = hq.teams.clone();
    db.records[team].set_robot_in_event(Some(hq.slot))?;
    store::save(&hq.root, team, &run)?;
    if let Err(error) = hq.persist(db) {
        let _ = store::remove(&hq.root, team);
        return Err(error);
    }
    event.show(team, run);
    hq.dialog = None;
    nav.page = Page::Event;
    Ok(())
}

pub fn open_cell(
    hq: &mut Headquarters,
    data: &NativeData,
    id: usize,
    event: &mut Event,
    nav: &mut Navigation,
) -> Result<(), String> {
    let team = hq.team()?;
    if event.unsaved && event.team == team && event.run.as_ref().is_some_and(|run| run.event == id)
    {
        nav.page = Page::Event;
        return Ok(());
    }
    let record = &hq.teams.records[team];
    if let Some(run) = hq.active_event(team) {
        if run.event != id {
            return Err("Finish or forfeit your current event first".into());
        }
        event.show(team, run);
        nav.page = Page::Event;
        return Ok(());
    }
    let season = record
        .season()
        .ok_or("This team's season record cannot be read")?;
    match settle::calendar(&season, data.events.len())
        .into_iter()
        .find(|(event, _)| *event == id)
    {
        Some((_, Availability::Open)) => {
            hq.slot_selected = false;
            hq.dialog = Some(Dialog::Event(id));
            Ok(())
        }
        Some((_, Availability::Completed)) => Err("You have already completed this event".into()),
        None => Err("This event is not on your schedule".into()),
    }
}

/// Settles a run whose last match is played, after the match results or when an earlier settlement
/// failed.
pub fn arrive(hq: &mut Headquarters, data: &NativeData, event: &mut Event) -> Result<(), String> {
    if !event.run.as_ref().is_some_and(|run| run.finished()) {
        return Ok(());
    }
    event.touch();
    save_or_settle(hq, data, event)
}

/// Leaving the page must not strand a result that exists only in memory. An open bench is saved
/// with its clock, so it opens again where it was (original 0x4d71a0).
pub fn leave(hq: &mut Headquarters, data: &NativeData, event: &mut Event) -> Result<(), String> {
    if event.unsaved || event.run.as_ref().is_some_and(|run| run.finished()) {
        save_or_settle(hq, data, event)
    } else {
        Ok(())
    }
}

/// Closing the program during an event match loses it, like End Match, and the loss is settled
/// before the program is gone. A game that is killed never comes here and replays the round.
pub fn quit(
    hq: &mut Headquarters,
    data: &NativeData,
    event: &mut Event,
    session: &mut Session,
) -> Result<(), String> {
    let playing = event.run.as_ref().is_some_and(|run| run.in_match);
    if playing && session.after_match == Page::Event {
        session.concede();
        capture(event, session);
    }
    leave(hq, data, event)
}

/// The applied result reaches the sidecar before Teams.txt is written, so a failed settlement is
/// retried from a finished run, also after the game restarts.
pub fn save_or_settle(
    hq: &mut Headquarters,
    data: &NativeData,
    event: &mut Event,
) -> Result<(), String> {
    let Some(run) = &event.run else {
        return Ok(());
    };
    let saved = store::save(&hq.root, event.team, run);
    event.unsaved = saved.is_err();
    if !run.finished() {
        return saved;
    }
    let run = run.clone();
    let spec = data
        .events
        .of_run(&run)
        .ok_or("Unknown competition event")?;
    let mut db = hq.teams.clone();
    let record = &mut db.records[event.team];
    let mut season = record
        .season()
        .ok_or("This team's season record cannot be read")?;
    settle::settle(&mut season, spec, &run, &data.opponent_ids);
    record.set_season(&season)?;
    record.set_robot_in_event(None)?;
    let team = record.name();
    hq.persist(db)?;
    let _ = store::remove(&hq.root, event.team);
    event.finished = Some(Finished {
        event: run.event,
        team,
        robot: robot_name(&hq.root, event.team, run.slot),
        prize: spec.prize(run.rounds_won()).clone(),
        run,
    });
    event.run = None;
    event.forfeiting = false;
    event.unsaved = false;
    event.touch();
    Ok(())
}

pub fn find_arena(arenas: &[Arena], spec: &EventSpec) -> Option<usize> {
    let preview = ra2_formats::components::normalize(&spec.arena_preview);
    arenas
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(&spec.arena))
        .or_else(|| {
            arenas
                .iter()
                .position(|a| ra2_formats::components::normalize(&a.preview) == preview)
        })
}

fn library_index(library: &[Entry], path: &Path) -> Result<usize, String> {
    library
        .iter()
        .position(|e| e.path == path)
        .ok_or_else(|| format!("{} is not a playable robot", path.display()))
}

pub fn play(
    event: &mut Event,
    hq: &Headquarters,
    data: &NativeData,
    session: &mut Session,
    options: &crate::Options,
    catalog: &crate::editor::catalog::Catalog,
    assets: &mut crate::legacy_ui::assets::LegacyAssets,
) -> Result<(), String> {
    let team = event.team;
    let run = event.run.as_ref().ok_or("No event is in progress")?;
    let spec: &EventSpec = data.events.of_run(run).ok_or("Unknown competition event")?;
    battle::refresh_library(session, options, catalog, assets);
    let mode = spec.match_type.mode(run.bots);
    let arena = find_arena(&session.arenas, spec)
        .filter(|&i| session.arenas[i].modes.contains(&mode))
        .ok_or_else(|| format!("{} cannot host this event", spec.arena))?;
    let mut selected = [None; 4];
    selected[0] = Some(library_index(
        &session.library,
        &robot_path(&hq.root, team, run.slot),
    )?);
    for (slot, opponent) in run.opponents().into_iter().enumerate() {
        let Entrant::Ai { team, bot } = opponent else {
            continue;
        };
        selected[slot + 1] = Some(library_index(
            &session.library,
            &ai_path(&hq.root, team, bot),
        )?);
    }
    let saved = Exhibition {
        arena: session.arena,
        mode: session.mode,
        selected: session.selected,
        minutes: session.minutes,
        weight: session.weight,
        hazards: session.hazards,
        started: false,
    };
    let run = event.run.as_mut().ok_or("No event is in progress")?;
    run.begin_match()?;
    let wear = run.wear.clone();
    event.exhibition.get_or_insert(saved);
    session.network = false;
    session.authority = true;
    session.local_slot = Some(0);
    session.net_waiting = false;
    session.net_paused = false;
    session.arena = arena;
    session.mode = mode;
    session.selected = selected;
    session.wear = wear;
    session.minutes = EVENT_MINUTES;
    session.weight = None;
    session.hazards = true;
    session.error = None;
    session.after_match = Page::Event;
    session.start = true;
    session.revision += 1;
    event.touch();
    Ok(())
}

/// Reads who won from the finished match so the bracket advances even if the player leaves the
/// results. Nothing is written yet. Until the player leaves the match results, or closes the bench after a
/// win, a killed game goes back to the start of the round.
pub fn capture(event: &mut Event, session: &Session) {
    let (Some(run), Phase::Finished(winner)) = (
        event.run.as_mut().filter(|run| run.in_match),
        &session.phase,
    ) else {
        return;
    };
    let points = session.score[0].max(0.) as u32;
    run.finish_match(match *winner {
        None => MatchResult::Draw,
        Some(0) => MatchResult::Won {
            points,
            kills: (1..session.mode.slots())
                .filter(|&i| session.eliminated[i] && !session.winners[i])
                .count() as u32,
            seconds: (session.minutes as f32 * 60. - session.remaining).max(0.),
        },
        Some(slot) => MatchResult::Lost {
            points,
            kills: 0,
            winner: Some(slot - 1),
        },
    });
    // A drawn round is replayed as if it never happened, so only a won one leaves its damage.
    if run.bench.is_some()
        && let Some(robot) = session.robots.iter().find(|robot| robot.id == 1)
    {
        run.wear = robot.worn();
    }
    event.row = 0;
    event.unsaved = true;
    event.touch();
}

pub fn repair(event: &mut Event) {
    let picked = event.picked();
    if let (Some(repair), Some(run)) = (picked, event.run.as_mut()) {
        run.repair(repair.component);
        event.unsaved = true;
    }
}

pub fn finish_repairs(
    hq: &mut Headquarters,
    data: &NativeData,
    event: &mut Event,
) -> Result<(), String> {
    event.run.as_mut().ok_or("No event is in progress")?.bench = None;
    save_or_settle(hq, data, event)
}

/// The Exhibition setup the match borrowed comes back once the match scene is left.
pub fn restore(event: &mut Event, session: &mut Session, nav: &Navigation) {
    let Some(saved) = event.exhibition.as_mut() else {
        return;
    };
    if session.start {
        return;
    }
    if !saved.started {
        saved.started = true;
        return;
    }
    if matches!(
        nav.page,
        Page::Match | Page::Results | Page::Pause | Page::Settings
    ) {
        return;
    }
    let Some(saved) = event.exhibition.take() else {
        return;
    };
    session.arena = saved.arena;
    session.mode = saved.mode;
    session.selected = saved.selected;
    session.minutes = saved.minutes;
    session.weight = saved.weight;
    session.hazards = saved.hazards;
    session.after_match = Page::Exhibition;
    session.revision += 1;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::team_hq::{
        event::{catalogue::EventCatalogue, run::Stage, spec},
        write_atomic,
    };
    use ra2_formats::teams::Teams;

    pub struct Sandbox(pub PathBuf);
    impl Sandbox {
        pub fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("ra2-flow-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("Teams/Team0")).unwrap();
            let body = Teams::default().encode();
            let mut bytes = b"0 \r\n".to_vec();
            bytes.extend(&body[2..]);
            write_atomic(&root.join("Teams/Teams.txt"), &bytes).unwrap();
            Self(root)
        }
        pub fn hq(&self, catalogue: usize) -> Headquarters {
            let bytes = std::fs::read(self.0.join("Teams/Teams.txt")).unwrap();
            Headquarters {
                root: self.0.clone(),
                teams: Teams::decode(&bytes).unwrap(),
                selected: Some(0),
                slot: 0,
                slot_selected: true,
                tab: 2,
                dialog: None,
                logo: String::new(),
                revision: 0,
                catalogue,
            }
        }
        pub fn block(&self, path: &str) {
            std::fs::create_dir_all(self.0.join(path)).unwrap();
        }
        pub fn unblock(&self, path: &str) {
            std::fs::remove_dir_all(self.0.join(path)).unwrap();
        }
        /// The run in progress as the next start of the game reads it.
        pub fn saved_run(&self) -> EventRun {
            store::load(&self.0, 0).unwrap().unwrap()
        }
        pub fn season(&self) -> ra2_formats::season::Season {
            self.hq(9).teams.records[0].season().unwrap()
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn events_text(count: usize, rounds: usize, bots: usize) -> String {
        let prizes: String = (0..=rounds)
            .map(|won| format!("m.gmf\n{won}/{rounds}\n"))
            .collect();
        (0..count)
            .map(|id| format!(
                "{id}\nEvent {id}\n<text font fg_mcn14>About</text>\n{rounds}\n{prizes}UI\\t.tga\nUI\\e.bmp\nBox\nArenas\\box\\b.bmp\n{bots}\n1\n0\n"
            ))
            .collect()
    }
    fn events(count: usize, rounds: usize, bots: usize) -> Vec<EventSpec> {
        spec::parse(events_text(count, rounds, bots).as_bytes()).unwrap()
    }
    pub fn data(count: usize) -> NativeData {
        NativeData {
            opponents: (0..15).map(|_| Team::empty()).collect(),
            opponent_ids: (0..15).collect(),
            events: EventCatalogue::new(events(count, 2, 4), &events(count, 4, 2)),
        }
    }
    pub fn enter_event(hq: &mut Headquarters, id: usize) -> Event {
        enter_sized(hq, id, 2, 4)
    }
    pub fn enter_sized(hq: &mut Headquarters, id: usize, bots: usize, rounds: usize) -> Event {
        let ai: Vec<_> = (0..15).map(|t| (t, 0)).collect();
        let run = EventRun::start(id, 0, bots, rounds, &ai, 21).unwrap();
        let mut db = hq.teams.clone();
        db.records[0].set_robot_in_event(Some(0)).unwrap();
        store::save(&hq.root, 0, &run).unwrap();
        hq.persist(db).unwrap();
        let mut event = Event::default();
        event.show(0, run);
        event
    }
    fn win() -> MatchResult {
        MatchResult::Won {
            points: 10,
            kills: 1,
            seconds: 60.,
        }
    }
    pub fn play_round(
        hq: &mut Headquarters,
        data: &NativeData,
        event: &mut Event,
    ) -> Result<(), String> {
        let run = event.run.as_mut().unwrap();
        run.begin_match().unwrap();
        run.finish_match(win());
        save_or_settle(hq, data, event)
    }
    fn nav() -> Navigation {
        Navigation {
            page: Page::TeamHQ,
            back: Page::Main,
        }
    }

    #[test]
    fn a_won_final_survives_a_failed_teams_write_and_settles_after_a_restart() {
        let sandbox = Sandbox::new("final");
        let data = data(9);
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        for _ in 0..3 {
            play_round(&mut hq, &data, &mut event).unwrap();
        }
        sandbox.block("Teams/Teams.tmp");
        assert!(play_round(&mut hq, &data, &mut event).is_err());
        let saved = store::load(&sandbox.0, 0).unwrap().unwrap();
        assert_eq!((saved.stage, saved.in_match), (Stage::Won, false));
        assert_eq!(sandbox.season().total_events, 0);

        sandbox.unblock("Teams/Teams.tmp");
        let mut hq = sandbox.hq(9);
        let run = hq.active_event(0).expect("the finished run is still saved");
        let mut reopened = Event::default();
        reopened.show(0, run);
        arrive(&mut hq, &data, &mut reopened).unwrap();
        let done = reopened.finished.as_ref().unwrap();
        assert_eq!(done.run.stage, Stage::Won);
        let season = sandbox.season();
        assert_eq!(
            (
                season.total_events,
                season.wins,
                season.losses,
                season.events_won
            ),
            (1, 4, 0, 1)
        );
        assert_eq!(season.prizes.len(), 1);
        assert_eq!(sandbox.hq(9).teams.records[0].robot_in_event(), None);
        assert!(!store::path(&sandbox.0, 0).exists());
    }

    fn direct<const N: usize>(
        left: [(usize, f32); N],
    ) -> std::collections::BTreeMap<usize, arena_core::repair::PartWear> {
        left.map(|(component, left)| {
            let internal = 0.;
            (component, arena_core::repair::PartWear { left, internal })
        })
        .into()
    }
    /// Plays a match to its results window.
    fn fight(event: &mut Event, winner: Option<usize>, left: &[f32]) {
        event.run.as_mut().unwrap().begin_match().unwrap();
        let mut robot =
            crate::gameplay::RobotInstance::new(1, Entity::PLACEHOLDER, Default::default());
        robot.damage.health.parts = left
            .iter()
            .map(|share| {
                let mut part = arena_core::health::PartHealth::new(400., true);
                part.current *= share;
                part
            })
            .collect();
        let session = Session {
            phase: Phase::Finished(winner),
            robots: vec![robot],
            ..default()
        };
        capture(event, &session);
    }
    /// The event as the next start of the game finds it after a crash.
    fn killed(hq: &mut Headquarters, data: &NativeData) -> Event {
        let mut event = Event::default();
        event.show(0, hq.active_event(0).unwrap());
        arrive(hq, data, &mut event).unwrap();
        event
    }

    #[test]
    fn a_won_round_and_its_repairs_are_saved_when_the_bench_closes() {
        let sandbox = Sandbox::new("repairs");
        let data = data(9);
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        let start = event.run.clone();
        let file = || std::fs::read(store::path(&sandbox.0, 0)).unwrap();
        let entered = file();

        fight(&mut event, Some(0), &[0.5, 0., 1., 0.25]);
        arrive(&mut hq, &data, &mut event).unwrap();
        let run = event.run.as_ref().unwrap();
        assert_eq!(run.bench, Some(1800));
        assert_eq!(run.wear.parts, direct([(0, 0.5), (1, 0.), (3, 0.25)]));
        assert_eq!(event.picked().unwrap().component, 1);
        repair(&mut event);
        assert_eq!(file(), entered);
        assert_eq!(killed(&mut hq, &data).run, start);

        // Main Menu saves the open bench with its clock.
        leave(&mut hq, &data, &mut event).unwrap();
        let mut event = killed(&mut hq, &data);
        assert_eq!(event.run.as_ref().unwrap().bench, Some(600));
        event.row = 1;
        assert_eq!(event.picked().unwrap().component, 3);
        repair(&mut event);
        assert_eq!(event.run.as_ref().unwrap().bench, Some(600));

        finish_repairs(&mut hq, &data, &mut event).unwrap();
        let mut event = killed(&mut hq, &data);
        let run = event.run.as_ref().unwrap();
        assert_eq!((run.stage, run.bench), (Stage::Round { round: 1 }, None));
        assert_eq!(run.wear.parts, direct([(0, 0.5), (3, 0.25)]));

        // A drawn round is replayed with the damage the robot entered it with.
        fight(&mut event, None, &[0.1, 0., 0., 0.]);
        arrive(&mut hq, &data, &mut event).unwrap();
        let run = event.run.as_ref().unwrap();
        assert_eq!((run.stage, run.bench), (Stage::Round { round: 1 }, None));
        assert_eq!(run.wear.parts, direct([(0, 0.5), (3, 0.25)]));
    }

    #[test]
    fn a_game_killed_in_a_match_or_on_its_results_replays_the_round() {
        let sandbox = Sandbox::new("killed");
        let data = data(9);
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        let start = event.run.clone();
        event.run.as_mut().unwrap().begin_match().unwrap();
        assert_eq!(killed(&mut hq, &data).run, start);
        fight(&mut event, Some(1), &[0.]);
        assert_eq!(killed(&mut hq, &data).run, start);
        assert_eq!(sandbox.season().total_events, 0);
    }

    /// A match the player leads by far. The third slot has the most points of the opponents that
    /// are still in it.
    fn leading() -> Session {
        let robot =
            |id| crate::gameplay::RobotInstance::new(id, Entity::PLACEHOLDER, Default::default());
        Session {
            mode: Mode::BattleRoyal,
            phase: Phase::Playing,
            robots: (1..=4).map(robot).collect(),
            score: [2000., 70., 110., 300.],
            eliminated: [false, false, false, true],
            after_match: Page::Event,
            ..default()
        }
    }

    #[test]
    fn quitting_during_a_match_loses_it_and_settles_the_event_before_the_program_closes() {
        let sandbox = Sandbox::new("quit");
        let data = data(9);
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        play_round(&mut hq, &data, &mut event).unwrap();
        let run = event.run.as_mut().unwrap();
        run.begin_match().unwrap();
        let opponents = run.opponents();
        let mut session = leading();
        quit(&mut hq, &data, &mut event, &mut session).unwrap();
        assert_eq!(session.winners, [false, false, true, false]);

        let season = sandbox.season();
        assert_eq!((season.total_events, season.wins, season.losses), (1, 1, 1));
        assert_eq!(season.completed, [0]);
        // The match points count: 2000 are ten team points for each of the two rounds left.
        assert_eq!((season.points, season.highest_score), (40 + 20, 2000));
        let run = &event.finished.as_ref().unwrap().run;
        let winner = run.rounds[1].winners[0].unwrap();
        assert!(opponents.contains(&winner));
        assert!(!store::path(&sandbox.0, 0).exists());
    }

    #[test]
    fn quitting_on_the_bench_keeps_the_won_round() {
        let sandbox = Sandbox::new("quit-bench");
        let data = data(9);
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        fight(&mut event, Some(0), &[0.5]);
        quit(&mut hq, &data, &mut event, &mut leading()).unwrap();
        assert_eq!(sandbox.saved_run().bench, Some(1800));
        assert_eq!(sandbox.saved_run().tally.wins, 1);
    }

    #[test]
    fn the_bench_opens_on_its_first_row_and_repairs_leave_the_row_picked() {
        let sandbox = Sandbox::new("rows");
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        event.row = 2;
        fight(&mut event, Some(0), &[0.9, 0.9, 0.9, 0.9, 0.1]);
        let picked = |event: &Event| event.picked().map(|repair| repair.component);
        assert_eq!(picked(&event), Some(0));
        event.row = 1;
        for next in [2, 3, 4] {
            repair(&mut event);
            assert_eq!(picked(&event), Some(next));
        }
        // The last row takes 18 of the 24 minutes left, and the row above it becomes the last.
        repair(&mut event);
        assert_eq!(picked(&event), Some(0));
        repair(&mut event);
        assert_eq!(picked(&event), None);
        assert_eq!(event.run.as_ref().unwrap().bench, Some(240));
        repair(&mut event);
        assert_eq!(event.message, None);
    }

    #[test]
    fn a_robot_cannot_be_rebuilt_in_the_workshop_during_its_event() {
        let sandbox = Sandbox::new("workshop");
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        assert!(hq.ensure_robot_free().is_err());
        let settings = crate::settings::EngineSettings::default();
        let mut nav = nav();
        let opened = hq.activate(
            "workshop button",
            "",
            &mut crate::legacy_ui::State::default(),
            &mut crate::editor::Editor::default(),
            &mut nav,
            &mut crate::frontend::Draft(settings.clone()),
            &settings,
        );
        assert!(opened.is_err_and(|e| e.contains("competition event")));
        assert_eq!(nav.page, Page::TeamHQ);

        // A multiplayer room opens the same file in the workshop, so saving is refused as well.
        std::fs::write(sandbox.0.join("Events.txt"), events_text(9, 2, 4)).unwrap();
        let save = |slot| {
            crate::editor::controls::save(
                &mut crate::editor::Editor::default(),
                &robot_path(&sandbox.0, 0, slot),
            )
            .unwrap_err()
        };
        assert!(save(0).contains("competition event"));
        assert!(save(1).contains("chassis"));
        event.run.as_mut().unwrap().forfeit();
        save_or_settle(&mut hq, &data(9), &mut event).unwrap();
        assert!(save(0).contains("chassis"));
    }

    #[test]
    fn each_event_size_plays_its_own_rounds_and_settles_with_its_own_prize() {
        for (bots, rounds) in [(2, 4), (4, 2)] {
            for wins in 0..=rounds {
                let sandbox = Sandbox::new(&format!("size-{bots}-{wins}"));
                let data = data(9);
                let mut hq = sandbox.hq(9);
                enter_sized(&mut hq, 3, bots, rounds);
                let mut event = Event::default();
                event.show(0, hq.active_event(0).unwrap());
                for _ in 0..wins {
                    play_round(&mut hq, &data, &mut event).unwrap();
                }
                if wins < rounds {
                    event.run.as_mut().unwrap().forfeit();
                    save_or_settle(&mut hq, &data, &mut event).unwrap();
                }
                let done = event.finished.as_ref().unwrap();
                assert_eq!(done.prize.text, format!("{wins}/{rounds}"));
                let season = sandbox.season();
                assert_eq!(season.wins, wins as u32);
                assert_eq!(season.points, (160 / rounds * wins) as u32);
                assert_eq!(season.events_won, u32::from(wins == rounds));
            }
        }
    }

    #[test]
    fn a_failed_teams_write_is_retried_in_the_same_session() {
        let sandbox = Sandbox::new("retry");
        let data = data(9);
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        event.run.as_mut().unwrap().forfeit();
        sandbox.block("Teams/Teams.tmp");
        assert!(save_or_settle(&mut hq, &data, &mut event).is_err());
        assert!(leave(&mut hq, &data, &mut event).is_err());
        sandbox.unblock("Teams/Teams.tmp");
        leave(&mut hq, &data, &mut event).unwrap();
        assert!(event.finished.is_some() && event.run.is_none());
        assert_eq!(sandbox.season().total_events, 1);
    }

    #[test]
    fn a_won_round_that_cannot_be_saved_is_kept_and_never_scored_as_lost() {
        let sandbox = Sandbox::new("sidecar");
        let data = data(9);
        let mut hq = sandbox.hq(9);
        let mut event = enter_event(&mut hq, 0);
        fight(&mut event, Some(0), &[1.]);
        sandbox.block("Teams/Team0/Event.tmp");
        assert!(finish_repairs(&mut hq, &data, &mut event).is_err());
        assert!(event.unsaved);

        assert!(leave(&mut hq, &data, &mut event).is_err());
        let mut nav = nav();
        open_cell(&mut hq, &data, 0, &mut event, &mut nav).unwrap();
        assert_eq!(nav.page, Page::Event);
        arrive(&mut hq, &data, &mut event).unwrap();
        sandbox.unblock("Teams/Team0/Event.tmp");
        leave(&mut hq, &data, &mut event).unwrap();
        assert!(!event.unsaved);
        let run = killed(&mut hq, &data).run.unwrap();
        assert_eq!(
            (run.stage, run.tally.wins, run.tally.losses),
            (Stage::Round { round: 1 }, 1, 0)
        );
    }

    #[test]
    fn a_saved_event_that_the_calendar_does_not_offer_neither_locks_the_robot_nor_the_cells() {
        let sandbox = Sandbox::new("calendar");
        let data = data(9);
        let mut hq = sandbox.hq(9);
        enter_event(&mut hq, 7);
        let mut db = hq.teams.clone();
        let mut season = db.records[0].season().unwrap();
        season.schedule = Some((0..9).collect());
        season.completed = vec![0, 4, 5, 6, 7, 8];
        db.records[0].set_season(&season).unwrap();
        hq.persist(db).unwrap();
        assert!(store::load(&sandbox.0, 0).unwrap().is_some());
        assert!(hq.active_event(0).is_none());
        assert!(hq.ensure_robot_free().is_ok());
        for id in 0..9 {
            let result = open_cell(&mut hq, &data, id, &mut Event::default(), &mut nav());
            if [1, 2, 3].contains(&id) {
                assert!(
                    result.is_ok()
                        && matches!(hq.dialog, Some(Dialog::Event(shown)) if shown == id)
                );
            } else {
                assert_eq!(result, Err("You have already completed this event".into()));
            }
        }

        let mut offered = sandbox.hq(9);
        enter_event(&mut offered, 2);
        assert_eq!(offered.active_event(0).map(|run| run.event), Some(2));
        assert!(offered.ensure_robot_free().is_err());
    }

    #[test]
    fn a_saved_event_beyond_the_catalogue_is_ignored() {
        let sandbox = Sandbox::new("catalogue");
        let mut hq = sandbox.hq(9);
        enter_event(&mut hq, 7);
        assert_eq!(hq.active_event(0).map(|run| run.event), Some(7));
        let mut shrunk = sandbox.hq(5);
        assert!(shrunk.active_event(0).is_none());
        assert!(shrunk.ensure_robot_free().is_ok());
        shrunk.slot_selected = true;
    }
}
