//! GMI v3. Known records are consumed by schema, not by their unreliable length fields.
//! Unknown record types fail with a byte offset; we never guess where a next record begins.
use crate::{
    ImportReport, ImportedModel, SourceExtension, geometry, has_file, properties, reflect,
    right_handed,
};
use arena_core::*;
use std::collections::{BTreeMap, BTreeSet};

const MAX_COUNT: usize = 2_000_000;
const MAX_DEPTH: usize = 64;

struct Chunk {
    id: u32,
    offset: usize,
    start: usize,
    length: usize,
}
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    context: String,
    report: ImportReport,
    /// A GMI can also have glow and other maps that `Material` does not retain.
    untextured: BTreeSet<Vec<usize>>,
}
type Result<T> = std::result::Result<T, String>;

impl Reader<'_> {
    fn error(&self, message: impl std::fmt::Display) -> String {
        format!("GMI at 0x{:x} ({}): {message}", self.pos, self.context)
    }
    fn take(&mut self, count: usize) -> Result<&[u8]> {
        let end = self
            .pos
            .checked_add(count)
            .ok_or_else(|| self.error("Size overflow"))?;
        let bytes = self
            .bytes
            .get(self.pos..end)
            .ok_or_else(|| self.error(format!("Truncated file: need {count} bytes")))?;
        self.pos = end;
        Ok(bytes)
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32> {
        let v = f32::from_le_bytes(self.take(4)?.try_into().unwrap());
        if !v.is_finite() {
            return Err(self.error("Non-finite float"));
        }
        Ok(v)
    }
    fn flag(&mut self) -> Result<bool> {
        Ok(self.take(1)?[0] != 0)
    }
    fn count(&mut self, minimum_bytes: usize) -> Result<usize> {
        let count = self.u32()? as usize;
        if count > MAX_COUNT || count.saturating_mul(minimum_bytes) > self.bytes.len() - self.pos {
            return Err(self.error(format!("Invalid or oversized count: {count}")));
        }
        Ok(count)
    }
    fn string(&mut self) -> Result<String> {
        let length = self.count(1)?;
        let bytes = self.take(length)?;
        if bytes.is_empty() {
            return Ok(String::new());
        }
        if bytes.last() != Some(&0) {
            return Err(self.error("Unterminated string"));
        }
        // File names and node names are normally ASCII; Windows-1252 byte values are
        // retained losslessly as Unicode scalars instead of rejecting localized files.
        Ok(bytes[..bytes.len() - 1]
            .iter()
            .map(|&b| char::from(b))
            .collect())
    }
    fn vector(&mut self) -> Result<Vec3> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }
    fn uv(&mut self) -> Result<Vec2> {
        let u = f32::from_le_bytes(self.take(4)?.try_into().unwrap());
        let v = f32::from_le_bytes(self.take(4)?.try_into().unwrap());
        // The exported W component is unused for 2D textures; several shipped files
        // contain 0xffffffff (NaN) here. Do not let this poison usable U/V data.
        self.take(4)?;
        if !u.is_finite() || !v.is_finite() {
            self.report.warnings.push(format!(
                "Invalid texture coordinate at 0x{:x}; replaced non-finite U/V with zero",
                self.pos - 12
            ));
        }
        Ok(Vec2::new(
            if u.is_finite() { u } else { 0.0 },
            1.0 - if v.is_finite() { v } else { 0.0 },
        ))
    }
    fn raw_indices(&mut self) -> Result<[usize; 3]> {
        Ok([
            self.u32()? as usize,
            self.u32()? as usize,
            self.u32()? as usize,
        ])
    }
    fn indices(&mut self, limit: usize) -> Result<[usize; 3]> {
        let ids = self.raw_indices()?;
        if ids.iter().any(|i| *i >= limit) {
            return Err(self.error("Index outside vertex buffer"));
        }
        Ok(ids)
    }
    fn chunk(&mut self, expected: u32) -> Result<Chunk> {
        let offset = self.pos;
        let id = self.u32()?;
        let flags = self.u32()?;
        let length = self.u32()? as usize;
        if id != expected || !(2..=4).contains(&flags) {
            return Err(self.error(format!(
                "Expected record {expected}, got {id} (flags {flags})"
            )));
        }
        Ok(Chunk {
            id,
            offset,
            start: self.pos,
            length,
        })
    }
    fn finish(&mut self, chunk: &Chunk) {
        let actual = self.pos - chunk.start;
        if actual != chunk.length {
            self.report.warnings.push(format!(
                "Record {} at 0x{:x}: declared {} bytes, consumed {actual} by schema",
                chunk.id, chunk.offset, chunk.length
            ));
        }
    }
    fn extension(&mut self, chunk: &Chunk) {
        self.report.extensions.push(SourceExtension {
            node_type: chunk.id,
            offset: chunk.offset,
            bytes: self.bytes[chunk.offset..self.pos].to_vec(),
        });
    }
    fn tm(&mut self) -> Result<Mat4> {
        let c = self.chunk(17)?;
        let _name = self.string()?;
        let m = Mat4::from_cols(
            self.vector()?.extend(0.0),
            self.vector()?.extend(0.0),
            self.vector()?.extend(0.0),
            self.vector()?.extend(1.0),
        );
        self.finish(&c);
        Ok(right_handed(m))
    }
    fn material_list(
        &mut self,
        path: &[usize],
        expected: Option<usize>,
    ) -> Result<BTreeMap<usize, Material>> {
        if path.len() > MAX_DEPTH {
            return Err(self.error("Material nesting too deep"));
        }
        let chunk = self.chunk(7)?;
        let count = self.count(12)?;
        if expected.is_some_and(|expected| expected != count) {
            return Err(self.error("Submaterial count mismatch"));
        }
        let mut materials = BTreeMap::new();
        // Meshes name a material by its place in the list. The original ignores the stored ID
        // (5c07f0, 5c0320), which some fan exports get wrong.
        for index in 0..count {
            let path = [path, &[index]].concat();
            let c = self.chunk(8)?;
            self.u32()?;
            let name = self.string()?;
            let _class = self.string()?;
            let mut rgb = || -> Result<[f32; 3]> {
                let rgb = self.take(4)?;
                Ok([rgb[0], rgb[1], rgb[2]].map(|c| c as f32 / 255.0))
            };
            let (ambient, color, specular) = (rgb()?, rgb()?, rgb()?);
            let (shine, strength) = (self.f32()?, self.f32()?);
            // What the original passes to Direct3D.
            let highlight = Highlight::new(specular.map(|c| c * strength), shine * 100.);
            let alpha = 1.0 - self.f32()?.clamp(0.0, 1.0);
            self.f32()?;
            self.u32()?; // wire, shading
            self.f32()?;
            self.f32()?; // falloff, self illumination
            let two_sided = self.u32()? != 0;
            let additive = self.u32()? == 3;
            let texture_count = self.count(0)?;
            let textures = if texture_count > 0 {
                self.textures(path.len())?
            } else {
                vec![]
            };
            if textures.len() != texture_count {
                return Err(self.error("Texture count mismatch"));
            }
            let sub_count = self.count(0)?;
            let submaterials = if sub_count > 0 {
                self.material_list(&path, Some(sub_count))?
            } else {
                BTreeMap::new()
            };
            if texture_count == 0 && sub_count == 0 {
                self.untextured.insert(path);
            }
            let texture = textures
                .iter()
                .find(|(kind, _)| *kind == 1)
                .map(|(_, t)| t.clone());
            let opacity_texture = textures
                .iter()
                .find(|(kind, _)| *kind == 6)
                .map(|(_, t)| t.clone());
            // 3ds Max calls slot 5 self-illumination. The arenas keep their light maps there.
            let self_illumination_texture = textures
                .iter()
                .find(|(kind, t)| *kind == 5 && has_file(t))
                .map(|(_, t)| t.clone());
            materials.insert(
                index,
                Material {
                    name,
                    color,
                    ambient,
                    alpha,
                    additive,
                    two_sided,
                    texture,
                    opacity_texture,
                    self_illumination_texture,
                    highlight,
                    submaterials,
                },
            );
            self.finish(&c);
        }
        self.finish(&chunk);
        Ok(materials)
    }
    fn textures(&mut self, depth: usize) -> Result<Vec<(u32, Texture)>> {
        if depth > MAX_DEPTH {
            return Err(self.error("Texture nesting too deep"));
        }
        let list = self.chunk(14)?;
        let count = self.count(12)?;
        let mut textures = vec![];
        for _ in 0..count {
            let c = self.chunk(15)?;
            let _name = self.string()?;
            let _class = self.string()?;
            let file = self.string()?;
            self.f32()?; // amount
            let kind = self.u32()?;
            self.u32()?; // mapping type
            let offset = Vec2::new(self.f32()?, self.f32()?);
            let scale = Vec2::new(self.f32()?, self.f32()?);
            let rotation = self.f32()?;
            for _ in 0..4 {
                self.f32()?;
            } // blur, blur offset, noise, noise size
            self.u32()?;
            self.f32()?; // noise level, phase
            self.u32()?;
            self.u32()?;
            self.u32()?; // invert, reserved, filter
            let channel = self.u32()?;
            let sub = self.count(0)?;
            if sub > 0 {
                self.textures(depth + 1)?;
            }
            textures.push((
                kind,
                Texture {
                    file,
                    offset,
                    scale,
                    rotation,
                    channel,
                },
            ));
            self.finish(&c);
        }
        self.finish(&list);
        Ok(textures)
    }
    fn mesh(&mut self, name: String, parent: Option<String>, transform: Mat4) -> Result<Object> {
        let c = self.chunk(16)?;
        self.context = format!("mesh {name}: header");
        self.u32()?; // time
        let vertex_count = self.count(12)?;
        let face_count = self.count(16)?;
        let uv_count = self.count(12)?;
        let color_count = self.count(12)?;
        let material_id = self.u32()? as i32;
        let mut vertices = Vec::with_capacity(vertex_count);
        self.context = format!("mesh {name}: vertices");
        for _ in 0..vertex_count {
            vertices.push(reflect(self.vector()?));
        }
        let mut indices = Vec::with_capacity(face_count);
        for _ in 0..face_count {
            indices.push((self.indices(vertex_count)?, self.u32()? as usize));
        }
        let mut uv_vertices = vec![];
        self.context = format!("mesh {name}: UV coordinates");
        for _ in 0..uv_count {
            uv_vertices.push(self.uv()?);
        }
        let mut uv_faces = vec![];
        if uv_count > 0 {
            // Plate6 edges use invalid UVs. The original reads them unchecked (5c28ec)
            // but draws faces without maps in their diffuse color (5af048).
            let mut repaired = 0;
            for &(_, submaterial) in &indices {
                let mut corners = self.raw_indices()?;
                for corner in corners.iter_mut().filter(|i| **i >= uv_count) {
                    let untextured = usize::try_from(material_id).is_ok_and(|id| {
                        self.untextured.contains(&[id][..])
                            || self.untextured.contains(&[id, submaterial][..])
                    });
                    if !untextured {
                        return Err(self.error("Index outside vertex buffer"));
                    }
                    *corner = 0;
                    repaired += 1;
                }
                uv_faces.push(corners);
            }
            if repaired > 0 {
                self.report.warnings.push(format!(
                    "Mesh {name}: {repaired} UV corners of untextured faces are outside the \
                     coordinate buffer; replaced with index zero"
                ));
            }
        }
        let additional = self.u32()?;
        let mut uv_channels = BTreeMap::new();
        if additional > 0 {
            let count = self.count(32)?;
            for _ in 0..count {
                let id = self.u32()?;
                let vertices_count = self.count(12)?;
                self.u32()?;
                let faces_count = self.count(12)?;
                self.u32()?;
                self.u32()?;
                if self.u32()? as usize != vertices_count || self.u32()? as usize != faces_count {
                    return Err(self.error("Inconsistent additional UV channel counts"));
                }
                let mut vertices = vec![];
                for _ in 0..vertices_count {
                    vertices.push(self.uv()?);
                }
                let mut faces = vec![];
                if vertices_count > 0 {
                    for _ in 0..faces_count {
                        faces.push(self.indices(vertices_count)?);
                    }
                }
                uv_channels.insert(id, UvChannel { vertices, faces });
            }
        }
        self.context = format!("mesh {name}: vertex colors");
        let mut colors = None;
        if color_count > 0 {
            let mut vertices = Vec::with_capacity(color_count);
            for _ in 0..color_count {
                vertices.push(self.vector()?.to_array());
            }
            let mut faces = Vec::with_capacity(face_count);
            for _ in 0..face_count {
                faces.push(self.indices(color_count)?);
            }
            colors = Some(VertexColors { vertices, faces });
        }
        self.context = format!("mesh {name}: normals");
        let mut raw_normals = Vec::with_capacity(indices.len());
        let (mut valid_faces, mut fn_id, mut fn_xzy, mut cn_id, mut cn_xzy) =
            (0usize, 0., 0., 0., 0.);
        for &(triangle, _) in &indices {
            let face_normal = self.vector()?;
            let corners = [self.vector()?, self.vector()?, self.vector()?];
            let [a, b, c] = triangle.map(|j| reflect(vertices[j]));
            let expected = -(b - a).cross(c - a).normalize_or_zero();
            if expected.length_squared() > 0.5 {
                valid_faces += 1;
                let fn_unit = face_normal.normalize_or_zero();
                fn_id += expected.dot(fn_unit);
                fn_xzy += expected.dot(Vec3::new(fn_unit.x, fn_unit.z, fn_unit.y));
                for n in corners {
                    let u = n.normalize_or_zero();
                    cn_id += expected.dot(u) / 3.;
                    cn_xzy += expected.dot(Vec3::new(u.x, u.z, u.y)) / 3.;
                }
            }
            raw_normals.push(corners);
        }
        // Some fan exporters leave face and vertex normals in 3ds Max Z-up (Y/Z
        // swapped), and often negated relative to the face winding. Fix the
        // basis before shading. The triangle order stays as stored: the original draws
        // it as is, even where it disagrees with the normals.
        let swap_yz = valid_faces > 0
            && fn_xzy > 0.9 * valid_faces as f32
            && fn_xzy > fn_id.abs() + 0.05 * valid_faces as f32
            && cn_xzy.abs() > cn_id.abs() + 0.05 * valid_faces as f32;
        let negate_swapped = swap_yz && cn_xzy < 0.;
        if swap_yz {
            self.report.warnings.push(format!(
                "Mesh {name}: converted Y/Z-swapped{} vertex normals",
                if negate_swapped { " inverted" } else { "" }
            ));
        }
        let mut faces = vec![];
        for (i, ((triangle, material), corners)) in indices.into_iter().zip(raw_normals).enumerate()
        {
            let normals = corners.map(|n| {
                let n = if swap_yz {
                    let s = Vec3::new(n.x, n.z, n.y);
                    if negate_swapped { -s } else { s }
                } else {
                    n
                };
                reflect(n).normalize_or_zero()
            });
            let uv = uv_faces
                .get(i)
                .map_or([[0.0; 2]; 3], |f| f.map(|j| uv_vertices[j].to_array()));
            faces.push(Face {
                vertices: triangle,
                material,
                uv,
                normals,
            });
        }
        let double_sided = self.u32()? == 0; // back-face culling
        if uv_count > 0 {
            uv_channels.insert(
                1,
                UvChannel {
                    vertices: uv_vertices,
                    faces: uv_faces,
                },
            );
        }
        self.finish(&c);
        Ok(Object {
            name,
            visible: true,
            double_sided,
            parent,
            transform,
            vertices,
            faces,
            material: material_id.max(0) as usize,
            uv_channels,
            colors,
        })
    }
    fn bodies(&mut self, depth: usize) -> Result<Vec<Body>> {
        if depth > MAX_DEPTH {
            return Err(self.error("Rigid-body nesting too deep"));
        }
        let list = self.chunk(33)?;
        let count = self.count(12)?;
        let mut bodies = vec![];
        for _ in 0..count {
            let c = self.chunk(32)?;
            let name = self.string()?;
            let mass = self.f32()?;
            let restitution = self.f32()?;
            let friction = self.f32()?;
            self.f32()?;
            self.u32()?; // optimization, unyielding
            let geometry = geometry(self.u32()?);
            let proxy = self.string()?;
            let use_display_proxy = self.flag()?;
            let disabled = self.flag()?;
            let initially_sleeping = self.flag()?;
            let display_proxy = self.string()?;
            let transform = self.tm()?;
            self.u32()?; // geometry type
            let child_count = self.count(0)?;
            let children = if child_count > 0 {
                self.bodies(depth + 1)?
            } else {
                vec![]
            };
            if children.len() != child_count {
                return Err(self.error("Rigid-body child count mismatch"));
            }
            bodies.push(Body {
                name,
                transform,
                mass,
                restitution,
                friction,
                geometry,
                proxy,
                display_proxy,
                use_display_proxy,
                disabled,
                initially_sleeping,
                children,
            });
            self.finish(&c);
        }
        self.finish(&list);
        Ok(bodies)
    }
    fn object(&mut self, model: &mut Model) -> Result<()> {
        let id = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| self.error("Missing object record"))?;
        let id = u32::from_le_bytes(id.try_into().unwrap());
        let c = self.chunk(id)?;
        match id {
            2 => {
                let name = self.string()?;
                let parent = self.string()?;
                self.flag()?;
                let transform = self.tm()?;
                model.objects.push(self.mesh(
                    name,
                    match parent.as_str() {
                        "" | "(null)" => None,
                        _ => Some(parent),
                    },
                    transform,
                )?);
            }
            21 => {
                let name = self.string()?;
                let transform = self.tm()?;
                let properties = properties(&self.string()?);
                model.attachments.push(Attachment {
                    name,
                    transform,
                    properties,
                });
            }
            31 => {
                self.string()?;
                let pairs = match self.bytes.get(self.pos..self.pos + 4) {
                    Some([0xff, 0xff, 0xff, 0xff | 0x00]) => {
                        self.u32()?;
                        self.report
                            .warnings
                            .push("Disabled pair count -1 read as no disabled pairs".into());
                        0
                    }
                    _ => self.count(0)?,
                };
                self.u32()?;
                model.bodies.extend(self.bodies(0)?);
                let pair_record =
                    self.bytes.get(self.pos..self.pos + 4) == Some(&51u32.to_le_bytes());
                if pairs > 0 && !pair_record {
                    self.report.warnings.push(format!(
                        "{pairs} disabled pairs declared but no pair record follows; reading none"
                    ));
                }
                if pairs > 0 && pair_record {
                    let pair_chunk = self.chunk(51)?;
                    let count = self.count(8)?;
                    if count != pairs {
                        return Err(self.error("Disabled pair count mismatch"));
                    }
                    for _ in 0..count {
                        self.string()?;
                        self.string()?;
                    }
                    self.extension(&pair_chunk);
                    self.finish(&pair_chunk);
                }
            }
            // Read known schemas to establish a trustworthy boundary and retain exact source bytes.
            4 => {
                self.string()?;
                self.tm()?;
                if self.u32()? != 0 {
                    self.tm()?;
                }
                self.u32()?;
                for _ in 0..6 {
                    self.f32()?;
                }
                self.extension(&c);
            }
            5 => {
                self.string()?;
                self.tm()?;
                // Whether a target transform follows (5c4a02).
                if self.u32()? != 0 {
                    self.tm()?;
                }
                for _ in 0..3 {
                    self.u32()?;
                }
                self.take(4)?;
                self.f32()?;
                self.f32()?;
                self.take(8)?;
                for _ in 0..3 {
                    self.f32()?;
                }
                self.take(4)?;
                self.extension(&c);
            }
            30 => {
                self.string()?;
                self.take(20)?;
                self.u32()?;
                self.flag()?;
                self.take(8)?;
                self.flag()?;
                self.take(8)?;
                self.flag()?;
                self.take(4)?;
                self.u32()?;
                self.extension(&c);
            }
            42 => {
                self.string()?;
                self.f32()?;
                self.string()?;
                let count = self.count(0)?;
                if count > 0 {
                    let list = self.chunk(44)?;
                    if self.count(12)? != count {
                        return Err(self.error("Constraint count mismatch"));
                    }
                    for _ in 0..count {
                        let id = self.u32()?;
                        self.pos -= 4;
                        let constraint = self.chunk(id)?;
                        if ![46, 47, 53].contains(&id) {
                            return Err(self.error(format!("Unknown constraint type {id}")));
                        }
                        let name = self.string()?;
                        self.tm()?;
                        let bodies = [self.string()?, self.string()?];
                        let pivot = reflect(self.vector()?);
                        // Angular axes are pseudovectors under the left/right handed reflection.
                        let axis = -reflect(self.vector()?).normalize_or_zero();
                        let kind = match id {
                            46 => {
                                let mut parameters = [0.0; 8];
                                for value in &mut parameters {
                                    *value = self.f32()?;
                                }
                                JointKind::Ragdoll { parameters }
                            }
                            47 => {
                                let limited = self.flag()?;
                                let friction = self.f32()?;
                                let limits = [self.f32()?, self.f32()?];
                                JointKind::Hinge {
                                    limited,
                                    friction,
                                    limits,
                                }
                            }
                            _ => JointKind::Ball,
                        };
                        model.joints.push(ModelJoint {
                            name,
                            bodies,
                            pivot,
                            axis,
                            kind,
                        });
                        self.finish(&constraint);
                    }
                    self.finish(&list);
                }
                self.extension(&c);
            }
            49 => {
                self.string()?;
                self.tm()?;
                self.string()?;
                self.string()?;
                self.f32()?;
                self.f32()?;
                self.flag()?;
                for _ in 0..4 {
                    self.f32()?;
                }
                self.extension(&c);
            }
            _ => {
                return Err(self.error(format!(
                    "Unsupported object record {id}; length field cannot be trusted"
                )));
            }
        }
        self.finish(&c);
        Ok(())
    }
}

