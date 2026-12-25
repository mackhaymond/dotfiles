"""scripts/agent-sleep.sh (the sleep verbs of agent-refresh.sh): an idle Claude
Code tab's process ends, its tab stays with a viewer of its last screen, and a
wake resumes it in the same pane.

Reuses test_agent_refresh.py's harness: a REAL private tmux server, the fake
`claude` (a C program that registers itself as Claude Code does and exits on
SIGTERM), the real stash.sh, closed-tabs.sh and agent-status. The viewer is a
stub (AGENT_SLEEP_VIEWER): it blocks on its terminal, exits 0 on SIGUSR1, on
two Spaces within a second or on Enter, 1 on SIGTERM/SIGHUP, and logs its argv
to home/viewer.log. The memory pressure is home/pressure, through a sysctl
stand-in (AGENT_SLEEP_SYSCTL).
"""
import json
import os
from pathlib import Path
import re
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import uuid

import test_agent_refresh as tar
from test_agent_refresh import Base, HOUR, NEW, OLD, SCRIPTS

SLEEP = SCRIPTS / "executable_agent-sleep.sh"
# What a claude/abby tab Mack woke himself resumes with (`_catchup`).
CATCHUP = "catch me up (sent automatically: this tab just woke from sleep)"

VIEWER = r"""#!/usr/bin/env python3
import os, signal, sys, termios, time
H = os.environ["HOME"]
if sys.argv[1:2] != ["sleep-view"]:
    sys.exit(2)
if "--help" in sys.argv:
    sys.exit(0)
with open(H + "/viewer.log", "a") as f:
    f.write(" ".join(sys.argv[1:]) + "\n")
old = termios.tcgetattr(0)
def done(code):
    termios.tcsetattr(0, termios.TCSANOW, old)
    os._exit(code)
signal.signal(signal.SIGUSR1, lambda *a: done(0))
signal.signal(signal.SIGTERM, lambda *a: done(1))
signal.signal(signal.SIGHUP, lambda *a: done(1))
signal.signal(signal.SIGINT, signal.SIG_IGN)
new = termios.tcgetattr(0)
new[3] &= ~(termios.ICANON | termios.ECHO)
new[6][termios.VMIN], new[6][termios.VTIME] = 1, 0
termios.tcsetattr(0, termios.TCSANOW, new)
sys.stdout.write("ASLEEP-PREVIEW\n")
sys.stdout.flush()
last = 0.0
while True:
    c = os.read(0, 1)
    if not c:
        done(1)
    if c in (b"\r", b"\n"):
        done(0)
    if c == b" ":
        if time.time() - last < 1:
            done(0)
        last = time.time()
"""


# The other harnesses: ONE C program, its kind by the name it runs under
# (home/bin/codex, home/bin/grok: closed-tabs.sh and the resurrect plugin know
# a harness by its argv0). It plays its hooks' part on the window's options
# (fake2.py: @agent_kind, an idle state; all cleared on exit, as a pre-sleep
# SessionEnd would), logs its argv to home/argv2.log, draws its TUI's empty
# composer as tmux-mcp's readers know it (codex: a bold `›` and the dim
# placeholder; grok: the rounded `❯` box, the cursor in it), or FAKE_DRAFT in
# it; FAKE_NOBOX (codex: no `›` line) and FAKE_NOCURSOR (grok: the cursor
# hidden) make it unreadable. Its session is tied by argv, as closed-tabs.sh
# ties a `codex resume <uuid>` / `grok -r <uuid>`. Exits on SIGTERM;
# home/broken2 makes the next start fail.
#
# codex draws its composer as Codex 0.171 does (fixtures/codex-screens): the
# draft's continuation rows indented 2 under the `›`, a blank row, a coloured
# status line, and the cursor at the end of the draft (on the `›` row when
# empty). home/codex-first-draft (read and removed at start) is a first
# draft that may hold newlines.
#
# codex also reads its terminal as Codex 0.177 does, for the draft carry-over
# (codex-editor): bracketed paste on; a paste goes into the composer whole
# (CR as newline); Ctrl+G writes the composer to a temp file, runs `$VISUAL
# <file>` on the terminal and, on exit 0, takes the file back with its trailing
# whitespace trimmed; Enter or Tab outside a paste submits (home/codex-submitted);
# other bytes are typed in. The composer, exact, is home/codex-composer after
# every change; every byte read is in home/codex-input.log, each Ctrl+G a
# line in home/codex-editor.log.
FAKE2_C = r"""
#include <errno.h>
#include <fcntl.h>
#include <libgen.h>
#include <sys/ioctl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <termios.h>
#include <unistd.h>
static volatile sig_atomic_t stop_now = 0;
static void on_term(int s) { (void)s; stop_now = 1; }
static char kind[64];
static char draft[16384];
static void home_file(char *p, size_t n, const char *name) { snprintf(p, n, "%s/%s", getenv("HOME"), name); }
static void hook(const char *what, int argc, char **argv) {
    char cmd[8192]; int i; size_t n;
    snprintf(cmd, sizeof cmd, "/usr/bin/env python3 -I \"$HOME/fake2.py\" %s %s %d", what, kind, (int)getpid());
    for (i = 1; i < argc; i++) { n = strlen(cmd); snprintf(cmd + n, sizeof cmd - n, " '%s'", argv[i]); }
    system(cmd);
}
/* home/popups: the menu Codex opens over a composer that ends in this text (an
   `@name`); while it is up no Ctrl+G is taken. */
static int popup(void) {
    char p[2048], end[256]; FILE *f; size_t n = 0, d = strlen(draft);
    home_file(p, sizeof p, "popups");
    if ((f = fopen(p, "r"))) { n = fread(end, 1, sizeof end - 1, f); fclose(f); }
    return n > 0 && d >= n && !strncmp(draft + d - n, end, n);
}
static void draw(void) {
    const char *d = draft, *s;
    int i, n, w = 40, row = 3, col = 3;
    printf("\033[H\033[2J");
    if (!strcmp(kind, "codex")) {
        printf("hello codex\n\n");
        if (popup()) { printf("  src/bob.py\n  enter insert \xc2\xb7 esc close\n\xe2\x94\x80\xe2\x94\x80\xe2\x94\x80\xe2\x94\x80\xe2\x94\x80\xe2\x94\x80\n"); row += 3; }
        if (!getenv("FAKE_NOBOX")) {
            if (*d) {
                /* A tall draft scrolls inside the composer, as Codex's: its
                   last 15 lines, the `›` on the top one shown. */
                int nl = 1, k = 0, start;
                for (s = d; *s; s++) if (*s == '\n') nl++;
                start = nl > 15 ? nl - 15 : 0;
                for (s = d; *s && k < start; s++) if (*s == '\n') k++;
                printf("\033[1m\xe2\x80\xba\033[0m ");
                for (; *s; s++) {
                    if (*s == '\n') { printf("\n  "); row++; col = 3; } else { putchar(*s); col++; }
                }
                printf("\n");
            } else printf("\033[1m\xe2\x80\xba\033[0m \033[2mAsk Codex to do anything\033[0m\n");
        }
        printf("\n  \033[38;2;246;226;183mgpt-6.1-sol high\033[39m \xc2\xb7 ~ \xc2\xb7 status\n");
        if (!getenv("FAKE_NOBOX")) printf("\033[%d;%dH", row, col);
    } else {
        printf("hello grok\n");
        printf("\xe2\x95\xad"); for (i = 0; i < w - 2; i++) printf("\xe2\x94\x80"); printf("\xe2\x95\xae\n");
        printf("\xe2\x94\x82 \xe2\x9d\xaf %s", d); n = 4 + (int)strlen(d); for (i = n; i < w - 1; i++) putchar(' '); printf("\xe2\x94\x82\n");
        printf("\xe2\x95\xb0\xe2\x94\x80\xe2\x94\x80\xe2\x94\x80 Grok 4 "); for (i = 12; i < w - 1; i++) printf("\xe2\x94\x80"); printf("\xe2\x95\xaf\n");
        printf("  status\n");
        if (getenv("FAKE_NOCURSOR")) printf("\033[?25l");
        printf("\033[3;%dH", 5 + (int)strlen(d));
    }
    fflush(stdout);
}
static void put_file(const char *name, const char *data, size_t n, const char *mode) {
    char p[2048]; FILE *f;
    home_file(p, sizeof p, name);
    if ((f = fopen(p, mode))) { fwrite(data, 1, n, f); fclose(f); }
}
static void composer_changed(void) { put_file("codex-composer", draft, strlen(draft), "w"); draw(); }
static void add(char c) { size_t n = strlen(draft); if (n + 1 < sizeof draft) { draft[n] = c; draft[n + 1] = 0; } }
static void editor_run(void);
/* Ctrl+G, as Codex 0.177.4's: bracketed paste off while $VISUAL runs, and on
   again only a beat after it exits (its file read back first, trailing
   whitespace trimmed). home/ctrl-g-delay: seconds this Ctrl+G is late (a busy
   codex), taken once. */
static void editor(void) {
    if (popup()) { put_file("ctrl-g-lost", "x", 1, "a"); return; }
    editor_run();
    /* home/ctrl-g-again: this many more were read before the editor ran (a
       codex busy then): they come right after it. */
    {
        char p[2048]; FILE *f; int n = 0;
        home_file(p, sizeof p, "ctrl-g-again");
        if ((f = fopen(p, "r"))) { if (fscanf(f, "%d", &n) != 1) n = 0; fclose(f); unlink(p); }
        while (n-- > 0) { usleep(300000); editor_run(); }
    }
}
static void editor_run(void) {
    char p[2048], cmd[4096]; const char *v = getenv("VISUAL"); int fd, rc, late = 0; FILE *f; size_t n;
    home_file(p, sizeof p, "ctrl-g-delay");
    if ((f = fopen(p, "r"))) { if (fscanf(f, "%d", &late) != 1) late = 0; fclose(f); unlink(p); }
    if (late > 0) sleep((unsigned)late);
    /* home/ctrl-g-drop: this many are dropped (a Codex just resumed). */
    home_file(p, sizeof p, "ctrl-g-drop"); late = 0;
    if ((f = fopen(p, "r"))) { if (fscanf(f, "%d", &late) != 1) late = 0; fclose(f); }
    if (late > 0) { if ((f = fopen(p, "w"))) { fprintf(f, "%d", late - 1); fclose(f); } return; }
    put_file("codex-editor.log", "ctrl-g\n", 7, "a");
    if (!v || !*v) return;
    home_file(p, sizeof p, "codex-edit-XXXXXX");
    if ((fd = mkstemp(p)) < 0) return;
    if (write(fd, draft, strlen(draft)) < 0) { close(fd); return; }
    close(fd);
    printf("\033[?2004l"); fflush(stdout);
    snprintf(cmd, sizeof cmd, "%s '%s'", v, p);
    rc = system(cmd);
    tcflush(0, TCIFLUSH);   /* (keys typed while its editor ran are dropped) */
    if (rc == 0 && (f = fopen(p, "r"))) {
        n = fread(draft, 1, sizeof draft - 1, f); draft[n] = 0; fclose(f);
        while (n && strchr(" \t\n\r\v\f", draft[n - 1])) draft[--n] = 0;
    }
    unlink(p);
    usleep(300000);
    printf("\033[?2004h"); fflush(stdout);
    composer_changed();
}
/* Codex's terminal: raw, bracketed paste on; until SIGTERM (or EOF).
   FAKE_RAW_EXIT: as the real Codex 0.177.4, -isig too, and left raw when a
   SIGTERM ends it (C-c is then a literal byte to the shell, no interrupt). */
static void codex_loop(void) {
    char p0[2048];
    struct termios t0, t; unsigned char c; int paste = 0; char esc[8]; int ne = 0; ssize_t r;
    int raw_exit = getenv("FAKE_RAW_EXIT") != NULL;
    tcgetattr(0, &t0); t = t0; t.c_lflag &= ~(ICANON | ECHO); t.c_iflag &= ~(ICRNL); t.c_cc[VMIN] = 1; t.c_cc[VTIME] = 0;
    if (raw_exit) t.c_lflag &= ~(ISIG | IEXTEN);
    tcsetattr(0, TCSANOW, &t);
    printf("\033[?2004h"); fflush(stdout);
    composer_changed();
    while (!stop_now) {
        r = read(0, &c, 1);
        if (r < 0 && errno == EINTR) continue;
        if (r <= 0) { pause(); continue; }
        put_file("codex-input.log", (char *)&c, 1, "a");
        if (ne || c == 27) {
            esc[ne++] = c; esc[ne] = 0;
            if (ne == 6 || (ne > 1 && c != '[' && !(c >= '0' && c <= '9') && c != '~')) {
                if (!strcmp(esc, "\033[200~")) paste = 1;
                else if (!strcmp(esc, "\033[201~")) { paste = 0; composer_changed(); }
                ne = 0;
            } else if (ne > 1 && c == '~') ne = 0;
            continue;
        }
        if (paste) { add(c == '\r' ? '\n' : (char)c); continue; }
        if (c == 7) { editor(); continue; }
        /* home/no-enter: an Enter that sends nothing. */
        home_file(p0, sizeof p0, "no-enter");
        if (c == '\r' && access(p0, F_OK) == 0) continue;
        if (c == '\r' || c == '\n' || c == '\t') { put_file("codex-submitted", draft, strlen(draft), "a"); draft[0] = 0; composer_changed(); continue; }
        if (c == 127) { size_t n = strlen(draft); if (n) draft[n - 1] = 0; composer_changed(); continue; }
        add((char)c); composer_changed();
    }
    printf("\033[?2004l"); fflush(stdout);
    if (!raw_exit) tcsetattr(0, TCSANOW, &t0);
    /* FAKE_TERM_DELAY: seconds it takes to exit once told to. */
    if (getenv("FAKE_TERM_DELAY")) sleep((unsigned)atoi(getenv("FAKE_TERM_DELAY")));
}
int main(int argc, char **argv) {
    char p[2048];
    struct sigaction sa;
    snprintf(kind, sizeof kind, "%s", basename(argv[0]));
    /* The resurrect plugin reads `<tool> --help` for its session flags. */
    if (argc > 1 && !strcmp(argv[1], "--help")) {
        printf("Usage: %s [OPTIONS] [PROMPT]\n       %s resume [SESSION_ID]\n  -m, --model <MODEL>\n", kind, kind);
        return 0;
    }
    memset(&sa, 0, sizeof sa);
    sa.sa_handler = on_term; sigaction(SIGTERM, &sa, NULL);   /* (no SA_RESTART: a read ends) */
    snprintf(p, sizeof p, "%s/broken2", getenv("HOME"));
    if (access(p, F_OK) == 0) { puts("broken"); return 1; }
    hook("start", argc, argv);
    if (getenv("FAKE_DRAFT")) snprintf(draft, sizeof draft, "%s", getenv("FAKE_DRAFT"));
    home_file(p, sizeof p, "codex-first-draft");
    if (!strcmp(kind, "codex")) {
        FILE *f = fopen(p, "r");
        if (f) { size_t n = fread(draft, 1, sizeof draft - 1, f); draft[n] = 0; fclose(f); unlink(p);
                 while (n && draft[n - 1] == '\n') draft[--n] = 0; }
    }
    draw();
    /* FAKE_IGNORE_TERM: deaf to SIGTERM. FAKE_CHILD: a child (deaf to it)
       left on the terminal once this one exits, as a supervisor's CLI. */
    if (getenv("FAKE_IGNORE_TERM")) { sa.sa_handler = SIG_IGN; sigaction(SIGTERM, &sa, NULL); }
    if (getenv("FAKE_CHILD") && fork() == 0) {
        signal(SIGTERM, SIG_IGN);
        for (;;) pause();
    }
    /* FAKE_BGTERM: a Codex background terminal, a child on a pty of its own
       (its pid in home/bgterm.pid). */
    if (getenv("FAKE_BGTERM")) {
        pid_t k = fork();
        if (k == 0) {
            int m, s;
            setsid();
            m = posix_openpt(O_RDWR | O_NOCTTY); grantpt(m); unlockpt(m);
            s = open(ptsname(m), O_RDWR); ioctl(s, TIOCSCTTY, 0);
            for (;;) pause();
        }
        snprintf(p, sizeof p, "%d\n", (int)k);
        put_file("bgterm.pid", p, strlen(p), "w");
    }
    if (!strcmp(kind, "codex")) codex_loop();
    else for (;;) { pause(); if (stop_now) break; }
    hook("stop", argc, argv);
    return 0;
}
"""

FAKE2_PY = r"""
import json, os, subprocess, sys, time
what, kind, pid, args = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4:]
H = os.environ["HOME"]
def t(*a):
    return subprocess.run(["tmux", *a], capture_output=True, text=True).stdout.strip()
win = t("display-message", "-p", "-t", os.environ["TMUX_PANE"], "#{window_id}")
# The session it has open, where each harness keeps it (closed-tabs.sh, and
# agent-refresh's live_sid): codex-session-track's record (FAKE_TRACK_SID: a
# /new or /resume since launch), grok's active_sessions.json. FAKE_NOTRACK:
# neither (only argv names it).
sid = os.environ.get("FAKE_TRACK_SID") or (args[-1] if args else "")
ard = os.environ.get("TMUX_ASSISTANT_RESURRECT_DIR", H + "/ard")
act = H + "/.grok/active_sessions.json"
if what == "start" and sid and not os.environ.get("FAKE_NOTRACK"):
    if kind == "codex":
        start = " ".join(subprocess.run(["ps", "-p", str(pid), "-o", "lstart="], capture_output=True, text=True).stdout.split())
        os.makedirs(ard, exist_ok=True)
        with open("%s/codex-%d.json" % (ard, pid), "w") as f:
            json.dump({"ppid": pid, "frontend_start": start, "session_id": sid,
                       "env": {"tmux_pane": os.environ["TMUX_PANE"], "tmux_socket": t("display-message", "-p", "#{socket_path}")}}, f)
    elif kind == "grok":
        os.makedirs(H + "/.grok", exist_ok=True)
        with open(act, "w") as f:
            json.dump([{"pid": pid, "session_id": sid, "cwd": os.getcwd()}], f)
if what == "stop":
    for f in ("%s/codex-%d.json" % (ard, pid),):
        if os.path.exists(f):
            os.remove(f)
    if kind == "grok" and os.path.exists(act):
        os.remove(act)
if what == "start":
    with open(H + "/argv2.log", "a") as f:
        f.write(json.dumps([kind, pid] + args) + "\n")
    if not t("show-options", "-wqv", "-t", win, "@agent_state"):
        t("set-option", "-w", "-t", win, "@agent_kind", kind, ";", "set-option", "-w", "-t", win, "@agent_state", "idle", ";",
          "set-option", "-w", "-t", win, "@agent_since", "%d idle" % time.time(), ";",
          "set-option", "-w", "-t", win, "@agent_summary", "from the hook")
else:
    for o in "state summary since kind".split():
        t("set-option", "-uw", "-t", win, "@agent_" + o)
"""

