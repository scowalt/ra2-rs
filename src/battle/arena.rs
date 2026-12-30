//! Generic original GMF scene instantiation: collision, articulated scenery and native starts.
pub(crate) use super::hazards::{Kind, Trap, tick};
use super::*;
use crate::{
    content::arenas::{Arena, HazardKind},
    editor::catalog::Catalog,
    gameplay::smart_zones::Probe,
};
use arena_core::{Body, JointKind, Model};
use arena_runtime::{
    baked_light::robot_shadow,
    content::FileTextures,
    lamps::{Lamp, Lamps},
    render::{self, Glass, Pane, RenderSettings, TextureCache},
};
use bevy::light::NotShadowReceiver;
use std::collections::{BTreeMap, BTreeSet};
/// Hammers, spikes and other jointed parts. They rest inside the fixed scenery, and the
/// original arena files turn off collisions between the two.
const MECHANISM: Group = Group::GROUP_32;
/// Scripted hinge force in this solver's units: enough for a Hellraiser to toss a robot, but
/// not for a hammer to press one into the floor, which ejects it at hundreds of m/s.
const HINGE_FORCE: f32 = 5.;
/// Everything of the arena that a ray should hit.
pub(crate) const SCENERY: Group = Group::GROUP_1.union(MECHANISM);
#[derive(Clone, Debug)]
pub(crate) struct Zone {
    pub min: Vec3,
    pub max: Vec3,
    inverse: Mat4,
    local_min: Vec3,
    local_max: Vec3,
    /// The local box in the arena's frame.
    hull: Collider,
}
impl Zone {
    /// How far outside the box a robot still counts as in it.
    const MARGIN: Vec3 = Vec3::new(0.25, 0.5, 0.25);
    pub fn from_object(model: &Model, name: &str) -> Result<Self, String> {
        let o = model
            .object(name)
            .ok_or_else(|| format!("Missing native arena zone {name}"))?;
        let (local_min, local_max) = aabb(o.vertices.iter().copied()).ok_or("Empty arena zone")?;
        let (min, max) = aabb(o.positions()).unwrap();
        let corners: Vec<_> = (0..8)
            .map(|i| BVec3::new(i & 1 > 0, i & 2 > 0, i & 4 > 0))
            .map(|far| {
                o.transform
                    .transform_point3(Vec3::select(far, local_max, local_min))
            })
            .collect();
        let hull = Collider::convex_hull(&corners)
            .ok_or_else(|| format!("Flat native arena zone {name}"))?;
        Ok(Self {
            min,
            max,
            inverse: o.transform.inverse(),
            local_min,
            local_max,
            hull,
        })
    }
    pub fn probe(&self) -> Probe<'_> {
        Probe::new(&self.hull, &Transform::IDENTITY)
    }
    pub fn contains(&self, p: Vec3) -> bool {
        let p = self.inverse.transform_point3(p);
        p.cmpge(self.local_min - Self::MARGIN).all() && p.cmple(self.local_max + Self::MARGIN).all()
    }
    /// The box around every point that `contains` accepts.
    pub fn reach(&self) -> (Vec3, Vec3) {
        let to_arena = self.inverse.inverse();
        let (min, max) = (self.local_min - Self::MARGIN, self.local_max + Self::MARGIN);
        let corners = (0..8)
            .map(|i| BVec3::new(i & 1 > 0, i & 2 > 0, i & 4 > 0))
            .map(|far| to_arena.transform_point3(Vec3::select(far, max, min)));
        aabb(corners).unwrap()
    }
}
pub(crate) fn aabb(points: impl Iterator<Item = Vec3>) -> Option<(Vec3, Vec3)> {
    points.fold(None, |bounds: Option<(Vec3, Vec3)>, p| {
        Some(bounds.map_or((p, p), |(a, b)| (a.min(p), b.max(p))))
    })
}
#[derive(Clone)]
pub(crate) struct Spring {
    pub entity: Entity,
    pub rest: Quat,
    pub strength: f32,
    pub damping: f32,
    pub mass: f32,
}
#[derive(Clone)]
pub(crate) struct Joint {
    pub entity: Entity,
    pub linear: bool,
    pub axis: Vec3,
    pub limits: [f32; 2],
    pub force_scale: f32,
}
#[derive(Default)]
pub(crate) struct State {
    pub bounds: Option<(Vec3, Vec3)>,
    pub camera_shell: Option<Collider>,
    pub ringout_y: f32,
    pub king: Option<Zone>,
    pub hill_clock: f32,
    pub springs: Vec<Spring>,
    pub debris: Vec<(Entity, usize)>,
    /// Local collision triangles, keyed by their arena body for live transforms.
    pub ai_obstacles: ai_obstacles::Geometry,
    /// The way of the computer robots, in the arena script's axes.
    pub routes: arena_core::route::Routes,
    pub king_owner: Option<usize>,
}
pub(crate) struct Loaded {
    pub entities: Vec<Entity>,
    pub traps: Vec<Trap>,
    pub starts: Vec<Transform>,
    pub state: State,
}
/// Bridge of Doom's ramps end in a sharp edge that hovers 2 to 3 cm over the floor,
/// out of sight below the drawn bridge. The original's wedges mostly get over it
/// (docs/NATIVE_ROUTE_AUDIT.md), ours slide under it and jam. So an edge this close to
/// another fixed surface is sunk into it.
fn seat_edges(model: &mut Model) {
    const GAP: f32 = 0.05;
    const SUNK: f32 = 0.03;
    let fixed: Vec<_> = model
        .all_bodies()
        .into_iter()
        .filter(|body| !body.disabled && body.mass <= 0. && body.proxy.is_empty())
        .filter_map(|body| {
            let object = model.object(&body.name)?;
            let points = object.vertices.iter();
            let points: Vec<_> = points
                .map(|&v| body.transform.transform_point3(v))
                .collect();
            let faces = object.faces.iter();
            let faces = faces.map(|f| f.vertices.map(|i| i as u32)).collect();
            let surface = Collider::trimesh(points.clone(), faces).ok()?;
            Some((body.name.clone(), body.transform.inverse(), points, surface))
        })
        .collect();
    for (name, local, points, _) in &fixed {
        for (index, &point) in points.iter().enumerate() {
            let gap = fixed
                .iter()
                .filter(|(other, ..)| other != name)
                .filter_map(|(.., surface)| {
                    surface.cast_ray(Vec3::ZERO, Quat::IDENTITY, point, Vec3::NEG_Y, GAP, false)
                })
                .min_by(f32::total_cmp)
                .filter(|gap| *gap > 0.01);
            let Some(gap) = gap else {
                continue;
            };
            // The top of a plate or a kerb has the rest of it below.
            let stands = points
                .iter()
                .any(|p| p.y < point.y - 0.001 && p.xz().distance(point.xz()) < 0.01);
            if !stands && let Some(object) = model.objects.iter_mut().find(|o| &o.name == name) {
                object.vertices[index] = local.transform_point3(point - Vec3::Y * (gap + SUNK));
            }
        }
    }
}
fn display_names(raw: &Model, body: &Body) -> BTreeSet<String> {
    let mut names = BTreeSet::from([body.name.clone()]);
    if body.use_display_proxy && !body.display_proxy.is_empty() {
        names.insert(body.display_proxy.clone());
    }
    loop {
        let before = names.len();
        for o in &raw.objects {
            if o.parent.as_ref().is_some_and(|p| names.contains(p)) {
                names.insert(o.name.clone());
            }
        }
        if before == names.len() {
            break;
        }
    }
    names
}
/// Whether every vertex lies behind every face, to 1% of the object's size.
fn convex(object: &arena_core::Object) -> bool {
    let vertices = &object.vertices;
    let size = vertices.iter().map(|v| v.length()).fold(0., f32::max);
    object.faces.iter().all(|face| {
        let [a, b, c] = face.vertices.map(|i| vertices[i]);
        let outward = (b - a).cross(c - a).normalize_or_zero();
        vertices.iter().all(|v| (v - a).dot(outward) < 0.01 * size)
    })
}
fn collision_object<'a>(model: &'a Model, body: &Body) -> Option<&'a arena_core::Object> {
    (!body.proxy.is_empty())
        .then(|| model.object(&body.proxy))
        .flatten()
        .or_else(|| model.object(&body.name))
}

