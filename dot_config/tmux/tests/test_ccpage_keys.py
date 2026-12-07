"""The PDF pane's keys (tmux.conf.tmpl, "The PDF pane's keys"): ⌥K (ccpage
flip), ⌥U (ccpage toggle), ⌥I (into the viewer).

A PRIVATE tmux server (`-L ccpage-keys-<uuid>`, `-f /dev/null`, its own
TMUX_TMPDIR) sources ONLY that snippet, cut out of the template, with
@ccpage_bin, @ccpage_key_bin and @pdfpane_wez_bin pointed at stubs that log
their argv (each word followed by |). A
control-mode client presses the keys (`send-keys -K`, looked up in its key
table) in windows that each have one kind of pane:
  sh     nothing of ours: every chord goes on to the pane
  cc     a pane ccpage showed a page for (@ccpage_session): ⌥K/⌥U run ccpage
  agent  a Claude tab (@agent_kind claude) with no page yet: ccpage too
  wez    a native viewer (@pdfpane_wez): ⌥I runs `pdfpane-wez focus`
  fast   ccpage's native viewer (@pdfpane_owner names the pane): ⌥U flips
         @pdfpane_hidden and runs `pdfpane-wez toggle`, ⌥K runs ccpage-key
         with the pane option @ccpage_flip's words; no ccpage
  six    a sixel viewer split (pane option @pdfpane): ⌥I selects it
Each pane runs `cat -v`, so what reached it shows as ^[k / ^[u / ^[i.
Teardown kill-servers exactly that socket and removes the temp dir.
"""
import os
import re
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest
import uuid

HERE = Path(__file__).resolve().parents[1]
CONF = HERE / "tmux.conf.tmpl"
TMUX = shutil.which("tmux")


def snippet(home):
    # (the bind lines as they are once switched back on: `# DISABLED …: ` off)
    lines = [re.sub(r"^# DISABLED [^:]*: (bind -n )", r"\1", l) for l in CONF.read_text().splitlines()]
    out = [l for l in lines if l.startswith("set -g @pdfpane_wez_bin ")]
    start = next(i for i, l in enumerate(lines) if l.startswith("set -g @ccpage_bin "))
    end = next(i for i, l in enumerate(lines) if l.startswith("bind -n M-i "))
    out += lines[start:end + 1]
    return "\n".join(out).replace("{{ .chezmoi.homeDir }}", home) + "\n"


