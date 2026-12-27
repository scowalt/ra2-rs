use super::while_on;
use crate::editor::{Configure, Editor};
use bevy::prelude::*;

pub(super) const ID: &str = "keep-selected-part";

pub(super) fn add(app: &mut App) {
    app.add_systems(Update, while_on(ID, configure.in_set(Configure)));
}

fn configure(mut editor: ResMut<Editor>) {
    editor.layout.keep_selected_part = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        editor::controls::slot_tests::{component_click, workshop_with_selected_part},
        legacy_ui::State,
        plugins::tests::install,
        settings::EngineSettings,
    };

    #[test]
    fn category_changes_keep_the_selection_and_scroll_only_while_enabled() {
        let mut app = workshop_with_selected_part();
        install(&mut app, ID, true);
        component_click(&mut app, "mechanics button");
        let editor = app.world().resource::<Editor>();
        assert_eq!(editor.category, "mechanics");
        assert_eq!(editor.component, "board");
        assert_eq!(editor.selected, Some(1));
        assert!(!editor.catalog_selection);
        assert_eq!(app.world().resource::<State>().scroll["components grid"], 5);

        component_click(&mut app, "power button");
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .clear();
        component_click(&mut app, "mechanics button");
        let editor = app.world().resource::<Editor>();
        assert_eq!(editor.component, "components/part.txt");
        assert_eq!(editor.selected, None);
        assert!(editor.catalog_selection);
        let ui = app.world().resource::<State>();
        assert!(!ui.scroll.contains_key("components grid"));
    }
}
