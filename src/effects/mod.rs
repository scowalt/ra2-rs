//! Cosmetic impact effects, all driven by the strikes each robot queued.
mod art;
mod decals;
mod particles;
#[cfg(test)]
mod tests;

use crate::{
    battle,
    editor::catalog::Catalog,
    frontend::{Navigation, Page},
    gameplay::{RobotBody, RobotInstance, instances, instances_mut},
    garage::Garage,
    multiplayer::Multiplayer,
    settings::EngineSettings,
};
use arena_core::effects::{MARK_HP, MOTOR_SMOKE_RATE, Strike, motor_smokes};
use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::{NoFrustumCulling, RenderLayers},
    light::NotShadowCaster,
    mesh::{Indices, PrimitiveTopology, VertexAttributeValues},
    prelude::*,
};
use bevy_rapier3d::prelude::*;
use decals::Marks;
use particles::{Particles, Quads};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

pub(crate) struct EffectsPlugin;
impl Plugin for EffectsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Effects>()
            .add_systems(Startup, setup.after(crate::editor::setup))
            .add_systems(
                Update,
                play.after(battle::Presentation).after(crate::editor::Edit),
            );
    }
}

#[derive(Component)]
struct ParticleVisual;

/// One of the two persistent particle meshes.
struct Cloud {
    entity: Entity,
    mesh: Handle<Mesh>,
    quads: Quads,
}
#[derive(Default)]
struct Chassis {
    marks: Marks,
    visual: Option<(Entity, Handle<Mesh>)>,
    /// Skin revision the mesh was last built on.
    revision: u64,
    dirty: bool,
}

#[derive(Resource, Default)]
pub(crate) struct Effects {
    pool: Particles,
    /// Keyed by the robot's chassis body, so a respawn starts clean.
    marks: BTreeMap<Entity, Chassis>,
    /// Additive sparks, then alpha-blended debris and smoke.
    clouds: Vec<Cloud>,
    material: Handle<StandardMaterial>,
    /// Camera and first chassis of the scene the particles belong to.
    scene: Option<(Entity, Entity)>,
    drawn: bool,
    strikes: u64,
    worst_ms: f64,
}

/// What the offscreen checks read back.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Report {
    /// Strikes turned into effects since startup.
    pub strikes: u64,
    pub sparks: usize,
    pub shrapnel: usize,
    pub smoke: usize,
    pub marks: usize,
    /// Longest this system has taken in one frame.
    pub worst_ms: f64,
}

impl Effects {
    pub(crate) fn report(&self) -> Report {
        let (sparks, shrapnel, smoke) = self.pool.alive();
        Report {
            strikes: self.strikes,
            sparks,
            shrapnel,
            smoke,
            marks: self.marks.values().map(|c| c.marks.count()).sum(),
            worst_ms: self.worst_ms,
        }
    }
    /// Removes what is on screen, as turning the option off does.
    pub(crate) fn clear(&mut self, commands: &mut Commands) {
        self.pool.clear();
        for chassis in std::mem::take(&mut self.marks).into_values() {
            if let Some((entity, _)) = chassis.visual {
                commands.entity(entity).try_despawn();
            }
        }
    }
}

