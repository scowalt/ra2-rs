//! Neutral model -> reusable GPU assets -> any number of scene instances.
use crate::{
    baked_light::BakedLight,
    content::{TextureSource, texture_name},
    lamps::{self, Finish, Lamp},
    reflection::ReflectionMap,
};
use arena_core::{Material, Model, Object, Texture};
use bevy::{
    asset::RenderAssetUsages,
    image::{
        CompressedImageFormats, ImageAddressMode, ImageFilterMode, ImageSampler,
        ImageSamplerDescriptor, ImageType,
    },
    light::NotShadowCaster,
    mesh::PrimitiveTopology,
    prelude::*,
    render::render_resource::TextureFormat,
};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug)]
pub struct RenderSettings {
    pub roughness: f32,
    /// Fallback for separate opacity maps. Shared diffuse/opacity RGBA textures
    /// use their real alpha mask, without this global transparency approximation.
    pub opacity_map_alpha: f32,
    pub glass: Glass,
    /// Whether light maps and vertex colors replace the lamps, as they do in the original's arenas.
    pub baked_light: bool,
    /// The lamps that reach a model which never moves. Every vertex gets their light once, as the
    /// original computes it each frame, and the surface counts as baked from then on. Surfaces
    /// with a highlight stay with `LampPlugin`.
    pub lamps: Vec<Lamp>,
}
impl RenderSettings {
    pub fn arena() -> Self {
        Self {
            baked_light: true,
            ..default()
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Glass {
    Automatic,
    Arena(&'static [(&'static str, Pane)]),
}

#[derive(Clone, Copy, Debug)]
pub enum Pane {
    Single,
    Inside,
    Outside,
}

impl Pane {
    pub(crate) fn depth_bias(self) -> f32 {
        // Both Box shells have the same center. Keep the entire arena and the
        // effects batch (+100) between them, even from the corner cameras.
        match self {
            Self::Inside => -200.,
            Self::Outside => 200.,
            Self::Single => 0.,
        }
    }
}
impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            roughness: 0.85,
            opacity_map_alpha: 0.18,
            glass: Glass::Automatic,
            baked_light: false,
            lamps: vec![],
        }
    }
}

#[derive(Clone, Default, Resource)]
pub struct ImportStats {
    pub meshes: usize,
    pub triangles: usize,
    pub textures: usize,
    pub missing: usize,
}

#[derive(Default)]
pub struct TextureCache {
    images: HashMap<String, Handle<Image>>,
}
impl TextureCache {
    pub fn len(&self) -> usize {
        self.images.len()
    }
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }
    /// Whether a material with a mask texture is a wall with holes rather than a mesh to see
    /// through. A stock chain-link fence is 31% solid, the gallery in the Half arena 93%.
    pub fn mostly_solid(
        &mut self,
        source: &dyn TextureSource,
        material: &Material,
        images: &mut Assets<Image>,
    ) -> bool {
        let Some(texture) = material.texture.as_ref().filter(|_| alpha_mask(material)) else {
            return false;
        };
        let levels = self
            .load(source, &texture.file, images)
            .map_or([0; 256], |handle| alpha_levels(images.get(&handle)));
        levels[128..].iter().sum::<usize>() * 2 > levels.iter().sum()
    }
    fn load(
        &mut self,
        source: &dyn TextureSource,
        file: &str,
        images: &mut Assets<Image>,
    ) -> Result<Handle<Image>, String> {
        let content = source.read(file)?;
        if let Some(image) = self.images.get(&content.key) {
            return Ok(image.clone());
        }
        let image = Image::from_buffer(
            &content.bytes,
            ImageType::Extension(&content.extension),
            CompressedImageFormats::NONE,
            true,
            ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                mag_filter: ImageFilterMode::Linear,
                min_filter: ImageFilterMode::Linear,
                mipmap_filter: ImageFilterMode::Linear,
                ..default()
            }),
            RenderAssetUsages::default(),
        )
        .map_err(|e| format!("{}: {e}", content.key))?;
        let handle = images.add(image);
        self.images.insert(content.key, handle.clone());
        Ok(handle)
    }
}

/// How many pixels have each alpha level.
fn alpha_levels(image: Option<&Image>) -> [usize; 256] {
    let mut levels = [0; 256];
    let pixels = image
        .and_then(|image| image.convert(TextureFormat::Rgba8UnormSrgb))
        .and_then(|image| image.data)
        .unwrap_or_default();
    for pixel in pixels.as_chunks::<4>().0 {
        levels[pixel[3] as usize] += 1;
    }
    levels
}

