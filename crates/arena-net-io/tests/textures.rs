//! Component textures between real packet endpoints: who sends what, and when a match may start.
use arena_net::{
    lobby::Digest,
    session::*,
    textures::{Paint, TextureRef},
    transport::*,
    *,
};
use arena_net_io::session::{Node, Notice, Request, Stage};
use std::{collections::BTreeMap, sync::Arc};

fn settings() -> Settings {
    Settings {
        name: "Paint".into(),
        arena: "box".into(),
        mode: 3,
        minutes: 5,
        hazards: false,
        weight: None,
    }
}
const SHARED: HostRules = HostRules {
    computer_stands_in: false,
    share_textures: true,
};
fn player(slot: u8) -> Player {
    Player {
        slot,
        alias: format!("P{slot}"),
        computer: false,
        team: "Team".into(),
        bot_name: format!("BOT{slot}"),
        digest: [0; 32],
        size: 0,
        ready: false,
    }
}
fn image(seed: usize, size: usize) -> Arc<[u8]> {
    (0..size)
        .map(|i| (i * 7 + i / 251 + seed) as u8)
        .collect::<Vec<_>>()
        .into()
}
fn digest(bytes: &[u8]) -> Digest {
    *blake3::hash(bytes).as_bytes()
}
fn paint(images: &[(&str, &Arc<[u8]>)]) -> Paint {
    images
        .iter()
        .map(|(file, bytes)| {
            let t = TextureRef {
                component: "components/axe.txt".into(),
                file: (*file).into(),
                digest: digest(bytes),
                size: bytes.len() as u32,
            };
            (t, (*bytes).clone())
        })
        .collect()
}
/// A machine: its network node plus the image files in its own game folder.
struct Machine {
    node: Node,
    /// Every byte of the chosen BOT, so that two players can choose the same one.
    bot: u8,
    files: BTreeMap<Digest, Arc<[u8]>>,
    downloaded: Vec<Digest>,
    /// The robots this machine's game was told textures of, with how many it has to draw.
    told: BTreeMap<u8, usize>,
    /// A choice made before the host's first roster gave this guest a slot.
    waiting: Option<Request>,
}
impl Machine {
    fn new(peer: PeerId, files: &[&Arc<[u8]>]) -> Self {
        Self {
            node: Node::new(peer, settings()).unwrap(),
            bot: peer.0 as u8,
            files: files.iter().map(|f| (digest(f), (*f).clone())).collect(),
            downloaded: vec![],
            told: BTreeMap::new(),
            waiting: None,
        }
    }
    fn choose(&mut self, slot: u8, paint: Paint) {
        let select = Request::Select(player(slot), vec![self.bot; 20_000], paint);
        if self.node.slot(self.node.local).is_some() {
            self.node.request(select).unwrap();
        } else {
            self.waiting = Some(select);
        }
    }
    fn step(&mut self, now: u64, wire: &mut VirtualWire) {
        self.node.pump(now, wire).unwrap();
        if self.node.slot(self.node.local).is_some()
            && let Some(select) = self.waiting.take()
        {
            self.node.request(select).unwrap();
        }
        for notice in std::mem::take(&mut self.node.notices) {
            match notice {
                Notice::Textures(slot, textures) => {
                    self.told.insert(slot, textures.len());
                    let found = textures
                        .iter()
                        .filter_map(|t| Some((t.digest, self.files.get(&t.digest)?.clone())))
                        .collect();
                    self.node.request(Request::Textures(slot, found)).unwrap();
                }
                Notice::Texture(d, bytes) => {
                    assert_eq!(digest(&bytes), d);
                    self.downloaded.push(d);
                }
                _ => {}
            }
        }
    }
    fn has(&self, bytes: &Arc<[u8]>) -> bool {
        self.node.textures.content(&digest(bytes)) == Some(bytes)
    }
}
struct Lobby {
    wire: VirtualWire,
    ticks: u64,
    machines: Vec<Machine>,
    /// Steps for which a machine's game hangs. Its packets wait for it.
    hangs: BTreeMap<usize, u64>,
}
impl Lobby {
    /// A lobby whose host shares textures.
    fn new(profile: NetworkProfile, machines: Vec<Machine>) -> Self {
        let mut lobby = Self::original(profile, machines);
        lobby.rules(SHARED);
        lobby
    }
    fn rules(&mut self, rules: HostRules) {
        let host = &mut self.machines[0].node;
        host.request(Request::Rules(rules)).unwrap();
    }
    /// A lobby under the original's rules, which send no textures.
    fn original(profile: NetworkProfile, mut machines: Vec<Machine>) -> Self {
        let (host, guests) = machines.split_first_mut().unwrap();
        for g in guests {
            let session = SessionId(g.node.local.0 as u128);
            host.node.add_peer(g.node.local, session, 0).unwrap();
            g.node.add_peer(HOST, session, 0).unwrap();
        }
        let mut lobby = Self {
            wire: VirtualWire::new(profile, 41),
            ticks: 0,
            machines,
            hangs: BTreeMap::new(),
        };
        lobby.until(5, "A slot for everybody", |m| {
            m.iter().all(|m| m.node.slot(m.node.local).is_some())
        });
        lobby
    }
    fn step(&mut self) {
        self.ticks += 1;
        for (n, m) in self.machines.iter_mut().enumerate() {
            let hang = self.hangs.entry(n).or_default();
            if *hang > 0 {
                *hang -= 1;
                continue;
            }
            m.step(self.ticks * 1_000_000 / HZ, &mut self.wire);
        }
    }
    fn until(&mut self, seconds: u64, what: &str, done: impl Fn(&[Machine]) -> bool) {
        for _ in 0..seconds * HZ {
            if done(&self.machines) {
                return;
            }
            self.step();
        }
        panic!("{what} did not happen in {seconds} s");
    }
    fn ready(&mut self) {
        for m in &mut self.machines {
            m.node.request(Request::Ready(true)).unwrap();
        }
    }
}
fn ideal() -> NetworkProfile {
    NetworkProfile::ideal()
}

