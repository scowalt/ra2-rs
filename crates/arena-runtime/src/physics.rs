//! Translation of neutral geometry into Rapier. Scene policy selects the surface by name.
use arena_core::Model;
use bevy::prelude::*;
use bevy_rapier3d::parry::{
    query::{
        self, ContactManifold, ContactManifoldsWorkspace, DefaultQueryDispatcher,
        NonlinearRigidMotion, PersistentQueryDispatcher, QueryDispatcher, Ray, RayCullingMode,
        ShapeCastHit, ShapeCastOptions, TrackedContact, Unsupported,
        details::{self, NormalConstraints},
    },
    shape::{PackedFeatureId, Shape, Triangle},
};
use bevy_rapier3d::prelude::*;
use bevy_rapier3d::rapier::{
    dynamics::FrictionModel,
    geometry::{ContactData, ContactManifoldData},
    math::Pose,
};

pub struct StaticSurface<'a> {
    pub object: &'a str,
    pub transform: Mat4,
    pub friction: Option<f32>,
    pub restitution: Option<f32>,
}

pub fn spawn_static_surface(
    commands: &mut Commands,
    model: &Model,
    settings: &StaticSurface,
) -> Result<Entity, String> {
    let object = model
        .object(settings.object)
        .ok_or_else(|| format!("No collision object {}", settings.object))?;
    let body = model
        .all_bodies()
        .into_iter()
        .find(|b| b.name == object.name);
    let collider = Collider::trimesh(
        object
            .positions()
            .map(|p| settings.transform.transform_point3(p))
            .collect(),
        object
            .faces
            .iter()
            .map(|f| f.vertices.map(|v| v as u32))
            .collect(),
    )
    .map_err(|e| format!("Invalid collision mesh {}: {e}", object.name))?;
    Ok(commands
        .spawn((
            Name::new(format!("Static collision / {}", object.name)),
            RigidBody::Fixed,
            collider,
            Transform::default(),
            Friction::coefficient(
                settings
                    .friction
                    .unwrap_or_else(|| body.map_or(0.7, |b| b.friction)),
            ),
            Restitution::coefficient(
                settings
                    .restitution
                    .unwrap_or_else(|| body.map_or(0.0, |b| b.restitution)),
            ),
        ))
        .id())
}

/// The physics of a scene whose floors and walls come from [`scenery`].
///
/// Rapier's default friction model holds a sliding part and a twisting part separately, each at
/// full strength. A robot that rests on its panels then cannot turn, although it can drive.
pub fn simulation() -> RapierContextSimulation {
    let mut simulation = RapierContextSimulation::with_query_dispatcher(SceneryContacts);
    simulation.integration_parameters.friction_model = FrictionModel::Coulomb;
    simulation
}

/// Rapier's contacts, plus the deepest point of a part in a [`scenery`] mesh.
///
/// Rapier keeps four corners of the face that lies flattest on the floor, and adds the deepest
/// point in case they miss it. It leaves that point out when it corrects the direction of the
/// contact, even by a rounding error. A tilted chassis whose underside has more than four corners
/// then goes through the floor nose first.
struct SceneryContacts;

/// How much deeper than Rapier's own contacts a point must be to be added.
const DEEPER: f32 = 0.0005;
/// How far past the edge of a triangle a point still counts, so that none falls into a seam.
const SEAM: f32 = 0.0005;

type Manifold = ContactManifold<ContactManifoldData, ContactData>;

/// The point of `part` deepest behind the front or back of `triangle`: where it is on the
/// triangle, on the part, and its distance. `normal` is the direction of Rapier's contact, `at`
/// the pose of the part, and `known` the distance of the deepest point that Rapier has.
fn deepest(
    triangle: &Triangle,
    normal: Vec3,
    at: &Pose,
    part: &dyn Shape,
    prediction: f32,
    known: f32,
) -> Option<(Vec3, Vec3, f32)> {
    let face = triangle.normal()?;
    let part = part.as_support_map()?;
    if normal.dot(face).abs() < 0.9999 {
        return None;
    }
    let point = part.local_support_point(at.rotation.inverse() * -normal);
    let depth = (at * point - triangle.a).dot(normal);
    let on_triangle = at * point - normal * depth;
    let inside = [
        (triangle.a, triangle.b),
        (triangle.b, triangle.c),
        (triangle.c, triangle.a),
    ]
    .iter()
    .all(|(from, to)| {
        let along = (*to - *from).normalize_or_zero();
        along.cross(on_triangle - *from).dot(face) > -SEAM
    });
    if !inside || depth >= prediction || depth + DEEPER >= known {
        return None;
    }
    // A part that stands on the top edge of a wall is behind all of the wall, but leaves it
    // upwards. Rapier may also have found nothing and left the direction of an earlier step.
    let way_out = details::contact_support_map_support_map(at, triangle, part, prediction)?;
    (way_out.normal1.dot(normal) > 0.9).then_some((on_triangle, point, depth))
}

