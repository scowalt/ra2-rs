//! Measure displacement of the chassis across fixed physics steps.
use bevy::prelude::Vec2;

const MOVEMENT: f32 = 0.25;
const GRACE_SECONDS: u32 = 5;
const WARNING_SECONDS: u32 = 10;
const TICKS_PER_SECOND: u32 = (1.0 / crate::STEP) as u32;

#[derive(Clone, Copy, Default)]
pub(crate) struct Immobility {
    anchor: Option<Vec2>,
    ticks: u32,
}

impl Immobility {
    /// Returns (visible countdown, counted out).
    pub(super) fn advance(&mut self, position: Vec2) -> (u8, bool) {
        if self
            .anchor
            .is_none_or(|p| p.distance_squared(position) >= MOVEMENT * MOVEMENT)
        {
            self.anchor = Some(position);
            self.ticks = 0;
        }
        self.ticks += 1;
        let seconds = self.ticks / TICKS_PER_SECOND;
        if seconds < GRACE_SECONDS {
            return (0, false);
        }
        let left = (GRACE_SECONDS + WARNING_SECONDS).saturating_sub(seconds);
        (left as u8, left == 0)
    }

    /// Steps since the warning came up, while it shows.
    pub(super) fn warned_for(&self) -> Option<u32> {
        self.ticks.checked_sub(GRACE_SECONDS * TICKS_PER_SECOND)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        battle::{Phase, Session, step},
        frontend::{Navigation, Page},
        gameplay::{RobotBody, RobotInstance},
    };
    use arena_core::{health::PartHealth, match_rules::Mode};
    use bevy::prelude::*;

    #[test]
    fn jitter_counts_down_and_slow_travel_cancels_warning() {
        let mut timer = Immobility::default();
        for tick in 1..=15 * TICKS_PER_SECOND {
            let position = Vec2::X * (tick % 2) as f32 * 0.01;
            let (warning, out) = timer.advance(position);
            let seconds = tick / TICKS_PER_SECOND;
            assert_eq!(warning, if seconds < 5 { 0 } else { (15 - seconds) as u8 });
            assert_eq!(out, seconds == 15);
        }
        let mut timer = Immobility::default();
        for _ in 0..12 * TICKS_PER_SECOND {
            timer.advance(Vec2::ZERO);
        }
        for cm in 1..25 {
            assert_eq!(timer.advance(Vec2::X * cm as f32 / 100.), (3, false));
        }
        assert_eq!(timer.advance(Vec2::X * 0.25), (0, false));
    }

    fn parked_match(mode: Mode, ids: &[u32]) -> App {
        let mut document = arena_core::editor::Workshop::new().robot;
        let mut board = document.components[0].clone();
        board.class = "ControlBoard".into();
        document.components.push(board);
        let mut app = App::new();
        let mut session = Session {
            phase: Phase::Playing,
            mode,
            ..default()
        };
        session.arena_state.ringout_y = -10.;
        for &id in ids {
            let mut robot = RobotInstance::new(id, Entity::PLACEHOLDER, default());
            let body = app.world_mut().spawn((RobotBody, Transform::default()));
            robot.bodies.push(body.id());
            robot.damage.health.parts = vec![PartHealth::new(100., true); 2];
            robot.document = Some(document.clone());
            session.robots.push(robot);
        }
        app.insert_resource(session)
            .insert_resource(Navigation {
                page: Page::Match,
                back: Page::Main,
            })
            .add_systems(Update, step);
        app
    }

    #[test]
    fn simultaneous_countouts_stop_at_the_last_side_standing() {
        let check = |mode, ids: &[u32], out: &[u32], winners: &[u32]| {
            let mut app = parked_match(mode, ids);
            for _ in 0..(GRACE_SECONDS + WARNING_SECONDS) * TICKS_PER_SECOND {
                app.update();
            }
            let session = app.world().resource::<Session>();
            let slots = |ids: &[u32]| std::array::from_fn(|i| ids.contains(&(i as u32 + 1)));
            assert_eq!(session.winners, slots(winners), "{mode:?} {ids:?}");
            assert_eq!(session.eliminated, slots(out));
            assert_eq!(session.counted_out, slots(out));
        };
        check(Mode::TableTop, &[1, 2], &[1], &[2]);
        check(Mode::TableTop, &[1, 2, 3, 4], &[1, 2, 3], &[4]);
        check(Mode::TableTop, &[2, 4], &[2], &[4]);
        check(Mode::Teams, &[1, 2, 3, 4], &[1, 2], &[3, 4]);
    }

