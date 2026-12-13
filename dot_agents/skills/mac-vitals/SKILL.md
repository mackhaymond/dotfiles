---
name: mac-vitals
description: The recorded history of how Mack's MacBook is used, read with the `mac-vitals` CLI. Every 5 minutes since 2026-12-03 it has recorded memory, swap, CPU by core type, GPU, disk space, SSD wear, battery, power draw, network, the frontmost app, the top processes, whether he was at the keyboard, and sleeps, reboots and crashes. Load for any question about how this Mac has behaved or been used over time, even when mac-vitals is not named, such as "why has my laptop been slow / hot / loud", "what's been eating my memory / CPU", "are all these agents too much for it", "was the 48GB / 2TB / 14-core spec worth it", "what should I get on my next laptop", "why did the battery drain", "how's the battery / SSD holding up", "is it bad to leave it plugged in", "is the disk filling up", "what was it doing overnight / at 3am", "did it crash or restart", "how many hours am I on it", "which apps do I use most". Also load for a slowdown happening now (to compare with normal), to note an event on its timeline ("note that I upgraded macOS"), and for work on mac-vitals itself (TUI, sampler, LaunchAgent). It knows when and how fast the disk filled but not which folders, so it is not for a per-folder breakdown or cleanup. Not for a bare live reading (ps, top, vm_stat), other machines, or Claude usage, tokens and limits.
---

# mac-vitals

A LaunchAgent takes one snapshot of this Mac every 5 minutes into SQLite.
`mac-vitals` is the only door to it: a JSON API for you, a TUI for Mack.

Never open `~/.local/share/mac-vitals/vitals.db` with `sqlite3`; use
`mac-vitals api sql` for ad-hoc queries. Columns of kind `counter` (CPU ticks,
swap, disk and network bytes) are raw since-boot values that reset and wrap:
never sum or difference them yourself, in `api sql` or anywhere. The derived
metrics in `series` and `summary` already do that math. `api sql` is right for
everything else (gauges, `front_app`, the JSON process columns).

## Start here

```sh
mac-vitals api status                 # is it recording? how much history?
mac-vitals api summary --days 30      # every headline number for a range
mac-vitals report --days 30           # the same summary as readable text
```

Check `status` first. `healthy:false` or a short history changes what you can
claim: recording began 2026-12-03 13:30 PT and nothing earlier exists, except
the SSD's own lifetime counters (`storage.ssd` in the summary, since new).

`summary` alone answers most questions, including the top apps and processes.
Before quoting a figure from it, read "Reading the numbers honestly" below.

## The API

`mac-vitals api <resource> [options]` prints one JSON document. Failure is
`{"error":{"code","message"}}` with exit 1 (bad usage: exit 2).

| Question | Call |
|---|---|
| Headline numbers for a period | `api summary [range]` |
| How a metric moved over time | `api series --metrics mem_used:max,p_busy_cores [range] [--bucket 1h]` |
| Metric names for `series` | `api metrics` |
| The last snapshot (up to 5 minutes old) | `api latest` |
| What uses the memory / the CPU | `api procs --by mem\|cpu [range] [--name claude]` |
| Which processes write to the SSD | `api writers [range] [--top N] [--name bird]` |
| Which app was in front while he was there | `api apps [range]` |
| Reboots, sleeps, crash reports, notes | `api events [range] [--types boot,gap,report,note]` |
| Raw rows | `api samples [range] --cols ts,mem_used --order desc --limit 20` |
| Anything else | `api sql "SELECT ..."` (read-only; one SELECT/WITH) |
| Bulk dump | `api export --table sample\|daily\|smart\|note\|write_windows\|disk_writers --format csv\|jsonl [range]` |
| SSD lifetime, daily counters, notes | `api smart`, `api daily`, `api notes` |
| Every column, metric, key and option | `api schema` (about 40 KB; send it to a file and search it) |

Range, on every resource except `schema`, `status`, `latest`, `metrics` and
`sql`: `--since T`, `--until T` (since inclusive, until exclusive), or
`--days N`. `T` is unix seconds, a local date or datetime (`2026-12-01`,
`2026-12-01T14:30`), or an age (`30m`, `24h`, `7d`, `4w`). Default is all
time.

Timestamps are unix seconds. Add `--iso` to get a local-time `time` field
beside each `ts`; in `api sql` use `datetime(ts,'unixepoch','localtime')`.

Units: sizes are bytes, durations seconds, percentages 0–100, power W, energy
Wh. `null` means "not recorded", never zero. **Memory is shown in binary GB**
(divide by 2^30: 48 GB installed is 51539607552 bytes, and the 24/32/40 GB
thresholds are binary too). **Disk is shown in decimal GB/TB** (divide by
10^9), as Finder does. Use the same convention so your figures match the TUI
and the report.

