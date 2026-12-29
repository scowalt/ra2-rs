use crate::{
    editor::{
        Editor, Mode,
        catalog::{Catalog, ComponentAsset},
        viewport,
    },
    frontend::{Navigation, Page},
    gameplay::{RobotInstance, spawn},
    legacy_ui,
};
use arena_core::{
    Attachment,
    editor::{chassis, paint},
    robot::RobotDefinition,
};
use bevy::{ecs::system::RunSystemOnce, prelude::*};
use ra2_formats::components::ComponentDefinition;
use std::fs;

const GREEN: [u8; 4] = [0, 255, 0, 255];
const MAGENTA: [u8; 4] = [255, 0, 255, 255];

// As on Elysium, the earlier component has steel in its maps folder but never requests it.
pub(crate) fn robot(label: &str) -> (RobotDefinition, Catalog) {
    let root = std::env::temp_dir().join(format!("ra2-{label}-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let mut catalog = Catalog { root, ..default() };
    let mut robot = arena_core::editor::Workshop::new().robot;
    robot.chassis.bottom = chassis::rectangle(400., 400.);
    robot.chassis.top = robot.chassis.bottom.clone();
    chassis::rebuild(&mut robot.chassis).unwrap();
    for (name, texture, color) in [
        ("bar", "aluminum.bmp", GREEN),
        ("arm", r"C:\exports\Steel.bmp", MAGENTA),
    ] {
        let directory = catalog.root.join(name);
        fs::create_dir_all(directory.join("maps")).unwrap();
        fs::write(
            directory.join("maps/steel.bmp"),
            paint::bmp(1, 1, &color).unwrap(),
        )
        .unwrap();
        let mut model = robot.chassis.model.clone().unwrap();
        model.objects[0].name = name.into();
        let material = model.materials.get_mut(&0).unwrap();
        material.texture.as_mut().unwrap().file = texture.into();
        model.attachments.push(Attachment {
            name: "base".into(),
            transform: Mat4::IDENTITY,
            properties: default(),
        });
        let key = format!("components/{name}.txt");
        let mut part = robot.components[0].clone();
        part.parent = Some(0);
        part.class = "Extender".into();
        part.definition = key.clone();
        robot.components.push(part);
        catalog.components.insert(
            key.clone(),
            ComponentAsset {
                key: key.clone(),
                reference: key,
                definition: ComponentDefinition::parse("base=Extender"),
                model: model.into(),
                source: directory.join("part.gmf"),
                preview: String::new(),
            },
        );
    }
    fs::write(
        catalog.root.join("arm/maps/aluminum.bmp"),
        paint::bmp(1, 1, &MAGENTA).unwrap(),
    )
    .unwrap();
    (robot, catalog)
}

fn pixel(world: &mut World, part: &str) -> Option<[u8; 4]> {
    let (_, handle) = world
        .query::<(&Name, &MeshMaterial3d<StandardMaterial>)>()
        .iter(world)
        .find(|(name, _)| name.starts_with(part))
        .unwrap();
    let material = world
        .resource::<Assets<StandardMaterial>>()
        .get(&handle.0)
        .unwrap();
    let image = world
        .resource::<Assets<Image>>()
        .get(material.base_color_texture.as_ref()?)
        .unwrap();
    Some(image.data.as_ref().unwrap()[..4].try_into().unwrap())
}

fn workshop(catalog: Catalog) -> World {
    let mut world = World::new();
    world.init_resource::<Assets<Mesh>>();
    world.init_resource::<Assets<StandardMaterial>>();
    world.init_resource::<Assets<Image>>();
    world.insert_resource(catalog);
    world.init_resource::<crate::Options>();
    world.init_resource::<legacy_ui::State>();
    world.init_resource::<ButtonInput<KeyCode>>();
    world.init_resource::<Time<Real>>();
    world.init_resource::<Editor>();
    world.insert_resource(legacy_ui::Output::new(
        default(),
        Entity::PLACEHOLDER,
        Entity::PLACEHOLDER,
    ));
    world.insert_resource(Navigation {
        page: Page::Workshop,
        back: Page::Main,
    });
    world.run_system_once(viewport::setup).unwrap();
    world
}

#[test]
fn the_component_preview_uses_only_the_open_robots_maps() {
    let (mut robot, catalog) = robot("preview-maps");
    let mut world = workshop(catalog);
    let mut editor = world.resource_mut::<Editor>();
    editor.mode = Mode::Components;
    editor.component = "components/arm.txt".into();
    let mut observed = Vec::new();
    for _ in 0..2 {
        robot.components.pop();
        world.resource_mut::<Editor>().document.load(robot.clone());
        world.run_system_once(viewport::update).unwrap();
        observed.push(pixel(&mut world, "arm /"));
    }
    fs::remove_dir_all(&world.resource::<Catalog>().root).unwrap();
    assert_eq!(observed, [Some(GREEN), Some(MAGENTA)]);
}

#[test]
fn workshop_searches_earlier_maps_in_each_robots_component_order() {
    let (mut robot, catalog) = robot("workshop-maps");
    let mut world = workshop(catalog);
    let mut observed = Vec::new();
    for _ in 0..2 {
        world.resource_mut::<Editor>().document.load(robot.clone());
        world.run_system_once(viewport::update).unwrap();
        observed.push((pixel(&mut world, "arm /"), pixel(&mut world, "bar /")));
        robot.components.swap(1, 2);
    }
    fs::remove_dir_all(&world.resource::<Catalog>().root).unwrap();
    assert_eq!(
        observed,
        [(Some(GREEN), None), (Some(MAGENTA), Some(MAGENTA))]
    );
}

#[test]
fn a_spawned_robot_uses_earlier_maps_unless_the_component_has_an_override() {
    let (robot, catalog) = robot("spawn-maps");
    let mut observed = Vec::new();
    for remote in [false, true] {
        let mut world = World::new();
        let mut instance = RobotInstance::new(0, Entity::PLACEHOLDER, default());
        instance.placement = Some(Transform::IDENTITY);
        if remote {
            instance.textures.insert(
                ("components/arm.txt".into(), "steel.bmp".into()),
                paint::bmp(1, 1, &[0, 0, 255, 255]).unwrap().into(),
            );
        }
        let mut materials = Assets::default();
        let mut images = Assets::default();
        spawn::robot(
            &mut world.commands(),
            &mut instance,
            &robot,
            &catalog,
            &mut Assets::default(),
            &mut materials,
            &mut images,
        )
        .unwrap();
        world.flush();
        world.insert_resource(materials);
        world.insert_resource(images);
        observed.push(pixel(&mut world, "arm /"));
    }
    fs::remove_dir_all(catalog.root).unwrap();
    assert_eq!(observed, [Some(GREEN), Some([0, 0, 255, 255])]);
}
