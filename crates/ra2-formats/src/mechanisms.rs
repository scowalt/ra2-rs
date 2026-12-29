//! RA2 body/constraint/CFZ conventions -> backend-independent articulated rig.
use crate::{
    assembly::{ResolvedComponent, attachment},
    components::ComponentDefinition,
};
use arena_core::{device::*, mechanism::*, robot::*, *};
use std::collections::BTreeMap;
fn numbers(s: &str) -> Vec<f32> {
    s.split([',', ' '])
        .filter_map(|s| s.trim().parse().ok())
        .collect()
}
fn scalar(d: &ComponentDefinition, key: &str) -> f32 {
    d.value(key).parse().unwrap_or(0.0)
}
fn key(s: &str) -> String {
    s.to_ascii_lowercase()
}
fn bounds(points: impl Iterator<Item = Vec3>) -> Option<(Vec3, Vec3)> {
    points.fold(None, |range, p| {
        Some(range.map_or((p, p), |(min, max): (Vec3, Vec3)| (min.min(p), max.max(p))))
    })
}
/// Flames, shots and magnetism leave along the part's own forward axis, from the
/// middle of its front face. A hovercraft engine blows out of its underside.
fn device(
    component: usize,
    kind: DeviceKind,
    model: &Model,
    definition: &ComponentDefinition,
    frame: Mat4,
    body: usize,
) -> Option<RigDevice> {
    let visible = || {
        model
            .objects
            .iter()
            .filter(|o| o.visible)
            .flat_map(|o| o.positions())
    };
    let (min, max) = bounds(visible())?;
    let (low, high) = bounds(visible().filter(|p| p.z > max.z - 0.02))?;
    let mut outlet = if kind == DeviceKind::Hovercraft {
        Vec3::new((min.x + max.x) * 0.5, min.y, (min.z + max.z) * 0.5)
    } else {
        (low + high) * 0.5
    };
    let mut ball = None;
    if kind == DeviceKind::Cannon {
        for body in model
            .all_bodies()
            .into_iter()
            .filter(|b| b.disabled && b.mass > 0.)
        {
            let object = [&body.proxy, &body.name].into_iter().find_map(|name| {
                model
                    .objects
                    .iter()
                    .find(|o| o.name.eq_ignore_ascii_case(name))
            });
            if let Some((min, max)) = object.and_then(|o| bounds(o.positions())) {
                outlet = (min + max) * 0.5;
                ball = Some(Ball {
                    radius: ((max - min).max_element() * 0.5).clamp(0.02, 0.5),
                    mass: body.mass,
                });
                break;
            }
        }
    }
    let number = |key| scalar(definition, key);
    Some(RigDevice {
        component,
        body,
        kind,
        outlet: frame.transform_point3(outlet),
        axis: frame.transform_vector3(Vec3::Z).normalize_or(Vec3::Z),
        up: frame.transform_vector3(Vec3::Y).normalize_or(Vec3::Y),
        depth: (outlet.z - (min.z + max.z) * 0.5).max(0.),
        half_face: (high.y - low.y) * 0.5,
        electricity: (-number("elecmaxinoutrate")).max(0.),
        air: (-number("airmaxinoutrate")).max(0.),
        power: number("power").max(0.),
        ball,
    })
}

/// Whether a body of a component weighs anything in a match. The original counts every body in
/// the Workshop, but drops the ground sensor of a wheel and a SmartZone in the arena.
pub fn weighs(class: &str, body: &Body) -> bool {
    !(body.disabled && matches!(class, "Wheel" | "SmartZone"))
}

/// The drive normal starts as up (507a77) and follows the shape named by
/// `passthru` (507e45). Only types 3 and 6 register the proxy name (4afda4).
pub fn wheel_contact<'a>(model: &'a Model, definition: &ComponentDefinition) -> Option<&'a Body> {
    let name = definition.value("passthru");
    if name.is_empty() {
        return None;
    }
    model
        .all_bodies()
        .into_iter()
        .filter(|b| !b.disabled)
        .find(|b| {
            name == match b.geometry {
                CollisionGeometry::TriangleMeshProxy | CollisionGeometry::Other(6) => &b.proxy,
                _ => &b.name,
            }
        })
}

