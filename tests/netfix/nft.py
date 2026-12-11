"""Harness for the netfix test suite: shim PATH, scenarios, one netfix run.

Every netfix run here goes through `run()`:
  * NETFIX_LIB          = the source tree's dot_local/lib/netfix (or $NETFIX_TEST_LIB)
  * NETFIX_PATH_PREPEND = a shim dir in which EVERY executable of the system dirs
                          (/usr/sbin /sbin /usr/bin /bin /usr/libexec) is a symlink
                          to shim.py, except a short allow-list of text/file tools.
                          The driver puts that before the real dirs, so no network,
                          process or settings tool can reach the real system.
  * HOME, TMPDIR, NETFIX_STATE_DIR in a scratch dir; NO_COLOR=1.
The shim logs every call; `Run.calls(tool)` reads them back.
"""
import json
import os
import re
import shutil
import subprocess
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
LIB = os.environ.get("NETFIX_TEST_LIB") or os.path.join(REPO, "dot_local", "lib", "netfix")
DRIVER = os.environ.get("NETFIX_TEST_BIN") or os.path.join(REPO, "dot_local", "bin", "executable_netfix")
FIXTURES = os.path.join(HERE, "fixtures")
SHIM = os.path.join(HERE, "shim.py")
BASH = shutil.which("bash", path="/opt/homebrew/bin:/usr/local/bin") or "/bin/bash"

SYSTEM_DIRS = ["/usr/sbin", "/sbin", "/usr/bin", "/bin", "/usr/libexec"]
# Real tools the modules may use freely: they only transform text or touch
# files under the run's own temp dirs. Everything else in SYSTEM_DIRS is shimmed.
SAFE = set("""
awk sed grep egrep fgrep cat head tail sort cut tr date sleep mktemp rm mkdir rmdir ls
wc printf echo basename dirname env bash sh zsh uniq tee xargs find od xxd hexdump stat
true false expr seq paste column tput comm join fold rev id whoami hostname uname tty
readlink realpath touch cp mv chmod ln test [ strings base64 shasum md5 jot iconv nl
fmt diff cmp getconf locale which kill wait perl plutil bc dc tac printenv nohup
cksum sum split csplit look getopt lockf
""".split())
# Not in the system dirs but worth catching by bare name.
EXTRA = ["tailscale", "vpn", "socketfilterfw", "tshark", "wdutil", "airport", "speedtest",
         "networkQuality", "mtr", "nmap", "brew", "gtimeout", "timeout", "Tailscale"]

_SHIM_DIR = None


def shim_dir():
    """Build (once per process) the dir of shims."""
    global _SHIM_DIR
    if _SHIM_DIR:
        return _SHIM_DIR
    d = tempfile.mkdtemp(prefix="nft-shims-")
    names = set(EXTRA)
    for sd in SYSTEM_DIRS:
        try:
            for n in os.listdir(sd):
                p = os.path.join(sd, n)
                if os.path.isfile(p) and os.access(p, os.X_OK):
                    names.add(n)
        except OSError:
            pass
    for n in sorted(names - SAFE):
        if "/" in n or n.startswith("."):
            continue
        try:
            os.symlink(SHIM, os.path.join(d, n))
        except FileExistsError:   # case-insensitive APFS: tailscale vs Tailscale
            pass
    _SHIM_DIR = d
    return d


def fx(name):
    """Contents of a fixture file."""
    with open(os.path.join(FIXTURES, name), errors="replace") as fh:
        return fh.read()


class Scenario:
    """Tool rules: a base list plus overrides that are tried first."""

    def __init__(self, name, rules=None, files=None, doc="", env=None):
        self.name = name
        self.doc = doc
        self.rules = {k: list(v) for k, v in (rules or {}).items()}
        self.files = dict(files or {})   # path under fake HOME -> content
        self.env = dict(env or {})       # extra env; "{HOME}" / "{FIXTURES}" expanded

    def override(self, name, rules=None, files=None, doc="", env=None):
        """A new scenario: `rules` win over this one's; `files` and `env` added."""
        s = Scenario(name, self.rules, self.files, doc, self.env)
        for tool, rs in (rules or {}).items():
            s.rules[tool] = list(rs) + s.rules.get(tool, [])
        s.files.update(files or {})
        s.env.update(env or {})
        return s

    def to_json(self):
        return {"fixtures": FIXTURES, "rules": self.rules}


