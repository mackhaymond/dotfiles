#!/usr/bin/python3 -sE
"""One fake for every system tool netfix may call (symlinked under each name).

Every invocation is appended to $NFT_LOG as a JSON line {"tool", "argv", "rule"}
BEFORE anything else happens, so tests can assert what was (not) called.

Behaviour comes from the scenario JSON at $NFT_SCENARIO:

    {"fixtures": "/abs/dir",
     "rules": {"ifconfig": [ {"match": "^en0$", "out_file": "healthy/ifconfig_en0.txt"},
                             {"match": "", "out": "...", "rc": 0} ], ...}}

The first rule whose `match` regex (re.search over the space-joined argv; for
tools that read a script on stdin, "argv\\n--stdin--\\n<stdin>") hits wins.
Rule keys: out | out_file, err, rc (default 0), sleep (seconds, before output),
pass (exec the real tool; only for read-only uses such as `tcpdump -r FILE`),
id (a label copied into the log), if_flag/consume/touch (state across calls:
see main()), live (seconds: after the output, stay alive like a live tcpdump
until killed). Killed live fakes and replays write one empty line to stdout,
as macOS tcpdump does on SIGTERM. Output text may hold time templates:
{{T-30}} = local time 30 s ago as `log show --style compact` prints it,
{{T-30:%H:%M:%S}} = the same with a strftime format, {{U…}} = the same in UTC,
{{E-30}} = epoch seconds. {{ARG1}}… = the call's own arguments.

No rule for the call → stderr "nft-shim: no rule…", exit 1, and the log line
gets "rule": "UNMATCHED" so the suite can list harness gaps. `sudo` never runs
its command: it is logged and fails, whatever the scenario says.
"""
import datetime
import json
import os
import re
import signal
import subprocess
import sys
import time

REAL_DIRS = ["/usr/sbin", "/sbin", "/usr/bin", "/bin", "/usr/libexec", "/opt/homebrew/bin"]
# tools that take their script on stdin when run without arguments
STDIN_TOOLS = {"scutil", "osascript", "sh", "nslookup"}

_TPL = re.compile(r"\{\{([TEU])([+-]\d+)(?::([^}]*))?\}\}")


