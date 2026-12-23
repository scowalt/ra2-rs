//! Same Connection::poll admission/packet implementation as the UDP service, on an in-memory socket.
use arena_net::{lobby::Manifest, session::*, transport::*, *};
use arena_net_io::{
    ip::{Connection, SocketIo},
    session::{Notice, Request, Stage},
};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    net::{Ipv4Addr, SocketAddr},
    rc::Rc,
};
struct Bus {
    wire: VirtualWire,
    now: u64,
}
struct MemorySocket {
    bus: Rc<RefCell<Bus>>,
    socket: u16,
    local: PeerId,
    routes: BTreeMap<PeerId, SocketAddr>,
    unknown: Vec<(SocketAddr, Vec<u8>)>,
}
fn addr(n: u16) -> SocketAddr {
    (Ipv4Addr::LOCALHOST, 20000 + n).into()
}
impl MemorySocket {
    fn new(bus: Rc<RefCell<Bus>>, socket: u16) -> Self {
        Self {
            bus,
            socket,
            local: PeerId(socket as u64),
            routes: BTreeMap::new(),
            unknown: vec![],
        }
    }
}
impl DatagramIo for MemorySocket {
    fn send(&mut self, now: u64, p: Datagram) -> Result<()> {
        assert_eq!(p.from, self.local);
        let to = self.routes.get(&p.to).ok_or(Error::Unauthorized)?.port() - 20000;
        self.bus.borrow_mut().wire.send(
            now,
            Datagram {
                from: PeerId(self.socket as u64),
                to: PeerId(to as u64),
                bytes: p.bytes,
            },
        )
    }
    fn receive(&mut self, now: u64, _: PeerId) -> Vec<Datagram> {
        let ps = self
            .bus
            .borrow_mut()
            .wire
            .receive(now, PeerId(self.socket as u64));
        let mut out = vec![];
        for p in ps {
            let a = addr(p.from.0 as u16);
            if p.bytes.starts_with(b"OAH2") || !self.routes.values().any(|v| *v == a) {
                self.unknown.push((a, p.bytes));
            } else {
                let from = *self.routes.iter().find(|(_, v)| **v == a).unwrap().0;
                out.push(Datagram {
                    from,
                    to: self.local,
                    bytes: p.bytes,
                });
            }
        }
        out
    }
}
impl SocketIo for MemorySocket {
    type Address = SocketAddr;
    fn raw_send(&self, a: SocketAddr, b: &[u8]) -> std::io::Result<usize> {
        let mut bus = self.bus.borrow_mut();
        let now = bus.now;
        bus.wire
            .send(
                now,
                Datagram {
                    from: PeerId(self.socket as u64),
                    to: PeerId((a.port() - 20000) as u64),
                    bytes: b.to_vec(),
                },
            )
            .unwrap();
        Ok(b.len())
    }
    fn take_unadmitted(&mut self) -> Vec<(SocketAddr, Vec<u8>)> {
        std::mem::take(&mut self.unknown)
    }
    fn set_local(&mut self, p: PeerId) {
        self.local = p;
    }
    fn add_route(&mut self, p: PeerId, a: SocketAddr) -> Result<()> {
        self.routes.insert(p, a);
        Ok(())
    }
    fn remove_route(&mut self, p: PeerId) {
        self.routes.remove(&p);
    }
    fn route(&self, p: PeerId) -> Option<SocketAddr> {
        self.routes.get(&p).copied()
    }
}
fn manifest() -> Manifest {
    Manifest {
        protocol: PROTOCOL,
        build: [1; 32],
        assets: [2; 32],
        physics: [3; 32],
    }
}
fn settings() -> Settings {
    Settings {
        name: "IP test".into(),
        arena: "box".into(),
        mode: 0,
        minutes: 5,
        hazards: false,
        weight: None,
    }
}
#[test]
fn a_lobby_admits_spectators_up_to_the_limit_and_then_rejects() {
    let bus = Rc::new(RefCell::new(Bus {
        wire: VirtualWire::new(NetworkProfile::ideal(), 3),
        now: 0,
    }));
    let mut host =
        Connection::host_with_io(settings(), manifest(), MemorySocket::new(bus.clone(), 0))
            .unwrap();
    let mut guests = (1..=MAX_PEERS as u16)
        .map(|socket| {
            let io = MemorySocket::new(bus.clone(), socket);
            Connection::client_with_io(settings(), manifest(), io, addr(0)).unwrap()
        })
        .collect::<Vec<_>>();
    for t in 1..=120 {
        let now = t * 10_000;
        bus.borrow_mut().now = now;
        host.poll(now).unwrap();
        for guest in &mut guests {
            guest.poll(now).unwrap();
        }
    }
    assert!(host.node.full());
    assert_eq!(host.node.players.len(), 2);
    let rejected = guests.pop().unwrap();
    assert!(
        rejected
            .node
            .notices
            .iter()
            .any(|n| matches!(n, Notice::Disconnected(reason) if reason == "The lobby is full"))
    );
    for guest in &guests {
        assert_eq!(guest.node.stage, Stage::Lobby);
        assert_eq!(guest.node.seats, host.node.seats);
    }
}
#[test]
fn ip_handshake_retries_loss_checks_assets_and_releases_a_disconnected_lobby_slot() {
    let mut p = NetworkProfile::ideal();
    p.upstream_ms = 100;
    p.downstream_ms = 100;
    p.jitter_ms = 20;
    p.loss_per_10000 = 1000;
    p.duplicate_per_10000 = 500;
    let bus = Rc::new(RefCell::new(Bus {
        wire: VirtualWire::new(p, 41),
        now: 0,
    }));
    let mut host =
        Connection::host_with_io(settings(), manifest(), MemorySocket::new(bus.clone(), 0))
            .unwrap();
    let mut client = Connection::client_with_io(
        settings(),
        manifest(),
        MemorySocket::new(bus.clone(), 1),
        addr(0),
    )
    .unwrap();
    for t in 1..=1200 {
        let now = t * 1_000_000 / HZ;
        bus.borrow_mut().now = now;
        host.poll(now).unwrap();
        client.poll(now).unwrap();
    }
    assert_eq!(host.node.links.len(), 1);
    assert_eq!(client.node.local, PeerId(1));
    assert!(
        client
            .node
            .notices
            .iter()
            .any(|n| matches!(n, Notice::Connected(PeerId(1))))
    );
    assert_eq!(client.node.players.len(), 2);
    // Both robot slots are taken: the third user watches.
    let mut extra = Connection::client_with_io(
        settings(),
        manifest(),
        MemorySocket::new(bus.clone(), 2),
        addr(0),
    )
    .unwrap();
    for t in 1201..=1440 {
        let now = t * 1_000_000 / HZ;
        bus.borrow_mut().now = now;
        host.poll(now).unwrap();
        client.poll(now).unwrap();
        extra.poll(now).unwrap();
    }
    assert_eq!(extra.node.stage, Stage::Lobby);
    assert_eq!(extra.node.local, PeerId(2));
    assert_eq!(extra.node.slot(PeerId(2)), None);
    assert_eq!(extra.node.seats, host.node.seats);
    assert_eq!(host.node.players.len(), 2);
    host.node.drop_peer(PeerId(2), Departure::Left).unwrap();
    client.node.request(Request::Leave).unwrap();
    for t in 1441..=1560 {
        let now = t * 1_000_000 / HZ;
        bus.borrow_mut().now = now;
        host.poll(now).unwrap();
        client.poll(now).unwrap();
    }
    assert_eq!(host.node.players.len(), 1);
    // A new socket address reuses canonical player slot 1, while old session packets are rejected.
    let mut replacement = Connection::client_with_io(
        settings(),
        manifest(),
        MemorySocket::new(bus.clone(), 3),
        addr(0),
    )
    .unwrap();
    for t in 1561..=1800 {
        let now = t * 1_000_000 / HZ;
        bus.borrow_mut().now = now;
        host.poll(now).unwrap();
        replacement.poll(now).unwrap();
    }
    assert_eq!(replacement.node.local, PeerId(1));
    assert_eq!(replacement.node.players.len(), 2);
    host.node.drop_peer(PeerId(1), Departure::Left).unwrap();
    let mut wrong = manifest();
    wrong.assets[0] ^= 1;
    let mut incompatible = Connection::client_with_io(
        settings(),
        wrong,
        MemorySocket::new(bus.clone(), 4),
        addr(0),
    )
    .unwrap();
    for t in 1801..=2040 {
        let now = t * 1_000_000 / HZ;
        bus.borrow_mut().now = now;
        host.poll(now).unwrap();
        incompatible.poll(now).unwrap();
    }
    assert_eq!(incompatible.node.stage, Stage::Closed);
    assert!(
        incompatible
            .node
            .notices
            .iter()
            .any(|n| matches!(n,Notice::Disconnected(reason)if reason.contains("Incompatible")))
    );
}

