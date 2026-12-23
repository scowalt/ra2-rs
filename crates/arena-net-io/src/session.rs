//! Stateful lobby, BOT transfer, load barrier and native match delivery over admitted links.
//! This module has no socket or GUI dependency; the IP service only performs admission.
use crate::LinkEndpoint;
use arena_net::{
    codec::Message,
    lobby::{BotUpload, Digest, MAX_BOT_BYTES},
    session::*,
    transport::{Datagram, DatagramIo},
    *,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
#[derive(Clone, Debug)]
pub enum Notice {
    Connected(PeerId),
    Roster(Settings, Vec<Player>, Seats, u64),
    StartAvailable(bool),
    Bot(Digest, Vec<u8>),
    Prepare(u64),
    Begin(u64),
    Lobby,
    Frame(Frame),
    Skin(Skin),
    Sounds(Vec<(String, [f32; 3])>),
    Pause(u64, bool),
    Chat(String, String),
    /// A player other than this one is gone; the roster that follows has the new state.
    Departed(u8, Departure),
    Disconnected(String),
}
#[derive(Clone, Debug)]
pub enum Request {
    Select(Player, Vec<u8>),
    Computer(Player, Vec<u8>),
    /// Frees a lobby slot: removes a computer opponent or kicks a player.
    Eject(u8),
    Alias(String),
    Ready(bool),
    /// Take a free robot slot, or give up the robot and watch.
    Sit(Option<u8>),
    Settings(Settings),
    Start,
    Loaded(u64),
    Frame(Frame),
    Skin(Skin),
    Wiring(Wiring),
    ReturnLobby,
    Sounds(u64, Vec<(String, [f32; 3])>),
    Pause(u64, bool),
    Chat(String),
    Leave,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Lobby,
    Loading,
    Playing,
    Closed,
}
/// A robot file on its way here. One person sends it, however many selected that robot.
struct Upload {
    from: PeerId,
    file: BotUpload,
}
const KICKED: &str = "The host removed you from the lobby.";
/// Time for the kick notice to survive packet loss before the slot can be reused.
const KICK_NOTICE_US: u64 = 2_000_000;
/// The link of a kicked player, kept only to deliver the notice. Nothing it sends counts.
struct Closing {
    link: LinkEndpoint,
    since: Option<u64>,
}
pub struct Node {
    pub local: PeerId,
    pub stage: Stage,
    pub settings: Settings,
    pub players: BTreeMap<u8, Player>,
    pub seats: Seats,
    pub epoch: u64,
    pub links: BTreeMap<PeerId, LinkEndpoint>,
    pub bots: BTreeMap<Digest, Vec<u8>>,
    pub notices: VecDeque<Notice>,
    pub inputs: BTreeMap<u8, Wiring>,
    pub rtt_us: u64,
    pub peer_rtt_us: BTreeMap<u8, u64>,
    uploads: BTreeMap<Digest, Upload>,
    outbound: VecDeque<(PeerId, Digest, usize)>,
    input_sequences: BTreeMap<u8, (u64, u64)>,
    input_generation: u64,
    installed: BTreeMap<PeerId, BTreeSet<Digest>>,
    loaded: BTreeSet<PeerId>,
    closing: BTreeMap<PeerId, Closing>,
    /// Slots the computer took over during this match; they are freed after it.
    abandoned: BTreeSet<u8>,
    last_seen: BTreeMap<PeerId, u64>,
    last_ping: u64,
    loading_since: Option<u64>,
    start_available: bool,
}
fn empty(slot: u8) -> Player {
    Player {
        slot,
        computer: false,
        alias: format!("Player {}", slot + 1),
        team: String::new(),
        bot_name: String::new(),
        digest: [0; 32],
        size: 0,
        ready: false,
    }
}
impl Node {
    pub fn new(local: PeerId, settings: Settings) -> Result<Self> {
        settings.validate()?;
        Ok(Self {
            local,
            stage: Stage::Lobby,
            settings,
            players: if local == HOST {
                BTreeMap::from([(0, empty(0))])
            } else {
                BTreeMap::new()
            },
            seats: if local == HOST {
                Seats::from([(HOST, Seat::Robot(0))])
            } else {
                Seats::new()
            },
            epoch: 0,
            links: BTreeMap::new(),
            bots: BTreeMap::new(),
            notices: VecDeque::new(),
            inputs: BTreeMap::new(),
            rtt_us: 0,
            peer_rtt_us: BTreeMap::new(),
            uploads: BTreeMap::new(),
            input_sequences: BTreeMap::new(),
            input_generation: 0,
            outbound: VecDeque::new(),
            installed: BTreeMap::new(),
            loaded: BTreeSet::new(),
            closing: BTreeMap::new(),
            abandoned: BTreeSet::new(),
            last_seen: BTreeMap::new(),
            last_ping: 0,
            loading_since: None,
            start_available: false,
        })
    }
    /// The robot slot this person drives, or `None` for a spectator.
    pub fn slot(&self, peer: PeerId) -> Option<u8> {
        match self.seats.get(&peer) {
            Some(Seat::Robot(slot)) => Some(*slot),
            _ => None,
        }
    }
    pub fn alias(&self, peer: PeerId) -> Option<&str> {
        match self.seats.get(&peer)? {
            Seat::Robot(slot) => self.players.get(slot).map(|p| p.alias.as_str()),
            Seat::Spectator { alias } => Some(alias),
        }
    }
    fn set_alias(&mut self, peer: PeerId, new: String) -> Result<()> {
        match self.seats.get_mut(&peer).ok_or(Error::Unauthorized)? {
            Seat::Robot(slot) => self.players.get_mut(slot).ok_or(Error::Unauthorized)?.alias = new,
            Seat::Spectator { alias } => *alias = new,
        }
        Ok(())
    }
    /// Moves a person between a robot slot and the spectators. A slot that somebody else took
    /// first leaves them where they are; the roster they already have says so.
    fn sit(&mut self, peer: PeerId, wanted: Option<u8>) -> Result<()> {
        if self.stage != Stage::Lobby {
            return Ok(());
        }
        let alias = self.alias(peer).ok_or(Error::Unauthorized)?.to_owned();
        match (self.slot(peer), wanted) {
            (Some(slot), None) => {
                self.players.remove(&slot);
                self.seats.insert(peer, Seat::Spectator { alias });
            }
            (None, Some(slot))
                if (slot as usize) < self.settings.capacity()
                    && !self.players.contains_key(&slot) =>
            {
                self.players.insert(
                    slot,
                    Player {
                        alias,
                        ..empty(slot)
                    },
                );
                self.seats.insert(peer, Seat::Robot(slot));
            }
            _ => return Ok(()),
        }
        self.roster()
    }
    pub fn full(&self) -> bool {
        self.seats.len() >= MAX_PEERS
    }
    pub fn add_peer(&mut self, peer: PeerId, session: SessionId, now: u64) -> Result<()> {
        self.add_peer_with_mtu(peer, session, now, arena_net::transport::MTU)
    }
    pub(crate) fn add_peer_with_mtu(
        &mut self,
        peer: PeerId,
        session: SessionId,
        now: u64,
        mtu: usize,
    ) -> Result<()> {
        if self.stage != Stage::Lobby || peer == self.local || self.linked(peer) {
            return Err(Error::Phase);
        }
        if self.local == HOST && peer.0 >= MAX_PEERS as u64 {
            return Err(Error::Limit);
        }
        self.links
            .insert(peer, LinkEndpoint::with_mtu(self.local, peer, session, mtu));
        self.last_seen.insert(peer, now);
        self.installed.insert(peer, BTreeSet::new());
        if self.local == HOST {
            // Once every robot slot is taken, further guests watch.
            let free = (0..self.settings.capacity() as u8).find(|s| !self.players.contains_key(s));
            let alias = format!("Player {}", peer.0 + 1);
            let seat = match free {
                Some(slot) => {
                    self.players.insert(
                        slot,
                        Player {
                            alias,
                            ..empty(slot)
                        },
                    );
                    Seat::Robot(slot)
                }
                None => Seat::Spectator { alias },
            };
            self.seats.insert(peer, seat);
            self.roster()?;
        } else {
            self.send(HOST, Control::Connected)?;
            self.notices.push_back(Notice::Connected(self.local));
        }
        Ok(())
    }
    /// Whether this peer's transport is still in use, including to deliver a kick notice.
    pub fn linked(&self, peer: PeerId) -> bool {
        self.links.contains_key(&peer) || self.closing.contains_key(&peer)
    }
    fn send(&mut self, to: PeerId, c: Control) -> Result<()> {
        c.validate()?;
        self.links
            .get_mut(&to)
            .ok_or(Error::Unauthorized)?
            .send(&Message::Control(encode(&c)?))
    }
    fn broadcast(&mut self, c: Control) -> Result<()> {
        let peers = self.links.keys().copied().collect::<Vec<_>>();
        for p in peers {
            self.send(p, c.clone())?;
        }
        Ok(())
    }
    fn robot_selected(&self, d: &Digest) -> bool {
        self.players.values().any(|p| p.size > 0 && p.digest == *d)
    }
    /// Drops transfers of robots that nobody has selected any more. Both ends do this for the
    /// same roster, so the transfers stay bounded by the robot slots.
    fn forget_transfers(&mut self) {
        let mut uploads = std::mem::take(&mut self.uploads);
        uploads.retain(|d, _| self.robot_selected(d));
        self.uploads = uploads;
        if self.local == HOST {
            let mut outbound = std::mem::take(&mut self.outbound);
            outbound.retain(|(_, d, _)| self.robot_selected(d));
            self.outbound = outbound;
        }
    }
    fn roster(&mut self) -> Result<()> {
        self.forget_transfers();
        let ps = self.players.values().cloned().collect::<Vec<_>>();
        self.broadcast(Control::Roster {
            settings: self.settings.clone(),
            players: ps.clone(),
            seats: self.seats.clone(),
            epoch: self.epoch,
        })?;
        self.notices.push_back(Notice::Roster(
            self.settings.clone(),
            ps,
            self.seats.clone(),
            self.epoch,
        ));
        Ok(())
    }
    fn offer(&mut self, peer: PeerId, digest: Digest) -> Result<()> {
        if self
            .installed
            .get(&peer)
            .is_some_and(|set| set.contains(&digest))
        {
            return Ok(());
        }
        if let Some(bytes) = self.bots.get(&digest) {
            self.send(
                peer,
                Control::Offer {
                    digest,
                    size: bytes.len() as u32,
                },
            )?;
        }
        Ok(())
    }
    fn selected(&mut self, peer: PeerId, mut p: Player) -> Result<()> {
        if self.stage != Stage::Lobby {
            return Err(Error::Phase);
        }
        p.slot = self.slot(peer).ok_or(Error::Phase)?;
        p.ready = false;
        p.computer = false;
        p.validate()?;
        self.players.insert(p.slot, p.clone());
        if self.bots.contains_key(&p.digest) {
            let peers = self.links.keys().copied().collect::<Vec<_>>();
            for to in peers {
                self.offer(to, p.digest)?;
            }
        } else {
            self.send(peer, Control::Need(p.digest))?;
        }
        self.roster()
    }
    pub fn can_start(&self) -> bool {
        self.local == HOST
            && self.stage == Stage::Lobby
            && self.players.len() >= self.settings.minimum()
            && self
                .players
                .values()
                .all(|p| p.ready && p.size > 0 && self.bots.contains_key(&p.digest))
            && self.links.keys().all(|peer| {
                self.players.values().all(|p| {
                    self.installed
                        .get(peer)
                        .is_some_and(|set| set.contains(&p.digest))
                })
            })
    }
    pub fn peer_latencies(&self, now: u64) -> Vec<(u8, Option<u64>, bool)> {
        self.links
            .keys()
            .map(|peer| {
                (
                    peer.0 as u8,
                    self.peer_rtt_us.get(&(peer.0 as u8)).copied(),
                    self.last_seen
                        .get(peer)
                        .is_none_or(|seen| now.saturating_sub(*seen) > 3_000_000),
                )
            })
            .collect()
    }
    pub fn request(&mut self, r: Request) -> Result<()> {
        match r {
            Request::Alias(alias) => {
                Control::Alias(alias.clone()).validate()?;
                if self.local == HOST {
                    self.settings.name = Settings::lobby_name(&alias);
                    self.set_alias(HOST, alias)?;
                    self.roster()?;
                } else {
                    self.send(HOST, Control::Alias(alias))?;
                }
            }
            Request::Computer(mut p, bytes) => {
                if self.local != HOST {
                    return Err(Error::Unauthorized);
                }
                if self.stage != Stage::Lobby {
                    return Err(Error::Phase);
                }
                if p.slot as usize >= self.settings.capacity()
                    || self.players.get(&p.slot).is_some_and(|p| !p.computer)
                    || bytes.is_empty()
                    || bytes.len() > MAX_BOT_BYTES
                {
                    return Err(Error::Limit);
                }
                p.digest = *blake3::hash(&bytes).as_bytes();
                p.size = bytes.len() as u32;
                p.computer = true;
                p.ready = true;
                p.validate()?;
                self.bots.insert(p.digest, bytes);
                self.players.insert(p.slot, p.clone());
                for peer in self.links.keys().copied().collect::<Vec<_>>() {
                    self.offer(peer, p.digest)?;
                }
                self.roster()?;
            }
            Request::Eject(slot) => {
                if self.local != HOST {
                    return Err(Error::Unauthorized);
                }
                if self.stage != Stage::Lobby || self.slot(HOST) == Some(slot) {
                    return Err(Error::Phase);
                }
                match self.players.get(&slot) {
                    Some(p) if p.computer => {
                        self.players.remove(&slot);
                        self.roster()?;
                    }
                    Some(_) => {
                        let peer = self
                            .seats
                            .iter()
                            .find(|(_, seat)| **seat == Seat::Robot(slot))
                            .map(|(peer, _)| *peer)
                            .ok_or(Error::Conflict)?;
                        self.send(peer, Control::Leave(KICKED.into()))?;
                        self.drop_peer(peer, Departure::Kicked)?;
                    }
                    // The player left while the host was clicking.
                    None => {}
                }
            }
            Request::Select(mut p, bytes) => {
                if self.stage != Stage::Lobby || bytes.is_empty() || bytes.len() > MAX_BOT_BYTES {
                    return Err(Error::Phase);
                }
                p.digest = *blake3::hash(&bytes).as_bytes();
                p.size = bytes.len() as u32;
                // A guest learns their slot from the first roster.
                p.slot = self.slot(self.local).ok_or(Error::Phase)?;
                p.validate()?;
                self.bots.insert(p.digest, bytes);
                if self.local == HOST {
                    self.selected(HOST, p)?;
                } else {
                    self.send(HOST, Control::Select(p))?;
                }
            }
            Request::Ready(value) => {
                if self.local == HOST {
                    self.set_ready(HOST, value)?;
                } else {
                    self.send(HOST, Control::Ready(value))?;
                }
            }
            Request::Sit(slot) => {
                if self.local == HOST {
                    self.sit(HOST, slot)?;
                } else {
                    self.send(HOST, Control::Sit(slot))?;
                }
            }
            Request::Settings(settings) => {
                if self.local != HOST || self.stage != Stage::Lobby {
                    return Err(Error::Unauthorized);
                }
                settings.validate()?;
                if self
                    .players
                    .keys()
                    .any(|s| *s as usize >= settings.capacity())
                {
                    return Err(Error::Limit);
                }
                self.settings = settings;
                for p in self.players.values_mut() {
                    p.ready = p.computer;
                }
                self.roster()?;
            }
            Request::Start => {
                if !self.can_start() {
                    return Err(Error::Phase);
                }
                self.stage = Stage::Loading;
                self.epoch += 1;
                self.loaded.clear();
                self.input_sequences.clear();
                self.input_generation = 0;
                self.inputs.clear();
                self.roster()?;
                self.broadcast(Control::Prepare { epoch: self.epoch })?;
                self.notices.push_back(Notice::Prepare(self.epoch));
            }
            Request::Loaded(epoch) => {
                if self.local == HOST {
                    self.mark_loaded(HOST, epoch)?;
                } else {
                    self.send(HOST, Control::Loaded { epoch })?;
                }
            }
            Request::Wiring(w) => {
                w.validate()?;
                if self.local == HOST {
                    if let Some(slot) = self.slot(HOST) {
                        self.inputs.insert(slot, w);
                    }
                } else {
                    self.links
                        .get_mut(&HOST)
                        .ok_or(Error::Phase)?
                        .send(&Message::Wiring(encode(&w)?))?;
                }
            }
            Request::Frame(f) => {
                if self.local != HOST {
                    return Err(Error::Unauthorized);
                }
                f.validate()?;
                if f.input_generation != self.input_generation {
                    self.input_sequences.clear();
                    self.inputs.clear();
                    self.input_generation = f.input_generation;
                }
                let bytes = encode(&f)?;
                for link in self.links.values_mut() {
                    link.send(&Message::GameState(bytes.clone()))?;
                }
            }
            Request::Skin(s) => {
                if self.local != HOST {
                    return Err(Error::Unauthorized);
                }
                self.broadcast(Control::Skin(s))?;
            }
            Request::Pause(tick, paused) => {
                if self.local != HOST || self.stage != Stage::Playing {
                    return Err(Error::Unauthorized);
                }
                self.broadcast(Control::Pause {
                    epoch: self.epoch,
                    tick,
                    paused,
                })?;
                self.notices.push_back(Notice::Pause(tick, paused));
            }
            Request::Chat(text) => {
                let text = text[..text.floor_char_boundary(256)].to_owned();
                if self.local == HOST {
                    let alias = self.alias(HOST).unwrap_or("Host").to_owned();
                    self.broadcast(Control::Chat {
                        alias: alias.clone(),
                        text: text.clone(),
                    })?;
                    self.notices.push_back(Notice::Chat(alias, text));
                } else {
                    self.send(
                        HOST,
                        Control::Chat {
                            alias: String::new(),
                            text,
                        },
                    )?;
                }
            }
            Request::Sounds(epoch, events) => {
                if self.local != HOST {
                    return Err(Error::Unauthorized);
                }
                self.broadcast(Control::Sounds { epoch, events })?;
            }
            Request::ReturnLobby => {
                if self.local != HOST || self.stage != Stage::Playing {
                    return Err(Error::Unauthorized);
                }
                self.stage = Stage::Lobby;
                for slot in std::mem::take(&mut self.abandoned) {
                    self.players.remove(&slot);
                }
                for p in self.players.values_mut() {
                    p.ready = p.computer;
                }
                self.inputs.clear();
                self.input_sequences.clear();
                self.broadcast(Control::ReturnLobby { epoch: self.epoch })?;
                self.roster()?;
                self.notices.push_back(Notice::Lobby);
            }
            Request::Leave => {
                let reason = if self.local == HOST {
                    "The host closed the game."
                } else {
                    "Disconnected"
                };
                self.broadcast(Control::Leave(reason.into()))?;
                self.stage = Stage::Closed;
            }
        }
        Ok(())
    }
    fn set_ready(&mut self, peer: PeerId, value: bool) -> Result<()> {
        if self.stage != Stage::Lobby {
            return Err(Error::Phase);
        }
        let slot = self.slot(peer).ok_or(Error::Unauthorized)?;
        let p = self.players.get_mut(&slot).ok_or(Error::Unauthorized)?;
        // A player can confirm their selection while the BOT is uploading.
        // can_start separately requires its verified installation on every peer.
        if value && p.size == 0 {
            return Err(Error::Incompatible);
        }
        if p.ready == value {
            return Ok(());
        }
        p.ready = value;
        self.roster()
    }
    fn mark_loaded(&mut self, peer: PeerId, epoch: u64) -> Result<()> {
        if self.stage == Stage::Playing && epoch == self.epoch && self.loaded.contains(&peer) {
            return Ok(());
        }
        if self.stage != Stage::Loading || epoch != self.epoch {
            return Err(Error::Phase);
        }
        self.loaded.insert(peer);
        self.begin_when_loaded()
    }
    /// Spectators load the arena too, so the match waits for everybody in the lobby.
    fn begin_when_loaded(&mut self) -> Result<()> {
        if self.stage == Stage::Loading && self.seats.keys().all(|p| self.loaded.contains(p)) {
            self.stage = Stage::Playing;
            let epoch = self.epoch;
            self.broadcast(Control::Begin { epoch })?;
            self.notices.push_back(Notice::Begin(epoch));
        }
        Ok(())
    }
    fn control(&mut self, from: PeerId, c: Control) -> Result<()> {
        c.validate()?;
        if self.local == HOST {
            match c {
                Control::Alias(alias) => {
                    self.set_alias(from, alias)?;
                    self.roster()?;
                }
                Control::Connected => {
                    self.roster()?;
                    let digests = self
                        .players
                        .values()
                        .filter(|p| p.size > 0)
                        .map(|p| p.digest)
                        .collect::<Vec<_>>();
                    for d in digests {
                        self.offer(from, d)?;
                    }
                }
                // A guest can lose their slot, or the match can start, before these arrive.
                Control::Select(p) => {
                    if self.stage == Stage::Lobby && self.slot(from).is_some() {
                        self.selected(from, p)?;
                    }
                }
                Control::Ready(v) => {
                    if self.stage == Stage::Lobby && self.slot(from).is_some() {
                        self.set_ready(from, v)?;
                    }
                }
                Control::Sit(slot) => self.sit(from, slot)?,
                Control::Loaded { epoch } => self.mark_loaded(from, epoch)?,
                Control::Chat { text, .. } => {
                    let alias = self.alias(from).ok_or(Error::Unauthorized)?.to_owned();
                    self.broadcast(Control::Chat {
                        alias: alias.clone(),
                        text: text.clone(),
                    })?;
                    self.notices.push_back(Notice::Chat(alias, text));
                }
                Control::Installed(d) => {
                    self.installed.entry(from).or_default().insert(d);
                }
                Control::Need(d) => {
                    self.offer(from, d)?;
                }
                Control::TransferReady(d) => self.enqueue_bot(from, d)?,
                Control::Offer { digest, size } => {
                    // An offer for a robot this guest no longer has selected is out of date.
                    if self
                        .slot(from)
                        .and_then(|slot| self.players.get(&slot))
                        .is_some_and(|p| p.digest == digest && p.size == size)
                    {
                        self.start_upload(from, digest, size)?;
                    }
                }
                Control::Ping(t) => self.send(from, Control::Pong(t))?,
                Control::Pong(_) => {}
                Control::Leave(_) => self.drop_peer(from, Departure::Left)?,
                _ => return Err(Error::Unauthorized),
            }
        } else {
            if from != HOST {
                return Err(Error::Unauthorized);
            }
            match c {
                Control::Roster {
                    settings,
                    players,
                    seats,
                    epoch,
                } => {
                    self.settings = settings.clone();
                    self.epoch = epoch;
                    self.players = players.iter().cloned().map(|p| (p.slot, p)).collect();
                    self.seats = seats.clone();
                    self.forget_transfers();
                    self.notices
                        .push_back(Notice::Roster(settings, players.clone(), seats, epoch));
                    for p in players {
                        if p.size > 0 && !self.bots.contains_key(&p.digest) {
                            self.send(HOST, Control::Need(p.digest))?;
                        }
                    }
                }
                Control::Need(d) => {
                    self.send(
                        HOST,
                        Control::Offer {
                            digest: d,
                            size: self.bots.get(&d).ok_or(Error::Incompatible)?.len() as u32,
                        },
                    )?;
                }
                Control::TransferReady(d) => self.enqueue_bot(HOST, d)?,
                Control::Sounds { epoch, events } => {
                    if epoch == self.epoch {
                        self.notices.push_back(Notice::Sounds(events));
                    }
                }
                Control::Skin(s) => {
                    if s.epoch == self.epoch
                        && s.slot < 4
                        && s.positions.len() <= 16384
                        && s.positions.iter().flatten().all(|n| n.is_finite())
                    {
                        self.notices.push_back(Notice::Skin(s));
                    } else {
                        return Err(Error::Malformed);
                    }
                }
                Control::Offer { digest, size } => self.start_upload(HOST, digest, size)?,
                Control::Installed(_) => {}
                Control::Prepare { epoch } => {
                    if epoch != self.epoch || self.stage != Stage::Lobby {
                        return Err(Error::Phase);
                    }
                    self.stage = Stage::Loading;
                    self.notices.push_back(Notice::Prepare(epoch));
                }
                Control::ReturnLobby { epoch } => {
                    if epoch != self.epoch {
                        return Err(Error::Phase);
                    }
                    self.stage = Stage::Lobby;
                    self.notices.push_back(Notice::Lobby);
                }
                Control::Begin { epoch } => {
                    if epoch != self.epoch || self.stage != Stage::Loading {
                        return Err(Error::Phase);
                    }
                    self.stage = Stage::Playing;
                    self.notices.push_back(Notice::Begin(epoch));
                }
                Control::Pause {
                    epoch,
                    tick,
                    paused,
                } => {
                    if epoch == self.epoch {
                        self.notices.push_back(Notice::Pause(tick, paused));
                    }
                }
                Control::Chat { alias, text } => self.notices.push_back(Notice::Chat(alias, text)),
                Control::Departed { slot, how } => {
                    self.notices.push_back(Notice::Departed(slot, how));
                }
                Control::Ping(t) => self.send(HOST, Control::Pong(t))?,
                Control::Pong(_) => {}
                Control::Leave(reason) => {
                    self.stage = Stage::Closed;
                    self.notices.push_back(Notice::Disconnected(reason));
                }
                _ => return Err(Error::Unauthorized),
            }
        }
        Ok(())
    }
    fn start_upload(&mut self, from: PeerId, d: Digest, size: u32) -> Result<()> {
        if self.bots.contains_key(&d) {
            if self.local != HOST {
                self.send(HOST, Control::Installed(d))?;
            }
            return Ok(());
        }
        if self.uploads.contains_key(&d) {
            return Ok(());
        }
        let file = BotUpload::new(d, size as usize)?;
        self.uploads.insert(d, Upload { from, file });
        self.send(from, Control::TransferReady(d))
    }
    /// Somebody else with the same robot takes over from a sender who left.
    fn request_missing_bots(&mut self) -> Result<()> {
        for peer in self.links.keys().copied().collect::<Vec<_>>() {
            if let Some(p) = self.slot(peer).and_then(|slot| self.players.get(&slot))
                && p.size > 0
                && !self.bots.contains_key(&p.digest)
                && !self.uploads.contains_key(&p.digest)
            {
                self.send(peer, Control::Need(p.digest))?;
            }
        }
        Ok(())
    }
    fn enqueue_bot(&mut self, to: PeerId, d: Digest) -> Result<()> {
        if !self.bots.contains_key(&d) {
            return Err(Error::Incompatible);
        }
        // The receiver starts from the first byte, even if an earlier attempt is still queued.
        self.outbound.retain(|(p, h, _)| *p != to || *h != d);
        self.outbound.push_back((to, d, 0));
        Ok(())
    }
    /// Only the loss of the host ends a session. A player who goes missing leaves an
    /// empty lobby slot, or a robot for the host's computer once the match has started.
    pub fn drop_peer(&mut self, peer: PeerId, how: Departure) -> Result<()> {
        let Some(link) = self.links.remove(&peer) else {
            self.closing.remove(&peer);
            return Ok(());
        };
        if how == Departure::Kicked {
            self.closing.insert(peer, Closing { link, since: None });
        }
        self.peer_rtt_us.remove(&(peer.0 as u8));
        self.last_seen.remove(&peer);
        self.installed.remove(&peer);
        self.loaded.remove(&peer);
        self.outbound.retain(|(p, _, _)| *p != peer);
        // Whoever takes over the upload starts from its first byte.
        self.uploads.retain(|_, upload| upload.from != peer);
        let slot = self.slot(peer);
        self.seats.remove(&peer);
        if peer == HOST {
            self.stage = Stage::Closed;
            let reason = match how {
                Departure::Lost => "Connection to the host was lost.",
                Departure::Left | Departure::Kicked => "The host closed the game.",
            };
            self.notices.push_back(Notice::Disconnected(reason.into()));
        }
        if self.stage == Stage::Closed {
            return Ok(());
        }
        // A spectator leaves nothing behind.
        if let Some(slot) = slot {
            self.inputs.remove(&slot);
            self.input_sequences.remove(&slot);
            if self.stage == Stage::Lobby {
                self.players.remove(&slot);
            } else if let Some(p) = self.players.get_mut(&slot) {
                p.computer = true;
                self.abandoned.insert(slot);
            }
            self.broadcast(Control::Departed { slot, how })?;
            self.notices.push_back(Notice::Departed(slot, how));
        }
        self.roster()?;
        self.request_missing_bots()?;
        self.begin_when_loaded()
    }
    fn pump_closing(&mut self, now: u64, packets: &[Datagram], wire: &mut impl DatagramIo) {
        self.closing.retain(|peer, closing| {
            let since = *closing.since.get_or_insert(now);
            let incoming = packets.iter().filter(|d| d.from == *peer).cloned();
            let Ok(messages) = closing.link.update(now, incoming.collect(), wire) else {
                return false;
            };
            let left = messages.iter().any(|m| match m {
                Message::Goodbye => true,
                Message::Control(bytes) => matches!(decode(bytes), Ok(Control::Leave(_))),
                _ => false,
            });
            !left && now.saturating_sub(since) < KICK_NOTICE_US
        });
    }
    pub fn pump(&mut self, now: u64, wire: &mut impl DatagramIo) -> Result<()> {
        if self.stage == Stage::Loading {
            let started = *self.loading_since.get_or_insert(now);
            if now.saturating_sub(started) > 60_000_000 {
                self.stage = Stage::Closed;
                self.broadcast(Control::Leave("Arena loading timed out".into()))?;
                self.notices
                    .push_back(Notice::Disconnected("Arena loading timed out".into()));
            }
        } else {
            self.loading_since = None;
        }
        let packets = wire.receive(now, self.local);
        self.pump_closing(now, &packets, wire);
        let peers = self.links.keys().copied().collect::<Vec<_>>();
        for p in peers {
            let incoming = packets
                .iter()
                .filter(|d| d.from == p)
                .cloned()
                .collect::<Vec<_>>();
            if !incoming.is_empty() {
                self.last_seen.insert(p, now);
            }
            let messages = self
                .links
                .get_mut(&p)
                .unwrap()
                .update(now, incoming, wire)?;
            for m in messages {
                if !self.links.contains_key(&p) {
                    break;
                }
                match m {
                    Message::Control(bytes) => {
                        let c: Control = decode(&bytes)?;
                        if let Control::Pong(t) = c {
                            self.rtt_us = now.saturating_sub(t);
                            let sample = self.rtt_us;
                            self.peer_rtt_us
                                .entry(p.0 as u8)
                                .and_modify(|old| *old = (*old * 3 + sample) / 4)
                                .or_insert(sample);
                        } else {
                            self.control(p, c)?;
                        }
                    }
                    Message::Wiring(bytes) if self.local == HOST => {
                        let w: Wiring = decode(&bytes)?;
                        w.validate()?;
                        if let Some(slot) = self.slot(p)
                            && w.epoch == self.epoch
                            && w.generation == self.input_generation
                            && self
                                .input_sequences
                                .get(&slot)
                                .is_none_or(|old| (w.generation, w.sequence) > *old)
                        {
                            self.input_sequences
                                .insert(slot, (w.generation, w.sequence));
                            self.inputs.insert(slot, w);
                        }
                    }
                    Message::GameState(bytes) if p == HOST => {
                        let f: Frame = decode(&bytes)?;
                        f.validate()?;
                        if f.epoch == self.epoch {
                            self.notices.push_back(Notice::Frame(f));
                        }
                    }
                    Message::Goodbye => self.drop_peer(p, Departure::Left)?,
                    _ => return Err(Error::Unauthorized),
                }
            }
            let chunks = self
                .links
                .get_mut(&p)
                .map(|l| std::mem::take(&mut l.bulk_received))
                .unwrap_or_default();
            for bytes in chunks {
                if bytes.len() < 36 {
                    return Err(Error::Malformed);
                }
                let digest: Digest = bytes[..32].try_into().unwrap();
                let offset = u32::from_le_bytes(bytes[32..36].try_into().unwrap()) as usize;
                if self.bots.contains_key(&digest) {
                    continue;
                }
                let Some(upload) = self.uploads.get_mut(&digest).filter(|u| u.from == p) else {
                    // The rest of a transfer that was dropped.
                    continue;
                };
                match upload.file.chunk(offset, &bytes[36..]) {
                    // The tail of an earlier attempt. The sender starts again.
                    Err(Error::Conflict) => continue,
                    result => result?,
                }
                // Transfer length is verified by BotUpload, exposed without allocating another buffer.
                if upload.file.complete() {
                    let (_, data) = self.uploads.remove(&digest).unwrap().file.finish()?;
                    self.notices.push_back(Notice::Bot(digest, data.clone()));
                    self.bots.insert(digest, data);
                    if self.local == HOST {
                        let peers = self.links.keys().copied().collect::<Vec<_>>();
                        for to in peers {
                            self.offer(to, digest)?;
                        }
                    } else {
                        self.send(HOST, Control::Installed(digest))?;
                    }
                }
            }
        }
        // At most four chunks per pump; bulk cannot monopolise control/snapshot packets.
        for _ in 0..4 {
            let Some((peer, digest, offset)) = self.outbound.pop_front() else {
                break;
            };
            if let Some(data) = self.bots.get(&digest) {
                let end = (offset + 988).min(data.len());
                let mut chunk = digest.to_vec();
                chunk.extend((offset as u32).to_le_bytes());
                chunk.extend(&data[offset..end]);
                if let Some(link) = self.links.get_mut(&peer) {
                    link.send_bulk(chunk)?;
                    if end < data.len() {
                        self.outbound.push_back((peer, digest, end));
                    }
                }
            }
        }
        if now.saturating_sub(self.last_ping) >= 500_000 {
            self.last_ping = now;
            let peers = self.links.keys().copied().collect::<Vec<_>>();
            for p in peers {
                self.send(p, Control::Ping(now))?;
            }
        }
        for peer in self
            .last_seen
            .iter()
            .filter(|(_, at)| now.saturating_sub(**at) > TIMEOUT_US)
            .map(|(p, _)| *p)
            .collect::<Vec<_>>()
        {
            self.drop_peer(peer, Departure::Lost)?;
        }
        let available = self.can_start();
        if available != self.start_available {
            self.start_available = available;
            self.notices.push_back(Notice::StartAvailable(available));
        }
        if self.notices.len() > 1024 {
            return Err(Error::Limit);
        }
        Ok(())
    }
}
