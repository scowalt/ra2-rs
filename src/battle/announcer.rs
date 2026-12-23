//! The announcer has one voice: introduction, match and competition-event lines never overlap.
use super::*;
use bevy::audio::Volume;
use std::collections::VecDeque;

/// What a line belongs to. It is cut off when the player moves on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scene {
    Introduction,
    Arena,
    Bracket,
}
impl Scene {
    fn current(page: Page, phase: &Phase) -> Option<Self> {
        match page {
            Page::Event => Some(Self::Bracket),
            Page::Match | Page::Results if matches!(phase, Phase::Introduction(_)) => {
                Some(Self::Introduction)
            }
            Page::Match | Page::Results => Some(Self::Arena),
            _ => None,
        }
    }
}
struct Line {
    scene: Scene,
    path: String,
}
impl Line {
    /// Remarks on the action give way to announcements and are not worth hearing late.
    fn remark(&self) -> bool {
        self.scene == Scene::Arena && self.path.to_ascii_lowercase().contains("/misc_")
    }
}
#[derive(Resource, Default)]
pub(crate) struct Announcer {
    speaking: Option<Line>,
    queue: VecDeque<Line>,
    interrupted: bool,
}
#[derive(Debug, Default, PartialEq)]
struct Cue {
    stop: bool,
    start: Option<String>,
}
impl Announcer {
    /// Announcements queue up and cut a remark short. A remark waits for announcements but is
    /// dropped when it would follow another remark.
    pub fn say(&mut self, scene: Scene, path: String) {
        let line = Line { scene, path };
        if line.remark() {
            let another = match self.speaking.as_ref() {
                Some(speaking) if !self.interrupted => speaking.remark(),
                _ => false,
            };
            if !another && !self.queue.iter().any(Line::remark) {
                self.queue.push_back(line);
            }
            return;
        }
        self.interrupted |= self.speaking.as_ref().is_some_and(Line::remark);
        self.queue.retain(|l| !l.remark());
        self.queue.push_back(line);
    }
    /// Once per frame. `finished`: no voice is sounding any more.
    fn advance(&mut self, scene: Option<Scene>, finished: bool) -> Cue {
        if finished {
            self.speaking = None;
        }
        self.queue.retain(|l| Some(l.scene) == scene);
        let stop = self
            .speaking
            .take_if(|l| self.interrupted || Some(l.scene) != scene)
            .is_some();
        self.interrupted = false;
        let mut start = None;
        if self.speaking.is_none()
            && let Some(line) = self.queue.pop_front()
        {
            start = Some(line.path.clone());
            self.speaking = Some(line);
        }
        Cue { stop, start }
    }
}