#[test]
fn a_kicked_client_sees_why_while_the_next_client_takes_the_slot() {
    let mut p = NetworkProfile::ideal();
    p.upstream_ms = 100;
    p.downstream_ms = 100;
    p.loss_per_10000 = 1000;
    let bus = Rc::new(RefCell::new(Bus {
        wire: VirtualWire::new(p, 41),
        now: 0,
    }));
    let client = |socket| {
        Connection::client_with_io(
            settings(),
            manifest(),
            MemorySocket::new(bus.clone(), socket),
            addr(0),
        )
        .unwrap()
    };
    let mut host =
        Connection::host_with_io(settings(), manifest(), MemorySocket::new(bus.clone(), 0))
            .unwrap();
    let mut kicked = client(1);
    let mut now = 0;
    let mut run = |seconds: u64, games: &mut [&mut Connection<MemorySocket>]| {
        for _ in 0..seconds * HZ {
            now += 1_000_000 / HZ;
            bus.borrow_mut().now = now;
            for game in games.iter_mut() {
                game.poll(now).unwrap();
            }
        }
    };
    run(5, &mut [&mut host, &mut kicked]);
    assert_eq!(kicked.node.players.len(), 2);
    host.node.request(Request::Eject(1)).unwrap();
    // This two-player lobby has one free robot slot, and somebody asks for it at once.
    let mut next = client(2);
    run(1, &mut [&mut host, &mut kicked, &mut next]);
    assert_eq!(kicked.node.stage, Stage::Closed);
    assert!(kicked.node.notices.iter().any(
        |n| matches!(n, Notice::Disconnected(reason) if reason == "The host removed you from the lobby.")
    ));
    assert_eq!(next.node.stage, Stage::Lobby);
    run(5, &mut [&mut host, &mut next]);
    // The connection that still delivers the notice is not reused, but its robot slot is.
    assert_eq!(next.node.local, PeerId(2));
    assert_eq!(next.node.slot(next.node.local), Some(1));
    assert_eq!(next.node.players.len(), 2);
    assert_eq!(host.node.players.len(), 2);
}

