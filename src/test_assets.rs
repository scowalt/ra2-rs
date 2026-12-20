//! Set RA2_GAME_DIR to an original installation, or put RobotArena2 beside this checkout.
//! The stock run includes Scout's known bridge failure.
//! cargo test --lib -- --ignored --skip community
//! Private saves: cargo test --lib --features anusai-tests anusai -- --ignored
use arena_core::robot::RobotDefinition;
use std::path::{Path, PathBuf};

#[cfg(feature = "anusai-tests")]
pub const TEST_BOT: &str = "Teams/Team1/Bot0.bot";
#[cfg(feature = "anusai-tests")]
pub const NEW_ROBOT: &str = "Teams/Team1/Bot1.bot";

pub fn game_dir() -> PathBuf {
    let root = std::env::var_os("RA2_GAME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../RobotArena2"));
    std::path::absolute(root).unwrap()
}

pub fn robot(file: &str) -> RobotDefinition {
    let path = game_dir().join(file);
    let bytes =
        std::fs::read(&path).unwrap_or_else(|e| panic!("Cannot read {}: {e}", path.display()));
    ra2_formats::bot::decode(&bytes)
        .unwrap_or_else(|e| panic!("Cannot decode {}: {e}", path.display()))
}
