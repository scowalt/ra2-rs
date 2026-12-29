//! Arena cameras declared by the original scripts, and the rules for switching between them.
//! Scene adapters own the player's orbit and follow cameras; this module only says when they apply.
use glam::{Quat, Vec3};

/// Native `(pitch down, yaw)` in the left-handed game frame, as a right-handed, -Z forward rotation.
///
/// The original aims a look-at view along these angles and always keeps world Y up (`0x5a68e2` to
/// `0x5a7408`). Past vertical that turns the picture half way round. The overhead cameras pitched
/// 1.5708 are just past it; box's `math.pi/2.01` is not.
pub fn rotation(pitch: f32, yaw: f32) -> Quat {
    // The nearest f32 to a right angle is itself past vertical, but the original doesn't turn there.
    let roll = if pitch.cos() < -f32::EPSILON {
        std::f32::consts::PI
    } else {
        0.
    };
    Quat::from_rotation_y(-yaw) * Quat::from_rotation_x(-pitch) * Quat::from_rotation_z(roll)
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum View<'a> {
    /// The player's own orbit or follow camera.
    Player,
    Static(&'a StaticCamera),
    Watch(&'a WatchCamera),
}

#[derive(Clone, Copy, Debug, Default)]
enum Selected {
    #[default]
    Player,
    Static(usize),
    Watch(usize),
}

/// The current view and, as in the original, a separate place in each list that survives
/// switching to another kind of camera. It owns the cameras of the match being played, so
/// choosing another arena in a menu can't leave it pointing at a camera that isn't there.
#[derive(Clone, Debug, Default)]
pub struct Selector {
    cameras: ArenaCameras,
    selected: Selected,
    next_static: usize,
    next_watch: usize,
}
impl Selector {
    pub fn new(cameras: ArenaCameras) -> Self {
        Self {
            cameras,
            ..Self::default()
        }
    }
    pub fn view(&self) -> View<'_> {
        match self.selected {
            Selected::Player => View::Player,
            Selected::Static(i) => View::Static(&self.cameras.fixed[i]),
            Selected::Watch(i) => View::Watch(&self.cameras.watch[i]),
        }
    }
    pub fn player(&mut self) {
        self.selected = Selected::Player;
    }
    /// Keeps the current view when the arena declares no static camera.
    pub fn next_static(&mut self) {
        if let Some(index) = advance(&mut self.next_static, self.cameras.fixed.len()) {
            self.selected = Selected::Static(index);
        }
    }
    /// Keeps the current view when the arena declares no watch camera.
    pub fn next_watch(&mut self) {
        if let Some(index) = advance(&mut self.next_watch, self.cameras.watch.len()) {
            self.selected = Selected::Watch(index);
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
    use std::f32::consts::PI;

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
            watch: (0..watched)
                .map(|i| WatchCamera {
                    name: format!("Watch {i}"),
                    ..watch([1., 2.], [1., 1.])
                })
                .collect(),
        }
    }

    fn name(selector: &Selector) -> &str {
        match selector.view() {
            View::Player => "Player",
            View::Static(c) => &c.name,
            View::Watch(c) => &c.name,
        }
    }

    #[test]
    fn each_list_wraps_and_keeps_its_place_while_another_view_is_used() {
        let mut selector = Selector::new(cameras(3, 2));
        assert_eq!(name(&selector), "Player");
        for expected in ["Static 0", "Static 1", "Static 2", "Static 0"] {
            selector.next_static();
            assert_eq!(name(&selector), expected);
        }
        selector.next_watch();
        assert_eq!(name(&selector), "Watch 0");
        selector.player();
        assert_eq!(name(&selector), "Player");
        selector.next_static();
        assert_eq!(name(&selector), "Static 1");
        selector.next_watch();
        assert_eq!(name(&selector), "Watch 1");
        selector.next_watch();
        assert_eq!(name(&selector), "Watch 0");
    }

    #[test]
    fn an_empty_list_leaves_the_view_alone() {
        let mut selector = Selector::new(cameras(1, 0));
        selector.next_static();
        selector.next_watch();
        assert_eq!(name(&selector), "Static 0");
        let mut selector = Selector::default();
        selector.next_static();
        selector.next_watch();
        assert_eq!(name(&selector), "Player");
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

    #[test]
    #[expect(
        clippy::approx_constant,
        reason = "the scripts' own rounding is the case under test"
    )]
    fn a_pitch_past_vertical_turns_the_picture_as_the_original_does() {
        // Top of the picture in native axes, read from the original's own matrix functions.
        for (camera, pitch, yaw, top) in [
            ("box, Static 2", PI / 2.01, 0., [0., 0.008, 1.]),
            ("bridge, Static Cam 2", 1.57, 0., [0., 0.001, 1.]),
            ("octagon, Static Cam 2", 1.5708, 0., [0., 0., -1.]),
            ("compressor, Overhead", 1.5708, 3.1415, [0., 0., 1.]),
            ("electric, Overhead", 1.5708, 3.1514, [0.01, 0., 1.]),
            ("compressor, Side", 0.7158, 1.575, [0.656, 0.755, -0.003]),
            ("just short of vertical", 1.5608, 0., [0., 0.01, 1.]),
            ("exactly vertical", PI / 2., 0., [0., 0., 1.]),
            ("just past vertical", 1.5808, 0., [0., 0.01, -1.]),
            ("past vertical, yawed", 1.5808, 1.2, [-0.932, 0.01, -0.362]),
        ] {
            let turn = rotation(pitch, yaw);
            let [x, y, z] = top;
            let up = turn * Vec3::Y;
            assert!(up.abs_diff_eq(Vec3::new(x, y, -z), 2e-3), "{camera}: {up}");
            // Turned about the line of sight, never mirrored or aimed elsewhere.
            let ahead = Vec3::new(
                pitch.cos() * yaw.sin(),
                -pitch.sin(),
                -pitch.cos() * yaw.cos(),
            );
            assert!((turn * Vec3::NEG_Z).abs_diff_eq(ahead, 1e-6), "{camera}");
        }
    }
}
