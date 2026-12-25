//! Turns the prize of the event results window on its pedestal. In the original it stands still.
use super::while_on;
use crate::team_hq::event::DisplayedPrize;
use bevy::prelude::*;
use std::f32::consts::TAU;

pub(super) const ID: &str = "turning-prize";
/// Seconds the prize takes to turn once.
const TURN: f32 = 16.;

pub(super) fn add(app: &mut App) {
    app.add_systems(Update, while_on(ID, turn));
}

/// Real time, because virtual time stands still outside a match.
fn turn(time: Res<Time<Real>>, mut prizes: Query<&mut Transform, With<DisplayedPrize>>) {
    for mut prize in &mut prizes {
        prize.rotate_y(TAU / TURN * time.delta_secs());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::tests::install;

    fn turned(enabled: bool) -> Quat {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        install(&mut app, ID, enabled);
        let prize = app
            .world_mut()
            .spawn((DisplayedPrize, Transform::default()))
            .id();
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.update();
        }
        app.world().get::<Transform>(prize).unwrap().rotation
    }

    #[test]
    fn the_prize_turns_upright_and_stands_still_without_the_plugin() {
        let rotation = turned(true);
        assert!(rotation.angle_between(Quat::IDENTITY) > 0.005);
        assert!((rotation * Vec3::Y).abs_diff_eq(Vec3::Y, 1e-4));
        assert_eq!(turned(false), Quat::IDENTITY);
    }

    #[test]
    #[ignore = "requires installed original game"]
    fn an_original_prize_turns_in_the_results_arena() {
        use crate::team_hq::event::showcase_tests::{finish, headless};
        let mut app = headless(&crate::test_assets::game_dir());
        install(&mut app, ID, true);
        let medal = "Arenas\\event_results\\prizes\\Gold_Medal\\gold_medal.gmf";
        finish(&mut app, Some(medal));
        for _ in 0..5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.update();
        }
        let mut prizes = app
            .world_mut()
            .query_filtered::<&Transform, With<DisplayedPrize>>();
        let rotation = prizes.single(app.world()).unwrap().rotation;
        assert!(rotation.angle_between(Quat::IDENTITY) > 0.005);
    }
}
