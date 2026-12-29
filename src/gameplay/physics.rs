//! Keep the order of a match's robot and arena contacts independent of lighting.
use bevy::{ecs::schedule::ScheduleLabel, prelude::*};
use bevy_rapier3d::{plugin::systems, prelude::*};

/// A robot in a match, not the workshop robot or its persistent garage.
#[derive(Component, Clone, Copy)]
pub(crate) struct MatchPart;

pub(crate) fn plugin(schedule: impl ScheduleLabel) -> impl Plugin {
    let schedule = schedule.intern();
    move |app: &mut App| {
        app.add_plugins(RapierPhysicsPlugin::<NoUserData>::default().in_schedule(schedule))
            .add_systems(
                schedule,
                register_robots
                    .in_set(PhysicsSet::SyncBackend)
                    .after(systems::init_soft_body_clusters)
                    .before(systems::init_colliders),
            );
    }
}

/// A rematch or rewind must not inherit the last simulation's free handle list.
pub(crate) fn empty_world(simulation: RapierContextSimulation) -> impl Bundle {
    (
        simulation,
        RapierRigidBodySet::default(),
        RapierContextColliders::default(),
        RapierContextJoints::default(),
        SimulationToRenderTime::default(),
    )
}

// Rapier puts the lower handle first in a pair. Register the robots before
// the arena so a mesh material cannot reverse the wheel/triangle query.
// The lens keeps the matched archetypes. Rapier's normal pass skips the
// colliders that now have handles, including on a prediction rewind.
fn register_robots(
    commands: Commands,
    config: Query<&RapierConfiguration>,
    contexts: Query<(&mut RapierRigidBodySet, &mut RapierContextColliders)>,
    links: systems::RapierContextLinkResolver,
    mut parts: Query<
        (systems::ColliderComponents, Option<&GlobalTransform>),
        (
            With<MatchPart>,
            Without<RapierColliderHandle>,
            Without<DeformableColliderError>,
        ),
    >,
    masses: Query<&mut ReadMassProperties>,
    parents: Query<&ChildOf>,
    transforms: Query<&Transform>,
    deformables: Query<&DeformableCollider>,
) {
    if parts.is_empty() {
        return;
    }
    systems::init_colliders(
        commands,
        config,
        contexts,
        links,
        parts.transmute_lens_filtered().query(),
        masses,
        parents,
        transforms,
        deformables,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_parts_register_before_scenery_in_either_spawn_order() {
        for robot_first in [false, true] {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, TransformPlugin, plugin(Update)));
            let world = app.world_mut();
            let context = world
                .spawn((
                    arena_runtime::physics::simulation(),
                    RapierConfiguration::new(1.),
                ))
                .id();
            let part = |world: &mut World, robot| {
                let mut e = world.spawn((
                    RapierContextEntityLink(context),
                    if robot {
                        RigidBody::Dynamic
                    } else {
                        RigidBody::Fixed
                    },
                    Transform::default(),
                    Collider::ball(0.5),
                ));
                if robot {
                    e.insert(MatchPart);
                }
                e.id()
            };
            // On a rematch the scenery's archetype is already in Rapier's query.
            let scenery = part(world, false);
            app.update();
            let world = app.world_mut();
            let mut session = crate::battle::Session {
                context,
                environment: vec![scenery],
                ..default()
            };
            crate::battle::clear(&mut session, &mut world.commands());
            world.flush();
            let a = part(world, robot_first);
            let b = part(world, !robot_first);
            let (robot, floor) = if robot_first { (a, b) } else { (b, a) };
            for _ in 0..2 {
                app.update();
                let world = app.world();
                let handle = |e| {
                    world
                        .get::<RapierColliderHandle>(e)
                        .unwrap()
                        .0
                        .into_raw_parts()
                };
                assert_eq!(handle(robot), (0, 0));
                assert_eq!(handle(floor), (1, 0));
                assert_eq!(
                    world
                        .get::<RapierContextColliders>(context)
                        .unwrap()
                        .colliders
                        .len(),
                    2
                );
            }
        }
    }
}
