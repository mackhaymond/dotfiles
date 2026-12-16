"""Isolated transport/ownership regressions; never writes to a real tmux server."""
import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import shlex
import shutil
import sqlite3
import subprocess
import sys
from types import SimpleNamespace
import tempfile
import time
import unittest
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location('terminal_owner', Path(__file__).resolve().parents[1] / 'scripts/codex-terminal-owner.py')
owner = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(owner)


class OwnershipTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix='cx-owner-test-', dir='/tmp')
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.root_patch = patch.object(owner, 'ROOT', self.root / 'registry')
        self.root_patch.start()
        self.addCleanup(self.root_patch.stop)
        self.identity = dict(frontend_pid=42, frontend_start='Thu Oct 1 12:00:00 2026',
                             tty='ttys111', pane='%1', pane_pid=41, tmux_socket='/tmp/test-socket', token='owner-a')

    def test_pid_reuse_and_deleted_pane_are_rejected(self):
        proc = {k: self.identity[k] for k in ('frontend_pid', 'frontend_start', 'tty')}
        pane = dict(pane='%1', tty='ttys111', pane_pid=41)
        with patch.object(owner, 'process_identity', return_value=proc), patch.object(owner, 'pane_identity', return_value=pane):
            self.assertTrue(owner.valid(self.identity))
            self.assertFalse(owner.valid(dict(self.identity, frontend_start='different start')))
            self.assertFalse(owner.valid(dict(self.identity, pane_pid=99)))
        with patch.object(owner, 'process_identity', return_value=proc), patch.object(owner, 'pane_identity', return_value=None):
            self.assertFalse(owner.valid(self.identity))

    def test_same_pane_replacement_and_exit_cannot_erase_new_owner(self):
        with patch.object(owner, 'valid', return_value=True):
            a = owner.bind('thread-a', self.identity)
            b = owner.bind('thread-b', self.identity)
            self.assertNotEqual(a['binding_id'], b['binding_id'])
            self.assertEqual(owner.resolve('thread-a')['status'], 'unbound')
            newer = owner.bind('thread-b', dict(self.identity, token='owner-b', pane='%2'))
            owner.release('owner-a')
            self.assertEqual(owner.resolve('thread-b'), newer)

    def test_concurrent_same_cwd_threads_keep_distinct_panes(self):
        with patch.object(owner, 'valid', return_value=True):
            owner.bind('a', self.identity)
            owner.bind('b', dict(self.identity, pane='%2', token='owner-b'))
            self.assertEqual(owner.resolve('a')['pane'], '%1')
            self.assertEqual(owner.resolve('b')['pane'], '%2')

    def test_malformed_identity_is_unbound(self):
        self.assertEqual(owner.resolve('../oops')['status'], 'unbound')
        owner.ROOT.mkdir()
        (owner.ROOT / 'bindings.json').write_text('{')
        self.assertEqual(owner.resolve('okay')['status'], 'unbound')

    def test_direct_fallback_requires_user_thread_and_real_no_daemon_ancestor(self):
        with sqlite3.connect(self.root / 'state_5.sqlite') as db:
            db.execute('CREATE TABLE threads (id TEXT, thread_source TEXT, source TEXT, agent_path TEXT)')
            db.executemany('INSERT INTO threads VALUES (?,?,?,?)', [('root', 'user', 'vscode', None), ('child', 'agent', 'subagent', '/root/child')])
        with patch.dict(os.environ, CODEX_HOME=str(self.root)), patch.object(owner, 'run', return_value=SimpleNamespace(returncode=0, stdout='1 /x/codex --no-daemon')) as run, patch.object(owner, 'capture', return_value=self.identity):
            record = owner.direct_owner('root')
            self.assertEqual(record['session_id'], 'root')
            self.assertTrue(record['direct'])
            self.assertIsNone(owner.direct_owner('child'))
            self.assertEqual(run.call_count, 1)
        with patch.dict(os.environ, CODEX_HOME=str(self.root)), patch.object(owner, 'run', return_value=SimpleNamespace(returncode=0, stdout='1 /x/codex app-server --listen unix:// --managed-daemon')), patch.object(owner, 'capture') as capture:
            self.assertIsNone(owner.direct_owner('root'))
            capture.assert_not_called()

    def walk(self, tree, sid='root'):
        """direct_owner() from a hook whose parent is tree's first pid.

        tree maps pid -> 'PPID COMMAND' as `ps -o ppid=,command=` prints it.
        Returns (record, pid passed to capture or None).
        """
        with sqlite3.connect(self.root / 'state_5.sqlite') as db:
            db.execute('CREATE TABLE IF NOT EXISTS threads (id TEXT, thread_source TEXT, source TEXT, agent_path TEXT)')
            db.execute("INSERT INTO threads VALUES ('root', 'user', 'cli', NULL)")
        def ps(args):
            line = tree.get(int(args[2]))
            return SimpleNamespace(returncode=0 if line else 1, stdout=line or '')
        captured = []
        def capture(pid, sock, pane):
            captured.append((pid, sock, pane))
            return dict(self.identity, frontend_pid=pid)
        env = dict(CODEX_HOME=str(self.root), TMUX='/tmp/test-socket,1,0', TMUX_PANE='%1')
        with patch.dict(os.environ, env), patch.object(owner, 'run', side_effect=ps), \
             patch.object(owner.os, 'getppid', return_value=next(iter(tree))), \
             patch.object(owner, 'capture', side_effect=capture):
            record = owner.direct_owner(sid)
        return record, (captured[0][0] if captured else None)

    def test_real_direct_record_through_real_valid(self):
        # No patched capture()/valid(): only the ps and tmux transport is fake.
        with sqlite3.connect(self.root / 'state_5.sqlite') as db:
            db.execute('CREATE TABLE threads (id TEXT, thread_source TEXT, source TEXT, agent_path TEXT)')
            db.execute("INSERT INTO threads VALUES ('root', 'user', 'cli', NULL)")
        world = dict(start='Thu Oct  8 12:00:00 2026', tty='ttys042', pane_tty='/dev/ttys042', pane_pid=41,
                     alive=True)
        tree = {300: '200 /bin/sh -c bash agent-tab-indicator.sh running codex',
                200: '41 /opt/codex --no-daemon -c model_context_window=1', 41: '1 -zsh'}

        def fake_run(args, **kwargs):
            if args[:2] == ['ps', '-p'] and args[3:] == ['-o', 'ppid=,command=']:
                line = tree.get(int(args[2]))
                return SimpleNamespace(returncode=0 if line else 1, stdout=line or '')
            if args[:2] == ['ps', '-p'] and args[3:] == ['-o', 'lstart=,tty=']:
                ok = int(args[2]) == 200 and world['alive']
                return SimpleNamespace(returncode=0 if ok else 1,
                                       stdout=f"{world['start']} {world['tty']}" if ok else '')
            if args[:3] == ['tmux', '-S', '/tmp/test-socket'] and args[3:7] == ['display-message', '-p', '-t', '%1']:
                return SimpleNamespace(returncode=0, stdout=f"%1\t{world['pane_tty']}\t{world['pane_pid']}\t@3")
            return SimpleNamespace(returncode=1, stdout='')

        env = dict(CODEX_HOME=str(self.root), TMUX='/tmp/test-socket,1,0', TMUX_PANE='%1')
        real_realpath = owner.os.path.realpath
        with patch.dict(os.environ, env), patch.object(owner, 'run', side_effect=fake_run), \
                patch.object(owner.os, 'getppid', return_value=300), \
                patch.object(owner.os.path, 'realpath',
                             side_effect=lambda p: p if p == '/tmp/test-socket' else real_realpath(p)):
            record = owner.direct_owner('root')
            self.assertIsNotNone(record)
            self.assertEqual((record['frontend_pid'], record['tty'], record['pane_pid'], record['direct']),
                             (200, 'ttys042', 41, True))
            # The JSON round trip the indicator's env var takes.
            record = owner.json.loads(owner.json.dumps(record))
            token = record['token']
            self.assertTrue(owner.direct_valid('root', token, record))
            for change in (dict(start='Thu Oct  8 12:30:00 2026'),  # pid reused by a later process
                           dict(alive=False),                       # frontend exited
                           dict(tty='ttys043'),                     # process on another terminal
                           dict(pane_tty='/dev/ttys043'),           # pane now on another tty
                           dict(pane_pid=99)):                      # pane respawned
                with self.subTest(change=change):
                    saved = dict(world)
                    world.update(change)
                    self.assertFalse(owner.direct_valid('root', token, record))
                    world.clear()
                    world.update(saved)
            self.assertTrue(owner.direct_valid('root', token, record))

    def test_direct_record_vouches_only_for_its_own_live_frontend(self):
        # The tab indicator's detached title condenser cannot re-run the
        # ancestor walk, so it presents the record its hook resolved.
        record, _ = self.walk({300: '200 sh', 200: '1 /x/codex --no-daemon'})
        sid, token = record['session_id'], record['token']
        with patch.object(owner, 'valid', return_value=True) as live:
            self.assertTrue(owner.direct_valid(sid, token, record))
            live.assert_called_with(record)
            self.assertFalse(owner.direct_valid('other', token, record))
            self.assertFalse(owner.direct_valid(sid, 'other-token', record))
            # A record cannot claim a token its own identity does not hash to.
            for forged in (dict(record, frontend_pid=201), dict(record, frontend_start='later'),
                           dict(record, pane='%2'), dict(record, tmux_socket='/tmp/other')):
                self.assertFalse(owner.direct_valid(sid, token, forged))
            self.assertFalse(owner.direct_valid(sid, token, dict(record, direct=False)))
            self.assertFalse(owner.direct_valid(sid, token, {k: v for k, v in record.items() if k != 'direct'}))
            for garbage in (None, [], {}, dict(direct=True, session_id=sid, token=token)):
                self.assertFalse(owner.direct_valid(sid, token, garbage))
        # An exited or replaced frontend (valid() fails) never vouches.
        with patch.object(owner, 'valid', return_value=False):
            self.assertFalse(owner.direct_valid(sid, token, record))
        # CLI: `valid <sid> <token>` with the record on stdin, exit status only.
        for live, stdin, code in ((True, owner.json.dumps(record), 0), (False, owner.json.dumps(record), 1),
                                  (True, '{', 1)):
            with self.subTest(live=live, stdin=stdin[:5]), contextlib.ExitStack() as stack:
                stack.enter_context(patch.object(owner, 'valid', return_value=live))
                stack.enter_context(patch.object(owner.sys, 'argv', ['codex-terminal-owner', 'valid', sid, token]))
                stack.enter_context(patch.object(owner.sys, 'stdin', io.StringIO(stdin)))
                with self.assertRaises(SystemExit) as exited:
                    owner.main()
                self.assertEqual(exited.exception.code, code)

    def test_bare_bun_frontend_binds_its_native_child(self):
        # `codex` from ~/.bun/bin (no wrapper, no --no-daemon) with no daemon
        # running hosts its backend in-process: hook -> sh -> native codex ->
        # node launcher -> pane shell. The native child is the frontend pid.
        native = '/u/.bun/install/global/node_modules/@openai/codex-darwin-arm64/vendor/codex/codex'
        record, pid = self.walk({
            300: '200 /bin/sh -c bash agent-tab-indicator.sh heartbeat codex',
            200: f'100 {native}',
            100: '50 node /u/.bun/bin/codex',
            50: '1 -zsh',
        })
        self.assertEqual(pid, 200)
        self.assertEqual(record['frontend_pid'], 200)
        self.assertTrue(record['direct'])
        # The token formula is shared with resurrect-save-repair; keep it.
        expected = owner.hashlib.sha256(
            f"200:{self.identity['frontend_start']}:{self.identity['tmux_socket']}:%1".encode()).hexdigest()
        self.assertEqual(record['token'], expected)
        self.assertEqual(record['binding_id'], expected + ':root')
        for args in ('resume 019a-id', "fix don't break it", '-m gpt-5 -c a=b prompt', 'fork --last'):
            with self.subTest(args=args):
                self.assertEqual(self.walk({300: '200 sh', 200: f'1 {native} {args}'})[1], 200)

    def test_shared_daemon_and_app_servers_are_still_rejected(self):
        # A bare frontend attached to a running daemon: its hooks run under the
        # daemon, whose inherited TMUX_PANE names whoever started it.
        for daemon in ('/x/codex app-server --listen unix:// --managed-daemon',
                       '/x/codex app-server --listen unix:///tmp/codex-daemon-501/s',
                       '/x/codex app-server --listen=ws://127.0.0.1:4000',
                       '/x/codex --managed-daemon'):
            with self.subTest(daemon=daemon):
                # Even when that daemon is itself a child of a frontend.
                record, pid = self.walk({300: '200 sh -c hook', 200: f'100 {daemon}',
                                         100: '50 /x/codex --no-daemon', 50: '1 -zsh'})
                self.assertIsNone(record)
                self.assertIsNone(pid)
        # Non-frontend codex processes never claim a pane themselves.
        for helper in ('/x/codex exec prompt', '/x/codex app-server proxy', '/x/codex --remote unix:///s'):
            with self.subTest(helper=helper):
                self.assertEqual(self.walk({300: f'1 {helper}'}), (None, None))

    def test_private_stdio_helpers_are_walked_through_to_the_frontend(self):
        for helper in ('/x/codex app-server', '/x/codex app-server --listen stdio://', '/x/codex sandbox macos -- sh'):
            with self.subTest(helper=helper):
                self.assertEqual(self.walk({300: f'200 {helper}', 200: '100 /x/codex', 100: '1 -zsh'})[1], 200)

    def test_unclassified_nested_codex_never_binds_the_outer_pane(self):
        # A codex started inside a wrapper frontend's tool PTY whose argv can't
        # be read as a frontend (prompt starts with a subcommand word; a -c
        # value with spaces) must end the walk, not fall through to the outer
        # frontend's pane.
        outer = {150: '120 /bin/zsh -lc codex', 120: '100 /n/codex --no-daemon -c m=1',
                 100: '50 node /u/.bun/bin/codex --no-daemon', 50: '1 -zsh'}
        for inner in ('/n/codex review the diff please', '/n/codex -c instructions=do exec now',
                      '/n/codex app-server proxy', '/n/codex app-server daemon start',
                      '/n/codex exec -m gpt-5 task', '/n/codex --remote unix:///s'):
            with self.subTest(inner=inner):
                tree = {300: '200 /bin/sh -c hook', 200: f'150 {inner}', **outer}
                self.assertEqual(self.walk(tree), (None, None))

    def test_prompt_words_never_reclassify_a_frontend(self):
        # Only the leading options describe the process; the prompt after them
        # may mention daemons or subcommands.
        for args in ('--no-daemon -c m=1 why does --managed-daemon hang',
                     '--no-daemon explain app-server --listen unix://x',
                     '--no-daemon app-server is slow', '--no-daemon review my branch',
                     '--no-daemon -c m=1 exec this literally'):
            with self.subTest(wrapper=args):
                self.assertEqual(self.walk({300: '200 sh', 200: f'1 /n/codex {args}'})[1], 200)
        for args in ('fix --managed-daemon hang', 'explain app-server --listen unix://x',
                     'why is --no-daemon slow', '-m gpt-5 resume'):
            with self.subTest(bare=args):
                self.assertEqual(self.walk({300: '200 sh', 200: f'100 /n/codex {args}', 100: '1 -zsh'})[1], 200)
        # A bare prompt that starts with a subcommand word is unreadable: it
        # stays unbound rather than guess (the wrapper launch above binds).
        self.assertEqual(self.walk({300: '200 sh', 200: '100 /n/codex review my branch', 100: '1 -zsh'}),
                         (None, None))
        # Daemon flags count in the leading options / app-server argv only.
        for args in ('--managed-daemon', '-c a=b --managed-daemon', 'app-server --managed-daemon',
                     'app-server -c a=b --listen unix:///s', 'app-server --listen=ws://127.0.0.1:1'):
            with self.subTest(daemon=args):
                self.assertIsNone(owner.codex_role(args.split()))

    def test_agents_browser_never_gets_no_daemon(self):
        # `codex agents` browses the shared daemon and rejects --no-daemon.
        self.assertFalse(owner.interactive_args(['agents']))
        self.assertEqual(owner.local_session_args(['agents']), ['agents'])
        self.assertEqual(owner.local_session_args(['-c', 'a=b', 'agents']), ['-c', 'a=b', 'agents'])

    def test_wrapper_frontend_binding_is_unchanged(self):
        # ~/.local/bin/codex execs node with --no-daemon and max context; the
        # native child carries the same argv, whatever the prompt says.
        native = '/n/vendor/codex/codex --no-daemon -c model_context_window=872000'
        for args in ('', ' resume saved', ' exec this prompt literally', " don't"):
            with self.subTest(args=args):
                record, pid = self.walk({300: '200 /bin/sh -c hook', 200: f'100 {native}{args}',
                                         100: '50 node /u/.bun/bin/codex --no-daemon', 50: '1 -zsh'})
                self.assertEqual(pid, 200)
                self.assertEqual(record['session_id'], 'root')

    def test_thread_lookup_survives_idle_wal_database_without_shm(self):
        path = self.root / 'state_5.sqlite'
        with contextlib.closing(sqlite3.connect(path)) as db:
            db.execute('PRAGMA journal_mode=WAL')
            db.execute('CREATE TABLE threads (id TEXT, thread_source TEXT, source TEXT, agent_path TEXT)')
            db.execute("INSERT INTO threads VALUES ('root', 'user', 'cli', NULL)")
            db.commit()
        # Codex's SQLite removes -wal/-shm on a clean last close — the state an
        # idle Codex leaves. Apple's system SQLite keeps them (persistent WAL),
        # so remove them by hand; the close above already checkpointed.
        for suffix in ('-wal', '-shm'):
            (self.root / f'state_5.sqlite{suffix}').unlink(missing_ok=True)
        with self.assertRaises(sqlite3.OperationalError):
            sqlite3.connect(path.as_uri() + '?mode=ro', uri=True).execute('SELECT 1 FROM threads').fetchone()
        self.assertEqual(owner.thread_row(self.root, 'thread_source, source', 'root'), ('user', 'cli'))
        self.assertIsNone(owner.thread_row(self.root, 'thread_source', 'missing'))
        with patch.dict(os.environ, CODEX_HOME=str(self.root)), patch.object(owner, 'run', return_value=SimpleNamespace(returncode=0, stdout='1 /x/codex --no-daemon')), patch.object(owner, 'capture', return_value=self.identity):
            self.assertEqual(owner.direct_owner('root')['session_id'], 'root')

    def test_passthrough_subcommands_and_remote(self):
        for args in (['exec', 'prompt'], ['--remote=unix:///tmp/a'], ['-m', 'model', 'mcp', 'list'], ['--help']):
            self.assertFalse(owner.interactive_args(args), args)
        for args in ([], ['--no-daemon'], ['fork', '--no-daemon'], ['resume', 'id'], ['fork', 'id'], ['-c', 'a=b', 'prompt'], ['--', 'exec']):
            self.assertTrue(owner.interactive_args(args), args)

    def test_native_passthrough_flags_respect_option_positions(self):
        for args in (['resume', 'id', '--remote', 'unix:///tmp/server'],
                     ['prompt', '--help']):
            self.assertFalse(owner.interactive_args(args), args)
        for args in (['--', '-pwork'], ['--', '--profile=work'], ['--', '--remote=x'],
                     ['--', '--help'], ['-c', 'key=-pwork'], ['-c', '--profile=work'],
                     ['resume', '--', '-pwork'], ['-c', '--remote=x'],
                     ['-p', 'work'], ['--profile', 'work'], ['--profile=work'], ['-pwork'],
                     ['resume', 'id', '-p', 'work'], ['fork', '--profile=work']):
            self.assertTrue(owner.interactive_args(args), args)

    def test_local_launch_never_starts_shared_server(self):
        with patch.object(owner, 'real_codex', return_value='/native/codex'), \
             patch.object(owner.os, 'execv', side_effect=SystemExit) as execute, \
             patch.object(owner.subprocess, 'run') as start, \
             patch.object(owner, 'capture') as capture:
            for args in ([], ['prompt'], ['resume', 'saved'], ['fork', 'saved'],
                         ['-c', 'model_context_window=872000', 'resume', '--last']):
                with self.assertRaises(SystemExit):
                    owner.launch(args)
                execute.assert_called_with('/native/codex', ['/native/codex', '--no-daemon'] + args)
            for args in (['exec', 'prompt'], ['app-server', 'proxy'], ['--no-daemon'],
                         ['--no-daemon', 'resume', 'saved'], ['--help']):
                with self.assertRaises(SystemExit):
                    owner.launch(args)
                execute.assert_called_with('/native/codex', ['/native/codex'] + args)
            start.assert_not_called()
            capture.assert_not_called()

    def test_remote_is_disabled_without_mistaking_prompts_or_option_values(self):
        for args in (['--remote', 'unix:///server'], ['resume', 'saved', '--remote=unix:///server']):
            with self.assertRaisesRegex(SystemExit, 'servers are disabled'):
                owner.local_session_args(args)
        for args in (['--', '--remote=literal prompt'], ['-c', '--remote=literal'],
                     ['-m', '--no-daemon'], ['--', '--no-daemon']):
            self.assertEqual(owner.local_session_args(args), ['--no-daemon'] + args)


