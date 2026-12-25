//! SmartZones also press the controls of robots that a person drives, in a match and in Test Robot.
//! In the original only the scripts of computer-driven robots read the zones, and a click on one in
//! Wiring does nothing. Here it opens the wiring window, so that the player can choose what a zone
//! presses.
use super::{while_on, zone_bindings};
use crate::{
    Options,
    battle::{Session, computer_drives},
    editor::{self, Editor, catalog::Catalog},
    gameplay::{
        RobotBody, drive,
        smart_zones::{self, occupied, opponent_inside, pose, set_occupied},
    },
    garage::Garage,
    multiplayer::Multiplayer,
    settings::EngineSettings,
};
use bevy::prelude::*;
use bevy_rapier3d::prelude::*;

pub(super) const ID: &str = "player-zones";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        while_on(ID, react.after(smart_zones::update).before(drive::motors)),
    )
    .add_systems(Update, wiring.before(editor::Edit))
    .add_systems(
        Update,
        client_controls
            .after(crate::battle::lifecycle)
            .before(crate::multiplayer::world::apply),
    );
}

// The host may use different settings. Prediction must preserve its zone commands
// for the local robot, even when the guest has both switches off.
fn client_controls(battle: Option<ResMut<Session>>, catalog: Option<Res<Catalog>>) {
    let (Some(mut battle), Some(catalog)) = (battle, catalog) else {
        return;
    };
    if battle.network
        && !battle.authority
        && let Some(slot) = battle.local_slot
        && let Some(robot) = battle.robots.iter_mut().find(|r| r.id as usize == slot + 1)
    {
        zone_bindings::prepare(robot, &catalog.zone_triggers);
    }
}

