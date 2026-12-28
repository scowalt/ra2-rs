//! Engine preferences bound to the same native controls as HQ and the workshop.
use super::{Draft, Navigation, Page};
use crate::{
    legacy_ui::{
        self, Cell, State, UiEvent,
        assets::LegacyAssets,
        controls::{Controls, decorated, node, set},
        widgets::patch,
    },
    settings::EngineSettings,
};
use bevy::prelude::*;
use ra2_formats::gib::Widget;
use std::{collections::BTreeSet, sync::Arc};

#[derive(Resource, Default)]
pub(crate) struct OptionsUi(pub State);
#[derive(Resource, Default, PartialEq, Clone, Copy)]
pub(super) enum Tab {
    #[default]
    Video,
    Audio,
    Plugins,
}
/// Optional additions to the game, listed on a tab of their own. The original has none, and then
/// there is no such tab.
#[derive(Resource, Default)]
pub(crate) struct PluginList {
    pub items: Vec<PluginItem>,
    pub video_switch: Option<&'static str>,
}
#[derive(Clone, Copy)]
pub(crate) struct PluginItem {
    /// Saved in `EngineSettings::plugins` while the plugin is on.
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
}
const PLUGIN_LIST: &str = "settings/plugins";
const RESOLUTIONS: &[[u32; 2]] = &[
    [800, 600],
    [1024, 768],
    [1280, 720],
    [1280, 800],
    [1366, 768],
    [1600, 900],
    [1920, 1080],
    [2560, 1440],
    [3840, 2160],
];
fn resolutions(settings: &EngineSettings) -> Vec<[u32; 2]> {
    let mut values = RESOLUTIONS.to_vec();
    if !values.contains(&settings.resolution) {
        values.push(settings.resolution);
    }
    values.sort();
    values
}
#[allow(
    clippy::too_many_arguments,
    reason = "Preference controls bind application resources"
)]
pub(super) fn input(
    mut events: ResMut<legacy_ui::Events>,
    mut nav: ResMut<Navigation>,
    mut draft: ResMut<Draft>,
    mut applied: ResMut<EngineSettings>,
    plugins: Res<PluginList>,
    options: Res<crate::Options>,
    mut tab: ResMut<Tab>,
    mut overlay: ResMut<OptionsUi>,
    mut sounds: ResMut<crate::ui_sound::Sounds>,
    assets: Res<LegacyAssets>,
    mut status: ResMut<super::ui::Status>,
) {
    if nav.page != Page::Settings {
        return;
    }
    for event in std::mem::take(&mut events.0) {
        match event {
            UiEvent::Activate { name, owner, .. } => {
                sounds.play("Sounds/button_click.wav");
                match name.as_str() {
                    "video tab" => {
                        *tab = Tab::Video;
                        overlay.0.popup = None;
                    }
                    "audio tab" => {
                        *tab = Tab::Audio;
                        overlay.0.popup = None;
                    }
                    "plugins tab" => {
                        *tab = Tab::Plugins;
                        overlay.0.popup = None;
                    }
                    "ok button" => {
                        super::ui::dispatch(
                            super::ui::Action::Apply,
                            &mut nav,
                            &mut draft,
                            &mut applied,
                            &mut status,
                        );
                        super::ui::dispatch(
                            super::ui::Action::Back,
                            &mut nav,
                            &mut draft,
                            &mut applied,
                            &mut status,
                        );
                    }
                    "cancel button" => {
                        super::ui::dispatch(
                            super::ui::Action::Back,
                            &mut nav,
                            &mut draft,
                            &mut applied,
                            &mut status,
                        );
                    }
                    "settings/fullscreen" => draft.0.fullscreen = !draft.0.fullscreen,
                    "settings/vsync/off" => draft.0.vsync = false,
                    "settings/vsync/on" => draft.0.vsync = true,
                    "settings/shadows/off" => draft.0.shadows = false,
                    "settings/shadows/on" => draft.0.shadows = true,
                    "settings/effects/off" => draft.0.effects = false,
                    "settings/effects/on" => draft.0.effects = true,
                    "settings/damage_messages/off" => draft.0.damage_messages = false,
                    "settings/damage_messages/on" => draft.0.damage_messages = true,
                    "settings/event_size/2" => draft.0.event_size = 2,
                    "settings/event_size/4" => draft.0.event_size = 4,
                    "settings/video_plugin/off" | "settings/video_plugin/on" => {
                        if let Some(id) = plugins.video_switch
                            && !options.plugins.contains(id)
                        {
                            if name.ends_with("/on") {
                                draft.0.plugins.insert(id.into());
                            } else {
                                draft.0.plugins.remove(id);
                            }
                        }
                    }
                    _ if name.starts_with("plugin:") => {
                        let id = &name["plugin:".len()..];
                        if options.plugins.contains(id) {
                            continue;
                        }
                        if !draft.0.plugins.remove(id) {
                            draft.0.plugins.insert(id.into());
                        }
                    }
                    _ if owner == PLUGIN_LIST => {
                        let row = overlay.0.scroll.entry(owner).or_default();
                        if name.ends_with("Less") {
                            *row = row.saturating_sub(1);
                        } else if name.ends_with("Down") {
                            *row += 1;
                        }
                    }
                    _ => {
                        if let Some(choice) = name
                            .strip_prefix("choice:")
                            .and_then(|s| s.rsplit_once(':'))
                        {
                            let index = choice.1.parse::<usize>().unwrap_or(usize::MAX);
                            match choice.0 {
                                "settings/resolution" if !draft.0.fullscreen => {
                                    if let Some(value) = resolutions(&draft.0).get(index) {
                                        draft.0.resolution = *value;
                                    }
                                }
                                "settings/msaa" => {
                                    if let Some(value) = [1, 2, 4, 8].get(index) {
                                        draft.0.msaa = *value;
                                    }
                                }
                                "settings/appearance" => {
                                    if let Some(value) = assets.appearance_ids().get(index) {
                                        draft.0.ui_appearance = value.clone();
                                    }
                                }
                                _ => (),
                            }
                            overlay.0.popup = None;
                        } else {
                            let dropdown = if owner.starts_with("settings/") {
                                owner
                            } else {
                                name
                            };
                            if overlay.0.choices.contains_key(&dropdown)
                                && !overlay.0.disabled.contains(&dropdown)
                            {
                                overlay.0.popup = if overlay.0.popup.as_ref() == Some(&dropdown) {
                                    None
                                } else {
                                    Some(dropdown)
                                };
                            } else {
                                overlay.0.popup = None;
                            }
                        }
                    }
                }
                overlay.0.revision += 1;
            }
            UiEvent::Value { name, value } => {
                let position = value.parse::<f32>().unwrap_or(0.).clamp(0., 1.) * 100.;
                match name.as_str() {
                    "settings/music" => {
                        draft.0.music_volume =
                            crate::settings::volume_gain_percent(position.round())
                    }
                    "settings/game" => {
                        draft.0.game_volume = crate::settings::volume_gain_percent(position.round())
                    }
                    _ => (),
                }
            }
            UiEvent::Release { name, .. } if name == "settings/game" => {
                sounds.play("Sounds/button_click.wav")
            }
            _ => (),
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "Preference controls bind application resources"
)]
pub(super) fn sync(
    nav: Res<Navigation>,
    draft: Res<Draft>,
    applied: Res<EngineSettings>,
    tab: Res<Tab>,
    plugins: Res<PluginList>,
    options: Res<crate::Options>,
    mut assets: ResMut<LegacyAssets>,
    mut overlay: ResMut<OptionsUi>,
) {
    // Applying a resource set invalidates only presentation caches. Invalid ids fall
    // back to Original without destroying the player's saved preference.
    if applied.is_changed()
        && let Err(e) = assets.select_appearance(&applied.ui_appearance)
    {
        warn!("{e}; using Original");
        let _ = assets.select_appearance("original");
    }
    if !(nav.is_changed() || draft.is_changed() || tab.is_changed()) {
        return;
    }
    if nav.page != Page::Settings {
        overlay.0.revision += 1;
        return;
    }
    let plugins = Plugins {
        list: &plugins,
        this_run: &options.plugins,
    };
    if let Err(e) = build(&assets, &draft.0, *tab, plugins, &mut overlay.0) {
        warn!("Options UI: {e}");
    }
}
#[derive(Clone, Copy)]
pub(super) struct Plugins<'a> {
    list: &'a PluginList,
    /// Switched on by `--plugins` until the game closes, whatever the settings say.
    this_run: &'a BTreeSet<String>,
}
pub(super) fn build(
    assets: &LegacyAssets,
    settings: &EngineSettings,
    tab: Tab,
    plugins: Plugins,
    ui: &mut State,
) -> Result<(), String> {
    let controls = Controls(assets);
    let mut frame = (*assets.widget("common/options.gib")?).clone();
    // Both actions use the same reusable button prototype and typography.
    // Hide the imported instances and attach library instances at their native positions.
    patch(&mut frame, "ok button", "Visible", "false");
    patch(&mut frame, "cancel button", "Visible", "false");
    patch(&mut frame, "options content group", "Size", "327 0 202 0");
    ui.rebuild();
    ui.checked.insert("video tab".into(), tab == Tab::Video);
    ui.checked.insert("audio tab".into(), tab == Tab::Audio);
    if !plugins.list.items.is_empty() {
        plugins_tab(&mut frame, assets, tab == Tab::Plugins, ui);
    }
    let mut children = vec![];
    if tab == Tab::Plugins {
        children.push(plugin_list(&controls, settings, plugins, ui)?);
    } else if tab == Tab::Video {
        let video = plugins
            .list
            .items
            .iter()
            .find(|item| Some(item.id) == plugins.list.video_switch);
        let appearances = assets.appearance_ids();
        let pitch = if video.is_some() && appearances.len() > 1 {
            20.
        } else {
            22.
        };
        let row = |index: u8| 4. + f32::from(index) * pitch;
        children.push(controls.label("", "Screen Resolution", 4., 17.));
        children.push(controls.dropdown("settings/resolution", [157., 4., 147., 18.])?);
        ui.values.insert(
            "settings/resolution".into(),
            format!("{}x{}", settings.resolution[0], settings.resolution[1]),
        );
        ui.choices.insert(
            "settings/resolution".into(),
            resolutions(settings)
                .iter()
                .map(|r| format!("{}x{}", r[0], r[1]))
                .collect(),
        );
        if settings.fullscreen {
            ui.disabled.insert("settings/resolution".into());
        }
        children.push(controls.checkbox("settings/fullscreen", [158., row(1), 16., 16.])?);
        children.push(controls.label("", "Fullscreen", 182., row(1) + 13.));
        ui.checked
            .insert("settings/fullscreen".into(), settings.fullscreen);
        let switch = |on: bool| [("off", "Off", !on), ("on", "On", on)];
        let mut radios = vec![
            ("vsync", "VSync", row(2), switch(settings.vsync)),
            ("shadows", "Shadows", row(4), switch(settings.shadows)),
            ("effects", "Effects", row(5), switch(settings.effects)),
            (
                "damage_messages",
                "Status Messages",
                row(6),
                switch(settings.damage_messages),
            ),
        ];
        let mut event_y = row(7);
        if let Some(item) = video {
            let fixed = plugins.this_run.contains(item.id);
            let on = fixed || settings.plugins.contains(item.id);
            radios.push(("video_plugin", item.name, event_y, switch(on)));
            if fixed {
                ui.read_only.insert("settings/video_plugin/off".into());
                ui.read_only.insert("settings/video_plugin/on".into());
            }
            event_y += pitch;
        }
        radios.push((
            "event_size",
            "Event Size",
            event_y,
            [
                ("2", "2 Player", settings.event_size == 2),
                ("4", "4 Player", settings.event_size == 4),
            ],
        ));
        for (key, caption, y, choices) in radios {
            children.push(controls.label("", caption, 4., y + 13.));
            for ((suffix, label, checked), x) in choices.into_iter().zip([157., 246.]) {
                let name = format!("settings/{key}/{suffix}");
                children.push(controls.radio(&name, [x, y, 16., 16.])?);
                children.push(controls.label("", label, x + 24., y + 13.));
                ui.checked.insert(name, checked);
            }
        }
        children.push(controls.label("", "Anti-aliasing", 4., row(3) + 13.));
        children.push(controls.dropdown("settings/msaa", [157., row(3), 147., 18.])?);
        ui.values.insert(
            "settings/msaa".into(),
            if settings.msaa == 1 {
                "Off".into()
            } else {
                format!("MSAA {}x", settings.msaa)
            },
        );
        ui.choices.insert(
            "settings/msaa".into(),
            vec![
                "Off".into(),
                "MSAA 2x".into(),
                "MSAA 4x".into(),
                "MSAA 8x".into(),
            ],
        );
        if appearances.len() > 1 {
            let y = if video.is_some() { row(9) } else { 181. };
            children.push(controls.label("", "Interface", 4., y + 13.));
            children.push(controls.dropdown("settings/appearance", [157., y, 147., 18.])?);
            ui.values
                .insert("settings/appearance".into(), settings.ui_appearance.clone());
            ui.choices.insert("settings/appearance".into(), appearances);
        }
    } else {
        for (key, label, gain, y) in [
            ("music", "Music Volume", settings.music_volume, 30.),
            ("game", "Sound Effects", settings.game_volume, 100.),
        ] {
            children.push(controls.label("", label, 4., y));
            let name = format!("settings/{key}");
            children.push(controls.slider(&name, [4., y + 12., 300., 22.])?);
            let position = crate::settings::volume_position(gain);
            ui.values.insert(name, (position / 100.).to_string());
            children.push(controls.label("", &format!("{position:.0}%"), 267., y));
        }
    }
    ui.slots.insert(
        "options content group".into(),
        Arc::new(node(
            "Group",
            "settings/content",
            [0., 0., 327., 202.],
            children,
        )),
    );
    frame
        .children
        .push(controls.button("ok button", "OK", [226., 268., 75., 22.])?);
    frame
        .children
        .push(controls.button("cancel button", "Cancel", [312., 268., 75., 22.])?);
    ui.dialogs.push(Arc::new(frame));
    Ok(())
}

