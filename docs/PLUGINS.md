# Plugins

The default game is meant to be the original Robot Arena 2. A new feature that the original never had
is a plugin in `src/plugins/`, and every plugin is off until the player switches it on.

The core differs from the original in places. Some differences are meant to stay, such as touch
controls. The table in [AGENTS.md](../AGENTS.md#where-a-change-goes) says which. The rest are faults to
correct in the core, not plugins.

## Switching them on

- **Options > Plugins** lists every plugin. **OK** applies the switches at once, without a restart.
- **Options > Video > FPS Counter** controls the same switch as **FPS Counter** on the Plugins tab.
  It works even when **Status Messages** is off.
- On desktop, `--plugins commentary,enhanced-menus` switches plugins on for one run and saves nothing.
  The off-screen `--*-check` runs start from default settings, so they need it.

The settings file stores the ids in `plugins`. An id that a build does not know is kept and ignored. If you used `quick-import` or `repair-all`, switch on **Enhanced Menus** to enable both. Neither old id opts you into a second shortcut.

**Automatic Gamepad** applies to your own controls, even as a guest. For example, if you wired
Fire to the right trigger, the trigger still fires. The plugin skips it when assigning keys.
Switching the plugin off leaves Wiring and the saved robot unchanged.

The Workshop switches are independent. **12-Control Wiring** reserves a fourth column even on a new
robot. Switch it off and the column stays until you move or delete its last control.

Switching categories in Components selects the first available part. For example, on Walrus,
switching from Power to Mechanics selects Powered Steering Unit. Clicking Mechanics again leaves
your selection alone. Turn on **Keep Selected Part** to keep the previous part and scroll position
when switching categories.

## What there is

| Plugin id | What it adds | The original |
| --- | --- | --- |
| `commentary` | The announcer remarks on hits, traps, flips, stalls and knockouts. | The announcer is silent between "Begin" and "End". |
| `round-calls` | The announcer opens each round when the bracket appears. | The bracket is silent. |
| `cut-fades` | Introductions dip to black at camera cuts and where the match camera takes over. | Hard cuts. Only the opening fades from black. |
| `fps-counter` | Shows frames per second just left of the upper-right robot panel during a match. | The Video tab has no frame rate switch. |
| `auto-gamepad` | The left stick drives. Free pad inputs press the robot's other keys. If a saved pad is missing, any connected pad can take its place. | Wiring assigns each input to a key or to a particular control on a particular joystick. A missing joystick gives no input. |
| `enhanced-menus` | Quick Import fills the first empty slot when none is selected. Repair All repairs as many parts as time permits. | Import Bot waits for a slot selection. The repair bench has Repair Item and Finished. |
| `twelve-control-wiring` | Always show twelve Wiring slots, even when the fourth column is empty. | Nine slots unless a saved control needs a fourth column. |
| `keep-selected-part` | Keep the selected part and scroll position when changing categories. | Changing categories scrolls to the start and selects the first available part. |
| `turning-prize` | The prize turns in the event results window. | It stands still. |
| `league-promotion` | Each Golden Sawblade moves the team up one league. | No team ever changes league, and the League tab names none. |
| `computer-takeover` | The host's computer drives the robot of a player who leaves an online match, and stands in for one who falls silent. | The robot is taken out of the arena at once, its status panel goes dark, and the others play on. |
| `shared-textures` | Players see each other's custom part textures. | No texture is sent. Each machine draws every part from its own files. |
| `keyboard-arrows` | On iPad, **Keyboard Arrows** swaps Up and Down or Left and Right on a physical keyboard while you drive. Each pair must be wired backward, with one key per direction. | The robot gets the key you press, even if Up drives it backward. |
| `smart-driving` | On Bridge of Doom only, computer robots use the floor to plan a route across the bridge or out of the pit. They brake near drops, steer away from flames and rock back and forth when stuck. | Robots follow the [arena script's routes](NATIVE_ROUTE_AUDIT.md), which can lead them into the pit. |

In multiplayer the host controls `commentary`, `computer-takeover`, `shared-textures` and
`smart-driving` for the whole room. Guests hear the commentary the host sends. Only
`computer-takeover` lets the computer stand in for a player. `smart-driving` changes how the
computer drives, not which robots it controls.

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
| `editor::WorkshopLayout`, set before each frame's input | fit the controls and select the first available part when changing categories | `twelve-control-wiring`, `keep-selected-part` |
| `battle::Session::trap_strikes`, the traps that struck in the last step | nobody reads it | `commentary` |
| `battle::Darkness`, how black the scene is in this frame | the fade at the opening | `cut-fades` |
| `frontend::options::PluginList::video_switch`, a switch to show on the Video tab too | no extra row | `fps-counter` |
| `touch::HardwareKeys`, the physical keys held this frame | combine them with touch buttons as pressed | `keyboard-arrows` |
| `gamepad::Pads`, extra key and missing-device levels for this frame | no extra input | `auto-gamepad` |
| `multiplayer::rules::Wanted`, what the host adds to online play in this frame | nothing | `computer-takeover`, `shared-textures` |
| `team_hq::event::DisplayedPrize`, a marker on the prize without its pedestal | it stands still | `turning-prize` |
| `session.drivers.courses`, throttle and turn of each computer robot in this step | the original's way of driving | `smart-driving` |

`battle::ai::plan` sets the courses each step. On Bridge of Doom, Smart Driving can adjust a robot's
`Fight` course before `battle::ai::act` sends the commands. The core still controls how an overturned
robot rights itself. The courses belong to the match. A separate Bevy resource takes an entity ID
before the robots spawn, which can change collision results even with the plugin off.

## Adding one

For another Enhanced Menus shortcut, add a module in `src/plugins/enhanced_menus/` and call its `add` function from `enhanced_menus.rs`. Use the shared `ID` rather than adding another switch. Test the shortcut with the group both on and off.

For a separate plugin:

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
RA2_PLUGINS=round-calls,enhanced-menus,turning-prize,league-promotion tools/event-check.sh logs/event-plugins
```

To check Automatic Gamepad, set `RA2_GAME_DIR` to a game installation and run
`cargo test --locked --lib auto_gamepad -- --include-ignored`. The tests feed Bevy pad readings
to Test Robot, battle controls, the multiplayer host and client prediction.

To check Smart Driving, set `RA2_GAME_DIR` to a game installation and run
`cargo test --locked --lib smart_driving -- --include-ignored`. The tests include matches
on Bridge of Doom with opponents across the pit, on the bridge and by the flames.
Run `cargo test --locked --lib idle_computer_players -- --ignored` to check that Scout hits the
garage wall with the same damage and final pose whether or not the computer drivers are loaded.
