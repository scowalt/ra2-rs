//! Native PCM cues and bounded spatial voices. Files are decoded only when used.
use super::*;
use arena_core::{device::DeviceKind, mechanism::ActuatorKind};
use bevy::audio::{SpatialScale, Volume};
use std::collections::{BTreeMap, BTreeSet};
pub(super) const VOICE_VOLUME: f32 = 0.7;
/// Every arena loops this from the end of the match until the player leaves it.
const END_MUSIC: &str = "Sounds/intro_music/hopp_club.wav";
#[derive(Resource, Default)]
pub(super) struct Bank {
    sources: BTreeMap<String, Option<Handle<crate::ui_sound::Pcm>>>,
    firing: BTreeSet<(u32, usize)>,
}
impl Bank {
    pub(super) fn get(
        &mut self,
        name: &str,
        catalog: &crate::editor::catalog::Catalog,
        assets: &mut Assets<crate::ui_sound::Pcm>,
    ) -> Option<Handle<crate::ui_sound::Pcm>> {
        let key = ra2_formats::components::normalize(name);
        self.sources
            .entry(key.clone())
            .or_insert_with(|| {
                let path = catalog.index.get(&key)?;
                match std::fs::read(path)
                    .map_err(|e| e.to_string())
                    .and_then(|b| crate::ui_sound::Pcm::decode(&b))
                {
                    Ok(source) => Some(assets.add(source)),
                    Err(error) => {
                        warn!("Battle sound {}: {error}", path.display());
                        None
                    }
                }
            })
            .clone()
    }
}
#[derive(Component)]
struct BattleVoice;
#[derive(Component)]
struct LoopVoice(u32, usize);
pub(crate) struct MatchAudioPlugin;
impl Plugin for MatchAudioPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Bank>()
            .init_resource::<announcer::Announcer>()
            .add_systems(Startup, listener)
            .add_systems(
                Update,
                (play, announcer::speak).chain().after(super::lifecycle),
            )
            .add_systems(Update, listen.after(Presentation));
    }
}
#[derive(Component)]
struct Ears;
fn listener(mut commands: Commands) {
    commands.spawn((Ears, SpatialListener::new(0.3), Transform::default()));
}
/// Farthest the match is heard from. Volume falls with distance squared, so at an arena
/// camera up to 58 m away the fight would be silent.
const HEARING: f32 = 10.5;
fn listen(
    session: Res<Session>,
    cameras: Query<&Transform, (With<MatchCamera>, Without<Ears>)>,
    bodies: Query<&Transform, (With<RobotBody>, Without<Ears>)>,
    mut ears: Query<&mut Transform, With<Ears>>,
) {
    let (Ok(camera), Ok(mut ears)) = (cameras.get(session.camera), ears.single_mut()) else {
        return;
    };
    *ears = *camera;
    if session.cameras.view() != arena_core::camera::View::Player
        && let Some(robot) = session.robot(session.camera_slot())
        && let Some(body) = robot.bodies.first()
        && let Ok(body) = bodies.get(*body)
    {
        let offset = camera.translation - body.translation;
        ears.translation = body.translation + offset.clamp_length_max(HEARING);
    }
}
fn settings(spatial: bool, looping: bool, volume: f32) -> PlaybackSettings {
    PlaybackSettings {
        spatial,
        volume: Volume::Linear(volume),
        spatial_scale: Some(SpatialScale::new(0.15)),
        ..if looping {
            PlaybackSettings::LOOP
        } else {
            PlaybackSettings::DESPAWN
        }
    }
}
/// The song of this moment of the match and how loud it is, from 0 to 1.
fn music(session: &Session) -> Option<(String, f32)> {
    let show = &session.presentation;
    match session.phase {
        Phase::Introduction(age) => Some((
            show.music.clone()?,
            (age / 0.25).clamp(0., 1.)
                * ((show.duration - age) / show.fade_out.max(0.01)).clamp(0., 1.),
        )),
        Phase::Finished(_) => Some((END_MUSIC.into(), 1.)),
        _ => None,
    }
}
fn choose<'a>(paths: &'a str, sequence: usize) -> Option<&'a str> {
    let paths = paths
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    (!paths.is_empty()).then(|| paths[sequence % paths.len()])
}
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn play(
    mut commands: Commands,
    mut session: ResMut<Session>,
    mut bank: ResMut<Bank>,
    mut assets: ResMut<Assets<crate::ui_sound::Pcm>>,
    catalog: Res<crate::editor::catalog::Catalog>,
    mut voices: Query<
        (
            Entity,
            Option<&mut AudioSink>,
            Option<&mut SpatialAudioSink>,
        ),
        (With<BattleVoice>, Without<LoopVoice>),
    >,
    mut motors: Query<(
        Entity,
        &LoopVoice,
        &mut Transform,
        Option<&mut SpatialAudioSink>,
        Option<&mut AudioSink>,
    )>,
    poses: Query<&Transform, (With<RobotBody>, Without<LoopVoice>)>,
    nav: Res<Navigation>,
    mut announcer: ResMut<announcer::Announcer>,
    levels: Res<crate::frontend::AudioLevels>,
    mut network: ResMut<crate::multiplayer::Multiplayer>,
) {
    let game_volume = levels.game;
    if levels.is_changed() {
        for (_, plain, spatial) in &mut voices {
            if let Some(mut sink) = plain {
                sink.set_volume(Volume::Linear(VOICE_VOLUME * game_volume));
            }
            if let Some(mut sink) = spatial {
                sink.set_volume(Volume::Linear(VOICE_VOLUME * game_volume));
            }
        }
    }
    let audible = matches!(nav.page, Page::Match | Page::Results);
    let running = nav.page == Page::Match && matches!(session.phase, Phase::Playing);
    let intro = matches!(session.phase, Phase::Introduction(_));
    let music = music(&session);
    let music_volume = music.as_ref().map_or(0., |(_, fade)| fade * 0.2) * game_volume;
    if !audible {
        for (e, _, _) in &voices {
            commands.entity(e).despawn();
        }
        session.sound_events.clear();
        session.impacts.clear();
        bank.firing.clear();
    }
    let mut desired = BTreeMap::new();
    let mut firing = BTreeSet::new();
    if audible {
        desired.insert(
            (0, usize::MAX),
            ("Sounds/crowd/LoudCheer_Loop.wav".into(), Vec3::ZERO),
        );
        if let Some((song, _)) = music {
            // Two songs never share a voice, even when a match ends in its introduction.
            let part = usize::MAX - if intro { 1 } else { 2 };
            desired.insert((0, part), (song, Vec3::ZERO));
        }
    }
    let mut events = if audible {
        std::mem::take(&mut session.sound_events)
    } else {
        vec![]
    };
    // Sounds follow native CFZ definitions and operational actuator state.
    for robot in session.robots.iter().filter(|r| running && r.running) {
        let (Some(rig), Some(document)) = (&robot.rig, &robot.document) else {
            continue;
        };
        for (j, joint) in rig.joints.iter().enumerate() {
            let Some(component) = document.components.get(joint.component) else {
                continue;
            };
            let Some(asset) = catalog
                .components
                .get(&ra2_formats::components::normalize(&component.definition))
            else {
                continue;
            };
            if !robot.damage.health.operational(joint.component) {
                continue;
            }
            let position = robot
                .bodies
                .get(joint.child)
                .and_then(|e| poses.get(*e).ok())
                .map_or(Vec3::ZERO, |p| p.translation);
            let key = (robot.id, joint.component);
            let state = &robot.states[j];
            let command = robot.command(joint.component);
            let burst = matches!(joint.kind, ActuatorKind::Burst | ActuatorKind::BurstPiston);
            let active = if burst {
                state.burst_time > 0.
            } else {
                command.drive.abs().max(command.steer.abs()) > 0.02
            };
            let powered = if matches!(joint.kind, ActuatorKind::Piston | ActuatorKind::BurstPiston)
            {
                rig.pneumatic.remaining > 0.
            } else {
                rig.electrical.remaining > 0.
            };
            if active && powered {
                let motor = asset.definition.value("motorsound");
                if !motor.is_empty() {
                    desired.insert(key, (motor.to_string(), position));
                }
                if !asset.definition.value("firesound").is_empty() {
                    firing.insert(key);
                    if !bank.firing.contains(&key) && (!session.network || session.authority) {
                        events.push((asset.definition.value("firesound").into(), position));
                    }
                }
            }
        }
    }
    let host = !session.network || session.authority;
    for robot in session.robots.iter_mut().filter(|r| running && r.running) {
        let (Some(rig), Some(document)) = (&robot.rig, &robot.document) else {
            continue;
        };
        for (spec, device) in rig.devices.iter().zip(&mut robot.devices) {
            let thuds = std::mem::take(&mut device.thuds);
            let shots = std::mem::take(&mut device.shots);
            let sound = document
                .components
                .get(spec.component)
                .and_then(|c| {
                    catalog
                        .components
                        .get(&ra2_formats::components::normalize(&c.definition))
                })
                .map_or("", |a| a.definition.value("firesound"));
            let position = robot
                .bodies
                .get(spec.body)
                .and_then(|e| poses.get(*e).ok())
                .map_or(Vec3::ZERO, |p| p.transform_point(spec.outlet));
            if spec.kind != DeviceKind::Cannon {
                if device.shown > 0.01 && !sound.is_empty() {
                    desired.insert((robot.id, spec.component), (sound.into(), position));
                }
            } else if host {
                if !sound.is_empty() {
                    events.extend((0..shots).map(|_| (sound.to_string(), position)));
                }
                events.extend(
                    thuds
                        .into_iter()
                        .map(|p| ("Sounds/cannon_ball.wav".into(), p)),
                );
            }
        }
    }
    if running {
        if session.hazards
            && let Some(arena) = session.arenas.get(session.arena)
        {
            for (index, path) in arena.ambience.iter().enumerate() {
                desired.insert((u32::MAX - 1, index), (path.clone(), Vec3::ZERO));
            }
        }
        for trap in &session.hazards_runtime {
            if let Some(sound) = trap.loop_sound() {
                desired.insert(
                    (u32::MAX, trap.index),
                    (sound.to_string(), trap.sound_position),
                );
            }
        }
    }
    bank.firing = firing;
    for (id, part, amount, position) in std::mem::take(&mut session.impacts) {
        let paths = session
            .robots
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.document.as_ref())
            .and_then(|r| r.components.get(part))
            .and_then(|c| {
                catalog
                    .components
                    .get(&ra2_formats::components::normalize(&c.definition))
            })
            .map(|c| c.definition.value("damagesounds"))
            .unwrap_or("");
        events.push((
            choose(paths, amount as usize)
                .unwrap_or("Sounds/steel_collision2.wav")
                .into(),
            position,
        ));
        if amount >= arena_core::effects::HEAVY_HIT {
            events.push(("Sounds/critical_hit.wav".into(), position));
        }
    }
    for (entity, motor, mut pose, spatial, plain) in &mut motors {
        if let Some((_, position)) = desired.remove(&(motor.0, motor.1)) {
            pose.translation = position;
            let volume = Volume::Linear(if motor.0 == 0 {
                if motor.1 < usize::MAX {
                    music_volume
                } else {
                    0.08 * game_volume
                }
            } else {
                0.3 * game_volume
            });
            if let Some(mut sink) = spatial {
                sink.set_volume(volume);
            }
            if let Some(mut sink) = plain {
                sink.set_volume(volume);
            }
        } else {
            commands.entity(entity).despawn();
        }
    }
    // Each actuator owns at most one loop. Pausing, destruction or scene cleanup stops it.
    for ((id, part), (path, position)) in desired
        .into_iter()
        .take(32usize.saturating_sub(motors.iter().count()))
    {
        if let Some(handle) = bank.get(&path, &catalog, &mut assets) {
            commands.spawn((
                LoopVoice(id, part),
                Transform::from_translation(position),
                AudioPlayer(handle),
                settings(
                    id != 0,
                    true,
                    if id == 0 {
                        if part < usize::MAX {
                            music_volume
                        } else {
                            0.08 * game_volume
                        }
                    } else {
                        0.3 * game_volume
                    },
                ),
            ));
        }
    }
    if session.network && session.authority && !events.is_empty() {
        network.sounds(
            events
                .iter()
                .map(|(p, v)| (p.clone(), v.to_array()))
                .collect(),
        );
    }
    let (lines, events): (Vec<_>, Vec<_>) = events
        .into_iter()
        .partition(|(path, _)| path.to_ascii_lowercase().contains("announcers/"));
    let scene = if intro {
        announcer::Scene::Introduction
    } else {
        announcer::Scene::Arena
    };
    for (path, _) in lines {
        announcer.say(scene, path);
    }
    for (path, position) in events
        .into_iter()
        .take(24usize.saturating_sub(voices.iter().count()))
    {
        if let Some(handle) = bank.get(&path, &catalog, &mut assets) {
            commands.spawn((
                BattleVoice,
                Transform::from_translation(position),
                AudioPlayer(handle),
                settings(
                    !path.ends_with("match_countdown.wav")
                        && !path.ends_with("immobile_countdown.wav"),
                    false,
                    VOICE_VOLUME * game_volume,
                ),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arena_core::camera::{ArenaCameras, Selector, WatchCamera};

    #[test]
    fn a_song_plays_during_the_introduction_and_from_the_end_of_the_match() {
        let mut session = Session::default();
        session.presentation.music = Some("intro.wav".into());
        session.presentation.duration = 10.;
        for (phase, song) in [
            (Phase::Setup, None),
            (Phase::Introduction(5.), Some("intro.wav")),
            (Phase::Countdown(1.), None),
            (Phase::Playing, None),
            (
                Phase::Finished(None),
                Some("Sounds/intro_music/hopp_club.wav"),
            ),
        ] {
            session.phase = phase;
            assert_eq!(music(&session), song.map(|song| (song.to_string(), 1.)));
        }
    }

    #[test]
    fn a_distant_arena_camera_still_hears_the_robot() {
        let mut app = App::new();
        let camera = app
            .world_mut()
            .spawn((MatchCamera, Transform::from_xyz(3., 58., 0.)))
            .id();
        let body = app
            .world_mut()
            .spawn((RobotBody, Transform::from_xyz(3., 0., 0.)))
            .id();
        let mut robot = RobotInstance::new(1, Entity::PLACEHOLDER, default());
        robot.bodies.push(body);
        app.insert_resource(Session {
            camera,
            robots: vec![robot],
            ..default()
        })
        .add_systems(Startup, listener)
        .add_systems(Update, listen);
        let heard_from = |app: &mut App| {
            app.update();
            app.world_mut()
                .query_filtered::<&Transform, With<Ears>>()
                .single(app.world())
                .unwrap()
                .translation
        };
        assert_eq!(heard_from(&mut app), Vec3::new(3., 58., 0.));
        let mut cameras = Selector::new(ArenaCameras {
            watch: vec![WatchCamera {
                name: String::new(),
                position: Vec3::ZERO,
                distance: [1., 2.],
                fov: [1., 1.],
            }],
            ..default()
        });
        cameras.next_watch();
        app.world_mut().resource_mut::<Session>().cameras = cameras;
        assert_eq!(heard_from(&mut app), Vec3::new(3., HEARING, 0.));
        app.world_mut()
            .get_mut::<Transform>(camera)
            .unwrap()
            .translation
            .y = 4.;
        assert_eq!(heard_from(&mut app), Vec3::new(3., 4., 0.));
    }
}
