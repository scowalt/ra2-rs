#!/usr/bin/env bash
# Usage: tools/check-community-837.sh [checkout] [restored collection]
# Ignore RA2_GAME_DIR from stock game tests.
set -euo pipefail
repo=${1:-"$(dirname -- "${BASH_SOURCE[0]}")/.."}
collection=${2:-"${XDG_DATA_HOME:-$HOME/.local/share}/BobotArena2/community-837"}
if [[ ! -s "$collection/Robot Designs/Bluemax.bot" ]]; then
    printf 'Missing Robot Designs/Bluemax.bot in %s\n' "$collection" >&2
    exit 1
fi
RA2_GAME_DIR=$(cd -- "$collection" && pwd)
export RA2_GAME_DIR
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-1}" RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-1}"
if [[ -x /usr/bin/pkg-config ]]; then
    export PKG_CONFIG="${PKG_CONFIG:-/usr/bin/pkg-config}"
fi
cd -- "$repo"
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
export RA2_BOT_REPORT="$tmp/workshop.tsv"
printf 'Checking %s with %s\n' "$PWD" "$RA2_GAME_DIR"
cargo test --lib --locked --config 'profile.test.package.ra2-rs.opt-level=0' -- \
  --ignored --exact --nocapture --test-threads=1 \
  damage::validation::tests::community_robots_load_in_the_damage_lab \
  editor::catalog::community_tests::community_robots_open_in_the_workshop \
  editor::catalog::pose_tests::original_editor_pose_matches_demo_for_entire_robot_corpus | tee "$tmp/results"
grep -Fq 'Loaded 837 robots in the damage lab' "$tmp/results"
grep -Fq 'EDITOR/DEMO POSE CORPUS PASSED: 837 robots;' "$tmp/results"
# The Workshop test reports failed opens in its TSV even when the test passes.
awk -F '\t' '
    NR == 1 { next }
    $2 != "ok" { print; bad++ }
    $1 == "Robot Designs/Bluemax.bot" { print; found++ }
    END { exit !(NR - 1 == 837 && found == 1 && !bad) }
' "$RA2_BOT_REPORT"
