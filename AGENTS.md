# Working on ra2-rs

For people and coding agents.

**The default game is the original Robot Arena 2.** ra2-rs is a reforge of its engine, and it should
play, look and sound like the game from 2003 until the player chooses otherwise.

- Before you change what the game does, find out what the original does there. Run it, or read its
  executable, scripts and layout files. Do not take it from a PR, a comment or memory.
- Name that evidence in the PR: what you watched, or the file and address you read.
- For changes that can be compared with the original, show **before, after, and the original game**
  together in the PR demo. Use the same robot, setup and inputs. Sync recordings when timing matters.
  For a static result, a labeled screenshot is fine. If a comparison isn't possible, say why.
- Anything that goes beyond the original is a plugin in `src/plugins/`, off by default. The core
  never names the plugin layer, and a test enforces that. See [docs/PLUGINS.md](docs/PLUGINS.md).
- What earlier work found out about the original is in `docs/NATIVE_*_AUDIT.md` and
  `docs/COMPETITION_EVENTS.md`. Correct them when you find out more.

Before a PR: `cargo fmt --all --check` and `cargo test --workspace --locked`. Tests that need the
original game are ignored by default; run them with `RA2_GAME_DIR` set to an installation.
