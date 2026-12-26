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
- A new feature the original never had is a plugin in `src/plugins/`, off by default. The table
  below lists what stays in the core all the same. The core never names the plugin layer, and a test
  enforces that. See [docs/PLUGINS.md](docs/PLUGINS.md).
- What earlier work found out about the original is in `docs/NATIVE_*_AUDIT.md` and
  `docs/COMPETITION_EVENTS.md`. Correct them when you find out more.

## Where a change goes

This table is for changes to what the game does. Where two rows fit, the lower one counts.

| The change | Goes in | Example |
| --- | --- | --- |
| Makes the game match the original | The core | Robots start facing the way the arena file says (#63) |
| Adds something the original never did | A plugin, off by default | `commentary` |
| Gives a plugin something it needs from the core | A small extension point in the core. Its default is what the original does. | `battle::Darkness`, used by `cut-fades` |
| Lets the game run on a device the original didn't support | The core. A convenience on top of it is a plugin. | Touch controls are core. `keyboard-arrows` on iPad is a plugin. |
| Differs because the physics engine is a different one | The core. Say so in the PR. | Rapier's wheel friction |
| Fixes a crash or wrong text that the original has too | The core. Say so in the PR. | Robo-Depot's results. The original crashed there in our test, because its event list leaves out the prize photo's file name. |
| Fixes any other fault of the original that changes how a match plays | A plugin. The core keeps the fault. | Computer robots drive into the Bridge of Doom pit |
| Adds to online play | Upstream's own network design is core. Anything we add to it that the original didn't do is a plugin. | Internet rooms are core. A computer that drives on for a player who left belongs in a plugin. |

If the game changes and no row fits, ask before you build it.

Before a PR: `cargo fmt --all --check` and `cargo test --workspace --locked`. Tests that need the
original game are ignored by default; run them with `RA2_GAME_DIR` set to an installation.
