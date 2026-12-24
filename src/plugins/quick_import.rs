//! Import Bot works before a robot slot is selected and fills the first empty one. The original
//! greys the button out until a slot is selected.
use super::on;
use crate::{
    frontend::{Navigation, Page},
    legacy_ui::{self, Events, State, UiEvent},
    team_hq::{self, Dialog, Headquarters},
    ui_sound::Sounds,
};
use bevy::prelude::*;

pub(super) const ID: &str = "quick-import";
const BUTTON: &str = "import button";

/// The slot chosen for the player. Only a slot the player selected can have its robot replaced, so
/// a second import after this one goes to the next empty slot.
#[derive(Resource, Default)]
struct Chosen(Option<usize>);

pub(super) fn add(app: &mut App) {
    app.init_resource::<Chosen>().add_systems(
        Update,
        (
            press
                .after(legacy_ui::Input)
                .before(team_hq::Input)
                .run_if(on(ID)),
            enable
                .after(team_hq::sync)
                .before(legacy_ui::Paint)
                .run_if(on(ID)),
            // Nobody watches which slots the player selects meanwhile.
            (|mut chosen: ResMut<Chosen>| chosen.0 = None).run_if(not(on(ID))),
        ),
    );
}

fn press(
    nav: Res<Navigation>,
    mut events: ResMut<Events>,
    mut hq: ResMut<Headquarters>,
    mut chosen: ResMut<Chosen>,
    mut sounds: ResMut<Sounds>,
) {
    if nav.page != Page::TeamHQ {
        return;
    }
    events.0.retain(|event| {
        let UiEvent::Activate { name, .. } = event else {
            return true;
        };
        if name.starts_with("robot:") {
            chosen.0 = None;
        }
        if name != BUTTON || hq.dialog.is_some() || hq.slot_selected && chosen.0 != Some(hq.slot) {
            return true;
        }
        let Some(team) = hq.selected.and_then(|team| hq.teams.records.get(team)) else {
            return true;
        };
        let robots = team.robots();
        chosen.0 = (0..6).find(|slot| !robots.contains(slot));
        hq.slot_selected = chosen.0.is_some();
        if let Some(slot) = chosen.0 {
            hq.slot = slot;
            return true;
        }
        sounds.play("Sounds/button_click.wav");
        hq.dialog = Some(Dialog::Message(
            "All six robot slots are full. Select the robot you want to replace, then choose \
             Import Bot again."
                .into(),
        ));
        hq.revision += 1;
        false
    });
}

