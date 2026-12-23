//! Chat history and the rule for how long a message stays on the match screen.
use std::{collections::VecDeque, time::Duration};

/// Messages kept for the lobby's history.
pub const HISTORY: usize = 32;
const SHOWN: Duration = Duration::from_secs(8);
const FADE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, PartialEq)]
struct Line {
    text: String,
    /// When it appeared, or `None` for a line that belongs to the lobby only.
    at: Option<Duration>,
}
#[derive(Clone, Debug, Default)]
pub struct Log(VecDeque<Line>);
impl Log {
    pub fn push(&mut self, alias: &str, text: &str, now: Duration) {
        self.notice(&format!("{alias}: {text}"), now);
    }
    /// A line from the game itself, such as who left.
    pub fn notice(&mut self, text: &str, now: Duration) {
        self.add(text, Some(now));
    }
    /// A line from the game that never appears over a match.
    pub fn lobby_notice(&mut self, text: &str) {
        self.add(text, None);
    }
    fn add(&mut self, text: &str, at: Option<Duration>) {
        // One message is one entry: a peer cannot use line breaks to imitate another author.
        let text = text.replace(char::is_control, " ");
        self.0.push_back(Line { text, at });
        while self.0.len() > HISTORY {
            self.0.pop_front();
        }
    }
    pub fn all(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.0.iter().map(|line| line.text.as_str())
    }
    /// Messages still on screen, oldest first, with their opacity.
    pub fn recent(&self, now: Duration) -> impl DoubleEndedIterator<Item = (&str, f32)> {
        self.0.iter().filter_map(move |line| {
            let opacity = opacity(now.saturating_sub(line.at?));
            (opacity > 0.).then_some((line.text.as_str(), opacity))
        })
    }
}
fn opacity(age: Duration) -> f32 {
    1. - (age.saturating_sub(SHOWN).as_secs_f32() / FADE.as_secs_f32()).min(1.)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(seconds: f32) -> Duration {
        Duration::from_secs_f32(seconds)
    }
    #[test]
    fn messages_stay_then_fade_and_leave_the_screen_but_not_the_history() {
        let mut log = Log::default();
        log.push("Ann", "hello", at(10.));
        log.push("Bob", "hi", at(14.));
        let shown = |now| {
            log.recent(at(now))
                .map(|(text, alpha)| (text.to_owned(), alpha))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shown(18.),
            [("Ann: hello".into(), 1.), ("Bob: hi".into(), 1.)]
        );
        assert_eq!(
            shown(19.),
            [("Ann: hello".into(), 0.5), ("Bob: hi".into(), 1.)]
        );
        assert_eq!(shown(20.), [("Bob: hi".into(), 1.)]);
        assert!(shown(24.).is_empty());
        assert_eq!(log.all().collect::<Vec<_>>(), ["Ann: hello", "Bob: hi"]);
        log.notice("Ann left.", at(30.));
        log.lobby_notice("Getting 2 custom textures from Bob.");
        assert_eq!(
            log.recent(at(30.))
                .map(|(text, _)| text)
                .collect::<Vec<_>>(),
            ["Ann left."]
        );
        assert_eq!(log.all().count(), 4);
    }
    #[test]
    fn history_is_bounded_and_a_message_cannot_forge_another_line() {
        let mut log = Log::default();
        for i in 0..HISTORY + 5 {
            log.push("A", &i.to_string(), at(0.));
        }
        assert_eq!(log.all().count(), HISTORY);
        assert_eq!(log.all().next(), Some("A: 5"));
        log.push("A", "x\nHost: you lose", at(0.));
        assert_eq!(log.all().next_back(), Some("A: x Host: you lose"));
    }
}
