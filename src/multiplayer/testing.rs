//! Real sessions over one deterministic wire, for tests. A machine with a headless game runs the
//! adapter, battle and gameplay systems that the game runs; only the network thread is replaced.
use super::*;
use crate::{
    config::Config, content::robots::Entry, gameplay::RobotInstance, garage::Garage,
    multiplayer::prediction::Prediction,
};
use arena_core::robot::RobotDefinition;
use arena_net::{
    SessionId,
    transport::{DatagramIo, NetworkProfile, VirtualWire},
};
use arena_net_io::session::{Node, Stage};
use arena_runtime::content::TextureOverrides;
use bevy::time::TimeUpdateStrategy;
use bevy_rapier3d::prelude::*;
use std::sync::mpsc;

struct Game {
    app: App,
    commands: mpsc::Receiver<service::Command>,
    events: mpsc::SyncSender<service::Event>,
}
struct Machine {
    node: Node,
    /// A guest without a game loads at once, unless its arena is still loading.
    loads: bool,
    /// `None` is a guest that only takes part in the session.
    game: Option<Game>,
}
/// The first machine hosts, the others join it. A machine that left stays `None`.
pub(crate) struct Room {
    machines: Vec<Option<Machine>>,
    wire: VirtualWire,
    ticks: u64,
}

/// Who is in the room: their robot, and whether their machine runs the game.
pub(crate) struct Player {
    pub robot: RobotDefinition,
    pub game: bool,
    /// The part textures a guest without a game announces, with their content.
    pub paint: Paint,
}

/// The game's battle, gameplay and multiplayer systems, without a window.
fn game(robot: &RobotDefinition) -> Game {
    let root = crate::test_assets::game_dir();
    let mut art = legacy_ui::assets::LegacyAssets::default();
    let catalog = Catalog::load(&root, &mut art).unwrap();
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        crate::gameplay::GameplayPlugin,
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        crate::STEP,
    )))
    .init_resource::<Assets<Mesh>>()
    .init_resource::<Assets<StandardMaterial>>()
    .init_resource::<Assets<Image>>()
    .init_resource::<ButtonInput<KeyCode>>()
    .init_resource::<crate::Options>()
    .init_resource::<crate::ui_sound::Sounds>()
    .init_resource::<world::AuthoritativeInputs>()
    .init_resource::<prediction::Stats>()
    .init_resource::<rules::Wanted>()
    .insert_resource(Config::load(std::path::Path::new("@embedded")).unwrap())
    .insert_resource(catalog)
    .insert_resource(art)
    .insert_resource(Navigation {
        page: Page::Multiplayer,
        back: Page::Main,
    });
    app.world_mut().insert_non_send(Prediction::default());
    let context = app
        .world_mut()
        .spawn((
            arena_runtime::physics::simulation(),
            RapierConfiguration::new(1.),
        ))
        .id();
    app.insert_resource(Garage::simulation(RobotInstance::new(
        0,
        context,
        default(),
    )));
    let mut session = battle::Session {
        context,
        arenas: crate::content::arenas::load(&root).unwrap(),
        ..default()
    };
    session.library.push(Entry {
        path: std::path::PathBuf::new(),
        team: "Team".into(),
        team_key: "team".into(),
        logo: String::new(),
        motto: String::new(),
        robot: Arc::new(robot.clone()),
        textures: TextureOverrides::default(),
    });
    app.insert_resource(session);
    let (tx, commands) = mpsc::sync_channel(256);
    let (events, rx) = mpsc::sync_channel(512);
    app.insert_resource(Multiplayer {
        service: Some(service::Service {
            tx,
            rx: std::sync::Mutex::new(rx),
        }),
        screen: Screen::Lobby,
        ..default()
    })
    .add_systems(
        Update,
        (
            battle::lifecycle,
            rules::clear,
            poll,
            rules::send,
            world::prepare,
            world::apply,
            world::withdraw,
            prediction::reconcile,
            prediction::send_input,
        )
            .chain(),
    )
    .add_systems(
        FixedUpdate,
        (prediction::tick, world::controls)
            .chain()
            .before(crate::gameplay::drive::motors),
    )
    .add_systems(
        FixedUpdate,
        (battle::step, world::capture)
            .chain()
            .after(PhysicsSet::Writeback)
            .after(crate::gameplay::damage::contacts),
    );
    battle::ai_tests::add_computers(&mut app);
    Game {
        app,
        commands,
        events,
    }
}

