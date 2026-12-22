//! The scene behind the event results window, as its original arena script declares it.
use super::{
    arenas::{calls, number, quoted, vector},
    introduction::rotation,
};
use arena_core::{Quat, Vec3};
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Scene {
    pub model: String,
    pub position: Vec3,
    pub rotation: Quat,
    /// Vertical field of view in radians.
    pub fov: f32,
}

pub(crate) const SCRIPT: &str = "Arenas/event_results.py";

pub(crate) fn load(script: &Path) -> Result<Scene, String> {
    let source =
        std::fs::read_to_string(script).map_err(|e| format!("{}: {e}", script.display()))?;
    parse(&source)
}

fn parse(source: &str) -> Result<Scene, String> {
    let model = calls(source, "SuperArena.__init__")
        .iter()
        .find_map(|c| c.args.get(1).and_then(|a| quoted(a)))
        .ok_or("The event results script names no model")?;
    let cameras = calls(source, "self.AddStaticCamera");
    let Some([_, position, angles, fov]) = cameras.first().map(|c| c.args.as_slice()) else {
        return Err("The event results script declares no camera".into());
    };
    Ok(Scene {
        model,
        position: vector(position)?,
        rotation: rotation(angles)?,
        fov: fov.split('*').map(number).product::<Result<_, _>>()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
class EventResults(Arenas.SuperArena):
    def __init__(self):
        Arenas.SuperArena.__init__(self, "Arenas/results/results.gmf")
        self.AddStaticCamera("fixed cam", (0, 4, -12), (0.2, 0), 40*.02)
"#;

    #[test]
    fn the_declared_camera_looks_down_at_the_right_handed_scene() {
        let scene = parse(SAMPLE).unwrap();
        assert_eq!(scene.model, "Arenas/results/results.gmf");
        assert_eq!(scene.position, Vec3::new(0., 4., 12.));
        assert!((scene.fov - 0.8).abs() < 1e-6);
        let forward = scene.rotation * Vec3::NEG_Z;
        assert!(forward.abs_diff_eq(Vec3::new(0., -0.2f32.sin(), -0.2f32.cos()), 1e-6));
    }

    #[test]
    fn scripts_without_a_usable_camera_are_refused() {
        assert!(parse("").is_err());
        assert!(parse(&SAMPLE.replace("self.AddStaticCamera", "#self.Add")).is_err());
        assert!(parse(&SAMPLE.replace("40*.02", "fmod*40")).is_err());
    }

    #[test]
    #[ignore = "requires installed original game"]
    fn the_original_script_places_the_camera() {
        let scene = load(&crate::test_assets::game_dir().join(SCRIPT)).unwrap();
        assert_eq!(scene.model, "Arenas/event_results/event_results.gmf");
        assert_eq!(scene.position, Vec3::new(0., 3.95, 11.88));
        assert!((scene.fov - 0.675).abs() < 1e-6);
    }
}
