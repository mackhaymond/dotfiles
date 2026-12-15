"""Behavioral hook tests: isolated HOME, tmux transport, and title condenser.

No real tmux server, model call, watcher, or GUI is used. Run with unittest.
"""
import hashlib
import json
import os
import signal
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest
import uuid

SOURCE = Path(os.environ.get("AGENT_INDICATOR_SOURCE", str(Path.home() / ".local/share/chezmoi/dot_config/tmux/scripts/executable_agent-tab-indicator.sh")))
TRACKER = Path(os.environ.get("CODEX_SESSION_TRACK_SOURCE", str(Path.home() / ".local/bin/codex-session-track")))

FAKE_TMUX = r'''#!/usr/bin/env python3
import fcntl,json,os,subprocess,sys
from pathlib import Path
p=Path(os.environ['FAKE_TMUX_STATE'])
a=sys.argv[1:]
sock=os.environ.get('TMUX','').split(',')[0]
if a[:1]==['-S']: sock=a[1]; a=a[2:]
if sock!='/fake/owned': sys.exit(91)
cmds=[[]]
for x in a: cmds.append([]) if x==';' else cmds[-1].append(x)  # tmux command lists
import re,shlex
def cond(fmt,w):
 # if-shell -F: #{==:a,b} / #{!=:a,b} over #{@opt} values (enough for the
 # compare-and-set claims the hooks write).
 v=re.sub(r'#\{(@[^}]*)\}',lambda m:w.get(m.group(1),''),fmt)
 m=re.fullmatch(r'#\{(==|!=):(.*),(.*)\}',v)
 if m: return (m.group(2)==m.group(3))==(m.group(1)=='==')
 m=re.fullmatch(r'#\{\?([^,]*),([^,]*),([^,]*)\}',v)
 if m: v=m.group(2) if m.group(1) not in ('','0') else m.group(3)
 return v not in ('','0')
with p.with_suffix('.lock').open('a') as lock:
 fcntl.flock(lock,fcntl.LOCK_EX)
 s=json.loads(p.read_text())
 q=[c for c in cmds if c]
 while q:
  a=q.pop(0)
  s['calls'].append(a)
  cmd=a[0]; target=a[a.index('-t')+1] if '-t' in a else ''
  if cmd=='if-shell' and '-F' in a:
   if cond(a[-2],s['windows'].get(target,{})):
    q[:0]=[shlex.split(c) for c in a[-1].split(' ; ')]
   continue
  if cmd=='display-message':
   fmt=a[-1]
   if target=='%42': print('@7' if fmt=='#{window_id}' else '/work/project')
   elif target=='@7' and fmt.startswith('x'):
    # A multi-field read (origin_read: "x<US>#{@agent_...}..."): rendered.
    import re
    w=s['windows'].get(target,{})
    print(re.sub(r'#\{([^}]*)\}',lambda m:w.get(m.group(1),'') if m.group(1).startswith('@') else '',fmt))
   elif target=='@7': print('0')
   else: sys.exit(1)
  elif cmd=='show-options': print(s['windows'].get(target,{}).get(a[-1],''))
  elif cmd=='set-option':
   if target not in s['windows']: sys.exit(1)
   key=next(x for x in a[1:] if x.startswith(('@agent_','@thread_')))
   if '-uw' in a: s['windows'][target].pop(key,None)
   else: s['windows'][target][key]=a[-1]
 # Atomic: tests read the state unlocked while detached workers write it.
 t=p.with_suffix('.tmp%d'%os.getpid()); t.write_text(json.dumps(s)); os.replace(t,p)
# Simulate only the title job, not the unrelated watcher watchdog request.
# The job is a tmux-server child: it does not descend from the Codex frontend.
if cmd=='run-shell' and ' condense ' in a[-1]:
 subprocess.Popen(['bash','-c',a[-1]], env={k:v for k,v in os.environ.items() if k!='FAKE_FRONTEND'},
                  cwd=str(p.parent), start_new_session=True,
                  stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
'''
FAKE_OWNER = r'''#!/usr/bin/env python3
import json,os,sys
from pathlib import Path
s=json.loads(Path(os.environ['FAKE_OWNER_STATE']).read_text())
if sys.argv[1]=='valid':
 # The real one re-derives the token from pid/start/socket/pane and checks
 # that process is still on the pane (test_codex_terminal_owner covers it).
 sid,token=sys.argv[2:4]
 r=json.loads(sys.stdin.read())
 with open(os.environ['FAKE_OWNER_STATE']+'.valid','a') as f: f.write(sid+'\n')
 sys.exit(0 if r.get('direct') is True and r.get('session_id')==sid and r.get('token')==token
          and f"{r.get('frontend_pid')}:{r.get('frontend_start')}" in s.get('_live',[]) else 1)
# Every resolve, by whom: a hook (in its frontend's tree) or a title worker.
with open(os.environ['FAKE_OWNER_STATE']+'.resolve','a') as f:
 f.write(sys.argv[-1]+(' hook' if os.environ.get('FAKE_FRONTEND') else ' worker')+'\n')
r=s.get(sys.argv[-1],{'status':'unbound'})
# direct_owner() walks up from the hook to its frontend: outside that process
# tree (FAKE_FRONTEND unset, e.g. a tmux run-shell job) it finds nothing.
if r.get('direct') and not os.environ.get('FAKE_FRONTEND'): r={'status':'unbound'}
print(json.dumps(r))
'''
FAKE_COPILOT = r'''#!/usr/bin/env python3
import os,time
from pathlib import Path
r=Path(os.environ['FAKE_CONDENSER'])
(r/'started').touch()
with (r/'calls').open('a') as f: f.write(str(os.getpid())+'\n')
while (r/'block').exists(): time.sleep(.02)
print('Condensed title')
(r/'finished').touch()
'''
# ai-exec as the condenser calls it (05f9616): the prompt on stdin, the answer
# into -o's file, exit 0 only when a leg answered. Only the copilot leg, and
# that is the fake above: the real ai-exec would go on to the real codex and
# claude CLIs (a model call, and a detached job writing into the test's temp
# dirs after cleanup).
FAKE_AI_EXEC = r'''#!/usr/bin/env python3
import subprocess,sys
a=sys.argv[1:]
out=a[a.index('-o')+1]
r=subprocess.run(['copilot'],stdin=sys.stdin,capture_output=True,text=True)
if r.returncode or not r.stdout.strip(): sys.exit(1)
open(out,'w').write(r.stdout)
'''
# The real ps and stat, logging their argv (one line per call) to
# $FAKE_FORK_LOG. ps's process-table listing (the nested_agent walk) can
# relabel comms: $FAKE_PS_COMM = "pid:comm,pid:comm".
FAKE_PS = r'''#!/usr/bin/env python3
import os,subprocess,sys
with open(os.environ['FAKE_FORK_LOG'],'a') as f: f.write('ps '+' '.join(sys.argv[1:])+'\n')
if sys.argv[1:]!=['-axo','pid=,ppid=,comm=']: os.execv('/bin/ps',['ps']+sys.argv[1:])
relabel=dict(x.split(':',1) for x in os.environ.get('FAKE_PS_COMM','').split(',') if x)
out=subprocess.run(['/bin/ps']+sys.argv[1:],capture_output=True,text=True).stdout
for line in out.splitlines():
 pid,ppid,comm=(line.split(None,2)+['',''])[:3]
 print(pid,ppid,relabel.get(pid,comm))
'''
FAKE_STAT = r'''#!/bin/sh
echo "stat $*" >> "$FAKE_FORK_LOG"
exec /usr/bin/stat "$@"
'''