# agent-spawn, for a subagent's exit tail: logs its argv to home/spawn.log;
# `_tail ID` answers only with home/tail-verb (else it is an agent-spawn from
# before the verb: exit 2, and the engine builds the tail itself).
FAKE_SPAWN = """#!/bin/sh
echo "$*" >> "$HOME/spawn.log"
if [ "$1" = _tail ]; then
    [ -e "$HOME/tail-verb" ] || exit 2
    printf '; %s _exited %s $?\\n' "$0" "$2"
fi
exit 0
"""


def setUpModule():
    global BUILD2
    tar.setUpModule()
    BUILD2 = None
    if tar.CC:
        BUILD2 = tempfile.mkdtemp(prefix="agent-sleep-cc-")
        Path(BUILD2, "fake2.c").write_text(FAKE2_C)
        subprocess.run([tar.CC, "-w", "-o", f"{BUILD2}/fake2", f"{BUILD2}/fake2.c"], check=True, capture_output=True)


def tearDownModule():
    tar.tearDownModule()
    if BUILD2:
        shutil.rmtree(BUILD2, ignore_errors=True)


def alive(pid):
    try:
        os.kill(int(pid), 0)
        return True
    except OSError:
        return False


class SleepBase(Base):
    def setUp(self):
        super().setUp()
        h = self.home
        self.viewer = h / "viewer"
        self.exe(self.viewer, VIEWER)
        self.exe(h / "sysctl", '#!/bin/sh\ncat "$HOME/pressure" 2>/dev/null || echo 1\n')
        self.exe(h / "agent-spawn", FAKE_SPAWN)
        # The other harnesses (FAKE2_C), and the fake claude registering under
        # its CLAUDE_CONFIG_DIR (abby's ~/.claude-abby) as Claude Code does.
        (h / "fake2.py").write_text(FAKE2_PY)
        for k in ("codex", "grok"):
            shutil.copy(f"{BUILD2}/fake2", h / "bin" / k)
        (h / ".claude-abby/sessions").mkdir(parents=True)
        fake = tar.FAKE_PY.replace('sess = "%s/.claude/sessions/%d.json" % (H, pid)',
                                   'sess = "%s/sessions/%d.json" % (os.environ.get("CLAUDE_CONFIG_DIR") or H + "/.claude", pid)')
        self.assertNotEqual(fake, tar.FAKE_PY)
        (h / "fake.py").write_text(fake)
        self.env.pop("GROK_HOME", None)
        self.env.update({"AGENT_SLEEP_VIEWER": str(self.viewer), "AGENT_SLEEP_SYSCTL": str(h / "sysctl"),
                         "AGENT_SPAWN_BIN": str(h / "agent-spawn")})

    @property
    def sdir(self):
        return self.home / "state/agent-sleep"

    def rec_path(self, sid):
        return self.sdir / f"{sid}.json"

    def rec(self, sid):
        return json.loads(self.rec_path(sid).read_text())

    def edit_rec(self, sid, **kw):
        f = self.rec_path(sid)
        f.write_text(json.dumps(dict(json.loads(f.read_text()), **kw)))

    def sl(self, *args, env=None, rc=0, timeout=90):
        r = subprocess.run(["/bin/bash", str(SLEEP), *args], env=dict(self.env, **(env or {})),
                           capture_output=True, text=True, timeout=timeout)
        self.assertEqual((r.returncode, r.stderr), (rc, ""), r.stdout)
        return r.stdout

    def verdict(self, win, *args, env=None):
        """`sleep <win> --dry-run`: "TAKEN", or the refusal's reason."""
        r = subprocess.run(["/bin/bash", str(SLEEP), "sleep", win, "--dry-run", *args], env=dict(self.env, **(env or {})),
                           capture_output=True, text=True, timeout=90)
        self.assertEqual(r.stderr, "")
        if r.returncode == 0:
            self.assertIn("WOULD SLEEP:", r.stdout)
            return "TAKEN"
        self.assertEqual(r.returncode, 3, r.stdout)
        return r.stdout.split(f"refused {win}: ", 1)[1].strip()

    def viewers(self):
        f = self.home / "viewer.log"
        return f.read_text().splitlines() if f.exists() else []

    def viewer_pid(self, win):
        ppid = self.t("display", "-p", "-t", win, "#{pane_pid}")
        fg = subprocess.run(["ps", "-o", "tpgid=", "-p", ppid], capture_output=True, text=True).stdout.strip()
        cmd = subprocess.run(["ps", "-ww", "-o", "command=", "-p", fg], capture_output=True, text=True).stdout
        return int(fg) if "sleep-view" in cmd else None

    def asleep(self, version=NEW, **kw):
        win, sid = self.agent(version=version, **kw)
        pid = self.records()[sid]["pid"]
        self.sl("sleep", win)
        self.until("the viewer", lambda: self.viewer_pid(win))
        return win, sid, pid

    def at_prompt(self, win):
        ppid = self.t("display", "-p", "-t", win, "#{pane_pid}")
        return subprocess.run(["ps", "-o", "tpgid=", "-p", ppid], capture_output=True, text=True).stdout.strip() == ppid

    def toasts(self):
        return super().toasts()

    def harness(self, kind, sid=None, idle=3 * HOUR, env="", zsh_vi=False):
        """An idle codex or grok (FAKE2_C) in a window of its own, tied to its
        session by argv → (window id, session id). zsh_vi: its shell zsh with
        its line editor in vi mode, as Mack's."""
        sid = sid or str(uuid.uuid4())
        win = self.t("new-window", "-d", "-t", "main:", "-c", str(self.home / "work"), "-P", "-F", "#{window_id}")
        if zsh_vi:
            self.t("send-keys", "-t", win, " exec /bin/zsh -f", "Enter")
            time.sleep(0.5)
            self.t("send-keys", "-t", win, " bindkey -v; PS1='%% '; : > $HOME/zsh-vi-up", "Enter")
            self.until("its zsh", (self.home / "zsh-vi-up").exists)
        flag = {"codex": "resume", "grok": "-r"}[kind]
        self.t("send-keys", "-t", win, "-l", f" {env} {kind} {flag} {sid}")
        self.t("send-keys", "-t", win, "Enter")
        self.until("its hooks", lambda: self.opt(win, "@agent_kind") == kind)
        self.until("its composer", lambda: "status" in self.t("capture-pane", "-p", "-t", win))
        self.opt(win, "@agent_since", f"{int(time.time()) - idle} idle")
        self.opt(win, "@agent_summary", f"proj/My {kind}")
        return win, sid

    def fg(self, win):
        """The pid of the pane shell's foreground job (its agent), or None."""
        ppid = self.t("display", "-p", "-t", win, "#{pane_pid}")
        fg = subprocess.run(["ps", "-o", "tpgid=", "-p", ppid], capture_output=True, text=True).stdout.strip()
        return int(fg) if fg and fg != ppid else None

    def argv2(self):
        f = self.home / "argv2.log"
        return [json.loads(x) for x in f.read_text().splitlines()] if f.exists() else []

    def spawn_log(self):
        f = self.home / "spawn.log"
        return f.read_text().splitlines() if f.exists() else []

    def resume(self, sid):
        """The resume a claude/abby line ends with (resume_run, no tail): it
        asks `_catchup <record>` when it runs, and adds the prompt only when
        that prints one."""
        return (f"_ar_cu=$(/bin/bash '{tar.REFRESH}' _catchup '{self.rec_path(sid)}' 2>/dev/null </dev/null || :) "
                f"&& {self.rec(sid)['cmd']} ${{_ar_cu:+\"$_ar_cu\"}}")

    def argv(self):
        """The fake claude's argv, one list per start."""
        f = self.home / "argv.log"
        return [json.loads(x) for x in f.read_text().splitlines()] if f.exists() else []


