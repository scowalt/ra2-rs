use arena_core::{Model, editor::paint};
use arena_runtime::{
    content::{TextureBytes, TextureSource},
    lamps::{Lamp, LampPlugin, Lamps},
    render::{RenderSettings, TextureCache, prepare_model},
};
use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    core_pipeline::tonemapping::Tonemapping,
    ecs::system::RunSystemOnce,
    prelude::*,
    render::{
        RenderPlugin,
        pipelined_rendering::PipelinedRenderingPlugin,
        render_resource::TextureFormat,
        view::screenshot::{Screenshot, ScreenshotCaptured},
    },
    window::ExitCondition,
    winit::WinitPlugin,
};
use ra2_formats::{GmfDecoder, ModelDecoder};

fn panel(shine: &str) -> Model {
    let text = format!(
        "GMA
*GABRIEL_ASCIIEXPORT 3
*MATERIAL_LIST
{{
*MATERIAL
{{
*TEXTURE_LIST
{{
*TEXTURE
{{
*BITMAP metal.bmp
*MAP_DIFFUSE
}}
*TEXTURE
{{
*BITMAP {shine}
*MAP_REFLECT
}}
}}
}}
}}
*GEOMOBJECT
{{
*MESH
{{
*MESH_NUMVERTEX 3
*MESH_VERTEX_LIST
{{
*MESH_VERTEX 0 -2 -2 0
*MESH_VERTEX 1 2 -2 0
*MESH_VERTEX 2 0 2 0
}}
*MESH_FACE_LIST
{{
*MESH_FACE 0 A: 0 B: 1 C: 2 *MESH_MTLID 0
}}
}}
}}"
    );
    GmfDecoder.decode(text.as_bytes()).unwrap().model
}

struct Maps;
impl TextureSource for Maps {
    fn read(&self, file: &str) -> Result<TextureBytes, String> {
        let pixels = match file {
            "metal.bmp" => vec![128, 0, 0, 255],
            "packed.bmp" => [0, 255, 0, 255].repeat(3),
            "shine.bmp" => [[64, 64, 0, 255].repeat(2), [64, 192, 0, 255].repeat(2)].concat(),
            _ => return Err(format!("Missing {file}")),
        };
        Ok(TextureBytes {
            key: file.into(),
            extension: "bmp".into(),
            bytes: paint::bmp(pixels.len() / 4, 1, &pixels)?,
        })
    }
}

#[test]
fn reflection_is_separate_from_the_paint_and_optional() {
    let mut images = Assets::default();
    let mut materials = Assets::default();
    let mut cache = TextureCache::default();
    for (file, loaded, missing) in [("shine.bmp", 2, 0), ("gone.bmp", 1, 1), ("(null)", 1, 0)] {
        let prepared = prepare_model(
            &panel(file),
            &Maps,
            &RenderSettings::default(),
            &mut cache,
            &mut Assets::default(),
            &mut materials,
            &mut images,
        )
        .unwrap();
        let paint = materials
            .get(prepared.material_handles().next().unwrap())
            .unwrap();
        let image = images
            .get(paint.base_color_texture.as_ref().unwrap())
            .unwrap();
        assert_eq!(image.width(), 1, "the red diffuse map stays in place");
        assert_eq!(
            (prepared.stats.textures, prepared.stats.missing),
            (loaded, missing),
            "{file}"
        );
    }
    assert_eq!(cache.len(), 2);
}

#[derive(Resource)]
struct Shot(Image);

#[test]
#[ignore = "requires a GPU"]
fn reflection_tracks_the_camera_in_workshop_and_battle() {
    const WORKSHOP: usize = 1;
    const BATTLE: usize = 2;
    const NO_DIFFUSE: usize = 3;
    const PACKED: usize = 4;
    let mut app = App::new();
    app.add_plugins((
        DefaultPlugins
            .set(WindowPlugin {
                primary_window: None,
                exit_condition: ExitCondition::DontExit,
                ..default()
            })
            .set(RenderPlugin {
                synchronous_pipeline_compilation: true,
                ..default()
            })
            .disable::<PipelinedRenderingPlugin>()
            .disable::<WinitPlugin>()
            .disable::<bevy::audio::AudioPlugin>(),
        LampPlugin,
    ));
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    world.insert_resource(GlobalAmbientLight::NONE);
    world
        .run_system_once(
            |mut commands: Commands,
             mut meshes: ResMut<Assets<Mesh>>,
             mut materials: ResMut<Assets<StandardMaterial>>,
             mut images: ResMut<Assets<Image>>| {
                let mut cache = TextureCache::default();
                for (layer, file) in [
                    (WORKSHOP, "shine.bmp"),
                    (BATTLE, "shine.bmp"),
                    (NO_DIFFUSE, "shine.bmp"),
                    (PACKED, "packed.bmp"),
                ] {
                    let mut panel = panel(file);
                    if layer == NO_DIFFUSE {
                        panel.materials.get_mut(&0).unwrap().texture = None;
                    }
                    prepare_model(
                        &panel,
                        &Maps,
                        &RenderSettings::default(),
                        &mut cache,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                    .unwrap()
                    .spawn_on_layer(
                        &mut commands,
                        "panel",
                        Transform::default(),
                        layer,
                    );
                }
            },
        )
        .unwrap();
    world.spawn((
        Lamps(vec![Lamp::new(Vec3::Z * 5., Vec3::ONE, 1., None)]),
        RenderLayers::layer(BATTLE),
    ));
    let target = world
        .resource_mut::<Assets<Image>>()
        .add(Image::new_target_texture(
            64,
            64,
            TextureFormat::Rgba8UnormSrgb,
            None,
        ));
    let camera = world
        .spawn((
            Camera3d::default(),
            RenderTarget::Image(target.clone().into()),
            RenderLayers::layer(WORKSHOP),
            Tonemapping::None,
            bevy::core_pipeline::tonemapping::DebandDither::Disabled,
            Transform::from_xyz(0., 0., 4.),
        ))
        .id();
    for _ in 0..60 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // At normal.x = ±0.25 the wrapped map and the centered (no diffuse) map
    // give opposite halves of the bitmap, as on the drum in the original.
    for (layer, greens) in [
        (WORKSHOP, [64., 192.]),
        (BATTLE, [64., 192.]),
        (NO_DIFFUSE, [192., 64.]),
        (PACKED, [0., 0.]),
    ] {
        for (x, green) in [-1., 1.].into_iter().zip(greens) {
            app.world_mut().entity_mut(camera).insert((
                Transform::from_xyz(x, 0., 15_f32.sqrt()).looking_at(Vec3::ZERO, Vec3::Y),
                RenderLayers::layer(layer),
            ));
            app.update();
            app.world_mut()
                .spawn(Screenshot::image(target.clone()))
                .observe(|shot: On<ScreenshotCaptured>, mut commands: Commands| {
                    commands.insert_resource(Shot(shot.image.clone()));
                });
            let image = (0..200)
                .find_map(|_| {
                    app.update();
                    app.world_mut().remove_resource::<Shot>()
                })
                .expect("no picture")
                .0;
            let color = image.get_color_at(32, 32).unwrap().to_srgba();
            assert!(
                (color.green * 255. - green).abs() < 3.,
                "layer {layer} at {x}: {color:?}"
            );
            if layer == BATTLE {
                assert!(
                    (color.red * 255. - 192.).abs() < 3.,
                    "lamp-lit paint: {color:?}"
                );
            }
        }
    }
}
