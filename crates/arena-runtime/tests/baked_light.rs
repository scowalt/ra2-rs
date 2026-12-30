use arena_core::{Face, Highlight, Material, Model, Object, UvChannel, VertexColors};
use arena_runtime::lamps::CORNER_LIGHT;
use arena_runtime::{
    baked_light::BakedLight,
    content::{TextureBytes, TextureSource},
    lamps::Lamp,
    render::{Lighting, RenderSettings, TextureCache, prepare_model},
};
use bevy::{mesh::VertexAttributeValues, prelude::*};
use std::collections::BTreeMap;

/// One white pixel for every file but "missing.bmp".
struct White;
impl TextureSource for White {
    fn read(&self, file: &str) -> Result<TextureBytes, String> {
        if file == "missing.bmp" {
            return Err("No such file".into());
        }
        let mut bytes = vec![0; 18];
        bytes[2] = 2;
        bytes[12] = 1;
        bytes[14] = 1;
        bytes[16] = 24;
        bytes.extend([255; 3]);
        Ok(TextureBytes {
            key: file.into(),
            extension: "tga".into(),
            bytes,
        })
    }
}

fn triangle(light_map: Option<&str>, colors: Option<VertexColors>) -> Model {
    let texture = |file: &str, channel| arena_core::Texture {
        file: file.into(),
        scale: Vec2::ONE,
        offset: Vec2::ZERO,
        rotation: 0.0,
        channel,
    };
    let channel = UvChannel {
        vertices: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
        faces: vec![[2, 1, 0]],
    };
    Model {
        materials: BTreeMap::from([(
            0,
            Material {
                name: "floor".into(),
                color: [0.0, 0.0, 1.0],
                ambient: [1.0; 3],
                alpha: 1.0,
                additive: false,
                two_sided: false,
                texture: None,
                opacity_texture: None,
                self_illumination_texture: light_map.map(|file| texture(file, 2)),
                reflection_texture: None,
                highlight: None,
                submaterials: BTreeMap::new(),
            },
        )]),
        objects: vec![Object {
            name: "floor".into(),
            visible: true,
            double_sided: false,
            parent: None,
            transform: Mat4::IDENTITY,
            vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Z],
            faces: vec![Face {
                vertices: [0, 1, 2],
                material: 0,
                uv: [[0.0; 2]; 3],
                normals: [Vec3::Y; 3],
            }],
            material: 0,
            uv_channels: BTreeMap::from([(2, channel)]),
            colors,
        }],
        ..Default::default()
    }
}

/// The mesh and the baked light that a model turns into.
fn spawn(model: &Model, settings: &RenderSettings) -> (Mesh, Option<BakedLight>) {
    let mut meshes = Assets::<Mesh>::default();
    let prepared = prepare_model(
        model,
        &White,
        settings,
        &mut TextureCache::default(),
        &mut meshes,
        &mut Assets::default(),
        &mut Assets::default(),
    )
    .unwrap();
    let mut world = World::new();
    prepared.spawn(&mut world.commands(), "arena", Transform::default());
    world.flush();
    let (mesh, lighting) = world
        .query::<(&Mesh3d, &Lighting)>()
        .single(&world)
        .unwrap();
    (meshes.get(mesh).unwrap().clone(), lighting.baked().cloned())
}

#[test]
fn lighting_does_not_split_the_mesh_archetype_during_scene_setup() {
    // Rapier registers colliders in Bevy query order. Creating an extra
    // archetype for baked light can reorder the next floor and wheel contacts.
    let mut world = World::new();
    let mut meshes = Assets::default();
    let mut materials = Assets::default();
    let mut images = Assets::default();
    let mut cache = TextureCache::default();
    let mut spawn_part = |map| {
        let model = prepare_model(
            &triangle(map, None),
            &White,
            &RenderSettings::arena(),
            &mut cache,
            &mut meshes,
            &mut materials,
            &mut images,
        )
        .unwrap();
        let (_, parts) =
            model.spawn_tracked(&mut world.commands(), "arena", Transform::default(), 0);
        world.flush();
        world.entity(parts[0].1).archetype().id()
    };
    assert_eq!(spawn_part(None), spawn_part(Some("light.bmp")));
}

#[test]
fn a_light_map_uses_its_own_uv_channel() {
    let mut model = triangle(Some("light.bmp"), None);
    model.objects[0].faces[0].normals[0] = Vec3::Y * 2.;
    let (mesh, light) = spawn(&model, &RenderSettings::arena());
    assert!(light.unwrap().light_map.is_some());
    assert!(mesh.attribute(CORNER_LIGHT).is_none());
    let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else {
        panic!("no light map coordinates");
    };
    assert_eq!(uv[..], [[0.0, 1.0], [1.0, 0.0], [0.0, 0.0]]);
}