class Sleep(SleepBase):
    def test_sleep_by_hand(self):
        win, sid = self.agent(version=NEW)
        saved = {"@agent_pinned": "1792455117", "@agent_kept": "1", "@review_kept": "17", "@agent_detail": "50%; x;"}
        for o, v in saved.items():
            self.opt(win, o, v[:-1] + "\\;" if v.endswith(";") else v)
        since = self.opt(win, "@agent_since")
        pane, ppid = self.t("display", "-p", "-t", win, "#{pane_id} #{pane_pid}").split()
        pid = self.records()[sid]["pid"]
        out = self.sl("sleep", win)
        self.assertIn(f"asleep: {win}", out)
        # The process is gone (SIGTERM: the fake's stop hook ran), the tab stays.
        self.assertFalse(alive(pid))
        self.assertNotIn(sid, self.records())
        self.assertEqual(self.t("display", "-p", "-t", win, "#{pane_id} #{pane_pid}").split(), [pane, ppid])
        self.assertRegex(self.opt(win, "@agent_asleep"), rf"^\d+ claude {sid}$")
        # The record: 0600, every field.
        f = self.rec_path(sid)
        self.assertEqual(f.stat().st_mode & 0o777, 0o600)
        r = self.rec(sid)
        for k in ("sid", "kind", "window", "pane", "cwd", "cmd", "line", "slept_at", "idle_since", "rss_kb", "title",
                  "cols", "rows", "snapshot", "opts"):
            self.assertIn(k, r)
        cwd = str(self.home / "work")
        self.assertEqual((r["sid"], r["kind"], r["window"], r["pane"], r["cwd"], r["title"]),
                         (sid, "claude", win, pane, cwd, "proj/My agent"))
        self.assertEqual(r["cmd"], f"command claude --model 'opus' --resume '{sid}'")
        self.assertEqual(r["line"], f" '{self.viewer}' sleep-view --record '{f}' && touch '{f}.woke' && cd '{cwd}' && {self.resume(sid)}")
        self.assertEqual((r["idle_since"], r["cols"], r["rows"], r["typed"]), (int(since.split()[0]), 100, 30, 1))
        self.assertIsInstance(r["slept_at"], int)
        self.assertGreater(r["rss_kb"], 0)
        snap = Path(r["snapshot"])
        self.assertEqual(snap, self.sdir / f"{sid}.ansi")
        self.assertEqual(snap.stat().st_mode & 0o777, 0o600)
        self.assertIn("status", snap.read_text())
        self.assertEqual((r["opts"]["@agent_since"], r["opts"]["@agent_state"], r["opts"]["@agent_kind"]), (since, "idle", "claude"))
        # The viewer is the shell's foreground job, on that record.
        self.assertTrue(self.viewer_pid(win))
        self.assertEqual(self.viewers(), [f"sleep-view --record {f}"])
        self.assertIn("ASLEEP-PREVIEW", self.t("capture-pane", "-p", "-t", win))
        # Still the same idle agent to everything else (the fake's SessionEnd
        # cleared them; the backstop put them back).
        self.assertEqual((self.opt(win, "@agent_state"), self.opt(win, "@agent_kind"), self.opt(win, "@agent_since"),
                          self.opt(win, "@agent_summary")), ("idle", "claude", since, "proj/My agent"))
        for o, v in saved.items():
            self.assertEqual(self.opt(win, o), v, o)
        out = self.sl("list")
        self.assertRegex(out, rf"^{win}\t-\t{sid}\t\d{{4}}-\d\d-\d\d \d\d:\d\d\t\d+ MB\tproj/My agent$")
        # Asleep: no second sleep, and a sweep leaves it be.
        self.assertEqual(self.verdict(win), "asleep")
        self.sl("sweep")
        self.assertEqual((len(self.viewers()), self.rec(sid)["typed"]), (1, 1))

    def test_the_busy_mark_of_a_second_press_and_of_a_wake(self):
        """@tab_busy (tab-busy-lib.sh): a second sleep pressed meanwhile keeps
        the first one's "sleeping", and the sleep's last seconds (asleep to
        look at, its hooks' late repaint to come) leave a wake's mark alone."""
        win, sid = self.agent(version=NEW)
        cmd = ["/bin/bash", str(SLEEP), "sleep", win]
        press = lambda: subprocess.Popen(cmd, env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        first = press()
        self.until("the mark", lambda: self.opt(win, "@tab_busy").startswith("sleeping "))
        seen, second = {self.opt(win, "@tab_busy")}, press()
        while mark := self.opt(win, "@tab_busy"):                  # (ends with the first one's clear)
            seen.add(mark)
            time.sleep(0.05)
        self.assertTrue(self.viewer_pid(win))
        self.assertEqual(len(seen), 1, seen)
        for p, rc in ((first, 0), (second, 3)):
            out, _ = p.communicate(timeout=90)
            self.assertEqual(p.returncode, rc, out)
        self.assertEqual(self.opt(win, "@tab_busy"), "")

    def test_a_wake_marked_in_a_sleeps_last_seconds_keeps_its_mark(self):
        win, sid = self.agent(version=NEW)
        p = subprocess.Popen(["/bin/bash", str(SLEEP), "sleep", win], env=self.env,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.until("the mark", lambda: self.opt(win, "@tab_busy").startswith("sleeping "))
        self.until("its end", lambda: not self.opt(win, "@tab_busy"))
        self.assertTrue(self.opt(win, "@agent_asleep"))
        waking = f"waking {int(time.time())}"
        self.opt(win, "@tab_busy", waking)
        self.assertIsNone(p.poll())                                # its last two seconds
        p.communicate(timeout=90)
        self.assertEqual((p.returncode, self.opt(win, "@tab_busy")), (0, waking))

    def test_refusals(self):
        win, sid = self.agent(version=NEW)
        pid = self.records()[sid]["pid"]
        self.assertEqual(self.verdict(win), "TAKEN")
        now = int(time.time())
        for o, v, why in (("@agent_state", "running", "state working"), ("@agent_state", "done", "state done"),
                          ("@space_home", "1", "a home tab"),
                          ("@agent_since", f"{now - 1800} idle", "idle under 2h"),
                          ("@agent_since", "junk", "idle since when is unknown")):
            with self.subTest(f"{o}={v}"):
                was = self.opt(win, o)
                self.opt(win, o, v)
                self.assertIn(why, self.verdict(win))
                if o != "@agent_since":     # --force-idle lifts the idle rule only
                    self.assertIn(why, self.verdict(win, "--force-idle"))
                self.opt(win, o, was)
        # A family member by its own rules (class Families): a parent with no
        # busy child sleeps; a child needs its agent-spawn id for its tail.
        self.opt(win, "@agent_kids", "1 0")
        self.assertEqual(self.verdict(win), "TAKEN")
        self.opt(win, "@agent_kids", "")
        self.opt(win, "@agent_child", "@9")
        self.assertIn("no agent-spawn id", self.verdict(win))
        self.opt(win, "@agent_child", "")
        self.opt(win, "@agent_kind", "emacs")
        self.assertIn("not an agent sleep knows (emacs)", self.verdict(win))
        self.opt(win, "@agent_kind", "claude")
        # Any stamp's epoch dates it (not only `idle`), while it shows idle.
        self.opt(win, "@agent_since", f"{now - 3 * HOUR} done")
        self.assertEqual(self.verdict(win), "TAKEN")
        self.opt(win, "@agent_since", f"{now - 60} idle")
        self.assertEqual(self.verdict(win, "--force-idle"), "TAKEN")
        # The idle needed: @sleep_idle, and 30 min under memory pressure.
        self.opt(win, "@agent_since", f"{now - 40 * 60} idle")
        self.assertIn("idle under 2h", self.verdict(win))
        (self.home / "pressure").write_text("2\n")
        self.assertEqual(self.verdict(win), "TAKEN")
        self.opt(win, "@agent_since", f"{now - 20 * 60} idle")
        self.assertIn("idle under 30m (memory pressure)", self.verdict(win))
        (self.home / "pressure").write_text("1\n")
        self.t("set", "-g", "@sleep_idle", "600")
        self.assertEqual(self.verdict(win), "TAKEN")
        self.t("set", "-gu", "@sleep_idle")
        self.opt(win, "@agent_since", f"{now - 3 * HOUR} idle")
        # No viewer (missing, or without the subcommand): refused, never killed.
        broken = self.home / "no-sub"
        self.exe(broken, "#!/bin/sh\nexit 1\n")
        for v in ("/nonexistent/agent-ui", str(broken)):
            with self.subTest(viewer=v):
                self.assertIn("no sleep viewer", self.verdict(win, env={"AGENT_SLEEP_VIEWER": v}))
                out = self.sl("sleep", win, env={"AGENT_SLEEP_VIEWER": v}, rc=3)
                self.assertIn("no sleep viewer", out)
        self.assertTrue(alive(pid))
        self.assertEqual((self.opt(win, "@agent_asleep"), list(self.sdir.glob("*.json")) if self.sdir.exists() else []), ("", []))
        # A draft is carried over (class Drafts), on the sleep's own idle rule:
        # not refresh's 8 h one.
        d, _ = self.agent(version=NEW, idle=3 * HOUR, env="FAKE_DRAFT=half-a-thought")
        self.assertEqual(self.verdict(d), "TAKEN")
        self.opt(d, "@agent_since", f"{now - 60} idle")
        self.assertIn("idle under 2h", self.verdict(d))
        self.assertEqual(self.verdict(d, "--force-idle"), "TAKEN")
        # On screen: by hand yes, the sweep no.
        self.t("select-window", "-t", win)
        self.attach()
        self.assertEqual(self.verdict(win), "TAKEN")
        out = self.sl("sweep", "--dry-run")
        self.assertRegex(out, rf"{win} [^\n]*\n    skip: on screen")
        self.assertEqual(self.records()[sid]["pid"], pid)

    def test_wake_with_space_space_then_the_sweep_tidies(self):
        win, sid, pid = self.asleep()
        snap = Path(self.rec(sid)["snapshot"])
        self.t("send-keys", "-t", win, "Space", "Space")
        self.until("back", lambda: sid in self.records() and self.records()[sid]["pid"] != pid)
        # Mack's own wake: quiet, @wake_catchup is off by default.
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid])
        self.assertTrue(self.rec_path(sid).exists())     # until the sweep sees it
        self.assertTrue(Path(f"{self.rec_path(sid)}.woke").exists())   # the line's own wake stamp
        # The fake's SessionStart does not restamp the 3 h old @agent_since
        # (the state was already idle): the engine's @agent_woke dates the idle
        # clock instead, so this sweep does not put it straight back to sleep.
        self.sl("sweep")
        self.assertFalse(self.rec_path(sid).exists(), (self.sdir / "log").read_text())
        self.assertFalse(snap.exists())
        self.assertFalse(Path(f"{self.rec_path(sid)}.woke").exists())
        self.assertEqual(self.opt(win, "@agent_asleep"), "")
        self.assertGreaterEqual(int(self.opt(win, "@agent_woke")), int(time.time()) - 60)
        self.assertIn("is awake", (self.sdir / "log").read_text())
        self.assertNotIn("sleeping", (self.sdir / "log").read_text().split("is awake", 1)[1])
        self.assertIn("idle under 2h", self.verdict(win))
        self.sl("sweep")
        self.assertEqual((self.records()[sid]["pid"] != pid, len(self.viewers()), self.toasts()), (True, 1, []))

    def test_wake_wait(self):
        win, sid, pid = self.asleep()
        out = self.sl("wake", win, "--wait")
        self.assertIn(f"{win} is awake", out)
        rec = self.records()[sid]
        self.assertNotEqual(rec["pid"], pid)
        self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists()), ("", False))
        # A plain wake (message_agent, agent-spawn send): nothing typed for it.
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid])
        self.assertIn("not asleep", self.sl("wake", win, rc=3))
        # 3 is only ever "not asleep": no such window, or no server, is 1.
        self.assertIn("no window @999", self.sl("wake", "@999", rc=1))
        self.assertIn("no such window", self.sl("sleep", "@999", rc=1))
        empty = Path(tempfile.mkdtemp(prefix="agsl-", dir="/private/tmp"))
        self.addCleanup(shutil.rmtree, empty, True)
        for verb in (("wake", win), ("sleep", win)):
            self.assertIn("no tmux server", self.sl(*verb, rc=1, env={"TMUX_TMPDIR": str(empty)}))

    def test_a_failed_wake_is_told_and_the_marker_cleared(self):
        win, sid, pid = self.asleep()
        (self.home / "broken").touch()          # the resume exits at once
        self.sl("wake", win, "--wait", rc=1)
        self.until("its prompt", lambda: self.at_prompt(win))
        self.assertEqual(self.opt(win, "@agent_asleep").split()[2], sid)
        self.sl("sweep")                        # within the grace: nothing yet
        self.assertEqual(self.toasts(), [])
        self.edit_rec(sid, woke_seen=int(time.time()) - 120)
        self.sl("sweep")
        [toast] = self.toasts()
        self.assertEqual(toast[7], "Agent wake failed")
        self.assertIn(f"Bring it back: cd '{self.home}/work' && command claude --model 'opus' --resume '{sid}'", toast[9])
        self.assertEqual(self.opt(win, "@agent_asleep"), "")
        self.assertTrue(self.rec(sid)["failed"])  # kept, for its command
        self.assertEqual(len(self.viewers()), 1)   # never put back to sleep
        self.sl("sweep")
        self.assertEqual(len(self.toasts()), 1)

    def test_a_failed_space_space_wake_is_not_slept_again(self):
        win, sid, _ = self.asleep()
        (self.home / "broken").touch()
        self.t("send-keys", "-t", win, "Space", "Space")
        woke = Path(f"{self.rec_path(sid)}.woke")
        self.until("the wake stamp", woke.exists)
        self.until("its prompt", lambda: self.at_prompt(win) and "broken" in self.t("capture-pane", "-p", "-t", win))
        self.sl("sweep")                        # within the grace: neither re-typed nor told
        self.assertEqual((len(self.viewers()), self.toasts()), (1, []))
        os.utime(woke, (time.time() - 120,) * 2)
        self.sl("sweep")
        [toast] = self.toasts()
        self.assertEqual(toast[7], "Agent wake failed")
        self.assertEqual((self.opt(win, "@agent_asleep"), len(self.viewers()), woke.exists()), ("", 1, False))

    def test_wake_waits_for_the_lock_before_typing(self):
        """A sleep still settling holds the lock and types the viewer line: a
        wake that found no viewer must not type its resume into that pane too;
        under the lock it finds the viewer and signals it."""
        win, sid, pid = self.asleep()
        line = self.rec(sid)["line"]
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        holder = subprocess.Popen(["/bin/bash", "-c", "exec -a agent-refresh.sh sleep 60"])
        self.addCleanup(holder.wait)
        self.addCleanup(holder.kill)
        time.sleep(0.2)
        start = " ".join(subprocess.run(["ps", "-o", "lstart=", "-p", str(holder.pid)], capture_output=True, text=True,
                                        env={"LC_ALL": "C", "PATH": "/bin:/usr/bin"}).stdout.split())
        lock = self.home / "state/agent-refresh/lock"
        lock.mkdir(parents=True)
        (lock / "pid").write_text(f"{holder.pid}\n{start}\n")
        # Held throughout: refused, nothing typed.
        out = self.sl("wake", win, rc=1, env={"AGENT_SLEEP_WAKE_LOCK": "1"})
        self.assertIn("busy", out)
        self.assertNotIn("clear; cd", self.t("capture-pane", "-p", "-t", win))
        # Held while the "settle" types the viewer line, then let go.
        w = subprocess.Popen(["/bin/bash", str(SLEEP), "wake", win, "--wait"], env=self.env,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        time.sleep(1)
        self.t("send-keys", "-t", win, "-l", line)
        self.t("send-keys", "-t", win, "Enter")
        self.until("the viewer", lambda: self.viewer_pid(win))
        holder.kill()
        holder.wait()
        out, err = w.communicate(timeout=90)
        self.assertEqual((w.returncode, err), (0, ""), out)
        self.assertIn("waking", out)
        self.assertNotEqual(self.records()[sid]["pid"], pid)
        argv = [json.loads(x) for x in (self.home / "argv.log").read_text().splitlines()]
        self.assertEqual(len(argv), 2)                          # one resume, not two
        self.assertNotIn("clear; cd", self.t("capture-pane", "-p", "-S", "-200", "-t", win))

    def test_a_record_from_another_server(self):
        """tidy re-binds the server too; a record whose marker is gone and whose
        conversation runs again is dropped quietly, never a "tmux restarted"
        failure with a command that would open it twice."""
        win, sid, pid = self.asleep()
        self.edit_rec(sid, server="1")
        env = {"AGENT_SLEEP_SERVER_SETTLE": "0"}
        self.sl("sweep", env=env)
        self.assertEqual(self.rec(sid)["server"], self.t("display", "-p", "#{start_time}"))
        self.edit_rec(sid, server="1")
        self.t("send-keys", "-t", win, "Space", "Space")
        self.until("back", lambda: sid in self.records() and self.records()[sid]["pid"] != pid)
        # The indicator's SessionStart: the marker off, the idle clock restamped.
        self.opt(win, "@agent_asleep", "")
        self.opt(win, "@agent_since", f"{int(time.time())} idle")
        self.sl("sweep", env=env)
        self.assertEqual((self.rec_path(sid).exists(), self.toasts()), (False, []), (self.sdir / "log").read_text())
        self.assertIn("running again", (self.sdir / "log").read_text())

    def test_restore_and_the_sweep_retype_once(self):
        win, sid, _ = self.asleep()
        since = self.opt(win, "@agent_since")
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        # After a tmux restart only the marker is persisted: restore puts the
        # rest back from the record.
        for o in ("@agent_state", "@agent_kind", "@agent_since", "@agent_summary"):
            self.opt(win, o, "")
        self.assertIn("1 asleep again", self.sl("restore"))
        self.until("the viewer again", lambda: self.viewer_pid(win))
        self.assertEqual((len(self.viewers()), self.rec(sid)["typed"]), (2, 1))
        self.assertEqual((self.opt(win, "@agent_state"), self.opt(win, "@agent_kind"), self.opt(win, "@agent_since"),
                          self.opt(win, "@agent_summary")), ("idle", "claude", since, "proj/My agent"))
        self.assertEqual(self.sl("restore").strip().splitlines()[-1], "restore: 0 asleep again")   # idempotent
        # The sweep re-types it once more; a third end is a failure.
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        self.sl("sweep")
        self.until("the viewer again", lambda: self.viewer_pid(win))
        self.assertEqual(self.rec(sid)["typed"], 2)
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        self.sl("sweep")
        [toast] = self.toasts()
        self.assertIn("did not stay asleep", toast[9])
        self.assertIn(f"--resume '{sid}'", toast[9])
        self.assertEqual((self.opt(win, "@agent_asleep"), len(self.viewers())), ("", 3))

    def test_the_sweep(self):
        """Eligible tabs sleep, longest idle first; the timer is refresh's check."""
        a, sa = self.agent(version=NEW, idle=5 * HOUR)
        b, sb = self.agent(version=NEW, idle=3 * HOUR)
        c, sc = self.agent(version=NEW, idle=HOUR)
        out = self.sl("sweep", "--dry-run")
        self.assertEqual(re.findall(r"^(@\d+)", out, re.M), [a, b, c])
        self.assertEqual(out.count("WOULD SLEEP:"), 2)
        self.assertFalse(self.sdir.exists())       # a dry run writes nothing
        self.run_it("check")                       # (agent-refresh.sh: its pass, then the sweep)
        self.assertEqual({w: self.opt(w, "@agent_asleep").split()[-1:] for w in (a, b, c)}, {a: [sa], b: [sb], c: []})
        self.assertEqual(set(self.records()), {sc})
        log = (self.sdir / "log").read_text()
        self.assertLess(log.index(f"sleeping {a}"), log.index(f"sleeping {b}"))
        self.assertIn("sweep: 2 asleep", log)


class CatchUp(SleepBase):
    """With @wake_catchup 1 (off by default) a claude/abby tab Mack wakes
    himself (Space Space or Enter in the viewer, or `wake --catch-up`: his
    ⌥W , and the phone) resumes with the catch-up prompt
    as its first message; any other wake (message_agent, agent-spawn send, a
    restart) resumes with nothing typed. The line asks `_catchup <record>`
    when it runs and passes what that prints as ONE argument, or none."""

    def setUp(self):
        super().setUp()
        self.t("set", "-g", "@wake_catchup", "1")

    def test_off_by_default_every_wake_of_his_is_quiet(self):
        self.t("set", "-gu", "@wake_catchup")
        self.t("set", "-g", "@auto_catchup", "1")            # the snooze's switch: not this one
        win, sid, pid = self.asleep()
        self.assertEqual(self.catchup(self.rec_path(sid)), "")           # Space Space, Enter
        self.assertIn(f"{win} is awake", self.sl("wake", win, "--wait", "--catch-up"))   # ⌥W , and the phone
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid])

    def catchup(self, rec, env=None):
        r = subprocess.run(["/bin/bash", str(tar.REFRESH), "_catchup", str(rec)], env=dict(self.env, **(env or {})),
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stderr), (0, ""), r.stdout)
        return r.stdout

    def test_catchup_says_when(self):
        win, sid, _ = self.asleep()
        rec = self.rec_path(sid)
        # Asleep, nothing has woken it: a wake now is the viewer's own (Space
        # Space or Enter: nothing writes woke_seen).
        self.assertFalse(self.rec(sid)["woke_seen"])          # (null: the helper's empty)
        self.assertEqual(self.catchup(rec), CATCHUP)
        # Only with @wake_catchup 1 (unset or any other value: off).
        self.t("set", "-g", "@wake_catchup", "0")
        self.assertEqual(self.catchup(rec), "")
        self.t("set", "-gu", "@wake_catchup")
        self.assertEqual(self.catchup(rec), "")
        self.t("set", "-g", "@wake_catchup", "1")
        self.assertEqual(self.catchup(rec), CATCHUP)
        # claude and abby only; never a subagent (its line has a tail).
        for kw, want in ((dict(kind="abby"), CATCHUP), (dict(kind="codex"), ""), (dict(kind="grok"), ""),
                         (dict(kind="claude", tail="command x _exited 's-abc123' $?"), ""),
                         (dict(kind="claude", tail=""), CATCHUP)):
            with self.subTest(**kw):
                self.edit_rec(sid, **kw)
                self.assertEqual(self.catchup(rec), want)
        # A draft still to come back: no catch-up (its turn would make
        # draft_back give the draft up); once it is back, the catch-up.
        for kw, want in ((dict(draft_file=str(self.home / "d.txt"), draft_done=""), ""),
                         (dict(draft_file=str(self.home / "d.txt"), draft_done="back"), CATCHUP),
                         (dict(draft_file="", draft_done=""), CATCHUP)):
            with self.subTest(**kw):
                self.edit_rec(sid, **kw)
                self.assertEqual(self.catchup(rec), want)
        # A wake already seen (woke_seen) is someone else's, unless it was a
        # `wake --catch-up` (catchup 1).
        self.edit_rec(sid, woke_seen=int(time.time()))
        self.assertEqual(self.catchup(rec), "")
        self.edit_rec(sid, catchup="1")
        self.assertEqual(self.catchup(rec), CATCHUP)
        self.edit_rec(sid, kind="codex")
        self.assertEqual(self.catchup(rec), "")
        # No record (gone, never there, no argument): nothing, status 0.
        for missing in (self.sdir / f"{uuid.uuid4()}.json", self.home / "nope" / "x.json"):
            with self.subTest(missing=missing):
                self.assertEqual(self.catchup(missing), "")
        r = subprocess.run(["/bin/bash", str(tar.REFRESH), "_catchup"], env=self.env, capture_output=True, text=True,
                           timeout=30)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))

    def test_a_plain_wake_resumes_with_nothing_typed(self):
        win, sid, pid = self.asleep()
        self.edit_rec(sid, catchup="1")              # left by an earlier ⌥W , that did not take
        self.sl("wake", win)
        self.until("back", lambda: sid in self.records() and self.records()[sid]["pid"] != pid)
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid])
        r = self.rec(sid)
        self.assertFalse(r.get("catchup"))           # cleared
        self.assertTrue(r["woke_seen"])
        self.assertEqual(self.catchup(self.rec_path(sid)), "")

    def test_wake_catch_up_through_the_viewer(self):
        win, sid, pid = self.asleep()
        self.assertIn(f"{win} is awake", self.sl("wake", win, "--wait", "--catch-up"))
        self.assertNotEqual(self.records()[sid]["pid"], pid)
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid, CATCHUP])

    def test_wake_catch_up_with_no_viewer(self):
        """The viewer gone (killed): `wake` types the resume itself, at the
        prompt (wake_line), the same `_catchup` in it."""
        win, sid, pid = self.asleep()
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        self.assertIn(f"{win} is awake", self.sl("wake", win, "--wait", "--catch-up"))
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid, CATCHUP])
        # And a plain one the same way: nothing typed for it.
        win, sid, pid = self.asleep()
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        self.assertIn(f"{win} is awake", self.sl("wake", win, "--wait"))
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid])

    def test_the_line_passes_one_argument_or_none_in_zsh_and_bash(self):
        """The record's own resume, `_catchup` and all, run by zsh and by
        bash with a stub in the resume's place: the prompt is ONE trailing
        word when `_catchup` prints it, and no word at all (not an empty one)
        when it prints nothing."""
        win, sid, _ = self.asleep()
        r = self.rec(sid)
        tail = r["line"].split(f" && cd '{r['cwd']}' && ", 1)[1]
        self.assertEqual(tail, self.resume(sid))
        stub = self.home / "argv-stub"
        self.exe(stub, '#!/usr/bin/env python3\nimport json, sys\nprint(json.dumps(sys.argv[1:]))\n')
        self.assertIn(r["cmd"], tail)
        tail = tail.replace(r["cmd"], f"'{stub}' --resume '{sid}'")
        shells = [s for s in (["/bin/zsh", "-f"], ["/bin/bash", "--norc"]) if Path(s[0]).exists()]
        self.assertIn(["/bin/bash", "--norc"], shells)
        for state, want in (({}, [CATCHUP]), ({"woke_seen": int(time.time())}, []),
                            ({"catchup": "1"}, [CATCHUP]), ({"kind": "codex"}, [])):
            self.edit_rec(sid, **state)
            for sh in shells:
                with self.subTest(sh=sh[0], state=state):
                    p = subprocess.run([*sh, "-c", tail + " && echo CHAIN-OK"],
                                       env=self.env, capture_output=True, text=True, timeout=30)
                    self.assertEqual((p.returncode, p.stderr), (0, ""), p.stdout)
                    out = p.stdout.splitlines()
                    self.assertEqual((json.loads(out[0]), out[1:]), (["--resume", sid, *want], ["CHAIN-OK"]))
        # `_catchup` failing outright (its script gone) still runs the resume,
        # with nothing added.
        broken = tail.replace(f"'{tar.REFRESH}'", f"'{self.home}/no-such-script'")
        self.assertNotEqual(broken, tail)
        for sh in shells:
            with self.subTest(sh=sh[0], broken=True):
                p = subprocess.run([*sh, "-c", broken], env=self.env, capture_output=True, text=True, timeout=30)
                self.assertEqual((p.returncode, json.loads(p.stdout)), (0, ["--resume", sid]), p.stderr)

    def zsh_agent(self):
        """An idle claude in a window whose shell is zsh (`zsh -f`), as Mack's."""
        sid = str(uuid.uuid4())
        self.transcript(sid)
        win = self.t("new-window", "-d", "-t", "main:", "-c", str(self.home / "work"), "-P", "-F", "#{window_id}")
        self.t("send-keys", "-t", win, " exec /bin/zsh -f", "Enter")
        time.sleep(0.5)
        self.t("send-keys", "-t", win, " PS1='%% '; : > $HOME/zsh-up", "Enter")
        self.until("its zsh", (self.home / "zsh-up").exists)
        self.start(win, sid, version=NEW)
        self.opt(win, "@agent_since", f"{int(time.time()) - 3 * HOUR} idle")
        self.opt(win, "@agent_summary", "proj/My agent")
        return win, sid

    @unittest.skipUnless(Path("/bin/zsh").exists(), "no zsh")
    def test_a_zsh_tab_wakes_with_one_argument_or_none(self):
        win, sid = self.zsh_agent()
        pid = self.records()[sid]["pid"]
        self.sl("sleep", win)
        self.until("the viewer", lambda: self.viewer_pid(win))
        self.t("send-keys", "-t", win, "Space", "Space")
        self.until("back", lambda: sid in self.records() and self.records()[sid]["pid"] != pid)
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid, CATCHUP])
        # Asleep again, and a plain wake: no argument added.
        self.sl("sweep")
        pid = self.records()[sid]["pid"]
        self.sl("sleep", win, "--force-idle")
        self.until("the viewer", lambda: self.viewer_pid(win))
        self.assertIn(f"{win} is awake", self.sl("wake", win, "--wait"))
        self.assertNotEqual(self.records()[sid]["pid"], pid)
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid])


