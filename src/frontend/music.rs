//! The original menu, Team HQ and workshop tracks, one at a time. No external player or original
//! executable.
use super::{Navigation, Page, art::MenuAssets};
use crate::{Options, frontend::AudioLevels};
use bevy::{
    audio::{AudioSinkPlayback, Volume},
    prelude::*,
};

#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Track {
    Menu,
    TeamHQ,
    Workshop,
}
impl Track {
    /// The music of a page. Settings keeps the music of the page it was opened from; a match has
    /// its own sound.
    fn playing(nav: &Navigation) -> Option<Self> {
        let page = if nav.page == Page::Settings {
            nav.back
        } else {
            nav.page
        };
        match page {
            Page::Main | Page::Settings | Page::Exhibition | Page::Multiplayer => Some(Self::Menu),
            Page::TeamSelect | Page::TeamHQ | Page::Event => Some(Self::TeamHQ),
            Page::Workshop => Some(Self::Workshop),
            Page::Match | Page::Results | Page::Pause => None,
        }
    }
}

pub fn setup(
    mut commands: Commands,
    mut audio: ResMut<Assets<AudioSource>>,
    assets: Res<MenuAssets>,
    options: Res<Options>,
    levels: Res<AudioLevels>,
    nav: Res<Navigation>,
) {
    for (relative, track) in [
        (assets.theme.music.as_str(), Track::Menu),
        ("Music/Team HQ/Robot Tribal Dance.mp3", Track::TeamHQ),
        (
            "Music/Workshop/Deep inside the Bot Lab.mp3",
            Track::Workshop,
        ),
    ] {
        let path = options.game_dir.join(relative);
        match std::fs::read(&path) {
            Ok(bytes) => {
                let handle = audio.add(AudioSource {
                    bytes: bytes.into(),
                });
                commands.spawn((
                    track,
                    AudioPlayer::new(handle),
                    PlaybackSettings {
                        paused: Track::playing(&nav) != Some(track),
                        volume: Volume::Linear(levels.music),
                        ..PlaybackSettings::LOOP
                    },
                ));
                info!("UI music: {}", path.display());
            }
            Err(e) => warn!("Cannot load UI music {}: {e}", path.display()),
        }
    }
}

pub fn synchronize(
    nav: Res<Navigation>,
    levels: Res<AudioLevels>,
    mut sinks: Query<(&mut AudioSink, &Track)>,
) {
    let current = Track::playing(&nav);
    for (mut sink, track) in &mut sinks {
        let playing = current == Some(*track);
        sink.set_volume(Volume::Linear(levels.music));
        if playing && sink.is_paused() {
            sink.play();
        }
        if !playing && !sink.is_paused() {
            sink.pause();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(page: Page, back: Page) -> Option<Track> {
        Track::playing(&Navigation { page, back })
    }

    #[test]
    fn a_visit_to_team_hq_changes_the_music_page_by_page() {
        let visit = [
            (Page::Main, Some(Track::Menu)),
            (Page::TeamSelect, Some(Track::TeamHQ)),
            (Page::TeamHQ, Some(Track::TeamHQ)),
            (Page::Workshop, Some(Track::Workshop)),
            (Page::TeamHQ, Some(Track::TeamHQ)),
            (Page::Event, Some(Track::TeamHQ)),
            (Page::Match, None),
            (Page::Pause, None),
            (Page::Results, None),
            (Page::Event, Some(Track::TeamHQ)),
            (Page::Main, Some(Track::Menu)),
            (Page::Exhibition, Some(Track::Menu)),
            (Page::Multiplayer, Some(Track::Menu)),
        ];
        for (page, track) in visit {
            assert_eq!(heard(page, Page::Main), track, "{page:?}");
        }
    }

    #[test]
    fn settings_keep_the_music_of_the_page_behind_them() {
        for (page, track) in [
            (Page::Main, Some(Track::Menu)),
            (Page::TeamSelect, Some(Track::TeamHQ)),
            (Page::TeamHQ, Some(Track::TeamHQ)),
            (Page::Event, Some(Track::TeamHQ)),
            (Page::Workshop, Some(Track::Workshop)),
            (Page::Match, None),
            (Page::Pause, None),
            (Page::Results, None),
        ] {
            assert_eq!(heard(Page::Settings, page), track, "{page:?}");
        }
    }
}
