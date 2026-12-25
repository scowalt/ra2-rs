//! Each Golden Sawblade moves the team up one league, and no team is relegated. The original names
//! three leagues, but nothing in it ever moves a team out of Amateur. The league is counted from
//! the prizes, so Teams.txt needs no extra field.
use super::while_on;
use crate::{
    legacy_ui::{self, State, widgets::patch},
    team_hq::{
        self, Headquarters,
        event::{self, Ceremony, Event},
    },
};
use bevy::prelude::*;
use ra2_formats::{league::GOLDEN_SAWBLADE, season::Season};
use std::sync::Arc;

pub(super) const ID: &str = "league-promotion";
/// The text in the original's golden_sawblade.gib.
pub(super) const MESSAGE: &str = "New [DisplayBox]";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        Update,
        while_on(
            ID,
            (
                standings.after(team_hq::sync),
                golden_sawblade.after(event::ui::bind),
            )
                .before(legacy_ui::Paint),
        ),
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum League {
    Amateur,
    SemiProfessional,
    Professional,
}
impl League {
    fn of(season: &Season) -> Self {
        let titles = season
            .prizes
            .iter()
            .filter(|prize| prize.eq_ignore_ascii_case(GOLDEN_SAWBLADE.as_bytes()))
            .count();
        match titles {
            0 => Self::Amateur,
            1 => Self::SemiProfessional,
            _ => Self::Professional,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Amateur => "Amateur",
            Self::SemiProfessional => "Semi-Professional",
            Self::Professional => "Professional",
        }
    }
    fn next(self) -> Option<Self> {
        match self {
            Self::Amateur => Some(Self::SemiProfessional),
            Self::SemiProfessional => Some(Self::Professional),
            Self::Professional => None,
        }
    }
}

/// The heading of the League tab. The original's is "LEAGUE STANDINGS" and names no league.
fn standings(hq: Res<Headquarters>, mut ui: ResMut<State>) {
    let Some(season) = hq
        .selected
        .and_then(|team| hq.teams.records.get(team))
        .and_then(|team| team.season())
    else {
        return;
    };
    let heading = format!(
        "{} LEAGUE STANDINGS",
        League::of(&season).name().to_uppercase()
    );
    // Only Team HQ fills in the season.
    if !ui.values.contains_key("season") || ui.values.get("competition level") == Some(&heading) {
        return;
    }
    ui.values.insert("competition level".into(), heading);
    // The original leaves this title no room for "SEMI-PROFESSIONAL LEAGUE STANDINGS".
    if let Some(panel) = ui.slots.get_mut("hq content group") {
        patch(Arc::make_mut(panel), "title group", "Size", "320 0 0.34 1");
    }
    ui.revision += 1;
}

