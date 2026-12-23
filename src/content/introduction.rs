//! Declarative extraction of the shipped Introduction generators. Never runs Python.
use super::arenas::{arguments, calls, number, quoted, vector};
use arena_core::{Quat, Vec3, camera};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
enum Gate {
    Always,
    Hazards,
    Player(usize),
}
#[derive(Clone, Debug)]
enum Action {
    Wait(String),
    Camera(Vec<String>),
    Sound(Vec<String>),
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Introduction {
    pub music: Option<String>,
    fade_out: f32,
    /// Length of the script's fade from black; ours also joins the shots with it.
    black: f32,
    actions: Vec<(Gate, Action)>,
}
#[derive(Clone, Debug)]
pub(crate) struct Shot {
    pub start: f32,
    pub end: f32,
    pub position: [Vec3; 2],
    pub rotation: [Quat; 2],
    pub fov: [f32; 2],
}
#[derive(Default)]
pub(crate) struct Timeline {
    pub duration: f32,
    pub shots: Vec<Shot>,
    pub cues: Vec<(f32, String)>,
    pub music: Option<String>,
    pub fade_out: f32,
    pub black: f32,
}
impl Introduction {
    pub fn parse(source: &str) -> Result<Self, String> {
        let Some(start) = source.find("    def Introduction(self):") else {
            return Ok(Self::default());
        };
        let source = &source[start..];
        let source = source
            .find("\n    def ")
            .map_or(source, |end| &source[..end]);
        let mut groups = BTreeMap::new();
        let mut intro = Self::default();
        let mut gate = Gate::Always;
        let mut gate_indent = usize::MAX;
        for raw in source.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let indent = raw.len() - raw.trim_start().len();
            if indent <= gate_indent {
                gate = Gate::Always;
            }
            if line == "if self.bHazardsOn:" {
                gate = Gate::Hazards;
                gate_indent = indent;
                continue;
            }
            if let Some(slot) = line
                .strip_prefix("if ")
                .and_then(|s| s.strip_suffix(" in players:"))
            {
                gate = Gate::Player(
                    slot.parse()
                        .map_err(|_| format!("Invalid intro slot {slot}"))?,
                );
                gate_indent = indent;
                continue;
            }
            if let Some((name, options)) = line.split_once('=') {
                let key = match name.trim() {
                    "arenaOpt" => Some("arena"),
                    "genericOpt" => Some("generic"),
                    "hazardOpt" => Some("hazards"),
                    "botOpt" => Some("bots"),
                    _ => None,
                };
                if let Some(key) = key {
                    let paths =
                        arguments(options.trim().trim_start_matches('(').trim_end_matches(')'))
                            .iter()
                            .filter_map(|s| quoted(s))
                            .map(|s| {
                                if s.contains('/') {
                                    s
                                } else {
                                    format!("Sounds/announcers/{s}")
                                }
                            })
                            .collect::<Vec<_>>();
                    groups.insert(key, paths);
                }
            }
            if line.starts_with("self.intro_music =") {
                intro.music = calls(line, "plus.createSound")
                    .first()
                    .and_then(|c| c.args.first())
                    .and_then(|s| quoted(s));
            }
            for key in ["arena", "generic", "hazards", "bots"] {
                if line.starts_with(&format!("sounds['{key}'] =")) {
                    if let Some(path) = calls(line, "plus.createSound")
                        .first()
                        .and_then(|c| c.args.first())
                        .and_then(|s| quoted(s))
                    {
                        groups.insert(key, vec![path]);
                    }
                }
            }
            for call in calls(line, "plus.fadeOutLoop") {
                if call.args.first().is_some_and(|s| s == "self.intro_music") {
                    intro.fade_out = number(&call.args[1])? / 1000.;
                }
            }
            if let Some(call) = calls(line, "plus.fadeFromBlack").first() {
                let seconds = call.args.first().ok_or("Missing native fade length")?;
                intro.black = number(seconds)?.max(0.);
            }
            if let Some(wait) = line.strip_prefix("yield ") {
                if wait != "delaytime" {
                    number(wait)?;
                }
                intro.actions.push((gate, Action::Wait(wait.into())));
            }
            for call in calls(line, "plus.animateCamera") {
                if call.args.len() != 8 {
                    return Err("Unsupported native intro camera".into());
                }
                // Validate every numeric field at import, including inactive shots.
                for i in [0, 3] {
                    vector(&call.args[i])?;
                }
                for i in [1, 4] {
                    rotation(&call.args[i])?;
                }
                for i in [2, 5, 6, 7] {
                    if call.args[i] != "delaytime" {
                        number(&call.args[i])?;
                    }
                }
                intro.actions.push((gate, Action::Camera(call.args)));
            }
            for key in ["arena", "generic", "hazards", "bots"] {
                if line.contains(&format!("plus.playSound(sounds['{key}'])")) {
                    if let Some(paths) = groups.get(key) {
                        intro.actions.push((gate, Action::Sound(paths.clone())));
                    }
                }
            }
        }
        Ok(intro)
    }
    pub fn timeline(&self, hazards: bool, players: [bool; 4], mut seed: u64) -> Timeline {
        let mut result = Timeline {
            music: self.music.clone(),
            fade_out: self.fade_out.max(0.01),
            black: self.black,
            ..Default::default()
        };
        let delay = 6. - players.iter().filter(|p| **p).count() as f32;
        let value = |s: &str| {
            if s == "delaytime" {
                delay
            } else {
                number(s).unwrap()
            }
        };
        for (gate, action) in &self.actions {
            if !match *gate {
                Gate::Always => true,
                Gate::Hazards => hazards,
                Gate::Player(i) => players.get(i).copied().unwrap_or(false),
            } {
                continue;
            }
            match action {
                Action::Wait(wait) => result.duration += value(wait),
                Action::Camera(args) => result.shots.push(Shot {
                    start: result.duration + value(&args[6]),
                    end: result.duration + value(&args[7]),
                    position: [vector(&args[0]).unwrap(), vector(&args[3]).unwrap()],
                    rotation: [rotation(&args[1]).unwrap(), rotation(&args[4]).unwrap()],
                    fov: [value(&args[2]), value(&args[5])].map(camera::field_of_view),
                }),
                Action::Sound(paths) if !paths.is_empty() => {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    result.cues.push((
                        result.duration,
                        paths[(seed >> 32) as usize % paths.len()].clone(),
                    ));
                }
                _ => (),
            }
        }
        result
    }
}
pub(super) fn rotation(text: &str) -> Result<Quat, String> {
    let v = arguments(text.trim().trim_start_matches('(').trim_end_matches(')'));
    if v.len() != 2 {
        return Err("Invalid native camera rotation".into());
    }
    Ok(camera::rotation(number(&v[0])?, number(&v[1])?))
}
impl Timeline {
    pub fn camera(&self, age: f32) -> Option<(Vec3, Quat, f32)> {
        let shot = self
            .shots
            .iter()
            .rev()
            .find(|s| age >= s.start)
            .or(self.shots.first())?;
        let t = ((age - shot.start) / (shot.end - shot.start).max(0.001)).clamp(0., 1.);
        Some((
            shot.position[0].lerp(shot.position[1], t),
            shot.rotation[0].slerp(shot.rotation[1], t),
            shot.fov[0] + (shot.fov[1] - shot.fov[0]) * t,
        ))
    }
    /// Opacity of the black over the scene: full at the opening, at every camera cut and at the
    /// end, where the match camera takes over, and clear from `black` seconds away from them.
    pub fn blackout(&self, age: f32) -> f32 {
        let cuts = self.shots.iter().skip(1).map(|s| s.start);
        cuts.chain([0., self.duration])
            .map(|cut| dip(age - cut, self.black))
            .fold(0., f32::max)
    }
    /// The match camera's own fade in, `age` seconds after the introduction ended or was skipped.
    pub fn reveal(&self, age: f32) -> f32 {
        dip(age, self.black)
    }
}
fn dip(distance: f32, length: f32) -> f32 {
    if length > 0. {
        (1. - distance.abs() / length).max(0.)
    } else {
        0.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "
    def Introduction(self):
        plus.fadeFromBlack(.25)
        yield .25
        plus.animateCamera((0,0,0), (0,0), 0.6, (1,0,0), (0,0), 0.6, 0, 8)
        yield 4
        if self.bHazardsOn:
            plus.animateCamera((5,0,0), (0,0), 0.6, (6,0,0), (0,0), 0.6, 0, .5)
            yield 2
        plus.animateCamera((9,0,0), (0,0), 0.6, (9,1,0), (0,0), 0.6, 0, 4)
        yield 4
        yield 0
";

    #[test]
    fn the_scene_dips_to_black_at_every_cut_and_is_clear_between_them() {
        let intro = Introduction::parse(SCRIPT).unwrap();
        let full = intro.timeline(true, [true; 4], 1);
        assert_eq!(full.duration, 10.25);
        for (age, black) in [
            (0., 1.),
            (0.125, 0.5),
            (0.25, 0.),
            (2., 0.),
            (4., 0.),
            (4.125, 0.5),
            (4.25, 1.),
            (4.375, 0.5),
            (4.5, 0.),
            (6.25, 1.),
            (8., 0.),
            (10.125, 0.5),
            (10.25, 1.),
        ] {
            assert!((full.blackout(age) - black).abs() < 1e-5, "{age}");
        }
        // The camera jumps exactly while the screen is black.
        let x = |age| full.camera(age).unwrap().0.x;
        assert!(x(4.249) < 1. && x(4.25) >= 5.);
        // Without the hazard shot its cut is gone as well.
        let short = intro.timeline(false, [true; 4], 1);
        assert_eq!((short.blackout(4.25), short.blackout(6.25)), (1., 0.));
        assert_eq!(
            [0., 0.125, 0.25, 3.].map(|t| full.reveal(t)),
            [1., 0.5, 0., 0.]
        );
    }

    #[test]
    fn a_script_without_a_fade_is_never_blacked_out() {
        let script = SCRIPT.replace("plus.fadeFromBlack(.25)", "pass");
        let intro = Introduction::parse(&script).unwrap();
        let timeline = intro.timeline(true, [true; 4], 1);
        assert_eq!((timeline.blackout(0.), timeline.blackout(4.25)), (0., 0.));
        assert_eq!(timeline.reveal(0.), 0.);
    }

    #[test]
    fn all_native_intros_keep_conditional_shots_cues_and_timing() {
        let root = crate::test_assets::game_dir();
        if !root.exists() {
            return;
        }
        for arena in super::super::arenas::load(&root).unwrap() {
            let full = arena.presentation.timeline(true, [true; 4], 7);
            let pair = arena
                .presentation
                .timeline(false, [true, true, false, false], 7);
            assert_eq!(
                full.shots.len() - pair.shots.len(),
                arena
                    .presentation
                    .timeline(true, [true, true, false, false], 7)
                    .shots
                    .len()
                    - pair.shots.len()
                    + 2,
                "{}",
                arena.name
            );
            assert_eq!(full.cues.len(), 4, "{}", arena.name);
            assert_eq!(pair.cues.len(), 3, "{}", arena.name);
            assert!(
                full.duration > 18. && full.duration < 40.,
                "{}: {}",
                arena.name,
                full.duration
            );
            for (_, path) in &full.cues {
                assert!(root.join(path).is_file(), "{path}");
            }
            assert_eq!(full.black, 0.25, "{}", arena.name);
            let mut cuts: Vec<_> = full.shots.iter().skip(1).map(|s| s.start).collect();
            cuts.push(full.duration);
            let mut last = 0.;
            for cut in cuts {
                let middle = full.blackout((last + cut) / 2.);
                assert_eq!((full.blackout(cut), middle), (1., 0.), "{}", arena.name);
                last = cut;
            }
            let (position, rotation, fov) = full.camera(0.).unwrap();
            assert!(position.is_finite() && rotation.is_finite() && (0.1..1.6).contains(&fov));
        }
    }
}