impl Room {
    /// Connects the players to a host that runs `arena` in the mode with this number. `install`
    /// adds to each game, before its first step.
    pub(crate) fn open(
        arena: &str,
        mode: u8,
        players: &[Player],
        install: impl Fn(&mut App),
    ) -> Self {
        let settings = Settings {
            name: "Test room".into(),
            arena: arena.into(),
            mode,
            minutes: 5,
            hazards: false,
            weight: None,
        };
        let mut machines = players
            .iter()
            .enumerate()
            .map(|(n, player)| {
                let node = Node::new(PeerId(n as u64), settings.clone()).unwrap();
                let game = player.game.then(|| {
                    let mut game = game(&player.robot);
                    install(&mut game.app);
                    let mut net = game.app.world_mut().resource_mut::<Multiplayer>();
                    net.settings = settings.clone();
                    net.host = n == 0;
                    game
                });
                Machine {
                    node,
                    loads: true,
                    game,
                }
            })
            .collect::<Vec<_>>();
        let (host, guests) = machines.split_first_mut().unwrap();
        for guest in guests.iter_mut() {
            let session = SessionId(guest.node.local.0 as u128);
            host.node.add_peer(guest.node.local, session, 0).unwrap();
            guest.node.add_peer(HOST, session, 0).unwrap();
        }
        let mut room = Self {
            machines: machines.into_iter().map(Some).collect(),
            wire: VirtualWire::new(NetworkProfile::ideal(), 41),
            ticks: 0,
        };
        // A guest learns their slot from the first roster.
        room.run(0.1);
        for (n, player) in players.iter().enumerate() {
            let machine = room.machines[n].as_mut().unwrap();
            if let Some(game) = &mut machine.game {
                // A guest's game chose its robot when the roster arrived, as in the real game.
                if n == 0 {
                    game.app
                        .world_mut()
                        .resource_scope(|world, mut net: Mut<Multiplayer>| {
                            let session = world.resource::<battle::Session>();
                            net.seats = Seats::from([(HOST, Seat::Robot(0))]);
                            net.choose(session, world.resource::<Catalog>(), 0).unwrap();
                        });
                }
            } else {
                let bytes = ra2_formats::bot::encode(&player.robot).unwrap();
                let choice = arena_net::session::Player {
                    slot: n as u8,
                    computer: false,
                    alias: format!("P{}", n + 1),
                    team: "Team".into(),
                    bot_name: player.robot.name.clone(),
                    digest: [0; 32],
                    size: 0,
                    ready: false,
                };
                let request = Request::Select(choice, bytes, player.paint.clone());
                machine.node.request(request).unwrap();
            }
        }
        room.until(20., "Everyone choosing a robot", |room| {
            let players = &room.node(0).players;
            players.len() == room.machines.len() && players.values().all(|p| p.size > 0)
        });
        room
    }
    pub(crate) fn node(&self, n: usize) -> &Node {
        &self.machines[n].as_ref().expect("this machine left").node
    }
    pub(crate) fn request(&mut self, n: usize, request: Request) {
        let machine = self.machines[n].as_mut().expect("this machine left");
        let text = format!("{request:?}");
        machine
            .node
            .request(request)
            .unwrap_or_else(|e| panic!("{e:?} from machine {n}: {text:.200}"));
    }
    pub(crate) fn app(&mut self, n: usize) -> &mut App {
        let machine = self.machines[n].as_mut().expect("this machine left");
        &mut machine.game.as_mut().expect("this guest has no game").app
    }
    fn games(&mut self) -> impl Iterator<Item = &mut Game> {
        self.machines
            .iter_mut()
            .flatten()
            .filter_map(|m| m.game.as_mut())
    }
    /// One fixed step of every machine.
    pub(crate) fn step(&mut self) {
        self.ticks += 1;
        let now = self.ticks * 1_000_000 / arena_net::HZ;
        for (n, machine) in self.machines.iter_mut().enumerate() {
            let Some(machine) = machine else {
                // Nobody reads these packets. Left queued, they would fill the wire.
                drop(self.wire.receive(now, PeerId(n as u64)));
                continue;
            };
            machine.node.pump(now, &mut self.wire).unwrap_or_else(|e| {
                let why = machine.game.as_ref().and_then(|g| {
                    let world = g.app.world();
                    world.resource::<Multiplayer>().error.clone()
                });
                panic!("{e:?} on machine {n} in {:?}: {why:?}", machine.node.stage)
            });
            for (slot, input) in std::mem::take(&mut machine.node.inputs) {
                if let Some(game) = &machine.game {
                    game.events
                        .try_send(service::Event::Input(slot, input))
                        .unwrap();
                }
            }
            for notice in std::mem::take(&mut machine.node.notices) {
                if let Some(game) = &machine.game {
                    game.events.try_send(service::Event::Game(notice)).unwrap();
                } else {
                    match notice {
                        Notice::Prepare(epoch) if machine.loads => {
                            machine.node.request(Request::Loaded(epoch)).unwrap();
                        }
                        // It has none of the others' files, so all of them are sent.
                        Notice::Textures(slot, _) => {
                            let request = Request::Textures(slot, vec![]);
                            machine.node.request(request).unwrap();
                        }
                        _ => {}
                    }
                }
            }
            if let Some(game) = &mut machine.game {
                // The network thread reports who it has not heard from twice a second.
                if self.ticks.is_multiple_of(arena_net::HZ / 2) {
                    let peers = service::peer_status(machine.node.peer_latencies(now), |_| None);
                    game.events.try_send(service::Event::Peers(peers)).unwrap();
                }
                game.app.update();
                for command in game.commands.try_iter() {
                    let service::Command::Game(request) = command else {
                        panic!("The game asked the network for something a match does not need");
                    };
                    let text = format!("{request:?}");
                    machine.node.request(request).unwrap_or_else(|e| {
                        panic!("{e:?} at tick {} from machine {n}: {text:.200}", self.ticks)
                    });
                }
            }
        }
    }
    pub(crate) fn run(&mut self, seconds: f64) {
        for _ in 0..(seconds / crate::STEP).round() as u64 {
            self.step();
        }
    }
    pub(crate) fn until(&mut self, seconds: f64, what: &str, done: impl Fn(&mut Self) -> bool) {
        for _ in 0..(seconds / crate::STEP).round() as u64 {
            if done(self) {
                return;
            }
            self.step();
        }
        panic!("{what} did not happen in {seconds} s");
    }
    /// Everybody readies and the host starts. Returns while the machines load.
    pub(crate) fn start(&mut self) {
        for machine in self.machines.iter_mut().flatten() {
            // A host who only watches has nothing to ready.
            if machine.node.slot(machine.node.local).is_some() {
                machine.node.request(Request::Ready(true)).unwrap();
            }
        }
        self.until(30., "Ready", |room| room.node(0).can_start());
        self.request(0, Request::Start);
    }
    /// Starts the match and runs it until every game counts it as under way.
    pub(crate) fn play(&mut self) {
        self.start();
        self.until(60., "The match", |room| {
            let playing = room.node(0).stage == Stage::Playing;
            playing
                && room.games().all(|g| {
                    let world = g.app.world();
                    world.resource::<battle::Session>().phase == battle::Phase::Playing
                })
        });
    }
    /// A guest quits, and the others hear of it.
    pub(crate) fn leave(&mut self, n: usize) {
        self.quit(n);
        self.run(0.5);
    }
    /// A guest quits: the notice goes out, and their machine takes no further part.
    pub(crate) fn quit(&mut self, n: usize) {
        self.request(n, Request::Leave);
        let now = self.ticks * 1_000_000 / arena_net::HZ;
        if let Some(mut machine) = self.machines[n].take() {
            // What is still on its way to a closed session is refused.
            let _ = machine.node.pump(now, &mut self.wire);
        }
    }
    /// A guest's game hangs or loses its network: nothing more arrives from it.
    pub(crate) fn crash(&mut self, n: usize) {
        self.machines[n] = None;
    }
    /// A guest without a game that never finishes loading the arena.
    pub(crate) fn never_loads(&mut self, n: usize) {
        self.machines[n].as_mut().expect("this machine left").loads = false;
    }
}