use arena_net::password::RoomPassword;
type Client = Connection<MemorySocket>;
struct Room {
    bus: Rc<RefCell<Bus>>,
    ticks: u64,
    host: Client,
}
impl Room {
    fn new(profile: NetworkProfile, password: Option<&str>) -> Self {
        let bus = Rc::new(RefCell::new(Bus {
            wire: VirtualWire::new(profile, 41),
            now: 0,
        }));
        let socket = MemorySocket::new(bus.clone(), 0);
        let mut host = Connection::host_with_io(settings(), manifest(), socket).unwrap();
        host.set_password(password.and_then(RoomPassword::new));
        Self {
            bus,
            ticks: 0,
            host,
        }
    }
    fn guest(&self, socket: u16) -> Client {
        let io = MemorySocket::new(self.bus.clone(), socket);
        Connection::client_with_io(settings(), manifest(), io, addr(0)).unwrap()
    }
    fn run(&mut self, seconds: u64, guests: &mut [&mut Client]) {
        for _ in 0..seconds * HZ {
            self.ticks += 1;
            let now = self.ticks * 1_000_000 / HZ;
            self.bus.borrow_mut().now = now;
            self.host.poll(now).unwrap();
            for g in guests.iter_mut() {
                g.poll(now).unwrap();
            }
        }
    }
}
/// Everything the player was told since the last call.
fn told(guest: &mut Client) -> Vec<String> {
    guest
        .node
        .notices
        .drain(..)
        .filter_map(|n| match n {
            Notice::Password { refused: false } => Some("password?".into()),
            Notice::Password { refused: true } => Some("wrong password".into()),
            Notice::Connected(peer) => Some(format!("connected {}", peer.0)),
            Notice::Disconnected(reason) => Some(reason),
            _ => None,
        })
        .collect()
}
fn lossy() -> NetworkProfile {
    let mut p = NetworkProfile::ideal();
    p.upstream_ms = 100;
    p.downstream_ms = 100;
    p.jitter_ms = 40;
    p.loss_per_10000 = 2500;
    p.duplicate_per_10000 = 2000;
    p
}

