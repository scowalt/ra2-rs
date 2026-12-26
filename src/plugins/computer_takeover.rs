//! The host's computer drives on for a player who leaves an online match or falls silent. The
//! original takes their robot out of the arena at once.
use super::while_on;
use crate::multiplayer::rules;
use bevy::prelude::*;

pub(super) const ID: &str = "computer-takeover";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        Update,
        while_on(ID, stand_in.after(rules::clear).before(rules::send)),
    );
}

fn stand_in(mut wanted: ResMut<rules::Wanted>) {
    wanted.0.computer_stands_in = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        battle::{self, Phase, computer_drives},
        device_check::fit,
        frontend::{Navigation, Page},
        gameplay::{RobotInstance, devices::Device},
        multiplayer::{
            Multiplayer,
            prediction::Stats,
            testing::{Player, Room, chat, session},
        },
        plugins::tests::install,
    };
    use arena_core::{Vec3, match_rules::Mode, robot::RobotDefinition};
    use arena_net_io::session::{Request, Stage};

    const SCOUT: &str = "AI/Team0/Bot0.bot";

    fn scout() -> RobotDefinition {
        crate::test_assets::robot(SCOUT)
    }
    fn player(robot: RobotDefinition, game: bool) -> Player {
        Player {
            robot,
            game,
            paint: vec![],
        }
    }
    /// The host's game and two guests who only take part in the session.
    fn room(enabled: bool, mode: u8, arena: &str, guests: [RobotDefinition; 2]) -> Room {
        let [first, second] = guests;
        let players = [(scout(), true), (first, false), (second, false)]
            .map(|(robot, game)| player(robot, game));
        Room::open(arena, mode, &players, |app| install(app, ID, enabled))
    }
    const BATTLE_ROYAL: u8 = 1;
    const DEATHMATCH: u8 = 0;
    const KING_OF_THE_HILL: u8 = 4;

    fn robot(app: &App, slot: usize) -> &RobotInstance {
        session(app).robot(slot).expect("no robot in this slot")
    }
    /// Every entity of a robot: bodies, loose pieces and what is drawn on them.
    fn entities(app: &App, slot: usize) -> Vec<Entity> {
        let r = robot(app, slot);
        let visuals = r.damage.bodies.iter().flat_map(|b| &b.visuals);
        r.bodies
            .iter()
            .chain(&r.damage.fragments)
            .copied()
            .chain(visuals.map(|(_, v)| *v))
            .chain(r.devices.iter().flat_map(|d: &Device| d.visuals.clone()))
            .collect()
    }
    fn gone(app: &App, entities: &[Entity]) -> bool {
        entities.iter().all(|e| app.world().get_entity(*e).is_err())
    }
    fn position(app: &App, slot: usize) -> Vec3 {
        let body = robot(app, slot).bodies[0];
        app.world().get::<Transform>(body).unwrap().translation
    }
    fn taken_out(app: &App, slot: usize) -> bool {
        !robot(app, slot).in_arena() && session(app).eliminated[slot]
    }

    #[test]
    fn the_host_asks_for_it_only_while_the_plugin_is_on() {
        for (enabled, expected) in [(false, false), (true, true)] {
            let mut app = App::new();
            let mut asked = rules::probe(&mut app);
            install(&mut app, ID, enabled);
            let rules = asked(&mut app);
            assert_eq!(rules.len(), usize::from(expected));
            assert!(
                rules
                    .iter()
                    .all(|r| r.computer_stands_in && !r.share_textures)
            );
            assert!(asked(&mut app).is_empty(), "asked twice");
        }
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn without_it_a_guest_who_leaves_takes_their_robot_out_of_the_match() {
        let mut room = room(false, BATTLE_ROYAL, "box", [scout(), scout()]);
        room.play();
        let leaver = entities(room.app(0), 1);
        assert!(leaver.len() > 8);
        room.leave(1);
        let app = room.app(0);
        assert!(gone(app, &leaver));
        assert!(taken_out(app, 1));
        assert!(!computer_drives(
            Some(app.world().resource::<Multiplayer>()),
            2
        ));
        assert_eq!(chat(app).last().unwrap(), "P2 left.");
        // The other two fight on, and the last guest's leaving ends the match.
        room.run(2.);
        assert_eq!(session(room.app(0)).phase, Phase::Playing);
        room.leave(2);
        let app = room.app(0);
        assert_eq!(session(app).winners, [true, false, false, false]);
        assert_eq!(app.world().resource::<Navigation>().page, Page::Results);
        // The panel keeps the name and the points.
        let name = |slot| robot(app, slot).document.as_ref().unwrap().name.clone();
        assert_eq!(name(1), scout().name);
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn with_it_the_computer_fights_on_with_the_leavers_robot_behind_the_hosts_menu() {
        let mut room = room(true, BATTLE_ROYAL, "box", [scout(), scout()]);
        room.play();
        room.leave(1);
        let app = room.app(0);
        let line = format!("P2 left. The computer drives {} now.", scout().name);
        assert_eq!(chat(app).last(), Some(&line));
        assert!(robot(app, 1).in_arena() && !session(app).eliminated[1]);
        app.world_mut().resource_mut::<Navigation>().page = Page::Pause;
        let start = position(app, 1);
        room.run(3.);
        assert!(position(room.app(0), 1).distance(start) > 0.5);
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn a_silent_player_gets_no_input_without_it_and_the_computer_with_it() {
        for enabled in [false, true] {
            let mut room = room(enabled, BATTLE_ROYAL, "box", [scout(), scout()]);
            room.play();
            room.run(0.5);
            let start = position(room.app(0), 1);
            room.crash(1);
            room.run(6.);
            let app = room.app(0);
            let net = app.world().resource::<Multiplayer>();
            assert_eq!(computer_drives(Some(net), 2), enabled);
            if enabled {
                assert!(
                    position(app, 1).distance(start) > 0.5,
                    "the computer stood still"
                );
            } else {
                assert!(position(app, 1).distance(start) < 0.1, "something drove it");
                assert!(
                    robot(app, 1)
                        .commands
                        .iter()
                        .all(|c| c.drive == 0. && c.steer == 0. && !c.fire)
                );
            }
            // The connection times out.
            room.run(10.);
            let app = room.app(0);
            assert_eq!(robot(app, 1).in_arena(), enabled);
            assert!(
                robot(app, 2).in_arena(),
                "the other silent guest is still there"
            );
        }
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn a_winner_who_leaves_the_results_screen_stays_the_winner() {
        let mut room = room(false, BATTLE_ROYAL, "box", [scout(), scout()]);
        room.play();
        let mut s = room.app(0).world_mut().resource_mut::<battle::Session>();
        s.score = [0., 50., 10., 0.];
        s.remaining = 0.;
        room.until(5., "The end", |room| {
            matches!(session(room.app(0)).phase, Phase::Finished(_))
        });
        room.leave(1);
        let app = room.app(0);
        assert_eq!(session(app).winners, [false, true, false, false]);
        // The results call a robot that is out of the match immobilized.
        assert!(robot(app, 1).in_arena() && !session(app).eliminated[1]);
    }

    /// The other guest hears of the departure before the frame that says the match is over.
    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn a_player_who_leaves_as_the_clock_runs_out_keeps_their_result_on_every_machine() {
        let players = [(scout(), true), (scout(), true), (scout(), false)]
            .map(|(robot, game)| player(robot, game));
        // The host sends every fourth step, so one of these leaves between the end and its frame.
        for steps in 0..4 {
            let mut room = Room::open("box", BATTLE_ROYAL, &players, |app| install(app, ID, false));
            room.play();
            for _ in 0..steps {
                room.step();
            }
            let mut s = room.app(0).world_mut().resource_mut::<battle::Session>();
            s.score = [0., 10., 50., 0.];
            s.remaining = 0.;
            room.until(5., "The end", |room| {
                matches!(session(room.app(0)).phase, Phase::Finished(_))
            });
            room.leave(2);
            for n in 0..2 {
                let app = room.app(n);
                assert_eq!(session(app).winners, [false, false, true, false]);
                assert!(
                    robot(app, 2).in_arena() && !session(app).eliminated[2],
                    "gone from machine {n} after {steps} steps"
                );
            }
        }
    }

    /// The guest leaves while the arena loads, so the match is decided before it begins.
    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn a_robot_not_yet_loaded_never_appears_and_the_host_alone_wins_a_deathmatch() {
        let players = [(scout(), true), (scout(), false)].map(|(robot, game)| player(robot, game));
        let mut room = Room::open("box", DEATHMATCH, &players, |app| install(app, ID, false));
        room.start();
        // Both notices reach the host's game before it builds the arena.
        room.leave(1);
        room.until(20., "The end", |room| {
            matches!(session(room.app(0)).phase, Phase::Finished(_))
        });
        let app = room.app(0);
        assert_eq!(session(app).robots.len(), 1);
        assert_eq!(session(app).winners, [true, false, false, false]);
        assert_eq!(session(app).error, None);
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn a_loaded_robot_leaves_before_the_match_begins() {
        for enabled in [false, true] {
            let mut room = room(enabled, BATTLE_ROYAL, "box", [scout(), scout()]);
            // The second guest holds the start back while the first one gives up.
            room.never_loads(2);
            room.start();
            room.until(20., "The arena", |room| {
                session(room.app(0)).robots.len() == 3
            });
            room.run(0.5);
            assert_eq!(room.node(0).stage, Stage::Loading);
            let leaver = entities(room.app(0), 1);
            room.leave(1);
            assert_eq!(gone(room.app(0), &leaver), !enabled);
            let epoch = room.node(2).epoch;
            room.request(2, Request::Loaded(epoch));
            room.until(20., "The match", |room| {
                session(room.app(0)).phase == Phase::Playing
            });
            room.run(1.);
            let app = room.app(0);
            assert_eq!(session(app).phase, Phase::Playing);
            assert_eq!(session(app).eliminated[1], !enabled);
        }
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn a_host_who_only_watches_is_not_left_loading_when_every_driver_leaves() {
        let mut room = room(false, KING_OF_THE_HILL, "king", [scout(), scout()]);
        room.request(0, Request::Sit(None));
        room.run(0.2);
        room.start();
        room.quit(1);
        room.leave(2);
        room.until(30., "The end", |room| {
            matches!(session(room.app(0)).phase, Phase::Finished(_))
        });
        assert_eq!(session(room.app(0)).winners, [false; 4]);
    }

    /// A Scout with a weapon that acts through the physics world, or draws into it.
    fn armed(app: &App, part: &str) -> RobotDefinition {
        let catalog = app.world().resource::<crate::editor::catalog::Catalog>();
        let mut robot = scout();
        fit(
            &mut robot,
            catalog,
            part,
            Mat4::from_translation(Vec3::Y * 0.4),
        );
        robot
    }
    fn catalog_app() -> App {
        let mut app = App::new();
        app.insert_resource(
            crate::editor::catalog::Catalog::load(
                &crate::test_assets::game_dir(),
                &mut Default::default(),
            )
            .unwrap(),
        );
        app
    }

    /// Breaks every part that can break, but not the last one, which is the fitted weapon.
    fn break_parts(room: &mut Room, slot: usize) {
        let app = room.app(0);
        let mut session = app.world_mut().resource_mut::<crate::battle::Session>();
        let r = &mut session.robots[slot];
        for part in 1..r.damage.health.parts.len() - 1 {
            r.damage.pending.push((part, 1e9, Vec3::ZERO, None));
        }
    }

    #[test]
    #[ignore = "requires original robots, weapons and arenas (RA2_GAME_DIR)"]
    fn weapons_and_broken_off_pieces_leave_with_their_robot() {
        let catalog = catalog_app();
        let weapons = [
            "Components\\cannon1.txt",
            "Components\\magnet.txt",
            "Components\\flamethrower.txt",
        ];
        for weapon in weapons {
            let mut room = room(
                false,
                BATTLE_ROYAL,
                "box",
                [armed(&catalog, weapon), scout()],
            );
            room.play();
            // Robots take no damage in their first 0.6 s.
            room.run(1.);
            break_parts(&mut room, 1);
            room.run(0.5);
            let app = room.app(0);
            assert!(!robot(app, 1).devices.is_empty(), "{weapon}");
            assert!(!robot(app, 1).damage.detached_roots.is_empty(), "{weapon}");
            let leaver = entities(app, 1);
            let fragments = robot(app, 1).damage.fragments.clone();
            assert!(!fragments.is_empty(), "{weapon}");
            room.leave(1);
            room.run(1.);
            let app = room.app(0);
            assert!(gone(app, &leaver), "{weapon}");
            assert!(gone(app, &fragments), "{weapon}");
            assert_eq!(session(app).phase, Phase::Playing, "{weapon}");
        }
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn a_leaver_on_the_hill_stops_scoring() {
        let mut room = room(false, KING_OF_THE_HILL, "king", [scout(), scout()]);
        room.play();
        let app = room.app(0);
        let zone = session(app).arena_state.king.as_ref().unwrap();
        let (min, max) = zone.reach();
        let hill = Vec3::new((min.x + max.x) / 2., max.y, (min.z + max.z) / 2.);
        let from = position(app, 1);
        for body in robot(app, 1).bodies.clone() {
            let mut pose = app.world_mut().get_mut::<Transform>(body).unwrap();
            pose.translation += hill - from;
        }
        room.until(10., "The hill", |room| {
            session(room.app(0)).arena_state.king_owner == Some(1)
        });
        room.run(2.);
        let scored = session(room.app(0)).score[1];
        assert!(scored > 0.);
        room.leave(1);
        let app = room.app(0);
        assert_eq!(session(app).arena_state.king_owner, None);
        let kept = session(app).score[1];
        room.run(3.);
        let app = room.app(0);
        assert_eq!(session(app).score[1], kept);
        assert_eq!(session(app).phase, Phase::Playing);
        assert_eq!(session(app).mode, Mode::KingOfHill);
    }

    /// The other guest's robot disappears on a guest, whose own robot stays predicted.
    #[test]
    #[ignore = "requires original robots, weapons and arenas (RA2_GAME_DIR)"]
    fn a_guest_sees_the_leaver_disappear_and_keeps_driving() {
        let catalog = catalog_app();
        // Without a weapon or a broken part, only the robot's own bodies go.
        for (enabled, armed_and_broken) in [(false, false), (false, true), (true, true)] {
            let leaver = if armed_and_broken {
                armed(&catalog, "Components\\cannon1.txt")
            } else {
                scout()
            };
            let players = [(scout(), true), (scout(), true), (leaver, false)]
                .map(|(robot, game)| player(robot, game));
            let mut room = Room::open("box", BATTLE_ROYAL, &players, |app| {
                install(app, ID, enabled)
            });
            room.play();
            room.run(1.);
            if armed_and_broken {
                break_parts(&mut room, 2);
                room.run(1.);
                assert!(!robot(room.app(1), 2).damage.fragments.is_empty());
            }
            let guest = room.app(1);
            let remote = entities(guest, 2);
            let steps = guest.world().resource::<Stats>().steps;
            let resets = guest.world().resource::<Stats>().topology_resets;
            room.leave(2);
            let start = position(room.app(1), 1);
            let mut keys = room
                .app(1)
                .world_mut()
                .resource_mut::<ButtonInput<KeyCode>>();
            keys.press(KeyCode::ArrowUp);
            keys.press(KeyCode::KeyW);
            room.run(1.5);
            let guest = room.app(1);
            let stats = guest.world().resource::<Stats>();
            assert!(stats.steps > steps + 150, "prediction stopped");
            assert_eq!(guest.world().resource::<Multiplayer>().error, None);
            assert!(
                position(guest, 1).distance(start) > 0.3,
                "own robot stood still"
            );
            assert_eq!(gone(guest, &remote), !enabled);
            assert_eq!(taken_out(guest, 2), !enabled);
            // Without the robot, the guest predicts in a world without it.
            assert_eq!(stats.topology_resets > resets, !enabled);
        }
    }

    #[test]
    #[ignore = "requires original robots and arenas (RA2_GAME_DIR)"]
    fn a_watching_host_is_moved_off_a_robot_that_is_taken_out() {
        let mut room = room(false, KING_OF_THE_HILL, "king", [scout(), scout()]);
        room.request(0, Request::Sit(None));
        room.run(0.2);
        room.play();
        let watched = session(room.app(0)).watched;
        // Slot 1 is the first guest's.
        assert_eq!(watched, 1);
        room.leave(1);
        assert_eq!(session(room.app(0)).watched, 2);
    }
}
