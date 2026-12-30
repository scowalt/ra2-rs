//! Shared rendering and Rapier adapters for a native articulated robot.
use super::*;
use crate::editor::catalog::Catalog;
use arena_core::{CollisionGeometry, Highlight, Model, robot::RobotDefinition};
use arena_runtime::{
    content::{ComponentTextures, FileTextures, TextureBytes, TextureSource},
    render::{self, RenderSettings, TextureCache},
};
use bevy_rapier3d::rapier::dynamics::SpringCoefficients;
use ra2_formats::{
    assembly::ResolvedComponent,
    components::{ComponentDefinition, normalize},
};
use std::{collections::BTreeSet, sync::Arc};
/// Solver steps per tick on top of Rapier's own four.
pub(super) const EXTRA_SOLVER_ITERATIONS: usize = 16;
/// Rapier's default joint closes any gap within one solver step, at any speed. When a wall stops
/// a hinged weapon and the chassis runs on, each solver step adds another push, and the wall
/// throws the robot back faster than it came. Softer hinges give about a millimetre while driving.
pub(super) const JOINT_SOFTNESS: SpringCoefficients<f32> = SpringCoefficients {
    natural_frequency: 300.,
    damping_ratio: 1.,
};
/// How far above its place a robot spawns, to drop onto the ground.
pub(crate) const DROP: f32 = 0.12;
/// The original floor pass admits contacts up to 100 mm apart (559720).
pub(super) const CONTACT_RANGE: f32 = 0.1;
struct Paint<'a>(&'a [u8]);
impl TextureSource for Paint<'_> {
    fn read(&self, _: &str) -> Result<TextureBytes, String> {
        let mut bytes = self.0.to_vec();
        if bytes.len() < 18 {
            return Err("Invalid chassis texture".into());
        }
        for p in bytes[18..].as_chunks_mut::<4>().0 {
            p[3] = 255;
        }
        Ok(TextureBytes {
            key: "garage#chassis".into(),
            extension: "tga".into(),
            bytes,
        })
    }
}

// 4dc052 registers the individual wheel before it shares a body with the
// shaft. Its authored sensor contributes here, not to the assembly mass.
fn wheel_center(model: &Model) -> Option<Vec3> {
    let mut weighted = Vec3::ZERO;
    let mut total = 0.;
    for body in model.all_bodies().into_iter().filter(|b| b.mass > 0.) {
        let name = match body.geometry {
            CollisionGeometry::TriangleMeshProxy
            | CollisionGeometry::ConvexProxy
            | CollisionGeometry::Other(6) => &body.proxy,
            _ => &body.name,
        };
        let mut points = model.object(name)?.positions();
        let first = points.next()?;
        let (low, high) = points.fold((first, first), |(lo, hi), p| (lo.min(p), hi.max(p)));
        weighted += (low + high) * (0.5 * body.mass);
        total += body.mass;
    }
    (total > 0.).then(|| weighted / total)
}

// Both the ground sensor and the original box use the rigid pose, not the display scale.
fn rigid_axes(frame: Mat4) -> Option<Mat3> {
    Some(Mat3::from_cols(
        frame.x_axis.truncate().try_normalize()?,
        frame.y_axis.truncate().try_normalize()?,
        frame.z_axis.truncate().try_normalize()?,
    ))
}

fn sensor_hull(sensor: &arena_core::Object, frame: Mat4) -> Option<Collider> {
    let axes = rigid_axes(sensor.transform)?;
    let origin = sensor.transform.w_axis.truncate();
    let points = sensor
        .vertices
        .iter()
        .map(|&p| frame.transform_point3(axes * p + origin))
        .collect::<Vec<_>>();
    Collider::convex_hull(&points)
}

fn sensor_reach(sensor: &arena_core::Object, center: Vec3, rotation: Quat) -> Option<f32> {
    let axes = rigid_axes(sensor.transform)?;
    let offset = sensor.transform.w_axis.truncate() - center;
    sensor
        .vertices
        .iter()
        .map(|&p| (rotation.inverse() * (axes * p + offset)).xz().length())
        .reduce(f32::max)
}

