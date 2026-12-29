//! Freeze a native articulated robot in its configured initial pose.
//! Authored mounting frames and saved BOT data are never modified. Consumers use
//! the same posed models for rendering, picking, bounds and rigid collision.
use crate::{
    assembly::{self, ResolvedComponent},
    components::ComponentDefinition,
    mechanisms,
};
use arena_core::{
    mechanism::{ActuatorKind, Rig},
    robot::{RobotAssembly, RobotDefinition},
    *,
};
use std::sync::Arc;

pub struct FrozenRobot {
    pub assembly: RobotAssembly,
    pub models: Vec<ResolvedComponent>,
}

fn raw_meshes_overlap(a: &Object, b: &Object) -> bool {
    let bounds = |o: &Object| {
        o.vertices
            .iter()
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(min, max), &p| {
                (min.min(p), max.max(p))
            })
    };
    let (a_min, a_max) = bounds(a);
    let (b_min, b_max) = bounds(b);
    a_min.max(b_min).cmplt(a_max.min(b_max)).all()
}

/// Metres by which two meshes must lie closer without their transforms to count as baked.
const BAKED_MARGIN: f32 = 0.05;

/// Some fan exporters write the display mesh and the collision mesh in the body's own coordinates
/// but keep the transforms of the editor's nodes. Applying those pulls the two apart, and the
/// robot rests on a shape nobody can see (Storm II's side panels). Such a part is recognised by its
/// two meshes, which lie on top of each other only without the transforms.
fn seat_baked_meshes(model: &Model) -> Option<Model> {
    let gap = |a: &mut dyn Iterator<Item = Vec3>, b: &mut dyn Iterator<Item = Vec3>| {
        let bounds = |points: &mut dyn Iterator<Item = Vec3>| {
            points.fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(min, max), p| {
                (min.min(p), max.max(p))
            })
        };
        let (a_min, a_max) = bounds(a);
        let (b_min, b_max) = bounds(b);
        a_min.distance(b_min) + a_max.distance(b_max)
    };
    let mut seated: Option<Model> = None;
    for body in model.all_bodies() {
        let index = |name: &str| {
            let named = |o: &Object| o.name.eq_ignore_ascii_case(name);
            model.objects.iter().position(named)
        };
        let (Some(display), Some(proxy)) = (index(&body.name), index(&body.proxy)) else {
            continue;
        };
        let (a, b) = (&model.objects[display], &model.objects[proxy]);
        let raw = gap(
            &mut a.vertices.iter().copied(),
            &mut b.vertices.iter().copied(),
        );
        let placed = gap(&mut a.positions(), &mut b.positions());
        if raw + BAKED_MARGIN < placed {
            let objects = &mut seated.get_or_insert_with(|| model.clone()).objects;
            objects[display].transform = body.transform;
            objects[proxy].transform = body.transform;
        }
    }
    seated
}

