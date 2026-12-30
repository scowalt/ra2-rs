use arena_core::{Material, Model};
use arena_runtime::{
    content::{TextureBytes, TextureSource},
    render::*,
};
use bevy::prelude::*;
use std::collections::BTreeMap;

struct NoTextures;
impl TextureSource for NoTextures {
    fn read(&self, _: &str) -> Result<TextureBytes, String> {
        Err("No texture expected".into())
    }
}

fn plain_material() -> Material {
    Material {
        name: "test".into(),
        color: [1.0; 3],
        ambient: [1.0; 3],
        alpha: 1.0,
        additive: false,
        two_sided: false,
        texture: None,
        opacity_texture: None,
        self_illumination_texture: None,
        reflection_texture: None,
        highlight: None,
        submaterials: BTreeMap::new(),
    }
}

#[test]
fn model_instances_share_gpu_assets_and_have_visible_transform_roots() {
    let model = Model {
        materials: BTreeMap::from([(0, plain_material())]),
        objects: vec![arena_core::Object {
            name: "part".into(),
            transform: Mat4::from_translation(Vec3::X),
            ..object(0, false)
        }],
        ..Default::default()
    };
    let mut meshes = Assets::default();
    let mut materials = Assets::default();
    let mut images = Assets::default();
    let prepared = prepare_model(
        &model,
        &NoTextures,
        &RenderSettings::default(),
        &mut TextureCache::default(),
        &mut meshes,
        &mut materials,
        &mut images,
    )
    .unwrap();
    assert_eq!(meshes.len(), 1);
    assert_eq!(materials.len(), 1);
    let mut world = World::new();
    let first = prepared.spawn(&mut world.commands(), "first", Transform::default());
    let second = prepared.spawn(
        &mut world.commands(),
        "second",
        Transform::from_xyz(10.0, 0.0, 0.0),
    );
    world.flush();
    assert!(world.get::<Visibility>(first).is_some());
    assert!(world.get::<Visibility>(second).is_some());
    let handles: Vec<_> = world
        .query::<&Mesh3d>()
        .iter(&world)
        .map(|h| h.0.id())
        .collect();
    assert_eq!(handles.len(), 2);
    assert_eq!(handles[0], handles[1]);
    assert_eq!(meshes.len(), 1);
}

#[test]
fn light_passes_through_the_clear_lid_of_a_robot() {
    let shadows = |alpha, glass| {
        let model = Model {
            materials: BTreeMap::from([(
                0,
                Material {
                    alpha,
                    ..plain_material()
                },
            )]),
            objects: vec![arena_core::Object {
                name: "lid".into(),
                ..object(0, false)
            }],
            ..Default::default()
        };
        let settings = RenderSettings {
            glass,
            ..Default::default()
        };
        let prepared = prepare_model(
            &model,
            &NoTextures,
            &settings,
            &mut TextureCache::default(),
            &mut Assets::default(),
            &mut Assets::default(),
            &mut Assets::default(),
        )
        .unwrap();
        let mut world = World::new();
        prepared.spawn(&mut world.commands(), "lid", Transform::default());
        world.flush();
        world
            .query_filtered::<&Mesh3d, Without<bevy::light::NotShadowCaster>>()
            .iter(&world)
            .count()
    };
    assert_eq!(shadows(1., Glass::Automatic), 1);
    assert_eq!(shadows(0.25, Glass::Automatic), 0);
    assert_eq!(
        shadows(0.25, Glass::Arena(&[])),
        1,
        "arenas keep their shadows"
    );
}

fn object(material: usize, double_sided: bool) -> arena_core::Object {
    arena_core::Object {
        name: "panel".into(),
        visible: true,
        double_sided,
        parent: None,
        transform: Mat4::IDENTITY,
        vertices: vec![Vec3::ZERO, Vec3::X, Vec3::Z],
        faces: vec![arena_core::Face {
            vertices: [0, 1, 2],
            material: 0,
            uv: [[0.0; 2]; 3],
            normals: [Vec3::Y; 3],
        }],
        material,
        uv_channels: BTreeMap::new(),
        colors: None,
    }
}

/// Fan-made parts store a panel twice, back to back, under a two-sided material. Drawing both
/// sides of each copy would leave a lit and a dark one in the same place.
#[test]
fn only_the_object_turns_culling_off_and_normals_stay_as_stored() {
    let two_sided = Material {
        two_sided: true,
        ..plain_material()
    };
    let model = Model {
        materials: BTreeMap::from([(0, plain_material()), (1, two_sided)]),
        objects: vec![
            object(0, false),
            object(0, true),
            object(0, true),
            object(1, false),
            object(1, true),
        ],
        ..Default::default()
    };
    let mut materials = Assets::default();
    let prepared = prepare_model(
        &model,
        &NoTextures,
        &RenderSettings::default(),
        &mut TextureCache::default(),
        &mut Assets::default(),
        &mut materials,
        &mut Assets::default(),
    )
    .unwrap();
    let drawn: Vec<_> = prepared
        .material_handles()
        .map(|handle| materials.get(handle).unwrap())
        .collect();
    let culled: Vec<_> = drawn.iter().map(|m| m.cull_mode.is_some()).collect();
    assert_eq!(culled, [true, false, false, true, false]);
    assert!(drawn.iter().all(|m| !m.double_sided));
    assert_eq!(materials.len(), 4);
}

