#!/usr/bin/python3
"""make_fixture.py: write a synthetic mac-vitals database for UI work and tests.

  /usr/bin/python3 make_fixture.py OUT.db [--days N] [--seed S] [--end UNIX]

Python 3.9 stdlib only. The output is a pure function of (days, seed, end):
the same three values give a byte-for-byte identical set of rows, whatever the
machine's time zone (the daily rhythm uses a fixed UTC-8 clock). `--end`
defaults to now, so `api status` sees a fresh sampler; tests pin it.

Tables: sample, smart, daily, note, with the columns of the real DB.
Alongside OUT.db it writes OUT.db.truth.json: totals worked out by this file's
own reading of CONTRACT.md (see compute_truth), not by the CLI.

What is in the data (default 60 days, ~9.5k samples):
  * a sample every 300 s while awake only. Each awake stretch has its own
    phase, so samples are not on a global 300 s grid. Nights and naps are
    gaps; two multi-day off periods (>= 20 days), one (>= 6 days).
  * a few single and double missed samples (600 s and 900 s apart: still an
    interval) and triple misses (1200 s: a gap).
  * the LAST sample's ts is exactly --end, and the last 3 h are awake.
  * 7 boots by default: the first boot predates the data, one boot follows
    each off period, four happen mid-session (300 s between samples, but
    boot_ts changes, so that pair is NOT an interval). Every cumulative
    counter restarts at a boot.
  * uint32 wraps of the CPU tick counters inside a boot: the aggregate
    cpu_idle wraps in the first boot (v1 era), and in a later v2 boot the
    aggregate cpu_idle, core 5's idle and core 0's user counters all wrap.
  * the first 15 % of samples are "v1": every column from n_ecores on is
    NULL. The next 15 % have the v2 columns but not the v3 power columns
    (batt_ma .. power_in_acc_n): only the old, unused sys_power_mw /
    power_acc / power_acc_n, so power_w is null there. top_cpu is also NULL
    on the first sample after a boot or a gap.
  * six bursts of off-schedule samples (5 to 100 s after a regular one), for
    the time-weighting rule: such a sample weighs ts - prev_ts, not 300 s.
  * counters keep running while asleep (dark wakes: network, disk, a few
    ticks), so a reader that does not exclude gaps gets larger totals.
  * memory 20 to 44.6 GB of 48 GB with a daily ramp; two pressure episodes
    (pressure 2/4, swap_used climbing, heavy swapouts, python3 ballooning).
  * CPU mostly idle, with bursts where more than 8 of the 10 P-cores are
    busy; cores 0..3 are the E-cores. GPU low with a few video stretches.
  * disk_used growing ~1.2 GB/day with noise, purges and big downloads.
  * battery sessions (on_ac, batt_pct, cycles ticking up, nominal capacity
    drifting down), adapter_w NULL on battery. The v3 power columns are
    physically consistent: batt_raw_mah falls on battery at the simulated
    load and rises while charging, batt_ma is the matching current, the
    adapter input is load + charge power (its accumulator counts zeros on
    battery), batt_mv follows the charge. batt_power_acc / batt_dis_acc
    (stored, unused) are deliberately wrong by 25 W and 2x.
  * presence (user_idle_s), lid_closed on docked stretches, front apps, top
    memory and CPU processes.
  * about ten partial samples: `errors` set and that collector's columns NULL.
  * a daily row and a smart row about once a day; new_reports names of every
    kind (panic, jetsam, crash, diag, stall, other); SMART counters monotonic.
  * five notes.
"""
import argparse
import json
import os
import random
import sqlite3
import sys
import time

INTERVAL = 300
PAGE = 16384
GB = 1024 ** 3
MB = 1024 ** 2
U32 = 2 ** 32
MEM_TOTAL = 51539607552
NCPU = 14
N_ECORES = 4
DISK_TOTAL = 1995218165760
TZ_OFF = -8 * 3600  # fixed clock for the daily rhythm (keeps output TZ-independent)
PRESENT_IDLE_S = 300

SAMPLE_COLS = [
    ("ts", "INTEGER PRIMARY KEY"), ("boot_ts", "INTEGER"),
    ("ncpu", "INTEGER"), ("mem_total", "INTEGER"),
    ("load1", "REAL"), ("load5", "REAL"), ("load15", "REAL"),
    ("cpu_user", "INTEGER"), ("cpu_sys", "INTEGER"), ("cpu_idle", "INTEGER"), ("cpu_nice", "INTEGER"),
    ("mem_used", "INTEGER"), ("mem_app", "INTEGER"), ("mem_wired", "INTEGER"), ("mem_compressed", "INTEGER"),
    ("mem_cached", "INTEGER"), ("swap_used", "INTEGER"), ("swapins", "INTEGER"), ("swapouts", "INTEGER"),
    ("pressure", "INTEGER"),
    ("gpu_util", "INTEGER"),
    ("disk_total", "INTEGER"), ("disk_used", "INTEGER"),
    ("io_read", "INTEGER"), ("io_written", "INTEGER"),
    ("on_ac", "INTEGER"), ("batt_pct", "INTEGER"), ("batt_cycles", "INTEGER"),
    ("batt_nominal", "INTEGER"), ("batt_design", "INTEGER"), ("batt_temp_c", "REAL"),
    ("claude_procs", "INTEGER"),
    ("top_procs", "TEXT"),
    ("errors", "TEXT"),
    # v2
    ("n_ecores", "INTEGER"), ("core_ticks", "TEXT"), ("top_cpu", "TEXT"), ("nprocs", "INTEGER"),
    ("user_idle_s", "REAL"), ("front_app", "TEXT"), ("lid_closed", "INTEGER"), ("thermal", "INTEGER"),
    ("sys_power_mw", "INTEGER"), ("power_acc", "INTEGER"), ("power_acc_n", "INTEGER"),
    ("adapter_w", "INTEGER"), ("net_in", "INTEGER"), ("net_out", "INTEGER"),
    ("gpu_mem_inuse", "INTEGER"), ("gpu_mem_alloc", "INTEGER"),
    ("pageins", "INTEGER"), ("compressions", "INTEGER"), ("decompressions", "INTEGER"),
    # v3: power from the battery gauge and the adapter input
    ("batt_ma", "INTEGER"), ("batt_mv", "INTEGER"), ("batt_raw_mah", "INTEGER"),
    ("power_in_mw", "INTEGER"), ("power_in_acc", "INTEGER"), ("power_in_acc_n", "INTEGER"),
    # stored but used by no metric; the fixture fills them with values that would change power_w
    ("batt_power_acc", "INTEGER"), ("batt_power_acc_n", "INTEGER"),
    ("batt_dis_acc", "INTEGER"), ("batt_dis_acc_n", "INTEGER"),
]
COLS = [c for c, _ in SAMPLE_COLS]
V2_COLS = COLS[COLS.index("n_ecores"):]
V3_COLS = COLS[COLS.index("batt_ma"):]
CONTRACT_COLS = list(COLS)
JSON_COLS = ("top_procs", "core_ticks", "top_cpu")

