//! The original event_results arena with the prize and the player's robot, behind the event results
//! window.
use super::flow::{self, Event};
use crate::{
    content::event_results,
    editor::catalog::Catalog,
    frontend::{Backdrop, Navigation, Page},
    gameplay::{
        RobotBody, RobotInstance,
        spawn::{self, read},
    },
    garage::Garage,
    team_hq::Headquarters,
};
use arena_core::{Model, Vec3};
use arena_runtime::{
    content::{FileTextures, TextureBytes, TextureSource},
    render::{self, RenderSettings, TextureCache},
};
use bevy::{
    camera::visibility::RenderLayers,
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    prelude::*,
};
use ra2_formats::{
    components::normalize,
    scene::{OmniLight, display_groups, omni_lights},
};
use std::{f32::consts::TAU, path::PathBuf};

const LAYER: usize = 12;
/// Illuminance of a light of intensity 1. The original clamps its lights at the texture's own
/// colour. At this value the two lights together bring a prize's front to about that.
const FULL_LIGHT: f32 = 1250.;
/// Radians a second. The original's robot is a real one on its wheels and creeps round by about 45
/// degrees in two minutes.
const CREEP: f32 = TAU / 8. / 120.;

#[derive(Component)]
pub(super) struct ShowcaseCamera;
/// Everything of the prize but its pedestal, with its origin in the middle of the prize.
#[derive(Component)]
pub(crate) struct DisplayedPrize;

/// What the scene shows. A new value replaces the scene, `None` removes it.
#[derive(Clone, Debug, PartialEq)]
struct Display {
    prize: Option<String>,
    logo: PathBuf,
    team: usize,
    slot: usize,
}

#[derive(Resource)]
pub(super) struct Showcase {
    camera: Entity,
    display: Option<Display>,
    root: Option<Entity>,
    robot: RobotInstance,
}

pub(super) fn setup(
    mut commands: Commands,
    garage: Res<Garage>,
    config: Res<crate::config::Config>,
) {
    let camera = commands
        .spawn((
            ShowcaseCamera,
            Camera3d::default(),
            Camera {
                is_active: false,
                clear_color: ClearColorConfig::Custom(Color::BLACK),
                ..default()
            },
            RenderLayers::layer(LAYER),
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Sample4,
            Transform::default(),
        ))
        .id();
    // Like the bench's robot, this one is only looked at.
    let mut robot = RobotInstance::new(0, garage.context, config.garage.clone());
    robot.layer = LAYER;
    commands.insert_resource(Showcase {
        camera,
        display: None,
        root: None,
        robot,
    });
}

