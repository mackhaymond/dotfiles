#!/usr/bin/env python3
"""snooze-recommend — the snooze an agent recommended in its latest reply.

An agent that has wrapped up ends its reply with one bold-caps line
(~/.claude/CLAUDE.md, "Say when you're safe to settle"), one form of which is

    **SAFE TO SETTLE, RECOMMEND SNOOZE UNTIL <date>**  [what happens then]

snooze.sh's menu asks this, when it opens on ONE agent window, whether that
agent's latest reply recommends a time; if so the menu's first item is it.

  snooze-recommend.py window <kind> <harness> <window> <pane> <rollout> <record>
        the window's agent (its @agent_kind, @agent_harness, window id, pane
        id, @agent_rollout, @agent_record, as snooze.sh reads them in one
        display-message): "<epoch>\\t<label>" on stdout, or nothing
  snooze-recommend.py file <kind> <transcript>
        the same, from a transcript file (tests, debugging)
  snooze-recommend.py text [--at <epoch>]
        the same, from a reply on stdin written at <epoch> (default: now)
  snooze-recommend.py settle [--at <epoch>]
        THE SETTLE VERDICT of a reply on stdin (the tab indicator's Stop, for
        @agent_settle; settle_verdict): `settle`, `park` or `snooze <epoch>`
        when its last non-empty line is a BOLD SAFE TO SETTLE line, else
        nothing

Always exit 0 with nothing printed when there is no recommendation: no
transcript, no reply, a newer prompt after it, no line of the form, a date
that does not read, or one already past. Never an error on stdout.

WHERE THE REPLY IS (cheap: read only when the menu opens, a bounded tail).
  claude / abby  ~/.claude/sessions/<pid>.json (abby: ~/.claude-abby; with
                 CLAUDE_CONFIG_DIR only that dir) whose "tmux" field names the
                 pane ("main:@209.%217", matched on the pane id) and whose pid
                 is alive, the newest; its sessionId's transcript
                 <dir>/projects/*/<sessionId>.jsonl
  codex          @agent_rollout (the rollout jsonl)
  copilot        @agent_record (session-state/<id>/events.jsonl)
  agy            @agent_record (conversations/<id>.db) → brain/<id>/
                 .system_generated/logs/transcript.jsonl
  opencode, grok none: their only reader is an `export` subprocess (seconds)
The readers are agent-spawn's (read_claude, read_codex, …), on a tail of the
file: the last TAIL bytes, more (up to TAIL_MAX) only when that tail holds no
reply and no prompt at all.

THE LATEST REPLY is the last assistant message of the latest turn: its text
blocks (a Claude message is one or more entries sharing a message id), and
only if no real prompt came after it (a prompt means a new turn has started:
whatever the old reply said is no longer the agent's last word).

THE LINE. Of the reply's lines outside ``` fences, with every *, __ and `
dropped, the LAST one that starts "SAFE TO SETTLE" (any case) decides: it
must go on, after a comma, colon, semicolon or dash (or nothing), with
"RECOMMEND SNOOZE UNTIL", then the date. A plain SAFE TO SETTLE or a park as
the last such line is no recommendation, whatever came before it.

THE DATE is read by snooze-when.py (its grammar: "Jan 3", "January 3, 2027",
"2027-01-03", "Monday", "tomorrow 9am", "Sun Jan 3", "Jan 3 at 2pm", ...) AS
OF THE REPLY'S OWN TIME (the entry's timestamp, else the file's mtime): a
"tomorrow" written yesterday is today. Text after the date is cut at a dash,
a bracket, a semicolon, "?", "!", ": " or ". ", then the longest run of
leading words that reads as a time is taken ("Monday 9am when CI is green" →
"Monday 9am"; at most MAX_WORDS words). A run goes past a comma only into
the rest of a date or a time ("January 3, 2027", "Jan 3, 2pm"), never into a
duration or a bare number: "Jan 3, 2 weeks after launch" is Jan 3.
The time must still be in the future NOW ($SNOOZE_NOW, else the clock).

THE LABEL (local time, against now): "today 18:00", "tomorrow 9:00",
"Mon 9:00" (within 6 days), else "Sun Jan 3 9:00" ("Sun Jan 3 2027 9:00" in
another year).

Environment: SNOOZE_WHEN (the time reader; else snooze-when.py beside this
file, else ~/.config/tmux/scripts/snooze-when.py), SNOOZE_NOW, CLAUDE_CONFIG_DIR,
COPILOT_HOME (not needed: @agent_record is the path), HOME.
"""
import calendar
import glob
import json
import os
import re
import sys
import time

