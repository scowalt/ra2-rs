use super::while_on;
use crate::editor::{Configure, Editor};
use bevy::prelude::*;

pub(super) const ID: &str = "twelve-control-wiring";

pub(super) fn add(app: &mut App) {
    app.add_systems(Update, while_on(ID, reserve_column.in_set(Configure)));
}

fn reserve_column(mut editor: ResMut<Editor>) {
    editor.layout.reserve_fourth_column = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        editor::{
            Dialog, Mode,
            controls::{
                load, save,
                slot_tests::{wiring_click, workshop_with_panels},
            },
        },
        legacy_ui::State,
        plugins::tests::install,
        settings::EngineSettings,
    };

    fn cells(app: &App) -> usize {
        app.world().resource::<State>().cells["control grid"].len()
    }

    #[test]
    fn switching_off_clears_a_selection_in_the_empty_fourth_column() {
        let mut app = workshop_with_panels();
        install(&mut app, ID, false);
        app.update();
        assert_eq!(cells(&app), 9);
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .insert(ID.into());
        app.update();
        assert_eq!(cells(&app), 12);
        wiring_click(&mut app, "control:11");
        assert_eq!(
            app.world().resource::<Editor>().selected_control_slot,
            Some([3, 2])
        );
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .clear();
        app.update();
        assert_eq!(cells(&app), 9);
        assert_eq!(app.world().resource::<Editor>().selected_control_slot, None);
    }

    #[test]
    #[ignore = "requires Walrus from the original installation"]
    fn a_new_fourth_column_control_survives_saving_and_reopening_without_the_switch() {
        let mut app = workshop_with_panels();
        install(&mut app, ID, true);
        let source = crate::test_assets::game_dir().join("Teams/Team0/Bot5.bot");
        load(&mut app.world_mut().resource_mut::<Editor>(), &source).unwrap();
        app.update();
        wiring_click(&mut app, "control:11");
        wiring_click(&mut app, "new button");
        wiring_click(&mut app, "ok button");
        let mut editor = app.world_mut().resource_mut::<Editor>();
        let file = std::env::temp_dir().join(format!("ra2-twelve-{}.bot", std::process::id()));
        save(&mut editor, &file).unwrap();
        editor.start_over();
        editor.mode = Mode::Wiring;
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .clear();
        app.update();
        assert_eq!(cells(&app), 9);
        load(&mut app.world_mut().resource_mut::<Editor>(), &file).unwrap();
        std::fs::remove_file(file).unwrap();
        app.update();
        assert_eq!(cells(&app), 12);
        wiring_click(&mut app, "control:11");
        wiring_click(&mut app, "control:11");
        assert!(matches!(
            app.world().resource::<Editor>().dialog,
            Some(Dialog::Controller {
                position: [3, 2],
                creating: false,
                ..
            })
        ));
    }

    #[test]
    fn all_twelve_controls_remain_editable_after_switching_off() {
        let mut app = workshop_with_panels();
        install(&mut app, ID, true);
        for i in 1..12 {
            wiring_click(&mut app, ["new analog", "new switch", "new button"][i % 3]);
            wiring_click(&mut app, "ok button");
            let editor = app.world().resource::<Editor>();
            assert_eq!(
                editor.selected_control_slot,
                Some([(i % 4) as i32, (i / 4) as i32])
            );
            assert_eq!(editor.document.robot.controllers[0].name, "Fire");
        }
        wiring_click(&mut app, "new button");
        let Some(Dialog::Message(reason)) = &app.world().resource::<Editor>().dialog else {
            panic!("Adding a thirteenth control should report a full grid");
        };
        assert_eq!(reason, "The control grid is full");
        wiring_click(&mut app, "ok button");
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .clear();
        app.update();
        assert_eq!(cells(&app), 12);
        let robot = &app.world().resource::<Editor>().document.robot;
        assert_eq!(robot.controllers.len(), 12);
        for slot in ["control:3", "control:7", "control:11"] {
            wiring_click(&mut app, slot);
            wiring_click(&mut app, "delete button");
        }
        assert_eq!(cells(&app), 9);
        let robot = &app.world().resource::<Editor>().document.robot;
        assert_eq!(robot.controllers.len(), 9);
    }
}
