mod quick_import;
mod repair_all;

use bevy::prelude::App;

pub(super) const ID: &str = "enhanced-menus";
pub(super) const REPAIR_BUTTON: &str = repair_all::BUTTON;

pub(super) fn add(app: &mut App) {
    quick_import::add(app);
    repair_all::add(app);
}