/// Real time, because virtual time stands still outside a match.
pub(super) fn creep(
    showcase: Res<Showcase>,
    time: Res<Time<Real>>,
    mut bodies: Query<&mut Transform, With<RobotBody>>,
) {
    let Some(stand) = showcase.robot.placement else {
        return;
    };
    let turn = Quat::from_rotation_y(CREEP * time.delta_secs());
    for &body in &showcase.robot.bodies {
        if let Ok(mut pose) = bodies.get_mut(body) {
            pose.rotate_around(stand.translation, turn);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn update(
    mut commands: Commands,
    mut showcase: ResMut<Showcase>,
    mut backdrop: ResMut<Backdrop>,
    event: Res<Event>,
    hq: Res<Headquarters>,
    nav: Res<Navigation>,
    catalog: Res<Catalog>,
    mut cameras: Query<(&mut Camera, &mut Transform, &mut Projection), With<ShowcaseCamera>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let showcase = &mut *showcase;
    let Ok((mut camera, mut pose, mut projection)) = cameras.get_mut(showcase.camera) else {
        return;
    };
    // The menu camera reads the backdrop at the start of the next frame, so follow it from there.
    camera.is_active = backdrop.0;
    let page = if nav.page == Page::Settings {
        nav.back
    } else {
        nav.page
    };
    let display = event
        .finished
        .as_ref()
        .filter(|_| page == Page::Event)
        .map(|done| Display {
            prize: done.prize.model.clone(),
            logo: hq
                .teams
                .records
                .get(event.team)
                .map(|team| hq.root.join(team.logo()))
                .unwrap_or_default(),
            team: event.team,
            slot: done.run.slot,
        });
    if showcase.display == display {
        return;
    }
    if let Some(root) = showcase.root.take() {
        commands.entity(root).despawn();
    }
    showcase.robot.clear(&mut commands);
    if let Some(display) = &display {
        match scene(
            &mut commands,
            display,
            &catalog,
            &mut meshes,
            &mut materials,
            &mut images,
        ) {
            Ok((root, scene, stand)) => {
                *pose = Transform::from_translation(scene.position).with_rotation(scene.rotation);
                *projection = Projection::Perspective(PerspectiveProjection {
                    fov: scene.fov,
                    ..default()
                });
                showcase.root = Some(root);
                showcase.robot.placement = Some(stand);
                let shown = flow::robot(&hq.root, display.team, display.slot).and_then(|robot| {
                    spawn::robot(
                        &mut commands,
                        &mut showcase.robot,
                        &robot,
                        &catalog,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                });
                if let Err(error) = shown {
                    warn!("Robot in the event results: {error}");
                }
            }
            Err(error) => warn!("Event results arena: {error}"),
        }
    }
    backdrop.0 = showcase.root.is_some();
    showcase.display = display;
}

/// The arena's own textures, with the team's logo in place of the sample on the banner.
struct ArenaTextures {
    arena: FileTextures,
    sample: Option<String>,
    logo: PathBuf,
}
impl TextureSource for ArenaTextures {
    fn read(&self, name: &str) -> Result<TextureBytes, String> {
        if self.sample.as_deref() == Some(name)
            && let (Some(directory), Some(file)) = (self.logo.parent(), self.logo.file_name())
            && let Ok(logo) = FileTextures::new(directory).read(&file.to_string_lossy())
        {
            return Ok(logo);
        }
        self.arena.read(name)
    }
}

/// The marked square is the arena's only start point.
fn stand(model: &Model) -> Result<Transform, String> {
    let point = model
        .attachments
        .iter()
        .find(|a| {
            let kind = a.properties.get("type");
            kind.is_some_and(|kind| kind.eq_ignore_ascii_case("startpoint"))
        })
        .ok_or("The event results arena has no start point")?;
    let mut stand = Transform::from_matrix(point.transform);
    // On the floor, which is at the height of zero.
    stand.translation.y = -spawn::DROP;
    Ok(stand)
}

fn scene(
    commands: &mut Commands,
    display: &Display,
    catalog: &Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<(Entity, event_results::Scene, Transform), String> {
    let file = |path: &str| {
        catalog
            .index
            .get(&normalize(path))
            .ok_or_else(|| format!("Missing original asset {path}"))
    };
    let scene = event_results::load(file(event_results::SCRIPT)?)?;
    let path = file(&scene.model)?;
    let arena = ra2_formats::ModelImporters::with_ra2()
        .decode(&std::fs::read(path).map_err(|e| e.to_string())?)?;
    let stand = stand(&arena.model)?;
    let model = display_groups(&arena.model)?;
    let textures = ArenaTextures {
        arena: FileTextures::new(path.parent().unwrap()),
        sample: model
            .object("banner")
            .and_then(|banner| model.materials.get(&banner.material))
            .and_then(|material| material.texture.as_ref())
            .map(|texture| texture.file.clone()),
        logo: display.logo.clone(),
    };
    let mut cache = TextureCache::default();
    let mut prepare = |model: &Model, textures: &dyn TextureSource, materials: &mut _| {
        render::prepare_model(
            model,
            textures,
            &RenderSettings::default(),
            &mut cache,
            meshes,
            materials,
            images,
        )
    };
    let room = prepare(&model, &textures, materials)?;
    // The spotlight on the walls and floor is painted into their texture.
    for handle in room.material_handles() {
        if let Some(mut material) = materials.get_mut(handle) {
            material.unlit = true;
        }
    }
    let lights = omni_lights(&arena.report)?;
    let prize = display.prize.as_ref().and_then(|path| {
        read(catalog, path)
            .and_then(|(model, textures)| {
                let (pedestal, prize) = split_pedestal(model);
                let pivot = centre(&prize).ok_or("The prize has no visible mesh")?;
                Ok((
                    prepare(&pedestal, &textures, materials)?,
                    prepare(&centred(prize, pivot), &textures, materials)?,
                    pivot,
                ))
            })
            .inspect_err(|error| warn!("Event prize {path}: {error}"))
            .ok()
    });

    let root = room.spawn_on_layer(commands, "Event results arena", Transform::default(), LAYER);
    let focus = prize.as_ref().map_or(Vec3::ZERO, |(_, _, pivot)| *pivot);
    for light in &lights {
        commands.spawn((
            omni(light, focus),
            RenderLayers::layer(LAYER),
            ChildOf(root),
        ));
    }
    if let Some((pedestal, prize, pivot)) = prize {
        let pedestal =
            pedestal.spawn_on_layer(commands, "Prize pedestal", Transform::default(), LAYER);
        let prize = prize.spawn_on_layer(
            commands,
            "Event prize",
            Transform::from_translation(pivot),
            LAYER,
        );
        commands.entity(pedestal).insert(ChildOf(root));
        commands
            .entity(prize)
            .insert((DisplayedPrize, ChildOf(root)));
    }
    Ok((root, scene, stand))
}

fn split_pedestal(model: Model) -> (Model, Model) {
    let (mut pedestal, mut prize) = (model.clone(), model);
    pedestal.objects.retain(|o| o.name == "pedestal");
    prize.objects.retain(|o| o.name != "pedestal");
    (pedestal, prize)
}

/// The middle of the visible meshes, on the floor.
fn centre(model: &Model) -> Option<Vec3> {
    let (min, max) = model
        .objects
        .iter()
        .filter(|o| o.visible)
        .flat_map(|o| o.positions())
        .fold(None, |bounds: Option<(Vec3, Vec3)>, p| {
            Some(bounds.map_or((p, p), |(min, max)| (min.min(p), max.max(p))))
        })?;
    Some(((min + max) * 0.5).with_y(0.))
}

fn centred(mut model: Model, pivot: Vec3) -> Model {
    for object in &mut model.objects {
        object.transform = Mat4::from_translation(-pivot) * object.transform;
    }
    model
}

/// The original lights do not fade with distance. Bevy's do, so each one is set to reach the prize
/// at its authored intensity.
fn omni(light: &OmniLight, focus: Vec3) -> (PointLight, Transform) {
    let distance = light.position.distance(focus);
    let [r, g, b] = light.color;
    (
        PointLight {
            color: Color::srgb(r, g, b),
            intensity: light.intensity * FULL_LIGHT * 2. * TAU * distance * distance,
            range: distance * 4.,
            ..default()
        },
        Transform::from_translation(light.position),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::{flow::Finished, run::EventRun, spec, spec::Prize};
    use super::*;
    use bevy::{
        camera::{CameraProjection, RenderTarget},
        render::{
            RenderPlugin,
            pipelined_rendering::PipelinedRenderingPlugin,
            render_resource::TextureFormat,
            view::screenshot::{Screenshot, ScreenshotCaptured},
        },
        window::ExitCondition,
        winit::WinitPlugin,
    };
    use ra2_formats::teams::Teams;
    use std::{collections::BTreeSet, path::Path};

    const SIZE: UVec2 = UVec2::new(640, 480);

    fn catalog(root: &Path) -> Catalog {
        let mut files = vec![];
        let _ = crate::content::scan(&root.join("Arenas"), &mut files);
        Catalog {
            root: root.into(),
            index: files
                .into_iter()
                .map(|p| {
                    let key = normalize(&p.strip_prefix(root).unwrap().to_string_lossy());
                    (key, p)
                })
                .collect(),
            ..default()
        }
    }

    fn install(app: &mut App, root: &Path) {
        let robot = RobotInstance::new(0, Entity::PLACEHOLDER, default());
        app.insert_resource(Garage::simulation(robot))
            .insert_resource(crate::config::Config::load(Path::new("@embedded")).unwrap())
            .init_resource::<Backdrop>()
            .init_resource::<Event>()
            .insert_resource(catalog(root))
            .insert_resource(Headquarters {
                root: root.into(),
                teams: Teams::default(),
                selected: None,
                slot: 0,
                slot_selected: false,
                tab: 2,
                dialog: None,
                logo: String::new(),
                revision: 0,
                catalogue: 0,
            })
            .insert_resource(Navigation {
                page: Page::Event,
                back: Page::Main,
            })
            .add_systems(Startup, setup)
            .add_systems(Update, (creep, update).chain());
    }

    pub fn headless(root: &Path) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), TransformPlugin))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>();
        install(&mut app, root);
        app.update();
        app
    }

    pub fn finish(app: &mut App, model: Option<&str>) {
        let ai: Vec<_> = (0..15).map(|team| (team, 0)).collect();
        app.world_mut().resource_mut::<Event>().finished = Some(Finished {
            run: EventRun::start(0, 0, 2, 4, &ai, 7).unwrap(),
            event: 0,
            team: String::new(),
            robot: String::new(),
            prize: Prize {
                model: model.map(str::to_owned),
                text: String::new(),
            },
        });
    }

    fn prizes_on_show(app: &mut App) -> usize {
        app.world_mut()
            .query::<&DisplayedPrize>()
            .iter(app.world())
            .count()
    }

    fn assets(app: &App) -> [usize; 3] {
        let world = app.world();
        [
            world.resource::<Assets<Mesh>>().len(),
            world.resource::<Assets<StandardMaterial>>().len(),
            world.resource::<Assets<Image>>().len(),
        ]
    }

    #[test]
    fn a_missing_arena_leaves_the_results_window_on_black() {
        let mut app = headless(Path::new("/nonexistent"));
        let before = app.world().entities().count_spawned();
        finish(&mut app, Some("Arenas\\prizes\\cup.gmf"));
        for _ in 0..3 {
            app.update();
        }
        assert!(!app.world().resource::<Backdrop>().0);
        assert_eq!(app.world().entities().count_spawned(), before);
    }

    #[test]
    #[ignore = "requires installed original game"]
    fn every_original_prize_is_shown_and_removed_with_its_assets() {
        let root = crate::test_assets::game_dir();
        let events = spec::parse(&std::fs::read(root.join("Events.txt")).unwrap()).unwrap();
        let models: BTreeSet<_> = events
            .iter()
            .flat_map(|event| (0..=event.rounds).map(|won| event.prize(won).model.clone()))
            .chain([None, Some("Arenas\\event_results\\prizes\\gone.gmf".into())])
            .collect();
        let mut app = headless(&root);
        let (entities, loaded) = (app.world().entities().count_spawned(), assets(&app));
        for (at, model) in models.iter().enumerate() {
            finish(&mut app, model.as_deref());
            app.update();
            let exists = model.as_ref().is_some_and(|m| !m.ends_with("gone.gmf"));
            assert_eq!(prizes_on_show(&mut app), usize::from(exists), "{model:?}");
            assert!(app.world().resource::<Backdrop>().0, "{model:?}");
            app.update();
            let camera = app.world().resource::<Showcase>().camera;
            assert!(app.world().get::<Camera>(camera).unwrap().is_active);
            // Leave by the page on odd turns and by the event on even ones.
            if at % 2 == 0 {
                app.world_mut().resource_mut::<Event>().finished = None;
            } else {
                app.world_mut().resource_mut::<Navigation>().page = Page::Main;
            }
            for _ in 0..3 {
                app.update();
            }
            assert!(!app.world().get::<Camera>(camera).unwrap().is_active);
            assert_eq!(app.world().entities().count_spawned(), entities);
            assert_eq!(assets(&app), loaded, "{model:?}");
            app.world_mut().resource_mut::<Navigation>().page = Page::Event;
        }
    }

    #[test]
    #[ignore = "requires installed original game"]
    fn the_scene_stays_behind_options_and_the_prize_stands_still() {
        let mut app = headless(&crate::test_assets::game_dir());
        finish(
            &mut app,
            Some("Arenas\\event_results\\prizes\\Gold_Medal\\gold_medal.gmf"),
        );
        app.update();
        let root = app.world().resource::<Showcase>().root;
        let mut nav = app.world_mut().resource_mut::<Navigation>();
        (nav.page, nav.back) = (Page::Settings, Page::Event);
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.update();
        }
        assert_eq!(app.world().resource::<Showcase>().root, root);
        let mut prizes = app
            .world_mut()
            .query_filtered::<&Transform, With<DisplayedPrize>>();
        let prize = prizes.single(app.world()).unwrap();
        assert_eq!(prize.rotation, Quat::IDENTITY);
    }

    #[test]
    fn the_robot_stands_on_the_floor_at_the_start_point_and_faces_as_the_point_does() {
        let mut model = Model::default();
        assert!(stand(&model).is_err());
        let facing = Quat::from_rotation_y(2.8);
        model.attachments.push(arena_core::Attachment {
            name: "Point01".into(),
            transform: Mat4::from_rotation_translation(facing, Vec3::new(-1.7, 1.9, 2.3)),
            properties: [("type".into(), "startpoint".into())].into(),
        });
        let stand = stand(&model).unwrap();
        let floor = Vec3::new(-1.7, -spawn::DROP, 2.3);
        assert!(stand.translation.abs_diff_eq(floor, 1e-6));
        assert!(stand.rotation.angle_between(facing) < 1e-3);
    }

    #[test]
    fn the_robot_creeps_round_its_place_and_the_prize_does_not() {
        let mut app = headless(Path::new("/nonexistent"));
        let stand = Transform::from_xyz(-2., 0., 3.);
        let body = app
            .world_mut()
            .spawn((RobotBody, Transform::from_xyz(-1., 0.5, 3.)))
            .id();
        let prize = app
            .world_mut()
            .spawn((DisplayedPrize, Transform::default()))
            .id();
        let mut showcase = app.world_mut().resource_mut::<Showcase>();
        showcase.robot.placement = Some(stand);
        showcase.robot.bodies.push(body);
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            app.update();
        }
        let pose = |entity| *app.world().get::<Transform>(entity).unwrap();
        let (pose, prize) = (pose(body), pose(prize));
        let angle = pose.rotation.to_axis_angle();
        assert!(
            angle.1 > 1e-4 && angle.0.abs_diff_eq(Vec3::Y, 1e-3),
            "{angle:?}"
        );
        let arm = pose.translation - stand.translation;
        assert!((arm.xz().length() - 1.).abs() < 1e-3 && arm.y == 0.5);
        assert!(arm.z < 0., "counterclockwise from above");
        assert_eq!(prize, Transform::default());
    }

    #[test]
    #[ignore = "requires installed original game"]
    fn the_original_robot_stands_whole_in_the_marked_square_until_the_window_closes() {
        let root = crate::test_assets::game_dir();
        let mut app = headless(&root);
        let mut ui = crate::legacy_ui::assets::LegacyAssets::default();
        app.insert_resource(Catalog::load(&root, &mut ui).unwrap());
        app.update();
        let before = app.world().entities().count_spawned();
        finish(&mut app, None);
        app.update();
        let showcase = app.world().resource::<Showcase>();
        let robot = &showcase.robot;
        let parts = robot.document.as_ref().unwrap().components.len();
        assert!(!robot.bodies.is_empty() && parts > 3);
        assert!(robot.damage.health.parts.iter().all(|p| p.fraction() == 1.));
        let hull = app.world().get::<Transform>(robot.bodies[0]).unwrap();
        let square = Vec3::new(-1.72, hull.translation.y, 2.28);
        assert!(hull.translation.distance(square) < 0.6, "{hull:?}");
        assert!((0. ..1.).contains(&hull.translation.y));
        app.world_mut().resource_mut::<Event>().finished = None;
        app.update();
        assert_eq!(app.world().entities().count_spawned(), before);
    }

    #[derive(Resource, Default)]
    struct Shot(Option<Image>);

    fn offscreen(root: &Path) -> App {
        let mut app = App::new();
        app.add_plugins(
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
                .disable::<bevy::log::LogPlugin>()
                .disable::<bevy::audio::AudioPlugin>(),
        )
        .init_resource::<Shot>();
        install(&mut app, root);
        app.finish();
        app.cleanup();
        app.update();
        app
    }

    fn render(app: &mut App, model: Option<&str>, angle: f32) -> Vec<[u8; 3]> {
        finish(app, model);
        let camera = app.world().resource::<Showcase>().camera;
        let target =
            app.world_mut()
                .resource_mut::<Assets<Image>>()
                .add(Image::new_target_texture(
                    SIZE.x,
                    SIZE.y,
                    TextureFormat::Rgba8UnormSrgb,
                    None,
                ));
        app.world_mut()
            .entity_mut(camera)
            .insert(RenderTarget::Image(target.clone().into()));
        for _ in 0..4 {
            app.update();
        }
        turn(app, angle);
        app.world_mut().spawn(Screenshot::image(target)).observe(
            |shot: On<ScreenshotCaptured>, mut last: ResMut<Shot>| {
                last.0 = Some(shot.image.clone());
            },
        );
        for _ in 0..200 {
            app.update();
            turn(app, angle);
            if let Some(image) = app.world_mut().resource_mut::<Shot>().0.take() {
                if let Some(directory) = std::env::var_os("RA2_EVENT_SHOTS") {
                    let name = model.map_or("none", |m| m.rsplit('\\').next().unwrap());
                    let path =
                        Path::new(&directory).join(format!("showcase-{name}-{angle:.1}.png"));
                    let rgb = image.clone().try_into_dynamic().unwrap().to_rgb8();
                    rgb.save(path).unwrap();
                }
                let pixels = image.data.unwrap();
                return pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&[r, g, b, _]| [r, g, b])
                    .collect();
            }
        }
        panic!("The GPU returned no picture");
    }

    fn turn(app: &mut App, angle: f32) {
        let mut prizes = app
            .world_mut()
            .query_filtered::<&mut Transform, With<DisplayedPrize>>();
        for mut prize in prizes.iter_mut(app.world_mut()) {
            prize.rotation = Quat::from_rotation_y(angle);
        }
    }

    /// Screen rectangle of the corner of the arena where the prizes stand.
    fn display_corner(root: &Path) -> Rect {
        let scene = event_results::load(&root.join(event_results::SCRIPT)).unwrap();
        let view = Transform::from_translation(scene.position).with_rotation(scene.rotation);
        let projection = PerspectiveProjection {
            fov: scene.fov,
            aspect_ratio: SIZE.x as f32 / SIZE.y as f32,
            ..default()
        }
        .get_clip_from_view()
            * view.to_matrix().inverse();
        let mut corner = Rect::EMPTY;
        for x in [1.1, 3.5] {
            for y in [0., 4.2] {
                for z in [0.9, 3.] {
                    let ndc = projection.project_point3(Vec3::new(x, y, z));
                    let pixel = Vec2::new(ndc.x + 1., 1. - ndc.y) * 0.5 * SIZE.as_vec2();
                    corner = corner.union_point(pixel);
                }
            }
        }
        corner
    }

    fn changed(before: &[[u8; 3]], after: &[[u8; 3]]) -> Vec<Vec2> {
        (0..before.len())
            .filter(|&i| (0..3).any(|c| before[i][c].abs_diff(after[i][c]) > 4))
            .map(|i| UVec2::new(i as u32 % SIZE.x, i as u32 / SIZE.x).as_vec2())
            .collect()
    }

    #[test]
    #[ignore = "requires installed original game and a GPU"]
    fn original_prizes_render_on_display_in_the_original_arena() {
        let root = crate::test_assets::game_dir();
        let events = spec::parse(&std::fs::read(root.join("Events.txt")).unwrap()).unwrap();
        let models: BTreeSet<_> = events
            .iter()
            .flat_map(|event| (0..=event.rounds).filter_map(|won| event.prize(won).model.clone()))
            .collect();
        let corner = display_corner(&root);
        let mut app = offscreen(&root);

        let empty = render(&mut app, None, 0.);
        let lit = empty.iter().filter(|p| p.iter().any(|&c| c > 30)).count();
        assert!(lit > empty.len() / 2, "The arena is dark: {lit} lit pixels");

        for model in &models {
            let front = render(&mut app, Some(model), 0.);
            let prize = changed(&empty, &front);
            assert!(prize.len() > 4000, "{model}: {} pixels", prize.len());
            let outside = prize.iter().filter(|p| !corner.contains(**p)).count();
            assert_eq!(outside, 0, "{model} is drawn outside {corner:?}");

            let side = render(&mut app, Some(model), TAU / 4.);
            assert!(changed(&front, &side).len() > 300, "{model} did not turn");
        }
    }

    #[test]
    fn the_banner_carries_the_team_logo_when_there_is_one() {
        let root = std::env::temp_dir().join(format!("ra2-banner-{}", std::process::id()));
        std::fs::create_dir_all(root.join("maps")).unwrap();
        for (file, bytes) in [
            ("maps/sample.bmp", "sample"),
            ("maps/wall.bmp", "wall"),
            ("logo.bmp", "logo"),
        ] {
            std::fs::write(root.join(file), bytes).unwrap();
        }
        let read = |logo: PathBuf, name: &str| {
            let textures = ArenaTextures {
                arena: FileTextures::new(&root),
                sample: Some("sample.bmp".into()),
                logo,
            };
            String::from_utf8(textures.read(name).unwrap().bytes).unwrap()
        };
        assert_eq!(read(root.join("logo.bmp"), "sample.bmp"), "logo");
        assert_eq!(read(root.join("logo.bmp"), "wall.bmp"), "wall");
        assert_eq!(read(root.join("gone.bmp"), "sample.bmp"), "sample");
        assert_eq!(read(PathBuf::new(), "sample.bmp"), "sample");
        std::fs::remove_dir_all(root).unwrap();
    }
}
