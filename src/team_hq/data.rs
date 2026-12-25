//! Native season data as the Team HQ tabs show it. Field order verified against 1.12 reader 0x4fabf0.
use super::event::{Availability, EventCatalogue, EventRun, SeasonMessages};
use super::*;
use ra2_formats::season::Season;
#[derive(Default)]
pub struct Statistics {
    pub seasons: u32,
    pub best_rank: u32,
    pub total_events: u32,
    pub wins: u32,
    pub losses: u32,
    pub events_won: u32,
    pub highest_score: u32,
    pub fastest_win: f32,
    pub kills: u32,
    pub prizes: Vec<String>,
}
impl Statistics {
    pub fn read(season: &Season) -> Self {
        Self {
            seasons: season.seasons_played.saturating_add(1),
            best_rank: season.best_rank,
            total_events: season.total_events,
            wins: season.wins,
            losses: season.losses,
            events_won: season.events_won,
            highest_score: season.highest_score,
            fastest_win: season.fastest_win,
            kills: season.kills,
            prizes: season
                .prizes
                .iter()
                .map(|p| String::from_utf8_lossy(p).into_owned())
                .collect(),
        }
    }
}
pub fn ui_path(path: &str) -> String {
    let path = normalize(path);
    path.strip_prefix("ui/").unwrap_or(&path).to_string()
}
#[derive(Resource, Default)]
pub struct NativeData {
    pub opponents: Vec<Team>,
    pub opponent_ids: Vec<usize>,
    pub events: EventCatalogue,
    /// The original's words for the end of a season, when its executable is installed.
    pub season_messages: Option<SeasonMessages>,
}
impl NativeData {
    pub fn load(root: &Path) -> Self {
        let (opponent_ids, opponents) = std::fs::read(root.join("AI/Teams.txt"))
            .ok()
            .map(|b| ra2_formats::teams::decode_opponents(&b).into_iter().unzip())
            .unwrap_or_default();
        Self {
            opponents,
            opponent_ids,
            events: EventCatalogue::load(root),
            season_messages: SeasonMessages::load(root),
        }
    }
    pub fn opponent(&self, id: usize) -> Option<&Team> {
        let at = self.opponent_ids.iter().position(|&i| i == id)?;
        self.opponents.get(at)
    }
}
/// The player's team and the AI teams in order of points, one `blank` cell each.
pub fn standings(team: &Team, season: &Season, data: &NativeData, blank: &Widget) -> Vec<Cell> {
    let mut standings: Vec<_> = std::iter::once((team, season.points, true))
        .chain(
            data.opponents
                .iter()
                .zip(&season.opponents)
                .map(|(team, &points)| (team, points, false)),
        )
        .collect();
    standings.sort_by_key(|a| std::cmp::Reverse(a.1));
    standings
        .into_iter()
        .enumerate()
        .map(|(rank, (team, points, player))| {
            let mut cell = blank.clone();
            for (name, value) in [
                ("league team name", team.name()),
                ("motto", team.motto()),
                ("points", points.to_string()),
                ("rank", (rank + 1).to_string()),
            ] {
                legacy_ui::widgets::text(&mut cell, name, &value);
            }
            patch_image(&mut cell, "league team logo", &team.logo());
            Cell {
                key: format!("standings:{rank}"),
                selected: player,
                template: Some(Arc::new(cell)),
                ..default()
            }
        })
        .collect()
}
pub fn bind(
    data: Option<&NativeData>,
    hq: &Headquarters,
    team: &Team,
    active: Option<&EventRun>,
    assets: &mut LegacyAssets,
    ui: &mut legacy_ui::State,
) {
    let Some(season) = team.season() else {
        return;
    };
    let stats = Statistics::read(&season);
    let rank = |n: u32| {
        if (1..=16).contains(&n) {
            n.to_string()
        } else {
            "N/A".into()
        }
    };
    ui.values
        .insert("season".into(), format!("Season {}", stats.seasons));
    for (key, value) in [
        ("total seasons", season.seasons_played.to_string()),
        ("current rank", rank(season.place())),
        (
            "best rank",
            if stats.seasons > 1 {
                rank(stats.best_rank)
            } else {
                "N/A".into()
            },
        ),
        ("total events", stats.total_events.to_string()),
        ("wins", stats.wins.to_string()),
        ("losses", stats.losses.to_string()),
        ("events won", stats.events_won.to_string()),
        ("highest score", stats.highest_score.to_string()),
        (
            "fastest win",
            if stats.fastest_win < 10000. && stats.fastest_win.is_finite() {
                let n = stats.fastest_win as u32;
                format!("{}:{:02}", n / 60, n % 60)
            } else {
                "N/A".into()
            },
        ),
    ] {
        ui.values.insert(key.into(), value);
    }
    let catalogue = data.map_or(0, |d| d.events.len());
    let calendar = event::calendar(&season, catalogue);
    ui.values.insert(
        "events remaining".into(),
        format!(
            "Events Remaining: {}",
            calendar
                .iter()
                .filter(|(_, state)| *state == Availability::Open)
                .count()
        ),
    );
    ui.values.insert(
        "schedule title".into(),
        format!("Event Schedule - Season {}", stats.seasons),
    );
    let mut kills = stats.kills;
    let mut x = 0;
    for value in [100, 20, 5, 1] {
        let count = (kills / value).min(64 - x);
        kills %= value;
        for _ in 0..count {
            let fields = [
                ("Name", format!("kill skull {x}")),
                ("Position", format!("{} 0 0 0", x * 24)),
                ("Size", "24 0 24 0".into()),
                ("Visible", "true".into()),
                ("_Filename", format!("teamhq/skull{value}.tga")),
                ("_ForeColor", "1 1 1 1".into()),
                ("_Alpha", "true".into()),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), vec![v]))
            .collect();
            ui.attachments.push((
                "kills group".into(),
                Arc::new(Widget {
                    kind: "Image".into(),
                    fields,
                    wrapped: None,
                    children: vec![],
                }),
            ));
            x += 1;
        }
    }
    if hq.tab == 1
        && let Some(data) = data
    {
        let blank = assets.widget("teamhq/league_cell.gib").ok();
        let mut rows = blank.map_or(vec![], |blank| standings(team, &season, data, &blank));
        // The original doesn't mark the player's row.
        for row in &mut rows {
            row.selected = false;
        }
        ui.cells.insert("league grid".into(), rows);
    }
    if hq.tab == 2
        && let Some(data) = data
    {
        ui.cells.insert(
            "event grid".into(),
            calendar
                .into_iter()
                .filter_map(|(id, availability)| {
                    let event = data.events.get(id)?;
                    let file = match (active, availability) {
                        (Some(run), _) if run.event == id => "eventcell_inprogress",
                        (_, Availability::Completed) => "eventcell_completed",
                        (Some(_), Availability::Open) => "eventcell_disabled",
                        (None, Availability::Open) => "eventcell",
                    };
                    let mut cell = (*assets.widget(&format!("teamhq/{file}.gib")).ok()?).clone();
                    patch_image(&mut cell, "preview img", &event.preview);
                    Some(Cell {
                        key: format!("event:{id}"),
                        template: Some(Arc::new(cell)),
                        ..default()
                    })
                })
                .collect(),
        );
    }
    if hq.tab == 3 {
        ui.cells.insert(
            "prizes grid".into(),
            stats
                .prizes
                .iter()
                .enumerate()
                .map(|(i, path)| Cell {
                    key: format!("prize:{i}"),
                    image: if assets.image(&ui_path(path)).is_some() {
                        ui_path(path)
                    } else {
                        "teamhq/questionmark.bmp".into()
                    },
                    ..default()
                })
                .collect(),
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires original native season assets"]
    fn original_season_catalogue_loads_all_events_and_opponents() {
        let root = crate::test_assets::game_dir();
        let raw = std::fs::read(root.join("Events.txt")).unwrap();
        let catalogue = event::spec::parse(&raw).unwrap();
        assert_eq!(catalogue.len(), 25);
        assert_eq!(catalogue[0].name, "F.O.R.C.E. Tournament");
        assert_eq!(
            catalogue[24].name,
            "Father-Daughter Brunch and Robotic Combat"
        );
        assert_eq!(catalogue[0].preview, "teamhq/events/ev_force.bmp");
        let data = NativeData::load(&root);
        assert_eq!(data.opponents.len(), 15);
        for team in &data.opponents {
            assert!(team.season().is_some(), "{}", team.name());
        }
    }
    #[test]
    fn native_statistics_and_scheduled_event_indices_follow_variable_prize_list() {
        let mut team = Team::empty();
        team.lines[5] = b"3".to_vec();
        team.lines[9] = b"17".to_vec();
        team.lines[15] = b"1".to_vec();
        team.lines.insert(16, b"UI/teamhq/trophy1.tga".to_vec());
        team.lines[17] = b"true".to_vec();
        team.lines.insert(18, b"8 7 6 5 4 3 2 1 0".to_vec());
        let season = team.season().unwrap();
        let stats = Statistics::read(&season);
        assert_eq!(stats.seasons, 4);
        assert_eq!(stats.wins, 17);
        assert_eq!(season.schedule, Some((0..9).rev().collect()));
        assert_eq!(stats.prizes, ["UI/teamhq/trophy1.tga"]);
        assert_eq!(season.opponents.len(), 15);
    }
    #[test]
    fn a_new_team_reads_as_in_the_original() {
        let hq = event::flow::tests::Sandbox::new("new-team").hq(0);
        let mut ui = legacy_ui::State::default();
        let mut assets = LegacyAssets::default();
        bind(None, &hq, &Team::empty(), None, &mut assets, &mut ui);
        for (name, shown) in [
            ("events remaining", "Events Remaining: 0"),
            ("season", "Season 1"),
            ("total seasons", "0"),
            ("best rank", "N/A"),
            ("fastest win", "N/A"),
        ] {
            assert_eq!(ui.values[name], shown, "{name}");
        }
    }
    #[test]
    #[ignore = "requires original season data and layouts (RA2_GAME_DIR)"]
    fn the_league_tab_does_not_mark_the_team_of_the_player() {
        let root = crate::test_assets::game_dir();
        let data = NativeData::load(&root);
        let mut assets = LegacyAssets::load(&root).unwrap();
        let mut hq = event::flow::tests::Sandbox::new("league-tab").hq(25);
        hq.tab = 1;
        let mut ui = legacy_ui::State::default();
        let team = &hq.teams.records[0];
        bind(Some(&data), &hq, team, None, &mut assets, &mut ui);
        let rows = &ui.cells["league grid"];
        assert_eq!(rows.len(), 16);
        assert!(rows.iter().all(|row| !row.selected));
    }
}
