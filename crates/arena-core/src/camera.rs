//! Arena cameras declared by the original scripts, and the rules for switching between them.
//! Scene adapters own the player's orbit and follow cameras; this module only says when they apply.
use glam::{Quat, Vec3};

/// Native `(pitch down, yaw)` in the left-handed game frame, as a right-handed, -Z forward rotation.
pub fn rotation(pitch: f32, yaw: f32) -> Quat {
    Quat::from_rotation_y(-yaw) * Quat::from_rotation_x(-pitch)
}

/// Native angles are radians, except for a few authored in degrees.
pub fn field_of_view(value: f32) -> f32 {
    if value > std::f32::consts::PI {
        value.to_radians()
    } else {
        value
    }
}

/// Never moves or turns.
#[derive(Clone, Debug, PartialEq)]
pub struct StaticCamera {
    pub name: String,
    pub position: Vec3,
    pub rotation: Quat,
    pub fov: f32,
}

/// Never moves, but turns and zooms to keep a target in view.
#[derive(Clone, Debug, PartialEq)]
pub struct WatchCamera {
    pub name: String,
    pub position: Vec3,
    /// Nearest and farthest target distance, paired with the angles in `fov`.
    pub distance: [f32; 2],
    pub fov: [f32; 2],
}
impl WatchCamera {
    pub fn fov_at(&self, distance: f32) -> f32 {
        let [near, far] = self.distance;
        let t = ((distance - near) / (far - near)).clamp(0., 1.);
        self.fov[0] + (self.fov[1] - self.fov[0]) * t
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArenaCameras {
    pub fixed: Vec<StaticCamera>,
    pub watch: Vec<WatchCamera>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    /// The player's own orbit or follow camera.
    #[default]
    Player,
    /// Index into [`ArenaCameras::fixed`].
    Static(usize),
    /// Index into [`ArenaCameras::watch`].
    Watch(usize),
}

/// The current view and, as in the original, a separate place in each list that survives
/// switching to another kind of camera.
#[derive(Clone, Copy, Debug, Default)]
pub struct Selector {
    view: View,
    next_static: usize,
    next_watch: usize,
}
impl Selector {
    pub fn view(&self) -> View {
        self.view
    }
    pub fn player(&mut self) {
        self.view = View::Player;
    }
    /// Keeps the current view when the arena declares no static camera.
    pub fn next_static(&mut self, cameras: &ArenaCameras) {
        if let Some(index) = advance(&mut self.next_static, cameras.fixed.len()) {
            self.view = View::Static(index);
        }
    }
    /// Keeps the current view when the arena declares no watch camera.
    pub fn next_watch(&mut self, cameras: &ArenaCameras) {
        if let Some(index) = advance(&mut self.next_watch, cameras.watch.len()) {
            self.view = View::Watch(index);
        }
    }
}
fn advance(next: &mut usize, count: usize) -> Option<usize> {
    let index = next.checked_rem(count)?;
    *next = index + 1;
    Some(index)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watch(distance: [f32; 2], fov: [f32; 2]) -> WatchCamera {
        WatchCamera {
            name: "Watch".into(),
            position: Vec3::ZERO,
            distance,
            fov,
        }
    }
    fn cameras(fixed: usize, watched: usize) -> ArenaCameras {
        ArenaCameras {
            fixed: (0..fixed)
                .map(|i| StaticCamera {
                    name: format!("Static {i}"),
                    position: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    fov: 1.,
                })
                .collect(),
            watch: vec![watch([1., 2.], [1., 1.]); watched],
        }
    }

    #[test]
    fn each_list_wraps_and_keeps_its_place_while_another_view_is_used() {
        let arena = cameras(3, 2);
        let mut selector = Selector::default();
        assert_eq!(selector.view(), View::Player);
        let mut seen = vec![];
        for _ in 0..4 {
            selector.next_static(&arena);
            seen.push(selector.view());
        }
        assert_eq!(seen, [0, 1, 2, 0].map(View::Static));
        selector.next_watch(&arena);
        assert_eq!(selector.view(), View::Watch(0));
        selector.player();
        assert_eq!(selector.view(), View::Player);
        selector.next_static(&arena);
        assert_eq!(selector.view(), View::Static(1));
        selector.next_watch(&arena);
        assert_eq!(selector.view(), View::Watch(1));
        selector.next_watch(&arena);
        assert_eq!(selector.view(), View::Watch(0));
    }

    #[test]
    fn an_empty_list_leaves_the_view_alone() {
        let mut selector = Selector::default();
        selector.next_static(&cameras(1, 0));
        selector.next_watch(&cameras(1, 0));
        assert_eq!(selector.view(), View::Static(0));
        selector.player();
        selector.next_static(&cameras(0, 0));
        assert_eq!(selector.view(), View::Player);
    }

    #[test]
    fn watch_zoom_follows_distance_and_stops_at_both_ends() {
        let camera = watch([2., 30.], [0.9, 0.375]);
        assert_eq!(camera.fov_at(0.), 0.9);
        assert_eq!(camera.fov_at(2.), 0.9);
        assert!((camera.fov_at(16.) - 0.6375).abs() < 1e-6);
        assert!((camera.fov_at(30.) - 0.375).abs() < 1e-6);
        assert!((camera.fov_at(90.) - 0.375).abs() < 1e-6);
        // Hilltop widens with distance instead.
        assert!((watch([5., 10.], [0.375, 0.675]).fov_at(10.) - 0.675).abs() < 1e-6);
    }

    #[test]
    fn native_rotation_pitches_down_and_yaws_toward_positive_x() {
        let forward = |pitch, yaw| rotation(pitch, yaw) * Vec3::NEG_Z;
        let quarter = std::f32::consts::FRAC_PI_2;
        assert!(forward(0., 0.).abs_diff_eq(Vec3::NEG_Z, 1e-6));
        assert!(forward(0., quarter).abs_diff_eq(Vec3::X, 1e-6));
        assert!(forward(quarter, 0.).abs_diff_eq(Vec3::NEG_Y, 1e-6));
        assert_eq!(field_of_view(0.675), 0.675);
        assert!((field_of_view(45.) - quarter / 2.).abs() < 1e-6);
    }
}