SCHEMA = """
CREATE TABLE sample (%s);
CREATE TABLE smart (
  ts INTEGER PRIMARY KEY,
  written_bytes INTEGER, read_bytes INTEGER,
  power_on_hours INTEGER, power_cycles INTEGER,
  pct_used INTEGER, unsafe_shutdowns INTEGER, temp_c INTEGER
);
CREATE TABLE daily (
  ts INTEGER PRIMARY KEY, boot_ts INTEGER,
  sleeps INTEGER, dark_wakes INTEGER, user_wakes INTEGER,
  panics INTEGER, jetsams INTEGER, crashes INTEGER,
  resource_diags INTEGER, shutdown_stalls INTEGER,
  new_reports TEXT
);
CREATE TABLE note (ts INTEGER, text TEXT, source TEXT);
""" % ", ".join("%s %s" % c for c in SAMPLE_COLS)

# what each failed collector leaves NULL (mirrors take_sample's grab() labels)
ERROR_KINDS = [
    ("battery: Command '['/usr/sbin/ioreg', '-a', '-r', '-n', 'AppleSmartBattery']' timed out after 30 seconds",
     ["on_ac", "batt_pct", "batt_cycles", "batt_nominal", "batt_design", "batt_temp_c",
      "sys_power_mw", "power_acc", "power_acc_n", "adapter_w",
      "batt_ma", "batt_mv", "batt_raw_mah", "power_in_mw", "power_in_acc", "power_in_acc_n",
      "batt_power_acc", "batt_power_acc_n", "batt_dis_acc", "batt_dis_acc_n"]),
    ("gpu: Command '['/usr/sbin/ioreg', '-a', '-r', '-d', '1', '-c', 'IOAccelerator']' timed out after 30 seconds",
     ["gpu_util", "gpu_mem_inuse", "gpu_mem_alloc"]),
    ("vm: 'Anonymous pages'",
     ["mem_used", "mem_app", "mem_wired", "mem_compressed", "mem_cached",
      "swapins", "swapouts", "pageins", "compressions", "decompressions"]),
    ("cpu: host_statistics kr=5", ["cpu_user", "cpu_sys", "cpu_idle", "cpu_nice"]),
    ("cores: host_processor_info kr=5", ["core_ticks", "n_ecores"]),
    ("ps: Command '['/bin/ps', '-axo', 'pid=,time=,rss=,comm=']' timed out after 30 seconds",
     ["claude_procs", "top_procs", "top_cpu", "nprocs"]),
    ("net: Command '['/usr/sbin/netstat', '-ibn']' timed out after 30 seconds", ["net_in", "net_out"]),
    ("io: Command '['/usr/sbin/ioreg', '-a', '-r', '-c', 'IOBlockStorageDriver', '-k', 'Statistics']' "
     "returned non-zero exit status 1.", ["io_read", "io_written"]),
    ("idle: list index out of range; front: Command '['/usr/bin/lsappinfo', 'front']' timed out after 30 seconds",
     ["user_idle_s", "front_app"]),
    ("swap: list index out of range; gpu: 'PerformanceStatistics'",
     ["swap_used", "gpu_util", "gpu_mem_inuse", "gpu_mem_alloc"]),
]

FRONT_APPS = [("WezTerm", 55), ("Zen", 20), ("Spark", 5), ("Claude", 5), ("Messages", 3), ("Finder", 2),
              ("Granola", 2), ("Traktor Pro 4", 2), ("Preview", 2), ("Google Chrome", 2), ("System Settings", 1),
              ("Music", 1)]

# name: (base GiB, spread GiB)
MEM_PROCS = [
    ("node", 1.8, 0.7), ("wezterm-gui", 1.6, 0.35), ("zen", 1.7, 1.2), ("plugin-container", 2.0, 1.0),
    ("com.apple.WebKit.WebContent", 1.5, 0.5), ("Spark Mail Helper (Renderer)", 0.5, 0.1), ("Spark", 0.45, 0.1),
    ("nvim", 0.5, 0.2), ("WindowServer", 0.85, 0.35), ("python3", 0.75, 0.45),
    ("language_server_macos_arm", 0.42, 0.06), ("Claude Helper (Renderer)", 0.75, 0.15), ("tmux", 0.2, 0.05),
    ("mds_stores", 0.32, 0.12), ("Granola Helper (Renderer)", 0.5, 0.1), ("tinymist", 0.3, 0.1),
    ("rust-analyzer", 0.3, 1.4), ("Traktor Pro 4", 0.1, 1.0), ("bztransmit", 0.25, 0.9),
]
# name: weight of the busy CPU seconds
CPU_PROCS = [
    ("claude", 25), ("node", 15), ("WindowServer", 10), ("wezterm-gui", 8), ("zen", 8), ("python3", 7),
    ("kernel_task", 5), ("nvim", 3), ("tmux", 3), ("mds_stores", 3), ("Spark", 2), ("tinymist", 2),
    ("plugin-container", 4), ("rg", 1), ("grep", 1), ("bash", 1), ("git", 1), ("coreaudiod", 1),
]


def local_day_start(t):
    return (int(t) + TZ_OFF) // 86400 * 86400 - TZ_OFF


def local_hour(t):
    return ((t + TZ_OFF) % 86400) / 3600.0


def subtract(segs, a, b):
    out = []
    for s, e in segs:
        if e <= a or s >= b:
            out.append((s, e))
            continue
        if s < a:
            out.append((s, a))
        if e > b:
            out.append((b, e))
    return out


def build_timeline(rng, start, end, days):
    """Awake stretches -> sorted sample timestamps. Returns (ts list, off periods, docked flag per ts)."""
    span = end - start
    segs = []
    t = local_day_start(start) - 86400
    while t < end:
        wake = t + rng.uniform(7.0, 9.5) * 3600
        sleep = t + rng.uniform(23.0, 25.5) * 3600
        cuts = []
        for _ in range(rng.choice([0, 1, 1, 2, 2, 3])):
            a = rng.uniform(wake + 1800, sleep - 3 * 3600)
            cuts.append((a, a + rng.uniform(20, 150) * 60))
        cur = wake
        for a, b in sorted(cuts):
            if a > cur:
                segs.append((cur, a))
            cur = max(cur, b)
        if sleep > cur:
            segs.append((cur, sleep))
        t += 86400
    offs = []
    if days >= 20:
        offs = [(start + 0.30 * span, start + 0.30 * span + 2.3 * 86400),
                (start + 0.62 * span, start + 0.62 * span + 3.6 * 86400)]
    elif days >= 6:
        offs = [(start + 0.50 * span, start + 0.50 * span + 1.2 * 86400)]
    offs = [(int(a), int(b)) for a, b in offs]
    for a, b in offs:
        segs = subtract(segs, a, b)
    tail = end - 3 * 3600
    segs = subtract(subtract(segs, -1e18, start), tail, 1e18)
    segs = sorted((int(s), int(e)) for s, e in segs if e - s >= 900)
    # the last 3 h are awake and end exactly on `end`; glue a stretch that runs into them
    if segs and segs[-1][1] >= tail - 1:
        tail = segs.pop()[0]
    stamps = []  # (ts, docked)
    for s, e in segs:
        docked = 1 if rng.random() < 0.12 else 0
        for x in range(s, e, INTERVAL):
            stamps.append((x, docked))
    k = (end - max(tail, start)) // INTERVAL
    for j in range(k, -1, -1):
        stamps.append((end - j * INTERVAL, 0))
    # missed samples: single (600 s), double (900 s, still an interval), triple (1200 s, a gap)
    n = len(stamps)
    drop = set()
    forced = {int(n * 0.26): 1, int(n * 0.35): 2, int(n * 0.44): 3, int(n * 0.58): 1, int(n * 0.67): 2,
              int(n * 0.86): 3}
    i = 5
    while i < n - 8:
        r = rng.random()
        run = forced.get(i, 0) or (1 if r < 0.004 else 2 if r < 0.006 else 3 if r < 0.007 else 0)
        for j in range(run):
            drop.add(i + j)
        i += run + 2 if run else 1
    stamps = [s for i, s in enumerate(stamps) if i not in drop]
    # off-schedule samples: someone ran `mac-vitals sample` by hand, seconds or a minute after a regular one
    m = len(stamps)
    extra = []
    for f, offsets in ((0.07, (7, 21)), (0.28, (7, 21)), (0.50, (60,)), (0.66, (5, 12, 40, 100)),
                       (0.77, (7,)), (0.95, (30, 90))):
        i = int(f * m)
        if 0 < i < m - 8 and stamps[i + 1][0] - stamps[i][0] == INTERVAL:
            extra += [(stamps[i][0] + o, stamps[i][1]) for o in offsets]
    stamps = sorted(stamps + extra)
    return [s[0] for s in stamps], offs, [s[1] for s in stamps]


