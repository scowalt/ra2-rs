//! Stateful lobby, BOT transfer, load barrier and native match delivery over admitted links.
//! This module has no socket or GUI dependency; the IP service only performs admission.
use crate::{LinkEndpoint, textures::TextureSync};
use arena_net::{
    codec::Message,
    lobby::{BotUpload, Digest, MAX_BOT_BYTES},
    session::*,
    textures::{Paint, TextureRef},
    transport::{Datagram, DatagramIo},
    *,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};
#[derive(Clone, Debug)]
pub enum Notice {
    Connected(u8),
    Roster(Settings, Vec<Player>, u64),
    StartAvailable(bool),
    Bot(Digest, Vec<u8>),
    /// Textures of a robot from another machine. Answer with `Request::Textures`.
    Textures(u8, Vec<TextureRef>),
    /// Texture content that arrived from another player.
    Texture(Digest, Arc<[u8]>),
    /// The room needs a password. `refused` means that the one just given was wrong.
    Password {
        refused: bool,
    },
    Prepare(u64),
    Begin(u64),
    Lobby,
    Frame(Frame),
    Skin(Skin),
    Sounds(Vec<(String, [f32; 3])>),
    Strikes(Vec<(u8, Strike)>),
    Pause(u64, bool),
    Chat(String, String),
    /// A player other than this one is gone; the roster that follows has the new state.
    Departed(u8, Departure),
    Disconnected(String),
}
#[derive(Clone, Debug)]
pub enum Request {
    Select(Player, Vec<u8>, Paint),
    Computer(Player, Vec<u8>, Paint),
    /// Content that this machine already has for the robot in a slot.
    Textures(u8, Vec<(Digest, Arc<[u8]>)>),
    /// Frees a lobby slot: removes a computer opponent or kicks a player.
    Eject(u8),
    Alias(String),
    Ready(bool),
    Settings(Settings),
    Start,
    Loaded(u64),
    Frame(Frame),
    Skin(Skin),
    Wiring(Wiring),
    ReturnLobby,
    Sounds(u64, Vec<(String, [f32; 3])>),
    Strikes(u64, Vec<(u8, Strike)>),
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
    pub epoch: u64,
    pub links: BTreeMap<PeerId, LinkEndpoint>,
    pub bots: BTreeMap<Digest, Vec<u8>>,
    pub textures: TextureSync,
    pub notices: VecDeque<Notice>,
    pub inputs: BTreeMap<u8, Wiring>,
    pub rtt_us: u64,
    pub peer_rtt_us: BTreeMap<u8, u64>,
    /// BOTs arriving now, and who sends each of them.
    uploads: BTreeMap<Digest, (PeerId, BotUpload)>,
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
/// Content bytes in one bulk message, after the digest and the offset.
const CHUNK: usize = 988;
fn bulk_chunk(digest: &Digest, offset: usize, data: &[u8]) -> Vec<u8> {
    let mut chunk = digest.to_vec();
    chunk.extend((offset as u32).to_le_bytes());
    chunk.extend(data);
    chunk
}
fn validate_paint(paint: &Paint) -> Result<Vec<TextureRef>> {
    let textures = paint.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>();
    arena_net::textures::validate(&textures)?;
    Ok(textures)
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
            epoch: 0,
            links: BTreeMap::new(),
            bots: BTreeMap::new(),
            textures: TextureSync::new(local == HOST),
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
        if self.local == HOST
            && (peer.0 >= self.settings.capacity() as u64
                || self.players.len() >= self.settings.capacity()
                || self.players.contains_key(&(peer.0 as u8)))
        {
            return Err(Error::Limit);
        }
        self.links
            .insert(peer, LinkEndpoint::with_mtu(self.local, peer, session, mtu));
        self.last_seen.insert(peer, now);
        self.installed.insert(peer, BTreeSet::new());
        if self.local == HOST {
            self.players.insert(peer.0 as u8, empty(peer.0 as u8));
            self.roster()?;
        } else {
            self.send(HOST, Control::Connected)?;
            self.notices
                .push_back(Notice::Connected(self.local.0 as u8));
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
    fn roster(&mut self) -> Result<()> {
        let ps = self.players.values().cloned().collect::<Vec<_>>();
        self.broadcast(Control::Roster {
            settings: self.settings.clone(),
            players: ps.clone(),
            epoch: self.epoch,
        })?;
        self.notices
            .push_back(Notice::Roster(self.settings.clone(), ps, self.epoch));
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
    fn textures_control(&self, slot: u8) -> Control {
        Control::Textures {
            slot,
            textures: self.textures.robots()[&slot].clone(),
        }
    }
    /// The roster goes first: guests keep textures only for slots that are in it.
    fn announce_robot(&mut self, slot: u8) -> Result<()> {
        self.roster()?;
        let owner = PeerId(u64::from(slot));
        for peer in self.links.keys().copied().collect::<Vec<_>>() {
            if peer != owner {
                self.send(peer, self.textures_control(slot))?;
            }
        }
        Ok(())
    }
    fn selected(&mut self, peer: PeerId, mut p: Player) -> Result<()> {
        if self.stage != Stage::Lobby || !self.players.contains_key(&(peer.0 as u8)) {
            return Err(Error::Phase);
        }
        p.slot = peer.0 as u8;
        p.ready = false;
        p.computer = false;
        p.validate()?;
        self.players.insert(p.slot, p.clone());
        self.update_transfers()?;
        if self.bots.contains_key(&p.digest) {
            let peers = self.links.keys().copied().collect::<Vec<_>>();
            for to in peers {
                self.offer(to, p.digest)?;
            }
        }
        self.announce_robot(p.slot)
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
            && self.textures.settled(self.links.keys().copied())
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
                    self.players.get_mut(&0).ok_or(Error::Phase)?.alias = alias;
                    self.roster()?;
                } else {
                    self.send(HOST, Control::Alias(alias))?;
                }
            }
            Request::Computer(mut p, bytes, paint) => {
                if self.local != HOST {
                    return Err(Error::Unauthorized);
                }
                if self.stage != Stage::Lobby {
                    return Err(Error::Phase);
                }
                if p.slot == 0
                    || p.slot as usize >= self.settings.capacity()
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
                validate_paint(&paint)?;
                self.bots.insert(p.digest, bytes);
                self.textures.select(p.slot, paint);
                self.players.insert(p.slot, p.clone());
                self.update_transfers()?;
                for peer in self.links.keys().copied().collect::<Vec<_>>() {
                    self.offer(peer, p.digest)?;
                }
                self.announce_robot(p.slot)?;
            }
            Request::Eject(slot) => {
                if self.local != HOST {
                    return Err(Error::Unauthorized);
                }
                if self.stage != Stage::Lobby || slot == 0 {
                    return Err(Error::Phase);
                }
                match self.players.get(&slot) {
                    Some(p) if p.computer => {
                        self.players.remove(&slot);
                        self.forget_textures();
                        self.roster()?;
                    }
                    Some(_) => {
                        let peer = PeerId(slot.into());
                        self.send(peer, Control::Leave(KICKED.into()))?;
                        self.drop_peer(peer, Departure::Kicked)?;
                    }
                    // The player left while the host was clicking.
                    None => {}
                }
            }
            Request::Select(mut p, bytes, paint) => {
                if self.stage != Stage::Lobby || bytes.is_empty() || bytes.len() > MAX_BOT_BYTES {
                    return Err(Error::Phase);
                }
                p.digest = *blake3::hash(&bytes).as_bytes();
                p.size = bytes.len() as u32;
                p.slot = self.local.0 as u8;
                p.validate()?;
                let textures = validate_paint(&paint)?;
                self.bots.insert(p.digest, bytes);
                self.textures.select(p.slot, paint);
                if self.local == HOST {
                    self.selected(HOST, p)?;
                } else {
                    self.outbound.retain(|(_, d, _)| *d == p.digest);
                    self.send(HOST, Control::Select(p, textures))?;
                }
            }
            Request::Textures(slot, found) => {
                let held = self.textures.survey(slot, found);
                if self.local != HOST && !held.is_empty() {
                    self.send(HOST, Control::HaveTextures(held))?;
                }
            }
            Request::Ready(value) => {
                if self.local == HOST {
                    self.set_ready(HOST, value)?;
                } else {
                    self.send(HOST, Control::Ready(value))?;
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
                    self.inputs.insert(0, w);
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
                let text = text.chars().take(256).collect::<String>();
                if self.local == HOST {
                    let alias = self
                        .players
                        .get(&0)
                        .map_or("Host", |p| &p.alias)
                        .to_string();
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
            Request::Strikes(epoch, strikes) => {
                if self.local != HOST {
                    return Err(Error::Unauthorized);
                }
                self.broadcast(Control::Strikes { epoch, strikes })?;
            }
            Request::ReturnLobby => {
                if self.local != HOST || self.stage != Stage::Playing {
                    return Err(Error::Unauthorized);
                }
                self.stage = Stage::Lobby;
                for slot in std::mem::take(&mut self.abandoned) {
                    self.players.remove(&slot);
                }
                self.forget_textures();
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
        let p = self
            .players
            .get_mut(&(peer.0 as u8))
            .ok_or(Error::Unauthorized)?;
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
    fn begin_when_loaded(&mut self) -> Result<()> {
        if self.stage == Stage::Loading
            && self.loaded.len() == self.players.values().filter(|p| !p.computer).count()
        {
            let epoch = self.epoch;
            self.stage = Stage::Playing;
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
                    self.players
                        .get_mut(&(from.0 as u8))
                        .ok_or(Error::Unauthorized)?
                        .alias = alias;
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
                    for slot in self.textures.robots().keys().copied().collect::<Vec<_>>() {
                        self.send(from, self.textures_control(slot))?;
                    }
                }
                Control::Select(p, textures) => {
                    if self.stage == Stage::Lobby {
                        let slot = from.0 as u8;
                        self.textures.declare(slot, textures.clone());
                        self.notices.push_back(Notice::Textures(slot, textures));
                        self.selected(from, p)?;
                    }
                }
                Control::NeedTexture(digest) => self.textures.needed_by(from, digest),
                Control::HaveTextures(digests) => self.textures.held_by(from, digests),
                Control::Ready(v) => {
                    if self.stage == Stage::Lobby {
                        self.set_ready(from, v)?;
                    }
                }
                Control::Loaded { epoch } => self.mark_loaded(from, epoch)?,
                Control::Chat { text, .. } => {
                    let alias = self
                        .players
                        .get(&(from.0 as u8))
                        .ok_or(Error::Unauthorized)?
                        .alias
                        .clone();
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
                    let player = self.players.get(&(from.0 as u8));
                    // The offer of a player who has since changed robots is out of date.
                    if player.is_some_and(|p| p.digest == digest && p.size == size) {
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
                    epoch,
                } => {
                    self.settings = settings.clone();
                    self.epoch = epoch;
                    self.players = players.iter().cloned().map(|p| (p.slot, p)).collect();
                    self.forget_textures();
                    self.update_transfers()?;
                    self.notices
                        .push_back(Notice::Roster(settings, players.clone(), epoch));
                    for p in players {
                        if p.size > 0 && !self.bots.contains_key(&p.digest) {
                            self.send(HOST, Control::Need(p.digest))?;
                        }
                    }
                }
                Control::Textures { slot, textures } => {
                    if u64::from(slot) != self.local.0 {
                        self.textures.declare(slot, textures.clone());
                        self.notices.push_back(Notice::Textures(slot, textures));
                    }
                }
                Control::NeedTexture(digest) => self.textures.needed_by(HOST, digest),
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
                Control::Strikes { epoch, strikes } => {
                    if epoch == self.epoch {
                        self.notices.push_back(Notice::Strikes(strikes));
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
        if self.uploads.len() >= 8 {
            return Err(Error::Limit);
        }
        self.uploads
            .insert(d, (from, BotUpload::new(d, size as usize)?));
        self.send(from, Control::TransferReady(d))
    }
    /// Stops BOT transfers for robots that nobody has any more. The host then asks everyone
    /// who can send a missing BOT; it takes the first offer and ignores the others.
    fn update_transfers(&mut self) -> Result<()> {
        let players = &self.players;
        let has = |slot: u64, d: &Digest| {
            let player = players.values().find(|p| u64::from(p.slot) == slot);
            player.is_some_and(|p| p.digest == *d)
        };
        let used = |d: &Digest| players.values().any(|p| p.digest == *d);
        if self.local != HOST {
            self.uploads.retain(|d, _| used(d));
            return Ok(());
        }
        self.uploads.retain(|d, (from, _)| has(from.0, d));
        self.outbound.retain(|(_, d, _)| used(d));
        let missing = |p: &&Player| {
            p.size > 0
                && !self.bots.contains_key(&p.digest)
                && !self.uploads.contains_key(&p.digest)
        };
        let missing = players.values().filter(missing);
        let missing = missing.map(|p| (PeerId(u64::from(p.slot)), p.digest));
        for (peer, digest) in missing.collect::<Vec<_>>() {
            if self.links.contains_key(&peer) {
                self.send(peer, Control::Need(digest))?;
            }
        }
        Ok(())
    }
    fn enqueue_bot(&mut self, to: PeerId, d: Digest) -> Result<()> {
        if !self.bots.contains_key(&d) {
            return Err(Error::Incompatible);
        }
        // A receiver asks again only when it starts from the first byte.
        self.outbound.retain(|(p, h, _)| *p != to || *h != d);
        if self.outbound.len() >= 32 {
            return Err(Error::Limit);
        }
        self.outbound.push_back((to, d, 0));
        Ok(())
    }
    fn forget_textures(&mut self) {
        self.textures
            .retain_slots(|slot| self.players.contains_key(&slot));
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
        let slot = peer.0 as u8;
        self.textures.drop_peer(peer);
        self.peer_rtt_us.remove(&slot);
        self.last_seen.remove(&peer);
        self.installed.remove(&peer);
        self.loaded.remove(&peer);
        self.inputs.remove(&slot);
        self.input_sequences.remove(&slot);
        self.outbound.retain(|(p, _, _)| *p != peer);
        if peer == HOST {
            self.stage = Stage::Closed;
            let reason = match how {
                Departure::Lost => "Connection to the host was lost.",
                Departure::Left | Departure::Kicked => "The host closed the game.",
            };
            self.notices.push_back(Notice::Disconnected(reason.into()));
            return Ok(());
        }
        match self.stage {
            Stage::Closed => return Ok(()),
            Stage::Lobby => {
                self.players.remove(&slot);
                self.forget_textures();
                self.update_transfers()?;
            }
            Stage::Loading | Stage::Playing => {
                if let Some(p) = self.players.get_mut(&slot) {
                    p.computer = true;
                    self.abandoned.insert(slot);
                }
            }
        }
        self.broadcast(Control::Departed { slot, how })?;
        self.notices.push_back(Notice::Departed(slot, how));
        self.roster()?;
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
                        if w.epoch == self.epoch
                            && w.generation == self.input_generation
                            && self
                                .input_sequences
                                .get(&(p.0 as u8))
                                .is_none_or(|old| (w.generation, w.sequence) > *old)
                        {
                            self.input_sequences
                                .insert(p.0 as u8, (w.generation, w.sequence));
                            self.inputs.insert(p.0 as u8, w);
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
                let Some((from, upload)) = self.uploads.get_mut(&digest) else {
                    if let Some(data) = self.textures.chunk(p, digest, offset, &bytes[36..])? {
                        self.notices.push_back(Notice::Texture(digest, data));
                        if self.local != HOST {
                            self.send(HOST, Control::HaveTextures(vec![digest]))?;
                        }
                    }
                    continue;
                };
                if *from != p {
                    continue;
                }
                match upload.chunk(offset, &bytes[36..]) {
                    // The tail of an earlier attempt. The sender starts from the first byte.
                    Err(Error::Conflict) => continue,
                    result => result?,
                }
                // Transfer length is verified by BotUpload, exposed without allocating another buffer.
                if upload.complete() {
                    let (_, data) = self.uploads.remove(&digest).unwrap().1.finish()?;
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
        if self.stage == Stage::Lobby {
            for (to, digest) in self.textures.requests()? {
                self.send(to, Control::NeedTexture(digest))?;
            }
        }
        // At most four chunks per pump; bulk cannot monopolise control/snapshot packets.
        for _ in 0..4 {
            let links = &self.links;
            let ready = |to| links.get(&to).is_some_and(LinkEndpoint::bulk_ready);
            // Robots go first. Textures use what is left.
            let bot = self.outbound.iter().position(|(to, ..)| ready(*to));
            let (peer, chunk) =
                if let Some((peer, digest, offset)) = bot.and_then(|n| self.outbound.remove(n)) {
                    let Some(data) = self.bots.get(&digest) else {
                        continue;
                    };
                    let end = (offset + CHUNK).min(data.len());
                    if end < data.len() {
                        self.outbound.push_back((peer, digest, end));
                    }
                    (peer, bulk_chunk(&digest, offset, &data[offset..end]))
                } else if let Some((peer, digest, offset, data)) =
                    self.textures.next_chunk(CHUNK, ready)
                {
                    (peer, bulk_chunk(&digest, offset, &data))
                } else {
                    break;
                };
            if let Some(link) = self.links.get_mut(&peer) {
                link.send_bulk(chunk)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_guest_takes_strikes_only_for_its_own_epoch_and_only_the_host_sends_them() {
        let settings = Settings {
            name: "Strikes".into(),
            arena: "box".into(),
            mode: 0,
            minutes: 5,
            hazards: false,
            weight: None,
        };
        let mut guest = Node::new(PeerId(1), settings).unwrap();
        guest.epoch = 3;
        let strike = Strike {
            component: 0,
            body: 0,
            point: Default::default(),
            outward: [0., 1., 0.].into(),
            hp: 5.,
            sparks: true,
            debris: arena_core::effects::Debris::Metal,
            mark: None,
            broke: false,
        };
        let strikes = |epoch| Control::Strikes {
            epoch,
            strikes: vec![(0, strike)],
        };
        guest.control(HOST, strikes(2)).unwrap();
        assert!(guest.notices.is_empty());
        guest.control(HOST, strikes(3)).unwrap();
        assert!(
            matches!(guest.notices.pop_front(), Some(Notice::Strikes(s)) if s == [(0, strike)])
        );
        assert!(guest.control(PeerId(2), strikes(3)).is_err());
        assert!(matches!(
            guest.request(Request::Strikes(3, vec![(0, strike)])),
            Err(Error::Unauthorized)
        ));
    }
}
