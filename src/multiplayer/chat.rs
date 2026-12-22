//! In-match chat: what the player is typing, and which keys may still reach the robot.
use arena_core::chat::Log;
use bevy::prelude::*;
use ra2_formats::giff::BitmapFont;
use std::{borrow::Cow, collections::HashSet};

/// The text field of `common/gamewindow.gib`. Chat is open exactly while it has focus.
pub(crate) const FIELD: &str = "chat entry";
/// Opens the chat. British keyboards report their backslash as the second code.
pub(crate) const OPEN: [KeyCode; 2] = [KeyCode::Backslash, KeyCode::IntlBackslash];

enum Keys {
    /// Every key goes into the message.
    Typing,
    /// Keys still down from typing stay away from the robot until they are released.
    Driving { stale: HashSet<KeyCode> },
}
pub(crate) struct Chat {
    pub log: Log,
    pub draft: String,
    keys: Keys,
}
impl Default for Chat {
    fn default() -> Self {
        Self {
            log: Log::default(),
            draft: String::new(),
            keys: Keys::Driving {
                stale: HashSet::new(),
            },
        }
    }
}
impl Chat {
    pub fn typing(&self) -> bool {
        matches!(self.keys, Keys::Typing)
    }
    /// Called once per frame with the field's current focus.
    pub fn track(&mut self, focused: bool, keys: &ButtonInput<KeyCode>) {
        if focused != self.typing() {
            // Neither a message abandoned in the lobby nor one from the match comes back.
            self.draft.clear();
        }
        if focused {
            self.keys = Keys::Typing;
            return;
        }
        match &mut self.keys {
            Keys::Typing => {
                self.keys = Keys::Driving {
                    // A quick tap is already up again, but still counts as just pressed.
                    stale: keys
                        .get_pressed()
                        .chain(keys.get_just_pressed())
                        .copied()
                        .collect(),
                };
            }
            Keys::Driving { stale } => stale.retain(|key| keys.pressed(*key)),
        }
    }
    /// The keyboard as the robot sees it.
    pub fn driving<'a>(&self, keys: &'a ButtonInput<KeyCode>) -> Cow<'a, ButtonInput<KeyCode>> {
        match &self.keys {
            Keys::Typing => Cow::Owned(ButtonInput::default()),
            Keys::Driving { stale } if stale.is_empty() => Cow::Borrowed(keys),
            Keys::Driving { stale } => {
                let mut keys = keys.clone();
                for key in stale {
                    keys.reset(*key);
                }
                Cow::Owned(keys)
            }
        }
    }
}

/// Rich text for a display box of `size`: as many of the newest lines as fit, oldest on top.
pub(crate) fn display<'a>(
    font: &BitmapFont,
    size: Vec2,
    messages: impl DoubleEndedIterator<Item = (&'a str, f32)>,
) -> String {
    let rows = (size.y / font.line_height.max(1) as f32) as usize;
    let mut lines = Vec::new();
    for (text, opacity) in messages.rev() {
        for line in wrap(font, text, size.x).into_iter().rev() {
            if lines.len() == rows {
                break;
            }
            let open = format!("<text font fg_mcn14 color 1 1 1 {opacity}>");
            // The display box reads both of these as markup. Splitting them keeps them literal.
            let line = line
                .replace("</text", &format!("<</text>{open}/text"))
                .replace("\\n", &format!("\\</text>{open}n"));
            lines.push(format!("{open}{line}</text>"));
        }
    }
    lines.reverse();
    lines.join("\n")
}
/// Breaks at spaces, and inside a word only when the word alone is wider than the box.
fn wrap(font: &BitmapFont, text: &str, width: f32) -> Vec<String> {
    let mut lines = vec![String::new()];
    let mut used = 0.;
    for word in text.split_inclusive(' ') {
        let solid = word.trim_end();
        if used > 0. && used + font.measure(solid) > width {
            lines.push(String::new());
            used = 0.;
        }
        for ch in word.chars() {
            let advance = font.advance(ch);
            if used + advance > width && used > 0. && ch != ' ' {
                lines.push(String::new());
                used = 0.;
            }
            lines.last_mut().unwrap().push(ch);
            used += advance;
        }
    }
    for line in &mut lines {
        line.truncate(line.trim_end().len());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_formats::giff::Glyph;

    fn font() -> BitmapFont {
        let glyph = Glyph {
            uv: [0.; 4],
            advance: 10,
            left: 0,
            top: 0,
        };
        BitmapFont {
            line_height: 10,
            baseline: 0,
            ascent: 8,
            descent: 2,
            space: 10,
            width: 1,
            height: 1,
            rgba: vec![0; 4],
            glyphs: [('?', glyph)].into(),
        }
    }

    #[test]
    fn typed_keys_never_drive_even_when_held_past_the_end_of_the_message() {
        let mut chat = Chat::default();
        let mut keys = ButtonInput::default();
        keys.press(KeyCode::KeyW);
        chat.track(false, &keys);
        assert!(chat.driving(&keys).pressed(KeyCode::KeyW));
        chat.track(true, &keys);
        assert!(chat.typing() && !chat.driving(&keys).pressed(KeyCode::KeyW));
        // Enter sends the message and is still down on the next physics steps.
        keys.press(KeyCode::Enter);
        keys.press(KeyCode::ArrowLeft);
        keys.release(KeyCode::ArrowLeft);
        chat.track(false, &keys);
        assert!(!chat.driving(&keys).just_pressed(KeyCode::ArrowLeft));
        keys.press(KeyCode::KeyD);
        chat.track(false, &keys);
        let driving = chat.driving(&keys);
        assert!(!driving.any_pressed([KeyCode::Enter, KeyCode::KeyW]));
        assert!(driving.pressed(KeyCode::KeyD));
        keys.release(KeyCode::KeyW);
        chat.track(false, &keys);
        keys.press(KeyCode::KeyW);
        chat.track(false, &keys);
        assert!(chat.driving(&keys).pressed(KeyCode::KeyW));
    }

    #[test]
    fn newest_lines_fit_the_box_and_long_words_break() {
        let font = font();
        assert_eq!(wrap(&font, "ab cd efgh", 50.), ["ab cd", "efgh"]);
        assert_eq!(wrap(&font, "abcdefg", 30.), ["abc", "def", "g"]);
        let shown = display(
            &font,
            Vec2::new(50., 25.),
            [("one", 1.), ("two", 1.), ("three four", 0.5)].into_iter(),
        );
        assert!(!shown.contains("one") && !shown.contains("two"));
        assert!(shown.find("three").unwrap() < shown.find("four").unwrap());
        assert!(shown.contains("color 1 1 1 0.5"));
    }

    #[test]
    fn a_message_cannot_close_its_own_markup() {
        let shown = display(
            &font(),
            Vec2::new(500., 25.),
            [("a</text>b c:\\new", 1.)].into_iter(),
        );
        let mut literal = String::new();
        for part in shown.split("<text").skip(1) {
            let body = part.split_once('>').unwrap().1;
            let body = &body[..body.find("</text>").unwrap()];
            assert!(!body.contains("\\n"));
            literal.push_str(body);
        }
        assert_eq!(literal, "a</text>b c:\\new");
    }
}
