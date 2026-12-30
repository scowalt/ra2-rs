use bevy::{
    asset::AsAssetId,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::AsBindGroup,
    shader::{ShaderRef, load_shader_library},
};

#[derive(Component, Asset, AsBindGroup, TypePath, Clone, Debug)]
pub(crate) struct ReflectionMap {
    #[texture(101)]
    #[sampler(102)]
    pub image: Option<Handle<Image>>,
}

impl MaterialExtension for ReflectionMap {
    fn fragment_shader() -> ShaderRef {
        "embedded://arena_runtime/reflection.wesl".into()
    }
}

type ReflectiveMaterial = ExtendedMaterial<StandardMaterial, ReflectionMap>;

/// The paint the editor can still tint, swap for a selection, or make translucent.
#[derive(Component)]
pub struct ReflectedPaint(pub MeshMaterial3d<StandardMaterial>);

impl AsAssetId for ReflectedPaint {
    type Asset = StandardMaterial;

    fn as_asset_id(&self) -> AssetId<StandardMaterial> {
        self.0.id()
    }
}

pub struct ReflectionPlugin;
impl Plugin for ReflectionPlugin {
    fn build(&self, app: &mut App) {
        load_shader_library!(app, "reflection.wesl");
        app.add_plugins(MaterialPlugin::<ReflectiveMaterial>::default())
            .add_systems(
                PostUpdate,
                reflect_standard_materials.after(crate::lamps::light_meshes),
            )
            .add_systems(Last, update_paint);
    }
}

fn reflect_standard_materials(
    mut commands: Commands,
    surfaces: Query<
        (Entity, &ReflectionMap, &MeshMaterial3d<StandardMaterial>),
        Added<ReflectionMap>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut materials: ResMut<Assets<ReflectiveMaterial>>,
) {
    for (entity, map, paint) in &surfaces {
        if map.image.is_none() {
            continue;
        }
        let Some(base) = standard.get(paint).filter(|m| !m.unlit) else {
            continue;
        };
        let material = materials.add(ReflectiveMaterial {
            base: base.clone(),
            extension: map.clone(),
        });
        commands
            .entity(entity)
            .remove::<MeshMaterial3d<StandardMaterial>>()
            .insert((ReflectedPaint(paint.clone()), MeshMaterial3d(material)));
    }
}

fn update_paint(
    surfaces: Query<
        (&ReflectedPaint, &MeshMaterial3d<ReflectiveMaterial>),
        Or<(Changed<ReflectedPaint>, AssetChanged<ReflectedPaint>)>,
    >,
    standard: Res<Assets<StandardMaterial>>,
    mut materials: ResMut<Assets<ReflectiveMaterial>>,
) {
    for (paint, material) in &surfaces {
        if let Some(base) = standard.get(&paint.0)
            && let Some(mut material) = materials.get_mut(material)
        {
            material.base = base.clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selected_or_faded_part_keeps_its_reflection() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<StandardMaterial>()
            .init_resource::<Assets<ReflectiveMaterial>>()
            .add_systems(PostUpdate, reflect_standard_materials)
            .add_systems(Last, update_paint);
        let world = app.world_mut();
        let mut paint = world.resource_mut::<Assets<StandardMaterial>>();
        let plain = paint.add(Color::WHITE);
        let selected = paint.add(StandardMaterial {
            emissive: LinearRgba::RED,
            ..default()
        });
        let map = Some(Handle::default());
        let part = world
            .spawn((MeshMaterial3d(plain), ReflectionMap { image: map.clone() }))
            .id();
        app.update();
        let material = app
            .world()
            .get::<MeshMaterial3d<ReflectiveMaterial>>(part)
            .unwrap()
            .clone();
        let surface = |world: &World| {
            let surface = world
                .resource::<Assets<ReflectiveMaterial>>()
                .get(&material)
                .unwrap();
            assert_eq!(surface.extension.image, map);
            (surface.base.emissive, surface.base.base_color.alpha())
        };
        app.world_mut().get_mut::<ReflectedPaint>(part).unwrap().0 =
            MeshMaterial3d(selected.clone());
        app.update();
        assert_eq!(surface(app.world()), (LinearRgba::RED, 1.));
        app.world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .get_mut(&selected)
            .unwrap()
            .base_color
            .set_alpha(0.2);
        app.update();
        assert_eq!(surface(app.world()), (LinearRgba::RED, 0.2));
    }
}
