# agent-session-lib.sh — the ONE implementation of two questions both
# agent-tab-watcher.sh and stash.sh have to answer about a claude process:
#
#   1. WHERE DOES THIS SESSION'S RUNTIME STATE LIVE?  (resolve_session_bases)
#      Under ~/.claude/projects/<munged cwd>/<sessionId>/, where sessionId is
#      the one ~/.claude/sessions/<pid>.json reports. Nothing else.
#      Until 2026-10-07 this also walked a compaction LINEAGE (a 2026-08-25
#      incident: a compacted session's subagents had moved under a new id,
#      so every guard looked in the empty old dir and a park SIGTERMed two
#      live reviewers). The walk grepped every transcript in the project
#      (643 MB here, ~8 s per session, cached only 60 s) and made watcher
#      ticks take tens of seconds. Removed 2026-10-07 on evidence: across
#      all 1.9 GB of ~/.claude/projects, 6 transcripts carry a compaction
#      summary and every one references only ITSELF — current Claude Code
#      compacts in place, so the sessions file's id is authoritative.
#      IF CLAUDE CODE EVER REVERTS to new-id compaction: that session's tab
#      loses its workflow/subagent gear, and stash.sh's park guard cannot see
#      its subagents (a park could SIGTERM live work again). The signature is
#      a transcript whose "isCompactSummary":true record names a DIFFERENT
#      <sid>.jsonl; the walk is in git history (before 2026-10-07).
#
#   2. IS THIS SUBAGENT / WORKFLOW FINISHED?
#      Not by the subagent's own transcript tail — two rules were tried there
#      and a 101-transcript corpus refuted both (2.1.245 writes stop_reason
#      null on the final record, and "last record is an assistant text block"
#      misfires on the text→tool_use gap, which scales with the tool call's
#      payload: 23% of measured gaps beat 5s, the worst 86s). The PARENT
#      knows: when a background agent finishes, the harness appends a
#      <task-notification> naming its <task-id> to the parent transcript,
#      promptly. So a subagent is finished when its parent was notified about
#      it SINCE its transcript last moved (a resumed agent moves again and is
#      running again), or when the user hit Esc on it (its last record is the
#      interrupt marker — the parent is never notified for those), else it is
#      running, for at most the one-hour age backstop a dead parent's agents
#      are given. "Since" has SUBAGENT_NOTIFY_GRACE seconds of slack: the
#      notice lands ~90ms before the agent's own last write (measured
#      2026-09-29) and both sides are whole seconds here, so an exact test
#      held every finished background agent "running" for the full hour.
#      BEFORE all that, the subagent's own META (2026-11-09, Claude Code
#      2.1.319): agent-<id>.meta.json beside its transcript. `"finished":
#      true` → finished (a synchronous, foreground Agent call is never sent
#      a <task-notification>, so the notified rule alone held every finished
#      foreground agent "running" for the full hour - tab B sat running with
#      the gear after its turn ended). Anything else - no meta, one that is
#      not a whole JSON object, `finished` absent or false - → the rules
#      above, unchanged. `requestShape` is NOT trusted: Claude Code moves a
#      running foreground call to the background (ctrl+b, its 120 s
#      auto-background timer, a queued message) without rewriting it, so
#      "foreground" means nothing about whether it still runs - reading it as
#      finished dropped the gear and let stash's park guard SIGTERM a live
#      agent.
#      A workflow is in-flight iff its runtime dir
#      subagents/workflows/wf_<id>/ exists without its completion file
#      workflows/wf_<id>.json, with the same one-hour mtime backstop
#      (transcripts go quiet during long stalls — worst measured gap 394s —
#      so the backstop must dwarf that; an hour gives 9x).
#
# HISTORY. These functions were born in the watcher, and stash.sh grew its
# own parallel copies of both answers. The private copies drifted: stash's
# chain walk was one level deep (moot since the walk itself is gone, see
# point 1), and its subagent rule was
# the refuted transcript-shape test with a 30s quiet window — inside the
# 86s text→tool_use gap, i.e. a rule that could read a live subagent as
# finished on the KILL path. Extracting the watcher's newer rules here and
# deleting the copies is the fix for both the drift and the holes.
#
# CONSUMERS AND THEIR FAILURE DIRECTIONS. The watcher calls these once per
# tick per window to paint @agent_workflow (a wrong "finished" costs a
# missing gear); stash.sh calls them on its kill path where a wrong
# "finished" is a SIGTERM into live work. So every ambiguity here must
# resolve toward "running": an unreadable parent transcript, an unparseable
# notification, a session file with no sid — all read as "still running",
# and each consumer's source-failure stub (see their `.` lines) keeps that
# direction when this file itself is missing.
#
# These rules are PINNED to CuaNotch's workflowInfo / tallyNotifications /
# subagentInterrupted — see check-invariants in the cua-notch repo. Change
# them here and there together, or the notch and the tab bar disagree.
#
# Requires bash (BASH_REMATCH, associative-array caches, %(%s)T). Sourced,
# not executed; safe under callers running set -u and pipefail. The caches
# make repeat calls cheap for the watcher's long-lived loop and are merely
# harmless for one-shot callers like stash.sh.
#
# COST. The watcher runs both checks for every claude window every tick, so
# the common path is fork-free except ONE `stat` per session that has a
# subagents/ dir (all its agent-*.jsonl, plus the parent transcript, in one
# call). Sessions here carry dozens of subagent transcripts; the old
# per-file `stat -f %m` + `stat -f %z` + notified_ids' own stat was ~3 forks
# per file per tick. Python (new parent bytes, read by seek — see
# notified_ids) and tail (a file that moved) run only when their input
# changed. Beware bash pattern ops on big strings: `[[ $s == *x* ]]` on the
# 30 KB token list and `${s##*$'\n'}` on a 64 KB tail each cost 150-300 ms
# (measured 2026-10-07) — hence NOTIF_WHEN and the `| tail -n 1`.

