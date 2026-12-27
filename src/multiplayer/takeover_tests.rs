//! What the host's computer does with the robot of a player who is gone or silent.
use super::*;
use crate::battle::{
    Phase, Session,
    ai_tests::{Duel, duel, start_hosting},
};
use service::PeerStatus;

const GUEST: PeerId = PeerId(3);
fn player(slot: u8, alias: &str, bot_name: &str) -> Player {
    Player {
        slot,
        computer: false,
        alias: alias.into(),
        team: "Team".into(),
        bot_name: bot_name.into(),
        digest: [slot; 32],
        size: 100,
        ready: true,
    }
}
fn host() -> Multiplayer {
    Multiplayer {
        host: true,
        screen: Screen::Playing,
        players: vec![player(0, "Host", "Rivet"), player(1, "Guest", "Scout")],
        // The guest's connection number is not their slot.
        seats: Seats::from([(HOST, Seat::Robot(0)), (GUEST, Seat::Robot(1))]),
        rules: HostRules {
            computer_stands_in: true,
            share_textures: false,
        },
        ..Default::default()
    }
}
fn set_silent(net: &mut Multiplayer, stale: bool) {
    net.peers = BTreeMap::from([(
        3,
        PeerStatus {
            stale,
            ..Default::default()
        },
    )]);
}

#[test]
fn departure_lines_say_who_left_and_what_happens_to_the_robot() {
    let mut battle = Session {
        phase: Phase::Playing,
        ..default()
    };
    let line = |net: &mut Multiplayer, how, battle: &Session| {
        net.departed(1, how, true, battle, Duration::from_secs(10));
        net.chat.log.all().next_back().unwrap().to_owned()
    };
    let mut net = host();
    assert_eq!(
        line(&mut net, Departure::Left, &battle),
        "Guest left. The computer drives Scout now."
    );
    assert_eq!(
        line(&mut net, Departure::Lost, &battle),
        "Guest lost connection. The computer drives Scout now."
    );
    // A destroyed robot, a finished match or a lobby has nothing left to drive.
    battle.eliminated[1] = true;
    assert_eq!(line(&mut net, Departure::Left, &battle), "Guest left.");
    battle.eliminated[1] = false;
    battle.phase = Phase::Finished(Some(0));
    assert_eq!(line(&mut net, Departure::Left, &battle), "Guest left.");
    battle.phase = Phase::Setup;
    net.screen = Screen::Lobby;
    assert_eq!(
        line(&mut net, Departure::Kicked, &battle),
        "Guest was removed by the host."
    );
    assert!(net.withdrawn.is_empty());
    // Under the original's rules the robot leaves with the player.
    net.screen = Screen::Playing;
    battle.phase = Phase::Playing;
    net.departed(1, Departure::Left, false, &battle, Duration::from_secs(10));
    assert_eq!(net.chat.log.all().next_back(), Some("Guest left."));
    assert!(net.withdrawn.contains(&1));
}

#[test]
fn an_eject_prompt_closes_when_its_player_leaves_first() {
    let mut net = host();
    net.ejecting = Some(1);
    let (settings, players) = (net.settings.clone(), net.players.clone());
    let mut seats = net.seats.clone();
    let rules = net.rules;
    net.update_roster(settings.clone(), rules, players.clone(), seats.clone(), 0);
    assert_eq!(net.ejecting, Some(1));
    seats.remove(&GUEST);
    net.update_roster(settings, rules, players[..1].to_vec(), seats, 0);
    assert_eq!(net.ejecting, None);
}

#[test]
fn a_guest_kicked_while_choosing_a_robot_lands_on_a_usable_browser() {
    let mut net = Multiplayer {
        host: false,
        peer: GUEST,
        screen: Screen::Lobby,
        picker: true,
        ..host()
    };
    net.disconnect();
    assert!(net.screen == Screen::Browse && !net.picker);
}

#[test]
fn the_computer_drives_departed_and_silent_players_only_on_the_host_that_allows_it() {
    let mut original = Multiplayer {
        rules: HostRules::default(),
        ..host()
    };
    set_silent(&mut original, true);
    assert!(!original.computer_drives(1));
    let mut net = host();
    assert!(!net.computer_drives(1));
    set_silent(&mut net, true);
    assert!(net.computer_drives(1) && !net.computer_drives(0));
    set_silent(&mut net, false);
    assert!(!net.computer_drives(1));
    net.players[1].computer = true;
    assert!(net.computer_drives(1));
    // A guest whose own link stalls must not take the host's robot for a computer.
    let mut guest = Multiplayer {
        peer: GUEST,
        host: false,
        ..host()
    };
    guest.peers = BTreeMap::from([(
        0,
        PeerStatus {
            stale: true,
            ..Default::default()
        },
    )]);
    assert!(!guest.computer_drives(0));
}

