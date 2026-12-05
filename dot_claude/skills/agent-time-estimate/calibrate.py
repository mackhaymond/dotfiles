#!/usr/bin/env python3
"""Measure subagent run durations from Claude Code transcripts (read-only; timestamps,
tool names and the agent's description only, no message content).

    nice -n 15 python3 -I calibrate.py [SINCE=2026-10-15] [--dump rows.json]

A run splits into rounds at a new prompt (SendMessage / coordinator message) or an idle gap
over 11 min. Kinds come from the dispatch description (regex), so they are approximate.
"""
import json, glob, os, sys, re, statistics as st
from datetime import datetime

SINCE = sys.argv[1] if len(sys.argv) > 1 and not sys.argv[1].startswith("-") else "2026-10-15"
since_ts = datetime.fromisoformat(SINCE).timestamp()
root = os.path.expanduser("~/.claude/projects")

def ts(s):
    return datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp()

rows = []
for f in glob.glob(f"{root}/*/*/subagents/agent-*.jsonl"):
    try:
        if os.path.getmtime(f) < since_ts:
            continue
    except OSError:
        continue
    meta = {}
    mf = f[:-6] + ".meta.json"
    if os.path.exists(mf):
        try:
            meta = json.load(open(mf))
        except Exception:
            pass
    segs = []  # list of [start, end, toolcalls]
    tools = {}
    first = None
    for line in open(f, errors="replace"):
        try:
            d = json.loads(line)
        except Exception:
            continue
        t = d.get("timestamp")
        if not t:
            continue
        t = ts(t)
        msg = d.get("message") or {}
        c = msg.get("content")
        if segs and t - segs[-1][1] > 660:  # idle >11 min: previous round ended
            segs.append([t, t, 0])
        elif d.get("type") == "user":
            is_prompt = isinstance(c, str) or (isinstance(c, list) and c and all(
                isinstance(x, dict) and x.get("type") == "text" for x in c))
            if is_prompt:
                if not segs or t - segs[-1][1] > 60:
                    segs.append([t, t, 0])
                    continue
        if not segs:
            segs.append([t, t, 0])
        segs[-1][1] = max(segs[-1][1], t)
        if d.get("type") == "assistant" and isinstance(c, list):
            for x in c:
                if isinstance(x, dict) and x.get("type") == "tool_use":
                    segs[-1][2] += 1
                    n = x.get("name", "")
                    tools[n] = tools.get(n, 0) + 1
    if not segs:
        continue
    desc = meta.get("description", "")
    cua = sum(v for k, v in tools.items() if k.startswith("mcp__cua__") or k.startswith("mcp__foxmcp__"))
    rows.append(dict(
        f=f, session=f.split("/")[-3], proj=f.split("/")[-4], desc=desc,
        atype=meta.get("agentType", ""), model=meta.get("model", ""),
        start=segs[0][0], end=segs[-1][1],
        segs=[(round((b - a) / 60, 1), n) for a, b, n in segs],
        tools=sum(tools.values()), cua=cua,
    ))

def kind(r):
    d = r["desc"].lower()
    if r["cua"] >= 5:
        return "gui"
    if r["atype"] == "Explore":
        return "explore"
    if re.search(r"review|audit|critique|hostile|verify fix|check diff", d):
        return "review"
    if re.search(r"implement|fix|build|add |write|port|refactor|migrat|rename|update|patch|wire|apply|create|finish|backend|feature|app\b|\bunit\b|^u\d|^p\d|^w\d|cli\b|ui\b|install|convert|edit|make|redesign", d):
        return "implement"
    if re.search(r"research|investigat|find|search|explore|survey|look|diagnos|debug|measure|probe|map|compare|scan|read|analy|brainstorm|design|identify|draft|plan|summar|recon|extract|collect|gather|transcri|why|how|what|which|evaluate|assess|study", d):
        return "research"
    if re.search(r"test|verif|repro|check|validate", d):
        return "verify"
    return "other"