# Resolve a claude PID to its session's runtime dirs. SESSION_PROJ is the
# project dir (~/.claude/projects/<proj>) and SESSION_BASES the session ids
# under it that belong to this process: exactly the sessions file's own id
# (see the header's point 1 for why it is no longer a compaction lineage).
# Kept an array so callers need not change if a lineage ever comes back.
SESSION_PROJ=""
SESSION_BASES=()
# PROCESS-START FLOOR (agreed with CuaNotch's agent-bg-pending, 2026-10-14):
# the epoch this Claude process started (sessions/<pid>.json startedAt, ms,
# floored to s; 0 = unknown, no floor). A subagent or workflow last written
# before it belongs to an EARLIER process of the session - crashed, or exited
# and resumed - and is not running, whatever its age: without the floor the
# gear stayed lit for up to the hour backstop after a resume.
SESSION_STARTED=0
resolve_session_bases() {
    local pid="$1" sf sid="" cwd="" proj raw
    SESSION_PROJ=""
    SESSION_BASES=()
    SESSION_STARTED=0
    [ -n "$pid" ] || return 1
    sf="$HOME/.claude/sessions/$pid.json"
    [ -f "$sf" ] || return 1
    # Bash builtins, not `grep -o | head -1 | cut`: the watcher runs this for
    # EVERY claude window on EVERY 1s tick. The pipeline form cost 8
    # processes and ~4.7ms per call (measured, 200 iterations) against
    # 0.045ms here — ~105x, and with 4 live windows it was ~2.8M spawns/day
    # for a function that returns "no workflow" almost always.
    raw="$(<"$sf")"
    [[ $raw =~ \"sessionId\":\"([^\"]+)\" ]] && sid="${BASH_REMATCH[1]}"
    [[ $raw =~ \"cwd\":\"([^\"]+)\" ]] && cwd="${BASH_REMATCH[1]}"
    [[ $raw =~ \"startedAt\":([0-9]{4,}) ]] && SESSION_STARTED=$(( BASH_REMATCH[1] / 1000 ))
    { [ -n "$sid" ] && [ -n "$cwd" ]; } || return 1
    # Claude munges the project dir name from cwd: every character that is not
    # an ASCII letter or digit ('/', '.', '_', ...) becomes '-'.
    proj="${cwd//[^A-Za-z0-9]/-}"
    SESSION_PROJ="$HOME/.claude/projects/$proj"
    # ABBY (~/.local/bin/abby: Claude Code on abliteration.ai, its own
    # CLAUDE_CONFIG_DIR=~/.claude-abby) keeps its transcripts in
    # ~/.claude-abby/projects/<proj>/ while sessions/ stays shared, so a
    # session whose transcript is only there is read from there. [ -e ]
    # tests only: this runs on every tick.
    if [ ! -e "$SESSION_PROJ/$sid.jsonl" ] && [ -e "$HOME/.claude-abby/projects/$proj/$sid.jsonl" ]; then
        SESSION_PROJ="$HOME/.claude-abby/projects/$proj"
    fi
    SESSION_BASES=("$sid")
}

# The parent transcript is read INCREMENTALLY (bytes appended since the last
# look, one python over the delta, only when a fresh subagent file makes the
# answer matter), and the interrupt verdict is cached by mtime+size, so a
# finished file costs one tail read rather than two forks a second.
declare -A NOTIF_SIZE NOTIF_WHEN INT_CACHE META_CACHE
SUBAGENT_NOTIFY_GRACE=10   # see the header's point 2
# A meta file bigger than this is not one Claude Code wrote (they run ~300 B):
# read as no meta, i.e. the old rules, never as finished. PINNED
# (check-invariants) with agent-bg-pending's constant of the same name.
SUBAGENT_META_MAX=65536

# subagent_meta_done META "MTIME.SIZE" → 0 when the subagent's meta file says
# it is not out: "finished": true (the header's point 2; requestShape is
# deliberately not read). 1 = no verdict (no meta, too big, not a whole JSON
# object, finished absent or not true): the caller goes on to the old
# rules. PINNED to
# CuaNotch's agent-bg-pending (subagents_pending): change both together.
# Fork-free (a builtin read of a ~300-byte file) and cached by the meta's own
# mtime+size, which the caller's one stat already returned - so a finished
# rewrite of the meta (it gains "finished") is a fresh look.
subagent_meta_done() {
    local m="$1" k="$2" v raw=""
    v="${META_CACHE[$m]:-}"
    if [ "${v%=*}" != "$k" ]; then
        v="$k=0"
        if [ "${k#*.}" -le "$SUBAGENT_META_MAX" ] 2>/dev/null; then
            IFS= read -r -d '' raw < "$m" 2>/dev/null || true
            # A whole object (a torn or truncated write is no verdict), then
            # the key at a key position: `{` or `,` before it, so a
            # description quoting it (escaped \") never matches.
            if [[ $raw =~ ^[[:space:]]*\{.*\}[[:space:]]*$ ]] \
               && [[ $raw =~ [{,][[:space:]]*\"finished\"[[:space:]]*:[[:space:]]*true[[:space:]]*[,}] ]]; then
                v="$k=1"
            fi
        fi
        META_CACHE[$m]="$v"
    fi
    [ "${v#*=}" = 1 ]
}
# The subagent age window. MUST equal the literal in session_has_running_
# subagent's `[ "$age" -lt … ] || continue` (check-invariants pins that
# literal against CuaNotch; the unit test pins this against it).
SUBAGENT_WINDOW=3600
# First bounded read's opening chunk (grows 4x until it finds its anchor).
NOTIF_FIRST_CHUNK=1048576

# The python3 notified_ids runs, resolved once per process and without a
# fork: the first python3 on PATH that is not a version-manager shim. The
# watcher inherits a PATH with ~/.pyenv/shims first, and that shim is a
# script that costs ~260 ms per call against ~30 ms for a real interpreter
# (measured 2026-10-07). The script needs only the stdlib, so any python3 is
# fine; bare `python3` is the fallback.
_SL_PY=""
_sl_python() {
    [ -n "$_SL_PY" ] && return 0
    local d
    local -a dirs
    IFS=: read -ra dirs <<<"$PATH"
    for d in "${dirs[@]}"; do
        case "$d" in */shims|*/shims/) continue ;; esac
        [ -x "$d/python3" ] && { _SL_PY="$d/python3"; return 0; }
    done
    _SL_PY=python3
}

# notified_ids PARENT [SIZE [HORIZON]] → NOTIF_WHEN["PARENT|<id>"] = epoch of
# that id's LATEST notice. SIZE is the parent's size when the caller already
# stat'ed it (empty = missing, read nothing); without it this stats itself.
#
# HORIZON (epoch, optional) bounds the FIRST read. A notice older than
# now - SUBAGENT_WINDOW - GRACE can never finish an in-window subagent (its
# file would have to have moved within GRACE of the notice, so it would be
# out of the window too), so the first read starts at the last assistant
# record stamped before HORIZON - 3600 rather than at byte 0. Anchored on
# assistant records because timestamps are NOT in file order: a queued
# <task-notification> attachment is stamped when queued and written later,
# trailing earlier lines by up to 70 min (hook attachments by up to 78 h).
# An assistant record carries the time its streaming STARTED but is written
# when it ends, so a notice written just before it can be stamped later:
# measured 2026-10-07 over all 198 parent transcripts, up to 788 s (an
# enqueue record). Hence an hour of slack, not minutes; erring early only
# costs reading a little more of the file. No such anchor (format change, young file) → read from 0.
# Every later read is incremental from where this one stopped.
#
# Everything parsed from a transcript is hostile until proven otherwise: ids
# must be [A-Za-z0-9_-]+ (python and here) and epochs all digits, because a
# value reaching $(( )) is evaluated — `when=a[$(cmd)]` runs cmd.
notified_ids() {
    local p="$1" size have out consumed k tok key when line=""
    local horizon="${3:-0}"
    local -a toks
    if [ $# -ge 2 ]; then
        size="$2"; [ -n "$size" ] || return 0
    else
        size=$(stat -f %z "$p" 2>/dev/null) || return 0
    fi
    case "$size" in *[!0-9]*) return 0 ;; esac
    case "$horizon" in ''|*[!0-9]*) horizon=0 ;; esac
    have="${NOTIF_SIZE[$p]:-0}"
    [ "$size" = "$have" ] && return 0
    if [ "$size" -lt "$have" ]; then                                  # rotated
        have=0
        for k in "${!NOTIF_WHEN[@]}"; do
            [[ $k == "$p|"* ]] && unset 'NOTIF_WHEN[$k]'
        done
    fi
    # Measured 2026-10-07 on a 41 MB parent: python seeks itself (BSD
    # `tail -c +N` took 3.2 s), decodes only the lines holding the tag
    # (splitting everything cost ~100 ms), and is _sl_python's interpreter,
    # not a ~260 ms pyenv shim — re-resolved if it vanished (brew relink).
    [ -x "$_SL_PY" ] || _SL_PY=""
    _sl_python
    out=$("$_SL_PY" -I -S -c '
import sys, re, datetime, json
# THE notification tag, defined once, on the line check-invariants pins
# against CuaNotch (it greps the quoted text): change it there too.
TAG = """if "<task-id>" not in line""".split("\"")[1]
ID = re.compile(re.escape(TAG.encode()) + rb"([A-Za-z0-9_-]+)" + re.escape(TAG.replace("<", "</", 1).encode()))
ANCHOR = re.compile(rb"\"type\":\"assistant\",\"uuid\":\"[^\"]*\",\"timestamp\":\"([^\"]+)\"")
def epoch(raw):
    try:
        return int(datetime.datetime.fromisoformat(raw.decode().replace("Z", "+00:00")).timestamp())
    except Exception:
        return None
off, horizon, chunk = int(sys.argv[2]), int(sys.argv[3]), max(int(sys.argv[4]), 4096)
with open(sys.argv[1], "rb") as fh:
    begin = off
    if off == 0 and horizon > 0:
        end = fh.seek(0, 2)
        bound = horizon - 3600
        while True:
            pos = max(0, end - chunk)
            fh.seek(pos)
            data = fh.read()
            nl = data.find(b"\n")
            first = 0 if pos == 0 else (nl + 1 if nl >= 0 else len(data))   # whole lines only
            hit = -1
            for m in ANCHOR.finditer(data, first):
                t = epoch(m.group(1))
                if t is not None and t < bound:
                    hit = m.start()
            if hit >= 0:
                begin = pos + data.rfind(b"\n", 0, hit) + 1
                data = data[begin - pos:]
                break
            if pos == 0:
                break
            chunk *= 4
    else:
        fh.seek(off)
        data = fh.read()
cut = data.rfind(b"\n") + 1            # never consume a half-written record
def candidates(tag):                   # whole \n-terminated lines holding tag
    i = data.find(tag, 0, cut)
    while i != -1:
        s = data.rfind(b"\n", 0, i) + 1
        e = data.find(b"\n", i, cut)   # found: data[cut - 1] is the newline
        yield data[s:e]
        i = data.find(tag, e, cut)
# ONLY REAL NOTIFICATION RECORDS count, by structure - the same rule as
# the CuaNotch reader (agreed 2026-10-14; no apostrophes in here, this is
# inside a single-quoted bash string). A transcript quotes task ids
# everywhere: tool results, assistant text, peer messages, queued prompts,
# and (Claude Code 2.1.300) undated "api-request-blob" copies of each API
# request. A quote dated after the last write of a resumed subagent read as its
# notice (gear off while it ran); an undated one read as epoch 0 and, latest
# wins, erased the real notice (gear stuck on after it finished). Counted:
#   - a non-sidechain user record whose string content, or a text block,
#     STARTS with the notification tag;
#   - an attachment whose commandMode is "task-notification";
#   - a queue-operation enqueue whose content starts with the tag.
# api-request* and everything else: ignored. Dated, or not counted.
NOTE = TAG.replace("task-id", "task-notification")
def notice(d):
    t = d.get("type")
    if t == "user":
        if d.get("isSidechain"):
            return False
        c = (d.get("message") or {}).get("content")
        if isinstance(c, str):
            return c.startswith(NOTE)
        return isinstance(c, list) and any(
            isinstance(b, dict) and b.get("type") == "text"
            and isinstance(b.get("text"), str) and b["text"].startswith(NOTE) for b in c)
    if t == "attachment":
        a = d.get("attachment")
        return isinstance(a, dict) and a.get("commandMode") == "task-notification"
    if t == "queue-operation":
        c = d.get("content")
        return d.get("operation") == "enqueue" and isinstance(c, str) and c.startswith(NOTE)
    return False
ids = []
for line in candidates(TAG.encode()):
    m = ID.search(line)
    if not m or line.startswith(b"{\"type\":\"api-request"):   # skip big blobs unparsed
        continue
    # Any odd record (deep nesting is a RecursionError, a non-dict message,
    # a bad timestamp) is skipped: one crash here prints nothing, so the
    # offset never advances and EVERY notice in this parent is lost.
    try:
        d = json.loads(line)
        if not isinstance(d, dict) or not notice(d):
            continue
        ts = d.get("timestamp")
        ep = epoch(ts.encode()) if isinstance(ts, str) else None
    except Exception:
        continue
    if not ep:
        continue
    ids.append("%s=%d" % (m.group(1).decode(), ep))
print(begin - off + cut)
print(" ".join(ids))' "$p" "$have" "$horizon" "${NOTIF_FIRST_CHUNK:-1048576}" 2>/dev/null)
    # Nothing at all = the interpreter failed (or the file is unreadable):
    # forget it so the next call re-resolves one.
    if [ -z "$out" ]; then _SL_PY=""; return 0; fi
    { IFS= read -r consumed; IFS= read -r line; } <<<"$out"
    case "$consumed" in ''|*[!0-9]*) return 0 ;; esac
    IFS=' ' read -ra toks <<<"$line"     # not $line unquoted: caller's IFS/globs
    for tok in "${toks[@]}"; do          # in file order, so the latest wins
        key="${tok%=*}"; when="${tok##*=}"
        case "$key" in ''|*[!A-Za-z0-9_-]*) continue ;; esac
        case "$when" in ''|*[!0-9]*) continue ;; esac
        NOTIF_WHEN["$p|$key"]="$when"
    done
    NOTIF_SIZE[$p]=$((have + consumed))
}

# True if the claude session owning PID has a background SUBAGENT (the Agent
# tool) still out. The rules are the header's point 2; the order below is
# meta → notified → interrupted → running, each `continue` a way to be
# finished.
# Cost per base: ONE stat fork for the parent and every agent-*.jsonl (see
# the header's COST note), notified_ids at most once and only if some file is
# inside the age window, tail only for a file whose mtime+size changed.
session_has_running_subagent() {
    local f mt size now age base id p psize when v last line dir asked m
    local -a files metas stats
    local -A mstat
    resolve_session_bases "$1" || return 1
    printf -v now '%(%s)T' -1
    for base in "${SESSION_BASES[@]}"; do
        dir="$SESSION_PROJ/$base/subagents"
        [ -d "$dir" ] || continue
        files=("$dir"/agent-*.jsonl)
        [ -e "${files[0]:-}" ] || continue   # no match (or nullglob: empty)
        metas=("$dir"/agent-*.meta.json)
        [ -e "${metas[0]:-}" ] || metas=()
        p="$SESSION_PROJ/$base.jsonl"
        # "<mtime> <size> <path>" per file, parent first (stat keeps argument
        # order; a missing parent just has no line), the metas in the same
        # call. %N last, so a path with spaces survives the two-field split
        # below.
        mapfile -t stats < <(stat -f '%m %z %N' "$p" "${files[@]}" "${metas[@]}" 2>/dev/null)
        psize=""; asked=""; mstat=()
        for line in "${stats[@]}"; do          # the metas: path -> "mtime.size"
            case "$line" in *.meta.json) ;; *) continue ;; esac
            mt="${line%% *}"; line="${line#* }"
            mstat["${line#* }"]="$mt.${line%% *}"
        done
        for line in "${stats[@]}"; do
            mt="${line%% *}"; line="${line#* }"
            size="${line%% *}"; f="${line#* }"
            case "$mt" in ''|*[!0-9]*) continue ;; esac
            case "$size" in ''|*[!0-9]*) continue ;; esac
            if [ "$f" = "$p" ]; then psize="$size"; continue; fi
            case "$f" in *.meta.json) continue ;; esac
            age=$((now - mt))
            [ "$age" -lt 3600 ] || continue
            [ "$mt" -ge "$SESSION_STARTED" ] || continue   # an earlier process's
            id="${f##*/agent-}"; id="${id%.jsonl}"
            # 0. Its meta says "finished": true → not out (the header's
            #    point 2). Anything else → the rules below.
            m="${f%.jsonl}.meta.json"
            [ -n "${mstat[$m]:-}" ] && subagent_meta_done "$m" "${mstat[$m]}" && continue
            # 1. Notified since it last moved → finished.
            if [ -z "$asked" ]; then
                notified_ids "$p" "$psize" "$((now - SUBAGENT_WINDOW - SUBAGENT_NOTIFY_GRACE))"
                asked=1
            fi
            # Its LAST notification, O(1): not a loop over every token (hundreds)
            # per fresh file, and not a glob match on the token string either
            # (bash's *…* matching is quadratic — ~300 ms on a 30 KB string).
            # All digits or nothing: it goes into $(( )) next (see notified_ids).
            when="${NOTIF_WHEN["$p|$id"]:-}"
            case "$when" in *[!0-9]*) when="" ;; esac
            [ -n "$when" ] && [ $((when + SUBAGENT_NOTIFY_GRACE)) -ge "$mt" ] && continue
            # 2. Interrupted by the user → finished. Cached by mtime+size.
            v="${INT_CACHE[$f]:-}"
            if [ "${v%=*}" != "$mt.$size" ]; then
                # Keep the `| tail -n 1` fork: `${last##*$'\n'}` on 64 KB is
                # quadratic in bash (measured 159 ms, 2026-10-07).
                last=$(tail -c 65536 "$f" 2>/dev/null | tail -n 1)
                case "$last" in
                    *'"type":"user"'*'"type":"text","text":"[Request interrupted by user'*) v="$mt.$size=1" ;;
                    *) v="$mt.$size=0" ;;
                esac
                INT_CACHE[$f]="$v"
            fi
            [ "${v#*=}" = 1 ] && continue
            # 3. Otherwise it is running.
            return 0
        done
    done
    return 1
}