/// Whether a texture has a pane of glass: about one half-clear level over a quarter of it.
/// The soft edges of a grille's holes spread thinly over all levels instead. The stock
/// chain-link fence has 4% at its commonest level, Terrorhurtz's armour 49%.
///
/// A pane more than 70% solid, such as Spam's lid, stays solid. Bevy sorts whole blended meshes
/// by their centers, so the clear parts right under that lid would be painted over it.
fn glazed(levels: &[usize; 256]) -> bool {
    let all: usize = levels.iter().sum();
    levels[16..180]
        .windows(16)
        .any(|near| near.iter().sum::<usize>() * 4 >= all.max(1))
}

/// Where a mesh gets its light from. Both kinds are one component, so that they share an
/// archetype: Rapier registers colliders in query order, which archetypes decide.
#[derive(Component, Clone, Debug)]
pub enum Lighting {
    Baked(BakedLight),
    Lamps(Finish),
}

impl Lighting {
    pub fn baked(&self) -> Option<&BakedLight> {
        match self {
            Self::Baked(light) => Some(light),
            Self::Lamps(_) => None,
        }
    }
}

#[derive(Clone)]
struct Part {
    object: usize,
    name: String,
    transform: Mat4,
    lighting: Lighting,
    reflection: ReflectionMap,
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
    glass: bool,
}

#[derive(Clone)]
pub struct PreparedModel {
    parts: Vec<Part>,
    pub stats: ImportStats,
}

impl PreparedModel {
    pub fn mesh_handles(&self) -> impl Iterator<Item = &Handle<Mesh>> {
        self.parts.iter().map(|p| &p.mesh)
    }
    pub fn material_handles(&self) -> impl Iterator<Item = &Handle<StandardMaterial>> {
        self.parts.iter().map(|p| &p.material)
    }

    /// Each object gets its own transform. Mesh/material handles are shared across instances.
    pub fn spawn(&self, commands: &mut Commands, name: &str, transform: Transform) -> Entity {
        self.spawn_on_layer(commands, name, transform, 0)
    }
    pub fn spawn_on_layer(
        &self,
        commands: &mut Commands,
        name: &str,
        transform: Transform,
        layer: usize,
    ) -> Entity {
        self.spawn_tracked(commands, name, transform, layer).0
    }
    /// Return object/entity identities for articulated previews. Submaterials of
    /// the same object share its motion; GPU meshes and materials stay cached.
    pub fn spawn_tracked(
        &self,
        commands: &mut Commands,
        name: &str,
        transform: Transform,
        layer: usize,
    ) -> (Entity, Vec<(usize, Entity)>) {
        let root = commands
            .spawn((
                Name::new(name.to_string()),
                transform,
                Visibility::default(),
            ))
            .id();
        let mut objects = Vec::with_capacity(self.parts.len());
        for part in &self.parts {
            let mut entity = commands.spawn((
                Name::new(part.name.clone()),
                Mesh3d(part.mesh.clone()),
                MeshMaterial3d(part.material.clone()),
                Transform::from_matrix(part.transform),
                bevy::camera::visibility::RenderLayers::layer(layer),
                ChildOf(root),
                part.lighting.clone(),
                part.reflection.clone(),
            ));
            if part.glass {
                entity.insert(NotShadowCaster);
            }
            objects.push((part.object, entity.id()));
        }
        (root, objects)
    }
}
/// The color texture's own alpha channel says where the material has holes.
fn alpha_mask(material: &Material) -> bool {
    material
        .texture
        .as_ref()
        .zip(material.opacity_texture.as_ref())
        .is_some_and(|(color, opacity)| {
            color
                .file
                .replace('\\', "/")
                .eq_ignore_ascii_case(&opacity.file.replace('\\', "/"))
                && color.channel == opacity.channel
                && color.scale.abs_diff_eq(opacity.scale, 0.00001)
                && color.offset.abs_diff_eq(opacity.offset, 0.00001)
                && (color.rotation - opacity.rotation).abs() < 0.00001
        })
}

