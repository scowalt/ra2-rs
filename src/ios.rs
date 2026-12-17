//! iOS entry point. The app ships without game files: the player copies an installed
//! Robot Arena 2 folder, or a ZIP of one, into the app's folder in the Files app.
use crate::Options;
use bevy::prelude::*;
use std::{
    fs,
    io::BufReader,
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
    match find_game(&documents) {
        Ok(game_dir) => crate::run(Options {
            smoke_test: false,
            config: "@embedded".into(),
            settings_file: support.join("settings.ron"),
            game_dir,
            editor: false,
            editor_file: None,
            editor_smoke_test: false,
            workshop_check: false,
            exhibition_check: false,
            multiplayer_check: false,
            destruction: false,
            destruction_check: false,
            damage_demo: false,
            damage_check: false,
        }),
        Err(problem) => explain(problem),
    }
}

/// A folder holding `Components.cfz`, at most two levels below `root`.
fn game_folder(root: &Path, depth: u32) -> Option<PathBuf> {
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
        .filter(|p| p.is_dir() && !p.ends_with(".Trash"))
        .collect();
    dirs.sort();
    dirs.iter().find_map(|d| game_folder(d, depth - 1))
}

fn find_game(documents: &Path) -> Result<PathBuf, String> {
    if let Some(dir) = game_folder(documents, 2) {
        return Ok(dir);
    }
    let mut zips: Vec<_> = fs::read_dir(documents)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("zip")))
        .collect();
    zips.sort();
    let Some(zip) = zips.first() else {
        return Err(String::new());
    };
    let target = documents.join(GAME_DIR);
    let temporary = documents.join(format!(".{GAME_DIR}.unpacking"));
    let _ = fs::remove_dir_all(&temporary);
    let file = fs::File::open(zip).map_err(|e| format!("{}: {e}", zip.display()))?;
    crate::unzip::unpack(BufReader::with_capacity(1 << 20, file), &temporary)?;
    let Some(found) = game_folder(&temporary, 2) else {
        let _ = fs::remove_dir_all(&temporary);
        return Err(format!(
            "{} has no {MARKER} inside.",
            zip.file_name().unwrap_or_default().to_string_lossy()
        ));
    };
    fs::rename(&found, &target).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(&temporary);
    Ok(target)
}

#[derive(Resource)]
struct Problem(String);

fn explain(problem: String) {
    App::new()
        .add_plugins((DefaultPlugins, bevy_ios_app_delegate::IosAppDelegatePlugin))
        .insert_resource(ClearColor(Color::srgb(0.045, 0.065, 0.10)))
        .insert_resource(Problem(problem))
        .add_systems(Startup, show)
        .run();
}

fn show(mut commands: Commands, problem: Res<Problem>) {
    commands.spawn(Camera2d);
    let mut text = String::from(
        "Robot Arena 2 game files not found.\n\n\
         Open the Files app, go to On My iPad > BobotArena2, and copy in your Robot Arena 2 \
         folder (the one with Components.cfz) or a ZIP of it. Then close and reopen this app.",
    );
    if !problem.0.is_empty() {
        text.push_str(&format!("\n\n{}", problem.0));
    }
    commands
        .spawn(Node {
            width: Val::Percent(100.0),
            height: Val::Percent(100.0),
            padding: UiRect::all(Val::Percent(8.0)),
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        })
        .with_children(|p| {
            p.spawn((
                Text::new(text),
                TextFont {
                    font_size: FontSize::Px(28.0),
                    ..default()
                },
                TextColor(Color::WHITE),
            ));
        });
}