// A polygonal wheel changes height as it rolls. The mean support radius
// over a revolution is the perimeter of its projected hull divided by 2π.
fn rolling_radius(mut points: Vec<Vec2>) -> f32 {
    points.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return 0.;
    }
    let mut perimeter = 0.;
    let mut edge: Vec<Vec2> = Vec::new();
    for _ in 0..2 {
        edge.clear();
        for &p in &points {
            while let [.., a, b] = edge.as_slice() {
                if (*b - *a).perp_dot(p - *b) > 0. {
                    break;
                }
                edge.pop();
            }
            edge.push(p);
        }
        perimeter += edge.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>();
        points.reverse();
    }
    perimeter / std::f32::consts::TAU
}

fn support_radius(model: &Model, rotation: Quat) -> Option<f32> {
    let body = model
        .all_bodies()
        .into_iter()
        .find(|b| !b.disabled && b.mass > 0.)?;
    let rim = match body.geometry {
        CollisionGeometry::TriangleMeshProxy => model.object(&body.proxy)?,
        CollisionGeometry::TriangleMesh | CollisionGeometry::Box => model.object(&body.name)?,
        _ => return None,
    };
    let inverse = rotation.inverse();
    let points = if body.geometry == CollisionGeometry::Box {
        let axes = rigid_axes(rim.transform)?;
        rim.vertices
            .iter()
            .map(|&p| (inverse * (axes * p)).xz())
            .collect()
    } else {
        rim.positions().map(|p| (inverse * p).xz()).collect()
    };
    let radius = rolling_radius(points);
    (radius > 0.).then_some(radius)
}

// A hanging wheel can rotate about its centre of mass while its pivot
// drops. The same vertical impulse moves an off-centre pivot farther.
fn pivot_inverse_mass(parts: &damage::BodyParts, frame: Mat4, pivot: Vec3) -> f32 {
    let m = mass::properties(&parts.solids, &parts.masses);
    let arm = pivot - m.local_center_of_mass;
    let twist = arm.cross(frame.inverse().transform_vector3(Vec3::Y));
    let local = m.principal_inertia_local_frame.inverse() * twist;
    (local * local / m.principal_inertia.max(Vec3::splat(1e-6))).element_sum()
}

