---
name: mac-vitals
description: Query the lifetime usage record of Mack's MacBook (mac-vitals) — memory, swap, CPU by core type, GPU, disk, SSD wear, battery, power, network, front apps, top processes, presence, crashes — recorded every 5 minutes since 2026-12-03. Use for any question about how this Mac is or was being used, "was the 48GB / 2TB / 14-core spec worth it", "what's using my memory/CPU/disk/battery", "how much do I use my laptop", "what was the machine doing at <time>", "is the disk filling up", "how's the SSD / battery wearing", sizing the next laptop, or when asked about mac-vitals, its TUI, its sampler, or to mark an event on the timeline. Not for a live one-off reading with no history (use ps/vm_stat/top directly).
---

# mac-vitals

A LaunchAgent takes one snapshot of this Mac every 5 minutes into SQLite.
`mac-vitals` is the only door to it: a JSON API for you, a TUI for Mack.
Never read `~/.local/share/mac-vitals/vitals.db` with `sqlite3` directly; the
API already does the delta math (counters reset at boot, wrap, and skip sleep
gaps), and hand-rolled sums over raw counters come out wrong.

## Start here

```sh
mac-vitals api status                 # is it recording? how much history?
mac-vitals api summary --days 30      # every headline number for a range
mac-vitals api schema --pretty        # full reference: columns, metrics, resources, options, conventions
```

Check `status` first. `healthy:false` or a short history changes what you can
claim: recording began 2026-12-03 13:30 PT and nothing earlier exists, except
the SSD's own lifetime counters (`summary.storage.ssd`, since purchase on
2025-04-20).

`api schema` is the source of truth for names and units. Read it instead of
guessing a metric or column name; it needs no database and is one call.

## The API

`mac-vitals api <resource> [options]` prints one JSON document. Failure is
`{"error":{"code","message"}}` with exit 1 (bad usage: exit 2).

| Question | Call |
|---|---|
| Headline numbers for a period | `api summary [range]` |
| How a metric moved over time | `api series --metrics mem_used:max,p_busy_cores [range] [--bucket 1h]` |
| The state right now (last snapshot) | `api latest` |
| What uses the memory / the CPU | `api procs --by mem\|cpu [range] [--name claude]` |
| Which app was in front while he was there | `api apps [range]` |
| Reboots, sleeps, crashes, notes | `api events [range] [--types boot,report,note]` |
| Raw rows | `api samples [range] --cols ts,mem_used --order desc --limit 20` |
| Anything else | `api sql "SELECT ..."` (read-only; one SELECT/WITH) |
| Bulk dump | `api export --table sample --format csv\|jsonl [range]` |
| SSD lifetime, daily counters, notes | `api smart`, `api daily`, `api notes` |

Range, on every ranged resource: `--since T`, `--until T`, or `--days N`. `T`
is unix seconds, a local date or datetime (`2026-12-01`, `2026-12-01T14:30`),
or an age (`30m`, `24h`, `7d`, `4w`). Default is all time.

Units never vary: timestamps are unix seconds, sizes are bytes, durations
seconds, percentages 0–100. `null` means "not recorded", never zero.

`series` specs are `name` or `name:agg` (avg, min, max, sum, last, p50, p90,
p95, p99, count). Metrics have a kind: a `gauge` is a reading, a `rate` is an
average over the 5 minutes ending at that point, a `total` is an amount to
sum. Buckets with no samples are missing from the output: the Mac was asleep
or off.

To mark something on the timeline (a new workload, an OS upgrade, a config
change he will want to compare around):

```sh
mac-vitals note add "started running 20 agents overnight" --source claude
```

That and `mac-vitals sample` are the only writes. Don't run `sample` by hand;
an extra row is harmless but skews nothing useful.

## For Mack: the TUI

`mac-vitals tui` is what to point him at when he wants to look for himself.
Keys: `1`–`8` screens (Overview, Memory, CPU, Storage, Power, Apps, Processes,
Events), `[` `]` time range, `r` refresh, `?` help, `q` quit. Don't launch it
in your own shell: it is interactive and never exits. To see what he sees:

```sh
mac-vitals tui --snapshot /path/out.txt --screen memory --range 30d --size 120x36
```

`.txt` is plain text you can read; `.svg` keeps colour.

## Reading the numbers honestly

The machine: 14" MacBook Pro, M4 Pro, 10 performance + 4 efficiency cores,
20-core GPU, 48 GB, 2 TB, about $3,199 list. The cheaper options were 24 GB,
1 TB, and a chip with 8 performance cores, which is why the summary reports
time above 24/32/40 GB and `cpu.p_over_8_pct`.

- **Everything is a 5-minute view.** CPU figures are 5-minute averages, so a
  30-second build on all cores barely shows. "Never above 8 performance cores"
  means sustained load, not bursts. GPU and memory are point readings every
  5 minutes and can miss short peaks too.
- **Memory in use is not memory needed.** macOS fills what it has.
  `memory.used` above 24 GB says a 24 GB Mac would be compressing or swapping,
  not that it couldn't cope. Swap-out volume and `pressure_*_pct` are the
  evidence of actually running short.
- **Samples exist only while awake.** `coverage.awake_s` is samples × 300 s.
  Percentages are shares of awake time, not of the calendar.
- **Presence means recent keyboard or mouse input** (idle under 5 minutes).
  Agents that drive apps with synthetic input can register as him. Quote
  `presence.present_known_pct`, and say how much time has no presence recorded
  when `known_s` is well below `awake_s`.
- **Processes are top-10 only.** Each snapshot keeps the ten biggest by memory
  and by CPU, so a process outside the top ten is absent, not zero. `avg_rss`
  is the mean over the snapshots where it appeared; resident sizes double-count
  shared memory.
- **Projections need history.** Disk growth is null under about 7 days and
  "months until full" under about 14; treat both as a straight line through
  the range. Don't extrapolate battery or SSD life from a few days.
- **State the range and its size** with every figure ("over the last 30 days,
  212 awake hours"). With under a few days of data, say the result is early.

## When it isn't recording

`api status` shows `healthy`, the age of the last snapshot, the last collector
error, and whether the LaunchAgent is loaded. A snapshot older than 25 minutes
while the Mac has been awake means the sampler stopped.

- Errors go to `~/Library/Logs/mac-vitals.log` (empty when all is well).
- A `partial_sample` event means one collector failed and only its columns are
  null for that row; usually a macOS update changed a field.
- Restart: `launchctl kickstart -k gui/$(id -u)/com.mackhaymond.mac-vitals`.
- Gaps in the record are normal: the Mac was asleep.

## Where things live

- `~/.local/bin/mac-vitals` (sampler, report, API; `/usr/bin/python3`, stdlib
  only) and `~/.local/bin/mac-vitals-tui` (Textual, run by uv). Sources are in
  chezmoi: `dot_local/bin/executable_mac-vitals`, `executable_mac-vitals-tui`.
- Data: `~/.local/share/mac-vitals/vitals.db`. `MAC_VITALS_DB=/path` points
  every command at another file.
- Schedule: `~/Library/LaunchAgents/com.mackhaymond.mac-vitals.plist` (not in
  chezmoi).
- Tests and a synthetic-data generator: `~/.local/share/chezmoi/tests/mac-vitals/`
  (see its README). Run the tests after any change to the CLI; try changes
  against a generated DB, never the live one.

The sampler runs unattended for years. Changes to what `sample` collects must
stay additive, cheap (it takes 0.2 s) and unable to lose a row when one
collector fails. It must not read Desktop, Documents, Messages, Photos or
other privacy-protected folders: a background job doing that makes macOS
prompt him.
