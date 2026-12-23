---
name: agent-time-estimate
description: Estimate how long agent work takes on Mack's machine with the `agent-time` CLI, which measures every task (jobs and subagent runs are tracked automatically) and refits itself. Load BEFORE you state any duration, effort or size for agent work ("how long will this take", "estimate this", "ETA", "is this a big job", sizing a plan), and whenever a plan or reply would say "N hours/days". Not for work Mack does by hand.
---

# agent-time-estimate

A tab's minutes left are the main agent's own estimate of its current goal,
made with the history in front of it (next section); every other number comes
from `agent-time`, never from your head. Every ask from Mack
opens a job and every subagent run a unit, automatically; the time each took
is measured (waiting on Mack, laptop sleep and pause-key pauses cut out) and every finished
task refits the model.

Who guesses better (Dec 2026, same checkpoints, typical miss): a main agent
beats the formula at every length (10-30 min left 1.8x against 2.4x, 30-120
min 2.2x against 3.3x, over 2 h 2.6x against 3.6x); a subagent is worse than it
(3.5x against 1.7x, and about twice too long), so subagents stay on the formula.

## Your current goal (main agent, every tab)

```sh
agent-time goal "<what done means now>" --step "<what>=<min>" \
  --step "+[sub] <alongside it, by a subagent>=<min>" --worst <min> [--why "<reason>"]
```

- Hooks ask for it about 3 min into a job, after a new ask from Mack, when a
  wave of subagents is back and when you run past it; ignored, calls are
  refused. `--brief` prints what they show: the open goal, your last goals
  estimate->actual, your track record, subagent run times.
- One goal: the next thing Mack would call done, not all the work after it.
  Split own steps over an hour. A step that is several subagent runs in
  sequence is their sum, not one run.
- Main agents run SHORT on long goals (the first one tried guessed 2 h 50 and
  was heading for 4 h 45): list the fix round, the full test run, merge
  conflicts and the install as steps.
- Changed? Same name again with new steps re-estimates what is LEFT (a raise
  needs `--why`). `--keep "<why>"` only if the number still holds after what
  you just learned, not because the goal is the same.
- A new name must say what became of the open one: `--last done` (every part
  finished; it is scored), `renamed` (the same goal, reworded or grown; clock
  and first estimate go on) or `dropped`.
- Not counted: waiting on Mack (between turns, or a question dialog open),
  sleep, pauses, waiting only on a timer.

## Describe your task (once, first batch, anything over a few minutes)

```sh
agent-time start "<what>" --kind K --size S [--agents N]
```

- Kinds: `implement review research verify gui other mixed`.
- Size = tool calls the WHOLE task will take, all agents together:
  `XS` <10, `S` 10-30, `M` 30-80, `L` 80-150, `XL` 150+ (or `--calls N`).
- `--agents`: subagents and tab children you plan to use (jobs only).
- It describes the job (or, from a subagent, the unit) already opened for
  you, and prints `~14m (p25 9m - p75 22m, p90 35m)`.
- One open job per tab. Another `start` in the same tab opens a new job
  (closing the previous one there and then; subagents still out move to
  the new job) only if Mack sent a prompt since the job was last
  described; otherwise it just describes the open job again (kind, size,
  description; elapsed time kept). So run `start` once per ask from Mack,
  not per step of one ask.
- Dropped or redirected by Mack: `agent-time abandon --reason "<why>"`.
  Nothing to do at the end: the next ask closes the job, SubagentStop the
  unit (`agent-time done` closes one early, if you want the record now). A
  subagent stopped without a SubagentStop (TaskStop, killed at a pause) is
  dropped from the data once its transcript has been quiet 30 awake minutes.

## "When will X be done?" (minutes left, now)

- **This tab's whole hand-back:** `agent-time etr` prints the minutes on
  stdout and ONE line on stderr saying what they are: which job (id,
  description, age, active time), what the number came from (each subagent
  or tab child out and its minutes left, plus your own remaining work after
  they return), how many asks Mack added since the job opened (their work is
  in the number only once you know it; no estimate sees asks to come), and
  whether the job is undescribed. Read that line before you quote the
  number; never quote it bare. `--quiet` drops the line, `--json` carries it
  as `basis`.
- **A named goal inside a long tab** ("build 11 on the phone", "deploy 3"),
  above all one you repeat: when you START working toward it, run
  `agent-time milestone "build 11"`. Starting the next one finishes the last
  (measured like the tab's job: its turns, minus waiting on Mack, sleep and
  pauses), `--done` finishes it, `--drop` drops it, `--list` shows the tab's.
  Then `agent-time etr --for "build 11"` answers from the tab's earlier
  milestones of the same series ("build 9", "build 10": the name without
  numbers, or `--series`), else every tab's. The first of a series says it
  is a guess; it is measured from then on. Milestones span jobs (Mack's
  prompt after a hand-back opens a new job, not a new milestone). They are
  the tab's: only its main agent starts or finishes one (a subagent is
  refused, exit 2); anyone in the tab can read one with `etr --for`.

## Sizing a plan

`agent-time estimate --kind K --size S --level unit` (or `--level job`)
gives minutes without recording anything. Build plans from units:

- **Waves.** Disjoint units run together; a wave lasts as long as its
  slowest unit (its p75 for the max of 3+). Plan ≤4 at once, 6-8 on AMSAP.
- **Review and fix.** A review unit per implement unit; ~2/3 need one fix
  round (a resumed subagent: agent-time prices follow-up rounds itself).
  One final review.
- **Verification.** chezmoi full suite ~9 min; targeted subsets 0.5-2 min;
  ~/.config/tmux suite 4-5 min; tmux-mcp `bun test` ~30 s; agent-ui
  incremental release build 12-33 s.
- **Orchestration.** ~3-5 min per wave plus ~5 min at the end.
- **Mack's steps, separately**: Touch ID <1 min (only while he's here);
  permission grant / login 1-3; plan approval 2-10; live look 2-5 each;
  restarting his terminal/app 1-5. One on the critical path while he may be
  away stops the work there: order everything else first.

Report: `Wall-clock ~X (L-H), critical path …; agent-hours …; Mack ~M min
(…); high end driven by …`. Never one bare number, never human-days.

## Under the hood

`agent-time stats` (fitted minutes vs prior, kind effects, how often actuals
landed inside the quoted range, the ETR correction, typed-ETR bias),
`agent-time list [--all]`, `agent-time backfill` (re-seed from subagent
transcripts, ~15 s). Log: ~/.local/state/agent-time/tasks.jsonl. Source:
chezmoi `dot_local/bin/executable_agent-time`; the hooks and the progress
tool's side live in ~/code/tmux-mcp (src/agent-time.ts).
