use super::while_on;
use crate::{
    editor::{Configure, Editor, catalog::Catalog, controls::select_component},
    legacy_ui::State,
};
use bevy::prelude::*;

pub(super) const ID: &str = "first-part-selection";

pub(super) fn add(app: &mut App) {
    app.add_systems(Update, while_on(ID, configure.in_set(Configure)));
}

fn configure(mut editor: ResMut<Editor>) {
    editor.layout.on_category_open = Some(select_first);
}

fn select_first(editor: &mut Editor, catalog: &Catalog, ui: &mut State) {
    ui.scroll.remove("components grid");
    if let Some(first) = catalog
        .browse(&editor.category, editor.experimental)
        .first()
    {
        select_component(editor, catalog, &first.key, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        editor::{
            Mode,
            controls::slot_tests::{mechanics_catalog, workshop_with_panels},
        },
        legacy_ui::{Events, UiEvent},
        plugins::tests::install,
        settings::EngineSettings,
    };

    #[test]
    fn opening_a_category_selects_the_first_visible_part_only_while_enabled() {
        let mut app = workshop_with_panels();
        app.insert_resource(mechanics_catalog());
        install(&mut app, ID, false);
        for (enabled, experimental, expected) in [
            (false, false, "board"),
            (true, false, "components/part.txt"),
            (true, true, "components/part2.txt"),
            (false, true, "board"),
        ] {
            let world = app.world_mut();
            world.resource_mut::<EngineSettings>().plugins =
                enabled.then(|| ID.into()).into_iter().collect();
            let mut editor = world.resource_mut::<Editor>();
            editor.mode = Mode::Components;
            editor.experimental = experimental;
            editor.category = "power".into();
            editor.component = "board".into();
            editor.selected = Some(1);
            editor.catalog_selection = false;
            world
                .resource_mut::<State>()
                .scroll
                .insert("components grid".into(), 5);
            world.resource_mut::<Events>().0.push(UiEvent::Activate {
                name: "mechanics button".into(),
                owner: String::new(),
                point: Vec2::ZERO,
                double: false,
            });
            app.update();
            let editor = app.world().resource::<Editor>();
            assert_eq!(editor.category, "mechanics");
            assert_eq!(editor.component, expected);
            assert_eq!(editor.catalog_selection, enabled);
            assert_eq!(editor.selected, (!enabled).then_some(1));
            let scroll = &app.world().resource::<State>().scroll;
            assert_eq!(scroll.get("components grid"), (!enabled).then_some(&5));
        }
    }
}
