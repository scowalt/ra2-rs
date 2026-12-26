//! Which textures every robot in the lobby uses, who has them, and who still needs them.
//! Pure bookkeeping: `Node` sends the messages and chunks this module asks for.
use arena_net::{
    HOST, PeerId, Result,
    lobby::{BotUpload, Digest},
    textures::{Paint, TextureRef},
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};

/// Downloads in progress at one time. More would only hold memory.
const MAX_PULLS: usize = 16;

struct Pull {
    from: PeerId,
    upload: BotUpload,
}
struct Push {
    to: PeerId,
    digest: Digest,
    bytes: Arc<[u8]>,
    offset: usize,
}

pub struct TextureSync {
    host: bool,
    robots: BTreeMap<u8, Vec<TextureRef>>,
    /// Who sends the textures of the robot in a slot. A guest gets all of them from the host.
    sources: BTreeMap<u8, PeerId>,
    /// Slots whose list has been compared with the files on this machine.
    surveyed: BTreeSet<u8>,
    content: BTreeMap<Digest, Arc<[u8]>>,
    pulls: BTreeMap<Digest, Pull>,
    pushes: VecDeque<Push>,
    /// Guests that asked the host for content it is still downloading.
    waiting: BTreeMap<Digest, BTreeSet<PeerId>>,
    /// Host only: what each guest reported.
    held: BTreeMap<PeerId, BTreeSet<Digest>>,
}
impl TextureSync {
    pub fn new(host: bool) -> Self {
        Self {
            host,
            robots: BTreeMap::new(),
            sources: BTreeMap::new(),
            surveyed: BTreeSet::new(),
            content: BTreeMap::new(),
            pulls: BTreeMap::new(),
            pushes: VecDeque::new(),
            waiting: BTreeMap::new(),
            held: BTreeMap::new(),
        }
    }
    pub fn robots(&self) -> &BTreeMap<u8, Vec<TextureRef>> {
        &self.robots
    }
    pub fn content(&self, digest: &Digest) -> Option<&Arc<[u8]>> {
        self.content.get(digest)
    }
    /// A robot chosen on this machine, whose textures are all here.
    pub fn select(&mut self, slot: u8, paint: Paint) {
        let (textures, content): (Vec<_>, Vec<_>) = paint
            .into_iter()
            .map(|(t, bytes)| {
                let digest = t.digest;
                (t, (digest, bytes))
            })
            .unzip();
        self.set_robot(slot, HOST, textures);
        self.survey(slot, content);
    }
    /// A robot chosen by another player, whose textures `source` can send.
    pub fn declare(&mut self, slot: u8, source: PeerId, textures: Vec<TextureRef>) {
        let own = textures.iter().map(|t| t.digest).collect::<Vec<_>>();
        self.set_robot(slot, source, textures);
        if self.host {
            // Its owner already has everything it uses and is not asked to report it.
            self.held.entry(source).or_default().extend(own);
        }
    }
    fn set_robot(&mut self, slot: u8, source: PeerId, textures: Vec<TextureRef>) {
        self.surveyed.remove(&slot);
        self.sources.insert(slot, source);
        self.robots.insert(slot, textures);
        self.prune();
    }
    /// Content found on this machine for the robot in `slot`. The rest will be downloaded.
    /// Returns everything available for the robot, for a guest to report to the host.
    pub fn survey(&mut self, slot: u8, found: Vec<(Digest, Arc<[u8]>)>) -> Vec<Digest> {
        for (digest, bytes) in found {
            if self.referenced(&digest) {
                self.install(digest, bytes);
            }
        }
        self.surveyed.insert(slot);
        let digests = self
            .robots
            .get(&slot)
            .into_iter()
            .flatten()
            .map(|t| t.digest)
            .filter(|d| self.content.contains_key(d))
            .collect::<BTreeSet<_>>();
        digests.into_iter().collect()
    }
    /// Forgets robots that left the lobby.
    pub fn retain_slots(&mut self, keep: impl Fn(u8) -> bool) {
        self.robots.retain(|slot, _| keep(*slot));
        self.sources.retain(|slot, _| keep(*slot));
        self.surveyed.retain(|slot| keep(*slot));
        self.prune();
    }
    /// Ends every upload from this machine. A later request starts from the first byte.
    pub fn stop_sending(&mut self) {
        self.pushes.clear();
    }
    pub fn drop_peer(&mut self, peer: PeerId) {
        self.held.remove(&peer);
        self.pushes.retain(|p| p.to != peer);
        self.pulls.retain(|_, p| p.from != peer);
        for peers in self.waiting.values_mut() {
            peers.remove(&peer);
        }
    }
    /// Requests to send now. Safe to call at any time.
    pub fn requests(&mut self) -> Result<Vec<(PeerId, Digest)>> {
        let mut wanted: BTreeMap<Digest, (u32, BTreeSet<PeerId>)> = BTreeMap::new();
        for slot in &self.surveyed {
            let Some(from) = self.sources.get(slot) else {
                continue;
            };
            for t in self.robots.get(slot).into_iter().flatten() {
                if !self.content.contains_key(&t.digest) {
                    wanted
                        .entry(t.digest)
                        .or_insert((t.size, BTreeSet::new()))
                        .1
                        .insert(*from);
                }
            }
        }
        let mut requests = vec![];
        for (digest, (size, from)) in wanted {
            if self.pulls.len() >= MAX_PULLS {
                break;
            }
            if self.pulls.contains_key(&digest) {
                continue;
            }
            let from = *from.first().expect("a wanted texture has an owner");
            let upload = BotUpload::new(digest, size as usize)?;
            self.pulls.insert(digest, Pull { from, upload });
            requests.push((from, digest));
        }
        Ok(requests)
    }
    pub fn needed_by(&mut self, peer: PeerId, digest: Digest) {
        if let Some(bytes) = self.content.get(&digest).cloned() {
            self.push(peer, digest, bytes);
        } else if self.referenced(&digest) {
            self.waiting.entry(digest).or_default().insert(peer);
        }
    }
    pub fn held_by(&mut self, peer: PeerId, digests: Vec<Digest>) {
        self.held.entry(peer).or_default().extend(digests);
        self.prune();
    }
    /// Returns the content once its last chunk arrives and its hash is right.
    pub fn chunk(
        &mut self,
        from: PeerId,
        digest: Digest,
        offset: usize,
        bytes: &[u8],
    ) -> Result<Option<Arc<[u8]>>> {
        let Some(pull) = self.pulls.get_mut(&digest).filter(|p| p.from == from) else {
            // The rest of a download that is no longer needed.
            return Ok(None);
        };
        match pull.upload.chunk(offset, bytes) {
            Ok(()) => {}
            // The tail of an earlier attempt. The sender starts again from the first byte.
            Err(arena_net::Error::Conflict) => return Ok(None),
            Err(e) => return Err(e),
        }
        if !pull.upload.complete() {
            return Ok(None);
        }
        let pull = self.pulls.remove(&digest).expect("pull is present");
        let bytes: Arc<[u8]> = pull.upload.finish()?.1.into();
        self.install(digest, bytes.clone());
        Ok(Some(bytes))
    }
    /// The next piece for a receiver that is `ready`, taking turns between all of them.
    pub fn next_chunk(
        &mut self,
        size: usize,
        ready: impl Fn(PeerId) -> bool,
    ) -> Option<(PeerId, Digest, usize, Vec<u8>)> {
        let next = self.pushes.iter().position(|p| ready(p.to))?;
        let mut push = self.pushes.remove(next)?;
        let offset = push.offset;
        push.offset = (offset + size).min(push.bytes.len());
        let chunk = push.bytes[offset..push.offset].to_vec();
        let (to, digest) = (push.to, push.digest);
        if push.offset < push.bytes.len() {
            self.pushes.push_back(push);
        }
        Some((to, digest, offset, chunk))
    }
    /// Whether this host and every guest can draw every robot.
    pub fn settled(&self, guests: impl Iterator<Item = PeerId> + Clone) -> bool {
        self.robots.values().flatten().all(|t| {
            self.content.contains_key(&t.digest)
                && guests.clone().all(|g| {
                    self.held
                        .get(&g)
                        .is_some_and(|held| held.contains(&t.digest))
                })
        })
    }
    fn referenced(&self, digest: &Digest) -> bool {
        self.robots.values().flatten().any(|t| t.digest == *digest)
    }
    fn install(&mut self, digest: Digest, bytes: Arc<[u8]>) {
        self.pulls.remove(&digest);
        for peer in self.waiting.remove(&digest).unwrap_or_default() {
            self.push(peer, digest, bytes.clone());
        }
        self.content.insert(digest, bytes);
    }
    fn push(&mut self, to: PeerId, digest: Digest, bytes: Arc<[u8]>) {
        self.pushes.retain(|p| p.to != to || p.digest != digest);
        self.pushes.push_back(Push {
            to,
            digest,
            bytes,
            offset: 0,
        });
    }
    /// Forgets everything about images that no robot uses. Memory then stays bounded by the
    /// robots in the lobby, however often players change them.
    ///
    /// This is the only place where a record is dropped, on every machine. All of them see the
    /// same changes in the same order, so a guest drops an image exactly when the host stops
    /// counting on it. Between two uses each side starts over. A machine that was stuck and
    /// sees several changes at once answers for the last one, which is all the host waits for.
    fn prune(&mut self) {
        let used = self.robots.values().flatten().map(|t| t.digest);
        let used = used.collect::<BTreeSet<_>>();
        self.content.retain(|d, _| used.contains(d));
        self.waiting.retain(|d, _| used.contains(d));
        for held in self.held.values_mut() {
            held.retain(|d| used.contains(d));
        }
        // Only somebody with that robot can send it.
        let (robots, sources) = (&self.robots, &self.sources);
        self.pulls.retain(|digest, pull| {
            sources
                .iter()
                .filter(|(_, source)| **source == pull.from)
                .filter_map(|(slot, _)| robots.get(slot))
                .flatten()
                .any(|t| t.digest == *digest)
        });
    }
}