fn bind_local_hinge_outputs(model: &Model, master: &str) -> Option<Model> {
    // A hinge output can have a body-local mesh but sockets exported in
    // model space. Keep their offsets from the output origin when seating
    // the local mesh at the joint. Model-space meshes already carry a TM.
    let mut bound = None;
    for joint in &model.joints {
        let name = &joint.bodies[1];
        if !matches!(joint.kind, JointKind::Hinge { .. })
            || !joint.bodies[0].eq_ignore_ascii_case(master)
        {
            continue;
        }
        let Some(body_index) = model
            .bodies
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        let Some(index) = model
            .objects
            .iter()
            .position(|o| o.name.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        let body = &model.bodies[body_index];
        let origin = body.transform.w_axis.truncate();
        let hosted = |a: &Attachment| {
            a.properties
                .get("host")
                .is_some_and(|h| h.eq_ignore_ascii_case(name))
        };
        if origin == Vec3::ZERO
            || body.transform != Mat4::from_translation(origin)
            || model.objects[index].transform != Mat4::IDENTITY
            || !model.attachments.iter().any(hosted)
        {
            continue;
        }
        let result = bound.get_or_insert_with(|| model.clone());
        result.bodies[body_index].transform = Mat4::from_translation(joint.pivot);
        result.objects[index].transform = result.bodies[body_index].transform;
        for socket in result.attachments.iter_mut().filter(|a| hosted(a)) {
            socket.transform.w_axis += (joint.pivot - origin).extend(0.);
        }
    }
    bound
}

/// Apply the `mass` line of a definition, if it has one.
///
/// As in the original (45d1e6, 520a40), it replaces the weight of the master body, or of the
/// first one if no body has that name. The body's parts keep their shares, and a body without
/// weight stays so.
pub fn weigh(model: &Model, definition: &ComponentDefinition) -> Option<Model> {
    fn scale(body: &mut Body, factor: f32) {
        body.mass *= factor;
        for child in &mut body.children {
            scale(child, factor);
        }
    }
    let mass = definition.value("mass").parse::<f32>().ok()?;
    let master = model
        .bodies
        .iter()
        .position(|b| b.name.eq_ignore_ascii_case(definition.value("master")))
        .unwrap_or(0);
    let current = model.bodies.get(master)?.total_mass();
    (current > 0.).then(|| {
        let mut model = model.clone();
        scale(&mut model.bodies[master], mass / current);
        model
    })
}

/// Convert display/proxy geometry into the master body's rigid frame. Native
/// component geometry is attached to that body; its export TM is not a second
/// body rotation. Attachment records already describe connector-local frames.
/// Preserve mesh scale and source vertices/UVs. Scene imports do not use this.
pub fn bind_model(model: &Model, definition: &ComponentDefinition) -> Option<Model> {
    let bound = match seat_baked_meshes(model) {
        Some(seated) => bind_to_master(&seated, definition).or(Some(seated)),
        None => bind_to_master(model, definition),
    };
    seat_drawn_meshes(bound.as_ref().unwrap_or(model)).or(bound)
}

/// Seat a body's meshes in the frame of the body when its drawn mesh is anywhere else.
///
/// The original places both meshes there and ignores the transforms of their nodes (4b0073,
/// 4b0650). A body nested in another one keeps its nodes (4aff28).
fn seat_drawn_meshes(model: &Model) -> Option<Model> {
    let mut seated: Option<Model> = None;
    for body in &model.bodies {
        let index = |name: &str| {
            let named = |o: &Object| o.name.eq_ignore_ascii_case(name);
            model.objects.iter().position(named)
        };
        let Some(drawn) = index(&body.name) else {
            continue;
        };
        let transform = model.objects[drawn].transform;
        if transform.abs_diff_eq(body.transform, 0.00001) {
            continue;
        }
        let objects = &mut seated.get_or_insert_with(|| model.clone()).objects;
        for mesh in [Some(drawn), index(&body.proxy)].into_iter().flatten() {
            objects[mesh].transform = body.transform;
        }
    }
    seated
}

fn bind_to_master(model: &Model, definition: &ComponentDefinition) -> Option<Model> {
    let bodies = model.all_bodies();
    let master = if definition.value("master").is_empty() {
        model
            .joints
            .first()
            .and_then(|j| {
                bodies
                    .iter()
                    .copied()
                    .find(|b| b.name.eq_ignore_ascii_case(&j.bodies[0]))
            })
            .or_else(|| model.bodies.first())
    } else {
        bodies
            .iter()
            .copied()
            .find(|b| b.name.eq_ignore_ascii_case(definition.value("master")))
    }?;
    // Scale belongs to the mesh, not the rigid mounting frame. In particular the
    // shipped long round extender has a non-unit master-node Y scale.
    let (_, rotation, translation) = master.transform.to_scale_rotation_translation();
    let frame = Mat4::from_rotation_translation(rotation.normalize(), translation);
    if frame.abs_diff_eq(Mat4::IDENTITY, 0.00001) {
        // The same export with nodes that differ too little for `seat_baked_meshes` to
        // tell from the meshes alone (e.g. Hypno-Disc's teeth).
        if bodies.len() == 1
            && model.objects.len() == 2
            && master.transform.abs_diff_eq(Mat4::IDENTITY, 0.00001)
            && !master.proxy.is_empty()
            && let (Some(display), Some(proxy)) =
                (model.object(&master.name), model.object(&master.proxy))
            && !display.transform.abs_diff_eq(Mat4::IDENTITY, 0.00001)
            && !proxy.transform.abs_diff_eq(Mat4::IDENTITY, 0.00001)
            && !display.transform.abs_diff_eq(proxy.transform, 0.00001)
            && raw_meshes_overlap(display, proxy)
        {
            let mut result = model.clone();
            for object in &mut result.objects {
                object.transform = Mat4::IDENTITY;
            }
            return Some(result);
        }
        return bind_local_hinge_outputs(model, &master.name);
    }
    let inverse = frame.inverse();
    let mut result = model.clone();
    for object in &mut result.objects {
        object.transform = inverse * object.transform;
    }
    fn bodies_in_frame(bodies: &mut [Body], inverse: Mat4) {
        for body in bodies {
            body.transform = inverse * body.transform;
            bodies_in_frame(&mut body.children, inverse);
        }
    }
    bodies_in_frame(&mut result.bodies, inverse);
    for joint in &mut result.joints {
        joint.pivot = inverse.transform_point3(joint.pivot);
        joint.axis = inverse.transform_vector3(joint.axis).normalize_or_zero();
    }
    Some(result)
}

/// Absolute output orientation used by native hinge setup (525830 / 4808a0).
/// An angular axis is a pseudovector: reflection reverses its X/Y, not its Z.
/// Build the reference in the original coordinates, then reflect the rotation.
pub fn native_hinge_rotation(axis: Vec3, angle: f32) -> Quat {
    let axis = Vec3::new(-axis.x, -axis.y, axis.z).normalize();
    let seed = if axis.x.abs() < 0.57 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let y = axis.cross(seed).normalize();
    let z = -axis;
    let zero = Mat3::from_cols(y.cross(z), y, z);
    let reflection = Mat3::from_diagonal(Vec3::new(1.0, 1.0, -1.0));
    Quat::from_mat3(&(reflection * Mat3::from_axis_angle(axis, angle) * zero * reflection))
        .normalize()
}

pub fn body_frames(rig: &Rig) -> Result<Vec<Mat4>, String> {
    let mut incoming = vec![None; rig.bodies.len()];
    for (i, j) in rig.joints.iter().enumerate() {
        if j.child >= incoming.len() || j.parent >= incoming.len() {
            return Err("Joint body out of range".into());
        }
        if incoming[j.child].replace(i).is_some() {
            return Err("Multiple parent joints for rigid body".into());
        }
    }
    let mut frames = rig.bodies.iter().map(|b| b.frame).collect::<Vec<_>>();
    let mut state = vec![0; frames.len()];
    fn solve(
        i: usize,
        rig: &Rig,
        incoming: &[Option<usize>],
        frames: &mut [Mat4],
        state: &mut [u8],
    ) -> Result<(), String> {
        if state[i] == 2 {
            return Ok(());
        }
        if state[i] == 1 {
            return Err("Cyclic initial-pose joints".into());
        }
        state[i] = 1;
        if let Some(index) = incoming[i] {
            let j = &rig.joints[index];
            solve(j.parent, rig, incoming, frames, state)?;
            let inherited = frames[j.parent] * rig.bodies[j.parent].frame.inverse();
            let delta = if j.kind == ActuatorKind::Burst {
                let anchor = inherited.transform_point3(j.anchor);
                let axis = inherited.transform_vector3(j.axis).normalize();
                // Native setup replaces the output's absolute orientation; it
                // does not add a universal quarter-turn to the exported mesh.
                let rotation = native_hinge_rotation(axis, j.start) * j.child_rotation.inverse();
                Mat4::from_translation(anchor)
                    * Mat4::from_quat(rotation)
                    * Mat4::from_translation(-j.anchor)
            } else {
                inherited
            };
            frames[i] = delta * rig.bodies[i].frame;
        }
        if !frames[i].is_finite() {
            return Err("Nonfinite initial pose".into());
        }
        state[i] = 2;
        Ok(())
    }
    for i in 0..frames.len() {
        solve(i, rig, &incoming, &mut frames, &mut state)?;
    }
    Ok(frames)
}

/// Assembly in the physics engine's unposed frames, its joints and their starting frames.
pub fn initial_pose(
    robot: &RobotDefinition,
    models: &[ResolvedComponent],
    definitions: &[ComponentDefinition],
) -> Result<(RobotAssembly, Rig, Vec<Mat4>), String> {
    let build = |assembly: RobotAssembly| {
        let rig = mechanisms::build(robot, &assembly, models, definitions)?;
        let frames = body_frames(&rig)?;
        Ok((assembly, rig, frames))
    };
    let (assembly, rig, frames) = build(assembly::assemble(robot, models)?)?;
    // The original sets a burst motor's start angle before mounting its children
    // (4deb38, 4465e9). Express their robot-space offsets in the unposed body
    // frame so the starting rotation places them on the robot's axes.
    let needs_offset = |i: usize| {
        let body = rig.component_bodies[i];
        robot.components[i].mounting.position != Vec3::ZERO
            && frames[body] != rig.bodies[body].frame
    };
    if !(1..models.len()).any(needs_offset) {
        return Ok((assembly, rig, frames));
    }
    let adjusted = assembly::assemble_with_mounts(robot, models, |i| {
        let mut mount = robot.components[i].mounting;
        if needs_offset(i) {
            let body = rig.component_bodies[i];
            let unpose = rig.bodies[body].frame * frames[body].inverse();
            mount.position = unpose.transform_vector3(mount.position);
        }
        mount
    })?;
    // Translations move descendant pivots but cannot change the rotations just solved.
    build(adjusted)
}

pub fn freeze(
    robot: &RobotDefinition,
    models: &[ResolvedComponent],
    definitions: &[ComponentDefinition],
) -> Result<FrozenRobot, String> {
    if definitions.len() != models.len() {
        return Err("Pose component/definition count mismatch".into());
    }
    let mut rebound = Vec::with_capacity(models.len());
    let models: Vec<_> = models
        .iter()
        .enumerate()
        .map(|(i, source)| {
            let bound = if i == 0 {
                None
            } else {
                bind_model(&source.model, &definitions[i])
            };
            rebound.push(bound.is_some());
            ResolvedComponent {
                key: source.key.clone(),
                model: bound.map(Arc::new).unwrap_or_else(|| source.model.clone()),
                hidden: source.hidden,
            }
        })
        .collect();
    let models = &models;
    let (mut assembly, rig, frames) = initial_pose(robot, models, definitions)?;
    let deltas: Vec<_> = frames
        .iter()
        .zip(&rig.bodies)
        .map(|(frame, body)| *frame * body.frame.inverse())
        .collect();
    let mut posed = Vec::with_capacity(models.len());
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for (i, source) in models.iter().enumerate() {
        let authored = assembly.parts[i].transform;
        let transform = deltas[rig.component_bodies[i]] * authored;
        let inverse = transform.inverse();
        let mut model = (*source.model).clone();
        let mut changed = rebound[i];
        for (o, &body) in model.objects.iter_mut().zip(&rig.objects[i]) {
            let relative = inverse * deltas[body] * authored;
            if !relative.abs_diff_eq(Mat4::IDENTITY, 0.00001) {
                o.transform = relative * o.transform;
                changed = true;
            }
        }
        for (a, &body) in model.attachments.iter_mut().zip(&rig.attachment_bodies[i]) {
            let relative = inverse * deltas[body] * authored;
            if !relative.abs_diff_eq(Mat4::IDENTITY, 0.00001) {
                a.transform = relative * a.transform;
                changed = true;
            }
        }
        // Collision proxies are model objects and receive exactly the same delta
        // as their owning body. Body frames are not re-used as a second node transform.
        let key = if changed {
            let mut hash = 0xcbf29ce484222325_u64;
            for object in &model.objects {
                for word in object.transform.to_cols_array() {
                    hash = (hash ^ u64::from(word.to_bits())).wrapping_mul(0x100000001b3);
                }
            }
            for attachment in &model.attachments {
                for word in attachment.transform.to_cols_array() {
                    hash = (hash ^ u64::from(word.to_bits())).wrapping_mul(0x100000001b3);
                }
            }
            format!("{}#pose-{hash:016x}", source.key)
        } else {
            source.key.clone()
        };
        if !source.hidden
            && let Some((lo, hi)) =
                assembly::component_bounds(model.objects.iter().filter(|o| o.visible), transform)
        {
            min = min.min(lo);
            max = max.max(hi);
        }
        assembly.parts[i].transform = transform;
        assembly.parts[i].model = key.clone();
        posed.push(ResolvedComponent {
            key,
            model: if changed {
                Arc::new(model)
            } else {
                source.model.clone()
            },
            hidden: source.hidden,
        });
    }
    assembly.bounds = (min, max);
    Ok(FrozenRobot {
        assembly,
        models: posed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absolute_hinge_orientation_matches_original_executable_measurements() {
        // Original 525830 + 4808a0, angle 5.03237, WXYZ float bits. These
        // fixtures include both motor handednesses and all three world axes.
        let fixtures = [
            (Vec3::X, [0x3f32b51f, 0x3de6b432, 0xbf32b51e, 0xbde6b432]),
            (-Vec3::X, [0x3f32b51f, 0xbde6b432, 0x3f32b51e, 0xbde6b432]),
            (Vec3::Y, [0x3ed3f28f, 0x3ed3f28f, 0x3f12c1bf, 0xbf12c1bf]),
            (-Vec3::Y, [0xbed3f28f, 0x3ed3f28f, 0x3f12c1bf, 0x3f12c1bf]),
            (Vec3::Z, [0x80000000, 0x3f15de98, 0x3f4f8ba5, 0x00000000]),
            (-Vec3::Z, [0x3f15de98, 0x00000000, 0x00000000, 0xbf4f8ba5]),
            (
                Vec3::new(0.8, 0.0, 0.6),
                [0xbee20c91, 0xbe11e8f3, 0x3f620c91, 0x3d91e8f3],
            ),
            (
                Vec3::new(0.4, 0.8, 0.4472136),
                [0x3e16a1cd, 0x3f13ff57, 0x3f1fbf32, 0xbf01361c],
            ),
        ];
        for (native_axis, bits) in fixtures {
            let [w, x, y, z] = bits.map(f32::from_bits);
            let expected = Quat::from_xyzw(-x, -y, z, w).normalize();
            let axis = Vec3::new(-native_axis.x, -native_axis.y, native_axis.z);
            let actual = native_hinge_rotation(axis, 5.03237);
            for v in [Vec3::X, Vec3::Y, Vec3::Z] {
                assert!(
                    (actual * v).abs_diff_eq(expected * v, 0.00001),
                    "axis {axis:?}"
                );
            }
        }
    }

    #[test]
    fn only_implausible_mesh_bounds_fall_back_to_drawn_triangles() {
        use arena_core::editor::{Workshop, chassis};

        let mut robot = Workshop::new().robot;
        robot.chassis.bottom = chassis::rectangle(600., 700.);
        robot.chassis.top = robot.chassis.bottom.clone();
        chassis::rebuild(&mut robot.chassis).unwrap();
        let model = robot.chassis.model.as_ref().unwrap();
        let expected = model.bounds().unwrap();
        let bounds = |extra: Vec3, referenced: bool| {
            let mut model = model.clone();
            let mesh = &mut model.objects[0];
            if referenced {
                mesh.faces[0].vertices[0] = mesh.vertices.len();
            }
            mesh.vertices.push(extra);
            let part = ResolvedComponent {
                key: "chassis".into(),
                model: Arc::new(model),
                hidden: false,
            };
            freeze(&robot, &[part], &[ComponentDefinition::parse("")])
                .map(|frozen| frozen.assembly.bounds)
        };
        let outlier = Vec3::Y * 1.12e36;
        assert_eq!(bounds(outlier, false).unwrap(), expected);
        assert!(bounds(outlier, true).unwrap_err().contains("Implausible"));
        assert_eq!(bounds(-Vec3::Y, false).unwrap().0.y, -1.);
    }

    fn model_with_master(frame: Mat4) -> Model {
        let mut model = Model::default();
        model.bodies.push(Body {
            name: "master".into(),
            transform: frame,
            mass: 1.0,
            geometry: CollisionGeometry::Convex,
            proxy: "proxy".into(),
            display_proxy: String::new(),
            use_display_proxy: false,
            disabled: false,
            initially_sleeping: false,
            friction: 0.7,
            restitution: 0.0,
            children: vec![],
        });
        model
    }

    #[test]
    fn hinge_local_mesh_and_hosted_socket_share_the_output_frame() {
        let frame = Mat4::IDENTITY;
        let mut model = model_with_master(frame);

        let origin = Vec3::Z * 3.0;
        let pivot = Vec3::X;
        let mut output = model.bodies[0].clone();
        output.name = "output".into();
        output.proxy.clear();
        output.transform = Mat4::from_translation(origin);
        model.bodies.push(output);
        model.joints.push(ModelJoint {
            name: "joint".into(),
            bodies: ["master".into(), "output".into()],
            pivot,
            axis: Vec3::Z,
            kind: JointKind::Hinge {
                limited: false,
                friction: 0.,
                limits: [0.; 2],
            },
        });
        model.objects.push(Object {
            name: "output".into(),
            visible: true,
            double_sided: false,
            parent: None,
            transform: Mat4::IDENTITY,
            vertices: vec![Vec3::ZERO, Vec3::Y],
            faces: vec![],
            material: 0,
            uv_channels: Default::default(),
            colors: None,
        });
        let offset = Vec3::Y * 0.1;
        model.attachments.push(Attachment {
            name: "connector".into(),
            transform: Mat4::from_translation(origin + offset),
            properties: [("host".into(), "OUTPUT".into())].into(),
        });
        let def = ComponentDefinition::parse("");
        let bound = bind_model(&model, &def).unwrap();
        assert_eq!(bound.objects[0].transform, Mat4::from_translation(pivot));
        assert_eq!(bound.bodies[1].transform, bound.objects[0].transform);
        assert_eq!(
            bound.attachments[0].transform,
            Mat4::from_translation(pivot + offset)
        );
        assert!(bind_model(&bound, &def).is_none());
        model.objects[0].transform = model.bodies[1].transform;
        assert!(bind_model(&model, &def).is_none());
    }

    #[test]
    fn the_mass_line_sets_the_master_body_and_keeps_the_shares_of_its_parts() {
        let body = |name: &str, mass, children| Body {
            name: name.into(),
            mass,
            children,
            ..model_with_master(Mat4::IDENTITY).bodies.remove(0)
        };
        let weigh = |definition: &str, bodies: Vec<Body>| -> Vec<f32> {
            let model = Model {
                bodies,
                ..Default::default()
            };
            let model = weigh(&model, &ComponentDefinition::parse(definition)).unwrap_or(model);
            model.all_bodies().iter().map(|b| b.mass).collect()
        };
        let motor = || vec![body("axle", 9., vec![]), body("Mount", 2., vec![])];
        assert_eq!(weigh("master=mount\nmass = 10", motor()), [9., 10.]);
        assert_eq!(weigh("master=gone\nmass = 10", motor()), [10., 2.]);
        assert_eq!(weigh("mass = 10", motor()), [10., 2.]);
        assert_eq!(weigh("master=mount", motor()), [9., 2.]);
        let wheel = |rim, sensor| {
            let parts = vec![body("sensor", sensor, vec![]), body("rim", rim, vec![])];
            vec![body("group", 0., parts)]
        };
        assert_eq!(weigh("mass = 6", wheel(9., 3.)), [0., 1.5, 4.5]);
        assert_eq!(weigh("mass = 6", wheel(0., 0.)), [0., 0., 0.]);
    }

    #[test]
    fn component_geometry_uses_master_frame_without_changing_connectors_or_source_data() {
        let frame = Mat4::from_rotation_x(0.7) * Mat4::from_translation(Vec3::new(0.2, 0.3, 0.4));
        let mut model = model_with_master(frame);
        for (name, local, origin) in [
            ("master", Mat4::IDENTITY, Vec3::ZERO),
            ("proxy", Mat4::from_translation(Vec3::X), Vec3::X),
        ] {
            model.objects.push(Object {
                name: name.into(),
                visible: true,
                double_sided: false,
                parent: None,
                transform: frame * local,
                vertices: [Vec3::ZERO, Vec3::X, Vec3::Y].map(|v| v - origin).into(),
                faces: vec![],
                material: 0,
                uv_channels: Default::default(),
                colors: None,
            });
        }
        model.attachments.push(Attachment {
            name: "input".into(),
            transform: Mat4::from_translation(Vec3::Z),
            properties: Default::default(),
        });
        let posed = bind_model(&model, &ComponentDefinition::parse("master=master")).unwrap();
        assert!(
            posed.objects[0]
                .transform
                .abs_diff_eq(Mat4::IDENTITY, 0.00001)
        );
        assert!(
            posed.objects[1]
                .transform
                .abs_diff_eq(Mat4::from_translation(Vec3::X), 0.00001)
        );
        assert!(
            posed.attachments[0]
                .transform
                .abs_diff_eq(model.attachments[0].transform, 0.00001)
        );
        assert!(
            posed.bodies[0]
                .transform
                .abs_diff_eq(Mat4::IDENTITY, 0.00001)
        );
        assert_eq!(model.objects[0].transform, frame);
        assert!(bind_model(&posed, &ComponentDefinition::parse("master=master")).is_none());

        let mut baked = model.clone();
        baked.bodies[0].transform = Mat4::IDENTITY;
        for mesh in &mut baked.objects {
            mesh.vertices = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        }
        baked.objects[0].transform = Mat4::from_scale(Vec3::splat(0.55));
        baked.objects[1].transform = Mat4::from_scale(Vec3::splat(1.17));
        let bound = bind_model(&baked, &ComponentDefinition::parse("")).unwrap();
        assert_eq!(bound.bounds(), Some((Vec3::ZERO, Vec3::ONE)));
        assert!(bind_model(&bound, &ComponentDefinition::parse("")).is_none());

        // Two meshes that agree with each other but not with their body (King B's armour).
        baked.objects[0].transform = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        baked.objects[1].transform = baked.objects[0].transform;
        let bound = bind_model(&baked, &ComponentDefinition::parse("")).unwrap();
        assert!(bound.objects.iter().all(|o| o.transform == Mat4::IDENTITY));
        // In a body nested in another one, the original uses the node.
        let mut nested = baked.clone();
        let outer = Body {
            name: "group".into(),
            proxy: String::new(),
            ..nested.bodies[0].clone()
        };
        let inner = std::mem::replace(&mut nested.bodies[0], outer);
        nested.bodies[0].children.push(inner);
        assert!(bind_model(&nested, &ComponentDefinition::parse("")).is_none());

        // Only the collision node moved, in a part with a second body (the TWM3R motor).
        let mut motor = baked.clone();
        motor.bodies.push(Body {
            name: "axle".into(),
            ..motor.bodies[0].clone()
        });
        motor.objects[0].transform = Mat4::IDENTITY;
        motor.objects[1].transform = Mat4::from_translation(Vec3::X * -0.18);
        let bound = bind_model(&motor, &ComponentDefinition::parse("master=master")).unwrap();
        assert_eq!(bound.objects[1].transform, Mat4::IDENTITY);

        // Meshes that meet through their transforms keep them (the stock pole spike).
        let mut pole = motor.clone();
        for v in &mut pole.objects[1].vertices {
            v.x += 0.18;
        }
        assert!(bind_model(&pole, &ComponentDefinition::parse("master=master")).is_none());

        // A stretched export must keep both its actual dimensions and sockets.
        let mut stretched = model.clone();
        stretched.bodies[0].transform = Mat4::from_scale(Vec3::new(1.0, 1.7704918, 1.0));
        stretched.objects[0].transform = stretched.bodies[0].transform;
        stretched.objects[1].transform =
            stretched.bodies[0].transform * Mat4::from_translation(Vec3::X);
        assert!(bind_model(&stretched, &ComponentDefinition::parse("master=master")).is_none());
    }

    #[test]
    fn initial_pose_follows_output_body_and_nested_joints_independent_of_list_order() {
        use arena_core::mechanism::{RigBody, RigJoint};
        let joint = |parent, child, anchor| RigJoint {
            component: 1,
            parent,
            child,
            anchor,
            axis: Vec3::Z,
            child_rotation: Quat::IDENTITY,
            kind: ActuatorKind::Burst,
            motion: JointKind::Hinge {
                limited: false,
                friction: 0.0,
                limits: [-3.0, 3.0],
            },
            limits: None,
            speed: 1.0,
            return_speed: 1.0,
            force: 1.0,
            burst_force: 1.0,
            electricity: 0.0,
            air: 0.0,
            start: 0.0,
            stop: 1.0,
        };
        let rig = Rig {
            bodies: (0..4)
                .map(|i| RigBody {
                    name: i.to_string(),
                    frame: Mat4::IDENTITY,
                    mass: 1.0,
                    friction: 0.3,
                })
                .collect(),
            joints: vec![joint(1, 2, Vec3::X), joint(0, 1, Vec3::ZERO)],
            ..Default::default()
        };
        let frames = body_frames(&rig).unwrap();
        assert!(frames[1].is_finite());
        assert!(
            frames[2]
                .transform_point3(Vec3::X)
                .abs_diff_eq(frames[1].transform_point3(Vec3::X), 0.00001)
        );
        assert_eq!(frames[0], Mat4::IDENTITY);
        assert_eq!(frames[3], Mat4::IDENTITY);
    }
}