class Run:
    def __init__(self, scenario, args, rc, out, err, tmp, elapsed):
        self.scenario, self.args, self.rc, self.out, self.err = scenario, args, rc, out, err
        self.tmp, self.elapsed = tmp, elapsed
        self.state_dir = os.path.join(tmp, "state")

    @property
    def text(self):
        return self.out + self.err

    def calls(self, tool=None):
        p = os.path.join(self.tmp, "calls.jsonl")
        if not os.path.exists(p):
            return []
        with open(p) as fh:
            cs = [json.loads(line) for line in fh if line.strip()]
        return [c for c in cs if tool is None or c["tool"] == tool]

    def unmatched(self):
        return [c for c in self.calls() if c.get("rule") == "UNMATCHED"]

    def reports(self):
        if not os.path.isdir(self.state_dir):
            return []
        return sorted(os.path.join(self.state_dir, f) for f in os.listdir(self.state_dir) if f.endswith(".txt"))

    def report(self):
        rs = self.reports()
        if not rs:
            return ""
        with open(rs[-1], errors="replace") as fh:
            return fh.read()

    def verdict(self):
        """The final [CODE] the driver printed (Broken:/Now: lines), or ''."""
        codes = re.findall(r"\[([A-Z][A-Z0-9_]+)\]\s*$", self.out, re.M)
        return codes[-1] if codes else ""

    def first_verdict(self):
        m = re.search(r"^Broken: .*\[([A-Z][A-Z0-9_]+)\]\s*$", self.out, re.M)
        return m.group(1) if m else ""

    def broken_line(self):
        m = re.search(r"^Broken: (.*)$", self.out, re.M)
        return m.group(1) if m else ""

    def dryrun_lines(self):
        return [l.strip() for l in self.out.splitlines() if "[dry-run]" in l]

    def fix_headers(self):
        return [l[len("fix: "):].strip() for l in self.out.splitlines() if l.startswith("fix: ")]

    def describe(self):
        um = self.unmatched()
        return ("\n--- netfix %s (scenario %s) rc=%s in %.1fs\n--- stdout:\n%s\n--- stderr:\n%s\n--- unmatched shim calls:\n%s"
                % (" ".join(self.args), self.scenario.name, self.rc, self.elapsed, self.out, self.err,
                   "\n".join("%s %s" % (c["tool"], " ".join(c["argv"])) for c in um[:40]) or "(none)"))


