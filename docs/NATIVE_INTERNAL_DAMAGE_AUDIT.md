# Internal damage from chassis hits

The game's `ReadMe.txt` says that hits to the chassis damage the components around the impact,
that motors, batteries and other internals become less effective, and that they never stop
working completely. It gives no numbers. The numbers below come from the original executable, the
same file and SHA-256 as in `NATIVE_IMPACT_AUDIT.md`.

## What the original does

| Address | Rule |
| --- | --- |
| `0x44f370` | The chassis damage handler. It passes on `damage x (1 - HP / maximum HP)`, with the chassis HP from before the hit. An intact chassis passes on nothing. |
| `0x4e2540` | Runs for every component. It skips all but mount level 1, the parts fixed straight to the chassis, and multiplies by `1 - distance`. Nothing arrives one world unit away or farther. |
| `0x45d600` | The position used for the distance: the origin of the part's first rigid body. |
| `0x45ecc7` | Sets the mount level of a part to its parent's level plus one. The chassis is 0. |
| `0x45f2b0` | Subtracts HP and stops at zero. Only parts at level 2 and deeper can break off. |
| `0x45fa90` | Effectiveness: `0.5 + 0.5 x HP / maximum HP`. A part at zero HP keeps half its output. |
| `0x446810`, `0x4f5800`, `0x4ed3c0` | Burst, spin and servo motors run at speed x effectiveness. Burst motors scale their torque too. |
| `0x4b40a0`, `0x4b40c0` | A battery supplies its rated output x effectiveness, but drains by its rated output. Air tanks do the same (`0x4b4450`). |
| `0x48e0d0`, `0x4f6dd0`, `0x48e0b0` | At half HP a motor turns on its smoke emitter, which `0x48dc50` builds from `Arenas\particles\smoke.tga`. An earlier audit read this as switching the motor off. By the RTTI of the classes that use these two handlers, the motors are `BurstMotor`, `SpinMotor`, `ServoMotor` and `Steering`. The chassis (`0x44f370`) and every other class (`0x45f2b0`, which `Cannon` reaches through `0x503c00`) start no smoke at half HP. |

Handlers called through `0x44f370` add no score and no damage number for internals.

`tools/native-mount-probe/run.py` runs the original `0x44f370`, `0x4e2540`, `0x45f2b0` and
`0x45fa90`. Only the getter for a part's world position is replaced. For a chassis with a maximum of
1000 HP, a hit of 100 HP and a part with a maximum of 400 HP:

| Chassis HP before | Distance | Mount level | Part HP before | Part HP after |
| ---: | ---: | ---: | ---: | ---: |
| 1000 | 0 | 1 | 400 | 400 |
| 500 | 0 | 1 | 400 | 350 |
| 500 | 0.5 | 1 | 400 | 375 |
| 500 | 0.75 | 1 | 400 | 387.5 |
| 500 | 1 | 1 | 400 | 400 |
| 500 | 0 | 2 | 400 | 400 |
| 500 | 0 | 1 | 20 | 0 |

The tests in `arena-core::health` assert the same rows.

## What destroys a robot

The chassis can have negative HP. At `0x44f3e6`–`0x44f40c`, the original checks whether the
chassis **already had 0 HP or less** and the incoming hit does **more than 40 HP** of damage.
Only then does it call `0x4df120` to count a critical hit. It subtracts the full damage afterward
(`0x44f493`). The hit that strips the last armor never counts. Smaller hits do not reset the count.
Negative HP also raises the share passed on to internals above 100% before distance falloff.

`0x4df120` increments the robot's counter at `+0xbc`. The first two critical hits call `0x417d30`.
The third calls `0x417cc0`, which disables the robot and reports reason 1 at `0x417d1a`.
The results table at `0x487938` maps that reason to `DESTROYED`. The stock control board is
`damageable = false` in `Components.cfz` (`Components\controlboard.txt`): the message about a
broken board does not mean the board itself ran out of HP. `0x4dd2c8` resets the counter.
The match and test arena meters (`0x476bbf`, `0x43e5b6`) show green for zero critical hits,
yellow for one and red for two or more.

A single swing can land several hits. In a Battle Royal on Bridge of Doom in version 1.20,
Shunt's first swing left Iceberg at −656 chassis HP with no critical hits. The second scored two
critical hits and the third destroyed Iceberg. Its control board still had all 400 HP.

## What the port does

`Health::apply_to_chassis` applies the rule to every chassis hit, from contacts and arena hazards.
Test Robot, Exhibition, events and multiplayer hosts share that code (`gameplay/damage.rs`).
`ra2_formats::health::internals` lists the parts at mount level 1 when a robot spawns.

Parts at mount level 1 never break off, as at `0x45f2b3`. `PartHealth::fixed` marks them. Direct
hits and chassis hits take HP from the same pool, `internal`, which only lowers effectiveness. A
hit on such a part at zero HP does nothing: it adds no score and no damage number.

Three things differ.

**Breaking off.** The port breaks a deeper part off with the hit that takes its last HP. The original
needs one more hit on a part that is already at zero, and that hit must do more than a limit stored
in the part (`0x45f2bc` to `0x45f2f5`).

**Supplies.** In the port, motors that need more than the batteries' rated output still run at full
force (`EDITOR_COMPATIBILITY.md`). That stays true for intact batteries and air tanks. Worn ones
are compared with that rated output: when the motors need more than the worn supplies can deliver,
they share what is left. The original also limits motors on intact supplies.

**Motors.** Spin motors lose force as well as speed, as they did in the port before.

`Health::apply_from` counts individual hits before merging damage numbers. Multiplayer snapshots
carry signed chassis HP, the critical-hit count and `internal` so the client predicts its own motors
from the host's state. Between event matches, a depleted chassis needs a full repair, but the next
match starts with no critical hits.

Only motors smoke (`ActuatorKind::is_motor`), from half HP down and always equally much. Rate, speed,
size and life of the puffs are the ones `0x48dc50` sets: 5 per second, 2 units per second upward,
0.2 to 0.6 units wide and about 0.7 seconds.
