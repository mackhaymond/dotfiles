// tmux-inbox: tmux-mcp's direct way into this Copilot CLI session.
//
// tmux-mcp's message_agent used to paste a message into Copilot's prompt box
// (and hold it while a half-typed draft was there). This extension opens a
// private unix socket instead, and a message posted to it goes into the
// session with session.send(): through the session's RPC, not the input box,
// so a draft stays where it is.
//
// Copilot runs each extension as a child process attached to the user's
// FOREGROUND session (joinSession) and restarts it on /clear and whenever
// another session takes the foreground, so the session this extension holds
// is always the one on screen: no session id has to match.
//
// Socket: <dir>/copilot-inbox-<copilot pid>.sock (process.ppid: Copilot forks
// the extension), mode 0600, beside the session tracker's copilot-<pid>.json
// (TMUX_ASSISTANT_RESURRECT_DIR, else
// ${XDG_RUNTIME_DIR:-$TMPDIR}/tmux-assistant-resurrect, a 0700 directory).
// A restart's new extension binds the path again; the old one removes it on
// the way out only while it is still its own (same inode).
//
//   POST /message {"pane": "%12", "text": "…", "urgent": false}
//     200 {"ok": true, "session": …}  in the session (a new turn when idle;
//                                     queued behind a running turn like a
//                                     typed Enter, or, urgent, steering it)
//     409                             not this pane's Copilot (a reused pid)
//     503                             stopping for a restart: nothing sent
//     400 / 502                       bad request / Copilot refused
//   GET /health  {"ok": true, "ppid": …, "pane": …, "session": …}
//
// Extensions are experimental in Copilot CLI 1.0.119: nothing loads (and
// tmux-mcp keeps pasting) until `/settings experimental on` or --experimental,
// and Copilot asks once per folder before it launches the extension
// ("Launch extension "user:tmux-inbox"?"; --allow-all-tools approves it).

import { joinSession } from "@microsoft/copilot-sdk/extension";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";

const MAX_BYTES = 1 << 20;

const dir =
  process.env.TMUX_ASSISTANT_RESURRECT_DIR ||
  `${process.env.XDG_RUNTIME_DIR || os.tmpdir()}/tmux-assistant-resurrect`;
const sock = `${dir}/copilot-inbox-${process.ppid}.sock`;
const pane = process.env.TMUX_PANE || "";

const session = await joinSession({});

function reply(res, status, body) {
  res.writeHead(status, { "content-type": "application/json" });
  res.end(JSON.stringify(body));
}

async function handle(req, res) {
  if (req.method === "GET" && req.url === "/health")
    return reply(res, 200, { ok: true, ppid: process.ppid, pane, session: session.sessionId });
  if (req.method !== "POST" || req.url !== "/message") return reply(res, 404, { ok: false, error: "not found" });
  if (stopping) return reply(res, 503, { ok: false, error: "restarting (nothing sent)" });
  // Bytes first, decoded once: a character split across reads stays whole.
  const chunks = [];
  let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > MAX_BYTES) return reply(res, 400, { ok: false, error: "too large" });
    chunks.push(chunk);
  }
  let j;
  try {
    j = JSON.parse(Buffer.concat(chunks).toString("utf8"));
  } catch {
    return reply(res, 400, { ok: false, error: "bad json" });
  }
  const text = j?.text;
  if (typeof text !== "string" || !text || typeof j.pane !== "string")
    return reply(res, 400, { ok: false, error: "pane and text required" });
  if (!pane || j.pane !== pane)
    return reply(res, 409, { ok: false, error: `this Copilot is in pane ${pane || "(none)"}, not ${j.pane}` });
  try {
    // A typed Enter during a turn queues the message; urgent (PAUSE) steers.
    await session.send({ prompt: text, mode: j.urgent === true ? "immediate" : "enqueue" });
    return reply(res, 200, { ok: true, session: session.sessionId });
  } catch (e) {
    return reply(res, 502, { ok: false, error: String(e?.message ?? e).slice(0, 300) });
  }
}

// The path is removed only while it is still this process's socket: on a
// restart Copilot may start the new extension (which binds the path again)
// before this one exits. (A rebind landing between the stat and the unlink
// would lose the new socket until the next restart: messages are pasted
// meanwhile, never lost.)
let ino = null;
function cleanup() {
  try {
    if (ino !== null && fs.statSync(sock).ino === ino) fs.unlinkSync(sock);
  } catch {}
}

// A send in flight when Copilot stops us (/clear, a session switch: SIGTERM,
// SIGKILL 5 s later) is answered before exiting. Cut off, tmux-mcp could not
// tell whether it went in, and would report it unconfirmed.
// Not server.close(): Node unlinks a unix server's path on close, which may
// already be the new extension's socket. New requests are refused instead.
let inFlight = 0;
let stopping = false;
const GRACE_MS = 3_000;
function stop() {
  stopping = true;
  cleanup();
  const deadline = Date.now() + GRACE_MS;
  const tick = () => (inFlight === 0 || Date.now() >= deadline ? process.exit(0) : setTimeout(tick, 50));
  tick();
}

if (pane) {
  try {
    fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
    try {
      fs.unlinkSync(sock);
    } catch {}
    const server = http.createServer((req, res) => {
      inFlight++;
      handle(req, res)
        .catch((e) => reply(res, 500, { ok: false, error: String(e).slice(0, 300) }))
        .finally(() => inFlight--);
    });
    server.listen(sock, () => {
      try {
        fs.chmodSync(sock, 0o600);
        ino = fs.statSync(sock).ino;
      } catch {}
    });
    server.on("error", () => {}); // no inbox: tmux-mcp pastes, as before
    process.on("exit", cleanup);
    for (const sig of ["SIGTERM", "SIGINT", "SIGHUP"]) process.on(sig, stop);
  } catch {}
}