# True if the claude session owning PID has a background Workflow in flight.
# Runtime dir without its completion file = running (see header). Scoped to
# the session's own project/<sid> dirs so other panes' workflows don't leak in.
session_has_running_workflow() {
    local d wfid mt now base b
    resolve_session_bases "$1" || return 1
    printf -v now '%(%s)T' -1
    for b in "${SESSION_BASES[@]}"; do
    base="$SESSION_PROJ/$b"
    [ -d "$base/subagents/workflows" ] || continue
    for d in "$base"/subagents/workflows/wf_*/; do
        [ -d "$d" ] || continue
        # ${d%/} then ##*/, not basename: these paths are cwd-munged and
        # start with a dash ("-Users-mackhaymond-..."), which basename would
        # parse as options if the path were ever relative.
        wfid="${d%/}"; wfid="${wfid##*/}"
        # A RESUMED run (Workflow resumeFromRunId) writes into this same dir
        # while its old completion file stays (2026-10-25: a run killed at
        # 16:48 was live again at 19:26 under a "killed" file), so the file
        # only means done while the journal is not newer than it. Measured on
        # all 88 runs: a normal run writes its journal 2-3 ms BEFORE the
        # completion file; `-nt` is builtin (fork-free, whole seconds, a tie
        # is done). PINNED to agent-bg-pending and Probes.swift (invariants).
        [ -f "$base/workflows/$wfid.json" ] && ! [ "$d/journal.jsonl" -nt "$base/workflows/$wfid.json" ] && continue   # completion file, not resumed since → done
        # Backstop against a crashed/stale runtime dir. mtime is the only
        # liveness signal, but transcripts go quiet during long stalls (API
        # backoff, a tool with no timeout, a permission gate), so the old
        # 600s floor darkened the gear on workflows that were still running
        # (worst measured quiet gap on this machine: 394s). An hour gives
        # 9x that margin and still SELF-HEALS: a plain age test, on purpose.
        # Anchoring "live" to the session's own start instead would mean a
        # dir created this session never expires, so one crashed run would
        # pin the gear — and since done+workflow renders the tab untinted,
        # that would suppress this window's green for the rest of the
        # session. CuaNotch's runningWorkflows() must keep the same rule.
        mt=$(stat -f %m "$d"/agent-*.jsonl "$d/journal.jsonl" 2>/dev/null | sort -rn | head -1)
        case "$mt" in *[!0-9]*) mt="" ;; esac   # digits only before $(( ))
        # The age backstop AND the process-start floor (SESSION_STARTED): a
        # run last written before this process started is an earlier one's.
        [ -n "$mt" ] && [ "$mt" -ge "$SESSION_STARTED" ] && [ $((now - mt)) -lt 3600 ] && return 0
    done
    done
    return 1
}

