//! Moves a competition event between Team HQ, the shared match runtime and Teams.txt.
use super::{
    run::{Entrant, EventRun, MatchResult},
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
use arena_core::match_rules::Mode;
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
    pub forfeiting: bool,
    pub help: bool,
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
    pub fn touch(&mut self) {
        self.revision += 1;
    }
}

pub fn active_run(root: &Path, team: usize, record: &Team) -> Option<EventRun> {
    store::load(root, team)
        .inspect_err(|e| warn!("Saved event for team {team}: {e}"))
        .ok()
        .flatten()
        .filter(|run| record.robot_in_event() == Some(run.slot))
}

pub fn robot_name(root: &Path, team: usize, slot: usize) -> String {
    std::fs::read(robot_path(root, team, slot))
        .ok()
        .and_then(|bytes| ra2_formats::bot::decode(&bytes).ok())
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

fn seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64)
}

pub fn enter(
    hq: &mut Headquarters,
    data: &NativeData,
    session: &Session,
    event: &mut Event,
    nav: &mut Navigation,
) -> Result<(), String> {
    let Some(Dialog::Event(id)) = hq.dialog else {
        return Ok(());
    };
    let spec = data.events.get(id).ok_or("Unknown competition event")?;
    let team = hq.team()?;
    let record = &hq.teams.records[team];
    if !hq.slot_selected || !record.robots().contains(&hq.slot) {
        return Err("Select a robot to enter this event".into());
    }
    if active_run(&hq.root, team, record).is_some() {
        return Err("Finish or forfeit your current event first".into());
    }
    let season = record
        .season()
        .ok_or("This team's season record cannot be read")?;
    let calendar = settle::calendar(season.schedule.as_deref(), data.events.len());
    if !calendar.contains(&(id, Availability::Open)) {
        return Err("This event is not on your schedule".into());
    }
    let robot = std::fs::read(robot_path(&hq.root, team, hq.slot))
        .map_err(|e| e.to_string())
        .and_then(|bytes| ra2_formats::bot::decode(&bytes))?;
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
    let record = &hq.teams.records[team];
    if let Some(run) = active_run(&hq.root, team, record) {
        if run.event != id {
            return Err("Finish or forfeit your current event first".into());
        }
        event.show(team, run);
        nav.page = Page::Event;
        return Ok(());
    }
    let schedule = record.season().and_then(|s| s.schedule);
    match settle::calendar(schedule.as_deref(), data.events.len())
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

/// An unfinished match when the page opens is a loss: it was left or the game was closed.
/// A match that could not start is not: `failed_to_start` replays it without penalty.
pub fn arrive(
    hq: &mut Headquarters,
    data: &NativeData,
    event: &mut Event,
    failed_to_start: bool,
) -> Result<(), String> {
    if event.finished.is_none()
        && let Some(run) = event.run.as_mut()
        && run.in_match
    {
        if failed_to_start {
            run.in_match = false;
        } else {
            run.abandon_match();
        }
        event.touch();
        return save_or_settle(hq, data, event);
    }
    Ok(())
}

pub fn save_or_settle(
    hq: &mut Headquarters,
    data: &NativeData,
    event: &mut Event,
) -> Result<(), String> {
    let Some(run) = &event.run else {
        return Ok(());
    };
    if !run.finished() {
        return store::save(&hq.root, event.team, run);
    }
    let run = run.clone();
    let spec = data
        .events
        .get(run.event)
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
    let spec: &EventSpec = data
        .events
        .get(run.event)
        .ok_or("Unknown competition event")?;
    battle::refresh_library(session, options, catalog, assets);
    let mode = spec.mode();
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
    if let Err(error) = store::save(&hq.root, team, run) {
        run.in_match = false;
        return Err(error);
    }
    event.exhibition.get_or_insert(saved);
    session.network = false;
    session.authority = true;
    session.local_slot = 0;
    session.net_waiting = false;
    session.net_paused = false;
    session.arena = arena;
    session.mode = mode;
    session.selected = selected;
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

/// Reads who won from the finished match so the bracket advances even if the player leaves the results.
pub fn finish_match(session: &Session) -> MatchResult {
    let Phase::Finished(winner) = session.phase else {
        return MatchResult::Lost {
            points: 0,
            kills: 0,
            winner: None,
        };
    };
    let points = session.score[0].max(0.) as u32;
    match winner {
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
    }
}

pub fn capture(
    hq: &mut Headquarters,
    data: &NativeData,
    event: &mut Event,
    session: &Session,
) -> Result<(), String> {
    let Some(run) = event.run.as_mut().filter(|run| run.in_match) else {
        return Ok(());
    };
    run.finish_match(finish_match(session));
    event.touch();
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
