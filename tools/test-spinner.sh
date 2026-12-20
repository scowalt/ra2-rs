#!/usr/bin/env bash
# Usage: RA2_GAME_DIR=/path/to/game tools/test-spinner.sh unpacked-pack "Hypno-Disc" [weapon-key]
# The name is the imported robot's name. The default weapon key is Space (57).
set -euo pipefail
: "${RA2_GAME_DIR:?Set RA2_GAME_DIR to the original game directory}"
export RA2_PACK=${1:?Pass the unpacked robot pack directory}
export RA2_COMMUNITY_BOT="Robot Designs/${2:?Pass the robot name}.bot"
export RA2_COMMUNITY_WEAPON=${3:-57}
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
cp -R "$RA2_GAME_DIR/." "$scratch/"
export RA2_GAME_DIR=$scratch
# A pre-existing design could make the importer save the new robot under a numbered name.
if [[ -e "$scratch/$RA2_COMMUNITY_BOT" ]]; then
    echo "Use a game directory without $RA2_COMMUNITY_BOT" >&2
    exit 1
fi
cargo test --locked --lib a_community_pack_installs_into_a_game_folder -- --ignored --nocapture
cargo test --locked --lib community_robot_drives_and_spins_in_garage -- --ignored --nocapture
