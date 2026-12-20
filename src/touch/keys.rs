//! Physical keys used by the desktop controls, indexed by USB HID keyboard usage on iPad.
use bevy::{
    input::{
        ButtonState,
        keyboard::{Key, KeyboardInput, NativeKey},
    },
    prelude::{Entity, KeyCode},
};

const KEYS: &[(isize, KeyCode)] = &[
    (4, KeyCode::KeyA),
    (5, KeyCode::KeyB),
    (6, KeyCode::KeyC),
    (7, KeyCode::KeyD),
    (8, KeyCode::KeyE),
    (9, KeyCode::KeyF),
    (10, KeyCode::KeyG),
    (11, KeyCode::KeyH),
    (12, KeyCode::KeyI),
    (13, KeyCode::KeyJ),
    (14, KeyCode::KeyK),
    (15, KeyCode::KeyL),
    (16, KeyCode::KeyM),
    (17, KeyCode::KeyN),
    (18, KeyCode::KeyO),
    (19, KeyCode::KeyP),
    (20, KeyCode::KeyQ),
    (21, KeyCode::KeyR),
    (22, KeyCode::KeyS),
    (23, KeyCode::KeyT),
    (24, KeyCode::KeyU),
    (25, KeyCode::KeyV),
    (26, KeyCode::KeyW),
    (27, KeyCode::KeyX),
    (28, KeyCode::KeyY),
    (29, KeyCode::KeyZ),
    (30, KeyCode::Digit1),
    (31, KeyCode::Digit2),
    (32, KeyCode::Digit3),
    (33, KeyCode::Digit4),
    (34, KeyCode::Digit5),
    (35, KeyCode::Digit6),
    (36, KeyCode::Digit7),
    (37, KeyCode::Digit8),
    (38, KeyCode::Digit9),
    (39, KeyCode::Digit0),
    (40, KeyCode::Enter),
    (41, KeyCode::Escape),
    (42, KeyCode::Backspace),
    (43, KeyCode::Tab),
    (44, KeyCode::Space),
    (45, KeyCode::Minus),
    (46, KeyCode::Equal),
    (47, KeyCode::BracketLeft),
    (48, KeyCode::BracketRight),
    (49, KeyCode::Backslash),
    (51, KeyCode::Semicolon),
    (52, KeyCode::Quote),
    (53, KeyCode::Backquote),
    (54, KeyCode::Comma),
    (55, KeyCode::Period),
    (56, KeyCode::Slash),
    (58, KeyCode::F1),
    (59, KeyCode::F2),
    (60, KeyCode::F3),
    (61, KeyCode::F4),
    (62, KeyCode::F5),
    (63, KeyCode::F6),
    (64, KeyCode::F7),
    (65, KeyCode::F8),
    (66, KeyCode::F9),
    (67, KeyCode::F10),
    (68, KeyCode::F11),
    (69, KeyCode::F12),
    (73, KeyCode::Insert),
    (74, KeyCode::Home),
    (75, KeyCode::PageUp),
    (76, KeyCode::Delete),
    (77, KeyCode::End),
    (78, KeyCode::PageDown),
    (79, KeyCode::ArrowRight),
    (80, KeyCode::ArrowLeft),
    (81, KeyCode::ArrowDown),
    (82, KeyCode::ArrowUp),
    (88, KeyCode::NumpadEnter),
    (224, KeyCode::ControlLeft),
    (225, KeyCode::ShiftLeft),
    (226, KeyCode::AltLeft),
    (227, KeyCode::SuperLeft),
    (228, KeyCode::ControlRight),
    (229, KeyCode::ShiftRight),
    (230, KeyCode::AltRight),
    (231, KeyCode::SuperRight),
];

#[cfg(any(target_os = "ios", test))]
pub fn key_for_usage(usage: isize) -> Option<KeyCode> {
    KEYS.iter()
        .find(|(id, _)| *id == usage)
        .map(|&(_, key)| key)
}