# ---------------------------------------------------------------- KIDS
# DELEGATED CHILDREN (docs/agent-tab-indicator.md, "Delegated children").
# abby-delegate opens real claude tabs beside abby's and marks each with
# @agent_parent (abby's window id) and @agent_parent_pane. Such a tab is
# abby's subagent, not an agent of its own: no dot, no NEEDS YOU of its own,
# no finish of its own; the parent reads as working while it is busy and
# surfaces its questions. Everything that reads this trusts ONLY the derived
# options the plan below writes (the contract, shared with agent-ui and
# CuaNotch):
#
#   child  @agent_child    = P (its IMMEDIATE parent), while P is LIVE and
#                            the child is visible (else unset)
#   root   @agent_kids     = "<total> <busy>" over ALL its live descendants
#                            (a child of a live child belongs to that child's
#                            ROOT: the top live ancestor; only a root carries
#                            @agent_kids / @agent_kids_ask); unset with none.
#                            BUSY = agent-status's `busy` verdict for the
#                            child (contract §3, the one rule): run, ask or
#                            starting is busy, paused is busy but PAUSED
#                            (below), empty is not. `starting` reads
#                            @agent_kid_since, which this plan stamps the
#                            first time it sees the marked tab not started
#                            (no @agent_state, or idle with no
#                            @agent_turn_start) and drops once it starts or
#                            loses its mark; a stamp this plan writes is one
#                            agent-status has not read yet, so that child
#                            counts as starting (what agent-status says of
#                            it once the stamp lands).
#   root   @agent_kids_ask = "<child id>\t<child state>\t<child @agent_detail>"
#                            for the asking descendant (needs-input or failed,
#                            or published @agent_show needs-you / failed: a
#                            seen gate asks, recorded as needs-input, as
#                            agent-status's kids.ask has it) that ranks first: UNSEEN before seen (seen = its
#                            @agent_seen_at is at or after the epoch of its
#                            @agent_since: Mack has looked at this ask), then
#                            failed before needs-input, then the oldest
#                            @agent_since, then the lowest window id. Unset
#                            when no child asks. The ONE
#                            most urgent pointer (tab colour, CuaNotch);
#                            NEEDS YOU lists every asking child itself.
#   parent @agent_kids_sub = "<total> <busy>" over its OWN subtree, on EVERY
#                            live parent (a root and an intermediate child
#                            alike; on a root it equals @agent_kids). BUSY as
#                            above. It is what holds an intermediate's Stop
#                            (the indicator) and lights its gear (the watcher).
#   ex-child @agent_kid_orphan = "<the old parent's letter, else its window
#                            id>": written when the PARENT'S AGENT IS GONE -
#                            its window closed (at once), or no @agent_state
#                            any more (its SessionEnd's clear_state, the
#                            watcher's GC) for KIDS_ORPHAN_GRACE s, from the
#                            first plan that saw it so: that sighting is
#                            @agent_kid_orphan_at "<epoch>" on the child,
#                            unset again if the parent gets a state back.
#                            The same write unsets the child's @agent_parent,
#                            @agent_parent_pane, @agent_child and
#                            @agent_kid_since, so an agent started in that
#                            window later never adopts it. The child keeps its
#                            @agent_spawn_* identity (agent-spawn result still
#                            finds it). A parked (hidden) or home parent is
#                            not gone: not live, but not severed either.
#   global @agent_kids_any = 1 while any window carries an @agent_parent link,
#                            unset when none does: the in-format guard of
#                            tmux.conf's window-unlinked reconcile hook, so
#                            that hook costs nothing while nobody delegates.
#
# BUSY is split for the HOLD (not for the counts above, which stay as they
# were): KIDS_RUN[P] = P's busy descendants that are NOT paused, and
# KIDS_PAUSE[P] = the paused ones, for every live parent P. A parent held only
# by paused children shows `paused` (agent-status's show rule 5; its raw state
# stays the held `running`). The verdicts are ONE `agent-status batch` per plan, and
# only while some live child is counted. agent-status unreachable (missing,
# exit 2): kids_plan still plans every write that does not hang on busy (the
# orphan sever and its grace, @agent_child, @agent_kid_since, @agent_kids_ask,
# @agent_kids_any), leaves @agent_kids / @agent_kids_sub as they are and
# KIDS_RUN / KIDS_PAUSE at the last plan's answer (kids_reset leaves them),
# and returns 1: a broken binary never releases a hold on a guess.
#
# LIVE PARENT: window P exists, is not the child itself, has a non-empty
# @agent_state, is no space's home window (@space_home: the sidebar never
# draws a home as an agent), and at least one session it is linked into has
# no @space_hidden (a parked parent sits in stash, which is hidden). The
# CHILD must be visible the same way: a parked child is a plain agent and is
# not counted. A parked parent makes its children plain agents until it is
# back; a parent whose agent exited (or whose window closed) ORPHANS them for
# good (@agent_kid_orphan above). The
# parent's own @agent_state is never written here: surfacing a child's ask is
# the readers' job.
#
# Three steps, so the watcher can feed its own per-tick read in (no extra
# fork) and the indicator can run the whole thing standalone:
#   kids_reset; kids_row ... (one per list-windows / list-panes row); kids_plan
# BUSY'S SOURCE (KIDS_BUSY_FROM): `batch` (the default) asks agent-status
# fresh, one fork per plan; `published` reads each row's @agent_busy, the
# value `agent-status serve` publishes (contract §5.1), passed as kids_row's
# 19th argument - no fork. The watcher picks `published` on each tick whose
# serve daemon is alive (its 1 Hz plan then forks nothing), `batch` when it
# is not (a dead publisher's @agent_busy is stale); kids_reconcile (the
# indicator's Stop hold, the window-unlinked hook) always asks fresh.
# kids_plan leaves KIDS_CMD, ONE `\;`-chained tmux command list holding only
# the writes that change something (argv, never re-parsed by tmux: details are
# free text), and KIDS_RUN[P] / KIDS_PAUSE[P] = P's busy live descendants,
# not paused / paused (every live parent, see BUSY above).
# kids_apply runs KIDS_CMD. Requires bash 4 (associative arrays): callers on
# an older bash must not source this for kids (the indicator checks).
KIDS_US=$'\x1f'
# Bare tokens first; the free text (@agent_detail, @agent_kids_ask) rides
# last. The indicator strips controls from details, so neither holds a US.
# The four bare fields after @agent_seen_at (2026-11-24, external
# subagents): @agent_kids_sub (to write only what changed), @agent_key (the
# orphan label), the GLOBAL @agent_kids_any (a window format resolves it
# to the global value, so it costs no call of its own) and
# @agent_kid_orphan_at (the orphan grace's first sighting, digits). Then
# agent-status's published @agent_show (SHOW below), a bare word. Then
# @agent_asleep (AGENT SLEEP, below), spaces but no US.
#
# AGENT SLEEP (agent-sleep.sh). A sleeping member (@agent_asleep set: its
# agent process was ended on purpose, the tab keeps its options) is still
# THERE: a sleeping parent keeps its @agent_state, so it is live and its
# children are neither orphaned nor uncounted, and a sleeping child stays
# counted under its parent. But it is NEVER busy, whatever a stale verdict or
# a stale @agent_busy says (nothing of it runs: agent-status's own `busy`
# for such a tab is empty too), and it never starts the not-started clock
# (@agent_kid_since): sleep only takes a tab that is idle and done.
KIDS_FMT="#{window_id}${KIDS_US}#{@space_hidden}${KIDS_US}#{@agent_state}${KIDS_US}#{@agent_parent}${KIDS_US}#{@agent_child}${KIDS_US}#{@agent_kids}${KIDS_US}#{@agent_since}${KIDS_US}#{@agent_turn_start}${KIDS_US}#{@space_home}${KIDS_US}#{@agent_kid_since}${KIDS_US}#{@agent_seen_at}${KIDS_US}#{@agent_kids_sub}${KIDS_US}#{@agent_key}${KIDS_US}#{@agent_kids_any}${KIDS_US}#{@agent_kid_orphan_at}${KIDS_US}#{@agent_show}${KIDS_US}#{@agent_asleep}${KIDS_US}#{@agent_detail}${KIDS_US}#{@agent_kids_ask}"
declare -A K_SEEN K_VIS K_STATE K_PARENT K_CHILD K_KIDS K_SINCE K_DET K_ASK K_TSTART K_HOME K_KSINCE K_SEENAT KIDS_RUN
declare -A K_SUB K_KEY K_OAT KIDS_PAUSE K_PBUSY K_PSHOW K_SLEPT
KIDS_BUSY_FROM="${KIDS_BUSY_FROM:-batch}"
# K_EXIST: every window the read listed, kid fields or not (the caller sets
# it for EVERY row, before its filter): a parent missing from it is GONE.
declare -A K_EXIST
# agent-status's KIDS_START_GRACE (how long a not-started child is
# `starting`); the watcher's GC hold reads it.
KIDS_START_GRACE=60
# How long a parent that still exists may have no @agent_state before its
# children are orphaned (see ORPHAN): a codex session switch runs
# clear_state and writes the new state only after its own reads, and a /clear
# or --resume must keep the children.
KIDS_ORPHAN_GRACE=5
K_WINS=()
KIDS_CMD=()
K_ANY=""   # some row carried a kid field: without one, kids_plan is a no-op
K_KANY=""  # @agent_kids_any (global) as read

