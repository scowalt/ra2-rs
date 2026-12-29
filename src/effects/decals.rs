//! Chassis marks as geometry: the skin triangles around a hit, clipped to a square. They ride
//! later dents without repainting or re-uploading the robot's own textures.
use super::art::Sprite;
use arena_core::{
    damage::{DentMesh, SurfaceHit},
    effects::{HEAVY_HIT, Mark, Strike},
};
use bevy::prelude::{Vec2, Vec3};
use std::collections::VecDeque;

pub(super) const MAX_MARKS: usize = 32;
const MAX_TRIANGLES: usize = 96;
/// Metres above the skin, against depth fighting.
const LIFT: f32 = 0.004;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Vertex {
    pub nodes: [usize; 3],
    pub weights: Vec3,
    pub uv: [f32; 2],
}
#[derive(Debug, PartialEq)]
struct Patch {
    mark: Mark,
    centre: Vec3,
    /// Three per triangle.
    vertices: Vec<Vertex>,
}
#[derive(Default, Debug, PartialEq)]
pub(super) struct Marks(VecDeque<Patch>);

/// Rotation and variant come from the strike itself, so every machine draws the same mark
/// whatever it drew before.
fn seed(strike: &Strike) -> u32 {
    strike
        .point
        .to_array()
        .into_iter()
        .fold(0x811c9dc5, |hash, v| {
            (hash ^ v.to_bits()).wrapping_mul(0x01000193)
        })
}

/// A polygon corner: position in the mark's plane, then weights over the source triangle.
type Corner = (Vec2, Vec3);

fn clip(polygon: Vec<Corner>, axis: usize, sign: f32, limit: f32) -> Vec<Corner> {
    let mut result = Vec::with_capacity(polygon.len() + 1);
    for (i, &a) in polygon.iter().enumerate() {
        let b = polygon[(i + 1) % polygon.len()];
        let (da, db) = (limit - sign * a.0[axis], limit - sign * b.0[axis]);
        if da >= 0. {
            result.push(a);
        }
        if (da >= 0.) != (db >= 0.) {
            let t = da / (da - db);
            result.push((a.0.lerp(b.0, t), a.1.lerp(b.1, t)));
        }
    }
    result
}