/// The Golden Sawblade's window names the league that it leads to.
fn golden_sawblade(hq: Res<Headquarters>, event: Res<Event>, mut ui: ResMut<State>) {
    if event.ceremony != Some(Ceremony::GoldenSawblade) {
        return;
    }
    let Some(next) = hq.teams.records[event.team]
        .season()
        .and_then(|season| League::of(&season).next())
    else {
        return;
    };
    if ui.values.contains_key(MESSAGE) {
        return;
    }
    let window = ui.root.as_ref().and_then(|window| window.find(MESSAGE));
    // In the last part of the text, so that it wraps with it.
    let Some(words) = window.and_then(|w| w.value("Display").strip_suffix("</text>")) else {
        return;
    };
    let message = format!(
        "{words} Next season you move up to the {} League.</text>",
        next.name()
    );
    ui.values.insert(MESSAGE.into(), message);
    ui.revision += 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        battle::Session,
        editor::catalog::Catalog,
        frontend::{Navigation, Page},
        legacy_ui::{
            assets::LegacyAssets,
            controls::{node, set},
        },
        plugins::tests::install,
        settings::EngineSettings,
        team_hq::event::flow_tests::{Sandbox, data},
    };

    /// Closes a season in first place, or in the last.
    fn play(season: &mut Season, win: bool) {
        season.points = 100;
        season.opponents.fill(if win { 0 } else { 200 });
        season.close(vec![]);
        if win {
            season.prizes.push(GOLDEN_SAWBLADE.into());
        }
    }

    #[test]
    fn two_titles_reach_the_top_league_and_a_bad_season_does_not_relegate() {
        let mut season = ra2_formats::teams::Team::empty().season().unwrap();
        season.prizes = vec![br"UI\teamhq\events\trophies\Cup.tga".to_vec()];
        let mut leagues = vec![League::of(&season)];
        for win in [false, true, true, true, false] {
            play(&mut season, win);
            leagues.push(League::of(&season));
        }
        assert_eq!(
            leagues,
            [
                League::Amateur,
                League::Amateur,
                League::SemiProfessional,
                League::Professional,
                League::Professional,
                League::Professional
            ]
        );
    }

    /// Team HQ and the season end of a team with this many Golden Sawblades.
    fn game(name: &str, titles: usize, assets: LegacyAssets, enabled: bool) -> (Sandbox, App) {
        let sandbox = Sandbox::new(&format!("league-{name}-{titles}-{enabled}"));
        let mut hq = sandbox.hq(25);
        hq.tab = 1;
        let mut season = hq.teams.records[0].season().unwrap();
        for _ in 0..titles {
            play(&mut season, true);
        }
        season.points = 100;
        hq.teams.records[0].set_season(&season).unwrap();
        std::fs::write(sandbox.0.join("Teams/Teams.txt"), hq.teams.encode()).unwrap();
        let mut event = Event::default();
        event.end_season(0, Ceremony::GoldenSawblade);
        let mut app = App::new();
        app.insert_resource(hq)
            .insert_resource(event)
            .insert_resource(data(25))
            .insert_resource(assets)
            .insert_resource(Navigation {
                page: Page::TeamHQ,
                back: Page::Main,
            })
            .init_resource::<Catalog>()
            .init_resource::<Session>()
            .init_resource::<State>()
            .add_systems(Update, (team_hq::sync, event::ui::bind).chain());
        install(&mut app, ID, enabled);
        (sandbox, app)
    }
    fn shown(app: &mut App, page: Page, name: &str) -> String {
        app.world_mut().resource_mut::<Navigation>().page = page;
        app.update();
        let state = app.world().resource::<State>();
        state.values.get(name).cloned().unwrap_or_default()
    }

    /// The Golden Sawblade's window with a heading and a text, like the original's.
    fn window() -> LegacyAssets {
        let mut text = node("DisplayBox", MESSAGE, [0.; 4], vec![]);
        set(
            &mut text,
            "Display",
            "<text a>Title\\n</text><text b>Words.</text>",
        );
        let mut assets = LegacyAssets::default();
        assets
            .widgets
            .insert("teamhq/golden_sawblade.gib".into(), Arc::new(text));
        assets
    }

    #[test]
    fn the_league_tab_and_the_golden_sawblade_name_the_league_only_with_the_plugin() {
        for (titles, league, next) in [
            (0, "AMATEUR", Some("Semi-Professional")),
            (1, "SEMI-PROFESSIONAL", Some("Professional")),
            (2, "PROFESSIONAL", None),
        ] {
            let (_sandbox, mut app) = game("text", titles, window(), true);
            let heading = shown(&mut app, Page::TeamHQ, "competition level");
            assert_eq!(heading, format!("{league} LEAGUE STANDINGS"));
            let message = shown(&mut app, Page::Event, MESSAGE);
            let promotion = next.map_or(String::new(), |next| {
                format!(
                    "<text a>Title\\n</text><text b>Words. \
                     Next season you move up to the {next} League.</text>"
                )
            });
            assert_eq!(message, promotion);
            assert_eq!(shown(&mut app, Page::Event, MESSAGE), message);

            // Switching it off takes effect on the page that is open.
            let mut settings = app.world_mut().resource_mut::<EngineSettings>();
            settings.plugins.clear();
            assert_eq!(shown(&mut app, Page::Event, MESSAGE), "");

            let (_sandbox, mut app) = game("text", titles, window(), false);
            assert_eq!(shown(&mut app, Page::TeamHQ, "competition level"), "");
            assert_eq!(shown(&mut app, Page::Event, MESSAGE), "");
        }
    }

    #[test]
    fn a_season_that_is_not_won_promises_nothing() {
        let (_sandbox, mut app) = game("lost", 0, default(), true);
        let mut event = app.world_mut().resource_mut::<Event>();
        event.end_season(0, Ceremony::Standings);
        assert!(!shown(&mut app, Page::Event, "message").contains("move up"));
        assert_eq!(shown(&mut app, Page::Event, MESSAGE), "");
    }

    #[test]
    #[ignore = "requires the original UI"]
    fn the_longest_heading_fits_the_original_league_tab() {
        let assets = LegacyAssets::load(&crate::test_assets::game_dir()).unwrap();
        let (_sandbox, mut app) = game("fit", 1, assets, true);
        let heading = shown(&mut app, Page::TeamHQ, "competition level");
        let assets = app.world().resource::<LegacyAssets>();
        let state = app.world().resource::<State>();
        let frame = legacy_ui::layout::compose(assets, state, 800, 600);
        let room = frame.regions["competition level"].width();
        assert!(assets.font("fg_dcn16").unwrap().measure(&heading) <= room);
    }
}