kids_reset() {
    K_SEEN=(); K_VIS=(); K_STATE=(); K_PARENT=(); K_CHILD=(); K_KIDS=()
    K_SINCE=(); K_DET=(); K_ASK=(); K_TSTART=(); K_HOME=(); K_KSINCE=(); K_SEENAT=()
    K_SUB=(); K_KEY=(); K_OAT=(); K_EXIST=(); K_PBUSY=(); K_PSHOW=(); K_SLEPT=()
    K_WINS=(); KIDS_CMD=(); K_ANY=""; K_KANY=""
}

# kids_row WIN HIDDEN STATE PARENT CHILD KIDS SINCE DETAIL ASK TURN_START
# _ HOME KID_SINCE SEEN_AT [KIDS_SUB KEY KIDS_ANY ORPHAN_AT [BUSY [SHOW [ASLEEP]]]]: one
# row of a window (the 11th argument, once @agent_pending, is ignored: the
# watcher still passes it; BUSY = the window's published @agent_busy, read
# only when KIDS_BUSY_FROM=published; SHOW = its published @agent_show, which
# makes a child whose own state is not needs-input - a seen gate - ask too)
# (a window linked into several sessions
# comes once per link: its fields are taken from the first, and it is visible
# if ANY link's session is not hidden). Callers may skip rows with no state
# and no kid field at all: such a window can be neither a parent nor a child,
# nor hold a stale option. (A not-yet-started child has @agent_parent.)
kids_row() {
    local w="$1"
    case "$w" in @[0-9]*) ;; *) return 0 ;; esac
    if [ -z "${K_SEEN[$w]+x}" ]; then
        K_SEEN[$w]=1; K_WINS+=("$w")
        K_STATE[$w]="$3"; K_PARENT[$w]="$4"; K_CHILD[$w]="$5"; K_KIDS[$w]="$6"
        K_SINCE[$w]="$7"; K_DET[$w]="$8"; K_ASK[$w]="$9"
        K_TSTART[$w]="${10:-}"; K_HOME[$w]="${12:-}"
        K_KSINCE[$w]="${13:-}"; K_SEENAT[$w]="${14:-}"
        K_SUB[$w]="${15:-}"; K_KEY[$w]="${16:-}"; K_OAT[$w]="${18:-}"; K_PBUSY[$w]="${19:-}"; K_PSHOW[$w]="${20:-}"
        K_SLEPT[$w]="${21:-}"
        [ -z "$4$5$6$9${13:-}${15:-}${18:-}" ] || K_ANY=1
    fi
    [ -z "${17:-}" ] || { K_KANY=1; K_ANY=1; }
    # tmux's truth: hidden = non-empty and not "0".
    case "$2" in ''|0) K_VIS[$w]=1 ;; esac
}