#[derive(Component)]
pub(super) struct Voice;
#[allow(clippy::too_many_arguments)]
pub(super) fn speak(
    mut commands: Commands,
    mut announcer: ResMut<Announcer>,
    mut bank: ResMut<audio::Bank>,
    mut assets: ResMut<Assets<crate::ui_sound::Pcm>>,
    catalog: Res<crate::editor::catalog::Catalog>,
    mut voices: Query<(Entity, Option<&mut AudioSink>), With<Voice>>,
    session: Res<Session>,
    nav: Res<Navigation>,
    levels: Res<crate::frontend::AudioLevels>,
) {
    let volume = Volume::Linear(audio::VOICE_VOLUME * levels.game);
    let cue = announcer.advance(Scene::current(nav.page, &session.phase), voices.is_empty());
    for (entity, sink) in &mut voices {
        if cue.stop {
            commands.entity(entity).despawn();
        } else if levels.is_changed()
            && let Some(mut sink) = sink
        {
            sink.set_volume(volume);
        }
    }
    if let Some(path) = cue.start
        && let Some(handle) = bank.get(&path, &catalog, &mut assets)
    {
        debug!("Announcer: {path}");
        commands.spawn((
            Voice,
            AudioPlayer(handle),
            PlaybackSettings {
                volume,
                ..PlaybackSettings::DESPAWN
            },
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ARENA: Option<Scene> = Some(Scene::Arena);

    fn line(name: &str) -> String {
        format!("Sounds/announcers/{name}.wav")
    }
    fn started(name: &str) -> Cue {
        Cue {
            stop: false,
            start: Some(line(name)),
        }
    }

    #[test]
    fn announcements_wait_for_each_other() {
        let mut announcer = Announcer::default();
        let intro = Some(Scene::Introduction);
        announcer.say(Scene::Introduction, line("Hazard_SawsSpikes"));
        announcer.say(Scene::Introduction, line("Misc_CrowdOnEdge"));
        assert_eq!(announcer.advance(intro, true), started("Hazard_SawsSpikes"));
        assert_eq!(announcer.advance(intro, false), Cue::default());
        assert_eq!(announcer.advance(intro, true), started("Misc_CrowdOnEdge"));
        assert_eq!(announcer.advance(intro, true), Cue::default());
    }

    #[test]
    fn a_remark_never_interrupts_or_piles_up() {
        let mut announcer = Announcer::default();
        announcer.say(Scene::Arena, line("Misc_BotPancakesAnyone"));
        assert_eq!(
            announcer.advance(ARENA, true),
            started("Misc_BotPancakesAnyone")
        );
        announcer.say(Scene::Arena, line("Misc_HopeBodyShopIsOpen"));
        assert_eq!(announcer.advance(ARENA, false), Cue::default());
        assert_eq!(announcer.advance(ARENA, true), Cue::default());
    }

    #[test]
    fn the_end_of_the_match_cuts_a_remark_and_the_knockout_line_follows() {
        let mut announcer = Announcer::default();
        announcer.say(Scene::Arena, line("Misc_BotIsTakingBeating"));
        announcer.advance(ARENA, true);
        announcer.say(Scene::Arena, line("End_MatchIsOver"));
        announcer.say(Scene::Arena, line("Misc_BotSmashedLikePumpkin"));
        assert_eq!(
            announcer.advance(ARENA, false),
            Cue {
                stop: true,
                start: Some(line("End_MatchIsOver"))
            }
        );
        assert_eq!(announcer.advance(ARENA, false), Cue::default());
        assert_eq!(
            announcer.advance(ARENA, true),
            started("Misc_BotSmashedLikePumpkin")
        );
    }

    #[test]
    fn moving_on_silences_the_lines_of_the_place_left_behind() {
        let mut announcer = Announcer::default();
        announcer.say(Scene::Bracket, line("Event_Round1"));
        announcer.say(Scene::Bracket, line("Event_HeadToRound2"));
        assert_eq!(
            announcer.advance(Some(Scene::Bracket), true),
            started("Event_Round1")
        );
        announcer.say(Scene::Introduction, line("Arena_CombatZone"));
        assert_eq!(
            announcer.advance(Some(Scene::Introduction), false),
            Cue {
                stop: true,
                start: Some(line("Arena_CombatZone"))
            }
        );
        // Skipping the introduction leads straight to "Ready".
        announcer.say(Scene::Arena, line("Ready_BotsAreReady"));
        assert_eq!(
            announcer.advance(ARENA, false),
            Cue {
                stop: true,
                start: Some(line("Ready_BotsAreReady"))
            }
        );
        assert_eq!(
            announcer.advance(None, false),
            Cue {
                stop: true,
                start: None
            }
        );
        assert_eq!(announcer.advance(None, true), Cue::default());
    }

    #[test]
    fn every_remark_is_installed_and_shorter_than_the_silence_it_needs() {
        use arena_core::commentary::{LONGEST_LINE, Moment};
        use bevy::audio::{Decodable, Source};
        let root = crate::test_assets::game_dir();
        if !root.exists() {
            return;
        }
        for name in Moment::ALL.iter().flat_map(|m| m.lines()) {
            let bytes = std::fs::read(root.join(line(name))).expect(name);
            let pcm = crate::ui_sound::Pcm::decode(&bytes).expect(name);
            let length = pcm.decoder().total_duration().unwrap().as_secs_f32();
            assert!(length < LONGEST_LINE, "{name}: {length}");
        }
    }
}