`series` specs are `name` or `name:agg` (avg, min, max, sum, last, p50, p90,
p95, p99, count). A `gauge` metric is a reading, a `rate` is an average over
the 5 minutes ending at that point, a `total` is an amount to sum. Buckets
with no samples are missing from the output: the Mac was asleep or off.

`samples` returns the oldest 1,000 rows of the range unless you pass
`--limit` and `--order desc`; check its `truncated` flag. `sql` stops at
10,000 rows or 20 seconds.

**What was it doing at a given time:**

```sh
mac-vitals api samples --since 2026-12-03T15:30 --until 2026-12-03T16:30 --iso \
  --cols ts,front_app,user_idle_s,lid_closed,on_ac,batt_pct,top_cpu
mac-vitals api series --since 2026-12-03T15:30 --until 2026-12-03T16:30 --iso \
  --bucket raw --metrics mem_used,cpu_busy_cores,p_busy_cores,gpu_util,present
mac-vitals api events --since 2026-12-03T15:30 --until 2026-12-03T16:30 --iso
```

`front_app` "loginwindow" with `lid_closed` 1 is a locked Mac with the lid
shut that is still awake (agents keep it up).

**What the record cannot tell you:** which folders or files fill the disk (it
has one total; use `du` for that, and this record for when it grew), which app
drains the battery (power is whole-system; the top CPU processes are the
nearest proxy), per-process network or GPU, which files a process wrote
(`writers` names the process, not the paths), the exact time of a crash (see
below), and anything before 2026-12-03 (`writers` reaches back to about
2026-12-05, the oldest report macOS still kept).

## Writing to it

```sh
mac-vitals note add "upgraded macOS to 27.2" --source claude          # now
mac-vitals note add "started 20 agents overnight" --at 3h --source claude   # 3 hours ago
```

Add a note when Mack asks, or when you have just made a machine-wide change
that will shift the numbers (an OS upgrade, a new always-on daemon), and tell
him you did. Don't note routine work. Notes show up in `api notes` and
`api events`. Don't run `mac-vitals sample` yourself; the LaunchAgent does.

## For Mack: the TUI

`mac-vitals tui` is what to point him at when he wants to look for himself.
Keys: `1`–`8` screens (Overview, Memory, CPU, Storage, Power, Apps, Processes,
Events), `[` `]` time range, `r` refresh, `?` help, `q` quit. It opens on the
last 24 hours. Don't launch it in your own shell: it is interactive and never
exits. To see what he sees:

```sh
mac-vitals tui --snapshot /path/out.txt --screen memory --range 30d --size 120x36
```

`.txt` is plain text you can read; `.svg` keeps colour.

## Reading the numbers honestly

Every number here is a reading taken every 5 minutes on an awake machine.
Before quoting one, ask two things: what could have happened between
snapshots or while it slept, and what the percentage is a share of. The cases
below are that question answered for the figures most often misread. Give
Mack a verdict first, then the one or two caveats that could change it; don't
attach every caveat to every number.

The machine: 14" MacBook Pro, M4 Pro, 10 performance + 4 efficiency cores,
20-core GPU, 48 GB, 2 TB, bought 2025-04-20, about $3,199 list. The cheaper
options were 24 GB, 1 TB, and a chip with 8 performance cores, which is why
the summary has `memory.over_pct` (time above 24, 32 and 40 GB) and
`cpu.p_over_8_pct`.

- **CPU figures are 5-minute averages.** A 30-second build on all cores barely
  shows. "Never above 8 performance cores" means sustained load, not bursts.
  GPU and memory are point readings and can miss short peaks too.
- **Memory in use is not memory needed.** macOS fills what it has. Time above
  24 GB says a 24 GB Mac would be compressing or swapping then, not that it
  couldn't cope. Swap-out volume (`memory.swapout_bytes`) and
  `pressure_warn_pct` are the evidence of actually running short.
- **`swap_used` lingers.** It is how much swap is occupied, and it stays for
  days after one past episode, including from before the range. Several GB of
  swap with zero swap-out and zero pressure in the range means nothing is
  short now.
- **Snapshots exist only while awake.** `coverage.awake_s` is the time
  covered by snapshots, and most percentages are shares of snapshots, not of
  the calendar. A `gap` event is the Mac asleep or off; the record can't tell
  which.
- **Presence means recent keyboard or mouse input** (idle under 5 minutes).
  Agents that drive apps with synthetic input can register as him. Quote
  `presence.present_known_pct`, and say how much time has no presence recorded
  when `known_s` is well below `awake_s`.
- **Process rows are summed by name, top 10 only.** `claude` at 6 GB is all
  the claude processes together (`claude_procs` says how many), not one
  session. Each snapshot keeps the ten biggest names by memory and by CPU, so
  a process outside the top ten is absent, not zero. Resident sizes
  double-count shared memory.
