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

## Team points

The game's help (`help_eventbracket.gib`) and manual say team points are scored for each round a
team wins, the final round scores the most, and they feed the league standings. They give no
numbers. **The numbers here are a guess:** winning round `r` (1-based) of a match between `b`
robots earns `10 x r x (b - 1)` points (`round_points` in `team_hq/event/run.rs`).

| Event | Rounds | Points per round | Winning the event |
| --- | --- | --- | --- |
| 1v1 | 4 | 10, 20, 30, 40 | 100 |
| four bots | 2 | 30, 60 | 90 |

The player keeps the points of every round won, also after a forfeit. AI teams earn the same
points for the rounds they win in the bracket, whether the match was drawn at random or played
against the player (a robot that beats the player, or takes the match when the player forfeits or
leaves, wins it). When the player's run ends, by defeat, forfeit or victory, the rest of the
bracket is drawn with the same seeded rule, so every round has its winners and the AI teams are
scored for all of them. The whole bracket is worth 260 points in a 1v1 event and 180 in a
four-bot event; the AI teams earn what the player did not.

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
| points | + the player's team points for the event |
| current rank, best rank | the player's place by the League tab's rule (one more than the AI teams with more points), written from the new points; best rank is the smaller of its value and the new rank, and a stored best rank outside 1-16 is replaced |
| opponent scores | + the points each AI team earned, on that team's place in the 15-number opponents line that the league standings read; written together with `points` |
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
* Team points and their per-round numbers are a guess (see above).
