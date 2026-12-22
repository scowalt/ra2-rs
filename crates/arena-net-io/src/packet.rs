//! Lightyear packet/channel adapter. The byte IO below it has no Lightyear dependency.
use arena_net::Result;
use arena_net::{
    codec::{self, Message},
    transport::*,
    *,
};
use bevy_app::App;
use bevy_ecs::prelude::*;
use bevy_time::{Real, Time};
use lightyear_core::prelude::LocalTimeline;
use lightyear_link::{Link, LinkMtu, Linked};
use lightyear_transport::{
    channel::ChannelKind,
    plugin::{PacketAcked, TransportPlugin},
    prelude::*,
};
use std::time::Duration;
/// How long a late acknowledgement still counts. Longer than any round trip worth playing on.
const ACK_MEMORY: Duration = Duration::from_secs(5);
/// Round trips measured on acknowledged packets.
#[derive(Resource)]
struct RoundTrip {
    last: Duration,
    best: Duration,
}
/// Limits how much of a file is on its way at once. The transport sends whatever it is given,
/// so without this a BOT fills the queue of a slow connection, looks lost, and is repeated.
struct BulkPace {
    in_flight: usize,
    window: usize,
}
impl BulkPace {
    /// The least still moves a BOT when the route has become slower than its best round trip.
    const WINDOWS: std::ops::RangeInclusive<usize> = 16..=512;
    /// Files may lengthen the round trip by this much. Anything more is a growing queue.
    const QUEUE: Duration = Duration::from_millis(150);
    fn acknowledged(&mut self, count: usize, trip: &RoundTrip) {
        self.in_flight = self.in_flight.saturating_sub(count);
        self.window = if trip.last > trip.best + Self::QUEUE {
            self.window.saturating_sub(count.div_ceil(4))
        } else {
            self.window + count
        }
        .clamp(*Self::WINDOWS.start(), *Self::WINDOWS.end());
    }
}
pub struct InputLane;
pub struct SnapshotLane;
pub struct EventLane;
pub struct BulkLane;
pub struct LinkEndpoint {
    app: App,
    entity: Entity,
    pub local: PeerId,
    pub remote: PeerId,
    pub session: SessionId,
    elapsed: u64,
    pub sent_bytes: u64,
    pub received_bytes: u64,
    pub bulk_received: Vec<Vec<u8>>,
    pub rejected: u64,
    pace: BulkPace,
}
impl LinkEndpoint {
    pub fn new(local: PeerId, remote: PeerId, session: SessionId) -> Self {
        Self::with_mtu(local, remote, session, MTU)
    }
    pub(crate) fn with_mtu(local: PeerId, remote: PeerId, session: SessionId, mtu: usize) -> Self {
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<LocalTimeline>()
            .insert_resource(RoundTrip {
                last: Duration::ZERO,
                best: Duration::MAX,
            })
            .add_plugins(TransportPlugin);
        app.add_observer(
            |ack: On<PacketAcked>, mut links: Query<&mut Link>, mut trip: ResMut<RoundTrip>| {
                trip.last = ack.rtt_sample;
                trip.best = trip.best.min(ack.rtt_sample);
                if let Ok(mut link) = links.get_mut(ack.entity) {
                    let sample = ack
                        .rtt_sample
                        .clamp(Duration::from_millis(1), Duration::from_secs(2));
                    let old = link.stats.rtt;
                    // A longer round trip counts at once: packets waiting in a queue are not
                    // lost, and repeating them makes the queue longer.
                    link.stats.rtt = sample.max(old.mul_f32(0.875) + sample.mul_f32(0.125));
                    link.stats.jitter =
                        link.stats.jitter.mul_f32(0.75) + old.abs_diff(sample).mul_f32(0.25);
                }
            },
        );
        app.add_channel::<InputLane>(ChannelSettings {
            mode: ChannelMode::UnorderedUnreliable,
            priority: 10.,
            retry_unsent_messages: false,
            ..Default::default()
        });
        app.add_channel::<SnapshotLane>(ChannelSettings {
            mode: ChannelMode::SequencedUnreliable,
            priority: 5.,
            retry_unsent_messages: false,
            ..Default::default()
        });
        let reliable = ReliableSettings {
            rtt_resend_min_delay: Duration::from_millis(50),
            ..Default::default()
        };
        app.add_channel::<EventLane>(ChannelSettings {
            mode: ChannelMode::OrderedReliable(reliable),
            priority: 8.,
            ..Default::default()
        });
        app.add_channel::<BulkLane>(ChannelSettings {
            mode: ChannelMode::OrderedReliable(reliable),
            priority: 0.5,
            ..Default::default()
        });
        app.finish();
        app.cleanup();
        // By default a sent packet is forgotten after 1.5 estimated round trips. When the real
        // one is longer, its acknowledgement then counts for nothing: the estimate never grows
        // and reliable messages repeat forever.
        let mut transport = Transport::default().with_packet_nack_settings(PacketNackSettings {
            minimum_timeout: ACK_MEMORY,
            maximum_timeout: ACK_MEMORY,
            ..Default::default()
        });
        let registry = app.world().resource::<ChannelRegistry>();
        for channel in 0..4 {
            match channel {
                0 => {
                    transport.add_channel_send_from_registry::<InputLane>(registry);
                    transport.add_channel_receive_from_registry::<InputLane>(registry);
                }
                1 => {
                    transport.add_channel_send_from_registry::<SnapshotLane>(registry);
                    transport.add_channel_receive_from_registry::<SnapshotLane>(registry);
                }
                2 => {
                    transport.add_channel_send_from_registry::<EventLane>(registry);
                    transport.add_channel_receive_from_registry::<EventLane>(registry);
                }
                _ => {
                    transport.add_channel_send_from_registry::<BulkLane>(registry);
                    transport.add_channel_receive_from_registry::<BulkLane>(registry);
                }
            }
        }
        let mut link = Link::default().with_mtu(LinkMtu::new(mtu - 16));
        link.stats.rtt = Duration::from_millis(100);
        let entity = app.world_mut().spawn((link, Linked, transport)).id();
        Self {
            app,
            entity,
            local,
            remote,
            session,
            elapsed: 0,
            sent_bytes: 0,
            received_bytes: 0,
            bulk_received: vec![],
            rejected: 0,
            pace: BulkPace {
                in_flight: 0,
                window: *BulkPace::WINDOWS.start(),
            },
        }
    }
    pub fn send(&mut self, message: &Message) -> Result<()> {
        message.validate_direction(self.local, self.remote)?;
        let bytes = codec::encode(message)?.into();
        let t = self.app.world().get::<Transport>(self.entity).unwrap();
        match message {
            Message::Inputs(_) | Message::Wiring(_) => t.send::<InputLane>(bytes),
            Message::State(_) | Message::GameState(_) => t.send::<SnapshotLane>(bytes),
            _ => t.send::<EventLane>(bytes),
        }
        .map_err(|_| Error::Limit)
    }
    /// Whether another bulk message can go out now. Senders wait for this before `send_bulk`.
    pub fn bulk_ready(&self) -> bool {
        self.pace.in_flight < self.pace.window
    }
    pub fn send_bulk(&mut self, bytes: Vec<u8>) -> Result<()> {
        if bytes.len() > 1024 {
            return Err(Error::Limit);
        }
        self.app
            .world()
            .get::<Transport>(self.entity)
            .unwrap()
            .send::<BulkLane>(bytes.into())
            .map_err(|_| Error::Limit)?;
        self.pace.in_flight += 1;
        Ok(())
    }
    pub fn update(
        &mut self,
        now: u64,
        packets: Vec<Datagram>,
        wire: &mut impl DatagramIo,
    ) -> Result<Vec<Message>> {
        if now < self.elapsed {
            return Err(Error::Conflict);
        }
        self.app
            .world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(Duration::from_micros(now - self.elapsed));
        self.elapsed = now;
        self.app
            .world_mut()
            .resource_mut::<LocalTimeline>()
            .apply_delta(1);
        for p in packets {
            if p.from != self.remote || p.to != self.local || p.bytes.len() > MTU {
                return Err(Error::Unauthorized);
            }
            if p.bytes.len() < 16 || p.bytes[..16] != self.session.0.to_le_bytes() {
                self.rejected += 1;
                continue;
            }
            self.received_bytes += p.bytes.len() as u64;
            self.app
                .world_mut()
                .get_mut::<Link>(self.entity)
                .unwrap()
                .recv
                .push_raw(bytes::BytesMut::from(&p.bytes[16..]));
        }
        self.app.update();
        let outgoing = self
            .app
            .world_mut()
            .get_mut::<Link>(self.entity)
            .unwrap()
            .send
            .drain()
            .map(|b| b.to_vec())
            .collect::<Vec<_>>();
        for bytes in outgoing {
            let mut framed = self.session.0.to_le_bytes().to_vec();
            framed.extend(bytes);
            self.sent_bytes += framed.len() as u64;
            wire.send(
                now,
                Datagram {
                    from: self.local,
                    to: self.remote,
                    bytes: framed,
                },
            )?;
        }
        let bulk_kind = ChannelKind::of::<BulkLane>();
        let transport = self.app.world().get::<Transport>(self.entity).unwrap();
        let confirmed = transport.channel_send(bulk_kind).unwrap().message_acks();
        if !confirmed.is_empty() {
            let trip = self.app.world().resource::<RoundTrip>();
            self.pace.acknowledged(confirmed.len(), trip);
        }
        let bulk = *self
            .app
            .world()
            .resource::<ChannelRegistry>()
            .get_net_from_kind(&bulk_kind)
            .unwrap();
        let mut t = self
            .app
            .world_mut()
            .get_mut::<Transport>(self.entity)
            .unwrap();
        let mut messages = vec![];
        while let Some((_, bytes, _)) = t.channel_receive_mut(bulk).unwrap().read_message() {
            self.bulk_received.push(bytes.to_vec());
        }
        for receiver in t.channel_receives_mut() {
            while let Some((_, bytes, _)) = receiver.read_message() {
                let message = codec::decode(&bytes)?;
                message.validate_direction(self.remote, self.local)?;
                messages.push(message);
            }
        }
        Ok(messages)
    }
}