fn bottom(parts: &damage::BodyParts, frame: Mat4) -> f32 {
    let down = frame.inverse().transform_vector3(Vec3::NEG_Y);
    parts
        .solids
        .iter()
        .filter_map(|part| {
            let shape = part.collider.raw.as_support_map()?;
            let axis = part.rotation.inverse() * down;
            Some(
                frame.transform_point3(part.position).y - axis.dot(shape.local_support_point(axis)),
            )
        })
        .fold(f32::INFINITY, f32::min)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn robot(
    commands: &mut Commands,
    garage: &mut RobotInstance,
    robot: &RobotDefinition,
    catalog: &Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<(), String> {
    let mut models = vec![ResolvedComponent {
        key: "@chassis".into(),
        model: Arc::new(robot.chassis.model.clone().ok_or("Build a chassis first")?),
        hidden: false,
    }];
    let mut definitions = vec![ComponentDefinition::parse("")];
    for c in robot.components.iter().skip(1) {
        let a = catalog
            .components
            .get(&normalize(&c.definition))
            .ok_or_else(|| format!("Missing component {}", c.definition))?;
        models.push(ResolvedComponent {
            key: a.key.clone(),
            model: ra2_formats::pose::bind_model(&a.model, &a.definition)
                .map(Arc::new)
                .unwrap_or_else(|| a.model.clone()),
            hidden: c.class == "SmartZone",
        });
        definitions.push(a.definition.clone());
    }
    let (assembly, mut rig, rest) = ra2_formats::pose::initial_pose(robot, &models, &definitions)?;
    let mut placement = garage
        .placement
        .ok_or("Robot ground placement was not set")?;
    placement.translation.y += -assembly.bounds.0.y + DROP;
    let placement = placement.to_matrix();
    let heading = garage.start_heading_override.unwrap_or(robot.heading);
    garage.origin = placement * Mat4::from_rotation_y(heading);
    for joint in &mut rig.joints {
        if joint.kind == ActuatorKind::Burst {
            // Native editor end pose is start_angle + stop_angle. Havok's
            // internal limit angle has the opposite sign to Rapier's relative
            // rotation about this reflected axis; keep the BOT's signed stroke.
            joint.start = 0.0;
            joint.limits = Some([joint.start.min(joint.stop), joint.start.max(joint.stop)]);
        }
    }

    garage.damage = damage::State::default();
    garage.damage.health = ra2_formats::health::build(robot, &definitions)?;
    garage.damage.detached_roots = garage.wear.apply(&mut garage.damage.health, robot);
    let missing: BTreeSet<usize> = (0..robot.components.len())
        .filter(|&i| !garage.damage.health.parts[i].attached)
        .collect();
    let mut empty_bodies = BTreeSet::new();
    garage.damage.internals = ra2_formats::health::internals(robot, &assembly, &models);
    garage.damage.plastic_hull = catalog.plastic_armour.contains(&robot.chassis.armour);
    garage.damage.shell = Some(super::surface::Shell::new(&models[0].model)?);
    garage.damage.supplies = definitions
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let number = |key| d.value(key).parse::<f32>().unwrap_or(0.).max(0.);
            damage::Supply {
                component: i,
                electricity: number("electotal"),
                electric_rate: number("elecmaxinoutrate"),
                air: number("airtotal"),
                air_rate: number("airmaxinoutrate"),
            }
        })
        .collect();
    let chassis_inverse = rest[0].inverse();
    let mut tread_offsets = vec![0.; rig.bodies.len()];
    let mut cache = TextureCache::default();
    let textures = crate::content::robots::textures(robot, catalog);
    for (body_index, body) in rig.bodies.iter().enumerate() {
        let mut parts = damage::BodyParts::default();
        let inverse = body.frame.inverse();
        let mut visual_models = vec![];
        let mut wheel_contact = false;
        // A track on a limited axle cannot roll through a revolution. Its
        // length is not a wheel diameter. Keep the installed collision hull.
        let limited_axle = rig
            .joints
            .iter()
            .any(|j| j.child == body_index && j.kind == ActuatorKind::Spin && j.limits.is_some());
        let mut treads = tyres::Tyres::default();
        for (i, asset) in models.iter().enumerate().filter(|(_, a)| !a.hidden) {
            if robot.components[i].class == "Wheel" && rig.objects[i].contains(&body_index) {
                wheel_contact = true;
                // Native 0x4dbf40 checks the immediate mount. Stacked wheels share
                // the spinning body but do not add another drive contact.
                if let Some(parent) = robot.components[i].parent
                    && matches!(
                        robot.components[parent].class.as_str(),
                        "SpinMotor" | "Steering" | "AxleMount"
                    )
                    && let Some((_, center, rotation, shape)) =
                        arena_runtime::robot::wheel_collider(&asset.model)
                    && let Some(cylinder) = shape.raw.as_round_cylinder()
                {
                    let radius = cylinder.inner_shape.radius + cylinder.border_radius;
                    parts.wheels.push((i, radius));
                    if let Some(support) = support_radius(&asset.model, rotation) {
                        // The centre of an eccentric tire revolves around the
                        // shaft. Its initial height is not its mean height.
                        let frame = rest[body_index] * inverse * assembly.parts[i].transform;
                        let axle = frame.transform_vector3(rotation * Vec3::Y).normalize();
                        let arm =
                            rest[body_index].w_axis.truncate() - frame.transform_point3(center);
                        tread_offsets[body_index] =
                            radius - support + arm.reject_from_normalized(axle).y;
                    }
                    // Passive/caster wheels keep Rapier friction. In particular,
                    // a caster may share the chassis body: disabling its whole
                    // compound material would also remove hull-floor friction.
                    if rig.joints.iter().any(|j| {
                        j.component == parent
                            && j.child == body_index
                            && j.kind == ActuatorKind::Spin
                    }) {
                        let sensor = asset.model.object(definitions[i].value("contact"));
                        let frame = inverse * assembly.parts[i].transform;
                        let ground_reach = sensor
                            .and_then(|o| sensor_reach(o, center, rotation))
                            .unwrap_or(
                                cylinder.inner_shape.radius + cylinder.border_radius + 0.025,
                            );
                        treads.0.push(tyres::Tread {
                            component: i,
                            steered: robot.components[parent].class == "Steering",
                            listens: ra2_formats::mechanisms::wheel_contact(
                                &asset.model,
                                &definitions[i],
                            )
                            .is_some(),
                            mount: (chassis_inverse
                                * rest[body_index]
                                * inverse
                                * assembly.parts[i].transform)
                                .transform_point3(wheel_center(&asset.model).unwrap_or(center)),
                            ground_reach,
                            sensor: sensor.and_then(|o| sensor_hull(o, frame)),
                            center: frame.transform_point3(center),
                            axle: frame.transform_vector3(rotation * Vec3::Y).normalize(),
                            friction: body.friction,
                            grip: definitions[i]
                                .value("grip")
                                .parse::<f32>()
                                .unwrap_or(1.)
                                .max(0.),
                            resistance: definitions[i]
                                .value("resistance")
                                .parse::<f32>()
                                .unwrap_or(0.2)
                                .max(0.),
                        });
                    }
                }
            }
            let mass = if i == 0 {
                if body_index == 0 {
                    assembly.parts[0].mass
                } else {
                    0.
                }
            } else {
                asset
                    .model
                    .all_bodies()
                    .iter()
                    .filter(|b| ra2_formats::mechanisms::weighs(&robot.components[i].class, b))
                    .filter(|b| {
                        asset
                            .model
                            .objects
                            .iter()
                            .position(|o| {
                                o.name.eq_ignore_ascii_case(&b.proxy)
                                    || o.name.eq_ignore_ascii_case(&b.name)
                            })
                            .map_or(rig.component_bodies[i], |n| rig.objects[i][n])
                            == body_index
                    })
                    .map(|b| b.mass)
                    .sum()
            };
            if mass > 0. {
                parts.masses.push((i, mass));
            }
            let mut model = (*asset.model).clone();
            model.objects = model
                .objects
                .into_iter()
                .enumerate()
                .filter_map(|(j, mut o)| {
                    if rig.objects[i][j] != body_index {
                        return None;
                    }
                    o.transform = inverse * assembly.parts[i].transform * o.transform;
                    Some(o)
                })
                .collect();
            let colliders = if robot.components[i].class == "Wheel"
                && garage.tuning.smooth_wheel_contacts
                && !limited_axle
                && let Some((name, position, rotation, shape)) =
                    arena_runtime::robot::wheel_collider(&asset.model)
            {
                vec![(
                    name,
                    Mat4::from_rotation_translation(rotation, position),
                    shape,
                )]
            } else {
                arena_runtime::robot::collision_parts(&asset.model)
                    .into_iter()
                    .map(|(n, c)| (n, Mat4::IDENTITY, c))
                    .collect()
            };
            for (name, local, collider) in colliders {
                if let Some(object) = asset
                    .model
                    .objects
                    .iter()
                    .position(|o| o.name.eq_ignore_ascii_case(&name))
                    && rig.objects[i][object] == body_index
                {
                    let (_, rotation, translation) =
                        (inverse * assembly.parts[i].transform * local)
                            .to_scale_rotation_translation();
                    parts.solids.push(damage::Solid {
                        component: i,
                        tool: definitions[i].value("base").eq_ignore_ascii_case("weapon"),
                        profile: ra2_formats::health::contact_profile(
                            &definitions[i],
                            asset
                                .model
                                .materials
                                .get(&asset.model.objects[object].material)
                                .map_or("", |m| m.name.as_str()),
                        ),
                        position: translation,
                        rotation,
                        collider,
                    });
                }
            }
            if model.objects.iter().any(|o| o.visible) && !missing.contains(&i) {
                visual_models.push((i, model));
            }
        }
        // Keep attribution consistent with the mass split used by the rig,
        // including virtual steering knuckles that have no display/proxy object.
        let attributed: f32 = parts.masses.iter().map(|(_, m)| m).sum();
        if attributed > 0. {
            for (_, mass) in &mut parts.masses {
                *mass *= body.mass.max(0.01) / attributed;
            }
        } else {
            let owner = rig
                .joints
                .iter()
                .find(|j| j.child == body_index)
                .map_or(0, |j| j.component);
            parts.masses.push((owner, body.mass.max(0.01)));
        }
        parts.shed(&missing);
        // A body that lost everything stays in place to keep the rig's indices, as after a break.
        let empty = body_index > 0
            && parts.solids.is_empty()
            && parts.masses.is_empty()
            && visual_models.is_empty();
        // Zero-volume axle bodies are valid; attached wheels add geometry to the same group.
        let collider = if parts.solids.is_empty() {
            Collider::ball(0.005)
        } else {
            Collider::compound(
                parts
                    .solids
                    .iter()
                    .map(|s| (s.position, s.rotation, s.collider.clone()))
                    .collect(),
            )
        };
        let transform = Transform::from_matrix(garage.origin * rest[body_index]);
        let mass_properties = if let Some(hub) = rig
            .joints
            .iter()
            .find(|j| j.kind == ActuatorKind::Spin && j.parent == body_index)
            .filter(|_| {
                rig.joints
                    .iter()
                    .any(|j| j.kind == ActuatorKind::Steering && j.child == body_index)
            }) {
            let mut radius_squared = 0.0001_f32;
            for (i, asset) in models.iter().enumerate() {
                for (n, object) in asset.model.objects.iter().enumerate() {
                    if object.visible && rig.objects[i][n] == hub.child {
                        for p in object.positions() {
                            radius_squared = radius_squared.max(
                                (assembly.parts[i].transform.transform_point3(p) - hub.anchor)
                                    .length_squared(),
                            );
                        }
                    }
                }
            }
            ColliderMassProperties::MassProperties(MassProperties {
                mass: body.mass.max(0.01),
                principal_inertia: Vec3::splat(body.mass.max(0.01) * radius_squared * 0.4),
                ..default()
            })
        } else {
            ColliderMassProperties::MassProperties(super::mass::properties(
                &parts.solids,
                &parts.masses,
            ))
        };
        let grip = treads
            .0
            .first()
            .map_or_else(|| tyres::material(body.friction), tyres::Tread::material);
        if !wheel_contact
            && rig
                .joints
                .iter()
                .any(|j| j.child == body_index && j.kind == ActuatorKind::Spin)
        {
            parts.spinner_friction = Some(grip);
        }
        let entity = commands
            .spawn((
                Name::new(body.name.clone()),
                RobotBody,
                RigidBody::Dynamic,
                collider,
                mass_properties,
                transform,
                Velocity::zero(),
                Sleeping::disabled(),
                Ccd::enabled(),
                AdditionalSolverIterations(EXTRA_SOLVER_ITERATIONS),
                grip,
                Restitution::coefficient(0.03),
                Damping {
                    linear_damping: 0.03,
                    angular_damping: 0.1,
                },
                CollisionGroups::new(garage.group, Group::ALL & !garage.group),
                RapierContextEntityLink(garage.context),
            ))
            .id();
        if garage.id != 0 {
            commands.entity(entity).insert(physics::MatchPart);
        }
        if body_index == 0 {
            commands.entity(entity).insert(ExternalForce::default());
        }
        // Track ownership immediately so a failed texture/model load is cleaned up.
        garage.bodies.push(entity);
        commands.entity(entity).insert((
            ReadWorldMassProperties::default(),
            // 521299 integrates inverse inertia times applied torque. Rapier's
            // extra gyroscopic term pitches a fast pivot onto its side.
            GyroscopicForces::disabled(),
            treads,
            RobotOwner(garage.id),
            ExternalImpulse::default(),
        ));
        if empty {
            empty_bodies.insert(body_index);
            commands
                .entity(entity)
                .insert(RigidBody::Fixed)
                .remove::<Collider>();
        }
        for (i, model) in visual_models {
            let model = if i == 0 {
                let mut model = garage
                    .damage
                    .shell
                    .as_ref()
                    .map_or(model.clone(), |s| s.model(&model));
                let [r, g, b, _, power] = robot.chassis.material_parameters;
                for material in model.materials.values_mut() {
                    material.highlight = Highlight::new([r, g, b], power);
                }
                model
            } else {
                model
            };
            let file = if i > 0 {
                Some(ComponentTextures {
                    files: textures.for_model(i, &catalog.components[&models[i].key].source),
                    component: &models[i].key,
                    overrides: &garage.textures,
                })
            } else {
                None
            };
            let paint = Paint(robot.chassis.texture.as_deref().unwrap_or(&[]));
            let source: &dyn TextureSource = if let Some(file) = &file { file } else { &paint };
            let settings = RenderSettings {
                roughness: if i == 0 {
                    (1.0 - robot.chassis.material_parameters[4] / 120.0).clamp(0.08, 0.85)
                } else {
                    0.8
                },
                ..Default::default()
            };
            let prepared = render::prepare_model(
                &model, source, &settings, &mut cache, meshes, materials, images,
            )?;
            if i == 0
                && let Some(shell) = &mut garage.damage.shell
            {
                shell.meshes = prepared.mesh_handles().cloned().collect();
                if let Err(error) = shell.restore_dents(&garage.wear.dents, meshes) {
                    warn!("{}: {error}", robot.name);
                }
            }
            let (visual, meshes) = prepared.spawn_tracked(
                commands,
                &format!("Robot component {i}"),
                Transform::default(),
                garage.layer,
            );
            if garage.layer == crate::battle::LAYER {
                for (_, mesh) in meshes {
                    let mut part = commands.entity(mesh);
                    part.insert(bevy::light::NotShadowReceiver);
                    if i != 0 {
                        part.insert(bevy::light::NotShadowCaster);
                    }
                }
            }
            commands.entity(visual).insert(ChildOf(entity));
            parts.visuals.push((i, visual));
        }
        garage.damage.bodies.push(parts);
    }
    let hull_bottom = bottom(&garage.damage.bodies[0], rest[0]);
    let tread_bottom = garage
        .damage
        .bodies
        .iter()
        .zip(&rest)
        .filter(|(parts, _)| !parts.wheels.is_empty())
        .map(|(parts, &frame)| bottom(parts, frame))
        .fold(f32::INFINITY, f32::min);
    for (i, j) in rig.joints.iter().enumerate() {
        if missing.contains(&j.component) || empty_bodies.contains(&j.child) {
            continue;
        }
        let parent = rig.bodies[j.parent]
            .frame
            .inverse()
            .transform_point3(j.anchor);
        let child = rig.bodies[j.child]
            .frame
            .inverse()
            .transform_point3(j.anchor);
        let axis = if j.axis.length_squared() > 0.5 {
            j.axis
        } else {
            Vec3::X
        };
        let parent_delta = rest[j.parent] * rig.bodies[j.parent].frame.inverse();
        let posed_axis = parent_delta.transform_vector3(axis).normalize();
        let bodies = &mut garage.damage.bodies;
        if j.kind == ActuatorKind::Burst {
            // The blade and tires share the floor pass, but the hull is out of reach.
            let blade = bottom(&bodies[j.child], rest[j.child]);
            bodies[j.child].ground_arm = hull_bottom - blade > CONTACT_RANGE
                && (0.0..CONTACT_RANGE).contains(&(tread_bottom - blade));
        }
        let parts = &bodies[j.child];
        let rate = tyres::PASS_HZ as f32;
        let support = (j.kind == ActuatorKind::Spin && !parts.wheels.is_empty())
            .then(|| hull_bottom - bottom(parts, rest[j.child]))
            .filter(|gap| *gap != 0. && gap.abs() < CONTACT_RANGE)
            .and_then(|gap| {
                let z = posed_axis.cross(Vec3::Y).try_normalize()?;
                let inverse_mass = |i: usize| rig.bodies[i].mass.max(0.01).recip();
                let mut inverse = inverse_mass(j.parent) + inverse_mass(j.child);
                let offset = if parts.wheels.len() == 1 {
                    tread_offsets[j.child]
                } else {
                    0.
                };
                if gap < 0. {
                    inverse += pivot_inverse_mass(&bodies[j.parent], rest[j.parent], parent)
                        + pivot_inverse_mass(parts, rest[j.child], child);
                    let sag = 9.81 / (rate * rate) * rig.bodies[j.child].mass * inverse;
                    let rest = offset.min(-sag);
                    return (gap >= rest).then_some((gap, z, inverse.recip(), rest));
                }
                // At full compression the wheel cannot carry more of the
                // robot's weight than in the original's 12 m/s² gravity.
                let weight_ratio = 9.81 / 12.;
                let mass = inverse.recip();
                if offset < gap && gap - offset < gap * weight_ratio {
                    Some((gap, z, mass, offset))
                } else {
                    Some((gap, z, mass * weight_ratio, 0.))
                }
            });
        let world_basis = if let Some((_, z, ..)) = support {
            Quat::from_mat3(&Mat3::from_cols(posed_axis, z.cross(posed_axis), z))
        } else {
            Quat::from_rotation_arc(Vec3::X, posed_axis)
        };
        let parent_rotation = rest[j.parent].to_scale_rotation_translation().1;
        let child_rotation = rest[j.child].to_scale_rotation_translation().1;
        let linear = matches!(j.kind, ActuatorKind::Piston | ActuatorKind::BurstPiston);
        let mut joint = GenericJointBuilder::new(if linear {
            JointAxesMask::LOCKED_PRISMATIC_AXES
        } else if matches!(
            j.motion,
            arena_core::JointKind::Ball | arena_core::JointKind::Ragdoll { .. }
        ) {
            JointAxesMask::LOCKED_SPHERICAL_AXES
        } else {
            JointAxesMask::LOCKED_REVOLUTE_AXES
        })
        // Both frames must coincide in the configured pose. Reusing an
        // authored axis for both rotated bodies lets locked axes flip the bot.
        .local_basis1(parent_rotation.inverse() * world_basis)
        .local_basis2(child_rotation.inverse() * world_basis)
        .local_anchor1(parent)
        .local_anchor2(child)
        .contacts_enabled(false)
        .softness(JOINT_SOFTNESS)
        .build();
        if let Some((gap, _, mass, rest)) = support {
            // The original floor pass moves the wheel before the hinge sets
            // its return velocity to -gap/dt (535a50). Rapier solves both at
            // once. Both bodies move, so use their reduced mass to turn the
            // requested change in relative speed into a force along the load axis.
            joint.raw.locked_axes.remove(JointAxesMask::LIN_Y);
            joint.set_motor_model(JointAxis::LinY, MotorModel::ForceBased);
            joint.set_motor_position(JointAxis::LinY, rest, mass * rate * rate, mass * rate);
            joint.set_limits(JointAxis::LinY, [rest.min(0.), gap.max(0.)]);
        }
        let motor_axis = if linear {
            JointAxis::LinX
        } else {
            JointAxis::AngX
        };
        if let Some(mut limits) = j.limits {
            if j.kind == ActuatorKind::Spin
                && !parts.wheels.is_empty()
                && !(limits[0]..=limits[1]).contains(&0.)
            {
                // The track lock is authored around its installed angle. The
                // two Rapier joint frames already coincide there.
                let half_travel = (limits[1] - limits[0]) * 0.5;
                limits = [-half_travel, half_travel];
            }
            joint.set_limits(motor_axis, limits);
        }
        joint.set_motor_model(
            motor_axis,
            if matches!(
                j.kind,
                ActuatorKind::Spin
                    | ActuatorKind::Servo
                    | ActuatorKind::Piston
                    | ActuatorKind::Steering
                    | ActuatorKind::Burst
                    | ActuatorKind::BurstPiston
            ) {
                MotorModel::AccelerationBased
            } else {
                MotorModel::ForceBased
            },
        );
        joint.set_motor_max_force(motor_axis, 0.0);
        commands.entity(garage.bodies[j.child]).insert((
            ImpulseJoint::new(garage.bodies[j.parent], joint),
            drive::Motor(i),
        ));
    }
    info!(
        "Robot runtime: {} components, {} bodies, {} joints, battery {}, air {}",
        robot.components.len(),
        rig.bodies.len(),
        rig.joints.len(),
        rig.electrical.capacity,
        rig.pneumatic.capacity
    );
    garage.states = rig
        .joints
        .iter()
        .map(|_| ActuatorState::default())
        .collect();
    garage.commands = vec![Command::default(); robot.components.len()];
    garage.automatic.clear();
    garage.zones = smart_zones::build(robot, &rig, &assembly, &models, catalog);
    devices::spawn(commands, garage, &rig, catalog, meshes, materials, images);
    garage.controls = Controls::default();
    garage.front = crate::battle::ai_controls::WiringAnalysis::front(robot, &rig);
    garage.document = Some(robot.clone());
    garage.rig = Some(rig);
    Ok(())
}
pub(crate) fn read(catalog: &Catalog, path: &str) -> Result<(Model, FileTextures), String> {
    let file = catalog
        .index
        .get(&normalize(path))
        .ok_or_else(|| format!("Missing original asset {path}"))?;
    let model = ra2_formats::ModelImporters::with_ra2()
        .decode(&std::fs::read(file).map_err(|e| e.to_string())?)?
        .model;
    Ok((model, FileTextures::new(file.parent().unwrap())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_support_uses_the_outline_not_hubs_or_repeated_rim_vertices() {
        let radius = rolling_radius(vec![
            Vec2::ONE,
            Vec2::ZERO,
            Vec2::NEG_ONE,
            Vec2::X,
            Vec2::ONE,
            Vec2::new(-1., 1.),
            Vec2::new(1., -1.),
        ]);
        assert!((radius * std::f32::consts::TAU - 8.).abs() < 1e-5);
    }
}