class Harnesses(SleepBase):
    """The other harnesses: tied by closed-tabs.sh's lookup, their composer
    read from the screen (tmux-mcp's readers), back by that lookup again."""

    def test_codex_sleeps_and_wakes(self):
        win, sid = self.harness("codex")
        pid = self.fg(win)
        self.assertEqual(self.verdict(win), "TAKEN")
        out = self.sl("sleep", win)
        self.assertIn(f"asleep: {win}", out)
        self.until("the viewer", lambda: self.viewer_pid(win))
        self.assertFalse(alive(pid))
        self.assertRegex(self.opt(win, "@agent_asleep"), rf"^\d+ codex {sid}$")
        r = self.rec(sid)
        cwd = str(self.home / "work")
        self.assertEqual((r["kind"], r["cmd"], r["cwd"], r["tail"]), ("codex", f"command codex resume '{sid}'", cwd, ""))
        self.assertTrue(r["line"].endswith(f" && cd '{cwd}' && command codex resume '{sid}'"), r["line"])
        self.assertNotIn("_catchup", r["line"])                  # another harness: never a catch-up
        # Still the same idle codex to everything else (its exit cleared them).
        self.assertEqual((self.opt(win, "@agent_state"), self.opt(win, "@agent_kind"), self.opt(win, "@agent_summary")),
                         ("idle", "codex", "proj/My codex"))
        self.assertEqual(self.verdict(win), "asleep")
        out = self.sl("wake", win, "--wait")
        self.assertIn(f"{win} is awake", out)
        self.assertEqual(self.argv2()[-1][0::2], ["codex", "resume"])
        self.assertEqual(self.argv2()[-1][3], sid)
        self.assertNotEqual(self.fg(win), pid)
        self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists()), ("", False))

    def test_codexsame_holds_a_chip_to_its_count(self):
        """What Ctrl+G gave must be the composer on screen: a composer that
        is only a `[Pasted Content N chars]` chip needs N chars back (Codex
        counts characters, 0.177.4) and no chip left unexpanded in them."""
        code = Path(tar.REFRESH).read_text().split("python3 -I -c '", 1)[1].split("\n' \"$@\"", 1)[0]
        helper = self.home / "helper.py"
        helper.write_text(code)
        cap, dump = self.home / "cap.txt", self.home / "dump.txt"

        def same(row, text):
            cap.write_text(f"hello\n\n{row}\n\n  status\n")
            dump.write_text(text)
            return subprocess.run([sys.executable, "-I", str(helper), "codexsame", str(cap), str(dump)],
                                  capture_output=True, text=True, timeout=20).returncode

        long = "é" * 1004
        for row, text, rc in (("› [Pasted Content 1004 chars]", long, 0),
                              ("› [Pasted Content 1004 chars]", long[:500], 1),       # short of its count
                              ("› [Pasted Content 1004 chars]", "x", 1),
                              ("› [Pasted Content 1004 chars]", "[Pasted Content 1004 chars]" + long, 1),
                              ("› before [Pasted Content 1004 chars]", "before " + long, 0),
                              ("› before [Pasted Content 1004 chars]", "other " + long, 1),
                              ("› one line", "one\tline  ", 0),
                              ("› one line", "", 1),
                              ("› [Image #1]", "x", 1)):
            with self.subTest(row=row, n=len(text)):
                self.assertEqual(same(row, text), rc)

    def test_codex_box_on_real_codex_screens(self):
        """The codex reader (helper box codex) on captures of a real Codex
        0.171 (fixtures/codex-screens, `capture-pane -e -p` plus the cursor):
        only the empty composer reads empty; every draft, popup, chip and
        dialog reads as text or as unreadable, never as empty."""
        code = Path(tar.REFRESH).read_text().split("python3 -I -c '", 1)[1].split("\n' \"$@\"", 1)[0]
        helper = self.home / "helper.py"
        helper.write_text(code)
        fx = Path(__file__).resolve().parent / "fixtures" / "codex-screens"
        cursors = json.loads((fx / "cursors.json").read_text())

        def box(name, cur=None):
            r = subprocess.run([sys.executable, "-I", str(helper), "box", "codex", str(fx / f"{name}.ansi"),
                                cursors[name] if cur is None else cur], capture_output=True, text=True, timeout=20)
            return r.returncode, r.stdout.strip()

        self.assertEqual(box("empty"), (0, ""))
        # Codex 0.177.4 frames its composer in rules (177-*): still empty.
        self.assertEqual(box("177-empty"), (0, ""))
        # Mack's codex runs in vim mode: a composer in NORMAL reads the same
        # (177-normal*: real 0.177.4, NORMAL in its footer; Ctrl+G works there
        # and leaves it in NORMAL, and a bracketed paste still inserts as text).
        self.assertEqual(box("177-normal-empty"), (0, ""))
        for name in ("one", "multi", "wrap", "trail", "atpopup", "slash", "tall", "pastetab", "chip",
                     "update-dialog", "177-one", "177-multi", "177-chip", "177-tallpaste", "177-pastetab",
                     "177-slash", "177-atpopup", "177-normal"):
            with self.subTest(name):
                self.assertEqual(box(name)[0], 3)
        # The placeholder alone proves nothing without the cursor on its row.
        for name in ("empty", "177-empty"):
            x, y = cursors[name].split(",")[:2]
            for cur, why in ((f"{x},{int(y) - 1},1,0", "does not have the cursor"),
                             (f"{x},{y},0,0", "does not have the cursor"),
                             (f"{x},{y},1,1", "copy mode"), ("", "cursor")):
                with self.subTest(name, cur=cur):
                    rc, out = box(name, cur)
                    self.assertEqual(rc, 2)
                    self.assertIn(why, out)

    def test_codex_draft_refuses_the_sleep(self):
        """A codex started without codex-editor as its $VISUAL (CodexDrafts)
        cannot hand its draft over whole (its screen cannot prove one:
        fixtures/codex-screens): the sleep refuses, the codex keeps running
        with its draft, one line or several."""
        for name, draft in (("one line", "half a thought"), ("several", "one\n  two\nthree")):
            with self.subTest(name):
                (self.home / "codex-first-draft").write_text(draft)
                win, sid = self.harness("codex")
                pid = self.fg(win)
                self.assertIn("unsent text in the agent's composer", self.verdict(win))
                self.assertIn("unsent text in the agent's composer", self.sl("sleep", win, rc=3))
                self.assertTrue(alive(pid))
                self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists()), ("", False))
                d = self.state / "drafts"
                self.assertEqual(sorted(d.iterdir()) if d.exists() else [], [])

    def test_codex_composer(self):
        """A composer that cannot be read refuses."""
        win, _ = self.harness("codex", env="FAKE_NOBOX=1")
        self.assertIn("can't read codex's composer: no prompt box on screen", self.verdict(win))
        pid = self.fg(win)
        self.sl("sleep", win, rc=3)
        self.assertTrue(alive(pid))
        self.assertEqual(self.opt(win, "@agent_asleep"), "")

    def test_grok_sleeps_and_wakes_with_space_space_then_the_sweep_tidies(self):
        win, sid = self.harness("grok")
        pid = self.fg(win)
        self.sl("sleep", win)
        self.until("the viewer", lambda: self.viewer_pid(win))
        self.assertRegex(self.opt(win, "@agent_asleep"), rf"^\d+ grok {sid}$")
        self.assertEqual((self.rec(sid)["kind"], self.rec(sid)["cmd"]), ("grok", f"command grok -r '{sid}'"))
        self.t("send-keys", "-t", win, "Space", "Space")
        self.until("back", lambda: len(self.argv2()) == 2 and self.fg(win) not in (None, pid))
        self.assertEqual(self.argv2()[-1][2:], ["-r", sid])
        self.sl("sweep")
        self.assertFalse(self.rec_path(sid).exists(), (self.sdir / "log").read_text())
        self.assertEqual(self.opt(win, "@agent_asleep"), "")
        self.assertIn("is awake", (self.sdir / "log").read_text())
        self.assertIn("idle under 2h", self.verdict(win))   # @agent_woke dates it

    def test_grok_composer(self):
        win, _ = self.harness("grok", env="FAKE_DRAFT=half")
        self.assertIn("unsent text in the agent's composer", self.verdict(win))
        win, _ = self.harness("grok", env="FAKE_NOCURSOR=1")
        self.assertIn("can't read grok's composer: the prompt box does not have the cursor", self.verdict(win))

    def test_the_session_on_screen(self):
        """A session named only by argv (what it was launched on) is no proof
        of what is open after a /new or /resume: refused. The tracker's, which
        follows them, is the one resumed."""
        win, sid = self.harness("codex", env="FAKE_NOTRACK=1")
        self.assertIn("can't tie its codex session to what is on screen", self.verdict(win))
        pid = self.fg(win)
        self.sl("sleep", win, rc=3)
        self.assertTrue(alive(pid))
        self.assertFalse(self.rec_path(sid).exists())
        win, _ = self.harness("grok", env="FAKE_NOTRACK=1")
        self.assertIn("can't tie its grok session to what is on screen", self.verdict(win))
        now = str(uuid.uuid4())
        win, sid = self.harness("codex", env=f"FAKE_TRACK_SID={now}")
        r = subprocess.run(["/bin/bash", str(SLEEP), "sleep", win, "--dry-run"], env=self.env,
                           capture_output=True, text=True, timeout=90)
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn(f"command codex resume '{now}'", r.stdout)
        self.assertNotIn(sid, r.stdout)

    def test_a_codex_thread_not_prompted_yet(self):
        """A /new or /resume its record does not follow yet, by Codex's own log
        (codex-terminal-owner screen): refused; the recorded one again, or a
        log that does not say: slept."""
        win, sid = self.harness("codex")
        own = Path(self.env["HOME"]) / ".local/bin/codex-terminal-owner"
        own.parent.mkdir(parents=True, exist_ok=True)
        self.addCleanup(lambda: own.unlink(missing_ok=True))
        other = str(uuid.uuid4())
        for said, refused in ((other, True), (sid, False), ("", False)):
            own.write_text(f'#!/bin/sh\n[ "$1" = screen ] && echo "{said}"\n')
            own.chmod(0o755)
            with self.subTest(said=said):
                v = self.verdict(win)
                self.assertEqual(f"can't tie its codex session to what is on screen ({other}; lookup {sid})" in v, refused, v)

    def test_a_kill_that_does_not_end_it(self):
        """Deaf to SIGTERM: undone in place (never -9, never typed, no toast).
        Its CLI's child left on the terminal: given up, nothing typed."""
        win, sid = self.harness("codex", env="FAKE_IGNORE_TERM=1")
        pid = self.fg(win)
        self.addCleanup(lambda: alive(pid) and os.kill(pid, signal.SIGKILL))
        out = self.sl("sleep", win, rc=1, env={"AGENT_REFRESH_EXIT_TICKS": "8"})
        self.assertIn("did not exit on SIGTERM", out)
        self.assertTrue(alive(pid))
        self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists(), self.viewers(), self.toasts()),
                         ("", False, [], []))
        self.assertEqual((self.opt(win, "@agent_state"), self.opt(win, "@agent_kind")), ("idle", "codex"))
        win, sid = self.harness("codex", env="FAKE_CHILD=1")
        tty = self.t("display", "-p", "-t", win, "#{pane_tty}")
        shell = self.t("display", "-p", "-t", win, "#{pane_pid}")

        def reap():   # (the child the test left: SIGKILL is the test's own)
            ps = subprocess.run(["ps", "-t", tty[5:], "-o", "pid="], capture_output=True, text=True).stdout.split()
            for p in ps:
                if p != shell:
                    try:
                        os.kill(int(p), signal.SIGKILL)
                    except OSError:
                        pass
        self.addCleanup(reap)
        out = self.sl("sleep", win, rc=1, env={"AGENT_REFRESH_EXIT_TICKS": "8"})
        self.assertIn("processes still on its terminal", out)
        self.assertEqual((self.opt(win, "@agent_asleep"), self.viewers()), ("", []))
        self.assertTrue(self.rec(sid)["failed"])                 # kept, for its command
        [toast] = self.toasts()
        self.assertIn(f"command codex resume '{sid}'", toast[9])

    def test_another_process_on_its_terminal(self):
        win, sid = self.harness("codex", env="sleep 300 & ")
        self.assertIn("other processes on its terminal", self.sl("sleep", win, rc=3))
        self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists()), ("", False))

    def test_a_codex_background_terminal_holds_it(self):
        """A codex with a background terminal still running (a child on a pty
        of its own): never slept, which would end it."""
        win, sid = self.harness("codex", env="FAKE_BGTERM=1")
        self.until("its terminal", lambda: (self.home / "bgterm.pid").exists())
        k = int((self.home / "bgterm.pid").read_text())
        self.addCleanup(lambda: alive(k) and os.kill(k, signal.SIGKILL))
        pid = self.fg(win)
        self.assertIn("background work still out (1 codex background terminal(s) running)", self.verdict(win))
        self.sl("sleep", win, rc=3)
        self.assertTrue(alive(pid) and alive(k))
        self.assertEqual(self.opt(win, "@agent_asleep"), "")

    def test_a_codex_started_by_hand_is_not_the_wake(self):
        """A fresh codex in a tab whose sleep line ended: not its resume (its
        session unknown yet), so the record and its command stay."""
        win, sid = self.harness("codex")
        self.sl("sleep", win)
        self.until("the viewer", lambda: self.viewer_pid(win))
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        self.t("send-keys", "-t", win, "-l", " FAKE_NOTRACK=1 codex")
        self.t("send-keys", "-t", win, "Enter")
        self.until("the new codex", lambda: len(self.argv2()) == 2)
        self.sl("sweep")
        self.assertTrue(self.rec_path(sid).exists(), (self.sdir / "log").read_text())
        self.assertIn("another agent session is in its tab", self.rec(sid)["failed"])

    def test_a_failed_codex_wake_is_told(self):
        win, sid = self.harness("codex")
        self.sl("sleep", win)
        self.until("the viewer", lambda: self.viewer_pid(win))
        (self.home / "broken2").touch()
        self.sl("wake", win, "--wait", rc=1)
        self.edit_rec(sid, woke_seen=int(time.time()) - 120)
        self.sl("sweep")
        [toast] = self.toasts()
        self.assertEqual(toast[7], "Agent wake failed")
        self.assertIn(f"command codex resume '{sid}'", toast[9])
        self.assertEqual(self.opt(win, "@agent_asleep"), "")


