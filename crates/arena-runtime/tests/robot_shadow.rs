use arena_runtime::{
    baked_light::{BakedLight, robot_shadow},
    lamps::{Lamp, LampPlugin, Lamps},
    render::Lighting,
};
use bevy::{
    camera::{RenderTarget, ScalingMode, visibility::RenderLayers},
    core_pipeline::tonemapping::Tonemapping,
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

const ROBOTS: usize = 1;
const ARENA: usize = 2;
const PIXELS: u32 = 320;
const WIDTH: f32 = 16.;

#[derive(Resource)]
struct Shot(Image);

fn scene() -> (App, Handle<Image>, Entity) {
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
    let target = Image::new_target_texture(PIXELS, PIXELS, TextureFormat::Rgba8UnormSrgb, None);
    let target = world.resource_mut::<Assets<Image>>().add(target);
    let mut meshes = world.resource_mut::<Assets<Mesh>>();
    let floor = meshes.add(Plane3d::default().mesh().size(8., 16.));
    let block = meshes.add(Cuboid::default());
    let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
    let white = materials.add(Color::WHITE);
    let red = materials.add(StandardMaterial {
        base_color: Color::srgb(1., 0., 0.),
        unlit: true,
        ..default()
    });
    world.spawn((
        Mesh3d(floor.clone()),
        MeshMaterial3d(white.clone()),
        Transform::from_xyz(-4., 0., 0.),
        Lighting::Baked(BakedLight { light_map: None }),
        RenderLayers::layer(ARENA),
    ));
    world.spawn((
        Mesh3d(floor),
        MeshMaterial3d(white),
        Transform::from_xyz(4., 0., 0.),
        RenderLayers::layer(ARENA),
    ));
    world.spawn((
        Lamps(vec![Lamp::new(Vec3::Y * 10., Vec3::ONE, 2., None)]),
        RenderLayers::layer(ARENA),
    ));
    for x in [-3., 3.] {
        world.spawn((
            Mesh3d(block.clone()),
            MeshMaterial3d(red.clone()),
            Transform::from_xyz(x, 1., 0.),
            RenderLayers::layer(ROBOTS),
        ));
    }
    let light = world.spawn(robot_shadow(Vec3::ZERO, ROBOTS)).id();
    let mut lamp = world.get_mut::<PointLight>(light).unwrap();
    lamp.shadow_maps_enabled = true;
    world.spawn((
        Camera3d::default(),
        RenderTarget::Image(target.clone().into()),
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::Fixed {
                width: WIDTH,
                height: WIDTH,
            },
            ..OrthographicProjection::default_3d()
        }),
        Transform::from_xyz(0., 20., 0.).looking_to(Vec3::NEG_Y, Vec3::NEG_Z),
        Tonemapping::None,
        RenderLayers::from_layers(&[ROBOTS, ARENA]),
    ));
    (app, target, light)
}

#[test]
#[ignore = "requires a GPU"]
fn shadows_fall_away_from_the_point() {
    let (mut app, target, light) = scene();
    // The shaders load in the background.
    for _ in 0..100 {
        app.update();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let places = [-3.8, -2.2, 2.2, 3.8];
    for (x, shaded) in [
        (0., [true, false, false, true]),
        (-12., [false, true, false, true]),
        (12., [true, false, true, false]),
    ] {
        app.world_mut()
            .get_mut::<Transform>(light)
            .unwrap()
            .translation = Vec3::new(x, 8., 0.);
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
        if x == 0. {
            let outer_edge = 76..=100;
            for offset in outer_edge {
                for column in [PIXELS / 2 - offset, PIXELS / 2 + offset] {
                    let floor = image.get_color_at(column, PIXELS / 2).unwrap().to_srgba();
                    assert!(
                        (floor.green - 190. / 255.).abs() < 0.02 || floor.green > 0.98,
                        "partial shadow at column {column}: {floor:?}"
                    );
                }
            }
        }
        for (place, shaded) in places.into_iter().zip(shaded) {
            let column = ((place / WIDTH + 0.5) * PIXELS as f32) as u32;
            let floor = image.get_color_at(column, PIXELS / 2).unwrap();
            let expected = if shaded { 190. / 255. } else { 1. };
            assert!(
                (floor.to_srgba().green - expected).abs() < 0.02,
                "source at {x}, floor at {place}: {floor:?}, not {expected}"
            );
        }
    }
}