# The PATH every harness subprocess gets: the fakes (self.bin), then links to
# just the real tools the hook and the fakes need (self.tools), then the
# system dirs. Never the user's PATH: a detached title worker that outlived a
# test once found /opt/homebrew/bin/copilot after cleanup deleted the fake,
# and ran it under the test's HOME (only missing auth stopped a real model
# call). bash: the hook wants bash 4+ (/bin/bash is 3.2); python3: the fakes'
# shebang and the condenser's flock; jq: every payload read.
SYSTEM_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"
REAL_TOOLS = {"bash": shutil.which("bash"), "jq": shutil.which("jq"), "python3": os.path.realpath(sys.executable)}


def reap(root):
    """Kill every process whose argv names `root` (detached title workers,
    fake copilots, their fake tmux calls): TERM, then KILL, until none."""
    me = os.getpid()
    for sig in (signal.SIGTERM, signal.SIGKILL, signal.SIGKILL):
        out = subprocess.run(["/bin/ps", "-axo", "pid=,command="], capture_output=True, text=True).stdout
        pids = [int(l.split(None, 1)[0]) for l in out.splitlines()
                if str(root) in l and int(l.split(None, 1)[0]) != me]
        if not pids:
            return
        for pid in pids:
            try:
                os.kill(pid, sig)
            except ProcessLookupError:
                pass
        deadline = time.monotonic() + 1
        while time.monotonic() < deadline:
            alive = []
            for pid in pids:
                try:
                    os.kill(pid, 0)
                    alive.append(pid)
                except ProcessLookupError:
                    pass
            if not alive:
                break
            time.sleep(.02)


class IndicatorIntegrationTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="codex-indicator-test-")
        self.root = Path(self.tmp.name)
        self.bin = self.root / ".local/bin"
        self.bin.mkdir(parents=True)
        self.tools = self.root / "tools"
        self.tools.mkdir()
        for name, real in REAL_TOOLS.items():
            if real:
                (self.tools / name).symlink_to(real)
        self.cond = self.root / "condenser"
        self.cond.mkdir()
        self.state = self.root / "tmux.json"
        self.state.write_text(json.dumps({"calls": [], "windows": {"@7": {}, "@99": {"@agent_state": "unrelated"}}}))
        self.owners = self.root / "owners.json"
        self.owners.write_text("{}")
        self.script = self.root / "agent-tab-indicator.sh"
        shutil.copyfile(SOURCE, self.script)
        shutil.copy(SOURCE.parent / "agent-core-lib.sh", self.root)
        for name, source in [("tmux", FAKE_TMUX), ("codex-terminal-owner", FAKE_OWNER), ("copilot", FAKE_COPILOT),
                             ("ai-exec", FAKE_AI_EXEC),
                             ("ps", FAKE_PS), ("stat", FAKE_STAT)]:
            path = self.bin / name
            path.write_text(source)
            path.chmod(0o755)
        self.forks = self.root / "forks.log"
        self.env = dict(os.environ, HOME=str(self.root), PATH=f"{self.bin}:{self.tools}:{SYSTEM_PATH}",
                        TMPDIR=str(self.root), TMUX="/fake/stale,12,0", TMUX_PANE="%999",
                        FAKE_TMUX_STATE=str(self.state), FAKE_OWNER_STATE=str(self.owners),
                        FAKE_CONDENSER=str(self.cond), AGENT_TAB_CONDENSE_MODEL="",
                        TMUX_ASSISTANT_RESURRECT_DIR=str(self.root / "tmux-assistant-resurrect"),
                        FAKE_FORK_LOG=str(self.forks),
                        # The fake condenser answers a fixed "Condensed title",
                        # in no input: grounding off (test_topic_drift tests it).
                        AGENT_TAB_GROUND="0",
                        FAKE_FRONTEND="1")  # hooks descend from their Codex frontend
        # CODEX_*: a run from inside a codex tool shell must not read as one
        # (A FOREIGN AGENT'S TOOL SHELL); the tests that want it set it.
        for key in ("AGENT_TAB_SOCKET", "AGENT_TAB_OWNER_SESSION", "AGENT_TAB_OWNER_TOKEN", "AGENT_TAB_OWNER_BINDING",
                    "AGENT_TAB_OWNER_RECORD", "AGENT_TAB_TITLE_BUDGET", "CODEX_THREAD_ID", "CODEX_SANDBOX",
                    "GROK_HOOK_EVENT", "CLAUDE_CONFIG_DIR"):
            self.env.pop(key, None)
        self.bind("aaaa")

    def tearDown(self):
        (self.cond / "block").unlink(missing_ok=True)
        # Detached workers are the fake tmux server's children, not ours: kill
        # them before the rmtree, which they would otherwise race ("Directory
        # not empty") and outlive.
        reap(self.root)
        self.tmp.cleanup()

    def bind(self, sid, token="frontend-token"):
        self.owners.write_text(json.dumps({sid: {"status": "bound", "session_id": sid,
            "tmux_socket": "/fake/owned", "pane": "%42", "token": token, "binding_id": "binding-"+sid,
            "frontend_pid": 123, "frontend_start": "test start"}}))

    def bind_direct(self, sid, token, pid, live=True):
        """A direct_owner() record: resolvable only from the frontend's own tree."""
        state = {sid: {"status": "bound", "session_id": sid, "tmux_socket": "/fake/owned", "pane": "%42",
                       "token": token, "binding_id": token + ":" + sid, "frontend_pid": pid,
                       "frontend_start": "test start", "tty": "ttys042", "pane_pid": 41,
                       "term": "tmux", "bound_at": 0, "direct": True},
                 "_live": [f"{pid}:test start"] if live else []}
        self.owners.write_text(json.dumps(state))

    def set_live(self, *pids):
        state = json.loads(self.owners.read_text())
        state["_live"] = [f"{pid}:test start" for pid in pids]
        self.owners.write_text(json.dumps(state))

    def summary_after(self, expected=None):
        deadline = time.monotonic() + 5
        while expected and self.window().get("@agent_summary") != expected and time.monotonic() < deadline:
            time.sleep(.02)
        if not expected:
            time.sleep(.3)
        return self.window().get("@agent_summary")

    def hook(self, mode, sid="aaaa", agent="codex", _env=None, **payload):
        data = dict(session_id=sid, cwd="/work/project", **payload)
        env = dict(self.env)
        if agent in ("claude", "opencode"): env.update(TMUX="/fake/owned,12,0", TMUX_PANE="%42")
        env.update(_env or {})
        result = subprocess.run(["bash", str(self.script), mode, agent], input=json.dumps(data),
                                text=True, capture_output=True, env=env, cwd=self.root, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        return self.window()

    def window(self):
        return json.loads(self.state.read_text())["windows"]["@7"]

    def wait_for(self, filename):
        deadline = time.monotonic() + 5
        while not (self.cond / filename).exists() and time.monotonic() < deadline:
            time.sleep(.02)
        self.assertTrue((self.cond / filename).exists(), filename)

    def test_lifecycle_uses_owner_socket_and_leaves_unrelated_window(self):
        self.assertEqual(self.hook("running")["@agent_state"], "running")
        self.assertEqual(self.hook("needs-approval")["@agent_state"], "needs-input")
        self.assertEqual(self.hook("heartbeat")["@agent_state"], "running")
        self.assertEqual(self.hook("done")["@agent_state"], "done")
        self.assertEqual(self.hook("heartbeat")["@agent_state"], "done")
        # (@thread_at, Mack's last prompt, belongs to the window: it stays.)
        self.assertEqual(set(self.hook("clear")), {"@agent_seen_at", "@thread_at"})
        state = json.loads(self.state.read_text())
        self.assertEqual(state["windows"]["@99"], {"@agent_state": "unrelated"})
        self.assertFalse(any("%999" in call for call in state["calls"]))

    def test_unbound_and_subagent_hooks_are_inert(self):
        self.hook("done")
        before = self.state.read_text()
        self.hook("heartbeat", agent_id="child")
        self.hook("running", sid="desktop")
        self.assertEqual(self.state.read_text(), before)

    def set_rollout(self, text):
        rp = self.root / "rollout.jsonl"
        rp.write_text(text)
        state = json.loads(self.state.read_text())
        state["windows"]["@7"]["@agent_rollout"] = str(rp)
        self.state.write_text(json.dumps(state))
        return rp

    # Real line shapes: a 0.171 task_started, and the failed task_complete of
    # rollout-2026-10-12T08-42-21-01a130c7… (server_overloaded).
    STARTED = ('{"timestamp":"2026-12-03T17:26:08.137Z","ordinal":5,"type":"event_msg",'
               '"payload":{"type":"task_started","turn_id":"t-1","started_at":1796318768}}\n')
    FAILED = ('{"timestamp":"2026-12-03T17:26:41.501Z","ordinal":9,"type":"event_msg","payload":{"type":"task_complete",'
              '"root_turn_id":"t-1","turn_id":"t-1","last_agent_message":null,"error":{"message":"Selected model is at '
              'capacity. Please try a different model.","codex_error_info":"server_overloaded"},"started_at":1,'
              '"completed_at":2,"duration_ms":951052}}\n')
    COMPLETE = ('{"timestamp":"2026-12-03T17:26:41.501Z","ordinal":9,"type":"event_msg",'
                '"payload":{"type":"task_complete","turn_id":"t-1","last_agent_message":"ok"}}\n')

    def test_stop_of_a_turn_that_ended_on_an_error_is_failed(self):
        self.hook("running")
        self.set_rollout(self.STARTED + self.FAILED)
        w = self.hook("done", turn_id="t-1", last_agent_message=None)
        self.assertEqual((w["@agent_state"], w["@agent_detail_kind"]), ("failed", "fail"))
        self.assertEqual(w["@agent_detail"], "Selected model is at capacity. Please try a different model.")
        self.assertRegex(w["@agent_turn_end"], r"^\d+ t-1 failed$")
        # Another turn's error is not this Stop's: a plain finish.
        self.hook("running")
        w = self.hook("done", turn_id="t-2", last_agent_message="All set.")
        self.assertEqual((w["@agent_state"], w["@agent_detail_kind"]), ("done", "done"))

    def test_tool_call_after_a_blocked_stop_rearms_running(self):
        # chezmoi-guard's Stop blocked: the indicator's own Stop already
        # wrote done, the rollout has no task_complete, and the turn's next
        # tool call (PostToolUse) puts the tab back to running.
        self.hook("running")
        self.set_rollout(self.STARTED)
        self.assertEqual(self.hook("done", turn_id="t-1", last_agent_message="ok")["@agent_state"], "done")
        w = self.hook("heartbeat")
        self.assertEqual(w["@agent_state"], "running")
        self.assertNotIn("@agent_turn_end", w)
        # A late tool event after a REAL Stop (task_complete written): stays.
        self.hook("done", turn_id="t-1", last_agent_message="ok")
        self.set_rollout(self.STARTED + self.COMPLETE)
        self.assertEqual(self.hook("heartbeat")["@agent_state"], "done")
        # A long turn: its task_started is beyond the 64 KB tail, no marker
        # in it at all - open (624 of 856 real turns wrote that much).
        big = ('{"timestamp":"2026-12-03T17:26:09.000Z","ordinal":7,"type":"response_item",'
               '"payload":{"type":"message","content":"%s"}}\n' % ("y" * 1000)) * 80
        self.set_rollout(self.STARTED + big)
        self.assertEqual(self.hook("heartbeat")["@agent_state"], "running")
        # A tail that is the file's start (session_meta) with no marker: no
        # turn to go on (never happens with a tool call, but stays put).
        self.hook("done", turn_id="t-1", last_agent_message="ok")
        self.set_rollout('{"timestamp":"2026-12-03T17:26:07.406Z","ordinal":0,"type":"session_meta","payload":{}}\n')
        self.assertEqual(self.hook("heartbeat")["@agent_state"], "done")

    def test_reconcile_preserves_newer_states(self):
        for mode, expected in [("running", "running"), ("needs-approval", "needs-input"), ("done", "done")]:
            self.hook(mode)
            self.assertEqual(self.hook("reconcile", hook_event_name="SessionStart")["@agent_state"], expected)

    def test_answering_waiting_prompt_rearms_running_after_focus(self):
        self.hook("needs-approval")
        result = subprocess.run(["bash", str(self.script), "clear-current", "@7"],
            input="", text=True, capture_output=True, timeout=5,
            env=dict(self.env, TMUX="/fake/owned,12,0"))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.window()["@agent_state"], "idle")
        self.assertIn("@agent_pending", self.window())
        self.assertEqual(self.hook("heartbeat")["@agent_state"], "running")
        self.assertNotIn("@agent_pending", self.window())

    def test_stale_reconcile_is_inert(self):
        self.hook("running")
        before = self.state.read_text()
        self.hook("reconcile", terminal_binding_id="replaced-binding")
        self.assertEqual(self.state.read_text(), before)

    def test_interrupt_stops_working_but_preserves_conversation(self):
        self.hook("running")
        state = json.loads(self.state.read_text())
        state["windows"]["@7"].update({"@agent_summary": "project/Current title",
            "@agent_rollout": "/work/rollout.jsonl", "@agent_pending": "123"})
        self.state.write_text(json.dumps(state))
        w = self.hook("interrupt", hook_event_name="Interrupt")
        self.assertEqual(w["@agent_state"], "idle")
        self.assertEqual(w["@agent_summary"], "project/Current title")
        self.assertEqual(w["@agent_rollout"], "/work/rollout.jsonl")
        self.assertNotIn("@agent_pending", w)

    def test_switching_thread_resets_condensed_title_and_rejects_old_hooks(self):
        self.hook("running")
        state = json.loads(self.state.read_text())
        state["windows"]["@7"].update({"@agent_summary": "project/Old title", "@agent_summary_cond": "1"})
        self.state.write_text(json.dumps(state))
        self.bind("bbbb")
        w = self.hook("idle", sid="bbbb", source="startup")
        self.assertEqual(w["@agent_summary"], "project/New Session")
        self.assertNotIn("@agent_summary_cond", w)
        before = self.state.read_text()
        self.hook("clear", sid="aaaa")
        self.assertEqual(self.state.read_text(), before)

    def test_delayed_codex_summary_cannot_overwrite_new_thread(self):
        (self.cond / "block").touch()
        self.hook("running", prompt="Explain old conversation")
        self.wait_for("started")
        self.bind("bbbb")
        self.hook("idle", sid="bbbb", source="startup")
        (self.cond / "block").unlink()
        self.wait_for("finished")
        time.sleep(.25)
        self.assertEqual(self.window()["@agent_summary"], "project/New Session")

    def test_delayed_codex_summary_cannot_overwrite_claude(self):
        (self.cond / "block").touch()
        self.hook("running", prompt="Explain old conversation")
        self.wait_for("started")
        self.hook("idle", agent="claude", sid="cccc", source="startup")
        (self.cond / "block").unlink()
        self.wait_for("finished")
        time.sleep(.25)
        self.assertEqual(self.window()["@agent_summary"], "project/New Session")

    def test_claude_in_codex_tool_shell_leaves_codex_tab_alone(self):
        # Codex's shell tool runs `claude -p`: that claude's hooks inherit
        # codex's TMUX_PANE (A FOREIGN AGENT'S TOOL SHELL). Its SessionStart
        # repainted codex's tab as an idle claude and dropped the owner
        # binding; its SessionEnd wiped the window.
        self.hook("running", prompt="Codex task")
        self.wait_for("finished")          # its title worker is done painting:
        # the paint lands after the condenser's marker, and under load
        # (pytest -n) later than any fixed sleep, so wait for it.
        self.summary_after("project/Condensed title")
        time.sleep(.3)
        before = self.window()
        self.assertEqual((before["@agent_state"], before["@agent_kind"]), ("running", "codex"))
        for marker in ({"CODEX_THREAD_ID": "019a-thread"}, {"CODEX_SANDBOX": "seatbelt"}):
            for agent in ("claude", "opencode"):
                for mode, extra in [("idle", {"source": "startup"}), ("running", {"prompt": "child"}),
                                    ("heartbeat", {}), ("done", {}), ("clear", {"reason": "other"})]:
                    self.hook(mode, sid="cccc", agent=agent, _env=marker, **extra)
                    self.assertEqual(self.window(), before, (marker, agent, mode))
        # ...and without the marker, the same claude hook still paints.
        self.assertEqual(self.hook("idle", sid="cccc", agent="claude", source="startup")["@agent_kind"], "claude")

    def nested_ps(self):
        """FAKE_PS_COMM making this test process a claude whose ancestor two
        levels up is another agent: agent -> shell -> agent above the hook."""
        parent = os.getppid()
        grand = subprocess.run(["/bin/ps", "-o", "ppid=", "-p", str(parent)],
                               capture_output=True, text=True).stdout.strip()
        if not grand.isdigit() or int(grand) <= 1:
            self.skipTest("this test runner has no grandparent process to relabel")
        return f"{os.getpid()}:2.1.308,{parent}:zsh,{grand}:claude"

    def test_claude_in_claude_tool_shell_is_inert(self):
        # A `claude -p` run from another Claude's Bash tool carries no codex
        # marker; the process tree says it (nested_agent).
        w = self.hook("idle", agent="claude", source="startup")
        self.assertEqual(w["@agent_state"], "idle")
        before = self.window()
        nested = {"FAKE_PS_COMM": self.nested_ps()}
        for mode, extra in [("idle", {"source": "startup"}), ("running", {"prompt": "child task"}),
                            ("needs-approval", {}), ("done", {}), ("clear", {"reason": "other"})]:
            self.hook(mode, sid="cccc", agent="claude", _env=nested, **extra)
            self.assertEqual(self.window(), before, mode)
        # A claude whose direct parent is an agent (no shell between) is not
        # a nesting, and neither is one agent alone.
        direct = {"FAKE_PS_COMM": f"{os.getpid()}:claude,{os.getppid()}:claude"}
        self.assertEqual(self.hook("running", agent="claude", _env=direct, prompt="go")["@agent_state"], "running")

    def test_noop_heartbeat_resolves_the_owner_once(self):
        # Codex blocks on every PostToolUse hook, and each owner resolve is a
        # python + ps + tmux (~150 ms): one per hook event, not three.
        log = Path(str(self.owners) + ".resolve")
        def hook_resolves():
            return [l for l in log.read_text().splitlines() if l.endswith(" hook")]
        self.hook("running")
        log.unlink()
        self.assertEqual(self.hook("heartbeat")["@agent_state"], "running")
        self.assertEqual(hook_resolves(), ["aaaa hook"])
        self.hook("needs-approval")
        log.unlink()
        self.assertEqual(self.hook("heartbeat")["@agent_state"], "running")   # a write: owns_window asks
        self.assertEqual(hook_resolves(), ["aaaa hook"])

    def test_healthy_watcher_costs_a_hook_no_forks(self):
        # NO FORKS WHEN HEALTHY: a watcher that has restamped its pidfile since
        # a mark written under 30 s ago is alive, ours and turning.
        fake = self.root / "agent-tab-watcher.sh"
        fake.write_text("sleep 60\n")
        proc = subprocess.Popen(["bash", str(fake)], start_new_session=True)
        self.addCleanup(proc.kill)
        uid = os.getuid()
        pidfile = self.root / f"agent-tab-watcher.{uid}.pid"
        mark = self.root / f"agent-tab-watcher.{uid}.hookseen"
        pidfile.write_text(f"{proc.pid}\n")
        def watcher_spawns():
            calls = json.loads(self.state.read_text())["calls"]
            return [c for c in calls if c[0] == "run-shell" and "agent-tab-watcher.sh" in c[-1]]
        def forks():
            return self.forks.read_text().splitlines() if self.forks.exists() else []
        # First hook: no mark yet - the slow path proves the beat, writes it.
        self.hook("running")
        self.assertTrue(mark.exists())
        self.assertTrue(any(f.startswith("stat ") for f in forks()))
        self.assertEqual(watcher_spawns(), [])
        # The watcher ticks; the next hook pays nothing for the check.
        t = time.time() + 1
        os.utime(pidfile, (t, t))
        self.forks.unlink()
        self.hook("heartbeat")
        self.assertEqual(forks(), [])
        self.assertEqual(watcher_spawns(), [])
        # A mark past 30 s proves nothing: the slow path runs again.
        mark.write_text(f"{int(time.time()) - 31}\n")
        os.utime(mark, (t - 2, t - 2))
        self.hook("heartbeat")
        self.assertTrue(any(f.startswith("stat ") for f in forks()))
        self.assertEqual(watcher_spawns(), [])
        # A wedged watcher (no beat for 30 s) is still caught.
        os.utime(pidfile, (t - 60, t - 60))
        mark.write_text(f"{int(time.time()) - 31}\n")
        self.hook("heartbeat")
        self.assertEqual(len(watcher_spawns()), 1)

    def test_delayed_summary_checks_registry_even_before_next_hook(self):
        (self.cond / "block").touch()
        self.hook("running", prompt="Explain old conversation")
        self.wait_for("started")
        previous = self.window()["@agent_summary"]
        # The protocol bridge selects another thread before its hook arrives.
        # Old tmux markers alone must not permit the late title update.
        self.bind("bbbb")
        (self.cond / "block").unlink()
        self.wait_for("finished")
        time.sleep(.25)
        self.assertEqual(self.window()["@agent_summary"], previous)

    def test_direct_binding_condensed_title_lands(self):
        # A --no-daemon frontend has no registry record: resolve finds it only
        # by walking up from the hook. The run-shell condenser is a tmux-server
        # child, so it used to resolve unbound and drop every condensed title,
        # leaving raw prompt text in the tab for the whole first turn.
        self.bind_direct("aaaa", "direct-token", 123)
        self.hook("running", prompt="Explain the direct binding regression please")
        self.assertEqual(self.window()["@agent_owner_token"], "direct-token")
        self.wait_for("finished")
        self.assertEqual(self.summary_after("project/Condensed title"), "project/Condensed title")
        self.assertEqual(self.window()["@agent_summary_cond"], "1")
        jobs = [a for a in json.loads(self.state.read_text())["calls"]
                if a[0] == "run-shell" and " condense " in a[-1]]
        self.assertIn("AGENT_TAB_OWNER_RECORD=", jobs[-1][-1])
        self.assertTrue(Path(str(self.owners) + ".valid").exists(), "condenser never proved ownership")

    def test_direct_condenser_rejected_once_its_frontend_exits(self):
        self.bind_direct("aaaa", "direct-token", 123)
        (self.cond / "block").touch()
        self.hook("running", prompt="Explain old conversation")
        self.wait_for("started")
        previous = self.window()["@agent_summary"]
        self.set_live()  # the frontend exited (or its pid now names another start)
        (self.cond / "block").unlink()
        self.wait_for("finished")
        self.assertEqual(self.summary_after(), previous)
        self.assertNotEqual(self.window().get("@agent_summary_cond"), "1")

    def test_direct_condenser_cannot_title_a_window_another_session_took(self):
        self.bind_direct("aaaa", "direct-token", 123)
        (self.cond / "block").touch()
        self.hook("running", prompt="Explain old conversation")
        self.wait_for("started")
        # A new frontend (and thread) takes the window while the old one, still
        # alive, has a condenser in flight.
        self.bind_direct("bbbb", "other-token", 456)
        self.set_live(123, 456)
        self.assertEqual(self.hook("idle", sid="bbbb", source="startup")["@agent_summary"], "project/New Session")
        (self.cond / "block").unlink()
        self.wait_for("finished")
        self.assertEqual(self.summary_after(), "project/New Session")
        self.assertEqual(self.window()["@agent_owner_token"], "other-token")

    def test_record_fallback_is_only_for_the_locked_condenser(self):
        # Every other mode that checks ownership, given the full owner
        # environment and a live frontend but an unbound resolve, stays inert
        # and never even asks `valid`. `opencode` is a whitelisted agent kind
        # (its plugin drives real tabs): these calls are inert because of the
        # unprovable owner binding alone, which owns_window refuses, ownership
        # marks included (test_opencode_indicator covers the unbound case).
        self.bind_direct("aaaa", "direct-token", 123)
        self.hook("running")
        self.assertEqual(self.hook("needs-approval")["@agent_state"], "needs-input")
        record = json.loads(self.owners.read_text())["aaaa"]
        env = dict(self.condenser_env(), AGENT_TAB_OWNER_TOKEN="direct-token",
                   AGENT_TAB_OWNER_BINDING="direct-token:aaaa", AGENT_TAB_OWNER_RECORD=json.dumps(record))
        env.pop("FAKE_FRONTEND")
        before = self.state.read_text()
        for argv in (["clear-current", "@7"], ["done", "opencode"], ["running", "opencode"]):
            with self.subTest(argv=argv):
                result = subprocess.run(["bash", str(self.script), *argv], input=json.dumps({"cwd": "/work/project"}),
                                        env=env, cwd=self.root, capture_output=True, text=True, timeout=8)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.window()["@agent_state"], "needs-input")
        self.assertFalse(Path(str(self.owners) + ".valid").exists())
        windows = lambda text: json.loads(text)["windows"]
        self.assertEqual(windows(self.state.read_text()), windows(before))
        # Control: the locked condenser with the same environment does write.
        self.claim("Locked condenser control")
        result = subprocess.run(["bash", str(self.script), "condense", "@7", "project", "Locked condenser control"],
                                env=env, cwd=self.root, capture_output=True, text=True, timeout=8)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.window()["@agent_summary"], "project/Condensed title")
        self.assertTrue(Path(str(self.owners) + ".valid").exists())

    def test_condenser_outside_the_frontend_tree_needs_a_record(self):
        # Hook-time code never takes the fallback: only the condenser, and only
        # with the record its own hook resolved.
        self.bind_direct("aaaa", "direct-token", 123)
        self.hook("running")
        env = dict(self.condenser_env(), AGENT_TAB_OWNER_TOKEN="direct-token",
                   AGENT_TAB_OWNER_BINDING="direct-token:aaaa")
        env.pop("FAKE_FRONTEND")
        self.claim("No record given")   # so only the missing record can stop it
        result = subprocess.run(["bash", str(self.script), "condense", "@7", "project", "No record given"],
                                env=env, cwd=self.root, capture_output=True, text=True, timeout=8)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotEqual(self.window().get("@agent_summary"), "project/Condensed title")

    def condenser_env(self):
        return dict(self.env, TMUX="/fake/owned,12,0", TMUX_PANE="%42",
                    AGENT_TAB_SOCKET="/fake/owned", AGENT_TAB_OWNER_SESSION="aaaa",
                    AGENT_TAB_OWNER_TOKEN="frontend-token", AGENT_TAB_OWNER_BINDING="binding-aaaa")

    def claim(self, raw):
        """What compose_summary does when it spawns a worker: the window's
        @agent_summary_key names this condense (a worker paints only then)."""
        state = json.loads(self.state.read_text())
        state["windows"]["@7"]["@agent_summary_key"] = hashlib.sha256(raw.encode()).hexdigest()[:16]
        self.state.write_text(json.dumps(state))

    def condense(self, raw, background=False):
        self.claim(raw)
        command = ["bash", str(self.script), "condense", "@7", "project", raw]
        kwargs = dict(env=self.condenser_env(), cwd=self.root,
                      stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        if background:
            return subprocess.Popen(command, start_new_session=True, **kwargs)
        result = subprocess.run(command, timeout=8, **kwargs)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_legacy_orphan_directory_cannot_block_title(self):
        self.hook("running")
        raw = "Repair orphaned title"
        key = hashlib.sha256(raw.encode()).hexdigest()[:16]
        orphan = self.root / ("agent-tab-condense." + key + ".lock")
        orphan.mkdir()
        (orphan / "err").write_text("Previous model call finished")
        self.condense(raw)
        self.assertEqual(self.window()["@agent_summary"], "project/Condensed title")
        self.assertTrue(orphan.is_dir())  # no unsafe legacy lock deletion
        self.assertIn(key, (self.root / ".cache/agent-tab/titles.tsv").read_text())

    def test_advisory_lock_excludes_live_worker_and_releases_after_kill(self):
        self.hook("running")
        raw = "Recover terminated condenser"
        (self.cond / "block").touch()
        worker = self.condense(raw, background=True)
        try:
            self.wait_for("started")
            self.condense(raw)
            self.assertEqual(len((self.cond / "calls").read_text().splitlines()), 1)
            os.killpg(worker.pid, signal.SIGKILL)
            worker.communicate(timeout=5)
            (self.cond / "block").unlink()
            self.condense(raw)
            self.assertEqual(len((self.cond / "calls").read_text().splitlines()), 2)
            self.assertEqual(self.window()["@agent_summary"], "project/Condensed title")
            # A third worker reads the persisted cache, no new model call.
            self.condense(raw)
            self.assertEqual(len((self.cond / "calls").read_text().splitlines()), 2)
        finally:
            if worker.poll() is None:
                os.killpg(worker.pid, signal.SIGKILL)
                worker.communicate(timeout=5)

    def test_tmux_launch_quotes_title_and_owner_environment(self):
        self.bind("aaaa", token="frontend; touch TOKEN_INJECTED")
        self.env["AGENT_TAB_CONDENSE_MODEL"] = "model' $(touch MODEL_INJECTED)"
        self.hook("running", prompt="Say $(touch INJECTED) and `touch ALSO_INJECTED`")
        self.wait_for("finished")
        deadline = time.monotonic() + 5
        while self.window().get("@agent_summary") != "project/Condensed title" and time.monotonic() < deadline:
            time.sleep(.02)
        self.assertEqual(self.window()["@agent_summary"], "project/Condensed title")
        calls = json.loads(self.state.read_text())["calls"]
        jobs = [a for a in calls if a[0] == "run-shell" and " condense " in a[-1]]
        self.assertTrue(jobs)
        self.assertIn("-b", jobs[-1])
        for name in ("INJECTED", "ALSO_INJECTED", "MODEL_INJECTED", "TOKEN_INJECTED"):
            self.assertFalse((self.root / name).exists(), name)

    def test_tracker_end_cannot_remove_another_thread(self):
        # A verified new thread may bind before its registry row is created.
        # The old thread being registered must not block replacement.
        (self.root / ".codex").mkdir()
        with sqlite3.connect(self.root / ".codex/state_5.sqlite") as db:
            db.execute("create table threads (id text, rollout_path text)")
            db.execute("insert into threads values (?, ?)", ("aaaa", "/work/old-rollout.jsonl"))
        def track(event, sid="aaaa"):
            result = subprocess.run([str(TRACKER)], input=json.dumps({"hook_event_name": event,
                "session_id": sid, "cwd": "/work/project"}), text=True, env=self.env, capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 0)
        track("SessionStart")
        path = self.root / "tmux-assistant-resurrect/codex-123.json"
        self.assertEqual(json.loads(path.read_text())["env"]["tmux_pane"], "%42")
        self.bind("bbbb")
        track("SessionStart", "bbbb")
        self.bind("aaaa")
        track("SessionEnd")
        self.assertEqual(json.loads(path.read_text())["session_id"], "bbbb")

    def test_tracker_reconcile_preserves_transcript_and_ignores_stale_binding(self):
        path = self.root / "tmux-assistant-resurrect/codex-123.json"
        def track(**extra):
            payload = dict(session_id="aaaa", cwd="/work/project", hook_event_name="SessionStart", **extra)
            result = subprocess.run([str(TRACKER)], input=json.dumps(payload), text=True,
                                    env=self.env, capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 0)
        track(transcript_path="/work/rollout.jsonl", model="codex")
        track(terminal_reconcile=True, terminal_binding_id="binding-aaaa")
        self.assertEqual(json.loads(path.read_text())["transcript_path"], "/work/rollout.jsonl")
        before = path.read_text()
        track(terminal_reconcile=True, terminal_binding_id="old-binding", transcript_path="/wrong")
        self.assertEqual(path.read_text(), before)
        track(agent_id="subagent", transcript_path="/wrong")
        self.assertEqual(path.read_text(), before)

    def test_first_binding_never_overwrites_the_rollout(self):
        # Regression for 11b3dad: the DB-resolved rollout path reused the
        # name of the pane's record file, so a first binding (no
        # transcript_path in the payload) os.replace()d the tracker's JSON
        # record over Codex's own rollout transcript.
        rollout = self.root / ".codex/sessions/2026/10/07/rollout-aaaa.jsonl"
        rollout.parent.mkdir(parents=True)
        original = (b'{"type":"session_meta","payload":{"id":"aaaa"}}\n'
                    b'{"type":"response_item","payload":{"role":"user","content":"keep me"}}\n')
        rollout.write_bytes(original)
        with sqlite3.connect(self.root / ".codex/state_5.sqlite") as db:
            db.execute("create table threads (id text, rollout_path text)")
            db.execute("insert into threads values (?, ?)", ("aaaa", str(rollout)))
        result = subprocess.run([str(TRACKER)], input=json.dumps({"hook_event_name": "SessionStart",
            "session_id": "aaaa", "cwd": "/work/project"}), text=True, env=self.env,
            capture_output=True, timeout=5)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(rollout.read_bytes(), original)
        record = self.root / "tmux-assistant-resurrect/codex-123.json"
        self.assertTrue(record.exists(), "tracker never wrote the pane record")
        self.assertEqual(json.loads(record.read_text())["transcript_path"], str(rollout))

    @unittest.skipUnless(shutil.which("tmux"), "tmux executable required")
    def test_real_detached_server_state_lifecycle(self):
        # Deliberately bypass every user config and use a unique server. This
        # never attaches a client or changes any existing terminal selection.
        tmux = shutil.which("tmux")
        server = "codex-indicator-test-" + uuid.uuid4().hex
        command = [tmux, "-L", server, "-f", "/dev/null"]
        # The real tmux alone, linked into a dir of its own: its install dir
        # (/opt/homebrew/bin) also holds the real copilot.
        realtmux = self.root / "realtmux"
        realtmux.mkdir()
        (realtmux / "tmux").symlink_to(tmux)
        env = dict(self.env, PATH=f"{realtmux}:{self.tools}:{SYSTEM_PATH}")
        env.pop("TMUX", None)
        env.pop("TMUX_PANE", None)
        socket = None
        try:
            result = subprocess.run(command + ["new-session", "-d", "-s", "smoke", "-P", "-F",
                "#{pane_id}|#{socket_path}", "/bin/sleep 30"], text=True, capture_output=True, env=env, timeout=5)
            self.assertEqual(result.returncode, 0, result.stderr)
            pane, socket = result.stdout.strip().split("|", 1)
            owner = json.loads(self.owners.read_text())
            owner["aaaa"].update(pane=pane, tmux_socket=socket)
            self.owners.write_text(json.dumps(owner))
            env.update(TMUX="/fake/stale,12,0", TMUX_PANE="%999")
            for mode, expected in [("running", "running"), ("needs-approval", "needs-input"),
                                   ("interrupt", "idle"), ("done", "done"), ("clear", "")]:
                result = subprocess.run(["bash", str(self.script), mode, "codex"],
                    input=json.dumps({"session_id": "aaaa", "cwd": "/work/project"}),
                    text=True, capture_output=True, env=env, timeout=5)
                self.assertEqual(result.returncode, 0, result.stderr)
                value = subprocess.run(command + ["show-options", "-wqv", "-t", pane, "@agent_state"],
                    text=True, capture_output=True, timeout=5).stdout.strip()
                self.assertEqual(value, expected)
        finally:
            subprocess.run(command + ["kill-server"], capture_output=True, timeout=5)
            if socket:  # kill-server can leave the socket file behind
                Path(socket).unlink(missing_ok=True)


if __name__ == "__main__":
    unittest.main()