# kids_verdicts WIN...: K_BUSY[WIN] = 0 busy, 2 busy but PAUSED, 1 not busy,
# from agent-status's `busy` verdict (see BUSY above), ONE batch call for all.
# Status 1 when agent-status cannot answer (nothing set).
declare -A K_BUSY
kids_verdicts() {
    local in out line val i=0 w
    local -a wins=("$@")
    K_BUSY=()
    printf -v in '%s busy\n' "$@"
    in="${in%$'\n'}"                  # the here-string adds its own
    out=$("${AGENT_STATUS_BIN:-$HOME/.local/bin/agent-status}" batch <<<"$in" 2>/dev/null) || return 1
    # CODE TAB VALUE TAB WHY, VALUE maybe empty (no IFS split: tab is IFS
    # whitespace).
    while read -r line; do
        w="${wins[$i]:-}"; i=$((i + 1))
        [ -n "$w" ] || continue
        val="${line#*$'\t'}"; val="${val%%$'\t'*}"
        case "$val" in run|ask|starting) K_BUSY[$w]=0 ;; paused) K_BUSY[$w]=2 ;; *) K_BUSY[$w]=1 ;; esac
    done <<<"$out"
    [ "$i" -eq "${#wins[@]}" ]
}

# kids_published WIN...: K_BUSY as kids_verdicts, from each row's published
# @agent_busy (K_PBUSY, KIDS_BUSY_FROM=published): builtins only, never fails.
kids_published() {
    local w
    K_BUSY=()
    for w in "$@"; do
        case "${K_PBUSY[$w]:-}" in run|ask|starting) K_BUSY[$w]=0 ;; paused) K_BUSY[$w]=2 ;; *) K_BUSY[$w]=1 ;; esac
    done
}