pub fn decode(bytes: &[u8]) -> Result<ImportedModel> {
    if bytes.len() > 64 * 1024 * 1024 {
        return Err("GMI exceeds the 64 MiB input limit".into());
    }
    let mut r = Reader {
        bytes,
        pos: 0,
        context: "header".into(),
        report: ImportReport {
            format: "GMI v3",
            ..Default::default()
        },
        untextured: BTreeSet::new(),
    };
    if r.take(3)? != b"GMI" || r.u32()? != 3 || r.u32()? != 1 {
        return Err(r.error("Unsupported GMI signature, version or model type"));
    }
    r.u32()?;
    r.u32()?; // reserved header fields
    let c = r.chunk(1)?;
    r.string()?;
    for _ in 0..6 {
        r.u32()?;
    } // frame range, speed, ticks, background and ambient colors
    r.finish(&c);
    let materials = r.material_list(&[], None)?;
    let mut model = Model {
        materials,
        ..Default::default()
    };
    let c = r.chunk(18)?;
    let count = r.count(12)?;
    let allow_eof =
        c.length == u32::MAX as usize || c.start.checked_add(c.length) == Some(bytes.len());
    for i in 0..count {
        if i > 0 && allow_eof && r.pos == bytes.len() {
            r.report.warnings.push(format!(
                "Object list declared {count} objects but ended at EOF after {i}"
            ));
            break;
        }
        r.context = format!("object {i}");
        r.object(&mut model)?;
    }
    r.finish(&c);
    if r.pos != bytes.len() {
        return Err(r.error(format!("{} unconsumed bytes", bytes.len() - r.pos)));
    }
    Ok(ImportedModel {
        model,
        report: r.report,
    })
}

