//! User preferences and runtime adapters, independent of the imported game settings.
use arena_runtime::baked_light::RobotShadow;
use bevy::{
    prelude::*,
    window::{MonitorSelection, PresentMode, WindowMode},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf};

// Keep saved linear percentages compatible with earlier settings files.
// Equal slider travel gives finer gain changes near silence.
pub(crate) fn volume_gain_percent(position: f32) -> f32 {
    ((10f32.powf(position.clamp(0., 100.) / 50.) - 1.) * (100. / 99.)).min(100.)
}
pub(crate) fn volume_position(gain_percent: f32) -> f32 {
    ((1. + 0.99 * gain_percent).log10() * 50.).round()
}

#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EngineSettings {
    pub version: u32,
    pub fullscreen: bool,
    pub resolution: [u32; 2],
    pub vsync: bool,
    pub msaa: u32,
    pub shadows: bool,
    /// The original "Graphic effects": sparks, shrapnel, smoke and chassis marks.
    pub effects: bool,
    /// No longer read. Kept so that settings files written before it was retired still load.
    pub diagnostics: bool,
    /// Show the match status bars, damage numbers and immobility warnings.
    pub damage_messages: bool,
    /// Most robots in a match of a competition event: 2 or 4. A run keeps the size it was entered
    /// with, so a change applies from the next event.
    pub event_size: usize,
    /// Logical presentation pack; gameplay never depends on this value.
    pub ui_appearance: String,
    /// Local player identity, restored before the multiplayer screen is built.
    pub multiplayer_name: String,
    /// Ids of the optional plugins that are switched on. An id this build doesn't know is kept.
    pub plugins: BTreeSet<String>,
    // Linear gain in percent. Older RON files store whole percentages.
    pub music_volume: f32,
    pub game_volume: f32,
}
impl Default for EngineSettings {
    fn default() -> Self {
        Self {
            version: 1,
            fullscreen: cfg!(mobile),
            resolution: [1600, 900],
            vsync: false,
            // Mobile GPUs: cheaper and safer defaults.
            msaa: if cfg!(mobile) { 1 } else { 4 },
            shadows: !cfg!(mobile),
            effects: true,
            diagnostics: true,
            damage_messages: true,
            event_size: 4,
            ui_appearance: "original".into(),
            multiplayer_name: "Player".into(),
            plugins: BTreeSet::new(),
            music_volume: volume_gain_percent(30.),
            game_volume: volume_gain_percent(30.),
        }
    }
}
impl EngineSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported settings version".into());
        }
        if !(640..=7680).contains(&self.resolution[0])
            || !(480..=4320).contains(&self.resolution[1])
        {
            return Err("Invalid window resolution".into());
        }
        if ![1, 2, 4, 8].contains(&self.msaa)
            || ![self.music_volume, self.game_volume]
                .into_iter()
                .all(|v| (0.0..=100.0).contains(&v))
        {
            return Err("Invalid MSAA or audio volume".into());
        }
        if ![2, 4].contains(&self.event_size) {
            return Err("Invalid event size".into());
        }
        Ok(())
    }
    pub fn window_mode(&self) -> WindowMode {
        if self.fullscreen {
            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
        } else {
            WindowMode::Windowed
        }
    }
    pub fn present_mode(&self) -> PresentMode {
        if self.vsync {
            PresentMode::AutoVsync
        } else {
            PresentMode::AutoNoVsync
        }
    }
    pub fn anti_aliasing(&self) -> Msaa {
        match self.msaa {
            2 => Msaa::Sample2,
            4 => Msaa::Sample4,
            8 => Msaa::Sample8,
            _ => Msaa::Off,
        }
    }
}

#[derive(Resource)]
pub struct SettingsStore(pub PathBuf);
impl SettingsStore {
    pub fn load(&self) -> EngineSettings {
        let result = std::fs::read_to_string(&self.0)
            .map_err(|e| e.to_string())
            .and_then(|s| ron::from_str::<EngineSettings>(&s).map_err(|e| e.to_string()))
            .and_then(|s| s.validate().map(|()| s));
        match result {
            Ok(s) => s,
            Err(e) => {
                if self.0.exists() {
                    warn!(
                        "Cannot load settings {}: {e}; using defaults",
                        self.0.display()
                    );
                }
                EngineSettings::default()
            }
        }
    }
    pub fn save(&self, settings: &EngineSettings) -> Result<(), String> {
        settings.validate()?;
        let data = ron::ser::to_string_pretty(settings, ron::ser::PrettyConfig::default())
            .map_err(|e| e.to_string())?;
        if let Some(parent) = self.0.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let temporary = self.0.with_extension("ron.tmp");
        std::fs::write(&temporary, data).map_err(|e| e.to_string())?;
        std::fs::rename(temporary, &self.0).map_err(|e| e.to_string())
    }
}

