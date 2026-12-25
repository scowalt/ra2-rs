//! iOS entry point. The app ships without game files. Until they are in place, a native
//! screen asks for them and the game's own schedules do not run.
pub(crate) mod keyboard;
pub(crate) mod robot_files;
mod setup;

use crate::Options;
use bevy::{
    app::{App, Main},
    ecs::schedule::{Schedule, ScheduleLabel, SingleThreadedExecutor},
    prelude::*,
};
use std::{
    fs,
    path::{Path, PathBuf},
};

const GAME_DIR: &str = "RobotArena2";
const MARKER: &str = "Components.cfz";

pub fn ios_main() {
    let home = PathBuf::from(std::env::var_os("HOME").expect("iOS did not set HOME"));
    let documents = home.join("Documents");
    let support = home.join("Library/Application Support");
    let _ = fs::create_dir_all(&documents);
    let _ = fs::create_dir_all(&support);
    let game_dir = match game_folder(&documents, 2) {
        Some(dir) => {
            setup::mark_ready();
            dir
        }
        None => {
            setup::wait_for_files(documents.clone(), documents.join(GAME_DIR));
            documents.join(GAME_DIR)
        }
    };
    crate::run(Options {
        smoke_test: false,
        config: "@embedded".into(),
        settings_file: support.join("settings.ron"),
        game_dir,
        editor: false,
        editor_file: None,
        editor_smoke_test: false,
        workshop_check: false,
        exhibition_check: false,
        event_check: false,
        device_check: false,
        multiplayer_check: false,
        destruction: false,
        destruction_check: false,
        damage_demo: false,
        damage_check: false,
        plugins: Default::default(),
    });
}

/// A folder holding `Components.cfz`, at most `depth` levels below `root`.
pub(crate) fn game_folder(root: &Path, depth: u32) -> Option<PathBuf> {
    if root.join(MARKER).is_file() {
        return Some(root.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    let mut dirs: Vec<_> = fs::read_dir(root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && !p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    dirs.sort();
    dirs.iter().find_map(|d| game_folder(d, depth - 1))
}

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct Boot;

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct RenderBoot;

/// Holds the game back until its files exist: every frame runs [`Boot`], which shows the
/// setup screen, and starts running `Main` (and so the game's `Startup`) once files are in.
pub(crate) fn gate(app: &mut App) {
    if setup::ready() {
        return;
    }
    let mut boot = Schedule::new(Boot);
    boot.set_executor(SingleThreadedExecutor::new());
    boot.add_systems(|world: &mut World| {
        if !setup::ready() {
            setup::tick();
        }
        // Checked again: the frame the files arrive, extraction and rendering run after this,
        // and they need what the game's first `Main` run creates.
        if setup::ready() {
            world.run_schedule(Main);
        }
    });
    app.add_schedule(boot);
    app.main_mut().update_schedule = Some(Boot.intern());

    // The render world expects what the game's Startup creates; the native screen needs no
    // rendering, so the renderer also waits.
    let render = app.sub_app_mut(bevy::render::RenderApp);
    let Some(original) = render.update_schedule else {
        return;
    };
    let mut boot = Schedule::new(RenderBoot);
    boot.set_executor(SingleThreadedExecutor::new());
    boot.add_systems(move |world: &mut World| {
        if setup::ready() {
            world.run_schedule(original);
        }
    });
    render.add_schedule(boot);
    render.update_schedule = Some(RenderBoot.intern());
    // Extraction would consume the main world's asset events before the renderer can act on
    // them (meshes allocated at startup would be lost), so it waits too.
    if let Some(mut extract) = render.take_extract() {
        render.set_extract(move |main, sub| {
            if setup::ready() {
                extract(main, sub);
            }
        });
    }
}
