//! The lamps of an arena file, which light robots and every surface without baked light.
//! The original gives them to Direct3D as point lights. A lamp fades with distance only if the file
//! says so, and then by its own formula. Bevy's point lights always fade with the square of the
//! distance. The original also mixes light and color as they are displayed, so half the light is
//! half the shown color.
use crate::reflection::{ReflectionMap, ReflectionPlugin};
use crate::render::Lighting;
use arena_core::Material;
use bevy::{
    asset::embedded_asset,
    camera::visibility::RenderLayers,
    mesh::{MeshVertexAttribute, MeshVertexBufferLayoutRef},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
        VertexFormat,
    },
    shader::{ShaderRef, load_shader_library},
};

/// Direct3D 8 takes no more.
const MOST: usize = 8;

/// The light that is everywhere. The original sets it once, when it starts Direct3D (58f3b0).
const AMBIENT: f32 = 38. / 255.;

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct Lamp {
    position: Vec3,
    light: Vec3,
    /// What it adds to a highlight.
    glare: Vec3,
    /// What divides the light at a distance d: x + y·d + z·d².
    fade: Vec3,
}

impl Lamp {
    /// `end` is where the file says that the light ends, if it fades at all. The factors are the
    /// ones the original passes on, so a robot close to a fading lamp gets more than its full light.
    /// The original dims the light by the lamp's intensity, but not the highlight.
    pub fn new(position: Vec3, color: Vec3, intensity: f32, end: Option<f32>) -> Self {
        Self {
            position,
            light: color * intensity,
            glare: color,
            fade: end.map_or(Vec3::X, |end| Vec3::new(0.4, 3. / end, 40. / (end * end))),
        }
    }
}

/// What a surface without a texture or a highlight looks like in the light of the lamps.
/// `lamps.wesl` does the same.
pub fn shade(lamps: &[Lamp], point: Vec3, normal: Vec3, color: Vec3, ambient: Vec3) -> Vec3 {
    let light = lamps
        .iter()
        .map(|lamp| {
            let to_lamp = lamp.position - point;
            let distance = to_lamp.length();
            let facing = normal.dot(to_lamp.normalize_or_zero()).clamp(0., 1.);
            lamp.light * facing / lamp.fade.dot(Vec3::new(1., distance, distance * distance))
        })
        .sum::<Vec3>();
    (ambient * AMBIENT + color * light).min(Vec3::ONE)
}

/// Lights every mesh on its `RenderLayers` that is not `unlit`, in place of Bevy's lights.
#[derive(Component)]
#[require(RenderLayers)]
pub struct Lamps(pub Vec<Lamp>);

/// What the mesh's material makes of the light, apart from its color.
#[derive(Clone, Copy, Debug, ShaderType)]
pub struct Finish {
    ambient: Vec3,
    highlight: Vec3,
    power: f32,
}

impl Default for Finish {
    fn default() -> Self {
        Self {
            ambient: Vec3::ONE * AMBIENT,
            highlight: Vec3::ZERO,
            power: 1.,
        }
    }
}

impl From<&Material> for Finish {
    fn from(material: &Material) -> Self {
        let plain = Self {
            ambient: Vec3::from_array(material.ambient) * AMBIENT,
            ..default()
        };
        material.highlight.map_or(plain, |spot| Self {
            highlight: spot.color.into(),
            power: spot.power,
            ..plain
        })
    }
}

/// Authored normal length and a flag shared by the three corners of a vertex-lit face.
pub const CORNER_LIGHT: MeshVertexAttribute =
    MeshVertexAttribute::new("CornerLight", 0x5241324c, VertexFormat::Float32x2);

pub type LampMaterial = ExtendedMaterial<StandardMaterial, LampLight>;

#[derive(Asset, AsBindGroup, TypePath, Clone, Debug)]
pub struct LampLight {
    #[uniform(100)]
    lamps: LampUniform,
    #[texture(101)]
    #[sampler(102)]
    reflection: Option<Handle<Image>>,
}

#[derive(ShaderType, Clone, Debug)]
struct LampUniform {
    lamps: [Lamp; MOST],
    finish: Finish,
    color: Vec3,
    count: u32,
    has_reflection: u32,
}

impl MaterialExtension for LampLight {
    fn fragment_shader() -> ShaderRef {
        "embedded://arena_runtime/lamps.wesl".into()
    }

    fn specialize(
        pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Use the lamp vertex stage only for meshes with normal lengths, never for shadow passes.
        if layout.0.contains(CORNER_LIGHT)
            && descriptor.vertex.shader == pipeline.mesh_pipeline.shader
            && let Some(fragment) = &mut descriptor.fragment
        {
            let vertex = &mut descriptor.vertex;
            vertex.buffers[0] = layout.0.get_layout(&[
                Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
                Mesh::ATTRIBUTE_NORMAL.at_shader_location(1),
                Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
                CORNER_LIGHT.at_shader_location(8),
            ])?;
            vertex.shader = fragment.shader.clone();
            vertex.shader_defs.push("CORNER_LIGHT".into());
            fragment.shader_defs.push("CORNER_LIGHT".into());
        }
        Ok(())
    }
}