#[test]
fn custom_textures_reach_every_player_over_a_lossy_link_before_the_match_can_start() {
    let mut profile = ideal();
    profile.upstream_ms = 60;
    profile.downstream_ms = 60;
    profile.jitter_ms = 20;
    profile.loss_per_10000 = 300;
    profile.duplicate_per_10000 = 200;
    let (stock, skin, decal) = (image(1, 5000), image(2, 196_662), image(3, 40_000));
    let mut lobby = Lobby::new(
        profile,
        vec![
            Machine::new(HOST, &[&stock]),
            Machine::new(PeerId(1), &[&stock, &skin, &decal]),
            Machine::new(PeerId(2), &[&stock]),
        ],
    );
    lobby.machines[0].choose(0, paint(&[("axe.bmp", &stock)]));
    lobby.machines[1].choose(1, paint(&[("axe.bmp", &skin), ("blade.bmp", &decal)]));
    lobby.machines[2].choose(2, paint(&[("axe.bmp", &stock)]));
    lobby.until(5, "Everyone choosing a robot", |m| {
        m[0].node.players.values().all(|p| p.size > 0)
    });
    lobby.ready();
    assert_eq!(
        lobby.machines[0].node.request(Request::Start),
        Err(Error::Phase)
    );
    lobby.until(60, "Start", |m| m[0].node.can_start());
    let m = &lobby.machines;
    for machine in m {
        assert!(machine.has(&skin) && machine.has(&decal) && machine.has(&stock));
    }
    let mut custom = vec![digest(&skin), digest(&decal)];
    custom.sort_unstable();
    for receiver in [0, 2] {
        let mut got = m[receiver].downloaded.clone();
        got.sort_unstable();
        assert_eq!(got, custom, "only files that differ are sent");
    }
    assert!(m[1].downloaded.is_empty());
}

