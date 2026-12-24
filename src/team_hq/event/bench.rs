//! The repair bench between won rounds: the original repairs window and its view of the robot.
use super::{flow::Event, run::EventRun};
use crate::{
    editor::catalog::Catalog,
    frontend::{Navigation, Page},
    gameplay::{RobotInstance, spawn},
    garage::Garage,
    legacy_ui::{
        self, Cell, State, UiEvent,
        assets::LegacyAssets,
        controls::{Controls, node, set},
        widgets::{patch, text, widget},
    },
    team_hq::Headquarters,
};
use arena_core::{repair::Wear, robot::RobotDefinition};
use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    core_pipeline::tonemapping::{DebandDither, Tonemapping},
    prelude::*,
    render::render_resource::{Extent3d, TextureFormat},
};
use ra2_formats::{components::normalize, gib::Widget};
use std::{collections::BTreeMap, sync::Arc};

const VIEW: &str = "repairs 3d placeholder";
const LIST: &str = "repairs list";
const REPAIR_ALL: &str = "repair all button";
/// Layer 12 holds the prize of the results window.
const LAYER: usize = 13;
/// How solid the original leaves the parts around the picked one (`0x4d5e62`).
const GHOST: f32 = 0.2;

#[derive(Resource)]
pub struct Bench {
    robot: RobotInstance,
    camera: Entity,
    target: Handle<Image>,
    shown: Option<(usize, usize, Wear)>,
    /// What the shown robot is painted with, by component, as it was spawned.
    paint: Vec<(usize, Handle<StandardMaterial>, StandardMaterial)>,
    /// The part that stays solid while the rest is see-through.
    picked: Option<usize>,
    focus: Vec3,
    yaw: f32,
    pitch: f32,
    distance: f32,
    /// Closest and farthest zoom for this robot's size.
    range: [f32; 2],
}

