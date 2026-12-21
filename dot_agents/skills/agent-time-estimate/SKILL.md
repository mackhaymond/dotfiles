---
name: agent-time-estimate
description: Estimate how long agent work takes on Mack's machine with the `agent-time` CLI, which measures every task (jobs and subagent runs are tracked automatically) and refits itself. Load BEFORE you state any duration, effort or size for agent work ("how long will this take", "estimate this", "ETA", "is this a big job", sizing a plan), and whenever a plan or reply would say "N hours/days". Not for work Mack does by hand.
---

# agent-time-estimate

Numbers come from `agent-time`, never from your head. Every ask from Mack
opens a job and every subagent run a unit, automatically; the time each took
is measured (waiting on Mack, laptop sleep and pause-key pauses cut out) and every finished
task refits the model. The progress tool already takes its ETR from it.
Agents' own typed ETRs ran ~2x long here (Dec 2026: actual remaining was
x0.48 the typed number, median).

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