- **Crash and stability data is daily.** New panic, out-of-memory-kill and
  crash reports are counted once a day; a `report` event carries the time of
  that check, not of the crash. "Nothing crashed in the last 6 hours" is not
  something this record can say.
- **Two different "bytes written".** `storage.written_bytes` is disk traffic
  within the range; `storage.ssd.written_bytes` is the drive's lifetime total,
  whatever the range.
- **Per-process disk writes come in whole days, a day late.** `api writers`
  and `storage.writers` are macOS's own daily "disk writes" reports: each is
  one window of about 24 hours that ends at no fixed time of day, and it is
  recorded at the next daily check. A range picks the windows that end in it
  and never cuts one, so quote `coverage` (or `start_ts`/`end_ts`), not the
  range: the last hours before now are usually not in yet. Names are as macOS
  prints them, all processes of a name summed (`zen (Zen)`, `node`; a bare
  version such as `2.1.345` is a claude binary). The byte counts are what each
  process asked to write, asleep time included, so their total is of the same order as
  `storage.written_bytes` for the same days but never equal to it.
- **Disk used includes purgeable space and local snapshots**, so it runs
  higher than Finder's "available" suggests. Growth is null under about 7 days
  of data and "months until full" under about 14; both are a straight line
  through the range, not a forecast. Don't extrapolate battery or SSD life
  from a few days either.
- **Power has no valid data before 2026-12-03 19:16 PT** (the first method
  was wrong and those rows read null). `power_w` is the machine's own draw,
  excluding what goes into the battery. On battery it comes from the
  battery's own charge counter (checked against a real discharge on
  2026-12-03: 23 W against 24 W from current x voltage).
- **Name the range once per answer** ("over the last 30 days, 212 awake
  hours"). With under about a week of data, say once that the result is
  early, and still give your best reading.

## When it isn't recording

`api status` shows `healthy`, the age of the last snapshot, the last collector
error, and whether the LaunchAgent is loaded. A snapshot older than 25 minutes
while the Mac has been awake means the sampler stopped.

- A second LaunchAgent runs `mac-vitals watchdog` every hour. When recording
  has stopped (no snapshot for 25 minutes after one kick of the sampler, or an
  hour of partial snapshots) it sends Mack a macOS notification and a tmux
  toast, repeats once a day, and tells him when recording is back. So if he
  mentions a "mac-vitals stopped recording" alert, start with `api status`.
  `mac-vitals watchdog --dry-run` shows what it sees; `--test` sends a sample
  alert.
- Errors go to `~/Library/Logs/mac-vitals.log` (empty when all is well).
- A `partial_sample` event means one collector failed and only its columns are
  null for that row; usually a macOS update changed a field. `timed out` or
  `not run: the sample's 30 s budget is spent` in its errors means the Mac was
  too loaded to answer (all of a sample's commands share 30 seconds).
- If it has stopped, restart it and tell Mack:
  `launchctl kickstart -k gui/$(id -u)/com.mackhaymond.mac-vitals`. Still
  answer from the history that exists.

## Changing mac-vitals itself

Skip this unless you are editing the tool.

- Sources are in chezmoi; edit those, not the installed files:
  `dot_local/bin/executable_mac-vitals` (sampler, report, API;
  `/usr/bin/python3`, stdlib only) and `executable_mac-vitals-tui` (Textual,
  run by uv). The TUI gets all data from the API and never reads SQLite.
- Data: `~/.local/share/mac-vitals/vitals.db`. `MAC_VITALS_DB=/path` points
  every command at another file.
- Schedule: two LaunchAgents, `com.mackhaymond.mac-vitals` (sampler, every
  5 minutes) and `com.mackhaymond.mac-vitals-watchdog` (hourly). Both plists
  are written and loaded by the chezmoi script
  `.chezmoiscripts/run_onchange_after_mac-vitals-launchagents.sh.tmpl`; change
  them there, never in `~/Library/LaunchAgents`. SSD counters need `smartctl`
  (Homebrew smartmontools); alerts use `terminal-notifier`.
- The recorded history is not in chezmoi. Moving to a new Mac means copying
  `~/.local/share/mac-vitals/` over by hand.
- Tests and a synthetic-data generator: `~/.local/share/chezmoi/tests/mac-vitals/`
  (see its README). Run the tests after any change to the CLI; try changes
  against a generated DB, never the live one.

The sampler runs unattended for years. Changes to what `sample` collects must
stay additive, cheap (it takes 0.2 s) and unable to lose a row when one
collector fails. It must not read Desktop, Documents, Messages, Photos or
other privacy-protected folders: a background job doing that makes macOS
prompt him.