impl PersistentQueryDispatcher<ContactManifoldData, ContactData> for SceneryContacts {
    fn contact_manifolds(
        &self,
        pos12: &Pose,
        a: &dyn Shape,
        b: &dyn Shape,
        prediction: f32,
        manifolds: &mut Vec<Manifold>,
        workspace: &mut Option<ContactManifoldsWorkspace>,
    ) -> Result<(), Unsupported> {
        // Rapier's dispatcher passes itself on to the parts, so the split has to happen here.
        if let (Some(a), Some(b)) = (a.as_composite_shape(), b.as_composite_shape()) {
            details::contact_manifolds_composite_shape_composite_shape(
                self, pos12, a, b, prediction, manifolds, workspace,
            );
            Ok(())
        } else if a.as_trimesh().is_some() || b.as_trimesh().is_some() {
            details::contact_manifolds_trimesh_shape_shapes(
                self, pos12, a, b, prediction, manifolds, workspace,
            );
            Ok(())
        } else {
            DefaultQueryDispatcher.contact_manifolds(pos12, a, b, prediction, manifolds, workspace)
        }
    }

    fn contact_manifold_convex_convex(
        &self,
        pos12: &Pose,
        a: &dyn Shape,
        b: &dyn Shape,
        normals_a: Option<&dyn NormalConstraints>,
        normals_b: Option<&dyn NormalConstraints>,
        prediction: f32,
        manifold: &mut Manifold,
    ) -> Result<(), Unsupported> {
        let ours = |p: &TrackedContact<ContactData>| p.fid2 == PackedFeatureId::UNKNOWN;
        let before = manifold.points.iter().find(|p| ours(p)).map(|p| p.data);
        DefaultQueryDispatcher.contact_manifold_convex_convex(
            pos12, a, b, normals_a, normals_b, prediction, manifold,
        )?;
        let known = manifold.points.iter().map(|p| p.dist);
        let known = known.fold(f32::INFINITY, f32::min);
        let found = match (normals_a, normals_b, a.as_triangle(), b.as_triangle()) {
            (Some(_), None, Some(a), _) => {
                let normal = manifold.local_n1;
                deepest(a, normal, pos12, b, prediction, known)
                    .map(|(on_a, on_b, depth)| (normal, on_a, on_b, depth))
            }
            (None, Some(_), _, Some(b)) => {
                let (at, normal) = (pos12.inverse(), manifold.local_n2);
                deepest(b, normal, &at, a, prediction, known)
                    .map(|(on_b, on_a, depth)| (pos12.rotation * -normal, on_a, on_b, depth))
            }
            _ => None,
        };
        if let Some((normal, on_a, on_b, depth)) = found {
            // When Rapier finds nothing it changes only one of the two directions.
            manifold.local_n1 = normal;
            manifold.local_n2 = pos12.rotation.inverse() * -normal;
            let unknown = PackedFeatureId::UNKNOWN;
            let mut point = TrackedContact::new(on_a, on_b, unknown, unknown, depth);
            point.data = before.unwrap_or_default();
            manifold.points.push(point);
        }
        Ok(())
    }
}

