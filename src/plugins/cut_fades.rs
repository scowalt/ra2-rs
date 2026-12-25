//! Dips to black at every camera cut of an arena introduction and where the match camera takes
//! over. The original cuts hard: its scripts only fade from black at the opening, and that fade's
//! length is used here too.
use super::while_on;
use crate::{
    battle::{self, COUNTDOWN, Darkness, Phase, Session},
    content::introduction::Timeline,
};
use bevy::prelude::*;

pub(super) const ID: &str = "cut-fades";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        Update,
        while_on(
            ID,
            fade.after(battle::blackout::measure)
                .before(battle::blackout::paint),
        ),
    );
}

fn fade(session: Res<Session>, mut darkness: ResMut<Darkness>) {
    let timeline = &session.presentation;
    let black = match session.phase {
        Phase::Introduction(age) => cuts(timeline, age),
        // The introduction ended or was skipped this long ago.
        Phase::Countdown(left) => dip(COUNTDOWN - left, timeline.black),
        _ => 0.,
    };
    darkness.0 = darkness.0.max(black);
}

/// Full at every cut and at the end, and clear from `Timeline::black` seconds away from them.
fn cuts(timeline: &Timeline, age: f32) -> f32 {
    let cuts = timeline.shots.iter().skip(1).map(|shot| shot.start);
    cuts.chain([timeline.duration])
        .map(|cut| dip(age - cut, timeline.black))
        .fold(0., f32::max)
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
    use crate::{
        content::introduction::{Introduction, tests::SCRIPT},
        plugins::tests::install,
    };

    /// How dark the scene is in each phase, with the plugin on or off.
    fn darkness(timeline: Timeline, enabled: bool) -> impl FnMut(Phase) -> f32 {
        let mut app = App::new();
        app.insert_resource(Session {
            presentation: timeline,
            ..default()
        })
        .init_resource::<Darkness>()
        // `paint` leaves the value alone and needs a window.
        .add_systems(Update, battle::blackout::measure);
        install(&mut app, ID, enabled);
        move |phase| {
            app.world_mut().resource_mut::<Session>().phase = phase;
            app.update();
            app.world().resource::<Darkness>().0
        }
    }

    #[test]
    fn the_scene_dips_to_black_at_every_cut_and_is_clear_between_them() {
        let intro = Introduction::parse(SCRIPT).unwrap();
        let mut dips = darkness(intro.timeline(true, [true; 4], 1), true);
        let mut hard = darkness(intro.timeline(true, [true; 4], 1), false);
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
            let shown = dips(Phase::Introduction(age));
            assert!((shown - black).abs() < 1e-5, "{age}: {shown}");
            let original = if age < 0.25 { black } else { 0. };
            assert_eq!(hard(Phase::Introduction(age)), original, "{age}");
        }
        // Without the hazard shot its cut is gone as well.
        let mut short = darkness(intro.timeline(false, [true; 4], 1), true);
        assert_eq!(short(Phase::Introduction(4.25)), 1.);
        assert_eq!(short(Phase::Introduction(6.25)), 0.);
    }

    #[test]
    fn the_match_camera_fades_in_once_and_play_is_never_dimmed() {
        let timeline = || Timeline {
            duration: 20.,
            black: 0.25,
            ..default()
        };
        let mut dips = darkness(timeline(), true);
        let mut hard = darkness(timeline(), false);
        for (phase, black) in [
            (Phase::Countdown(3.), 1.),
            (Phase::Countdown(2.875), 0.5),
            (Phase::Countdown(2.75), 0.),
            (Phase::Countdown(0.1), 0.),
            (Phase::Playing, 0.),
            (Phase::Finished(None), 0.),
        ] {
            assert_eq!(dips(phase.clone()), black, "{phase:?}");
            assert_eq!(hard(phase), 0.);
        }
    }

    #[test]
    fn a_script_without_a_fade_is_never_blacked_out() {
        let script = SCRIPT.replace("plus.fadeFromBlack(.25)", "pass");
        let intro = Introduction::parse(&script).unwrap();
        let mut dips = darkness(intro.timeline(true, [true; 4], 1), true);
        for phase in [
            Phase::Introduction(0.),
            Phase::Introduction(4.25),
            Phase::Countdown(3.),
        ] {
            assert_eq!(dips(phase), 0.);
        }
    }

    #[test]
    fn every_original_introduction_dips_at_its_cuts_only() {
        let root = crate::test_assets::game_dir();
        if !root.exists() {
            return;
        }
        for arena in crate::content::arenas::load(&root).unwrap() {
            let timeline = arena.presentation.timeline(true, [true; 4], 7);
            let mut last = 0.;
            let cuts = timeline.shots.iter().skip(1).map(|s| s.start);
            for cut in cuts.chain([timeline.duration]) {
                let middle = super::cuts(&timeline, (last + cut) / 2.);
                assert_eq!(
                    (super::cuts(&timeline, cut), middle),
                    (1., 0.),
                    "{}",
                    arena.name
                );
                last = cut;
            }
        }
    }
}
