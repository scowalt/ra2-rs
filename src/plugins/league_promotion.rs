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
use ra2_formats::{
    league::{Finish, GOLDEN_SAWBLADE},
    season::Season,
};
use std::sync::Arc;

pub(super) const ID: &str = "league-promotion";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        Update,
        while_on(
            ID,
            (
                standings.after(team_hq::sync),
                season_results.after(event::ui::bind),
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

/// The message of the season results names the league that a first place leads to.
fn season_results(hq: Res<Headquarters>, event: Res<Event>, mut ui: ResMut<State>) {
    if event.ceremony != Some(Ceremony::Standings) {
        return;
    }
    let Some(season) = hq.teams.records[event.team].season() else {
        return;
    };
    let Some(next) = League::of(&season)
        .next()
        .filter(|_| Finish::of(season.place()) == Finish::Champion)
    else {
        return;
    };
    let promotion = format!(" Next season you move up to the {} League.", next.name());
    let Some(message) = ui.values.get_mut("message") else {
        return;
    };
    if !message.contains(&promotion) {
        *message = message.replace("</text>", &format!("{promotion}</text>"));
        ui.revision += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        battle::Session,
        editor::catalog::Catalog,
        frontend::{Navigation, Page},
        legacy_ui::assets::LegacyAssets,
        plugins::tests::install,
        settings::EngineSettings,
        team_hq::event::flow_tests::{Sandbox, data},
    };

    /// Closes a season in first place, or in the last.
    fn play(season: &mut Season, win: bool) {
        season.points = 100;
        season.opponents.fill(if win { 0 } else { 200 });
        season.close(vec![]);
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

    /// Team HQ and the season results of a team with this many Golden Sawblades.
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
        event.end_season(0);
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
        app.world().resource::<State>().values[name].clone()
    }

    #[test]
    fn the_league_tab_and_the_season_results_name_the_league_only_with_the_plugin() {
        for (titles, league, next) in [
            (0, "AMATEUR", Some("Semi-Professional")),
            (1, "SEMI-PROFESSIONAL", Some("Professional")),
            (2, "PROFESSIONAL", None),
        ] {
            let (_sandbox, mut app) = game("text", titles, default(), true);
            let heading = shown(&mut app, Page::TeamHQ, "competition level");
            assert_eq!(heading, format!("{league} LEAGUE STANDINGS"));
            let message = shown(&mut app, Page::Event, "message");
            let promotion = next.map_or(String::new(), |next| {
                format!(" Next season you move up to the {next} League.")
            });
            let ending = format!("than you this season.{promotion}</text>");
            assert!(message.ends_with(&ending), "{message}");
            assert_eq!(shown(&mut app, Page::Event, "message"), message);

            // Switching it off takes effect on the page that is open.
            let mut settings = app.world_mut().resource_mut::<EngineSettings>();
            settings.plugins.clear();
            let message = shown(&mut app, Page::Event, "message");
            assert!(
                message.ends_with("than you this season.</text>"),
                "{message}"
            );

            let (_sandbox, mut app) = game("text", titles, default(), false);
            shown(&mut app, Page::TeamHQ, "season");
            let state = app.world().resource::<State>();
            assert!(!state.values.contains_key("competition level"));
            let message = shown(&mut app, Page::Event, "message");
            assert!(
                message.ends_with("than you this season.</text>"),
                "{message}"
            );
        }
    }

    #[test]
    fn a_season_that_is_not_won_promises_nothing() {
        let (_sandbox, mut app) = game("lost", 0, default(), true);
        let mut hq = app.world_mut().resource_mut::<Headquarters>();
        let mut season = hq.teams.records[0].season().unwrap();
        season.opponents.fill(200);
        hq.teams.records[0].set_season(&season).unwrap();
        assert!(!shown(&mut app, Page::Event, "message").contains("move up"));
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