impl QueryDispatcher for SceneryContacts {
    fn intersection_test(
        &self,
        pos12: &Pose,
        a: &dyn Shape,
        b: &dyn Shape,
    ) -> Result<query::ShapeIntersection, Unsupported> {
        DefaultQueryDispatcher.intersection_test(pos12, a, b)
    }
    fn distance(
        &self,
        pos12: &Pose,
        a: &dyn Shape,
        b: &dyn Shape,
    ) -> Result<query::ShapeDistance, Unsupported> {
        DefaultQueryDispatcher.distance(pos12, a, b)
    }
    fn contact(
        &self,
        pos12: &Pose,
        a: &dyn Shape,
        b: &dyn Shape,
        prediction: f32,
    ) -> Result<Option<query::Contact>, Unsupported> {
        DefaultQueryDispatcher.contact(pos12, a, b, prediction)
    }
    fn closest_points(
        &self,
        pos12: &Pose,
        a: &dyn Shape,
        b: &dyn Shape,
        max_dist: f32,
    ) -> Result<query::ClosestPoints, Unsupported> {
        DefaultQueryDispatcher.closest_points(pos12, a, b, max_dist)
    }
    fn cast_shapes(
        &self,
        pos12: &Pose,
        velocity: Vec3,
        a: &dyn Shape,
        b: &dyn Shape,
        options: ShapeCastOptions,
    ) -> Result<Option<ShapeCastHit>, Unsupported> {
        DefaultQueryDispatcher.cast_shapes(pos12, velocity, a, b, options)
    }
    fn cast_shapes_nonlinear(
        &self,
        motion_a: &NonlinearRigidMotion,
        a: &dyn Shape,
        motion_b: &NonlinearRigidMotion,
        b: &dyn Shape,
        start: f32,
        end: f32,
        stop_at_penetration: bool,
    ) -> Result<Option<ShapeCastHit>, Unsupported> {
        DefaultQueryDispatcher.cast_shapes_nonlinear(
            motion_a,
            a,
            motion_b,
            b,
            start,
            end,
            stop_at_penetration,
        )
    }
}

/// How far a neighbouring triangle rises, as a sine, before it is a wall and not a seam.
const WALL: f32 = 0.01;

