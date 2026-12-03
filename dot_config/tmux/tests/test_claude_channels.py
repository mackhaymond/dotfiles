"""claude-channels.sh: which `claude ARG...` command lines get tmux-mcp's
--channels flag (claude_channels_wanted), sourced the way its callers do:
from bash (the restore scripts) and from zsh (~/.zshrc's claude()/abby()).
Run with unittest or pytest.
"""
import os
from pathlib import Path
import re
import shutil
import subprocess
import unittest

SCRIPTS = Path(os.environ.get(
    "AGENT_TMUX_SCRIPTS",
    str(Path.home() / ".local/share/chezmoi/dot_config/tmux/scripts")))
LIB = SCRIPTS / "claude-channels.sh"

# Each case is an argv; the shell prints one verdict per case.
DRIVER = r'''
source "$1"; shift
printf '%s\n' "$CLAUDE_CHANNELS_ARG"
while [ "$#" -gt 0 ]; do
    n=$1; shift
    args=()
    i=0
    while [ "$i" -lt "$n" ]; do args+=("$1"); shift; i=$((i + 1)); done
    if claude_channels_wanted "${args[@]}"; then echo add; else echo pass; fi
done
'''

ADD = (
    [],
    ["-c"],
    ["--resume", "abc-123"],
    ["fix the login bug"],
    ["--debug", "mcp"],                       # --debug's optional filter, no subcommand
    ["-d", "mcp", "fix it"],
    ["--add-dir", "plugins", "update"],       # variadic: both are directories
    ["--model", "opus", "doctor the tests"],
    ["--model=opus"],
    ["--", "-p"],                             # after `--`: prompt text, never inspected
    ["--", "mcp"],
    ["--", "--channels=x"],
)
PASS = (
    ["-p"],
    ["-p", "hi"],
    ["--print=x"],
    ["--version"],
    ["-v"],
    ["-h"],
    ["--help"],
    ["mcp", "list"],
    ["plugin", "install", "x"],
    ["update"],
    ["--channels", "plugin:a@b"],
    ["--channels=x"],
    ["--model", "opus", "doctor"],            # a value, then the subcommand
    ["--add-dir", "/x", "--print"],
)
TRICKY_ADD = (
    ["--append-system-prompt", "-p"],         # -p is that flag's value
    ["--name", "--version"],
)


@unittest.skipUnless(LIB.exists(), "claude-channels.sh missing")
class ClaudeChannelsWanted(unittest.TestCase):
    def verdicts(self, shell, cases):
        argv = []
        for c in cases:
            argv += [str(len(c))] + list(c)
        if shell == "zsh":
            cmd = ["zsh", "-f", "-c", DRIVER, "zsh", str(LIB)] + argv
        else:
            cmd = ["bash", "-c", DRIVER, "bash", str(LIB)] + argv
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=20)
        self.assertEqual(r.returncode, 0, r.stderr)
        lines = r.stdout.splitlines()
        self.assertEqual(lines[0], "--channels=plugin:tmux-channel@tmux-mcp")
        return lines[1:]

    def check(self, shell):
        cases = ADD + TRICKY_ADD + PASS
        want = ["add"] * (len(ADD) + len(TRICKY_ADD)) + ["pass"] * len(PASS)
        got = self.verdicts(shell, cases)
        self.assertEqual(len(got), len(cases))
        for c, w, g in zip(cases, want, got):
            with self.subTest(shell=shell, argv=c):
                self.assertEqual(g, w)

    def test_bash(self):
        self.check("bash")

    @unittest.skipUnless(shutil.which("zsh"), "needs zsh")
    def test_zsh(self):
        self.check("zsh")

    def test_one_definition_of_the_flag(self):
        # agent-spawn reads it with this pattern (channels_arg).
        m = re.search(r"^CLAUDE_CHANNELS_ARG='([^'\n]*)'", LIB.read_text(), re.M)
        self.assertEqual(m.group(1), "--channels=plugin:tmux-channel@tmux-mcp")


if __name__ == "__main__":
    unittest.main()
