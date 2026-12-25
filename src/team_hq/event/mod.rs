//! Competition events: pick an event on Team HQ, fight each bracket round in the shared match
//! runtime, resume later and settle the result into the team's native season record.
mod bench;
mod bracket;
mod catalogue;
pub(crate) mod check;
pub(crate) mod flow;
mod run;
mod season_end;
mod season_messages;
mod settle;
mod showcase;
pub(super) mod spec;
mod store;
pub(crate) mod ui;

use crate::legacy_ui;
use bevy::prelude::*;

pub(super) use catalogue::EventCatalogue;
pub(crate) use flow::Event;
#[cfg(test)]
pub(crate) use flow::tests as flow_tests;
pub(super) use flow::{active_run, enter, open_cell};
pub(crate) use run::{EventRun, Stage};
pub(crate) use season_end::Ceremony;
pub(super) use season_messages::SeasonMessages;
pub(super) use settle::{Availability, calendar};
pub(crate) use showcase::DisplayedPrize;
#[cfg(test)]
pub(crate) use showcase::tests as showcase_tests;

pub(super) struct EventPlugin;
impl Plugin for EventPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Event>()
            .add_systems(Startup, showcase::setup.after(crate::garage::setup))
            .add_systems(
                Update,
                ui::capture
                    .after(legacy_ui::Input)
                    .before(crate::battle::ui::input),
            )
            .add_systems(PostUpdate, ui::quit)
            .add_systems(Startup, bench::setup.after(crate::garage::setup))
            .add_systems(
                Update,
                bench::view.after(legacy_ui::Input).before(ui::input),
            )
            .add_systems(
                Update,
                (ui::input, ui::bind, showcase::creep, showcase::update)
                    .chain()
                    .after(legacy_ui::Input)
                    .after(crate::battle::lifecycle)
                    .before(legacy_ui::Paint),
            );
    }
}