/// A solid mesh that pushes only straight out of the surface a robot touches.
///
/// Rapier collides with every triangle by itself, so a part that scrapes along a flat floor
/// catches on the line between two of its triangles as if it were a step. Rapier can correct
/// this from the neighbouring triangles, but it then leans the push towards a wall that shares
/// an edge with the floor. Surfaces that meet in an inside corner therefore keep separate
/// vertices. `standing` holds points where robots stand in the scene: some arenas are boxes
/// seen from the inside, whose faces point away from the robots.
pub fn scenery(
    vertices: &[Vec3],
    faces: &[[u32; 3]],
    pose: &Transform,
    standing: &[Vec3],
) -> Result<Collider, String> {
    let plain = Collider::trimesh(vertices.to_vec(), faces.to_vec()).map_err(|e| e.to_string())?;
    let inside_out = plain.raw.as_trimesh().is_some_and(|mesh| {
        let local = pose.to_matrix().inverse();
        let down = local.transform_vector3(Vec3::NEG_Y);
        standing.iter().any(|p| {
            let ray = Ray::new(local.transform_point3(*p), down);
            let floor = |culling| {
                mesh.cast_local_ray_with_culling(&ray, 50., culling)
                    .map_or(f32::INFINITY, |hit| hit.time_of_impact)
            };
            floor(RayCullingMode::IgnoreFrontfaces) < floor(RayCullingMode::IgnoreBackfaces)
        })
    });
    let side = if inside_out { -1. } else { 1. };

    // A corner is a triangle's use of a vertex. Corners with one label stay one vertex.
    let corners: Vec<Vec3> = faces
        .iter()
        .flatten()
        .map(|&i| vertices[i as usize] + Vec3::ZERO)
        .collect();
    let mut label: Vec<usize> = (0..corners.len()).collect();
    for (f, a) in corners.chunks(3).enumerate() {
        let normal = (a[1] - a[0]).cross(a[2] - a[0]).normalize_or_zero() * side;
        for (g, b) in corners.chunks(3).enumerate().skip(f + 1) {
            let shared: Vec<_> = (0..3)
                .filter_map(|i| Some((i, (0..3).find(|&j| a[i] == b[j])?)))
                .collect();
            let [(i, j), (k, l)] = shared[..] else {
                continue;
            };
            let apex = b[3 - j - l];
            if (apex - a[i]).normalize_or_zero().dot(normal) > WALL {
                continue;
            }
            for (mine, other) in [(i, j), (k, l)] {
                let (mine, other) = (label[f * 3 + mine], label[g * 3 + other]);
                for name in label.iter_mut().filter(|name| **name == other.max(mine)) {
                    *name = other.min(mine);
                }
            }
        }
    }
    // Rapier merges equal vertices. One rounding step apart keeps them separate.
    let separate = label
        .iter()
        .map(|&own| {
            let earlier = (0..own).filter(|&i| label[i] == i && corners[i] == corners[own]);
            earlier.fold(corners[own], |v, _| v.with_y(v.y.next_down()))
        })
        .collect();
    let indices = (0..corners.len() as u32)
        .step_by(3)
        .map(|i| [i, i + 1, i + 2])
        .collect();
    Collider::trimesh_with_flags(
        separate,
        indices,
        TriMeshFlags::FIX_INTERNAL_EDGES_TWO_SIDED,
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_rapier3d::rapier::prelude::{
        ColliderBuilder, MassProperties, PhysicsWorld, RigidBodyBuilder, RigidBodyHandle,
    };

    const HALF: f32 = 12.7;

    /// The Combat Arena's shell: a box of twelve triangles that robots drive inside.
    fn arena(outward: bool) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let vertices = (0..8)
            .map(|i| BVec3::new(i & 1 > 0, i & 2 > 0, i & 4 > 0))
            .map(|far| Vec3::select(far, Vec3::new(HALF, 16., HALF), Vec3::new(-HALF, 0., -HALF)))
            .collect();
        let mut faces = vec![
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
            [0, 2, 3],
            [0, 3, 1],
            [4, 5, 7],
            [4, 7, 6],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
        ];
        if !outward {
            faces.iter_mut().for_each(|f| f.swap(1, 2));
        }
        (vertices, faces)
    }

    /// A match with one part of a robot and one fixed mesh, without friction. In the game
    /// either can come first, and Rapier's rounding depends on it, so every test tries both.
    fn world(
        floor: &Collider,
        part: &Collider,
        body: RigidBodyBuilder,
        robot_first: bool,
    ) -> (PhysicsWorld, RigidBodyHandle) {
        let mut world = PhysicsWorld::new();
        world.narrow_phase = simulation().narrow_phase;
        world.integration_parameters.dt = 1. / 120.;
        let part = ColliderBuilder::new(part.raw.clone())
            .density(500.)
            .friction(0.);
        let floor = ColliderBuilder::new(floor.raw.clone()).friction(0.);
        if !robot_first {
            world.insert(RigidBodyBuilder::fixed(), floor.clone());
        }
        let body = world.insert_body(body);
        world.insert_collider(part, Some(body));
        if robot_first {
            world.insert(RigidBodyBuilder::fixed(), floor);
        }
        (world, body)
    }

    /// Slides a hull that rides on a sharp keel over the middle at 8 m/s, without friction.
    /// Returns how much its horizontal velocity changed at most, and how far it sank.
    fn slide(floor: &Collider, heading: f32, robot_first: bool) -> (f32, f32) {
        let hull = [-1., 1.].map(|z| {
            [
                Vec3::new(0., 0., z),
                Vec3::new(-0.6, 0.3, z),
                Vec3::new(0.6, 0.3, z),
            ]
        });
        let turn = Quat::from_rotation_y(heading);
        let velocity = turn * Vec3::NEG_Z * 8.;
        let hull = Collider::convex_hull(hull.as_flattened()).unwrap();
        let (mut world, body) = world(
            floor,
            &hull,
            RigidBodyBuilder::dynamic()
                .translation(velocity * -0.5 + Vec3::Y * 0.001)
                .rotation(turn.to_scaled_axis())
                .linvel(velocity),
            robot_first,
        );
        let (mut change, mut sank) = (0_f32, 0_f32);
        for _ in 0..120 {
            world.step();
            let body = &world.bodies[body];
            change = change.max((body.linvel() - velocity).xz().length());
            sank = sank.max(-body.translation().y);
        }
        (change, sank)
    }

    #[test]
    fn a_low_part_slides_over_the_middle_of_a_flat_floor() {
        let standing = [Vec3::new(3., 0.1, 5.)];
        for outward in [true, false] {
            let (vertices, faces) = arena(outward);
            let floor = scenery(&vertices, &faces, &Transform::IDENTITY, &standing).unwrap();
            for degrees in (0..360_i16).step_by(15) {
                for first in [true, false] {
                    let (change, sank) = slide(&floor, f32::from(degrees).to_radians(), first);
                    assert!(
                        change < 0.1 && sank < 0.01,
                        "heading {degrees}, outward {outward}, robot first {first}: \
                         lost {change:.2} m/s, sank {sank:.3} m"
                    );
                }
            }
        }
    }

    /// The chassis of the community robot Cassius, whose flat underside has eight corners.
    const CHASSIS: [(f32, f32, f32); 14] = [
        (0.66, 0., 1.1),
        (-0.66, 0., 1.1),
        (-0.88, 0., -0.22),
        (0.88, 0., -0.22),
        (0.44, 0., -1.1),
        (-0.44, 0., -1.1),
        (0.88, 0., -0.66),
        (-0.88, 0., -0.66),
        (0.88, 0.54, -0.22),
        (-0.88, 0.54, -0.22),
        (0.88, 0.54, -0.66),
        (-0.88, 0.54, -0.66),
        (-0.44, 0.54, -0.88),
        (0.44, 0.54, -0.88),
    ];

    #[test]
    fn a_tilted_chassis_rests_on_the_floor_and_not_in_it() {
        let (vertices, faces) = arena(true);
        let standing = [Vec3::new(3., 0.1, 5.)];
        let floor = scenery(&vertices, &faces, &Transform::IDENTITY, &standing).unwrap();
        let hull = CHASSIS.map(Vec3::from);
        let shape = Collider::convex_hull(&hull).unwrap();
        for i in 0..144_u8 {
            let (first, tilt) = (i % 2 == 0, if i % 4 < 2 { -0.1 } else { 0.1 });
            // The wheels of a robot keep its chassis from levelling out.
            let turn =
                Quat::from_rotation_y(f32::from(i / 4) * 0.175) * Quat::from_rotation_x(tilt);
            let (mut world, body) = world(
                &floor,
                &shape,
                RigidBodyBuilder::dynamic()
                    .translation(Vec3::new(5., 0.2, 3.))
                    .rotation(turn.to_scaled_axis())
                    .lock_rotations(),
                first,
            );
            for _ in 0..120 {
                world.step();
            }
            let pose = world.bodies[body].position();
            let depth = hull.iter().map(|p| -(pose * *p).y).fold(0., f32::max);
            assert!(
                depth < 0.005,
                "drop {i}, tilt {tilt}, robot first {first}: {depth:.3} m under the floor"
            );
        }
    }

    #[test]
    fn a_chassis_turns_on_a_flat_floor_without_a_jolt() {
        let (vertices, faces) = arena(true);
        let standing = [Vec3::new(3., 0.1, 5.)];
        let floor = scenery(&vertices, &faces, &Transform::IDENTITY, &standing).unwrap();
        let hull = CHASSIS.map(Vec3::from);
        let shape = Collider::convex_hull(&hull).unwrap();
        for i in 0..240_u8 {
            let (first, i) = (i % 2 == 0, f32::from(i / 2));
            let turn =
                Quat::from_rotation_y(i * 0.7) * Quat::from_rotation_x(0.01 * (i * 0.9).sin());
            let low = hull.iter().map(|&p| (turn * p).y).fold(0., f32::min);
            let start = Vec3::new((i * 0.37) % 6. - 3., 0.002 - low, (i * 0.61) % 6. - 3.);
            let (mut world, body) = world(
                &floor,
                &shape,
                RigidBodyBuilder::dynamic()
                    .translation(start)
                    .rotation(turn.to_scaled_axis())
                    .linvel(turn * Vec3::X * 3.)
                    .angvel(Vec3::Y * -6.)
                    .enabled_rotations(false, true, false),
                first,
            );
            let before = world.bodies[body].linvel();
            let mut jolt = 0_f32;
            for _ in 0..240 {
                world.step();
                jolt = jolt.max((world.bodies[body].linvel() - before).xz().length());
            }
            assert!(
                jolt < 0.1,
                "turn {i}, robot first {first}: jolted by {jolt:.2} m/s"
            );
        }
    }

    /// Twists a plate whose weight rests on the corners of one end. Those two corners hold at most
    /// friction x weight x half their distance.
    #[test]
    fn friction_lets_a_plate_turn_about_its_heavy_end() {
        let (weight, friction, end) = (9.81 * 100., 0.5, 0.45);
        let limit = friction * weight * 0.5;
        for (share, turns) in [(0.6, false), (1.4, true)] {
            let mut world = PhysicsWorld::new();
            world.integration_parameters = simulation().integration_parameters;
            world.integration_parameters.dt = 1. / 120.;
            world.insert(
                RigidBodyBuilder::fixed().translation(Vec3::NEG_Y),
                ColliderBuilder::cuboid(10., 1., 10.).friction(friction),
            );
            let body = world.insert_body(
                RigidBodyBuilder::dynamic()
                    .translation(Vec3::Y * 0.1)
                    .additional_mass_properties(MassProperties::new(
                        Vec3::Z * end,
                        100.,
                        Vec3::splat(20.),
                    )),
            );
            world.insert_collider(
                ColliderBuilder::cuboid(0.5, 0.1, 0.5)
                    .density(0.)
                    .friction(friction),
                Some(body),
            );
            world.bodies[body].add_torque(Vec3::Y * limit * share, true);
            for _ in 0..120 {
                world.step();
            }
            let turned = world.bodies[body].rotation().to_scaled_axis().y;
            assert_eq!(
                turned > 0.2,
                turns,
                "at {share} of the limit: {turned:.2} rad"
            );
        }
    }

    /// A platform of 4 by 4 m, 0.3 m high.
    fn platform() -> Collider {
        let corners = [(-2., -2.), (2., -2.), (2., 2.), (-2., 2.)];
        let vertices: Vec<_> = [0.3, 0.]
            .iter()
            .flat_map(|&y| corners.map(|(x, z)| Vec3::new(x, y, z)))
            .collect();
        let mut faces = vec![[0, 2, 1], [0, 3, 2]];
        for (i, j) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
            faces.extend([[i, j, j + 4], [i, j + 4, i + 4]]);
        }
        scenery(&vertices, &faces, &Transform::IDENTITY, &[Vec3::Y]).unwrap()
    }

    #[test]
    fn a_platform_stops_a_robot_and_does_not_lift_it() {
        // Its lowest corner leads.
        let hull = Collider::convex_hull(&[
            Vec3::new(0.5, 0., 0.),
            Vec3::new(-0.5, 0.05, 0.5),
            Vec3::new(-0.5, 0.05, -0.5),
            Vec3::new(0.5, 0.5, 0.5),
            Vec3::new(0.5, 0.5, -0.5),
            Vec3::new(-0.5, 0.5, 0.),
        ])
        .unwrap();
        for step in 0..20_u8 {
            let (mut world, body) = world(
                &platform(),
                &hull,
                RigidBodyBuilder::dynamic()
                    .translation(Vec3::new(-2.6 - f32::from(step) * 0.004, 0., 0.3))
                    .rotation(Vec3::Y * 0.2)
                    .linvel(Vec3::X * 5.)
                    .gravity_scale(0.)
                    .lock_rotations(),
                step % 2 == 0,
            );
            let mut lifted = 0_f32;
            for _ in 0..60 {
                world.step();
                lifted = lifted.max(world.bodies[body].translation().y);
            }
            let through = world.bodies[body].translation().x > -2.2;
            assert!(
                lifted < 0.05 && !through,
                "start {step}: lifted {lifted:.2} m, through the side: {through}"
            );
        }
    }

    /// Its lowest corner is in the top of the platform, and behind all of the side as well.
    #[test]
    fn a_robot_on_the_edge_of_a_platform_is_not_shoved_off() {
        let corners = [
            Vec3::new(0.6, 0., 0.),
            Vec3::new(-0.6, 0., 0.5),
            Vec3::new(-0.6, 0., -0.5),
            Vec3::new(0., 0.4, 0.),
        ];
        let hull = Collider::convex_hull(&corners).unwrap();
        let platform = platform();
        for i in 0..800_u16 {
            let (first, i) = (i % 2 == 0, f32::from(i / 2));
            let turn = Quat::from_rotation_y(i * 0.7)
                * Quat::from_rotation_x(0.02 * (i * 0.3).sin())
                * Quat::from_rotation_z(0.02 * (i * 0.5).cos());
            let low = corners.iter().map(|&p| (turn * p).y).fold(0., f32::min);
            // Half of it is over the edge at x = -2.
            let start = Vec3::new(-1.7, 0.299 - low, (i * 0.37) % 3.6 - 1.8);
            let (mut world, body) = world(
                &platform,
                &hull,
                RigidBodyBuilder::dynamic()
                    .translation(start)
                    .rotation(turn.to_scaled_axis())
                    .lock_rotations(),
                first,
            );
            for _ in 0..12 {
                world.step();
            }
            let moved = (world.bodies[body].translation() - start).xz().length();
            assert!(
                moved < 0.01,
                "start {i}, robot first {first}: shoved {moved:.2} m"
            );
        }
    }
}
