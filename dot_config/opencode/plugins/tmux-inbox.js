// tmux-inbox: tmux-mcp's direct way into this OpenCode TUI.
//
// tmux-mcp's message_agent used to paste a message into OpenCode's prompt box
// (and hold it while a half-typed draft was there). This plugin opens a
// private unix socket instead, and a message posted to it is handed to the
// session with OpenCode's own client (session.promptAsync): the composer is
// never touched, so a draft stays where it is. Measured on 1.19.6: an idle
// session starts a turn at once; a busy one takes the message at its next
// step, mid-turn, the same as a pasted Enter.
//
// Socket: <dir>/opencode-inbox-<pid>.sock, mode 0600, in the same directory as
// the session tracker's opencode-<pid>.json (TMUX_ASSISTANT_RESURRECT_DIR, else
// ${XDG_RUNTIME_DIR:-$TMPDIR}/tmux-assistant-resurrect, a 0700 directory).
// <pid> is process.pid, the opencode binary (the TUI loads server plugins in a
// worker thread of the same process). One socket per process, however many
// instances load this file (module state, counted references). Removed on
// exit; one left behind by a killed process is swept by the next start (its
// pid is dead).
//
//   POST /message {"session": "ses_…", "pane": "%12", "text": "…"}
//     200 {"ok": true}       handed to OpenCode
//     409 {"ok": false, …}   not this pane's TUI (a reused pid), or the TUI
//                            last prompted another session: the sender
//                            pastes instead (the paste reaches what is on
//                            screen)
//     503                    it could not be handed over within DEADLINE_MS
//                            (nothing was prompted; the sender pastes)
//     400 / 502              bad request / OpenCode refused
//   GET /health             {"ok": true, "pid": …, "pane": …, "session": …}
//
// The TUI sends its agent and model with every prompt; a bare prompt would run
// on the session's defaults (another agent, maybe another provider). So each
// message reuses what the TUI last prompted that session with: seen in
// chat.message, else read off the session's recent messages.
//
// DEADLINE_MS stays well under the sender's own timeout (tmux-mcp: 10 s), so
// a message is either prompted or refused before the sender gives up on it:
// never prompted here AND pasted there.
//
// Like tmux-agent-state.js, it acts only in the TUI's server worker that owns
// the pane (ownsPane); `run`, `serve` and an opencode started from another
// agent's tool shell stay inert. TMUX_INBOX_ANY_THREAD=1 lifts the worker
// check (tests only).
//
// What it cannot see: a switch to another existing session in the TUI's
// session list fires no event, and an in-TUI /new creates its session only
// with the first prompt. tmux-mcp checks the screen for both (the session's
// recent text on it; OpenCode's home-screen logo) and pastes otherwise.

import { chmodSync, mkdirSync, readdirSync, unlinkSync } from "fs";
import { tmpdir } from "os";

const SESSION = /^ses_[A-Za-z0-9]{1,64}$/;
const MAX_BYTES = 1 << 20;
const DEADLINE_MS = Number(process.env.TMUX_INBOX_DEADLINE_MS) || 4_000;
const RECENT = 40; // messages read for the last prompt's agent and model
const PARENT_AGENT_ENV = ["CLAUDECODE", "CODEX_THREAD_ID", "CODEX_SANDBOX", "AGENT_PTY", "AGENT_SHELL"];

function inboxDir() {
  return (
    process.env.TMUX_ASSISTANT_RESURRECT_DIR ||
    `${process.env.XDG_RUNTIME_DIR || tmpdir()}/tmux-assistant-resurrect`
  );
}

async function ownsPane() {
  if (!process.env.TMUX || !process.env.TMUX_PANE) return false;
  if (PARENT_AGENT_ENV.some((key) => process.env[key])) return false;
  if (process.env.TMUX_INBOX_ANY_THREAD === "1") return true;
  try {
    return !(await import("node:worker_threads")).isMainThread;
  } catch {
    return false;
  }
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return e?.code === "EPERM";
  }
}

// Sockets of opencode processes that are gone (killed: no exit handler ran).
function sweep(dir) {
  try {
    for (const name of readdirSync(dir)) {
      const m = /^opencode-inbox-(\d+)\.sock$/.exec(name);
      if (m && Number(m[1]) !== process.pid && !alive(Number(m[1]))) {
        try {
          unlinkSync(`${dir}/${name}`);
        } catch {}
      }
    }
  } catch {}
}

const reply = (status, body) => Response.json(body, { status });

function choiceOf(src) {
  const c = {};
  if (typeof src?.agent === "string" && src.agent) c.agent = src.agent;
  if (src?.model?.providerID && src?.model?.modelID)
    c.model = { providerID: src.model.providerID, modelID: src.model.modelID };
  if (typeof src?.variant === "string" && src.variant) c.variant = src.variant;
  return c;
}

