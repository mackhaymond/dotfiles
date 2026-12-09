"""codexbar-usage-push.sh's lock: who may break it, and who may remove it.

Runs the push wrapper against an isolated HOME whose codexbar-usage-status.sh
is a fake that only logs each fetch. The wrapper prepends the system bin dirs
to PATH, so tmux there is the real binary: TMUX/TMUX_PANE are unset and
TMUX_TMPDIR points at an empty private dir, so its show-option/refresh-client
find no server and do nothing. PUSH_UNDER_TEST overrides the script path (to
run these tests against another revision of it).
"""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest

SCRIPTS = Path(__file__).resolve().parents[1] / 'scripts'
PUSH = Path(os.environ.get('PUSH_UNDER_TEST')
            or SCRIPTS / 'executable_codexbar-usage-push.sh')

FAKE_STATUS = '''#!/bin/bash
echo call >>"$HOME/fetches"
# FAKE_STEAL_PID: while this holder fetches, another process breaks the lock
# and takes it (its pid in the lock's pid file).
if [ -n "$FAKE_STEAL_PID" ]; then
  printf '%s\\n' "$FAKE_STEAL_PID" >"$HOME/.cache/codexbar-tmux/push.lock/pid"
  date +%s >"$HOME/.cache/codexbar-tmux/push.lock/started_at"
fi
exit 0
'''


def dead_pid():
    proc = subprocess.Popen(['true'])
    proc.wait()
    return proc.pid


class PushLockTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix='cbpush.'))
        self.addCleanup(shutil.rmtree, self.root, True)
        scripts = self.root / '.config/tmux/scripts'
        scripts.mkdir(parents=True)
        status = scripts / 'codexbar-usage-status.sh'
        status.write_text(FAKE_STATUS)
        status.chmod(0o700)
        self.cache = self.root / '.cache/codexbar-tmux'
        self.cache.mkdir(parents=True)
        self.lock = self.cache / 'push.lock'
        self.tmpdir = Path(tempfile.mkdtemp(prefix='cbt.', dir='/tmp'))
        self.addCleanup(shutil.rmtree, self.tmpdir, True)

    def run_push(self, **extra):
        env = {k: v for k, v in os.environ.items() if k not in ('TMUX', 'TMUX_PANE')}
        env.update(HOME=str(self.root), TMUX_TMPDIR=str(self.tmpdir), **extra)
        return subprocess.run(['/bin/bash', str(PUSH)], env=env, timeout=30,
                              capture_output=True, text=True)

    def fetches(self):
        f = self.root / 'fetches'
        return len(f.read_text().splitlines()) if f.exists() else 0

    def make_lock(self, pid=None, started_at=None):
        self.lock.mkdir()
        if pid is not None:
            (self.lock / 'pid').write_text(f'{pid}\n')
        if started_at is not None:
            (self.lock / 'started_at').write_text(f'{started_at}\n')

    def test_fresh_lock_without_started_at_is_live(self):
        # An acquirer between its mkdir and its writes: not a dead holder.
        self.make_lock()
        result = self.run_push()
        self.assertEqual(result.returncode, 0)
        self.assertEqual(self.fetches(), 0)
        self.assertTrue(self.lock.is_dir())
        self.assertTrue((self.cache / 'push.pending').exists())

    def test_old_lock_without_anything_recorded_is_broken(self):
        self.make_lock()
        old = time.time() - 30
        os.utime(self.lock, (old, old))
        self.assertEqual(self.run_push().returncode, 0)
        self.assertEqual(self.fetches(), 1)
        self.assertFalse(self.lock.exists())

    def test_lock_of_dead_pid_is_broken(self):
        self.make_lock(pid=dead_pid(), started_at=int(time.time()) - 10)
        self.assertEqual(self.run_push().returncode, 0)
        self.assertEqual(self.fetches(), 1)
        self.assertFalse(self.lock.exists())
        self.assertEqual(list(self.cache.glob('push.lock.stale.*')), [])

    def test_live_holder_past_lock_stale_is_kept(self):
        # A holder's two passes can each sleep MIN_GAP and fetch: past
        # LOCK_STALE while alive is not dead.
        holder = subprocess.Popen(['/bin/bash', '-c', 'sleep 30; :',
                                   'codexbar-usage-push.sh'])
        self.addCleanup(holder.wait)
        self.addCleanup(holder.kill)
        self.make_lock(pid=holder.pid, started_at=int(time.time()) - 300)
        self.assertEqual(self.run_push().returncode, 0)
        self.assertEqual(self.fetches(), 0)
        self.assertEqual((self.lock / 'pid').read_text().strip(), str(holder.pid))

    def holder(self):
        """A live process whose command line says codexbar-usage-push."""
        p = subprocess.Popen(['/bin/bash', '-c', 'sleep 30; :', 'codexbar-usage-push.sh'])
        self.addCleanup(p.wait)
        self.addCleanup(p.kill)
        return p

    def test_live_holder_past_lock_max_is_hung_and_broken(self):
        # A fetch stuck on codexbar or the Keychain must not block every push
        # for good: past LOCK_MAX (2 * (MIN_GAP + FETCH_MAX) = 360 s) the lock
        # is taken whatever the pid.
        holder = self.holder()
        self.make_lock(pid=holder.pid, started_at=int(time.time()) - 400)
        self.assertEqual(self.run_push().returncode, 0)
        self.assertEqual(self.fetches(), 1)
        self.assertFalse(self.lock.exists())
        self.assertIsNone(holder.poll())            # not signalled

    def test_a_lock_retaken_between_the_look_and_the_mv_goes_back(self):
        """Two breakers: A breaks the stale lock and takes it after B judged it
        stale but before B's mv. B must put A's live lock back and stand down.
        The script puts the system dirs first on PATH, so the seam is an `mv`
        FUNCTION from BASH_ENV: it replaces the lock once, then moves."""
        self.make_lock(pid=dead_pid(), started_at=int(time.time()) - 500)
        holder = self.holder()
        retake = self.root / 'retake'
        retake.write_text(f'{holder.pid}\n')
        bash_env = self.root / 'bash_env'
        bash_env.write_text(
            'mv() {\n'
            '  if [ "$1" = "$HOME/.cache/codexbar-tmux/push.lock" ] && [ -e "$HOME/retake" ]; then\n'
            '    rm -rf "$1"; mkdir "$1"; command mv "$HOME/retake" "$1/pid"\n'
            '    date +%s >"$1/started_at"\n'
            '  fi\n'
            '  command mv "$@"\n'
            '}\n')
        self.assertEqual(self.run_push(BASH_ENV=str(bash_env)).returncode, 0)
        self.assertFalse(retake.exists())           # the seam did fire
        self.assertEqual(self.fetches(), 0)
        self.assertEqual((self.lock / 'pid').read_text().strip(), str(holder.pid))
        self.assertEqual(list(self.cache.glob('push.lock.stale.*')), [])
        self.assertTrue((self.cache / 'push.pending').exists())

    def test_exit_keeps_a_lock_another_pid_took(self):
        thief = os.getpid()
        self.assertEqual(self.run_push(FAKE_STEAL_PID=str(thief)).returncode, 0)
        self.assertEqual(self.fetches(), 1)
        self.assertTrue(self.lock.is_dir())
        self.assertEqual((self.lock / 'pid').read_text().strip(), str(thief))

    def test_exit_removes_own_lock(self):
        self.assertEqual(self.run_push().returncode, 0)
        self.assertEqual(self.fetches(), 1)
        self.assertFalse(self.lock.exists())


if __name__ == '__main__':
    unittest.main()