#[test]
fn textures_follow_people_between_slots_and_reach_spectators() {
    let skin = image(4, 60_000);
    let mut lobby = Lobby::new(
        ideal(),
        vec![
            Machine::new(HOST, &[]),
            Machine::new(PeerId(1), &[&skin]),
            Machine::new(PeerId(2), &[]),
        ],
    );
    fn sit(lobby: &mut Lobby, person: usize, slot: Option<u8>) {
        lobby.machines[person]
            .node
            .request(Request::Sit(slot))
            .unwrap();
        lobby.until(5, "A new seat", |m| {
            m.iter().all(|m| m.node.slot(PeerId(person as u64)) == slot)
        });
    }
    // The host watches while guest 1 drives slot 0, so no slot matches a connection number.
    sit(&mut lobby, 0, None);
    sit(&mut lobby, 1, None);
    lobby.machines[2].choose(2, vec![]);
    for slot in [0, 3] {
        sit(&mut lobby, 1, Some(slot));
        lobby.machines[1].choose(slot, paint(&[("axe.bmp", &skin)]));
        for _ in 0..HZ {
            lobby.step();
        }
        for guest in &mut lobby.machines[1..] {
            guest.node.request(Request::Ready(true)).unwrap();
        }
        lobby.until(20, "Start", |m| m[0].node.can_start());
        assert!(lobby.machines.iter().all(|m| m.has(&skin)));
        // Giving up the robot frees its images everywhere.
        sit(&mut lobby, 1, None);
        assert!(!lobby.machines.iter().any(|m| m.has(&skin)));
    }
    for watcher in [0, 2] {
        assert_eq!(lobby.machines[watcher].downloaded, [digest(&skin); 2]);
    }
}

#[test]
fn identical_game_files_transfer_nothing() {
    let files = [image(1, 9000), image(2, 9000)];
    let all = [&files[0], &files[1]];
    let mut lobby = Lobby::new(
        ideal(),
        vec![Machine::new(HOST, &all), Machine::new(PeerId(1), &all)],
    );
    for slot in 0..2u8 {
        lobby.machines[slot as usize].choose(slot, paint(&[("a.bmp", all[0]), ("b.bmp", all[1])]));
    }
    lobby.step();
    lobby.ready();
    lobby.until(5, "Start", |m| m[0].node.can_start());
    assert!(lobby.machines.iter().all(|m| m.downloaded.is_empty()));
}

#[test]
fn a_later_guest_gets_textures_of_people_and_computers_from_the_host() {
    let (skin, cpu) = (image(5, 70_000), image(6, 70_000));
    let mut lobby = Lobby::new(
        ideal(),
        vec![
            Machine::new(HOST, &[&cpu]),
            Machine::new(PeerId(1), &[&skin]),
        ],
    );
    lobby.machines[0].choose(0, vec![]);
    lobby.machines[1].choose(1, paint(&[("axe.bmp", &skin)]));
    let computer = Request::Computer(player(3), vec![9; 900], paint(&[("axe.bmp", &cpu)]));
    lobby.machines[0].node.request(computer).unwrap();
    lobby.until(5, "First guest sync", |m| m[0].has(&skin) && m[1].has(&cpu));

    let mut late = Machine::new(PeerId(2), &[]);
    let now = lobby.ticks * 1_000_000 / HZ;
    lobby.machines[0]
        .node
        .add_peer(PeerId(2), SessionId(9), now)
        .unwrap();
    late.node.add_peer(HOST, SessionId(9), now).unwrap();
    late.choose(2, vec![]);
    lobby.machines.push(late);
    lobby.until(5, "Late guest sync", |m| m[2].has(&skin) && m[2].has(&cpu));
}

#[test]
fn changing_robots_mid_download_neither_stalls_nor_breaks_the_session() {
    let mut profile = ideal();
    profile.upstream_ms = 40;
    profile.downstream_ms = 40;
    let (first, second) = (image(7, 600_000), image(8, 60_000));
    let mut lobby = Lobby::new(
        profile,
        vec![
            Machine::new(HOST, &[]),
            Machine::new(PeerId(1), &[&first, &second]),
            Machine::new(PeerId(2), &[]),
        ],
    );
    lobby.machines[0].choose(0, vec![]);
    lobby.machines[2].choose(2, vec![]);
    let robots = [
        paint(&[("axe.bmp", &first)]),
        paint(&[("axe.bmp", &second)]),
    ];
    // Leaves the big texture half sent, asks for it again, and leaves it once more.
    for robot in [0, 1, 0, 1] {
        lobby.machines[1].choose(1, robots[robot].clone());
        for _ in 0..HZ / 2 {
            lobby.step();
        }
    }
    lobby.ready();
    lobby.until(20, "Start with the last robot", |m| m[0].node.can_start());
    for m in &lobby.machines {
        assert!(m.has(&second));
        assert!(!m.has(&first), "content nobody uses is dropped");
    }
    lobby.machines[1].choose(1, robots[0].clone());
    lobby.step();
    lobby.until(2, "New robot", |m| !m[0].node.can_start());
    lobby.machines[1]
        .node
        .request(Request::Ready(true))
        .unwrap();
    lobby.until(30, "Full download", |m| m[0].node.can_start());
    assert!(lobby.machines.iter().all(|m| m.has(&first)));
}