pub(crate) fn session(app: &App) -> &battle::Session {
    app.world().resource::<battle::Session>()
}
/// The last lines of this machine's chat.
pub(crate) fn chat(app: &App) -> Vec<String> {
    let log = &app.world().resource::<Multiplayer>().chat.log;
    log.all().map(str::to_owned).collect()
}
/// The robot's part textures as a player who painted every one of them black has them.
pub(crate) fn repainted(robot: &RobotDefinition) -> Paint {
    let catalog = Catalog::load(&crate::test_assets::game_dir(), &mut Default::default());
    let (mut paint, _) = textures::collect(robot, &catalog.unwrap());
    let pixels = [0, 0, 0, 255].repeat(64 * 64);
    for (texture, content) in &mut paint {
        *content = if texture.file.ends_with(".tga") {
            arena_core::editor::paint::from_rgba(64, 64, &pixels)
        } else {
            arena_core::editor::paint::bmp(64, 64, &pixels)
        }
        .unwrap()
        .into();
        texture.digest = *blake3::hash(content).as_bytes();
        texture.size = content.len() as u32;
    }
    paint
}
/// What this machine's game draws the robot in `slot` with, instead of its own files.
pub(crate) fn replaced(app: &App, slot: u8) -> TextureOverrides {
    app.world()
        .resource::<Multiplayer>()
        .textures
        .overrides(slot)
}
