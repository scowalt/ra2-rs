//! Read-only declarations from original arena scripts. No Python runtime/eval.
use arena_core::{
    Vec2, Vec3,
    camera::{self, ArenaCameras, StaticCamera, WatchCamera},
    match_rules::Mode,
    route::{Detour, Edge, Pov, Routes},
};
use std::{collections::BTreeMap, path::Path};
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum HazardKind {
    Spikes,
    Saw,
    PitSlider,
    Hammer,
    HellRaiser,
    Smasher,
    TrapDoor,
    Flame,
    Electricity,
    Rotator,
}
#[derive(Clone, Debug)]
pub(crate) struct Slider {
    pub name: String,
    pub parent: String,
    pub child: String,
    pub axis: Vec3,
    pub limits: [f32; 2],
}
#[derive(Clone, Debug)]
pub(crate) struct Hazard {
    pub key: String,
    pub kind: HazardKind,
    pub joints: Vec<String>,
    pub zones: Vec<String>,
    pub buttons: Vec<String>,
    pub power: f32,
    pub delay: f32,
    pub speed: f32,
    pub location: Vec3,
    pub velocity: Vec3,
    pub ray_offset: f32,
}
#[derive(Clone, Debug)]
pub(crate) struct Shadows {
    pub source: Option<Vec3>,
    pub primitive: Option<String>,
    pub receivers: Vec<[Vec3; 3]>,
}
#[derive(Clone, Debug)]
pub(crate) struct Arena {
    pub key: String,
    pub name: String,
    pub model: String,
    pub preview: String,
    pub description: String,
    pub modes: Vec<Mode>,
    pub sliders: Vec<Slider>,
    pub hazards: Vec<Hazard>,
    pub sounds: BTreeMap<String, String>,
    pub ringout_y: Option<f32>,
    pub king_zone: Option<String>,
    pub cameras: ArenaCameras,
    pub shadows: Shadows,
    pub presentation: super::introduction::Introduction,
    pub ambience: Vec<String>,
    /// For the computer robots, with the hazards off and on.
    pub routes: [Routes; 2],
}
#[derive(Clone, Debug)]
pub(crate) struct Call {
    pub name: String,
    pub args: Vec<String>,
    pub line: usize,
}
/// Commas inside tuples and quoted names are retained. Comments are discarded.
pub(crate) fn arguments(text: &str) -> Vec<String> {
    let mut quote = None;
    let mut depth = 0i32;
    let mut start = 0;
    let mut out = vec![];
    for (i, c) in text.char_indices() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(text[start..i].trim().to_string());
                start = i + 1;
            }
            _ => (),
        }
    }
    if !text[start..].trim().is_empty() {
        out.push(text[start..].trim().into());
    }
    out
}
pub(crate) fn quoted(s: &str) -> Option<String> {
    let s = s.trim();
    let q = s.chars().next()?;
    (['\'', '"'].contains(&q) && s.ends_with(q))
        .then(|| s[1..s.len() - 1].replace("\\\\", "/").replace('\\', "/"))
}
pub(crate) fn number(s: &str) -> Result<f32, String> {
    s.trim()
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("Unsupported arena number {s}"))
}
pub(crate) fn vector(s: &str) -> Result<Vec3, String> {
    let fields = arguments(s.trim().trim_start_matches('(').trim_end_matches(')'));
    if fields.len() != 3 {
        return Err(format!("Invalid arena vector {s}"));
    }
    Ok(Vec3::new(
        number(&fields[0])?,
        number(&fields[1])?,
        -number(&fields[2])?,
    ))
}
pub(crate) fn calls(source: &str, needle: &str) -> Vec<Call> {
    let mut out = vec![];
    for (line, raw) in source.lines().enumerate() {
        let text = raw.trim();
        if text.starts_with('#') {
            continue;
        }
        let mut remaining = text;
        let mut base = 0;
        while let Some(i) = remaining.find(&format!("{needle}(")) {
            let start = base + i + needle.len() + 1;
            let mut depth = 1;
            let mut quote = None;
            let mut end = None;
            for (offset, c) in text[start..].char_indices() {
                if let Some(q) = quote {
                    if c == q {
                        quote = None;
                    }
                    continue;
                }
                match c {
                    '\'' | '"' => quote = Some(c),
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(start + offset);
                            break;
                        }
                    }
                    _ => (),
                }
            }
            let Some(end) = end else {
                break;
            };
            out.push(Call {
                name: needle.into(),
                args: arguments(&text[start..end]),
                line,
            });
            base = end + 1;
            remaining = &text[base..];
        }
    }
    out
}
fn value(source: &str, name: &str) -> Option<String> {
    source
        .lines()
        .filter_map(|line| {
            let (a, b) = line.trim().split_once('=')?;
            (a.trim() == name).then(|| b.trim().to_string())
        })
        .last()
}
/// Camera declarations multiply and divide literals, `math.pi` and a local scale such as `fov`.
fn expression(source: &str, text: &str) -> Result<f32, String> {
    let mut result = 1.;
    let mut divide = false;
    let mut rest = text;
    loop {
        let end = rest.find(['*', '/']).unwrap_or(rest.len());
        let factor = match rest[..end].trim() {
            "math.pi" => std::f32::consts::PI,
            name if name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') => number(
                &value(source, name).ok_or_else(|| format!("Unknown arena variable {name}"))?,
            )?,
            literal => number(literal)?,
        };
        if divide {
            result /= factor;
        } else {
            result *= factor;
        }
        if end == rest.len() {
            break;
        }
        divide = rest.as_bytes()[end] == b'/';
        rest = &rest[end + 1..];
    }
    Some(result)
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("Unsupported arena number {text}"))
}
fn tuple<const N: usize>(source: &str, text: &str) -> Result<[f32; N], String> {
    let text = text.trim();
    let fields = text
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .map(arguments)
        .ok_or_else(|| format!("Invalid arena tuple {text}"))?
        .iter()
        .map(|s| expression(source, s))
        .collect::<Result<Vec<_>, _>>()?;
    fields
        .try_into()
        .map_err(|_| format!("Invalid arena tuple {text}"))
}
fn static_camera(source: &str, args: &[String]) -> Result<StaticCamera, String> {
    let [name, position, rotation, fov] = args else {
        return Err("Expected four static camera arguments".into());
    };
    let [x, y, z] = tuple(source, position)?;
    let [pitch, yaw] = tuple(source, rotation)?;
    Ok(StaticCamera {
        name: quoted(name).ok_or("Static camera has no name")?,
        position: Vec3::new(x, y, -z),
        rotation: camera::rotation(pitch, yaw),
        fov: lens(expression(source, fov)?)?,
    })
}
fn watch_camera(source: &str, args: &[String]) -> Result<WatchCamera, String> {
    let [name, position, range] = args else {
        return Err("Expected three watch camera arguments".into());
    };
    let [x, y, z] = tuple(source, position)?;
    let [near, far, near_fov, far_fov] = tuple(source, range)?;
    if near >= far {
        return Err(format!("Invalid watch camera range {range}"));
    }
    Ok(WatchCamera {
        name: quoted(name).ok_or("Watch camera has no name")?,
        position: Vec3::new(x, y, -z),
        distance: [near, far],
        fov: [lens(near_fov)?, lens(far_fov)?],
    })
}
fn lens(value: f32) -> Result<f32, String> {
    let fov = camera::field_of_view(value);
    (fov > 0. && fov < std::f32::consts::PI)
        .then_some(fov)
        .ok_or_else(|| format!("Invalid camera field of view {value}"))
}
fn valid_calls<T>(
    key: &str,
    source: &str,
    needle: &str,
    parse: fn(&str, &[String]) -> Result<T, String>,
) -> Vec<T> {
    calls(source, needle)
        .iter()
        .filter_map(|call| {
            parse(source, &call.args)
                .inspect_err(|e| {
                    bevy::log::warn!("Arena {key}, {needle} on line {}: {e}", call.line + 1)
                })
                .ok()
        })
        .collect()
}
fn cameras(key: &str, source: &str) -> ArenaCameras {
    ArenaCameras {
        fixed: valid_calls(key, source, "self.AddStaticCamera", static_camera),
        watch: valid_calls(key, source, "self.AddWatchCamera", watch_camera),
    }
}
fn shadows(key: &str, source: &str) -> Shadows {
    fn point(source: &str, text: &str) -> Result<Vec3, String> {
        let [x, y, z] = tuple(source, text)?;
        Ok(Vec3::new(x, y, -z))
    }
    Shadows {
        source: valid_calls(key, source, "self.SetShadowSource", |source, args| {
            point(source, &format!("({})", args.join(",")))
        })
        .pop(),
        primitive: calls(source, "self.SetShadowPrimitive")
            .last()
            .and_then(|call| quoted(call.args.first()?)),
        receivers: valid_calls(key, source, "self.AddShadowTriangle", |source, args| {
            let [a, b, c] = args else {
                return Err("Expected three corners".into());
            };
            Ok([point(source, a)?, point(source, b)?, point(source, c)?])
        }),
    }
}
pub(crate) fn load(root: &Path) -> Result<Vec<Arena>, String> {
    let mut paths = std::fs::read_dir(root.join("Arenas"))
        .map_err(|e| e.to_string())?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "py"))
        .collect::<Vec<_>>();
    paths.sort();
    let mut result = vec![];
    for path in paths {
        let source = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        if !source.contains("Arenas.register(")
            || value(&source, "in_list").is_some_and(|v| v == "False")
        {
            continue;
        }
        let arena = parse(
            path.file_stem().unwrap().to_string_lossy().as_ref(),
            &source,
        )?;
        if !root.join(&arena.model).is_file() {
            return Err(format!("Missing native arena {}", arena.model));
        }
        result.push(arena);
    }
    result.sort_by_key(|a| (a.key != "box", a.name.clone()));
    if result.is_empty() {
        return Err("No original arena declarations found".into());
    }
    Ok(result)
}
fn parse(key: &str, source: &str) -> Result<Arena, String> {
    let name = value(source, "name")
        .and_then(|v| quoted(&v))
        .ok_or("Arena has no name")?;
    let modes_text = value(source, "game_types").ok_or("Arena has no game types")?;
    let modes = Mode::ALL
        .into_iter()
        .filter(|m| modes_text.contains(m.tag()))
        .collect::<Vec<_>>();
    let mut construction = calls(source, "SuperArena.__init__");
    construction.extend(calls(source, "KingOfHill.__init__"));
    let model = construction
        .iter()
        .find_map(|c| c.args.get(1).and_then(|s| quoted(s)))
        .ok_or("Arena has no model")?;
    let king_zone = construction
        .iter()
        .find_map(|c| c.args.get(2).and_then(|s| quoted(s)));
    let preview = format!(
        "Arenas/{}",
        value(source, "preview")
            .and_then(|v| quoted(&v))
            .ok_or("Arena has no preview")?
    );
    let lines = source.lines().map(str::trim).collect::<Vec<_>>();
    let description = lines
        .windows(2)
        .filter(|p| p[0].starts_with("class "))
        .filter_map(|p| quoted(p[1]))
        .last()
        .unwrap_or_default();
    let ringout_y = lines.iter().find_map(|line| {
        line.split("plus.getLocation(each)[1] <")
            .nth(1)
            .and_then(|s| s.trim().trim_end_matches(':').split_whitespace().next())
            .and_then(|s| number(s).ok())
    });
    let mut sliders = vec![];
    let mut vars = BTreeMap::<String, String>::new();
    let mut hazards = vec![];
    let mut declarations = calls(source, "self.AddPrismatic");
    declarations.extend(calls(source, "self.GetHinge"));
    for kind in [
        "Spikes",
        "Saws",
        "PitSlider",
        "Hammer",
        "HellRaiser",
        "Smasher",
        "TrapDoor",
        "Flame",
        "Electricity",
    ] {
        declarations.extend(calls(source, &format!("Hazards.{kind}")));
    }
    declarations.sort_by_key(|c| c.line);
    for call in declarations {
        let line = lines[call.line];
        let variable = line.split('=').next().unwrap_or("").trim().to_string();
        if call.name == "self.AddPrismatic" {
            if call.args.len() != 8 {
                return Err(format!("Unsupported native slider in {key}: {line}"));
            }
            let name = format!("slider{}", sliders.len());
            sliders.push(Slider {
                name: name.clone(),
                parent: quoted(&call.args[0]).ok_or("Slider parent")?,
                child: quoted(&call.args[1]).ok_or("Slider child")?,
                axis: Vec3::new(
                    number(&call.args[2])?,
                    number(&call.args[3])?,
                    -number(&call.args[4])?,
                )
                .normalize(),
                limits: [number(&call.args[5])?, number(&call.args[6])?],
            });
            vars.insert(variable, name);
        } else if call.name == "self.GetHinge" {
            vars.insert(variable, quoted(&call.args[0]).ok_or("Hinge name")?);
        } else {
            let kind = match call.name.as_str() {
                "Hazards.Spikes" => HazardKind::Spikes,
                "Hazards.Saws" => HazardKind::Saw,
                "Hazards.PitSlider" => HazardKind::PitSlider,
                "Hazards.Hammer" => HazardKind::Hammer,
                "Hazards.HellRaiser" => HazardKind::HellRaiser,
                "Hazards.Smasher" => HazardKind::Smasher,
                "Hazards.TrapDoor" => HazardKind::TrapDoor,
                "Hazards.Flame" => HazardKind::Flame,
                _ => HazardKind::Electricity,
            };
            let mut variable = variable;
            if let Some((base, _)) = line.split_once(".append(") {
                variable = format!(
                    "{}[{}]",
                    base.trim(),
                    hazards
                        .iter()
                        .filter(|h: &&Hazard| h.key.starts_with(base.trim()))
                        .count()
                );
            }
            let joint_count = if kind == HazardKind::Smasher {
                2
            } else if matches!(kind, HazardKind::Flame | HazardKind::Electricity) {
                0
            } else {
                1
            };
            let joints = call
                .args
                .iter()
                .take(joint_count)
                .map(|a| {
                    vars.get(a)
                        .cloned()
                        .ok_or_else(|| format!("Unknown joint variable {a} in {key}"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let location = call
                .args
                .iter()
                .skip(joint_count)
                .find(|s| s.starts_with('('))
                .map_or(Ok(Vec3::ZERO), |s| vector(s))?;
            let velocity = if kind == HazardKind::Flame {
                call.args.get(1).map_or(Ok(Vec3::Y * 7.), |s| vector(s))?
            } else {
                Vec3::ZERO
            };
            hazards.push(Hazard {
                key: variable,
                kind,
                joints,
                zones: vec![],
                buttons: vec![],
                power: if kind == HazardKind::Spikes {
                    number(&call.args[1])?
                } else {
                    2000.
                },
                delay: if kind == HazardKind::PitSlider {
                    number(&call.args[1])?
                } else {
                    0.
                },
                speed: 0.2,
                ray_offset: if kind == HazardKind::Flame {
                    call.args.get(3).map_or(Ok(0.), |s| number(s))?
                } else {
                    0.
                },
                location,
                velocity,
            });
        }
    }
    // Rotating claws call the hinge API directly instead of constructing a Hazard.
    for (var, joint) in &vars {
        if source.contains(&format!("{var}.SetDirection(-100)")) {
            hazards.push(Hazard {
                key: var.clone(),
                kind: HazardKind::Rotator,
                joints: vec![joint.clone()],
                zones: vec![],
                buttons: vec![],
                power: 1000.,
                delay: 0.,
                speed: 2.,
                location: Vec3::ZERO,
                velocity: Vec3::ZERO,
                ray_offset: 0.,
            });
        }
    }
    // Honor per-arena motor overrides (e.g. the Skull's slowly moving grate).
    for hazard in &mut hazards {
        if hazard.kind == HazardKind::PitSlider {
            for call in calls(source, &format!("{}.slider.SetPowerSettings", hazard.key)) {
                if let [speed, force] = call.args.as_slice() {
                    hazard.speed = number(speed)?.abs();
                    hazard.power = number(force)?.abs();
                }
            }
        }
    }
    let ambience = calls(source, "plus.createSound")
        .into_iter()
        .filter_map(|c| {
            let path = quoted(c.args.first()?)?;
            let var = lines[c.line].split('=').next()?.trim();
            (var.starts_with("self.")
                && source.contains(&format!("plus.loopSound({var})"))
                && path.to_lowercase().contains("ambience"))
            .then_some(path)
        })
        .collect();
    let zones = calls(source, "self.RegisterZone")
        .into_iter()
        .filter_map(|c| {
            Some((
                c.args.get(1)?.parse::<u32>().ok()?,
                quoted(c.args.first()?)?,
            ))
        })
        .collect::<BTreeMap<_, _>>();
    let mut id = None;
    let mut in_event = false;
    for line in &lines {
        if line.starts_with("def ") {
            in_event = line.starts_with("def ZoneEvent");
            id = None;
        }
        if !in_event || line.starts_with('#') {
            continue;
        }
        if let Some(s) = line
            .split("id")
            .nth(1)
            .and_then(|s| s.trim_start().strip_prefix("=="))
        {
            id = s
                .trim_start()
                .split(|c: char| !c.is_ascii_digit())
                .next()
                .and_then(|s| s.parse::<u32>().ok());
        }
        for h in &mut hazards {
            if line.contains(&format!("{}.", h.key))
                && let Some(zone) = id.and_then(|id| zones.get(&id))
            {
                let target = if line.contains(".Button()") {
                    &mut h.buttons
                } else {
                    &mut h.zones
                };
                if !target.contains(zone) {
                    target.push(zone.clone());
                }
            }
        }
    }
    for h in &mut hazards {
        if h.key.starts_with("self.teeth[") {
            if let Some(i) = h
                .key
                .split('[')
                .nth(1)
                .and_then(|s| s.trim_end_matches(']').parse::<u32>().ok())
                && let Some(zone) = zones.get(&(i + 1))
            {
                h.zones.push(zone.clone());
            }
        }
    }
    let sounds = calls(source, "self.SetSubMaterialSound")
        .into_iter()
        .filter_map(|c| Some((quoted(c.args.first()?)?, quoted(c.args.get(3)?)?)))
        .collect();
    Ok(Arena {
        key: key.to_lowercase(),
        name,
        model,
        preview,
        description,
        modes,
        sliders,
        hazards,
        sounds,
        ringout_y,
        king_zone,
        cameras: cameras(key, source),
        shadows: shadows(key, source),
        presentation: super::introduction::Introduction::parse(source)?,
        ambience,
        routes: [routes(source, false)?, routes(source, true)?],
    })
}
/// `HazardsOn` draws the arena for the computer robots, partly under `if on:`.
fn routes(source: &str, hazards: bool) -> Result<Routes, String> {
    let mut inside = false;
    let mut branch: Option<(usize, bool)> = None;
    let mut wanted = vec![];
    for line in source.lines() {
        let text = line.trim();
        let depth = line.len() - line.trim_start().len();
        if text.starts_with("def ") {
            inside = text.starts_with("def HazardsOn");
            branch = None;
        } else if !text.is_empty() && !text.starts_with('#') {
            match (text, branch) {
                ("if on:", None) => branch = Some((depth, true)),
                ("else:", Some((at, _))) if at == depth => branch = Some((depth, false)),
                (_, Some((at, _))) if depth <= at => branch = None,
                _ => (),
            }
        }
        wanted.push(inside && branch.is_none_or(|(_, on)| on == hazards));
    }
    let point = |s: &str| tuple::<2>(source, s).map(Vec2::from);
    let wrong = |c: &Call| format!("Unsupported {}({})", c.name, c.args.join(", "));
    let lines = calls(source, "self.AddCollisionLine")
        .iter()
        .filter(|c| wanted[c.line])
        .map(|c| match c.args.as_slice() {
            [a, b] => Ok([point(a)?, point(b)?]),
            _ => Err(wrong(c)),
        })
        .collect::<Result<_, String>>()?;
    let povs = calls(source, "self.AddPOV")
        .iter()
        .filter(|c| wanted[c.line])
        .map(|c| {
            let [id, at, links] = c.args.as_slice() else {
                return Err(wrong(c));
            };
            let links = arguments(links.trim_matches(['(', ')']))
                .iter()
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().parse().map_err(|_| wrong(c)))
                .collect::<Result<_, _>>()?;
            let id = id.trim().parse().map_err(|_| wrong(c))?;
            Ok((
                id,
                Pov {
                    at: point(at)?,
                    links,
                },
            ))
        })
        .collect::<Result<_, String>>()?;
    let detour = match source.contains("def GetPath(") {
        true if source.contains("def OnBridge(") => Detour::Bridge,
        true if source.contains("def InHazard(") => Detour::HillTop,
        true => return Err("Unsupported GetPath".into()),
        false => Detour::None,
    };
    let edge = match source.contains("def DistanceToEdge(") {
        true if source.contains("return (10 - distance,") => Some(Edge::Round(10.)),
        true if source.contains("dist = 10.5 - location[0]") => Some(Edge::Square(10.5)),
        true => return Err("Unsupported DistanceToEdge".into()),
        false => None,
    };
    Ok(Routes {
        lines,
        povs,
        detour,
        edge,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tuples_and_quoted_names_remain_single_arguments() {
        assert_eq!(
            calls("# x(ignored)\nx(\"a,b\", (1,2,3), -0.8)", "x")[0].args,
            ["\"a,b\"", "(1,2,3)", "-0.8"]
        );
    }
    #[test]
    fn camera_declarations_resolve_scales_and_convert_axes() {
        let source = "
        fov = .015
        #self.AddStaticCamera(\"Old\", (1, 1, 1), (0, 0), 1)
        self.AddStaticCamera(\"Top, down\", (1, 48, 3), (math.pi/2.0, 0), fov*40)
        self.AddStaticCamera('Side', (-2, 5, -6), ( 0,-1.5), 45)
        self.AddStaticCamera(\"Broken\", (1, 2, 3), (0, 0), missing*2)
        self.AddWatchCamera(\"Watch\", (-12.1, 7.0, -11.7), (2.0,30.0, 60*fov, fov*25))
        self.AddWatchCamera(\"Backwards\", (0, 0, 0), (30, 2, 1, 1))
";
        let cameras = cameras("test", source);
        let [top, side] = cameras.fixed.as_slice() else {
            panic!("{:?}", cameras.fixed);
        };
        assert_eq!(top.name, "Top, down");
        assert_eq!(top.position, Vec3::new(1., 48., -3.));
        assert!((top.rotation * Vec3::NEG_Z).abs_diff_eq(Vec3::NEG_Y, 1e-6));
        assert!((top.fov - 0.6).abs() < 1e-6);
        assert_eq!(side.position, Vec3::new(-2., 5., 6.));
        assert!((side.rotation * Vec3::NEG_Z).x < -0.99);
        assert!((side.fov - 45_f32.to_radians()).abs() < 1e-6);
        let [watch] = cameras.watch.as_slice() else {
            panic!("{:?}", cameras.watch);
        };
        assert_eq!(watch.name, "Watch");
        assert_eq!(watch.position, Vec3::new(-12.1, 7., 11.7));
        assert_eq!(watch.distance, [2., 30.]);
        assert!((watch.fov[0] - 0.9).abs() < 1e-6 && (watch.fov[1] - 0.375).abs() < 1e-6);
    }
    #[test]
    fn shadow_declarations_resolve_variables_and_convert_axes() {
        let source = "
        floor = 1.15
        self.SetShadowPrimitive('floor_collision')
        #self.SetShadowSource(1, 2, 3)
        self.SetShadowSource(0.653, 6.894, -0.418)
        self.AddShadowTriangle((-5.4e-007,floor,12.5), (0.8, floor, 2), (4,floor,-11))
        self.AddShadowTriangle((1, missing, 2), (0, 0, 0), (1, 1, 1))
";
        let read = shadows("test", source);
        assert_eq!(read.source, Some(Vec3::new(0.653, 6.894, 0.418)));
        assert_eq!(read.primitive.as_deref(), Some("floor_collision"));
        let triangle = [[-5.4e-7, 1.15, -12.5], [0.8, 1.15, -2.], [4., 1.15, 11.]];
        assert_eq!(read.receivers, [triangle.map(Vec3::from)]);
        let spoiled = shadows("test", "self.SetShadowSource(1, 2)");
        assert_eq!(spoiled.source, None);
        assert!(spoiled.receivers.is_empty());
    }
    #[test]
    #[ignore = "requires installed original game"]
    fn every_native_arena_camera_is_read_and_sees_its_arena() {
        let expected: BTreeMap<&str, (&[&str], &[&str])> = [
            (
                "box",
                (&["Static 1", "Static 2", "Static 3"][..], &["Watch 1"][..]),
            ),
            (
                "bridge",
                (
                    &["Static Cam 1", "Static Cam 2"],
                    &["Watch Cam 1", "Watch Cam 2"],
                ),
            ),
            (
                "clawtop",
                (
                    &["Static Cam 1", "Static Cam 2"],
                    &["Watch Cam 1", "Watch Cam 2"],
                ),
            ),
            (
                "compressor",
                (&["Overhead", "Side", "End"], &["Watch 1", "Watch 2"]),
            ),
            ("electric", (&["Overhead", "Side"], &["Watch 1"])),
            (
                "flextop",
                (&["Static 1", "Static Cam 2"], &["Watch 1", "Watch 2"]),
            ),
            (
                "half",
                (
                    &["Overhead", "Side 1", "Side 2"],
                    &["Skybox", "Pole 1", "Pole 2"],
                ),
            ),
            ("hilltop", (&["Overhead", "Side"], &["Side"])),
            (
                "king",
                (
                    &["Static cam 1", "Static cam 2"],
                    &["Watch cam 1", "Watch cam 1"],
                ),
            ),
            // The original repeats one name here and in king.
            (
                "octagon",
                (
                    &["Static Cam 1", "Static Cam 2"],
                    &["Watch Cam 1", "Watch Cam 1"],
                ),
            ),
            (
                "parkinglot",
                (
                    &["Static Cam 1", "Static Cam 2", "Static Cam 3"],
                    &["Watch Cam 1", "Watch Cam 2"],
                ),
            ),
            (
                "skull",
                (
                    &["Static Cam 1", "Static Cam 2"],
                    &["Watch Cam 1", "Watch Cam 2", "Watch Cam 3"],
                ),
            ),
        ]
        .into();
        let arenas = load(&crate::test_assets::game_dir()).unwrap();
        assert_eq!(arenas.len(), expected.len());
        for arena in arenas {
            let (fixed, watch) = expected[arena.key.as_str()];
            let cameras = &arena.cameras;
            assert!(
                cameras
                    .fixed
                    .iter()
                    .map(|c| c.name.as_str())
                    .eq(fixed.iter().copied()),
                "{}",
                arena.key
            );
            assert!(
                cameras
                    .watch
                    .iter()
                    .map(|c| c.name.as_str())
                    .eq(watch.iter().copied()),
                "{}",
                arena.key
            );
            for c in &cameras.fixed {
                // Floors differ in height, so measure how near the view passes to the arena's
                // vertical centre line. A wrong axis or sign turns it away.
                let forward = c.rotation * Vec3::NEG_Z;
                assert!(forward.y < 0., "{} {}", arena.key, c.name);
                let (from, along) = (c.position.with_y(0.), forward.with_y(0.));
                let ahead = (-from.dot(along) / along.length_squared().max(1e-6)).max(0.);
                let miss = (from + along * ahead).length();
                assert!(miss < 12., "{} {} misses by {miss}", arena.key, c.name);
                assert!((0.4..1.4).contains(&c.fov), "{} {}", arena.key, c.name);
            }
            for c in &cameras.watch {
                assert!(
                    c.fov.iter().all(|f| (0.1..1.4).contains(f)),
                    "{} {}",
                    arena.key,
                    c.name
                );
            }
        }
    }
    #[test]
    fn routes_follow_the_hazard_switch() {
        let source = "
    def HazardsOn(self, on):
        if on:
            self.saw = 1
            # self.AddCollisionLine((9, 9), (9, 9))
            self.AddCollisionLine((-1.6, .5), (1, 2))
            self.AddPOV(0, (0, 10), (1, 3))
        else:
            self.AddCollisionLine((5, 5), (6, 6))

        # walls
        self.AddCollisionLine((-3, 4), (3, 4))
        self.AddPOV(7, (-.5, -13), (4,))
    def Tick(self):
        self.AddCollisionLine((8, 8), (8, 8))
";
        let line = |a: [f32; 2], b: [f32; 2]| [Vec2::from(a), Vec2::from(b)];
        let wall = line([-3., 4.], [3., 4.]);
        let [off, on] = [false, true].map(|on| routes(source, on).unwrap());
        assert_eq!(off.lines, [line([5., 5.], [6., 6.]), wall]);
        assert_eq!(on.lines, [line([-1.6, 0.5], [1., 2.]), wall]);
        assert_eq!(off.povs.keys().copied().collect::<Vec<_>>(), [7]);
        assert_eq!(on.povs[&0].links, [1, 3]);
        assert_eq!(on.povs[&7].at, Vec2::new(-0.5, -13.));
        assert_eq!(on.povs[&7].links, [4]);
        assert_eq!(on.detour, Detour::None);
    }
    #[test]
    #[ignore = "requires installed original game"]
    fn every_native_arena_has_walls_and_routes_for_the_computer() {
        for arena in load(&crate::test_assets::game_dir()).unwrap() {
            let [off, on] = &arena.routes;
            assert!(off.lines.len() >= 4 && on.lines.len() >= 4, "{}", arena.key);
            assert!(!on.povs.is_empty(), "{}", arena.key);
            for pov in on.povs.values() {
                assert!(pov.links.iter().all(|id| on.povs.contains_key(id)));
            }
            let detour = match arena.key.as_str() {
                "bridge" => Detour::Bridge,
                "hilltop" => Detour::HillTop,
                _ => Detour::None,
            };
            assert_eq!([off.detour, on.detour], [detour; 2], "{}", arena.key);
            let edge = match arena.key.as_str() {
                "flextop" => Some(Edge::Round(10.)),
                "clawtop" => Some(Edge::Square(10.5)),
                _ => None,
            };
            assert_eq!([off.edge, on.edge], [edge; 2], "{}", arena.key);
        }
    }
    #[test]
    #[ignore = "requires installed original game"]
    fn native_arena_catalog_has_all_modes_and_hazard_bindings() {
        let root = crate::test_assets::game_dir();
        let arenas = load(&root).unwrap();
        assert_eq!(arenas.len(), 12);
        for mode in Mode::ALL {
            assert!(arenas.iter().any(|a| a.modes.contains(&mode)));
        }
        for a in arenas {
            assert!(a.shadows.source.is_some(), "{} shadow source", a.name);
            assert!(a.shadows.receivers.len() >= 4, "{} shadows", a.name);
            for h in a.hazards {
                assert!(
                    !h.zones.is_empty()
                        || matches!(h.kind, HazardKind::PitSlider | HazardKind::Rotator),
                    "{} {} missing zone",
                    a.name,
                    h.key
                );
            }
        }
    }
}
