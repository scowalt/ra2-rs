//! Everything that goes beyond the original game, one plugin per file, all of them off until the
//! player switches them on. `docs/PLUGINS.md` says how to add one.
//!
//! The layer may use the core. The core never names the layer: where a plugin needs something from
//! it, the core gets a small extension point that does nothing by default.
mod auto_gamepad;
mod check;
mod commentary;
mod computer_takeover;
mod cut_fades;
mod enhanced_menus;
mod fps_counter;
mod keep_selected_part;
#[cfg(any(target_os = "ios", test))]
mod keyboard_arrows;
mod league_promotion;
mod round_calls;
mod shared_textures;
mod smart_driving;
mod turning_prize;
mod twelve_control_wiring;

use crate::{
    Options,
    frontend::options::{PluginItem, PluginList},
    settings::EngineSettings,
};
use bevy::{
    ecs::{schedule::ScheduleConfigs, system::ScheduleSystem},
    prelude::*,
};

struct Registered {
    /// What the player reads about the plugin.
    item: PluginItem,
    /// Adds the plugin's systems, each of them through `while_on`, so that a switch needs no
    /// restart.
    add: fn(&mut App),
}
const REGISTRY: &[Registered] = &[
    Registered {
        item: PluginItem {
            id: commentary::ID,
            name: "Battle Commentary",
            description: "The announcer remarks on hits, flips and knockouts",
        },
        add: commentary::add,
    },
    Registered {
        item: PluginItem {
            id: round_calls::ID,
            name: "Round Calls",
            description: "The announcer opens each round of an event",
        },
        add: round_calls::add,
    },
    Registered {
        item: PluginItem {
            id: cut_fades::ID,
            name: "Fades Between Shots",
            description: "Arena introductions dip to black at camera cuts",
        },
        add: cut_fades::add,
    },
    Registered {
        item: PluginItem {
            id: fps_counter::ID,
            name: "FPS Counter",
            description: "Show frames per second during a match",
        },
        add: fps_counter::add,
    },
    Registered {
        item: PluginItem {
            id: auto_gamepad::ID,
            name: "Automatic Gamepad",
            description: "Map keys to the pad and fill in for missing pads",
        },
        add: auto_gamepad::add,
    },
    Registered {
        item: PluginItem {
            id: enhanced_menus::ID,
            name: "Enhanced Menus",
            description: "Quick Import in Team HQ and Repair All at the bench",
        },
        add: enhanced_menus::add,
    },
    Registered {
        item: PluginItem {
            id: turning_prize::ID,
            name: "Turning Prize",
            description: "The prize turns on its pedestal",
        },
        add: turning_prize::add,
    },
    Registered {
        item: PluginItem {
            id: league_promotion::ID,
            name: "League Promotion",
            description: "Each Golden Sawblade moves the team up a league",
        },
        add: league_promotion::add,
    },
    Registered {
        item: PluginItem {
            id: computer_takeover::ID,
            name: "Computer Takeover",
            description: "The computer drives on for a player who leaves online",
        },
        add: computer_takeover::add,
    },
    Registered {
        item: PluginItem {
            id: shared_textures::ID,
            name: "Shared Part Textures",
            description: "Online players see each other's custom part textures",
        },
        add: shared_textures::add,
    },
    Registered {
        item: PluginItem {
            id: twelve_control_wiring::ID,
            name: "12-Control Wiring",
            description: "Always show four columns in Wiring",
        },
        add: twelve_control_wiring::add,
    },
    Registered {
        item: PluginItem {
            id: keep_selected_part::ID,
            name: "Keep Selected Part",
            description: "Keep the selected part when changing categories",
        },
        add: keep_selected_part::add,
    },
    #[cfg(any(target_os = "ios", test))]
    Registered {
        item: PluginItem {
            id: keyboard_arrows::ID,
            name: "Keyboard Arrows",
            description: "Swap reversed arrow keys on an iPad keyboard",
        },
        add: keyboard_arrows::add,
    },
    Registered {
        item: PluginItem {
            id: smart_driving::ID,
            name: "Smart Driving",
            description: "Robots avoid the pit on Bridge of Doom only",
        },
        add: smart_driving::add,
    },
];