class Abby(SleepBase):
    def abby(self, mark=True):
        sid = str(uuid.uuid4())
        d = self.home / ".claude-abby"
        self.t("set", "-g", "@assistant-resurrect-capture-env", "CLAUDE_CONFIG_DIR")
        self.transcript(sid, root=".claude-abby")
        self.exe(self.home / "bin/abby",
                 f'#!/bin/sh\nexport CLAUDE_CONFIG_DIR="{d}" FAKE_ENV=\'{{"CLAUDE_CONFIG_DIR":"{d}"}}\'\nexec claude "$@"\n')
        win, _ = self.agent(sid=sid, version=NEW, transcript=False,
                            env=f"CLAUDE_CONFIG_DIR={d} FAKE_ENV='{{\"CLAUDE_CONFIG_DIR\":\"{d}\"}}'")
        if mark:
            self.opt(win, "@agent_harness", "abby")
        return win, sid

    def setUp(self):
        """The real abby layout (~/.local/bin/abby): its sessions/ is a link
        to ~/.claude/sessions (one registry), its projects/ (transcripts),
        .claude.json and settings.json its own. agent-bg-pending is the REAL
        one: its compaction walk knows ~/.claude/projects only (the stub
        knows any), the gap that left abby tabs unsleepable."""
        super().setUp()
        h = self.home
        (h / ".claude-abby/sessions").rmdir()
        (h / ".claude-abby/sessions").symlink_to(h / ".claude/sessions")
        self.env["AGENT_STATUS_CLAUDE_SESSIONS"] = f"{h}/.claude/sessions:{h}/.claude-abby/sessions"
        if not tar.REAL_BG.exists():
            self.skipTest("no agent-bg-pending")
        self.env["AGENT_BG_PENDING"] = str(tar.REAL_BG)
        (h / ".claude-abby/.claude.json").write_text('{"resumeReturnDismissed": true}')

    def sessions(self):
        return {d["sessionId"]: d for d in (json.loads(f.read_text())
                for f in (self.home / ".claude-abby/sessions").glob("*.json"))}

    def records(self):   # (start() waits on it: both config dirs)
        return dict(super().records(), **self.sessions())

    def test_abby_sleeps_and_wakes_through_abby(self):
        win, sid = self.abby()
        pid = self.sessions()[sid]["pid"]
        self.assertEqual(self.verdict(win), "TAKEN")
        self.sl("sleep", win)
        self.until("the viewer", lambda: self.viewer_pid(win))
        self.assertFalse(alive(pid))
        self.assertRegex(self.opt(win, "@agent_asleep"), rf"^\d+ abby {sid}$")
        r = self.rec(sid)
        self.assertEqual((r["kind"], r["cmd"]), ("abby", f"command abby --resume '{sid}'"))
        self.assertTrue(r["line"].endswith(f" && cd '{self.home / 'work'}' && {self.resume(sid)}"), r["line"])
        self.assertIn(f"{win} is awake", self.sl("wake", win, "--wait", "--catch-up"))
        self.assertNotEqual(self.sessions()[sid]["pid"], pid)
        self.assertEqual(self.opt(win, "@agent_asleep"), "")
        self.assertEqual(self.argv()[-1], ["--resume", sid])

    def test_abby_rules(self):
        # Its own config dir's settings: a resume that would stop at a dialog.
        win, sid = self.abby()
        (self.home / ".claude-abby/.claude.json").write_text("{}")
        self.assertIn("resumeReturnDismissed", self.verdict(win))
        (self.home / ".claude-abby/.claude.json").write_text('{"resumeReturnDismissed": true}')
        # Its transcript's armed work, as Claude Code's.
        stamp = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(time.time() - 60))
        self.transcript(sid, root=".claude-abby", records=tar.tool("CronCreate", {}, {"id": "ab12cd34"}, stamp))
        self.assertIn("cron", self.verdict(win))
        # agent-bg-pending reads its transcript (under ~/.claude-abby/projects):
        # a background command it never saw finish refuses, as for Claude.
        ts = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(time.time() + 5))
        self.transcript(sid, root=".claude-abby", records=[{"type": "user", "timestamp": ts, "message": {"content": [
            {"type": "tool_result", "tool_use_id": "t", "content": "Command running in background with ID: bx1"}]}}])
        self.assertIn("background work still out", self.verdict(win))
        self.transcript(sid, root=".claude-abby")
        self.assertEqual(self.verdict(win), "TAKEN")
        # An abby tab not marked as one: read as Claude's (one shared registry),
        # whose transcript is not under ~/.claude/projects: refused.
        win2, _ = self.abby(mark=False)
        self.assertIn("its transcript is not under its directory", self.verdict(win2))


class Families(SleepBase):
    """A subagent sleeps once its job is over, with agent-spawn's exit tail
    after its resume; a parent once no child of its family is busy."""

    def family(self):
        p, ps = self.agent(version=NEW)
        c, cs = self.agent(version=NEW)
        self.opt(p, "@agent_kids", "1 0")
        for o, v in (("@agent_child", p), ("@agent_parent", p), ("@agent_spawn_id", "s-abc123")):
            self.opt(c, o, v)
        return p, ps, c, cs

    def test_child_sleeps_when_final_with_the_exit_tail(self):
        p, _, c, cs = self.family()
        self.opt(c, "@agent_state", "running")
        self.assertRegex(self.verdict(c, "--force-idle"), "state working|job is not over")
        self.opt(c, "@agent_state", "idle")
        self.assertEqual(self.verdict(c), "TAKEN")
        cpid = self.records()[cs]["pid"]
        self.sl("sleep", c)
        self.until("the viewer", lambda: self.viewer_pid(c))
        spawn = self.home / "agent-spawn"
        tail = f"command '{spawn}' _exited 's-abc123' $?"     # agent-spawn without _tail: built here
        r = self.rec(cs)
        self.assertEqual((r["tail"], r["spawn"]), (tail, "s-abc123"))
        self.assertTrue(r["line"].endswith(f" && {{ {r['cmd']}; {tail}; }}"), r["line"])
        self.assertNotIn("_catchup", r["line"])     # woken to take work: never a catch-up
        self.assertIn("_tail s-abc123", self.spawn_log())
        # Its links stay as they were.
        self.assertEqual((self.opt(c, "@agent_child"), self.opt(c, "@agent_spawn_id"), self.opt(p, "@agent_kids")),
                         (p, "s-abc123", "1 0"))
        # The viewer ended any other way (exit 1): neither resume nor tail.
        os.kill(self.viewer_pid(c), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(c))
        time.sleep(0.5)
        self.assertEqual([x for x in self.spawn_log() if "_exited" in x], [])
        # A wake with no viewer types the resume with its tail; a real exit of
        # the woken child later is recorded with the resume's own status.
        self.assertIn(f"{c} is awake", self.sl("wake", c, "--wait"))
        new = self.records()[cs]["pid"]
        self.assertNotEqual(new, cpid)
        os.kill(new, signal.SIGTERM)
        self.until("the exit recorded", lambda: [x for x in self.spawn_log() if "_exited" in x])
        self.assertEqual([x for x in self.spawn_log() if "_exited" in x], ["_exited s-abc123 0"])

    def test_the_tail_from_agent_spawn_itself(self):
        _, _, c, cs = self.family()
        (self.home / "tail-verb").touch()
        r = subprocess.run(["/bin/bash", str(SLEEP), "sleep", c, "--dry-run"], env=self.env,
                           capture_output=True, text=True, timeout=90)
        self.assertEqual(r.returncode, 0, r.stdout)
        self.assertIn(f"--resume '{cs}'; {self.home}/agent-spawn _exited s-abc123 $?; }}", r.stdout)
        # Not executable: no tail can be recorded, so no sleep.
        (self.home / "agent-spawn").chmod(0o644)
        self.assertIn("no agent-spawn", self.verdict(c))

    def test_a_parent_waits_for_its_busy_child(self):
        p, ps, c, _ = self.family()
        # (agent-status shows a parent its busy family's state, so either rule
        # may be the one that says so; --force-idle lifts neither.)
        self.opt(c, "@agent_state", "running")
        self.assertRegex(self.verdict(p), "a parent with a busy subagent|state working")
        self.assertRegex(self.verdict(p, "--force-idle"), "a parent with a busy subagent|state working")
        self.opt(c, "@agent_state", "idle")
        self.assertEqual(self.verdict(p), "TAKEN")
        self.sl("sleep", p)
        self.until("the viewer", lambda: self.viewer_pid(p))
        self.assertRegex(self.opt(p, "@agent_asleep"), rf"^\d+ claude {ps}$")
        self.assertEqual((self.rec(ps)["tail"], self.opt(p, "@agent_kids"), self.opt(c, "@agent_child")), ("", "1 0", p))