SID_A = '01a280b1-c6fa-78a2-bf61-c9c0ef8a2b13'
SID_B = '01a280b8-66f6-75c0-a393-90ee021c872b'


class ResumeRecordTests(unittest.TestCase):
    """A `codex resume <uuid>` has codex-session-track's record from its launch
    (Codex runs SessionStart at the first prompt only)."""

    def test_only_a_thread_named_by_its_uuid(self):
        for args, want in (
                (['resume', SID_A], SID_A),
                (['--no-daemon', '-c', 'model_context_window=1', 'resume', SID_A, 'a prompt'], SID_A),
                (['resume', '-m', 'gpt-6', '-c', 'a=b', SID_A], SID_A),
                (['resume', '--last'], None), (['resume', '--last', SID_A], None), (['resume'], None),
                (['resume', 'my-thread-name'], None), (['resume', '--all'], None), (['fork', SID_A], None),
                (['exec', 'resume', SID_A], None), ([SID_A], None), (['tell me to resume', SID_A], None),
                (['--', 'resume', SID_A], None), (['-m', 'resume', SID_A], None)):
            with self.subTest(args=args):
                self.assertEqual(owner.resumed_thread(args), want)

    def bed(self):
        """A home with the real scripts, a thread DB and a codex like npm's: a
        launcher that starts the native one (argv0 `codex`, deaf to stdin)."""
        t = tempfile.TemporaryDirectory(prefix='cx-resume-', dir='/tmp')
        self.addCleanup(t.cleanup)
        home = Path(os.path.realpath(t.name))
        src = Path(__file__).resolve().parents[3]
        for a, b in (('dot_local/bin/executable_codex-session-track', '.local/bin/codex-session-track'),
                     ('dot_local/bin/executable_codex-terminal-owner', '.local/bin/codex-terminal-owner'),
                     ('dot_config/tmux/scripts/codex-terminal-owner.py', '.config/tmux/scripts/codex-terminal-owner.py')):
            (home / b).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(src / a, home / b)
            (home / b).chmod(0o755)
        for d in ('.codex', 'path', 'native', 'proj', 'else'):
            (home / d).mkdir()
        subprocess.run(['cc', '-x', 'c', '-o', str(home / 'native/codex'), '-'],
                       input='#include <unistd.h>\nint main(void){for(;;)pause();}', text=True, check=True)
        (home / 'path/codex').write_text(f'#!/bin/sh\nsleep 0.5\n"{home}/native/codex" "$@"\n')
        (home / 'path/codex').chmod(0o755)
        with contextlib.closing(sqlite3.connect(home / '.codex/state_5.sqlite')) as db, db:
            db.execute('CREATE TABLE threads (id TEXT, thread_source TEXT, source TEXT, agent_path TEXT, rollout_path TEXT)')
            for sid, kind in ((SID_A, 'user'), (SID_B, 'agent')):
                (home / f'{sid}.jsonl').write_text('{}\n')
                db.execute('INSERT INTO threads VALUES (?,?,?,?,?)', (sid, kind, 'cli', None, str(home / f'{sid}.jsonl')))
        self.home, self.sock = home, home / 's'
        self.env = {k: v for k, v in os.environ.items()
                    if not k.startswith('TMUX') and k not in ('CODEX_HOME', 'XDG_RUNTIME_DIR', 'CODEX_TERMINAL_OWNER_DIR')}
        self.env.update(HOME=str(home), TMUX_ASSISTANT_RESURRECT_DIR=str(home / 'tmux-assistant-resurrect'),
                        PATH=f"{home}/path:{os.environ['PATH']}")
        self.addCleanup(lambda: subprocess.run(['tmux', '-S', str(self.sock), 'kill-server'], env=self.env, capture_output=True))
        self.tm('-f', '/dev/null', 'new-session', '-d', '-x', '80', '-y', '24', 'sleep 600')

    def tm(self, *a):
        return subprocess.run(['tmux', '-S', str(self.sock), *a], env=self.env, capture_output=True, text=True,
                              check=True).stdout.strip()

    def launch(self, *args):
        """-> (pane, the launcher's pid) of a window running the wrapper's launch."""
        line = ' '.join(shlex.quote(a) for a in
                        ['exec', sys.executable, str(self.home / '.config/tmux/scripts/codex-terminal-owner.py'), 'launch', *args])
        line = line.replace("'exec'", 'exec')
        pane, pid = self.tm('new-window', '-d', '-P', '-F', '#{pane_id} #{pane_pid}', '-c', str(self.home / 'proj'), line).split()
        return pane, int(pid)

    def record(self, secs=8.0):
        d = self.home / 'tmux-assistant-resurrect'
        end = time.time() + secs
        while time.time() < end:
            got = sorted(d.glob('codex-*.json')) if d.exists() else []
            if got:
                return got[0], json.loads(got[0].read_text())
            time.sleep(0.1)
        return None, None

    def native(self, launcher):
        out = subprocess.run(['pgrep', '-P', str(launcher), 'codex'], capture_output=True, text=True).stdout.split()
        return int(out[0]) if out else None

    def test_record_from_the_launch_and_the_hook_replaces_it(self):
        self.bed()
        pane, launcher = self.launch('-c', 'model_context_window=9', 'resume', '--cd', str(self.home / 'else'), SID_A)
        path, rec = self.record()
        pid = self.native(launcher)
        self.assertEqual(path.name, f'codex-{pid}.json')
        self.assertEqual(path.stat().st_mode & 0o777, 0o600)
        self.assertEqual({k: rec[k] for k in ('session_id', 'transcript_path', 'cwd', 'hook_event_name', 'source', 'tool', 'ppid')},
                         dict(session_id=SID_A, transcript_path=str(self.home / f'{SID_A}.jsonl'), cwd=str(self.home / 'else'),
                              hook_event_name='SessionStart', source='resume', tool='codex', ppid=pid))
        self.assertEqual((rec['env']['tmux_pane'], rec['env']['tmux_socket'], rec['registered']), (pane, str(self.sock), 'launch'))
        self.assertEqual(rec['owner_token'], owner.direct_token(dict(
            frontend_pid=pid, frontend_start=rec['frontend_start'], tmux_socket=str(self.sock), pane=pane)))
        # Nothing of the helper stays: not on the terminal, not under the codex.
        tty = self.tm('display', '-p', '-t', pane, '#{pane_tty}').removeprefix('/dev/')
        procs = subprocess.run(['ps', '-t', tty, '-o', 'command='], capture_output=True, text=True).stdout
        self.assertNotIn('codex-session-track', procs)
        # The launcher's second record for the same process never wins...
        path.write_text(json.dumps(dict(rec, session_id='newer')))
        env = dict(self.env, TMUX=f'{self.sock},0,0', TMUX_PANE=pane, CODEX_LAUNCHED_THREAD=SID_A)
        track = str(self.home / '.local/bin/codex-session-track')
        subprocess.run([track, 'launched', str(launcher)], env=env, timeout=30, check=True)
        self.assertEqual(json.loads(path.read_text())['session_id'], 'newer')
        # ...one left by a dead codex of that pid does not stand in the way...
        path.write_text(json.dumps(dict(rec, session_id='stale', frontend_start='Mon Jan 5 01:02:03 2026')))
        subprocess.run([track, 'launched', str(launcher)], env=env, timeout=30, check=True)
        self.assertEqual(json.loads(path.read_text())['session_id'], SID_A)
        # ...and the real SessionStart takes it over, mark and all.
        with patch.dict(os.environ, {**env, 'HOME': str(self.home)}):
            track_mod = load_track()
            bound = dict(rec, status='bound', frontend_pid=pid, pane=pane, tmux_socket=str(self.sock), token='t', binding_id='b')
            payload = dict(session_id=SID_A, cwd='/real', hook_event_name='SessionStart', model='m')
            with patch.object(track_mod, 'owner_says', return_value=bound), patch.object(sys, 'argv', ['x']), \
                    patch.object(sys, 'stdin', io.StringIO(json.dumps(payload))):
                track_mod.main()
        after = json.loads(path.read_text())
        self.assertEqual((after['cwd'], after['model'], after['transcript_path']), ('/real', 'm', rec['transcript_path']))
        self.assertNotIn('registered', after)

    def test_no_record_for_a_picker_a_fork_or_a_thread_that_is_not_his(self):
        self.bed()
        (self.home / 'gone').mkdir()
        for args in (['resume'], ['resume', '--last'], ['fork', SID_A], ['resume', SID_B],
                     ['resume', '01a280b1-0000-7000-8000-000000000000'], ['say hi']):
            self.launch(*args)
        self.assertEqual(self.record(secs=3), (None, None))

    def test_the_thread_on_screen_is_the_newest_started_resumed_or_forked(self):
        with tempfile.TemporaryDirectory(prefix='cx-log-', dir='/tmp') as t, patch.dict(os.environ, CODEX_HOME=t):
            self.assertEqual(owner.screen_thread(42), '')   # no log
            db = sqlite3.connect(Path(t) / 'logs_2.sqlite')
            self.addCleanup(db.close)
            db.execute('CREATE TABLE logs (id INTEGER PRIMARY KEY, ts INTEGER, process_uuid TEXT, thread_id TEXT, feedback_log_body TEXT)')

            def says(want, body, column=None, pid=42, age=0):
                with db:
                    db.execute('INSERT INTO logs (ts, process_uuid, thread_id, feedback_log_body) VALUES (?,?,?,?)',
                               (int(time.time()) - age, f'pid:{pid}:a', column, body))
                self.assertEqual(owner.screen_thread('42'), want, body)

            # (rows as 0.177.4 writes them: thread_id NULL in most)
            req = lambda kind, rid: (f'app_server.request{{otel.kind="server" otel.name="thread/{kind}" rpc.system="jsonrpc" '
                                     f'rpc.method="thread/{kind}" rpc.transport="in-process" rpc.request_id={rid} '
                                     'app_server.client_name="codex-tui"}')
            init = lambda sid: (':thread_spawn{otel.name="thread_spawn"}:session_init:startup_prewarm{otel.name="startup_prewarm" '
                                f'thread.id={sid} prewarm.input="base"}}')
            other = '01a280b1-1111-7000-8000-000000000000'
            says('', req('start', 'x') + init(other) + ': another process', pid=421)
            says('', f'session_loop{{thread_id={SID_B}}}:turn{{thread.id={SID_B}}}: a turn', SID_B)
            says('?', req('resume', 10) + ': /etc/codex/managed_config.toml not found')
            says(SID_A, req('resume', 10) + init(SID_A) + ': models cache')
            says(SID_A, req('resume', 10) + ':thread_spawn{}: loaded rules')
            # Being opened, its id not logged yet: not A any more.
            says('?', req('start', 17) + ': /etc/codex/managed_config.toml not found')
            # What somebody wrote is no id: a message, a quoted value.
            says('?', req('start', 17) + f': he said {{thread.id={other} }}')
            says('?', req('start', 17) + f':spawn{{title="x\\" {{thread.id={other} }}" n=1}}: hi')
            says('?', f'a turn: {req("start", 99)}{init(other)}: quoted in a prompt')
            says(SID_B, req('start', 17) + ':thread_spawn{}:session_init: Shell snapshot', SID_B)
            # The hidden thread that writes a title; a late row of an old request.
            says(SID_B, req('start', 'temporary-structured-1bd774b9') + init(other) + ': x')
            says(SID_B, req('resume', 10) + init(SID_A) + ': x')
            says(other, req('fork', 30) + init(other) + ': x')
            # A resume that failed names none for good: the one before it stays.
            # A nameless /new is never taken for a failed one.
            says('?', req('resume', 31) + ': opening', age=5)
            db.execute('UPDATE logs SET ts = ts - 60')
            says(other, req('resume', 31) + ': thread-store conflict: already has an active writer', age=60)
            says('?', req('start', 32) + ': x', age=600)
            self.assertEqual(owner.screen_thread(7), '')

    def test_the_log_of_an_idle_codex_is_read_without_its_shm(self):
        # (WAL, the last connection closed: a plain read-only open fails)
        with tempfile.TemporaryDirectory(prefix='cx log-', dir='/tmp') as t, patch.dict(os.environ, CODEX_HOME=t):
            path = Path(t) / 'logs_2.sqlite'
            db = sqlite3.connect(path)
            db.execute('PRAGMA journal_mode=WAL')
            db.execute('CREATE TABLE logs (id INTEGER PRIMARY KEY, ts INTEGER, process_uuid TEXT, thread_id TEXT, feedback_log_body TEXT)')
            db.execute('INSERT INTO logs (ts, process_uuid, thread_id, feedback_log_body) VALUES (1, ?, ?, ?)', (
                'pid:42:a', SID_A, 'app_server.request{rpc.method="thread/resume" rpc.request_id=3}:x: y'))
            db.commit()
            self.assertEqual(owner.screen_thread(42), SID_A)   # open elsewhere
            db.close()
            for x in ('shm', 'wal'):   # (Codex's own SQLite drops them; this one may keep them)
                Path(f'{path}-{x}').unlink(missing_ok=True)
            with self.assertRaises(sqlite3.OperationalError), contextlib.closing(sqlite3.connect(path.as_uri() + '?mode=ro', uri=True)) as ro:
                ro.execute('SELECT 1 FROM logs')
            self.assertEqual(owner.screen_thread(42), SID_A)

    def test_the_helper_knows_its_codex_by_the_raw_command_line(self):
        """(ps joins the arguments with blanks: one with a blank in it, or a
        prompt with an option in it, is no reason to wait.)"""
        mine = dict(frontend_pid=12)
        def found(command, sid=SID_A, user=True):
            table = f'   10     1 -zsh\n   11    10 node /x/bin/codex resume {SID_A}\n' + (f'   12    11 {command}\n' if command else '')
            with patch.object(owner, 'run', return_value=SimpleNamespace(stdout=table)), patch.object(owner, 'user_thread', return_value=user), \
                    patch.object(owner, 'frontend_record', return_value=mine):
                return owner.launched_owner(sid, 11)
        for rest in (f'resume {SID_A}', f'--no-daemon -C /a dir/with blanks resume {SID_A}', f'-c a="b c" resume {SID_A} a prompt',
                     f'resume --cd /x y {SID_A} tell me about --last'):
            with self.subTest(rest):
                self.assertEqual(found('/n/codex ' + rest), mine)
        for rest in ('', f'resume {SID_B}', f'fork {SID_A}', 'resume --last'):
            with self.subTest(rest):
                self.assertIs(found('/n/codex ' + rest), False)
        self.assertIsNone(found(''))                                   # not up yet
        self.assertIs(found(f'/n/codex resume {SID_A}', user=False), False)

    def test_the_helper_ends_at_once_for_a_thread_it_will_never_record(self):
        self.bed()
        pane, launcher = self.launch('resume', SID_A)
        path, _ = self.record()
        track = str(self.home / '.local/bin/codex-session-track')
        def run(sid):
            path.unlink(missing_ok=True)
            start = time.monotonic()
            subprocess.run([track, 'launched', str(launcher)], timeout=30, check=True,
                           env=dict(self.env, TMUX=f'{self.sock},0,0', TMUX_PANE=pane, CODEX_LAUNCHED_THREAD=sid))
            self.assertLess(time.monotonic() - start, 5)
            return path.exists()
        self.assertFalse(run(SID_B))                                   # an agent's thread
        with contextlib.closing(sqlite3.connect(self.home / '.codex/state_5.sqlite')) as db, db:
            db.execute("UPDATE threads SET thread_source='user'")
        self.assertFalse(run(SID_B))                                   # the codex there is on another one
        self.assertTrue(run(SID_A))
        (self.home / f'{SID_A}.jsonl').unlink()
        self.assertFalse(run(SID_A))                                   # its rollout is gone

    def test_a_record_the_hook_wrote_meanwhile_stays(self):
        with tempfile.TemporaryDirectory(prefix='cx-rec-', dir='/tmp') as t:
            path, rollout = Path(t) / 'codex-5.json', Path(t) / 'r.jsonl'
            rollout.write_text('{}')
            says = dict(status='bound', frontend_pid=5, pane='%1', tmux_socket='/s', frontend_start='x', token='t')
            track, mkstemp = load_track(), tempfile.mkstemp
            def its_hook_is_first(**k):
                path.write_text('{"session_id": "hook"}')
                return mkstemp(**k)
            with patch.object(track, 'owner_says', return_value=says), patch.object(track, 'rollout_path', return_value=str(rollout)), \
                    patch.object(track, 'state_dir', return_value=t), patch.object(track.tempfile, 'mkstemp', its_hook_is_first), \
                    patch.dict(os.environ, CODEX_LAUNCHED_THREAD=SID_A):
                track.launched(os.getpid())
            self.assertEqual(json.loads(path.read_text())['session_id'], 'hook')
            self.assertEqual(sorted(p.name for p in Path(t).iterdir()), ['codex-5.json', 'r.jsonl'])

    def test_the_launch_never_waits_for_it_or_fails_by_it(self):
        real = {}
        with patch.object(owner.os, 'fork', side_effect=OSError('no more processes')), \
                patch.object(owner.os, 'access', return_value=True), \
                patch.dict(os.environ, TMUX='/x,0,0', TMUX_PANE='%1'), \
                patch.object(owner, 'real_codex', return_value='/x/codex'), \
                patch.object(owner.os, 'execv', side_effect=lambda p, a: real.update(argv=a)):
            owner.launch(['resume', SID_A])
        self.assertEqual(real['argv'], ['/x/codex', '--no-daemon', 'resume', SID_A])
        for gone in ('TMUX', 'TMUX_PANE'):                  # (outside tmux: no helper at all)
            with patch.object(owner.os, 'fork') as fork, patch.object(owner.os, 'access', return_value=True), \
                    patch.dict(os.environ, {'TMUX': '/x,0,0', 'TMUX_PANE': '%1', gone: ''}):
                owner.register_resume(['resume', SID_A])
                fork.assert_not_called()


def load_track():
    path = Path(__file__).resolve().parents[3] / 'dot_local/bin/executable_codex-session-track'
    loader = importlib.machinery.SourceFileLoader('codex_session_track', str(path))
    mod = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    loader.exec_module(mod)
    return mod


if __name__ == '__main__':
    unittest.main()