pub fn setup(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    garage: Res<Garage>,
    config: Res<crate::config::Config>,
) {
    let target = images.add(Image::new_target_texture(
        512,
        512,
        TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    let camera = commands
        .spawn((
            Camera3d::default(),
            Camera {
                is_active: false,
                order: -2,
                clear_color: ClearColorConfig::Custom(Color::srgb(0.1, 0.1, 0.1)),
                ..default()
            },
            RenderTarget::Image(target.clone().into()),
            RenderLayers::layer(LAYER),
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Sample4,
            Transform::default(),
        ))
        .id();
    for (illuminance, from) in [
        (9000., Vec3::new(1., 2.5, 1.5)),
        (3000., Vec3::new(-1., 0.8, -1.5)),
    ] {
        commands.spawn((
            DirectionalLight {
                illuminance,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_translation(from).looking_at(Vec3::ZERO, Vec3::Y),
            RenderLayers::layer(LAYER),
        ));
    }
    // The robot is only looked at. The workshop's physics context is idle outside Test Robot.
    let mut robot = RobotInstance::new(0, garage.context, config.garage.clone());
    robot.layer = LAYER;
    robot.placement = Some(Transform::default());
    commands.insert_resource(Bench {
        robot,
        camera,
        target,
        shown: None,
        paint: vec![],
        picked: None,
        focus: Vec3::ZERO,
        yaw: 0.65,
        pitch: 0.5,
        distance: 4.,
        range: [2., 8.],
    });
}

#[allow(clippy::too_many_arguments)]
pub fn view(
    mut commands: Commands,
    mut bench: ResMut<Bench>,
    mut event: ResMut<Event>,
    hq: Res<Headquarters>,
    nav: Res<Navigation>,
    catalog: Res<Catalog>,
    events: Res<legacy_ui::Events>,
    mut output: ResMut<legacy_ui::Output>,
    mut cameras: Query<(&mut Camera, &mut Transform)>,
    objects: Query<(&ChildOf, &MeshMaterial3d<StandardMaterial>)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let bench = &mut *bench;
    output.targets.insert(VIEW.into(), bench.target.clone());
    let page = if nav.page == Page::Settings {
        nav.back
    } else {
        nav.page
    };
    let wanted = event
        .run
        .as_ref()
        .filter(|run| page == Page::Event && run.bench.is_some())
        .map(|run| {
            let mut wear = run.wear.clone();
            // Picking a part shows where it belongs, also when it was knocked off.
            if event.selected.is_some() {
                wear.parts.retain(|_, part| !part.destroyed());
            }
            (event.team, run.slot, wear)
        });
    if let Ok((mut camera, _)) = cameras.get_mut(bench.camera) {
        camera.is_active = wanted.is_some();
    }
    if wanted != bench.shown {
        bench.robot.clear(&mut commands);
        bench.paint.clear();
        bench.picked = None;
        if let Some((team, slot, wear)) = &wanted {
            bench.robot.wear = wear.clone();
            let same_robot = bench
                .shown
                .as_ref()
                .is_some_and(|shown| (shown.0, shown.1) == (*team, *slot));
            let result = super::flow::robot(&hq.root, *team, *slot).and_then(|robot| {
                spawn::robot(
                    &mut commands,
                    &mut bench.robot,
                    &robot,
                    &catalog,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                )?;
                if same_robot {
                    Ok(())
                } else {
                    bench.frame(&robot, &catalog)
                }
            });
            if let Err(error) = result {
                bench.robot.clear(&mut commands);
                event.message = Some(error);
                event.touch();
            }
        }
        bench.shown = wanted;
    } else {
        bench.pick(event.selected, &objects, &mut materials);
    }
    if bench.shown.is_none() {
        return;
    }
    for event in &events.0 {
        match event {
            UiEvent::Drag { name, delta, .. } if name == VIEW => {
                bench.yaw -= delta.x * 0.012;
                bench.pitch = (bench.pitch + delta.y * 0.012).clamp(-1.4, 1.4);
            }
            UiEvent::Wheel { name, delta } if name == VIEW => {
                let [near, far] = bench.range;
                bench.distance = (bench.distance * (1. - delta * 0.08)).clamp(near, far);
            }
            _ => {}
        }
    }
    if let Ok((_, mut pose)) = cameras.get_mut(bench.camera) {
        let direction = Quat::from_euler(EulerRot::YXZ, bench.yaw, -bench.pitch, 0.) * Vec3::Z;
        *pose = Transform::from_translation(bench.focus + direction * bench.distance)
            .looking_at(bench.focus, Vec3::Y);
    }
    if let Some(region) = output.regions.get(VIEW) {
        let size = (region.size() * output.scale)
            .as_uvec2()
            .clamp(UVec2::splat(64), UVec2::splat(1200));
        if images
            .get(&bench.target)
            .is_some_and(|image| image.size() != size)
            && let Some(mut image) = images.get_mut(&bench.target)
        {
            image.resize(Extent3d {
                width: size.x,
                height: size.y,
                depth_or_array_layers: 1,
            });
        }
    }
}

impl Bench {
    /// The spawned meshes exist from the frame after the robot was spawned.
    fn pick(
        &mut self,
        part: Option<usize>,
        objects: &Query<(&ChildOf, &MeshMaterial3d<StandardMaterial>)>,
        materials: &mut Assets<StandardMaterial>,
    ) {
        if self.picked == part {
            return;
        }
        if self.paint.is_empty() {
            let visuals: BTreeMap<_, _> = self
                .robot
                .damage
                .bodies
                .iter()
                .flat_map(|body| body.visuals.iter().map(|&(part, root)| (root, part)))
                .collect();
            self.paint = objects
                .iter()
                .filter_map(|(parent, material)| {
                    let part = *visuals.get(&parent.parent())?;
                    let original = materials.get(&material.0)?.clone();
                    Some((part, material.0.clone(), original))
                })
                .collect();
        }
        if self.paint.is_empty() {
            return;
        }
        for (component, handle, original) in &self.paint {
            let mut paint = original.clone();
            if part.is_some_and(|part| part != *component) {
                paint.base_color.set_alpha(GHOST);
                paint.alpha_mode = AlphaMode::Blend;
            }
            if let Some(mut material) = materials.get_mut(handle) {
                *material = paint;
            }
        }
        self.picked = part;
    }
    /// Centres the camera on the whole design, so the view does not jump as parts come back.
    fn frame(&mut self, robot: &RobotDefinition, catalog: &Catalog) -> Result<(), String> {
        let (min, max) = catalog.freeze(robot)?.assembly.bounds;
        self.focus = self.robot.origin.transform_point3((min + max) * 0.5);
        // Far enough for the bounding sphere to fit the 45 degree view from every side.
        self.distance = (max - min).length() * 1.3;
        self.range = [self.distance * 0.4, self.distance * 2.];
        Ok(())
    }
}

fn clock(seconds: u32) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn part_name(robot: &RobotDefinition, catalog: &Catalog, component: usize) -> String {
    if component == 0 {
        return "Chassis".into();
    }
    robot
        .components
        .get(component)
        .map(|part| {
            catalog
                .components
                .get(&normalize(&part.definition))
                .map_or(part.class.as_str(), |asset| asset.name())
        })
        .unwrap_or("Unknown part")
        .into()
}

/// The original's mark for a part that stays off the robot until it is repaired.
fn knocked_off_name(assets: &LegacyAssets, name: &str) -> Widget {
    let mut icon = node("Image", "", [2., 1., 15., 16.], vec![]);
    set(&mut icon, "_Filename", "teamhq/damage.tga");
    set(&mut icon, "_Alpha", "true");
    let mut label = Controls(assets).label("", name, 20., 14.);
    set(&mut label, "_Font", "fg_mcn14");
    let mut cell = node("Group", "", [0., 0., 0., 0.], vec![icon, label]);
    set(&mut cell, "ClipMode", 1);
    cell
}

/// Fills the original window.
pub fn window(
    assets: &LegacyAssets,
    catalog: &Catalog,
    hq: &Headquarters,
    event: &Event,
    run: &EventRun,
    remaining: u32,
    state: &mut State,
) -> Option<Widget> {
    let mut window = widget(assets, "teamhq/repairs.gib")?;
    text(&mut window, "repair time", &clock(remaining));
    text(
        &mut window,
        "repairs title",
        &format!("Round {} Repairs", run.rounds_won()),
    );
    // The time column starts under the window's own "Time" heading.
    patch(&mut window, LIST, "ColumnWidths", "204 88");
    patch(&mut window, LIST, "CellWrap", "false");
    let robot = super::flow::robot(&hq.root, event.team, run.slot);
    let mut cells = vec![];
    let repairs = run.wear.repairs();
    let none_fits = repairs.iter().all(|repair| repair.seconds > remaining);
    for repair in repairs {
        let name = robot
            .as_ref()
            .map(|robot| part_name(robot, catalog, repair.component))
            .unwrap_or_default();
        let cell = Cell {
            key: format!("repair:{}", repair.component),
            selected: event.selected == Some(repair.component),
            ..default()
        };
        cells.push(if repair.knocked_off {
            Cell {
                template: Some(Arc::new(knocked_off_name(assets, &name))),
                ..cell.clone()
            }
        } else {
            Cell {
                label: name,
                ..cell.clone()
            }
        });
        cells.push(Cell {
            label: clock(repair.seconds),
            ..cell
        });
    }
    state.cells.insert(LIST.into(), cells);
    state.viewports.insert(VIEW.into());
    if event.selected.is_none() {
        state.disabled.insert("repair button".into());
    }
    if none_fits {
        state.disabled.insert(REPAIR_ALL.into());
    }
    let ink = if none_fits { "1 1 1 0.35" } else { "1 1 1 1" };
    // One button and one gap to the left of the original's Repair Item.
    if let Ok(button) = Controls(assets).styled_button(
        REPAIR_ALL,
        "Repair All",
        "fg_dcn14",
        ink,
        [-74., 1., 64., 30.],
    ) {
        state
            .attachments
            .push(("button grp".into(), Arc::new(button)));
    }
    Some(window)
}

#[cfg(test)]
mod tests {
    use super::super::{flow, run::Stage, store};
    use super::*;
    use crate::{
        battle::{self, Phase, Session},
        gameplay::{RobotBody, damage, drive, tyres},
        team_hq::{Dialog, data::NativeData},
    };
    use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};
    use bevy_rapier3d::prelude::*;
    use ra2_formats::teams::Teams;
    use std::{collections::BTreeSet, path::Path, time::Duration};

    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    /// The battle runtime and event flow without a window or GPU, on a copy of the team files.
    fn game(root: &Path) -> App {
        let game = crate::test_assets::game_dir();
        for folder in ["Teams", "AI"] {
            copy(&game.join(folder), &root.join(folder));
        }
        let mut assets = LegacyAssets::default();
        let catalog = Catalog::load(&game, &mut assets).unwrap();
        // The installed team may be in an event of its own.
        let mut teams =
            Teams::decode(&std::fs::read(root.join("Teams/Teams.txt")).unwrap()).unwrap();
        teams.records[0].set_robot_in_event(None).unwrap();
        let mut season = teams.records[0].season().unwrap();
        season.schedule = None;
        teams.records[0].set_season(&season).unwrap();
        store::remove(root, 0).unwrap();
        let data = NativeData {
            events: super::super::EventCatalogue::load(&game),
            ..NativeData::load(root)
        };
        let hq = Headquarters {
            root: root.into(),
            teams,
            selected: Some(0),
            slot: 0,
            slot_selected: true,
            slot_auto: false,
            tab: 2,
            dialog: Some(Dialog::Event(0)),
            logo: String::new(),
            revision: 0,
            catalogue: data.events.len(),
        };
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin))
            .insert_resource(Time::<Fixed>::from_seconds(crate::STEP))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
                crate::STEP,
            )))
            .insert_resource(TimestepMode::Fixed {
                dt: crate::STEP as f32,
                substeps: 1,
            })
            .add_plugins(RapierPhysicsPlugin::<NoUserData>::default().in_fixed_schedule())
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<ButtonInput<KeyCode>>()
            .insert_resource(crate::config::Config::load(Path::new("@embedded")).unwrap())
            .insert_resource(Navigation {
                page: Page::TeamHQ,
                back: Page::Main,
            })
            .insert_resource(crate::Options {
                game_dir: root.into(),
                config: "@embedded".into(),
                settings_file: default(),
                editor_file: None,
                editor: false,
                smoke_test: false,
                editor_smoke_test: false,
                workshop_check: false,
                exhibition_check: false,
                event_check: false,
                device_check: false,
                multiplayer_check: false,
                destruction: false,
                destruction_check: false,
                damage_demo: false,
                damage_check: false,
                plugins: Default::default(),
            })
            .insert_resource(assets)
            .insert_resource(catalog)
            .insert_resource(data)
            .insert_resource(hq)
            .init_resource::<Event>();
        let context = app
            .world_mut()
            .spawn((
                RapierContextSimulation::default(),
                RapierConfiguration::new(1.),
            ))
            .id();
        app.insert_resource(Garage::simulation(RobotInstance::new(
            0,
            context,
            default(),
        )))
        .insert_resource(Session {
            context,
            arenas: crate::content::arenas::load(&game).unwrap(),
            ..default()
        })
        .add_systems(Update, battle::lifecycle)
        .add_systems(
            FixedUpdate,
            (drive::motors, damage::capture, tyres::contacts)
                .chain()
                .before(PhysicsSet::SyncBackend),
        )
        .add_systems(FixedUpdate, damage::contacts.after(PhysicsSet::Writeback));
        app
    }

    fn play_round(app: &mut App) {
        app.world_mut()
            .run_system_once(
                |mut event: ResMut<Event>,
                 hq: Res<Headquarters>,
                 data: Res<NativeData>,
                 mut session: ResMut<Session>,
                 options: Res<crate::Options>,
                 catalog: Res<Catalog>,
                 mut assets: ResMut<LegacyAssets>| {
                    battle::refresh_library(&mut session, &options, &catalog, &mut assets);
                    flow::play(
                        &mut event,
                        &hq,
                        &data,
                        &mut session,
                        &options,
                        &catalog,
                        &mut assets,
                    )
                },
            )
            .unwrap()
            .unwrap();
        app.update();
        let mut session = app.world_mut().resource_mut::<Session>();
        assert_eq!(session.error, None);
        assert_eq!(session.robots.len(), 2);
        session.phase = Phase::Playing;
    }

    fn on_event<T: 'static>(
        app: &mut App,
        act: fn(&mut Headquarters, &NativeData, &mut Event, &Session) -> T,
    ) -> T {
        app.world_mut()
            .run_system_once(
                move |mut hq: ResMut<Headquarters>,
                      data: Res<NativeData>,
                      mut event: ResMut<Event>,
                      session: Res<Session>| {
                    act(&mut hq, &data, &mut event, &session)
                },
            )
            .unwrap()
    }

    fn player(app: &App) -> &RobotInstance {
        &app.world().resource::<Session>().robots[0]
    }

    fn mass(app: &mut App) -> f32 {
        let bodies = player(app).bodies.clone();
        bodies
            .iter()
            .filter_map(|&body| app.world().get::<ReadMassProperties>(body))
            .map(|properties| properties.get().mass)
            .sum()
    }

    #[test]
    #[ignore = "requires the original robots, components, arenas and Events.txt"]
    fn original_robot_carries_damage_through_the_bench_into_the_next_round() {
        let root = std::env::temp_dir().join(format!("ra2-repairs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut app = game(&root);
        app.world_mut()
            .run_system_once(
                |mut hq: ResMut<Headquarters>,
                 data: Res<NativeData>,
                 mut session: ResMut<Session>,
                 mut event: ResMut<Event>,
                 mut nav: ResMut<Navigation>,
                 options: Res<crate::Options>,
                 catalog: Res<Catalog>,
                 mut assets: ResMut<LegacyAssets>| {
                    battle::refresh_library(&mut session, &options, &catalog, &mut assets);
                    flow::enter(&mut hq, &data, 2, &session, &mut event, &mut nav)
                },
            )
            .unwrap()
            .unwrap();

        play_round(&mut app);
        for _ in 0..120 {
            app.update();
        }
        let robot = player(&app);
        assert_eq!(robot.damage.health.received, 0.);
        let design = robot.document.clone().unwrap();
        let wheels: Vec<_> = (0..design.components.len())
            .filter(|&i| design.components[i].class == "Wheel")
            .collect();
        let [lost, repaired] = wheels[..2] else {
            unreachable!()
        };
        let battery = (0..design.components.len())
            .find(|&i| design.components[i].class == "Battery")
            .unwrap();
        let whole = mass(&mut app);
        let hull = app
            .world()
            .get::<Transform>(player(&app).bodies[0])
            .unwrap()
            .translation;
        let mut session = app.world_mut().resource_mut::<Session>();
        let damage = &mut session.robots[0].damage;
        let quarter = damage.health.parts[0].maximum * 0.25;
        // Chassis hits wore the battery out. It still sits on its mount.
        damage.health.parts[battery].internal = damage.health.parts[battery].maximum;
        damage.pending.extend([
            (lost, 1e6, hull, None),
            (repaired, 1e6, hull, None),
            (0, quarter, hull + Vec3::Y, None),
        ]);
        app.update();
        let robot = player(&app);
        assert_eq!(robot.damage.fragments.len(), 2);
        let dents = robot.damage.shell.as_ref().unwrap().dents();
        assert!(!dents.is_empty(), "The chassis hit left no dent");

        app.world_mut().resource_mut::<Session>().phase = Phase::Finished(Some(0));
        on_event(&mut app, flow::capture).unwrap();
        // The game is closed here and the event resumed from Event.txt.
        let saved = store::load(&root, 0).unwrap().unwrap();
        app.world_mut().resource_mut::<Event>().show(0, saved);
        let run = app.world().resource::<Event>().run.as_ref().unwrap();
        assert_eq!(
            (run.stage, run.bench),
            (Stage::Round { round: 1 }, Some(1800))
        );
        assert_eq!(run.wear.dents, dents);
        assert_eq!(
            run.wear
                .repairs()
                .into_iter()
                .map(|r| (r.component, r.seconds, r.knocked_off))
                .collect::<Vec<_>>(),
            [
                (lost, 1200, true),
                (repaired, 1200, true),
                (0, 300, false),
                (battery, 1200, false)
            ]
        );
        let catalog = app.world().resource::<Catalog>();
        assert_eq!(part_name(&design, catalog, 0), "Chassis");
        assert!(part_name(&design, catalog, lost).contains("Wheel"));

        app.world_mut().resource_mut::<Event>().selected = Some(repaired);
        on_event(&mut app, |hq, data, event, _| flow::repair(hq, data, event)).unwrap();
        app.world_mut().resource_mut::<Event>().selected = Some(lost);
        assert_eq!(
            on_event(&mut app, |hq, data, event, _| flow::repair(hq, data, event)),
            Err("There is not enough time left for this repair".into())
        );
        on_event(&mut app, |hq, data, event, _| {
            flow::finish_repairs(hq, data, event)
        })
        .unwrap();
        let saved = store::load(&root, 0).unwrap().unwrap();
        assert_eq!(saved.bench, None);

        play_round(&mut app);
        let robot = player(&app);
        let health = &robot.damage.health;
        assert_eq!(health.parts[0].fraction(), 0.75);
        assert_eq!(health.parts[repaired].fraction(), 1.);
        assert!(health.operational(repaired) && !health.operational(lost));
        assert!(health.operational(battery));
        assert_eq!(health.parts[battery].fraction(), 0.);
        assert_eq!(robot.damage.detached_roots, [lost]);
        assert!(
            robot.damage.fragments.is_empty(),
            "A lost wheel lies in the arena"
        );
        assert_eq!(robot.damage.shell.as_ref().unwrap().dents(), dents);
        let solids: BTreeSet<_> = robot
            .damage
            .bodies
            .iter()
            .flat_map(|parts| &parts.solids)
            .map(|solid| solid.component)
            .collect();
        assert!(solids.contains(&repaired) && !solids.contains(&lost));
        assert!(
            robot
                .damage
                .bodies
                .iter()
                .flat_map(|parts| &parts.visuals)
                .all(|(component, _)| *component != lost)
        );
        let opponent = &app.world().resource::<Session>().robots[1];
        assert!(
            opponent
                .damage
                .health
                .parts
                .iter()
                .all(|p| p.fraction() == 1.)
        );
        for _ in 0..240 {
            app.update();
        }
        let lighter = whole - mass(&mut app);
        assert!(lighter > 1., "The lost wheel still weighs on the robot");
        let settled = app
            .world()
            .get::<Transform>(player(&app).bodies[0])
            .unwrap();
        assert!(settled.is_finite() && settled.translation.distance(hull) < 3.);
        assert!(
            app.world_mut()
                .query::<&RobotBody>()
                .iter(app.world())
                .count()
                > 0
        );

        // The next win puts the leftover damage and anything new on a fresh half hour.
        app.world_mut().resource_mut::<Session>().phase = Phase::Finished(Some(0));
        on_event(&mut app, flow::capture).unwrap();
        let run = app.world().resource::<Event>().run.as_ref().unwrap();
        assert_eq!(
            (run.stage, run.bench),
            (Stage::Round { round: 2 }, Some(1800))
        );
        assert!(run.wear.parts[&lost].destroyed());
        assert!(run.wear.parts[&0].left <= 0.75);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
