//! Small fixed pools of sprites and rings for powered parts. They are children of
//! the carrying body: nothing is spawned per frame and cleanup needs no code.
use super::*;
use crate::editor::catalog::Catalog;
use arena_core::device::*;
use bevy::{asset::RenderAssetUsages, camera::visibility::RenderLayers, light::NotShadowCaster};

const FLAMES: usize = 14;
const RINGS: usize = 4;
#[derive(Component)]
pub(crate) struct DeviceVisual;

/// The original flame sprite, shared with the arena flame hazard.
pub(crate) fn flame_texture(
    catalog: &Catalog,
    images: &mut Assets<Image>,
) -> Result<Handle<Image>, String> {
    let path = catalog
        .index
        .get("arenas/particles/flame.tga")
        .ok_or("Missing original flame texture")?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    Ok(images.add(
        Image::from_buffer(
            &bytes,
            bevy::image::ImageType::Extension("tga"),
            bevy::image::CompressedImageFormats::NONE,
            true,
            bevy::image::ImageSampler::linear(),
            RenderAssetUsages::default(),
        )
        .map_err(|e| e.to_string())?,
    ))
}
/// Unlit, two-sided and translucent, like the original particles.
pub(crate) fn glow(
    base_color: Color,
    emissive: LinearRgba,
    texture: Option<Handle<Image>>,
) -> StandardMaterial {
    StandardMaterial {
        base_color,
        base_color_texture: texture,
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        emissive,
        ..default()
    }
}
pub(crate) fn flame_material(texture: Option<Handle<Image>>) -> StandardMaterial {
    glow(Color::WHITE, LinearRgba::rgb(0.25, 0.1, 0.), texture)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn(
    commands: &mut Commands,
    spec: &RigDevice,
    body: Entity,
    layer: usize,
    catalog: &Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Vec<Entity> {
    let ring = |minor| Torus {
        minor_radius: minor,
        major_radius: 0.3,
    };
    let (count, mesh, material) = match spec.kind {
        DeviceKind::Flamethrower | DeviceKind::Cannon => (
            match spec.kind {
                DeviceKind::Cannon if spec.ball.is_none() => return vec![],
                DeviceKind::Cannon => 2,
                _ => FLAMES,
            },
            meshes.add(Rectangle::new(1., 1.)),
            flame_material(
                flame_texture(catalog, images)
                    .inspect_err(|e| warn!("Device flame: {e}"))
                    .ok(),
            ),
        ),
        DeviceKind::Magnet => (
            RINGS,
            meshes.add(ring(0.012)),
            glow(
                Color::srgba(0.35, 0.6, 1., 0.45),
                LinearRgba::rgb(0.1, 0.25, 0.8),
                None,
            ),
        ),
        DeviceKind::Hovercraft => (
            RINGS,
            meshes.add(ring(0.03)),
            glow(Color::srgba(0.85, 0.9, 1., 0.035), LinearRgba::BLACK, None),
        ),
    };
    let material = materials.add(material);
    (0..count)
        .map(|_| {
            commands
                .spawn((
                    DeviceVisual,
                    ChildOf(body),
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::default(),
                    Visibility::Hidden,
                    RenderLayers::layer(layer),
                    NotShadowCaster,
                ))
                .id()
        })
        .collect()
}
/// What each part shows and sounds like. The host has the real output; a client
/// derives it from the replicated commands, reserves and ball positions.
pub(crate) fn present(
    mut host: ResMut<crate::garage::Garage>,
    mut battle: Option<ResMut<crate::battle::Session>>,
    poses: Query<(&Transform, &Velocity), With<RobotBody>>,
    time: Res<Time>,
) {
    let client = battle.as_ref().is_some_and(|s| s.network && !s.authority);
    for robot in instances_mut(&mut host, battle.as_deref_mut())
        .filter(|r| r.active && !r.devices.is_empty())
    {
        let Some(rig) = &robot.rig else {
            continue;
        };
        for (i, spec) in rig.devices.iter().enumerate() {
            let shown = if !robot.damage.health.operational(spec.component) {
                0.
            } else if !client {
                robot.devices[i].state.output
            } else if robot.running && robot.controllable() {
                presented_output(
                    spec,
                    robot.command(spec.component),
                    rig.electrical.remaining,
                    rig.pneumatic.remaining,
                )
            } else {
                0.
            };
            // Only the host knows when a shot happens. A client sees the ball leave.
            let leaving = client
                && robot.devices[i]
                    .ball
                    .and_then(|ball| poses.get(ball).ok())
                    .zip(poses.get(robot.bodies[spec.body]).ok())
                    .is_some_and(|((ball, velocity), (body, _))| {
                        velocity.linear.length() > BALL_SPEED * 0.5
                            && ball.translation.distance(body.transform_point(spec.outlet)) < 2.
                    });
            let device = &mut robot.devices[i];
            device.shown = shown;
            device.flash = if leaving {
                1.
            } else {
                (device.flash - time.delta_secs() / 0.15).max(0.)
            };
        }
    }
}
#[allow(clippy::type_complexity)]
pub(crate) fn animate(
    host: Res<crate::garage::Garage>,
    battle: Option<Res<crate::battle::Session>>,
    cameras: Query<&Transform, (With<Camera3d>, Without<DeviceVisual>)>,
    poses: Query<&Transform, (With<RobotBody>, Without<DeviceVisual>)>,
    mut visuals: Query<(&mut Transform, &mut Visibility), With<DeviceVisual>>,
    time: Res<Time>,
) {
    let clock = time.elapsed_secs_wrapped();
    for (index, robot) in instances(&host, battle.as_deref()).enumerate() {
        let (Some(rig), false) = (&robot.rig, robot.devices.is_empty()) else {
            continue;
        };
        let camera = battle
            .as_ref()
            .filter(|_| index > 0)
            .map_or(host.camera, |s| s.camera);
        let camera = cameras.get(camera).map_or(Quat::IDENTITY, |c| c.rotation);
        for (spec, device) in rig.devices.iter().zip(&robot.devices) {
            let Ok(body) = poses.get(robot.bodies[spec.body]) else {
                continue;
            };
            let level = match spec.kind {
                DeviceKind::Cannon => device.flash,
                _ => device.shown,
            };
            let facing = body.rotation.inverse() * camera;
            for (i, entity) in device.visuals.iter().enumerate() {
                let Ok((mut pose, mut visibility)) = visuals.get_mut(*entity) else {
                    continue;
                };
                visibility.set_if_neq(if level > 0.01 {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                });
                if level <= 0.01 {
                    continue;
                }
                let phase = i as f32 / device.visuals.len() as f32;
                *pose = match spec.kind {
                    DeviceKind::Flamethrower => {
                        let t = (clock * 1.8 + phase).fract();
                        let spread = spec.axis.any_orthonormal_vector();
                        let around = Quat::from_axis_angle(spec.axis, i as f32 * 2.4) * spread;
                        Transform {
                            translation: spec.outlet
                                + (spec.axis * t + around * t * FLAME_SPREAD * 0.8)
                                    * device.reach.max(0.3),
                            rotation: facing * Quat::from_rotation_z(i as f32 * 1.7),
                            scale: Vec3::splat((0.12 + 0.5 * t) * (0.6 + 0.4 * level)),
                        }
                    }
                    DeviceKind::Cannon => Transform {
                        translation: spec.outlet + spec.axis * (0.15 + 0.2 * i as f32),
                        rotation: facing * Quat::from_rotation_z(i as f32 * 0.8),
                        scale: Vec3::splat((0.35 + 0.35 * i as f32) * (0.4 + 0.6 * level)),
                    },
                    // Rings run toward the pole and tighten as the pull grows.
                    DeviceKind::Magnet => {
                        let t = 1. - (clock * 1.3 + phase).fract();
                        Transform {
                            translation: spec.outlet + spec.axis * (0.05 + t * 1.1),
                            rotation: Quat::from_rotation_arc(Vec3::Y, spec.axis),
                            scale: Vec3::splat(0.35 + t * 0.9),
                        }
                    }
                    // Air spreads over the ground under the engine.
                    DeviceKind::Hovercraft => {
                        let t = (clock * 1.6 + phase).fract();
                        let level = body.rotation.inverse();
                        Transform {
                            translation: spec.outlet
                                + level * Vec3::NEG_Y * (device.reach - 0.03).max(0.) * t.sqrt(),
                            rotation: level,
                            // Flat, so that it reads as moving air and not as a ring.
                            scale: Vec3::new(1., 0.15, 1.) * (0.4 + t * 1.6),
                        }
                    }
                };
            }
        }
    }
}