fn setup(
    mut commands: Commands,
    mut effects: ResMut<Effects>,
    catalog: Res<Catalog>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let atlas = images.add(art::atlas(&catalog));
    effects.material = materials.add(StandardMaterial {
        base_color_texture: Some(atlas.clone()),
        alpha_mode: AlphaMode::Blend,
        perceptual_roughness: 0.9,
        reflectance: 0.2,
        cull_mode: None,
        ..default()
    });
    for alpha_mode in [AlphaMode::Add, AlphaMode::Blend] {
        let material = materials.add(StandardMaterial {
            base_color_texture: Some(atlas.clone()),
            alpha_mode,
            unlit: true,
            cull_mode: None,
            // Sorts the particles after the marks they fly over.
            depth_bias: 100.,
            ..default()
        });
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, Vec::<[f32; 3]>::new())
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, Vec::<[f32; 2]>::new())
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, Vec::<[f32; 4]>::new())
        .with_inserted_indices(Indices::U16(vec![]));
        upload(&mut mesh, &Quads::default());
        let mesh = meshes.add(mesh);
        let entity = commands
            .spawn((
                Name::new("Effect particles"),
                ParticleVisual,
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material),
                Transform::default(),
                Visibility::Hidden,
                RenderLayers::from_layers(&[9, battle::LAYER]),
                NotShadowCaster,
                NoFrustumCulling,
            ))
            .id();
        effects.clouds.push(Cloud {
            entity,
            mesh,
            quads: Quads::default(),
        });
    }
}