pub fn apply(
    settings: Res<EngineSettings>,
    store: Res<SettingsStore>,
    mut previous: Local<Option<EngineSettings>>,
    mut windows: Query<&mut Window>,
    // Bevy keys shared camera buffers by MSAA as well as the output target.
    // The window's overlay must share the scene's samples: otherwise a
    // non-clearing UI camera loads its own previous frame instead of the scene.
    mut cameras: Query<&mut Msaa, Or<(With<Camera3d>, With<crate::frontend::MenuCamera>)>>,
    mut lights: Query<&mut DirectionalLight, Without<crate::camera_light::CameraLight>>,
    mut robot_shadows: Query<&mut PointLight, With<RobotShadow>>,
) {
    // Each arena brings its own when a match starts.
    for mut light in &mut robot_shadows {
        if light.shadow_maps_enabled != settings.shadows {
            light.shadow_maps_enabled = settings.shadows;
        }
    }
    if previous.as_ref() == Some(&*settings) {
        return;
    }
    let old = previous.as_ref();
    for mut window in &mut windows {
        // Borderless fullscreen always follows the desktop resolution on Wayland.
        // Remember the independent window size for when the user leaves fullscreen.
        if old.is_none_or(|s| s.fullscreen != settings.fullscreen) {
            window.mode = settings.window_mode();
        }
        if !settings.fullscreen
            && old.is_none_or(|s| s.fullscreen || s.resolution != settings.resolution)
        {
            window
                .resolution
                .set_physical_resolution(settings.resolution[0], settings.resolution[1]);
        }
        if old.is_none_or(|s| s.vsync != settings.vsync) {
            window.present_mode = settings.present_mode();
        }
    }
    if old.is_none_or(|s| s.msaa != settings.msaa) {
        for mut msaa in &mut cameras {
            *msaa = settings.anti_aliasing();
        }
    }
    if old.is_none_or(|s| s.shadows != settings.shadows) {
        for mut light in &mut lights {
            light.shadow_maps_enabled = settings.shadows;
        }
    }
    if old.is_some() {
        if let Err(e) = store.save(&settings) {
            error!("Cannot save settings: {e}");
        } else {
            info!("Settings saved to {}", store.0.display());
        }
    }
    *previous = Some(settings.clone());
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_shadow_setting_reaches_a_match_that_starts_later() {
        let mut app = App::new();
        app.init_resource::<EngineSettings>()
            .insert_resource(SettingsStore(default()))
            .add_systems(Update, apply);
        app.update();
        let light = arena_runtime::baked_light::robot_shadow(Vec3::Y, 0);
        let light = app.world_mut().spawn(light).id();
        for on in [true, false] {
            app.world_mut().resource_mut::<EngineSettings>().shadows = on;
            app.update();
            let light = app.world().get::<PointLight>(light).unwrap();
            assert_eq!(light.shadow_maps_enabled, on);
        }
    }
    #[test]
    fn preferences_roundtrip_and_reject_incompatible_values() {
        let s = EngineSettings {
            fullscreen: true,
            msaa: 8,
            event_size: 2,
            music_volume: 0.,
            effects: false,
            damage_messages: false,
            plugins: ["one".into(), "from-a-later-build".into()].into(),
            ..default()
        };
        let restored: EngineSettings = ron::from_str(&ron::to_string(&s).unwrap()).unwrap();
        assert_eq!(s, restored);
        assert!(restored.validate().is_ok());
        let legacy: EngineSettings = ron::from_str("(version:1,music_volume:35)").unwrap();
        assert_eq!(legacy.multiplayer_name, "Player");
        assert!(
            legacy.effects,
            "files from before the option keep effects on"
        );
        assert_eq!(volume_position(legacy.game_volume), 30.);
        assert_eq!(volume_position(EngineSettings::default().music_volume), 30.);
        assert_eq!(legacy.music_volume, 35.);
        assert!(legacy.damage_messages);
        assert!(
            legacy.plugins.is_empty(),
            "the default game is the original"
        );
        assert_eq!(legacy.event_size, 4);
        for event_size in [0, 3, 5] {
            assert!(
                EngineSettings {
                    event_size,
                    ..default()
                }
                .validate()
                .is_err()
            );
        }
        assert!(
            EngineSettings {
                game_volume: 101.,
                ..default()
            }
            .validate()
            .is_err()
        );
        assert!(
            EngineSettings {
                version: 2,
                ..default()
            }
            .validate()
            .is_err()
        );
        assert!(
            EngineSettings {
                msaa: 3,
                ..default()
            }
            .validate()
            .is_err()
        );
        assert!(
            EngineSettings {
                resolution: [0, 720],
                ..default()
            }
            .validate()
            .is_err()
        );
        assert!(
            EngineSettings {
                music_volume: 101.,
                ..default()
            }
            .validate()
            .is_err()
        );
    }
    #[test]
    fn damage_messages_survive_a_restart_and_default_on_in_older_files() {
        let path = std::env::temp_dir().join(format!(
            "ra2-damage-messages-{}/settings.ron",
            std::process::id()
        ));
        let store = SettingsStore(path.clone());
        store
            .save(&EngineSettings {
                damage_messages: false,
                ..default()
            })
            .unwrap();
        assert!(!store.load().damage_messages);
        // A complete file from the last build without the option. Its "Status Messages"
        // switch did nothing, so turning that off must not hide the match HUD now.
        std::fs::write(
            &path,
            "(version: 1, fullscreen: true, resolution: (1920, 1080), vsync: true, msaa: 8, \
             shadows: false, diagnostics: false, ui_appearance: \"original\", \
             multiplayer_name: \"Scout\", music_volume: 12.5, game_volume: 40.0)",
        )
        .unwrap();
        let older = store.load();
        assert_eq!(older.multiplayer_name, "Scout");
        assert!(older.damage_messages);
        assert!(older.plugins.is_empty());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