TAIL = 256 * 1024
TAIL_MAX = 8 * 1024 * 1024
MAX_WORDS = 12
HOME = os.path.expanduser("~")


# --- the time reader ----------------------------------------------------------

_W = None


def reader():
    """snooze-when.py, loaded once as a module."""
    global _W
    if _W is not None:
        return _W
    here = os.path.dirname(os.path.abspath(__file__))
    cands = [os.environ.get("SNOOZE_WHEN", ""), os.path.join(here, "snooze-when.py"),
             os.path.join(here, "executable_snooze-when.py"),
             os.path.join(HOME, ".config/tmux/scripts/snooze-when.py")]
    path = next((c for c in cands if c and os.path.isfile(c)), None)
    if not path:
        raise ImportError("no snooze-when.py")
    import importlib.util
    spec = importlib.util.spec_from_file_location("snooze_when", path)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    _W = mod
    return mod


def now_epoch():
    v = os.environ.get("SNOOZE_NOW", "")
    return int(v) if v.isdigit() and len(v) < 12 else int(time.time())


def read_at(text, at):
    """snooze-when's epoch for `text` as if read at epoch `at`, or None."""
    w = reader()
    old = os.environ.get("SNOOZE_NOW")
    os.environ["SNOOZE_NOW"] = str(int(at))
    try:
        n = w.Now()
    finally:
        if old is None:
            del os.environ["SNOOZE_NOW"]
        else:
            os.environ["SNOOZE_NOW"] = old
    try:
        return w.safe_when(text, n)
    except w.No:
        return None
    except Exception:           # a reader bug is no recommendation, never a crash
        return None


# --- the line -----------------------------------------------------------------

SETTLE = re.compile(r"^\s*SAFE\s+TO\s+SETTLE\b", re.I)
SNOOZE = re.compile(r"^\s*SAFE\s+TO\s+SETTLE\s*[,:;—–-]?\s*RECOMMEND\s+SNOOZE\s+UNTIL\b"
                    r"\s*[:,—–-]?\s*(?P<rest>.*)$", re.I)
ABBR = re.compile(r"\b(jan|feb|mar|apr|jun|jul|aug|sept?|oct|nov|dec|mon|tues?|wed|thu|thur|thurs|fri|sat|sun)\.",
                  re.I)
AMPM = re.compile(r"\b([ap])\.\s?m\.?(?=\s|$|[,;)])", re.I)
CUT = re.compile(r"\s*[—–]|\s+--?\s|\s*[(\[;!?]|:\s|:$|\.\s|\.$")


PARK = re.compile(r"^\s*SAFE\s+TO\s+SETTLE\s*[,:;—–-]?\s*RECOMMEND\s+PARK\b", re.I)
BOLD = re.compile(r"^\s*(\*\*|__)")


def settle_line(reply):
    """The last SAFE TO SETTLE line of the reply (outside code fences), with
    emphasis dropped, or None. (The snooze menu's rule, `recommended`; the
    settle verdict's is stricter, `final_line`.)"""
    last, fence = None, False
    for line in reply.splitlines():
        if line.lstrip().startswith("```"):
            fence = not fence
            continue
        if fence:
            continue
        s = line.replace("*", "").replace("__", "").replace("`", "")
        if SETTLE.match(s):
            last = s.strip()
    return last


def final_line(reply):
    """The reply's last non-empty line, with emphasis dropped, when it is a
    BOLD SAFE TO SETTLE line (it starts with ** or __, as the rule writes
    it): the verdict ENDS the reply. A code block after it counts as more
    reply (its closing fence is the last line); one before it is no matter."""
    last = None
    for line in (reply or "").splitlines():
        if line.strip():
            last = line
    if last is None or not BOLD.match(last):
        return None
    s = last.replace("*", "").replace("__", "").replace("`", "")
    return s.strip() if SETTLE.match(s) else None


