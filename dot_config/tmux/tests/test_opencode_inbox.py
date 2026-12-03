"""The tmux-inbox OpenCode plugin (dot_config/opencode/plugins/tmux-inbox.js),
loaded by bun with a fake OpenCode client: its socket, what it hands to
session.promptAsync, the session guard, and when it stays inert. No OpenCode,
no tmux, no model call.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

PLUGIN = Path(__file__).resolve().parents[2] / "opencode/plugins/tmux-inbox.js"

# Loads the plugin, plays the events, posts to the socket, prints one JSON line.
DRIVER = r"""
const { TmuxInbox } = await import(process.env.PLUGIN);
const fs = await import("fs");
const calls = [];
const asked = [];
const client = { session: {
  get: async ({ path }) => ({ data: { id: path.id, parentID: path.id === "ses_child" ? "ses_A" : undefined } }),
  messages: async (o) => {
    asked.push(o);
    if (process.env.SLOW) await Bun.sleep(Number(process.env.SLOW));
    return { data: [
      { info: { role: "user", agent: "plan", model: { providerID: "openai", modelID: "old" } } },
      { info: { role: "assistant" } },
      { info: { role: "user", agent: "build", model: { providerID: "google", modelID: "gemini" }, variant: "high" } },
    ] };
  },
  promptAsync: async (o) => { calls.push(o); return process.env.FAIL ? { error: { name: "Busy" } } : { data: undefined }; },
} };
// TWICE: a second instance in the same process (OpenCode may load a plugin
// more than once); the first is disposed before the posts.
const first = process.env.TWICE ? await TmuxInbox({ client }) : null;
const hooks = await TmuxInbox({ client });
if (first) first.dispose();
const sock = `${process.env.TMUX_ASSISTANT_RESURRECT_DIR}/opencode-inbox-${process.pid}.sock`;
const out = { hooks: Object.keys(hooks), exists: fs.existsSync(sock), posts: [] };
if (hooks["chat.message"]) {
  for (const p of JSON.parse(process.env.PROMPTED || "[]"))
    await hooks["chat.message"](typeof p === "string" ? { sessionID: p } : p, {});
  const post = async (body) => {
    if (typeof body === "object" && !("pane" in body)) body = { ...body, pane: "%42" };
    const r = await fetch("http://x/message", { method: "POST", unix: sock, body: typeof body === "string" ? body : JSON.stringify(body) });
    return [r.status, await r.json()];
  };
  for (const b of JSON.parse(process.env.POSTS || "[]")) out.posts.push(await post(b));
  out.health = await (await fetch("http://x/health", { unix: sock })).json();
  out.mode = fs.statSync(sock).mode & 0o777;
  hooks.dispose();
  out.removed = !fs.existsSync(sock);
}
out.calls = calls;
out.asked = asked;
console.log(JSON.stringify(out));
"""


@unittest.skipUnless(shutil.which("bun"), "needs bun")
class OpencodeInboxPluginTests(unittest.TestCase):
    def setUp(self):
        # Short path: a unix socket path is limited to ~104 bytes on macOS.
        self.tmp = tempfile.TemporaryDirectory(prefix="oci-", dir="/tmp")
        self.dir = Path(self.tmp.name) / "r"
        self.driver = Path(self.tmp.name) / "driver.mjs"
        self.driver.write_text(DRIVER)
        self.env = {k: v for k, v in os.environ.items()
                    if k not in ("CLAUDECODE", "CODEX_THREAD_ID", "CODEX_SANDBOX", "AGENT_PTY", "AGENT_SHELL")}
        self.env.update(PLUGIN=str(PLUGIN), TMUX="/fake,1,0", TMUX_PANE="%42", TMUX_INBOX_ANY_THREAD="1",
                        TMUX_ASSISTANT_RESURRECT_DIR=str(self.dir))

    def tearDown(self):
        self.tmp.cleanup()

    def run_plugin(self, **env):
        e = dict(self.env)
        for k, v in env.items():
            if v is None:
                e.pop(k, None)
            else:
                e[k] = v if isinstance(v, str) else json.dumps(v)
        r = subprocess.run(["bun", str(self.driver)], env=e, capture_output=True, text=True, timeout=30)
        self.assertEqual(r.returncode, 0, r.stderr)
        return json.loads(r.stdout.strip().splitlines()[-1])

    def test_message_goes_to_prompt_async_with_the_last_agent_and_model(self):
        out = self.run_plugin(PROMPTED=["ses_A"], POSTS=[{"session": "ses_A", "text": "[message from @a] hi"}])
        self.assertTrue(out["exists"])
        self.assertEqual(out["posts"], [[200, {"ok": True}]])
        self.assertEqual(out["calls"], [{"path": {"id": "ses_A"}, "body": {
            "agent": "build", "model": {"providerID": "google", "modelID": "gemini"}, "variant": "high",
            "parts": [{"type": "text", "text": "[message from @a] hi"}]}}])
        self.assertEqual(out["mode"], 0o600)
        self.assertEqual(out["health"]["session"], "ses_A")
        self.assertEqual(out["health"]["pane"], "%42")
        self.assertTrue(out["removed"])
        # Read off the recent messages only, never the whole history.
        self.assertEqual(out["asked"], [{"path": {"id": "ses_A"}, "query": {"limit": 40}}])

    def test_the_tuis_own_choice_from_chat_message_wins_without_a_read(self):
        prompted = [{"sessionID": "ses_A", "agent": "plan", "model": {"providerID": "openai", "modelID": "gpt"}}]
        out = self.run_plugin(PROMPTED=prompted, POSTS=[{"session": "ses_A", "text": "t"}])
        self.assertEqual(out["calls"][0]["body"]["agent"], "plan")
        self.assertEqual(out["calls"][0]["body"]["model"], {"providerID": "openai", "modelID": "gpt"})
        self.assertEqual(out["asked"], [])

    def test_another_panes_message_is_refused(self):
        # A pid reused by another pane's OpenCode: nothing for this TUI.
        out = self.run_plugin(POSTS=[{"session": "ses_A", "text": "t", "pane": "%7"}, {"session": "ses_A", "text": "t", "pane": None}])
        self.assertEqual(out["posts"][0][0], 409)
        self.assertIn("%42", out["posts"][0][1]["error"])
        self.assertEqual(out["posts"][1][0], 400)
        self.assertEqual(out["calls"], [])

    def test_past_its_deadline_nothing_is_prompted(self):
        out = self.run_plugin(PROMPTED=["ses_A"], SLOW="400", TMUX_INBOX_DEADLINE_MS="100",
                              POSTS=[{"session": "ses_A", "text": "t"}])
        self.assertEqual(out["posts"][0][0], 503)
        self.assertEqual(out["calls"], [])

    def test_one_socket_per_process_however_many_instances(self):
        out = self.run_plugin(TWICE="1", PROMPTED=["ses_A"], POSTS=[{"session": "ses_A", "text": "t"}])
        self.assertEqual(out["posts"], [[200, {"ok": True}]])
        self.assertTrue(out["removed"])

    def test_another_session_than_the_last_prompted_is_refused(self):
        # A subagent's prompt does not change the current session.
        out = self.run_plugin(PROMPTED=["ses_A", "ses_child"], POSTS=[{"session": "ses_B", "text": "x"},
                                                                       {"session": "ses_A", "text": "y"}])
        self.assertEqual(out["posts"][0][0], 409)
        self.assertIn("ses_A", out["posts"][0][1]["error"])
        self.assertEqual(out["posts"][1], [200, {"ok": True}])
        self.assertEqual([c["path"]["id"] for c in out["calls"]], ["ses_A"])

    def test_bad_requests_and_opencode_refusals(self):
        out = self.run_plugin(PROMPTED=["ses_A"], FAIL="1", POSTS=[
            "not json", {"session": "ses_A"}, {"session": "../x", "text": "t"}, {"session": "ses_A", "text": "t"}])
        self.assertEqual([p[0] for p in out["posts"]], [400, 400, 400, 502])
        self.assertIn("Busy", out["posts"][3][1]["error"])

    def test_inert_outside_a_pane_or_under_another_agent(self):
        for env in ({"TMUX_PANE": None}, {"CLAUDECODE": "1"}, {"TMUX_INBOX_ANY_THREAD": None}):
            out = self.run_plugin(**env)
            self.assertEqual(out["hooks"], [], env)
            self.assertFalse(out["exists"], env)

    def test_a_dead_processes_socket_is_swept(self):
        self.dir.mkdir(parents=True)
        stale = self.dir / "opencode-inbox-999999.sock"
        stale.write_text("")
        other = self.dir / "opencode-999999.json"
        other.write_text("{}")
        self.run_plugin(PROMPTED=["ses_A"])
        self.assertFalse(stale.exists())
        self.assertTrue(other.exists())


if __name__ == "__main__":
    unittest.main()
