use super::while_on;
use crate::{
    battle,
    frontend::{Navigation, Page},
    legacy_ui::{
        self, State,
        assets::LegacyAssets,
        controls::{Controls, node, set},
    },
};
use bevy::prelude::*;
use ra2_formats::gib::Widget;
use std::{sync::Arc, time::Duration};

pub(super) const ID: &str = "fps-counter";
const BADGE: &str = "fps counter";

pub(super) fn add(app: &mut App) {
    app.add_systems(
        Update,
        while_on(ID, draw.after(battle::ui::bind).before(legacy_ui::Paint)),
    );
}

#[derive(Default)]
struct Sample {
    elapsed: Duration,
    frames: u32,
}

impl Sample {
    fn record_frame(&mut self, delta: Duration) -> Option<u32> {
        if delta.is_zero() {
            return None;
        }
        self.frames += 1;
        self.elapsed += delta;
        if self.elapsed < Duration::from_millis(500) {
            return None;
        }
        let fps = (f64::from(self.frames) / self.elapsed.as_secs_f64()).round() as u32;
        *self = default();
        Some(fps)
    }
}

fn draw(
    nav: Res<Navigation>,
    time: Res<Time<Real>>,
    assets: Res<LegacyAssets>,
    state: ResMut<State>,
    mut sample: Local<Sample>,
    mut reading: Local<Option<(u32, Arc<Widget>)>>,
) {
    if nav.page != Page::Match {
        *sample = default();
        *reading = None;
    } else if let Some(fps) = sample.record_frame(time.delta())
        && reading.as_ref().is_none_or(|(last, _)| *last != fps)
    {
        *reading = Some((fps, Arc::new(badge(&assets, fps))));
    }
    sync_badge(state, reading.as_ref().map(|(_, widget)| widget));
}

fn sync_badge(mut state: ResMut<State>, widget: Option<&Arc<Widget>>) {
    let existing = state
        .attachments
        .iter()
        .position(|(_, w)| w.name() == BADGE);
    match (existing, widget) {
        (None, Some(w)) => state.attachments.push(("Game Window".into(), w.clone())),
        (Some(i), Some(w)) if !Arc::ptr_eq(&state.attachments[i].1, w) => {
            state.attachments[i].1.clone_from(w);
        }
        (Some(i), None) => {
            state.attachments.remove(i);
        }
        _ => return,
    }
    state.revision += 1;
}

fn badge(assets: &LegacyAssets, fps: u32) -> Widget {
    const WIDTH: f32 = 65.;
    const FONT: &str = "fg_dcn16";
    let caption = format!("{fps} FPS");
    let x = assets
        .font(FONT)
        .map_or(5., |font| (WIDTH - font.measure(&caption)) / 2.);
    let mut text = Controls(assets).label("fps reading", &caption, x, 16.);
    set(&mut text, "_Font", FONT);
    let mut panel = node("Rectangle", BADGE, [629., 10., WIDTH, 22.], vec![text]);
    set(&mut panel, "Filled", true);
    set(&mut panel, "FillColor", "0 0 0 0.58");
    panel
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{battle::Session, plugins::tests::install, settings::EngineSettings};

    fn game(enabled: bool) -> App {
        let mut app = App::new();
        install(&mut app, ID, enabled);
        let mut assets = LegacyAssets::default();
        assets.widgets.insert(
            "common/gamewindow.gib".into(),
            Arc::new(node("Window", "Game Window", [0., 0., 800., 600.], vec![])),
        );
        app.insert_resource(assets)
            .insert_resource(Navigation {
                page: Page::Match,
                back: Page::Main,
            })
            .init_resource::<Session>()
            .init_resource::<crate::multiplayer::Multiplayer>()
            .init_resource::<State>()
            .init_resource::<Time<Real>>()
            .add_systems(Update, battle::ui::bind);
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .damage_messages = false;
        app
    }

    fn frame(app: &mut App, ms: u64) -> Option<&str> {
        app.world_mut()
            .resource_mut::<Time<Real>>()
            .advance_by(Duration::from_millis(ms));
        app.update();
        app.world()
            .resource::<State>()
            .attachments
            .iter()
            .find_map(|(_, w)| w.find("fps reading"))
            .map(|text| text.value("_Text"))
    }

    #[test]
    fn real_frames_per_second_survive_hud_rebuilds_without_status_messages() {
        let mut off = game(false);
        assert_eq!(frame(&mut off, 500), None);
        assert!(off.world().resource::<State>().attachments.is_empty());

        let mut app = game(true);
        assert_eq!(frame(&mut app, 100), None);
        assert_eq!(frame(&mut app, 300), None);
        assert_eq!(frame(&mut app, 100), Some("6 FPS"));
        let state = app.world().resource::<State>();
        let layout = legacy_ui::layout::compose(app.world().resource(), state, 800, 600);
        assert_eq!(layout.regions[BADGE], Rect::new(629., 10., 694., 32.));
        assert!(layout.hits.is_empty());
        let revision = state.revision;
        assert_eq!(frame(&mut app, 100), Some("6 FPS"));
        assert_eq!(app.world().resource::<State>().revision, revision);
        app.world_mut().resource_mut::<Session>().revision += 1;
        assert_eq!(frame(&mut app, 100), Some("6 FPS"));
        let revision = app.world().resource::<State>().revision;
        assert_eq!(frame(&mut app, 300), Some("6 FPS"));
        assert_eq!(app.world().resource::<State>().revision, revision);
        for _ in 0..71 {
            assert_eq!(frame(&mut app, 7), Some("6 FPS"));
        }
        assert_eq!(frame(&mut app, 3), Some("144 FPS"));
        assert_eq!(app.world().resource::<State>().attachments.len(), 1);
    }

    #[test]
    fn leaving_a_match_clears_the_badge_and_the_sample_before_switching_off() {
        let mut app = game(true);
        for page in [Page::Settings, Page::Results, Page::Pause] {
            app.world_mut().resource_mut::<Navigation>().page = Page::Match;
            assert_eq!(frame(&mut app, 100), None);
            assert_eq!(frame(&mut app, 400), Some("4 FPS"));
            assert_eq!(frame(&mut app, 400), Some("4 FPS"));
            *app.world_mut().resource_mut::<Navigation>() = Navigation {
                page,
                back: Page::Match,
            };
            assert_eq!(frame(&mut app, 500), None);
        }
        app.world_mut()
            .resource_mut::<EngineSettings>()
            .plugins
            .clear();
        app.world_mut().resource_mut::<Navigation>().page = Page::Match;
        assert_eq!(frame(&mut app, 500), None);
    }
}