pub(crate) fn angular_dashpots(report: &ImportReport) -> Result<Vec<crate::scene::AngularDashpot>> {
    let mut out = vec![];
    for extension in report.extensions.iter().filter(|e| e.node_type == 49) {
        let mut reader = Reader {
            bytes: &extension.bytes,
            pos: 0,
            context: "angular dashpot".into(),
            report: ImportReport::default(),
            untextured: BTreeSet::new(),
        };
        reader.chunk(49)?;
        reader.string()?;
        reader.tm()?;
        out.push(crate::scene::AngularDashpot {
            bodies: [reader.string()?, reader.string()?],
            strength: reader.f32()?,
            damping: reader.f32()?,
        });
    }
    Ok(out)
}

pub(crate) fn omni_lights(report: &ImportReport) -> Result<Vec<crate::scene::OmniLight>> {
    let mut out = vec![];
    for extension in report.extensions.iter().filter(|e| e.node_type == 5) {
        let mut reader = Reader {
            bytes: &extension.bytes,
            pos: 0,
            context: "light".into(),
            report: ImportReport::default(),
            untextured: BTreeSet::new(),
        };
        reader.chunk(5)?;
        reader.string()?;
        let position = reader.tm()?.w_axis.truncate();
        if reader.u32()? != 0 {
            continue; // Only spot and directional lights have a target.
        }
        let (kind, _shadows, lit) = (reader.u32()?, reader.u32()?, reader.u32()? != 0);
        let rgb = reader.take(4)?;
        let color = [rgb[0], rgb[1], rgb[2]].map(|c| c as f32 / 255.);
        let intensity = reader.f32()?;
        reader.take(12)?; // Aspect ratio, hotspot and falloff of a spotlight.
        let (_start, end, _target) = (reader.f32()?, reader.f32()?, reader.f32()?);
        let fades = reader.take(1)?[0] != 0;
        if kind == 0 && lit {
            out.push(crate::scene::OmniLight {
                position,
                color,
                intensity,
                end: Some(end).filter(|end| fades && *end > 0.),
            });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light(kind: u32, lit: u32, fades: u8) -> SourceExtension {
        let mut bytes = vec![];
        let mut words = |values: &[u32]| {
            for v in values {
                bytes.extend(v.to_le_bytes());
            }
        };
        let name = [4, u32::from_le_bytes(*b"Key\0")];
        words(&[5, 2, 0]);
        words(&name);
        words(&[17, 2, 0]);
        words(&name);
        words(&[1., 0., 0., 0., 1., 0., 0., 0., 1., 3., 7., -9.].map(f32::to_bits));
        words(&[0, kind, 0, lit]);
        words(&[u32::from_le_bytes([255, 51, 0, 0]), 0.8f32.to_bits()]);
        words(&[-1., 0., 0., 200., 400., -0.0254].map(f32::to_bits));
        bytes.push(fades);
        SourceExtension {
            node_type: 5,
            offset: 0,
            bytes,
        }
    }

    #[test]
    fn only_lit_omni_lights_are_read_in_right_handed_space() {
        let report = ImportReport {
            extensions: vec![
                light(0, 1, 0),
                light(0, 1, 1),
                light(0, 0, 0),
                light(1, 1, 0),
            ],
            ..Default::default()
        };
        assert_eq!(
            omni_lights(&report).unwrap(),
            [None, Some(400.)].map(|end| crate::scene::OmniLight {
                position: Vec3::new(3., 7., 9.),
                color: [1., 0.2, 0.],
                intensity: 0.8,
                end,
            })
        );
    }

    #[test]
    fn triangles_keep_the_winding_in_the_file_whatever_their_normals_say() {
        let xyz = [Vec3::ZERO, Vec3::X, Vec3::Y].map(|v| v.to_array().map(f32::to_bits));
        // Along the winding, against it, and in the plane of the triangle.
        for normal in [
            Vec3::Z,
            -Vec3::Z,
            Vec3::new(1., 0., 1e-7),
            Vec3::new(1., 0., -1e-7),
        ] {
            let mut words = vec![16u32, 2, 0, 0, 3, 1, 3, 0, 0];
            words.extend(xyz.into_iter().flatten());
            words.extend([0, 1, 2, 7]);
            words.extend(xyz.into_iter().flatten());
            words.extend([2, 0, 1, 0]);
            for _ in 0..4 {
                words.extend(normal.to_array().map(f32::to_bits));
            }
            words.push(1);
            words[2] = ((words.len() - 3) * 4) as u32;
            let bytes: Vec<_> = words.into_iter().flat_map(u32::to_le_bytes).collect();
            let mut reader = Reader {
                bytes: &bytes,
                pos: 0,
                context: String::new(),
                report: Default::default(),
                untextured: Default::default(),
            };
            let mesh = reader.mesh("panel".into(), None, Mat4::IDENTITY).unwrap();
            assert_eq!(mesh.faces[0].vertices, [0, 1, 2], "{normal}");
            assert_eq!(mesh.uv_channels[&1].faces[0], [2, 0, 1]);
        }
    }

    fn push_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&((s.len() + 1) as u32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
        out.push(0);
    }

    fn push_chunk(out: &mut Vec<u8>, id: u32, payload: &[u8]) {
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
    }

    fn push_tm(out: &mut Vec<u8>, position: [f32; 3]) {
        let mut tm = Vec::new();
        push_str(&mut tm, "tm");
        for v in [1f32, 0., 0., 0., 1., 0., 0., 0., 1.]
            .iter()
            .chain(&position)
        {
            tm.extend_from_slice(&v.to_le_bytes());
        }
        push_chunk(out, 17, &tm);
    }

    fn push_words(out: &mut Vec<u8>, words: &[u32]) {
        out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
    }

    fn gmi(materials: &[u8], objects: &[u8], declared_length: Option<u32>) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"GMI");
        for w in [3u32, 1, 0, 0] {
            out.extend_from_slice(&w.to_le_bytes());
        }
        let mut scene = Vec::new();
        push_str(&mut scene, "test");
        scene.extend_from_slice(&[0u8; 24]);
        push_chunk(&mut out, 1, &scene);
        push_chunk(&mut out, 7, materials);
        let len = declared_length.unwrap_or(objects.len() as u32);
        push_words(&mut out, &[18, 2, len]);
        out.extend_from_slice(objects);
        out
    }

    fn gmi_with_object_list(
        declared_count: u32,
        declared_length: Option<u32>,
        attachments: usize,
        trailing: &[u8],
    ) -> Vec<u8> {
        let mut list = declared_count.to_le_bytes().to_vec();
        for i in 0..attachments {
            let mut att = Vec::new();
            push_str(&mut att, &format!("Point{i:02}"));
            push_tm(&mut att, [0.; 3]);
            push_str(&mut att, "Type = Attach\nID = 1");
            push_chunk(&mut list, 21, &att);
        }
        list.extend_from_slice(trailing);
        gmi(&0u32.to_le_bytes(), &list, declared_length)
    }

    #[test]
    fn a_light_with_a_target_is_read_and_is_not_an_omni_light() {
        let mut list = 2u32.to_le_bytes().to_vec();
        for (name, target, kind) in [("Spot01", true, 1u32), ("Omni01", false, 0)] {
            let mut light = Vec::new();
            push_str(&mut light, name);
            push_tm(&mut light, [3., 7., -9.]);
            push_words(&mut light, &[target as u32]);
            if target {
                push_tm(&mut light, [0., 0., 1.]);
            }
            push_words(&mut light, &[kind, 0, 1, 0x00ff_ffff]);
            push_words(&mut light, &[1.5, 1., 148.9, 152.].map(f32::to_bits));
            push_words(&mut light, &[0; 4]);
            push_chunk(&mut list, 5, &light);
        }
        let decoded = decode(&gmi(&0u32.to_le_bytes(), &list, None)).unwrap();
        assert_eq!(decoded.report.warnings, Vec::<String>::new());
        assert_eq!(decoded.report.extensions.len(), 2);
        assert_eq!(
            omni_lights(&decoded.report).unwrap(),
            [crate::scene::OmniLight {
                position: Vec3::new(3., 7., 9.),
                color: [1.; 3],
                intensity: 1.5,
                end: None,
            }]
        );
    }

    fn push_material(list: &mut Vec<u8>, maps: &[u32], submaterials: &[&[u32]]) {
        let mut material = vec![0; 4];
        push_str(&mut material, "material");
        push_str(&mut material, "Standard");
        material.extend([0; 48]);
        push_words(&mut material, &[maps.len() as u32]);
        if !maps.is_empty() {
            let mut textures = (maps.len() as u32).to_le_bytes().to_vec();
            for &kind in maps {
                let mut texture = Vec::new();
                for text in ["map", "Bitmap", "plates.bmp"] {
                    push_str(&mut texture, text);
                }
                push_words(&mut texture, &[0, kind]);
                texture.extend([0; 68]);
                push_chunk(&mut textures, 15, &texture);
            }
            push_chunk(&mut material, 14, &textures);
        }
        push_words(&mut material, &[submaterials.len() as u32]);
        if !submaterials.is_empty() {
            let mut children = (submaterials.len() as u32).to_le_bytes().to_vec();
            for maps in submaterials {
                push_material(&mut children, maps, &[]);
            }
            push_chunk(&mut material, 7, &children);
        }
        push_chunk(list, 8, &material);
    }

    struct Panel {
        material: i32,
        submaterial: u32,
        vertices: [u32; 3],
        primary: [u32; 3],
        second: [u32; 3],
    }

    const PANEL: Panel = Panel {
        material: 0,
        submaterial: 1,
        vertices: [0, 1, 2],
        primary: [0, 1, 2],
        second: [0, 1, 2],
    };

    fn decode_panel(panel: Panel) -> Result<ImportedModel> {
        let mut materials = 4u32.to_le_bytes().to_vec();
        const DIFFUSE: &[u32] = &[1];
        const OPACITY: &[u32] = &[6];
        const GLOW: &[u32] = &[5];
        push_material(&mut materials, &[], &[DIFFUSE, &[], OPACITY, GLOW]);
        push_material(&mut materials, &[], &[]);
        push_material(&mut materials, DIFFUSE, &[]);
        push_material(&mut materials, OPACITY, &[]);

        let points = [[0.25f32, 0.5, 0.], [1., 0., 0.], [0., 1., 0.]].map(|p| p.map(f32::to_bits));
        let mut mesh = Vec::new();
        push_words(&mut mesh, &[0, 3, 1, 3, 0, panel.material as u32]);
        push_words(&mut mesh, points.as_flattened());
        push_words(&mut mesh, &panel.vertices);
        push_words(&mut mesh, &[panel.submaterial]);
        push_words(&mut mesh, points.as_flattened());
        push_words(&mut mesh, &panel.primary);
        push_words(&mut mesh, &[1, 1, 2, 3, 0, 1, 0, 0, 3, 1]);
        push_words(&mut mesh, points.as_flattened());
        push_words(&mut mesh, &panel.second);
        push_words(&mut mesh, &[0; 12]);
        push_words(&mut mesh, &[1]);

        let mut object = Vec::new();
        push_str(&mut object, "round");
        push_str(&mut object, "");
        object.push(1);
        push_tm(&mut object, [0.; 3]);
        push_chunk(&mut object, 16, &mesh);
        let mut list = 1u32.to_le_bytes().to_vec();
        push_chunk(&mut list, 2, &object);
        decode(&gmi(&materials, &list, None))
    }

    #[test]
    fn untextured_faces_may_have_primary_uv_corners_outside_the_buffer() {
        // The edge submaterial, and a plain material, which ignores the face's submaterial.
        for (material, submaterial) in [(0, 1), (1, 7)] {
            let decoded = decode_panel(Panel {
                material,
                submaterial,
                primary: [2, 3, u32::MAX],
                ..PANEL
            })
            .unwrap();
            let mesh = &decoded.model.objects[0];
            assert_eq!(mesh.uv_channels[&1].faces, [[2, 0, 0]]);
            assert_eq!(mesh.faces[0].uv, [[0., 0.], [0.25, 0.5], [0.25, 0.5]]);
            let warnings = &decoded.report.warnings;
            assert!(
                warnings.len() == 1 && warnings[0].contains("round"),
                "{warnings:?}"
            );
        }
        assert!(decode_panel(PANEL).unwrap().report.warnings.is_empty());
    }

    #[test]
    fn other_indices_outside_their_buffer_are_errors() {
        for (material, submaterial) in [
            (0, 0),
            (0, 2),
            (0, 3),
            (0, 4),
            (2, 0),
            (3, 0),
            (4, 0),
            (-1, 1),
        ] {
            let face = Panel {
                material,
                submaterial,
                ..PANEL
            };
            assert!(decode_panel(face).is_ok(), "{material} {submaterial}");
            let face = Panel {
                material,
                submaterial,
                primary: [0, 1, 3],
                ..PANEL
            };
            assert!(decode_panel(face).is_err(), "{material} {submaterial}");
        }
        for face in [
            Panel {
                vertices: [0, 1, 3],
                ..PANEL
            },
            Panel {
                second: [0, 1, 3],
                ..PANEL
            },
        ] {
            assert!(decode_panel(face).is_err());
        }
    }

    #[test]
    fn object_list_ending_at_clean_eof_decodes_with_warning() {
        for declared_length in [None, Some(u32::MAX)] {
            let ok = decode(&gmi_with_object_list(3, declared_length, 1, &[])).unwrap();
            assert_eq!(ok.model.attachments.len(), 1);
            assert!(
                ok.report
                    .warnings
                    .iter()
                    .any(|w| w.contains("declared 3 objects") && w.contains("after 1")),
                "{:?}",
                ok.report.warnings
            );
        }
        // Truncated object list whose declared length extends past EOF must fail.
        assert!(decode(&gmi_with_object_list(3, Some(9999), 1, &[])).is_err());
        assert!(decode(&gmi_with_object_list(1, None, 0, &[])).is_err());
        assert!(decode(&gmi_with_object_list(2, Some(u32::MAX), 1, &[21, 0])).is_err());
    }

    #[test]
    fn yz_swapped_inverted_normals_are_converted() {
        // Two tilted triangles with distinct Y and Z face normals so Y/Z swap is unambiguous.
        let pts = [
            Vec3::new(0., 0., 0.),
            Vec3::new(1., 0., 0.),
            Vec3::new(0., 1., 0.2),
            Vec3::new(0., 0.2, 1.),
        ];
        let tris = [[0usize, 1, 2], [0, 3, 1]];
        let mut words = vec![16u32, 2, 0, 0, pts.len() as u32, tris.len() as u32, 0, 0, 0];
        for v in pts {
            words.extend(v.to_array().map(f32::to_bits));
        }
        for [a, b, c] in tris {
            words.extend([a as u32, b as u32, c as u32, 0]);
        }
        words.push(0); // no additional UV channels
        for [a, b, c] in tris {
            let expected = -(pts[b] - pts[a]).cross(pts[c] - pts[a]).normalize();
            let swapped_fn = Vec3::new(expected.x, expected.z, expected.y);
            let swapped_inv_cn = -swapped_fn;
            words.extend(swapped_fn.to_array().map(f32::to_bits));
            for _ in 0..3 {
                words.extend(swapped_inv_cn.to_array().map(f32::to_bits));
            }
        }
        words.push(1);
        words[2] = ((words.len() - 3) * 4) as u32;
        let bytes = words
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        let mut reader = Reader {
            bytes: &bytes,
            pos: 0,
            context: String::new(),
            report: Default::default(),
            untextured: Default::default(),
        };
        let mesh = reader.mesh("armor".into(), None, Mat4::IDENTITY).unwrap();
        assert!(
            reader
                .report
                .warnings
                .iter()
                .any(|w| w.contains("Y/Z-swapped inverted"))
        );
        for (i, face) in mesh.faces.iter().enumerate() {
            assert_eq!(face.vertices, tris[i]);
            let [a, b, c] = tris[i].map(|j| pts[j]);
            let expected = reflect(-(b - a).cross(c - a)).normalize();
            for n in face.normals {
                assert!(
                    n.abs_diff_eq(expected, 1e-5),
                    "got {n:?}, want {expected:?}"
                );
            }
        }
    }
}
