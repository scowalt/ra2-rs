//! RA2 mounting conventions -> a neutral robot assembly. No graphics/physics API.
use arena_core::{robot::*, *};
use std::sync::Arc;

pub struct ResolvedComponent {
    pub key: String,
    pub model: Arc<Model>,
    pub hidden: bool,
}

/// The attachment point with this ID, or the model's first one if none has it, as in the
/// original (45e240).
pub fn attachment(model: &Model, id: u32) -> Option<&Attachment> {
    let has_id = |a: &&Attachment| a.properties.get("id").and_then(|v| v.parse().ok()) == Some(id);
    let points = &model.attachments;
    points.iter().find(has_id).or(points.first())
}

fn socket(model: &Model, id: u32) -> Result<&Attachment, String> {
    attachment(model, id).ok_or_else(|| format!("Missing attachment point {id}"))
}

fn supports_height(point: &Attachment) -> bool {
    point.properties.get("attach").is_some_and(|kinds| {
        kinds
            .split(',')
            .any(|kind| kind.trim().eq_ignore_ascii_case("Base_M"))
    })
}

const MAX_ROBOT_SPAN: f32 = 30.0;

/// Use drawn triangles only for oversized visible meshes. Valkiri's disc
/// has an unused vertex at 1.12e36 m.
pub fn component_bounds<'a>(
    objects: impl Iterator<Item = &'a Object>,
    transform: Mat4,
) -> Option<(Vec3, Vec3)> {
    let extend = |(lo, hi): (Vec3, Vec3), p: Vec3| {
        let p = transform.transform_point3(p);
        (lo.min(p), hi.max(p))
    };
    let empty = (Vec3::INFINITY, Vec3::NEG_INFINITY);
    objects
        .filter(|o| !o.vertices.is_empty())
        .map(|o| {
            let (lo, hi) = o.positions().fold(empty, extend);
            if !o.visible || o.faces.is_empty() || (hi - lo).max_element() <= MAX_ROBOT_SPAN {
                return (lo, hi);
            }
            o.faces
                .iter()
                .flat_map(|f| f.vertices)
                .map(|i| o.transform.transform_point3(o.vertices[i]))
                .fold(empty, extend)
        })
        .reduce(|(a, b), (lo, hi)| (a.min(lo), b.max(hi)))
}

pub fn assemble(
    robot: &RobotDefinition,
    models: &[ResolvedComponent],
) -> Result<RobotAssembly, String> {
    assemble_with_positions(robot, models, |_, position| position)
}

pub(crate) fn assemble_with_positions(
    robot: &RobotDefinition,
    models: &[ResolvedComponent],
    adjust: impl Fn(usize, Vec3) -> Vec3,
) -> Result<RobotAssembly, String> {
    if models.len() != robot.components.len() {
        return Err("Component/model count mismatch".into());
    }
    if models.len() > 4096 {
        return Err("Robot exceeds component limit".into());
    }
    fn solve(
        index: usize,
        robot: &RobotDefinition,
        models: &[ResolvedComponent],
        adjust: &impl Fn(usize, Vec3) -> Vec3,
        states: &mut [u8],
        transforms: &mut [Mat4],
        depth: usize,
    ) -> Result<Mat4, String> {
        if depth > 128 {
            return Err("Robot component hierarchy is too deep".into());
        }
        if states[index] == 2 {
            return Ok(transforms[index]);
        }
        if states[index] == 1 {
            return Err("Cyclic robot component hierarchy".into());
        }
        states[index] = 1;
        let c = &robot.components[index];
        let transform = if index == 0 {
            Mat4::IDENTITY
        } else {
            let parent = c
                .parent
                .ok_or_else(|| format!("Detached component {index}"))?;
            if parent >= models.len() {
                return Err("Parent outside component list".into());
            }
            let base = solve(parent, robot, models, adjust, states, transforms, depth + 1)?;
            let mut mount = c.mounting;
            let parent_mount = if parent == 0 {
                Mat4::IDENTITY
            } else {
                let point = socket(&models[parent].model, c.parent_mount)?;
                // Native 45e73e-45e7c2 adds height along the socket's local Z
                // (reflected to -Z), in robot space even if the parent is inverted.
                if mount.offset != 0.0 && supports_height(point) {
                    mount.position -= point.transform.z_axis.truncate() * mount.offset;
                }
                mount.offset = 0.0;
                point.transform * Mat4::from_rotation_x(std::f32::consts::PI)
            };
            mount.position = adjust(index, mount.position);
            let own = socket(&models[index].model, c.own_mount)?;
            mount.on_socket(base * parent_mount) * own.transform.inverse()
        };
        if !transform.is_finite() {
            return Err(format!("Invalid mounting transform for component {index}"));
        }
        states[index] = 2;
        transforms[index] = transform;
        Ok(transform)
    }
    let mut states = vec![0; models.len()];
    let mut transforms = vec![Mat4::IDENTITY; models.len()];
    let mut parts = vec![];
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut total = 0.0;
    for (i, model) in models.iter().enumerate() {
        let transform = solve(i, robot, models, &adjust, &mut states, &mut transforms, 0)
            .map_err(|e| format!("{} component {i}: {e}", robot.name))?;
        let mass = if i == 0 {
            model
                .model
                .objects
                .iter()
                .map(|o| {
                    o.faces
                        .iter()
                        .map(|f| {
                            let [a, b, c] = f
                                .vertices
                                .map(|j| o.transform.transform_point3(o.vertices[j]));
                            (b - a).cross(c - a).length() * 0.5
                        })
                        .sum::<f32>()
                })
                .sum::<f32>()
                * robot.chassis.surface_density
        } else {
            model.model.all_bodies().iter().map(|b| b.mass).sum::<f32>()
        };
        let visible = !model.hidden;
        if visible
            && let Some((lo, hi)) =
                component_bounds(model.model.objects.iter().filter(|o| o.visible), transform)
        {
            min = min.min(lo);
            max = max.max(hi);
        }
        total += mass;
        parts.push(AssemblyPart {
            component: i,
            model: model.key.clone(),
            transform,
            mass,
            visible,
        });
    }
    if !min.is_finite() || !max.is_finite() || (max - min).max_element() > MAX_ROBOT_SPAN {
        return Err(format!(
            "Implausible assembled bounds for {}: {min:?}..{max:?}",
            robot.name
        ));
    }
    Ok(RobotAssembly {
        name: robot.name.clone(),
        parts,
        mass: total.max(1.0),
        bounds: (min, max),
    })
}