fn wiring(
    settings: Res<EngineSettings>,
    options: Res<Options>,
    mut editor: Option<ResMut<Editor>>,
) {
    let on = super::is_on(ID, &settings, &options);
    if let Some(editor) = &mut editor
        && editor.zone_wiring != on
    {
        editor.zone_wiring = on;
    }
}
#[allow(clippy::type_complexity)]
fn react(
    catalog: Res<Catalog>,
    mut garage: ResMut<Garage>,
    mut battle: Option<ResMut<Session>>,
    net: Option<Res<Multiplayer>>,
    poses: Query<&Transform, With<RobotBody>>,
    loose: Query<(&Transform, &Collider, &RigidBody, &RapierContextEntityLink), Without<RobotBody>>,
) {
    // A client shows what the host replicates; only the host decides.
    if battle.as_ref().is_some_and(|s| s.network && !s.authority) {
        return;
    }
    // Nobody else is in Test Robot. Loose obstacles stand in for opponents.
    let context = garage.context;
    let seen = occupied(&garage, &poses, |probe| {
        loose.iter().any(|(at, collider, kind, link)| {
            link.0 == context && *kind == RigidBody::Dynamic && probe.touches(collider, pose(at))
        })
    });
    set_occupied(&mut garage, &seen);
    zone_bindings::press(&mut garage, &catalog.zone_triggers);
    let Some(battle) = &mut battle else {
        return;
    };
    let net = net.as_deref().filter(|_| battle.network);
    let seen: Vec<_> = battle
        .robots
        .iter()
        .map(|robot| {
            (!computer_drives(net, robot.id)).then(|| {
                occupied(robot, &poses, |probe| {
                    opponent_inside(battle, robot, probe, &poses)
                })
            })
        })
        .collect();
    for (robot, seen) in battle.robots.iter_mut().zip(seen) {
        if let Some(seen) = seen {
            set_occupied(robot, &seen);
            zone_bindings::press(robot, &catalog.zone_triggers);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gameplay::device_tests::{SECOND, TARGET, duel, enter_zone, robot, run, striking},
        garage::tests::garage_with,
        plugins::tests::install,
        test_assets,
    };

    const HAMMER: &str = "AI/Team13/Bot2.bot";

    #[test]
    fn a_zone_can_be_wired_only_while_the_plugin_is_on() {
        let mut app = App::new();
        app.init_resource::<Editor>();
        install(&mut app, ID, true);
        let mut wired = |on: bool| {
            let mut settings = app.world_mut().resource_mut::<EngineSettings>();
            settings.plugins = on.then(|| ID.to_string()).into_iter().collect();
            app.update();
            app.world().resource::<Editor>().zone_wiring
        };
        assert_eq!([true, false, true].map(&mut wired), [true, false, true]);
        assert!(
            !Editor::default().zone_wiring,
            "the original has no such thing"
        );
    }

    #[test]
    #[ignore = "requires original robots and garage (RA2_GAME_DIR)"]
    fn the_hammer_of_a_player_strikes_only_while_an_opponent_is_in_its_zone() {
        let mut app = duel(test_assets::robot(HAMMER), test_assets::robot(TARGET), 5.);
        install(&mut app, ID, true);
        enter_zone(&mut app, false);
        run(&mut app, SECOND);
        assert!(!robot(&app, 0).zones[0].occupied && !striking(&app));
        let mut strikes = 0;
        let mut seen = 0;
        let mut active = false;
        for _ in 0..10 * SECOND {
            enter_zone(&mut app, true);
            app.update();
            strikes += usize::from(striking(&app) && !active);
            active = striking(&app);
            seen += usize::from(robot(&app, 0).zones[0].occupied);
        }
        // Each blow makes the robot hop, which lifts the zone off the opponent for a moment.
        assert!(seen > 5 * SECOND, "in the zone for {seen} of 1200 steps");
        assert!(strikes >= 2, "it must fire again after returning");
        enter_zone(&mut app, false);
        app.update();
        let r = robot(&app, 0);
        assert!(!r.zones[0].occupied && r.automatic.is_empty());
        // Switched off, the opponent can sit in the zone.
        app.world_mut()
            .resource_mut::<crate::settings::EngineSettings>()
            .plugins
            .clear();
        run(&mut app, 8 * SECOND);
        for _ in 0..3 * SECOND {
            enter_zone(&mut app, true);
            app.update();
            assert!(!robot(&app, 0).zones[0].occupied && !striking(&app));
        }
    }

    #[test]
    #[ignore = "requires original robots and garage (RA2_GAME_DIR)"]
    fn a_zone_in_test_robot_reacts_to_a_loose_obstacle_but_not_to_walls_or_itself() {
        for enabled in [true, false] {
            let mut app = garage_with(test_assets::robot(HAMMER));
            install(&mut app, ID, enabled);
            run(&mut app, SECOND);
            let occupied = |app: &App| app.world().resource::<Garage>().zones[0].occupied;
            assert!(!occupied(&app));
            let (context, at) = {
                let g = app.world().resource::<Garage>();
                let body = app.world().get::<Transform>(g.bodies[0]).unwrap();
                (g.context, body.transform_point(g.zones[0].center()))
            };
            let obstacle = |app: &mut App, kind| {
                app.world_mut()
                    .spawn((
                        kind,
                        Collider::cuboid(0.1, 0.1, 0.1),
                        Transform::from_translation(at),
                        Velocity::zero(),
                        RapierContextEntityLink(context),
                    ))
                    .id()
            };
            let fixed = obstacle(&mut app, RigidBody::Fixed);
            app.update();
            assert!(!occupied(&app));
            app.world_mut().despawn(fixed);
            obstacle(&mut app, RigidBody::Dynamic);
            app.update();
            assert_eq!(occupied(&app), enabled);
            let garage = app.world().resource::<Garage>();
            let struck = garage.states.iter().any(|s| s.burst_time > 0.);
            assert_eq!(struck, enabled);
            let mut garage = app.world_mut().resource_mut::<Garage>();
            let zone = garage.zones[0].component;
            garage.damage.health.parts[zone].current = 0.;
            app.update();
            assert!(!occupied(&app), "a lost zone still reacts");
        }
    }
}
