# Competition events

The Events tab of Team HQ lists the season's events. Picking one opens the original
`joinevent.gib` window; choosing a robot and pressing **Enter Event!** starts a run that the
player finishes round by round, resumes later or forfeits. The ninth event ends the season (see
[End of the season](#end-of-the-season)). Run `tools/event-check.sh` to play five events and finish
two seasons through the real UI against a copy of the `Teams` folder; it changes the event size
partway, saves screenshots and asserts what Teams.txt holds afterwards.

## Event size

The original has an **Event Size** option for slower computers: the most robots in a match of a
single-player event, 2 or 4. `ra2.cfg` stores it as `EventNumBots`, and the default is 4. Ours is
Event Size in Options (`event_size` in the settings file), with the same values and default.

The size picks the event list. `Events.txt` holds the four-robot size and `Events_2Player.txt` the
two-robot size (`team_hq/event/catalogue.rs`). Both list the same 25 events with the same arenas,
match types and trophies. Fourteen are 1v1 in both files. The other eleven (2, 3, 5, 10, 13, 15, 16,
19, 21, 22 and 23) are two rounds of four robots in the first file and four rounds of 1v1 in the
second, with two more prizes. Three of the nine events of the first season are among them: Blade
Tournament, Robo-Depot and Metal Warriors Event.

The size is read when a robot enters an event. `Event.txt` saves the robots per match and the
rounds, so an event in progress keeps its bracket, arena rules and prizes when the option changes.
An event stays at four robots when `Events_2Player.txt` is missing or cannot be read, names another
event at that ID (a mod that changed only `Events.txt`), or gives it rounds that do not make a
sixteen-team bracket.

## Bracket

The event list gives each event its rounds, bots per match, match type, arena and prizes
(`team_hq/event/spec.rs`). Sixteen teams enter: the player's team and the fifteen teams of
`AI/Teams.txt`. A 1v1 event is four rounds of single elimination. A four-bot event is two rounds:
four groups of four, then a final of the four group winners. The field is shuffled with a seed
saved in the run.

Each AI team sends the robot of the player's weight class, or its first robot. The player's match
runs in the shared battle runtime: the event's arena, the Exhibition default of three minutes,
the player in slot one, AI robots after. A Battle Royal between two robots runs as a Deathmatch;
King of the Hill and Tabletop keep their rules. Matches between AI teams have no simulation: a seeded
draw picks each winner. A match that ends with no winner is replayed. Leaving a started match,
choosing End Match in the pause menu, or closing the game during a match counts as a loss.

The bracket is silent, as in the original. The `Event_*` recordings ship with it, but its executable
never plays them. The [plugin](PLUGINS.md) `round-calls` does: "We begin round one of the event. The
winner of this match will head to round two!" A round is announced once per visit, and the last round
has no second line.

Rounds won pick the prize: the event lists `rounds + 1` prizes, the last for winning the event.

## Repairs between rounds

The player's robot keeps its damage for the whole event. Winning any round but the last opens the
original repair bench (`repairs.gib`, `team_hq/event/bench.rs`) before the bracket. The bench
shows the damaged robot, a clock and the damaged parts with the time each repair takes. Drag to
turn the robot, and use the wheel to zoom. **Repair Item** fixes the selected part and spends its
time. **Finished** closes the bench until the next win, and unspent time is lost.

The [plugin](PLUGINS.md) `repair-all` adds a **Repair All** button. It goes down the list, where the
parts that broke off come first, and passes over a part that takes more time than is left. It is
greyed out when none fits.

The original's executable gives these rules:

| Rule | Original code |
| --- | --- |
| The clock starts at 30 minutes and only repairs spend it. | `0x4d5e11`, `0x4d6f7b` |
| A repair takes 20 minutes times the lost HP divided by the full HP. A part at 75% takes 5 minutes. | `0x4d671b` to `0x4d676c` |
| A repair restores all the HP and is refused when the clock shows less time than it takes. | `0x4d6f1b`, `0x4d6f3d` |
| A part that broke off comes first in the list, with the `damage.tga` icon. Parts that came off together with it are not listed: they return with it. | `0x4d6521`, `0x45f631`, `0x45f736` |
| A part that broke off stays off the robot in the next round until it is repaired. | `0x4dd3c3` to `0x4dd422` |
| Repairing the chassis also removes its dents. | `0x4d6e78` |
| Selecting a part makes the rest of the robot 80% transparent and shows the part where it belongs. | `0x4d5e62`, `0x4d6b20` |

The addresses are from `RA2CF.exe` of a fan-made edition (SHA-256
`1637233da9370366d09463bfc36f3648a94967c56dce8066d4df022bf582ad5e`), read by disassembly.

These rules are ours:

* The bench shows the robot with its parts missing until you select one. The original shows it
  whole and transparent from the start.
* A draw is replayed with the damage the robot started that round with.
* Batteries and air tanks are full again for every match, and AI robots start every match undamaged.
* The robot cannot be edited in the workshop during its event, also not from a multiplayer room,
  because that would repair it for free. It could already not be replaced or scrapped.
* Leaving the game does not give time back. The unpatched original did, by
  [Korium9's FAQ](https://gamefaqs.gamespot.com/pc/589525-robot-arena-design-and-destroy/faqs/36292).

`Wear` in `arena_core::repair` holds the damage: the share of HP each damaged component has left
after direct hits, the share it lost to [chassis hits](NATIVE_INTERNAL_DAMAGE_AUDIT.md), and the
chassis vertices that were dented. Both shares count toward the repair time. A part breaks off
exactly when direct hits take all its HP, so what is missing follows from the HP. `gameplay::spawn` applies it when a match starts.

## Results window

The results window (`event_winner.gib`) stands in front of the original `event_results` arena with
the prize in it (`team_hq/event/showcase.rs`). The scene is read from the installed game each time
the window opens, and removed with its meshes, materials and textures when the player leaves the
Event page. It stays while Options is open over the window.

| Part | Source |
| --- | --- |
| arena model, camera position, angle and field of view | `Arenas/event_results.py` (`content/event_results.rs` reads the declarations; no Python runs) |
| prize | the `.gmf` that the event's list names for the rounds won; it carries its own place in the arena |
| light on the prize | the two omni lights of `event_results.gmf` (`ra2_formats::scene::omni_lights`) |
| light on the walls and floor | painted into their texture, so they are drawn unlit |
| banner | the player's team logo, as in the original; the arena's sample logo if that file is missing |

The prize stands still. In the original EXE the results window adds the prize to the arena, and we
found no code there that turns it. The [plugin](PLUGINS.md) `turning-prize` turns it once every 16
seconds on its pedestal.

One choice is ours: the brightness of the two lights is set by eye. The original does not fade its
lights with distance and Bevy does, so each light is scaled to reach the prize at its full strength.
`UI/teamhq/winner_temp.bmp`, the game's own picture of this scene, is the reference.

The second prize of Robo-Depot is an autographed photo of an astronaut, but the event lists name only
the folder `Arenas\event_results\prizes\` for it. The game ships that photo, so `Prize::new` in
`team_hq/event/spec.rs` fills in `Astronaut_Photo\astronaut_photo.gmf`. Any other prize that names no
`.gmf` shows the arena without a prize. A prize file that is missing or unreadable does the same and
logs a warning. If the arena itself cannot be read, that is logged too and the window stands on
black.

`tools/event-check.sh` asserts the scene in the running game. The ignored tests of `showcase.rs`
show and remove every prize of `Events.txt`, and render each one off-screen from the declared
camera. Set `RA2_EVENT_SHOTS` to a folder to keep the pictures.

## Team points

The numbers are the original's, read from `Robot Arena 2.exe` 1.12 (the SHA-256 in
[NATIVE_IMPACT_AUDIT.md](NATIVE_IMPACT_AUDIT.md)). The help and manual give none, and the values in
the GIB windows are placeholders. `round_points` and `score_bonus` in `team_hq/event/run.rs` hold
the rule:

- Winning every round of an event is worth 160 points, shared equally by its rounds.
- The player also gets one point for each full 200 points of the match score. AI teams get no bonus.

| Event | Rounds | Points per round | Winning the event | Whole bracket |
| --- | --- | --- | --- | --- |
| 1v1 | 4 | 40 | 160 + bonus | 600 |
| four bots | 2 | 80 | 160 + bonus | 400 |

So the event size does not change what winning an event is worth. The help says that the winner of
the final scores the most. That is true of the total; the final round itself pays no more than the
others.

A player who loses keeps the points of every round won. The original also adds the bonus of the lost
match once for each round it then draws without the player: three times after a loss in round 1 of
four, never after a lost final. We do the same. A forfeit or a match that was left adds no bonus.

AI teams earn the same points for the rounds they win in the bracket, whether the match was drawn at
random or played against the player. When the player's run ends, by defeat, forfeit or victory, the
rest of the bracket is drawn with the same seeded rule, so every round has its winners and the AI
teams are scored for all of them.

| Address | What it does |
| --- | --- |
| `0x469350` | reads an event: rounds at `+0x08`, robots per match at `+0x10c`, match type at `+0x118` |
| `0x46c400` | scores a round that is not the final: `160 / rounds` when the player won it, the score bonus always, and `160 / rounds` for each AI team that advances |
| `0x46ca90` | settles the event: scores a won final, or draws the remaining rounds and the AI champion, then adds the event's points to the season |
| `0x46c5c0`, `0x46cd00`, `0x46c5d0` | add to the event's points, the player's season points, and one opponent's season points |
| `0x46ce50` | takes the result of a match and picks between the two above |
| `0x494f50` | returns the match score, the same number that sets the highest score |

We differ from the original in who beats the player. It draws a random opponent of the match, and
after a lost final its draw can even pick the player's own place. Ours is the robot that won.

A run saved before these values were known is raised to 40 or 80 points for each round already won
when it is loaded (`team_hq/event/store.rs`). Season points already in Teams.txt stay as they are.

## Saved state

The run in progress lives in `Teams/Team{id}/Event.txt`, a versioned text file
(`team_hq/event/store.rs`). While it exists the team's `Robot In Event:` holds the robot's slot, and
that robot cannot be scrapped or replaced. A sidecar whose slot does not match `Robot In Event:` is
stale and ignored.

Damage is stored in optional lines before the bracket, so files from earlier versions still load:

| Line | Meaning |
| --- | --- |
| `bench 600` | the bench is open with 600 seconds left |
| `part 3 0.25 0.1` | direct hits left component 3 with 25% of its HP (0 means knocked off), and chassis hits took another 10% |
| `dent 41 0.1 0.2 0.3` | where chassis vertex 41 was pushed to |

The file is written after the match, after each repair and when the bench closes.

When a run ends, the team record in Teams.txt changes (`team_hq/event/settle.rs`):

| Field | Change |
| --- | --- |
| total events | +1, also for a forfeit |
| wins, losses | matches the player won and lost; a forfeit adds neither |
| events won | +1 when the event is won |
| highest score | the larger of its value and the best single match score of the event |
| fastest win | the smaller of its value and the quickest won match, in seconds |
| kills | opponents eliminated in matches the player won |
| points | + the player's team points for the event |
| event points | the player's team points for this event only |
| current rank | the player's place by the League tab's rule (one more than the AI teams with more points), written from the new points |
| opponent scores | + the points each AI team earned, on that team's place in the 15-number opponents line that the league standings read; written together with `points` |
| prize list | the event's trophy `.tga` path, when the event is won |
| schedule | unchanged; the first event of a new team writes the nine events shown by default |
| completed events | + the event |
| `Robot In Event:` | back to -1 |

`ra2_formats::season` reads and writes these fields and leaves every other line of the record as it
was; the original Teams.txt and AI/Teams.txt round-trip byte for byte.

### Season lines in Teams.txt

The original's reader (`0x4fabf0`) and writer (`0x4fb010`) fix the lines after the prize list:

| Line | Meaning |
| --- | --- |
| `true` or `false` | whether the season has a schedule |
| `9 8 7 6 5 4 3 2 1 ` | only after `true`: **all nine** events of the season, played or not, with a space at the end |
| `2` | the number of completed events |
| `7`, `9` | one completed event on each line, in the order they were played |
| `-1` | the event in progress. This port keeps its own in `Event.txt`. |
| `0 0 0 ... ` | season points of the fifteen AI teams, with a space at the end |
| number | team points of the latest event |
| number | team points of the season |
| number | robots destroyed (the skulls of the History tab). Two more numbers can follow and are kept. |

The original always reads nine numbers after `true`. Earlier builds of this port wrote only the
events still to play, so the original could not read their saves, and they counted kills on the
line of the event points. `Team::season` recognizes such a record, reads it as the first nine
events with the missing ones completed, and moves the kills. The first change to the season writes
the original layout.

## End of the season

A season is over when every event of its schedule is completed. The original's executable gives
the rules in this table (`ra2_formats::league`):

| Rule | Original code |
| --- | --- |
| The season ends after nine completed events | `0x46e2ec` |
| First place, also when tied, earns the Golden Sawblade | `0x46e2f5` to `0x46e31c` |
| The trophy enters the prize list as `teamhq\golden_sawblade.tga` | `0x4e84b0` |
| The results message depends on the final place: 1-4, 5-9, 10-13 or 14-16 | `0x4e8b10` |
| The season counter goes up by one, and best rank is the best **final** place of a season | `0x46cd50` |
| The points of all sixteen teams and the completed events are cleared | `0x4fa300` |
| The next schedule is nine different random events of the catalogue | `0x500120` |

After the ninth event's own results window, **Continue** opens `season_results.gib` with the final
standings (`sresults_cell.gib`, one row for each of the sixteen teams, the player's selected).
First place then opens `golden_sawblade.gib`. The last **Continue** writes the trophy, the counter,
the best rank, the cleared points and the new schedule to Teams.txt in one step
(`team_hq/event/season_end.rs`). Nothing is written before that, so a game closed on these windows
shows them again when Team HQ opens.

No team changes league. The original has names for an Amateur, a Semi-Professional and a
Professional League (`0x4fa7e0`), but no code ever moves a team out of Amateur, Teams.txt has no
place for a league, and the League tab only says "LEAGUE STANDINGS". With the [plugin](PLUGINS.md) `league-promotion` each Golden Sawblade moves the
team up one league, and no team is relegated. The league is counted from the prize list, so Teams.txt
needs no extra field.

These parts differ from the original:

* **First place sees the standings too.** The original opens only the Golden Sawblade window.
* **The messages** in `season_results.gib` are this port's own words, because the original texts
  exist only inside the executable. The Golden Sawblade text comes from the original file.
* **The first season of a new team** offers the first nine events of the catalogue. The original
  draws that schedule at random too.

The addresses are those of the 1.12 executable that the other audits use; the copy read here was
`RA2CF.exe` from a fan-made edition (SHA-256
`1637233da9370366d09463bfc36f3648a94967c56dce8066d4df022bf582ad5e`), which has the same reader at
the same address.

## Not done

* The original also puts the player's robot in the marked square of the results arena. Ours leaves
  the square empty.
