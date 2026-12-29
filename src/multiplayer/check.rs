//! Offscreen native GUI + native robot physics exercise through two real packet endpoints.
//! VirtualWire replaces the OS socket only; all session messages/BOTs/frames are serialized.
use super::*;
use arena_net::{
    HOST, PeerId, SessionId,
    transport::{NetworkProfile, VirtualWire},
};
use arena_net_io::session::{Node, Stage};
use bevy::{
    camera::{RenderTarget, visibility::RenderLayers},
    input::{ButtonState, mouse::MouseButtonInput},
    time::TimeUpdateStrategy,
};
use bevy_rapier3d::prelude::Velocity;
use std::sync::mpsc;
struct Harness {
    started: bool,
    client_ready_sent: bool,
    host: Node,
    client: Node,
    /// The client's robot, until the first roster gives it a slot.
    client_robot: Option<Request>,
    /// A second guest: the duel has no robot slot left for them.
    watcher: Node,
    heard: Vec<(String, String)>,
    wire: VirtualWire,
    commands: mpsc::Receiver<service::Command>,
    events: mpsc::SyncSender<service::Event>,
    frames: u64,
    search: Option<(u64, u64)>,
    search_labels: Vec<String>,
    first_invite: Option<HostInvite>,
    stage: u32,
    wait: u32,
    release: Option<Entity>,
    latest: Option<Frame>,
    moved: Option<Vec3>,
    image: Handle<Image>,
    frozen: Option<Vec3>,
    /// Why the client's session ended, as its player reads it.
    ended: Option<String>,
    /// What the other machine found for the robots in this lobby.
    client_textures: textures::Textures,
    watcher_textures: textures::Textures,
    /// Strikes the guest endpoint really received over the wire.
    strikes: Vec<(u8, Strike)>,
    drawn: u64,
}
pub(crate) struct CheckPlugin;
impl Plugin for CheckPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f64(1. / 60.),
        ))
        .add_systems(
            Startup,
            setup
                .after(crate::battle::setup)
                .after(crate::frontend::FrontendSetup),
        )
        .add_systems(Update, tick.before(super::poll).after(legacy_ui::Input))
        .add_systems(
            Update,
            inspect
                .after(legacy_ui::Paint)
                .after(crate::gameplay::numbers::project),
        );
    }
}
fn setup(world: &mut World) {
    let index = world
        .resource::<battle::Session>()
        .library
        .iter()
        .position(|e| e.robot.name.to_ascii_uppercase().contains("C.R.U.S.H"))
        .unwrap_or(0);
    let robot = world.resource::<battle::Session>().library[index]
        .robot
        .clone();
    let bytes = ra2_formats::bot::encode(&robot).unwrap();
    let (mut paint, _) = textures::collect(&robot, world.resource::<Catalog>());
    assert!(paint.len() > 3, "The robot has too few component textures");
    // The other player repainted every part. Both robots are the same model.
    for (texture, content) in &mut paint {
        let pixels = CUSTOM_PAINT.repeat(64 * 64);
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
    let arena = world
        .resource::<battle::Session>()
        .arenas
        .iter()
        .find(|a| a.key == "box")
        .unwrap()
        .key
        .clone();
    let settings = Settings {
        name: "Native network check".into(),
        arena,
        mode: 0,
        minutes: 5,
        hazards: false,
        weight: None,
    };
    let mut host = Node::new(HOST, settings.clone()).unwrap();
    let mut client = Node::new(PeerId(1), settings.clone()).unwrap();
    host.add_peer(PeerId(1), SessionId(777), 0).unwrap();
    client.add_peer(HOST, SessionId(777), 0).unwrap();
    let mut watcher = Node::new(PeerId(2), settings.clone()).unwrap();
    host.add_peer(PeerId(2), SessionId(778), 0).unwrap();
    watcher.add_peer(HOST, SessionId(778), 0).unwrap();
    watcher.request(Request::Alias("Ann".into())).unwrap();
    let client_robot = Request::Select(
        Player {
            slot: 1,
            computer: false,
            alias: "Remote".into(),
            team: "Варяг".into(),
            bot_name: robot.name.clone(),
            digest: [0; 32],
            size: 0,
            ready: false,
        },
        bytes,
        paint,
    );
    let (tx, commands) = mpsc::sync_channel(256);
    let (events, rx) = mpsc::sync_channel(512);
    {
        let mut n = world.resource_mut::<Multiplayer>();
        n.service = Some(service::Service {
            tx,
            rx: std::sync::Mutex::new(rx),
        });
        n.settings = settings;
        n.selected = Some(index);
        n.manifest = Some(Manifest {
            protocol: arena_net::PROTOCOL,
            build: [0; 32],
            assets: [0; 32],
            physics: [0; 32],
        });
    }
    let image = world
        .resource_mut::<Assets<Image>>()
        .add(Image::new_target_texture(
            800,
            600,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
            None,
        ));
    let cameras=world.query_filtered::<Entity,Or<(With<battle::MatchCamera>,With<crate::frontend::MenuCamera>)>>().iter(world).collect::<Vec<_>>();
    for e in cameras {
        world
            .entity_mut(e)
            .insert(RenderTarget::Image(image.clone().into()));
    }
    let mut profile = NetworkProfile::ideal();
    profile.upstream_ms = 30;
    profile.downstream_ms = 30;
    profile.jitter_ms = 5;
    profile.loss_per_10000 = 100;
    world.insert_non_send(Harness {
        started: false,
        client_ready_sent: false,
        host,
        client,
        client_robot: Some(client_robot),
        watcher,
        heard: Vec::new(),
        wire: VirtualWire::new(profile, 19),
        commands,
        events,
        frames: 0,
        search: None,
        search_labels: Vec::new(),
        first_invite: None,
        stage: 0,
        wait: 0,
        release: None,
        latest: None,
        moved: None,
        image,
        frozen: None,
        ended: None,
        client_textures: default(),
        watcher_textures: default(),
        strikes: vec![],
        drawn: 0,
    });
    world.resource_mut::<Navigation>().page = Page::Multiplayer;
}
fn tick(world: &mut World) {
    let mut h = world.remove_non_send::<Harness>().unwrap();
    h.frames += 1;
    let now = h.frames * 1_000_000 / 60;
    for c in h.commands.try_iter() {
        match c {
            service::Command::Game(r) => {
                if (180..200).contains(&h.stage) {
                    assert!(
                        !matches!(r, Request::Wiring(_)),
                        "A spectator sent robot controls"
                    );
                    h.watcher.request(r).unwrap();
                } else if (12..100).contains(&h.stage) || h.stage == 303 {
                    h.client.request(r).unwrap();
                } else {
                    let request = format!("{r:?}");
                    h.host
                        .request(r)
                        .unwrap_or_else(|e| panic!("{e:?} at stage {}: {request:.200}", h.stage));
                }
            }
            service::Command::Host(settings, _, _, password) => {
                assert!(same_password(password, "rivet"));
                assert_eq!(
                    settings.name,
                    Settings::lobby_name(&world.resource::<Multiplayer>().name)
                );
                h.started = true;
                h.host.request(Request::Settings(settings)).unwrap();
            }
            service::Command::Regenerate(code) => {
                h.events
                    .try_send(service::Event::Publication(Publication::Ready(code)))
                    .unwrap();
            }
            service::Command::PublishInvite(invite) => {
                assert!(h.started);
                h.events
                    .try_send(service::Event::Publication(Publication::Ready(invite.code)))
                    .unwrap();
            }
            service::Command::Search(id, _) => h.search = Some((id, h.frames)),
            service::Command::JoinIroh(_, _, JoinTarget::Known(contact)) if h.stage == 117 => {
                let net = world.resource::<Multiplayer>();
                assert!(matches!(net.screen, Screen::Lobby));
                assert_eq!(net.server_list[&10].internet, Some(contact));
                ask_password(&h, false);
                h.stage = 130;
            }
            service::Command::Password(password) if h.stage == 132 => {
                assert!(same_password(password, "bolt"));
                ask_password(&h, true);
                h.stage = 133;
            }
            service::Command::Password(password) if h.stage == 135 => {
                assert!(same_password(password, "rivet"));
                let mut net = world.resource_mut::<Multiplayer>();
                assert!(net.password_prompt.is_none());
                net.screen = Screen::Browse;
                net.revision += 1;
                h.stage = 118;
            }
            service::Command::Stop => {}
            _ => panic!("Unexpected harness command"),
        }
    }
    if let Some((nonce, started)) = h.search {
        let age = h.frames - started;
        if age == 3 || age == 10 {
            let addr = SocketAddr::from(([192, 0, 2, age as u8], arena_net::session::GAME_PORT));
            let host = if age == 3 { "Rivet" } else { "Axle" };
            let ad = arena_net_io::udp::Advertisement {
                nonce,
                name: Settings::lobby_name(host),
                host: host.into(),
                lobby_id: age,
                port: addr.port(),
                occupied: 1,
                capacity: 2,
                locked: age == 10,
            };
            let invite = HostInvite::generate();
            let contact = Contact {
                id: invite.endpoint_id(),
                code: invite.code,
            };
            if age == 3 {
                h.events
                    .try_send(service::Event::Found(service::Route::Lan(addr), ad.clone()))
                    .unwrap();
            }
            h.events
                .try_send(service::Event::Found(service::Route::Internet(contact), ad))
                .unwrap();
        }
        if age == 120 {
            h.events
                .try_send(service::Event::SearchFinished(nonce, None))
                .unwrap();
            h.search = None;
        }
    }
    if !h.started {
        world.insert_non_send(h);
        return;
    }
    h.host.pump(now, &mut h.wire).unwrap();
    h.client.pump(now, &mut h.wire).unwrap();
    h.watcher.pump(now, &mut h.wire).unwrap();
    if h.client.slot(PeerId(1)).is_some()
        && let Some(robot) = h.client_robot.take()
    {
        h.client.request(robot).unwrap();
    }
    for n in h.watcher.notices.drain(..).collect::<Vec<_>>() {
        match n {
            Notice::Prepare(e) => h.watcher.request(Request::Loaded(e)).unwrap(),
            Notice::Chat(alias, text) => h.heard.push((alias, text)),
            Notice::Textures(slot, textures) => {
                let catalog = world.resource::<Catalog>();
                let found = h.watcher_textures.declare(slot, textures, catalog);
                h.watcher.request(Request::Textures(slot, found)).unwrap();
            }
            Notice::Texture(digest, bytes) => h.watcher_textures.store(digest, bytes),
            _ => {}
        }
    }
    if h.frames.is_multiple_of(30) {
        let _ = h
            .events
            .try_send(service::Event::Peers(service::peer_status(
                h.host.peer_latencies(now),
                |_| Some(arena_net_io::native::IrohPath::Direct),
            )));
    }
    for n in h.host.notices.drain(..) {
        let _ = h.events.try_send(service::Event::Game(n));
    }
    for (slot, w) in std::mem::take(&mut h.host.inputs) {
        let _ = h.events.try_send(service::Event::Input(slot, w));
    }
    for n in h.client.notices.drain(..).collect::<Vec<_>>() {
        match n {
            Notice::Prepare(e) => h.client.request(Request::Loaded(e)).unwrap(),
            Notice::Textures(slot, textures) => {
                let catalog = world.resource::<Catalog>();
                let found = h.client_textures.declare(slot, textures, catalog);
                h.client.request(Request::Textures(slot, found)).unwrap();
            }
            Notice::Texture(..) => panic!("Both machines have the host's textures"),
            Notice::Frame(f) => {
                h.latest = Some(f.clone());
                let _ = h.events.try_send(service::Event::Game(Notice::Frame(f)));
            }
            Notice::Disconnected(reason) => h.ended = Some(reason),
            Notice::Strikes(strikes) => h.strikes.extend(strikes),
            _ => {}
        }
    }
    if h.client.stage == Stage::Lobby
        && h.client.players.len() == 2
        && h.client
            .players
            .values()
            .all(|p| p.size > 0 && h.client.bots.contains_key(&p.digest))
        && !h.client_ready_sent
    {
        h.client.request(Request::Ready(true)).unwrap();
        h.client_ready_sent = true;
    }
    if h.stage >= 5 && h.stage <= 7 && h.client.stage == Stage::Playing {
        let document = world
            .resource::<battle::Session>()
            .robots
            .get(1)
            .and_then(|r| r.document.as_ref());
        if let Some(doc) = document {
            let levels = doc
                .controllers
                .iter()
                .flat_map(|c| c.keys.iter())
                .map(|k| {
                    if k.get(k.len().saturating_sub(2)) == Some(&17) {
                        255
                    } else {
                        0
                    }
                })
                .collect::<Vec<_>>();
            let edges = levels.iter().map(|v| u32::from(*v > 0)).collect();
            let epoch = h.client.epoch;
            let sequence = h.frames;
            h.client
                .request(Request::Wiring(Wiring {
                    generation: 0,
                    redundant: vec![],
                    epoch,
                    sequence,
                    levels,
                    edges,
                }))
                .unwrap();
        }
    }
    world.insert_non_send(h);
}
const CUSTOM_PAINT: [u8; 4] = [255, 0, 255, 255];
/// Component materials of each robot, and how many of them show the custom paint.
fn painted_parts(world: &mut World) -> BTreeMap<u32, (usize, usize)> {
    let mut parts: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    let drawn = world
        .query::<(Entity, &MeshMaterial3d<arena_runtime::lamps::LampMaterial>)>()
        .iter(world)
        .map(|(e, m)| (e, m.0.clone()))
        .collect::<Vec<_>>();
    for (entity, material) in drawn {
        let mut root = entity;
        while let Some(parent) = world.get::<ChildOf>(root) {
            root = parent.parent();
        }
        let Some(owner) = world.get::<crate::gameplay::RobotOwner>(root) else {
            continue;
        };
        let count = parts.entry(owner.0).or_default();
        let materials = world.resource::<Assets<arena_runtime::lamps::LampMaterial>>();
        let base = &materials.get(&material).unwrap().base;
        let texture = base.base_color_texture.clone();
        let images = world.resource::<Assets<Image>>();
        let pixels = texture.and_then(|t| images.get(&t)?.data.clone());
        count.0 += 1;
        count.1 += usize::from(pixels.is_some_and(|p| p.starts_with(&CUSTOM_PAINT)));
    }
    parts
}
fn same_password(password: Option<RoomPassword>, text: &str) -> bool {
    let expected = RoomPassword::new(text).unwrap();
    password.is_some_and(|p| p.answer(1, 2) == expected.answer(1, 2))
}
fn ask_password(h: &Harness, refused: bool) {
    h.events
        .try_send(service::Event::Game(Notice::Password { refused }))
        .unwrap();
}
fn click(world: &mut World, h: &mut Harness, name: &str) {
    let output = world.resource::<legacy_ui::Output>();
    let hit = output
        .hits
        .iter()
        .rev()
        .find(|v| v.name == name)
        .unwrap_or_else(|| panic!("Missing native multiplayer control {name}"));
    let rect = hit.rect.intersect(hit.clip);
    assert!(!rect.is_empty(), "Clipped control {name}");
    let point = output.origin + rect.center() * output.scale;
    click_at(world, h, point);
}
/// A guest joins the open lobby and picks a robot the host already has.
fn rejoin(h: &mut Harness) {
    let now = h.frames * 1_000_000 / 60;
    let session = SessionId(779);
    let robot = Player {
        alias: "Remote".into(),
        ..h.host.players[&0].clone()
    };
    let bytes = h.host.bots[&robot.digest].clone();
    h.client_robot = Some(Request::Select(robot, bytes, vec![]));
    h.client = Node::new(PeerId(1), h.host.settings.clone()).unwrap();
    h.host.add_peer(PeerId(1), session, now).unwrap();
    h.client.add_peer(HOST, session, now).unwrap();
    h.client.request(Request::Alias("Remote".into())).unwrap();
}
fn click_at(world: &mut World, h: &mut Harness, point: Vec2) {
    let (e, mut w) = world
        .query::<(Entity, &mut Window)>()
        .single_mut(world)
        .unwrap();
    w.set_cursor_position(Some(point));
    world.write_message(MouseButtonInput {
        button: MouseButton::Left,
        state: ButtonState::Pressed,
        window: e,
    });
    h.release = Some(e);
}
fn key(world: &mut World, key_code: KeyCode, text: Option<&str>, state: ButtonState) {
    use bevy::input::keyboard::{Key, KeyboardInput};
    let window = world
        .query_filtered::<Entity, With<Window>>()
        .single(world)
        .unwrap();
    world.write_message(KeyboardInput {
        window,
        key_code,
        logical_key: text.map_or(
            Key::Unidentified(bevy::input::keyboard::NativeKey::Unidentified),
            |s| Key::Character(s.into()),
        ),
        state,
        text: text.map(Into::into),
        repeat: false,
    });
}
fn tap(world: &mut World, code: KeyCode, text: Option<&str>) {
    key(world, code, text, ButtonState::Pressed);
    key(world, code, None, ButtonState::Released);
}
fn check_ready(world: &World, slot: usize, ready: bool) {
    let output = world.resource::<legacy_ui::Output>();
    let name = format!("p{slot}/ready checkbox");
    let point = output.regions[&name].center().as_uvec2();
    let image = world
        .resource::<Assets<Image>>()
        .get(&output.image)
        .unwrap();
    let data = image.data.as_ref().unwrap();
    let i = 4 * (point.y * image.width() + point.x) as usize;
    assert_eq!(
        data[i + 1] > 220 && data[i] < 30 && data[i + 2] < 30,
        ready,
        "Painted Ready for slot {slot}"
    );
    assert_eq!(
        output.hits.iter().any(|hit| hit.name == name),
        world.resource::<Multiplayer>().is_local(slot)
    );
}

fn shot(world: &mut World, h: &Harness, name: &str) {
    world
        .spawn(bevy::render::view::screenshot::Screenshot::image(
            h.image.clone(),
        ))
        .observe(bevy::render::view::screenshot::save_to_disk(format!(
            "logs/multiplayer-{name}.png"
        )));
}
fn resize_check_window(world: &mut World, image: &Handle<Image>, width: u32, height: u32) {
    world
        .query::<&mut Window>()
        .single_mut(world)
        .unwrap()
        .resolution
        .set_physical_resolution(width, height);
    *world
        .resource_mut::<Assets<Image>>()
        .get_mut(image)
        .unwrap() = Image::new_target_texture(
        width,
        height,
        bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
        None,
    );
}

fn settings_file() -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "ra2-multiplayer-check-{}/settings.ron",
        std::process::id()
    ))
}
fn shown(world: &World, region: &str) -> bool {
    world
        .resource::<legacy_ui::Output>()
        .regions
        .contains_key(region)
}
fn driving(world: &World) -> bool {
    let robot = &world.resource::<battle::Session>().robots[0];
    robot
        .commands
        .iter()
        .any(|c| c.drive != 0. || c.steer != 0. || c.fire)
}
/// Rendering ten seconds of battle only to watch a message fade would take minutes.
fn age_message(world: &mut World, seconds: f32) {
    let now = world.resource::<Time<Real>>().elapsed();
    let mut net = world.resource_mut::<Multiplayer>();
    net.chat.log = Default::default();
    net.chat
        .log
        .push("Ann", "Go!", now - Duration::from_secs_f32(seconds));
}
fn check_spectators(world: &World, names: &[&str]) {
    let rows = &world.resource::<legacy_ui::State>().cells["spectator list"];
    let labels: Vec<_> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels, names);
    let output = world.resource::<legacy_ui::Output>();
    let list = output.regions["spectator list"];
    for control in ["generate invite", "copy invite", "chat textbox"] {
        for hit in output.hits.iter().filter(|hit| hit.name == control) {
            assert!(
                hit.rect.intersect(list).is_empty(),
                "{control} covers the list"
            );
        }
    }
}
/// The robot the camera really frames, which the label must name.
fn watched_by_camera(world: &World) -> usize {
    let s = world.resource::<battle::Session>();
    let camera = world.get::<Transform>(s.camera).unwrap();
    let off_axis = |robot: &crate::gameplay::RobotInstance| {
        let body = world.get::<Transform>(robot.bodies[0]).unwrap();
        camera
            .forward()
            .angle_between(body.translation - camera.translation)
    };
    let robot = s
        .robots
        .iter()
        .min_by(|a, b| off_axis(a).total_cmp(&off_axis(b)))
        .unwrap();
    let slot = robot.id as usize - 1;
    let name = &robot.document.as_ref().unwrap().name;
    let label = &world.resource::<legacy_ui::State>().values["camera textbox"];
    assert!(label.starts_with(&format!("Watching {name}")), "{label}");
    assert_eq!(slot, s.watched);
    slot
}
fn show_frame(world: &mut World, h: &Harness, later: u64, change: impl FnOnce(&mut Frame)) {
    let mut frame = h.latest.clone().unwrap();
    frame.tick += later;
    frame.input_generation += 1;
    change(&mut frame);
    let at = world.resource::<Time<Real>>().elapsed_secs_f64();
    world
        .resource_mut::<Multiplayer>()
        .frames
        .push_back((frame, at));
}