def pct(xs, p):
    xs = sorted(xs)
    if not xs:
        return float("nan")
    k = (len(xs) - 1) * p
    lo = int(k); hi = min(lo + 1, len(xs) - 1)
    return xs[lo] + (xs[hi] - xs[lo]) * (k - lo)

out = {"n": len(rows), "since": SINCE, "by_kind": {}}
for r in rows:
    r["kind"] = kind(r)
    r["first_min"] = r["segs"][0][0]
    r["first_tools"] = r["segs"][0][1]
by = {}
for r in rows:
    by.setdefault(r["kind"], []).append(r)
print(f"subagent transcripts since {SINCE}: {len(rows)}")
print(f"{'kind':10} {'n':>4} {'p25':>6} {'p50':>6} {'p75':>6} {'p90':>6} {'tools p50':>9} {'min/tool':>8} {'2nd round %':>11}")
for k, rs in sorted(by.items(), key=lambda kv: -len(kv[1])):
    mins = [r["first_min"] for r in rs if r["first_min"] > 0.1]
    tl = [r["first_tools"] for r in rs if r["first_min"] > 0.1]
    mpt = [r["first_min"] / r["first_tools"] for r in rs if r["first_tools"] >= 5]
    multi = sum(1 for r in rs if len(r["segs"]) > 1)
    print(f"{k:10} {len(rs):4} {pct(mins,.25):6.1f} {pct(mins,.5):6.1f} {pct(mins,.75):6.1f} {pct(mins,.9):6.1f} {pct(tl,.5):9.0f} {pct(mpt,.5):8.2f} {100*multi/len(rs):10.0f}%")

# follow-up rounds
fu = [s[0] for r in rows for s in r["segs"][1:] if s[0] > 0.1]
print(f"\nfollow-up rounds (review-fix / continuation, all kinds): n={len(fu)} p25={pct(fu,.25):.1f} p50={pct(fu,.5):.1f} p75={pct(fu,.75):.1f} p90={pct(fu,.9):.1f} min")
allmpt = [r["first_min"] / r["first_tools"] for r in rows if r["first_tools"] >= 10]
print(f"minutes per tool call (runs >=10 calls): p25={pct(allmpt,.25):.2f} p50={pct(allmpt,.5):.2f} p75={pct(allmpt,.75):.2f}")

# effective parallelism per parent session (sessions with >=3 subagents)
sess = {}
for r in rows:
    sess.setdefault(r["session"], []).append(r)
pars, peaks = [], []
for s, rs in sess.items():
    if len(rs) < 3:
        continue
    iv = sorted((r["start"], r["start"] + 60 * r["first_min"]) for r in rs if r["first_min"] > 0.1)
    busy = sum(b - a for a, b in iv)
    # union
    union = 0; cs, ce = None, None
    for a, b in iv:
        if cs is None or a > ce:
            if cs is not None:
                union += ce - cs
            cs, ce = a, b
        else:
            ce = max(ce, b)
    if cs is not None:
        union += ce - cs
    ev = sorted([(a, 1) for a, b in iv] + [(b, -1) for a, b in iv])
    cur = peak = 0
    for _, e in ev:
        cur += e; peak = max(peak, cur)
    if union > 0:
        pars.append(busy / union); peaks.append(peak)
print(f"\nsessions with >=3 subagents: {len(pars)}; effective parallelism (agent-time / time-any-agent-running) p50={pct(pars,.5):.2f} p75={pct(pars,.75):.2f} p90={pct(pars,.9):.2f}; peak concurrent p50={pct(peaks,.5):.0f} p90={pct(peaks,.9):.0f} max={max(peaks) if peaks else 0}")

if "--dump" in sys.argv:
    json.dump(rows, open(sys.argv[sys.argv.index("--dump") + 1], "w"), default=str)