/// Switched on in the settings, or for this run by `--plugins`.
fn is_on(id: &str, settings: &EngineSettings, options: &Options) -> bool {
    settings.plugins.contains(id) || options.plugins.contains(id)
}
/// Runs each of these systems only while the plugin is on. Options can switch it between two of
/// them, so the later one must ask again: `run_if` on the whole group would ask only once.
fn while_on<M>(
    id: &'static str,
    systems: impl IntoScheduleConfigs<ScheduleSystem, M>,
) -> ScheduleConfigs<ScheduleSystem> {
    systems.distributive_run_if(on(id))
}
fn on(id: &'static str) -> impl Fn(Res<EngineSettings>, Res<Options>) -> bool + Clone {
    move |settings, options| is_on(id, &settings, &options)
}

pub struct PluginLayer;
impl Plugin for PluginLayer {
    fn build(&self, app: &mut App) {
        let options = app.world().resource::<Options>();
        let settings = app.world().resource::<EngineSettings>();
        for id in options.plugins.union(&settings.plugins) {
            if !REGISTRY.iter().any(|plugin| plugin.item.id == id) {
                let known: Vec<_> = REGISTRY.iter().map(|plugin| plugin.item.id).collect();
                warn!("Ignoring unknown plugin {id}; known: {}", known.join(", "));
            }
        }
        if options.event_check {
            app.add_plugins(check::CheckPlugin);
        }
        app.insert_resource(PluginList {
            items: REGISTRY.iter().map(|plugin| plugin.item).collect(),
            video_switch: Some(fps_counter::ID),
        });
        for plugin in REGISTRY {
            (plugin.add)(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeSet, path::Path};

    /// Adds one plugin to a test app, switched on or left as it is by default.
    pub fn install(app: &mut App, id: &'static str, enabled: bool) {
        let mut settings = EngineSettings::default();
        assert!(settings.plugins.is_empty(), "a plugin is on by default");
        if enabled {
            settings.plugins.insert(id.into());
        }
        app.insert_resource(settings).init_resource::<Options>();
        let plugin = REGISTRY.iter().find(|plugin| plugin.item.id == id).unwrap();
        (plugin.add)(app);
    }

    #[test]
    fn every_plugin_has_its_own_id_and_says_what_it_does() {
        let ids: BTreeSet<_> = REGISTRY.iter().map(|plugin| plugin.item.id).collect();
        assert_eq!(ids.len(), REGISTRY.len(), "two plugins share an id");
        for Registered { item, .. } in REGISTRY {
            assert!(
                !item.id.is_empty()
                    && item
                        .id
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{} is saved in the settings file and typed after --plugins",
                item.id
            );
            assert!(!item.name.is_empty(), "{}", item.id);
            let length = item.description.len();
            assert!(
                (1..=55).contains(&length),
                "{}: one line in Options",
                item.id
            );
        }
    }

    #[test]
    fn a_plugin_is_on_when_the_settings_or_the_launch_option_name_it() {
        #[derive(Resource, Default)]
        struct Ran(usize);
        let runs = |saved: &[&str], launched: &[&str]| {
            let set = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect();
            let mut app = App::new();
            app.insert_resource(EngineSettings {
                plugins: set(saved),
                ..default()
            })
            .insert_resource(Options {
                plugins: set(launched),
                ..default()
            })
            .init_resource::<Ran>()
            .add_systems(Update, while_on("a", |mut ran: ResMut<Ran>| ran.0 += 1));
            app.update();
            app.world().resource::<Ran>().0 == 1
        };
        assert!(!runs(&[], &[]));
        assert!(!runs(&["b"], &["from-another-version"]));
        assert!(runs(&["a"], &[]));
        assert!(runs(&[], &["a"]));
    }

    #[test]
    fn a_switch_counts_for_the_next_system_of_the_same_frame() {
        fn off(mut settings: ResMut<EngineSettings>) {
            settings.plugins.clear();
        }
        fn first() {}
        fn second() {
            panic!("ran after the plugin was switched off");
        }
        let mut app = App::new();
        app.insert_resource(EngineSettings {
            plugins: ["a".into()].into(),
            ..default()
        })
        .init_resource::<Options>()
        .add_systems(
            Update,
            (while_on("a", (first.before(off), second.after(off))), off),
        );
        app.update();
    }

    #[test]
    fn every_plugin_adds_its_systems_through_while_on() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/plugins");
        for Registered { item, .. } in REGISTRY {
            let path = folder.join(item.id.replace('-', "_"));
            let mut files = vec![];
            if item.id == enhanced_menus::ID {
                crate::content::scan(&path, &mut files).unwrap();
                assert!(!files.is_empty());
            } else {
                files.push(path.with_extension("rs"));
            }
            for file in files {
                let code = std::fs::read_to_string(&file).unwrap();
                assert!(
                    code.contains("while_on(") && !code.contains("run_if(on("),
                    "{} does not notice a switch in the middle of a frame",
                    file.display()
                );
            }
        }
    }

    /// Why `code` depends on the layer, if it does. Everything here but `PluginLayer` is private,
    /// so other code can reach the layer only by that name or by an id.
    fn names_the_layer(code: &str) -> bool {
        let path = code.match_indices("plugins::").any(|(at, _)| {
            // `desktop::plugins::<T>()` and `my_plugins::x` are something else.
            let before = code[..at].trim_end_matches("crate::").chars().next_back();
            !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':')
        });
        path || code.contains("PluginLayer")
            || REGISTRY
                .iter()
                .any(|plugin| code.contains(&format!("\"{}\"", plugin.item.id)))
    }