/// Render layers of the attach point boxes in the workshop's component preview.
fn attach_point_layers(world: &mut World) -> Vec<RenderLayers> {
    let boxes: Vec<_> = world
        .query::<(&Name, &Children)>()
        .iter(world)
        .filter(|(name, _)| name.as_str() == "Attachment point")
        .flat_map(|(_, children)| children.iter())
        .collect();
    boxes
        .into_iter()
        .filter_map(|e| world.get::<RenderLayers>(e).cloned())
        .collect()
}
fn check_footer(world: &World) {
    let output = world.resource::<legacy_ui::Output>();
    let mut right = 0.0;
    for button in ["Options button", "MainMenu button", "Help button"] {
        let mut hits = output.hits.iter().filter(|hit| hit.name == button);
        let hit = hits.next().expect("Missing footer button");
        assert!(hits.next().is_none(), "Duplicate {button}");
        let r = hit.rect.intersect(hit.clip);
        assert!(!r.is_empty() && r.min.x >= right);
        right = r.max.x;
    }
    assert!(
        !output
            .hits
            .iter()
            .any(|hit| matches!(hit.name.as_str(), "credits button" | "Quit button"))
    );
}
fn inspect(world: &mut World) {
    let mut h = world.remove_non_send::<Harness>().unwrap();
    if let Some(window) = h.release.take() {
        world.write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Released,
            window,
        });
    }
    h.wait += 1;
    let drawn = world.resource::<crate::effects::Effects>().report().strikes;
    if h.wait < 16 && !(h.stage == 301 && drawn > h.drawn) {
        world.insert_non_send(h);
        return;
    }
    h.wait = 0;
    if let Some(e) = &world.resource::<Multiplayer>().error
        && !matches!(h.stage, 209 | 211)
    {
        panic!("Multiplayer UI error: {e}");
    }
    match h.stage {
        0 => {
            assert_eq!(world.resource::<legacy_ui::Output>().origin, Vec2::ZERO);
            assert_eq!(world.resource::<legacy_ui::Output>().scale, 1.);
            assert!(
                world
                    .resource::<legacy_ui::Output>()
                    .hits
                    .iter()
                    .any(|h| h.name == "IROH button" && !h.rect.intersect(h.clip).is_empty())
            );
            let ui = world.resource::<legacy_ui::State>();
            assert_eq!(ui.root.as_ref().unwrap().name(), "multiplayer win");
            assert!(
                ui.root
                    .as_ref()
                    .unwrap()
                    .find("Gamespy Logo [Image]")
                    .is_none()
            );
            check_footer(world);
            shot(world, &h, "browse");
            h.stage = 105;
        }
        105 => {
            resize_check_window(world, &h.image, 1280, 720);
            h.stage = 106;
        }
        106 => {
            check_footer(world);
            shot(world, &h, "browse-wide");
            h.stage = 107;
        }
        107 => {
            resize_check_window(world, &h.image, 800, 600);
            h.stage = 108;
        }
        108 => {
            check_footer(world);
            click(world, &mut h, "Refresh button");
            h.stage = 110;
        }
        110 => {
            let state = world.resource::<legacy_ui::State>();
            assert!(state.dialogs.is_empty(), "Refresh opened a modal");
            let rows = &state.cells["server listbox"];
            let columns = super::browser::WIDTHS.len();
            assert_eq!(rows[0].label, "Axle's Lobby");
            assert_eq!(rows[columns].label, "Rivet's Lobby");
            assert!(rows[2].template.is_some(), "Missing lock on Axle's room");
            assert_eq!(rows.iter().filter(|r| r.template.is_some()).count(), 1);
            if let Some(progress) = rows.get(2 * columns) {
                assert_eq!(rows.len(), 2 * columns + 1);
                assert!(progress.key.is_empty());
                if h.search_labels.last() != Some(&progress.label) {
                    h.search_labels.push(progress.label.clone());
                    if progress.label == "Searching.." {
                        shot(world, &h, "lan-search");
                    }
                }
                world.insert_non_send(h);
                return;
            }
            assert_eq!(rows.len(), 2 * columns);
            for row in rows.chunks_exact(columns) {
                assert_eq!(row[0].label, Settings::lobby_name(&row[1].label));
                assert_eq!(
                    row[3].label,
                    if row[0].key == "server:3" {
                        "LAN / iroh"
                    } else {
                        "iroh"
                    }
                );
            }
            assert!(h.search_labels.windows(4).any(
                |labels| labels == ["Searching.", "Searching..", "Searching...", "Searching."]
            ));
            shot(world, &h, "locked-room");
            click(world, &mut h, "server:10");
            h.stage = 117;
        }
        117 => panic!("Clicking the host row did not submit the join"),
        130 => {
            let state = world.resource::<legacy_ui::State>();
            assert_eq!(state.dialogs.len(), 1);
            assert_eq!(state.focused, "password field");
            assert!(state.disabled.contains("ok button"));
            shot(world, &h, "password");
            tap(world, KeyCode::KeyB, Some("bolt"));
            h.stage = 131;
        }
        131 => {
            let field = &world.resource::<legacy_ui::Output>().fields["password field"];
            assert_eq!(field.value, "bolt");
            click(world, &mut h, "ok button");
            h.stage = 132;
        }
        132 | 135 => panic!("The password was not submitted"),
        133 => {
            let net = world.resource::<Multiplayer>();
            assert!(net.password_prompt.as_ref().is_some_and(|p| p.refused));
            shot(world, &h, "password-wrong");
            tap(world, KeyCode::KeyR, Some("rivet"));
            h.stage = 134;
        }
        134 => {
            tap(world, KeyCode::Enter, None);
            h.stage = 135;
        }
        118 => {
            click(world, &mut h, "IROH button");
            h.stage = 100;
        }
        100 => {
            assert!(world.resource::<Multiplayer>().join_iroh);
            assert!(world.resource::<Multiplayer>().ip_dialog);
            assert_eq!(world.resource::<legacy_ui::State>().focused, "IP address");
            shot(world, &h, "iroh-join");
            tap(world, KeyCode::KeyA, Some(&"ab".repeat(32)));
            h.stage = 111;
        }
        111 => {
            let out = world.resource::<legacy_ui::Output>();
            let field = &out.fields["IP address"];
            assert_eq!(field.value, "ab".repeat(32));
            assert!(field.scroll.x > 0. && field.clip.contains(field.point(64)));
            shot(world, &h, "input-end");
            tap(world, KeyCode::Home, None);
            h.stage = 112;
        }
        112 => {
            let out = world.resource::<legacy_ui::Output>();
            let field = &out.fields["IP address"];
            assert_eq!(field.scroll.x, 0.);
            let point = out.origin + field.point(3) * out.scale;
            click_at(world, &mut h, point);
            h.stage = 113;
        }
        113 => {
            assert_eq!(world.resource::<legacy_ui::State>().edit.head, 3);
            key(world, KeyCode::ShiftLeft, None, ButtonState::Pressed);
            tap(world, KeyCode::ArrowRight, None);
            tap(world, KeyCode::ArrowRight, None);
            key(world, KeyCode::ShiftLeft, None, ButtonState::Released);
            h.stage = 114;
        }
        114 => {
            assert_eq!(world.resource::<legacy_ui::State>().edit.selection(), 3..5);
            shot(world, &h, "input-selection");
            tap(world, KeyCode::KeyZ, Some("Z"));
            tap(world, KeyCode::Delete, None);
            tap(world, KeyCode::Backspace, None);
            h.stage = 115;
        }
        115 => {
            assert_eq!(
                world.resource::<Multiplayer>().join_input,
                format!("aba{}", "ab".repeat(29))
            );
            assert_eq!(world.resource::<legacy_ui::State>().edit.head, 3);
            click(world, &mut h, "cancel button");
            h.stage = 101;
        }
        101 => {
            click(world, &mut h, "IP connect button");
            h.stage = 1;
        }
        1 => {
            assert!(world.resource::<Multiplayer>().ip_dialog);
            shot(world, &h, "ip");
            click(world, &mut h, "cancel button");
            h.stage = 2;
        }
        2 => {
            click(world, &mut h, "Create Game button");
            h.stage = 3;
        }
        3 => {
            assert!(world.resource::<Multiplayer>().invite.is_none());
            shot(world, &h, "create");
            click(world, &mut h, "mp settings button");
            h.stage = 140;
        }
        140 => {
            click(world, &mut h, "password textbox");
            h.stage = 141;
        }
        141 => {
            tap(world, KeyCode::KeyR, Some("rivet"));
            h.stage = 142;
        }
        142 => {
            assert_eq!(world.resource::<Multiplayer>().password_draft, "rivet");
            shot(world, &h, "create-password");
            click(world, &mut h, "start game button");
            h.stage = 103;
        }
        102 => {
            let net = world.resource::<Multiplayer>();
            let invite = net
                .invite
                .as_ref()
                .expect("Iroh selection must create an invite immediately");
            assert_eq!(invite.code.to_string().replace('-', "").len(), 8);
            assert_eq!(invite.endpoint_id().to_string().len(), 64);
            assert!(
                world
                    .resource::<legacy_ui::Output>()
                    .hits
                    .iter()
                    .any(
                        |hit| hit.name == "copy invite" && !hit.rect.intersect(hit.clip).is_empty()
                    )
            );
            shot(world, &h, "iroh-lobby");
            h.first_invite = world.resource::<Multiplayer>().invite.clone();
            click(world, &mut h, "regenerate invite");
            h.stage = 116;
        }
        116 => {
            let current = world.resource::<Multiplayer>().invite.as_ref().unwrap();
            let previous = h.first_invite.take().unwrap();
            assert_ne!(current.code, previous.code);
            assert_eq!(current.endpoint_id(), previous.endpoint_id());
            h.stage = 4;
        }
        103 => {
            assert!(world.resource::<Multiplayer>().invite.is_none());
            click(world, &mut h, "generate invite");
            h.stage = 102;
        }
        4 => {
            if world.resource::<Multiplayer>().players.len() < 2
                || !world
                    .resource::<Multiplayer>()
                    .bots
                    .contains_key(&h.client.players[&1].digest)
            {
                world.insert_non_send(h);
                return;
            }
            assert!(
                world
                    .resource::<legacy_ui::Output>()
                    .hits
                    .iter()
                    .any(|hit| hit.name == "copy invite")
            );
            if !world
                .resource::<Multiplayer>()
                .players
                .iter()
                .any(|p| p.slot == 1 && p.ready)
            {
                world.insert_non_send(h);
                return;
            }
            check_ready(world, 0, false);
            check_ready(world, 1, true);
            click(world, &mut h, "settings button");
            h.stage = 143;
        }
        143 => {
            click(world, &mut h, "mp settings button");
            h.stage = 144;
        }
        144 => {
            let state = world.resource::<legacy_ui::State>();
            assert_eq!(state.values["password textbox"], "rivet");
            shot(world, &h, "change-password");
            click(world, &mut h, "cancel button");
            h.stage = 145;
        }
        145 => {
            let regions = &world.resource::<legacy_ui::Output>().regions;
            for slot in [2, 3] {
                let card = regions[&format!("p{slot}/closed player grp")];
                assert!(!card.is_empty(), "Closed slot {slot} is not drawn");
            }
            h.client.request(Request::Ready(false)).unwrap();
            h.stage = 120;
        }
        120 => {
            if world
                .resource::<Multiplayer>()
                .players
                .iter()
                .any(|p| p.ready)
            {
                world.insert_non_send(h);
                return;
            }
            check_ready(world, 1, false);
            h.client.request(Request::Ready(true)).unwrap();
            click(world, &mut h, "p0/team name");
            h.stage = 121;
        }
        121 => {
            assert!(!world.resource::<Multiplayer>().picker);
            click(world, &mut h, "p0/team name");
            h.stage = 122;
        }
        122 => {
            assert!(world.resource::<Multiplayer>().picker);
            click(world, &mut h, "cancel button");
            h.stage = 123;
        }
        123 => {
            click(world, &mut h, "p0/bot name");
            h.stage = 124;
        }
        124 => {
            assert_eq!(world.resource::<Navigation>().page, Page::Multiplayer);
            click(world, &mut h, "p0/bot name");
            h.stage = 125;
        }
        125 => {
            assert_eq!(world.resource::<Navigation>().page, Page::Workshop);
            assert!(
                !attach_point_layers(world).is_empty(),
                "The workshop preview drew no attach points"
            );
            click(world, &mut h, "back button");
            h.stage = 126;
        }
        126 => {
            assert_eq!(world.resource::<Navigation>().page, Page::Multiplayer);
            check_spectators(world, &["Ann"]);
            shot(world, &h, "lobby-host");
            click(world, &mut h, "spectate button");
            h.stage = 150;
        }
        150 => {
            let net = world.resource::<Multiplayer>();
            assert!(net.spectating() && net.slot().is_none());
            assert_eq!(net.players.len(), 1);
            let host = net.name.clone();
            check_spectators(world, &[&host, "Ann"]);
            shot(world, &h, "lobby-spectating");
            click(world, &mut h, "p0/human player button");
            h.stage = 151;
        }
        151 => {
            let net = world.resource::<Multiplayer>();
            if !net.players.iter().any(|p| p.slot == 0 && p.size > 0) {
                world.insert_non_send(h);
                return;
            }
            assert!(net.is_local(0));
            check_spectators(world, &["Ann"]);
            click(world, &mut h, "p0/ready checkbox");
            h.stage = 5;
        }
        5 => {
            if !world.resource::<Multiplayer>().start_available
                || !h.host.can_start()
                || !h.client.players.values().all(|p| p.ready)
            {
                world.insert_non_send(h);
                return;
            }
            check_ready(world, 0, true);
            check_ready(world, 1, true);
            shot(world, &h, "lobby");
            click(world, &mut h, "begin match button");
            h.stage = 6;
        }
        6 => {
            if !matches!(
                world.resource::<battle::Session>().phase,
                battle::Phase::Playing
            ) {
                world.insert_non_send(h);
                return;
            }
            assert!(!world.resource::<battle::Session>().net_waiting);
            let arena = RenderLayers::layer(battle::LAYER);
            assert!(
                !attach_point_layers(world)
                    .iter()
                    .any(|layers| layers.intersects(&arena)),
                "The workshop's attach point boxes show in the arena"
            );
            let e = world.resource::<battle::Session>().robots[1].bodies[0];
            h.moved = Some(world.get::<Transform>(e).unwrap().translation);
            h.stage = 7;
            h.wait = 0;
        }
        7 => {
            // Robots take no damage in the first 0.6 s, so an early ram would leave no mark.
            let s = world.resource::<battle::Session>();
            if h.frames % 120 > 16 || s.minutes as f32 * 60. - s.remaining < 1. {
                world.insert_non_send(h);
                return;
            }
            let e = s.robots[1].bodies[0];
            assert!(
                world
                    .get::<Transform>(e)
                    .unwrap()
                    .translation
                    .distance(h.moved.unwrap())
                    > 0.02,
                "Remote Wiring did not move the native robot"
            );
            assert!(
                h.latest
                    .as_ref()
                    .is_some_and(|f| f.phase == 2 && f.bodies.len() > 5)
            );
            let parts = painted_parts(world);
            assert_eq!(parts[&1].1, 0, "Custom paint leaked to the host's robot");
            let net = world.resource::<Multiplayer>();
            let shared = net.rules.share_textures;
            let told = net
                .chat
                .log
                .all()
                .any(|line| line.contains("custom texture"));
            assert_eq!(told, shared, "The lobby chat about textures");
            if shared {
                assert!(parts[&2].1 > 3, "Custom paint is missing: {parts:?}");
            } else {
                assert_eq!(parts[&2].1, 0, "Custom paint was sent: {parts:?}");
            }
            assert_eq!(parts[&1].0, parts[&2].0);
            shot(world, &h, "host-battle");
            assert!(!shown(world, "chat group") && shown(world, "chat displaybox"));
            tap(world, KeyCode::Backslash, Some("\\"));
            h.stage = 160;
        }
        160 => {
            assert_eq!(world.resource::<legacy_ui::State>().focused, chat::FIELD);
            assert!(shown(world, "chat group"));
            // W is the robot's forward key. It stays down until stage 163.
            key(world, KeyCode::KeyW, Some("w"), ButtonState::Pressed);
            tap(world, KeyCode::KeyE, Some("ell done"));
            h.stage = 161;
        }
        161 => {
            assert_eq!(world.resource::<Multiplayer>().chat.draft, "well done");
            assert!(!driving(world), "Typing drove the robot");
            shot(world, &h, "chat-typing");
            tap(world, KeyCode::Enter, None);
            h.stage = 162;
        }
        162 => {
            if h.heard.is_empty() {
                world.insert_non_send(h);
                return;
            }
            let alias = world.resource::<Multiplayer>().name.clone();
            assert_eq!(h.heard, [(alias.clone(), "well done".into())]);
            let ui = world.resource::<legacy_ui::State>();
            assert!(ui.values["chat displaybox"].contains(&format!("{alias}: well done")));
            assert!(ui.focused.is_empty() && !shown(world, "chat group"));
            assert!(
                !driving(world),
                "A key still held from typing drove the robot"
            );
            h.watcher.request(Request::Chat("Go!".into())).unwrap();
            key(world, KeyCode::KeyW, None, ButtonState::Released);
            h.stage = 163;
        }
        163 => {
            shot(world, &h, "chat-message");
            assert!(
                world.resource::<legacy_ui::State>().values["chat displaybox"].contains("Ann: Go!")
            );
            key(world, KeyCode::KeyW, None, ButtonState::Pressed);
            h.stage = 164;
        }
        164 => {
            assert!(
                driving(world),
                "Closing the chat did not return the controls"
            );
            key(world, KeyCode::KeyW, None, ButtonState::Released);
            tap(world, KeyCode::Backslash, Some("\\"));
            h.stage = 165;
        }
        165 => {
            tap(world, KeyCode::KeyX, Some("x"));
            tap(world, KeyCode::Escape, None);
            h.stage = 166;
        }
        166 => {
            assert_eq!(world.resource::<Navigation>().page, Page::Match);
            assert!(world.resource::<legacy_ui::State>().focused.is_empty());
            assert_eq!(world.resource::<Multiplayer>().chat.draft, "");
            tap(world, KeyCode::Escape, None);
            h.stage = 167;
        }
        167 => {
            assert_eq!(world.resource::<Navigation>().page, Page::Pause);
            tap(world, KeyCode::Escape, None);
            age_message(world, 9.);
            h.stage = 168;
        }
        168 => {
            assert_eq!(world.resource::<Navigation>().page, Page::Match);
            let ui = world.resource::<legacy_ui::State>();
            let faded = ui.values["chat displaybox"].clone();
            assert!(faded.contains("Ann: Go!") && !faded.contains("color 1 1 1 1>"));
            age_message(world, 9.9);
            h.stage = 169;
        }
        169 => {
            let ui = world.resource::<legacy_ui::State>();
            assert_eq!(
                ui.values["chat displaybox"], "",
                "The message did not leave"
            );
            assert_eq!(h.heard.len(), 2, "Escape sent the message");
            // A real collision between the two native robots; no injected strikes.
            let assemblies: Vec<_> = world
                .resource::<battle::Session>()
                .robots
                .iter()
                .map(|r| r.bodies.clone())
                .collect();
            for (i, bodies) in assemblies.iter().enumerate() {
                let origin = world.get::<Transform>(bodies[0]).unwrap().translation;
                let destination = Vec3::new(if i == 0 { -1.2 } else { 1.2 }, origin.y, 0.);
                for &body in bodies {
                    world.get_mut::<Transform>(body).unwrap().translation += destination - origin;
                    *world.get_mut::<Velocity>(body).unwrap() = Velocity {
                        linear: Vec3::X * if i == 0 { 14. } else { 0. },
                        angular: Vec3::ZERO,
                    };
                }
            }
            h.drawn = drawn;
            h.stage = 301;
        }
        301 => {
            if drawn == h.drawn {
                world.insert_non_send(h);
                return;
            }
            h.stage = 302;
            // The next inspection, 16 frames on, sees the debris clear of the hulls.
        }
        302 => {
            let effects = world.resource::<crate::effects::Effects>().report();
            assert!(
                effects.sparks + effects.shrapnel > 0 && effects.marks > 0,
                "Host collision drew no particles or chassis mark: {effects:?}"
            );
            shot(world, &h, "host-effects");
            world.resource_mut::<battle::Session>().robots[1]
                .damage
                .pending
                .push((0, 25., Vec3::ZERO, None));
            h.stage = 8;
        }
        8 => {
            let tick = world.resource::<Multiplayer>().tick;
            world.resource_mut::<Multiplayer>().pause(tick, true);
            h.stage = 9;
        }
        9 => {
            if !world.resource::<battle::Session>().net_paused {
                world.insert_non_send(h);
                return;
            }
            let e = world.resource::<battle::Session>().robots[1].bodies[0];
            h.frozen = Some(world.get::<Transform>(e).unwrap().translation);
            h.stage = 10;
        }
        10 => {
            let e = world.resource::<battle::Session>().robots[1].bodies[0];
            assert_eq!(
                world.get::<Transform>(e).unwrap().translation,
                h.frozen.unwrap()
            );
            let tick = world.resource::<Multiplayer>().tick;
            world.resource_mut::<Multiplayer>().pause(tick, false);
            h.stage = 11;
        }
        11 => {
            let frame = h.latest.clone().unwrap();
            if frame.paused || world.resource::<Multiplayer>().paused {
                world.insert_non_send(h);
                return;
            }
            assert!(frame.robots.iter().any(|r| {
                r.hp[0]
                    < world.resource::<battle::Session>().robots[r.slot as usize]
                        .damage
                        .health
                        .parts[0]
                        .maximum
            }));
            let at = world.resource::<Time<Real>>().elapsed_secs_f64();
            {
                let mut n = world.resource_mut::<Multiplayer>();
                n.host = false;
                n.peer = PeerId(1);
                n.frames = VecDeque::from([(frame, at)]);
            }
            {
                let mut s = world.resource_mut::<battle::Session>();
                s.authority = false;
                s.local_slot = Some(1);
            }
            // The same world now plays the guest; drop what it drew as host.
            use bevy::ecs::system::RunSystemOnce;
            world
                .run_system_once(
                    |mut effects: ResMut<crate::effects::Effects>, mut commands: Commands| {
                        effects.clear(&mut commands)
                    },
                )
                .unwrap();
            assert_eq!(
                world.resource::<crate::effects::Effects>().report().marks,
                0
            );
            h.stage = 12;
        }
        12 => {
            assert!(!h.strikes.is_empty(), "No strikes crossed the wire");
            h.drawn = drawn;
            h.events
                .try_send(service::Event::Game(Notice::Strikes(h.strikes.clone())))
                .unwrap();
            assert!(world.resource::<Multiplayer>().last_frame_tick > 0);
            let stats = world.resource::<prediction::Stats>();
            assert!(stats.steps > 0, "Native client predictor never stepped");
            let e = world.resource::<battle::Session>().robots[1].bodies[0];
            h.moved = Some(world.get::<Transform>(e).unwrap().translation);
            world
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyW);
            world.resource_mut::<Multiplayer>().diagnostics = true;
            shot(world, &h, "client-battle");
            h.stage = 303;
        }
        303 => {
            let effects = world.resource::<crate::effects::Effects>().report();
            assert!(
                effects.strikes > h.drawn && effects.marks > 0,
                "Guest drew nothing from the host's strikes: {effects:?}"
            );
            info!("PASS: guest drew {} strikes, {effects:?}", h.strikes.len());
            shot(world, &h, "client-effects");
            tap(world, KeyCode::F1, None);
            h.stage = 13;
        }
        13 => {
            let stats = world.resource::<prediction::Stats>();
            assert!(
                stats.steps > 20 && stats.pending > 0,
                "Client did not predict unacknowledged inputs"
            );
            assert!(
                world
                    .resource::<crate::controls_reminder::ControlsReminder>()
                    .is_open(),
                "F1 did not open the controls reminder over a network match"
            );
            let e = world.resource::<battle::Session>().robots[1].bodies[0];
            assert!(
                world
                    .get::<Transform>(e)
                    .unwrap()
                    .translation
                    .distance(h.moved.unwrap())
                    > 0.005,
                "Local native controls waited for an authoritative snapshot"
            );
            let mut frame = h.latest.clone().unwrap();
            frame.tick += 1000;
            frame.input_generation += 1;
            frame.paused = true;
            let at = world.resource::<Time<Real>>().elapsed_secs_f64();
            world
                .resource_mut::<Multiplayer>()
                .frames
                .push_back((frame, at));
            world
                .resource_mut::<ButtonInput<KeyCode>>()
                .release(KeyCode::KeyW);
            shot(world, &h, "client-prediction");
            tap(world, KeyCode::F1, None);
            h.stage = 14;
        }
        14 => {
            assert_eq!(
                world.resource::<prediction::Stats>().pending,
                0,
                "Pause kept old predicted fire/drive commands"
            );
            assert!(
                !world
                    .resource::<crate::controls_reminder::ControlsReminder>()
                    .is_open(),
                "F1 did not close the controls reminder"
            );
            // The same match again, as the guest who only watches sees it.
            {
                let mut n = world.resource_mut::<Multiplayer>();
                n.peer = PeerId(2);
                n.diagnostics = false;
            }
            {
                let mut s = world.resource_mut::<battle::Session>();
                s.local_slot = None;
                s.watched = 0;
            }
            show_frame(world, &h, 2000, |frame| frame.paused = false);
            h.stage = 180;
        }
        180 => {
            assert_eq!(world.resource::<prediction::Stats>().steps, 0);
            assert_eq!(watched_by_camera(world), 0);
            shot(world, &h, "spectator-first");
            tap(world, KeyCode::ArrowRight, None);
            h.stage = 181;
        }
        181 => {
            assert_eq!(watched_by_camera(world), 1);
            shot(world, &h, "spectator-second");
            tap(world, KeyCode::Backslash, Some("\\"));
            h.stage = 182;
        }
        182 => {
            // The arrows move the text cursor now.
            tap(world, KeyCode::ArrowLeft, None);
            tap(world, KeyCode::Escape, None);
            h.stage = 183;
        }
        183 => {
            assert_eq!(watched_by_camera(world), 1);
            assert!(shown(world, "status0/armor bar"));
            // Changing a preference saves it. Keep the check away from the player's own file.
            world.insert_resource(crate::settings::SettingsStore(settings_file()));
            world
                .resource_mut::<crate::settings::EngineSettings>()
                .damage_messages = false;
            h.stage = 187;
        }
        187 => {
            // Without Status Messages a card shrinks to the name, which still picks the robot.
            assert!(shown(world, "status0/name"));
            assert!(!shown(world, "status0/armor bar"));
            shot(world, &h, "spectator-names");
            click(world, &mut h, "player1 status");
            h.stage = 184;
        }
        184 => {
            assert_eq!(watched_by_camera(world), 0);
            std::fs::remove_dir_all(settings_file().parent().unwrap()).unwrap();
            // Robots that are out of the match are skipped.
            show_frame(world, &h, 3000, |frame| {
                frame.paused = false;
                frame.eliminated[1] = true;
            });
            tap(world, KeyCode::ArrowLeft, None);
            h.stage = 185;
        }
        185 => {
            assert_eq!(watched_by_camera(world), 0);
            show_frame(world, &h, 4000, |frame| {
                frame.paused = false;
                frame.phase = 3;
                frame.winners[0] = true;
            });
            h.stage = 186;
        }
        186 => {
            assert_eq!(world.resource::<Navigation>().page, Page::Results);
            assert!(shown(world, "Spectator [TextBox]"));
            shot(world, &h, "spectator-results");
            // Back to the host's screen, in the middle of the match: the remote player walks out.
            {
                let mut n = world.resource_mut::<Multiplayer>();
                n.host = true;
                n.peer = HOST;
                n.paused = false;
                n.diagnostics = false;
                n.frames.clear();
            }
            {
                let mut s = world.resource_mut::<battle::Session>();
                s.authority = true;
                s.local_slot = Some(0);
                s.eliminated = [false; 4];
                s.winners = [false; 4];
                s.phase = battle::Phase::Playing;
                s.net_paused = false;
            }
            world.resource_mut::<Navigation>().page = Page::Match;
            h.client.request(Request::Leave).unwrap();
            h.stage = 200;
        }
        200 if !world.resource::<Multiplayer>().rules.computer_stands_in => {
            let s = world.resource::<battle::Session>();
            if s.robots[1].in_arena() || !matches!(s.phase, battle::Phase::Finished(_)) {
                world.insert_non_send(h);
                return;
            }
            // The robot left with its player, which decides a duel.
            assert_eq!(s.winners, [true, false, false, false]);
            assert!(s.eliminated[1]);
            assert_eq!(h.host.stage, Stage::Playing);
            assert_eq!(h.watcher.stage, Stage::Playing);
            let log = &world.resource::<Multiplayer>().chat.log;
            assert_eq!(log.all().next_back(), Some("Remote left."));
            shot(world, &h, "departed");
            world.resource_mut::<Multiplayer>().return_lobby();
            h.stage = 203;
        }
        200 => {
            if !world.resource::<Multiplayer>().computer_slot(1) {
                world.insert_non_send(h);
                return;
            }
            assert_eq!(h.host.stage, Stage::Playing);
            // The watcher is still there, so the match goes on for them too.
            assert_eq!(h.watcher.stage, Stage::Playing);
            let log = &world.resource::<Multiplayer>().chat.log;
            let line = log.all().next_back().unwrap();
            assert!(
                line.starts_with("Remote left. The computer drives"),
                "{line}"
            );
            assert!(
                world.resource::<legacy_ui::State>().values["chat displaybox"]
                    .contains("Remote left.")
            );
            let e = world.resource::<battle::Session>().robots[1].bodies[0];
            h.moved = Some(world.get::<Transform>(e).unwrap().translation);
            shot(world, &h, "takeover");
            h.stage = 201;
        }
        201 => {
            // The match goes on behind the host's own menu.
            world.resource_mut::<Navigation>().page = Page::Pause;
            h.stage = 202;
        }
        202 => {
            let e = world.resource::<battle::Session>().robots[1].bodies[0];
            let position = world.get::<Transform>(e).unwrap().translation;
            if position.distance(h.moved.unwrap()) < 0.5 {
                world.insert_non_send(h);
                return;
            }
            world.resource_mut::<Navigation>().page = Page::Match;
            world.resource_mut::<Multiplayer>().return_lobby();
            h.stage = 203;
        }
        203 => {
            let net = world.resource::<Multiplayer>();
            if net.screen != Screen::Lobby {
                world.insert_non_send(h);
                return;
            }
            assert_eq!(net.players.len(), 1, "The abandoned slot was not freed");
            rejoin(&mut h);
            h.stage = 204;
        }
        204 => {
            let net = world.resource::<Multiplayer>();
            if !net
                .players
                .iter()
                .any(|p| p.slot == 1 && p.size > 0 && p.alias == "Remote")
            {
                world.insert_non_send(h);
                return;
            }
            shot(world, &h, "eject");
            click(world, &mut h, "p1/eject button");
            h.stage = 205;
        }
        205 => {
            assert_eq!(world.resource::<Multiplayer>().ejecting, Some(1));
            shot(world, &h, "eject-confirm");
            click(world, &mut h, "no button");
            h.stage = 206;
        }
        206 => {
            let net = world.resource::<Multiplayer>();
            assert!(net.ejecting.is_none() && net.players.len() == 2);
            click(world, &mut h, "p1/eject button");
            h.stage = 207;
        }
        207 => {
            click(world, &mut h, "yes button");
            h.stage = 208;
        }
        208 => {
            let Some(reason) = h.ended.take_if(|_| h.host.players.len() == 1) else {
                world.insert_non_send(h);
                return;
            };
            let net = world.resource::<Multiplayer>();
            assert_eq!(net.players.len(), 1);
            assert_eq!(
                net.chat.log.all().next_back(),
                Some("Remote was removed by the host.")
            );
            shot(world, &h, "ejected");
            h.ended = Some(reason);
            h.stage = 210;
        }
        210 => {
            // The same window now plays the kicked guest and receives what the guest received.
            let reason = h.ended.take().unwrap();
            world.resource_mut::<Multiplayer>().host = false;
            h.events
                .try_send(service::Event::Game(Notice::Disconnected(reason)))
                .unwrap();
            h.stage = 209;
        }
        209 => {
            let net = world.resource::<Multiplayer>();
            assert_eq!(
                net.error.as_deref(),
                Some("The host removed you from the lobby.")
            );
            assert!(net.screen == Screen::Browse && net.players.is_empty());
            assert_eq!(world.resource::<Navigation>().page, Page::Multiplayer);
            shot(world, &h, "kicked");
            let rules = world.resource::<Multiplayer>().wanted_rules;
            info!(
                "PASS: native multiplayer menus/IP dialog/password/closed slots/lobby/Ready, BOT transfer, {}, load barrier, native remote Wiring/physics, HP snapshots, host pause, client native prediction without new snapshots, pending-input reset, spectator seats, match chat, spectator cameras and results, {}, host eject with confirmation and the kicked player's notice",
                if rules.share_textures {
                    "texture transfer"
                } else {
                    "no texture sent"
                },
                if rules.computer_stands_in {
                    "computer takeover after a player leaves"
                } else {
                    "a leaver's robot taken out"
                },
            );
            h.stage = 211;
        }
        211 => {
            click(world, &mut h, "ok button");
            h.stage = 15;
        }
        15 => {
            world.write_message(crate::shutdown::ExitRequest);
        }
        _ => {}
    }
    assert!(h.frames < 8000, "Native multiplayer check timed out");
    world.insert_non_send(h);
}