def run(scenario, *args, assume=None, dryrun=True, timeout=180, extra_env=None, keep=False):
    """Run the netfix driver against `scenario` with `args`."""
    tmp = tempfile.mkdtemp(prefix="nft-%s-" % re.sub(r"\W+", "-", scenario.name))
    home = os.path.join(tmp, "home")
    tdir = os.path.join(tmp, "t")
    os.makedirs(home)
    os.makedirs(tdir)
    for rel, content in scenario.files.items():
        if callable(content):   # made at run time (e.g. a capture timed "now")
            content = content()
        p = os.path.join(home, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        mode = "wb" if isinstance(content, bytes) else "w"
        with open(p, mode) as fh:
            fh.write(content)
    sp = os.path.join(tmp, "scenario.json")
    with open(sp, "w") as fh:
        json.dump(scenario.to_json(), fh, indent=1)
    env = {
        "HOME": home,
        "USER": os.environ.get("USER", "nobody"),
        "LOGNAME": os.environ.get("USER", "nobody"),
        "TMPDIR": tdir + "/",
        "LANG": "en_US.UTF-8",
        "TERM": "dumb",
        "NO_COLOR": "1",
        "PATH": "/usr/bin:/bin",
        "NETFIX_PATH_PREPEND": shim_dir(),
        "NETFIX_LIB": LIB,
        "NETFIX_STATE_DIR": os.path.join(tmp, "state"),
        "NETFIX_DRYRUN": "1" if dryrun else "0",
        "NFT_SCENARIO": sp,
        "NFT_LOG": os.path.join(tmp, "calls.jsonl"),
        # app-bundled CLIs the modules reach by path (overridable by design)
        "NETFIX_TAILSCALE": os.path.join(shim_dir(), "Tailscale"),
        "NETFIX_CISCO_VPN": os.path.join(shim_dir(), "vpn"),
    }
    if assume:
        env["NETFIX_ASSUME"] = assume
    for k, v in scenario.env.items():
        env[k] = v.replace("{HOME}", home).replace("{FIXTURES}", FIXTURES).replace("{SHIMS}", shim_dir())
    env.update(extra_env or {})
    # The driver resets NETFIX_DRYRUN/NETFIX_ASSUME and reads its flags instead,
    # so pass the flags, BEFORE `args` (a module command takes every arg after it).
    # assume="no" needs no flag: confirm() answers no when stdin is not a terminal.
    flags = []
    if dryrun and "--dry-run" not in args:
        flags.append("--dry-run")
    if assume == "yes" and "--yes" not in args:
        flags.append("--yes")
    argv = [BASH, DRIVER] + flags + list(args)
    t0 = time.time()
    try:
        p = subprocess.run(argv, capture_output=True, text=True, timeout=timeout, env=env,
                           stdin=subprocess.DEVNULL, cwd=tmp)
        rc, out, err = p.returncode, p.stdout, p.stderr
    except subprocess.TimeoutExpired as e:
        rc = "TIMEOUT"
        out = (e.stdout or b"").decode(errors="replace") if isinstance(e.stdout, bytes) else (e.stdout or "")
        err = (e.stderr or b"").decode(errors="replace") if isinstance(e.stderr, bytes) else (e.stderr or "")
    return Run(scenario, list(argv[2:]), rc, out, err, tmp, time.time() - t0)


def modules():
    return sorted(os.path.join(LIB, f) for f in os.listdir(LIB) if re.match(r"^\d+.*\.sh$", f))


def known_codes():
    """Verdict codes listed in common.sh's header table."""
    with open(os.path.join(LIB, "common.sh")) as fh:
        text = fh.read()
    block = text.split("Verdict codes", 1)[1].split("Any module may register", 1)[0]
    codes = []
    for line in block.splitlines():
        line = line.lstrip("# ").strip()
        parts = line.split()
        if parts and re.match(r"^\d\d-", parts[0]):
            parts = parts[1:]
        codes += [p for p in parts if re.match(r"^[A-Z][A-Z0-9]*_[A-Z0-9_]+$", p)]
    return codes


_REG = None


def registry():
    """What the modules register, read by sourcing them like the driver does."""
    global _REG
    if _REG:
        return _REG
    script = r'''
set -uo pipefail
RUN_DIR=$(mktemp -d); NETFIX_MODE=check
source "$NETFIX_LIB/common.sh"
for m in "$NETFIX_LIB"/[0-9]*.sh; do source "$m" || echo "LOADFAIL	$m"; done
for c in "${_CHECKS[@]+"${_CHECKS[@]}"}"; do printf 'CHECK\t%s\n' "$c"; done
for c in "${_FIXES[@]+"${_FIXES[@]}"}"; do printf 'FIX\t%s\n' "$c"; done
for c in "${_EVIDENCE[@]+"${_EVIDENCE[@]}"}"; do printf 'EVID\t%s\n' "$c"; done
for c in "${_COMMANDS[@]+"${_COMMANDS[@]}"}"; do printf 'CMD\t%s\n' "$c"; done
for f in $(compgen -A function); do printf 'FUNC\t%s\n' "$f"; done
rm -rf "$RUN_DIR"
'''
    env = {"PATH": shim_dir() + ":/usr/bin:/bin", "HOME": tempfile.mkdtemp(prefix="nft-reg-"),
           "NETFIX_LIB": LIB, "NFT_SCENARIO": "", "NFT_LOG": "", "TMPDIR": tempfile.gettempdir() + "/"}
    p = subprocess.run([BASH, "-c", script], capture_output=True, text=True, env=env, timeout=60)
    reg = {"checks": [], "fixes": [], "evidence": [], "commands": [], "funcs": set(), "loadfail": [],
           "stderr": p.stderr}
    for line in p.stdout.splitlines():
        f = line.split("\t")
        if f[0] == "CHECK":
            reg["checks"].append({"order": int(f[1]), "name": f[2], "func": f[3], "desc": f[4] if len(f) > 4 else ""})
        elif f[0] == "FIX":
            reg["fixes"].append({"code": f[1], "prio": int(f[2]), "func": f[3], "desc": f[4] if len(f) > 4 else ""})
        elif f[0] == "EVID":
            reg["evidence"].append({"order": int(f[1]), "func": f[2], "title": f[3] if len(f) > 3 else ""})
        elif f[0] == "CMD":
            reg["commands"].append({"name": f[1], "func": f[2], "usage": f[3] if len(f) > 3 else ""})
        elif f[0] == "FUNC":
            reg["funcs"].add(f[1])
        elif f[0] == "LOADFAIL":
            reg["loadfail"].append(f[1])
    _REG = reg
    return reg


def ladder(code):
    """Fix descriptions for CODE in the order the driver tries them."""
    fixes = [f for f in registry()["fixes"] if f["code"] == code]
    # the driver sorts the raw "CODE\tPRIO\tFUNC\tDESC" lines with sort(1)
    fixes.sort(key=lambda f: ("%04d" % f["prio"], f["func"]))
    return fixes


# State-changing invocations. A check run, and a dry run, must make none.
MUTATING = [
    # sudo never runs anything under the shims; a read-only `sudo -n true` /
    # `sudo -n pfctl -s…` probe is reported by its own test, not counted here.
    ("sudo", r"^(?!-n (true$|pfctl (-a \S+ )?-s))"),
    ("networksetup", r"^-(set|create|remove|delete|add|order|ordernetworkservices|switchto|detect|import|renew)"),
    ("ipconfig", r"^(set|setverbose|waitall|set-v6)\b"),
    ("ifconfig", r"\b(up|down|delete|alias|-alias|ether|lladdr|mtu \d+|inet \d)"),
    ("route", r"^(-\w+ )*(add|delete|change|flush)\b"),
    ("arp", r"(^| )-(d|s|S|a -d)\b"),
    ("ndp", r"(^| )-(c|d|s|f)\b"),
    ("killall", r""), ("pkill", r""), ("kill", r""),
    ("launchctl", r"^(kickstart|kill|stop|start|bootout|bootstrap|load|unload|enable|disable|restart)"),
    ("open", r""),
    ("osascript", r"^(?!.*CoreWLAN)"),   # the CoreWLAN JXA read is fine
    ("dscacheutil", r"-flushcache"),
    ("scutil", r"--nc (start|stop)|--set"),
    ("vpn", r"\b(disconnect|connect)\b"),
    ("tailscale", r"\b(up|down|set|logout|login)\b"), ("Tailscale", r"\b(up|down|set|logout|login)\b"),
    ("defaults", r"^(write|delete|import|rename)"),
    ("pfctl", r"-(e|d|f|F|a .* -f)\b"),
    ("socketfilterfw", r"--set"),
    ("systemextensionsctl", r"(uninstall|reset|developer)"),
    ("pmset", r"^(-a|-b|-c|schedule|repeat|sleepnow|displaysleepnow|restoredefaults|touch)"),
    ("shutdown", r""), ("reboot", r""), ("halt", r""),
    ("wdutil", r"^(log|clean|diagnose)"),
]


def sudo_calls(r, include_readonly=False):
    out = []
    for c in r.calls("sudo"):
        j = " ".join(c["argv"])
        if include_readonly or re.search(MUTATING[0][1], j):
            out.append("sudo " + j)
    return out


def mutating_calls(r):
    bad = []
    for c in r.calls():
        joined = " ".join(c["argv"])
        for tool, pat in MUTATING:
            if c["tool"] == tool and re.search(pat, joined):
                bad.append("%s %s" % (tool, joined))
                break
    return bad