pub fn prepare_model(
    model: &Model,
    source: &dyn TextureSource,
    settings: &RenderSettings,
    cache: &mut TextureCache,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<PreparedModel, String> {
    model.validate()?;
    let mut stats = ImportStats::default();
    let mut handles = BTreeMap::new();
    let mut loaded = HashMap::new();
    for (&id, material) in &model.materials {
        let submaterials: Vec<(usize, &Material)> = if material.submaterials.is_empty() {
            vec![(0, material)]
        } else {
            material
                .submaterials
                .iter()
                .map(|(&id, material)| (id, material))
                .collect()
        };
        for (sub, material) in submaterials {
            let mut load = |t: &Texture| {
                loaded
                    .entry(t.file.clone())
                    .or_insert_with(|| match cache.load(source, &t.file, images) {
                        Ok(h) => {
                            stats.textures += 1;
                            Some(h)
                        }
                        Err(e) => {
                            stats.missing += 1;
                            warn!("{e}");
                            None
                        }
                    })
                    .clone()
            };
            let texture = material.texture.as_ref().and_then(&mut load);
            // The original blends every material that has an opacity map by the alpha of its color
            // texture, and never reads the map (5aed4c, 5b24e0). It sorts single triangles for
            // that. Here only glass is blended, and textures with plain holes are cut out.
            let pane = match (settings.glass, &material.texture) {
                (Glass::Arena(panes), Some(t))
                    if texture.is_some() && material.opacity_texture.is_some() =>
                {
                    let name = texture_name(&t.file);
                    panes
                        .iter()
                        .find(|(file, _)| *file == name)
                        .map(|&(_, pane)| pane)
                }
                _ => None,
            };
            let light_map = (material.self_illumination_texture.as_ref())
                .filter(|_| settings.baked_light)
                .and_then(|map| load(map).map(|image| (map, image)));
            let reflection = material
                .reflection_texture
                .as_ref()
                .filter(|_| !settings.baked_light)
                .and_then(load)
                .filter(|map| {
                    // Non-power-of-two images share an atlas (5a8e1d, 5cb81d). The original's
                    // camera normals miss their rectangle, as on Summit's 180×180 dome map.
                    // Keep the dark result without sampling unrelated images from that atlas.
                    images.get(map).is_some_and(|image| {
                        image.width().is_power_of_two() && image.height().is_power_of_two()
                    })
                });
            let automatic = matches!(settings.glass, Glass::Automatic);
            let glass = pane.is_some()
                || (automatic
                    && material.opacity_texture.is_some()
                    && texture
                        .as_ref()
                        .is_some_and(|handle| glazed(&alpha_levels(images.get(handle)))));
            let alpha_mask = texture.is_some() && alpha_mask(material);
            let alpha = if material.opacity_texture.is_some() && !alpha_mask && !glass {
                material.alpha.min(settings.opacity_map_alpha)
            } else {
                material.alpha
            };
            let color = if texture.is_some() {
                [1.0; 3]
            } else {
                material.color
            };
            let surface = StandardMaterial {
                base_color: Color::srgba(color[0], color[1], color[2], alpha),
                base_color_texture: texture,
                perceptual_roughness: settings.roughness,
                alpha_mode: if alpha < 0.99 || glass {
                    if material.additive {
                        AlphaMode::Add
                    } else {
                        AlphaMode::Blend
                    }
                } else if alpha_mask {
                    // Perforated metal: solid pixels write depth and holes are
                    // discarded. Blending the whole part makes it look like glass.
                    AlphaMode::Mask(0.5)
                } else {
                    AlphaMode::Opaque
                },
                depth_bias: pane.map_or(0., Pane::depth_bias),
                ..default()
            };
            let clear = pane.is_some() || (automatic && surface.alpha_mode == AlphaMode::Blend);
            handles.insert(
                (id, sub),
                (materials.add(surface), clear, light_map, reflection),
            );
        }
    }
    let mut parts = vec![];
    let mut unculled = BTreeMap::new();
    for (object_index, object) in model.objects.iter().enumerate() {
        if !object.visible || object.faces.is_empty() {
            continue;
        }
        let material = &model.materials[&object.material];
        let mut groups = BTreeMap::<usize, Vec<(usize, &arena_core::Face)>>::new();
        for (index, face) in object.faces.iter().enumerate() {
            let sub = if material.submaterials.is_empty() {
                0
            } else if material.submaterials.contains_key(&face.material) {
                face.material
            } else {
                *material.submaterials.keys().next().unwrap()
            };
            groups.entry(sub).or_default().push((index, face));
        }
        for (sub, faces) in groups {
            let mat = material.submaterials.get(&sub).unwrap_or(material);
            let key = (object.material, sub);
            let (surface, glass, light_map, reflection) = &handles[&key];
            let mut handle = surface;
            let mut positions = vec![];
            let mut normals = vec![];
            let mut uv = vec![];
            let mut light_uv = vec![];
            let mut corner_light = vec![];
            let baked_colors = object.colors.as_ref().filter(|_| settings.baked_light);
            // A highlight moves with the camera, so it cannot be computed once.
            let lamps = Some(&settings.lamps).filter(|l| {
                !l.is_empty()
                    && light_map.is_none()
                    && baked_colors.is_none()
                    && mat.highlight.is_none()
                    && reflection.is_none()
            });
            let tint = Vec3::from_array(if mat.texture.is_some() {
                [1.; 3]
            } else {
                mat.color
            });
            let shader_lamps = light_map.is_none() && baked_colors.is_none() && lamps.is_none();
            let mut colors = vec![];
            for &(index, face) in &faces {
                let corners = face.normals.map(lamp_normal);
                if shader_lamps && corners.iter().any(|&(_, len)| len > 0. && len != 1.) {
                    corner_light.resize(positions.len(), [1., 0.]);
                    corner_light.extend(corners.map(|(_, len)| [len, 1.]));
                }
                for (i, (direction, length)) in corners.into_iter().enumerate() {
                    positions.push(object.vertices[face.vertices[i]].to_array());
                    normals.push(direction.to_array());
                    uv.push(match &mat.texture {
                        Some(texture) => texture_uv(object, index, i, texture),
                        None => face.uv[i],
                    });
                    if let Some((texture, _)) = light_map {
                        light_uv.push(texture_uv(object, index, i, texture));
                    }
                    if let Some(baked) = baked_colors {
                        let [r, g, b] = baked.vertices[baked.faces[index][i]];
                        colors.push([r, g, b, 1.]);
                    }
                    if let Some(lamps) = lamps {
                        let point = object.vertices[face.vertices[i]];
                        let normal = object.transform.transform_vector3(direction);
                        let shade = lamps::shade(
                            lamps,
                            object.transform.transform_point3(point),
                            normal.normalize_or_zero() * length,
                            tint,
                            mat.ambient.into(),
                        );
                        colors.push(shade.extend(1.).to_array());
                    }
                }
            }
            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::default(),
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv);
            if !corner_light.is_empty() {
                corner_light.resize(mesh.count_vertices(), [1., 0.]);
                mesh.insert_attribute(lamps::CORNER_LIGHT, corner_light);
            }
            // Only the mesh's own flag counts: the original ignores the material's. Bevy's
            // `double_sided` stays off, because it turns normals round by winding and the
            // original lights both sides by the normals in the file.
            if object.double_sided {
                handle = unculled.entry(key).or_insert_with(|| {
                    let mut material = materials.get(handle).unwrap().clone();
                    material.cull_mode = None;
                    materials.add(material)
                });
            }
            parts.push(Part {
                object: object_index,
                name: format!("{} / {}", object.name, mat.name),
                transform: object.transform,
                lighting: if light_map.is_some() || !colors.is_empty() {
                    Lighting::Baked(BakedLight {
                        light_map: light_map.as_ref().map(|(_, image)| image.clone()),
                    })
                } else {
                    Lighting::Lamps(mat.into())
                },
                reflection: ReflectionMap {
                    image: reflection.clone(),
                },
                mesh: meshes.add(with_baked_light(mesh, light_uv, colors)),
                material: handle.clone(),
                glass: *glass,
            });
            stats.meshes += 1;
            stats.triangles += faces.len();
        }
    }
    Ok(PreparedModel { parts, stats })
}

fn lamp_normal(normal: Vec3) -> (Vec3, f32) {
    let (direction, length) = normal.normalize_and_length();
    if length == 0. {
        (Vec3::ZERO, 0.)
    } else if normal.is_normalized() {
        (direction, 1.)
    } else {
        (direction, length)
    }
}

/// Where a texture lies on one corner of a face, for a V axis that points down.
fn texture_uv(object: &Object, face: usize, corner: usize, texture: &Texture) -> [f32; 2] {
    let mut point = Vec2::from_array(object.faces[face].uv[corner]);
    if texture.channel > 1
        && let Some(channel) = object.uv_channels.get(&texture.channel)
        && let Some(face) = channel.faces.get(face)
    {
        point = channel.vertices[face[corner]];
    }
    let source = Vec2::new(point.x, 1.0 - point.y) * texture.scale;
    let mapped = Vec2::from_angle(texture.rotation).rotate(source) + texture.offset;
    [mapped.x, 1.0 - mapped.y]
}

fn with_baked_light(mut mesh: Mesh, light_uv: Vec<[f32; 2]>, colors: Vec<[f32; 4]>) -> Mesh {
    if !light_uv.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, light_uv);
    }
    if !colors.is_empty() {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    }
    mesh
}