def settle_verdict(reply, at):
    """THE SETTLE VERDICT the tab indicator publishes as @agent_settle at a
    turn's end, from the reply's LAST non-empty line when that is a bold
    SAFE TO SETTLE line (`final_line`; a reason after the bold part on that
    line changes nothing; such a line mid-reply, with more after it, is no
    verdict) → `park` (RECOMMEND PARK), `snooze <epoch>` (RECOMMEND SNOOZE
    UNTIL a date that reads, still ahead, as `recommended` reads it), else
    `settle` (a plain one, any other recommendation, or a date that does not
    read or has passed). None: no such line. The snooze menu's `recommended`
    keeps its own looser rule (the last such line anywhere)."""
    line = final_line(reply)
    if not line:
        return None
    if PARK.match(line):
        return "park"
    if SNOOZE.match(line):
        rec = recommended(line, at)
        if rec:
            return "snooze %d" % rec[0]
    return "settle"


def date_text(rest):
    """The words of `rest` that could be the date: cut at the first clause
    break, abbreviation dots and a.m./p.m. made plain."""
    s = AMPM.sub(lambda m: m.group(1) + "m", rest)
    s = ABBR.sub(r"\1", s)
    s = s.replace(" @ ", " at ")
    m = CUT.search(s)
    if m:
        s = s[:m.start()]
    return s.split()[:MAX_WORDS]


AMPM_WORDS = frozenset("am pm a p".split())
NOT_AFTER_COMMA = frozenset("minutes minute mins min m hours hour hrs hr h days day d weeks week wks wk w "
                            "fortnight fortnights month months mo mos year years yr yrs y from in after "
                            "before later".split())


def comma_ok(words):
    """A run of words may go past a comma only into the rest of a date or a
    time ("January 3, 2027", "Jan 3, 2pm", "Monday, 9 am"), never into a
    duration or a bare number ("Jan 3, 2 weeks after launch" is Jan 3)."""
    low = [w.lower().rstrip(",.:") for w in words]
    months = reader().MONTH
    for i, w in enumerate(words[:-1]):
        if not w.endswith(","):
            continue
        for j in range(i + 1, len(low)):
            x, nxt = low[j], (low[j + 1] if j + 1 < len(low) else "")
            if x in NOT_AFTER_COMMA:
                return False
            # A bare number: an hour after "at" or before am/pm, or a day
            # beside its month ("January 3", "3 January").
            if x.isdigit() and len(x) <= 2 and not (low[j - 1] == "at" or low[j - 1] in months
                                                    or nxt in AMPM_WORDS or nxt in months):
                return False
        break
    return True


def recommended(reply, at):
    """(epoch, the date words) the reply recommends, read as of `at`; None
    when it recommends none (or the time has passed by now)."""
    line = settle_line(reply or "")
    if not line:
        return None
    m = SNOOZE.match(line)
    if not m:
        return None
    words = date_text(m.group("rest"))
    now = now_epoch()
    for n in range(len(words), 0, -1):
        cand = [w.rstrip(",.:") for w in words[:n]]
        if not cand[-1] or not comma_ok(words[:n]):
            continue
        t = read_at(" ".join(cand), at)
        if t is not None:
            return (t, " ".join(cand)) if t > now else None
    return None


def label(t):
    now = now_epoch()
    a, b = time.localtime(t), time.localtime(now)
    days = (calendar.timegm((a.tm_year, a.tm_mon, a.tm_mday, 0, 0, 0)) -
            calendar.timegm((b.tm_year, b.tm_mon, b.tm_mday, 0, 0, 0))) // 86400
    hm = "%d:%02d" % (a.tm_hour, a.tm_min)
    if days == 0:
        return "today " + hm
    if days == 1:
        return "tomorrow " + hm
    if 1 < days < 7:
        return time.strftime("%a ", a) + hm
    y = "" if a.tm_year == b.tm_year else " %d" % a.tm_year
    return "%s %d%s %s" % (time.strftime("%a %b", a), a.tm_mday, y, hm)


# --- the transcript's latest reply --------------------------------------------

