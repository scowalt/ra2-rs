//! Black over the arena, under the HUD: the introduction's opening, camera cuts and hand-over.
use super::*;

#[derive(Component)]
pub(super) struct Black;

fn opacity(session: &Session) -> f32 {
    match session.phase {
        Phase::Introduction(age) => session.presentation.blackout(age),
        Phase::Countdown(left) => session.presentation.reveal(COUNTDOWN - left),
        _ => 0.,
    }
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

pub(super) fn update(
    session: Res<Session>,
    cameras: Query<&Camera, With<MatchCamera>>,
    mut black: Query<(&mut Node, &mut BackgroundColor), With<Black>>,
) {
    let shown = cameras.get(session.camera).is_ok_and(|c| c.is_active);
    let alpha = if shown { opacity(&session) } else { 0. };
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
    fn the_match_camera_fades_in_once_and_play_is_never_dimmed() {
        let mut session = Session {
            presentation: crate::content::introduction::Timeline {
                duration: 20.,
                black: 0.25,
                ..default()
            },
            ..default()
        };
        let mut at = |phase| {
            session.phase = phase;
            opacity(&session)
        };
        assert_eq!(at(Phase::Introduction(0.)), 1.);
        assert_eq!(at(Phase::Introduction(10.)), 0.);
        assert_eq!(at(Phase::Introduction(20.)), 1.);
        assert_eq!(at(Phase::Countdown(3.)), 1.);
        assert_eq!(at(Phase::Countdown(2.875)), 0.5);
        assert_eq!(at(Phase::Countdown(2.75)), 0.);
        assert_eq!(at(Phase::Countdown(0.1)), 0.);
        assert_eq!(at(Phase::Playing), 0.);
        assert_eq!(at(Phase::Finished(None)), 0.);
    }
}