pub fn event(window: Entity, key_code: KeyCode, down: bool) -> KeyboardInput {
    KeyboardInput {
        key_code,
        logical_key: Key::Unidentified(NativeKey::Unidentified),
        state: if down {
            ButtonState::Pressed
        } else {
            ButtonState::Released
        },
        text: None,
        repeat: false,
        window,
    }
}

/// Text input has no physical key. UIKit delivers backspace separately from inserted text.
#[cfg(any(target_os = "ios", test))]
pub fn text_events(window: Entity, text: Option<String>) -> [KeyboardInput; 2] {
    use bevy::input::keyboard::NativeKeyCode;
    let key = match text.as_deref() {
        None => KeyCode::Backspace,
        Some("\n" | "\r") => KeyCode::Enter,
        Some("\t") => KeyCode::Tab,
        Some(_) => KeyCode::Unidentified(NativeKeyCode::Unidentified),
    };
    let mut press = event(window, key, true);
    if matches!(key, KeyCode::Unidentified(_)) {
        press.text = text.map(Into::into);
    }
    [press, event(window, key, false)]
}

/// The key whose native (DirectInput) code is `code`.
pub fn key_for(code: i32) -> Option<KeyCode> {
    KEYS.iter()
        .map(|&(_, key)| key)
        .find(|k| crate::editor::controls::dik(*k) == Some(code))
}

/// Short caption for a key, e.g. `W`, `Up`, `F5`.
pub fn caption(key: KeyCode) -> String {
    let name = format!("{key:?}");
    let short = name
        .strip_prefix("Key")
        .or_else(|| name.strip_prefix("Digit"))
        .or_else(|| name.strip_prefix("Arrow"))
        .unwrap_or(&name);
    short.chars().take(5).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::touch::Surface;
    use bevy::{input::InputPlugin, prelude::*};

    #[test]
    fn hardware_chords_hold_and_release_through_bevy() {
        let mut app = App::new();
        app.add_plugins(InputPlugin);
        let window = app.world_mut().spawn(Window::default()).id();
        let mut surface = Surface::default();
        let mut frame = |usages: &[isize]| {
            let hardware = usages.iter().copied().filter_map(key_for_usage);
            for (key, down) in surface.key_changes(hardware) {
                app.world_mut().write_message(event(window, key, down));
            }
            app.update();
            app.world().resource::<ButtonInput<KeyCode>>().clone()
        };
        let keys = frame(&[26, 44, 79]);
        assert!(keys.all_pressed([KeyCode::KeyW, KeyCode::Space, KeyCode::ArrowRight]));
        let keys = frame(&[26]);
        assert!(keys.pressed(KeyCode::KeyW));
        assert!(!keys.just_pressed(KeyCode::KeyW));
        assert!(keys.just_released(KeyCode::Space));
        let keys = frame(&[224, 22]);
        assert!(keys.just_released(KeyCode::KeyW));
        assert!(keys.all_pressed([KeyCode::ControlLeft, KeyCode::KeyS]));
        let keys = frame(&[]);
        assert_eq!(keys.get_pressed().count(), 0);
        assert!(frame(&[41]).just_pressed(KeyCode::Escape));
    }

    #[test]
    fn presses_do_not_synthesize_text() {
        assert!(
            event(Entity::PLACEHOLDER, KeyCode::KeyA, true)
                .text
                .is_none()
        );
        assert_eq!(key_for_usage(42), Some(KeyCode::Backspace));
        assert_eq!(key_for_usage(0), None);
    }

    #[test]
    fn insert_text_and_soft_keys_are_delivered_once() {
        let input = |s: &str| text_events(Entity::PLACEHOLDER, Some(s.into()));
        let [down, up] = input("é");
        assert_eq!(down.text.as_deref(), Some("é"));
        assert!(up.text.is_none());
        assert_eq!(input("\n")[0].key_code, KeyCode::Enter);
        assert_eq!(input("\t")[0].key_code, KeyCode::Tab);
        let [down, up] = text_events(Entity::PLACEHOLDER, None);
        assert_eq!(down.key_code, KeyCode::Backspace);
        assert_eq!(up.state, ButtonState::Released);
    }
}