def render(text):
    now = time.time()

    def sub(m):
        t = now + int(m.group(2))
        if m.group(1) == "E":
            return str(int(t))
        dt = datetime.datetime.utcfromtimestamp(t) if m.group(1) == "U" else datetime.datetime.fromtimestamp(t)
        if m.group(3):
            return dt.strftime(m.group(3))
        return dt.strftime("%Y-%m-%d %H:%M:%S.") + "%03d" % (dt.microsecond // 1000)

    return _TPL.sub(sub, text)


def log(entry):
    path = os.environ.get("NFT_LOG")
    if not path:
        return
    line = (json.dumps(entry) + "\n").encode()
    fd = os.open(path, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
    try:
        os.write(fd, line)
    finally:
        os.close(fd)


def real_tool(name):
    here = os.path.dirname(os.path.realpath(__file__))
    for d in REAL_DIRS:
        p = os.path.join(d, name)
        if os.path.isfile(p) and os.access(p, os.X_OK) and os.path.realpath(p) != os.path.realpath(__file__) \
                and os.path.dirname(os.path.realpath(p)) != here:
            return p
    return None


def _replay_count(real, pcap, keep):
    """How many packets the module's filter matches in the capture."""
    args, i = [], 0
    while i < len(keep):
        a = keep[i]
        if a in ("-w", "-c", "-s", "-W", "-C", "-G", "-z", "-Z", "-T", "-y"):
            i += 2
            continue
        if re.match(r"^-(v+|e|x+|X+|A|l|U|n+|t+|q|S|K)$", a):
            i += 1
            continue
        args.append(a)
        i += 1
    p = subprocess.run([real, "-r", pcap, "-nn", "-q", "-t"] + args, capture_output=True, text=True)
    return len([l for l in p.stdout.splitlines() if l.strip()])


def _term_newline():
    """macOS tcpdump writes one empty line to stdout when it is stopped by a
    signal; the fakes do the same, so line-counting bugs show up in tests."""
    try:
        os.write(1, b"\n")
    except OSError:
        pass


def live_hold(hold):
    """A live capture that printed what it saw stays alive until killed (or
    `hold` seconds); TERM/INT/HUP → the empty line, then exit 0."""
    def bye(*_):
        _term_newline()
        os._exit(0)
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(sig, bye)
    end = time.time() + hold
    while time.time() < end:
        time.sleep(0.1)
    return 0


def replay(real, pcap, keep, hold):
    """A live capture never ends at the end of the data: play the saved packets,
    then stay alive (as tcpdump would, waiting for more) until killed, `-c N`
    packets have been seen, or `hold` seconds pass. TERM/INT/HUP → exit 0."""
    child = subprocess.Popen([real, "-r", pcap] + keep)

    def bye(*_):
        if child.poll() is None:
            child.terminate()
        _term_newline()
        os._exit(0)
    for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(sig, bye)
    rc = child.wait()
    if rc != 0:
        return rc
    if "-c" in keep:
        try:
            n = int(keep[keep.index("-c") + 1])
        except (IndexError, ValueError):
            n = 0
        if _replay_count(real, pcap, keep) >= n:
            return 0
    end = time.time() + hold
    while time.time() < end:
        time.sleep(0.2)
    return 0


def main():
    tool = os.path.basename(sys.argv[0])
    args = sys.argv[1:]
    joined = " ".join(args)
    stdin_text = ""
    if tool in STDIN_TOOLS and not args and not sys.stdin.isatty():
        try:
            stdin_text = sys.stdin.read()
        except Exception:
            stdin_text = ""
        joined = joined + "\n--stdin--\n" + stdin_text

    entry = {"tool": tool, "argv": args, "t": round(time.time(), 3)}
    if stdin_text:
        entry["stdin"] = stdin_text

    scen = {}
    sp = os.environ.get("NFT_SCENARIO")
    if sp:
        with open(sp) as fh:
            scen = json.load(fh)
    rules = scen.get("rules", {}).get(tool, [])
    if tool == "sudo":
        # Never runs anything: a scenario may only fake read-only answers
        # (`sudo -n true`, `sudo -n pfctl -s info`); default is "no rights".
        rules = [r for r in rules if not (r.get("pass") or r.get("replay"))]
        if not any(re.search(r.get("match", ""), joined, re.S) for r in rules):
            entry["rule"] = "sudo-refused"
            log(entry)
            sys.stderr.write("sudo: a password is required\n")
            return 1
    # Flags (files next to $NFT_LOG) give a scenario state across calls: a rule
    # with "if_flag" only applies while that flag is set ("consume": clear it
    # when the rule fires); a rule with "touch": [names] sets flags.
    flagdir = os.path.dirname(os.environ.get("NFT_LOG", "")) or None

    def flag(name):
        return os.path.join(flagdir, "flag-" + name) if flagdir else None

    rule = None
    for r in rules:
        if r.get("if_flag") and not (flagdir and os.path.exists(flag(r["if_flag"]))):
            continue
        if re.search(r.get("match", ""), joined, re.S):
            rule = r
            break
    if rule is not None and flagdir:
        for name in rule.get("touch", []):
            open(flag(name), "a").close()
        if rule.get("if_flag") and rule.get("consume"):
            try:
                os.remove(flag(rule["if_flag"]))
            except FileNotFoundError:
                pass
    if rule is None:
        entry["rule"] = "UNMATCHED"
        log(entry)
        sys.stderr.write("nft-shim: no rule for: %s %s\n" % (tool, joined))
        return 1
    entry["rule"] = rule.get("id", rule.get("match", ""))
    log(entry)

    if rule.get("sleep"):
        time.sleep(float(rule["sleep"]))
    if rule.get("replay"):
        # tcpdump live capture → the real tcpdump reading a saved capture with
        # the module's own flags and filter (-i IFACE and live-only flags dropped).
        real = real_tool(tool)
        pcap = os.path.join(scen.get("fixtures", ""), rule["replay"])
        keep, i = [], 0
        while i < len(args):
            a = args[i]
            if a in ("-i", "-B", "-Q", "--interface", "--buffer-size"):
                i += 2
                continue
            if a in ("-p", "-I", "--immediate-mode", "--no-promiscuous-mode") or \
                    (a.startswith("-i") and len(a) > 2 and not a.startswith("-i-")):
                i += 1
                continue
            keep.append(a)
            i += 1
        sys.stdout.flush()
        return replay(real, pcap, keep, float(rule.get("hold", 60)))
    if rule.get("pass"):
        real = real_tool(tool)
        if not real:
            sys.stderr.write("nft-shim: no real %s to pass through to\n" % tool)
            return 127
        sys.stdout.flush()
        os.execv(real, [real] + args)
    out = rule.get("out", "")
    if "out_file" in rule:
        with open(os.path.join(scen.get("fixtures", ""), rule["out_file"]), errors="replace") as fh:
            out = fh.read()
    if "per_arg" in rule:
        # One line per argument from index `from` on: the first [regex, template]
        # in `cases` whose regex matches the arg, else `out`. {arg} = the arg.
        pa = rule["per_arg"]
        lines = []
        for a in args[pa.get("from", 0):]:
            tpl = pa.get("out", "")
            for rx, t in pa.get("cases", []):
                if re.search(rx, a):
                    tpl = t
                    break
            lines.append(tpl.replace("{arg}", a))
        out = out + "".join(lines)
    for flag, text in rule.get("write_args", {}).items():
        # e.g. curl -o FILE / -D FILE: write TEXT to the path after FLAG.
        if flag in args:
            i = args.index(flag)
            if i + 1 < len(args) and args[i + 1] not in ("/dev/null", "-"):
                with open(args[i + 1], "w") as fh:
                    fh.write(render(text))
    for i, a in enumerate(args):
        out = out.replace("{{ARG%d}}" % (i + 1), a)
    sys.stdout.write(render(out))
    if rule.get("err"):
        sys.stderr.write(render(rule["err"]))
    sys.stdout.flush()
    sys.stderr.flush()
    if rule.get("live"):
        return live_hold(float(rule["live"]))
    return int(rule.get("rc", 0))


if __name__ == "__main__":
    try:
        sys.exit(main())
    except BrokenPipeError:
        sys.exit(0)