/// One row of dark metal with these alpha values.
struct PerforatedTexture(&'static [u8]);
impl TextureSource for PerforatedTexture {
    fn read(&self, file: &str) -> Result<TextureBytes, String> {
        let mut bytes = vec![0; 18];
        bytes[2] = 2;
        bytes[12] = self.0.len() as u8;
        bytes[14] = 1;
        bytes[16] = 32;
        bytes[17] = 8;
        bytes.extend(self.0.iter().flat_map(|&alpha| [64, 64, 64, alpha]));
        Ok(TextureBytes {
            key: file.into(),
            extension: "tga".into(),
            bytes,
        })
    }
}

fn perforated_material() -> Material {
    let map = arena_core::Texture {
        file: "sq_extender.tga".into(),
        scale: Vec2::ONE,
        offset: Vec2::ZERO,
        rotation: 0.0,
        channel: 1,
    };
    Material {
        name: "perforated metal".into(),
        texture: Some(map.clone()),
        opacity_texture: Some(map),
        ..plain_material()
    }
}

#[test]
fn only_the_named_pane_blends_and_light_maps_use_their_own_face_indices() {
    let mut pane = perforated_material();
    pane.self_illumination_texture = Some(arena_core::Texture {
        file: "light.bmp".into(),
        channel: 2,
        ..pane.texture.clone().unwrap()
    });
    let mut wall = object(0, false);
    wall.uv_channels.insert(
        2,
        arena_core::UvChannel {
            vertices: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
            faces: vec![[2, 0, 1]],
        },
    );
    let model = Model {
        materials: BTreeMap::from([(0, pane)]),
        objects: vec![wall],
        ..default()
    };
    for (glass, expected) in [
        (Glass::Arena(&[]), AlphaMode::Mask(0.5)),
        (
            Glass::Arena(&[("sq_extender.tga", Pane::Inside)]),
            AlphaMode::Blend,
        ),
    ] {
        let mut meshes = Assets::default();
        let mut materials = Assets::default();
        let prepared = prepare_model(
            &model,
            &PerforatedTexture(&[40, 255]),
            &RenderSettings {
                glass,
                ..RenderSettings::arena()
            },
            &mut TextureCache::default(),
            &mut meshes,
            &mut materials,
            &mut Assets::default(),
        )
        .unwrap();
        let mesh = meshes.get(prepared.mesh_handles().next().unwrap()).unwrap();
        let material = materials
            .get(prepared.material_handles().next().unwrap())
            .unwrap();
        assert_eq!(material.alpha_mode, expected);
        let Some(bevy::mesh::VertexAttributeValues::Float32x2(uv)) =
            mesh.attribute(Mesh::ATTRIBUTE_UV_1)
        else {
            panic!("missing lightmap UVs")
        };
        assert_eq!(uv, &[[0., 1.], [0., 0.], [1., 0.]]);
    }
}

#[test]
fn a_wall_with_windows_is_solid_and_a_fence_is_not() {
    let solid = |material: &Material, alpha| {
        TextureCache::default().mostly_solid(
            &PerforatedTexture(alpha),
            material,
            &mut Assets::default(),
        )
    };
    let mask = perforated_material();
    assert!(solid(&mask, &[255, 255, 0]));
    assert!(!solid(&mask, &[255, 0, 0]));
    // A separate opacity map is glass, and a plain material has no holes to judge.
    let mut glass = mask.clone();
    glass.opacity_texture.as_mut().unwrap().file = "glass.tga".into();
    assert!(!solid(&glass, &[255, 255, 0]));
    assert!(!solid(&plain_material(), &[255, 255, 0]));
}

#[test]
fn a_half_clear_texture_is_blended_and_soft_edged_holes_are_not() {
    let mut separate = perforated_material();
    separate.opacity_texture.as_mut().unwrap().file = "other.tga".into();
    let mode = |material: &Material, alpha: &'static [u8]| {
        let model = Model {
            materials: BTreeMap::from([(0, material.clone())]),
            ..Default::default()
        };
        let mut materials = Assets::default();
        prepare_model(
            &model,
            &PerforatedTexture(alpha),
            &RenderSettings::default(),
            &mut TextureCache::default(),
            &mut Assets::default(),
            &mut materials,
            &mut Assets::default(),
        )
        .unwrap();
        let material = materials.iter().next().unwrap().1;
        (material.alpha_mode, material.base_color.alpha())
    };
    let armour = &[255, 158, 160, 255];
    let glass = (AlphaMode::Blend, 1.);
    assert_eq!(mode(&perforated_material(), armour), glass);
    // The original never reads the opacity map, so another file there makes no difference.
    assert_eq!(mode(&separate, armour), glass);
    let fence = &[0, 0, 0, 40, 90, 140, 190, 255];
    let cut = (AlphaMode::Mask(0.5), 1.);
    assert_eq!(mode(&perforated_material(), fence), cut);
    let nearly_solid_lid = &[189, 189, 189, 0];
    assert_eq!(mode(&perforated_material(), nearly_solid_lid), cut);
}

#[test]
fn shared_diffuse_opacity_map_preserves_solid_metal_and_real_holes() {
    let model = Model {
        materials: BTreeMap::from([(0, perforated_material())]),
        ..Default::default()
    };
    let mut meshes = Assets::default();
    let mut materials = Assets::default();
    let mut images = Assets::default();
    prepare_model(
        &model,
        &PerforatedTexture(&[255, 0]),
        &RenderSettings::default(),
        &mut TextureCache::default(),
        &mut meshes,
        &mut materials,
        &mut images,
    )
    .unwrap();
    let (_, material) = materials.iter().next().unwrap();
    assert!(matches!(material.alpha_mode,AlphaMode::Mask(cutoff) if cutoff==0.5));
    assert_eq!(
        material.base_color.alpha(),
        1.0,
        "Metal must not inherit the 18% fallback opacity"
    );
    let image = images
        .get(material.base_color_texture.as_ref().unwrap())
        .unwrap();
    let rgba = image
        .convert(bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb)
        .unwrap();
    let data = rgba.data.as_ref().unwrap();
    assert_eq!(data[3], 255);
    assert_eq!(data[7], 0);
}