    #[test]
    fn the_boundary_test_sees_every_way_to_name_the_layer() {
        for code in [
            "use crate::plugins::PluginLayer;",
            "crate::plugins::commentary::ID",
            "if settings.plugins.contains(\"turning-prize\") {",
            "app.add_plugins(PluginLayer)",
        ] {
            assert!(names_the_layer(code), "{code}");
        }
        for code in [
            "app.add_plugins(crate::desktop::plugins(window))",
            "pub plugins: BTreeSet<String>,",
            "settings.plugins.insert(id)",
        ] {
            assert!(!names_the_layer(code), "{code}");
        }
    }

    #[test]
    fn the_core_never_names_the_plugin_layer() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = vec![];
        for folder in ["src", "crates"] {
            crate::content::scan(&root.join(folder), &mut files).unwrap();
        }
        let core: Vec<_> = files
            .iter()
            .filter(|file| file.extension().is_some_and(|e| e == "rs"))
            .filter(|file| {
                !file.starts_with(root.join("src/plugins")) && **file != root.join("src/lib.rs")
            })
            .collect();
        assert!(core.len() > 100, "only {} files were read", core.len());
        // These store and show the switches. Nothing else in the core may ask about them.
        let switches = [
            "src/settings.rs",
            "src/launch.rs",
            "src/frontend/options.rs",
        ];
        let mut found = vec![];
        for file in core {
            let text = std::fs::read_to_string(file).unwrap();
            let reads = !switches.iter().any(|path| **file == root.join(path));
            for (number, line) in text.lines().enumerate() {
                if names_the_layer(line) || reads && line.contains(".plugins") {
                    let file = file.strip_prefix(root).unwrap().display();
                    found.push(format!("{file}:{}: {}", number + 1, line.trim()));
                }
            }
        }
        assert!(
            found.is_empty(),
            "The core names the plugin layer:\n{}\nWithout plugins the game is the original, so \
             the core must not know about them. Move the behaviour into src/plugins. If it needs \
             something from the core, add a small extension point there whose default is what the \
             original does, and use it from the plugin. See docs/PLUGINS.md.",
            found.join("\n")
        );
    }
}
