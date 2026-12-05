---
name: agent-time-estimate
description: Estimate how long work takes when Claude Code agents do it on Mack's machine, in agent time, not human-engineer hours. Gives the critical-path wall-clock, total agent-hours and Mack's own minutes (approvals, Touch ID, permission grants, restarts, live looks), using numbers measured from this machine's transcripts. Load BEFORE you state any duration, effort or size for agent work, such as "how long will this take", "estimate this", "ETA", "is this a big job", "how much work is X", sizing a plan, migration or refactor, or whenever a plan or reply would say "N hours/days". Not for work Mack does by hand, or for how long a past run took (read its timestamps).
---

# agent-time-estimate

Estimate in **agent time**. Human-pace numbers come from training data (tickets,
sprint plans) and run 5-20x long here. The incident behind this skill
(2026-12-04): a ~70-file mechanical terminal migration was quoted at "25-40 h".
Run by parallel subagents, it is about 1.5-3 h of wall-clock, most of it review
and test runs, plus a few minutes of Mack's time.

## Procedure

1. **Units.** Split the work the way you would dispatch it (CLAUDE.md "Coding
   work"): one subagent per unit, each owning its own files and postcondition.
   Size each unit by the **tool calls** it needs (reads, edits, commands,
   checks; count them, don't guess minutes). Bulk mechanical edits split by file
   set, about 20-25 files per implementer. Split any unit over ~150 calls: big
   units are the slow tail.
2. **Waves.** Units with disjoint files and no dependency run in the same wave.
   A wave lasts as long as its **slowest** unit, so use the p75 for the max of
   3+ parallel units. Concurrency cap: plan ≤4 at once (battery, usage limit);
   6-8 only on AMSAP. Sanity check at the end: agent-hours ÷ wall-clock lands
   around 1.7-2.5 on real sessions here, rarely above 3.
3. **Minutes per unit.** From the calibration table: by kind, or calls × 0.2 min
   (p75 0.25).
4. **Review and fix.** Each implement unit gets a reviewer. About 2/3 of
   implement units need at least one fix round; count one fix round plus a
   short re-review for each, two for risky units (the CLAUDE.md cap). Add one
   final whole-change review.
5. **Verification.** Add real runtimes of the suites, builds and live checks
   the postconditions need (table below). The orchestrator reruns each unit's
   postcondition itself, and those runs are serial on the critical path.
6. **Orchestrator overhead.** Writing briefs, reading diffs, integrating,
   committing: ~3-5 min per wave plus ~5 min at the end.
7. **Mack's steps, separately.** List each human-only step, its minutes of his
   attention, and whether it sits on the critical path. If it does and he may
   be away (class, asleep), say the work **stops there until he's back**, and
   order the plan to do everything that doesn't need him first.

   | Human step | His minutes |
   |---|---|
   | Touch ID for a `sudo` | <1, but only while he's at the Mac |
   | TCC / permission grant, login, 2FA | 1-3 |
   | Plan approval or a design decision | 2-10 (more if it's a real choice) |
   | Live look at a GUI result, "does this feel right" | 2-5 per look |
   | Restarting his terminal, app or tmux server, relogging | 1-5 |

8. **Report** (keep it short):

   ```
   Estimate: <scope>
   Wall-clock: ~X h (range L-H), critical path: <units in order>
   Agent-hours: ~A h across N agents, peak K at once
   Mack: ~M min (<steps>; <which one blocks, and when>)
   High end driven by: <the one risk, e.g. a second fix round on unit C,
     flaky live GUI test, unknown API>
   ```

   Low end = p50 everywhere. High end = p75/p90 plus one extra fix round on the
   riskiest unit and one rerun of the slowest suite. Round to 0.25 h. Never one
   bare number, and never human-days for agent work.

## Calibration (this machine)

Source: 1,228 subagent transcripts in `~/.claude/projects/*/*/subagents/`,
2026-10-15 to 2026-12-04, mostly Opus 5.5 and Fable 5.2. Minutes are the
**first round** of a run (dispatch to first report). Kinds come from the
dispatch description, so they are approximate.

| Unit kind | n | p25 | p50 | p75 | p90 | calls p50 |
|---|---|---|---|---|---|---|
| Implement (feature, fix, port, build) | 230 | 5 | 11 | 19 | 32 | 58 |
| Other coding units ("Unit B: ...") | 249 | 3 | 6 | 14 | 27 | 37 |
| Review of a unit's diff | 496 | 4 | 6 | 9 | 12 | 29 |
| Research / design / investigation | 177 | 3 | 5 | 7 | 14 | 30 |
| Verify / test run | 41 | 2 | 4.5 | 13 | 32 | 25 |
| GUI (cua:gui-operator, 48 runs) | 48 | - | 4 | 7 | 9 | ~30 |

| By tool calls in the round | p50 min | p75 min |
|---|---|---|
| <20 calls | 2 | 4 |
| 20-50 | 5.5 | 8 |
| 50-100 | 11.5 | 17 |
| 100-200 | 26 | 37 |
| 200+ | 32+ (one hit 75) | - |

- **Per tool call:** p50 0.18 min (~11 s), p75 0.25 min.
- **Follow-up rounds** (review-fix, continuation): implement p50 6, p75 11,
  p90 19 min; review re-check p50 3 min. 64% of implement units got at least
  one; p90 is 6 rounds for long-lived units.
- **Parallelism** (58 sessions with ≥3 subagents): agent-time ÷ time any agent
  was running, p50 1.65, p75 2.0, p90 2.8. Peak concurrency p50 3, p90 7, max 11.
- **GUI turn cap:** `cua:gui-operator` stops at 50 turns (plugin `maxTurns`);
  a GUI task over ~45 calls needs a continuation: +5 min.

### Suites and builds (pytest/cargo output in transcripts, 2026-11-10 to 12-04)

| Run | Wall-clock |
|---|---|
| chezmoi full suite, ~2,250 tests (`-n 8`, Dec 4-5) | 8.5-11.5 min (median 9) |
| chezmoi targeted subsets, 100-360 tests | 0.5-2 min |
| ~/.config/tmux suite, 600-700 tests (Nov-Dec) | 4-5 min (p10 3.5) |
| agent-ui `cargo build --release`, incremental | 12-20 s (max 33 s) |

Under load from other agents, suites run up to ~30% slower than these medians.

### Worked runs, 2026-12-04

| Task | Measured |
|---|---|
| tmux 3.8 compat verification (1 agent, 154 calls) | 31 min |
| Fix tmux 3.8 breakages (1 implementer, 220 calls) | 75 min + 12 min fix round |
| Independent reviewer of that diff | 28 min |
| Static audit + dynamic tests (2 in parallel) | 21 min wall-clock |
| Background GUI live test of a terminal app | 4.5 min |
| GUI investigation that hit the 50-turn cap | ~6 min + continuation |
| Typst notes system: 8 research agents, then 4 builders | research wave 7 min; build wave 12-22 min; 3 reviews 6-10 min; final review 7 min. ~1 h from Mack's go to done |
| Sidebar units A-D (4 implementers, staggered) | units 6-57 min first round; fix rounds 2-11 min; reviews 4-8 min |

### Example: the ~70-file terminal migration

Inventory first (1 research agent, ~5 min; done that day in 4.8 min). Then 3
implementers on ~23 files each (60-90 calls, p50 ~15 min, p75 ~25) in
parallel, 3 reviewers (6-12 min), one fix round (6-19 min), the full chezmoi
suite (9 min, maybe twice), a background GUI live check (5 min, +5 if it hits
the turn cap), the final review (10 min) and orchestration (~15 min).
Critical path about **1.5 h low, 2.75 h high**; ~4-6 agent-hours; Mack
~10-15 min (switching his default terminal, one live look), at the end.
High end: a second fix round after the live GUI test.

## Recalibrate

Rerun the measurement monthly or after a big change in models or workflow, and
replace the tables above with the new numbers and dates:

```sh
nice -n 15 python3 -I ~/.claude/skills/agent-time-estimate/calibrate.py 2026-11-01
```

It reads timestamps, tool names and dispatch descriptions only (no message
content), and takes ~10 s. Test runtimes:
`rg -o '[0-9]+ passed[^"\\]{0,60} in [0-9.]+s'` over recent transcripts.
Edit the chezmoi source (`dot_claude/skills/agent-time-estimate/`), not
`~/.claude/skills`.