impl Marks {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn count(&self) -> usize {
        self.0.len()
    }
    #[cfg(test)]
    pub fn vertices(&self) -> impl Iterator<Item = &Vertex> {
        self.0.iter().flat_map(|p| &p.vertices)
    }
    /// Clips in the rest shape; `false` if nothing was added.
    pub fn add(&mut self, geometry: &DentMesh, hit: &SurfaceHit, strike: &Strike) -> bool {
        let Some(mark) = strike.mark else {
            return false;
        };
        let radius = strike.mark_radius();
        let centre = hit.rest_point;
        // A fire that keeps licking one spot would otherwise push every scratch out.
        if mark == Mark::Fire
            && self
                .0
                .iter()
                .any(|p| p.mark == mark && p.centre.distance(centre) < radius * 0.6)
        {
            return false;
        }
        let seed = seed(strike);
        let second = seed & 0x100 != 0;
        let sprite = match mark {
            Mark::Batter if second => Sprite::Batter2,
            Mark::Batter => Sprite::Batter1,
            Mark::Slash if strike.hp >= HEAVY_HIT => Sprite::DoubleSlash,
            Mark::Slash => Sprite::SingleSlash,
            Mark::Pierce if second => Sprite::Pierce2,
            Mark::Pierce => Sprite::Pierce1,
            Mark::Fire => Sprite::Fire,
        };
        let uv = sprite.uv();
        let normal = hit.normal;
        let angle = (seed >> 16) as f32 / 65536. * std::f32::consts::TAU;
        let (sin, cos) = angle.sin_cos();
        let (a, b) = normal.any_orthonormal_pair();
        let (u, v) = (a * cos + b * sin, b * cos - a * sin);
        let mut pieces = Vec::new();
        for triangle in &geometry.triangles {
            // The other face of a thin hull points away.
            if triangle.normal.dot(normal) < 0.35 {
                continue;
            }
            let offsets = triangle.nodes.map(|n| geometry.rest[n] - centre);
            let depth = offsets.map(|p| p.dot(normal));
            if depth.iter().all(|d| *d > radius) || depth.iter().all(|d| *d < -radius) {
                continue;
            }
            let mut polygon: Vec<Corner> = offsets
                .iter()
                .zip([Vec3::X, Vec3::Y, Vec3::Z])
                .map(|(p, w)| (Vec2::new(p.dot(u), p.dot(v)), w))
                .collect();
            for (axis, sign) in [(0, 1.), (0, -1.), (1, 1.), (1, -1.)] {
                polygon = clip(polygon, axis, sign, radius);
                if polygon.is_empty() {
                    break;
                }
            }
            for i in 1..polygon.len().saturating_sub(1) {
                let corners = [polygon[0], polygon[i], polygon[i + 1]];
                let area = (corners[1].0 - corners[0].0).perp_dot(corners[2].0 - corners[0].0);
                if area.abs() < 1e-8 {
                    continue;
                }
                let middle = (corners[0].0 + corners[1].0 + corners[2].0) / 3.;
                pieces.push((
                    middle.length_squared(),
                    corners.map(|(p, weights)| {
                        let at = p / radius * 0.5 + 0.5;
                        Vertex {
                            nodes: triangle.nodes,
                            weights,
                            uv: [uv.min.x + at.x * uv.width(), uv.min.y + at.y * uv.height()],
                        }
                    }),
                ));
            }
        }
        if pieces.is_empty() {
            return false;
        }
        if pieces.len() > MAX_TRIANGLES {
            pieces.sort_by(|a, b| a.0.total_cmp(&b.0));
            pieces.truncate(MAX_TRIANGLES);
        }
        if self.0.len() == MAX_MARKS {
            self.0.pop_front();
        }
        self.0.push_back(Patch {
            mark,
            centre,
            vertices: pieces.into_iter().flat_map(|(_, v)| v).collect(),
        });
        true
    }
    /// Rebuilds the mesh buffers on the skin's current (dented) shape, newest on top.
    pub fn write(
        &self,
        geometry: &DentMesh,
        positions: &mut Vec<[f32; 3]>,
        normals: &mut Vec<[f32; 3]>,
        uvs: &mut Vec<[f32; 2]>,
    ) {
        positions.clear();
        normals.clear();
        uvs.clear();
        for patch in &self.0 {
            for vertex in &patch.vertices {
                let [a, b, c] = vertex.nodes.map(|n| geometry.positions[n]);
                let normal = (b - a).cross(c - a).normalize_or(Vec3::Y);
                let point = a * vertex.weights.x + b * vertex.weights.y + c * vertex.weights.z;
                positions.push((point + normal * LIFT).to_array());
                normals.push(normal.to_array());
                uvs.push(vertex.uv);
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use arena_core::{Face, Mat4, Model, Object, effects::Debris};

    /// A thin plate: a 2 m square top face at y = 0.05 and a bottom face at y = 0.
    pub(in crate::effects) fn plate() -> Model {
        let mut vertices = vec![];
        for y in [0.05, 0.] {
            for (x, z) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                vertices.push(Vec3::new(x, y, z));
            }
        }
        let face = |vertices: [usize; 3], normal: Vec3| Face {
            vertices,
            material: 0,
            uv: [[0.; 2]; 3],
            normals: [normal; 3],
        };
        Model {
            objects: vec![Object {
                name: "plate".into(),
                visible: true,
                double_sided: false,
                parent: None,
                transform: Mat4::IDENTITY,
                vertices,
                faces: vec![
                    face([0, 2, 1], Vec3::Y),
                    face([0, 3, 2], Vec3::Y),
                    face([4, 5, 6], Vec3::NEG_Y),
                    face([4, 6, 7], Vec3::NEG_Y),
                ],
                material: 0,
                uv_channels: Default::default(),
                colors: None,
            }],
            ..Default::default()
        }
    }
    pub(in crate::effects) fn strike(point: Vec3, hp: f32, mark: Mark) -> Strike {
        Strike {
            component: 0,
            body: 0,
            point,
            outward: Vec3::Y,
            hp,
            sparks: true,
            debris: Debris::Metal,
            mark: Some(mark),
            broke: false,
        }
    }
    fn top(geometry: &DentMesh, point: Vec3) -> SurfaceHit {
        geometry
            .raycast(point + Vec3::Y, Vec3::NEG_Y)
            .expect("above the plate")
    }
    fn written(marks: &Marks, geometry: &DentMesh) -> Vec<Vec3> {
        let (mut p, mut n, mut uv) = Default::default();
        marks.write(geometry, &mut p, &mut n, &mut uv);
        assert_eq!((p.len(), n.len(), uv.len()), (p.len(), p.len(), p.len()));
        p.into_iter().map(Vec3::from_array).collect()
    }

    #[test]
    fn a_mark_is_clipped_to_its_square_and_stays_off_the_far_face() {
        let geometry = DentMesh::from_model(&plate(), 0.25).unwrap();
        let at = Vec3::new(0.13, 0.05, -0.21);
        let hit = strike(at, 60., Mark::Batter);
        let mut marks = Marks::default();
        assert!(marks.add(&geometry, &top(&geometry, at), &hit));
        let radius = hit.mark_radius();
        let points = written(&marks, &geometry);
        assert!(!points.is_empty() && points.len().is_multiple_of(3));
        for p in &points {
            // A rotated square reaches at most its half diagonal.
            assert!(
                (*p - at).length() <= radius * 2_f32.sqrt() + LIFT + 1e-4,
                "{p}"
            );
            assert!((p.y - (0.05 + LIFT)).abs() < 1e-5, "on the far face: {p}");
        }
        let area: f32 = points
            .as_chunks::<3>()
            .0
            .iter()
            .map(|[a, b, c]| (*b - *a).cross(*c - *a).length() * 0.5)
            .sum();
        assert!((area - 4. * radius * radius).abs() < 1e-4, "{area}");
    }
    #[test]
    fn a_mark_follows_a_later_dent() {
        let mut geometry = DentMesh::from_model(&plate(), 0.25).unwrap();
        let at = Vec3::new(0., 0.05, 0.);
        let hit = top(&geometry, at);
        let mut marks = Marks::default();
        marks.add(&geometry, &hit, &strike(at, 60., Mark::Pierce));
        let flat = written(&marks, &geometry);
        for (position, rest) in geometry.positions.iter_mut().zip(&geometry.rest) {
            position.y = rest.y - 0.1 * (1. - rest.length()).max(0.);
        }
        let dented = written(&marks, &geometry);
        assert_eq!(flat.len(), dented.len());
        assert!(flat.iter().zip(&dented).any(|(a, b)| a.y - b.y > 0.05));
    }
    #[test]
    fn the_ring_is_bounded_and_fire_does_not_stack_on_one_spot() {
        let geometry = DentMesh::from_model(&plate(), 0.25).unwrap();
        let mut marks = Marks::default();
        let at = Vec3::new(0.3, 0.05, 0.3);
        let fire = strike(at, 9., Mark::Fire);
        assert!(marks.add(&geometry, &top(&geometry, at), &fire));
        assert!(!marks.add(&geometry, &top(&geometry, at), &fire));
        for i in 0..MAX_MARKS * 2 {
            let at = Vec3::new(-0.8 + i as f32 * 0.02, 0.05, 0.);
            marks.add(
                &geometry,
                &top(&geometry, at),
                &strike(at, 20., Mark::Slash),
            );
            assert!(marks.len() <= MAX_MARKS);
        }
        assert_eq!(marks.len(), MAX_MARKS);
        assert!(marks.vertices().count() <= MAX_MARKS * MAX_TRIANGLES * 3);
    }
}