#[test]
fn a_guest_can_change_to_a_robot_that_shares_images_with_the_others() {
    // Nearly all robots share images: every default one has the same control board.
    let (board, axe, saw) = (image(1, 9000), image(2, 9000), image(3, 9000));
    let files = [&board, &axe, &saw];
    let machines = [HOST, PeerId(1), PeerId(2)].map(|p| Machine::new(p, &files));
    let mut lobby = Lobby::new(ideal(), machines.into());
    let first = paint(&[("board.bmp", &board), ("axe.bmp", &axe)]);
    let second = paint(&[("board.bmp", &board), ("saw.bmp", &saw)]);
    for slot in 0..3u8 {
        lobby.machines[slot as usize].choose(slot, first.clone());
    }
    lobby.step();
    lobby.ready();
    lobby.until(5, "First start", |m| m[0].node.can_start());
    // Every seat changes, forth and back, including the host's.
    for (slot, robot) in [
        (1, &second),
        (2, &second),
        (0, &second),
        (1, &first),
        (0, &first),
    ] {
        lobby.machines[slot].choose(slot as u8, robot.clone());
        lobby.until(5, "Robot change", |m| !m[0].node.can_start());
        lobby.machines[slot]
            .node
            .request(Request::Ready(true))
            .unwrap();
        lobby.until(5, "Start after a change", |m| m[0].node.can_start());
    }
    assert!(lobby.machines.iter().all(|m| m.downloaded.is_empty()));
}

#[test]
fn a_player_may_try_another_robot_while_someone_elses_game_hangs() {
    let (board, axe, saw) = (image(1, 9000), image(2, 9000), image(3, 9000));
    let files = [&board, &axe, &saw];
    let machines = [HOST, PeerId(1)].map(|p| Machine::new(p, &files));
    let mut lobby = Lobby::new(ideal(), machines.into());
    let plain = paint(&[("axe.bmp", &axe)]);
    let shared = paint(&[("board.bmp", &board), ("saw.bmp", &saw)]);
    lobby.machines[0].choose(0, plain.clone());
    lobby.machines[1].choose(1, paint(&[("board.bmp", &board)]));
    lobby.step();
    lobby.ready();
    lobby.until(5, "First start", |m| m[0].node.can_start());
    lobby.hangs.insert(1, 6 * HZ);
    for robot in [shared, plain] {
        lobby.machines[0].choose(0, robot);
        for _ in 0..HZ {
            lobby.step();
        }
    }
    lobby.ready();
    lobby.until(10, "Start after the hang", |m| m[0].node.can_start());
}

#[test]
fn clicking_through_many_robots_on_a_slow_connection_keeps_the_session() {
    let mut profile = ideal();
    profile.upstream_ms = 50;
    profile.downstream_ms = 50;
    profile.bytes_per_second = 64 * 1024;
    let machines = [HOST, PeerId(1), PeerId(2)].map(|p| Machine::new(p, &[]));
    let mut lobby = Lobby::new(profile, machines.into());
    lobby.machines[2].choose(2, vec![]);
    for click in 0..50u8 {
        for slot in 0..2u8 {
            let bot = vec![100 + click % 40 + slot; 100_000];
            let select = Request::Select(player(slot), bot, vec![]);
            lobby.machines[slot as usize].node.request(select).unwrap();
        }
        for _ in 0..HZ / 4 {
            lobby.step();
        }
    }
    lobby.ready();
    lobby.until(20, "Start with the last robots", |m| m[0].node.can_start());
}

#[test]
fn a_shared_bot_survives_its_sender_leaving_halfway() {
    let mut profile = ideal();
    profile.bytes_per_second = 32 * 1024;
    let machines = [HOST, PeerId(1), PeerId(2)].map(|p| Machine::new(p, &[]));
    let mut lobby = Lobby::new(profile, machines.into());
    lobby.machines[1].bot = 7;
    lobby.machines[2].bot = 7;
    for slot in 0..3u8 {
        lobby.machines[slot as usize].choose(slot, vec![]);
        for _ in 0..20 {
            lobby.step();
        }
    }
    let shared = digest(&[7; 20_000]);
    assert!(!lobby.machines[0].node.bots.contains_key(&shared));
    let host = &mut lobby.machines[0].node;
    host.drop_peer(PeerId(1), Departure::Left).unwrap();
    lobby.machines.remove(1);
    lobby.ready();
    lobby.until(10, "Start with the other sender", |m| m[0].node.can_start());
}