// ------------------------------------------------- process-wide inbox
let inbox = null; // { server, sock, client, current, parents, choices, refs }

function shutdown() {
  if (!inbox) return;
  const { server, sock } = inbox;
  inbox = null;
  try {
    server.stop(true);
  } catch {}
  try {
    unlinkSync(sock);
  } catch {}
}

async function isRoot(id) {
  const { parents, client } = inbox;
  if (!parents.has(id)) {
    try {
      const r = await client.session.get({ path: { id } });
      if (!r?.data) return false;
      parents.set(id, r.data.parentID || "");
    } catch {
      return false;
    }
  }
  return parents.get(id) === "";
}

// The agent, model and variant the TUI last prompted this session with.
async function lastChoice(session) {
  const seen = inbox.choices.get(session);
  if (seen) return seen;
  try {
    const r = await inbox.client.session.messages({ path: { id: session }, query: { limit: RECENT } });
    const users = (r?.data || []).map((x) => x?.info).filter((i) => i?.role === "user");
    return choiceOf(users[users.length - 1]);
  } catch {
    return {};
  }
}

async function handle(req) {
  const started = Date.now();
  const url = new URL(req.url);
  const pane = process.env.TMUX_PANE;
  if (req.method === "GET" && url.pathname === "/health")
    return reply(200, { ok: true, pid: process.pid, pane, session: inbox?.current ?? null });
  if (req.method !== "POST" || url.pathname !== "/message") return reply(404, { ok: false, error: "not found" });
  const raw = await req.text();
  if (raw.length > MAX_BYTES) return reply(400, { ok: false, error: "too large" });
  let j;
  try {
    j = JSON.parse(raw);
  } catch {
    return reply(400, { ok: false, error: "bad json" });
  }
  const { session, text } = j ?? {};
  if (typeof session !== "string" || !SESSION.test(session) || typeof text !== "string" || !text || typeof j.pane !== "string")
    return reply(400, { ok: false, error: "session, pane and text required" });
  if (j.pane !== pane) return reply(409, { ok: false, error: `this OpenCode is in pane ${pane}, not ${j.pane}` });
  if (!inbox) return reply(503, { ok: false, error: "shutting down" });
  const current = inbox.current;
  if (current && session !== current)
    return reply(409, { ok: false, error: `the TUI last prompted ${current}, not ${session}` });
  const choice = await lastChoice(session);
  // Past the deadline the sender may have given up and pasted: prompt nothing.
  if (Date.now() - started > DEADLINE_MS || !inbox)
    return reply(503, { ok: false, error: `not handed over within ${DEADLINE_MS} ms` });
  try {
    const r = await inbox.client.session.promptAsync({
      path: { id: session },
      body: { ...choice, parts: [{ type: "text", text }] },
    });
    if (r?.error) return reply(502, { ok: false, error: JSON.stringify(r.error).slice(0, 300) });
    return reply(200, { ok: true });
  } catch (e) {
    return reply(502, { ok: false, error: String(e).slice(0, 300) });
  }
}

function open(client) {
  if (inbox) {
    inbox.refs++;
    return true;
  }
  const dir = inboxDir();
  const sock = `${dir}/opencode-inbox-${process.pid}.sock`;
  try {
    mkdirSync(dir, { recursive: true, mode: 0o700 });
    sweep(dir);
    try {
      unlinkSync(sock);
    } catch {}
    const server = Bun.serve({ unix: sock, fetch: handle });
    inbox = { server, sock, client, current: null, parents: new Map(), choices: new Map(), refs: 1 };
    chmodSync(sock, 0o600);
  } catch {
    shutdown();
    return false; // no inbox: tmux-mcp pastes, as before
  }
  process.once("exit", shutdown);
  return true;
}

export const TmuxInbox = async ({ client }) => {
  if (!(await ownsPane())) return {};
  if (typeof Bun === "undefined" || typeof Bun.serve !== "function") return {};
  if (!open(client)) return {};
  const mine = inbox;
  let disposed = false;

  return {
    dispose: () => {
      if (disposed) return;
      disposed = true;
      if (inbox === mine && --mine.refs <= 0) shutdown();
    },
    "chat.message": async (input) => {
      const id = input?.sessionID;
      if (typeof id !== "string" || inbox !== mine) return;
      if (!(await isRoot(id))) return;
      mine.current = id;
      const c = choiceOf(input);
      if (Object.keys(c).length) mine.choices.set(id, c);
    },
    event: async ({ event }) => {
      const info = event?.properties?.info;
      if (event?.type === "session.created" && info?.id && inbox === mine) {
        mine.parents.set(info.id, info.parentID || "");
        if (!info.parentID) mine.current = info.id;
      }
    },
  };
};