/// Both kinds of light: of the lamps, and baked.
pub struct LampPlugin;
impl Plugin for LampPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library!(app, "displayed.wesl");
        load_shader_library!(app, "robot_shadow.wesl");
        embedded_asset!(app, "lamps.wesl");
        app.add_plugins((
            crate::baked_light::BakedLightPlugin,
            ReflectionPlugin,
            MaterialPlugin::<LampMaterial>::default(),
        ))
        .add_systems(PostUpdate, light_meshes);
    }
}

/// `displayed.wesl` returns premultiplied colors.
pub(crate) fn blend_as_displayed(material: &mut StandardMaterial) {
    if material.alpha_mode == AlphaMode::Blend {
        material.alpha_mode = AlphaMode::Premultiplied;
        if material.depth_bias != crate::render::Pane::Outside.depth_bias() {
            material.specular_transmission = 1.;
        }
    }
}

pub(crate) fn light_meshes(
    mut commands: Commands,
    scenes: Query<(&Lamps, &RenderLayers)>,
    meshes: Query<(
        Entity,
        &MeshMaterial3d<StandardMaterial>,
        &RenderLayers,
        Option<&Lighting>,
        Option<&ReflectionMap>,
    )>,
    standard: Res<Assets<StandardMaterial>>,
    mut lit: ResMut<Assets<LampMaterial>>,
) {
    for (Lamps(scene), layers) in &scenes {
        let mut lamps = [Lamp::default(); MOST];
        let count = scene.len().min(MOST);
        lamps[..count].copy_from_slice(&scene[..count]);
        for (entity, material, on, lighting, map) in &meshes {
            let finish = match lighting {
                Some(Lighting::Baked(_)) => continue,
                Some(Lighting::Lamps(finish)) => *finish,
                None => Finish::default(),
            };
            let Some(mut base) = standard.get(material).filter(|m| !m.unlit).cloned() else {
                continue;
            };
            if !on.intersects(layers) {
                continue;
            }
            blend_as_displayed(&mut base);
            // The material's own color dims the light before the sum is cut off at white.
            let color = base.base_color.to_srgba();
            base.base_color = Color::WHITE.with_alpha(color.alpha);
            let reflection = map.and_then(|map| map.image.clone());
            let material = lit.add(LampMaterial {
                base,
                extension: LampLight {
                    lamps: LampUniform {
                        lamps,
                        finish,
                        color: color.to_vec3(),
                        count: count as u32,
                        has_reflection: reflection.is_some() as u32,
                    },
                    reflection,
                },
            });
            commands
                .entity(entity)
                .remove::<MeshMaterial3d<StandardMaterial>>()
                .insert(MeshMaterial3d(material));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::baked_light::{BakedLight, BakedMaterial, bake};

    fn light(lamps: &[Lamp], point: Vec3, normal: Vec3) -> Vec3 {
        shade(lamps, point, normal, Vec3::ONE, Vec3::ZERO)
    }

    #[test]
    fn a_lamp_fades_only_if_the_file_says_so() {
        let at = |distance: f32, end| {
            let lamp = Lamp::new(Vec3::Y * distance, Vec3::new(1., 0.5, 0.), 0.5, end);
            light(&[lamp], Vec3::ZERO, Vec3::Y).x
        };
        assert_eq!(at(1., None), 0.5);
        assert_eq!(at(100., None), 0.5);
        // The three factors that the original passed to Direct3D for a lamp of Bridge of Doom.
        let fade = Lamp::new(Vec3::ZERO, Vec3::ONE, 1., Some(393.7008)).fade;
        assert!(
            fade.abs_diff_eq(Vec3::new(0.4, 0.0076, 0.0003), 0.00005),
            "{fade}"
        );
        assert!((at(393.7008, Some(393.7008)) - 0.5 / 43.4).abs() < 1e-5);
        assert_eq!(at(1., Some(393.7008)), 1., "more than the full light");
    }

    #[test]
    fn lamps_add_up_to_white_and_never_reach_a_far_side() {
        let lamps = [
            Lamp::new(Vec3::Y, Vec3::X, 0.8, None),
            Lamp::new(Vec3::Y * 9., Vec3::new(0.8, 0.5, 0.), 1., None),
            Lamp::new(Vec3::NEG_Y, Vec3::ONE, 1., None),
        ];
        assert_eq!(light(&lamps, Vec3::ZERO, Vec3::Y), Vec3::new(1., 0.5, 0.));
        assert_eq!(light(&lamps, Vec3::ZERO, Vec3::X), Vec3::ZERO);
        assert_eq!(light(&lamps, Vec3::Y, Vec3::X), Vec3::ZERO, "at a lamp");
        // Roadblock's sign shows 21 of its 238 there: the file gives it an ambient color of 0.588.
        let unlit = shade(&lamps, Vec3::ZERO, Vec3::X, Vec3::ONE, Vec3::splat(0.588));
        assert!(unlit.abs_diff_eq(Vec3::splat(21. / 238.), 0.001), "{unlit}");
    }

    #[test]
    fn robot_glass_is_drawn_over_a_copy_of_the_scene_and_front_panes_wait_for_the_sparks() {
        let blended = |alpha_mode, depth_bias| {
            let mut material = StandardMaterial {
                alpha_mode,
                depth_bias,
                ..default()
            };
            blend_as_displayed(&mut material);
            (material.alpha_mode, material.specular_transmission)
        };
        assert_eq!(
            blended(AlphaMode::Blend, 0.),
            (AlphaMode::Premultiplied, 1.)
        );
        assert_eq!(
            blended(AlphaMode::Blend, crate::render::Pane::Outside.depth_bias()),
            (AlphaMode::Premultiplied, 0.)
        );
        assert_eq!(blended(AlphaMode::Opaque, 0.), (AlphaMode::Opaque, 0.));
        assert_eq!(blended(AlphaMode::Add, 0.), (AlphaMode::Add, 0.));
    }

    #[test]
    fn lamps_take_over_their_own_scene_and_leave_flames_alone() {
        let mut app = App::new();
        app.init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<LampMaterial>>()
            .add_systems(PostUpdate, light_meshes);
        let world = app.world_mut();
        world.spawn((
            Lamps(vec![Lamp::new(Vec3::Y, Vec3::ONE, 1., None)]),
            RenderLayers::layer(3),
        ));
        let mut mesh = |unlit, layer| {
            let material = world
                .resource_mut::<Assets<StandardMaterial>>()
                .add(StandardMaterial {
                    base_color: Color::srgba(0.2, 0.4, 0.6, 0.5),
                    unlit,
                    ..default()
                });
            world
                .spawn((MeshMaterial3d(material), RenderLayers::layer(layer)))
                .id()
        };
        let [robot, flame, workshop] = [mesh(false, 3), mesh(true, 3), mesh(false, 7)];
        app.update();
        let lit = |mesh| app.world().get::<MeshMaterial3d<LampMaterial>>(mesh);
        let old = |mesh| app.world().get::<MeshMaterial3d<StandardMaterial>>(mesh);
        assert!(old(robot).is_none() && old(flame).is_some() && old(workshop).is_some());
        assert!(lit(flame).is_none() && lit(workshop).is_none());
        let materials = app.world().resource::<Assets<LampMaterial>>();
        let robot = materials.get(lit(robot).unwrap()).unwrap();
        assert_eq!(robot.base.base_color, Color::WHITE.with_alpha(0.5));
        let lamps = &robot.extension.lamps;
        assert_eq!(lamps.color, Vec3::new(0.2, 0.4, 0.6), "dims the light");
        assert_eq!(lamps.count, 1);
        assert_eq!(lamps.lamps[0].position, Vec3::Y);
    }

    #[test]
    fn each_mesh_gets_only_its_own_kind_of_light() {
        let mut app = App::new();
        app.init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<LampMaterial>>()
            .init_resource::<Assets<BakedMaterial>>()
            .add_systems(PostUpdate, (light_meshes, bake));
        let world = app.world_mut();
        world.spawn((
            Lamps(vec![Lamp::new(Vec3::Y, Vec3::ONE, 1., None)]),
            RenderLayers::layer(3),
        ));
        let shiny = Lighting::Lamps(Finish {
            highlight: Vec3::X,
            power: 7.,
            ..default()
        });
        let light_map = Some(Handle::<Image>::default());
        let baked = Lighting::Baked(BakedLight {
            light_map: light_map.clone(),
        });
        let mut mesh = |lighting: Lighting, layer| {
            let material = world
                .resource_mut::<Assets<StandardMaterial>>()
                .add(StandardMaterial::default());
            world
                .spawn((
                    MeshMaterial3d(material),
                    RenderLayers::layer(layer),
                    lighting,
                ))
                .id()
        };
        let [floor, robot, elsewhere] = [mesh(baked, 3), mesh(shiny.clone(), 3), mesh(shiny, 7)];
        app.update();
        let kinds = |mesh: Entity| {
            let mesh = app.world().entity(mesh);
            (
                mesh.contains::<MeshMaterial3d<StandardMaterial>>(),
                mesh.contains::<MeshMaterial3d<BakedMaterial>>(),
                mesh.contains::<MeshMaterial3d<LampMaterial>>(),
            )
        };
        assert_eq!(kinds(floor), (false, true, false));
        assert_eq!(kinds(robot), (false, false, true));
        assert_eq!(kinds(elsewhere), (true, false, false));
        let world = app.world();
        let floor = world.get::<MeshMaterial3d<BakedMaterial>>(floor).unwrap();
        let floor = world.resource::<Assets<BakedMaterial>>().get(floor);
        assert_eq!(floor.unwrap().extension.light_map, light_map);
        let robot = world.get::<MeshMaterial3d<LampMaterial>>(robot).unwrap();
        let robot = world.resource::<Assets<LampMaterial>>().get(robot);
        let finish = robot.unwrap().extension.lamps.finish;
        assert_eq!((finish.highlight, finish.power), (Vec3::X, 7.));
    }
}