#[test]
fn any_sequence_of_robot_changes_and_rejoins_leaves_a_lobby_that_can_start() {
    let images = (0..6).map(|i| image(i, 15_000)).collect::<Vec<_>>();
    let names = ["a.bmp", "b.bmp", "c.bmp", "d.bmp", "e.bmp", "f.bmp"];
    let seeds = std::env::var("RA2_TEXTURE_SEEDS").map_or(40u64, |n| n.parse().unwrap());
    for seed in 1..=seeds {
        let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut roll = |sides: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            random % sides
        };
        let mut profile = ideal();
        profile.upstream_ms = 40;
        profile.downstream_ms = 40;
        profile.loss_per_10000 = 200;
        // Machine n has images n, n + 1 and n + 2, so some are shared and some are not.
        let machine = |n: usize| {
            let files = (n..n + 3).map(|i| &images[i]).collect::<Vec<_>>();
            Machine::new(PeerId(n as u64), &files)
        };
        let robot = |n: usize, mask: u64| {
            let parts = (0..3).filter(|i| mask & (1 << i) != 0);
            let parts = parts.map(|i| (names[n + i], &images[n + i]));
            paint(&parts.collect::<Vec<_>>())
        };
        let mut lobby = Lobby::new(profile, (0..4).map(machine).collect());
        for (n, machine) in lobby.machines.iter_mut().enumerate() {
            machine.choose(n as u8, robot(n, 1 + roll(7)));
        }
        for _ in 0..12 {
            let n = roll(4) as usize;
            if n > 0 && roll(4) == 0 {
                let now = lobby.ticks * 1_000_000 / HZ;
                let peer = PeerId(n as u64);
                let session = SessionId(u128::from(seed * 1000 + lobby.ticks) << 8 | n as u128);
                let host = &mut lobby.machines[0].node;
                host.drop_peer(peer, Departure::Left).unwrap();
                host.add_peer(peer, session, now).unwrap();
                lobby.machines[n] = machine(n);
                lobby.machines[n].node.add_peer(HOST, session, now).unwrap();
            }
            lobby.machines[n].bot = 10 + roll(5) as u8;
            lobby.machines[n].choose(n as u8, robot(n, roll(8)));
            if roll(3) == 0 {
                lobby.hangs.insert(roll(4) as usize, roll(HZ));
            }
            for _ in 0..roll(40) {
                lobby.step();
            }
        }
        for _ in 0..3 * HZ {
            lobby.step();
        }
        lobby.ready();
        lobby.until(30, &format!("Start with seed {seed}"), |m| {
            m[0].node.can_start()
        });
        let used = lobby.machines[0].node.textures.robots().values().flatten();
        for t in used.map(|t| t.digest).collect::<Vec<_>>() {
            for m in &lobby.machines {
                assert!(m.node.textures.content(&t).is_some(), "seed {seed}");
            }
        }
    }
}

#[test]
fn a_shared_texture_survives_its_sender_leaving_halfway() {
    let mut profile = ideal();
    profile.upstream_ms = 40;
    profile.downstream_ms = 40;
    let skin = image(9, 600_000);
    let mut lobby = Lobby::new(
        profile,
        vec![
            Machine::new(HOST, &[]),
            Machine::new(PeerId(1), &[&skin]),
            Machine::new(PeerId(2), &[&skin]),
        ],
    );
    lobby.machines[0].choose(0, vec![]);
    for slot in 1..3u8 {
        lobby.machines[slot as usize].choose(slot, paint(&[("axe.bmp", &skin)]));
    }
    for _ in 0..HZ / 2 {
        lobby.step();
    }
    assert!(!lobby.machines[0].has(&skin));
    let mut gone = lobby.machines.remove(1);
    gone.node.request(Request::Leave).unwrap();
    for _ in 0..HZ / 4 {
        gone.node
            .pump(lobby.ticks * 1_000_000 / HZ, &mut lobby.wire)
            .unwrap();
        lobby.step();
    }
    assert_eq!(lobby.machines[0].node.stage, Stage::Lobby);
    lobby.ready();
    lobby.until(30, "Download from the other owner", |m| {
        m[0].has(&skin) && m[0].node.can_start()
    });
}

