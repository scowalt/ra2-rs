use super::while_on;
use crate::touch::{self, DriveKeys, HardwareKeys, Surface};
use bevy::prelude::{KeyCode::*, *};

pub(super) const ID: &str = "keyboard-arrows";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        PreUpdate,
        while_on(ID, correct.after(touch::poll_keys).before(touch::emit_keys)),
    );
}

fn correct(surface: Res<Surface>, mut hardware: ResMut<HardwareKeys>) {
    if !surface.visible() || surface.editing() {
        return;
    }
    let Some(map) = &surface.stick.map else {
        return;
    };
    for key in &mut hardware.0 {
        *key = corrected(map.keys, *key);
    }
}

fn corrected(keys: DriveKeys, key: KeyCode) -> KeyCode {
    let drive = keys.forward == Some(ArrowDown) && keys.back == Some(ArrowUp);
    let turn = keys.left == Some(ArrowRight) && keys.right == Some(ArrowLeft);
    match key {
        ArrowUp if drive => ArrowDown,
        ArrowDown if drive => ArrowUp,
        ArrowLeft if turn => ArrowRight,
        ArrowRight if turn => ArrowLeft,
        _ => key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        garage::{Garage, tests::native_garage},
        plugins::tests::install,
        settings::EngineSettings,
        touch::DriveMap,
    };
    use bevy::{
        ecs::system::RunSystemOnce,
        input::{InputPlugin, InputSystems},
    };

    #[test]
    fn only_complete_reversed_pairs_swap() {
        let mut keys = DriveKeys {
            forward: Some(ArrowDown),
            back: Some(ArrowUp),
            left: Some(ArrowRight),
            right: None,
        };
        let arrows = [ArrowUp, ArrowDown, ArrowLeft, ArrowRight];
        assert_eq!(
            arrows.map(|key| corrected(keys, key)),
            [ArrowDown, ArrowUp, ArrowLeft, ArrowRight]
        );
        keys.back = Some(KeyS);
        keys.right = Some(ArrowLeft);
        assert_eq!(
            arrows.map(|key| corrected(keys, key)),
            [ArrowUp, ArrowDown, ArrowRight, ArrowLeft]
        );
    }

    fn keyboard(map: DriveMap, enabled: bool) -> App {
        let mut app = App::new();
        install(&mut app, ID, enabled);
        app.add_plugins(InputPlugin)
            .insert_resource(Surface::driving(map))
            .init_resource::<HardwareKeys>()
            .add_systems(PreUpdate, touch::emit_keys.before(InputSystems));
        app.world_mut().spawn(Window::default());
        app
    }

    fn frame(app: &mut App, usages: &[isize]) -> ButtonInput<KeyCode> {
        app.world_mut().resource_mut::<HardwareKeys>().0 = usages
            .iter()
            .copied()
            .filter_map(touch::key_for_usage)
            .collect();
        app.update();
        app.world().resource::<ButtonInput<KeyCode>>().clone()
    }

    #[test]
    #[ignore = "requires RA2_COMMUNITY_BOT with both arrow pairs reversed, e.g. Firestorm"]
    fn held_arrows_follow_switches_rewiring_and_leaving_controls() {
        let path = std::env::var("RA2_COMMUNITY_BOT").unwrap();
        let (mut garage, mut robot) = native_garage(&path);
        garage.update();
        let rig = garage.world().resource::<Garage>().rig.as_ref().unwrap();
        let map = DriveMap::new(&robot, rig).unwrap();
        let mut app = keyboard(map.clone(), false);
        let chord = &[82, 80, 44, 16]; // Up, Left, Space, M
        assert!(frame(&mut app, chord).all_pressed([ArrowUp, ArrowLeft, Space, KeyM]));
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .insert(ID.into());
        let keys = frame(&mut app, chord);
        assert!(keys.just_released(ArrowUp) && keys.just_released(ArrowLeft));
        assert!(keys.all_pressed([ArrowDown, ArrowRight, Space, KeyM]));
        assert!(!keys.just_pressed(Space));
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .clear();
        let keys = frame(&mut app, chord);
        assert!(keys.just_released(ArrowDown) && keys.just_released(ArrowRight));
        assert!(keys.all_pressed([ArrowUp, ArrowLeft, Space, KeyM]));
        assert_eq!(frame(&mut app, &[]).get_pressed().count(), 0);

        app.world_mut()
            .resource_mut::<crate::Options>()
            .plugins
            .insert(ID.into());
        assert!(frame(&mut app, &[81, 79]).all_pressed([ArrowUp, ArrowLeft]));
        let before = touch::signature(&robot);
        for binding in &mut robot.bindings {
            binding.action = match binding.action.as_str() {
                "Spin Clockwise" => "Spin Counter-clockwise".into(),
                "Spin Counter-clockwise" => "Spin Clockwise".into(),
                _ => continue,
            };
        }
        assert_ne!(before, touch::signature(&robot));
        app.world_mut().resource_mut::<Surface>().stick.map =
            Some(DriveMap::new(&robot, rig).unwrap());
        let keys = frame(&mut app, &[81, 79]);
        assert!(keys.just_released(ArrowUp) && keys.just_released(ArrowLeft));
        assert!(keys.all_pressed([ArrowDown, ArrowRight]));
        app.world_mut().resource_mut::<Surface>().stick.map = Some(map);
        assert!(frame(&mut app, &[82]).pressed(ArrowDown));
        let mut elapsed = Time::<Real>::default();
        elapsed.advance_by(std::time::Duration::from_secs(1));
        app.insert_resource(elapsed);
        app.world_mut().run_system_once(touch::sync).unwrap();
        let keys = frame(&mut app, &[82]);
        assert!(keys.just_released(ArrowDown) && keys.just_pressed(ArrowUp));
        assert!(frame(&mut app, &[]).just_released(ArrowUp));
    }

    #[test]
    #[ignore = "requires native Scout and garage assets"]
    fn normally_wired_arrows_drive_scout_the_same_way_in_both_modes() {
        use ra2_formats::bot_input::BotInput;
        let (mut garage, mut robot) = native_garage("AI/Team0/Bot0.bot");
        garage.update();
        let rig = garage.world().resource::<Garage>().rig.as_ref().unwrap();
        // Give Scout arrow keys in place of W/S/A/D without changing any motor.
        for key in robot.controllers.iter_mut().flat_map(|c| &mut c.keys) {
            let Some(BotInput::Key(code)) = BotInput::parse(key) else {
                continue;
            };
            *key = BotInput::Key(match code {
                17 => 200,
                31 => 208,
                30 => 203,
                32 => 205,
                _ => continue,
            })
            .record();
        }
        let mut map = DriveMap::new(&robot, rig).unwrap();
        assert_eq!(map.levels(1., 0.), [(200, 1.)]);
        assert_eq!(map.levels(0., 1.), [(203, 1.)]);
        for enabled in [false, true] {
            let mut app = keyboard(map.clone(), enabled);
            for usage in [82, 81, 80, 79] {
                let key = touch::key_for_usage(usage).unwrap();
                assert!(frame(&mut app, &[usage]).just_pressed(key));
                assert!(frame(&mut app, &[]).just_released(key));
            }
        }
    }

    #[test]
    #[ignore = "requires RA2_COMMUNITY_BOT with reversed forward/back arrow bindings"]
    fn hardware_arrows_follow_drive_direction_only_when_enabled() {
        let path = std::env::var("RA2_COMMUNITY_BOT").unwrap();
        for enabled in [false, true] {
            for (usage, sign) in [(82, 1.), (81, -1.)] {
                let (mut app, robot) = native_garage(&path);
                for _ in 0..240 {
                    app.update();
                }
                let garage = app.world().resource::<Garage>();
                let body = garage.bodies[0];
                let start = *app.world().get::<Transform>(body).unwrap();
                let map = DriveMap::new(&robot, garage.rig.as_ref().unwrap()).unwrap();
                let mut input = keyboard(map, enabled);
                let keys = frame(&mut input, &[usage]);
                let samples = crate::editor::controls::samples(&robot, &keys, None, true);
                for _ in 0..120 {
                    {
                        let mut garage = app.world_mut().resource_mut::<Garage>();
                        garage.commands = garage.controls.evaluate(&robot, &samples);
                    }
                    app.update();
                }
                let delta =
                    app.world().get::<Transform>(body).unwrap().translation - start.translation;
                let distance =
                    delta.dot(start.rotation * Quat::from_rotation_y(robot.front()) * Vec3::NEG_Z);
                let physical = touch::key_for_usage(usage).unwrap();
                let wired = keys.get_pressed().next().unwrap();
                println!(
                    "{} | correction {enabled} | {physical:?} sends {wired:?} | forward displacement {distance:+.2} m",
                    robot.name
                );
                let expected = if enabled { sign } else { -sign };
                assert!(distance * expected > 0.2);
                assert!(frame(&mut input, &[]).just_released(*wired));
                let mut surface = input.world_mut().resource_mut::<Surface>();
                let map = surface.stick.map.as_mut().unwrap();
                assert_eq!(
                    map.drive_levels([0., -1.], [0., -1.], &mut default()),
                    [(208, 1.)]
                );
            }
        }
    }
}