/// Refills a particle mesh in place.
fn upload(mesh: &mut Mesh, quads: &Quads) {
    // An empty vertex buffer cannot be drawn; one collapsed quad stands in.
    let count = quads.len().max(1);
    if let Some(VertexAttributeValues::Float32x3(values)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
    {
        values.clear();
        values.extend_from_slice(&quads.positions);
        values.resize(count * 4, default());
    }
    if let Some(VertexAttributeValues::Float32x2(values)) = mesh.attribute_mut(Mesh::ATTRIBUTE_UV_0)
    {
        values.clear();
        values.extend_from_slice(&quads.uvs);
        values.resize(count * 4, default());
    }
    if let Some(VertexAttributeValues::Float32x4(values)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_COLOR)
    {
        values.clear();
        values.extend_from_slice(&quads.colors);
        values.resize(count * 4, default());
    }
    if let Some(Indices::U16(indices)) = mesh.indices_mut() {
        indices.truncate(count * 6);
        for quad in indices.len() / 6..count {
            let first = (quad * 4) as u16;
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
    }
}

/// Height of the arena or garage surface under `point`.
fn floor_below(contexts: &ReadRapierContext<()>, context: Entity, point: Vec3) -> Option<f32> {
    let (simulation, colliders, joints, rigidbody_set) =
        contexts.rapier_context.get(context).ok()?;
    let context = RapierContext {
        simulation,
        colliders,
        joints,
        rigidbody_set,
    };
    let origin = point + Vec3::Y * 0.05;
    context
        .cast_ray(
            origin,
            Vec3::NEG_Y,
            20.,
            true,
            QueryFilter::default()
                .exclude_sensors()
                .groups(CollisionGroups::new(
                    Group::ALL,
                    crate::battle::arena::SCENERY,
                )),
        )
        .map(|(_, distance)| origin.y - distance)
}

/// Where a damaged motor smokes from, in the world.
fn smoke_source(
    robot: &RobotInstance,
    component: usize,
    poses: &Query<&Transform, With<RobotBody>>,
) -> Option<Vec3> {
    let pose = |body: usize| robot.bodies.get(body).and_then(|e| poses.get(*e).ok());
    robot
        .damage
        .bodies
        .iter()
        .enumerate()
        .find_map(|(body, parts)| {
            let (sum, count) = parts
                .solids
                .iter()
                .filter(|s| s.component == component)
                .fold((Vec3::ZERO, 0), |(sum, n), s| (sum + s.position, n + 1));
            (count > 0)
                .then(|| pose(body).map(|p| p.transform_point(sum / count as f32)))
                .flatten()
        })
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn play(
    mut commands: Commands,
    mut effects: ResMut<Effects>,
    settings: Res<EngineSettings>,
    nav: Res<Navigation>,
    mut garage: ResMut<Garage>,
    mut session: Option<ResMut<battle::Session>>,
    mut network: Option<ResMut<Multiplayer>>,
    (game_time, real_time): (Res<Time<Virtual>>, Res<Time<bevy::time::Real>>),
    cameras: Query<(&Camera, &Transform), Without<RobotBody>>,
    poses: Query<&Transform, With<RobotBody>>,
    contexts: ReadRapierContext<()>,
    mut visibility: Query<&mut Visibility, With<ParticleVisual>>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let started = Instant::now();
    let effects = &mut *effects;

    let mut strikes = Vec::<(Entity, u32, Strike)>::new();
    if instances(&garage, session.as_deref()).any(|r| !r.damage.strikes.is_empty()) {
        for robot in instances_mut(&mut garage, session.as_deref_mut()) {
            let root = robot.bodies.first().copied();
            let id = robot.id;
            strikes.extend(
                robot
                    .damage
                    .strikes
                    .drain(..)
                    .filter_map(|s| root.map(|root| (root, id, s))),
            );
        }
    }
    // Guests draw what the host reports, whatever the host itself has switched off.
    if session.as_ref().is_some_and(|s| s.network && s.authority)
        && let Some(network) = &mut network
    {
        let remote: Vec<_> = strikes
            .iter()
            .filter(|(_, id, strike)| (1..=4).contains(id) && strike.valid())
            .map(|(_, id, strike)| ((id - 1) as u8, *strike))
            .collect();
        if !remote.is_empty() {
            network.strikes(remote);
        }
    }

    let roots: BTreeSet<Entity> = instances(&garage, session.as_deref())
        .filter_map(|r| r.bodies.first().copied())
        .collect();
    effects.marks.retain(|root, chassis| {
        let kept = roots.contains(root);
        if !kept && let Some((entity, _)) = &chassis.visual {
            commands.entity(*entity).try_despawn();
        }
        kept
    });

    let view = |camera: Entity| {
        cameras
            .get(camera)
            .ok()
            .filter(|(c, _)| c.is_active)
            .map(|(_, pose)| *pose)
    };
    let battle = session.as_deref().and_then(|s| {
        view(s.camera).map(|pose| (s.camera, pose, s.robots.iter().collect::<Vec<_>>()))
    });
    let paused = battle.is_some() && session.as_ref().is_some_and(|s| s.net_paused);
    let scene = if !settings.effects {
        effects.clear(&mut commands);
        None
    } else {
        battle.or_else(|| {
            view(garage.camera).map(|pose| {
                let robots = garage.instance.active.then_some(&garage.instance);
                (garage.camera, pose, robots.into_iter().collect())
            })
        })
    };
    let Some((camera, view, robots)) = scene else {
        effects.scene = None;
        effects.pool.clear();
        draw(effects, &default(), &mut meshes, &mut visibility);
        return;
    };
    let key = (
        camera,
        robots
            .first()
            .and_then(|r| r.bodies.first().copied())
            .unwrap_or(Entity::PLACEHOLDER),
    );
    if effects.scene.replace(key) != Some(key) {
        effects.pool.clear();
    }

    // The match clock stops on the results page; the last explosion still has to land.
    let dt = if nav.page == Page::Results {
        real_time.delta_secs()
    } else {
        game_time.delta_secs()
    };
    let dt = if paused { 0. } else { dt.min(0.05) };
    effects.pool.step(dt);

    for (root, _, strike) in &strikes {
        let Some(robot) = robots.iter().find(|r| r.bodies.first() == Some(root)) else {
            continue;
        };
        let Some(Ok(pose)) = robot
            .bodies
            .get(usize::from(strike.body))
            .map(|e| poses.get(*e))
        else {
            continue;
        };
        let world = Strike {
            point: pose.transform_point(strike.point),
            outward: pose.rotation * strike.outward,
            ..*strike
        };
        let burst = world.burst();
        let floor = (burst.sparks + burst.shrapnel > 0)
            .then(|| floor_below(&contexts, robot.context, world.point))
            .flatten();
        effects.pool.emit(&world, floor);
        effects.strikes += 1;
        // Only the chassis skin takes marks, and its frame is body 0's.
        if strike.component == 0
            && strike.body == 0
            && strike.mark.is_some()
            && strike.hp >= MARK_HP
            && let Some(shell) = &robot.damage.shell
            && let Some(hit) = shell.locate(strike.point, strike.outward)
        {
            let chassis = effects.marks.entry(*root).or_default();
            chassis.dirty |= chassis.marks.add(&shell.geometry, &hit, strike);
        }
    }

    for robot in robots.iter().filter(|_| dt > 0.) {
        let motors: BTreeSet<_> = robot
            .rig
            .iter()
            .flat_map(|rig| &rig.joints)
            .filter(|joint| joint.kind.is_motor())
            .map(|joint| joint.component)
            .collect();
        for component in motors {
            let Some(part) = robot.damage.health.parts.get(component) else {
                continue;
            };
            if part.attached
                && motor_smokes(part.fraction())
                && effects.pool.random() < MOTOR_SMOKE_RATE * dt
                && let Some(at) = smoke_source(robot, component, &poses)
            {
                effects.pool.motor_smoke(at);
            }
        }
    }

    draw(effects, &view, &mut meshes, &mut visibility);

    for robot in &robots {
        let (Some(&root), Some(shell)) = (robot.bodies.first(), &robot.damage.shell) else {
            continue;
        };
        let Some(chassis) = effects.marks.get_mut(&root) else {
            continue;
        };
        if chassis.marks.is_empty() || (!chassis.dirty && chassis.revision == shell.revision) {
            continue;
        }
        let handle = match &chassis.visual {
            Some((_, handle)) => handle.clone(),
            None => {
                let handle = meshes.add(Mesh::new(
                    PrimitiveTopology::TriangleList,
                    RenderAssetUsages::default(),
                ));
                let entity = commands
                    .spawn((
                        Name::new("Chassis marks"),
                        Mesh3d(handle.clone()),
                        MeshMaterial3d(effects.material.clone()),
                        Transform::default(),
                        RenderLayers::layer(robot.layer),
                        NotShadowCaster,
                        NoFrustumCulling,
                    ))
                    // Attached after spawning, like the chassis skin: the body has no Visibility.
                    .insert(ChildOf(root))
                    .id();
                chassis.visual = Some((entity, handle.clone()));
                handle
            }
        };
        if let Some(mut mesh) = meshes.get_mut(&handle) {
            let (mut positions, mut normals, mut uvs) = default();
            chassis
                .marks
                .write(&shell.geometry, &mut positions, &mut normals, &mut uvs);
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        }
        chassis.dirty = false;
        chassis.revision = shell.revision;
    }
    effects.worst_ms = effects
        .worst_ms
        .max(started.elapsed().as_secs_f64() * 1000.);
}

/// Refills the particle meshes while anything is alive, and once more to empty them.
fn draw(
    effects: &mut Effects,
    camera: &Transform,
    // `ResMut`, so that a quiet frame does not mark the assets changed.
    meshes: &mut ResMut<Assets<Mesh>>,
    visibility: &mut Query<&mut Visibility, With<ParticleVisual>>,
) {
    let alive = !effects.pool.is_empty();
    if !alive && !effects.drawn {
        return;
    }
    effects.drawn = alive;
    let [additive, blended] = effects.clouds.as_mut_slice() else {
        return;
    };
    additive.quads.clear();
    blended.quads.clear();
    effects
        .pool
        .write(camera, &mut additive.quads, &mut blended.quads);
    for cloud in [additive, blended] {
        if let Some(mut mesh) = meshes.get_mut(&cloud.mesh) {
            upload(&mut mesh, &cloud.quads);
        }
        if let Ok(mut visible) = visibility.get_mut(cloud.entity) {
            visible.set_if_neq(if cloud.quads.len() > 0 {
                Visibility::Visible
            } else {
                Visibility::Hidden
            });
        }
    }
}
