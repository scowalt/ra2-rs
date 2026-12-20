# Competition events

The Events tab of Team HQ lists the season's events. Picking one opens the original
`joinevent.gib` window; choosing a robot and pressing **Enter Event!** starts a run that the
player finishes round by round, resumes later or forfeits. Run `tools/event-check.sh` to play five
events through the real UI against a copy of the `Teams` folder; it saves screenshots and asserts
what Teams.txt holds afterwards.

## Bracket

`Events.txt` gives each event its rounds, bots per match, match type, arena and prizes
(`team_hq/event/spec.rs`). Sixteen teams enter: the player's team and the fifteen teams of
`AI/Teams.txt`. A 1v1 event is four rounds of single elimination. A four-bot event is two rounds:
four groups of four, then a final of the four group winners. The field is shuffled with a seed
saved in the run.

Each AI team sends the robot of the player's weight class, or its first robot. The player's match
runs in the shared battle runtime: the event's arena, the Exhibition default of five minutes,
the player in slot one, AI robots after. Matches between AI teams have no simulation: a seeded draw
picks each winner. A match that ends with no winner is replayed. Leaving a started match,
choosing End Match in the pause menu, or closing the game during a match counts as a loss.

Rounds won pick the prize: `Events.txt` lists `rounds + 1` prizes, the last for winning the event.

## Saved state

The run in progress lives in `Teams/Team{id}/Event.txt`, a versioned text file
(`team_hq/event/store.rs`). While it exists the team's `Robot In Event:` holds the robot's slot, and
that robot cannot be scrapped or replaced. A sidecar whose slot does not match `Robot In Event:` is
stale and ignored.

When a run ends, the team record in Teams.txt changes (`team_hq/event/settle.rs`):

| Field | Change |
| --- | --- |
| total events | +1, also for a forfeit |
| wins, losses | matches the player won and lost; a forfeit adds neither |
| events won | +1 when the event is won |
| highest score | the larger of its value and the best single match score of the event |
| fastest win | the smaller of its value and the quickest won match, in seconds |
| kills | opponents eliminated in matches the player won |
| points | + team points (the player's match scores added up) |
| prize list | the event's trophy `.tga` path, when the event is won |
| schedule | the event leaves the remaining list; the first change writes the nine events shown by default |
| `Robot In Event:` | back to -1 |

`ra2_formats::season` reads and writes these fields and leaves every other line of the record as it
was; the original Teams.txt and AI/Teams.txt round-trip byte for byte.

## Not done

* Prizes are not shown in 3D. The original results window stands in front of the
  `event_results` arena with the prize model; ours shows the window and the prize text on black.
* The end of a season is not implemented. After the last event of the schedule the schedule is
  cleared, so the next nine events are offered again and the season counter stays put.
* AI teams earn no league points for matches between themselves.
