"""The typing paths (agent-refresh.sh's type_line: sleep and wake, and
codex-limit's type_resume: a limit restart) from a caller with no
controlling terminal, as the sleep sweep, the refresh tick and codex-limit
run (launchd, tmux run-shell, hooks).

The trap this pins: a pytest started as a background job of a shell without
job control (`( cmd & )`) has SIGINT and SIGQUIT ignored and SIGINT blocked;
both survive exec, and tmux hands its startup mask to every pane, so in the
test servers a C-c was never delivered to the pane shell, and a codex's
`stty sane` then C-c never got a fresh prompt to type at ("its line was not
typed"). conftest.py puts them back to their defaults (Mack's server has
them so); this runs the inner tests in exactly that detached state."""
import os
import signal
import subprocess
import sys
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent

INNER = [
    "test_agent_sleep.py::Harnesses::test_codex_sleeps_and_wakes",
    "test_agent_sleep.py::CodexDrafts::test_a_codex_that_leaves_its_terminal_raw_still_sleeps",
    "test_codex_pool.py::RestartTests::test_restart_resumes_the_same_session_in_place",
]


def detached():
    """The child: its own session (no controlling terminal), SIGINT and
    SIGQUIT ignored and SIGINT blocked, as `( cmd & )` leaves them."""
    os.setsid()
    signal.signal(signal.SIGINT, signal.SIG_IGN)
    signal.signal(signal.SIGQUIT, signal.SIG_IGN)
    signal.pthread_sigmask(signal.SIG_BLOCK, [signal.SIGINT])


class DetachedCaller(unittest.TestCase):
    def test_sleep_wake_and_limit_restart_type_from_a_detached_caller(self):
        env = {k: v for k, v in os.environ.items() if k not in ("TMUX", "TMUX_PANE", "PYTEST_XDIST_WORKER")}
        r = subprocess.run([sys.executable, "-m", "pytest", "-q", "-p", "no:cacheprovider", "-p", "no:xdist",
                            *[str(HERE / t) for t in INNER]],
                           cwd=str(HERE), env=env, stdin=subprocess.DEVNULL, capture_output=True, text=True,
                           timeout=300, preexec_fn=detached)
        self.assertEqual(r.returncode, 0, r.stdout[-3000:] + r.stderr[-2000:])
        self.assertIn("3 passed", r.stdout)


if __name__ == "__main__":
    unittest.main()
