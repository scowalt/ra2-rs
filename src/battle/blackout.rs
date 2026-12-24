//! Black over the arena, under the HUD: the introduction opens with a fade from black.
use super::*;

#[derive(Component)]
pub(crate) struct Black;

/// Opacity of the black in this frame, set anew by `measure`. A system that runs between `measure`
/// and `paint` can darken the scene further.
#[derive(Resource, Default)]
pub(crate) struct Darkness(pub f32);

pub(crate) fn measure(session: Res<Session>, mut darkness: ResMut<Darkness>) {
    darkness.0 = match session.phase {
        Phase::Introduction(age) => session.presentation.blackout(age),
        _ => 0.,
    };
}

pub(super) fn setup(
    mut commands: Commands,
    camera: Single<Entity, With<crate::frontend::MenuCamera>>,
) {
    commands.spawn((
        Black,
        UiTargetCamera(*camera),
        // The original HUD draws at 16 and 17.
        GlobalZIndex(15),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            display: Display::None,
            ..default()
        },
        BackgroundColor(Color::BLACK),
        bevy::picking::Pickable::IGNORE,
    ));
}

pub(crate) fn paint(
    session: Res<Session>,
    darkness: Res<Darkness>,
    cameras: Query<&Camera, With<MatchCamera>>,
    mut black: Query<(&mut Node, &mut BackgroundColor), With<Black>>,
) {
    let shown = cameras.get(session.camera).is_ok_and(|c| c.is_active);
    let alpha = if shown { darkness.0 } else { 0. };
    for (mut node, mut color) in &mut black {
        let display = if alpha > 0. {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        color.set_if_neq(BackgroundColor(Color::BLACK.with_alpha(alpha)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_opening_of_the_introduction_is_dark() {
        let mut app = App::new();
        app.insert_resource(Session {
            presentation: crate::content::introduction::Timeline {
                duration: 20.,
                black: 0.25,
                ..default()
            },
            ..default()
        })
        .init_resource::<Darkness>()
        .add_systems(Update, measure);
        for (phase, black) in [
            (Phase::Introduction(0.), 1.),
            (Phase::Introduction(0.125), 0.5),
            (Phase::Introduction(10.), 0.),
            (Phase::Introduction(20.), 0.),
            (Phase::Countdown(3.), 0.),
            (Phase::Playing, 0.),
            (Phase::Finished(None), 0.),
        ] {
            app.world_mut().resource_mut::<Session>().phase = phase.clone();
            app.update();
            assert_eq!(app.world().resource::<Darkness>().0, black, "{phase:?}");
        }
    }
}
