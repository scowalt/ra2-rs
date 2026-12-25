# Plugins

The default game is meant to be the original Robot Arena 2. Anything that goes beyond it is a plugin
in `src/plugins/`, one file each, and every plugin is off until the player switches it on. The core
still differs from the original in places. Those are faults to correct there, not plugins.

## Switching them on

- **Options > Plugins** lists every plugin. **OK** applies the switches at once, without a restart.
- On desktop, `--plugins commentary,repair-all` switches plugins on for one run and saves nothing.
  The off-screen `--*-check` runs start from default settings, so they need it.

The settings file stores the ids in `plugins`. An id that a build does not know is kept and ignored.

**Automatic Gamepad** applies to your own controls, even as a guest. For example, if you wired
Fire to the right trigger, the trigger still fires. The plugin skips it when assigning keys.
Switching the plugin off leaves Wiring and the saved robot unchanged.

## What there is

| Plugin id | What it adds | The original |
| --- | --- | --- |
| `commentary` | The announcer remarks on hits, traps, flips, stalls and knockouts. | The announcer is silent between "Begin" and "End". |
| `round-calls` | The announcer opens each round when the bracket appears. | The bracket is silent. |
| `cut-fades` | Introductions dip to black at camera cuts and where the match camera takes over. | Hard cuts. Only the opening fades from black. |
| `auto-gamepad` | The left stick drives. Free pad inputs press the robot's other keys. If a saved pad is missing, any connected pad can take its place. | Wiring assigns each input to a key or to a particular control on a particular joystick. A missing joystick gives no input. |
| `repair-all` | A Repair All button on the repair bench. | Repair Item and Finished. |
| `turning-prize` | The prize turns in the event results window. | It stands still. |
| `league-promotion` | Each Golden Sawblade moves the team up one league. | No team ever changes league, and the League tab names none. |
| `keyboard-arrows` | On iPad, **Keyboard Arrows** swaps Up and Down or Left and Right on a physical keyboard while you drive. Each pair must be wired backward, with one key per direction. | The robot gets the key you press, even if Up drives it backward. |
| `quick-import` | Import Bot works with no slot selected and fills the first empty one. | The button is greyed out until a slot is selected. |
| `ai-zones` | Guess AI SmartZones lets computer drivers use Workshop wiring and guess controls for zones without a script. | Only the robot's own AI script connects a zone to a control. |
| `player-zones` | SmartZones also fire for robots that a person drives, in matches and in Test Robot. A click on one in Wiring wires it. | They fire only for robots that the computer drives. A click on one in Wiring does nothing. |

In a multiplayer match the host's settings decide about `commentary` and `player-zones`, because the
host's game runs the match and sends its sounds to the guests.

On iPad, turn on **Options > Plugins > Keyboard Arrows** and select **OK** to correct reversed
arrows. The touch stick still steers toward your finger either way. The switch never rewrites
the robot's controls.

To test both modes, set `RA2_GAME_DIR` to a scratch installation with the Firestorm pack and run:

```sh
RA2_COMMUNITY_BOT='Robot Designs/Firestorm.bot' cargo test --locked --lib keyboard_arrows -- --include-ignored --nocapture
```

## How the layer works

`src/lib.rs` adds `plugins::PluginLayer` after the core, and is the only file outside `src/plugins/`
that names the layer. A test (`the_core_never_names_the_plugin_layer`) fails when another one does.
Only the settings, the launch options and the Options window handle the switches.
The layer may use anything in the core.

`src/plugins/mod.rs` holds the registry: id, name, description and the function that adds the
plugin's systems. The Options window and `--plugins` need nothing else.

Most plugins only add systems that read the core's state, or that add to a page after the core has
drawn it. Where that was not enough, the core has a small extension point that does nothing by
default:

| In the core | Default | Used by |
| --- | --- | --- |
| `battle::Session::trap_strikes`, the traps that struck in the last step | nobody reads it | `commentary` |
| `gameplay::smart_zones::Zone::alternate`, another set of commands for this zone | none | `ai-zones`, `player-zones` |
| `battle::Darkness`, how black the scene is in this frame | the fade at the opening | `cut-fades` |
| `touch::HardwareKeys`, the physical keys held this frame | combine them with touch buttons as pressed | `keyboard-arrows` |
| `editor::Editor::zone_wiring`, whether a click in Wiring reaches a SmartZone | it doesn't | `player-zones` |
| `gamepad::Pads`, extra key and missing-device levels for this frame | no extra input | `auto-gamepad` |
| `team_hq::event::DisplayedPrize`, a marker on the prize without its pedestal | it stands still | `turning-prize` |

## SmartZones

The two switches are independent. Cassius has a `flip` zone and a Flip control, but no entry in
`AI/Bindings.py`. With `ai-zones` alone, only a computer driving Cassius gets an automatic flip.
With `player-zones` alone, only a person does. You can always press Flip yourself. Only
`player-zones` lets you edit a zone in Wiring. In multiplayer the host decides both switches.

For its driver, either switch gives a valid `Activate` wire priority over a control with the
zone's name, then the robot's script. If the script has no matching zone, the most common list
of controls for that zone among AI classes wins. With both off, the computer uses the first
exact robot name in `AI/Bindings.py` and only that script's zone and controls.

Test `ai-zones` separately from the event plugins. Set `RA2_GAME_DIR` to a copy of the game with
the Cassius and Firestorm packs. Run `cargo test --locked -p ra2-rs --lib ai_zones -- --ignored
--nocapture` to exercise both drivers and switch settings during a duel.

## Adding one

1. Write `src/plugins/<name>.rs` with an `ID` and an `add` function. Add every system through
   `while_on(ID, ...)`, so that the switch works at once and without a restart.
2. Add it to `REGISTRY` in `src/plugins/mod.rs`. Keep the description to one line of the Options
   window.
3. If it needs something the core does not offer, add a small extension point to the core. Its
   default must be what the original does, and it must not mention plugins.
4. Test both ways with `tests::install`: off gives the original's behaviour, on gives yours.
5. Add it to the table above, with what the original does.

`tools/event-check.sh` plays competition events in the real game and also checks that the behaviour
of each event plugin shows up exactly when the plugin is on. Name the plugins in `RA2_PLUGINS`:

```sh
tools/event-check.sh logs/event
RA2_PLUGINS=round-calls,repair-all,turning-prize,league-promotion tools/event-check.sh logs/event-plugins
```

To check Automatic Gamepad, set `RA2_GAME_DIR` to a game installation and run
`cargo test --locked --lib auto_gamepad -- --include-ignored`. The tests feed Bevy pad readings
to Test Robot, battle controls, the multiplayer host and client prediction.
