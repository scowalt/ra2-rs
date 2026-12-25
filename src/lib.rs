mod battle;
mod camera_light;
mod config;
mod content;
mod controls_reminder;
mod damage;
mod desktop;
mod destruction;
mod device_check;
mod editor;
mod effects;
mod exhibition;
mod frontend;
mod gamepad;
mod gameplay;
mod garage;
mod launch;
mod legacy_ui;
mod multiplayer;
mod plugins;
mod settings;
mod shutdown;
mod team_hq;
#[cfg_attr(not(mobile), allow(dead_code))]
mod touch;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod trackpad;
mod ui_sound;
mod workshop_check;

#[cfg(test)]
mod test_assets;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
pub use ios::ios_main;
#[cfg(any(mobile, target_os = "macos", test))]
mod unzip;

use bevy::{diagnostic::FrameTimeDiagnosticsPlugin, prelude::*};
use bevy_rapier3d::prelude::*;

const STEP: f64 = 1.0 / 120.0;

#[derive(Resource, Clone, Default)]
pub struct Options {
    pub smoke_test: bool,
    pub config: std::path::PathBuf,
    pub game_dir: std::path::PathBuf,
    pub settings_file: std::path::PathBuf,
    pub editor: bool,
    pub editor_file: Option<std::path::PathBuf>,
    pub editor_smoke_test: bool,
    pub workshop_check: bool,
    pub exhibition_check: bool,
    pub event_check: bool,
    pub device_check: bool,
    pub multiplayer_check: bool,
    pub destruction: bool,
    pub destruction_check: bool,
    pub damage_demo: bool,
    pub damage_check: bool,
    /// Ids of plugins that are on for this run only, on top of the saved settings.
    pub plugins: std::collections::BTreeSet<String>,
}

/// Command-line entry point shared by every desktop platform.
pub fn desktop_main() {
    if std::env::args_os()
        .skip(1)
        .any(|a| a == "--help" || a == "-h")
    {
        println!("{}", launch::USAGE);
        return;
    }
    if std::env::args_os().skip(1).any(|a| a == "--font-license") {
        print!(include_str!("../assets/fonts/Ubuntu-LICENSE.txt"));
        return;
    }
    if std::env::args_os().skip(1).any(|a| a == "--version") {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return;
    }
    let options = Options::parse().unwrap_or_else(|error| {
        eprintln!(
            "{error}

{}",
            launch::USAGE
        );
        std::process::exit(2);
    });
    run(options);
}

/// Starts the game with already-resolved options (used by desktop and Android).
pub fn run(options: Options) {
    if options.damage_demo {
        if let Err(error) = damage::run(options) {
            eprintln!("Cannot start damage demo: {error}");
            std::process::exit(1);
        }
        return;
    }
    if options.destruction {
        if let Err(error) = destruction::run(options) {
            eprintln!("Cannot start destruction demo: {error}");
            std::process::exit(1);
        }
        return;
    }
    let config = config::Config::load(&options.config).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let store = settings::SettingsStore(options.settings_file.clone());
    let offscreen_check = options.workshop_check
        || options.exhibition_check
        || options.event_check
        || options.device_check
        || options.multiplayer_check;
    let preferences = if offscreen_check {
        // These checks render to an 800x600 texture and inject logical window coordinates.
        settings::EngineSettings {
            resolution: [800, 600],
            ..Default::default()
        }
    } else if options.smoke_test || options.editor_smoke_test {
        settings::EngineSettings::default()
    } else {
        store.load()
    };
    let mut window = Window {
        title: env!("CARGO_PKG_NAME").into(),
        mode: preferences.window_mode(),
        present_mode: preferences.present_mode(),
        ..default()
    };
    window
        .resolution
        .set_physical_resolution(preferences.resolution[0], preferences.resolution[1]);
    let mut app = App::new();
    app.insert_resource(options)
        .insert_resource(config)
        .insert_resource(preferences)
        .insert_resource(store)
        .insert_resource(ClearColor(Color::srgb(0.045, 0.065, 0.10)));
    let engine = desktop::plugins(window);
    if offscreen_check {
        app.add_plugins(engine.disable::<bevy::winit::WinitPlugin>())
            .add_plugins(bevy::app::ScheduleRunnerPlugin::run_loop(
                std::time::Duration::from_secs_f64(1. / 60.),
            ));
    } else {
        app.add_plugins(engine);
    }
    app.add_plugins((
        shutdown::ShutdownPlugin,
        FrameTimeDiagnosticsPlugin::new(120),
        RapierDiagnosticsPlugin::default().in_schedule(FixedUpdate),
        frontend::FrontendPlugin,
        ui_sound::UiSoundPlugin,
        legacy_ui::LegacyUiPlugin,
        team_hq::TeamHqPlugin,
        editor::EditorPlugin,
        garage::GaragePlugin,
        gameplay::GameplayPlugin,
        battle::BattlePlugin,
        controls_reminder::ControlsReminderPlugin,
        multiplayer::MultiplayerPlugin,
        exhibition::ExhibitionPlugin,
        gamepad::GamepadPlugin,
    ));
    app.add_plugins((
        effects::EffectsPlugin,
        arena_runtime::baked_light::BakedLightPlugin,
    ));
    app.add_plugins(plugins::PluginLayer);
    #[cfg(mobile)]
    app.add_plugins(touch::TouchPlugin);
    #[cfg(target_os = "ios")]
    app.add_plugins((
        bevy_gamepad::GamepadPlugin,
        bevy_ios_app_delegate::IosAppDelegatePlugin,
    ));
    #[cfg(target_os = "macos")]
    app.add_plugins(trackpad::TrackpadPlugin);
    #[cfg(target_os = "ios")]
    ios::gate(&mut app);
    if app.world().resource::<Options>().workshop_check {
        app.add_plugins(workshop_check::WorkshopCheckPlugin);
    }
    if app.world().resource::<Options>().exhibition_check {
        app.add_plugins(exhibition::check::CheckPlugin);
    }
    if app.world().resource::<Options>().event_check {
        app.add_plugins(team_hq::event::check::CheckPlugin);
    }
    if app.world().resource::<Options>().device_check {
        app.add_plugins(device_check::DeviceCheckPlugin);
    }
    if app.world().resource::<Options>().multiplayer_check {
        app.add_plugins(multiplayer::check::CheckPlugin);
    }
    app.run();
}