# kids_set WIN OPT WANT HAVE: append the write (or unset) that takes HAVE to
# WANT to KIDS_CMD, nothing when they agree.
kids_set() {
    [ "$3" != "$4" ] || return 0
    if [ -n "$3" ]; then
        KIDS_CMD+=(${KIDS_CMD[0]+\;} set-option -w -t "$1" "$2" "$3")
    else
        KIDS_CMD+=(${KIDS_CMD[0]+\;} set-option -uw -t "$1" "$2")
    fi
}

kids_plan() {
    local w p r st e rk sa cur want now ks n rc any=""
    local -A want_child=() root=() want_ks=() n_tot=() n_run=() ask_w=() ask_r=() ask_e=() ask_s=() seen=()
    local -A sever=() s_tot=() s_busy=() s_run=() s_pause=() want_oat=() new_ks=()
    local unknown=""
    KIDS_CMD=()
    # COST: the watcher plans every tick. Nobody delegating (no kid field
    # anywhere) is the common case, and returns here; otherwise only the
    # windows involved reach kids_set. Measured 2026-11-17, builtins only:
    # 25 agent rows through kids_row + this plan, ~0.5 ms with nobody
    # delegating, ~1 ms with five children; plus, with KIDS_BUSY_FROM=batch
    # only, the one agent-status fork while a live child is counted (~13 ms
    # on a small server). The watcher reads the published @agent_busy
    # instead (BUSY'S SOURCE above): no fork.
    [ -n "$K_ANY" ] || { KIDS_RUN=(); KIDS_PAUSE=(); return 0; }
    printf -v now '%(%s)T' -1
    # 1. Who is a live child of whom (the immediate parent), and the
    #    not-started stamp of every marked tab that has not started - no
    #    state, or idle with no @agent_turn_start (kept, or now).
    for w in ${K_WINS[@]+"${K_WINS[@]}"}; do
        p="${K_PARENT[$w]}"
        [ -n "$p" ] || continue
        # ORPHAN: the parent's agent is gone. Its window closed (not in the
        # read at all): severed at once. Its window there with no state (its
        # SessionEnd or the watcher's GC cleared it): severed once it has
        # stayed so for KIDS_ORPHAN_GRACE s, counted from the first plan
        # that saw it (@agent_kid_orphan_at on the child, dropped if the
        # parent has a state again) - a codex session switch is stateless
        # for a moment and keeps its children. Severed for good: an agent
        # started in that window later adopts nobody. (A self-link is junk,
        # never live, and left alone.)
        if [ "$p" != "$w" ]; then
            if [ -z "${K_EXIST[$p]+x}" ]; then
                sever[$w]="${K_KEY[$p]:-$p}"
                continue
            elif [ -z "${K_SEEN[$p]+x}" ] || [ -z "${K_STATE[$p]}" ]; then
                ks="${K_OAT[$w]}"
                if [[ $ks =~ ^[0-9]{1,12}$ ]] && [ $(( now - 10#$ks )) -ge "$KIDS_ORPHAN_GRACE" ]; then
                    sever[$w]="${K_KEY[$p]:-$p}"
                    continue
                fi
                [[ $ks =~ ^[0-9]{1,12}$ ]] || ks="$now"
                want_oat[$w]="$ks"
            fi
        fi
        any=1
        if [ -n "${K_SLEPT[$w]:-}" ]; then
            want_ks[$w]="${K_KSINCE[$w]}"    # AGENT SLEEP: kept as it is, never started
        elif [ -z "${K_STATE[$w]}" ] || { [ "${K_STATE[$w]}" = idle ] && [ -z "${K_TSTART[$w]}" ]; }; then
            ks="${K_KSINCE[$w]}"
            case "$ks" in ''|*[!0-9]*) ks="$now"; new_ks[$w]=1 ;; esac
            want_ks[$w]="$ks"
        fi
        [ "$p" != "$w" ] && [ -n "${K_SEEN[$p]+x}" ] \
            && [ -n "${K_STATE[$p]}" ] && [ -z "${K_HOME[$p]}" ] \
            && [ -n "${K_VIS[$p]+x}" ] && [ -n "${K_VIS[$w]+x}" ] || continue
        want_child[$w]="$p"
    done
    # 2. Each child's ROOT: up the immediate parents to one that is no live
    #    child itself. A loop (or a chain past 32) has no root: not counted.
    for w in "${!want_child[@]}"; do
        r="${want_child[$w]}"; n=0; seen=(["$w"]=1)
        while [ -n "${want_child[$r]:-}" ] && [ -z "${seen[$r]:-}" ] && [ "$n" -lt 32 ]; do
            seen[$r]=1; r="${want_child[$r]}"; n=$((n + 1))
        done
        [ -z "${want_child[$r]:-}" ] && root[$w]="$r"
    done
    # 3. Count and rank every live descendant toward its root, busy as
    #    agent-status says (a stamp written by this plan: starting). Not
    #    answered: busy is unknown (see BUSY above).
    if [ "${#root[@]}" -gt 0 ]; then
        if [ "$KIDS_BUSY_FROM" = published ]; then
            kids_published "${!root[@]}"
        else
            kids_verdicts "${!root[@]}" || unknown=1
        fi
    fi
    [ -n "$unknown" ] || { KIDS_RUN=(); KIDS_PAUSE=(); }
    for w in "${!root[@]}"; do
        r="${root[$w]}"
        n_tot[$r]=$(( ${n_tot[$r]:-0} + 1 ))
        rc="${K_BUSY[$w]:-1}"
        [ -z "${new_ks[$w]:-}" ] || rc=0
        [ -z "${K_SLEPT[$w]:-}" ] || rc=1    # AGENT SLEEP: never busy
        [ "$rc" = 1 ] || n_run[$r]=$(( ${n_run[$r]:-0} + 1 ))
        # Every ancestor's own subtree (@agent_kids_sub, KIDS_RUN/PAUSE):
        # up the immediate parents to the root (step 2 bounded the chain).
        p="${want_child[$w]}"; n=0
        while [ -n "$p" ] && [ "$n" -lt 33 ]; do
            s_tot[$p]=$(( ${s_tot[$p]:-0} + 1 ))
            case "$rc" in
                0) s_busy[$p]=$(( ${s_busy[$p]:-0} + 1 )); s_run[$p]=$(( ${s_run[$p]:-0} + 1 )) ;;
                2) s_busy[$p]=$(( ${s_busy[$p]:-0} + 1 )); s_pause[$p]=$(( ${s_pause[$p]:-0} + 1 )) ;;
            esac
            [ "$p" != "$r" ] || break
            p="${want_child[$p]:-}"; n=$((n + 1))
        done
        st="${K_STATE[$w]}"
        # The ask follows agent-status too (its kids.ask: show failed or
        # needs-you): a child at a seen gate (idle + @agent_pending) is
        # needs-you there, so it asks here, as needs-input. The raw state
        # still counts, so a reconcile that runs before the publish (a
        # child's own event) is not a tick late.
        case "$st" in needs-input|failed) ;; *)
            case "${K_PSHOW[$w]:-}" in needs-you) st=needs-input ;; failed) st=failed ;; esac ;;
        esac
        case "$st" in
            needs-input|failed)
                # The rank's first two keys in one number: unseen failed 0,
                # unseen needs-input 1, seen failed 2, seen needs-input 3.
                rk=1; [ "$st" = failed ] && rk=0
                e="${K_SINCE[$w]%% *}"
                case "$e" in ''|*[!0-9]*) e=9999999999 ;; esac
                e=$((10#$e))
                sa="${K_SEENAT[$w]}"
                case "$sa" in ''|*[!0-9]*) ;; *)
                    [ "$e" != 9999999999 ] && [ "$((10#$sa))" -ge "$e" ] && rk=$((rk + 2)) ;;
                esac
                cur="${ask_w[$r]:-}"
                if [ -z "$cur" ] || [ "$rk" -lt "${ask_r[$r]}" ] \
                   || { [ "$rk" = "${ask_r[$r]}" ] && { [ "$e" -lt "${ask_e[$r]}" ] \
                        || { [ "$e" = "${ask_e[$r]}" ] && [ "${w#@}" -lt "${cur#@}" ]; }; }; }; then
                    ask_w[$r]="$w"; ask_r[$r]="$rk"; ask_e[$r]="$e"; ask_s[$w]="$st"
                fi ;;
        esac
    done
    for w in ${K_WINS[@]+"${K_WINS[@]}"}; do
        [ -n "${want_child[$w]:-}${K_CHILD[$w]}${n_tot[$w]:-}${K_KIDS[$w]}${K_ASK[$w]}${want_ks[$w]:-}${K_KSINCE[$w]}${s_tot[$w]:-}${K_SUB[$w]}${sever[$w]:-}${want_oat[$w]:-}${K_OAT[$w]}" ] || continue
        if [ -n "${sever[$w]:-}" ]; then
            # The orphan write (see ORPHAN above): the label, then the link.
            KIDS_CMD+=(${KIDS_CMD[0]+\;} set-option -w -t "$w" @agent_kid_orphan "${sever[$w]}"
                       \; set-option -uw -t "$w" @agent_parent \; set-option -uw -t "$w" @agent_parent_pane)
        fi
        kids_set "$w" @agent_kid_orphan_at "${want_oat[$w]:-}" "${K_OAT[$w]}"
        kids_set "$w" @agent_child "${want_child[$w]:-}" "${K_CHILD[$w]}"
        kids_set "$w" @agent_kid_since "${want_ks[$w]:-}" "${K_KSINCE[$w]}"
        if [ -z "$unknown" ]; then
            want=""
            if [ -n "${s_tot[$w]:-}" ]; then
                want="${s_tot[$w]} ${s_busy[$w]:-0}"
                KIDS_RUN[$w]="${s_run[$w]:-0}"
                KIDS_PAUSE[$w]="${s_pause[$w]:-0}"
            fi
            kids_set "$w" @agent_kids_sub "$want" "${K_SUB[$w]}"
            want=""
            if [ -n "${n_tot[$w]:-}" ]; then
                want="${n_tot[$w]} ${n_run[$w]:-0}"
            fi
            kids_set "$w" @agent_kids "$want" "${K_KIDS[$w]}"
        fi
        want=""
        if [ -n "${ask_w[$w]:-}" ]; then
            cur="${ask_w[$w]}"
            want="$cur"$'\t'"${ask_s[$cur]}"$'\t'"${K_DET[$cur]}"
        fi
        kids_set "$w" @agent_kids_ask "$want" "${K_ASK[$w]}"
    done
    # The window-unlinked hook's guard (@agent_kids_any): set while any link
    # is left after the severing above, unset when none is.
    if [ -n "$any" ] && [ -z "$K_KANY" ]; then
        KIDS_CMD+=(${KIDS_CMD[0]+\;} set-option -g @agent_kids_any 1)
    elif [ -z "$any" ] && [ -n "$K_KANY" ]; then
        KIDS_CMD+=(${KIDS_CMD[0]+\;} set-option -gu @agent_kids_any)
    fi
    [ -z "$unknown" ]
}