/// With no slot selected, that is the only reason the button is greyed out.
fn enable(hq: Res<Headquarters>, nav: Res<Navigation>, mut ui: ResMut<State>) {
    let shown = nav.page == Page::TeamHQ || nav.page == Page::Settings && nav.back == Page::TeamHQ;
    if shown && !hq.slot_selected && ui.disabled.remove(BUTTON) {
        ui.revision += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        battle::Session,
        editor::Editor,
        frontend::Draft,
        legacy_ui::assets::LegacyAssets,
        plugins::tests::install,
        settings::EngineSettings,
        team_hq::{
            event::{Event, flow_tests::Sandbox},
            pack, robot_path,
        },
    };

    /// Team HQ of a team whose first four robot slots are taken, with no slot selected.
    fn headquarters(name: &str, enabled: bool) -> (Sandbox, App) {
        let sandbox = Sandbox::new(&format!("quick-import-{name}"));
        let mut hq = sandbox.hq(0);
        hq.tab = 0;
        hq.slot_selected = false;
        for slot in 0..4 {
            hq.teams.records[0].set_robot(slot, true).unwrap();
        }
        std::fs::write(sandbox.0.join("Teams/Teams.txt"), hq.teams.encode()).unwrap();
        let settings = EngineSettings::default();
        let mut app = App::new();
        app.insert_resource(hq)
            .insert_resource(Draft(settings))
            .insert_resource(Navigation {
                page: Page::TeamHQ,
                back: Page::Main,
            })
            .init_resource::<Events>()
            .init_resource::<State>()
            .init_resource::<LegacyAssets>()
            .init_resource::<Editor>()
            .init_resource::<Sounds>()
            .init_resource::<Session>()
            .init_resource::<Event>()
            .add_systems(
                Update,
                (team_hq::input.in_set(team_hq::Input), team_hq::sync).chain(),
            );
        install(&mut app, ID, enabled);
        app.update();
        (sandbox, app)
    }
    fn click(app: &mut App, name: &str) {
        app.world_mut()
            .resource_mut::<Events>()
            .0
            .push(UiEvent::Activate {
                name: name.into(),
                owner: String::new(),
                point: Vec2::ZERO,
                double: false,
            });
        app.update();
    }
    fn hq(app: &App) -> &Headquarters {
        app.world().resource::<Headquarters>()
    }
    fn greyed_out(app: &App) -> bool {
        app.world().resource::<State>().disabled.contains(BUTTON)
    }

    #[test]
    fn imports_fill_the_empty_slots_and_never_replace_a_robot_unasked() {
        let (sandbox, mut app) = headquarters("fill", true);
        assert!(!greyed_out(&app));
        assert!(
            app.world()
                .resource::<State>()
                .disabled
                .contains("scrap button")
        );
        let bot = pack::tests::sample_bot();
        std::fs::create_dir_all(sandbox.0.join("Robot Designs")).unwrap();
        std::fs::write(sandbox.0.join("Robot Designs/Fixture.bot"), &bot).unwrap();
        for slot in [4, 5] {
            click(&mut app, BUTTON);
            assert!(matches!(hq(&app).dialog, Some(Dialog::Import)));
            assert_eq!((hq(&app).slot, hq(&app).slot_selected), (slot, true));
            click(&mut app, "design:Fixture");
            click(&mut app, "ok button");
            assert_eq!(std::fs::read(robot_path(&sandbox.0, 0, slot)).unwrap(), bot);
            assert!(hq(&app).dialog.is_none() && !greyed_out(&app));
        }

        click(&mut app, BUTTON);
        assert!(matches!(&hq(&app).dialog, Some(Dialog::Message(m)) if m.contains("replace")));
        assert!(!hq(&app).slot_selected);
        click(&mut app, "ok button");
        click(&mut app, "robot:5");
        click(&mut app, BUTTON);
        assert!(matches!(hq(&app).dialog, Some(Dialog::Import)));
        assert_eq!(hq(&app).slot, 5, "the player chose this robot");
    }

    #[test]
    fn without_the_plugin_import_waits_for_a_selected_slot() {
        let (_sandbox, mut app) = headquarters("off", false);
        assert!(greyed_out(&app));
        click(&mut app, "robot:2");
        assert!(!greyed_out(&app));
        click(&mut app, BUTTON);
        assert!(matches!(hq(&app).dialog, Some(Dialog::Import)));
        assert_eq!(hq(&app).slot, 2);
    }

    #[test]
    fn a_slot_selected_while_the_plugin_was_off_is_the_players_choice() {
        let (_sandbox, mut app) = headquarters("switch", true);
        click(&mut app, BUTTON);
        assert_eq!(hq(&app).slot, 4);
        click(&mut app, "cancel button");
        let teams = &mut app.world_mut().resource_mut::<Headquarters>().teams;
        teams.records[0].set_robot(4, true).unwrap();
        let switch = |app: &mut App, on: bool| {
            let mut settings = app.world_mut().resource_mut::<EngineSettings>();
            settings.plugins = on.then(|| ID.into()).into_iter().collect();
        };
        switch(&mut app, false);
        click(&mut app, "robot:4");
        switch(&mut app, true);
        click(&mut app, BUTTON);
        assert_eq!(hq(&app).slot, 4);
    }
}
