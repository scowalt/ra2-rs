use super::*;
use crate::{
    battle::{Session, starts_as_computer},
    config::Config,
    content::robots::Entry,
};
use arena_core::match_rules::Mode;
use std::f32::consts::FRAC_PI_2;

fn player(slot: u8, computer: bool) -> Player {
    Player {
        slot,
        computer,
        alias: format!("P{slot}"),
        team: "Team".into(),
        bot_name: "Scout".into(),
        digest: [slot; 32],
        size: 100,
        ready: true,
    }
}
fn room(computers: &[bool]) -> Multiplayer {
    Multiplayer {
        host: true,
        players: (0..)
            .zip(computers)
            .map(|(slot, &computer)| player(slot, computer))
            .collect(),
        ..default()
    }
}

#[test]
fn slots_decide_the_role_offline_and_the_roster_online() {
    assert_eq!(
        [0, 1, 2, 3].map(|slot| starts_as_computer(None, slot)),
        [false, true, true, true]
    );
    let net = room(&[false, false, true, false]);
    assert_eq!(
        [0, 1, 2, 3].map(|slot| starts_as_computer(Some(&net), slot)),
        [false, false, true, false]
    );
}

#[test]
fn a_silent_player_is_still_a_player() {
    let mut net = room(&[false, false]);
    net.rules.computer_stands_in = true;
    net.seats = Seats::from([(HOST, Seat::Robot(0)), (PeerId(3), Seat::Robot(1))]);
    net.peers = BTreeMap::from([(
        3,
        service::PeerStatus {
            stale: true,
            ..default()
        },
    )]);
    assert!(net.computer_drives(1));
    assert!(!starts_as_computer(Some(&net), 1));
}

fn chassis_rotations_in_slots(
    robot: arena_core::robot::RobotDefinition,
    network: bool,
    net: Multiplayer,
) -> [Quat; 2] {
    let saved = robot.heading;
    let mut app = crate::garage::tests::garage_with(robot.clone());
    let arenas = crate::content::arenas::load(&crate::test_assets::game_dir()).unwrap();
    let context = app.world().resource::<crate::garage::Garage>().context;
    app.insert_resource(Config::load(std::path::Path::new("@embedded")).unwrap())
        .init_resource::<ButtonInput<KeyCode>>()
        .insert_resource(net)
        .insert_resource(Session {
            context,
            network,
            arena: arenas.iter().position(|a| a.key == "box").unwrap(),
            arenas,
            mode: Mode::Deathmatch,
            library: vec![Entry {
                path: std::path::PathBuf::new(),
                team: "Team".into(),
                team_key: "team".into(),
                logo: String::new(),
                motto: String::new(),
                robot: Arc::new(robot),
                textures: default(),
            }],
            selected: [Some(0), Some(0), None, None],
            start: true,
            ..default()
        })
        .add_systems(Update, battle::lifecycle);
    app.update();
    let session = app.world().resource::<Session>();
    assert_eq!(session.error, None);
    assert_eq!(session.robots.len(), 2);
    std::array::from_fn(|slot| {
        let robot = &session.robots[slot];
        assert_eq!(robot.document.as_ref().unwrap().heading, saved);
        let chassis = app.world().get::<Transform>(robot.bodies[0]).unwrap();
        robot.placement.unwrap().rotation.inverse() * chassis.rotation
    })
}

#[test]
#[ignore = "requires original Scout and arenas (RA2_GAME_DIR)"]
fn the_saved_heading_turns_players_and_not_computers() {
    let turned = Quat::from_rotation_y(FRAC_PI_2);
    let ahead = Quat::IDENTITY;
    for (name, network, computers, expected) in [
        (
            "offline ignores the previous room",
            false,
            [true, false],
            [turned, ahead],
        ),
        (
            "online, two players",
            true,
            [false, false],
            [turned, turned],
        ),
        ("online, one computer", true, [false, true], [turned, ahead]),
    ] {
        let mut scout = crate::test_assets::robot("AI/Team0/Bot0.bot");
        scout.heading = FRAC_PI_2;
        let rotations = chassis_rotations_in_slots(scout, network, room(&computers));
        for (slot, (start, expected)) in rotations.into_iter().zip(expected).enumerate() {
            assert!(
                start.angle_between(expected) < 0.01,
                "{name}, slot {slot}: {start} instead of {expected}"
            );
        }
    }
}

#[test]
#[ignore = "requires original Roly Poly, LugNut, AI bindings and arenas (RA2_GAME_DIR)"]
fn a_computer_starts_with_its_scripted_nose_forward() {
    for (path, nose) in [
        ("AI/Team1/Bot0.bot", std::f32::consts::PI),
        ("AI/Team9/Bot1.bot", -FRAC_PI_2), // LugNut, format 1.07 without a saved heading
    ] {
        let robot = crate::test_assets::robot(path);
        let saved = robot.heading;
        let [player, computer] = chassis_rotations_in_slots(robot, false, Multiplayer::default());
        assert!(
            player.angle_between(Quat::from_rotation_y(saved)) < 0.01,
            "{path}"
        );
        assert!(
            computer.angle_between(Quat::from_rotation_y(nose)) < 0.01,
            "{path}: {computer}"
        );
    }
}