fn contact_points_down(model: &Model, definition: &ComponentDefinition) -> bool {
    wheel_contact(model, definition).is_some_and(|b| {
        matches!(
            b.geometry,
            CollisionGeometry::Box | CollisionGeometry::Other(6)
        )
    })
}

/// A chassis has no authored body, so it keeps the default of the original (51faae).
const HULL_FRICTION: f32 = 0.5;

pub fn build(
    robot: &RobotDefinition,
    assembly: &RobotAssembly,
    models: &[ResolvedComponent],
    definitions: &[ComponentDefinition],
) -> Result<Rig, String> {
    if models.len() != robot.components.len() || definitions.len() != models.len() {
        return Err("Rig component count mismatch".into());
    }
    let mut rig = Rig {
        bodies: vec![RigBody {
            name: "Chassis".into(),
            frame: Mat4::IDENTITY,
            mass: assembly.parts[0].mass,
            friction: HULL_FRICTION,
        }],
        objects: vec![vec![]; models.len()],
        component_bodies: vec![0; models.len()],
        attachment_bodies: vec![vec![]; models.len()],
        ..Default::default()
    };
    let mut owners: Vec<Option<BTreeMap<String, usize>>> = vec![None; models.len()];
    let mut visiting = vec![false; models.len()];
    #[allow(clippy::too_many_arguments)]
    fn component(
        i: usize,
        robot: &RobotDefinition,
        assembly: &RobotAssembly,
        models: &[ResolvedComponent],
        defs: &[ComponentDefinition],
        rig: &mut Rig,
        owners: &mut [Option<BTreeMap<String, usize>>],
        visiting: &mut [bool],
    ) -> Result<(), String> {
        if owners[i].is_some() {
            return Ok(());
        }
        if visiting[i] {
            return Err("Cyclic rig".into());
        }
        visiting[i] = true;
        let model = &models[i].model;
        let definition = &defs[i];
        let part = &assembly.parts[i];
        let base = if i == 0 {
            0
        } else {
            let p = robot.components[i].parent.ok_or("Detached part")?;
            component(p, robot, assembly, models, defs, rig, owners, visiting)?;
            let socket = attachment(&models[p].model, robot.components[i].parent_mount);
            let host = socket
                .and_then(|a| a.properties.get("host"))
                .cloned()
                .unwrap_or_else(|| {
                    if socket
                        .and_then(|a| a.properties.get("attach"))
                        .is_some_and(|s| {
                            s.split(',')
                                .any(|kind| kind.trim().to_ascii_lowercase().ends_with("_m"))
                        })
                    {
                        defs[p].value("attaching").to_string()
                    } else {
                        String::new()
                    }
                });
            owners[p]
                .as_ref()
                .and_then(|m| m.get(&key(&host)))
                .copied()
                .unwrap_or_else(|| owners[p].as_ref().unwrap()[""])
        };
        let mut map = BTreeMap::from([(String::new(), base)]);
        rig.component_bodies[i] = base;
        let mut source_joints = model.joints.clone();
        let prism = definition
            .value("prismatic")
            .split(',')
            .map(str::trim)
            .collect::<Vec<_>>();
        if prism.len() >= 8 {
            let axis = Vec3::new(
                prism[2].parse().unwrap_or(0.0),
                prism[3].parse().unwrap_or(0.0),
                -prism[4].parse::<f32>().unwrap_or(1.0),
            );
            // Native pistons extend towards their male connector, opposite the authored slider axis.
            let limits = [
                -prism[7].parse::<f32>().unwrap_or(0.2),
                -prism[6].parse::<f32>().unwrap_or(-1.0),
            ];
            source_joints.push(ModelJoint {
                name: "Prismatic".into(),
                bodies: [prism[0].into(), prism[1].into()],
                pivot: Vec3::ZERO,
                axis: -axis,
                kind: JointKind::Slider { limits },
            });
        }
        let master = key(definition.value("master"));
        if !master.is_empty() {
            map.insert(master.clone(), base);
        }
        if let Some(first) = source_joints.first() {
            map.entry(key(&first.bodies[0])).or_insert(base);
        }
        let power = numbers(definition.value("power"));
        let kind = match robot.components[i].class.as_str() {
            "SpinMotor" => ActuatorKind::Spin,
            "ServoMotor" => ActuatorKind::Servo,
            "BurstMotor" => ActuatorKind::Burst,
            "ServoPiston" => ActuatorKind::Piston,
            "BurstPiston" => ActuatorKind::BurstPiston,
            "Steering" => ActuatorKind::Steering,
            _ => ActuatorKind::Passive,
        };
        let mut pending = source_joints.iter().collect::<Vec<_>>();
        while !pending.is_empty() {
            let before = pending.len();
            pending.retain(|j| {
                let Some(&parent) = map.get(&key(&j.bodies[0])) else {
                    return true;
                };
                if map.contains_key(&key(&j.bodies[1])) {
                    return false;
                }
                let child = rig.bodies.len();
                let anchor = part.transform.transform_point3(j.pivot);
                let output = model
                    .all_bodies()
                    .into_iter()
                    .find(|b| b.name.eq_ignore_ascii_case(&j.bodies[1]));
                // 4b059d copies the friction from the model. Attaching a wheel or
                // a weapon to this body later does not change it.
                let friction = output.map_or(HULL_FRICTION, |b| b.friction);
                rig.bodies.push(RigBody {
                    name: format!("{} / {}", i, j.bodies[1]),
                    frame: Mat4::from_translation(anchor),
                    mass: 0.0,
                    friction,
                });
                map.insert(key(&j.bodies[1]), child);
                let limits = match j.kind {
                    JointKind::Hinge {
                        limited: true,
                        limits,
                        ..
                    }
                    | JointKind::Slider { limits } => Some(limits),
                    _ => None,
                };
                let settings = &robot.components[i].settings;
                let start = settings
                    .get("start_angle")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.0);
                let stop = settings
                    .get("stop_angle")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or_else(|| limits.map_or(std::f32::consts::PI, |l| l[1]));
                let burst = numbers(definition.value("burst"));
                // Clockwise is defined at the output connector. Shipped motors
                // use opposite GMF hinge windings (e.g. Z-Tek versus Red Bird).
                let mut axis = j.axis;
                if kind == ActuatorKind::Spin
                    && let Some(socket) = model.attachments.iter().find(|a| {
                        a.properties
                            .get("attach")
                            .is_some_and(|t| t.to_ascii_lowercase().ends_with("_m"))
                    })
                    && axis.dot(socket.transform.z_axis.truncate()) < 0.
                {
                    axis = -axis;
                }
                let mut spec = RigJoint {
                    component: i,
                    parent,
                    child,
                    anchor,
                    axis: part.transform.transform_vector3(axis).normalize_or_zero(),
                    child_rotation: (part.transform
                        * output.map_or(Mat4::IDENTITY, |b| b.transform))
                    .to_scale_rotation_translation()
                    .1
                    .normalize(),
                    kind,
                    motion: j.kind.clone(),
                    limits,
                    speed: if kind == ActuatorKind::Burst {
                        burst.get(1).copied().unwrap_or(40.0)
                    } else {
                        power.first().copied().unwrap_or(12.0)
                    },
                    return_speed: power.first().copied().unwrap_or(5.0),
                    force: power.get(1).copied().unwrap_or(40.0),
                    burst_force: burst
                        .get(2)
                        .copied()
                        .or_else(|| power.get(1).copied())
                        .unwrap_or(40.0),
                    electricity: (-scalar(definition, "elecmaxinoutrate")).max(0.0),
                    air: (-scalar(definition, "airmaxinoutrate")).max(0.0),
                    start,
                    stop,
                };
                if kind == ActuatorKind::Steering {
                    // A car wheel has two independent hinges: steering knuckle,
                    // then rolling hub. A single two-axis Euler motor couples
                    // yaw to wheel revolutions and can launch the whole robot.
                    let knuckle = rig.bodies.len();
                    rig.bodies.push(RigBody {
                        name: format!("{} / {} steering knuckle", i, j.bodies[1]),
                        frame: Mat4::from_translation(anchor),
                        mass: 0.0,
                        friction,
                    });
                    let local_axis = if let JointKind::Ragdoll { parameters } = &j.kind {
                        Vec3::new(parameters[0], parameters[1], parameters[2]).normalize_or(Vec3::Y)
                    } else {
                        Vec3::Y
                    };
                    let mut pivot = spec.clone();
                    pivot.child = knuckle;
                    pivot.axis = part.transform.transform_vector3(local_axis).normalize();
                    pivot.child_rotation = Quat::IDENTITY;
                    pivot.start = 0.;
                    pivot.stop = 0.6;
                    pivot.limits = Some([-0.6, 0.6]);
                    pivot.motion = JointKind::Hinge {
                        limited: true,
                        friction: 0.,
                        limits: [-0.6, 0.6],
                    };
                    pivot.electricity *= 0.1;
                    rig.joints.push(pivot);
                    spec.parent = knuckle;
                    spec.kind = ActuatorKind::Spin;
                    // Steering has a single power value for the rolling hub.
                    // Its knuckle keeps the separate steering torque above.
                    spec.force = power.first().copied().unwrap_or(spec.force);
                    spec.limits = None;
                    spec.motion = JointKind::Hinge {
                        limited: false,
                        friction: 0.,
                        limits: [0., 0.],
                    };
                    spec.electricity *= 0.9;
                }
                rig.joints.push(spec);
                false
            });
            if pending.len() == before {
                return Err(format!(
                    "Unresolved body constraints in {}",
                    robot.components[i].definition
                ));
            }
        }
        // Body groups own their proxies and display nodes; child objects inherit that ownership.
        for body in model.all_bodies() {
            let group = map.get(&key(&body.name)).copied().unwrap_or(base);
            map.insert(key(&body.name), group);
            for name in [&body.proxy, &body.display_proxy] {
                if !name.is_empty() {
                    map.insert(key(name), group);
                }
            }
            if i > 0 && weighs(&robot.components[i].class, body) {
                rig.bodies[group].mass += body.mass;
            }
        }
        for _ in 0..model.objects.len() {
            let mut changed = false;
            for o in &model.objects {
                if !map.contains_key(&key(&o.name))
                    && let Some(g) = o.parent.as_ref().and_then(|p| map.get(&key(p))).copied()
                {
                    map.insert(key(&o.name), g);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        rig.objects[i] = model
            .objects
            .iter()
            .map(|o| map.get(&key(&o.name)).copied().unwrap_or(base))
            .collect();
        rig.attachment_bodies[i] = model
            .attachments
            .iter()
            .map(|a| {
                let host = a
                    .properties
                    .get("host")
                    .map(String::as_str)
                    .unwrap_or_else(|| {
                        if a.properties
                            .get("attach")
                            .is_some_and(|s| s.to_ascii_lowercase().ends_with("_m"))
                        {
                            definition.value("attaching")
                        } else {
                            ""
                        }
                    });
                map.get(&key(host)).copied().unwrap_or(base)
            })
            .collect();
        owners[i] = Some(map);
        visiting[i] = false;
        Ok(())
    }
    for i in 0..models.len() {
        component(
            i,
            robot,
            assembly,
            models,
            definitions,
            &mut rig,
            &mut owners,
            &mut visiting,
        )?;
        let d = &definitions[i];
        rig.electrical.capacity += scalar(d, "electotal").max(0.0);
        rig.electrical.max_rate += scalar(d, "elecmaxinoutrate").max(0.0);
        rig.pneumatic.capacity += scalar(d, "airtotal").max(0.0);
        rig.pneumatic.max_rate += scalar(d, "airmaxinoutrate").max(0.0);
        if robot.components[i].class == "Wheel" && contact_points_down(&models[i].model, d) {
            rig.reversed_wheels.push(i);
        }
        rig.control_board |= robot.components[i].class == "ControlBoard";
        if let Some(kind) = DeviceKind::of(&robot.components[i].class) {
            let body = rig.component_bodies[i];
            let frame = rig.bodies[body].frame.inverse() * assembly.parts[i].transform;
            rig.devices
                .extend(device(i, kind, &models[i].model, d, frame, body));
        }
    }
    // Split existing hub/wheel mass across the two hinge bodies. A nearly
    // massless knuckle makes an impulse solver ill-conditioned; preserve the
    // total original assembly mass instead of adding artificial ballast.
    for pivot in rig
        .joints
        .iter()
        .filter(|j| j.kind == ActuatorKind::Steering)
    {
        if let Some(hub) = rig
            .joints
            .iter()
            .find(|j| j.parent == pivot.child && j.kind == ActuatorKind::Spin)
        {
            let mass = rig.bodies[hub.child].mass * 0.25;
            rig.bodies[pivot.child].mass = mass;
            rig.bodies[hub.child].mass -= mass;
        }
    }
    rig.electrical.refill();
    rig.pneumatic.refill();
    Ok(rig)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cube(name: &str, visible: bool, min: Vec3, max: Vec3) -> Object {
        Object {
            name: name.into(),
            visible,
            double_sided: false,
            parent: None,
            transform: Mat4::IDENTITY,
            vertices: (0..8)
                .map(|i| {
                    Vec3::from_array(std::array::from_fn(|a| {
                        let corner = if i & (1 << a) == 0 { min } else { max };
                        corner[a]
                    }))
                })
                .collect(),
            faces: vec![],
            material: 0,
            uv_channels: Default::default(),
            colors: None,
        }
    }
    fn body(name: &str, mass: f32, disabled: bool) -> Body {
        Body {
            name: name.into(),
            transform: Mat4::IDENTITY,
            mass,
            geometry: CollisionGeometry::Convex,
            proxy: String::new(),
            display_proxy: String::new(),
            use_display_proxy: false,
            disabled,
            initially_sleeping: false,
            friction: 0.,
            restitution: 0.,
            children: vec![],
        }
    }
    fn part(ball: bool) -> Model {
        let mut model = Model {
            objects: vec![
                cube("base", true, Vec3::splat(-0.2), Vec3::splat(0.2)),
                // A narrow barrel above the base reaches further forward.
                cube(
                    "tube",
                    true,
                    Vec3::new(-0.05, 0.2, 0.),
                    Vec3::new(0.05, 0.3, 0.8),
                ),
            ],
            bodies: vec![body("base", 10., false)],
            ..Default::default()
        };
        if ball {
            let (min, max) = (Vec3::new(-0.1, 0.15, 0.8), Vec3::new(0.1, 0.35, 1.));
            model.objects.push(cube("ball", false, min, max));
            model.bodies.push(body("ball", 25., true));
        }
        model
    }
    fn wheel_rig(geometry: CollisionGeometry, disabled: bool, passthru: &str) -> Rig {
        let mut robot = editor::Workshop::new().robot;
        robot.components.push(RobotComponent {
            parent: Some(0),
            class: "Wheel".into(),
            ..robot.components[0].clone()
        });
        let wheel = Body {
            geometry,
            proxy: "hull".into(),
            ..body("wheel", 5., disabled)
        };
        let sensor = Body {
            geometry: CollisionGeometry::Box,
            ..body("wheel_traction", 1., true)
        };
        let model = Model {
            bodies: vec![body("group", 0., false), wheel, sensor],
            ..Default::default()
        };
        let part = |component| AssemblyPart {
            component,
            model: String::new(),
            transform: Mat4::IDENTITY,
            mass: 5.,
            visible: true,
        };
        let assembly = RobotAssembly {
            name: String::new(),
            parts: vec![part(0), part(1)],
            mass: 10.,
            bounds: (Vec3::ZERO, Vec3::ZERO),
        };
        let models = [Model::default(), model].map(|model| ResolvedComponent {
            key: String::new(),
            model: model.into(),
            hidden: false,
        });
        let definitions = ["", &format!("passthru = {passthru}")].map(ComponentDefinition::parse);
        build(&robot, &assembly, &models, &definitions).unwrap()
    }
    #[test]
    fn a_wheel_is_reversed_by_the_collision_type_that_passthru_names() {
        use CollisionGeometry::*;
        for (geometry, passthru, sign) in [
            (Other(0), "wheel", 1.),
            (Convex, "wheel", 1.),
            (TriangleMesh, "wheel", 1.),
            (ConvexProxy, "wheel", 1.),
            (Box, "wheel", -1.),
            (TriangleMeshProxy, "hull", 1.),
            (Other(6), "hull", -1.),
            // A name that no collision shape has leaves the vector up.
            (Box, "hull", 1.),
            (Other(6), "wheel", 1.),
            (Box, "absent", 1.),
            (Other(6), "absent", 1.),
            (Box, "", 1.),
            (Box, "wheel_traction", 1.),
        ] {
            let rig = wheel_rig(geometry.clone(), false, passthru);
            assert_eq!(rig.drive_sign(1), sign, "{geometry:?} {passthru:?}");
            assert_eq!(rig.drive_sign(0), 1.);
        }
        assert_eq!(wheel_rig(Box, true, "wheel").drive_sign(1), 1.);
    }
    #[test]
    fn devices_get_their_outlet_ball_and_rates_from_the_model_and_definition() {
        let d =
            ComponentDefinition::parse("power = 14\nairmaxinoutrate = -100\nelecmaxinoutrate = 50");
        let turn =
            Mat4::from_rotation_translation(Quat::from_rotation_y(std::f32::consts::PI), Vec3::X);
        let flame = device(3, DeviceKind::Flamethrower, &part(false), &d, turn, 2).unwrap();
        assert!(flame.outlet.abs_diff_eq(Vec3::new(1., 0.25, -0.8), 1e-5));
        assert!(flame.axis.abs_diff_eq(Vec3::NEG_Z, 1e-5));
        assert_eq!((flame.component, flame.body), (3, 2));
        assert_eq!((flame.air, flame.electricity, flame.power), (100., 0., 14.));
        assert_eq!(flame.ball, None);
        assert!((flame.half_face - 0.05).abs() < 1e-5);
        let cannon = |m: &Model| device(3, DeviceKind::Cannon, m, &d, Mat4::IDENTITY, 0).unwrap();
        let armed = cannon(&part(true));
        assert!(armed.outlet.abs_diff_eq(Vec3::new(0., 0.25, 0.9), 1e-5));
        assert!((armed.depth - 0.6).abs() < 1e-5);
        let ball = armed.ball.unwrap();
        assert!((ball.radius - 0.1).abs() < 1e-5 && ball.mass == 25.);
        assert_eq!(
            cannon(&part(false)).ball,
            None,
            "a sound chip shoots nothing"
        );
        let engine = device(
            3,
            DeviceKind::Hovercraft,
            &part(false),
            &d,
            Mat4::IDENTITY,
            0,
        );
        assert_eq!(engine.unwrap().outlet.y, -0.2);
        let empty = Model::default();
        assert!(device(3, DeviceKind::Magnet, &empty, &d, Mat4::IDENTITY, 0).is_none());
    }
}
