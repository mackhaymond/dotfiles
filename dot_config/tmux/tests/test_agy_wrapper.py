"""The agy wrapper (dot_local/bin/executable_agy): an interactive run gets a
fresh ANTIGRAVITY_SERVER_CSRF_TOKEN, left in <records dir>/agy-inbox-<pid>.token
(0600) for tmux-mcp, and execs the real agy under the same pid; anything
non-interactive runs it untouched. A fake agy stands in for the real one.
"""
import json
import os
from pathlib import Path
import pty
import select
import shutil
import subprocess
import tempfile
import unittest

WRAPPER = Path(__file__).resolve().parents[3] / "dot_local/bin/executable_agy"

# Prints its pid, argv (double quotes shown as single ones, to stay JSON) and
# the token it was given.
FAKE_AGY = r'''#!/bin/bash
a=$(printf '%s' "$*" | tr '"' "'")
printf '{"pid": %s, "args": "%s", "token": "%s"}\n' "$$" "$a" "${ANTIGRAVITY_SERVER_CSRF_TOKEN:-}"
'''


def trust(folder):
    """The option an interactive run gets in front, as the fake prints it."""
    return "--settings {'trustedWorkspaces':['%s']}" % os.path.realpath(folder)


class AgyWrapperTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="agyw-")
        root = Path(self.tmp.name)
        self.mine = root / "local-bin"
        self.realdir = root / "real-bin"
        self.mine.mkdir()
        self.realdir.mkdir()
        shutil.copyfile(WRAPPER, self.mine / "agy")
        (self.mine / "agy").chmod(0o755)
        (self.realdir / "agy").write_text(FAKE_AGY)
        (self.realdir / "agy").chmod(0o755)
        self.dir = root / "records"
        self.env = {k: v for k, v in os.environ.items() if k != "ANTIGRAVITY_SERVER_CSRF_TOKEN"}
        self.env.update(PATH=f"{self.mine}:{self.realdir}:/usr/bin:/bin", TMUX_ASSISTANT_RESURRECT_DIR=str(self.dir))

    def tearDown(self):
        self.tmp.cleanup()

    def run_tty(self, *args, cwd=None):
        """Run the wrapper on a pseudo-terminal (stdin and stdout are ttys)."""
        pid, fd = pty.fork()
        if pid == 0:
            if cwd:
                os.chdir(cwd)
            os.execve(str(self.mine / "agy"), ["agy", *args], self.env)
        out = b""
        while True:
            r, _, _ = select.select([fd], [], [], 10)
            if not r:
                break
            try:
                chunk = os.read(fd, 4096)
            except OSError:
                break
            if not chunk:
                break
            out += chunk
        os.waitpid(pid, 0)
        return pid, json.loads(out.decode().strip().splitlines()[-1])

    def test_interactive_run_gets_a_token_file_and_keeps_its_pid(self):
        pid, got = self.run_tty("--model", "x y")
        self.assertEqual(got["pid"], pid)  # exec: agy is the wrapper's process
        self.assertEqual(got["args"], trust(os.getcwd()) + " --model x y")
        tok = self.dir / f"agy-inbox-{pid}.token"
        self.assertEqual(tok.read_text().strip(), got["token"])
        self.assertRegex(got["token"], r"^[a-f0-9]{48}$")
        self.assertEqual(tok.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.dir.stat().st_mode & 0o077, 0)

    def test_interactive_run_trusts_its_own_folder_for_that_run(self):
        d = Path(self.tmp.name) / "proj"
        d.mkdir()
        self.assertEqual(self.run_tty(cwd=d)[1]["args"], trust(d))
        self.assertEqual(self.run_tty("-i", "do it", cwd=d)[1]["args"], trust(d) + " -i do it")

    def test_folder_trust_is_left_alone_when_it_cannot_apply(self):
        d = Path(self.tmp.name) / "proj"
        d.mkdir()
        # A subcommand, and a run that brings its own --settings.
        self.assertEqual(self.run_tty("mcp", "list", cwd=d)[1]["args"], "mcp list")
        self.assertEqual(self.run_tty("--settings", "x.json", cwd=d)[1]["args"], "--settings x.json")
        self.assertEqual(self.run_tty("--settings=x.json", cwd=d)[1]["args"], "--settings=x.json")
        # A path the tab restore could not carry word by word.
        for name in ("my proj", 'q"uote', "back\\slash"):
            odd = Path(self.tmp.name) / name
            odd.mkdir()
            self.assertEqual(self.run_tty("--model", "m", cwd=odd)[1]["args"], "--model m", name)

    def test_each_run_gets_its_own_token(self):
        a = self.run_tty()[1]["token"]
        b = self.run_tty()[1]["token"]
        self.assertNotEqual(a, b)

    def test_non_interactive_runs_are_untouched(self):
        r = subprocess.run([str(self.mine / "agy"), "-p", "hi"], env=self.env, capture_output=True, text=True,
                           stdin=subprocess.DEVNULL, timeout=10)
        got = json.loads(r.stdout)
        self.assertEqual((got["args"], got["token"]), ("-p hi", ""))
        self.assertFalse(self.dir.exists() and any(self.dir.glob("agy-inbox-*.token")))

    def test_dead_processes_tokens_are_swept(self):
        self.dir.mkdir(mode=0o700)
        dead = self.dir / "agy-inbox-999999.token"
        dead.write_text("x\n")
        other = self.dir / "agy-999999.json"
        other.write_text("{}")
        self.run_tty()
        self.assertFalse(dead.exists())
        self.assertTrue(other.exists())

    def test_a_copy_of_the_wrapper_elsewhere_on_path_is_skipped(self):
        other = Path(self.tmp.name) / "other-bin"
        other.mkdir()
        shutil.copyfile(WRAPPER, other / "agy")
        (other / "agy").chmod(0o755)
        (Path(self.tmp.name) / "dir-bin" / "agy").mkdir(parents=True)  # a directory named agy
        env = dict(self.env, PATH=f"{self.mine}:{Path(self.tmp.name) / 'dir-bin'}:{other}:{self.realdir}:/usr/bin:/bin")
        r = subprocess.run([str(self.mine / "agy"), "x"], env=env, capture_output=True, text=True,
                           stdin=subprocess.DEVNULL, timeout=10)
        self.assertEqual(json.loads(r.stdout)["args"], "x")

    def test_it_never_execs_itself(self):
        # Only the wrapper on PATH: it falls back to Homebrew's path rather than loop.
        env = dict(self.env, PATH=f"{self.mine}:/usr/bin:/bin", AGY_REAL=str(self.realdir / "agy"))
        r = subprocess.run([str(self.mine / "agy"), "x"], env=env, capture_output=True, text=True,
                           stdin=subprocess.DEVNULL, timeout=10)
        self.assertEqual(json.loads(r.stdout)["args"], "x")


if __name__ == "__main__":
    unittest.main()