    #[test]
    fn only_the_third_critical_hit_eliminates_a_robot_in_every_mode() {
        for mode in Mode::ALL {
            let ids = (1..=mode.minimum() as u32).collect::<Vec<_>>();
            let mut app = parked_match(mode, &ids);
            app.world_mut().resource_mut::<Session>().robots[1].running = true;
            for (damage, out) in [
                (4000., false),
                (40., false),
                (41., false),
                (41., false),
                (41., true),
            ] {
                app.world_mut().resource_mut::<Session>().robots[1]
                    .damage
                    .health
                    .apply(0, damage, Vec3::ZERO);
                app.update();
                let session = app.world().resource::<Session>();
                assert_eq!(session.eliminated[1], out, "{mode:?} after {damage} damage");
                assert_eq!(session.robots[1].running, !out);
                assert!(!session.counted_out[1]);
                if !out {
                    assert_eq!(session.phase, Phase::Playing);
                }
            }
        }
    }

    #[test]
    fn simultaneous_falls_still_draw() {
        let mut app = parked_match(Mode::TableTop, &[1, 2]);
        app.world_mut()
            .resource_mut::<Session>()
            .arena_state
            .ringout_y = 1.;
        app.update();
        let session = app.world().resource::<Session>();
        assert_eq!(session.phase, Phase::Finished(None));
        assert_eq!(session.eliminated, [true, true, false, false]);
        assert_eq!(session.counted_out, [false; 4]);
    }

    #[test]
    fn a_tabletop_match_ends_with_a_robot_that_stands_still_or_is_destroyed() {
        for destroyed in [None, Some(0), Some(1)] {
            let mut app = parked_match(Mode::TableTop, &[1, 2]);
            let mut session = app.world_mut().resource_mut::<Session>();
            if let Some(part) = destroyed {
                let health = &mut session.robots[1].damage.health;
                health.parts[part].current = 0.;
                if part == 0 {
                    health.critical_hits = arena_core::health::CRITICAL_HITS_TO_DESTROY;
                }
            }
            let moving = session.robots[0].bodies[0];
            let seconds = if destroyed.is_some() { 0 } else { 15 };
            for tick in 0..(seconds * TICKS_PER_SECOND).max(1) {
                let mut pose = app.world_mut().get_mut::<Transform>(moving).unwrap();
                pose.translation.x = (tick / TICKS_PER_SECOND) as f32;
                app.update();
            }
            let session = app.world().resource::<Session>();
            assert_eq!(session.phase, Phase::Finished(Some(0)), "{destroyed:?}");
            assert_eq!(session.counted_out[1], destroyed.is_none());
        }
    }

    #[test]
    #[ignore = "requires original Scout (RA2_GAME_DIR)"]
    fn countout_resolves_a_match_after_pause_and_movement() {
        let doc = crate::test_assets::robot("AI/Team0/Bot0.bot");
        let mut app = App::new();
        let mut session = Session {
            phase: Phase::Playing,
            ..default()
        };
        for id in 1..=2 {
            let mut robot = RobotInstance::new(id, Entity::PLACEHOLDER, default());
            robot.bodies.push(
                app.world_mut()
                    .spawn((RobotBody, Transform::default()))
                    .id(),
            );
            robot.damage.health.parts = vec![PartHealth::new(100., true); doc.components.len()];
            robot.document = Some(doc.clone());
            session.robots.push(robot);
        }
        let moving = session.robots[1].bodies[0];
        app.insert_resource(session)
            .insert_resource(Navigation {
                page: Page::Match,
                back: Page::Main,
            })
            .add_systems(Update, step);
        for _ in 0..5 * TICKS_PER_SECOND {
            app.update();
        }
        assert_eq!(
            app.world().resource::<Session>().immobility_countdown,
            [10, 10, 0, 0]
        );
        app.world_mut().resource_mut::<Navigation>().page = Page::Pause;
        for _ in 0..2 * TICKS_PER_SECOND {
            app.update();
        }
        assert_eq!(
            app.world().resource::<Session>().immobility_countdown,
            [10, 10, 0, 0]
        );
        app.world_mut().resource_mut::<Navigation>().page = Page::Match;
        app.world_mut()
            .get_mut::<Transform>(moving)
            .unwrap()
            .translation
            .x += 1.;
        app.update();
        assert_eq!(
            app.world().resource::<Session>().immobility_countdown,
            [10, 0, 0, 0]
        );
        for _ in 1..10 * TICKS_PER_SECOND {
            app.update();
        }
        assert_eq!(
            app.world().resource::<Session>().phase,
            Phase::Finished(Some(1))
        );
        assert_eq!(app.world().resource::<Navigation>().page, Page::Results);
    }
}
