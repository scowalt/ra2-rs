//! The original controls reminder (`common/controls_reminder.gib`): F1 shows and hides the
//! player's own controls over a match or the test garage.
use crate::{
    battle::Session,
    editor::{Editor, Mode, panels::control_cell},
    frontend::{Navigation, Page},
    garage::Garage,
    legacy_ui::{
        self, Cell, State,
        assets::LegacyAssets,
        widgets::{patch, text, widget},
    },
};
use arena_core::robot::RobotDefinition;
use bevy::prelude::*;
use std::sync::Arc;

/// Kept apart from the page's own state, which match and workshop screens rebuild at will.
/// The window is open while it has a root.
#[derive(Resource, Default)]
pub(crate) struct ControlsReminder {
    pub ui: State,
    /// Name and wiring signature of the robot in the window.
    robot: (String, u64),
}

impl ControlsReminder {
    pub fn is_open(&self) -> bool {
        self.ui.root.is_some()
    }
    fn open(&mut self, robot: &RobotDefinition, assets: &LegacyAssets) {
        let Some(mut window) = widget(assets, "common/controls_reminder.gib") else {
            return;
        };
        text(&mut window, "bot name", &robot.name);
        // Three of the file's 70 px rows overrun its 199 px grid, which cuts off the last row's keys.
        if robot.controllers.iter().any(|c| c.position[1] == 2) {
            patch(&mut window, "control grid", "RowHeight", "66");
        }
        self.robot = (robot.name.clone(), crate::touch::signature(robot));
        self.ui.rebuild();
        self.ui.root = Some(Arc::new(window));
        self.ui.cells.insert(
            "control grid".into(),
            (0..12)
                .map(|slot| Cell {
                    template: robot
                        .controllers
                        .iter()
                        .find(|c| c.position == [slot % 4, slot / 4])
                        .and_then(|c| control_cell(c, slot as usize, assets)),
                    ..default()
                })
                .collect(),
        );
    }
    fn shows(&self, robot: &RobotDefinition) -> bool {
        self.robot.0 == robot.name && self.robot.1 == crate::touch::signature(robot)
    }
    fn close(&mut self) {
        self.ui.rebuild();
    }
}

pub(crate) struct ControlsReminderPlugin;
impl Plugin for ControlsReminderPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ControlsReminder>().add_systems(
            Update,
            update
                .after(crate::battle::lifecycle)
                .after(crate::editor::Edit)
                .before(legacy_ui::Paint),
        );
    }
}

enum Screen<'a> {
    Driving(&'a RobotDefinition),
    /// A menu or dialog covers the match or garage, or its robot is still loading.
    Covered,
    Elsewhere,
}
fn screen<'a>(
    nav: &Navigation,
    session: &'a Session,
    editor: &Editor,
    garage: &'a Garage,
) -> Screen<'a> {
    let (page, covered) = match nav.page {
        Page::Settings => (nav.back, true),
        page => (page, false),
    };
    let robot = match page {
        Page::Match => session
            .local_slot
            .and_then(|slot| session.robot(slot))
            .and_then(|r| r.document.as_ref()),
        Page::Workshop if editor.mode == Mode::Test => {
            garage.document.as_ref().filter(|_| editor.dialog.is_none())
        }
        Page::Pause => None,
        _ => return Screen::Elsewhere,
    };
    match robot {
        Some(robot) if !covered => Screen::Driving(robot),
        _ => Screen::Covered,
    }
}