@unittest.skipUnless(TMUX, "tmux not installed")
class TestCcpageKeys(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp(prefix="ccpage-keys-")
        # (a short dir of its own: macOS's $TMPDIR is too long for a socket path)
        sockdir = tempfile.mkdtemp(prefix="cck-", dir="/tmp")
        self.addCleanup(shutil.rmtree, sockdir, True)
        self.sock = f"ccpage-keys-{uuid.uuid4().hex[:8]}"
        self.env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE")}
        self.env.update(TMUX_TMPDIR=sockdir, TERM="xterm-256color")
        self.log = os.path.join(self.tmp, "calls.log")
        for name in ("ccpage", "pdfpane-wez", "ccpage-key"):
            p = os.path.join(self.tmp, name)
            with open(p, "w") as f:
                f.write(f'#!/bin/sh\n{{ printf "%s|" {name} "$@"; echo; }} >> "{self.log}"\n')
            os.chmod(p, 0o755)
        conf = os.path.join(self.tmp, "snippet.conf")
        with open(conf, "w") as f:
            f.write(snippet(os.path.expanduser("~")))
        self.t("new-session", "-d", "-s", "k", "-x", "120", "-y", "40", "-n", "sh", "cat -v")
        self.t("source-file", conf)
        self.t("set", "-g", "@ccpage_bin", os.path.join(self.tmp, "ccpage"))
        self.t("set", "-g", "@pdfpane_wez_bin", os.path.join(self.tmp, "pdfpane-wez"))
        self.t("set", "-g", "@ccpage_key_bin", os.path.join(self.tmp, "ccpage-key"))
        for w in ("cc", "agent", "wez", "six", "fast"):
            self.t("new-window", "-d", "-t", "k:", "-n", w, "cat -v")
        self.t("set", "-p", "-t", "k:cc", "@ccpage_session", "sess-x")
        self.t("set", "-w", "-t", "k:agent", "@agent_kind", "claude")
        self.t("set", "-w", "-t", "k:wez", "@pdfpane_wez", "5")
        # ccpage's own native viewer, this pane's (pdfpane-attach's owner command)
        self.fast = self.t("display", "-p", "-t", "k:fast", "#{pane_id}")
        self.fwin = self.t("display", "-p", "-t", "k:fast", "#{window_id}")
        self.t("set", "-p", "-t", self.fast, "@ccpage_session", "sess-f")
        for o, v in (("@pdfpane_wez", "7"), ("@pdfpane_cols", "90"), ("@pdfpane_fifo", "/s/f.fifo"),
                     ("@pdfpane_owner", f"'/b in/pdfpane-attach' owner-event --pane {self.fast}")):
            self.t("set", "-w", "-t", self.fwin, o, v)
        self.viewer = self.t("split-window", "-d", "-h", "-t", "k:six", "-P", "-F", "#{pane_id}",
                             "cat -v")
        self.t("set", "-p", "-t", self.viewer, "@pdfpane", "1")
        self.client = subprocess.Popen([TMUX, "-L", self.sock, "-f", "/dev/null", "-C", "attach",
                                        "-t", "k"], stdin=subprocess.PIPE,
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                       env=self.env)
        self.name = self.wait(lambda: self.t("list-clients", "-F", "#{client_name}"))
        self.assertTrue(self.name, "control client never attached")

    def tearDown(self):
        self.client.kill()
        self.client.wait()
        subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", "kill-server"], env=self.env,
                       capture_output=True)
        shutil.rmtree(self.tmp, ignore_errors=True)

    def t(self, *args):
        r = subprocess.run([TMUX, "-L", self.sock, "-f", "/dev/null", *args], env=self.env,
                           capture_output=True, text=True, check=True)
        return r.stdout.strip()

    @staticmethod
    def wait(fn, timeout=5.0):
        end = time.time() + timeout
        while time.time() < end:
            v = fn()
            if v:
                return v
            time.sleep(0.05)
        return fn()

    def press(self, win, key):
        self.t("select-window", "-t", f"k:{win}")
        self.t("send-keys", "-K", "-c", self.name, key)

    def calls(self):
        try:
            with open(self.log) as f:
                return f.read().splitlines()
        except FileNotFoundError:
            return []

    def got(self, win):
        return self.t("capture-pane", "-p", "-t", f"k:{win}.0").replace("\n", "")

    def test_passes_through_where_not_ours(self):
        for key in ("M-k", "M-u", "M-i"):
            self.press("sh", key)
        self.assertEqual(self.wait(lambda: self.got("sh") == "^[k^[u^[i"), True, self.got("sh"))
        time.sleep(0.2)
        self.assertEqual(self.calls(), [])

    def test_flip_and_toggle_run_ccpage(self):
        cc = self.t("display", "-p", "-t", "k:cc", "#{pane_id}")
        agent = self.t("display", "-p", "-t", "k:agent", "#{pane_id}")
        for win in ("cc", "agent"):
            self.press(win, "M-k")
            self.press(win, "M-u")
        want = [f"ccpage|--pane|{cc}|flip|--key|M-k|--client|{self.name}|",
                f"ccpage|--pane|{cc}|toggle|--key|M-u|--client|{self.name}|",
                f"ccpage|--pane|{agent}|flip|--key|M-k|--client|{self.name}|",
                f"ccpage|--pane|{agent}|toggle|--key|M-u|--client|{self.name}|"]
        self.assertTrue(self.wait(lambda: len(self.calls()) == 4), self.calls())
        self.assertEqual(sorted(self.calls()), sorted(want))
        self.assertEqual((self.got("cc"), self.got("agent")), ("", ""))   # nothing swallowed twice
        # ⌥I there: no viewer in those windows, so it goes on
        self.press("cc", "M-i")
        self.assertTrue(self.wait(lambda: self.got("cc") == "^[i"), self.got("cc"))

    def test_ccpage_missing_passes_the_key(self):
        self.t("set", "-g", "@ccpage_bin", os.path.join(self.tmp, "nope"))
        self.press("cc", "M-k")
        self.assertTrue(self.wait(lambda: self.got("cc") == "^[k"), self.got("cc"))

    def test_enter_native_and_sixel(self):
        self.press("wez", "M-i")
        self.assertTrue(self.wait(lambda: self.calls()), "pdfpane-wez focus never ran")
        wz = self.t("display", "-p", "-t", "k:wez", "#{window_id}")
        # (a control client has no tty)
        self.assertEqual(self.calls(), [f"pdfpane-wez|focus||{wz}|5|0||"])
        self.press("six", "M-i")
        self.assertTrue(self.wait(lambda: self.t("display", "-p", "-t", "k:six", "#{pane_id}")
                                  == self.viewer))
        # ⌥K / ⌥U in a viewer window that isn't ccpage's go on to the pane
        self.press("wez", "M-k")
        self.assertTrue(self.wait(lambda: self.got("wez") == "^[k"), self.got("wez"))

    def test_fast_path_no_ccpage(self):
        """ccpage's native viewer: ⌥U hides / shows with pdfpane-wez toggle
        (the flag flipped in the server first), ⌥K is ccpage-key with
        @ccpage_flip's words as they are (a quote in a path survives)."""
        tog = lambda hid: f"pdfpane-wez|toggle||{self.fwin}|7|90|/s/f.fifo|0|{hid}|"
        self.press("fast", "M-u")
        self.assertTrue(self.wait(lambda: self.calls() == [tog("1")]), self.calls())
        self.assertEqual(self.t("show", "-wqv", "-t", self.fwin, "@pdfpane_hidden"), "1")
        self.press("fast", "M-u")
        self.assertTrue(self.wait(lambda: self.calls() == [tog("1"), tog("")]), self.calls())
        self.assertEqual(self.t("show", "-wqv", "-t", self.fwin, "@pdfpane_hidden"), "")
        # ⌥K before ccpage set @ccpage_flip: empty words (ccpage-key goes to ccpage)
        key = (f"ccpage-key|flip|{os.path.join(self.tmp, 'ccpage')}|{self.fast}|{self.name}||{self.fwin}"
               f"|7|90|/s/f.fifo|0||{os.path.join(self.tmp, 'pdfpane-wez')}|")
        self.press("fast", "M-k")
        self.assertTrue(self.wait(lambda: len(self.calls()) == 3), self.calls())
        self.assertEqual(self.calls()[2], key + "|1||1|")
        self.t("set", "-p", "-t", self.fast, "@ccpage_flip",
               "/c/doc.pdf 3 '/s/Mack'\\''s sheet.pdf' 2")
        self.press("fast", "M-k")
        self.assertTrue(self.wait(lambda: len(self.calls()) == 4), self.calls())
        self.assertEqual(self.calls()[3], key + "/c/doc.pdf|3|/s/Mack's sheet.pdf|2|")
        self.assertEqual(self.got("fast"), "")                # nothing reached the pane
        # hidden: ⌥I has no viewer to enter there, the chord goes on to the pane
        self.t("set", "-w", "-t", self.fwin, "@pdfpane_hidden", "1")
        self.press("fast", "M-i")
        self.assertTrue(self.wait(lambda: self.got("fast") == "^[i"), self.got("fast"))
        self.assertEqual(len(self.calls()), 4, self.calls())
        # nvim's :PdfPane in the window: never the fast path (nor its hide flag)
        self.t("set", "-w", "-t", self.fwin, "@pdfpane_nvim", "/tmp/nv.sock")
        self.press("fast", "M-u")
        self.assertTrue(self.wait(lambda: len(self.calls()) == 5), self.calls())
        self.assertEqual(self.calls()[4], f"ccpage|--pane|{self.fast}|toggle|--key|M-u|--client|{self.name}|")
        self.assertEqual(self.t("show", "-wqv", "-t", self.fwin, "@pdfpane_hidden"), "1")   # (untouched)
        self.press("fast", "M-i")                             # nvim's viewer: the stray flag ignored
        self.assertTrue(self.wait(lambda: len(self.calls()) == 6), self.calls())
        self.assertEqual(self.calls()[5], f"pdfpane-wez|focus||{self.fwin}|7|0||")
        self.t("set", "-wu", "-t", self.fwin, "@pdfpane_nvim")
        self.t("set", "-wu", "-t", self.fwin, "@pdfpane_hidden")
        # another pane's viewer in the window: not ours, ccpage decides
        self.t("set", "-w", "-t", self.fwin, "@pdfpane_owner", "'/b/pdfpane-attach' owner-event --pane %999")
        self.press("fast", "M-u")
        self.assertTrue(self.wait(lambda: len(self.calls()) == 7), self.calls())
        self.assertEqual(self.calls()[6], f"ccpage|--pane|{self.fast}|toggle|--key|M-u|--client|{self.name}|")

    def test_a_failing_command_leaves_no_mode(self):
        """ccpage, ccpage-key and pdfpane-wez exit 1 for "nothing to do";
        tmux shows a failed run-shell -b in view mode on the current pane,
        which then eats the keys typed after it. The bindings end in true."""
        for name in ("ccpage", "pdfpane-wez", "ccpage-key"):
            p = os.path.join(self.tmp, name)
            with open(p, "a") as f:
                f.write("echo failing; exit 1\n")
        for win, key in (("wez", "M-i"), ("cc", "M-k"), ("cc", "M-u"), ("fast", "M-k"), ("fast", "M-u")):
            n = len(self.calls())
            self.press(win, key)
            self.assertTrue(self.wait(lambda: len(self.calls()) > n), (win, key))
            time.sleep(0.3)                                   # (the job's end, its message)
            pane = f"k:{win}.0"
            self.assertEqual(self.t("display", "-p", "-t", pane, "#{pane_in_mode}"), "0", (win, key))
            self.t("send-keys", "-t", pane, "z")
            self.assertTrue(self.wait(lambda: self.got(win).endswith("z")), (win, key, self.got(win)))
            self.t("send-keys", "-t", pane, "C-l")


if __name__ == "__main__":
    unittest.main()