def pick(rng, weighted):
    total = sum(w for _, w in weighted)
    r = rng.uniform(0, total)
    for name, w in weighted:
        r -= w
        if r <= 0:
            return name
    return weighted[-1][0]


def report_name(kind, t, rng):
    stamp = time.strftime("%Y-%m-%d-%H%M%S", time.gmtime(t + TZ_OFF))
    if kind == "panic":
        return "panic-full-%s.0002.panic" % stamp
    if kind == "jetsam":
        return "JetsamEvent-%s.ips" % stamp
    if kind == "crash":
        return "%s-%s.ips" % (rng.choice(["zen", "Spark", "node", "wezterm-gui", "Granola", "python3.9"]), stamp)
    if kind == "diag":
        return "%s_%s_Mac.%s_resource.diag" % (rng.choice(["python3", "node", "mds_stores", "Spark"]), stamp,
                                              rng.choice(["cpu", "wakeups", "diskwrites"]))
    if kind == "stall":
        return "shutdown_stall_%s.shutdownStall" % stamp
    return "Analytics-%s.core_analytics" % stamp


def generate(out, days, seed, end):
    rng = random.Random(seed)
    start = end - days * 86400
    ts_list, offs, docked = build_timeline(rng, start, end, days)
    n = len(ts_list)
    if n < 20:
        raise SystemExit("too few samples (%d); use --days >= 1" % n)
    v1_n = int(0.15 * n)
    v2_n = int(0.30 * n)

    # ---- boots
    boot_at = {0: ts_list[0] - int(rng.uniform(1.5, 3.0) * 86400)}
    for a, b in offs:
        for i, t in enumerate(ts_list):
            if t >= b:
                if i:
                    boot_at[i] = t - rng.randint(40, 250)
                break
    for f in (0.22, 0.48, 0.71, 0.90):
        i = int(f * n)
        while i < n - 1 and (i in boot_at or ts_list[i] - ts_list[i - 1] != INTERVAL):
            i += 1
        if 0 < i < n - 1 and i not in boot_at:
            boot_at[i] = ts_list[i] - rng.randint(40, 250)
    boot_idx = sorted(boot_at)
    wrap_all = boot_idx[0]            # aggregate cpu_idle wraps (v1 era)
    wrap_cores = None                 # aggregate + per-core wraps (v2 era)
    for i in boot_idx:
        if i >= int(0.48 * n):
            wrap_cores = i
            break

    def boot_len(i):
        later = [j for j in boot_idx if j > i]
        return (later[0] if later else n) - i

    # ---- episodes (by sample index)
    pressure_ep = set()
    for f in (0.40, 0.80):
        for i in range(int(f * n), min(n, int(f * n) + 30)):
            pressure_ep.add(i)
    burst = {}
    gpu_ep = set()
    i = 0
    forced_burst = int(0.55 * n)
    while i < n:
        if i == forced_burst or rng.random() < 0.002:
            for j in range(i, min(n, i + (12 if i == forced_burst else rng.randint(3, 15)))):
                burst[j] = "full"
        elif rng.random() < 0.004:
            for j in range(i, min(n, i + rng.randint(2, 8))):
                burst.setdefault(j, "half")
        if rng.random() < 0.004:
            for j in range(i, min(n, i + rng.randint(4, 20))):
                gpu_ep.add(j)
        i += 1
    partial = {}
    for k, f in enumerate((0.18, 0.24, 0.31, 0.37, 0.46, 0.52, 0.63, 0.74, 0.83, 0.93)):
        partial[int(f * n) + 2] = ERROR_KINDS[k % len(ERROR_KINDS)]

    # ---- walk
    c = {}                # cumulative counters of the current boot
    cores = []
    present, idle, app = True, 20.0, "WezTerm"
    act = 0.5
    mem_walk, swap_gb = 0.0, 0.4
    load5 = load15 = 1.5
    claude_n = 6
    disk_used = 1.240e12
    on_ac, batt, discharged, cycles0 = 1, 100.0, 37.0, 361
    raw_mah, batt_mv = 5592.0, 12800
    nominal0 = 5592
    awake_in_boot = 0
    sleeps = dark = wakes = 0
    lifetime_written, lifetime_read = 46.10e12, 77.55e12
    power_cycles, unsafe, poh0 = 455, 52, 1170
    last_daily = last_smart = None
    pending_reports = []
    rows, daily_rows, smart_rows = [], [], []
    summary = {"boots": len(boot_idx)}

    for i, ts in enumerate(ts_list):
        dt = ts - ts_list[i - 1] if i else INTERVAL
        gap = i > 0 and dt > 3 * INTERVAL
        new_boot = i in boot_at
        if new_boot:
            boot_ts = boot_at[i]
            up = ts - boot_ts
            awake_in_boot = 0
            sleeps = dark = wakes = 0
            if i:
                power_cycles += 1
                if power_cycles % 3 == 0:  # every third reboot is a panic
                    unsafe += 1
                    pending_reports.append("panic")
                else:
                    pending_reports.append("stall" if rng.random() < 0.5 else "crash")
            long_up = i == 0
            k = 60.0 if long_up else 1.0
            c = {"swapins": int(210000 * (k - 1)), "swapouts": int(380000 * (k - 1)),
                 "pageins": int(200000 * k), "compressions": int(900000 * (k - 1)),
                 "decompressions": int(600000 * (k - 1)),
                 "io_read": int(rng.uniform(3, 6) * GB * k), "io_written": int(rng.uniform(0.5, 1.0) * GB * k),
                 "net_in": int(rng.uniform(5, 50) * MB * k), "net_out": int(rng.uniform(2, 20) * MB * k),
                 "power_acc": int(21000 * up / 10), "power_acc_n": int(up / 10),
                 "power_in_acc": int(30000 * up / 10), "power_in_acc_n": int(up / 10),
                 "batt_power_acc": int(26000 * up / 10), "batt_power_acc_n": int(up / 10),
                 "batt_dis_acc": 0, "batt_dis_acc_n": 0}
            cores = []
            for j in range(NCPU):
                tot = int(100 * min(up, 86400 * 3))
                busy = int(tot * (0.35 if j < N_ECORES else 0.12))
                cores.append([int(busy * 0.62), busy - int(busy * 0.62), tot - busy, 0])
            agg = [sum(x[q] for x in cores) % U32 for q in range(4)]
            if i == wrap_all:
                w = max(2, min(40, boot_len(i) // 2))
                agg[2] = U32 - int(NCPU * 100 * INTERVAL * 0.85 * w)
            if i == wrap_cores:
                w = max(2, min(25, boot_len(i) // 2))
                agg[2] = U32 - int(NCPU * 100 * INTERVAL * 0.85 * w)
                cores[5][2] = U32 - int(100 * INTERVAL * 0.9 * (w + 3))
                cores[0][0] = U32 - int(100 * INTERVAL * 0.15 * max(1, w - 4))
            fracs = [0.2] * NCPU
        if gap:
            sleeps += 1
            wakes += 1
            dark += rng.randint(0, 6) + int((dt - INTERVAL) / 7200)
        awake_in_boot += 1

        # presence and activity
        h = local_hour(ts)
        if gap or new_boot:
            present = rng.random() < 0.8
        elif present:
            present = rng.random() >= (0.08 if 9 <= h else 0.2)
        else:
            present = rng.random() < 0.15
        if present:
            idle = rng.uniform(0.2, 240.0)
            if rng.random() < 0.3 or app == "loginwindow":
                app = pick(rng, FRONT_APPS)
        else:
            idle = (idle if idle >= PRESENT_IDLE_S else rng.uniform(300, 420)) + (0 if gap else min(dt, 900))
            if gap or new_boot:
                idle = rng.uniform(300, 900)
            if idle > 900:
                app = "loginwindow"
        act = min(1.0, max(0.03, act + rng.uniform(-0.15, 0.15) + (0.04 if present else -0.03)))

        # CPU: per-core busy fraction over this interval
        if not new_boot:
            mode = burst.get(i)
            if mode == "full":
                fracs = [rng.uniform(0.7, 1.0)] * N_ECORES + [rng.uniform(0.86, 0.99) for _ in range(NCPU - N_ECORES)]
            else:
                target = (5.5 + rng.uniform(0, 2.5)) if mode == "half" else 0.3 + 3.6 * act * rng.uniform(0.3, 1.3)
                fracs = [min(0.92, target * 0.11 + rng.uniform(0, 0.08)) for _ in range(N_ECORES)]
                rest = max(0.0, target - sum(fracs))
                wsum = sum(0.72 ** j for j in range(NCPU - N_ECORES))
                fracs += [min(0.97, rest * (0.72 ** j) / wsum * rng.uniform(0.85, 1.15))
                          for j in range(NCPU - N_ECORES)]
            # asleep time only adds a trickle of mostly idle ticks
            tick_s = dt if not gap else INTERVAL + (dt - INTERVAL) * 0.02
            dagg = [0, 0, 0, 0]
            for j in range(NCPU):
                tot = int(round(100 * tick_s))
                fr = fracs[j] if not gap else fracs[j] * INTERVAL / tick_s
                busy = int(round(tot * fr))
                user = int(round(busy * rng.uniform(0.55, 0.75)))
                d = [user, busy - user, tot - busy, 0]
                for q in range(4):
                    cores[j][q] = (cores[j][q] + d[q]) % U32
                    dagg[q] += d[q]
            agg = [(agg[q] + dagg[q]) % U32 for q in range(4)]
        busy_cores = sum(fracs)
        awake_dt = min(dt, 3 * INTERVAL) if not gap else INTERVAL

        # memory
        ramp = min(1.0, max(0.0, ((h - 7.5) % 24) / 16.0)) * min(1.0, awake_in_boot / 60.0)
        mem_walk = max(-3.0, min(3.0, mem_walk * 0.97 + rng.uniform(-0.45, 0.45)))
        claude_n = max(2, min(18, claude_n + rng.choice([-1, 0, 0, 0, 0, 1])))
        in_ep = i in pressure_ep
        used_gb = 20.8 + 13.5 * ramp + mem_walk + 0.33 * claude_n + rng.uniform(-0.4, 0.4)
        if in_ep:
            used_gb = rng.uniform(42.0, 44.6)
        used_gb = max(20.05, min(44.6, used_gb))
        wired_gb = rng.uniform(4.2, 4.9)
        comp_gb = rng.uniform(8.0, 11.0) if in_ep else rng.uniform(2.0, 4.0) + max(0.0, used_gb - 30) * 0.4
        mem_wired, mem_comp = int(wired_gb * GB) // PAGE * PAGE, int(comp_gb * GB) // PAGE * PAGE
        mem_used = int(used_gb * GB) // PAGE * PAGE
        mem_app = mem_used - mem_wired - mem_comp
        mem_cached = int(max(2.5, 16.5 - (used_gb - 20) * 0.45 + rng.uniform(-1, 1)) * GB) // PAGE * PAGE
        if in_ep:
            pressure = 4 if rng.random() < 0.12 else 2
            swap_gb = min(14.0, swap_gb + rng.uniform(0.3, 0.8))
            d_out = rng.randint(20000, 80000)
        else:
            pressure = 2 if (used_gb > 40 and rng.random() < 0.5) else 1
            swap_gb = max(0.0, swap_gb * 0.97 + (rng.uniform(0, 0.08) if used_gb > 36 else 0))
            d_out = rng.randint(0, 800) if used_gb > 36 else (rng.randint(0, 200) if rng.random() < 0.1 else 0)
        if new_boot and i:
            swap_gb, d_out = 0.0, 0
        if not new_boot:
            c["swapouts"] += d_out
            c["swapins"] += int(d_out * rng.uniform(0.1, 0.5)) + (rng.randint(0, 300) if swap_gb > 1 else 0)
            c["pageins"] += rng.randint(100, 5000)
            comp_pages = rng.randint(2000, 60000) * (6 if in_ep else 1)
            c["compressions"] += comp_pages
            c["decompressions"] += int(comp_pages * rng.uniform(0.4, 0.9))

        # disk, network, power accumulators (these keep counting through sleep)
        disk_used += 1.2 * GB / 86400 * dt + rng.gauss(0, 60 * MB)
        r = rng.random()
        if r < 0.0008:
            disk_used -= rng.uniform(2, 8) * GB
        elif r < 0.0014:
            disk_used += rng.uniform(3, 10) * GB
        gpu_on = i in gpu_ep
        gpu_util = rng.randint(55, 95) if gpu_on else max(0, int(rng.gauss(8, 5)))
        mean_mw = max(3000.0, 6500 + busy_cores * 5200 + gpu_util * 150 + rng.gauss(0, 800))
        if not new_boot:
            w = int(rng.uniform(50, 400) * MB * (0.5 + act) * awake_dt / INTERVAL)
            rd = int(rng.uniform(20, 300) * MB * awake_dt / INTERVAL)
            ni = int(act * rng.uniform(5, 120) * MB) + (int(rng.uniform(1, 6) * GB) if rng.random() < 0.01 else 0)
            no = int(act * rng.uniform(1, 15) * MB) + (int(rng.uniform(0.5, 2) * GB) if rng.random() < 0.004 else 0)
            if gap:  # dark wakes: backups and sync while asleep
                w += int(rng.uniform(0.2, 2.0) * GB)
                rd += int(rng.uniform(0.1, 1.0) * GB)
                ni += int(rng.uniform(20, 400) * MB)
                no += int(rng.uniform(5, 200) * MB)
            c["io_written"] += w
            c["io_read"] += rd
            c["net_in"] += ni
            c["net_out"] += no
            lifetime_written += w * 1.04
            lifetime_read += rd * 1.02
            dn = max(1, int(round(awake_dt / 10.0)) + rng.randint(-1, 1))
            c["power_acc"] += int(round(mean_mw * dn))
            c["power_acc_n"] += dn

        # battery. raw_mah is the state; the pack voltage follows the state of charge. The load is
        # mean_mw: on battery the pack supplies it, on AC the adapter supplies load + charge power.
        cap = nominal0 - int((ts - start) / (8 * 86400))      # full-charge capacity, mAh
        ac_during = on_ac                                     # the state that held over the interval just ended
        hours = awake_dt / 3600.0
        charge_mw = 0.0
        if gap:
            raw_mah = float(cap) if on_ac else max(0.03 * cap, raw_mah - cap * 0.005 * dt / 3600.0)
        if new_boot:
            pass
        elif on_ac:
            if raw_mah < cap - 1:
                charge_mw = 55000.0 if raw_mah < 0.8 * cap else 18000.0
                d_mah = charge_mw * hours * 1000.0 / batt_mv
                if raw_mah + d_mah > cap:
                    d_mah = cap - raw_mah
                    charge_mw = d_mah * batt_mv / 1000.0 / hours
                raw_mah += d_mah
            if present and rng.random() < 0.006:
                on_ac = 0
        else:
            d_mah = min(mean_mw * hours * 1000.0 / batt_mv, raw_mah - 0.01 * cap)
            raw_mah -= d_mah
            discharged += 100.0 * d_mah / cap
            if raw_mah < 0.15 * cap or rng.random() < 0.03:
                on_ac = 1
        raw_mah = min(raw_mah, float(cap))
        soc = raw_mah / cap
        batt = 100.0 * soc
        batt_mv = int(10900 + 1900 * soc + rng.uniform(-15, 15))
        if not new_boot:
            # the input-power accumulator keeps counting (zeros) on battery
            c["power_in_acc"] += int(round((mean_mw + charge_mw) * dn)) if ac_during else 0
            c["power_in_acc_n"] += dn
            # stored but used by no metric. Deliberately off: reading the battery term from
            # batt_power_acc would come out 25 W above the real charge power, and batt_dis_acc
            # claims twice the real discharge
            if ac_during:
                c["batt_power_acc"] += int(round((charge_mw + 25000.0) * dn))
                c["batt_power_acc_n"] += dn
            else:
                c["batt_dis_acc"] += int(round(2.0 * mean_mw * dn))
                c["batt_dis_acc_n"] += dn
        now_mw = mean_mw + rng.gauss(0, 1500)
        charge_now = (55000.0 if soc < 0.8 else 18000.0) if (on_ac and raw_mah < cap - 1) else 0.0
        power_in_mw = int(max(0.0, now_mw + charge_now)) if on_ac else 0
        batt_ma = int(charge_now * 1000.0 / batt_mv) if on_ac else -int(max(0.0, now_mw) * 1000.0 / batt_mv)
        nominal = cap + rng.choice([-2, -1, 0, 0, 0, 1, 2])

        load1 = busy_cores * rng.uniform(0.9, 1.4) + rng.uniform(0.5, 1.5)
        load5 = load5 * 0.55 + load1 * 0.45
        load15 = load15 * 0.8 + load1 * 0.2
        mode = burst.get(i)
        thermal = 0
        if mode == "full":
            thermal = 2 if rng.random() < 0.1 else (1 if rng.random() < 0.5 else 0)

        # processes
        rss = {"claude": int(claude_n * rng.uniform(0.38, 0.52) * GB)}
        for name, base, spread in MEM_PROCS:
            v = base + spread * rng.random() ** 2
            if name == "python3" and in_ep:
                v += rng.uniform(5, 9)
            if name in ("rust-analyzer", "Traktor Pro 4", "bztransmit") and rng.random() < 0.75:
                continue
            rss[name] = int(v * GB) // 1024 * 1024
        top_procs = dict(sorted(rss.items(), key=lambda kv: (-kv[1], kv[0]))[:10])
        top_cpu = None
        if not (new_boot or gap or i == 0):
            secs = busy_cores * dt * 0.9
            weights = [(nm, w * rng.lognormvariate(0, 0.6)) for nm, w in CPU_PROCS]
            if mode == "full":
                weights += [("rustc", 180 * rng.uniform(0.6, 1.4)), ("cargo", 12.0), ("ld", 6.0)]
            wsum = sum(w for _, w in weights)
            used = {nm: round(secs * w / wsum, 1) for nm, w in weights}
            top_cpu = {k: v for k, v in sorted(used.items(), key=lambda kv: (-kv[1], kv[0]))[:10] if v > 0}

        row = {
            "ts": ts, "boot_ts": boot_ts, "ncpu": NCPU, "mem_total": MEM_TOTAL,
            "load1": round(load1, 4), "load5": round(load5, 4), "load15": round(load15, 4),
            "cpu_user": agg[0], "cpu_sys": agg[1], "cpu_idle": agg[2], "cpu_nice": agg[3],
            "mem_used": mem_used, "mem_app": mem_app, "mem_wired": mem_wired, "mem_compressed": mem_comp,
            "mem_cached": mem_cached, "swap_used": int(swap_gb * GB) // MB * MB,
            "swapins": c["swapins"], "swapouts": c["swapouts"], "pressure": pressure,
            "gpu_util": gpu_util, "disk_total": DISK_TOTAL, "disk_used": int(disk_used) // 4096 * 4096,
            "io_read": c["io_read"], "io_written": c["io_written"],
            "on_ac": on_ac, "batt_pct": int(round(batt)), "batt_cycles": cycles0 + int(discharged // 100),
            "batt_nominal": nominal, "batt_design": 6249,
            "batt_temp_c": round(29.0 + busy_cores * 0.5 + rng.uniform(-0.8, 0.8), 2),
            "claude_procs": claude_n, "top_procs": json.dumps(top_procs), "errors": None,
            "n_ecores": N_ECORES, "core_ticks": json.dumps(cores),
            "top_cpu": json.dumps(top_cpu) if top_cpu is not None else None,
            "nprocs": 950 + 25 * claude_n + int(rng.gauss(0, 40)),
            "user_idle_s": round(idle, 4), "front_app": app, "lid_closed": docked[i], "thermal": thermal,
            "sys_power_mw": int(now_mw), "power_acc": c["power_acc"],
            "power_acc_n": c["power_acc_n"], "adapter_w": (140 if on_ac else None),
            "net_in": c["net_in"], "net_out": c["net_out"],
            "gpu_mem_inuse": int((rng.uniform(0.4, 1.2) + (2.0 if gpu_on else 0)) * GB) // PAGE * PAGE,
            "gpu_mem_alloc": int(rng.uniform(5.0, 8.0) * GB) // PAGE * PAGE,
            "pageins": c["pageins"], "compressions": c["compressions"], "decompressions": c["decompressions"],
            "batt_ma": batt_ma, "batt_mv": batt_mv, "batt_raw_mah": int(round(raw_mah)),
            "power_in_mw": power_in_mw, "power_in_acc": c["power_in_acc"], "power_in_acc_n": c["power_in_acc_n"],
            "batt_power_acc": c["batt_power_acc"], "batt_power_acc_n": c["batt_power_acc_n"],
            "batt_dis_acc": c["batt_dis_acc"], "batt_dis_acc_n": c["batt_dis_acc_n"],
        }
        if i < v1_n:
            for k in V2_COLS:
                row[k] = None
        elif i < v2_n:        # recorded before the v3 power columns existed: only the old accumulator
            for k in V3_COLS:
                row[k] = None
        if i >= v1_n and i in partial:
            msg, nulls = partial[i]
            row["errors"] = msg
            for k in nulls:
                row[k] = None
        rows.append([row[k] for k in COLS])

        # once-a-day extras
        if in_ep and rng.random() < 0.08:
            pending_reports.append("jetsam")
        if rng.random() < 0.004:
            pending_reports.append(rng.choice(["crash", "crash", "crash", "diag", "diag", "other"]))
        if last_daily is None or ts - last_daily > 20 * 3600:
            names = sorted(report_name(k, ts - 600 * (q + 1), rng) for q, k in enumerate(pending_reports)) \
                if last_daily is not None else []
            kinds = pending_reports if last_daily is not None else []
            daily_rows.append((ts, boot_ts, sleeps, dark, wakes, kinds.count("panic"), kinds.count("jetsam"),
                               kinds.count("crash"), kinds.count("diag"), kinds.count("stall"), json.dumps(names)))
            pending_reports = []
            last_daily = ts
        if last_smart is None or ts - last_smart > 20 * 3600:
            unit = 512 * 1000
            smart_rows.append((ts, int(lifetime_written) // unit * unit, int(lifetime_read) // unit * unit,
                               poh0 + int((i + 1) * INTERVAL / 3600), power_cycles,
                               2 if ts < start + 0.6 * (end - start) else 3, unsafe, rng.randint(30, 45)))
            last_smart = ts

    span = end - start
    notes = [
        (int(start + 0.05 * span) + 17, "fixture start: baseline week", "manual"),
        (int(start + 0.33 * span) + 5, "travelling, laptop off", "manual"),
        (ts_list[int(0.40 * n)], "started the big data job (memory pressure expected)", "agent"),
        (ts_list[int(0.55 * n)] + 60, "cargo build --release of agent-ui", "agent"),
        (int(start + 0.92 * span) + 301, "macOS point update installed", "manual"),
    ]

    for suffix in ("", "-wal", "-shm", "-journal"):
        try:
            os.remove(out + suffix)
        except OSError:
            pass
    db = sqlite3.connect(out)
    db.executescript(SCHEMA)
    db.executemany("INSERT INTO sample VALUES (%s)" % ",".join("?" * len(COLS)), rows)
    db.executemany("INSERT INTO daily VALUES (?,?,?,?,?,?,?,?,?,?,?)", daily_rows)
    db.executemany("INSERT INTO smart VALUES (?,?,?,?,?,?,?,?)", smart_rows)
    db.executemany("INSERT INTO note VALUES (?,?,?)", notes)
    db.commit()
    db.close()
    summary.update(off_periods=[list(o) for o in offs], v1_samples=v1_n)
    return summary


# ----------------------------------------------------------------- ground truth
# A second, independent pass: it reads the finished DB back and applies the
# contract's rules literally. Nothing here is shared with the CLI.

def nearest_rank(vals, q):
    """Reference percentile used for the truth file (tests accept a tolerance band)."""
    vals = sorted(vals)
    if not vals:
        return None
    return vals[min(len(vals) - 1, int(round(q / 100.0 * (len(vals) - 1))))]


def dist(vals):
    vals = [v for v in vals if v is not None]
    if not vals:
        return {"n": 0, "avg": None, "min": None, "max": None, "p50": None, "p90": None, "p95": None, "p99": None}
    return {"n": len(vals), "avg": sum(vals) / float(len(vals)), "min": min(vals), "max": max(vals),
            "p50": nearest_rank(vals, 50), "p90": nearest_rank(vals, 90),
            "p95": nearest_rank(vals, 95), "p99": nearest_rank(vals, 99)}


def interval_values(a, b):
    """Derived values for the pair (a, b) of consecutive samples; {} if they are not an interval."""
    dt = b["ts"] - a["ts"]
    if a["boot_ts"] is None or a["boot_ts"] != b["boot_ts"] or not 0 < dt <= 3 * INTERVAL:
        return {}
    v = {"dt": dt}
    keys = ("cpu_user", "cpu_sys", "cpu_idle", "cpu_nice")
    if all(a[k] is not None and b[k] is not None for k in keys):
        d = [(b[k] - a[k]) % U32 for k in keys]
        if sum(d) > 0:
            ncpu = b["ncpu"] or NCPU
            v["cpu_busy_cores"] = ncpu * (1 - d[2] / float(sum(d)))
            v["cpu_busy_pct"] = 100.0 * (1 - d[2] / float(sum(d)))
            v["agg_wrapped"] = any(b[k] < a[k] for k in keys)
    if a["core_ticks"] and b["core_ticks"]:
        ne = b["n_ecores"] if b["n_ecores"] is not None else N_ECORES
        per, wrapped = [], []
        for j, (ca, cb) in enumerate(zip(json.loads(a["core_ticks"]), json.loads(b["core_ticks"]))):
            d = [(y - x) % U32 for x, y in zip(ca, cb)]
            per.append(1 - d[2] / float(sum(d)) if sum(d) else 0.0)
            if any(y < x for x, y in zip(ca, cb)):
                wrapped.append(j)
        v["e_busy_cores"] = sum(per[:ne])
        v["p_busy_cores"] = sum(per[ne:])
        v["core_wrapped"] = wrapped
    # power: adapter input (from its accumulator) minus power into the battery. Unused on purpose:
    # sys_power_mw / power_acc / power_acc_n and batt_power_acc / batt_dis_acc (+ their counts).
    p = interval_power_w(a, b, dt)
    if p is not None:
        v["power_w"] = p
        v["energy_wh"] = p * dt / 3600.0
    for name, col, mult in (("swapout_bytes", "swapouts", PAGE), ("swapin_bytes", "swapins", PAGE),
                            ("io_read_bytes", "io_read", 1), ("io_written_bytes", "io_written", 1),
                            ("net_in_bytes", "net_in", 1), ("net_out_bytes", "net_out", 1)):
        if a[col] is not None and b[col] is not None:
            v[name] = max(b[col] - a[col], 0) * mult
    if "swapout_bytes" in v:
        v["swapout_bytes_per_h"] = v["swapout_bytes"] / (dt / 3600.0)
    return v


def interval_power_w(a, b, dt):
    """Average system power over the interval (a, b), W; None when an input is missing or implausible.

    input   = delta(power_in_acc) / delta(power_in_acc_n) / 1000, or 0 when both samples are on battery
    battery = mean of the endpoints' batt_mv x batt_ma / 1e6 when both samples are on AC, otherwise
              delta(batt_raw_mah) x mean(batt_mv) / 1e6 Wh over the interval's hours   (+ = charging)
    result  = input - battery; -1..0 W reads as 0, below -1 W is None
    """
    if a["on_ac"] is None or b["on_ac"] is None or a["batt_mv"] is None or b["batt_mv"] is None:
        return None
    if a["on_ac"] == 0 and b["on_ac"] == 0:
        p_in = 0.0
    else:
        if any(x[k] is None for x in (a, b) for k in ("power_in_acc", "power_in_acc_n")):
            return None
        dn, dacc = b["power_in_acc_n"] - a["power_in_acc_n"], b["power_in_acc"] - a["power_in_acc"]
        if dn <= 0 or dacc < 0:
            return None
        p_in = dacc / float(dn) / 1000.0
    if a["on_ac"] == 1 and b["on_ac"] == 1:
        if a["batt_ma"] is None or b["batt_ma"] is None:
            return None
        batt_w = (a["batt_mv"] * a["batt_ma"] + b["batt_mv"] * b["batt_ma"]) / 2.0 / 1e6
    else:
        if a["batt_raw_mah"] is None or b["batt_raw_mah"] is None:
            return None
        batt_w = (b["batt_raw_mah"] - a["batt_raw_mah"]) * ((a["batt_mv"] + b["batt_mv"]) / 2.0) / 1e6 / (dt / 3600.0)
    w = p_in - batt_w
    if w >= 0:
        return w
    return 0.0 if w > -1.0 else None


def power_now_w(r):
    """Instantaneous system power from one sample: adapter input minus power into the battery."""
    if r["on_ac"] is None or r["batt_mv"] is None or r["batt_ma"] is None:
        return None
    if r["on_ac"] == 0:
        p_in = 0
    elif r["power_in_mw"] is None:
        return None
    else:
        p_in = r["power_in_mw"]
    return (p_in - r["batt_mv"] * r["batt_ma"] / 1000.0) / 1000.0


def report_kind(nm):
    return ("panic" if "panic" in nm.lower() else "jetsam" if nm.startswith("JetsamEvent") else
            "stall" if "shutdownStall" in nm else "diag" if nm.endswith(".diag") else
            "crash" if nm.endswith((".ips", ".crash")) else "other")


def compute_truth(path, since=None, until=None):
    """Truth for samples with since <= ts < until (None = unbounded).

    Intervals count when the LATER sample is in range and its predecessor is
    the previous row of the whole table (the contract assigns an interval to
    its later sample's ts). With no bounds that distinction does not arise.
    """
    db = sqlite3.connect("file:%s?mode=ro" % path, uri=True)
    db.row_factory = sqlite3.Row
    allrows = db.execute("SELECT * FROM sample ORDER BY ts").fetchall()
    lo = since if since is not None else -1 << 62
    hi = until if until is not None else 1 << 62
    inr = lambda t: lo <= t < hi
    rows = [r for r in allrows if inr(r["ts"])]
    t = {"interval_s": INTERVAL, "since": since, "until": until, "samples": len(rows)}
    if not rows:
        db.close()
        return t
    first, last = rows[0], rows[-1]
    boots = sorted({r["boot_ts"] for r in rows if r["boot_ts"] is not None})
    gaps, ivs, agg_wraps, core_wraps = [], [], [], []
    tot = {k: 0 for k in ("swapout_bytes", "swapin_bytes", "io_read_bytes", "io_written_bytes",
                          "net_in_bytes", "net_out_bytes")}
    energy = 0.0
    naive = {"io_written_bytes": 0, "net_in_bytes": 0, "swapout_bytes": 0}  # what ignoring gap/boot rules gives
    for a, b in zip(allrows, allrows[1:]):
        if not inr(b["ts"]):
            continue
        if b["ts"] - a["ts"] > 3 * INTERVAL and inr(a["ts"]):
            gaps.append({"start": a["ts"], "end": b["ts"], "duration_s": b["ts"] - a["ts"]})
        for nk, col, mult in (("io_written_bytes", "io_written", 1), ("net_in_bytes", "net_in", 1),
                              ("swapout_bytes", "swapouts", PAGE)):
            if a[col] is not None and b[col] is not None:
                naive[nk] += max(b[col] - a[col], 0) * mult
        v = interval_values(a, b)
        if not v:
            continue
        v["ts"] = b["ts"]
        v["on_ac"] = b["on_ac"]
        ivs.append(v)
        for k in tot:
            tot[k] += v.get(k, 0)
        energy += v.get("energy_wh", 0.0)
        if v.get("agg_wrapped"):
            agg_wraps.append(b["ts"])
        for j in v.get("core_wrapped", []):
            core_wraps.append([b["ts"], j])
    col = lambda k: [r[k] for r in rows if r[k] is not None]
    pct = lambda vals, pred: (100.0 * sum(1 for x in vals if pred(x)) / len(vals)) if vals else None
    present = [r for r in rows if r["user_idle_s"] is not None and r["user_idle_s"] < PRESENT_IDLE_S]
    # time weighting: a sample stands for 300 s, or for the time since the previous sample of the
    # same boot when that is shorter (off-schedule samples must not inflate the hours)
    weight = {allrows[0]["ts"]: INTERVAL}
    for a, b in zip(allrows, allrows[1:]):
        close = a["boot_ts"] is not None and a["boot_ts"] == b["boot_ts"] and 0 < b["ts"] - a["ts"] < INTERVAL
        weight[b["ts"]] = b["ts"] - a["ts"] if close else INTERVAL
    awake_s = sum(weight[r["ts"]] for r in rows)
    present_s = sum(weight[r["ts"]] for r in present)
    known_s = sum(weight[r["ts"]] for r in rows if r["user_idle_s"] is not None)
    apps = {}
    for r in present:
        if r["front_app"]:
            apps[r["front_app"]] = apps.get(r["front_app"], 0) + weight[r["ts"]]
    cpu_by, mem_by = {}, {}
    for r in rows:
        if r["top_cpu"]:
            for k, v in json.loads(r["top_cpu"]).items():
                cpu_by[k] = cpu_by.get(k, 0.0) + v
        if r["top_procs"]:
            for k, v in json.loads(r["top_procs"]).items():
                m = mem_by.setdefault(k, {"sum_rss": 0, "max_rss": 0, "samples": 0})
                m["sum_rss"] += v
                m["max_rss"] = max(m["max_rss"], v)
                m["samples"] += 1
    for m in mem_by.values():
        m["avg_rss"] = m["sum_rss"] / float(m["samples"])
    daily_all = db.execute("SELECT * FROM daily ORDER BY ts").fetchall()
    daily = [r for r in daily_all if inr(r["ts"])]
    names = [(r["ts"], nm) for r in daily for nm in json.loads(r["new_reports"] or "[]")]
    kinds = {}
    for _, nm in names:
        kinds[report_kind(nm)] = kinds.get(report_kind(nm), 0) + 1
    # sleeps that happened within the range: daily.sleeps counts since boot, so per boot take the
    # highest value in range minus a baseline: the last daily row before the range; failing that 0
    # if the boot began after recording did (boot_ts >= first sample ts), else that boot's earliest
    # daily row in the whole DB (sleeps from before recording are not ours to count)
    per_boot, base, earliest = {}, {}, {}
    for r in daily_all:
        if r["sleeps"] is None:
            continue
        earliest.setdefault(r["boot_ts"], r["sleeps"])
        if r["ts"] < lo:
            base[r["boot_ts"]] = r["sleeps"]
        elif r["ts"] < hi:
            per_boot[r["boot_ts"]] = max(per_boot.get(r["boot_ts"], 0), r["sleeps"])
    recorded_from = allrows[0]["ts"]

    def baseline(k):
        if k in base:
            return base[k]
        return 0 if k is not None and k >= recorded_from else earliest[k]

    sleeps = sum(max(v - baseline(k), 0) for k, v in per_boot.items()) if daily else None
    smart_all = db.execute("SELECT * FROM smart ORDER BY ts").fetchall()
    smart = [r for r in smart_all if inr(r["ts"])]
    try:
        notes = [r for r in db.execute("SELECT * FROM note ORDER BY ts") if inr(r["ts"])]
    except sqlite3.OperationalError:  # DBs older than the note table
        notes = []
    db.close()
    used = col("mem_used")
    pr = col("pressure")
    th = col("thermal")
    gpu = col("gpu_util")
    iv = lambda k: [v[k] for v in ivs if k in v]
    watts = [(v["power_w"], v["on_ac"]) for v in ivs if "power_w" in v]
    span_days = (last["ts"] - first["ts"]) / 86400.0
    t.update({
        "first_ts": first["ts"], "last_ts": last["ts"], "span_days": span_days,
        "awake_s": sum(weight[r["ts"]] for r in rows),
        "off_schedule_samples": sum(1 for r in rows if weight[r["ts"]] < INTERVAL),
        "v2_only_samples": sum(1 for r in rows if r["n_ecores"] is not None and r["batt_mv"] is None
                               and r["errors"] is None),
        "power_now_w": dist([power_now_w(r) for r in rows]),
        "boots": len(boots), "boot_ts": boots,
        "gaps": len(gaps), "gap_list": gaps, "gap_seconds": sum(g["duration_s"] for g in gaps),
        "intervals": len(ivs),
        "v1_samples": sum(1 for r in rows if r["n_ecores"] is None and r["errors"] is None),
        "partial_samples": sum(1 for r in rows if r["errors"]),
        "partial_ts": [r["ts"] for r in rows if r["errors"]],
        "top_cpu_null_samples": sum(1 for r in rows if r["top_cpu"] is None),
        "present_samples": len(present), "present_s": present_s,
        "present_pct": 100.0 * present_s / awake_s,
        "idle_known_samples": len(col("user_idle_s")),
        "known_s": known_s,
        "present_known_pct": (100.0 * present_s / known_s if known_s else None),
        "lid_closed_pct": pct(col("lid_closed"), lambda x: x == 1),
        "front_apps": dict(sorted(apps.items(), key=lambda kv: (-kv[1], kv[0]))),
        "totals": dict(tot, energy_wh=energy),
        "naive_totals_ignoring_gap_and_boot_rules": naive,
        "tick_wraps": {"aggregate_ts": agg_wraps, "core": core_wraps},
        "cpu": {"busy_cores": dist(iv("cpu_busy_cores")), "p_busy_cores": dist(iv("p_busy_cores")),
                "e_busy_cores": dist(iv("e_busy_cores")),
                "p_over_8_intervals": sum(1 for x in iv("p_busy_cores") if x > 8),
                "p_over_8_pct": pct(iv("p_busy_cores"), lambda x: x > 8),
                "load1": dist(col("load1")),
                "thermal_moderate_pct": pct(th, lambda x: x >= 1), "thermal_heavy_pct": pct(th, lambda x: x >= 2),
                "by_process_cpu_seconds": dict(sorted(cpu_by.items(), key=lambda kv: (-kv[1], kv[0])))},
        "memory": {"total": last["mem_total"], "used": dist(used), "swap_used": dist(col("swap_used")),
                   "over_pct": {str(g): pct(used, lambda x, g=g: x > g * GB) for g in (24, 32, 40)},
                   "pressure_warn_pct": pct(pr, lambda x: x == 2), "pressure_critical_pct": pct(pr, lambda x: x >= 4),
                   "swapout_bytes_per_awake_h": dist(iv("swapout_bytes_per_h")),
                   "by_process": dict(sorted(mem_by.items(), key=lambda kv: (-kv[1]["avg_rss"], kv[0])))},
        "gpu": {"util": dist(gpu), "over_50_pct": pct(gpu, lambda x: x > 50), "mem_inuse": dist(col("gpu_mem_inuse"))},
        "power": {"watts": dist([w for w, _ in watts]),
                  "watts_on_ac_avg": dist([w for w, ac in watts if ac == 1])["avg"],
                  "watts_on_battery_avg": dist([w for w, ac in watts if ac == 0])["avg"]},
        "storage": {"disk_total": last["disk_total"], "disk_used_first": first["disk_used"],
                    "disk_used_last": last["disk_used"],
                    "growth_bytes_per_month_endpoints":
                        ((last["disk_used"] - first["disk_used"]) / span_days * 30 if span_days >= 7 else None),
                    "smart_rows": len(smart),
                    "smart_latest_all_time": dict(smart_all[-1]) if smart_all else None},
        "battery": {"cycles_first": col("batt_cycles")[0] if col("batt_cycles") else None,
                    "cycles_last": col("batt_cycles")[-1] if col("batt_cycles") else None,
                    "on_ac_pct": pct(col("on_ac"), lambda x: x == 1), "temp_c": dist(col("batt_temp_c")),
                    "health_pct_last": (100.0 * last["batt_nominal"] / last["batt_design"]
                                        if last["batt_nominal"] and last["batt_design"] else None)},
        "stability": {"daily_rows": len(daily),
                      "panics": sum(r["panics"] or 0 for r in daily), "jetsams": sum(r["jetsams"] or 0 for r in daily),
                      "crashes": sum(r["crashes"] or 0 for r in daily),
                      "resource_diags": sum(r["resource_diags"] or 0 for r in daily),
                      "shutdown_stalls": sum(r["shutdown_stalls"] or 0 for r in daily),
                      "sleeps": sleeps,
                      "reports": len(names), "report_kinds": kinds,
                      "report_list": [{"ts": ts, "name": nm, "kind": report_kind(nm)} for ts, nm in names]},
        "claude_procs": dist(col("claude_procs")),
        "notes": len(notes), "note_list": [dict(r) for r in notes],
    })
    return t


def main(argv):
    ap = argparse.ArgumentParser(description="write a synthetic mac-vitals DB plus OUT.db.truth.json")
    ap.add_argument("out")
    ap.add_argument("--days", type=float, default=60, help="span to cover (default 60)")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--end", type=int, default=None, help="unix ts of the last sample (default now)")
    a = ap.parse_args(argv[1:])
    if a.days < 1:
        ap.error("--days must be >= 1")
    end = a.end if a.end is not None else int(time.time())
    info = generate(a.out, a.days, a.seed, end)
    truth = compute_truth(a.out)
    truth["generator"] = {"days": a.days, "seed": a.seed, "end": end, "off_periods": info["off_periods"],
                          "mem_total": MEM_TOTAL, "ncpu": NCPU, "n_ecores": N_ECORES, "page_size": PAGE}
    with open(a.out + ".truth.json", "w") as fh:
        json.dump(truth, fh, indent=1, sort_keys=True)
        fh.write("\n")
    print("%s: %d samples over %.1f days (%s -> %s), %d boots, %d gaps, %d intervals, %d v1 rows, "
          "%d without v3 power, %d off-schedule, %d partial, %d tick wraps, %d daily, %d smart, %d notes; "
          "truth in %s.truth.json" % (
              a.out, truth["samples"], truth["span_days"],
              time.strftime("%Y-%m-%d", time.localtime(truth["first_ts"])),
              time.strftime("%Y-%m-%d", time.localtime(truth["last_ts"])),
              truth["boots"], truth["gaps"], truth["intervals"], truth["v1_samples"], truth["v2_only_samples"],
              truth["off_schedule_samples"], truth["partial_samples"],
              len(truth["tick_wraps"]["aggregate_ts"]) + len(truth["tick_wraps"]["core"]),
              truth["stability"]["daily_rows"], truth["storage"]["smart_rows"], truth["notes"], a.out))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