/// One continuous floor must extend past the entire footprint. A point inside
/// plus no floor boundary in the rectangle rules out holes as well as ledges.
fn floor_covers(floor: &arena_core::Object, pose: Mat4, min: Vec3, max: Vec3) -> bool {
    let points: Vec<_> = floor
        .vertices
        .iter()
        .map(|&p| pose.transform_point3(p))
        .collect();
    let center = (min.xz() + max.xz()) * 0.5;
    let mut inside = false;
    let mut edges = BTreeSet::new();
    for face in &floor.faces {
        let [a, b, c] = face.vertices;
        let [p, q, r] = face.vertices.map(|i| points[i]);
        if p.y != min.y || q.y != min.y || r.y != min.y {
            continue;
        }
        // Arena shells can face inwards or outwards. Wind every floor triangle alike.
        let area = (q.xz() - p.xz()).perp_dot(r.xz() - p.xz());
        if area == 0. {
            continue;
        }
        let sides = if area > 0. {
            [(a, b), (b, c), (c, a)]
        } else {
            [(b, a), (c, b), (a, c)]
        };
        inside |= sides.iter().all(|&(i, j)| {
            let from = points[i].xz();
            (points[j].xz() - from).perp_dot(center - from) >= 0.
        });
        edges.extend(sides);
    }
    inside
        && edges.iter().all(|&(i, j)| {
            let a = points[i].xz();
            let b = points[j].xz();
            edges.contains(&(j, i))
                || a.max(b).cmplt(min.xz()).any()
                || a.min(b).cmpgt(max.xz()).any()
        })
}

