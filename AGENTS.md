# Working on ra2-rs

For people and coding agents.

**The default game is the original Robot Arena 2.** ra2-rs is a reforge of its engine, and it should
play, look and sound like the game from 2003 until the player chooses otherwise.

- Before you change what the game does, find out what the original does there. Run it, or read its
  executable, scripts and layout files. Do not take it from a PR, a comment or memory.
- Name that evidence in the PR: what you watched, or the file and address you read.
- Show **Before, After and Original game** side by side in every [PR demo](#pr-demos).
- A new feature the original never had is a plugin in `src/plugins/`, off by default. The table
  below lists what stays in the core all the same. The core never names the plugin layer, and a test
  enforces that. See [docs/PLUGINS.md](docs/PLUGINS.md).
- What earlier work found out about the original is in `docs/NATIVE_*_AUDIT.md` and
  `docs/COMPETITION_EVENTS.md`. Correct them when you find out more.

## PR demos

Record the same action in the base build, the proposed build and the 2003 game. Match the robots,
setup and inputs. Trim the clips to align the action, then run this with FFmpeg (drawtext and libx264):

```sh
python3 tools/ci/demo.py make before.mp4 after.mp4 original.mp4 demo.mp4
python3 tools/ci/demo.py check demo.mp4
```

`make` starts all three clips together and stops at the shortest. Keep the result under 10 MB and
at most 60 seconds. Attach it to the PR description with `gh pr edit NUMBER --attach demo.mp4`.
Run `python3 tools/ci/check_demo.py NUMBER` to check what GitHub plays.

| Rule | What enforces it |
| --- | --- |
| Every demo video shows three labeled recordings together. | [Gameplay demo](.github/workflows/demo.yml) samples each embedded video for the standard titles, motion and differences between views, including after PR edits. |
| Show the game itself in all three views. Plots, meters and meshes can supplement it, never replace it. | Before giving a PASS, the verifier watches the comparison and checks the builds, setup, inputs and timing. Note any differences in the PR. |
| For a static result, show a labeled three-way screenshot. If comparison is impossible, say why. | For changes in `src/`, `crates/`, `assets/` or `config/` without video, CI looks for image alt text starting `Static comparison: ` or a plain paragraph starting `No comparison: ` followed by the reason. The verifier checks that it applies. |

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