# kids_apply: run KIDS_CMD, then post the STATE NOTICE (agent-state contract
# §5.3: `agent-status serve` republishes on it; these writes move @agent_busy,
# family and kids inputs). KIDS_NO_NOTICE=1: the caller posts it itself (the
# watcher, once per tick after all its writes). One notifyutil fork, only
# when something was written.
kids_apply() {
    [ "${#KIDS_CMD[@]}" -gt 0 ] || return 0
    tmux "${KIDS_CMD[@]}" >/dev/null 2>&1 || true
    [ -z "${KIDS_NO_NOTICE:-}" ] || return 0
    local name="${AGENT_STATE_NOTICE-com.mackhaymond.tmux.agent-state}"
    [ -n "$name" ] && notifyutil -p "$name" >/dev/null 2>&1
    return 0
}

# kids_reconcile: the whole thing, standalone - ONE `list-windows -a` read,
# one agent-status batch (while a live child is counted) and at most ONE
# write; KIDS_RUN is then the live answer. The indicator runs it
# on a child's state-changing event (so the parent moves at once) and on a
# parent's Stop (so the hold is decided on the children as they are, not on
# an @agent_kids two racing reconciles may have left stale); the watcher
# instead folds its own per-tick read through kids_row.
# Returns 1 when the read failed (nothing is known) or agent-status did
# (busy unknown: the rest is still written, see BUSY above).
kids_reconcile() {
    # Busy always fresh here, whatever the caller's env says (the published
    # @agent_busy may predate the event that brought us here).
    local KIDS_BUSY_FROM=batch
    local rows w h st p c k si ts hm ks sa sub key kany oat sh sl d a rc=0
    rows=$(tmux list-windows -a -F "$KIDS_FMT" 2>/dev/null) || return 1
    kids_reset
    while IFS="$KIDS_US" read -r w h st p c k si ts hm ks sa sub key kany oat sh sl d a; do
        [ -z "$w" ] || K_EXIST[$w]=1
        # (kany: the global, on every row - so a stale guard is cleared here
        # even when no window carries a kid field any more.)
        [ -n "$st$p$c$k$a$ks$sub$kany" ] || continue
        kids_row "$w" "$h" "$st" "$p" "$c" "$k" "$si" "$d" "$a" "$ts" "" "$hm" "$ks" "$sa" "$sub" "$key" "$kany" "$oat" \
                 "" "$sh" "$sl"
    done <<<"$rows"
    kids_plan || rc=1
    kids_apply
    return "$rc"
}