def tail_entries(path, size):
    """(entries, whole): the JSON objects of the last `size` bytes of path
    (the first, partial line dropped), and whether that was the whole file."""
    try:
        with open(path, "rb") as f:
            f.seek(0, 2)
            end = f.tell()
            start = max(0, end - size)
            f.seek(start)
            data = f.read()
    except OSError:
        return [], True
    lines = data.split(b"\n")
    if start > 0:
        lines = lines[1:]
    out = []
    for line in lines:
        line = line.strip()
        if not line:
            continue
        try:
            e = json.loads(line.decode("utf-8", "replace"))
        except ValueError:
            continue
        if isinstance(e, dict):
            out.append(e)
    return out, start == 0


def stamp_of(e):
    """An entry's own time (ISO "timestamp" / "created_at"), or None."""
    v = e.get("timestamp") or e.get("created_at")
    if not isinstance(v, str):
        return None
    m = re.match(r"(\d{4})-(\d\d)-(\d\d)[T ](\d\d):(\d\d):(\d\d)(?:\.\d+)?(Z|[+-]\d\d:?\d\d)?$", v.strip())
    if not m:
        return None
    y, mo, d, h, mi, s = (int(x) for x in m.groups()[:6])
    t = calendar.timegm((y, mo, d, h, mi, s))
    z = m.group(7)
    if z and z != "Z":
        sign = 1 if z[0] == "+" else -1
        z = z[1:].replace(":", "")
        t -= sign * (int(z[:2]) * 3600 + int(z[2:]) * 60)
    elif not z:
        t = int(time.mktime((y, mo, d, h, mi, s, 0, 0, -1)))
    return t


CODEX_CTX = re.compile(r"^\s*<(environment_context|user_instructions|permissions)|^# AGENTS\.md")


def scan(kind, entries):
    """(reply, its time or None, seen): the latest turn's last assistant
    message; reply None when a prompt came after it. seen: the entries held a
    reply or a prompt at all (else a longer tail may)."""
    reply, at, seen, mid = None, None, False, None
    for e in entries:
        if kind in ("claude", "abby"):
            if e.get("isSidechain") or e.get("isMeta"):
                continue
            c = (e.get("message") or {}).get("content")
            if e.get("type") == "user":
                if isinstance(c, str) or (isinstance(c, list) and any(
                        isinstance(b, dict) and b.get("type") == "text" for b in c)):
                    reply, at, seen, mid = None, None, True, None
            elif e.get("type") == "assistant" and isinstance(c, list):
                texts = [b["text"] for b in c if isinstance(b, dict) and b.get("type") == "text"
                         and isinstance(b.get("text"), str) and b["text"].strip()]
                if texts:
                    m_id = (e.get("message") or {}).get("id")
                    if m_id and m_id == mid and reply is not None:
                        reply += "\n\n" + "\n\n".join(texts)
                    else:
                        reply = "\n\n".join(texts)
                    at, seen, mid = stamp_of(e), True, m_id
        elif kind == "codex":
            p = e.get("payload") or {}
            if e.get("type") == "response_item" and p.get("type") == "message":
                parts = [c.get("text", "") for c in p.get("content") or [] if isinstance(c, dict)
                         and c.get("type") in ("input_text", "output_text")]
                if p.get("role") == "user" and any(not CODEX_CTX.search(t) for t in parts):
                    reply, at, seen = None, None, True
                elif p.get("role") == "assistant":
                    texts = [t for t in parts if t.strip()]
                    if texts:
                        reply, at, seen = "\n\n".join(texts), stamp_of(e), True
            elif e.get("type") == "event_msg" and p.get("type") == "task_complete" \
                    and isinstance(p.get("last_agent_message"), str) and p["last_agent_message"].strip():
                reply, at, seen = p["last_agent_message"], stamp_of(e), True
        elif kind == "copilot":
            if e.get("type") == "user.message":
                reply, at, seen = None, None, True
            elif e.get("type") == "assistant.message":
                c = (e.get("data") or {}).get("content")
                if isinstance(c, str) and c.strip():
                    reply, at, seen = c, stamp_of(e), True
        elif kind == "agy":
            if e.get("type") == "USER_INPUT":
                reply, at, seen = None, None, True
            elif e.get("type") == "PLANNER_RESPONSE":
                c = e.get("content")
                if isinstance(c, str) and c.strip():
                    reply, at, seen = c, stamp_of(e), True
    return reply, at, seen


