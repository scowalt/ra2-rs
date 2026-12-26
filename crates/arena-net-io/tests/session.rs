use arena_net::{session::*, transport::*, *};
use arena_net_io::session::{Node, Notice, Request, Stage};
fn settings() -> Settings {
    Settings {
        name: "LAN match".into(),
        arena: "combatarena".into(),
        mode: 1,
        minutes: 5,
        hazards: true,
        weight: None,
    }
}
const TAKEOVER: HostRules = HostRules {
    computer_stands_in: true,
    share_textures: false,
};
fn player(slot: u8) -> Player {
    Player {
        slot,
        computer: false,
        alias: format!("P{slot}"),
        team: "Custom team".into(),
        bot_name: format!("BOT{slot}"),
        digest: [0; 32],
        size: 0,
        ready: false,
    }
}
#[test]
fn native_lobby_transfers_custom_bots_and_starts_only_after_all_worlds_are_loaded() {
    let mut profile = NetworkProfile::ideal();
    profile.upstream_ms = 100;
    profile.downstream_ms = 100;
    profile.jitter_ms = 20;
    profile.loss_per_10000 = 500;
    profile.duplicate_per_10000 = 200;
    let mut wire = VirtualWire::new(profile, 41);
    let mut host = Node::new(HOST, settings()).unwrap();
    let mut a = Node::new(PeerId(1), settings()).unwrap();
    let mut b = Node::new(PeerId(2), settings()).unwrap();
    host.add_peer(PeerId(1), SessionId(1), 0).unwrap();
    a.add_peer(HOST, SessionId(1), 0).unwrap();
    host.add_peer(PeerId(2), SessionId(2), 0).unwrap();
    b.add_peer(HOST, SessionId(2), 0).unwrap();
    let bots = (0..3)
        .map(|slot| {
            (0..(16000 + slot * 100))
                .map(|i| ((i + slot) % 251) as u8)
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    host.request(Request::Select(player(0), bots[0].clone(), vec![]))
        .unwrap();
    // A guest cannot pick a robot before the first roster gives them a slot.
    assert!(
        a.request(Request::Select(player(1), bots[1].clone(), vec![]))
            .is_err()
    );
    for t in 1..=240 {
        let now = t * 1_000_000 / HZ;
        for n in [&mut host, &mut a, &mut b] {
            n.pump(now, &mut wire).unwrap();
        }
    }
    a.request(Request::Select(player(1), bots[1].clone(), vec![]))
        .unwrap();
    b.request(Request::Select(player(2), bots[2].clone(), vec![]))
        .unwrap();
    assert!(host.request(Request::Start).is_err());
    for t in 241..=1800 {
        let now = t * 1_000_000 / HZ;
        host.pump(now, &mut wire).unwrap();
        a.pump(now, &mut wire).unwrap();
        b.pump(now, &mut wire).unwrap();
        host.notices.clear();
        a.notices.clear();
        b.notices.clear();
    }
    for node in [&host, &a, &b] {
        assert_eq!(node.players.len(), 3);
        for bot in &bots {
            let d = *blake3::hash(bot).as_bytes();
            assert_eq!(node.bots.get(&d), Some(bot));
        }
    }
    host.request(Request::Ready(true)).unwrap();
    a.request(Request::Ready(true)).unwrap();
    b.request(Request::Ready(true)).unwrap();
    for t in 1801..=1920 {
        let now = t * 1_000_000 / HZ;
        for n in [&mut host, &mut a, &mut b] {
            n.pump(now, &mut wire).unwrap();
            n.notices.clear();
        }
    }
    assert!(host.can_start());
    host.request(Request::Start).unwrap();
    assert_eq!(host.stage, Stage::Loading);
    assert!(host.add_peer(PeerId(3), SessionId(3), 16_000_000).is_err());
    for t in 1921..=2040 {
        let now = t * 1_000_000 / HZ;
        for n in [&mut host, &mut a, &mut b] {
            n.pump(now, &mut wire).unwrap();
        }
    }
    let epoch = host.epoch;
    host.request(Request::Loaded(epoch)).unwrap();
    a.request(Request::Loaded(epoch)).unwrap();
    for t in 2041..=2100 {
        let now = t * 1_000_000 / HZ;
        for n in [&mut host, &mut a, &mut b] {
            n.pump(now, &mut wire).unwrap();
        }
    }
    assert_eq!(
        host.stage,
        Stage::Loading,
        "a slow third loader was skipped"
    );
    b.request(Request::Loaded(epoch)).unwrap();
    for t in 2101..=2220 {
        let now = t * 1_000_000 / HZ;
        for n in [&mut host, &mut a, &mut b] {
            n.pump(now, &mut wire).unwrap();
        }
    }
    for node in [&host, &a, &b] {
        assert_eq!(node.stage, Stage::Playing);
        assert!(
            node.notices
                .iter()
                .any(|n| matches!(n,Notice::Begin(e) if *e==epoch))
        );
    }
    // Native control levels and counters survive duplicates; only this connection's slot is writable.
    a.request(Request::Wiring(Wiring {
        generation: 0,
        redundant: vec![],
        epoch,
        sequence: 4,
        levels: vec![255, 0],
        edges: vec![1, 0],
    }))
    .unwrap();
    a.request(Request::Wiring(Wiring {
        generation: 0,
        redundant: vec![],
        epoch,
        sequence: 3,
        levels: vec![0, 0],
        edges: vec![0, 0],
    }))
    .unwrap();
    host.request(Request::Pause(17, true)).unwrap();
    for t in 2221..=2400 {
        let now = t * 1_000_000 / HZ;
        for n in [&mut host, &mut a, &mut b] {
            n.pump(now, &mut wire).unwrap();
        }
    }
    assert_eq!(host.inputs[&1].sequence, 4);
    assert!(a.request(Request::Pause(18, false)).is_err());
    assert!(
        a.notices
            .iter()
            .any(|n| matches!(n, Notice::Pause(17, true)))
    );
    host.request(Request::ReturnLobby).unwrap();
    for t in 2401..=2520 {
        let now = t * 1_000_000 / HZ;
        for n in [&mut host, &mut a, &mut b] {
            n.pump(now, &mut wire).unwrap();
        }
    }
    assert_eq!(host.stage, Stage::Lobby);
    assert_eq!(a.stage, Stage::Lobby);
    assert_eq!(b.stage, Stage::Lobby);
    assert!(host.players.values().all(|p| !p.ready));
    assert!(!host.can_start());
    host.request(Request::Leave).unwrap();
    for t in 2521..=2640 {
        let now = t * 1_000_000 / HZ;
        for n in [&mut host, &mut a, &mut b] {
            n.pump(now, &mut wire).unwrap();
        }
    }
    assert_eq!(a.stage, Stage::Closed);
    assert_eq!(b.stage, Stage::Closed);
}
#[test]
fn bot_selection_cannot_change_in_a_match() {
    let mut node = Node::new(HOST, settings()).unwrap();
    node.add_peer(PeerId(1), SessionId(1), 0).unwrap();
    node.stage = Stage::Playing;
    assert!(
        node.request(Request::Select(player(0), vec![1; 32], vec![]))
            .is_err()
    );
}

#[test]
fn input_generation_accepts_restarted_sequences_and_rejects_late_or_future_pulses() {
    let mut host = Node::new(HOST, settings()).unwrap();
    let mut client = Node::new(PeerId(1), settings()).unwrap();
    host.add_peer(PeerId(1), SessionId(5), 0).unwrap();
    client.add_peer(HOST, SessionId(5), 0).unwrap();
    host.stage = Stage::Playing;
    client.stage = Stage::Playing;
    let mut wire = VirtualWire::new(NetworkProfile::ideal(), 1);
    let packet = |generation, sequence| Wiring {
        epoch: 0,
        generation,
        sequence,
        levels: vec![255],
        edges: vec![1],
        redundant: vec![],
    };
    client.request(Request::Wiring(packet(0, 200))).unwrap();
    for t in 1..=10 {
        client.pump(t * 10_000, &mut wire).unwrap();
        host.pump(t * 10_000, &mut wire).unwrap();
    }
    assert_eq!(host.inputs[&1].sequence, 200);
    let frame = Frame {
        epoch: 0,
        input_generation: 2,
        tick: 240,
        phase: 2,
        phase_time: 0.,
        paused: false,
        remaining: 300.,
        scores: [0.; 4],
        eliminated: [false; 4],
        immobility_countdown: [0; 4],
        counted_out: [false; 4],
        winners: [false; 4],
        bodies: vec![],
        robots: vec![],
        traps: vec![],
    };
    host.request(Request::Frame(frame)).unwrap();
    for command in [packet(2, 1), packet(0, 201), packet(100, 999)] {
        client.request(Request::Wiring(command)).unwrap();
    }
    for t in 11..=20 {
        client.pump(t * 10_000, &mut wire).unwrap();
        host.pump(t * 10_000, &mut wire).unwrap();
    }
    assert_eq!(
        (host.inputs[&1].generation, host.inputs[&1].sequence),
        (2, 1)
    );
    client.request(Request::Wiring(packet(2, 2))).unwrap();
    for t in 21..=30 {
        client.pump(t * 10_000, &mut wire).unwrap();
        host.pump(t * 10_000, &mut wire).unwrap();
    }
    assert_eq!(host.inputs[&1].sequence, 2);
}

#[test]
fn host_computers_fill_slots_without_network_load_acknowledgements() {
    let mut host = Node::new(HOST, settings()).unwrap();
    host.request(Request::Select(player(0), vec![1; 100], vec![]))
        .unwrap();
    for slot in 1..3 {
        host.request(Request::Computer(player(slot), vec![slot; 100], vec![]))
            .unwrap();
        assert!(host.players[&slot].computer && host.players[&slot].ready);
    }
    host.request(Request::Ready(true)).unwrap();
    assert!(host.can_start());
    assert!(
        host.request(Request::Computer(player(0), vec![2; 100], vec![]))
            .is_err()
    );
    host.request(Request::Eject(2)).unwrap();
    assert!(!host.can_start());
    host.request(Request::Computer(player(2), vec![2; 100], vec![]))
        .unwrap();
    host.request(Request::Start).unwrap();
    host.request(Request::Loaded(host.epoch)).unwrap();
    assert_eq!(host.stage, Stage::Playing);
    host.request(Request::ReturnLobby).unwrap();
    assert!(host.players[&1].ready && host.players[&1].computer);
    assert!(host.players[&2].ready && host.players[&2].computer);
}

#[test]
fn renamed_peers_chat_under_the_server_alias_and_computers_reach_clients() {
    let mut wire = VirtualWire::new(NetworkProfile::ideal(), 72);
    let mut host = Node::new(HOST, settings()).unwrap();
    let mut client = Node::new(PeerId(1), settings()).unwrap();
    host.add_peer(PeerId(1), SessionId(1), 0).unwrap();
    client.add_peer(HOST, SessionId(1), 0).unwrap();
    host.request(Request::Select(player(0), vec![0; 100], vec![]))
        .unwrap();
    for t in 1..20 {
        host.pump(t * 10000, &mut wire).unwrap();
        client.pump(t * 10000, &mut wire).unwrap();
    }
    client
        .request(Request::Select(player(1), vec![1; 100], vec![]))
        .unwrap();
    host.request(Request::Computer(player(2), vec![2; 100], vec![]))
        .unwrap();
    assert!(
        client
            .request(Request::Computer(player(3), vec![3; 100], vec![]))
            .is_err()
    );
    for t in 20..300 {
        host.pump(t * 10000, &mut wire).unwrap();
        client.pump(t * 10000, &mut wire).unwrap();
    }
    assert!(client.players[&2].computer);
    assert!(client.bots.contains_key(&host.players[&2].digest));
    client.request(Request::Ready(true)).unwrap();
    client.request(Request::Alias("Новое имя".into())).unwrap();
    client.request(Request::Chat("hello".into())).unwrap();
    host.request(Request::Alias("Host name".into())).unwrap();
    host.request(Request::Ready(true)).unwrap();
    for t in 300..600 {
        host.pump(t * 10000, &mut wire).unwrap();
        client.pump(t * 10000, &mut wire).unwrap();
    }
    assert_eq!(host.players[&1].alias, "Новое имя");
    assert!(host.players[&1].ready);
    assert!(host.notices.iter().any(
        |n| matches!(n, Notice::Chat(alias, text) if alias == "Новое имя" && text == "hello")
    ));
    assert!(client.notices.iter().any(
        |n| matches!(n, Notice::Chat(alias, text) if alias == "Новое имя" && text == "hello")
    ));
    assert!(host.can_start());
    host.request(Request::Start).unwrap();
    for t in 600..650 {
        host.pump(t * 10000, &mut wire).unwrap();
        client.pump(t * 10000, &mut wire).unwrap();
    }
    host.request(Request::Loaded(host.epoch)).unwrap();
    assert_eq!(host.stage, Stage::Loading);
    client.request(Request::Loaded(client.epoch)).unwrap();
    for t in 650..700 {
        host.pump(t * 10000, &mut wire).unwrap();
        client.pump(t * 10000, &mut wire).unwrap();
    }
    assert_eq!(host.stage, Stage::Playing);
    assert_eq!(client.stage, Stage::Playing);
    let peers = host.peer_latencies(7_000_000);
    assert_eq!(peers.len(), 1);
    assert_eq!(peers[0].0, 1);
    assert!(peers[0].1.is_some() && !peers[0].2);
    assert!(host.peer_latencies(12_000_000)[0].2);
    assert!(client.peer_rtt_us.contains_key(&0));
}

/// Runs host and guests on one ideal wire. Notices stay queued for the assertions.
struct Lobby {
    host: Node,
    guests: Vec<Node>,
    wire: VirtualWire,
    now: u64,
}
impl Lobby {
    fn new(settings: Settings, guests: u64) -> Self {
        let mut host = Node::new(HOST, settings.clone()).unwrap();
        let guests = (1..=guests)
            .map(|id| {
                let mut guest = Node::new(PeerId(id), settings.clone()).unwrap();
                host.add_peer(PeerId(id), SessionId(id as u128), 0).unwrap();
                guest.add_peer(HOST, SessionId(id as u128), 0).unwrap();
                guest
            })
            .collect();
        let mut lobby = Self {
            host,
            guests,
            wire: VirtualWire::new(NetworkProfile::ideal(), 5),
            now: 0,
        };
        lobby.run();
        lobby
    }
    fn run(&mut self) {
        for _ in 0..60 {
            self.now += 10_000;
            self.host.pump(self.now, &mut self.wire).unwrap();
            for guest in &mut self.guests {
                guest.pump(self.now, &mut self.wire).unwrap();
            }
        }
    }
    fn all(&self) -> impl Iterator<Item = &Node> {
        std::iter::once(&self.host).chain(&self.guests)
    }
    /// Everybody with a robot slot picks a robot and is ready.
    fn ready(&mut self) {
        for node in std::iter::once(&mut self.host).chain(&mut self.guests) {
            if let Some(slot) = node.slot(node.local) {
                node.request(Request::Select(player(slot), vec![slot; 100], vec![]))
                    .unwrap();
            }
        }
        self.run();
        for node in std::iter::once(&mut self.host).chain(&mut self.guests) {
            if node.slot(node.local).is_some() {
                node.request(Request::Ready(true)).unwrap();
            }
        }
        self.run();
    }
    fn load(&mut self, guest: usize) {
        let epoch = self.host.epoch;
        self.guests[guest].request(Request::Loaded(epoch)).unwrap();
        self.run();
    }
}
fn duel() -> Settings {
    Settings {
        mode: 0,
        ..settings()
    }
}
fn watching(node: &Node) -> Vec<(u64, &str)> {
    node.seats
        .iter()
        .filter_map(|(peer, seat)| match seat {
            Seat::Spectator { alias } => Some((peer.0, alias.as_str())),
            Seat::Robot(_) => None,
        })
        .collect()
}

#[test]
fn guests_beyond_the_robot_slots_watch_and_never_hold_up_the_start() {
    let mut lobby = Lobby::new(duel(), 3);
    lobby.guests[2]
        .request(Request::Alias("Ann".into()))
        .unwrap();
    lobby.run();
    for node in lobby.all() {
        assert_eq!(node.players.len(), 2);
        assert_eq!(watching(node), [(2, "Player 3"), (3, "Ann")]);
    }
    lobby.ready();
    // Spectators received both robots, so the start does not wait for anything else.
    for guest in &lobby.guests {
        assert!(
            guest
                .players
                .values()
                .all(|p| guest.bots.contains_key(&p.digest))
        );
    }
    assert!(lobby.host.can_start());
    // Requests that only make sense with a robot do nothing.
    lobby.guests[2].request(Request::Ready(true)).unwrap();
    assert!(
        lobby.guests[2]
            .request(Request::Select(player(0), vec![9; 100], vec![]))
            .is_err()
    );
    lobby.run();
    assert_eq!(lobby.host.players.len(), 2);
    lobby.host.request(Request::Start).unwrap();
    lobby.host.request(Request::Loaded(1)).unwrap();
    lobby.run();
    lobby.load(0);
    lobby.load(1);
    assert_eq!(lobby.host.stage, Stage::Loading, "a spectator still loads");
    lobby.load(2);
    assert!(lobby.all().all(|n| n.stage == Stage::Playing));

    // A spectator's input never reaches a robot.
    let input = Wiring {
        epoch: 1,
        generation: 0,
        sequence: 1,
        levels: vec![255],
        edges: vec![1],
        redundant: vec![],
    };
    lobby.guests[1]
        .request(Request::Wiring(input.clone()))
        .unwrap();
    lobby.run();
    assert!(lobby.host.inputs.is_empty());
    lobby.guests[0].request(Request::Wiring(input)).unwrap();
    lobby.run();
    assert_eq!(lobby.host.inputs.keys().collect::<Vec<_>>(), [&1]);
}

#[test]
fn match_chat_reaches_everybody_and_a_leaving_spectator_does_not_end_the_match() {
    let mut lobby = Lobby::new(duel(), 3);
    lobby.host.request(Request::Rules(TAKEOVER)).unwrap();
    lobby.ready();
    lobby.host.request(Request::Start).unwrap();
    lobby.host.request(Request::Loaded(1)).unwrap();
    lobby.run();
    lobby.load(0);
    lobby.load(1);
    // The last one everybody waits for gives up while loading.
    let mut gone = lobby.guests.pop().unwrap();
    gone.request(Request::Leave).unwrap();
    gone.pump(lobby.now, &mut lobby.wire).unwrap();
    lobby.run();
    assert!(lobby.all().all(|n| n.stage == Stage::Playing));

    lobby.guests[1]
        .request(Request::Alias("Bob".into()))
        .unwrap();
    lobby.guests[1]
        .request(Request::Chat("ж".repeat(200)))
        .unwrap();
    lobby.run();
    for node in lobby.all() {
        assert!(node.notices.iter().any(|n| {
            matches!(n, Notice::Chat(alias, text) if alias == "Bob" && *text == "ж".repeat(128))
        }));
    }
    let mut gone = lobby.guests.pop().unwrap();
    gone.request(Request::Leave).unwrap();
    gone.pump(lobby.now, &mut lobby.wire).unwrap();
    lobby.run();
    assert!(lobby.all().all(|n| n.stage == Stage::Playing));
    assert!(lobby.all().all(|n| watching(n).is_empty()));
    // Somebody who only watched is not announced. A driver is, and the computer takes over.
    assert!(lobby.all().all(|n| departures(n).is_empty()));
    let mut gone = lobby.guests.pop().unwrap();
    gone.request(Request::Leave).unwrap();
    gone.pump(lobby.now, &mut lobby.wire).unwrap();
    lobby.run();
    assert_eq!(lobby.host.stage, Stage::Playing);
    assert_eq!(departures(&lobby.host), [(1, Departure::Left, true)]);
    assert!(lobby.host.players[&1].computer);
}

#[test]
fn departures_follow_the_robot_slot_and_not_the_connection() {
    // Four slots, and two robots are enough to start.
    let mut lobby = Lobby::new(
        Settings {
            mode: 3,
            ..settings()
        },
        3,
    );
    lobby.host.request(Request::Rules(TAKEOVER)).unwrap();
    // The host watches, so guest 1 drives slot 0 and guest 3 slot 1.
    lobby.host.request(Request::Sit(None)).unwrap();
    for guest in 0..2 {
        lobby.guests[guest].request(Request::Sit(None)).unwrap();
        lobby.run();
    }
    lobby.guests[0].request(Request::Sit(Some(0))).unwrap();
    lobby.guests[2].request(Request::Sit(None)).unwrap();
    lobby.run();
    lobby.guests[2].request(Request::Sit(Some(1))).unwrap();
    lobby.guests[1].request(Request::Sit(Some(2))).unwrap();
    lobby.run();
    lobby.ready();
    assert!(lobby.host.can_start());
    // The first slot can be kicked when the host does not hold it.
    lobby.host.request(Request::Eject(0)).unwrap();
    lobby.run();
    assert_eq!(lobby.guests[0].stage, Stage::Closed);
    assert_eq!(
        lobby.host.players.keys().copied().collect::<Vec<_>>(),
        [1, 2]
    );
    lobby.host.request(Request::Start).unwrap();
    lobby.host.request(Request::Loaded(1)).unwrap();
    lobby.run();
    lobby.load(1);
    // Guest 3 gives up while loading: the computer gets slot 1, not slot 3.
    let mut gone = lobby.guests.pop().unwrap();
    gone.request(Request::Leave).unwrap();
    gone.pump(lobby.now, &mut lobby.wire).unwrap();
    lobby.run();
    for node in [&lobby.host, &lobby.guests[1]] {
        assert_eq!(node.stage, Stage::Playing);
        // A kick in the lobby only frees the slot, whatever the rule says.
        assert_eq!(
            departures(node),
            [(0, Departure::Kicked, false), (1, Departure::Left, true)]
        );
        assert!(node.players[&1].computer && !node.players[&2].computer);
    }
    lobby.host.request(Request::ReturnLobby).unwrap();
    lobby.run();
    assert_eq!(lobby.guests[1].stage, Stage::Lobby);
    assert_eq!(lobby.host.players.keys().collect::<Vec<_>>(), [&2]);
}

#[test]
fn people_change_between_driving_and_watching_only_in_the_lobby() {
    let mut lobby = Lobby::new(duel(), 2);
    lobby.ready();
    let digest = lobby.host.players[&1].digest;
    // Slot 1 is taken: guest 2 keeps watching.
    lobby.guests[1].request(Request::Sit(Some(1))).unwrap();
    lobby.run();
    assert_eq!(watching(&lobby.host), [(2, "Player 3")]);
    lobby.guests[0].request(Request::Sit(None)).unwrap();
    lobby.run();
    assert_eq!(watching(&lobby.host), [(1, "P1"), (2, "Player 3")]);
    assert!(!lobby.host.players.contains_key(&1) && !lobby.host.can_start());
    lobby.guests[1].request(Request::Sit(Some(1))).unwrap();
    lobby.run();
    for node in lobby.all() {
        assert_eq!(node.slot(PeerId(2)), Some(1));
        assert_eq!(watching(node), [(1, "P1")]);
        let p = &node.players[&1];
        assert_eq!(p.alias, "Player 3");
        // The newcomer does not inherit the previous robot.
        assert!(!p.ready && p.size == 0 && p.digest != digest);
    }
    // The host can watch two guests, or a computer, fight.
    lobby.host.request(Request::Sit(None)).unwrap();
    lobby.guests[0].request(Request::Sit(Some(0))).unwrap();
    lobby.run();
    assert_eq!(watching(&lobby.guests[0]), [(0, "P0")]);
    assert_eq!(lobby.guests[0].slot(PeerId(1)), Some(0));
    lobby.ready();
    assert!(lobby.host.can_start());
    lobby.host.request(Request::Start).unwrap();
    lobby.guests[1].request(Request::Sit(None)).unwrap();
    lobby.run();
    assert_eq!(lobby.host.players.len(), 2);
    assert_eq!(lobby.host.stage, Stage::Loading);
}

#[test]
fn an_offer_for_a_robot_given_up_meanwhile_does_not_break_the_session() {
    let mut lobby = Lobby::new(duel(), 1);
    // The host's request for the first robot crosses the guest's change of mind.
    lobby.guests[0]
        .request(Request::Select(player(1), vec![1; 5000], vec![]))
        .unwrap();
    lobby.guests[0]
        .request(Request::Select(player(1), vec![2; 5000], vec![]))
        .unwrap();
    lobby.guests[0].request(Request::Sit(None)).unwrap();
    lobby.run();
    assert_eq!(watching(&lobby.host).len(), 1);
    lobby.guests[0].request(Request::Sit(Some(1))).unwrap();
    lobby.run();
    lobby.ready();
    assert!(lobby.host.can_start());
}

fn robot(seed: usize, size: usize) -> Vec<u8> {
    (0..size).map(|i| ((i + seed) % 251) as u8).collect()
}
fn slow() -> NetworkProfile {
    let mut profile = NetworkProfile::ideal();
    profile.upstream_ms = 30;
    profile.downstream_ms = 30;
    profile
}
impl Lobby {
    fn until(&mut self, seconds: u64, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..seconds * 200 {
            if done(self) {
                return;
            }
            self.now += 5_000;
            self.host.pump(self.now, &mut self.wire).unwrap();
            for guest in &mut self.guests {
                guest.pump(self.now, &mut self.wire).unwrap();
            }
        }
        panic!("{what} did not happen within {seconds} s");
    }
    fn pass(&mut self, ms: u64) {
        let end = self.now + ms * 1000;
        while self.now < end {
            self.now += 5_000;
            self.host.pump(self.now, &mut self.wire).unwrap();
            for guest in &mut self.guests {
                guest.pump(self.now, &mut self.wire).unwrap();
            }
        }
    }
}

#[test]
fn guests_with_the_same_robot_share_one_upload_even_if_its_sender_leaves() {
    let bot = robot(0, 300_000);
    let digest = *blake3::hash(&bot).as_bytes();
    for between in [0, 5, 100, 300] {
        for sender_leaves in [false, true] {
            let mut lobby = Lobby::new(settings(), 2);
            lobby.wire = VirtualWire::new(slow(), 41);
            let pick = |lobby: &mut Lobby, guest: usize| {
                let request = Request::Select(player(0), bot.clone(), vec![]);
                lobby.guests[guest].request(request).unwrap();
            };
            pick(&mut lobby, 0);
            lobby.pass(between);
            pick(&mut lobby, 1);
            lobby.pass(100);
            assert!(!lobby.host.bots.contains_key(&digest), "already uploaded");
            if sender_leaves {
                lobby.host.drop_peer(PeerId(1), Departure::Left).unwrap();
                lobby.guests.remove(0);
            }
            lobby.until(20, "The upload", |l| l.host.bots.contains_key(&digest));
        }
    }
}

#[test]
fn a_full_lobby_survives_drivers_who_keep_changing_robots() {
    let mut lobby = Lobby::new(settings(), MAX_PEERS as u64 - 1);
    lobby.wire = VirtualWire::new(slow(), 7);
    let bots = (0..6).map(|n| robot(n, 200_000)).collect::<Vec<_>>();
    let mut random = 0x9E37_79B9_7F4A_7C15u64;
    let mut roll = |sides: u64| {
        random ^= random << 13;
        random ^= random >> 7;
        random ^= random << 17;
        random % sides
    };
    // Few robots and many picks: people share robots, give them up and come back to them.
    for _ in 0..60 {
        let bot = bots[roll(6) as usize].clone();
        let driver = roll(4) as usize;
        let node = match driver {
            0 => &mut lobby.host,
            n => &mut lobby.guests[n - 1],
        };
        node.request(Request::Select(player(0), bot, vec![]))
            .unwrap();
        lobby.pass(roll(400));
    }
    lobby.pass(200);
    for node in std::iter::once(&mut lobby.host).chain(&mut lobby.guests[..3]) {
        node.request(Request::Ready(true)).unwrap();
    }
    lobby.until(60, "The start", |l| l.host.can_start());
}

/// A host and its guests over one deterministic wire. A guest set to `None` is a crashed game.
struct Room {
    host: Node,
    guests: [Option<Node>; 2],
    wire: VirtualWire,
    now: u64,
}
fn bot(slot: u8) -> Vec<u8> {
    vec![slot + 1; 16_000]
}
fn bad_network() -> NetworkProfile {
    NetworkProfile {
        upstream_ms: 100,
        downstream_ms: 100,
        jitter_ms: 20,
        loss_per_10000: 500,
        duplicate_per_10000: 200,
        ..NetworkProfile::ideal()
    }
}
impl Room {
    fn lobby(profile: NetworkProfile) -> Self {
        let mut room = Self {
            host: Node::new(HOST, settings()).unwrap(),
            guests: [None, None],
            wire: VirtualWire::new(profile, 41),
            now: 0,
        };
        room.host
            .request(Request::Select(player(0), bot(0), vec![]))
            .unwrap();
        room.host.request(Request::Ready(true)).unwrap();
        room.join(1, 1);
        room.join(2, 2);
        room.run(15.);
        assert!(room.host.can_start());
        room
    }
    fn join(&mut self, slot: u8, session: u128) {
        let peer = PeerId(slot.into());
        let mut guest = Node::new(peer, settings()).unwrap();
        self.host
            .add_peer(peer, SessionId(session), self.now)
            .unwrap();
        guest.add_peer(HOST, SessionId(session), self.now).unwrap();
        self.guests[slot as usize - 1] = Some(guest);
        // A guest picks a robot once the host has given them a slot.
        while self.guest(slot).slot(peer).is_none() {
            self.run(0.05);
        }
        let guest = self.guest(slot);
        guest
            .request(Request::Select(player(slot), bot(slot), vec![]))
            .unwrap();
        guest.request(Request::Ready(true)).unwrap();
    }
    fn loading(profile: NetworkProfile, rules: HostRules) -> Self {
        let mut room = Self::lobby(profile);
        room.host.request(Request::Rules(rules)).unwrap();
        room.host.request(Request::Start).unwrap();
        room.run(2.);
        room
    }
    fn playing(profile: NetworkProfile, rules: HostRules) -> Self {
        let mut room = Self::loading(profile, rules);
        let epoch = room.host.epoch;
        room.host.request(Request::Loaded(epoch)).unwrap();
        for slot in 1..=2 {
            room.guest(slot).request(Request::Loaded(epoch)).unwrap();
        }
        room.run(2.);
        assert_eq!(room.host.stage, Stage::Playing);
        room
    }
    fn guest(&mut self, slot: u8) -> &mut Node {
        self.guests[slot as usize - 1].as_mut().unwrap()
    }
    fn run(&mut self, seconds: f64) {
        for _ in 0..(seconds * HZ as f64) as u64 {
            self.now += 1_000_000 / HZ;
            self.host.pump(self.now, &mut self.wire).unwrap();
            for (i, guest) in self.guests.iter_mut().enumerate() {
                match guest {
                    Some(guest) => guest.pump(self.now, &mut self.wire).unwrap(),
                    // Nobody reads these packets. Left queued, they would fill the shared wire.
                    None => drop(self.wire.receive(self.now, PeerId(i as u64 + 1))),
                }
            }
        }
    }
    fn send_frame(&mut self, tick: u64) {
        let frame = Frame {
            epoch: self.host.epoch,
            input_generation: 0,
            tick,
            phase: 2,
            phase_time: 0.,
            paused: false,
            remaining: 300.,
            scores: [0.; 4],
            eliminated: [false; 4],
            immobility_countdown: [0; 4],
            counted_out: [false; 4],
            winners: [false; 4],
            bodies: vec![],
            robots: vec![],
            traps: vec![],
        };
        self.host.request(Request::Frame(frame)).unwrap();
    }
}
fn departures(node: &Node) -> Vec<(u8, Departure, bool)> {
    node.notices
        .iter()
        .filter_map(|n| match n {
            Notice::Departed(slot, how, computer) => Some((*slot, *how, *computer)),
            _ => None,
        })
        .collect()
}
fn ending(node: &Node) -> Option<&str> {
    node.notices.iter().find_map(|n| match n {
        Notice::Disconnected(reason) => Some(reason.as_str()),
        _ => None,
    })
}

#[test]
fn a_player_who_leaves_a_match_is_replaced_by_the_computer_and_freed_after_it() {
    let mut room = Room::playing(bad_network(), TAKEOVER);
    let epoch = room.host.epoch;
    let input = Wiring {
        epoch,
        generation: 0,
        sequence: 1,
        levels: vec![255],
        edges: vec![1],
        redundant: vec![],
    };
    room.guest(1).request(Request::Wiring(input)).unwrap();
    room.guest(1).request(Request::Leave).unwrap();
    room.run(2.);
    assert_eq!(room.host.stage, Stage::Playing);
    assert!(!room.host.inputs.contains_key(&1));
    assert_eq!(room.guest(2).stage, Stage::Playing);
    for node in [&room.host, room.guests[1].as_ref().unwrap()] {
        assert_eq!(departures(node), [(1, Departure::Left, true)]);
        assert_eq!(ending(node), None);
        assert_eq!(node.players.len(), 3);
        assert!(node.players[&1].computer);
        assert_eq!(node.players[&1].digest, *blake3::hash(&bot(1)).as_bytes());
        assert!(!node.players[&2].computer);
    }
    // The other guest still plays: snapshots and pauses arrive.
    for tick in 1..20 {
        room.send_frame(tick);
        room.run(0.05);
    }
    room.host.request(Request::Pause(20, true)).unwrap();
    room.run(1.);
    let notices = &room.guest(2).notices;
    assert!(notices.iter().any(|n| matches!(n, Notice::Frame(_))));
    assert!(notices.iter().any(|n| matches!(n, Notice::Pause(20, true))));

    room.host.request(Request::ReturnLobby).unwrap();
    room.run(1.);
    for node in [&room.host, room.guests[1].as_ref().unwrap()] {
        assert_eq!(node.stage, Stage::Lobby);
        assert_eq!(node.players.keys().copied().collect::<Vec<_>>(), [0, 2]);
    }
    // The same player can come back for the next match.
    room.join(1, 9);
    room.host.request(Request::Ready(true)).unwrap();
    room.guest(2).request(Request::Ready(true)).unwrap();
    room.run(10.);
    assert!(room.host.can_start());
}

#[test]
fn a_crashed_player_times_out_without_ending_the_match_even_when_nobody_else_is_left() {
    let mut room = Room::playing(bad_network(), TAKEOVER);
    room.guests[0] = None;
    room.run(14.);
    assert!(departures(&room.host).is_empty());
    assert!(
        room.host.peer_latencies(room.now)[0].2,
        "silence is visible"
    );
    room.run(2.);
    assert_eq!(departures(&room.host), [(1, Departure::Lost, true)]);
    assert_eq!(departures(room.guest(2)), [(1, Departure::Lost, true)]);
    room.guests[1] = None;
    room.run(16.);
    assert_eq!(
        departures(&room.host),
        [(1, Departure::Lost, true), (2, Departure::Lost, true)]
    );
    assert_eq!(room.host.stage, Stage::Playing);
    assert_eq!(ending(&room.host), None);
}

#[test]
fn a_player_lost_while_loading_does_not_hold_up_the_others() {
    let mut room = Room::loading(bad_network(), TAKEOVER);
    let epoch = room.host.epoch;
    room.host.request(Request::Loaded(epoch)).unwrap();
    room.guest(2).request(Request::Loaded(epoch)).unwrap();
    room.run(1.);
    assert_eq!(room.host.stage, Stage::Loading);
    room.guest(1).request(Request::Leave).unwrap();
    room.run(2.);
    assert_eq!(room.host.stage, Stage::Playing);
    assert_eq!(room.guest(2).stage, Stage::Playing);
    assert!(room.guest(2).players[&1].computer);
}

/// The slots every machine still has a robot for, after the departures it was told of.
fn assert_taken_out(room: &Room, gone: &[(u8, Departure)], left: &[u8]) {
    let told = gone
        .iter()
        .map(|&(slot, how)| (slot, how, false))
        .collect::<Vec<_>>();
    for node in std::iter::once(&room.host).chain(room.guests.iter().flatten()) {
        if node.stage == Stage::Closed {
            continue;
        }
        assert_eq!(departures(node), told, "{:?}", node.local);
        assert_eq!(node.players.keys().copied().collect::<Vec<_>>(), left);
        assert!(node.players.values().all(|p| !p.computer));
    }
}

#[test]
fn without_the_rule_a_player_who_leaves_a_match_leaves_the_roster() {
    let mut room = Room::playing(bad_network(), HostRules::default());
    room.guest(1).request(Request::Leave).unwrap();
    room.run(2.);
    assert_eq!(room.host.stage, Stage::Playing);
    assert_eq!(room.guest(2).stage, Stage::Playing);
    room.guests[0] = None;
    assert_taken_out(&room, &[(1, Departure::Left)], &[0, 2]);
    // The other guest still plays, and then leaves too.
    for tick in 1..20 {
        room.send_frame(tick);
        room.run(0.05);
    }
    assert!(
        room.guest(2)
            .notices
            .iter()
            .any(|n| matches!(n, Notice::Frame(_)))
    );
    room.guest(2).request(Request::Leave).unwrap();
    room.run(2.);
    assert_eq!(room.host.stage, Stage::Playing);
    assert_eq!(
        departures(&room.host),
        [(1, Departure::Left, false), (2, Departure::Left, false)]
    );
    assert_eq!(room.host.players.keys().collect::<Vec<_>>(), [&0]);
    room.guests[1] = None;

    room.host.request(Request::ReturnLobby).unwrap();
    room.run(1.);
    assert_eq!(room.host.players.keys().collect::<Vec<_>>(), [&0]);
    room.join(1, 9);
    room.join(2, 10);
    room.host.request(Request::Ready(true)).unwrap();
    room.run(10.);
    assert!(room.host.can_start());
}

#[test]
fn without_the_rule_a_crashed_player_is_removed_when_the_connection_times_out() {
    let mut room = Room::playing(bad_network(), HostRules::default());
    room.guests[0] = None;
    room.run(14.);
    assert!(departures(&room.host).is_empty());
    assert!(room.host.players.contains_key(&1), "removed too early");
    room.run(2.);
    assert_eq!(room.host.stage, Stage::Playing);
    assert_taken_out(&room, &[(1, Departure::Lost)], &[0, 2]);
}

#[test]
fn without_the_rule_a_player_who_leaves_while_loading_is_not_waited_for() {
    let mut room = Room::loading(bad_network(), HostRules::default());
    let epoch = room.host.epoch;
    room.host.request(Request::Loaded(epoch)).unwrap();
    room.guest(2).request(Request::Loaded(epoch)).unwrap();
    room.run(1.);
    assert_eq!(room.host.stage, Stage::Loading);
    room.guest(1).request(Request::Leave).unwrap();
    room.run(2.);
    room.guests[0] = None;
    assert_eq!(room.host.stage, Stage::Playing);
    assert_eq!(room.guest(2).stage, Stage::Playing);
    assert_taken_out(&room, &[(1, Departure::Left)], &[0, 2]);
}

#[test]
fn a_rule_switched_during_a_match_decides_the_next_departure() {
    let mut room = Room::playing(NetworkProfile::ideal(), HostRules::default());
    assert_eq!(
        room.guest(1).request(Request::Rules(TAKEOVER)),
        Err(Error::Unauthorized)
    );
    room.host.request(Request::Rules(TAKEOVER)).unwrap();
    room.run(0.5);
    assert_eq!(room.guest(2).rules, TAKEOVER);
    room.guest(1).request(Request::Leave).unwrap();
    room.run(1.);
    room.guests[0] = None;
    assert!(room.host.players[&1].computer);
    // Switched off again, the computer keeps the robot it already drives.
    room.host
        .request(Request::Rules(HostRules::default()))
        .unwrap();
    room.guest(2).request(Request::Leave).unwrap();
    room.run(1.);
    assert_eq!(
        departures(&room.host),
        [(1, Departure::Left, true), (2, Departure::Left, false)]
    );
    assert_eq!(
        room.host.players.keys().copied().collect::<Vec<_>>(),
        [0, 1]
    );
}

#[test]
fn new_rules_reach_everybody_without_unreadying_anybody() {
    let mut room = Room::lobby(NetworkProfile::ideal());
    for rules in [TAKEOVER, TAKEOVER, HostRules::default()] {
        let changes = rules != room.host.rules;
        room.host.notices.clear();
        room.host.request(Request::Rules(rules)).unwrap();
        let told = room
            .host
            .notices
            .iter()
            .any(|n| matches!(n, Notice::Roster(..)));
        assert_eq!(told, changes);
        room.run(0.5);
        for slot in 1..=2 {
            assert_eq!(room.guest(slot).rules, rules);
        }
        assert!(room.host.players.values().all(|p| p.ready));
        assert!(room.host.can_start());
    }
}

#[test]
fn losing_the_host_ends_the_match_for_every_guest() {
    let mut room = Room::playing(NetworkProfile::ideal(), HostRules::default());
    room.host.request(Request::Leave).unwrap();
    room.run(1.);
    for slot in 1..=2 {
        assert_eq!(room.guest(slot).stage, Stage::Closed);
        assert_eq!(ending(room.guest(slot)), Some("The host closed the game."));
        assert!(departures(room.guest(slot)).is_empty());
    }
    let mut guest = Node::new(PeerId(1), settings()).unwrap();
    guest.add_peer(HOST, SessionId(1), 0).unwrap();
    guest.stage = Stage::Playing;
    guest.pump(TIMEOUT_US + 1, &mut room.wire).unwrap();
    assert_eq!(guest.stage, Stage::Closed);
    assert_eq!(ending(&guest), Some("Connection to the host was lost."));
}

#[test]
fn the_host_kicks_a_player_from_the_lobby_with_a_notice_that_survives_packet_loss() {
    let mut room = Room::lobby(bad_network());
    assert_eq!(
        room.guest(2).request(Request::Eject(1)),
        Err(Error::Unauthorized)
    );
    assert_eq!(room.host.request(Request::Eject(0)), Err(Error::Phase));
    // Requests already under way when the host clicks must not disturb the lobby.
    room.guest(1).request(Request::Ready(false)).unwrap();
    room.guest(1)
        .request(Request::Select(player(1), bot(7), vec![]))
        .unwrap();
    room.host.request(Request::Eject(1)).unwrap();
    assert!(!room.host.players.contains_key(&1));
    // A second click is harmless.
    room.host.request(Request::Eject(1)).unwrap();
    // The slot is free, but its transport still belongs to the kicked player.
    assert!(
        room.host
            .add_peer(PeerId(1), SessionId(3), room.now)
            .is_err()
    );
    room.run(2.5);
    assert_eq!(room.guest(1).stage, Stage::Closed);
    assert_eq!(
        ending(room.guest(1)),
        Some("The host removed you from the lobby.")
    );
    assert_eq!(room.host.stage, Stage::Lobby);
    for node in [&room.host, room.guests[1].as_ref().unwrap()] {
        assert_eq!(departures(node), [(1, Departure::Kicked, false)]);
        assert_eq!(node.players.keys().copied().collect::<Vec<_>>(), [0, 2]);
    }
    room.join(1, 3);
    room.run(10.);
    assert!(room.host.can_start());
    room.host.request(Request::Start).unwrap();
    assert_eq!(room.host.request(Request::Eject(1)), Err(Error::Phase));
}

#[test]
fn a_player_kicked_during_an_upload_can_return_with_the_same_robot() {
    let mut room = Room::lobby(NetworkProfile::ideal());
    let large = vec![7; 400_000];
    room.guest(1)
        .request(Request::Select(player(1), large.clone(), vec![]))
        .unwrap();
    room.run(0.3);
    let digest = *blake3::hash(&large).as_bytes();
    assert_eq!(room.host.players[&1].digest, digest);
    assert!(!room.host.bots.contains_key(&digest), "upload is under way");
    room.host.request(Request::Eject(1)).unwrap();
    room.run(2.5);
    room.join(1, 3);
    room.guest(1)
        .request(Request::Select(player(1), large.clone(), vec![]))
        .unwrap();
    room.run(10.);
    assert_eq!(room.host.bots.get(&digest), Some(&large));
}