/// A third tab in the style of the two bitmaps of the original, which move left to make room.
fn plugins_tab(frame: &mut Widget, assets: &LegacyAssets, selected: bool, ui: &mut State) {
    let Some(mut tab) = decorated(frame, "audio tab").cloned() else {
        return;
    };
    for (name, x) in [("video tab", 4), ("audio tab", 89)] {
        patch(frame, name, "Position", &format!("{x} 0 8 0"));
    }
    set(&mut tab, "Name", "plugins tab");
    set(&mut tab, "Position", "174 0 8 0");
    for picture in &mut tab.children {
        // The original draws its four states with two bitmaps in different strengths.
        let ink = picture.value("_ForeColor").to_string();
        let lit = picture.value("_Filename").ends_with("bc.bmp");
        let mut face = node("Rectangle", "", [0., 0., 80., 32.], vec![]);
        set(&mut face, "Filled", "true");
        let strength = ink.rsplit(' ').next().unwrap_or("1");
        let shade = if lit {
            "0.38 0.33 0.56"
        } else {
            "0.36 0.36 0.36"
        };
        set(&mut face, "FillColor", format!("{shade} {strength}"));
        set(&mut face, "BorderWidth", 1);
        set(&mut face, "BorderColor", format!("0.2 0.2 0.2 {strength}"));
        let mut gear = node("Image", "", [4., 4., 24., 24.], vec![]);
        set(&mut gear, "_Filename", "common/little_gear.tga");
        set(&mut gear, "_Alpha", "true");
        set(&mut gear, "_ForeColor", &ink);
        let mut caption = Controls(assets).label("", "Plugins", 30., 21.);
        set(&mut caption, "_Font", "fg_dcn16");
        set(&mut caption, "_ForeColor", &ink);
        *picture = node("Group", "", [0., 0., 80., 32.], vec![face, gear, caption]);
    }
    ui.checked.insert("plugins tab".into(), selected);
    fn add(w: &mut Widget, group: &str, tab: &mut Option<Widget>) {
        if w.name() == group {
            w.children.extend(tab.take());
        }
        for inner in w.wrapped.as_deref_mut().into_iter().chain(&mut w.children) {
            add(inner, group, tab);
        }
    }
    add(frame, "option category", &mut Some(tab));
}
/// One row for each plugin. The whole row is its switch.
fn plugin_list(
    controls: &Controls,
    settings: &EngineSettings,
    plugins: Plugins,
    ui: &mut State,
) -> Result<Widget, String> {
    const SIZE: [f32; 2] = [312., 198.];
    let mut list = controls.prototype(
        "botlab/importbot.gib",
        "file list",
        PLUGIN_LIST,
        [0., 0., SIZE[0], SIZE[1]],
    )?;
    patch(&mut list, PLUGIN_LIST, "RowHeight", "33");
    patch(&mut list, PLUGIN_LIST, "BorderWidth", "0");
    // The scroll frame around the list has a size of its own.
    let mut layer = Some(&mut list);
    while let Some(widget) = layer {
        set(widget, "Position", "0 0 0 0");
        set(widget, "Size", format!("{} 0 {} 0", SIZE[0], SIZE[1]));
        layer = widget.wrapped.as_deref_mut();
    }
    let mut rows = vec![];
    for item in &plugins.list.items {
        let fixed = plugins.this_run.contains(item.id);
        let switch = format!("{PLUGIN_LIST}/{}", item.id);
        ui.checked
            .insert(switch.clone(), fixed || settings.plugins.contains(item.id));
        let description = if fixed {
            ui.read_only.insert(switch.clone());
            "On until the game closes (--plugins)"
        } else {
            item.description
        };
        let mut small = controls.label("", description, 26., 28.);
        set(&mut small, "_Font", "fg_mcn14");
        set(&mut small, "_ForeColor", "0.75 0.75 0.75 1");
        let row = vec![
            controls.checkbox(&switch, [4., 8., 16., 16.])?,
            controls.label("", item.name, 26., 14.),
            small,
        ];
        rows.push(Cell {
            key: if fixed {
                String::new()
            } else {
                format!("plugin:{}", item.id)
            },
            template: Some(Arc::new(node("Group", "", [0., 0., 0., 0.], row))),
            ..default()
        });
    }
    ui.cells.insert(PLUGIN_LIST.into(), rows);
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn controls_update_draft_cancel_discards_and_ok_commits() {
        let mut app = App::new();
        let saved = EngineSettings::default();
        app.insert_resource(Navigation {
            page: Page::Settings,
            back: Page::Workshop,
        })
        .insert_resource(saved.clone())
        .insert_resource(Draft(saved.clone()))
        .init_resource::<PluginList>()
        .init_resource::<crate::Options>()
        .init_resource::<legacy_ui::Events>()
        .init_resource::<OptionsUi>()
        .init_resource::<Tab>()
        .init_resource::<LegacyAssets>()
        .init_resource::<crate::ui_sound::Sounds>()
        .init_resource::<super::super::ui::Status>()
        .add_systems(Update, input);
        let click = |app: &mut App, name: &str| {
            app.world_mut()
                .resource_mut::<legacy_ui::Events>()
                .0
                .push(UiEvent::Activate {
                    name: name.into(),
                    owner: String::new(),
                    point: Vec2::ZERO,
                    double: false,
                });
            app.update();
        };
        click(&mut app, "settings/effects/off");
        assert!(!app.world().resource::<Draft>().0.effects);
        click(&mut app, "settings/effects/on");
        assert!(app.world().resource::<Draft>().0.effects);
        click(&mut app, "settings/effects/off");
        click(&mut app, "ok button");
        assert!(!app.world().resource::<EngineSettings>().effects);
        app.world_mut().resource_mut::<EngineSettings>().effects = true;
        app.world_mut().resource_mut::<Draft>().0.effects = true;
        app.world_mut().resource_mut::<Navigation>().page = Page::Settings;
        click(&mut app, "settings/vsync/on");
        assert!(app.world().resource::<Draft>().0.vsync);
        assert_eq!(*app.world().resource::<EngineSettings>(), saved);
        click(&mut app, "cancel button");
        assert_eq!(app.world().resource::<Navigation>().page, Page::Workshop);
        assert_eq!(*app.world().resource::<EngineSettings>(), saved);
        app.world_mut().resource_mut::<Navigation>().page = Page::Settings;
        click(&mut app, "choice:settings/msaa:3");
        click(&mut app, "settings/event_size/2");
        app.world_mut()
            .resource_mut::<legacy_ui::Events>()
            .0
            .push(UiEvent::Value {
                name: "settings/music".into(),
                value: "0.5".into(),
            });
        app.update();
        let draft = app.world().resource::<Draft>().0.clone();
        assert_eq!(draft.msaa, 8);
        assert_eq!(draft.event_size, 2);
        assert_eq!(
            draft.music_volume,
            crate::settings::volume_gain_percent(50.)
        );
        click(&mut app, "ok button");
        assert_eq!(*app.world().resource::<EngineSettings>(), draft);
    }
    #[test]
    fn damage_messages_apply_on_ok_and_revert_on_cancel() {
        let mut app = App::new();
        app.insert_resource(Navigation {
            page: Page::Pause,
            back: Page::Main,
        })
        .init_resource::<EngineSettings>()
        .insert_resource(Draft(EngineSettings::default()))
        .init_resource::<PluginList>()
        .init_resource::<crate::Options>()
        .init_resource::<legacy_ui::Events>()
        .init_resource::<OptionsUi>()
        .init_resource::<Tab>()
        .init_resource::<LegacyAssets>()
        .init_resource::<crate::ui_sound::Sounds>()
        .init_resource::<super::super::ui::Status>()
        .add_systems(Update, input);
        let visit = |app: &mut App, clicks: [&str; 2]| {
            let world = app.world_mut();
            *world.resource_mut::<Navigation>() = Navigation {
                page: Page::Settings,
                back: Page::Pause,
            };
            let applied = world.resource::<EngineSettings>().clone();
            world.resource_mut::<Draft>().0 = applied;
            for name in clicks {
                app.world_mut()
                    .resource_mut::<legacy_ui::Events>()
                    .0
                    .push(UiEvent::Activate {
                        name: name.into(),
                        owner: String::new(),
                        point: Vec2::ZERO,
                        double: false,
                    });
                app.update();
            }
            assert_eq!(app.world().resource::<Navigation>().page, Page::Pause);
            app.world().resource::<EngineSettings>().damage_messages
        };
        assert!(visit(
            &mut app,
            ["settings/damage_messages/off", "cancel button"]
        ));
        assert!(!visit(
            &mut app,
            ["settings/damage_messages/off", "ok button"]
        ));
        assert!(!visit(
            &mut app,
            ["settings/damage_messages/on", "cancel button"]
        ));
        assert!(visit(
            &mut app,
            ["settings/damage_messages/on", "ok button"]
        ));
    }
    fn plugin_list(video_switch: &'static str) -> PluginList {
        let items = ["a", "b", "c", "d", "e", "f", "g", "h"].map(|id| PluginItem {
            id,
            name: "Extra Display",
            description: "Show more information during a match",
        });
        PluginList {
            items: items.to_vec(),
            video_switch: Some(video_switch),
        }
    }
    #[test]
    fn plugins_switch_in_the_draft_and_apply_on_ok_only() {
        let mut app = App::new();
        let saved = EngineSettings {
            plugins: ["b".into(), "from-another-build".into()].into(),
            ..default()
        };
        app.insert_resource(Navigation {
            page: Page::Settings,
            back: Page::Pause,
        })
        .insert_resource(saved.clone())
        .insert_resource(Draft(saved.clone()))
        .insert_resource(plugin_list("a"))
        .init_resource::<crate::Options>()
        .init_resource::<legacy_ui::Events>()
        .init_resource::<OptionsUi>()
        .init_resource::<Tab>()
        .init_resource::<LegacyAssets>()
        .init_resource::<crate::ui_sound::Sounds>()
        .init_resource::<super::super::ui::Status>()
        .add_systems(Update, input);
        let click = |app: &mut App, name: &str, owner: &str| {
            app.world_mut()
                .resource_mut::<legacy_ui::Events>()
                .0
                .push(UiEvent::Activate {
                    name: name.into(),
                    owner: owner.into(),
                    point: Vec2::ZERO,
                    double: false,
                });
            app.update();
        };
        let applied = |app: &App| app.world().resource::<EngineSettings>().plugins.clone();
        let on = |app: &App| app.world().resource::<Draft>().0.plugins.contains("a");
        click(&mut app, "settings/video_plugin/on", "");
        click(&mut app, "settings/video_plugin/on", "");
        assert!(on(&app));
        click(&mut app, "plugins tab", "");
        assert!(*app.world().resource::<Tab>() == Tab::Plugins);
        click(&mut app, "plugin:a", PLUGIN_LIST);
        assert!(!on(&app));
        click(&mut app, "plugin:b", PLUGIN_LIST);
        click(&mut app, "video tab", "");
        click(&mut app, "settings/video_plugin/on", "");
        assert_eq!(applied(&app), saved.plugins);
        click(&mut app, "cancel button", "");
        assert_eq!(applied(&app), saved.plugins);

        app.world_mut().resource_mut::<Navigation>().page = Page::Settings;
        app.world_mut().resource_mut::<Draft>().0 = saved;
        click(&mut app, "settings/video_plugin/on", "");
        click(&mut app, "settings/video_plugin/off", "");
        click(&mut app, "settings/video_plugin/off", "");
        assert!(!on(&app));
        click(&mut app, "settings/video_plugin/on", "");
        click(&mut app, "plugin:b", PLUGIN_LIST);
        click(&mut app, "ok button", "");
        assert!(applied(&app).iter().eq(["a", "from-another-build"]));

        let scroll = |app: &App| app.world().resource::<OptionsUi>().0.scroll[PLUGIN_LIST];
        app.world_mut().resource_mut::<Navigation>().page = Page::Settings;
        click(&mut app, "settings/plugins/Down", PLUGIN_LIST);
        assert_eq!(scroll(&app), 1);
        click(&mut app, "settings/plugins/Less", PLUGIN_LIST);
        assert_eq!(scroll(&app), 0);

        app.world_mut()
            .resource_mut::<crate::Options>()
            .plugins
            .insert("a".into());
        click(&mut app, "settings/video_plugin/off", "");
        assert!(on(&app));
        app.world_mut().resource_mut::<Draft>().0.plugins.clear();
        click(&mut app, "settings/video_plugin/on", "");
        assert!(!on(&app));
        click(&mut app, "plugin:a", PLUGIN_LIST);
        click(&mut app, "ok button", "");
        assert!(applied(&app).is_empty());
    }
    #[test]
    fn the_plugins_tab_lists_what_is_installed_beside_the_original_tabs() {
        let Some(root) = std::env::var_os("RA2_GAME_DIR") else {
            return;
        };
        let assets = LegacyAssets::load(std::path::Path::new(&root)).unwrap();
        let plugins = Plugins {
            list: &plugin_list("c"),
            this_run: &["c".to_string()].into(),
        };
        let settings = EngineSettings {
            plugins: ["b".into()].into(),
            ..default()
        };
        let mut ui = State::default();
        let show = |ui: &mut State, tab, file| {
            build(&assets, &settings, tab, plugins, ui).unwrap();
            let frame = legacy_ui::layout::compose(&assets, ui, 800, 600);
            let hits = ["video tab", "audio tab", "plugins tab"]
                .map(|name| frame.hits.iter().find(|h| h.name == name).unwrap().rect);
            assert!(hits[0].max.x < hits[1].min.x && hits[1].max.x < hits[2].min.x);
            for hit in &frame.hits {
                let shown = hit.rect.intersect(hit.clip);
                assert_eq!(shown, hit.rect, "Clipped control {}", hit.name);
            }
            save_bmp(&frame.pixels, file);
            frame
        };
        let video = show(&mut ui, Tab::Video, "options-video-with-plugins.bmp");
        assert!(ui.checked["settings/video_plugin/on"]);
        assert!(
            !video
                .hits
                .iter()
                .any(|h| h.name.starts_with("settings/video_plugin/"))
        );
        let frame = show(&mut ui, Tab::Plugins, "options-plugins.bmp");
        let rows = |frame: &legacy_ui::layout::Frame| -> Vec<String> {
            let rows = frame.hits.iter().filter(|h| h.kind == "Cell");
            rows.map(|h| h.name.clone()).collect()
        };
        // The one from the command line stays as it is.
        assert_eq!(
            rows(&frame),
            ["plugin:a", "plugin:b", "plugin:d", "plugin:e", "plugin:f"]
        );
        let on = |id: &str| ui.checked[&format!("{PLUGIN_LIST}/{id}")];
        assert_eq!(["a", "b", "c"].map(on), [false, true, true]);
        assert_eq!(frame.scroll_limits[PLUGIN_LIST], 2);
        ui.scroll.insert(PLUGIN_LIST.into(), 2);
        let frame = show(&mut ui, Tab::Plugins, "options-plugins-scrolled.bmp");
        assert!(rows(&frame).contains(&"plugin:h".into()));
    }
    #[test]
    #[ignore = "requires the original Options layout (RA2_GAME_DIR)"]
    fn video_switch_fits_between_status_and_event_size_with_or_without_interface() {
        let mut assets = LegacyAssets::load(&crate::test_assets::game_dir()).unwrap();
        let root = std::env::temp_dir().join(format!("ra2-video-{}", arena_net_io::ip::nonce()));
        let theme = root.join(".ra2-rs/ui-themes/test");
        std::fs::create_dir_all(&theme).unwrap();
        std::fs::write(theme.join("theme.ron"), r#"(version:1,id:"test")"#).unwrap();
        let themed = legacy_ui::appearance::Appearances::load(&root, &assets.fonts).unwrap();
        std::fs::remove_dir_all(root).unwrap();
        let plugins = Plugins {
            list: &plugin_list("a"),
            this_run: &BTreeSet::new(),
        };
        for (appearance, pitch) in [(default(), 22.), (themed, 20.)] {
            assets.appearance = appearance;
            let mut ui = State::default();
            build(&assets, &default(), Tab::Video, plugins, &mut ui).unwrap();
            let frame = legacy_ui::layout::compose(&assets, &ui, 800, 600);
            let y = |name: &str| {
                let h = frame.hits.iter().find(|h| h.name == name).unwrap();
                assert_eq!(h.rect.intersect(h.clip), h.rect, "{name}");
                h.rect.min.y
            };
            let top = frame.regions["settings/resolution"].min.y;
            assert_eq!(y("settings/damage_messages/on"), top + 6. * pitch);
            assert_eq!(y("settings/video_plugin/on"), top + 7. * pitch);
            assert_eq!(y("settings/video_plugin/off"), top + 7. * pitch);
            assert!(ui.checked["settings/video_plugin/off"]);
            assert_eq!(y("settings/event_size/2"), top + 8. * pitch);
            if pitch == 20. {
                assert_eq!(y("settings/appearance"), top + 9. * pitch);
            }
        }
    }
    #[test]
    #[ignore = "requires the original Options layout (RA2_GAME_DIR)"]
    fn settings_of_the_original_have_its_captions() {
        let assets = LegacyAssets::load(&crate::test_assets::game_dir()).unwrap();
        let captions = |widget: &Widget| {
            let mut captions = BTreeSet::new();
            widget.visit(&mut |w| {
                captions.insert(w.value("_Text").to_string());
            });
            captions
        };
        let mut ui = State::default();
        let no_plugins = Plugins {
            list: &PluginList::default(),
            this_run: &BTreeSet::new(),
        };
        let settings = EngineSettings::default();
        build(&assets, &settings, Tab::Video, no_plugins, &mut ui).unwrap();
        let shown = captions(&ui.slots["options content group"]);
        let original = captions(&assets.widget("common/video_options.gib").unwrap());
        for caption in [
            "Screen Resolution",
            "Event Size",
            "2 Player",
            "4 Player",
            "Effects",
            "Status Messages",
        ] {
            assert!(original.contains(caption), "{caption}: {original:?}");
            assert!(shown.contains(caption), "{caption}: {shown:?}");
        }
    }
    #[test]
    fn native_options_geometry_fonts_and_resource_swap() {
        let Some(root) = std::env::var_os("RA2_GAME_DIR") else {
            return;
        };
        let mut assets = LegacyAssets::load(std::path::Path::new(&root)).unwrap();
        let mut ui = State::default();
        let settings = EngineSettings::default();
        let no_plugins = Plugins {
            list: &PluginList::default(),
            this_run: &BTreeSet::new(),
        };
        let main = assets.widget("mainmenu/mainmenu.gib").unwrap();
        ui.root = Some(main);
        let main = legacy_ui::layout::compose(&assets, &ui, 800, 600);
        save_bmp(&main.pixels, "main.bmp");
        for (tab, file) in [
            (Tab::Video, "options-video.bmp"),
            (Tab::Audio, "options-audio.bmp"),
        ] {
            build(&assets, &settings, tab, no_plugins, &mut ui).unwrap();
            let frame = legacy_ui::layout::compose(&assets, &ui, 800, 600);
            assert!(frame.hits.iter().any(|h| h.name == "ok button"));
            assert!(!frame.hits.iter().any(|h| h.name == "plugins tab"));
            for h in &frame.hits {
                assert!(
                    !h.rect.intersect(h.clip).is_empty(),
                    "Clipped control {}",
                    h.name
                );
            }
            if tab == Tab::Video {
                for name in ["settings/effects/off", "settings/effects/on"] {
                    assert!(frame.hits.iter().any(|h| h.name == name), "{name}");
                }
            }
            let expected = if tab == Tab::Video {
                "settings/resolution"
            } else {
                "settings/music"
            };
            assert!(frame.hits.iter().any(|h| h.name == expected));
            if tab == Tab::Video {
                for (size, checked) in [("2", false), ("4", true)] {
                    let name = format!("settings/event_size/{size}");
                    assert!(frame.hits.iter().any(|h| h.name == name));
                    assert_eq!(ui.checked[&name], checked);
                }
            }
            save_bmp(&frame.pixels, file);
        }
        for enabled in [true, false] {
            let settings = EngineSettings {
                damage_messages: enabled,
                ..default()
            };
            build(&assets, &settings, Tab::Video, no_plugins, &mut ui).unwrap();
            let frame = legacy_ui::layout::compose(&assets, &ui, 800, 600);
            for (name, checked) in [
                ("settings/damage_messages/on", enabled),
                ("settings/damage_messages/off", !enabled),
            ] {
                assert!(frame.hits.iter().any(|h| h.name == name));
                assert_eq!(ui.checked.get(name), Some(&checked));
            }
        }
        build(&assets, &settings, Tab::Video, no_plugins, &mut ui).unwrap();
        ui.popup = Some("settings/msaa".into());
        ui.focused = "preserved".into();
        let old = legacy_ui::layout::compose(&assets, &ui, 800, 600);
        assert_eq!(old.hits.iter().filter(|h| h.kind == "Choice").count(), 4);
        assert!(assets.select_appearance("missing").is_err());
        assets.select_appearance("original").unwrap();
        let new = legacy_ui::layout::compose(&assets, &ui, 800, 600);
        assert_eq!(old.pixels.rgba, new.pixels.rgba);
        assert_eq!(ui.focused, "preserved");
        assert_eq!(ui.popup.as_deref(), Some("settings/msaa"));
        let cold_font = assets.font("fg_mcn16").unwrap();
        let warm = LegacyAssets::load(std::path::Path::new(&root)).unwrap();
        assert_eq!(cold_font.rgba, warm.font("fg_mcn16").unwrap().rgba);
        assert_eq!(
            cold_font.measure("Robot Workshop"),
            warm.font("fg_mcn16").unwrap().measure("Robot Workshop")
        );
    }
    fn save_bmp(p: &legacy_ui::canvas::Pixels, file: &str) {
        let row = (p.width * 3).div_ceil(4) * 4;
        let mut data = vec![0u8; 54 + row * p.height];
        data[..2].copy_from_slice(b"BM");
        let size = data.len() as u32;
        for (offset, value) in [
            (2, size),
            (10, 54),
            (14, 40),
            (18, p.width as u32),
            (22, p.height as u32),
        ] {
            data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        data[26] = 1;
        data[28] = 24;
        for y in 0..p.height {
            for x in 0..p.width {
                let src = (y * p.width + x) * 4;
                let dst = 54 + (p.height - 1 - y) * row + x * 3;
                data[dst..dst + 3].copy_from_slice(&[
                    p.rgba[src + 2],
                    p.rgba[src + 1],
                    p.rgba[src],
                ]);
            }
        }
        std::fs::create_dir_all("logs/ui-reference").unwrap();
        std::fs::write(std::path::Path::new("logs/ui-reference").join(file), data).unwrap();
    }
}