def latest_reply(kind, path):
    """(reply text, its epoch) of the transcript's latest turn, or (None, None)."""
    size = TAIL
    while True:
        entries, whole = tail_entries(path, size)
        reply, at, seen = scan(kind, entries)
        if seen or whole or size >= TAIL_MAX:
            break
        size *= 4
    if reply is None:
        return None, None
    if at is None:
        try:
            at = int(os.path.getmtime(path))
        except OSError:
            at = now_epoch()
    return reply, at


# --- which transcript ---------------------------------------------------------

def pid_alive(pid):
    try:
        os.kill(int(pid), 0)
    except (OSError, ValueError, TypeError):
        return False
    return True


def claude_transcript(harness, pane):
    if not re.fullmatch(r"%\d+", pane or ""):
        return None
    if os.environ.get("CLAUDE_CONFIG_DIR"):
        dirs = [os.environ["CLAUDE_CONFIG_DIR"]]
    else:
        dirs = [os.path.join(HOME, ".claude"), os.path.join(HOME, ".claude-abby")]
        if harness == "abby":
            dirs.reverse()
    for d in dirs:
        best = None
        for p in glob.glob(os.path.join(d, "sessions", "*.json")):
            try:
                with open(p, encoding="utf-8", errors="replace") as f:
                    rec = json.load(f)
            except (OSError, ValueError):
                continue
            if not isinstance(rec, dict) or not isinstance(rec.get("tmux"), str):
                continue
            if rec["tmux"].rsplit(".", 1)[-1] != pane or not rec.get("sessionId"):
                continue
            if not pid_alive(rec.get("pid")):
                continue
            u = rec.get("updatedAt") or 0
            if best is None or (isinstance(u, (int, float)) and u > best[0]):
                best = (u if isinstance(u, (int, float)) else 0, rec["sessionId"])
        if best:
            sid = best[1]
            if not re.fullmatch(r"[A-Za-z0-9._-]+", sid):
                return None
            hits = glob.glob(os.path.join(d, "projects", "*", sid + ".jsonl"))
            if hits:
                return max(hits, key=lambda h: os.path.getmtime(h))
    return None


def find(kind, harness, pane, rollout, record):
    """(kind for the reader, transcript path) or (kind, None)."""
    if kind == "claude":
        return ("abby" if harness == "abby" else "claude"), claude_transcript(harness, pane)
    if kind == "codex":
        return kind, rollout if rollout and os.path.isfile(rollout) else None
    if kind == "copilot":
        return kind, record if record and os.path.isfile(record) else None
    if kind == "agy" and record:
        sid = re.sub(r"\.db$", "", os.path.basename(record))
        p = os.path.join(HOME, ".gemini", "antigravity-cli", "brain", sid,
                         ".system_generated", "logs", "transcript.jsonl")
        return kind, p if os.path.isfile(p) else None
    return kind, None


# --- main ---------------------------------------------------------------------

def answer(rec):
    if rec:
        sys.stdout.write("%d\t%s\n" % (rec[0], label(rec[0])))


def main(argv):
    verb, args = (argv[1] if len(argv) > 1 else ""), argv[2:]
    try:
        if verb == "window" and len(args) == 6:
            kind, harness, _win, pane, rollout, record = args
            k, path = find(kind, harness, pane, rollout, record)
            if path:
                reply, at = latest_reply(k, path)
                if reply is not None:
                    answer(recommended(reply, at))
        elif verb == "file" and len(args) == 2:
            reply, at = latest_reply(args[0], args[1])
            if reply is not None:
                answer(recommended(reply, at))
        elif verb == "text" and (not args or (len(args) == 2 and args[0] == "--at" and args[1].isdigit())):
            at = int(args[1]) if args else now_epoch()
            answer(recommended(sys.stdin.read(), at))
        elif verb == "settle" and (not args or (len(args) == 2 and args[0] == "--at" and args[1].isdigit())):
            at = int(args[1]) if args else now_epoch()
            v = settle_verdict(sys.stdin.read(), at)
            if v:
                sys.stdout.write(v + "\n")
        else:
            sys.stderr.write("usage: snooze-recommend.py window <kind> <harness> <window> <pane> <rollout> "
                             "<record> | file <kind> <path> | text [--at <epoch>] | settle [--at <epoch>]\n")
            return 2
    except Exception:           # no recommendation, never a broken menu
        return 0
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
