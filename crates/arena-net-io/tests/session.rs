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
    host.request(Request::Select(player(0), bots[0].clone()))
        .unwrap();
    // A guest cannot pick a robot before the first roster gives them a slot.
    assert!(
        a.request(Request::Select(player(1), bots[1].clone()))
            .is_err()
    );
    for t in 1..=240 {
        let now = t * 1_000_000 / HZ;
        for n in [&mut host, &mut a, &mut b] {
            n.pump(now, &mut wire).unwrap();
        }
    }
    a.request(Request::Select(player(1), bots[1].clone()))
        .unwrap();
    b.request(Request::Select(player(2), bots[2].clone()))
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
fn peer_timeout_ends_running_session_and_bot_selection_cannot_change_in_a_match() {
    let mut node = Node::new(HOST, settings()).unwrap();
    node.add_peer(PeerId(1), SessionId(1), 0).unwrap();
    node.stage = Stage::Playing;
    assert!(
        node.request(Request::Select(player(0), vec![1; 32]))
            .is_err()
    );
    let mut wire = VirtualWire::new(NetworkProfile::ideal(), 1);
    node.pump(TIMEOUT_US + 1, &mut wire).unwrap();
    assert_eq!(node.stage, Stage::Closed);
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
    host.request(Request::Select(player(0), vec![1; 100]))
        .unwrap();
    for slot in 1..3 {
        host.request(Request::Computer(player(slot), vec![slot; 100]))
            .unwrap();
        assert!(host.players[&slot].computer && host.players[&slot].ready);
    }
    host.request(Request::Ready(true)).unwrap();
    assert!(host.can_start());
    assert!(
        host.request(Request::Computer(player(0), vec![2; 100]))
            .is_err()
    );
    host.request(Request::RemoveComputer(2)).unwrap();
    assert!(!host.can_start());
    host.request(Request::Computer(player(2), vec![2; 100]))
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
    host.request(Request::Select(player(0), vec![0; 100]))
        .unwrap();
    for t in 1..20 {
        host.pump(t * 10000, &mut wire).unwrap();
        client.pump(t * 10000, &mut wire).unwrap();
    }
    client
        .request(Request::Select(player(1), vec![1; 100]))
        .unwrap();
    host.request(Request::Computer(player(2), vec![2; 100]))
        .unwrap();
    assert!(
        client
            .request(Request::Computer(player(3), vec![3; 100]))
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
                node.request(Request::Select(player(slot), vec![slot; 100]))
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
            .request(Request::Select(player(0), vec![9; 100]))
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
    // A driver leaving still does.
    let mut gone = lobby.guests.pop().unwrap();
    gone.request(Request::Leave).unwrap();
    gone.pump(lobby.now, &mut lobby.wire).unwrap();
    lobby.run();
    assert_eq!(lobby.host.stage, Stage::Closed);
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
        .request(Request::Select(player(1), vec![1; 5000]))
        .unwrap();
    lobby.guests[0]
        .request(Request::Select(player(1), vec![2; 5000]))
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
                let request = Request::Select(player(0), bot.clone());
                lobby.guests[guest].request(request).unwrap();
            };
            pick(&mut lobby, 0);
            lobby.pass(between);
            pick(&mut lobby, 1);
            lobby.pass(100);
            assert!(!lobby.host.bots.contains_key(&digest), "already uploaded");
            if sender_leaves {
                lobby.host.drop_peer(PeerId(1), "Test leave").unwrap();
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
        node.request(Request::Select(player(0), bot)).unwrap();
        lobby.pass(roll(400));
    }
    lobby.pass(200);
    for node in std::iter::once(&mut lobby.host).chain(&mut lobby.guests[..3]) {
        node.request(Request::Ready(true)).unwrap();
    }
    lobby.until(60, "The start", |l| l.host.can_start());
}