class Drafts(SleepBase):
    """A claude draft is carried over a sleep: read before the kill, kept in
    drafts/ and the record, pasted back by `_draft_back`, which the line starts
    right before the resume. The fake claude (test_agent_refresh.py): with
    home/paste-mode it has bracketed paste on and reads a paste into its
    composer (home/composer; every byte in home/input.log, a newline outside a
    paste in home/submitted); home/first-draft is the first start's draft."""
    DRAFT = "first line: it's #{x} $HOME; \"q\"\n    indented \\ two\n\nlast;"

    def drafted(self, draft=None, paste=True, idle=3 * HOUR, env=""):
        if paste:
            (self.home / "paste-mode").touch()
        (self.home / "first-draft").write_text(draft or self.DRAFT)
        win, sid = self.agent(version=NEW, idle=idle, env=env)
        return win, sid, self.records()[sid]["pid"]

    def drafts(self):
        d = self.state / "drafts"
        return sorted(d.iterdir()) if d.exists() else []

    def size(self, win):
        return self.t("display", "-p", "-t", win, "#{window_width}x#{window_height} #{window-size}")

    def piece(self, sid):
        return f"( /bin/bash '{tar.REFRESH}' _draft_back '{self.rec_path(sid)}' </dev/null >/dev/null 2>&1 & ) && "

    def draft_back(self, rec, env=None):
        """`_draft_back <rec>`: it detaches at once; its end is in the log."""
        r = subprocess.run(["/bin/bash", str(tar.REFRESH), "_draft_back", str(rec)], env=dict(self.env, **(env or {})),
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))

    def slog(self):
        f = self.sdir / "log"
        return f.read_text() if f.exists() else ""

    def test_a_draft_sleeps_and_comes_back_unsent(self):
        win, sid, pid = self.drafted()
        size = self.size(win)
        out = self.sl("sleep", win, "--dry-run")
        self.assertIn("and the unsent draft in its composer is carried over", out)
        self.assertIn(self.piece(sid), out)
        out = self.sl("sleep", win)
        self.assertIn(f"asleep: {win}", out)
        self.until("the viewer", lambda: self.viewer_pid(win))
        self.assertFalse(alive(pid))
        self.assertEqual(self.size(win), size)                       # sized back, window-size unset
        r = self.rec(sid)
        [f] = self.drafts()
        self.assertRegex(f.name, rf"^sleep-{sid}-\d+\.txt$")
        self.assertEqual((f.read_text(), f.stat().st_mode & 0o777), (self.DRAFT + "\n", 0o600))
        self.assertEqual((r["draft"], r["draft_file"], r["draft_done"]), (self.DRAFT, str(f), ""))
        cwd = str(self.home / "work")
        self.assertEqual(r["line"], f" '{self.viewer}' sleep-view --record '{self.rec_path(sid)}' && touch "
                                    f"'{self.rec_path(sid)}.woke' && cd '{cwd}' && {self.piece(sid)}{self.resume(sid)}")
        self.assertIn("first line: it", Path(r["snapshot"]).read_text())   # the preview, at its own size
        self.assertIn(f"its draft kept in {f}", self.slog())
        # Space Space: the resume, and the draft pasted once into the new,
        # empty composer, whole, bracketed, never sent.
        self.t("send-keys", "-t", win, "Space", "Space")
        self.until("back", lambda: sid in self.records() and self.records()[sid]["pid"] != pid)
        self.until("the draft back", lambda: "draft put back" in self.slog(), secs=30)
        self.assertEqual((self.home / "composer").read_text(), self.DRAFT)
        # Its draft pending: no catch-up turn to take the composer from it.
        self.assertEqual(self.argv()[-1], ["--model", "opus", "--resume", sid])
        time.sleep(0.5)
        self.assertEqual((self.home / "input.log").read_bytes(),
                         b"\x1b[200~" + self.DRAFT.replace("\n", "\r").encode() + b"\x1b[201~")
        self.assertFalse((self.home / "submitted").exists())
        self.assertEqual((self.drafts(), self.rec(sid)["draft_done"], self.toasts()), ([], "back", []))
        # Never twice: a second start finds nothing to claim.
        self.draft_back(self.rec_path(sid))
        time.sleep(1.5)
        self.assertEqual((self.home / "composer").read_text(), self.DRAFT)
        self.assertEqual(self.slog().count("draft put back"), 1)
        # The sweep drops the record of the awake tab.
        self.sl("sweep")
        self.assertFalse(self.rec_path(sid).exists())

    def test_wake_without_a_viewer_puts_it_back_too(self):
        win, sid, pid = self.drafted("one line")
        self.sl("sleep", win)
        self.until("the viewer", lambda: self.viewer_pid(win))
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        out = self.sl("wake", win, "--wait")
        self.assertIn(f"{win} is awake", out)
        self.until("the draft back", lambda: "draft put back" in self.slog(), secs=30)
        self.assertEqual(((self.home / "composer").read_text(), self.drafts()), ("one line", []))
        self.assertFalse((self.home / "submitted").exists())

    def test_a_draft_that_cannot_be_read_whole_refuses(self):
        win, sid, pid = self.drafted("see\n[Pasted text #1 +20 lines] here", paste=False)
        size = self.size(win)
        self.assertEqual(self.verdict(win), "TAKEN")                 # (not read on a dry run)
        out = self.sl("sleep", win, rc=3)
        self.assertIn("its draft cannot be carried over: its draft holds a placeholder", out)
        self.assertTrue(alive(pid))
        self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists(), self.drafts(), self.viewers()),
                         ("", False, [], []))
        self.assertEqual(list(self.sdir.glob("*.json")) + list(self.sdir.glob("*.ansi")), [])
        self.assertEqual(self.size(win), size)

    def test_a_kill_that_does_not_end_it_drops_the_file(self):
        """The agent still alive (SIGTERM ignored): the draft is still in its
        composer, so the saved file goes with the record."""
        win, sid, pid = self.drafted("kept in place", paste=False)
        (self.home / "ignore-term").touch()
        self.addCleanup(lambda: alive(pid) and os.kill(pid, signal.SIGKILL))
        out = self.sl("sleep", win, rc=1, env={"AGENT_REFRESH_EXIT_TICKS": "8"})
        self.assertIn("did not exit on SIGTERM", out)
        self.assertTrue(alive(pid))
        self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists(), self.drafts(), self.toasts()),
                         ("", False, [], []))
        self.assertIn("kept in place", self.t("capture-pane", "-p", "-t", win))

    def a_record(self, win, sid, text, **kw):
        """A sleep record of the agent in <win> (as if it had been woken) and
        its draft file → (record, draft file)."""
        pane, ppid = self.t("display", "-p", "-t", win, "#{pane_id} #{pane_pid}").split()
        f = self.state / f"drafts/sleep-{sid}-1.txt"
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text(text + "\n")
        f.chmod(0o600)
        self.sdir.mkdir(parents=True, exist_ok=True)
        rec = self.rec_path(sid)
        rec.write_text(json.dumps(dict({"sid": sid, "kind": "claude", "window": win, "pane": pane, "pane_pid": int(ppid),
                                        "pid": 1, "line": " x", "title": "proj/My agent", "cwd": str(self.home / "work"),
                                        "draft": text, "draft_file": str(f), "draft_done": ""}, **kw)))
        return rec, f

    def handed(self, sid):
        return self.state / f"drafts/handed-{sid}-1.txt"

    def fresh(self, f):
        return abs(time.time() - f.stat().st_mtime) < 60

    def test_draft_back_pastes_at_most_once(self):
        """Two starts at once: both load the record (the tab not idle yet holds
        them in their wait), only the rename's winner pastes; the other ends at
        its claim."""
        (self.home / "paste-mode").touch()
        win, sid = self.agent(version=NEW)
        rec, f = self.a_record(win, sid, "only once")
        self.opt(win, "@agent_state", "")                            # "did not come back idle": wait
        ps = [subprocess.Popen(["/bin/bash", str(tar.REFRESH), "_draft_back", str(rec)], env=self.env,
                               stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
              for _ in range(2)]
        for p in ps:
            p.wait(timeout=30)
        self.until("the loser at its claim", lambda: "not this wake's to put back" in self.slog(), secs=20)
        self.assertTrue(Path(f"{f}.taking").exists())                 # the winner, waiting
        self.opt(win, "@agent_state", "idle")
        self.until("the draft back", lambda: "draft put back" in self.slog(), secs=30)
        time.sleep(1.5)
        self.assertEqual((self.home / "composer").read_text(), "only once")
        self.assertEqual((self.home / "input.log").read_bytes(), b"\x1b[200~only once\x1b[201~")
        self.assertEqual((self.drafts(), self.rec(sid)["draft_done"], self.toasts()), ([], "back", []))
        self.assertEqual((self.slog().count("draft put back"), self.slog().count("not this wake's")), (1, 1))

    def test_draft_back_never_pastes_over_text_or_into_a_busy_tab(self):
        env = {"AGENT_SLEEP_DRAFT_TICKS": "10"}
        for case in ("typed", "running", "no paste mode", "a turn since"):
            with self.subTest(case):
                for x in ("paste-mode", "input.log", "composer", "toasts"):
                    (self.home / x).unlink(missing_ok=True)
                shutil.rmtree(self.state / "toasts", ignore_errors=True)
                if case != "no paste mode":
                    (self.home / "paste-mode").touch()
                win, sid = self.agent(version=NEW, env="FAKE_DRAFT=mine" if case == "typed" else "")
                if case == "running":
                    self.opt(win, "@agent_state", "running")
                if case == "a turn since":
                    self.opt(win, "@agent_turn_start", str(int(time.time()) + 5))
                rec, f = self.a_record(win, sid, "the draft")
                os.utime(f, (time.time() - 40 * 86400,) * 2)        # asleep longer than the prune
                before = self.slog().count("was not put back")
                self.draft_back(rec, env=env)
                self.until("given up", lambda: self.slog().count("was not put back") > before, secs=30)
                self.assertFalse((self.home / "input.log").exists())   # nothing pasted
                h = self.handed(sid)
                self.assertEqual((h.read_text(), self.rec(sid)["draft_done"], self.rec(sid)["draft_file"]),
                                 ("the draft\n", "handed", str(h)))
                self.assertTrue(self.fresh(h))                         # its 30 days from now
                self.assertFalse(f.exists() or Path(f"{f}.taking").exists())
                [toast] = self.toasts()
                self.assertEqual(toast[7], "Agent wake")
                self.assertIn(f"proj/My agent: its unsent draft could not be put back (", toast[9])
                self.assertIn(f"It is in {h}", toast[9])
                why = {"typed": "something was typed in it first", "running": "in use first (state running)",
                       "no paste mode": "no bracketed paste", "a turn since": "it was in use first"}[case]
                self.assertIn(why, toast[9])
                # Handed over: never tried again.
                self.draft_back(rec, env=env)
                time.sleep(1)
                self.assertEqual((self.slog().count("was not put back"), len(self.toasts())), (before + 1, 1))
                self.assertFalse((self.home / "input.log").exists())
                self.rec_path(sid).unlink()
                h.unlink()

    def asleep_with_a_draft(self, text):
        """Asleep with a draft, its viewer gone (no wake can come through the
        line) → (window, session, its draft file)."""
        win, sid, _ = self.drafted(text, paste=False)
        self.sl("sleep", win)
        self.until("the viewer", lambda: self.viewer_pid(win))
        [f] = self.drafts()
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        return win, sid, f

    def handed_now(self, sid):
        [h] = self.state.glob(f"drafts/handed-{sid}-*.txt")
        return h

    def test_a_record_dropped_with_its_draft_is_told_once(self):
        """Its marker gone with no agent back (closed, reopened another way):
        the sweep drops the record, hands the draft over and says where."""
        win, sid, f = self.asleep_with_a_draft("dropped one")
        os.utime(f, (time.time() - 40 * 86400,) * 2)
        self.opt(win, "@agent_asleep", "")
        self.sl("sweep")
        self.assertFalse(self.rec_path(sid).exists())
        h = self.handed_now(sid)
        self.assertEqual((h.read_text(), f.exists()), ("dropped one\n", False))
        self.assertTrue(self.fresh(h))
        [toast] = self.toasts()
        self.assertEqual(toast[7], "Agent wake")
        self.assertIn("proj/My agent: its unsent draft could not be put back (its tab was closed", toast[9])
        self.assertIn(f"It is in {h}", toast[9])
        self.sl("sweep")
        self.assertEqual((len(self.toasts()), self.handed_now(sid)), (1, h))
        self.run_it("check")                                    # (refresh's prune: kept, it is fresh)
        self.assertTrue(h.exists())

    def test_an_orphan_draft_is_told_once_after_its_grace(self):
        """closed-tabs.sh removed the record of the asleep tab it closed: the
        file is handed over by the sweep, 3 min on, once."""
        win, sid, f = self.asleep_with_a_draft("orphaned")
        self.rec_path(sid).unlink()
        self.opt(win, "@agent_asleep", "")
        self.sl("sweep")
        self.assertEqual((f.exists(), self.toasts()), (True, []))   # within the grace
        os.utime(f, (time.time() - 200,) * 2)
        self.sl("sweep")
        h = self.handed_now(sid)
        self.assertTrue(self.fresh(h))
        [toast] = self.toasts()
        self.assertIn("A sleeping tab's unsent draft could not be put back (its tab was closed", toast[9])
        self.assertIn(f"It is in {h}", toast[9])
        self.sl("sweep")
        self.assertEqual(len(self.toasts()), 1)

    def test_a_stranded_claim_is_handed_over_never_pasted(self):
        """A draft_back that died holding its claim (.taking): handed over by
        the sweep once no draft_back could still hold it, once."""
        (self.home / "paste-mode").touch()
        win, sid = self.agent(version=NEW, idle=60)       # (awake: nothing for the sweep to sleep)
        t = self.state / f"drafts/sleep-{sid}-1.txt.taking"
        t.parent.mkdir(parents=True)
        t.write_text("cut short\n")
        os.utime(t, (time.time() - 100,) * 2)                  # a draft_back may still hold it
        self.sl("sweep")
        self.assertEqual((t.exists(), self.toasts()), (True, []))
        os.utime(t, (time.time() - 400,) * 2)
        self.sl("sweep")
        h = self.handed(sid)
        self.assertEqual((h.read_text(), t.exists()), ("cut short\n", False))
        self.assertTrue(self.fresh(h))
        [toast] = self.toasts()
        self.assertIn("(its wake was cut short). It is in", toast[9])
        self.sl("sweep")
        self.assertEqual(len(self.toasts()), 1)
        self.assertFalse((self.home / "input.log").exists())

    def test_other_harnesses_still_refuse_a_draft(self):
        win, _ = self.harness("grok", env="FAKE_DRAFT=half-a-thought")
        pid = self.fg(win)
        self.assertIn("unsent text in the agent's composer", self.verdict(win))
        self.assertIn("unsent text in the agent's composer", self.sl("sleep", win, rc=3))
        self.assertTrue(alive(pid))
        self.assertEqual((self.opt(win, "@agent_asleep"), self.drafts()), ("", []))


EDITOR_SHIM = Path(__file__).resolve().parents[3] / "dot_local" / "bin" / "executable_codex-editor"
# More than the composer shows, tabs, trailing blanks (one line's and the
# whole draft's), a line longer than the pane, unicode, shell and tmux syntax.
NASTY = ("first line, trailing blanks   \n\tindented by a tab\tand one inside\n"
         "unicode: héllo — ✓ 日本語 🦀\n\n  two leading blanks, a blank line above\n"
         + "x" * 300 + " end of a long line\n"
         "it's #{x} $HOME `ticks` \"dq\" \\ back;\n"
         + "".join(f"filler {i:02d}\n" for i in range(30))
         + "last line, a trailing tab\t")


class CodexDrafts(SleepBase):
    """A codex draft rides a sleep as a claude one does, read and put back
    EXACTLY through codex-editor (dot_local/bin), the $VISUAL the codex
    wrapper gives every codex: Ctrl+G hands the composer to it byte for byte.
    The pane shells here have it (the server's global environment), with
    home/real-editor as Mack's own editor (CODEX_EDITOR_REAL)."""

    def setUp(self):
        super().setUp()
        self.shim = self.home / "bin" / "codex-editor"
        shutil.copy(EDITOR_SHIM, self.shim)
        self.shim.chmod(0o755)
        self.exe(self.home / "real-editor", '#!/bin/sh\nprintf "by hand" > "$1"\n')
        self.t("set-environment", "-g", "VISUAL", str(self.shim))
        self.t("set-environment", "-g", "CODEX_EDITOR_REAL", str(self.home / "real-editor"))

    def drafts(self):
        d = self.state / "drafts"
        return sorted(d.iterdir()) if d.exists() else []

    def slog(self):
        f = self.sdir / "log"
        return f.read_text() if f.exists() else ""

    def composer(self):
        f = self.home / "codex-composer"
        return f.read_bytes().decode() if f.exists() else None

    def ctrl_gs(self):
        f = self.home / "codex-editor.log"
        return len(f.read_text().splitlines()) if f.exists() else 0

    def typed(self, win, text, now=None):
        """<text> pasted into the codex's composer, as Mack pastes (the
        composer then: <now>, else the text alone)."""
        src = self.home / "paste.txt"
        src.write_text(text)
        self.t("load-buffer", "-b", "p", str(src))
        self.t("paste-buffer", "-p", "-d", "-b", "p", "-t", win)
        self.until("the paste", lambda: self.composer() == (text if now is None else now))

    def test_a_codex_draft_sleeps_and_comes_back_exact(self):
        win, sid = self.harness("codex")
        pid = self.fg(win)
        self.typed(win, NASTY)
        out = self.sl("sleep", win, "--dry-run")
        self.assertIn("and the unsent draft in its composer is carried over", out)
        self.assertEqual(self.ctrl_gs(), 0)                          # (not read on a dry run)
        out = self.sl("sleep", win)
        self.assertIn(f"asleep: {win}", out)
        self.until("the viewer", lambda: self.viewer_pid(win))
        self.assertFalse(alive(pid))
        [f] = self.drafts()
        self.assertRegex(f.name, rf"^sleep-{sid}-\d+\.txt$")
        self.assertEqual((f.read_bytes(), f.stat().st_mode & 0o777), (NASTY.encode(), 0o600))
        r = self.rec(sid)
        self.assertEqual((r["draft"], r["draft_file"], r["draft_done"]), (NASTY, str(f), ""))
        self.assertIn(f"_draft_back '{self.rec_path(sid)}'", r["line"])
        self.assertEqual(self.ctrl_gs(), 1)
        reqs = self.home / "state/codex-editor"                      # (XDG_STATE_HOME/codex-editor)
        self.assertTrue(reqs.is_dir())
        self.assertEqual(list(reqs.glob("*.req*")), [])              # its request taken
        # Space Space: the resume, then the draft into the new composer through
        # codex-editor (a load, a dump to see it whole), its trailing tab
        # pasted after: exact, never sent.
        self.t("send-keys", "-t", win, "Space", "Space")
        self.until("the draft back", lambda: "its draft put back after its wake" in self.slog(), secs=40)
        self.assertNotEqual(self.fg(win), pid)
        self.assertEqual(self.composer(), NASTY)
        self.assertEqual(self.ctrl_gs(), 3)
        self.assertFalse((self.home / "codex-submitted").exists())
        self.assertEqual((self.drafts(), self.rec(sid)["draft_done"], self.toasts()), ([], "back", []))
        self.assertEqual(list(self.home.glob("codex-edit-*")), [])

    def test_a_codex_that_leaves_its_terminal_raw_still_sleeps(self):
        # The real Codex leaves its terminal raw on SIGTERM (-isig -icanon):
        # the sleep line's C-c would be a literal byte in the shell's line
        # (it ran as `^C'agent-ui' ...`, not found). Sane modes first. In
        # Mack's shell: zsh, its line editor in vi mode.
        win, sid = self.harness("codex", env="FAKE_RAW_EXIT=1", zsh_vi=True)
        self.typed(win, "carry\tthis  ")
        out = self.sl("sleep", win)
        self.assertIn(f"asleep: {win}", out)
        self.until("the viewer", lambda: self.viewer_pid(win))
        self.t("send-keys", "-t", win, "Space", "Space")
        self.until("the draft back", lambda: "its draft put back after its wake" in self.slog(), secs=40)
        self.assertEqual(self.composer(), "carry\tthis  ")

    def test_stty_only_inside_the_typing_guard(self):
        """The sane modes are part of the guarded typing: a sweep's sleep that
        finds the tab on screen when it would type touches its terminal not at
        all; the next sweep, off screen again, sets them and types."""
        log = self.home / "stty.log"
        self.exe(self.home / "stty-log", f'#!/bin/sh\necho "$*" >> "{log}"\nexec /bin/stty "$@"\n')
        env = {"AGENT_REFRESH_STTY": str(self.home / "stty-log")}
        win, sid = self.harness("codex", env="FAKE_RAW_EXIT=1 FAKE_TERM_DELAY=2", zsh_vi=True)
        sweep = subprocess.Popen(["/bin/bash", str(SLEEP), "sweep"], env=dict(self.env, **env),
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.until("the signal", lambda: self.rec_path(sid).exists() and self.rec(sid).get("phase") == "signalled")
        self.attach()
        self.t("select-window", "-t", win)
        self.until("on screen", lambda: self.t("display", "-p", "-t", win, "#{window_active_clients}") == "1")
        out, err = sweep.communicate(timeout=60)
        self.assertIn("on screen, its line was not typed", self.slog())
        self.assertFalse(log.exists())
        os.kill(self.child, signal.SIGKILL)
        os.waitpid(self.child, 0)
        self.until("off screen", lambda: self.t("display", "-p", "-t", win, "#{window_active_clients}") == "0")
        self.sl("sweep", env=env)
        self.until("the viewer", lambda: self.viewer_pid(win))
        self.assertEqual(log.read_text().split()[-1:], ["sane"])

    def req_dir(self):
        return self.home / "state/codex-editor"           # (XDG_STATE_HOME/codex-editor)

    def ask(self, win, verb, path, pid, secs=30):
        """A codex-editor request for <win>'s terminal, as agent-refresh writes one."""
        tty = self.t("display", "-p", "-t", win, "#{pane_tty}").rsplit("/", 1)[1]
        self.req_dir().mkdir(parents=True, exist_ok=True)
        (self.req_dir() / f"{tty}.req").write_text(f"{verb}\n{path}\n{pid}\n{int(time.time()) + secs}\n")

    def tmux_seam(self, hook):
        """home/bin/tmux, first on agent-refresh's PATH: runs <hook> (a shell
        script, the pane in $PANE) just before a Ctrl+G is pressed, once."""
        self.exe(self.home / "before-ctrl-g", "#!/bin/sh\nrm -f \"$0\"\n" + hook)
        self.exe(self.home / "bin/tmux",
                 f'#!/bin/sh\ncase "$*" in *" C-g "*|*" C-g") [ -x "$HOME/before-ctrl-g" ] && "$HOME/before-ctrl-g" ;; esac\n'
                 f'exec {tar.TMUX} "$@"\n')

    def test_mack_s_own_ctrl_g_opens_his_editor(self):
        """No request, one past its time, or one for another codex on this
        terminal: Ctrl+G is his editor's, and the request goes."""
        win, _ = self.harness("codex")
        pid = self.fg(win)
        self.typed(win, "mine")
        self.t("send-keys", "-t", win, "C-g")
        self.until("his editor", lambda: self.composer() == "by hand")
        n = 1
        for why, kw in (("past its time", dict(pid=pid, secs=-5)), ("another codex", dict(pid=os.getpid())),
                        ("no pid", dict(pid=""))):
            with self.subTest(why):
                self.typed(win, " again", now="by hand again")
                self.ask(win, "dump", self.home / "stolen", **kw)
                self.t("send-keys", "-t", win, "C-g")
                n += 1
                self.until("his editor again", lambda: self.ctrl_gs() == n and self.composer() == "by hand")
                self.assertFalse((self.home / "stolen").exists())
                self.assertEqual(list(self.req_dir().iterdir()), [])

    def test_a_load_never_writes_over_what_was_typed_in_the_gap(self):
        """Mack types between the woken composer reading empty and the load's
        Ctrl+G: his text stays exactly (its trailing blanks too), the draft is
        handed over, nothing is lost on either side."""
        win, sid = self.harness("codex")
        pane, ppid = self.t("display", "-p", "-t", win, "#{pane_id} #{pane_pid}").split()
        f = self.state / f"drafts/sleep-{sid}-1.txt"
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text("the draft\t")
        self.sdir.mkdir(parents=True, exist_ok=True)
        rec = self.rec_path(sid)
        rec.write_text(json.dumps({"sid": sid, "kind": "codex", "window": win, "pane": pane, "pane_pid": int(ppid),
                                   "pid": 1, "line": " x", "title": "proj/My codex", "cwd": str(self.home / "work"),
                                   "draft": "the draft", "draft_file": str(f), "draft_done": ""}))
        self.tmux_seam(f'{tar.TMUX} -f /dev/null send-keys -t {pane} -l "mine  "\nsleep 0.5\n')
        subprocess.run(["/bin/bash", str(tar.REFRESH), "_draft_back", str(rec)], env=self.env,
                       capture_output=True, text=True, timeout=30)
        self.until("given up", lambda: "was not put back" in self.slog(), secs=30)
        self.assertIn("something was typed in it first", self.slog())
        self.until("his blanks back", lambda: self.composer() == "mine  ")
        self.assertEqual((self.ctrl_gs(), self.rec(sid)["draft_done"]), (1, "handed"))
        [kept] = [p for p in (self.state / "drafts").iterdir() if p.read_text() == "the draft\t"]
        self.assertEqual(list(self.req_dir().iterdir()), [])

    def test_a_ctrl_g_never_pressed_takes_its_request_back(self):
        """The guard turns the Ctrl+G away (the pane went into copy mode in
        between): the sleep refuses, no request is left to swallow Mack's own
        Ctrl+G, and his composer is untouched."""
        win, sid = self.harness("codex")
        pid = self.fg(win)
        self.typed(win, "half a thought")
        self.tmux_seam(f"{tar.TMUX} -f /dev/null copy-mode -t {win}\n")
        out = self.sl("sleep", win, rc=3)
        self.assertIn("Ctrl+G could not be pressed in it", out)
        self.assertTrue(alive(pid))
        self.assertEqual((self.ctrl_gs(), self.composer(), self.drafts(), self.opt(win, "@agent_asleep")),
                         (0, "half a thought", [], ""))
        self.assertEqual([p.name for p in self.req_dir().iterdir()], [])
        self.t("send-keys", "-t", win, "-X", "cancel")
        self.t("send-keys", "-t", win, "C-g")
        self.until("his editor", lambda: self.composer() == "by hand")

    def test_a_late_ctrl_g_opens_no_editor_and_moves_no_text(self):
        """The codex too busy to take the Ctrl+G in time: the sleep refuses;
        the Ctrl+G, landing later, finds a noop (no editor, no draft file),
        and Mack's next Ctrl+G is his editor's again."""
        win, sid = self.harness("codex")
        pid = self.fg(win)
        self.typed(win, "late one")
        (self.home / "ctrl-g-delay").write_text("3")
        out = self.sl("sleep", win, rc=3, env={"AGENT_REFRESH_CODEX_EDITOR_TICKS": "10"})
        self.assertIn("Ctrl+G did not hand its composer over", out)
        self.assertEqual([p.read_text().split("\n")[0] for p in self.req_dir().glob("*.req")], ["noop"])
        self.until("the late Ctrl+G", lambda: self.ctrl_gs() == 1, secs=15)
        self.until("its request taken", lambda: not list(self.req_dir().glob("*.req*")))
        time.sleep(0.5)
        self.assertEqual((self.composer(), self.drafts()), ("late one", []))
        self.assertTrue(alive(pid))
        self.assertEqual([p.name for p in self.req_dir().iterdir()], [])
        self.t("send-keys", "-t", win, "C-g")
        self.until("his editor", lambda: self.composer() == "by hand")

    def test_a_sleep_refused_after_the_read_leaves_the_composer_exact(self):
        """Codex trims what its editor hands back; the read pastes those
        trailing blanks back at once, so a sleep refused after it (here: the
        tab used in between) leaves the composer byte for byte."""
        win, sid = self.harness("codex")
        pid = self.fg(win)
        self.typed(win, "keep  me\t \n\t")
        self.tmux_seam(f"{tar.TMUX} -f /dev/null set-option -w -t {win} @agent_state running\n")
        out = self.sl("sleep", win, rc=3)
        self.assertIn("changed at the last moment", out)
        self.assertTrue(alive(pid))
        self.assertEqual((self.ctrl_gs(), self.composer(), self.drafts()), (1, "keep  me\t \n\t", []))
        self.assertEqual([p.name for p in self.req_dir().iterdir()], [])

    def test_a_codex_without_codex_editor_refuses_a_draft(self):
        win, sid = self.harness("codex", env="VISUAL=")
        pid = self.fg(win)
        self.typed(win, "half a thought")
        for why in (self.verdict(win), self.sl("sleep", win, rc=3)):
            self.assertIn("unsent text in the agent's composer, and its codex was not started with codex-editor", why)
        self.assertTrue(alive(pid))
        self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists(), self.drafts(), self.ctrl_gs()),
                         ("", False, [], 0))
        self.assertEqual(self.composer(), "half a thought")

    def test_a_woken_codex_without_codex_editor_gets_it_by_paste(self):
        """The codex back without codex-editor (an older wrapper): one
        bracketed paste of the file, still exact (tabs, trailing blanks)."""
        win, sid = self.harness("codex", env="VISUAL=")
        pane, ppid = self.t("display", "-p", "-t", win, "#{pane_id} #{pane_pid}").split()
        f = self.state / f"drafts/sleep-{sid}-1.txt"
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_bytes("a\tb  \n  c\t".encode())
        self.sdir.mkdir(parents=True, exist_ok=True)
        rec = self.rec_path(sid)
        rec.write_text(json.dumps({"sid": sid, "kind": "codex", "window": win, "pane": pane, "pane_pid": int(ppid),
                                   "pid": 1, "line": " x", "title": "proj/My codex", "cwd": str(self.home / "work"),
                                   "draft": "a\tb  \n  c", "draft_file": str(f), "draft_done": ""}))
        r = subprocess.run(["/bin/bash", str(tar.REFRESH), "_draft_back", str(rec)], env=self.env,
                           capture_output=True, text=True, timeout=30)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.until("the draft back", lambda: "its draft put back after its wake" in self.slog(), secs=30)
        self.assertEqual((self.composer(), self.ctrl_gs()), ("a\tb  \n  c\t", 0))
        self.assertFalse((self.home / "codex-submitted").exists())
        self.assertEqual((self.drafts(), self.rec(sid)["draft_done"]), ([], "back"))

    def test_draft_back_never_pastes_over_codex_text(self):
        win, sid = self.harness("codex")
        self.typed(win, "mine")
        pane, ppid = self.t("display", "-p", "-t", win, "#{pane_id} #{pane_pid}").split()
        f = self.state / f"drafts/sleep-{sid}-1.txt"
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_text("the draft")
        self.sdir.mkdir(parents=True, exist_ok=True)
        rec = self.rec_path(sid)
        rec.write_text(json.dumps({"sid": sid, "kind": "codex", "window": win, "pane": pane, "pane_pid": int(ppid),
                                   "pid": 1, "line": " x", "title": "proj/My codex", "cwd": str(self.home / "work"),
                                   "draft": "the draft", "draft_file": str(f), "draft_done": ""}))
        subprocess.run(["/bin/bash", str(tar.REFRESH), "_draft_back", str(rec)], env=dict(self.env, AGENT_SLEEP_DRAFT_TICKS="10"),
                       capture_output=True, text=True, timeout=30)
        self.until("given up", lambda: "was not put back" in self.slog(), secs=30)
        self.assertIn("something was typed in it first", self.slog())
        self.assertEqual((self.composer(), self.ctrl_gs(), self.rec(sid)["draft_done"]), ("mine", 0, "handed"))
        [toast] = self.toasts()
        self.assertIn("proj/My codex: its unsent draft could not be put back (something was typed in it first)", toast[9])


