#!/usr/bin/env bash
# Plays competition events end to end on the real UI against a throwaway copy of the game's
# Teams folder and a throwaway settings file, so the installed game is never written.
# Screenshots land in $1 (default logs/event).
#   RA2_GAME_DIR  installed game (default ../RobotArena2)
#   RA2_BIN       executable to run (default target/debug/ra2-rs)
#   RA2_PLUGINS   plugins to switch on, separated by commas (default none); the check fails when
#                 the game shows one that is off, or does not show one that is on
set -euo pipefail
repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
game=$(cd -- "${RA2_GAME_DIR:-$repo/../RobotArena2}" && pwd)
bin=${RA2_BIN:-$repo/target/debug/ra2-rs}
shots=$(mkdir -p "${1:-$repo/logs/event}" && cd -- "${1:-$repo/logs/event}" && pwd)
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
while IFS= read -r entry; do
    if [[ $entry == Teams ]]; then
        cp -r "$game/Teams" "$sandbox/Teams"
    else
        ln -s "$game/$entry" "$sandbox/$entry"
    fi
done < <(ls -A "$game")
cd "$sandbox"
RA2_EVENT_SHOTS=$shots "$bin" --event-check --game-dir "$sandbox" \
    --settings-file "$sandbox/settings.ron" --plugins "${RA2_PLUGINS:-}"
