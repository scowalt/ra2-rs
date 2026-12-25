//! SmartZones are visible in Wiring but have no inputs.
use super::viewport::View;
use arena_core::{
    Model,
    robot::{RobotAssembly, RobotDefinition},
};
use bevy::prelude::*;
use std::{collections::BTreeMap, sync::Arc};

pub(super) const COLOR: [f32; 3] = [0.95, 0.75, 0.2];

/// Bounds of each zone's mesh in the component's frame, which places them.
fn boxes<'a>(
    robot: &'a RobotDefinition,
    assembly: &'a RobotAssembly,
    models: &'a BTreeMap<String, Arc<Model>>,
) -> impl Iterator<Item = (Mat4, Vec3, Vec3)> + 'a {
    assembly.parts.iter().filter_map(|part| {
        (robot.components.get(part.component)?.class == "SmartZone").then_some(())?;
        let (min, max) = models.get(&part.model)?.bounds()?;
        Some((part.transform, min, max))
    })
}
/// Pairs of points for a line list.
pub(super) fn outlines(
    robot: &RobotDefinition,
    assembly: &RobotAssembly,
    models: &BTreeMap<String, Arc<Model>>,
) -> Vec<Vec3> {
    let mut lines = vec![];
    for (transform, min, max) in boxes(robot, assembly, models) {
        let corner = |bits: usize| {
            transform.transform_point3(Vec3::from_array(std::array::from_fn(|axis| {
                let corner = if bits & (1 << axis) == 0 { min } else { max };
                corner[axis]
            })))
        };
        for bits in 0..8 {
            for axis in 0..3 {
                if bits & (1 << axis) == 0 {
                    lines.extend([corner(bits), corner(bits | (1 << axis))]);
                }
            }
        }
    }
    lines
}
/// Entry distance of a ray into an axis-aligned box.
fn enter(origin: Vec3, direction: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let a = (min - origin) / direction;
    let b = (max - origin) / direction;
    let near = a.min(b).max_element().max(0.);
    (near <= a.max(b).min_element()).then_some(near)
}
impl View {
    /// Finds a point for the device check to click without making the zone selectable.
    pub(crate) fn over_zone(&self, robot: &RobotDefinition, point: Vec2, region: Rect) -> bool {
        let Some(assembly) = &self.assembly else {
            return false;
        };
        let (origin, direction) = self.ray(point, region);
        boxes(robot, assembly, &self.models).any(|(transform, min, max)| {
            let inverse = transform.inverse();
            enter(
                inverse.transform_point3(origin),
                inverse.transform_vector3(direction),
                min,
                max,
            )
            .is_some()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_ray_enters_a_box_only_when_it_points_at_it() {
        let (min, max) = (Vec3::splat(-1.), Vec3::ONE);
        assert_eq!(enter(Vec3::Z * 5., Vec3::NEG_Z, min, max), Some(4.));
        assert_eq!(enter(Vec3::Z * 5., Vec3::Z, min, max), None);
        assert_eq!(enter(Vec3::new(3., 0., 5.), Vec3::NEG_Z, min, max), None);
        assert_eq!(enter(Vec3::ZERO, Vec3::X, min, max), Some(0.));
    }
}