#[test]
fn textures_do_not_starve_a_slow_connection() {
    let mut profile = ideal();
    profile.upstream_ms = 50;
    profile.downstream_ms = 50;
    profile.bytes_per_second = 64 * 1024;
    let skins = (0..4).map(|i| image(i, 196_662)).collect::<Vec<_>>();
    let files = skins.iter().collect::<Vec<_>>();
    let mut lobby = Lobby::new(
        profile,
        vec![Machine::new(HOST, &[]), Machine::new(PeerId(1), &files)],
    );
    lobby.machines[0].choose(0, vec![]);
    let names = ["a.bmp", "b.bmp", "c.bmp", "d.bmp"];
    let robot = names.into_iter().zip(files.clone()).collect::<Vec<_>>();
    // As large as a real BOT.
    let select = Request::Select(player(1), vec![5; 400_000], paint(&robot));
    lobby.machines[1].node.request(select).unwrap();
    lobby.ready();
    let mut worst = 0;
    lobby.until(5, "Robot choice", |m| {
        m[0].node.textures.robots().len() == 2
    });
    while !lobby.machines[0].node.can_start() {
        lobby.step();
        worst = worst.max(lobby.machines[0].node.rtt_us);
        assert!(lobby.ticks < 60 * HZ, "1.2 MB took a minute at 64 KB/s");
    }
    // Pings share the connection with the files and must not wait behind them.
    assert!(worst < 1_000_000, "round trip grew to {worst} us");
}

#[test]
fn a_distant_player_receives_each_byte_about_once() {
    let mut profile = ideal();
    profile.upstream_ms = 100;
    profile.downstream_ms = 100;
    let skin = image(4, 600_000);
    let mut lobby = Lobby::new(
        profile,
        vec![Machine::new(HOST, &[]), Machine::new(PeerId(1), &[&skin])],
    );
    lobby.machines[1].choose(1, paint(&[("axe.bmp", &skin)]));
    lobby.until(20, "Download", |m| m[0].has(&skin));
    let sent = lobby.wire.metrics.bytes as usize;
    assert!(sent < skin.len() * 5 / 4, "{sent} bytes for {}", skin.len());
}

#[test]
fn a_bad_texture_list_is_refused_before_the_robot_changes() {
    let mut host = Node::new(HOST, settings()).unwrap();
    let skin = image(1, 100);
    let twice = paint(&[("a.bmp", &skin), ("a.bmp", &skin)]);
    let select = Request::Select(player(0), vec![1; 100], twice.clone());
    assert_eq!(host.request(select), Err(Error::Conflict));
    let computer = Request::Computer(player(1), vec![1; 100], twice);
    assert_eq!(host.request(computer), Err(Error::Conflict));
    assert_eq!(host.players[&0].size, 0);
    assert_eq!(host.players.len(), 1);
}

/// A host and two guests whose repainted files nobody else has, each with a robot chosen.
fn repainted() -> (Lobby, [Arc<[u8]>; 3]) {
    let skins = [image(1, 40_000), image(2, 40_000), image(3, 40_000)];
    let mut lobby = Lobby::original(
        ideal(),
        (0..3)
            .map(|n| Machine::new(PeerId(n), &[&skins[n as usize]]))
            .collect(),
    );
    for (slot, skin) in skins.iter().enumerate() {
        lobby.machines[slot].choose(slot as u8, paint(&[("axe.bmp", skin)]));
    }
    lobby.until(5, "Everyone choosing a robot", |m| {
        m[0].node.players.values().all(|p| p.size > 0)
    });
    lobby.ready();
    lobby.until(5, "Start", |m| m[0].node.can_start());
    (lobby, skins)
}
/// Which of the three robots each machine can draw as its owner does.
fn drawn(lobby: &Lobby, skins: &[Arc<[u8]>; 3]) -> Vec<Vec<bool>> {
    let machines = lobby.machines.iter();
    machines
        .map(|m| skins.iter().map(|s| m.has(s)).collect())
        .collect()
}
/// Under the original's rules a machine has only the images of its own robot. The host has
/// none in its network node.
fn assert_nothing_shared(lobby: &Lobby, skins: &[Arc<[u8]>; 3]) {
    assert_eq!(
        drawn(lobby, skins),
        [
            [false, false, false],
            [false, true, false],
            [false, false, true]
        ]
    );
}

