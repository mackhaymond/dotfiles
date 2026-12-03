"""The tmux-inbox Copilot CLI extension
(private_dot_copilot/extensions/tmux-inbox/extension.mjs), run by node beside
a fake @microsoft/copilot-sdk: its socket, what it hands to session.send, the
pane guard, and a restart's handover of the socket. No Copilot, no model call.
"""
import http.client
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import tempfile
import time
import unittest

EXTENSION = Path(__file__).resolve().parents[3] / "private_dot_copilot/extensions/tmux-inbox/extension.mjs"

FAKE_SDK = r"""
import fs from "node:fs";
export async function joinSession() {
  if (process.env.JOIN_FAILS) throw new Error("join refused");
  return {
    sessionId: process.env.FAKE_SESSION || "sess-1",
    send: async (o) => {
      if (process.env.SEND_DELAY) await new Promise((r) => setTimeout(r, Number(process.env.SEND_DELAY)));
      fs.appendFileSync(process.env.SENT, JSON.stringify(o) + "\n");
      if (process.env.SEND_FAILS) throw new Error("disconnected");
      return "msg-1";
    },
  };
}
"""


class UnixHTTP(http.client.HTTPConnection):
    def __init__(self, path):
        super().__init__("localhost", timeout=5)
        self.path = path

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(self.path)


@unittest.skipUnless(shutil.which("node"), "needs node")
class CopilotInboxExtensionTests(unittest.TestCase):
    def setUp(self):
        # Short path: a unix socket path is limited to ~104 bytes on macOS.
        self.tmp = tempfile.TemporaryDirectory(prefix="cpi-", dir="/tmp")
        root = Path(self.tmp.name)
        self.dir = root / "r"
        self.ext = root / "ext"
        sdk = self.ext / "node_modules/@microsoft/copilot-sdk"
        sdk.mkdir(parents=True)
        (sdk / "package.json").write_text(json.dumps(
            {"name": "@microsoft/copilot-sdk", "type": "module", "exports": {"./extension": "./extension.mjs"}}))
        (sdk / "extension.mjs").write_text(FAKE_SDK)
        shutil.copyfile(EXTENSION, self.ext / "extension.mjs")
        self.sent = root / "sent.jsonl"
        self.env = dict(os.environ, TMUX_ASSISTANT_RESURRECT_DIR=str(self.dir), TMUX_PANE="%42",
                        SENT=str(self.sent))
        # The extension keys its socket by its parent: this test process.
        self.sock = self.dir / f"copilot-inbox-{os.getpid()}.sock"
        self.procs = []

    def tearDown(self):
        for p in self.procs:
            if p.poll() is None:
                p.kill()
                p.wait()
        self.tmp.cleanup()

    def start(self, **env):
        e = dict(self.env)
        for k, v in env.items():
            if v is None:
                e.pop(k, None)
            else:
                e[k] = v
        p = subprocess.Popen(["node", str(self.ext / "extension.mjs")], env=e,
                             stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
        self.procs.append(p)
        return p

    def wait_health(self, session=None, timeout=5):
        end = time.time() + timeout
        while time.time() < end:
            try:
                h = self.request("GET", "/health")[1]
                if session is None or h.get("session") == session:
                    return h
            except OSError:
                pass
            time.sleep(0.05)
        self.fail("the extension never served its socket")

    def request(self, method, path, body=None):
        c = UnixHTTP(str(self.sock))
        data = None if body is None else (body if isinstance(body, str) else json.dumps(body, ensure_ascii=False))
        c.request(method, path, body=None if data is None else data.encode("utf8"))
        r = c.getresponse()
        data = json.loads(r.read() or b"{}")
        c.close()
        return r.status, data

    def sent_calls(self):
        return [json.loads(l) for l in self.sent.read_text().splitlines()] if self.sent.exists() else []

    def test_message_goes_to_session_send_enqueued_or_urgent(self):
        self.start()
        h = self.wait_health()
        self.assertEqual((h["pane"], h["session"], h["ppid"]), ("%42", "sess-1", os.getpid()))
        self.assertEqual(self.sock.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.request("POST", "/message", {"pane": "%42", "text": "hi"}), (200, {"ok": True, "session": "sess-1"}))
        self.assertEqual(self.request("POST", "/message", {"pane": "%42", "text": "PAUSE", "urgent": True})[0], 200)
        self.assertEqual(self.sent_calls(), [{"prompt": "hi", "mode": "enqueue"}, {"prompt": "PAUSE", "mode": "immediate"}])

    def test_another_pane_and_bad_requests_are_refused(self):
        self.start()
        self.wait_health()
        self.assertEqual(self.request("POST", "/message", {"pane": "%7", "text": "t"})[0], 409)
        self.assertEqual(self.request("POST", "/message", {"text": "t"})[0], 400)
        self.assertEqual(self.request("POST", "/message", "not json")[0], 400)
        self.assertEqual(self.request("GET", "/nope")[0], 404)
        self.assertEqual(self.sent_calls(), [])

    def test_a_send_copilot_refuses_is_502(self):
        self.start(SEND_FAILS="1")
        self.wait_health()
        status, data = self.request("POST", "/message", {"pane": "%42", "text": "t"})
        self.assertEqual(status, 502)
        self.assertIn("disconnected", data["error"])

    def test_sigterm_removes_its_socket(self):
        p = self.start()
        self.wait_health()
        p.send_signal(signal.SIGTERM)
        p.wait(5)
        self.assertFalse(self.sock.exists())

    def test_a_restart_keeps_the_new_extensions_socket(self):
        # /clear: Copilot starts the new extension, the old one gets SIGTERM.
        old = self.start(FAKE_SESSION="old")
        self.wait_health("old")
        new = self.start(FAKE_SESSION="new")
        self.wait_health("new")
        old.send_signal(signal.SIGTERM)
        old.wait(5)
        self.assertTrue(self.sock.exists())
        self.assertEqual(self.wait_health()["session"], "new")

    def test_a_send_in_flight_at_sigterm_is_answered_before_exit(self):
        import threading
        p = self.start(SEND_DELAY="600")
        self.wait_health()
        out = {}
        t = threading.Thread(target=lambda: out.update(r=self.request("POST", "/message", {"pane": "%42", "text": "t"})))
        t.start()
        time.sleep(0.2)
        p.send_signal(signal.SIGTERM)
        t.join(5)
        self.assertEqual(out["r"][0], 200)
        p.wait(5)
        self.assertFalse(self.sock.exists())

    def test_a_large_non_ascii_message_arrives_whole(self):
        self.start()
        self.wait_health()
        text = "é—✓ " * 60000  # several socket reads, characters split across them
        self.assertEqual(self.request("POST", "/message", {"pane": "%42", "text": text})[0], 200)
        self.assertEqual(self.sent_calls()[0]["prompt"], text)

    def test_no_pane_no_socket(self):
        p = self.start(TMUX_PANE=None)
        time.sleep(0.8)
        self.assertFalse(self.sock.exists())
        self.assertIn(p.poll(), (None, 0))  # no crash (in Copilot the session keeps it running)


if __name__ == "__main__":
    unittest.main()
