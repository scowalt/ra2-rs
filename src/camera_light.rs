//! The original's 3D views in the Robot Workshop carry their own light (0x48cb10): one white
//! light at the camera, which follows it round the robot. Its brightness does not fade with
//! distance, so a surface that faces the camera shows its texture at full brightness.
//! Test Robot adds the same light to those of the practice arena.
use bevy::{camera::visibility::RenderLayers, prelude::*};

/// Brings a surface that faces the light to about its texture's own color at Bevy's default
/// exposure.
const FULL_LIGHT: f32 = 1000. * std::f32::consts::PI;

/// A light at its parent camera. It casts no shadows whatever the graphics settings say, as in
/// the original.
#[derive(Component)]
pub(crate) struct CameraLight;

pub(crate) fn camera_light(layers: &[usize]) -> impl Bundle {
    (
        CameraLight,
        // A directional light, because Bevy's point lights fade with distance.
        DirectionalLight {
            illuminance: FULL_LIGHT,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::default(),
        RenderLayers::from_layers(layers),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{editor::viewport, garage};

    // The render layers of the three views.
    const WORKSHOP: usize = 7;
    const PREVIEW: usize = 8;
    const TEST_ROBOT: usize = 9;
    const OBSTACLES: usize = garage::ARENA_LAYER;

    /// The Workshop, its component preview and Test Robot as the game sets them up.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins(TransformPlugin)
            .init_resource::<Assets<Image>>()
            .init_resource::<crate::Options>()
            .insert_resource(crate::config::Config::load("@embedded".as_ref()).unwrap())
            .add_systems(Startup, (viewport::setup, garage::setup));
        app.update();
        app
    }

    /// Where each light on the layer shines, given that the layer's camera looks along `forward`.
    fn lights(app: &mut App, layer: usize, forward: Vec3) -> Vec<Vec3> {
        let world = app.world_mut();
        for (mut camera, layers) in world
            .query_filtered::<(&mut Transform, &RenderLayers), With<Camera3d>>()
            .iter_mut(world)
        {
            if layers.intersects(&RenderLayers::layer(layer)) {
                *camera = Transform::from_translation(-5. * forward).looking_to(forward, Vec3::Y);
            }
        }
        app.update();
        let world = app.world_mut();
        world
            .query::<(&GlobalTransform, &RenderLayers, &DirectionalLight)>()
            .iter(world)
            .filter(|(_, layers, _)| layers.intersects(&RenderLayers::layer(layer)))
            // The one that only casts the robots' shadows gives no light.
            .filter(|(.., light)| light.illuminance > 0.)
            .map(|(pose, ..)| pose.forward().as_vec3())
            .collect()
    }

    #[test]
    fn the_only_workshop_light_shines_from_the_camera() {
        let mut app = app();
        for layer in [WORKSHOP, PREVIEW] {
            for forward in [Vec3::NEG_Z, Vec3::X, Vec3::new(0.6, -0.8, 0.)] {
                let lights = lights(&mut app, layer, forward);
                assert_eq!(lights.len(), 1, "layer {layer}: {lights:?}");
                assert!(lights[0].abs_diff_eq(forward, 1e-5), "{lights:?}");
            }
        }
    }

    #[test]
    fn test_robot_has_its_own_camera_light_and_none_from_the_workshop() {
        let mut app = app();
        let first = lights(&mut app, TEST_ROBOT, Vec3::NEG_Z);
        let second = lights(&mut app, TEST_ROBOT, Vec3::X);
        assert_eq!(first.len(), 2, "the arena's and the camera's: {first:?}");
        assert_eq!(
            second
                .iter()
                .filter(|l| l.abs_diff_eq(Vec3::X, 1e-5))
                .count(),
            1,
            "{second:?}"
        );
        assert_eq!(lights(&mut app, OBSTACLES, Vec3::X), second);
        // The Workshop's cameras do not move any light in the arena.
        lights(&mut app, WORKSHOP, Vec3::NEG_X);
        assert_eq!(lights(&mut app, TEST_ROBOT, Vec3::X), second);
    }

    #[test]
    fn the_shadow_setting_leaves_camera_lights_without_shadows() {
        let mut app = app();
        app.insert_resource(crate::settings::EngineSettings {
            shadows: true,
            ..default()
        })
        .insert_resource(crate::settings::SettingsStore(default()))
        .add_systems(Update, crate::settings::apply);
        app.update();
        let world = app.world_mut();
        let shadows = |world: &mut World, camera: bool| -> Vec<bool> {
            world
                .query::<(&DirectionalLight, Has<CameraLight>)>()
                .iter(world)
                .filter(|(_, c)| *c == camera)
                .map(|(light, _)| light.shadow_maps_enabled)
                .collect()
        };
        assert_eq!(shadows(world, true), [false; 3]);
        assert_eq!(
            shadows(world, false),
            [true; 2],
            "the arena's light, and the one for shadows on baked surfaces"
        );
    }
}