class CodexSend(CodexDrafts):
    """`_codex_draft send` (tmux-mcp's `via codex editor`): a message through a
    composer that holds a draft. The message alone is submitted; the draft is
    back byte for byte, or in a file Mack is told of; or nothing was sent and
    the composer is as it was."""

    def send_cmd(self, win, text, pid=None):
        f = self.home / "message"
        f.write_text(text)
        pane = self.t("display", "-p", "-t", win, "#{pane_id}")
        return ["/bin/bash", str(tar.REFRESH), "_codex_draft", "send", pane, str(pid or self.fg(win)), str(f)]

    def send(self, win, text, rc=0, env=None):
        r = subprocess.run(self.send_cmd(win, text), env=dict(self.env, **(env or {})),
                           capture_output=True, text=True, timeout=90)
        self.assertEqual((r.returncode, r.stderr), (rc, ""), r.stdout)
        self.assertEqual(list(self.req_dir().glob("*")) if self.req_dir().exists() else [], [])
        return r.stdout.strip()

    def submitted(self):
        f = self.home / "codex-submitted"
        return f.read_text() if f.exists() else ""

    def before_second_ctrl_g(self, hook):
        self.tmux_seam('cat > "$0" <<\'E\'\n#!/bin/sh\nrm -f "$0"\n' + hook + '\nE\nchmod 755 "$0"\n')

    def test_the_message_goes_alone_and_the_draft_is_back_exact(self):
        win, _ = self.harness("codex")
        self.typed(win, NASTY)
        self.assertRegex(self.send(win, "do this\n  now, please\n"), r"^enter \d{10}\nsent \d{10}$")
        self.assertEqual((self.submitted(), self.composer()), ("do this\n  now, please", NASTY))
        self.assertEqual((self.drafts(), self.toasts()), ([], []))

    def test_a_last_word_that_opens_a_menu_is_closed_off(self):
        win, _ = self.harness("codex")
        for i, (m, want) in enumerate((("ask @bob", "ask @bob \u2060"), ("pay $5", "pay $5 \u2060"), ("a@b.c now", "a@b.c now"))):
            with self.subTest(m):
                if i == 0:
                    self.typed(win, "mine  ")
                (self.home / "codex-submitted").unlink(missing_ok=True)
                self.send(win, m)
                self.assertEqual((self.submitted(), self.composer()), (want, "mine  "))

    def test_refused_before_a_key(self):
        win, _ = self.harness("codex")
        pane = self.t("display", "-p", "-t", win, "#{pane_id}")
        self.assertIn("read empty", self.send(win, "hi", rc=3))
        self.typed(win, "look at [Image #1] ")
        self.assertIn("image", self.send(win, "hi", rc=3))
        self.t("send-keys", "-t", win, *["BSpace"] * 11)
        self.until("no image", lambda: self.composer() == "look at ")
        self.assertIn("slash command", self.send(win, "/clear", rc=3))
        self.opt(win, "@agent_asleep", "1 x")
        self.assertIn("asleep", self.send(win, "hi", rc=3))
        self.t("set-option", "-uw", "-t", win, "@agent_asleep")
        j = self.state / f"journal/{win.lstrip('@')}.json"
        j.parent.mkdir(parents=True, exist_ok=True)
        j.write_text("{}")
        self.assertIn("restarting it", self.send(win, "hi", rc=3))
        j.unlink()
        lock = self.state / "lock"                     # held by a live agent-refresh (or codex-limit)
        holder = subprocess.Popen(["/bin/bash", "-c", "sleep 60; : agent-refresh.sh"])
        self.addCleanup(holder.wait)
        self.addCleanup(holder.kill)
        lock.mkdir(parents=True)
        start = subprocess.run(["ps", "-o", "lstart=", "-p", str(holder.pid)], env=dict(os.environ, LC_ALL="C"),
                               capture_output=True, text=True).stdout.strip()
        (lock / "pid").write_text(f"{holder.pid}\n{start}\n")
        self.assertIn("lock is held", self.send(win, "hi", rc=3, env={"AGENT_REFRESH_SEND_LOCK_WAIT": "1"}))
        self.assertTrue(lock.exists())
        shutil.rmtree(lock)
        self.assertEqual((self.ctrl_gs(), self.submitted(), self.composer()), (0, "", "look at "))
        bare, _ = self.harness("codex", env="VISUAL=")
        self.assertIn("not started with codex-editor", self.send(bare, "hi", rc=3))
        self.assertEqual((self.drafts(), self.toasts()), ([], []))

    def test_an_unexpanded_paste_or_a_failed_save_leaves_the_composer(self):
        win, _ = self.harness("codex")
        self.typed(win, "see [Pasted Content 2000 chars] \t")
        self.assertIn("paste", self.send(win, "hi", rc=3))
        self.assertEqual((self.submitted(), self.composer()), ("", "see [Pasted Content 2000 chars] \t"))
        self.t("send-keys", "-t", win, *["BSpace"] * 40)
        self.until("an empty composer", lambda: self.composer() == "")
        self.typed(win, "mine \t")
        d = self.state / "drafts"                      # (as a full disk: nothing can be written)
        self.tmux_seam(f'chmod 500 "{d}"\n')
        try:
            r = subprocess.run(self.send_cmd(win, "hi"), env=dict(self.env, AGENT_REFRESH_CODEX_EDITOR_TICKS="15"),
                               capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 3, r.stdout)
        finally:
            d.chmod(0o700)
        self.assertEqual((self.submitted(), self.composer()), ("", "mine \t"))

    def test_an_enter_that_sends_nothing_is_undone(self):
        win, _ = self.harness("codex")
        self.typed(win, "mine  \n\t")
        (self.home / "no-enter").write_text("")
        self.assertIn("Enter did not send it", self.send(win, "hi", rc=3))
        self.assertEqual((self.submitted(), self.composer(), self.drafts(), self.toasts()), ("", "mine  \n\t", [], []))

    def test_what_is_typed_meanwhile_joins_the_draft(self):
        win, _ = self.harness("codex")
        self.typed(win, "mine, ")
        self.before_second_ctrl_g(f'{tar.TMUX} -f /dev/null send-keys -t {win} -l "and more"; sleep 0.5')
        self.send(win, "hi")
        self.assertEqual((self.submitted(), self.composer(), self.drafts()), ("hi", "mine, and more", []))

    def at_enter(self, hook, times=1):
        """<hook> run right before the Enter is pressed, the first <times>."""
        (self.home / "at-enter").write_text("x" * times)
        self.exe(self.home / "enter-hook", "#!/bin/sh\n" + hook + "\n")
        self.exe(self.home / "bin/tmux", f'''#!/bin/sh
case "$*" in *" Enter ; delete-buffer"*)
    if [ -s "$HOME/at-enter" ]; then n=$(cat "$HOME/at-enter"); printf %s "${{n#x}}" > "$HOME/at-enter"; "$HOME/enter-hook"; fi ;;
esac
exec {tar.TMUX} "$@"
''')

    def slow_editor(self, verb, secs, before=False):
        """codex-editor <secs> slow at <verb>: before its answer, or after it."""
        t = self.shim.read_text()
        w = f'[ "$verb" = {verb} ] && {{ : > "$HOME/slow-{verb}"; sleep {secs}; }}\n'
        a = 'umask 077\n' if before else "# 0 otherwise: Codex reads"
        self.assertEqual(t.count(a), 1)
        self.shim.write_text(t.replace(a, w + a))

    def test_a_key_typed_right_before_the_enter_joins_the_draft(self):
        win, _ = self.harness("codex")
        self.typed(win, "mine dra")
        self.at_enter(f'{tar.TMUX} -f /dev/null send-keys -t {win} -l ft; sleep 0.1', times=2)
        self.send(win, "hi")
        self.assertEqual((self.submitted(), self.composer(), self.drafts()), ("hi", "mine draftft", []))

    def test_someone_who_never_stops_typing_gets_nothing_sent(self):
        win, _ = self.harness("codex")
        self.typed(win, "mine ")
        self.at_enter(f'{tar.TMUX} -f /dev/null send-keys -t {win} -l z; sleep 0.1', times=50)
        self.assertIn("keeps typing", self.send(win, "hi", rc=3))
        self.assertEqual((self.submitted(), self.composer(), self.drafts(), self.toasts()), ("", "mine zzzzzzzz", [], []))

    def test_an_enter_that_cannot_be_pressed_is_undone(self):
        """The pane went into copy mode: no Enter, and the undo waits it out."""
        win, _ = self.harness("codex")
        self.typed(win, "mine\t")
        t = f"{tar.TMUX} -f /dev/null"
        self.at_enter(f'{t} copy-mode -t {win}; (sleep 1.5; {t} send-keys -t {win} -X cancel) >/dev/null 2>&1 &')
        self.assertIn("Enter could not be pressed", self.send(win, "hi", rc=3))
        self.assertEqual((self.submitted(), self.composer(), self.drafts(), self.toasts()), ("", "mine\t", [], []))

    def test_an_open_menu(self):
        """No Ctrl+G is taken while a menu is open: refused at the start; one
        opened while the send runs is closed by a blank, which goes again."""
        win, _ = self.harness("codex")
        (self.home / "popups").write_text("@bo")
        self.typed(win, "see @bo")
        self.assertIn("a popup is open over its composer", self.send(win, "hi", rc=3))
        self.assertEqual((self.ctrl_gs(), (self.home / "ctrl-g-lost").exists()), (0, False))
        self.t("send-keys", "-t", win, "Space", "x")
        self.until("no menu", lambda: self.composer() == "see @bo x")
        # (typed as soon as the codex is back from the swap)
        self.exe(self.home / "bin/tmux", f'''#!/bin/sh
case "$*" in *bracket_paste_flag*"C-g"*) ;; *"display-message"*bracket_paste_flag*)
    if [ "$({tar.TMUX} "$@")" = 1 ] && [ ! -e "$HOME/menu-typed" ] && [ "$(cat "$HOME/codex-composer")" = hi ]; then
        : > "$HOME/menu-typed"; {tar.TMUX} send-keys -t {win} -l "@bo"; sleep 0.2
    fi ;;
esac
exec {tar.TMUX} "$@"
''')
        self.send(win, "hi")
        self.assertTrue((self.home / "menu-typed").exists())
        self.assertEqual((self.submitted(), self.composer(), self.drafts()), ("hi", "see @bo x@bo", []))
        self.assertFalse((self.home / "ctrl-g-lost").exists())

    def test_a_menu_over_the_message_itself_gets_no_enter(self):
        win, _ = self.harness("codex")
        (self.home / "popups").write_text("hi")
        self.typed(win, "mine")
        self.assertIn("a popup is open over the message", self.send(win, "hi", rc=3))
        self.assertEqual((self.submitted(), self.composer(), self.drafts(), self.toasts()), ("", "mine", [], []))

    def test_macks_own_enter_after_the_swap(self):
        """It sent the message: the session says so (sent), or does not (not
        confirmed, as a Ctrl+C or Ctrl+U would leave it). The draft is back."""
        roll = self.home / "rollout.jsonl"
        stamp = time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(time.time() + 1))
        said = lambda t, at: json.dumps({"timestamp": at, "type": "response_item", "payload": {
            "type": "message", "role": "user", "content": [{"type": "input_text", "text": t}]}}) + "\n"
        for name, rows, rc in (("sent", said("hi", stamp), 0), ("not said", said("other", stamp), 5),
                               ("an old one", said("hi", "2026-01-02T03:04:05.000Z"), 5)):
            with self.subTest(name):
                win, _ = self.harness("codex")
                self.opt(win, "@agent_rollout", str(roll))
                roll.write_text(rows)
                (self.home / "codex-submitted").unlink(missing_ok=True)
                self.typed(win, "mine  ")
                self.before_second_ctrl_g(f'{tar.TMUX} -f /dev/null send-keys -t {win} Enter; sleep 0.3')
                out = self.send(win, "hi", rc=rc)
                self.assertRegex(out, r"^sent \d{10}$" if rc == 0 else r"^unconfirmed\nthe message left its composer")
                self.assertEqual((self.submitted(), self.composer(), self.drafts(), self.toasts()), ("hi", "mine  ", [], []))
                self.t("kill-window", "-t", win)

    def test_one_killed_after_its_enter_has_said_it_was_sent(self):
        win, _ = self.harness("codex")
        self.typed(win, "mine")
        self.slow_editor("load", 5, before=True)
        p = subprocess.Popen(self.send_cmd(win, "hi"), env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.until("sent, its draft on the way", (self.home / "slow-load").exists, secs=20)
        p.terminate()
        out, _ = p.communicate(timeout=30)
        self.assertNotEqual(p.returncode, 0)
        [f] = self.drafts()
        self.assertRegex(out, rf"^enter \d{{10}}\nsent \d{{10}}\nit was cut short; its draft is in {re.escape(str(f))}\n$")
        self.assertEqual(f.read_text(), "mine")

    def test_a_slow_editor_never_puts_the_draft_back_twice(self):
        # Slow to come back, within 15 s: waited for. Past it (here 1 s): in the
        # composer already, so never tried again, and in a file too.
        for env, rc in (({}, 0), ({"AGENT_REFRESH_CODEX_SETTLE_TICKS": "20"}, 4)):
            with self.subTest(rc):
                win, _ = self.harness("codex")
                shutil.copy(EDITOR_SHIM, self.shim)
                self.slow_editor("load", 5)
                self.typed(win, "mine")
                self.send(win, "hi", rc=rc, env=env)
                self.until("the draft", lambda: self.composer() == "mine")
                time.sleep(3)
                self.assertEqual((self.composer(), [f.read_text() for f in self.drafts()]), ("mine", ["mine"] if rc else []))
                self.t("kill-window", "-t", win)

    def test_an_edit_already_in_is_never_made_again(self):
        """Text in the composer after the send (typed since): the draft goes in
        front of it; a codex that does not come back from that: once only."""
        win, _ = self.harness("codex")
        self.slow_editor("edit", 5)
        self.typed(win, "mine ")
        self.exe(self.home / "bin/tmux", f'''#!/bin/sh
case "$*" in *cursor_flag*) if [ -s "$HOME/codex-submitted" ] && [ ! -e "$HOME/since" ]; then
    : > "$HOME/since"; {tar.TMUX} send-keys -t {win} -l "since"; sleep 0.2; fi ;; esac
exec {tar.TMUX} "$@"
''')
        self.send(win, "hi", rc=4, env={"AGENT_REFRESH_CODEX_SETTLE_TICKS": "20"})
        time.sleep(4)
        self.assertEqual((self.submitted(), self.composer(), [f.read_text() for f in self.drafts()]), ("hi", "mine since", ["mine "]))

    def test_a_request_taken_late_is_waited_for(self):
        """codex-editor took the request and answers past Ctrl+G's 5 s (here 1):
        what it did to the composer counts."""
        for verb in ("swap", "take", "load"):
            with self.subTest(verb):
                win, _ = self.harness("codex")
                shutil.copy(EDITOR_SHIM, self.shim)
                self.slow_editor(verb, 4, before=True)
                (self.home / "codex-submitted").unlink(missing_ok=True)
                self.typed(win, "mine \t")
                self.send(win, "hi", env={"AGENT_REFRESH_CODEX_EDITOR_TICKS": "10"})
                self.assertEqual((self.submitted(), self.composer(), self.drafts()), ("hi", "mine \t", []))
                self.t("kill-window", "-t", win)

    def test_codexlook_on_real_codex_screens(self):
        helper = self.home / "helper.py"
        helper.write_text(Path(tar.REFRESH).read_text().split("python3 -I -c '", 1)[1].split("\n' \"$@\"", 1)[0])
        fx = Path(__file__).parent / "fixtures/codex-screens"
        cur = json.loads((fx / "cursors.json").read_text())
        def look(name, msg):
            (self.home / "look").write_text(",".join(cur[name].split(",")[:2]) + "\n" + (fx / f"{name}.ansi").read_text())
            (self.home / "msg").write_text(msg)
            r = subprocess.run([sys.executable, "-I", str(helper), "codexlook", str(self.home / "look"), str(self.home / "msg")],
                               capture_output=True, text=True)
            self.assertEqual(r.stderr, "")
            return r.returncode, r.stdout.split("\n")[1].split(" ", 1)[1]
        for name in ("177-normal", "177-multi"):
            with self.subTest(name):
                text = look(name, "x")[1]
                self.assertGreater(len(text), 3)
                self.assertEqual([look(name, m)[0] for m in (text, "more above it " + text, text + "\u2060", text + "x", text[1:])],
                                 [0, 0, 0, 1, 1])
        for name in ("177-atpopup", "177-slash"):
            self.assertEqual(look(name, look(name, "x")[1])[0], 4)
        self.assertEqual(look("177-empty", "x")[0], 1)

    def test_cut_short_the_draft_is_in_a_file_and_mack_is_told(self):
        win, _ = self.harness("codex")
        self.typed(win, NASTY)
        self.before_second_ctrl_g(f'echo 5 > "{self.home}/ctrl-g-delay"')
        p = subprocess.Popen(self.send_cmd(win, "hi"), env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.until("the second Ctrl+G", lambda: (self.home / "ctrl-g-delay").exists() or self.composer() == "hi")
        p.terminate()
        p.communicate(timeout=30)
        self.assertNotEqual(p.returncode, 0)
        [f] = self.drafts()
        self.assertRegex(f.name, r"^handed-codex-\d+-\d+\.txt$")
        self.assertEqual((f.read_bytes(), self.submitted()), (NASTY.encode(), ""))
        [toast] = self.toasts()
        self.assertIn(str(f), " ".join(toast))
        self.assertFalse((self.state / "lock").exists())

    def test_a_send_killed_outright_is_handed_over_by_the_next_sweep(self):
        d = self.state / "drafts"
        d.mkdir(parents=True)
        for n, age in (("send-100-1.draft", 600), ("send-100-1", 600), ("send-200-2.draft", 1)):
            (d / n).write_text("mine")
            os.utime(d / n, (time.time() - age,) * 2)
        self.sl("sweep")
        self.assertEqual([f.name for f in self.drafts()], ["handed-codex-100-1.txt", "send-200-2.draft"])
        [toast] = self.toasts()
        self.assertIn("handed-codex-100-1.txt", " ".join(toast))

    def test_a_ctrl_g_dropped_by_a_codex_just_resumed_is_pressed_again(self):
        """Codex 0.177.4 and 0.178.0 draw a resumed composer before they take a
        Ctrl+G; codex-limit's restart puts its draft back right then."""
        win, _ = self.harness("codex")
        (self.home / "ctrl-g-drop").write_text("2")
        f = self.home / "d.txt"
        f.write_text("mine  \n\t")
        cmd = self.send_cmd(win, "x")
        r = subprocess.run([*cmd[:3], "put", *cmd[4:6], str(f)], env=self.env, capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.assertEqual((self.composer(), self.ctrl_gs()), ("mine  \n\t", 2))

    def test_a_second_press_of_a_load_that_lands_late_opens_no_editor(self):
        win, _ = self.harness("codex")
        (self.home / "ctrl-g-delay").write_text("2")
        (self.home / "ctrl-g-again").write_text("1")
        f = self.home / "d.txt"
        f.write_text("mine")
        cmd = self.send_cmd(win, "x")
        r = subprocess.run([*cmd[:3], "put", *cmd[4:6], str(f)], env=self.env, capture_output=True, text=True, timeout=60)
        self.assertEqual((r.returncode, r.stdout, r.stderr, self.composer()), (0, "", "", "mine"))

    def test_codexpop_on_real_codex_screens(self):
        helper = self.home / "helper.py"
        code = Path(tar.REFRESH).read_text().split("python3 -I -c '", 1)[1].split("\n' \"$@\"", 1)[0]
        helper.write_text(code)
        fx = Path(__file__).parent / "fixtures/codex-screens"
        for name, popup in (("177-empty", 0), ("177-multi", 0), ("177-chip", 0), ("177-normal", 0),
                            ("177-atpopup", 1), ("177-slash", 1)):
            with self.subTest(name):
                r = subprocess.run([sys.executable, "-I", str(helper), "codexpop", str(fx / f"{name}.ansi")],
                                   capture_output=True, text=True)
                self.assertEqual((r.returncode != 0, r.stderr), (bool(popup), ""))


# (CodexDrafts' own tests run once, there.)
for _n in [n for n in dir(CodexDrafts) if n.startswith("test_")]:
    if _n not in CodexSend.__dict__:
        setattr(CodexSend, _n, None)
del _n


class CodexRefresh(SleepBase):
    """agent-refresh takes a codex too: outdated when its process started
    before the installed package was written (AGENT_REFRESH_CODEX_PKG) and
    the install it started on (state/agent-refresh/codex-installs, every
    install seen) was another version; then restarted as a codex sleep woken
    at once, on its own resume command."""

    def setUp(self):
        super().setUp()
        self.pkg = self.home / "codex-package.json"
        self.pkg.write_text('{\n  "name": "@openai/codex",\n  "version": "0.170.0",\n  "bin": {}\n}\n')
        self.old = int(time.time()) - 3600
        os.utime(self.pkg, (self.old,) * 2)
        self.env.update(AGENT_REFRESH_CODEX_PKG=str(self.pkg), AGENT_REFRESH_CODEX_INSTALL_AGE="0")
        self.installs = self.home / "state/agent-refresh/codex-installs"
        self.installs.parent.mkdir(parents=True, exist_ok=True)
        self.installs.write_text(f"{self.old} 0.170.0\n")

    def refresh(self, *args, rc=0):
        r = subprocess.run(["/bin/bash", str(tar.REFRESH), *args], env=self.env,
                           capture_output=True, text=True, timeout=150)
        self.assertEqual((r.returncode, r.stderr), (rc, ""), r.stdout)
        return r.stdout

    def installed_now(self, version="0.171.0"):
        time.sleep(1.5)                     # (lstart counts whole seconds)
        self.pkg.write_text(self.pkg.read_text().replace('"0.170.0"', f'"{version}"').replace('"0.171.0"', f'"{version}"'))

    def test_an_outdated_codex_restarts_on_its_own_session(self):
        win, sid = self.harness("codex")
        pid = self.fg(win)
        self.assertIn("skip: up to date (codex 0.170.0", self.refresh("once", win, "--dry-run"))
        self.installed_now()
        out = self.refresh("once", win, "--dry-run")
        self.assertIn("codex 0.170.0 → codex 0.171.0", out)
        self.assertIn("WOULD RESTART:", out)
        self.assertIn(f"command codex resume '{sid}'", out)
        self.assertTrue(alive(pid))
        out = self.refresh("once", win)
        self.assertIn(f"restarted {win}", out)
        self.assertFalse(alive(pid))
        self.assertNotIn(self.fg(win), (None, pid))
        self.assertEqual(self.argv2()[-1][2:], ["resume", sid])
        self.assertEqual((self.opt(win, "@agent_asleep"), self.rec_path(sid).exists(), self.viewer_pid(win)),
                         ("", False, None))
        self.assertEqual((self.opt(win, "@agent_state"), self.opt(win, "@agent_kind"), self.opt(win, "@agent_summary")),
                         ("idle", "codex", "proj/My codex"))
        # Now newer than the install: nothing to do. The run saw 0.171.0.
        self.opt(win, "@agent_since", f"{int(time.time()) - 3 * HOUR} idle")
        self.assertIn("skip: up to date", self.refresh("once", win, "--dry-run"))
        self.assertRegex(self.installs.read_text(), r"\d+ 0\.171\.0\n$")

    def test_a_reinstall_or_an_unknown_start_restarts_nothing(self):
        # Its install (0.170.0) written again, same version: up to date.
        win, _ = self.harness("codex")
        pid = self.fg(win)
        self.installed_now("0.170.0")
        self.assertIn("skip: up to date (codex 0.170.0, reinstalled since it started)",
                      self.refresh("once", win, "--dry-run"))
        # Started before any install this has seen: never a restart on a guess.
        self.installs.write_text(f"{int(time.time())} 0.169.0\n")
        self.installed_now()
        self.assertIn("skip: its codex version is unknown", self.refresh("once", win, "--dry-run"))
        self.refresh("once", win, rc=3)
        self.assertTrue(alive(pid))

    def test_a_codex_refresh_is_as_careful_as_claudes(self):
        # A draft (carried only past 8 h idle, CodexRefreshDrafts), idle under
        # 2 h, no installed package: refused, the codex left running.
        win, _ = self.harness("codex", env="FAKE_DRAFT=half-a-thought")
        young, _ = self.harness("codex", idle=60)
        self.installed_now()
        self.assertIn("unsent text in the agent's composer", self.refresh("once", win, "--dry-run"))
        pid = self.fg(win)
        self.assertIn("unsent text in the agent's composer", self.refresh("once", win, rc=3))
        self.assertTrue(alive(pid))
        self.assertEqual((self.opt(win, "@agent_asleep"), list(self.sdir.glob("*.json")) if self.sdir.exists() else []),
                         ("", []))
        self.assertIn("skip: idle under 2h", self.refresh("once", young, "--dry-run"))
        self.pkg.unlink()
        self.assertIn("skip: no installed codex package", self.refresh("once", win, "--dry-run"))
        # Claude Code tabs never depend on it.
        cw, _ = self.agent(version=tar.OLD)
        self.assertIn("WOULD RESTART:", self.refresh("once", cw, "--dry-run"))


class CodexRefreshDrafts(CodexRefresh):
    """A codex restart carries its draft as a Claude Code one does: only past
    8 h idle (DRAFT_IDLE), read and put back through codex-editor."""

    def setUp(self):
        super().setUp()
        shim = self.home / "bin" / "codex-editor"
        shutil.copy(EDITOR_SHIM, shim)
        shim.chmod(0o755)
        self.t("set-environment", "-g", "VISUAL", str(shim))

    def test_a_long_idle_codex_restarts_with_its_draft(self):
        draft = "keep\tme  \n  whole\t"
        young, _ = self.harness("codex", idle=3 * HOUR)
        win, sid = self.harness("codex", idle=9 * HOUR)
        src = self.home / "paste.txt"
        src.write_text(draft)
        for w in (young, win):
            self.t("load-buffer", "-b", "p", str(src))
            self.t("paste-buffer", "-p", "-d", "-b", "p", "-t", w)
        composer = self.home / "codex-composer"
        self.until("the paste", lambda: composer.exists() and composer.read_text() == draft)
        self.installed_now()
        self.assertIn("unsent text in the agent's composer", self.refresh("once", young, "--dry-run"))
        pid = self.fg(win)
        out = self.refresh("once", win, "--dry-run")
        self.assertIn("WOULD RESTART:", out)
        out = self.refresh("once", win)
        self.assertIn(f"restarted {win}", out)
        self.assertFalse(alive(pid))
        log = self.sdir / "log"
        self.until("the draft back", lambda: log.exists() and "its draft put back after its wake" in log.read_text(), secs=40)
        self.assertEqual(composer.read_text(), draft)
        self.assertFalse((self.home / "codex-submitted").exists())
        d = self.state / "drafts"
        self.assertEqual(sorted(d.iterdir()) if d.exists() else [], [])


class LooseEnds(SleepBase):
    def test_put_opts_never_writes_over_a_woken_tab(self):
        """The marker gone between a look and the writes (a woken agent's start
        unset it and restamped its clock): nothing is written. The race is
        played by the tmux on PATH, right before the guarded command runs."""
        win, sid, _ = self.asleep()
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        for o in ("@agent_state", "@agent_since", "@agent_summary"):
            self.opt(win, o, "")
        real = shutil.which("tmux", path="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin")
        self.exe(self.home / "bin/tmux", f"""#!/bin/sh
if [ "$1" = if-shell ] && [ -e "$HOME/race" ]; then
    rm -f "$HOME/race"
    {real} -f /dev/null set-option -uw -t "$4" @agent_asleep
    {real} -f /dev/null set-option -w -t "$4" @agent_since "fresh idle"
fi
exec {real} -f /dev/null "$@"
""")
        (self.home / "race").touch()
        self.sl("restore")
        self.assertFalse((self.home / "race").exists())        # the guarded command ran
        self.assertEqual((self.opt(win, "@agent_since"), self.opt(win, "@agent_state"), self.opt(win, "@agent_summary")),
                         ("fresh idle", "", ""))

    def test_put_opts_writes_the_options_as_they_were(self):
        # A label from $HOME starts with `~/`, which tmux's command parser
        # expands even in double quotes: five sleeping tabs were renamed
        # `/Users/…/class planning` (2026-12-16).
        for label in ("~/class planning", 'p/Costs on $HOME \\ ~/c; {d}'):
            win, _ = self.agent()
            self.opt(win, "@agent_summary", label)
            self.sl("sleep", win)
            self.until("the viewer", lambda: self.viewer_pid(win))
            self.assertEqual(self.opt(win, "@agent_summary"), label)

    def test_wake_says_it_is_under_way_before_the_lock(self):
        win, sid, _ = self.asleep()
        os.kill(self.viewer_pid(win), signal.SIGTERM)
        self.until("its prompt", lambda: self.at_prompt(win))
        holder = subprocess.Popen(["/bin/bash", "-c", "exec -a agent-refresh.sh sleep 60"])
        self.addCleanup(holder.wait)
        self.addCleanup(holder.kill)
        time.sleep(0.2)
        start = " ".join(subprocess.run(["ps", "-o", "lstart=", "-p", str(holder.pid)], capture_output=True, text=True,
                                        env={"LC_ALL": "C", "PATH": "/bin:/usr/bin"}).stdout.split())
        lock = self.home / "state/agent-refresh/lock"
        lock.mkdir(parents=True)
        (lock / "pid").write_text(f"{holder.pid}\n{start}\n")
        w = subprocess.Popen(["/bin/bash", str(SLEEP), "wake", win, "--wait"], env=self.env,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        self.addCleanup(w.kill)
        ready, _, _ = select.select([w.stdout], [], [], 10)
        self.assertTrue(ready, "no first line while the lock is held")
        self.assertTrue(w.stdout.readline().startswith(f"waking {win} "))
        self.assertIsNone(w.poll())                              # still waiting for the lock
        holder.kill()
        holder.wait()
        rest, err = w.communicate(timeout=90)
        self.assertEqual((w.returncode, err), (0, ""), rest)
        self.assertIn(f"{win} is awake", rest)


class RefreshLeavesItAlone(SleepBase):
    def test_refresh_check_does_not_touch_a_sleeping_window(self):
        win, sid, pid = self.asleep(version=OLD)     # outdated: a refresh candidate, were it awake
        vp = self.viewer_pid(win)
        self.assertIn("asleep", self.verdict_refresh(win))
        self.run_it("check")
        self.assertIn(f"{win} -: asleep", self.log())
        self.assertEqual((self.viewer_pid(win), len(self.viewers()), self.journals()), (vp, 1, []))
        self.assertRegex(self.opt(win, "@agent_asleep"), rf" {sid}$")
        self.assertTrue(self.rec_path(sid).exists())

    def verdict_refresh(self, win):
        r = subprocess.run(["/bin/bash", str(tar.REFRESH), "once", win, "--dry-run"], env=self.env,
                           capture_output=True, text=True, timeout=90)
        return r.stdout


if __name__ == "__main__":
    unittest.main()
