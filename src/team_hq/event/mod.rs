//! Competition events: pick an event on Team HQ, fight each bracket round in the shared match
//! runtime, resume later and settle the result into the team's native season record.
mod bench;
mod bracket;
mod catalogue;
pub(crate) mod check;
mod flow;
mod run;
mod season_end;
mod settle;
mod showcase;
pub(super) mod spec;
mod store;
mod ui;

use crate::legacy_ui;
use bevy::prelude::*;

pub(super) use catalogue::EventCatalogue;
pub(super) use flow::{Event, active_run, enter, open_cell};
pub(super) use run::EventRun;
pub(super) use settle::{Availability, calendar};
pub(crate) use showcase::DisplayedPrize;
#[cfg(test)]
pub(crate) use showcase::tests as showcase_tests;

pub(super) struct EventPlugin;
impl Plugin for EventPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Event>()
            .add_systems(Startup, showcase::setup)
            .add_systems(
                Update,
                ui::capture
                    .after(legacy_ui::Input)
                    .before(crate::battle::ui::input),
            )
            .add_systems(Startup, bench::setup.after(crate::garage::setup))
            .add_systems(
                Update,
                bench::view.after(legacy_ui::Input).before(ui::input),
            )
            .add_systems(
                Update,
                (ui::input, ui::bind, showcase::update)
                    .chain()
                    .after(legacy_ui::Input)
                    .after(crate::battle::lifecycle)
                    .before(legacy_ui::Paint),
            );
    }
}