#[test]
fn a_locked_room_admits_nobody_until_the_right_password() {
    for profile in [NetworkProfile::ideal(), lossy()] {
        let mut room = Room::new(profile, Some("rivet"));
        let mut guest = room.guest(1);
        // The player may type for longer than the connection timeout.
        room.run(20, &mut [&mut guest]);
        assert_eq!(told(&mut guest), ["password?"]);
        assert_eq!(room.host.node.players.len(), 1);
        assert!(room.host.node.links.is_empty() && guest.node.players.is_empty());

        for wrong in ["Rivet", "bolt"] {
            guest.set_password(RoomPassword::new(wrong));
            room.run(10, &mut [&mut guest]);
            assert_eq!(told(&mut guest), ["wrong password"]);
            assert_eq!(room.host.node.players.len(), 1);
            assert_eq!(guest.node.stage, Stage::Lobby, "the player can try again");
        }
        guest.set_password(RoomPassword::new("rivet"));
        room.run(10, &mut [&mut guest]);
        assert_eq!(told(&mut guest), ["connected 1"]);
        assert_eq!(room.host.node.players.len(), 2);
        assert_eq!(guest.node.players.len(), 2);
    }
}

#[test]
fn an_open_room_never_asks_and_a_full_locked_room_says_so_first() {
    let mut room = Room::new(NetworkProfile::ideal(), None);
    let mut first = room.guest(1);
    room.run(2, &mut [&mut first]);
    assert_eq!(told(&mut first), ["connected 1"]);
    // Two robot slots, and every other place is taken by spectators.
    let last = MAX_PEERS as u16;
    let mut guests = (2..last).map(|n| room.guest(n)).collect::<Vec<_>>();
    guests.insert(0, first);
    room.run(2, &mut guests.iter_mut().collect::<Vec<_>>());
    // Locking the lobby later keeps the people who are already in.
    room.host.set_password(RoomPassword::new("late"));
    let mut extra = room.guest(last);
    guests.push(extra);
    room.run(2, &mut guests.iter_mut().collect::<Vec<_>>());
    extra = guests.pop().unwrap();
    assert_eq!(room.host.node.seats.len(), MAX_PEERS);
    assert_eq!(told(&mut extra), ["The lobby is full"]);
    room.host
        .node
        .drop_peer(PeerId(1), Departure::Left)
        .unwrap();
    let mut next = room.guest(last + 1);
    room.run(2, &mut [&mut next]);
    assert_eq!(told(&mut next), ["password?"]);
    // Opening the room lets a player in who is still looking at the prompt.
    room.host.set_password(None);
    room.run(2, &mut [&mut next]);
    assert_eq!(told(&mut next), ["connected 1"]);
}

#[test]
fn a_captured_password_answer_does_not_admit_another_address() {
    /// Records what the guest sends, then repeats it from a second socket.
    fn replay(room: &Room, from: u16, packets: &[Vec<u8>]) {
        for bytes in packets {
            let mut bus = room.bus.borrow_mut();
            let now = bus.now;
            let packet = Datagram {
                from: PeerId(from as u64),
                to: HOST,
                bytes: bytes.clone(),
            };
            bus.wire.send(now, packet).unwrap();
        }
    }
    let mut room = Room::new(NetworkProfile::ideal(), Some("rivet"));
    let mut guest = room.guest(1);
    guest.set_password(RoomPassword::new("rivet"));
    let mut hellos = vec![];
    for tick in 1..=HZ {
        let now = tick * 1_000_000 / HZ;
        room.ticks = tick;
        room.bus.borrow_mut().now = now;
        guest.poll(now).unwrap();
        let sent = room.bus.borrow_mut().wire.receive(now, HOST);
        for p in sent {
            if p.bytes.starts_with(b"OAH2") {
                hellos.push(p.bytes.clone());
            }
            room.bus.borrow_mut().wire.send(now, p).unwrap();
        }
        room.host.poll(now).unwrap();
    }
    assert_eq!(told(&mut guest), ["connected 1"]);
    assert!(hellos.len() >= 2, "a question and an answer");
    room.host
        .node
        .drop_peer(PeerId(1), Departure::Left)
        .unwrap();
    for from in [1, 2] {
        replay(&room, from, &hellos);
        room.run(1, &mut []);
        assert_eq!(room.host.node.players.len(), 1);
    }
}