fn update(
    keys: Res<ButtonInput<KeyCode>>,
    nav: Res<Navigation>,
    session: Res<Session>,
    editor: Res<Editor>,
    garage: Res<Garage>,
    assets: Res<LegacyAssets>,
    mut reminder: ResMut<ControlsReminder>,
) {
    match screen(&nav, &session, &editor, &garage) {
        Screen::Driving(robot) if keys.just_pressed(KeyCode::F1) => {
            if reminder.is_open() {
                reminder.close();
            } else {
                reminder.open(robot, &assets);
            }
        }
        // Test Robot loads the workshop's robot again on Reset, and it may have changed.
        Screen::Driving(robot) if reminder.is_open() && !reminder.shows(robot) => {
            reminder.open(robot, &assets);
        }
        Screen::Elsewhere if reminder.is_open() => reminder.close(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gameplay::RobotInstance,
        legacy_ui::{controls::node, layout},
    };
    use arena_core::robot::Controller;
    use ra2_formats::gib::Widget;

    fn robot(name: &str, controllers: &[(&str, [i32; 2], u32, &[i32])]) -> RobotDefinition {
        let mut robot = arena_core::editor::Workshop::new().robot;
        robot.name = name.into();
        robot.controllers = controllers
            .iter()
            .map(|&(name, position, kind, keys)| Controller {
                name: format!("Name: {name}"),
                position,
                kind,
                keys: keys.iter().map(|&key| vec![0, 0, key, 0]).collect(),
            })
            .collect();
        robot
    }
    fn instance(id: u32, robot: RobotDefinition) -> RobotInstance {
        RobotInstance {
            document: Some(robot),
            ..RobotInstance::new(id, Entity::PLACEHOLDER, default())
        }
    }
    fn label(name: &str) -> Widget {
        let text = node("Text", "", [0.; 4], vec![]);
        node("TextBox", name, [0., 0., 60., 14.], vec![text])
    }
    fn assets() -> LegacyAssets {
        let window = vec![
            node("Image", "backdrop", [0., 0., 300., 380.], vec![]),
            label("bot name"),
            node("Grid", "control grid", [0., 20., 248., 210.], vec![]),
            node("Button", "stray button", [0., 0., 300., 380.], vec![]),
        ];
        let cell = vec![
            node("Image", "control img", [0., 0., 40., 40.], vec![]),
            label("control name"),
            label("control input"),
        ];
        let mut assets = LegacyAssets::default();
        for (file, widget) in [
            (
                "common/controls_reminder.gib",
                node("Window", "controls reminder", [0., 0., 300., 380.], window),
            ),
            (
                "botlab/control_cell.gib",
                node("Group", "control grp", [0., 0., 62., 70.], cell),
            ),
        ] {
            assets.widgets.insert(file.into(), Arc::new(widget));
        }
        assets
    }
    fn game(page: Page) -> App {
        let mut app = App::new();
        app.insert_resource(Navigation {
            page,
            back: Page::Main,
        })
        .insert_resource(Session {
            local_slot: Some(1),
            robots: vec![
                instance(1, robot("Opponent", &[])),
                instance(
                    2,
                    robot(
                        "Mine",
                        &[
                            ("Drive", [1, 0], 1, &[17, 31]),
                            ("Fire", [3, 2], 4, &[57]),
                            ("Hold", [0, 1], 2, &[44]),
                        ],
                    ),
                ),
            ],
            ..default()
        })
        .insert_resource(Garage::simulation(instance(
            0,
            robot("Prototype", &[("Turn", [0, 0], 1, &[203, 205])]),
        )))
        .insert_resource(assets())
        .init_resource::<Editor>()
        .init_resource::<ControlsReminder>()
        .init_resource::<ButtonInput<KeyCode>>()
        .add_systems(Update, update);
        app
    }
    fn is_open(app: &App) -> bool {
        app.world().resource::<ControlsReminder>().is_open()
    }
    /// Whether the reminder is open after one press of F1.
    fn f1(app: &mut App) -> bool {
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.press(KeyCode::F1);
        app.update();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.update();
        is_open(app)
    }
    fn go(app: &mut App, page: Page, back: Page) {
        *app.world_mut().resource_mut::<Navigation>() = Navigation { page, back };
        app.update();
    }
    fn shown(widget: &Widget, name: &str) -> String {
        let mut value = String::new();
        widget
            .find(name)
            .unwrap_or_else(|| panic!("no {name}"))
            .visit(&mut |w| value += w.value("_Text"));
        value
    }
    fn bot_name(app: &App) -> String {
        let reminder = app.world().resource::<ControlsReminder>();
        shown(reminder.ui.root.as_ref().unwrap(), "bot name")
    }

    #[test]
    fn f1_shows_the_local_players_robot_and_its_wired_controls() {
        let mut app = game(Page::Match);
        app.update();
        assert!(!is_open(&app));
        assert!(f1(&mut app));
        assert_eq!(bot_name(&app), "Mine");
        let reminder = app.world().resource::<ControlsReminder>();
        let cells = &reminder.ui.cells["control grid"];
        assert_eq!(cells.len(), 12);
        let wired: Vec<_> = cells
            .iter()
            .enumerate()
            .filter_map(|(slot, cell)| {
                let cell = cell.template.as_ref()?;
                let image = cell.find("control img").unwrap().value("_Filename");
                Some((
                    slot,
                    image.to_string(),
                    shown(cell, &format!("control name:{slot}")),
                    shown(cell, "control input"),
                ))
            })
            .collect();
        let expected = [
            (1, "botlab/ctrl_analog.bmp", "Drive", "W / S"),
            (4, "botlab/ctrl_switch.bmp", "Hold", "Key 44"),
            (11, "botlab/ctrl_button.bmp", "Fire", "Space"),
        ]
        .map(|(slot, image, name, keys)| (slot, image.into(), name.into(), keys.into()));
        assert_eq!(wired, expected);
        assert!(!f1(&mut app));
    }

    #[test]
    fn a_spectator_has_no_controls_to_show() {
        let mut app = game(Page::Match);
        app.world_mut().resource_mut::<Session>().local_slot = None;
        assert!(!f1(&mut app));
    }

    #[test]
    fn pausing_keeps_the_reminder_and_leaving_the_match_closes_it() {
        for end in [
            Page::Results,
            Page::Exhibition,
            Page::Event,
            Page::Multiplayer,
            Page::Main,
        ] {
            let mut app = game(Page::Match);
            assert!(f1(&mut app));
            for (page, back) in [
                (Page::Pause, Page::Match),
                (Page::Settings, Page::Pause),
                (Page::Settings, Page::Match),
            ] {
                go(&mut app, page, back);
                assert!(f1(&mut app), "F1 reached the match under {page:?}");
            }
            go(&mut app, end, Page::Main);
            assert!(!is_open(&app), "still open on {end:?}");
            assert!(!f1(&mut app), "opened on {end:?}");
            go(&mut app, Page::Match, Page::Main);
            assert!(!is_open(&app), "the next match starts with it closed");
        }
    }

    #[test]
    fn test_robot_shows_the_robot_in_the_garage_until_the_player_leaves_it() {
        let mut app = game(Page::Workshop);
        assert!(!f1(&mut app), "F1 belongs to Test Robot only");
        app.world_mut().resource_mut::<Editor>().mode = Mode::Test;
        assert!(f1(&mut app));
        assert_eq!(bot_name(&app), "Prototype");
        assert!(!f1(&mut app));
        assert!(f1(&mut app));
        app.world_mut().resource_mut::<Editor>().mode = Mode::Wiring;
        app.update();
        assert!(!is_open(&app));
    }

    #[test]
    fn an_open_reminder_follows_the_robot_the_garage_loads() {
        let mut app = game(Page::Workshop);
        app.world_mut().resource_mut::<Editor>().mode = Mode::Test;
        assert!(f1(&mut app));
        for (name, control) in [("Prototype", "Steer"), ("Imported", "Steer")] {
            app.world_mut().resource_mut::<Garage>().document =
                Some(robot(name, &[(control, [0, 0], 1, &[203, 205])]));
            app.update();
            assert_eq!(bot_name(&app), name);
            let ui = &app.world().resource::<ControlsReminder>().ui;
            let cell = ui.cells["control grid"][0].template.as_ref().unwrap();
            assert_eq!(shown(cell, "control name:0"), control);
        }
        let revision = app.world().resource::<ControlsReminder>().ui.revision;
        app.update();
        let reminder = app.world().resource::<ControlsReminder>();
        assert_eq!(reminder.ui.revision, revision, "redrawn without a change");
    }

    #[test]
    fn clicks_reach_the_screen_below_an_open_reminder() {
        let mut app = game(Page::Match);
        assert!(f1(&mut app));
        let hud = State {
            root: Some(Arc::new(node(
                "Button",
                "skip button",
                [100., 100., 80., 20.],
                vec![],
            ))),
            ..default()
        };
        let assets = app.world().resource::<LegacyAssets>();
        let mut frame = layout::compose(assets, &hud, 800, 600);
        let before = frame.pixels.rgba.clone();
        layout::overlay(
            &mut frame,
            assets,
            &app.world().resource::<ControlsReminder>().ui,
        );
        assert!(frame.pixels.rgba != before, "the reminder was not drawn");
        let names: Vec<_> = frame.hits.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, ["skip button"]);
    }

    #[test]
    #[ignore = "requires original UI files"]
    fn original_window_shows_all_twelve_controls_whole_above_the_key_legend() {
        let assets = LegacyAssets::load(&crate::test_assets::game_dir()).unwrap();
        let slots: Vec<_> = (0..12)
            .map(|i| ("Drive", [i % 4, i / 4], 1, &[17, 31][..]))
            .collect();
        let mut reminder = ControlsReminder::default();
        reminder.open(&robot("Mine", &slots), &assets);
        let mut state = reminder.ui;
        let window = (*state.root.take().unwrap()).clone();
        state.root = Some(Arc::new(node(
            "Group",
            "",
            [0., 0., 800., 600.],
            vec![window],
        )));
        let frame = layout::compose(&assets, &state, 800, 600);
        let count = |area: Rect, colour: fn(&[u8]) -> bool| {
            let mut pixels = 0;
            for y in area.min.y as usize..area.max.y as usize {
                for x in area.min.x as usize..area.max.x as usize {
                    pixels += usize::from(colour(&frame.pixels.rgba[(y * 800 + x) * 4..][..4]));
                }
            }
            pixels
        };
        // The key captions are orange, the robot's name and the legend are white.
        let orange = |p: &[u8]| p[0] > 200 && (90..160).contains(&p[1]) && p[2] < 110;
        let white = |p: &[u8]| p[..3].iter().all(|&c| c > 200);
        let grid = frame.regions["control grid"];
        let rows = [0., 1., 2.].map(|row| {
            let top = grid.min + Vec2::Y * row * 66.;
            count(Rect::from_corners(top, top + Vec2::new(248., 66.)), orange)
        });
        assert!(rows[0] > 100, "{rows:?}");
        assert_eq!(rows, [rows[0]; 3], "a row of keys is cut off");
        assert!(count(frame.regions["bot name"], white) > 20);
        assert!(count(frame.regions["common keys group"], white) > 500);
    }
}