#[test]
fn without_the_rule_no_texture_is_announced_requested_or_waited_for() {
    let (mut lobby, skins) = repainted();
    for _ in 0..HZ {
        lobby.step();
    }
    assert_nothing_shared(&lobby, &skins);
    for m in &lobby.machines {
        assert!(m.told.is_empty() && m.downloaded.is_empty());
    }
    assert!(lobby.machines[0].node.textures.robots().is_empty());
    assert!(lobby.machines[0].node.can_start());
}

#[test]
fn the_rule_switched_in_the_lobby_shares_and_withdraws_the_chosen_robots_textures() {
    let (mut lobby, skins) = repainted();
    let ready = |lobby: &Lobby| {
        lobby
            .machines
            .iter()
            .all(|m| m.node.players.values().all(|p| p.ready))
    };
    for _ in 0..2 {
        lobby.rules(SHARED);
        assert!(!lobby.machines[0].node.can_start(), "nothing arrived yet");
        lobby.until(20, "Sharing", |m| m[0].node.can_start());
        assert_eq!(drawn(&lobby, &skins), [[true; 3]; 3]);
        assert!(ready(&lobby));

        lobby.rules(HostRules::default());
        for _ in 0..HZ {
            lobby.step();
        }
        assert!(lobby.machines[0].node.can_start() && ready(&lobby));
        assert_nothing_shared(&lobby, &skins);
        // Every machine's game was told to draw the others with its own files again.
        for (n, m) in lobby.machines.iter().enumerate() {
            let others = (0..3).filter(|&slot| slot != n as u8);
            assert!(others.map(|slot| m.told[&slot]).all(|count| count == 0));
        }
    }
}

#[test]
fn a_rule_switched_off_halfway_through_a_download_stops_it() {
    let skin = image(7, 600_000);
    let mut profile = ideal();
    profile.upstream_ms = 40;
    profile.downstream_ms = 40;
    profile.bytes_per_second = 64 * 1024;
    let mut lobby = Lobby::new(
        profile,
        vec![Machine::new(HOST, &[]), Machine::new(PeerId(1), &[&skin])],
    );
    lobby.machines[0].choose(0, vec![]);
    lobby.machines[1].choose(1, paint(&[("axe.bmp", &skin)]));
    for _ in 0..3 * HZ {
        lobby.step();
    }
    assert!(!lobby.machines[0].has(&skin), "already downloaded");
    lobby.rules(HostRules::default());
    for _ in 0..2 * HZ {
        lobby.step();
    }
    let sent = lobby.wire.metrics.bytes;
    for _ in 0..2 * HZ {
        lobby.step();
    }
    let idle = lobby.wire.metrics.bytes - sent;
    assert!(idle < 20_000, "{idle} bytes in two seconds");
    lobby.rules(SHARED);
    lobby.until(60, "The whole file again", |m| m[0].has(&skin));
}

#[test]
fn a_rule_switched_during_a_match_counts_from_the_next_one() {
    let (mut lobby, skins) = repainted();
    lobby.machines[0].node.request(Request::Start).unwrap();
    for m in &mut lobby.machines {
        m.node.request(Request::Loaded(1)).ok();
    }
    lobby.until(5, "Loading", |m| {
        m.iter().all(|m| m.node.stage == Stage::Loading)
    });
    for m in &mut lobby.machines {
        m.node.request(Request::Loaded(1)).unwrap();
    }
    lobby.until(5, "The match", |m| {
        m.iter().all(|m| m.node.stage == Stage::Playing)
    });
    lobby.rules(SHARED);
    for _ in 0..HZ {
        lobby.step();
    }
    assert_nothing_shared(&lobby, &skins);
    assert!(lobby.machines.iter().all(|m| m.told.is_empty()));
    lobby.machines[0]
        .node
        .request(Request::ReturnLobby)
        .unwrap();
    lobby.ready();
    lobby.until(20, "Sharing", |m| m[0].node.can_start());
    assert_eq!(drawn(&lobby, &skins), [[true; 3]; 3]);
}