/// The bottom of a closed ramp can give the rim a nearly horizontal contact
/// normal. Only omit that bottom when a separate fixed floor seals it.
fn remove_supported_base(
    model: &Model,
    body: &Body,
    object: &arena_core::Object,
    faces: &mut Vec<[u32; 3]>,
) {
    if body.mass != 0. {
        return;
    }
    let points: Vec<_> = object
        .vertices
        .iter()
        .map(|&p| body.transform.transform_point3(p))
        .collect();
    let Some((min, max)) = aabb(points.iter().copied()) else {
        return;
    };
    if min.y == max.y {
        return;
    }
    let bottom = |face: &[u32; 3]| face.iter().all(|&i| points[i as usize].y == min.y);
    // Keep real steps and overhangs. On a closed ramp only the base faces
    // down, every other triangle faces up and every edge has a neighbour.
    let mut edges = BTreeSet::new();
    for face in faces.iter() {
        let [a, b, c] = face.map(|i| points[i as usize]);
        let y = (b - a).cross(c - a).y;
        if y == 0. || (y < 0.) != bottom(face) {
            return;
        }
        let [i, j, k] = *face;
        edges.extend([(i, j), (j, k), (k, i)]);
    }
    if !edges.iter().all(|&(i, j)| edges.contains(&(j, i))) {
        return;
    }
    if model.all_bodies().into_iter().any(|other| {
        other.mass == 0.
            && !other.disabled
            && other.name != body.name
            && collision_object(model, other)
                .is_some_and(|floor| floor_covers(floor, other.transform, min, max))
    }) {
        faces.retain(|face| !bottom(face));
    }
}
fn shape(model: &Model, body: &Body, standing: &[Vec3]) -> Result<Option<Collider>, String> {
    if body.disabled {
        return Ok(None);
    }
    let Some(object) = collision_object(model, body).filter(|o| !o.faces.is_empty()) else {
        return Ok(None);
    };
    // Proxies are reusable local geometry, e.g. both saws/teeth share one authored mesh.
    // A mesh collider is hollow: a robot caught inside a hammer is ejected instead of pushed.
    if body.mass > 0.
        && convex(object)
        && let Some(solid) = Collider::convex_hull(&object.vertices)
    {
        return Ok(Some(solid));
    }
    let mut faces: Vec<_> = object
        .faces
        .iter()
        .map(|f| f.vertices.map(|i| i as u32))
        .collect();
    remove_supported_base(model, body, object, &mut faces);
    arena_runtime::physics::scenery(
        &object.vertices,
        &faces,
        &Transform::from_matrix(body.transform),
        standing,
    )
    .map(Some)
    .map_err(|e| format!("{}: {e}", body.name))
}
/// Native start points lie on the floor; rays towards it begin here.
const ABOVE_START: Vec3 = Vec3::new(0., 0.1, 0.);
/// A robot on this start point: upright, and facing where the arena file says. On ClawTop that is
/// over the edge.
fn standing_start(point: Mat4) -> Transform {
    let facing = point.transform_vector3(Vec3::NEG_Z).with_y(0.);
    Transform::from_translation(point.w_axis.truncate()).looking_to(facing, Vec3::Y)
}
fn takes_shadows(object: &arena_core::Object, receivers: &[[Vec3; 3]]) -> bool {
    const GAP: f32 = 0.25;
    let plane = |[a, b, c]: [Vec3; 3]| (b - a).cross(c - a).normalize_or_zero();
    let bounds = |triangle: [Vec3; 3]| aabb(triangle.into_iter()).unwrap();
    let points: Vec<_> = object.positions().collect();
    object.faces.iter().any(|face| {
        let face = face.vertices.map(|i| points[i]);
        let (min, max) = bounds(face);
        receivers.iter().any(|&receiver| {
            let normal = plane(receiver);
            let (low, high) = bounds(receiver);
            plane(face).dot(normal).abs() > 0.95
                && (face[0] - receiver[0]).dot(normal).abs() < GAP
                && (min - GAP).cmple(high).all()
                && (low - GAP).cmple(max).all()
        })
    })
}
fn spawn_scenery(
    commands: &mut Commands,
    model: &render::PreparedModel,
    name: &str,
    parent: Entity,
    receivers: &[bool],
) {
    let (root, parts) = model.spawn_tracked(commands, name, Transform::default(), ARENA_LAYER);
    commands.entity(root).insert(ChildOf(parent));
    for (object, part) in parts {
        if !receivers[object] {
            commands.entity(part).insert(NotShadowReceiver);
        }
    }
}
fn surface_height(shapes: &[(Transform, Collider)], start: Vec3) -> Result<f32, String> {
    let origin = start + ABOVE_START;
    shapes
        .iter()
        .filter_map(|(t, c)| c.cast_ray(t.translation, t.rotation, origin, Vec3::NEG_Y, 50., false))
        .map(|d| origin.y - d)
        .max_by(f32::total_cmp)
        .ok_or_else(|| format!("No native collision surface under start {start:?}"))
}
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn(
    commands: &mut Commands,
    context: Entity,
    hazards: bool,
    descriptor: &Arena,
    catalog: &Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<Loaded, String> {
    let root = commands
        .spawn((
            Name::new(format!("Arena / {}", descriptor.name)),
            Transform::default(),
            Visibility::default(),
        ))
        .id();
    let result = spawn_inner(
        commands, context, root, hazards, descriptor, catalog, meshes, materials, images,
    );
    if result.is_err() {
        commands.entity(root).despawn();
    }
    result
}
#[allow(clippy::too_many_arguments)]
fn spawn_inner(
    commands: &mut Commands,
    context: Entity,
    root: Entity,
    enabled: bool,
    descriptor: &Arena,
    catalog: &Catalog,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> Result<Loaded, String> {
    let path = catalog
        .index
        .get(&ra2_formats::components::normalize(&descriptor.model))
        .ok_or_else(|| format!("Missing {}", descriptor.model))?;
    let imported = ra2_formats::ModelImporters::with_ra2()
        .decode(&std::fs::read(path).map_err(|e| e.to_string())?)?;
    let dashpots = ra2_formats::scene::angular_dashpots(&imported.report)?;
    let raw = &imported.model;
    let mut model = ra2_formats::scene::display_groups(raw)?;
    let mut display = model.clone();
    seat_edges(&mut model);
    let source = FileTextures::new(path.parent().unwrap());
    let mut cache = TextureCache::default();
    let all = model.all_bodies();
    let movable = all
        .iter()
        .filter(|b| b.mass > 0.)
        .map(|b| b.name.clone())
        .collect::<BTreeSet<_>>();
    let jointed = model
        .joints
        .iter()
        .flat_map(|j| &j.bodies)
        .chain(descriptor.sliders.iter().map(|s| &s.child))
        .filter(|name| movable.contains(*name))
        .collect::<BTreeSet<_>>();
    let moving_names = all
        .iter()
        .filter(|b| b.mass > 0.)
        .flat_map(|b| display_names(raw, b))
        .collect::<BTreeSet<_>>();
    display.objects.retain(|o| !moving_names.contains(&o.name));
    let lamps: Vec<_> = ra2_formats::scene::omni_lights(&imported.report)?
        .iter()
        .map(|l| Lamp::new(l.position, l.color.into(), l.intensity, l.end))
        .collect();
    let settings = RenderSettings {
        glass: Glass::Arena(match descriptor.key.as_str() {
            "box" => &[
                ("glassgrid_darker.tga", Pane::Inside),
                ("glassgrid_outside.tga", Pane::Outside),
            ],
            "bridge" => &[("bridge_glass.tga", Pane::Single)],
            _ => &[],
        }),
        ..RenderSettings::arena()
    };
    let fixed = RenderSettings {
        lamps: lamps.clone(),
        ..settings.clone()
    };
    // For the robots and the arena's moving parts.
    commands.spawn((
        Lamps(lamps),
        RenderLayers::from_layers(&[LAYER, ARENA_LAYER]),
        ChildOf(root),
    ));
    if let Some(point) = descriptor.shadows.source {
        commands.spawn((robot_shadow(point, LAYER), ChildOf(root)));
    }
    let receivers = |model: &Model, body: Option<&str>| -> Vec<bool> {
        model
            .objects
            .iter()
            .map(|o| {
                descriptor.shadows.primitive.as_deref() == body
                    && takes_shadows(o, &descriptor.shadows.receivers)
            })
            .collect()
    };
    let visual = render::prepare_model(
        &display, &source, &fixed, &mut cache, meshes, materials, images,
    )?;
    spawn_scenery(
        commands,
        &visual,
        &descriptor.name,
        root,
        &receivers(&display, None),
    );
    let mut entities = BTreeMap::<String, Entity>::new();
    let mut bodies = BTreeMap::new();
    let mut collision_shapes = vec![];
    let mut state = State {
        routes: descriptor.routes[usize::from(enabled)].clone(),
        ..default()
    };
    // Visible trim can extend inside the coarse native physics shell. A private
    // ray-only BVH keeps the camera out of it without adding gameplay colliders.
    // It lets the camera look through fences, but not into a hollow two-sided wall.
    let mut vertices = vec![];
    let mut triangles = vec![];
    for object in display
        .objects
        .iter()
        .filter(|o| o.visible && !o.faces.is_empty())
    {
        let base = vertices.len() as u32;
        vertices.extend(object.positions());
        let material = &display.materials[&object.material];
        let mut walls = BTreeMap::new();
        for face in &object.faces {
            let material = material
                .submaterials
                .get(&face.material)
                .unwrap_or(material);
            if material.alpha >= 0.95
                && (material.opacity_texture.is_none()
                    || object.double_sided
                        && *walls
                            .entry(face.material)
                            .or_insert_with(|| cache.mostly_solid(&source, material, images)))
            {
                triangles.push(face.vertices.map(|v| base + v as u32));
            }
        }
    }
    if !triangles.is_empty() {
        state.camera_shell =
            Some(Collider::trimesh(vertices, triangles).map_err(|e| e.to_string())?);
    }
    let mut starts = raw
        .attachments
        .iter()
        .filter(|a| {
            a.properties
                .get("type")
                .is_some_and(|v| v.eq_ignore_ascii_case("startpoint"))
        })
        .collect::<Vec<_>>();
    starts.sort_by_key(|a| a.name.clone());
    let standing: Vec<_> = starts
        .iter()
        .map(|a| a.transform.w_axis.truncate() + ABOVE_START)
        .collect();
    let mut bounds = None;
    for body in &all {
        let shape = shape(&model, body, &standing)?;
        let pose = Transform::from_matrix(body.transform);
        if let Some(collider) = &shape {
            collision_shapes.push((pose, collider.clone()));
            if !body.disabled
                && body.mass <= 0.
                && state.bounds.is_none()
                && let Some(o) = model.object(&body.name)
            {
                // Prefer the arena's named collision shell, not a decorative mesh's extents.
                if o.vertices.len() > 4
                    && (body.name.to_lowercase().contains("collision") || body.name == "h_floor")
                {
                    state.bounds = aabb(o.positions());
                }
            }
        }
        if let Some(o) = model.object(&body.name) {
            if let Some((a, b)) = aabb(o.positions()) {
                bounds = Some(bounds.map_or((a, b), |(c, d): (Vec3, Vec3)| (a.min(c), b.max(d))));
            }
        }
        let mut entity = commands.spawn((
            Name::new(format!("Native arena body / {}", body.name)),
            ChildOf(root),
            pose,
            Velocity::zero(),
            ReadWorldMassProperties::default(),
            if body.mass > 0. && enabled {
                RigidBody::Dynamic
            } else {
                RigidBody::Fixed
            },
            Friction::coefficient(body.friction),
            Restitution::coefficient(body.restitution.min(0.3)),
            if jointed.contains(&body.name) {
                CollisionGroups::new(MECHANISM, Group::ALL)
            } else if body.mass > 0. {
                CollisionGroups::new(Group::GROUP_1, Group::ALL)
            } else {
                CollisionGroups::new(Group::GROUP_1, Group::ALL & !MECHANISM)
            },
            RapierContextEntityLink(context),
        ));
        if let Some(collider) = shape {
            entity.insert(collider);
        }
        if body.mass > 0. {
            let extent = model
                .object(&body.name)
                .and_then(|o| aabb(o.vertices.iter().copied()))
                .map_or(Vec3::ONE, |(a, b)| b - a)
                .max(Vec3::splat(0.05));
            let mass = body.mass.max(1.);
            let sq = extent * extent;
            entity.insert((
                ColliderMassProperties::MassProperties(MassProperties {
                    mass,
                    principal_inertia: Vec3::new(sq.y + sq.z, sq.x + sq.z, sq.x + sq.y) * mass
                        / 12.,
                    ..default()
                }),
                ExternalImpulse::default(),
                Ccd::enabled(),
            ));
            if descriptor.key == "parkinglot" && body.name.starts_with("cinderblock") {
                entity.insert(RigidBody::Fixed);
                let number = body
                    .name
                    .trim_start_matches("cinderblock")
                    .parse::<usize>()
                    .map_err(|_| "Invalid native block number")?;
                state.debris.push((entity.id(), usize::from(number >= 15)));
            }
        }
        let id = entity.id();
        if !body.disabled
            && let Some(object) = collision_object(&model, body)
        {
            state.ai_obstacles.add_mesh(
                id,
                &object.vertices,
                object.faces.iter().map(|face| face.vertices),
            );
        }
        entities.insert(body.name.clone(), id);
        bodies.insert(body.name.clone(), *body);
        if body.mass > 0. {
            let names = display_names(raw, body);
            let mut part = model.clone();
            part.objects.retain(|o| names.contains(&o.name));
            let shaded = receivers(&part, Some(&body.name));
            for o in &mut part.objects {
                o.transform = body.transform.inverse() * o.transform;
            }
            let display = render::prepare_model(
                &part, &source, &settings, &mut cache, meshes, materials, images,
            )?;
            spawn_scenery(commands, &display, &body.name, id, &shaded);
        }
    }
    state.bounds = state.bounds.or(bounds);
    let mut joints = BTreeMap::<String, Joint>::new();
    for spec in &model.joints {
        let [a, b] = &spec.bodies;
        // Arena limits and motors turn the opposite way to the importer's axis, which is
        // wound for robot parts.
        let (parent, child, axis) = if movable.contains(b) {
            (a, b, -spec.axis)
        } else if movable.contains(a) {
            (b, a, spec.axis)
        } else {
            continue;
        };
        let (Some(&p), Some(&c), Some(pb), Some(cb)) = (
            entities.get(parent),
            entities.get(child),
            bodies.get(parent),
            bodies.get(child),
        ) else {
            return Err(format!("Unresolved native joint {}", spec.name));
        };
        let basis = Quat::from_rotation_arc(Vec3::X, axis.normalize());
        let ball = matches!(spec.kind, JointKind::Ball | JointKind::Ragdoll { .. });
        let (limits, has_limits) = match spec.kind {
            JointKind::Hinge {
                limited, limits, ..
            } => (limits, limited),
            _ => ([-std::f32::consts::PI, std::f32::consts::PI], false),
        };
        let mut joint = GenericJointBuilder::new(if ball {
            JointAxesMask::LOCKED_SPHERICAL_AXES
        } else {
            JointAxesMask::LOCKED_REVOLUTE_AXES
        })
        .local_anchor1(pb.transform.inverse().transform_point3(spec.pivot))
        .local_anchor2(cb.transform.inverse().transform_point3(spec.pivot))
        .local_basis1(Quat::from_mat4(&pb.transform).inverse() * basis)
        .local_basis2(Quat::from_mat4(&cb.transform).inverse() * basis)
        .contacts_enabled(false)
        .build();
        if has_limits {
            joint.set_limits(
                JointAxis::AngX,
                [limits[0].min(limits[1]), limits[0].max(limits[1])],
            );
        }
        if !ball {
            // Native hazards start locked; keep their authored pose through the countdown.
            joint.set_motor_position(JointAxis::AngX, 0., 400., 80.);
            joint.set_motor_max_force(JointAxis::AngX, 20000.);
            if !enabled {
                joint.set_limits(JointAxis::AngX, [0., 0.]);
            }
        }
        commands.entity(c).insert(ImpulseJoint::new(p, joint));
        joints.insert(
            spec.name.clone(),
            Joint {
                entity: c,
                linear: false,
                axis,
                limits,
                force_scale: HINGE_FORCE,
            },
        );
    }
    for spec in &descriptor.sliders {
        let (Some(&parent), Some(&child), Some(pb), Some(cb)) = (
            entities.get(&spec.parent),
            entities.get(&spec.child),
            bodies.get(&spec.parent),
            bodies.get(&spec.child),
        ) else {
            return Err(format!("Missing native slider bodies {}", spec.name));
        };
        let axis = spec.axis;
        let basis = Quat::from_rotation_arc(Vec3::X, axis);
        let mut joint = GenericJointBuilder::new(JointAxesMask::LOCKED_PRISMATIC_AXES)
            .local_anchor1(
                pb.transform
                    .inverse()
                    .transform_point3(cb.transform.w_axis.truncate()),
            )
            .local_anchor2(Vec3::ZERO)
            .local_basis1(Quat::from_mat4(&pb.transform).inverse() * basis)
            .local_basis2(Quat::from_mat4(&cb.transform).inverse() * basis)
            .contacts_enabled(false)
            .limits(
                JointAxis::LinX,
                [
                    spec.limits[0].min(spec.limits[1]),
                    spec.limits[0].max(spec.limits[1]),
                ],
            )
            .build();
        if !enabled {
            joint.set_limits(JointAxis::LinX, [0., 0.]);
        }
        commands
            .entity(child)
            .insert(ImpulseJoint::new(parent, joint));
        joints.insert(
            spec.name.clone(),
            Joint {
                entity: child,
                linear: true,
                axis,
                limits: spec.limits,
                force_scale: 1.,
            },
        );
    }
    if enabled {
        for spring in dashpots {
            if let Some(&entity) = entities.get(&spring.bodies[1])
                && let Some(body) = bodies.get(&spring.bodies[1])
            {
                state.springs.push(Spring {
                    entity,
                    rest: Quat::from_mat4(&body.transform),
                    strength: spring.strength,
                    damping: spring.damping,
                    mass: body.mass,
                });
            }
        }
    }
    if let Some(name) = &descriptor.king_zone {
        state.king = Some(Zone::from_object(&model, name)?);
    }
    if starts.len() < 4 {
        return Err(format!(
            "{} has fewer than four native startpoints",
            descriptor.name
        ));
    }
    let starts = starts
        .iter()
        .take(4)
        .map(|a| {
            let mut start = standing_start(a.transform);
            start.translation.y = surface_height(&collision_shapes, start.translation)?;
            Ok(start)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let ground = starts
        .iter()
        .map(|s| s.translation.y)
        .fold(f32::INFINITY, f32::min);
    state.ringout_y = descriptor.ringout_y.unwrap_or(ground - 6.);
    let mut traps = vec![];
    if enabled {
        for (index, hazard) in descriptor.hazards.iter().enumerate() {
            let linked = hazard
                .joints
                .iter()
                .map(|n| {
                    joints
                        .get(n)
                        .cloned()
                        .ok_or_else(|| format!("Unknown arena joint {n}"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let zones = hazard
                .zones
                .iter()
                .map(|n| Zone::from_object(&model, n))
                .collect::<Result<Vec<_>, _>>()?;
            let buttons = hazard
                .buttons
                .iter()
                .map(|n| Zone::from_object(&model, n))
                .collect::<Result<Vec<_>, _>>()?;
            let position = linked
                .first()
                .and_then(|j| {
                    all.iter()
                        .find(|b| entities.get(&b.name) == Some(&j.entity))
                })
                .map_or(hazard.location, |b| b.transform.w_axis.truncate());
            let sound = linked
                .first()
                .and_then(|j| entities.iter().find(|(_, e)| **e == j.entity))
                .and_then(|(n, _)| descriptor.sounds.get(n))
                .cloned()
                .unwrap_or_else(|| {
                    match hazard.kind {
                        HazardKind::Saw => "Sounds/sawblade_hits_loop.wav",
                        HazardKind::Spikes => "Sounds/hzd_spike_hit.wav",
                        HazardKind::Hammer | HazardKind::HellRaiser => "Sounds/hzd_hammer_thud.wav",
                        HazardKind::Smasher => "Sounds/hzd_comp_hit.wav",
                        _ => "Sounds/steel_collision2.wav",
                    }
                    .into()
                });
            let mut trap = Trap::new(
                hazard.clone(),
                linked,
                zones,
                buttons,
                position,
                sound,
                index,
            );
            if matches!(hazard.kind, HazardKind::Flame | HazardKind::Electricity) {
                super::hazards::effects(
                    commands, root, &mut trap, catalog, meshes, materials, images,
                )?;
            }
            traps.push(trap);
        }
    }
    info!(
        "Arena {}: {} bodies, {} native joints, {} hazards, four startpoints",
        descriptor.name,
        all.len(),
        joints.len(),
        traps.len()
    );
    Ok(Loaded {
        entities: vec![root],
        traps,
        starts,
        state,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use arena_runtime::baked_light::RobotShadow;
    use bevy::{ecs::system::RunSystemOnce, time::TimeUpdateStrategy};

    fn add_mesh(model: &mut Model, name: &str, points: &[[f32; 3]], faces: &[[usize; 3]]) {
        model.objects.push(arena_core::Object {
            name: name.into(),
            visible: false,
            double_sided: false,
            parent: None,
            transform: Mat4::IDENTITY,
            vertices: points.iter().map(|&p| p.into()).collect(),
            faces: faces
                .iter()
                .map(|&vertices| arena_core::Face {
                    vertices,
                    material: 0,
                    uv: Default::default(),
                    normals: Default::default(),
                })
                .collect(),
            material: 0,
            uv_channels: Default::default(),
            colors: None,
        });
        model.bodies.push(Body {
            name: name.into(),
            transform: Mat4::IDENTITY,
            mass: 0.,
            geometry: arena_core::CollisionGeometry::TriangleMesh,
            proxy: String::new(),
            display_proxy: String::new(),
            use_display_proxy: false,
            disabled: false,
            initially_sleeping: false,
            friction: 1.,
            restitution: 0.,
            children: vec![],
        });
    }

    fn add_hill(model: &mut Model) {
        let hill = [
            [-1., 0., -1.],
            [1., 0., -1.],
            [1., 0., 1.],
            [-1., 0., 1.],
            [0., 0.2, 0.],
        ];
        add_mesh(
            model,
            "proxy",
            &hill,
            &[
                [0, 1, 2],
                [0, 2, 3],
                [1, 0, 4],
                [2, 1, 4],
                [3, 2, 4],
                [0, 3, 4],
            ],
        );
        model.bodies[1].name = "hill".into();
        model.bodies[1].proxy = "proxy".into();
    }

    fn hill_shape(model: &Model) -> Collider {
        shape(model, &model.bodies[1], &[]).unwrap().unwrap()
    }

    #[test]
    fn a_static_ramp_loses_only_its_fully_supported_underside() {
        let mut model = Model::default();
        let ground = [[-3., 0., -3.], [3., 0., -3.], [3., 0., 3.], [-3., 0., 3.]];
        add_mesh(&mut model, "ground", &ground, &[[0, 1, 2], [0, 2, 3]]);
        add_hill(&mut model);
        let triangles = |m: &Model| hill_shape(m).raw.as_trimesh().unwrap().num_triangles();
        assert_eq!(triangles(&model), 4);
        let collider = hill_shape(&model);
        let mesh = collider.raw.as_trimesh().unwrap();
        for i in 0..4 {
            let normals = mesh.triangle_normal_constraints(i).unwrap();
            assert!(normals.edges.iter().all(|n| n.y > 0.9));
        }
        model.bodies[1].mass = 1.;
        assert!(hill_shape(&model).raw.as_convex_polyhedron().is_some());
        model.bodies[1].mass = 0.;
        model.bodies[0].disabled = true;
        assert_eq!(triangles(&model), 6);
        model.bodies[0].disabled = false;
        model.bodies[0].mass = 1.;
        assert_eq!(triangles(&model), 6);
        model.bodies[0].mass = 0.;
        model.bodies[1].transform = Mat4::from_translation(Vec3::new(0., 0.001, 0.));
        assert_eq!(triangles(&model), 6);
        model.bodies[1].transform = Mat4::from_translation(Vec3::new(2.5, 0., 0.));
        assert_eq!(triangles(&model), 6);
        model.bodies[0].transform = model.bodies[1].transform;
        assert_eq!(triangles(&model), 4);
    }

    #[test]
    fn support_at_the_center_and_all_four_corners_still_leaves_a_hole() {
        let mut model = Model::default();
        let mut points = vec![];
        for z in [-2., 0.25, 0.5, 2.] {
            for x in [-2., 0.25, 0.5, 2.] {
                points.push([x, 0., z]);
            }
        }
        let mut faces = vec![];
        for i in [0, 1, 2, 4, 5, 6, 8, 9, 10] {
            if i != 5 {
                faces.extend([[i, i + 1, i + 5], [i, i + 5, i + 4]]);
            }
        }
        add_mesh(&mut model, "ground", &points, &faces);
        add_hill(&mut model);
        assert_eq!(
            hill_shape(&model).raw.as_trimesh().unwrap().num_triangles(),
            6
        );
    }

    #[test]
    fn a_zone_reaches_as_far_as_a_robot_counts_as_in_it() {
        let mut model = Model::default();
        model.objects.push(arena_core::Object {
            name: "hill".into(),
            visible: false,
            double_sided: false,
            parent: None,
            transform: Mat4::from_translation(Vec3::new(3., 1., 0.)),
            vertices: vec![Vec3::new(-2., 0., -1.), Vec3::new(2., 1., 1.), Vec3::X],
            faces: vec![],
            material: 0,
            uv_channels: Default::default(),
            colors: None,
        });
        let zone = Zone::from_object(&model, "hill").unwrap();
        let (min, max) = zone.reach();
        assert!(min.x < zone.min.x && max.z > zone.max.z);
        let inside = Vec3::splat(0.001);
        assert!(zone.contains(min + inside) && zone.contains(max - inside));
        assert!(!zone.contains(min - inside) && !zone.contains(max + inside));
    }
    #[test]
    fn an_edge_that_hovers_over_the_floor_is_sunk_and_a_plate_is_not() {
        let mut model = Model::default();
        let floor = [[-9., 0., -9.], [9., 0., -9.], [0., 0., 9.]];
        add_mesh(&mut model, "floor", &floor, &[[0, 1, 2]]);
        let ramp = [[0., 0.027, 0.], [0., 0.027, 1.], [-2., 0.5, 0.]];
        add_mesh(&mut model, "ramp", &ramp, &[[0, 1, 2]]);
        let plate = [[2., 0., 0.], [2., 0.04, 0.], [2., 0.04, 1.], [2., 0., 1.]];
        add_mesh(&mut model, "plate", &plate, &[[0, 1, 2], [0, 2, 3]]);
        let before = model.clone();
        seat_edges(&mut model);
        let heights = |model: &Model, name: &str| -> Vec<f32> {
            model
                .object(name)
                .unwrap()
                .vertices
                .iter()
                .map(|v| v.y)
                .collect()
        };
        let ramp = heights(&model, "ramp");
        assert!((ramp[0] + 0.03).abs() < 1e-4 && (ramp[1] + 0.03).abs() < 1e-4);
        assert_eq!(ramp[2], 0.5);
        for name in ["floor", "plate"] {
            assert_eq!(heights(&model, name), heights(&before, name));
        }
    }

    /// Run with:
    /// RA2_GAME_DIR='/path/to/Robot Arena 2' cargo test --lib \
    ///   native_ai_obstacle_geometry -- --ignored --nocapture
    #[test]
    #[ignore = "requires original arena assets in RA2_GAME_DIR"]
    fn native_ai_obstacle_geometry() {
        use std::time::Instant;

        let root = crate::test_assets::game_dir();
        let arenas = crate::content::arenas::load(&root)
            .unwrap_or_else(|e| panic!("Cannot load {}: {e}; set RA2_GAME_DIR", root.display()));
        let mut files = vec![];
        crate::content::scan(&root.join("Arenas"), &mut files).unwrap();
        let index = files
            .into_iter()
            .map(|p| {
                (
                    ra2_formats::components::normalize(
                        &p.strip_prefix(&root).unwrap().to_string_lossy(),
                    ),
                    p,
                )
            })
            .collect::<BTreeMap<_, _>>();

        for key in ["compressor", "bridge"] {
            let descriptor = arenas
                .iter()
                .find(|a| a.key == key)
                .unwrap_or_else(|| panic!("missing arena {key}"));
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, TransformPlugin))
                .init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<StandardMaterial>>()
                .init_resource::<Assets<Image>>()
                .insert_resource(Catalog {
                    root: root.clone(),
                    index: index.clone(),
                    ..default()
                });
            let context = app.world_mut().spawn_empty().id();
            let arena = descriptor.clone();
            let loaded = app
                .world_mut()
                .run_system_once(
                    move |mut commands: Commands,
                          catalog: Res<Catalog>,
                          mut meshes: ResMut<Assets<Mesh>>,
                          mut materials: ResMut<Assets<StandardMaterial>>,
                          mut images: ResMut<Assets<Image>>| {
                        spawn(
                            &mut commands,
                            context,
                            true,
                            &arena,
                            &catalog,
                            &mut meshes,
                            &mut materials,
                            &mut images,
                        )
                    },
                )
                .unwrap()
                .unwrap_or_else(|e| panic!("{key}: {e}"));
            let (min, max) = loaded.state.bounds.expect("arena bounds");
            let centre = (min + max) * 0.5;
            let floor = loaded.starts[0].translation.y;
            let range = (max - min).length();
            let now = Instant::now();
            let obstacles = loaded.state.ai_obstacles.nearby(
                Vec3::new(centre.x, floor, centre.z),
                1.0,
                range,
                |entity| app.world().get::<Transform>(entity).copied(),
            );
            let scan_time = now.elapsed();
            // Known interior collision surfaces in the original GMFs, not the
            // surrounding shell: the bridge rail and compressor's inner wall.
            let probe = if key == "bridge" {
                Vec2::new(2.5, -2.471927)
            } else {
                Vec2::new(13.802465, 5.0)
            };
            let wall = obstacles
                .iter()
                .find(|r| {
                    let min = Vec2::from_array(r.min) - Vec2::splat(0.01);
                    let max = Vec2::from_array(r.max) + Vec2::splat(0.01);
                    probe.cmpge(min).all() && probe.cmple(max).all()
                })
                .unwrap_or_else(|| panic!("{key}: missing interior wall at {probe:?}"));
            println!(
                "{key}: floor={floor:.2}, obstacles={}, scan={scan_time:?}, interior={wall:?}",
                obstacles.len()
            );
        }
    }
    /// One jointed hazard part, followed to the far end of its movement.
    struct Stroke {
        kind: Kind,
        zone: Option<(Vec3, Vec3)>,
        rest: Transform,
        joint: Joint,
        travel: f32,
        /// World bounds at the far end.
        end: (Vec3, Vec3),
    }
    impl Stroke {
        fn follow(&mut self, world: &World) {
            let pose = world.get::<Transform>(self.joint.entity).unwrap();
            let travel = if self.joint.linear {
                pose.translation.distance(self.rest.translation)
            } else {
                pose.rotation.angle_between(self.rest.rotation)
            };
            if travel > self.travel {
                let pose =
                    bevy_rapier3d::rapier::math::Pose::from_parts(pose.translation, pose.rotation);
                let collider = world.get::<Collider>(self.joint.entity).unwrap();
                let bounds = collider.raw.compute_aabb(&pose);
                self.travel = travel;
                self.end = (
                    Vec3::new(bounds.mins.x, bounds.mins.y, bounds.mins.z),
                    Vec3::new(bounds.maxs.x, bounds.maxs.y, bounds.maxs.z),
                );
            }
        }
        /// What stops this part from working as a hazard.
        fn fault(&self, reach: f32) -> Option<String> {
            if self.travel < reach * 0.95 {
                return Some(format!("moved {:.2} of {reach:.2}", self.travel));
            }
            // A trap door stays above its zone. The blocks it drops are checked instead.
            let (min, max) = self.zone.filter(|_| self.kind != Kind::TrapDoor)?;
            let (low, high) = self.end;
            (low.cmpgt(max).any() || high.cmplt(min).any())
                .then(|| format!("ended at {low:.2}..{high:.2}, off its zone {min:.2}..{max:.2}"))
        }
    }
    /// What a hazard did to a robot that stood still on its zone through two strikes.
    struct Struck {
        peak: f32,
        damage: f32,
        speed: f32,
        rise: f32,
    }
    fn strike(bot: &str, key: &str, trap: usize) -> Struck {
        use crate::garage::{Garage, tests::native_garage};
        let descriptor = crate::content::arenas::load(&crate::test_assets::game_dir())
            .unwrap()
            .into_iter()
            .find(|a| a.key == key)
            .unwrap();
        let (mut app, _) = native_garage(bot);
        for _ in 0..240 {
            app.update();
        }
        let context = app.world().resource::<Garage>().context;
        let garage = app
            .world_mut()
            .query::<(Entity, &Name)>()
            .iter(app.world())
            .filter(|(_, name)| name.as_str() == "Garage walls and floor")
            .map(|(e, _)| e)
            .collect::<Vec<_>>();
        for e in garage {
            app.world_mut().entity_mut(e).remove::<Collider>();
        }
        let loaded = app
            .world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      catalog: Res<Catalog>,
                      mut meshes: ResMut<Assets<Mesh>>,
                      mut materials: ResMut<Assets<StandardMaterial>>,
                      mut images: ResMut<Assets<Image>>| {
                    spawn(
                        &mut commands,
                        context,
                        true,
                        &descriptor,
                        &catalog,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                    )
                },
            )
            .unwrap()
            .unwrap();
        let mut robot = std::mem::replace(
            &mut app.world_mut().resource_mut::<Garage>().instance,
            RobotInstance::new(0, context, default()),
        );
        robot.id = 1;
        robot.running = true;
        let zone = &loaded.traps[trap].zones[0];
        let middle = (zone.min + zone.max) * 0.5;
        // Drop the whole robot from just above the zone's plate.
        let bodies = robot.bodies.clone();
        let root = app.world().get::<Transform>(bodies[0]).unwrap().translation;
        let place = middle.with_y(zone.min.y + 0.5) - root;
        for &body in &bodies {
            let mut body = app.world_mut().entity_mut(body);
            body.get_mut::<Transform>().unwrap().translation += place;
            *body.get_mut::<Velocity>().unwrap() = Velocity::zero();
        }
        app.insert_resource(Session {
            context,
            robots: vec![robot],
            arena_state: loaded.state,
            hazards_runtime: loaded.traps,
            environment: loaded.entities,
            ..default()
        })
        .add_systems(
            FixedUpdate,
            super::super::hazards::tick.after(PhysicsSet::Writeback),
        );
        for _ in 0..120 {
            app.update();
        }
        let mut session = app.world_mut().resource_mut::<Session>();
        session.phase = Phase::Playing;
        session.robots[0].damage.strikes.clear();
        let damage = |app: &App| {
            let session = app.world().resource::<Session>();
            session.robots[0].damage.health.received
        };
        let height = |app: &App| {
            app.world()
                .get::<Transform>(bodies[0])
                .unwrap()
                .translation
                .y
        };
        let (unhurt, rest) = (damage(&app), height(&app));
        let mut struck = Struck {
            peak: 0.,
            damage: 0.,
            speed: 0.,
            rise: 0.,
        };
        for _ in 0..840 {
            app.update();
            let velocity = app.world().get::<Velocity>(bodies[0]).unwrap();
            struck.speed = struck.speed.max(velocity.linear.length());
            struck.rise = struck.rise.max(height(&app) - rest);
        }
        struck.damage = damage(&app) - unhurt;
        struck.peak = app.world().resource::<Session>().robots[0]
            .damage
            .strikes
            .iter()
            .map(|s| s.hp)
            .fold(0., f32::max);
        struck
    }
    #[test]
    #[ignore = "requires installed original game"]
    fn hinged_hazards_strike_a_robot_without_flinging_it_away() {
        let mut failures = vec![];
        for (key, traps) in [("octagon", 4..8), ("half", 2..3), ("compressor", 0..2)] {
            for trap in traps {
                for bot in ["AI/Team0/Bot0.bot", "AI/Team2/Bot2.bot"] {
                    let Struck {
                        peak,
                        damage,
                        speed,
                        rise,
                    } = strike(bot, key, trap);
                    let result = format!(
                        "{key} {trap} {bot}: peak {peak:.2} HP, lost {damage:.0} HP, {speed:.0} m/s, rose {rise:.1} m"
                    );
                    println!("{result}");
                    let tosses = key == "octagon" && trap < 6;
                    let expect_damage = !tosses || peak >= 10.;
                    if peak <= 0.
                        || (damage > 0.) != expect_damage
                        || speed > 40.
                        || tosses && !(0.5..5.).contains(&rise)
                    {
                        failures.push(result);
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
    #[test]
    fn shadows_fall_where_the_script_lets_them_and_not_outside() {
        let script = [[
            [-12.7, -2.11, -13.],
            [12.7, -2.11, -13.],
            [-12.7, -2.11, 12.4],
        ]];
        let script = script.map(|t| t.map(Vec3::from));
        let takes = |corners: [[f32; 3]; 3]| {
            let mut model = Model::default();
            add_mesh(&mut model, "mesh", &corners, &[[0, 1, 2]]);
            takes_shadows(&model.objects[0], &script)
        };
        assert!(
            takes([[-9., -2.29, 9.], [9., -2.29, 9.], [0., -2.29, -9.]]),
            "floor"
        );
        assert!(
            !takes([[-31., -4.3, 31.], [31., -4.3, 31.], [0., -4.3, -31.]]),
            "ground outside"
        );
        assert!(
            !takes([[13., -2.29, 9.], [17., -2.4, 9.], [13., -2.29, -9.]]),
            "ramp outside"
        );
        assert!(
            !takes([[0., -2.2, 0.], [1., -1.2, 0.], [0., -2.2, 1.]]),
            "steep"
        );
    }
    #[test]
    fn a_robot_starts_the_way_its_start_point_faces() {
        let outward = Vec3::new(1., 0., 1.).normalize();
        let point = Transform::from_xyz(2.4, 0.6, 2.4).looking_to(outward, Vec3::Y);
        let start = standing_start(point.to_matrix());
        assert_eq!(start.translation, point.translation);
        assert!(start.forward().abs_diff_eq(outward, 1e-5));
        let tilted = point.to_matrix() * Mat4::from_rotation_x(0.2);
        assert!(standing_start(tilted).up().abs_diff_eq(Vec3::Y, 1e-5));
    }

    /// Read from the original in a match, by `plus.getDirection` in the arena's `Tick`. Its z is
    /// minus ours.
    fn facing_in_the_original(arena: &str) -> Option<[[f32; 2]; 4]> {
        const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
        match arena {
            "clawtop" => Some([[-D, -D], [D, D], [-D, D], [D, -D]]),
            "compressor" => Some([[0., 1.], [0., -1.], [0., -1.], [0., 1.]]),
            "parkinglot" => Some([[D, -D], [-D, D], [D, D], [-D, -D]]),
            _ => None,
        }
    }

    /// Exercise native frames, proxies, hidden colliders, four starts and cleanup,
    /// including both the articulated and hazards-disabled variants, without a GPU.
    #[test]
    #[ignore = "requires installed original game"]
    fn all_native_arenas_support_four_robots_and_clean_up() {
        let root = crate::test_assets::game_dir();
        let arenas = crate::content::arenas::load(&root).unwrap();
        let mut files = vec![];
        crate::content::scan(&root.join("Arenas"), &mut files).unwrap();
        let index = files
            .into_iter()
            .map(|p| {
                (
                    ra2_formats::components::normalize(
                        &p.strip_prefix(&root).unwrap().to_string_lossy(),
                    ),
                    p,
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut failures = vec![];
        for descriptor in arenas {
            for enabled in [true, false] {
                let mut app = App::new();
                app.add_plugins((MinimalPlugins, TransformPlugin));
                app.insert_resource(Time::<Fixed>::from_seconds(crate::STEP))
                    .insert_resource(TimeUpdateStrategy::ManualDuration(
                        std::time::Duration::from_secs_f64(crate::STEP),
                    ))
                    .insert_resource(TimestepMode::Fixed {
                        dt: crate::STEP as f32,
                        substeps: 1,
                    })
                    .add_plugins(crate::gameplay::physics::plugin(FixedUpdate))
                    .init_resource::<Assets<Mesh>>()
                    .init_resource::<Assets<StandardMaterial>>()
                    .init_resource::<Assets<Image>>()
                    .insert_resource(Catalog {
                        root: root.clone(),
                        index: index.clone(),
                        ..default()
                    })
                    .init_resource::<Session>();
                let context = app
                    .world_mut()
                    .spawn((
                        arena_runtime::physics::simulation(),
                        RapierConfiguration::new(1.),
                    ))
                    .id();
                let arena = descriptor.clone();
                let loaded = app
                    .world_mut()
                    .run_system_once(
                        move |mut commands: Commands,
                              catalog: Res<Catalog>,
                              mut meshes: ResMut<Assets<Mesh>>,
                              mut materials: ResMut<Assets<StandardMaterial>>,
                              mut images: ResMut<Assets<Image>>| {
                            spawn(
                                &mut commands,
                                context,
                                enabled,
                                &arena,
                                &catalog,
                                &mut meshes,
                                &mut materials,
                                &mut images,
                            )
                        },
                    )
                    .unwrap()
                    .unwrap_or_else(|e| panic!("{} hazards={enabled}: {e}", descriptor.name));
                assert_eq!(loaded.starts.len(), 4);
                let world = app.world_mut();
                if descriptor.key == "king" {
                    let mut parts = world.query::<(
                        &Name,
                        &MeshMaterial3d<StandardMaterial>,
                        Option<&render::Lighting>,
                    )>();
                    let materials = world.resource::<Assets<StandardMaterial>>();
                    let mut cones = 0;
                    for (name, handle, lighting) in parts.iter(world) {
                        if name.starts_with("light cone") {
                            assert!(
                                matches!(lighting, Some(render::Lighting::Baked(_))),
                                "{name}"
                            );
                            let beam = materials.get(handle).unwrap();
                            assert_eq!(beam.alpha_mode, AlphaMode::Add, "{name}");
                            cones += 1;
                        }
                    }
                    assert_eq!(cones, 2);
                }
                let light = world
                    .query_filtered::<&Transform, With<RobotShadow>>()
                    .single(world)
                    .unwrap();
                assert_eq!(Some(light.translation), descriptor.shadows.source);
                if matches!(descriptor.key.as_str(), "box" | "flextop") {
                    let mut parts = world.query::<(&Name, Has<NotShadowReceiver>)>();
                    let clear: Vec<_> = parts
                        .iter(world)
                        .filter_map(|(name, clear)| {
                            let object = name.split(" / ").next()?;
                            ["floor", "outerfloor"]
                                .contains(&object)
                                .then_some((object, clear))
                        })
                        .collect();
                    assert!(clear.contains(&("floor", false)), "{clear:?}");
                    if descriptor.key == "box" {
                        assert!(clear.contains(&("outerfloor", true)), "{clear:?}");
                    }
                }
                if matches!(descriptor.key.as_str(), "box" | "bridge") {
                    let mut panes = world.query::<(
                        &Name,
                        &Mesh3d,
                        &MeshMaterial3d<StandardMaterial>,
                        Has<bevy::light::NotShadowCaster>,
                        Option<&render::Lighting>,
                    )>();
                    let mut count = 0;
                    for (name, mesh, handle, clear, lighting) in panes.iter(world) {
                        let material = world
                            .resource::<Assets<StandardMaterial>>()
                            .get(&handle.0)
                            .unwrap();
                        if !name.starts_with("glass") {
                            assert!(!clear, "{name}");
                            continue;
                        }
                        count += 1;
                        assert_eq!(material.alpha_mode, AlphaMode::Blend, "{name}");
                        assert!(clear, "{name} casts a solid shadow");
                        let map = lighting
                            .and_then(render::Lighting::baked)
                            .and_then(|light| light.light_map.as_ref());
                        if descriptor.key == "box" {
                            let mesh = world.resource::<Assets<Mesh>>().get(&mesh.0).unwrap();
                            assert!(map.is_some() && mesh.contains_attribute(Mesh::ATTRIBUTE_UV_1));
                            if name.starts_with("glass walls outside") {
                                assert!(material.depth_bias > 100., "front wall must cover sparks");
                            } else {
                                assert!(material.depth_bias < 0., "rear wall must draw first");
                            }
                        } else {
                            assert!(map.is_none());
                            assert_eq!(material.depth_bias, 0.);
                        }
                    }
                    assert_eq!(count, 2, "{} panes", descriptor.key);
                }
                if let Some(facing) = facing_in_the_original(&descriptor.key) {
                    for (start, facing) in loaded.starts.iter().zip(facing) {
                        assert!(
                            start.forward().xz().distance(facing.into()) < 0.01,
                            "{}: {:?}, not {facing:?}",
                            descriptor.name,
                            start.forward()
                        );
                    }
                }
                assert_eq!(
                    loaded.traps.len(),
                    if enabled { descriptor.hazards.len() } else { 0 }
                );
                assert_eq!(loaded.state.king.is_some(), descriptor.king_zone.is_some());
                let camera_stops_at = |target: Vec3| {
                    let origin = Vec3::Y * 4.;
                    let shell = loaded.state.camera_shell.as_ref().unwrap();
                    shell
                        .cast_ray(
                            Vec3::ZERO,
                            Quat::IDENTITY,
                            origin,
                            target - origin,
                            1.,
                            false,
                        )
                        .is_some()
                };
                match descriptor.key.as_str() {
                    "half" => assert!(camera_stops_at(Vec3::new(2., 9., 0.)), "gallery"),
                    "parkinglot" => assert!(!camera_stops_at(Vec3::new(11., 4., 0.)), "fence"),
                    _ => {}
                }
                let mut probes = vec![];
                for start in &loaded.starts {
                    assert!(start.translation.is_finite());
                    assert!(start.translation.y > loaded.state.ringout_y);
                    let p = start.translation + Vec3::Y * 0.22;
                    let e = app
                        .world_mut()
                        .spawn((
                            RigidBody::Dynamic,
                            Collider::ball(0.2),
                            Transform::from_translation(p),
                            Velocity::zero(),
                            RapierContextEntityLink(context),
                        ))
                        .id();
                    probes.push((e, start.translation.y));
                }
                {
                    let mut session = app.world_mut().resource_mut::<Session>();
                    session.context = context;
                    session.arena_state = loaded.state;
                    session.hazards_runtime = loaded.traps;
                    session.phase = Phase::Playing;
                }
                app.add_systems(
                    FixedUpdate,
                    super::super::hazards::tick.after(PhysicsSet::Writeback),
                );
                for _ in 0..100 {
                    app.update();
                }
                for (entity, floor) in &probes {
                    let p = app.world().get::<Transform>(*entity).unwrap().translation;
                    assert!(
                        p.is_finite() && (p.y - floor - 0.2).abs() < 0.1,
                        "{} hazards={enabled}: start floor={floor}, probe={p:?}",
                        descriptor.name
                    );
                }
                let mut actors = vec![];
                if enabled {
                    let zones = app
                        .world()
                        .resource::<Session>()
                        .hazards_runtime
                        .iter()
                        .filter_map(|t| t.zones.first())
                        .map(|z| (z.min + z.max) * 0.5)
                        .collect::<Vec<_>>();
                    for (i, position) in zones.into_iter().enumerate() {
                        let actor = app
                            .world_mut()
                            .spawn(Transform::from_translation(position))
                            .id();
                        actors.push(actor);
                        let mut robot = RobotInstance::new(i as u32 + 1, context, default());
                        robot.bodies.push(actor);
                        robot
                            .damage
                            .bodies
                            .push(crate::gameplay::damage::BodyParts {
                                solids: vec![crate::gameplay::damage::Solid {
                                    component: 0,
                                    tool: false,
                                    profile: default(),
                                    position: Vec3::ZERO,
                                    rotation: Quat::IDENTITY,
                                    collider: Collider::ball(0.2),
                                }],
                                ..default()
                            });
                        robot.running = true;
                        app.world_mut().resource_mut::<Session>().robots.push(robot);
                    }
                    let mut strokes = app
                        .world()
                        .resource::<Session>()
                        .hazards_runtime
                        .iter()
                        .flat_map(|t| {
                            t.joints.iter().map(|j| Stroke {
                                kind: t.kind,
                                zone: t.zones.first().map(|z| (z.min, z.max)),
                                rest: *app.world().get::<Transform>(j.entity).unwrap(),
                                joint: j.clone(),
                                travel: 0.,
                                end: default(),
                            })
                        })
                        .collect::<Vec<_>>();
                    for t in &mut app.world_mut().resource_mut::<Session>().hazards_runtime {
                        if t.kind == Kind::PitSlider {
                            t.clock = t.spec.delay;
                        }
                    }
                    // The start blocks take 19 s to slide out of the way.
                    let sliding = strokes.iter().any(|s| s.kind == Kind::PitSlider);
                    for step in 0..if sliding { 2400 } else { 480 } {
                        app.update();
                        for stroke in &mut strokes {
                            // Every other hazard strikes before it starts to retract.
                            if stroke.kind == Kind::PitSlider || step < 288 {
                                stroke.follow(app.world());
                            }
                        }
                    }
                    for stroke in &strokes {
                        let body = app.world().get::<Name>(stroke.joint.entity).unwrap();
                        let reach = match stroke.kind {
                            // Claws turn without a stop.
                            Kind::Rotator => std::f32::consts::PI,
                            // Known gap: the script's push lifts these only part of the way.
                            Kind::Spikes if descriptor.key == "hilltop" => 0.88,
                            _ => stroke.joint.limits[0]
                                .abs()
                                .max(stroke.joint.limits[1].abs()),
                        };
                        failures.extend(
                            stroke
                                .fault(reach)
                                .map(|fault| format!("{} {body}: {fault}", descriptor.name)),
                        );
                    }
                    let session = app.world().resource::<Session>();
                    for (i, t) in session.hazards_runtime.iter().enumerate() {
                        if matches!(t.kind, Kind::Flame | Kind::Electricity) {
                            assert!(t.clock > 0. && !t.fx.is_empty());
                        }
                        if t.kind == Kind::TrapDoor {
                            let landed = session.arena_state.debris.iter().any(|&(e, door)| {
                                let block = app.world().get::<Transform>(e).unwrap();
                                door == i && t.zones[0].contains(block.translation)
                            });
                            if !landed {
                                failures.push(format!(
                                    "{} door {i}: no block landed on its zone",
                                    descriptor.name
                                ));
                            }
                        }
                    }
                }
                for actor in actors {
                    app.world_mut().despawn(actor);
                }
                for entity in loaded.entities {
                    app.world_mut().despawn(entity);
                }
                for (entity, _) in probes {
                    app.world_mut().despawn(entity);
                }
                {
                    let mut s = app.world_mut().resource_mut::<Session>();
                    s.phase = Phase::Setup;
                    s.hazards_runtime.clear();
                    s.arena_state = default();
                }
                app.update();
                assert_eq!(
                    app.world_mut()
                        .query::<&Collider>()
                        .iter(app.world())
                        .count(),
                    0,
                    "{} collider leaked",
                    descriptor.name
                );
                println!(
                    "PASS: {} / hazards={enabled} / four supported starts and cleanup",
                    descriptor.name
                );
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