#[test]
fn vertex_colors_bake_a_mesh_without_a_light_map() {
    let colors = VertexColors {
        vertices: vec![[1.0; 3], [0.0, 1.0, 0.0]],
        faces: vec![[0, 1, 1]],
    };
    let mut model = triangle(None, Some(colors));
    model.objects[0].faces[0].normals[0] = Vec3::Y * 2.;
    let (mesh, light) = spawn(&model, &RenderSettings::arena());
    assert!(light.unwrap().light_map.is_none());
    assert!(mesh.attribute(CORNER_LIGHT).is_none());
    let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
    else {
        panic!("no vertex colors");
    };
    let green = [0.0, 1.0, 0.0, 1.0];
    assert_eq!(colors[..], [[1.0; 4], green, green]);
}

/// The floor lies in the lamp's light, one unit below it, and its corners at different distances.
#[test]
fn the_lamps_of_an_arena_light_each_corner_of_a_plain_mesh_once() {
    let settings = RenderSettings {
        lamps: vec![Lamp::new(Vec3::Y, Vec3::new(1., 0.5, 1.), 1., None)],
        ..RenderSettings::arena()
    };
    let mut plain = triangle(None, None);
    plain.materials.get_mut(&0).unwrap().ambient = [0.; 3];
    let (mesh, light) = spawn(&plain, &settings);
    assert!(light.is_some());
    let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
    else {
        panic!("no light");
    };
    // The material is blue. The other two corners see the lamp at 45 degrees.
    let aslant = [0., 0., 0.5_f32.sqrt(), 1.];
    for (color, expected) in colors.iter().zip([[0., 0., 1., 1.], aslant, aslant]) {
        assert!(
            Vec4::from(*color).abs_diff_eq(expected.into(), 1e-5),
            "{color:?}"
        );
    }
    // The camera moves a highlight, and light in the file replaces the lamps.
    let mut shiny = triangle(None, None);
    shiny.materials.get_mut(&0).unwrap().highlight = Highlight::new([0.5; 3], 10.);
    assert!(spawn(&shiny, &settings).1.is_none());
    let (mesh, _) = spawn(&triangle(Some("light.bmp"), None), &settings);
    assert!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_none());
}

#[test]
fn lamp_meshes_keep_corner_lengths_separate_from_unit_normals() {
    let mut model = triangle(None, None);
    let mut hub = model.objects[0].faces[0].clone();
    hub.normals = [Vec3::Y, Vec3::Y * 2.72271, Vec3::NEG_Z * 0.5];
    model.objects[0].faces.push(hub);
    let (mesh, light) = spawn(&model, &RenderSettings::default());
    assert!(light.is_none());
    assert!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_none());
    let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
    else {
        panic!("no normals");
    };
    assert_eq!(normals[..5], [Vec3::Y.to_array(); 5]);
    assert_eq!(normals[5], Vec3::NEG_Z.to_array());
    let Some(VertexAttributeValues::Float32x2(lengths)) = mesh.attribute(CORNER_LIGHT) else {
        panic!("no normal lengths for the lamps");
    };
    assert_eq!(lengths[..3], [[1., 0.]; 3]);
    assert_eq!(lengths[3..], [[1., 1.], [2.72271, 1.], [0.5, 1.]]);
}

#[test]
fn static_lamps_use_the_stored_normal_length_not_the_object_scale() {
    let mut model = triangle(None, None);
    model.materials.get_mut(&0).unwrap().ambient = [0.; 3];
    model.objects[0].transform = Mat4::from_scale(Vec3::splat(3.));
    model.objects[0].faces[0].normals = [Vec3::Y * 0.5, Vec3::Y * 2., Vec3::Y];
    let settings = RenderSettings {
        lamps: vec![Lamp::new(Vec3::Y * 4., Vec3::ONE, 0.5, None)],
        ..RenderSettings::arena()
    };
    let (mesh, light) = spawn(&model, &settings);
    assert!(light.is_some());
    assert!(mesh.attribute(CORNER_LIGHT).is_none());
    let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
    else {
        panic!("no light");
    };
    assert_eq!(colors[0], [0., 0., 0.25, 1.]);
    assert_eq!(colors[1], [0., 0., 0.5, 1.]);
    assert_eq!(colors[2], [0., 0., 0.4, 1.]);
}

#[test]
fn lamps_light_everything_else() {
    let white = VertexColors {
        vertices: vec![[1.0; 3]],
        faces: vec![[0; 3]],
    };
    let cases = [
        (triangle(None, None), RenderSettings::arena()),
        // A light map that is not there must not leave the floor unlit.
        (triangle(Some("missing.bmp"), None), RenderSettings::arena()),
        // Robot parts are always lit.
        (
            triangle(Some("light.bmp"), Some(white)),
            RenderSettings::default(),
        ),
    ];
    for (model, settings) in cases {
        let (mesh, light) = spawn(&model, &settings);
        assert!(light.is_none());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_none());
        assert!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_none());
    }
}