/// A guest's Scout four metres from the host's robot, under the systems the host runs.
fn hosted_match() -> (App, Entity, Vec3) {
    let Duel {
        mut app,
        body,
        target,
        ..
    } = duel("AI/Team0/Bot0.bot", Vec2::Y);
    {
        let mut s = app.world_mut().resource_mut::<Session>();
        s.network = true;
        let parts = &mut s.robots[0].damage.health.parts;
        *parts = vec![arena_core::health::PartHealth::new(100., true)];
    }
    app.insert_resource(host())
        .init_resource::<world::AuthoritativeInputs>()
        .init_resource::<ButtonInput<KeyCode>>();
    start_hosting(&mut app);
    (app, body, target)
}
fn seconds(app: &mut App, seconds: f64) {
    for _ in 0..(seconds / crate::STEP) as usize {
        app.update();
    }
}
fn position(app: &App, body: Entity) -> Vec3 {
    app.world().get::<Transform>(body).unwrap().translation
}

#[test]
#[ignore = "requires original Scout and garage assets (RA2_GAME_DIR)"]
fn the_host_can_drive_a_robot_with_two_critical_hits_but_not_three() {
    let (mut app, body, _) = hosted_match();
    let start = position(&app, body);
    app.world_mut().resource_mut::<Multiplayer>().players[1].computer = true;
    let mut session = app.world_mut().resource_mut::<Session>();
    let health = &mut session.robots[1].damage.health;
    for amount in [health.parts[0].current, 41., 41.] {
        health.apply(0, amount, Vec3::ZERO);
    }
    seconds(&mut app, 1.);
    assert!(
        position(&app, body).distance(start) > 0.5,
        "Scout did not drive"
    );
    app.world_mut().resource_mut::<Session>().robots[1]
        .damage
        .health
        .apply(0, 41., Vec3::ZERO);
    app.update();
    assert!(!app.world().resource::<Session>().robots[1].running);
}

#[test]
#[ignore = "requires original Scout and garage assets (RA2_GAME_DIR)"]
fn the_computer_fights_on_with_a_departed_players_robot_behind_the_hosts_menu() {
    let (mut app, body, target) = hosted_match();
    let start = position(&app, body);
    seconds(&mut app, 2.);
    assert!(
        position(&app, body).distance(start) < 0.05,
        "the computer drove a connected player's robot"
    );
    app.world_mut().resource_mut::<Navigation>().page = Page::Pause;
    app.world_mut().resource_mut::<Multiplayer>().players[1].computer = true;
    let mut closest = f32::MAX;
    for _ in 0..50 {
        seconds(&mut app, 0.1);
        closest = closest.min(position(&app, body).distance(target));
    }
    assert!(
        closest < start.distance(target) - 0.5,
        "the robot did not attack: {closest} m from its target"
    );
}

#[test]
#[ignore = "requires original Scout and garage assets (RA2_GAME_DIR)"]
fn the_computer_stands_in_for_a_silent_player_who_can_then_resume() {
    let (mut app, body, _) = hosted_match();
    let keys = app.world().resource::<Session>().robots[1]
        .document
        .as_ref()
        .unwrap()
        .controllers
        .iter()
        .map(|c| c.keys.len())
        .sum::<usize>();
    let input = |app: &mut App, sequence| {
        let now = app.world().resource::<Time<Real>>().elapsed_secs_f64();
        let wiring = Wiring {
            epoch: 0,
            generation: 0,
            sequence,
            levels: vec![0; keys],
            edges: vec![0; keys],
            redundant: vec![],
        };
        app.world_mut()
            .resource_mut::<Multiplayer>()
            .inputs
            .insert(1, (wiring, now));
    };
    let acknowledged = |app: &App| {
        app.world().resource::<world::AuthoritativeInputs>().peers[&1]
            .buffer
            .acknowledged
    };
    input(&mut app, 1);
    seconds(&mut app, 1.);
    let start = position(&app, body);
    set_silent(&mut app.world_mut().resource_mut::<Multiplayer>(), true);
    seconds(&mut app, 13.);
    assert!(
        position(&app, body).distance(start) > 0.25,
        "a silent player's robot would be counted out"
    );
    // The guest kept counting its own steps. Its next packet is accepted and it drives again.
    let resumed = acknowledged(&app) + 5;
    input(&mut app, resumed);
    set_silent(&mut app.world_mut().resource_mut::<Multiplayer>(), false);
    seconds(&mut app, 0.1);
    let inputs = app.world().resource::<world::AuthoritativeInputs>();
    assert_eq!(inputs.peers[&1].buffer.last.sequence, resumed);
    seconds(&mut app, 2.);
    let stopped = position(&app, body);
    seconds(&mut app, 2.);
    assert!(
        position(&app, body).distance(stopped) < 0.1,
        "the computer kept driving after the player came back"
    );
}
