// chezmoi-guard (Claude Code native hook port)
//
// Port of the opencode in-process plugin (plugins/chezmoi-guard.ts) to Claude
// Code native hooks. A SINGLE dispatcher invoked as a fresh subprocess per hook
// call, branching on hook_event_name:
//
//   PreToolUse        - HARD-BLOCK edits (Edit/Write/MultiEdit/NotebookEdit) to
//                       chezmoi-managed paths, shell writes to managed live files,
//                       and destructive/history-rewriting git ops on the chezmoi
//                       source repo. Emits a permissionDecision:deny JSON.
//   PostToolUse       - remember source-repo writes this session made: by
//                       command-text heuristics AND by evidence (source-tree
//                       paths whose content changed, source commits, or managed
//                       live targets whose mtime landed, inside the window of a
//                       write-capable shell call that could reach chezmoi files
//                       — see attributeSessionWrites). Recompute the dirty set (git
//                       status self-heals). Also the managed-set TTL refresh.
//   UserPromptSubmit  - inject the "uncommitted/unpushed/drifted chezmoi changes"
//                       complaint as additionalContext.
//   Stop              - if session-touched chezmoi paths are still uncommitted,
//                       unpushed, OR `chezmoi status` reports live!=source for a
//                       target this session worked on (what the zsh prompt's
//                       `~` glyph shows), block the stop with a continuation
//                       prompt (loop-guarded).
//
// Because each hook is a separate subprocess with NO shared memory, all state
// from the source plugin (managed-set cache, per-session touchedPaths, the
// continuation guard) is externalized to disk under
// /Users/mackhaymond/.claude/.chezmoi-guard, keyed by session_id.
//
// SUBAGENTS share the parent session_id, so subagent source writes land in the
// SAME sessions/<key>.json as the parent; continuation enforcement happens ONLY
// at top-level Stop (SubagentStop is intentionally NOT registered, by design — a
// subagent cannot meaningfully commit/push mid-parent-task). The parent Stop,
// sharing session state, is the backstop and sees all subagent-made dirty paths.
//
// This guard is best-effort, NAME-BASED interception of the four built-in edit
// tools (Edit/Write/MultiEdit/NotebookEdit) + the shell tools (built-in Bash
// and the MCP pty shell: mcp__pty__run / mcp__pty__spawn_pty, which is what
// agents on this machine actually use — Bash is deny-listed). It is NOT a
// sandbox: a future write-capable MCP server or new CC built-in tool that
// bypasses these tool names would not be intercepted.
//
// CWD (pty shell): mcp__pty__run has no per-call cwd, and the persistent pty
// shell keeps every earlier `cd`, so the hook's top-level `cwd` (the Claude
// session's) says nothing about where the command runs. The hard blocks ask
// tmux for the pty window's pane_current_path (shellCwds) and start from it
// AND the session cwd. Within the command, walkSegmentCwds follows each
// segment's cwd through its cds; git hazards (cwdHazard) and relative write
// targets are judged per segment against it. Where the cwd is unknown (tmux
// can't say, or a hop like `z`/`cd -`/`cd $X`), a git hazard verb is denied
// unless the git call names an absolute repo.
//
// Uses only node:child_process / node:fs / node:path, so the command may be
// swapped from bun to node without code changes.
//
// FAIL-OPEN philosophy: any uncaught/internal error -> exit 0 with empty stdout.
// The two HARD blocks are pure functions of (tool_input, managed.json) with
// ZERO dependence on session state, so a corrupt/locked session file can never
// weaken a block.

import { execFileSync } from "node:child_process"
import {
  appendFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  readlinkSync,
  realpathSync,
  renameSync,
  rmdirSync,
  statSync,
  unlinkSync,
  writeFileSync,
} from "node:fs"
import { createHash } from "node:crypto"
import { dirname, relative, resolve } from "node:path"

// ---------------------------------------------------------------------------
// Module constants
// ---------------------------------------------------------------------------

const TTL_MS = 5 * 60 * 1000 // 300000 steady-state
const COLD_TTL_MS = 15_000 // cold-start retry window
const MAX_CONTINUATIONS = 3
const CONTINUATION_WINDOW_MS = 2 * 60 * 1000 // 120000

// TEST-ONLY overrides: chezmoi-guard.test.ts points the guard at a temp state
// dir / claims dir / source repo / chezmoi stub / classifier / tmux stub so it
// never reads or writes the real ones. Absent in every real hook run, where
// each falls back to the hard-coded production value.
//
// They come ONLY from a command-line argument, `--test-env=<abs path to a JSON
// file>` ({"STATE_DIR": "/…", …}), never from environment variables: bun
// auto-loads `.env` from its cwd — the session's project directory, i.e. any
// repo an agent happens to be working in — so an env override would let an
// untrusted repo point SOURCE_DIR elsewhere (switching off the git-hazard hard
// blocks) or CHEZMOI_BIN / READ_ONLY_CLASSIFIER at its own code (executed /
// require()d). A `.env` can set variables, not the hook's argv, which comes
// from settings.json. Every value must also be an absolute path (TMUX_SESSION:
// a plain session name); anything else is ignored.
const TEST_OVERRIDES: Record<string, string> = (() => {
  const out: Record<string, string> = {}
  const arg = process.argv.slice(2).find((a) => a.startsWith("--test-env="))
  if (!arg) return out
  try {
    const file = arg.slice("--test-env=".length)
    if (!file.startsWith("/")) return out
    const j = JSON.parse(readFileSync(file, "utf-8"))
    for (const [k, v] of Object.entries(j ?? {})) {
      if (typeof v !== "string") continue
      if (k === "TMUX_SESSION" ? /^[A-Za-z0-9_-]+$/.test(v) : v.startsWith("/")) out[k] = v
    }
  } catch {
    /* unreadable: no overrides */
  }
  return out
})()
const ENV = (k: string): string | undefined => TEST_OVERRIDES[k]

const STATE_DIR = ENV("STATE_DIR") ?? "/Users/mackhaymond/.claude/.chezmoi-guard"
const SESSIONS_DIR = STATE_DIR + "/sessions"
// Full Stop-continuation text, one file per session (see handleStop).
const CONTINUATIONS_DIR = STATE_DIR + "/continuations"
const MANAGED_FILE = STATE_DIR + "/managed.json"
const MANAGED_REFRESH_LOCK = STATE_DIR + "/managed.refresh.lock"
const LOG_FILE = STATE_DIR + "/chezmoi-guard.log"
const LOG_ROTATE_BYTES = 1_000_000 // single rotation to chezmoi-guard.log.1
// Exact-claims ledger SHARED by the Claude, codex and opencode guards: one
// file per chezmoi source path a session wrote by name (Edit/Write, or a shell
// write the text heuristics resolved). Time-based evidence never outranks
// another session's exact claim — see dropForeignClaims.
const CLAIMS_DIR = ENV("CLAIMS_DIR") ?? "/Users/mackhaymond/.local/state/chezmoi-guard/claims"
const CLAIM_TTL_MS = 24 * 60 * 60 * 1000
const CLAIM_OWNER = (sid: string) => `claude:${sid}`
// The pty read-only classifier (the auto/plan-mode hook beside this one). A
// command it calls read-only cannot have written anything, so it gets no
// evidence attribution. Loaded lazily; a load failure means "not read-only".
const READ_ONLY_CLASSIFIER = ENV("READ_ONLY_CLASSIFIER") ?? "/Users/mackhaymond/.claude/hooks/pty-read-only.ts"
// The tmux session the pty MCP server keeps its shells in. Each window is
// tagged @pty_claude_sid (the session_id hooks receive) and @pty_name; its
// pane_current_path is the pty shell's cwd — see shellCwds. PTY_CWDS_FILE
// (tests only) replaces the tmux query with a file in the same
// `sid;;name;;path` line format.
const TMUX_SESSION = ENV("TMUX_SESSION") ?? "agents"
const PTY_CWDS_FILE = ENV("PTY_CWDS_FILE")
// Fallback window length when a PostToolUse finds no PreToolUse start stamp
// (missing tool_use_id, stamp write failed): the pty's max run timeout.
const UNSTAMPED_WINDOW_MS = 600_000
// How long a command that OUTLIVES its tool call (spawn_pty, a timed-out or
// interrupted run, `cmd &`, keys typed into a pty) keeps the session's
// attribution continuous — see outlivesCall.
const LINGER_MS = 60 * 60 * 1000
// This invocation's claim owner, set once in main() from session_id.
let OWNER = ""
// Per-tool-call bookkeeping lines (pretool/posttool/userpromptsubmit) are
// only written when CHEZMOI_GUARD_DEBUG=1; deny/continuation/refresh/error
// lines are always written.
const VERBOSE = process.env.CHEZMOI_GUARD_DEBUG === "1"

// Shell-family tool names whose tool_input.command is a shell command line.
const SHELL_TOOL_RE = /^(Bash|mcp__pty__run|mcp__pty__spawn_pty)$/
function isShellTool(name: unknown): boolean {
  return typeof name === "string" && SHELL_TOOL_RE.test(name)
}

// Subprocess env. `which chezmoi` is a shell FUNCTION wrapper, absent in a
// non-interactive subprocess; we must call the real binary. Hardcode the
// Homebrew path and fall back to a PATH lookup of `chezmoi` (NEVER the shell
// function). GIT_BIN is the system git.
const GIT_BIN = "/usr/bin/git"
// For git reads whose output scales with the dirty set (`status -uall`, logs).
const GIT_MAX_BUFFER = 16 * 1024 * 1024
const SUBPROC_ENV = {
  HOME: process.env.HOME ?? "",
  PATH: "/opt/homebrew/bin:/usr/bin:/bin",
}

function isExecutable(p: string): boolean {
  try {
    statSync(p)
    return true
  } catch {
    return false
  }
}

const CHEZMOI_BIN =
  ENV("CHEZMOI_BIN") ??
  (isExecutable("/opt/homebrew/bin/chezmoi") ? "/opt/homebrew/bin/chezmoi" : "chezmoi")
const TMUX_BIN = ENV("TMUX_BIN") ?? (isExecutable("/opt/homebrew/bin/tmux") ? "/opt/homebrew/bin/tmux" : "tmux")

// ---------------------------------------------------------------------------
// Path normalization (verbatim from source, HOME-based realpath/expansion)
// ---------------------------------------------------------------------------

// Normalize an arbitrary path string the agent passed (relative, ~-prefixed,
// containing /./ or symlinks) into a canonical absolute path. We compare
// canonical paths on both sides so equivalence-bypasses (e.g. `./.zshrc`,
// `/Users/me/./.zshrc`, or a symlink alias of a managed file) don't slip past.
function normalizePath(p: string): string {
  const home = process.env.HOME ?? ""
  const expanded = p.startsWith("~/") ? home + p.slice(1) : p === "~" ? home : p
  const absolute = resolve(expanded)
  try {
    return realpathSync(absolute)
  } catch {
    return absolute
  }
}

const CHEZMOI_SOURCE_DIR = normalizePath(ENV("SOURCE_DIR") ?? "~/.local/share/chezmoi")

// ---------------------------------------------------------------------------
// Debug log (best-effort, never throws; identical signature for verbatim reuse)
// ---------------------------------------------------------------------------

function debugLog(message: string, data?: Record<string, unknown>): void {
  try {
    mkdirSync(STATE_DIR, { recursive: true })
    appendFileSync(
      LOG_FILE,
      `[${new Date().toISOString()}] ${message}${data ? ` ${JSON.stringify(data)}` : ""}\n`,
    )
  } catch {
    // Logging must never interfere with guard behavior.
  }
}

// ---------------------------------------------------------------------------
// Atomic write helper (temp + rename on the same APFS device)
// ---------------------------------------------------------------------------

function atomicWrite(target: string, contents: string): void {
  const tmp = `${target}.${process.pid}.${Math.random().toString(36).slice(2)}.tmp`
  writeFileSync(tmp, contents)
  renameSync(tmp, target)
}

// ---------------------------------------------------------------------------
// (1) MANAGED-SET CACHE  ->  managed.json
//   { version:1, loadedAt:<epoch_ms>, everLoaded:<bool>, paths:[<canon abs>...] }
//
//   everLoaded latches TRUE forever after the first success (selects the 300s
//   steady-state TTL). A transient failure after a good load PRESERVES
//   everLoaded + the stale-but-good paths and only advances the throttle clock.
//   Only a genuine cold start (everLoaded never true) sits in the 15s regime.
// ---------------------------------------------------------------------------

type ManagedCache = { loadedAt: number; everLoaded: boolean; paths: string[] }

function readManagedCache(): ManagedCache {
  try {
    const raw = readFileSync(MANAGED_FILE, "utf-8")
    const j = JSON.parse(raw)
    return {
      loadedAt: typeof j.loadedAt === "number" ? j.loadedAt : 0,
      everLoaded: j.everLoaded === true,
      paths: Array.isArray(j.paths) ? j.paths.filter((p: unknown) => typeof p === "string") : [],
    }
  } catch {
    return { loadedAt: 0, everLoaded: false, paths: [] }
  }
}

function writeManagedCache(c: ManagedCache): void {
  try {
    atomicWrite(
      MANAGED_FILE,
      JSON.stringify({ version: 1, loadedAt: c.loadedAt, everLoaded: c.everLoaded, paths: c.paths }),
    )
  } catch (e) {
    debugLog("managed cache write failed", { error: String(e) })
  }
}

// Attempt the actual chezmoi spawn, de-duplicated against the cold-start herd
// by a double-check stat + a short managed.refresh.lock.
function refreshManaged(prev: ManagedCache): ManagedCache {
  // Double-check: another process may have just refreshed.
  const recheck = readManagedCache()
  const ttlNow = recheck.everLoaded ? TTL_MS : COLD_TTL_MS
  if (Date.now() - recheck.loadedAt < ttlNow && (recheck.everLoaded || recheck.paths.length > 0)) {
    return recheck
  }

  // Best-effort de-dupe lock. If held, brief spin then re-read instead of
  // spawning. If we cannot acquire and the file is still stale, spawn anyway
  // (benign: equivalent content, last writer wins).
  let haveLock = false
  try {
    mkdirSync(MANAGED_REFRESH_LOCK)
    haveLock = true
  } catch {
    for (let i = 0; i < 10; i++) {
      const r = readManagedCache()
      const ttl = r.everLoaded ? TTL_MS : COLD_TTL_MS
      if (Date.now() - r.loadedAt < ttl && (r.everLoaded || r.paths.length > 0)) return r
      try {
        const start = Date.now()
        while (Date.now() - start < 20) {
          /* tiny busy spin ~20ms (no foreground sleep available) */
        }
      } catch {
        /* ignore */
      }
    }
  }

  try {
    const out = execFileSync(
      CHEZMOI_BIN,
      ["managed", "--include=files", "--path-style", "absolute"],
      { encoding: "utf-8", stdio: ["pipe", "pipe", "ignore"], timeout: 3000, env: SUBPROC_ENV },
    )
    const paths = out
      .trim()
      .split("\n")
      .filter(Boolean)
      .map(normalizePath)
    const next: ManagedCache = { loadedAt: Date.now(), everLoaded: true, paths }
    writeManagedCache(next)
    debugLog("managed set refreshed", { count: paths.length, previous: prev.paths.length })
    return next
  } catch (e) {
    if (CHEZMOI_BIN === "chezmoi") {
      debugLog("chezmoi managed failed (PATH fallback binary)", { error: String(e) })
    } else {
      debugLog("chezmoi managed failed", { error: String(e) })
    }
    // Preserve everLoaded + stale paths; advance the throttle clock only.
    const next: ManagedCache = {
      loadedAt: Date.now(),
      everLoaded: prev.everLoaded,
      paths: prev.paths,
    }
    writeManagedCache(next)
    return next
  } finally {
    if (haveLock) {
      try {
        rmdirSync(MANAGED_REFRESH_LOCK)
      } catch {
        /* ignore */
      }
    }
  }
}

// loadManaged: returns the managed path array.
//   coldSpawnOnly=true (PreToolUse hot path): use cached/stale paths; only spawn
//   chezmoi if everLoaded===false (genuine cold start). Never block the hot path
//   on a steady-state refresh.
//   coldSpawnOnly=false (PostToolUse/UserPromptSubmit/Stop): full TTL refresh.
//   The block decision always serves the cache as-is; the TTL refresh runs from
//   the non-blocking events (`refreshManagedIfStale`), at most once per TTL_MS.
function loadManaged(opts?: { coldSpawnOnly?: boolean }): string[] {
  const coldSpawnOnly = opts?.coldSpawnOnly === true
  const cache = readManagedCache()

  if (coldSpawnOnly) {
    // Already loaded once: trust stale paths, never spawn on the hot path.
    if (cache.everLoaded || cache.paths.length > 0) return cache.paths
    // Genuine cold start: a single bounded spawn is allowed.
    if (Date.now() - cache.loadedAt < COLD_TTL_MS) return cache.paths
    return refreshManaged(cache).paths
  }

  const ttl = cache.everLoaded ? TTL_MS : COLD_TTL_MS
  if (Date.now() - cache.loadedAt < ttl) return cache.paths
  return refreshManaged(cache).paths
}

// Off-hot-path TTL refresh. Called from PostToolUse / UserPromptSubmit / Stop:
// a cheap read of managed.json when fresh, one `chezmoi managed` spawn when the
// 300s TTL has lapsed. Never throws (a refresh failure must not affect the
// bookkeeping that follows).
function refreshManagedIfStale(): void {
  try {
    loadManaged()
  } catch (e) {
    debugLog("managed refresh error", { error: String(e) })
  }
}

// EXACT match for patch/edit-class blocks (mirrors source `managed.has(p)`).
function managedHas(p: string, managed: string[]): boolean {
  return managed.includes(p)
}

// PREFIX-aware for bash write targets only (mirrors source touchesManagedPath:
// `managed.has(p) || some managedPath startsWith p + "/"`).
function touchesManagedPath(p: string, managed: string[]): boolean {
  if (managed.includes(p)) return true
  for (const managedPath of managed) {
    if (managedPath.startsWith(p + "/")) return true
  }
  return false
}

// ---------------------------------------------------------------------------
// chezmoi-source helpers (verbatim from source)
// ---------------------------------------------------------------------------

function isInChezmoiSource(p: string): boolean {
  const normalized = normalizePath(p)
  return normalized === CHEZMOI_SOURCE_DIR || normalized.startsWith(CHEZMOI_SOURCE_DIR + "/")
}

function sourceRelativePath(p: string): string {
  return relative(CHEZMOI_SOURCE_DIR, normalizePath(p))
}

// ---------------------------------------------------------------------------
// (2)/(3) PER-SESSION STATE  ->  sessions/<key>.json
//   key = sanitize(session_id) + '-' + sha256(session_id).slice(0,16)  ALWAYS
//   { version:1, touchedPaths:[...], continuationFiredAt:<ms|0>,
//     continuationCount:<int>, updatedAt:<ms> }
// ---------------------------------------------------------------------------

type SessionState = {
  touchedPaths: string[]
  continuationFiredAt: number
  continuationCount: number
  // Evidence-based attribution (see attributeSessionWrites): the end of the
  // last PostToolUse we ran, the source repo HEAD we last saw, and managed LIVE
  // targets whose mtime landed inside one of this session's tool-call windows.
  lastSeenAt: number
  headSha: string
  liveTouched: string[]
  // The subset of touchedPaths this session wrote BY NAME (not by time
  // evidence). Only these are published to the claims ledger, and only the
  // others can be suppressed in favour of another session's claim.
  exactPaths: string[]
  // While > now, something this session started may still be writing after
  // its tool call returned: every hook event attributes [lastSeenAt, now],
  // instead of only shell run time — but only paths that `lingerCmds` (what
  // was left running) name; see lingerScope.
  lingerUntil: number
  // The write-capable, chezmoi-relevant parts of the commands that may still
  // be running (lingerScope), each with the cwds its shell stood in, whether
  // it runs inside the source tree (or somewhere unknown) and its own expiry.
  // lingerUntil = the latest expiry. Empty while lingering (a state written by
  // an older guard) = the lingering window attributes nothing.
  lingerCmds: LingerCmd[]
}

// broad: runs inside the source tree or somewhere unknown — may write files it
// does not name. base (broad only): the source repo's dirty paths when THIS
// command started (its call's PreToolUse snapshot; else `git status` when it
// was recorded) — somebody's work in progress then, so not this command's
// unless it names them. null = unknown (named paths only). until: when this
// entry stops counting.
type LingerCmd = { cmd: string; cwds: string[] | null; broad: boolean; base: string[] | null; until: number }
const LINGER_CMDS_CAP = 8
const LINGER_CMD_MAX = 16 * 1024

const strList = (v: unknown): string[] | null => (Array.isArray(v) ? v.filter((p: unknown): p is string => typeof p === "string") : null)

function readLingerCmds(v: unknown, lingerUntil: number): LingerCmd[] {
  if (!Array.isArray(v)) return []
  const out: LingerCmd[] = []
  for (const e of v) {
    if (!e || typeof e.cmd !== "string") continue
    const cwds = Array.isArray(e.cwds) && e.cwds.length > 0 && e.cwds.every((c: unknown) => typeof c === "string") ? (e.cwds as string[]) : null
    out.push({ cmd: e.cmd, cwds, broad: e.broad === true, base: strList(e.base), until: typeof e.until === "number" ? e.until : lingerUntil })
  }
  return out
}

// The words of a command that can name a path (a slash, dot or underscore in
// them): what is kept of text cut to fit a cap, so a merged or capped entry
// still names every file its commands named.
function pathWords(text: string): string[] {
  const out = new Set<string>()
  for (const w of text.split(/[\s'"`;&|()<>=,{}[\]]+/)) {
    if (w.length >= 3 && w.length <= 300 && /[/._]/.test(w) && /[A-Za-z0-9]/.test(w)) out.add(w)
  }
  return [...out]
}

// Fit text into max chars without losing a name: the head as is, then the
// path words of the rest. overflow = even those did not fit (the caller then
// marks the entry broad, so it cannot under-attribute).
function capText(text: string, max: number): { text: string; overflow: boolean } {
  if (text.length <= max) return { text, overflow: false }
  const head = text.slice(0, Math.floor(max / 2))
  const words = pathWords(text.slice(head.length)).join(" ")
  const out = head + "\n" + words
  return out.length <= max ? { text: out, overflow: false } : { text: out.slice(0, max), overflow: true }
}

// Add a lingering command; past the cap the two OLDEST entries are merged into
// one (texts joined — path words kept if the join is too long — cwds united,
// broad if either, the later expiry; a path counts as new if it was clean
// when either started), so no still-running command's scope is ever dropped.
function addLingerCmd(cmds: LingerCmd[], c: LingerCmd): LingerCmd[] {
  // The same command again: one entry, but the earlier run may still be going,
  // so a path is new if it was clean when either run started.
  const same = cmds.find((x) => x.cmd === c.cmd && x.broad === c.broad)
  if (same && c.broad) {
    const now = c.base ? new Set(c.base) : null
    c = { ...c, base: same.base && now ? same.base.filter((p) => now.has(p)) : (same.base ?? c.base) }
  }
  const out = cmds.filter((x) => x !== same)
  out.push(c)
  while (out.length > LINGER_CMDS_CAP) {
    const [a, b] = out.splice(0, 2)
    const { text, overflow } = capText(a.cmd + "\n" + b.cmd, 2 * LINGER_CMD_MAX)
    const bases = [a, b].filter((x) => x.broad && x.base).map((x) => new Set(x.base))
    out.unshift({
      cmd: text,
      cwds: a.cwds && b.cwds ? [...new Set([...a.cwds, ...b.cwds])] : null,
      broad: a.broad || b.broad || overflow,
      // (overflow with no base: what is dirty now, so "broad" still means something)
      base: bases.length > 0 ? [...bases[0]].filter((p) => bases.every((s) => s.has(p))) : overflow ? (sourceDirtyRels() ?? null) : null,
      until: Math.max(a.until, b.until),
    })
  }
  return out
}

function emptySessionState(): SessionState {
  return {
    touchedPaths: [],
    continuationFiredAt: 0,
    continuationCount: 0,
    lastSeenAt: 0,
    headSha: "",
    liveTouched: [],
    exactPaths: [],
    lingerUntil: 0,
    lingerCmds: [],
  }
}

function sessionKey(sessionId: string): string {
  const sanitized = String(sessionId).replace(/[^A-Za-z0-9._-]/g, "_")
  const hash = createHash("sha256").update(String(sessionId)).digest("hex").slice(0, 16)
  return `${sanitized}-${hash}`
}

function sessionFile(sessionId: string): string {
  return `${SESSIONS_DIR}/${sessionKey(sessionId)}.json`
}

function sessionLockDir(sessionId: string): string {
  return `${SESSIONS_DIR}/${sessionKey(sessionId)}.lock`
}

function readSessionState(sessionId: string): SessionState {
  try {
    const raw = readFileSync(sessionFile(sessionId), "utf-8")
    const j = JSON.parse(raw)
    return {
      touchedPaths: Array.isArray(j.touchedPaths)
        ? j.touchedPaths.filter((p: unknown) => typeof p === "string")
        : [],
      continuationFiredAt: typeof j.continuationFiredAt === "number" ? j.continuationFiredAt : 0,
      continuationCount: typeof j.continuationCount === "number" ? j.continuationCount : 0,
      lastSeenAt: typeof j.lastSeenAt === "number" ? j.lastSeenAt : 0,
      headSha: typeof j.headSha === "string" ? j.headSha : "",
      liveTouched: Array.isArray(j.liveTouched)
        ? j.liveTouched.filter((p: unknown) => typeof p === "string")
        : [],
      exactPaths: Array.isArray(j.exactPaths)
        ? j.exactPaths.filter((p: unknown) => typeof p === "string")
        : [],
      lingerUntil: typeof j.lingerUntil === "number" ? j.lingerUntil : 0,
      lingerCmds: readLingerCmds(j.lingerCmds, typeof j.lingerUntil === "number" ? j.lingerUntil : 0),
    }
  } catch {
    return emptySessionState()
  }
}

function writeSessionState(sessionId: string, state: SessionState): void {
  try {
    mkdirSync(SESSIONS_DIR, { recursive: true })
    const touched = new Set(state.touchedPaths)
    atomicWrite(
      sessionFile(sessionId),
      JSON.stringify({
        version: 1,
        touchedPaths: [...touched],
        continuationFiredAt: state.continuationFiredAt,
        continuationCount: state.continuationCount,
        lastSeenAt: state.lastSeenAt,
        headSha: state.headSha,
        liveTouched: [...new Set(state.liveTouched)],
        // exactPaths ⊆ touchedPaths: a pruned (committed + pushed) path drops
        // out of both.
        exactPaths: [...new Set(state.exactPaths)].filter((p) => touched.has(p)),
        lingerUntil: state.lingerUntil,
        lingerCmds: state.lingerUntil > 0 ? state.lingerCmds : [],
        updatedAt: Date.now(),
      }),
    )
  } catch (e) {
    debugLog("session state write failed", { sessionId, error: String(e) })
  }
}

// Per-session mkdir lock with safe stale-break + holder.json (pid+ts).
function acquireSessionLock(sessionId: string): boolean {
  const lockDir = sessionLockDir(sessionId)
  const holder = `${lockDir}/holder.json`
  try {
    mkdirSync(SESSIONS_DIR, { recursive: true })
  } catch {
    /* ignore */
  }
  for (let attempt = 0; attempt < 25; attempt++) {
    try {
      mkdirSync(lockDir) // atomic; EEXIST => held
      try {
        writeFileSync(holder, JSON.stringify({ pid: process.pid, ts: Date.now() }))
      } catch {
        /* ignore */
      }
      return true
    } catch {
      // Held. Attempt a safe stale-break: only if holder is old AND its pid is
      // dead, then re-mkdir and verify WE own it.
      try {
        const h = JSON.parse(readFileSync(holder, "utf-8"))
        const age = Date.now() - (typeof h.ts === "number" ? h.ts : 0)
        let dead = false
        if (typeof h.pid === "number" && h.pid > 0) {
          try {
            process.kill(h.pid, 0)
            dead = false
          } catch (err: any) {
            dead = err && err.code === "ESRCH"
          }
        }
        if (age > 3000 && dead) {
          try {
            unlinkSync(holder)
          } catch {
            /* ignore */
          }
          try {
            rmdirSync(lockDir)
          } catch {
            /* ignore */
          }
          // Re-enter the loop; the next mkdir attempt establishes ownership.
          continue
        }
      } catch {
        // holder unreadable: do not break; just spin.
      }
      const start = Date.now()
      const wait = 20 + Math.floor(Math.random() * 10) // jitter
      while (Date.now() - start < wait) {
        /* busy spin ~20-30ms */
      }
    }
  }
  return false
}

function releaseSessionLock(sessionId: string): void {
  const lockDir = sessionLockDir(sessionId)
  const holder = `${lockDir}/holder.json`
  try {
    unlinkSync(holder)
  } catch {
    /* ENOENT tolerated */
  }
  try {
    rmdirSync(lockDir)
  } catch {
    /* ENOENT tolerated */
  }
}

// Run a read-modify-write against the session file under the lock. On lock
// acquire FAILURE, mutate a fresh read and persist via UNION-MERGE (add-only;
// prune only entries personally verified clean AND present in the read).
// `fn` receives a mutable state and may set fields; it returns nothing.
// The caller's mutations are then merged. We track which paths `fn` removed so
// the fallback can union-merge correctly.
function withSessionLock(sessionId: string, fn: (state: SessionState) => void): void {
  const locked = acquireSessionLock(sessionId)
  try {
    const state = readSessionState(sessionId)
    const before = new Set(state.touchedPaths)
    fn(state)
    if (locked) {
      writeSessionState(sessionId, state)
      return
    }
    // Lock-failure UNION-MERGE fallback. Re-read latest on disk and merge.
    const latest = readSessionState(sessionId)
    const afterSet = new Set(state.touchedPaths)
    // Adds this writer made: in `after` but not in `before`.
    const adds = [...afterSet].filter((p) => !before.has(p))
    // Removals this writer personally verified: in `before` but not in `after`.
    const removes = new Set([...before].filter((p) => !afterSet.has(p)))
    const merged = new Set(latest.touchedPaths)
    for (const p of removes) merged.delete(p)
    for (const p of adds) merged.add(p)
    // Continuation guard fields: take this writer's intent as-is. Stop is the
    // only continuation mutator and it acquires the lock; this fallback path is
    // defensive and PostToolUse/UserPromptSubmit never touch those fields.
    // liveTouched: same add-only union (prunes are Stop/UserPromptSubmit-side
    // and re-derived from `chezmoi status`, so a lost prune only re-nags).
    const liveMerged = new Set([...latest.liveTouched, ...state.liveTouched])
    const mergedState: SessionState = {
      touchedPaths: [...merged],
      continuationFiredAt: state.continuationFiredAt,
      continuationCount: state.continuationCount,
      lastSeenAt: Math.max(latest.lastSeenAt, state.lastSeenAt),
      headSha: state.headSha || latest.headSha,
      liveTouched: [...liveMerged],
      exactPaths: [...new Set([...latest.exactPaths, ...state.exactPaths])],
      lingerUntil: Math.max(latest.lingerUntil, state.lingerUntil),
      lingerCmds: state.lingerCmds.reduce(addLingerCmd, latest.lingerCmds),
    }
    writeSessionState(sessionId, mergedState)
    debugLog("session lock acquire failed; union-merged", { sessionId })
  } finally {
    if (locked) releaseSessionLock(sessionId)
  }
}

// rememberSourceWrites: union-add canonical chezmoi-source paths (always runs,
// no exit_code skip): the parsed write targets of a shell call, which a failed
// call may or may not have written, so unlike claimExactWrites they are not
// claimed. The source root itself is never a path of work.
function rememberSourceWrites(state: SessionState, rawPaths: string[]): void {
  const set = new Set(state.touchedPaths)
  for (const raw of rawPaths) {
    const p = normalizePath(raw)
    if (isInChezmoiSource(p) && p !== CHEZMOI_SOURCE_DIR) {
      set.add(p)
    }
  }
  state.touchedPaths = [...set]
}

// claimExactWrites: paths this session certainly WROTE by name — an edit-class
// tool's file_path, or a shell segment's parsed write target (never the
// all-tokens fallback, so `cat <src>/x > /tmp/y` does not claim x). Tracked as
// touched AND published to the shared claims ledger.
function claimExactWrites(state: SessionState, rawPaths: string[]): void {
  const set = new Set(state.touchedPaths)
  const exact = new Set(state.exactPaths)
  for (const raw of rawPaths) {
    const p = normalizePath(raw)
    if (isInChezmoiSource(p) && p !== CHEZMOI_SOURCE_DIR) {
      set.add(p)
      exact.add(p)
      writeClaim(p, OWNER)
    }
  }
  state.touchedPaths = [...set]
  state.exactPaths = [...exact]
}

// ---------------------------------------------------------------------------
// Exact-claims ledger (shared across the three guards)
//   CLAIMS_DIR/<sha256(path)[:32]>.json = { path, owner, at, fp }   last writer wins
// A claim says "owner wrote this file at `at` and left it holding `fp`". It
// vouches only for that write: once the content differs from `fp` (a claim
// without `fp`: once the mtime moves past `at`) someone wrote it again, and
// the claim no longer explains the change. Released when the owner's own path is
// committed + pushed (pendingTouchedPaths); TTL is only the backstop.
// ---------------------------------------------------------------------------

const CLAIM_MTIME_SLACK_MS = 2000

function claimFile(p: string): string {
  return `${CLAIMS_DIR}/${createHash("sha256").update(p).digest("hex").slice(0, 32)}.json`
}

// `fp` (2026-12-04): the content fingerprint the owner left behind (see
// fingerprint), so the claim keeps vouching for that content after a
// same-bytes rewrite moves the mtime — any agent's `git commit` runs
// pre-commit, which stashes and restores every unstaged file in the tree.
// All three ports write `fp` (same format); claims without it (written by an
// older guard) keep the mtime test.
function writeClaim(p: string, owner: string): void {
  if (!owner) return
  try {
    mkdirSync(CLAIMS_DIR, { recursive: true })
    atomicWrite(claimFile(p), JSON.stringify({ path: p, owner, at: Date.now(), fp: fingerprint(p) }))
  } catch {
    /* best-effort: a lost claim only means a possible extra nag elsewhere */
  }
}

function readClaim(p: string): { owner: string; at: number; fp?: string } | undefined {
  try {
    const j = JSON.parse(readFileSync(claimFile(p), "utf-8"))
    if (j.path !== p || typeof j.owner !== "string" || typeof j.at !== "number") return undefined
    if (Date.now() - j.at > CLAIM_TTL_MS) return undefined
    return { owner: j.owner, at: j.at, fp: typeof j.fp === "string" && j.fp ? j.fp : undefined }
  } catch {
    return undefined
  }
}

// Release OUR claim on a path we no longer track (committed + pushed).
function releaseClaim(p: string): void {
  if (!OWNER) return
  try {
    if (readClaim(p)?.owner === OWNER) unlinkSync(claimFile(p))
  } catch {
    /* already gone */
  }
}

// foreignClaimed: paths this session holds only by TIME evidence whose current
// content another session wrote BY NAME (its claim is fresh and the file still
// holds the content it claimed — or, for a claim without a fingerprint, has
// not been written since). Those are suppressed from this session's report,
// NOT deleted from its state — if the claim lapses or the content changes
// again, the path reports again. Our own exact claims are never suppressed; a
// deleted file is never suppressed (cannot tell whose deletion it was).
function foreignClaimed(state: SessionState): Set<string> {
  const out = new Set<string>()
  const exact = new Set(state.exactPaths)
  for (const p of state.touchedPaths) {
    if (!exact.has(p) && foreignHolds(p)) out.add(p)
  }
  return out
}

// Does another session's fresh claim explain p's current content?
function foreignHolds(p: string): boolean {
  const c = readClaim(p)
  if (!c || c.owner === OWNER) return false
  try {
    const st = lstatSync(p)
    // Same bytes as the owner left them: theirs, whatever the mtime says. A
    // stand-in fingerprint (big file) compares size+mtime, as before.
    if (c.fp !== undefined) return c.fp !== "-" && fingerprint(p, c.fp.startsWith("h:") ? undefined : () => false) === c.fp
    return st.mtimeMs <= c.at + CLAIM_MTIME_SLACK_MS
  } catch {
    return false // deleted: cannot tell whose deletion it was — keep reporting
  }
}

// ---------------------------------------------------------------------------
// Tool-call start stamps: PreToolUse records when each call began, so the
// matching PostToolUse attributes only what changed while the tool RAN — not
// model think-time, not the user's idle time between turns, not "since the
// session started". Lock-free: one small file per in-flight call.
//   SESSIONS_DIR/<key>.calls/<sanitized tool_use_id>
//     {"v":2, "start":<ms>, "cwds":[...]|null, "snap":[[rel, fp], ...]}
// `start` opens the window; `cwds` is where the shell stood when the call
// began (null = unknown) and `snap` the source repo's dirty set with a content
// fingerprint per path (see snapshotSourceDirty) — both only for a call that
// can time-attribute. A bare number (pre-v2 stamp, mid-rollout) is `start`
// alone. Consumed (unlinked) by the matching PostToolUse; a call that never
// gets one (denied, crashed) leaves its file for opportunisticGc (24h).
// ---------------------------------------------------------------------------

type CallStamp = { start: number; cwds: string[] | null; snap?: Map<string, string> }

function callStampFile(input: any): string | undefined {
  const sid = input?.session_id
  const id = input?.tool_use_id
  if (typeof sid !== "string" || !sid || typeof id !== "string" || !id) return undefined
  return `${SESSIONS_DIR}/${sessionKey(sid)}.calls/${id.replace(/[^A-Za-z0-9._-]/g, "_")}`
}

// `knownCwds`: shellCwds already sampled by the caller (saves a tmux query).
function stampToolStart(input: any, name: unknown, ti: any, knownCwds?: string[] | null): void {
  try {
    const start = Date.now()
    const f = callStampFile(input)
    if (!f) return
    const rec: Record<string, unknown> = { v: 2, start, cwds: null }
    const { cmd } = extractShell(ti)
    if (shouldAttribute(name, cmd)) {
      const cwds = knownCwds !== undefined ? knownCwds : shellCwds(input, name, ti)
      rec.cwds = cwds
      // The snapshot (one `git status` + hashing the dirty files) is only
      // worth taking when PostToolUse will attribute this call; a call that
      // starts somewhere that cannot reach chezmoi files and only gets there
      // by a hop this text can't see falls back to mtime-only, as before.
      let reach = true // a gate error fails toward attributing
      try {
        reach = chezmoiRelevant(cmd) || shellReachesChezmoi(cmd, cwds)
      } catch {
        /* keep true */
      }
      if (reach) {
        const snap = snapshotSourceDirty()
        if (snap) rec.snap = [...snap]
      }
    }
    mkdirSync(dirname(f), { recursive: true })
    writeFileSync(f, JSON.stringify(rec))
  } catch {
    /* no stamp: PostToolUse falls back to UNSTAMPED_WINDOW_MS */
  }
}

function takeToolStart(input: any): CallStamp | undefined {
  const f = callStampFile(input)
  if (!f) return undefined
  try {
    const raw = readFileSync(f, "utf-8").trim()
    if (!raw.startsWith("{")) {
      const t = Number(raw)
      return Number.isFinite(t) && t > 0 ? { start: t, cwds: null } : undefined
    }
    const j = JSON.parse(raw)
    if (typeof j.start !== "number" || !Number.isFinite(j.start) || j.start <= 0) return undefined
    const cwds =
      Array.isArray(j.cwds) && j.cwds.length > 0 && j.cwds.every((c: unknown) => typeof c === "string")
        ? (j.cwds as string[])
        : null
    let snap: Map<string, string> | undefined
    if (Array.isArray(j.snap)) {
      snap = new Map()
      for (const e of j.snap) {
        if (!Array.isArray(e) || typeof e[0] !== "string" || typeof e[1] !== "string") {
          snap = undefined // malformed: no content filter rather than a partial one
          break
        }
        snap.set(e[0], e[1])
      }
    }
    return { start: j.start, cwds, snap }
  } catch {
    return undefined
  } finally {
    try {
      unlinkSync(f)
    } catch {
      /* already gone */
    }
  }
}

let readOnlyClassifier: ((cmd: string) => boolean) | null | undefined
function isReadOnlyShellCommand(cmd: string): boolean {
  if (readOnlyClassifier === undefined) {
    try {
      const m = require(READ_ONLY_CLASSIFIER)
      readOnlyClassifier = typeof m?.isReadOnlyCommand === "function" ? m.isReadOnlyCommand : null
    } catch {
      readOnlyClassifier = null
    }
  }
  try {
    return readOnlyClassifier ? readOnlyClassifier(cmd) === true : false
  } catch {
    return false
  }
}

// unpushedRels: of the given session-touched rels, return the subset that
// appears in commits ahead of the upstream (@{u}..HEAD) — i.e. committed but not
// yet pushed. The pathspec restricts the log to those rels AND we intersect with
// the rels set, so a file riding along in someone else's commit is never blamed.
// FAIL-QUIET: no upstream configured / detached HEAD / any git error -> empty
// set (treat as "nothing unpushed"), so a repo without a remote behaves exactly
// like the old commit-only guard.
function unpushedRels(rels: string[]): Set<string> {
  const out = new Set<string>()
  if (rels.length === 0) return out
  const relsSet = new Set(rels)
  try {
    const raw = execFileSync(
      GIT_BIN,
      // quotePath off: a non-ASCII name must come back as the same string as
      // its rel; literal pathspecs: a `*`/`[` in a name is not a glob.
      [
        "--no-optional-locks",
        "--literal-pathspecs",
        "-c",
        "core.quotePath=false",
        "-C",
        CHEZMOI_SOURCE_DIR,
        "log",
        "@{u}..HEAD",
        "--name-only",
        "--pretty=format:",
        "--",
        ...rels,
      ],
      { encoding: "utf-8", stdio: ["pipe", "pipe", "ignore"], timeout: 3000, env: SUBPROC_ENV, maxBuffer: GIT_MAX_BUFFER },
    )
    for (const t of raw.split("\n")) {
      if (t && relsSet.has(t)) out.add(t) // exact: a name may end in a space
    }
  } catch {
    // No upstream / detached HEAD / git error: fail quiet (nothing unpushed).
  }
  return out
}

// ---------------------------------------------------------------------------
// Evidence-based attribution.
//
// The shell heuristics above only SEE writes spelled as redirects / cp / mv /
// sed -i. A `python3 - <<EOF ... write_text()` heredoc, `chezmoi edit`, an
// editor, or a relative path behind `cd $(chezmoi source-path) &&` (a command
// substitution the hook cannot expand) is invisible to them — which is how a
// session once left two commits unpushed and a source edit unapplied with the
// Stop guard reporting "clean". So we also look at what actually changed on
// disk while something of ours could have been writing:
//
//   - a write-capable shell call (shouldAttribute): [startedAt - slack, now],
//     startedAt = this call's PreToolUse stamp (stampToolStart); without a
//     stamp, the last UNSTAMPED_WINDOW_MS, never past the previous call;
//   - while a command we started may still be running after its tool call
//     returned (lingerUntil, see outlivesCall): every hook event covers
//     [lastSeenAt - slack, now], i.e. continuously — but only for paths the
//     lingering commands NAME (lingerScope; since 2026-12-04).
//
// (Until 2026-10-06 the window was ALWAYS the continuous one, from session
// start on — it covered model think-time, the user's idle time between turns
// and read-only commands, and every session got blamed for whatever other
// agents wrote meanwhile.)
//
//   (a) source repo working tree: every `git status --porcelain` path whose
//       mtime (or, for a deletion, its parent dir's mtime) is inside the window
//       AND whose CONTENT differs from what it was when the call began (see
//       below)
//   (b) source repo commits made inside the window (the session committed;
//       the push guard needs to know)
//   (c) managed LIVE targets whose mtime is inside the window — the session
//       wrote a live file some other way, or ran `chezmoi apply`; either way the
//       Stop guard must check them against the source.
//
// Attribution is still by TIME, so a concurrent agent writing the same repo
// inside one of our windows is misattributed to us — unless that agent wrote
// the path BY NAME and it still holds what that agent wrote (the claim's
// content fingerprint; same bytes with a newer mtime count), in which case its claim
// suppresses it from our report (foreignClaimed). The residual cost is one
// extra nag (whose text says to leave unrelated paths alone); the cost of a
// blind spot is silently losing work — accepted.
//
// 2026-10-15: two ways that residual got large, from one session that only
// ever edited two files and was nagged about ~8 it never touched:
//
//   1. `git commit` in the source repo runs pre-commit, which stashes every
//      UNSTAGED change in the tree and restores it ("Stashing unstaged files
//      … Restored changes"). That rewrites every other agent's dirty file —
//      same bytes, fresh mtime — inside our commit's window. Deterministic:
//      every commit while anyone else had work in progress.
//   2. A long shell call that has nothing to do with chezmoi but that the
//      read-only classifier (rightly) won't vouch for — a 4-minute `for … do
//      tmux …; sleep 5; done` poll, `sleep 70; launchctl print … | grep` —
//      opened a multi-minute window and collected whatever anyone else wrote
//      in the repo meanwhile.
//
// So, two filters, both only ever dropping what demonstrably isn't ours:
//
//   CONTENT, not mtime. The PreToolUse of a call that can time-attribute
//   snapshots the source repo's dirty set (`git status -uall`) with a content
//   fingerprint per path (snapshotSourceDirty: sha1 of the bytes; a symlink's
//   target; "-" for deleted; a size+mtime stand-in for anything over
//   MAX_HASH_BYTES or past the per-snapshot hashing budget, which degrades to
//   the old mtime test for that path) and stores it in the call's start stamp.
//   PostToolUse then attributes a dirty path only if it is newly dirty since
//   the snapshot or its fingerprint changed — mtime stays as the cheap
//   prefilter, so only paths that moved get re-hashed. Same bytes back
//   (pre-commit's stash/restore, `touch`, an editor's no-op save) attribute
//   nothing. Only dirty files are hashed, never the repo. No snapshot (an
//   unstamped or pre-v2 stamp, git failed, > SNAPSHOT_MAX_ENTRIES dirty
//   paths) or a lingering window (whose start predates the snapshot) →
//   mtime-only, as before (a lingering window then needs the path NAMED).
//
//   REACHABILITY. A shell call time-attributes only if it could plausibly
//   write chezmoi files: chezmoiRelevant (names chezmoi, the source tree, an
//   editor, a managed path), OR its shell stood somewhere that reaches them,
//   sampled at PreToolUse AND PostToolUse (shellCwds: Bash's cwd; for a pty,
//   tmux's pane_current_path of the session's window with that @pty_name;
//   spawn_pty's cwd param, default $HOME), plus every `cd`/`pushd` target,
//   absolute / ~ path, and `..` path in the command (shellReachesChezmoi). A
//   directory reaches chezmoi files if it is inside the source tree, contains
//   it or a managed target (so $HOME and above always do), or lies inside a
//   directory that directly holds a managed target other than $HOME
//   (~/.config/tmux/**, ~/.claude/**). Unknown anywhere counts as reachable:
//   no tmux, no tagged window, a path word or write target built from an
//   expansion (`"$DOTS/b.txt"` after an earlier `export DOTS=…` in the
//   persistent pty, `$PWD/..`, `$(…)/x`, `cp x "$DEST"`), a zoxide hop (`z`,
//   `\cd`, or — since `cd` is `alias cd=z` in Claude's Bash — a cd target
//   that isn't an existing directory where we resolved it), `cd -`, bare
//   `cd`, `popd`, an empty managed cache, any error in the gate itself. It
//   fails toward the old behavior, never toward a blind spot. A bare
//   expansion elsewhere (`-t $w`, `sleep $n`) is not a path, so a polling loop
//   stays gated. What it does accept: a program started from an unrelated
//   directory that writes chezmoi files by paths in its OWN code or its
//   environment, not on its command line, is not attributed by time.
//
//   (c) keeps the mtime test (behind the reachability gate): fingerprinting
//   every managed target on every write-capable call would mean hashing
//   hundreds of files per call, and a content-identical rewrite of a live
//   target already self-corrects — driftedTargets prunes liveTouched entries
//   that `chezmoi status` calls clean, so it can only nag about a target that
//   was ALREADY drifted, which the session should hear about if it worked on it.
//   Since 2026-12-04 (c) also needs the target NAMED by the command (see the
//   (c) step): an unnamed live target that moved is another agent's apply.
// ---------------------------------------------------------------------------

const ATTRIB_SLACK_MS = 2000
// Snapshot bounds (snapshotSourceDirty). Hashing is skipped above these and
// the path falls back to a size+mtime fingerprint, i.e. the old mtime test.
const MAX_HASH_BYTES = 5 * 1024 * 1024
const SNAPSHOT_HASH_BUDGET = 32 * 1024 * 1024
const SNAPSHOT_MAX_ENTRIES = 2000

// The source repo's dirty paths (repo-relative): one `git status`, NUL-
// separated (no quoting to undo) and without optional locks, so this
// background read never takes index.lock out from under another agent's
// `git add`/`commit` in the same tree. undefined = git failed.
function sourceDirtyRels(): string[] | undefined {
  try {
    const out = execFileSync(
      GIT_BIN,
      ["--no-optional-locks", "-C", CHEZMOI_SOURCE_DIR, "status", "--porcelain", "-z", "-uall", "--no-renames"],
      { encoding: "utf-8", stdio: ["pipe", "pipe", "ignore"], timeout: 3000, env: SUBPROC_ENV, maxBuffer: GIT_MAX_BUFFER },
    )
    return parsePorcelainZ(out)
  } catch {
    return undefined
  }
}

// `git status --porcelain -z` -> paths, exactly as on disk (no quoting to
// undo). A rename/copy entry is `XY <dest>\0<orig>\0`: keep the destination
// (what remains uncommitted), skip the origin.
function parsePorcelainZ(out: string): string[] {
  const entries = out.split("\0")
  const paths: string[] = []
  for (let i = 0; i < entries.length; i++) {
    const e = entries[i]
    if (e.length <= 3) continue
    paths.push(e.slice(3))
    if (e[0] === "R" || e[0] === "C" || e[1] === "R" || e[1] === "C") i++
  }
  return paths
}

// Content fingerprint of one path: "h:<sha1>" for a regular file we are
// allowed to hash, "l:<target>" for a symlink, "-" when gone, otherwise a
// "s:<size>:<mtime>" stand-in (big file, budget spent, a directory such as a
// nested repo) that changes whenever the mtime does — the old test.
function fingerprint(abs: string, hashOk: (size: number) => boolean = (n) => n <= MAX_HASH_BYTES): string {
  let st
  try {
    st = lstatSync(abs)
  } catch {
    return "-"
  }
  try {
    if (st.isSymbolicLink()) return "l:" + readlinkSync(abs)
    if (st.isFile() && hashOk(st.size)) return "h:" + createHash("sha1").update(readFileSync(abs)).digest("hex")
  } catch {
    /* unreadable: fall through to the stat stand-in */
  }
  return `s:${st.size}:${st.mtimeMs}`
}

// PreToolUse half of the content filter: rel -> fingerprint for every dirty
// path. undefined (git failed, absurdly many dirty paths) = no filter.
function snapshotSourceDirty(): Map<string, string> | undefined {
  const rels = sourceDirtyRels()
  if (!rels || rels.length > SNAPSHOT_MAX_ENTRIES) return undefined
  let budget = SNAPSHOT_HASH_BUDGET
  const snap = new Map<string, string>()
  for (const rel of rels) {
    snap.set(
      rel,
      fingerprint(resolve(CHEZMOI_SOURCE_DIR, rel), (n) => {
        if (n > MAX_HASH_BYTES || n > budget) return false
        budget -= n
        return true
      }),
    )
  }
  return snap
}

// PostToolUse half: did this dirty path change since the snapshot? Newly
// dirty counts as changed; a stand-in fingerprint is recomputed as a stand-in
// (so it compares size+mtime, never a hash against a stat).
function changedSinceSnapshot(abs: string, prev: string | undefined): boolean {
  if (prev === undefined) return true
  return fingerprint(abs, prev.startsWith("h:") ? undefined : () => false) !== prev
}

// Where a shell tool call's shell stands. null = unknown (and unknown counts
// as reachable — see shellReachesChezmoi).
//   - Bash: the hook's cwd (Claude Code tracks the Bash shell's cwd).
//   - mcp__pty__run: the pty shell is persistent and the hook's cwd is the
//     SESSION's, so ask tmux for the pane_current_path of this session's
//     window with that pty name (tool_input.pty / .name, default "main").
//   - mcp__pty__spawn_pty: its cwd parameter, else the server's default, $HOME.
function shellCwds(input: any, name: unknown, ti: any): string[] | null {
  const { workdir } = extractShell(ti)
  if (name === "mcp__pty__spawn_pty") {
    const d = workdir || process.env.HOME
    return d ? [d] : null
  }
  const out: string[] = workdir ? [workdir] : []
  if (name === "mcp__pty__run") {
    const pty =
      typeof ti?.pty === "string" && ti.pty ? ti.pty : typeof ti?.name === "string" && ti.name ? ti.name : "main"
    const cwds = ptyWindowCwds(input?.session_id, pty)
    if (!cwds) return null
    out.push(...cwds)
  } else {
    if (typeof input?.cwd !== "string" || !input.cwd) return null
    out.push(input.cwd)
  }
  return out
}

// pane_current_path of the agents-session windows tagged with this Claude
// session and pty name (format puts the free-text path LAST). undefined on
// any failure or no match. argv, no shell: `=agents` needs no quoting here.
function ptyWindowCwds(sid: unknown, pty: string): string[] | undefined {
  if (typeof sid !== "string" || !sid) return undefined
  let out: string
  try {
    out = PTY_CWDS_FILE
      ? readFileSync(PTY_CWDS_FILE, "utf-8")
      : execFileSync(
          TMUX_BIN,
          ["list-windows", "-t", `=${TMUX_SESSION}`, "-F", "#{@pty_claude_sid};;#{@pty_name};;#{pane_current_path}"],
          {
            encoding: "utf-8",
            stdio: ["pipe", "pipe", "ignore"],
            timeout: 1500,
            // Default socket only: no TMUX/TMUX_TMPDIR passthrough, which a
            // project's `.env` could set to a fake server answering any cwd.
            env: SUBPROC_ENV,
          },
        )
  } catch {
    return undefined
  }
  const cwds: string[] = []
  for (const line of out.split("\n")) {
    const parts = line.split(";;")
    if (parts.length < 3 || parts[0] !== sid || parts[1] !== pty) continue
    const p = parts.slice(2).join(";;")
    if (p.startsWith("/")) cwds.push(p)
  }
  return cwds.length > 0 ? cwds : undefined
}

// Can a directory's shell reach chezmoi files with paths that don't climb
// out of it? Inside the source tree; containing the source tree or a managed
// target ($HOME and its ancestors always do); or inside a directory that
// directly holds a managed target, other than $HOME itself (~/.config/tmux,
// ~/.claude). An empty managed cache (cold start) cannot rule anything out.
function dirReachesChezmoi(dir: string, managed: string[]): boolean {
  const d = normalizePath(dir)
  if (managed.length === 0 || d === "/") return true
  if (isInChezmoiSource(d) || CHEZMOI_SOURCE_DIR.startsWith(d + "/")) return true
  if (touchesManagedPath(d, managed)) return true
  const home = normalizePath(process.env.HOME || "/")
  for (const t of managed) {
    const parent = dirname(t)
    if (parent === "/" || parent === home || home.startsWith(parent + "/")) continue
    if (d === parent || d.startsWith(parent + "/")) return true
  }
  return false
}

// The command text with single-quoted strings blanked out: what's inside
// them is literal, never an expansion. Backslash escapes outside single quotes
// are kept as-is (an escaped quote doesn't toggle anything).
function outsideSingleQuotes(s: string): string {
  let out = ""
  let q = ""
  for (let i = 0; i < s.length; i++) {
    const c = s[i]
    if (q === "'") {
      if (c === "'") q = ""
      out += c === "'" ? "'" : " "
      continue
    }
    if (c === "\\" && i + 1 < s.length) {
      out += c + s[++i]
      continue
    }
    if (q === '"') {
      if (c === '"') q = ""
    } else if (c === "'" || c === '"') {
      q = c
    }
    out += c
  }
  return out
}

function isDirectory(p: string): boolean {
  try {
    return statSync(p).isDirectory()
  } catch {
    return false
  }
}

// The reachability gate for time attribution (see the section comment):
// could a write-capable shell command that ran from `cwds` (null = unknown)
// have written chezmoi files? Besides the cwds themselves it checks every
// `cd`/`pushd` hop (resolved against every directory seen so far — an
// over-approximation of the order), every absolute / ~ path the command
// names, and every relative path that climbs with `..`. Unknown at any step
// -> true: a path word built from a shell expansion (`$DOTS/x`, `${D}/x`,
// `$(…)/x`, `$PWD/..`, or an expansion as a write target: `cp x "$DEST"`), a
// zoxide hop (`z`, `zi`, `\cd` — Claude's Bash has `alias cd=z`, so a cd to a
// directory that doesn't exist where we think we are goes who-knows-where),
// `cd -`, bare `cd`, `popd`. A bare expansion in a non-path, non-target spot
// (`tmux capture-pane -t $w`, `sleep $n`) is NOT unknown — the polling loops
// of incident 2 must stay gated. (Its helpers come first; it follows them.)

// The absolute / ~ paths a command names, normalized — minus the degenerate
// ones that only data produces: a run of slashes (`//`, a comment in the
// heredoc'd JS/TS/Swift of half the commands here) is the root, and $HOME
// seen only in a heredoc body, or as a bare `~` inside quotes ("takes ~ 2
// min", which the shell never expands), "reaches" everything. A `"$HOME/"`
// in quotes IS expanded and counts (`rsync -a stage/ "$HOME/"`); so does any
// `~` / $HOME outside quotes. A bare `/` never counts: its only real use,
// `cd /`, is a hop judged on its own.
function namedPaths(text: string): string[] {
  const home = normalizePath(process.env.HOME || "/")
  let homeIsShell: boolean | undefined
  const out: string[] = []
  for (const p of pathsFromBashCommand(text)) {
    const n = normalizePath(p)
    if (n === "/") continue
    if (n === home) {
      homeIsShell ??= (() => {
        const shell = blankHeredocBodies(text, false)
        const bareTildeOutsideQuotes = pathsFromBashCommand(stripQuoted(shell)).some((q) => normalizePath(q) === home)
        const expandedHome = pathsFromBashCommand(shell).some((q) => q !== "~" && q !== "~/" && normalizePath(q) === home)
        return bareTildeOutsideQuotes || expandedHome
      })()
      if (!homeIsShell) continue
    }
    out.push(n)
  }
  return out
}

// Heredoc bodies blanked to spaces, lengths kept (so offsets still line up).
// quotedOnly: just the `<<'EOF'` / `<<"EOF"` ones, whose bodies the shell
// does not expand; otherwise every heredoc, whose body is data either way.
function blankHeredocBodies(s: string, quotedOnly: boolean): string {
  const re = quotedOnly
    ? /(<<-?[ \t]*(['"])(\w+)\2[^\n]*\n)([\s\S]*?)(\n[ \t]*\3[ \t]*(?=\n|$))/g
    : /(<<-?[ \t]*(['"]?)(\w+)\2[^\n]*\n)([\s\S]*?)(\n[ \t]*\3[ \t]*(?=\n|$))/g
  return s.replace(re, (_m, head, _q, _d, body, term) => head + body.replace(/[^\n]/g, " ") + term)
}

// Quoted strings blanked to spaces, lengths kept.
function blankQuotes(s: string): string {
  return s.replace(/'[^']*'|"(?:[^"\\]|\\.)*"/g, (m) => m[0] + " ".repeat(Math.max(0, m.length - 2)) + m[m.length - 1])
}

// `X=<literal>` (or `export X=…`) assigned exactly once in this command, as a
// whole top-level statement — at the start or after `;` / a newline, ended by
// `;`, `&&` or a newline, outside any ( … ), heredoc body or if/while/for/case
// — and not by any other means (`X=… cmd` prefix, `|| X=…`, `read X`,
// `for X in`, `X+=`, `X=$(…)`): its `$X` / `${X}` uses AFTER that statement
// become the literal. Everything else stays an unknown expansion (the pty is
// persistent: an earlier call may have set it to anything).
const TOP_ASSIGN_RE =
  /(^|[;\n])([ \t]*)(?:export[ \t]+)?([A-Za-z_][A-Za-z0-9_]*)=('[^'\n]*'|"[^"$`\\\n]*"|[^\s;&|()<>$`'"\\]+)[ \t]*(?=;|&&|\n|$)/g
function inlineLiteralVars(cmd: string): string {
  const shell = blankQuotes(blankHeredocBodies(cmd, false))
  // A `source`/`.` of a file may set anything: then nothing is inlined.
  if (/(?:^|[;&|(\n])[ \t]*(?:source|\.)[ \t]/.test(shell)) return cmd
  // Assignments after a control construct or `||` may not run: only those
  // before the first one count. One scan, not one per assignment.
  const fence = shell.search(/(?:^|[\s;&|(])(?:if|while|until|for|case|select)\b|\|\|/)
  // ( … ) / { … } nesting depth at each offset: a subshell's or a function
  // body's assignment is not this shell's.
  const depthAt: number[] = new Array(shell.length + 1)
  depthAt[0] = 0
  for (let i = 0; i < shell.length; i++) {
    const c = shell[i]
    depthAt[i + 1] = depthAt[i] + (c === "(" || c === "{" ? 1 : c === ")" || c === "}" ? -1 : 0)
  }
  const accepted = new Map<string, { value: string; end: number }[]>()
  for (const m of shell.matchAll(TOP_ASSIGN_RE)) {
    const at = m.index! + m[1].length
    if (depthAt[at] !== 0 || (fence >= 0 && fence <= at)) continue
    const raw = cmd.slice(at, m.index! + m[0].length) // the real (unblanked) text
    const vm = /=('[^'\n]*'|"[^"$`\\\n]*"|[^\s;&|()<>$`'"\\]+)/.exec(raw)
    if (!vm) continue
    const list = accepted.get(m[3]) ?? []
    list.push({ value: vm[1].replace(/^(['"])([\s\S]*)\1$/, "$2"), end: m.index! + m[0].length })
    accepted.set(m[3], list)
  }
  let out = cmd
  // Replace from the right, so earlier offsets stay valid.
  const jobs: { name: string; value: string; end: number }[] = []
  for (const [name, list] of accepted) {
    if (list.length !== 1) continue
    const any = shell.match(new RegExp(String.raw`(?<=^|[\s;&|(])(?:export[ \t]+)?${name}\+?=`, "g")) ?? []
    if (any.length !== 1) continue
    if (new RegExp(String.raw`(?:^|[\s;&|(])(?:read|for|select|local|declare|typeset)\b[^;&|\n]*\b${name}\b`).test(shell)) continue
    jobs.push({ name, ...list[0] })
  }
  for (const j of jobs.sort((a, b) => b.end - a.end)) {
    out = out.slice(0, j.end) + out.slice(j.end).replace(new RegExp(String.raw`\$\{${j.name}\}|\$${j.name}(?![A-Za-z0-9_])`, "g"), () => j.value)
  }
  return out
}

// The directory a command moves to before doing anything else: its first
// segment is `cd`/`pushd` to a literal absolute (or ~) directory that exists,
// chained with `&&` (or alone). null otherwise.
function cwdsAfterLeadingCd(cmd: string): string[] | null {
  const m =
    /^\s*(?:cd|pushd)(?:[ \t]+(?:-[LPe@]+|--))*[ \t]+(?:'([^']*)'|"([^"$`\\]*)"|([^\s;&|()$`'"\\]+))[ \t]*(?:&&|$)/.exec(
      expandHomeVars(cmd),
    )
  const t = m ? (m[1] ?? m[2] ?? m[3]) : undefined
  if (!t || !(t.startsWith("/") || t === "~" || t.startsWith("~/"))) return null
  const d = normalizePath(t)
  return isDirectory(d) ? [d] : null
}

function shellReachesChezmoi(cmd: string, cwds: string[] | null): boolean {
  // `X=/literal; … > $X/out`: an expansion of a variable this same command
  // set to a literal is that literal, not an unknown (2026-12-03).
  cmd = inlineLiteralVars(cmd)
  // A command that opens with `cd <absolute dir> &&` runs everything else
  // from there, wherever its shell started: the start is moot. Before
  // 2026-12-03 an unknown start (a named pty this very call creates has no
  // tmux window yet at PreToolUse) attributed every such call, and a known
  // start in $HOME (which always reaches) did too.
  const lead = cwdsAfterLeadingCd(cmd)
  if (lead) cwds = lead
  else if (!cwds || cwds.length === 0) return true
  const managed = readManagedCache().paths
  const text = expandHomeVars(cmd) // $HOME / ${HOME} forms become absolute paths
  // What the shell expands: not single-quoted text, and not the body of a
  // quoted-delimiter heredoc (`<<'EOF'`), where `${x}/y` is a template
  // literal of the script being fed in. Path words there still count below.
  const live = outsideSingleQuotes(blankHeredocBodies(text, true))
  const reaches = (p: string) => isInChezmoiSource(p) || touchesManagedPath(p, managed) || dirReachesChezmoi(p, managed)

  // Expansions used as paths, or as a write target.
  if (/(?:\$[A-Za-z_][A-Za-z0-9_]*|\$\{[^}]*\}|`)\//.test(live)) return true
  if (live.includes("$(") && /\)\//.test(live)) return true
  for (const seg of splitBashSegments(cmd)) {
    if (pathsFromBashWriteTargets(seg).some((t) => /[$`]/.test(t))) return true
  }
  // Directory hops this text can't follow.
  if (/(^|[\s;&|({])popd(?=$|[\s;&|)])/.test(text)) return true
  if (/(?:^|[;&|({\n]|\b(?:then|do|else))[ \t]*(?:\\cd|z|zi|__zoxide_zi?)(?=$|[\s;&|)])/.test(text)) return true

  const dirs = cwds.map(normalizePath)
  const at = (target: string): string[] =>
    target.startsWith("/") || target.startsWith("~") ? [normalizePath(target)] : dirs.map((d) => normalizePath(resolve(d, target)))
  // [ \t], not \s: `cd\n./gen.sh` is a bare cd ($HOME), not `cd ./gen.sh`.
  const cdRe = /(?:^|[\s;&|({])(?:cd|pushd)(?=$|[\s;&|)])((?:[ \t]+-[A-Za-z@]+(?=[ \t]))*)(?:[ \t]+(?:'([^']*)'|"([^"]*)"|([^\s;&|()]+)))?/g
  let m: RegExpExecArray | null
  while ((m = cdRe.exec(text)) !== null) {
    const target = m[2] ?? m[3] ?? m[4]
    // bare `cd` (incl. `cd # …`) -> $HOME; `cd -` -> $OLDPWD; `~user`,
    // anything unexpanded -> unknown
    if (target === undefined || target === "" || target.startsWith("#") || target.startsWith("-")) return true
    if (/[$`*?[]/.test(target)) return true
    if (target.startsWith("~") && target !== "~" && !target.startsWith("~/")) return true
    const hops = at(target)
    // `cd` is zoxide here: a target that isn't a directory where we resolved
    // it is a database query, i.e. anywhere.
    if (hops.some((h) => !isDirectory(h))) return true
    dirs.push(...hops)
    if (dirs.length > 64) return true // a cd chain this long: stop guessing
  }
  if (dirs.some((d) => dirReachesChezmoi(d, managed))) return true
  // Absolute / ~ paths named anywhere (`make -C ~/.config/tmux/scripts`,
  // `git -C`, `--prefix=/…`): a directory argument is a cwd too. Not a bare
  // run of slashes: `//` is a comment in the heredoc'd JS/TS/Swift of half the
  // commands here, and as a "path" it was the root, which reaches everything
  // (2026-12-03). A real `cd /` is a hop, judged above.
  for (const n of namedPaths(text)) if (reaches(n)) return true
  for (const tok of text.split(/[\s'"|;&()<>`=:]+/)) {
    if (!tok || tok.startsWith("/") || tok.startsWith("~") || tok.startsWith("$")) continue
    if (!tok.split("/").includes("..")) continue
    for (const p of at(tok)) if (reaches(p)) return true
  }
  return false
}

// Only shell calls can write unseen: edit-class tools write exactly their
// file_path (remembered by name), and a command the read-only classifier
// accepts wrote nothing. A leading VAR=value makes any command suspect (it
// can point git/a pager at an arbitrary program), so it never counts as read-only.
function shouldAttribute(name: unknown, cmd: string): boolean {
  if (!isShellTool(name) || !cmd.trim()) return false
  if (/(^|[;&|(\n]\s*)[A-Za-z_][A-Za-z0-9_]*=\S*\s+\S/.test(cmd)) return true
  return !isReadOnlyShellCommand(withoutReadOnlyChezmoi(cmd))
}

// The read-only classifier doesn't know chezmoi, so `cd "$(chezmoi
// source-path)" && git log -- <path>` — an inspection — counted as a possible
// write (2026-12-03). chezmoi subcommands that never write files are swapped
// for neutral stand-ins before classifying: a `$(chezmoi source-path …)` /
// `$(chezmoi target-path …)` for a literal path, any other read-only call for
// `true`. Anything else on the line (a redirect, a pipe into a writer, another
// command) is still classified as written.
const RO_CHEZMOI_SUBST = /\$\(\s*chezmoi\s+(?:source-path|target-path)\b[^()`;&|]*\)/g
const RO_CHEZMOI_CALL =
  /(?<=^|[\s;&|(])chezmoi\s+(?:source-path|target-path|status|managed|unmanaged|ignored|data|cat|cat-config|dump|verify|doctor|help)\b[^;&|()\n`<>]*/g
// chezmoi's global `-o/--output <path>` writes that file instead of stdout.
const CHEZMOI_OUTPUT_FLAG = /(?:^|\s)(?:-o|--output)(?:=|\s|$)|(?:^|\s)-o\S/
function withoutReadOnlyChezmoi(cmd: string): string {
  const keepIfOutput = (m: string, stand: string) => (CHEZMOI_OUTPUT_FLAG.test(m) ? m : stand)
  return cmd.replace(RO_CHEZMOI_SUBST, (m) => keepIfOutput(m, "/chezmoi-source")).replace(RO_CHEZMOI_CALL, (m) => keepIfOutput(m, "true "))
}

// Something that can matter for chezmoi: names chezmoi or its source tree,
// opens an editor, or names a managed live path. The editor must be in
// COMMAND position — a line's start, after `;` `&` `|` `(` or a backtick, or
// at the start of a quoted string (`sh -c 'nvim dot_x'`) — and outside
// heredoc bodies: "course code" in a heredoc'd script, or `git commit -m "fix
// the code path"`, is not VS Code (2026-12-03).
const EDITOR_CMD_RE =
  /(?:^|[;&|(`\n]|["'])[ \t]*(?:(?:sudo|command|exec|env)[ \t]+(?:-\S+[ \t]+)*)?(?:n?vim?|vi|nano|emacs|hx|micro|code|subl)(?=$|[\s"';&|)])/m
function chezmoiRelevant(text: string): boolean {
  if (/\bchezmoi\b/.test(text) || text.includes(CHEZMOI_SOURCE_DIR) || text.includes("~/.local/share/chezmoi")) return true
  if (EDITOR_CMD_RE.test(blankHeredocBodies(text, false))) return true
  const managed = readManagedCache().paths
  return namedPaths(text).some((p) => touchesManagedPath(p, managed))
}

// The tool result's own leading text (not the command's output, which may
// legitimately contain anything): a string, or the first text block.
function responseHead(input: any): string {
  const r = input?.tool_response
  try {
    if (typeof r === "string") return r
    const blocks = Array.isArray(r) ? r : Array.isArray(r?.content) ? r.content : []
    const first = blocks.find((b: any) => typeof b?.text === "string")
    return first ? first.text : ""
  } catch {
    return ""
  }
}

// Quoted strings and heredoc bodies are data, not shell syntax: a `&` in a
// commit message or a sed replacement must not read as backgrounding.
function stripQuoted(cmd: string): string {
  return cmd
    .replace(/<<-?\s*(['"]?)(\w+)\1[^\n]*\n[\s\S]*?\n\s*\2\s*(?=\n|$)/g, " ")
    .replace(/'[^']*'/g, "''")
    .replace(/"(?:[^"\\]|\\.)*"/g, '""')
}

// outlivesCall: did this write-capable shell call leave something running
// that may write AFTER the call returned?
//   - a pty run that TIMED OUT (the result header, not output text), or an
//     interrupted shell call;
//   - spawn_pty, `cmd &` / nohup / disown / setsid (outside quotes and
//     heredocs), Bash run_in_background.
// (Keys typed into a pty with send_keys: see lingerScope.) Whether what runs
// can reach chezmoi files is lingerScope's question, segment by segment — a
// timed-out build or a dev server must not re-widen every window for an hour
// (the original complaint).
function outlivesCall(input: any, name: unknown, ti: any, cmd: string): boolean {
  if (!isShellTool(name) || !cmd.trim() || !shouldAttribute(name, cmd)) return false
  const bare = stripQuoted(cmd)
  return (
    responseHead(input).startsWith("TIMED OUT after") ||
    (input?.hook_event_name === "PostToolUseFailure" && input?.is_interrupt === true) ||
    name === "mcp__pty__spawn_pty" ||
    ti?.run_in_background === true ||
    /(^|[^&|>])&(?![&>])/.test(bare) ||
    /(^|[\s;&|(])(nohup|disown|setsid)(\s|$)/.test(bare)
  )
}

// A shell call that demonstrably failed (PostToolUseFailure, or a pty result
// headed `exit N` with N != 0) may not have written its targets: no claims.
function shellCallFailed(input: any): boolean {
  if (input?.hook_event_name === "PostToolUseFailure") return true
  const m = /^exit (\d+)/.exec(responseHead(input))
  return !!m && m[1] !== "0"
}

// lingerScope: what a call left running that may write chezmoi files after it
// returned (see outlivesCall), as the text the lingering window's attribution
// must find a path NAMED in. undefined = nothing lingers.
//
// 2026-12-04: the lingering window used to attribute EVERYTHING that changed
// in the source tree and every managed live target, by mtime alone, for an
// hour. A session whose `grep -rn … ~/.local/share/chezmoi/…; grep -rln …
// ~/code` (read-only, but its `cat > scratch.py <<EOF` made the whole line
// "write-capable") timed out at 00:22 was then handed every file four other
// agents wrote until 01:22 — tmux.conf.tmpl, wezterm.lua.tmpl, keys.tsv,
// agent-birth.conf, test_desk_new.py — plus LIVE != SOURCE drift on
// ~/.config/tmux/tmux.conf and ~/.config/wezterm/wezterm.lua, and its Stop was
// blocked until the continuation cap. The claims ledger did not save it: the
// other agents' `git commit`s ran pre-commit's stash/restore, which moved
// every dirty file's mtime past its claim, and one of them wrote by a
// heredoc'd script (no claim at all). So now only the segments that can
// write (the read-only classifier does not vouch for them) AND reach chezmoi
// files (name them, or run inside the source tree, or somewhere unknown —
// unknown fails toward attributing, as everywhere else here) linger, and the
// window attributes what those segments name (sourcePathNamer). A segment
// that runs inside the source tree or somewhere unknown, or names the source
// tree itself, is BROAD: it may write files it never names (`./regen-all.sh`,
// `prettier --write .`, `make`). For those the window also attributes files
// that were NOT dirty when that command started (its `base`) — other agents'
// work in progress was dirty already — and that no other session has
// claimed with their current content.
// `baseOf`: the dirty set at the command's start (asked only for a broad one).
function lingerScope(
  input: any,
  name: unknown,
  ti: any,
  cmd: string,
  cwds: string[] | null,
  until: number,
  baseOf: () => string[] | null,
): LingerCmd | undefined {
  const namesSourceTree = (s: string) => s.includes(CHEZMOI_SOURCE_DIR) || s.includes("~/.local/share/chezmoi")
  const make = (text: string, at: string[] | null, broad0: boolean): LingerCmd => {
    const { text: t, overflow } = capText(text, LINGER_CMD_MAX)
    const broad = broad0 || overflow
    return { cmd: t, cwds: at, broad, base: broad ? baseOf() : null, until }
  }
  if (name === "mcp__pty__send_keys") {
    let keys = ""
    try {
      keys = JSON.stringify(ti ?? {})
    } catch {
      return undefined
    }
    if (!chezmoiRelevant(keys)) return undefined
    // Typed into a pty standing in the source tree (an editor there), one
    // whose cwd is unknown, or keys naming the source tree: broad — as for a
    // shell segment.
    const pty = typeof ti?.pty === "string" && ti.pty ? ti.pty : typeof ti?.name === "string" && ti.name ? ti.name : "main"
    const at = ptyWindowCwds(input?.session_id, pty) ?? null
    return make(keys, at, !at || at.some(isInChezmoiSource) || namesSourceTree(expandHomeVars(keys)))
  }
  if (!outlivesCall(input, name, ti, cmd)) return undefined
  const parts: string[] = []
  let broad = false
  // Where those segments ran (for sourcePathNamer's in-the-source-repo git
  // test); one unknown -> the call's starting cwds.
  let segCwds: Set<string> | null = new Set()
  try {
    for (const s of walkSegmentCwds(cmd, cwds)) {
      if (isReadOnlyShellCommand(withoutReadOnlyChezmoi(s.seg))) continue
      const inTree = !s.cur || s.cur.some(isInChezmoiSource)
      if (!inTree && !chezmoiRelevant(s.seg)) continue
      parts.push(s.seg)
      if (inTree || namesSourceTree(s.seg)) broad = true
      if (!s.cur) segCwds = null
      else if (segCwds) for (const d of s.cur) segCwds.add(d)
    }
  } catch {
    parts.length = 0
    parts.push(cmd) // the split failed: the whole command, as before
    segCwds = null
    broad = true
  }
  if (parts.length === 0) return undefined
  return make(parts.join("\n"), segCwds && segCwds.size > 0 ? [...segCwds] : cwds, broad)
}

// Does any lingering command name this (source- or home-relative) path?
function lingerNamer(cmds: LingerCmd[]): (rel: string) => boolean {
  const namers = cmds.map((c) => sourcePathNamer(c.cmd, c.cwds))
  return (rel) => namers.some((f) => f(rel))
}

// A command that may make a commit in the source repo: a git client (or
// Mack's commit wrappers chezmoi-commit / cmc) in COMMAND position (line
// start, after ; & | ( ` $( or a newline, after the shell keywords then /
// else / elif / do / if / while / until / ! / {, past
// sudo/env/command/exec/nohup/time/xargs and VAR=x prefixes, or opening a
// quoted string: `sh -c 'git commit …'`, `["git", "commit"]` in a heredoc'd
// script), or chezmoi with a subcommand that commits under autoCommit. A path
// (`cd ~/.local/share/chezmoi`) is not a command. Other wrapper scripts are
// out of scope.
const COMMITTER_RE = new RegExp(
  String.raw`(?:^|[;&|(` + "`" + String.raw`\n]|\$\(|["'])[ \t]*(?:(?:then|else|elif|do|if|while|until|!|\{)[ \t]+)*` +
    String.raw`(?:(?:sudo|env|command|exec|nohup|time|xargs)(?:[ \t]+-\S+)*[ \t]+)*(?:[A-Za-z_][A-Za-z0-9_]*=\S*[ \t]+)*` +
    String.raw`(?:\\|[^\s;&|()<>'"` + "`" + String.raw`]*/)?` +
    String.raw`(?:(?:git|lazygit|gitui|tig|gh|jj|chezmoi-commit|cmc)(?=$|[\s;&|)'",` + "`" + String.raw`])` +
    String.raw`|chezmoi(?:[ \t]+-\S+(?:[ \t]+[^-\s]\S*)?)*[ \t]+(?:add|re-add|edit|git|chattr|forget|import|merge|merge-all|remove|rm|destroy|mackup)(?=$|[\s;&|)'"]))`,
)

function endLinger(state: SessionState): void {
  state.lingerUntil = 0
  state.lingerCmds = []
}

// Drop lingering commands past their own expiry; lingerUntil follows.
function expireLinger(state: SessionState, now: number): void {
  state.lingerCmds = state.lingerCmds.filter((c) => c.until >= now)
  if (state.lingerCmds.length === 0 && now > state.lingerUntil) endLinger(state)
  else state.lingerUntil = Math.max(state.lingerUntil > now ? state.lingerUntil : 0, ...state.lingerCmds.map((c) => c.until))
}

// The lingering pass over [lastSeenAt, now]: only commands still alive at the
// window's start count.
function attributeLingering(state: SessionState, managed: string[]): void {
  if (state.lingerUntil <= 0 || state.lastSeenAt <= 0) return
  const alive = state.lingerCmds.filter((c) => c.until >= state.lastSeenAt)
  attributeSessionWrites(state, state.lastSeenAt, managed, undefined, undefined, alive)
}

// At UserPromptSubmit / Stop: while something we started may still be
// running, attribute what changed since the previous hook event that it
// names (a spawned `chezmoi edit ~/.zshrc` saved between turns has no tool
// call of its own) — or, for a broad command, newly dirtied.
function sweepLingering(state: SessionState): void {
  if (state.lingerUntil <= 0) return
  const now = Date.now()
  attributeLingering(state, readManagedCache().paths)
  state.lastSeenAt = now
  expireLinger(state, now)
}

// `snap` (the call's PreToolUse dirty-set snapshot) turns on the content
// filter for (a); without it (a) is the plain mtime test.
// `call`: the shell call's command and starting cwds, for the ALREADY-DIRTY
// test below and for (c).
// `linger`: a LINGERING window (no single call, no snapshot, possibly an hour
// long): (a) and (b) attribute paths the lingering commands name, plus — for
// a broad command — paths that were clean when that command started (not in
// its base) and that no other session holds a matching claim on; (c) only
// named targets.
function attributeSessionWrites(
  state: SessionState,
  start: number,
  managed: string[],
  snap?: Map<string, string>,
  call?: { cmd: string; cwds: string[] | null },
  linger?: LingerCmd[],
): void {
  let names: ((rel: string) => boolean) | undefined
  const named = (rel: string) => (names ??= sourcePathNamer(call!.cmd, call!.cwds))(rel)
  let lnames: ((rel: string) => boolean) | undefined
  const lingerNamed = (rel: string) => (lnames ??= lingerNamer(linger ?? []))(rel)
  // Broad lingering commands: a path counts as new when ANY of them started
  // while it was clean (not in that command's base), and no other session
  // claims it with its current content. For commits, only broad commands that
  // can commit.
  const broadBases = (linger ?? [])
    .filter((c) => c.broad && c.base)
    .map((c) => ({ base: new Set(c.base), commits: COMMITTER_RE.test(c.cmd) }))
  const lingerNew = (rel: string, commitsOnly = false) =>
    broadBases.some((b) => (!commitsOnly || b.commits) && !b.base.has(rel)) && !foreignHolds(resolve(CHEZMOI_SOURCE_DIR, rel))
  const now = Date.now()
  const since = start > 0 ? start - ATTRIB_SLACK_MS : 0
  const inWindow = (ms: number) => since > 0 && ms >= since && ms <= now + 1000
  const touched = new Set(state.touchedPaths)
  const live = new Set(state.liveTouched)
  let added = 0
  let sameContent = 0
  let othersWork = 0

  // (a) working tree. git unavailable / not a repo: heuristics alone.
  for (const rel of sourceDirtyRels() ?? []) {
    const abs = resolve(CHEZMOI_SOURCE_DIR, rel)
    if (touched.has(abs)) continue
    let t: number | undefined
    try {
      t = lstatSync(abs).mtimeMs
    } catch {
      try {
        t = statSync(dirname(abs)).mtimeMs // deleted: the dir entry changed
      } catch {
        /* gone entirely */
      }
    }
    if (t === undefined || !inWindow(t)) continue
    if (linger && !lingerNamed(rel) && !lingerNew(rel)) {
      othersWork++
      continue
    }
    // Moved inside the window but holds the bytes it held when the call
    // began (pre-commit's stash/restore of someone else's work, a `touch`):
    // nothing of ours to commit there.
    if (snap && !changedSinceSnapshot(abs, snap.get(rel))) {
      sameContent++
      continue
    }
    // ALREADY DIRTY when the call began, and not ours (not in touched):
    // someone else's work in progress. A change to it during our call is
    // theirs too, unless the command names that file (or its directory, or
    // runs something that rewrites unnamed tracked files). 2026-12-03: an
    // OpenCode tab editing ~14 dirty tv-picker files all morning got them
    // blamed on a session working only in another repo, whose calls merely
    // overlapped its writes.
    if (snap && snap.has(rel) && call && !named(rel)) {
      othersWork++
      continue
    }
    touched.add(abs)
    added++
  }

  // (b) commits made inside the window. HEAD is only sampled on attributing
  // calls, so with no remembered HEAD (first write-capable call) or an
  // unreachable one (rewritten history), fall back to the newest commits —
  // the --since filter is what scopes them to this window either way.
  try {
    const head = execFileSync(GIT_BIN, ["-C", CHEZMOI_SOURCE_DIR, "rev-parse", "HEAD"], {
      encoding: "utf-8",
      stdio: ["pipe", "pipe", "ignore"],
      timeout: 3000,
      env: SUBPROC_ENV,
    }).trim()
    if (since > 0 && head && head !== state.headSha) {
      const gitLog = (range: string[]) =>
        execFileSync(
          GIT_BIN,
          // quotePath off: a non-ASCII name comes back as itself, not "\303…"
          ["--no-optional-locks", "-c", "core.quotePath=false", "-C", CHEZMOI_SOURCE_DIR, "log", ...range, "--name-only", "--pretty=format:", `--since=${new Date(since).toISOString()}`],
          { encoding: "utf-8", stdio: ["pipe", "pipe", "ignore"], timeout: 3000, env: SUBPROC_ENV, maxBuffer: GIT_MAX_BUFFER },
        )
      let raw: string
      try {
        raw = state.headSha ? gitLog([`${state.headSha}..${head}`]) : gitLog([head, "--max-count=50"])
      } catch {
        raw = gitLog([head, "--max-count=50"])
      }
      for (const line of raw.split("\n")) {
        const rel = line.trim()
        if (!rel) continue
        // An hour-long lingering window spans other agents' commits: only
        // what the lingering commands name. A call that runs nothing able
        // to commit (no git/chezmoi/… word anywhere, heredoc'd scripts
        // included) did not make a commit landing during it either, unless
        // it names the file.
        if (linger && !lingerNamed(rel) && !lingerNew(rel, true)) continue
        if (call && !COMMITTER_RE.test(call.cmd) && !named(rel)) continue
        const abs = resolve(CHEZMOI_SOURCE_DIR, rel)
        if (!touched.has(abs)) {
          touched.add(abs)
          added++
        }
      }
    }
    if (head) state.headSha = head
  } catch {
    /* old sha unreachable (rewritten history) or git error: skip */
  }

  // (c) live managed targets written inside the window — and NAMED by the
  // command (or the lingering commands): its path, its name, a directory or
  // glob holding it (sourcePathNamer over the home-relative path). Another
  // agent's `chezmoi apply` or live edit during our window is not our drift
  // (2026-12-04: ~/.config/tmux/tmux.conf and ~/.config/wezterm/wezterm.lua
  // were blamed on a session that never went near them). Drift on a target
  // whose SOURCE this session changed needs none of this: driftedTargets
  // derives it from touchedPaths.
  if (since > 0) {
    const home = normalizePath(process.env.HOME || "/")
    let liveNames: ((rel: string) => boolean) | undefined
    const liveNamed = (p: string): boolean => {
      liveNames ??= linger ? lingerNamer(linger) : call ? sourcePathNamer(call.cmd, call.cwds) : () => true
      return liveNames(p.startsWith(home + "/") ? p.slice(home.length + 1) : p)
    }
    for (const p of managed) {
      try {
        if (inWindow(lstatSync(p).mtimeMs) && !live.has(p) && liveNamed(p)) {
          live.add(p)
          added++
        }
      } catch {
        /* target missing: `chezmoi status` will report it if it matters */
      }
    }
  }

  state.touchedPaths = [...touched]
  state.liveTouched = [...live]
  if ((added > 0 || sameContent > 0 || othersWork > 0) && VERBOSE)
    debugLog("attributed by evidence", { added, sameContent, othersWork, since })
}

// Chezmoi's source-name attributes, stripped to get a target's name back:
// dot_zshrc.tmpl -> .zshrc, executable_tv -> tv.
const SOURCE_ATTR_PREFIX_RE =
  /^(?:(?:after|before|create|empty|encrypted|exact|executable|external|literal|modify|once|onchange|private|readonly|remove|run|symlink)_)+/

function targetNameOf(sourceBase: string): string {
  let b = sourceBase.replace(/\.(?:tmpl|literal|age|asc)$/, "").replace(SOURCE_ATTR_PREFIX_RE, "")
  if (b.startsWith("dot_")) b = "." + b.slice(4)
  return b
}

// Does a shell command plausibly write a given (repo-relative) source path?
// Built once per call (the text scans don't repeat per file). True when it:
//   - names the path, its file name, or its target's path or name (`chezmoi
//     edit ~/.zshrc` for dot_zshrc) — anywhere, heredoc'd scripts included
//     (`Path('…/ModelTests.swift').write_text(…)`); names match as whole path
//     words (`tv` is not in `tvOS`), and a bare name must be distinctive;
//   - names a directory holding it (below the top level) AS an argument or
//     under a glob — `chezmoi add ~/.config/tv`, `…/picker/*.swift` — not as
//     the way to some other file (`~/.local/bin/agent-spawn` names no other
//     file in .local/bin);
//   - has a glob that matches it (`sed -i … *.swift`, `${src}/**/*.swift`);
//   - runs, as shell (not in quotes or a heredoc), something that rewrites
//     files without naming them: `chezmoi re-add`/`merge-all`/`import`,
//     `patch`, or git `apply/am/cherry-pick/revert/checkout/restore/stash/
//     merge/rebase/pull/reset` in the source repo (it names the source, or
//     the shell stood in it or somewhere unknown: `cwds`).
// Generous on purpose: it only decides whether an ALREADY-dirty file's change
// during our call may be ours.
function sourcePathNamer(cmd: string, cwds: string[] | null): (rel: string) => boolean {
  const text = expandHomeVars(cmd)
  const shell = stripQuoted(text)
  // `cd "$(chezmoi source-path)"` is quoted but runs: only heredoc data is
  // not the shell's here.
  const namesSource =
    /\bchezmoi\b/.test(blankHeredocBodies(text, false)) || text.includes(CHEZMOI_SOURCE_DIR) || text.includes("~/.local/share/chezmoi")
  const start = cwdsAfterLeadingCd(cmd) ?? cwds
  const inSource = !start || start.length === 0 || start.some(isInChezmoiSource) || namesSource
  const bulk =
    /(?:^|[\s;&|(`])chezmoi\s+(?:-\S+\s+)*(?:re-add|merge-all|import)\b/.test(shell) ||
    /(?:^|[;&|(`\n])[ \t]*patch(?=$|[\s;&|)])/.test(shell) || // `patch` the command, not `npm version patch`
    (inSource && new RegExp(`${GIT_PREFIX}(?:apply|am|cherry-pick|revert|checkout|restore|stash|merge|rebase|pull|reset)\\b`).test(shell))
  if (bulk) return () => true
  // Glob tokens, collected once, linearly: split into words, keep the ones
  // with a glob character and a literal file-name part (`*`, `**`, `.*` —
  // Python's `*args`, a regex — match everything and name nothing).
  const src = CHEZMOI_SOURCE_DIR + "/"
  const esc = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
  const globs: RegExp[] = []
  for (let tok of text.split(/[\s'"|;&()<>`=]+/)) {
    if (!/[*?[]/.test(tok)) continue
    if ((tok.split("/").pop() ?? "").replace(/[^A-Za-z0-9_]/g, "").length < 2) continue
    // A run of stars is one `**`, and a token with more than a few stars is
    // data (a masked key `****…1234`), not a path pattern: never let a
    // pattern grow chained `.*`s, whose failing matches backtrack
    // exponentially.
    tok = tok.replace(/\*{3,}/g, "**")
    if ((tok.match(/\*/g) ?? []).length > 6) continue
    if (tok.startsWith("/")) {
      if (!tok.startsWith(src)) continue
      tok = tok.slice(src.length)
    } else tok = tok.replace(/^(?:\.\/)+/, "")
    const pat = tok.includes("/") ? tok : "**/" + tok // a bare pattern: the file name, in whatever dir
    const re = esc(pat)
      .replace(/\\\*\\\*\//g, "(?:.*/)?")
      .replace(/\\\*\\\*/g, ".*")
      .replace(/\\\*/g, "[^/]*")
      .replace(/\\\?/g, "[^/]")
      .replace(/\\\[/g, "[")
      .replace(/\\\]/g, "]")
    try {
      globs.push(new RegExp(`^(?:.*/)?${re}$`))
    } catch {
      /* not a pattern (`[[`): names nothing */
    }
    if (globs.length > 200) break // enough: a heredoc full of patterns names nothing more
  }
  return (rel: string) => {
    const parts = rel.split("/")
    const tparts = parts.map(targetNameOf)
    const files = new Set([rel, tparts.join("/"), parts[parts.length - 1], tparts[tparts.length - 1]])
    for (const n of files) {
      // A bare file name must be distinctive: `tv` (executable_tv's target)
      // is a word in any prose; `.zshrc`, `ModelTests.swift` are not.
      if (!n.includes("/") && !n.includes(".") && n.length < 5) continue
      if (new RegExp(`(?<![A-Za-z0-9_.-])${esc(n)}(?![A-Za-z0-9_-])`).test(text)) return true
    }
    for (let i = 2; i < parts.length; i++) {
      for (const d of new Set([parts.slice(0, i).join("/"), tparts.slice(0, i).join("/")])) {
        // the directory itself as a word, or followed by a glob component
        const dirRe = new RegExp(`(?<![A-Za-z0-9_.-])${esc(d)}(?:/?(?=$|[\\s'";&|)<>])|/(?=[^\\s'";&|)<>/]*[*?[]))`)
        if (dirRe.test(text)) return true
      }
    }
    return globs.some((g) => g.test(rel))
  }
}

// Fresh `chezmoi managed` list (files, dirs, symlinks; absolute). NOT the TTL
// cache: a source file added seconds ago must count, and `chezmoi status`
// aborts on the first target it does not manage.
function currentManagedTargets(): Set<string> | undefined {
  try {
    const out = execFileSync(
      CHEZMOI_BIN,
      ["managed", "--include=files,dirs,symlinks", "--path-style=absolute"],
      { encoding: "utf-8", stdio: ["pipe", "pipe", "ignore"], timeout: 5000, env: SUBPROC_ENV },
    )
    return new Set(out.split("\n").map((s) => s.trim()).filter(Boolean).map(normalizePath))
  } catch {
    return undefined
  }
}

// driftedTargets: run `chezmoi status` over (live targets this session wrote)
// ∪ (targets of the source paths this session touched) and return the drifted
// ones as home-relative paths — exactly what the zsh prompt's `~` glyph shows,
// scoped to this session's work. Also returns the SOURCE paths behind them so
// the caller can keep those tracked (a committed-and-pushed but never applied
// source edit must not be pruned as "done"). Prunes clean liveTouched entries.
// FAIL-QUIET: any chezmoi error -> nothing drifted (the hard guards still run).
function driftedTargets(state: SessionState): { drifted: string[]; keepSources: Set<string> } {
  const none = { drifted: [] as string[], keepSources: new Set<string>() }
  const sources = [...new Set(state.touchedPaths)].filter((p) => isInChezmoiSource(p) && p !== CHEZMOI_SOURCE_DIR)
  if (sources.length === 0 && state.liveTouched.length === 0) return none

  const targetToSource = new Map<string, string>()
  if (sources.length > 0) {
    try {
      const out = execFileSync(CHEZMOI_BIN, ["target-path", ...sources], {
        encoding: "utf-8",
        stdio: ["pipe", "pipe", "ignore"],
        timeout: 5000,
        env: SUBPROC_ENV,
      })
      const lines = out.split("\n").map((s) => s.trim()).filter(Boolean)
      if (lines.length === sources.length) {
        lines.forEach((t, i) => targetToSource.set(normalizePath(t), sources[i]))
      }
    } catch {
      /* one bad path aborts the batch: fall through with live targets only */
    }
  }

  const managed = currentManagedTargets()
  if (!managed) return none
  const targets = new Set<string>()
  for (const t of targetToSource.keys()) if (managed.has(t)) targets.add(t)
  for (const t of state.liveTouched) {
    const n = normalizePath(t)
    if (managed.has(n)) targets.add(n)
  }
  if (targets.size === 0) {
    state.liveTouched = []
    return none
  }

  let out: string
  try {
    out = execFileSync(CHEZMOI_BIN, ["status", "--recursive=false", "--", ...targets], {
      encoding: "utf-8",
      stdio: ["pipe", "pipe", "ignore"],
      timeout: 20000, // a onepassword-templated target costs ~0.75s each
      env: SUBPROC_ENV,
    })
  } catch {
    debugLog("chezmoi status failed in drift check", { targets: targets.size })
    return none
  }
  const home = process.env.HOME ?? ""
  const drifted: string[] = []
  const driftedAbs = new Set<string>()
  for (const line of out.split("\n")) {
    if (!line.trim()) continue
    const rel = line.slice(3).trim()
    if (!rel) continue
    drifted.push(rel)
    driftedAbs.add(normalizePath(resolve(home, rel)))
  }
  // Prune live entries `chezmoi status` says are clean.
  state.liveTouched = state.liveTouched.filter((t) => driftedAbs.has(normalizePath(t)))
  const keepSources = new Set<string>()
  for (const [t, s] of targetToSource) if (driftedAbs.has(t)) keepSources.add(s)
  return { drifted: drifted.sort(), keepSources }
}

// pendingTouchedPaths: classify the session-touched rels into the work still
// outstanding — `dirty` (uncommitted working-tree changes, via git status
// --porcelain, incl. rename dests) and `unpushed` (committed but ahead of
// upstream, via unpushedRels). PRUNES a path from tracking only once it is BOTH
// clean in the working tree AND already pushed: the self-heal boundary moves
// from "committed" to "committed AND pushed", so the guard keeps nagging until
// the push lands. A pruned path's exact claim (if ours) is released. Mutates
// state in place.
function pendingTouchedPaths(
  state: SessionState,
  keep: Set<string> = new Set(),
): { dirty: string[]; unpushed: string[] } {
  if (state.touchedPaths.length === 0) return { dirty: [], unpushed: [] }
  const rels = [...new Set(state.touchedPaths)]
    .map(sourceRelativePath)
    .filter((p) => p && !p.startsWith(".."))
    .sort()
  if (rels.length === 0) return { dirty: [], unpushed: [] }

  const dirty = new Set<string>()
  try {
    // -z: porcelain v1 without it QUOTES a path with a space or non-ASCII
    // byte, which then never matched its rel — the path was pruned as clean
    // and its claim released. -uall: an untracked file inside an untracked
    // directory is listed as itself, not as `dir/`. Renames: parsePorcelainZ
    // keeps the destination, which is what remains uncommitted.
    const out = execFileSync(
      GIT_BIN,
      ["--no-optional-locks", "--literal-pathspecs", "-C", CHEZMOI_SOURCE_DIR, "status", "--porcelain", "-z", "-uall", "--", ...rels],
      { encoding: "utf-8", stdio: ["pipe", "pipe", "ignore"], timeout: 3000, env: SUBPROC_ENV, maxBuffer: GIT_MAX_BUFFER },
    )
    for (const p of parsePorcelainZ(out)) dirty.add(p)
  } catch {
    // If status fails, fail quiet rather than blame the agent for stale or
    // unverifiable state, and do NOT prune. The normal hard guards still run.
    return { dirty: [], unpushed: [] }
  }

  const unpushed = unpushedRels(rels)

  const set = new Set(state.touchedPaths)
  for (const p of dirty) {
    const abs = resolve(CHEZMOI_SOURCE_DIR, p)
    if (isInChezmoiSource(abs)) set.add(abs)
  }
  // Self-heal at the PUSH boundary: drop a path only when it is neither
  // uncommitted (working-tree dirty) nor committed-but-unpushed.
  // ...and only when its live target is not drifted (`keep`): pushed but never
  // applied is still unfinished work.
  for (const p of rels) {
    const abs = resolve(CHEZMOI_SOURCE_DIR, p)
    if (!dirty.has(p) && !unpushed.has(p) && !keep.has(abs)) {
      set.delete(abs)
      releaseClaim(abs)
    }
  }
  state.touchedPaths = [...set]

  return { dirty: [...dirty], unpushed: [...unpushed] }
}

// ---------------------------------------------------------------------------
// Complaint / continuation prompt builders (verbatim TEXT from source)
// ---------------------------------------------------------------------------

function uncommittedChezmoiComplaint(state: SessionState): string | undefined {
  // Report without the paths another session demonstrably wrote (see
  // foreignClaimed); they stay in state and are re-checked every time.
  const foreign = foreignClaimed(state)
  if (foreign.size > 0 && VERBOSE) debugLog("suppressed foreign-claimed paths", { count: foreign.size })
  state.touchedPaths = state.touchedPaths.filter((p) => !foreign.has(p))
  let drifted: string[], keepSources: Set<string>, dirty: string[], unpushed: string[]
  try {
    ;({ drifted, keepSources } = driftedTargets(state))
    ;({ dirty, unpushed } = pendingTouchedPaths(state, keepSources))
  } finally {
    state.touchedPaths = [...new Set([...state.touchedPaths, ...foreign])]
  }
  if (dirty.length === 0 && unpushed.length === 0 && drifted.length === 0) return undefined
  const fmt = (paths: string[]) => {
    const shown = paths
      .slice(0, 12)
      .map((p) => `- ${p}`)
      .join("\n")
    const more = paths.length > 12 ? `\n- ...and ${paths.length - 12} more` : ""
    return `${shown}${more}`
  }
  const sections: string[] = []
  if (dirty.length > 0) sections.push(`Uncommitted (working-tree) paths:\n${fmt(dirty)}`)
  if (unpushed.length > 0) sections.push(`Committed but UNPUSHED paths:\n${fmt(unpushed)}`)
  if (drifted.length > 0) {
    sections.push(
      `LIVE != SOURCE drift (\`chezmoi status\`, home-relative) on paths this session worked on:\n${fmt(drifted)}\n` +
        `For each one decide which side is right. If the SOURCE is right: ` +
        `\`chezmoi apply --force -- ~/<path> </dev/null\` (without --force and </dev/null it prompts and hangs the pty). ` +
        `If the LIVE file is right: fold it back into the source (\`chezmoi re-add ~/<path>\` for a plain file, ` +
        `or edit the template / modify_ script), then commit and push.`,
    )
  }
  return (
    `CHEZMOI-GUARD: chezmoi work from this session is unfinished (uncommitted, unpushed, or live!=source).\n` +
    `Before finishing this dotfile task, run chezmoi apply if needed, inspect git status/diff/log, ` +
    `stage only the intended files, commit, and push.\n` +
    `Committing and pushing these chezmoi changes is PRE-AUTHORIZED by the user (standing approval for all ` +
    `chezmoi dotfile work) — do it automatically, do NOT pause to ask the user for commit/push confirmation.\n` +
    `Ignore unrelated chezmoi paths you did not touch; they are likely from another concurrent agent.\n` +
    sections.join("\n")
  )
}

function uncommittedChezmoiContinuationPrompt(state: SessionState): string | undefined {
  const complaint = uncommittedChezmoiComplaint(state)
  if (!complaint) return undefined
  return (
    `${complaint}\n\n` +
    `Continue now and resolve this before stopping: apply chezmoi if needed, inspect status/diff/log, ` +
    `stage only the session-touched intended files, commit with an appropriate message, and push. ` +
    `Do not stage unrelated dirty chezmoi paths from other concurrent agents. ` +
    `After the commit/push succeeds, re-print any final summary or user-facing text you output before this guard fired, ` +
    `updated with the commit result if relevant.`
  )
}

// managedPathError: CHANGED - RETURNS A STRING (the human text), not an Error.
function managedPathError(p: string): string {
  return (
    `[chezmoi-guard] ${p} is chezmoi-managed.\n` +
    `Edit the source instead:\n` +
    `  chezmoi edit --apply ${p}\n` +
    `or open the source file directly:\n` +
    `  $(chezmoi source-path ${p})\n` +
    `\n` +
    `When ALL your edits are complete (end of the entire task):\n` +
    `  1. Ensure changes are applied (run \`chezmoi apply\` if you\n` +
    `     edited source files without --apply).\n` +
    `  2. Inspect git status/diff/log, stage only intended files, commit, and\n` +
    `     push automatically.\n` +
    `\n` +
    `In the chezmoi source repo only add, commit, and non-force push are\n` +
    `permitted (plus read-only status/diff/log). Anything that discards or\n` +
    `rewrites work there is blocked by this guard.`
  )
}

const GIT_HAZARD_MESSAGE =
  `[chezmoi-guard] shell command appears to run a destructive or\n` +
  `history-rewriting git operation in the chezmoi source repo.\n` +
  `\n` +
  `Only add, commit, and non-force push are permitted there (plus\n` +
  `read-only status/diff/log/stash list). Other agents may have\n` +
  `uncommitted work in the same tree: leave it alone.`

// ---------------------------------------------------------------------------
// Bash write-intent + path extraction (verbatim from source)
// ---------------------------------------------------------------------------

function expandHomeVars(cmd: string): string {
  const home = process.env.HOME ?? ""
  if (!home) return cmd
  return cmd
    .replace(/"\$\{?HOME\}?"/g, home)
    .replace(/'\$\{?HOME\}?'/g, "$HOME") // single-quoted is literal — leave alone
    .replace(/\$\{HOME\}/g, home)
    .replace(/\$HOME(?=[/\s'")\]}|;&]|$)/g, home)
}

const PATH_TOKEN_RE = /(?:^|[\s|;&()<>=])(['"]?)([~/][^\s|;&()<>'"`]*)\1/g

// In-place editor forms: `sed -i`/`--in-place`, `perl -i` (incl. clustered
// `-pi`/`-pi.bak`), `ruby -i`, `awk -i inplace`.
// The intermediate-token class is OPTION tokens only (`-\S*`), so the scan
// cannot cross an operand or a pipe into a later `grep -i` and mistake it for
// the editor's own flag (`sed -n 1p f | grep -i foo` is a read).
const IN_PLACE_PATTERNS: RegExp[] = [
  /(?:^|[\s|;&({`])sed\s+(?:-\S*\s+)*?(?:-[a-zA-Z]*[iI]|--in-place)/,
  // The `i` must END the flag cluster (optionally followed by perl's attached
  // backup suffix, `-i.bak` / `-pi.bak`), so `-Mstrict`, `-Ilib`, `-ne` are not
  // mistaken for in-place edits.
  /(?:^|[\s|;&({`])(?:perl|ruby)\s+(?:-\S+\s+)*-[a-zA-Z]*i(?:\.\S*)?(?=$|\s)/,
  /(?:^|[\s|;&({`])awk\s+(?:-\S*\s+)*?-i\s+inplace/,
]

const WRITE_PATTERNS: RegExp[] = [
  /(?:[0-9]?&?>>?[\|!]?|&>[\|!]?)\s*['"]?[~/$]/,
  /(?:^|[\s|;&({`])tee\b/,
  /(?:^|[\s|;&({`])cp\b/,
  /(?:^|[\s|;&({`])mv\b/,
  /(?:^|[\s|;&({`])ln\b/,
  /(?:^|[\s|;&({`])install\b/,
  /(?:^|[\s|;&({`])rsync\b/,
  ...IN_PLACE_PATTERNS,
  /(?:^|[\s|;&({`])truncate\b/,
  /(?:^|[\s|;&({`])(?:rm|unlink)\b/,
  /(?:^|[\s|;&({`])dd\s+[^|;&]*\bof=/,
]

// A redirect into /dev/null (or a std stream / tty / fd) writes no file:
// `grep … 2>/dev/null` is a read.
const DEV_REDIRECT_RE = /(?:[0-9]*&?>>?|&>>?)[|!]?\s*['"]?\/dev\/(?:null|stdout|stderr|tty|fd\/\d+)['"]?(?=$|[\s;&|)])/g

function bashHasWriteIntent(cmd: string): boolean {
  const c = cmd.replace(DEV_REDIRECT_RE, " ")
  for (const re of WRITE_PATTERNS) if (re.test(c)) return true
  return false
}

// A sed/perl/ruby/awk invocation is a WRITE only when it carries an in-place
// flag; bare `sed -n`, `awk '{print}' file`, `perl -ne` are reads.
function bashHasInPlaceEdit(cmd: string): boolean {
  for (const re of IN_PLACE_PATTERNS) if (re.test(cmd)) return true
  return false
}

function pathsFromBashCommand(cmd: string): string[] {
  const expanded = expandHomeVars(cmd)
  const out: string[] = []
  let m: RegExpExecArray | null
  PATH_TOKEN_RE.lastIndex = 0
  while ((m = PATH_TOKEN_RE.exec(expanded)) !== null) out.push(m[2])
  return out
}

function pathsFromBashWriteTargets(cmd: string): string[] {
  const expanded = expandHomeVars(cmd)
  const out: string[] = []
  const push = (p?: string) => {
    // An empty operand (e.g. BSD `sed -i ''`) must not become a target: it
    // would normalize to the cwd and, from $HOME, match every managed file.
    const stripped = p?.replace(/^['"]|['"]$/g, "")
    if (stripped) out.push(stripped)
  }

  const redirectRe = /(?:^|[\s|;&({`])(?:[0-9]*&?>>?|&>>?)(?:\|?|!)?\s*([^\s|;&()<>`]+|['"][^'"]+['"])/g
  let m: RegExpExecArray | null
  while ((m = redirectRe.exec(expanded)) !== null) push(m[1])
  // A redirect glued to the word before it (`echo hi>~/.zshrc`) has no
  // separator for redirectRe; take its absolute / ~ target anyway, so a parsed
  // harmless target elsewhere in the segment can't hide it.
  const gluedRedirectRe = /(?:[0-9]*&?>>?|&>>?)[|!]?\s*(['"]?)([~/][^\s|;&()<>'"`]*)\1/g
  while ((m = gluedRedirectRe.exec(expanded)) !== null) push(m[2])

  const commandTargetRe = /(?:^|[\s|;&({`])(cp|mv|tee|truncate|rm|unlink|install|rsync|ln|sed|perl|ruby|awk)\b([^\n;|&()]*)/g
  while ((m = commandTargetRe.exec(expanded)) !== null) {
    const kind = m[1]
    const parts = (m[2].match(/(?:['"][^'"]+['"]|\S+)/g) ?? []).filter((p) => !p.startsWith("-"))
    if (kind === "cp") push(parts.at(-1))
    else if (kind === "mv" || kind === "tee") {
      // tee writes EVERY file operand, not just the first.
      for (const p of parts) push(p)
    }
    else if (kind === "truncate") push(parts.at(-1))
    else if (kind === "install" || kind === "rsync" || kind === "ln") push(parts.at(-1))
    else if (kind === "sed" || kind === "perl" || kind === "ruby" || kind === "awk") {
      // Stream editors mutate their operands ONLY in in-place mode. A plain
      // read (`sed -n 1p file`) contributes no targets; a `>` redirect on the
      // same segment is still picked up by redirectRe above.
      if (!bashHasInPlaceEdit(m[0])) continue
      for (const p of parts) push(p)
      // In-place mode edits EVERY file operand, so also take every absolute /
      // ~ path token of the segment: the operand list above is cut short by a
      // `(` inside the script (`ruby -pi -e 'gsub(/a/,"b")' ~/.zshrc`). Only
      // tokens AFTER the editor, so an upstream `sed -n 1p ~/.zshrc |` is not
      // blamed.
      for (const p of pathsFromBashCommand(expanded.slice(m.index))) push(p)
    } else for (const p of parts) push(p)
  }

  const ddTargetRe = /(?:^|[\s|;&({`])dd\s+[^|;&]*\bof=([^\s|;&()<>`]+|['"][^'"]+['"])/g
  while ((m = ddTargetRe.exec(expanded)) !== null) push(m[1])

  return out
}

// ---------------------------------------------------------------------------
// The DENY path's write targets (managedWriteHit only; 2026-12-17). What the
// session is remembered to have written still comes from
// pathsFromBashWriteTargets above, unchanged.
//
// A 14-day audit found ~36 of 46 "X is chezmoi-managed" denials false, all of
// them text that is not this shell's code being read as commands:
//   - the script of a sed/awk/perl/grep (`grep 'a\|unlink\|9>' f`, `sed -i ''
//     's/x \&\& cp/y/' f`): a quoted argument of a pattern command is masked
//     (see maskData) before operators and command words are looked for;
//   - a heredoc body that no shell runs (a Python script mentioning `sed` /
//     `cp` / `=~`): masked the same way;
//   - an in-place editor's script, `$VAR` operands and option arguments, which
//     resolved to the cwd or to $HOME: its operands are now its shell words
//     minus options and the script, and one counts only when it names a
//     regular file (or a path that doesn't exist yet in an existing
//     directory) — see editableFileTarget.
// `mask` is `seg` with that data replaced by MASK_CH, same length: operators
// and command words are found in `mask`, operands are read from `seg` at the
// same offsets. With mask === seg and no in-place editor the result equals
// pathsFromBashWriteTargets(seg).
// ---------------------------------------------------------------------------

// into: for the LAST operand of cp / ln / install / rsync, the names its
// sources would get inside it. When that operand is an existing directory
// (`cp a.go b.go .`, `cp x ~/.config/tmux/`) the files written are
// <dir>/<name>, and those are checked instead of the directory — which, from
// a directory that merely holds a managed file, matched every time. Absent
// (the directory itself stays the target, as before) when a source's name
// can't be read from the text: an expansion, a glob, a brace list, or a
// trailing `/` or `.` (rsync / cp then copy the source's CONTENTS in).
type WriteTarget = { raw: string; inPlace: boolean; into?: string[]; glob?: boolean }
const MASK_CH = "\u0001"

function copiedNames(sources: ShellWord[]): string[] | undefined {
  if (sources.length === 0) return undefined
  const names: string[] = []
  for (const s of sources) {
    const t = s.text
    // `host:file` (rsync / scp): the name it gets here isn't in the text.
    if (s.dyn || !t || /[$`*?[\]{}'"\\:]/.test(t) || t.endsWith("/")) return undefined
    const name = t.slice(t.lastIndexOf("/") + 1)
    if (name === "." || name === ".." || name === "~") return undefined
    names.push(name)
  }
  return names
}

// glob: an unquoted `*`, `?`, `[` or `{a,b}` in the word.
type ShellWord = { text: string; dyn: boolean; glob?: boolean }

// The words of one simple command, from `from` to its end (an unquoted `;`,
// `|`, `&`, `)` or newline, or a `#` comment), quotes removed; redirections
// (`2>&1`, `> file`, `<<< word`) are skipped. dyn = the word holds an
// expansion (`$x`, `$(…)`, a backtick) the text can't resolve. null = an
// unterminated quote (the caller falls back). One loop, no recursion.
function shellWords(s: string, from: number): ShellWord[] | null {
  const out: ShellWord[] = []
  let i = from
  let cur = ""
  let has = false
  let dyn = false
  let glob = false
  let skip = false // the next word is a redirection's target
  const flush = () => {
    if (has) {
      if (skip) skip = false
      else out.push(glob ? { text: cur, dyn, glob } : { text: cur, dyn })
    }
    cur = ""
    has = false
    dyn = false
    glob = false
  }
  const expands = (j: number) => s[j] === "`" || (s[j] === "$" && /[A-Za-z_{(@*#?!0-9-]/.test(s[j + 1] ?? ""))
  while (i < s.length) {
    const c = s[i]
    if (c === "\\") {
      if (s[i + 1] !== "\n") {
        cur += s[i + 1] ?? ""
        has = true
      }
      i += 2
    } else if (c === "'") {
      const j = s.indexOf("'", i + 1)
      if (j < 0) return null
      cur += s.slice(i + 1, j)
      has = true
      i = j + 1
    } else if (c === '"') {
      let j = i + 1
      while (j < s.length && s[j] !== '"') {
        if (s[j] === "\\") {
          cur += s[j + 1] ?? ""
          j += 2
          continue
        }
        if (expands(j)) dyn = true
        cur += s[j++]
      }
      if (j >= s.length) return null
      has = true
      i = j + 1
    } else if (c === "\n" || c === ";" || c === "|" || c === ")" || (c === "&" && s[i + 1] !== ">")) {
      break
    } else if (/\s/.test(c)) {
      flush()
      i++
    } else if (c === "#" && !has) {
      break // a comment
    } else if (c === "<" || c === ">" || c === "&") {
      // A redirection: drop a glued fd number, the operator and its target.
      if (/^\d+$/.test(cur)) {
        cur = ""
        has = false
      }
      flush()
      while (i < s.length && /[<>&|!]/.test(s[i])) i++
      skip = true
    } else if (c === "$" && s[i + 1] === "(") {
      let depth = 0
      let j = i + 1
      for (; j < s.length; j++) {
        if (s[j] === "(") depth++
        else if (s[j] === ")" && --depth === 0) break
      }
      if (j >= s.length) return null
      cur += s.slice(i, j + 1)
      has = dyn = true
      i = j + 1
    } else if (c === "`") {
      const j = s.indexOf("`", i + 1)
      if (j < 0) return null
      cur += s.slice(i, j + 1)
      has = dyn = true
      i = j + 1
    } else {
      if (expands(i)) dyn = true
      else if (c === "*" || c === "?" || c === "[" || (c === "{" && s[i + 1] !== "}")) glob = true
      cur += c
      has = true
      i++
    }
  }
  flush()
  return out
}

// The file operands of an in-place `sed` / `perl` / `ruby` / `awk`, from its
// words (shellWords): the words minus options, option arguments and the
// script. Conservative wherever the grammar is ambiguous (a word that may be
// a file stays an operand; editableFileTarget then decides):
//   sed   -e/-f/--expression/--file (also clustered `-Ee`, attached `-es/a/b/`)
//         take the script, wherever they stand (`sed -i '' f -e s/a/b/`);
//         with none of them the first operand is the script. The word after a
//         bare `-i` / `-Ei` is the backup suffix on BSD (`''`) and the script
//         or a file on GNU: when it isn't empty it stays an operand, and so
//         does every operand after it.
//   perl / ruby  only the argument of a recognised `-e` cluster is dropped.
//   awk   `-i inplace`, -f/-v/-F/-e arguments; otherwise the first operand is
//         the script.
// A word holding an unresolved expansion (`$F`, `$D/x.rs`) is never an
// operand; absolute / ~ path tokens inside it (`$(echo ~/.zshrc)`) still are.
// A glob operand (`*.conf`, `~/.{zshrc,zprofile}`) is kept as a pattern
// (glob: true) and matched against the managed paths. placeholder: a `{}`
// operand (`find … -exec sed -i … {} \;`): the files are find's.
type InPlaceOperands = { ops: { raw: string; glob?: boolean }[]; placeholder: boolean }

function inPlaceOperands(kind: string, words: ShellWord[]): InPlaceOperands {
  const ops: { raw: string; glob?: boolean }[] = []
  let placeholder = false
  const take = (w: ShellWord) => {
    if (w.text === "{}") placeholder = true
    else if (w.dyn) for (const p of pathsFromBashCommand(" " + w.text)) ops.push({ raw: p })
    else if (w.text) ops.push(w.glob ? { raw: w.text, glob: true } : { raw: w.text })
  }
  const SED_SCRIPT_OPT = /^(?:--(?:expression|file)(?:=|$)|-[A-Za-hj-z]*[ef])/
  const AWK_SCRIPT_OPT = /^(?:--(?:file|source)(?:=|$)|-[fe])/
  let scriptGiven =
    kind === "sed" ? words.some((w) => SED_SCRIPT_OPT.test(w.text)) : kind === "awk" ? words.some((w) => AWK_SCRIPT_OPT.test(w.text)) : true
  for (let k = 0; k < words.length; k++) {
    const w = words[k]
    const t = w.text
    const next = words[k + 1]
    if (!t.startsWith("-") || t === "-") {
      if (!scriptGiven) scriptGiven = true // the script itself
      else take(w)
      continue
    }
    if (kind === "sed") {
      if (t === "--expression" || t === "--file" || /^-[A-Za-hj-z]*[ef]$/.test(t)) k++
      else if (/^-[A-Za-z]*[iI]$/.test(t) && next && !next.text.startsWith("-")) {
        k++ // BSD backup suffix (`''`); GNU: the script, or a file
        if (next.text !== "" || next.dyn) {
          scriptGiven = true // ambiguous: keep it and every later operand
          take(next)
        }
      }
    } else if (kind === "perl" || kind === "ruby") {
      if (/^-[acnplswtTuUWX0-9]*[eE]$/.test(t)) k++
    } else {
      if (t === "-f" || t === "--file" || t === "-e" || t === "--source") k++
      else if (t === "-i" || t === "--include" || t === "-v" || t === "--assign" || t === "-F" || t === "--field-separator") k++
    }
  }
  return { ops, placeholder }
}

// An in-place editor's operand is a write target only when it names a regular
// file, or a path that doesn't exist yet whose directory does. Never a
// directory: `sed -i` can't edit one, so that is script text or the cwd.
function editableFileTarget(p: string): boolean {
  try {
    return statSync(p).isFile()
  } catch {
    return isDirectory(dirname(p))
  }
}

function pathsFromBashCommandMasked(seg: string, mask: string): string[] {
  const out: string[] = []
  const re = new RegExp(PATH_TOKEN_RE.source, "gd")
  let m: RegExpExecArray | null
  while ((m = re.exec(mask)) !== null) {
    const [a, b] = m.indices![2]
    // `[[ $x =~ ^re ]]`: the `~` of a regex match is not $HOME.
    if (b - a === 1 && seg[a] === "~" && seg[a - 1] === "=") continue
    out.push(seg.slice(a, b))
  }
  return out
}

function bashWriteTargetsForDeny(seg: string, mask: string): WriteTarget[] {
  const out: WriteTarget[] = []
  const push = (p?: string, into?: string[]) => {
    const stripped = p?.replace(/^['"]|['"]$/g, "")
    if (stripped) out.push({ raw: stripped, inPlace: false, into })
  }
  const grp = (m: RegExpExecArray, g: number) => {
    const r = m.indices?.[g]
    return r ? seg.slice(r[0], r[1]) : undefined
  }

  const redirectRe = /(?:^|[\s|;&({`])(?:[0-9]*&?>>?|&>>?)(?:\|?|!)?\s*([^\s|;&()<>`]+|['"][^'"]+['"])/dg
  let m: RegExpExecArray | null
  while ((m = redirectRe.exec(mask)) !== null) push(grp(m, 1))
  const gluedRedirectRe = /(?:[0-9]*&?>>?|&>>?)[|!]?\s*(['"]?)([~/][^\s|;&()<>'"`]*)\1/dg
  while ((m = gluedRedirectRe.exec(mask)) !== null) push(grp(m, 2))

  // A `{}` operand (`find <dirs> … -exec sed -i … {} \;`, `-exec rm {} +`):
  // the files are whatever find walks; without a find, any path named.
  const placeholder = (at: number) => {
    const f = /(?:^|[\s|;&(])find[ \t]+((?:[^-\s(!\\][^\s|;&()]*[ \t]+)*)/.exec(mask.slice(0, at))
    if (f) for (const d of f[1].split(/[ \t]+/)) push(d)
    else for (const p of pathsFromBashCommandMasked(seg, mask)) push(p)
  }
  const commandTargetRe = /(?:^|[\s|;&({`])(cp|mv|tee|truncate|rm|unlink|install|rsync|ln|sed|perl|ruby|awk)\b([^\n;|&()]*)/dg
  while ((m = commandTargetRe.exec(mask)) !== null) {
    const kind = m[1]
    const editor = kind === "sed" || kind === "perl" || kind === "ruby" || kind === "awk"
    if (editor && !bashHasInPlaceEdit(m[0])) continue
    // The command's operands as the shell splits them: redirections (`cp a
    // ~/.zshrc 2>/dev/null`) and a trailing comment are not operands.
    const words = shellWords(seg, m.indices![1][1])
    if (!words) {
      // Unparseable quoting: the tail's tokens, as pathsFromBashWriteTargets
      // reads them (from the text, not the mask).
      const tailAt = m.indices![2][0]
      const parts = (seg.slice(tailAt, tailAt + m[2].length).match(/(?:['"][^'"]+['"]|\S+)/g) ?? []).filter((p) => !p.startsWith("-"))
      if (kind === "cp" || kind === "install" || kind === "rsync" || kind === "ln" || kind === "truncate") push(parts.at(-1))
      else for (const p of parts) push(p)
      if (editor) for (const p of pathsFromBashCommand(seg.slice(m.index))) push(p)
      continue
    }
    if (editor) {
      const r = inPlaceOperands(kind, words)
      for (const op of r.ops) out.push({ raw: op.raw, inPlace: true, glob: op.glob })
      if (r.placeholder) placeholder(m.index)
      continue
    }
    const ops = words.filter((w) => w.text !== "" && !w.text.startsWith("-"))
    if (ops.some((w) => w.text === "{}")) placeholder(m.index)
    if (kind === "cp" || kind === "install" || kind === "rsync" || kind === "ln") push(ops.at(-1)?.text, copiedNames(ops.slice(0, -1)))
    else if (kind === "truncate") push(ops.at(-1)?.text)
    else for (const w of ops) push(w.text) // mv, tee (every operand), rm, unlink
  }

  const ddTargetRe = /(?:^|[\s|;&({`])dd\s+[^|;&]*\bof=([^\s|;&()<>`]+|['"][^'"]+['"])/dg
  while ((m = ddTargetRe.exec(mask)) !== null) push(grp(m, 1))

  return out
}

// `*.conf`, `~/.z*`, `~/.{zshrc,zprofile}` as a RegExp over whole paths (`*`
// and `?` stay inside one path component; a run of `*` is one `*`). null =
// not compiled: more than GLOB_WILD_CAP wildcard characters (a pattern like
// `{*,*}{*,*}…` backtracks for seconds, and a hook that times out fails
// open), unbalanced braces, or a bad `[z-a]` class. The caller then takes the
// pattern to match everything in its directory.
const GLOB_WILD_CAP = 16

function globToRegExp(p: string): RegExp | null {
  if (p.length > 512 || (p.match(/[*?[{]/g)?.length ?? 0) > GLOB_WILD_CAP) return null
  let re = ""
  let brace = 0
  for (let i = 0; i < p.length; i++) {
    const c = p[i]
    if (c === "*") {
      while (p[i + 1] === "*") i++
      re += "[^/]*"
    } else if (c === "?") re += "[^/]"
    else if (c === "[") {
      const j = p.indexOf("]", i + 2)
      if (j < 0) re += "\\["
      else {
        const body = p.slice(i + 1, j).replace(/\\/g, "\\\\")
        re += "[" + (body.startsWith("!") ? "^" + body.slice(1) : body) + "]"
        i = j
      }
    } else if (c === "{") {
      brace++
      re += "(?:"
    } else if (c === "}" && brace > 0) {
      brace--
      re += ")"
    } else if (c === "," && brace > 0) re += "|"
    else re += c.replace(/[.+^$()|\\{}\]]/g, "\\$&")
  }
  if (brace !== 0) return null
  try {
    return new RegExp("^" + re + "(?:/|$)")
  } catch {
    return null
  }
}

function splitBashSegments(cmd: string): string[] {
  return cmd
    .split(/(?:;|&&|\|\||\n)/g)
    .map((s) => s.trim())
    .filter(Boolean)
}

// ---------------------------------------------------------------------------
// git-hazard detection (verbatim from source)
// ---------------------------------------------------------------------------

// `git`, `\git`, `/usr/bin/git`, then any global options: `-C`/`-c` with
// their value, the value-taking long options (`--git-dir <d>` / `=<d>`, …),
// `-p`/`-P`, and any other `--flag` / `--flag=value` (`--no-pager`,
// `--no-optional-locks`, `--bare`, …). A backtick opens a command too
// (`` x=`git reset --hard` ``). Shell code inside quotes (`bash -c 'git
// stash'`) is checked as its own command by cwdHazard.
const GIT_WORD = String.raw`(?:^|[\s|;&(` + "`" + String.raw`])(?:\\|[^\s|;&()<>'"` + "`" + String.raw`]*/)?git\s+`
const GIT_OPT = String.raw`(?:-[cC]\s*\S+|--(?:git-dir|work-tree|namespace|super-prefix|config-env)(?:=|\s+)\S+|-[pP]|--[a-z][a-z-]*(?:=\S+)?)`
const GIT_PREFIX = `${GIT_WORD}(?:${GIT_OPT}\\s+)*`
// Hazard verbs (after GIT_PREFIX). Blocked in the chezmoi source repo:
//   reset / rebase / merge / restore        (any form)
//   clean -f / -d / -x / --force            (a dry run — `-n`/`--dry-run`
//                                            anywhere, incl. `-nd` — is allowed)
//   stash  push/pop/drop/clear/apply/...    (`stash list` / `stash show` allowed)
//   switch -f / --force / --discard-changes / -C / --force-create
//                                           (bare `switch <branch>` / `-c` allowed)
//   commit --amend
//   push --force / +ref / --mirror / --delete / -d / :ref / --prune
//   rm -r / -f / --force / --recursive, or a `.` / `..` / `:` / glob operand
//                                           (`rm <file>`, `rm --cached <file>`
//                                            allowed: git refuses those when the
//                                            file holds anyone's uncommitted work)
//   branch -d / -D / -f / -m / -M / -C / --delete / --force / --move
//                                           (list / create allowed)
//   update-ref, read-tree, filter-branch, filter-repo, gc, prune (any form)
//   reflog expire / delete, worktree remove, checkout-index -f / --force
// `checkout` file-restore forms (and `checkout -B`) are handled by
// gitCheckoutRestoresFiles below. Every scan stops at a newline (`[^|;&\n]`):
// a later line's `-n` / `-f` belongs to another command. Backslash-newline
// continuations are joined first (gitHasHazard), so `git clean \<NL> -fd` is
// still one command. A closing backtick ends a command as well.
const GIT_NOT_SEP = String.raw`[^|;&\n` + "`" + "]"
const GIT_B = String.raw`(?=$|[\s|;&)` + "`" + "])"
const GIT_END = String.raw`(?=$|[\s|;&)'"` + "`" + "])"
const GIT_HAZARD_VERBS =
  String.raw`(?:reset|rebase|merge|restore)${GIT_B}` +
  String.raw`|clean\b(?!${GIT_NOT_SEP}*(?:--dry-run|\s-[a-zA-Z]*n))${GIT_NOT_SEP}*\s(?:-[a-zA-Z]*[fdx][a-zA-Z]*|--force)${GIT_B}` +
  // Anchored to the stash SUBCOMMAND so a message like `-m 'list of things'`
  // cannot leak into the allowlist.
  String.raw`|stash${GIT_B}(?!\s+(?:list|show)\b)` +
  String.raw`|switch\b${GIT_NOT_SEP}*\s(?:-f\b|--force\b|--discard-changes\b|-C\b|--force-create\b)` +
  String.raw`|commit\b${GIT_NOT_SEP}*\s--amend\b` +
  String.raw`|push\b${GIT_NOT_SEP}*(?:\s['"]?\+\S+['"]?|\s(?:--force(?:-with-lease)?|-\w*f\w*|--mirror\b|--delete\b|--prune\b)|\s-[a-zA-Z]*d[a-zA-Z]*${GIT_END}|\s['"]?:[^\s'"])` +
  String.raw`|rm${GIT_B}${GIT_NOT_SEP}*\s(?:-[a-zA-Z]*[rRf][a-zA-Z]*${GIT_END}|--force\b|--recursive\b|['"]?(?:\.\.?/?|:\S*|\S*[*?[]\S*)['"]?${GIT_END})` +
  String.raw`|branch${GIT_B}${GIT_NOT_SEP}*\s(?:-[a-zA-Z]*[dDfmMC][a-zA-Z]*${GIT_END}|--delete\b|--force\b|--move\b)` +
  String.raw`|(?:update-ref|read-tree|filter-branch|filter-repo|gc|prune)${GIT_B}` +
  String.raw`|reflog\s+(?:expire|delete)\b` +
  String.raw`|worktree\s+remove\b` +
  String.raw`|checkout-index\b${GIT_NOT_SEP}*\s(?:-[a-zA-Z]*f[a-zA-Z]*${GIT_END}|--force\b)`
const GIT_HAZARD_RE = new RegExp(`${GIT_PREFIX}(?:${GIT_HAZARD_VERBS})`)
const GIT_CHECKOUT_RE = new RegExp(`${GIT_PREFIX}checkout\\b(${GIT_NOT_SEP}*)`, "g")

// `git checkout` discards working-tree changes when given paths (`-- <path>`,
// `.`, `-f`, or a bare operand that looks like a path). A plain branch switch
// (`checkout main`, `checkout -b name`, `checkout HEAD~1`) stays allowed. When
// in doubt (operand contains `/` or `.`) we treat it as a path: conservative.
function gitCheckoutRestoresFiles(cmd: string): boolean {
  let m: RegExpExecArray | null
  GIT_CHECKOUT_RE.lastIndex = 0
  while ((m = GIT_CHECKOUT_RE.exec(cmd)) !== null) {
    const toks = m[1].trim().split(/\s+/).filter(Boolean)
    let skipNext = false
    for (const t of toks) {
      if (skipNext) {
        skipNext = false
        continue
      }
      // -B resets an existing branch to the start point: a ref rewrite.
      if (t === "--" || t === "-f" || t === "--force" || t === "-p" || t === "--patch" || t === "-B") return true
      if (t === "-b" || t === "-B" || t === "--orphan" || t === "-t" || t === "--track") {
        skipNext = true
        continue
      }
      if (t.startsWith("-")) continue
      if (t === "." || t.startsWith("./") || t.startsWith("~") || t.includes("/") || /\.\w+$/.test(t)) return true
    }
  }
  return false
}

function joinContinuations(cmd: string): string {
  return cmd.replace(/\\\r?\n/g, " ")
}

// Three forms of otherwise-blocked verbs lose nobody's work and are allowed
// in the source repo (2026-12-17; each was a false deny in the 14-day audit).
// The WHOLE argument list must fit the grammar; anything else — another
// option, a quoted word with a space, an expansion, a glob — stays blocked.
//
//   unstage named paths (the index entry only; the working tree is untouched):
//     git restore (--staged | -S) [-q | --quiet]... [--] <path>...
//     git reset [-q | --quiet]... [HEAD] -- <path>...
//   <path>: a plain word — not `.` / `..` / anything that normalizes to the
//   cwd or above it alone, not a `:` pathspec, no glob / expansion / quote
//   characters. So never `git restore <path>` (no --staged), `--worktree`,
//   `--source`, `-p`, `git reset` without `--` (`git reset HEAD~1`, bare
//   `git reset`), `--hard` / `--soft` / `--mixed` / `--merge` / `--keep`, a
//   tree-ish other than HEAD, or "everything" (`.`).
//
//   drop a scratch worktree:
//     git worktree remove [--force | -f]... <path>
//   <path>: one absolute path under /private/tmp or /tmp after resolving `..`
//   and symlinks — literal, or `$VAR` / `$VAR/sub` where the command assigns
//   VAR a literal path once (cdHints).
//
// Redirections after the arguments (`2>&1`, `>/dev/null`) are ignored. The
// verb of a harmless form is overwritten (same length), so the hazard tests
// below see everything else in the command unchanged.
const GIT_HARMLESS_RE = new RegExp(
  `(${GIT_PREFIX})(restore|reset|worktree\\s+remove)${GIT_B}((?:[0-9]*>&[0-9-]|[^|;&\\n)` + "`" + `])*)`,
  "g",
)

function gitPlainPath(t: string): boolean {
  if (!t || t.startsWith("-") || t.startsWith(":") || /['"\\$`(){}<>*?[\]~!#\x00-\x1f]/.test(t)) return false
  // `.`, `./`, `..`, `sub/..`, `../..`, `/`: the cwd or above it, i.e. "everything".
  const kept: string[] = []
  for (const x of t.split("/")) {
    if (x === "..") kept.pop()
    else if (x && x !== ".") kept.push(x)
  }
  return kept.length > 0
}

// at: where the git command stands in the text `vars` was read from (-1 =
// unknown: no variable is resolved).
function gitFormIsHarmless(verb: string, tail: string, vars?: LiteralVars, at = -1): boolean {
  const toks: string[] = []
  const words = tail.trim().split(/\s+/).filter(Boolean)
  for (let k = 0; k < words.length; k++) {
    const w = words[k]
    if (/^[0-9]*(?:>>?|<)$/.test(w)) k++ // `2> file`
    else if (!/^[0-9]*(?:>>?&?|<)[^<>]+$/.test(w)) toks.push(w) // not `2>/dev/null`, `2>&1`, `</dev/null`
  }
  if (verb === "restore") {
    let staged = false
    let i = 0
    for (; i < toks.length && toks[i] !== "--" && toks[i].startsWith("-"); i++) {
      if (toks[i] === "--staged" || toks[i] === "-S") staged = true
      else if (toks[i] !== "-q" && toks[i] !== "--quiet") return false
    }
    if (toks[i] === "--") i++
    return staged && i < toks.length && toks.slice(i).every(gitPlainPath)
  }
  if (verb === "reset") {
    let i = 0
    while (toks[i] === "-q" || toks[i] === "--quiet") i++
    if (toks[i] === "HEAD") i++
    if (toks[i] !== "--") return false
    return i + 1 < toks.length && toks.slice(i + 1).every(gitPlainPath)
  }
  // worktree remove
  const paths = toks.filter((t) => t !== "--force" && t !== "-f")
  if (paths.length !== 1) return false
  let p = paths[0]
  if (p.startsWith("$")) {
    // Only an assignment BEFORE this command (`git worktree remove $W;
    // W=/tmp/wt` removes whatever $W was).
    const v = vars && at >= 0 ? resolveLiteralVar(p, at, vars) : undefined
    if (!v) return false
    p = v
  }
  if (!p.startsWith("/") || /['"\\$`(){}<>*?[\]~!#]/.test(p)) return false
  const scratch = (d: string) => d.startsWith("/private/tmp/") || d.startsWith("/tmp/")
  return scratch(resolve(p)) && scratch(normalizePath(p)) && !isInChezmoiSource(p)
}

// base: the offset of `cmd` in the text `vars` was read from (-1 = unknown).
function gitHasHazard(cmd: string, vars?: LiteralVars, base = -1): boolean {
  let c = joinContinuations(cmd)
  try {
    c = c.replace(GIT_HARMLESS_RE, (all: string, pre: string, verb: string, tail: string, off: number) =>
      gitFormIsHarmless(verb.startsWith("worktree") ? "worktree" : verb, tail, vars, base < 0 ? -1 : base + off)
        ? pre + "x".repeat(verb.length) + tail
        : all,
    )
  } catch {
    // judged as written
  }
  return GIT_HAZARD_RE.test(c) || gitCheckoutRestoresFiles(c)
}

// ---------------------------------------------------------------------------
// Shell structure: quotes, heredocs, comments, segments, where the shell is
// ---------------------------------------------------------------------------

// One left-to-right lexer pass over a command line. All three strings have
// the SAME length, so offsets line up:
//   text:  $HOME expanded; a backslash-newline continuation (outside quotes
//          and comments) becomes two spaces;
//   code:  text with DATA blanked to "_": quoted commit messages (`-m '…'`,
//          `--message=…`), echo/printf arguments (unless the pipeline feeds a
//          shell), the body of a heredoc fed to cat/tee/git that expands
//          nothing and whose output isn't run (`bash -c "$(cat <<EOF …)"`,
//          `eval`, `source <(…)` run it), and comments. What's left may run.
//          A double-quoted string holding `$(` or a backtick stays code,
//          except the `-m "$(cat <<'EOF' … EOF)"` commit idiom.
//   quiet: text with EVERY quoted span, heredoc body and comment blanked:
//          only the outer shell's own syntax (separators, parens, cd).
//   spans: the outermost quoted spans' content ranges; `shellArg` = the
//          argument of `sh -c`, `eval`, `watch` (shell code of its own).
// `<<` starts a heredoc only in command context: not inside quotes, not in
// `$(( ))` / `(( ))` arithmetic (`1 << n` is a shift). Context checks look at
// most SCAN_WINDOW characters back, so the pass stays linear in the input.
//   spans[].pat: the quoted argument of a pattern command (grep, sed, awk,
//          perl, ruby, jq): a regex or a script, never this shell's code.
//   inert: heredoc bodies no shell runs (`python3 - <<'EOF'`, `cat > f <<EOF`)
//          — not the body of `bash <<EOF`, of `cat <<EOF | sh`, of a heredoc
//          inside `bash -c "$(…)"` / `eval`, nor an unquoted one that itself
//          holds `$(…)` or a backtick. Only the managed-write deny scan reads
//          `pat` and `inert` (maskData).
type Span = { a: number; b: number; data: boolean; shellArg: boolean; pat?: string }
type ShellScan = { text: string; code: string; quiet: string; spans: Span[]; inert: { a: number; b: number; pat?: string }[] }

const SCAN_WINDOW = 200
// The command owning a heredoc is cat/tee/git: its body is input, not code.
const DATA_HEREDOC_OWNER = /(?:^|[\s;&|(])(?:cat|tee|git)\b[^;&|()]*$/
// `<<[-]WORD` at the start of `s`: the whole delimiter word, quotes removed
// (`<<EOF`, `<<'EOF'`, `<<E"O"F`, `<<\EOF`, `<<END-PY`, `<<EOF!`). quoted =
// any part of it was quoted, so the body expands nothing. null = not a
// heredoc (`1 << n`, `<<` at the end).
function parseHeredocHead(s: string): { len: number; strip: boolean; quoted: boolean; delim: string } | null {
  if (!s.startsWith("<<")) return null
  let i = 2
  const strip = s[i] === "-"
  if (strip) i++
  while (s[i] === " " || s[i] === "\t") i++
  if (!/[A-Za-z_'"\\]/.test(s[i] ?? "")) return null
  let delim = ""
  let quoted = false
  while (i < s.length) {
    const c = s[i]
    if (c === "'" || c === '"') {
      const j = s.indexOf(c, i + 1)
      if (j < 0) return null
      delim += s.slice(i + 1, j)
      quoted = true
      i = j + 1
    } else if (c === "\\") {
      if (i + 1 >= s.length) return null
      delim += s[i + 1]
      quoted = true
      i += 2
    } else if (/[\s;&|<>()`]/.test(c)) break
    else {
      delim += c
      i++
    }
  }
  return delim ? { len: i, strip, quoted, delim } : null
}

// A heredoc body is skipped by the managed-write scan only when its owner is
// on this list: programs that read stdin as DATA or as a script in a language
// of their own. Everything else — a shell, `$SHELL`, a function, `{ …; }`,
// `( … )`, sudo / env / time / nice / exec wrappers — is scanned as before.
const INERT_OWNER_NAMES =
  "cat|tee|python[0-9.]*|node|bun|deno|ruby|perl|php|git|gh|jq|osascript|swift|sqlite3|psql|mysql|curl|wc|[ef]?grep|rg|g?sed|g?awk|typst|tr|cut|sort|head|tail|base64|xxd|column|pbcopy"
const INERT_HEREDOC_OWNER = new RegExp(String.raw`^\s*(?:(?:do|then|else)\s+)?(?:[A-Za-z_]\w*=\S*\s+)*(?:\\|\/[\w.+/-]*\/)?(${INERT_OWNER_NAMES})(?=\s|$)`)
// … and nothing on its header line may run the body or what it wrote: a pipe,
// a shell or a command runner by name, `$SHELL`.
const HEREDOC_RUNS =
  /\||\$\{?SHELL\b|(?:^|[\s;&|(/\\"'`])(?:(?:ba|z|da|k|fi|c|tc)?sh|source|eval|exec|xargs|parallel|sudo|su|ssh|env|command|nohup|time|nice|watch)(?=$|[\s;&|)"'`])/
// When the heredoc is WRITTEN TO A FILE (`cat > f <<EOF`, `tee f <<EOF`,
// `python3 - <<EOF > f`), the body is skipped only if nothing after it in the
// command could run a file: a shell or runner word (`bash f`, `source f`,
// `chmod +x f`, `make`, `xargs`, `env`, `sudo`, `time`, a `for` loop; not
// `nice`: `nice bash f` has `bash`), `.`
// or a path (`./f`, `/abs/f`, `~/f`, `$F`) in command position — except an
// absolute path to one of the allowlisted programs (`/usr/bin/python3 f`) —
// or an input redirect (`bash < f`). The file's name is not compared: `$F`
// and `${F}`, `./s.sh` and `s.sh`, `sh ./s*` are the same file.
const RUNS_LATER = new RegExp(
  String.raw`(?:^|[\s;&|(])(?:[\w.~/-]*\/)?(?:(?:ba|z|da|k|fi|c|tc)?sh|source|chmod|make|eval|exec|xargs|env|command|sudo|nohup|time|for)(?=$|[\s;&|)])` +
    String.raw`|(?:^|[;&|(\n]|\b(?:then|do|else)[ \t])[ \t]*(?:[A-Za-z_]\w*=[^\s;&|]*[ \t]+)*(?:\.[ \t]|["']?(?:\.{1,2}\/|\$|[/~](?!(?:[\w.+-]*\/)*(?:${INERT_OWNER_NAMES}|ls|diff|cmp|stat|file|echo|printf|true)(?=$|[\s;&|)]))))` +
    String.raw`|(?<!<)<(?![<&(])`,
  "g",
)
// Whether RUNS_LATER matches in text[after…]. A command with many heredocs
// asks once per heredoc, so the last match is remembered: each character is
// searched once per command, not once per heredoc.
let runsLaterMemo: { text: string; from: number; at: number } = { text: "", from: 0, at: -1 }

function runsLater(text: string, after: number): boolean {
  const from = Math.max(0, after - 1) // the newline that ends the body is the boundary
  if (runsLaterMemo.text === text && (runsLaterMemo.at >= from || (runsLaterMemo.at < 0 && runsLaterMemo.from <= from))) return runsLaterMemo.at >= 0
  RUNS_LATER.lastIndex = from
  const m = RUNS_LATER.exec(text)
  runsLaterMemo = { text, from, at: m ? m.index : -1 }
  return m !== null
}
const INERT_HEREDOC_CAP = 64

// head: the simple command before `<<` (quotes blanked); tail: the rest of
// the header line; line: both as written; text / after: the whole command
// and where the body ends. Returns the owner's name when the body is inert.
function inertHeredoc(head: string, tail: string, line: string, text: string, after: number): string | null {
  const owner = INERT_HEREDOC_OWNER.exec(head)
  if (!owner || HEREDOC_RUNS.test(head) || HEREDOC_RUNS.test(tail)) return null
  let writes = owner[1] === "tee"
  if (!writes)
    for (const m of line.matchAll(/>>?[|!]?\s*(['"]?)([^\s'"|;&()<>]+)\1/g))
      if (!/^\/dev\/(?:null|stdout|stderr|tty)$/.test(m[2])) writes = true
  if (writes && runsLater(text, after)) return null
  return owner[1]
}

// A simple command whose quoted arguments are patterns / scripts of its own.
const PATTERN_CMD =
  /^\s*(?:(?:do|then|else|time|sudo|command|xargs)\s+)*(?:[A-Za-z_]\w*=\S*\s+)*(?:\\|\S*\/)?([ef]?grep|rg|ag|g?sed|g?awk|perl|ruby|jq)(?=$|\s)/
// What precedes `$(`, `<(` or a backtick whose output a shell runs.
const EXEC_CTX = /(?:^|[\s;&|(])(?:(?:ba|z|da|k|fi)?sh\b[^;&|()]*|eval|source|\.)\s*["']?$/
// What precedes a quoted argument that is shell code of its own.
const SHELL_ARG_CTX = /(?:^|[\s;&|(])(?:(?:ba|z|da|k|fi)?sh(?:\s+-[a-zA-Z]+)*\s+-[a-zA-Z]*c[a-zA-Z]*|eval|watch(?:\s+-\S+)*)\s*$/
// A pipeline stage that runs its input as commands.
const FEEDS_SHELL = /\|\s*(?:sudo\s+(?:-\S+\s+)*)?(?:env\s+(?:\S+=\S*\s+)*)?(?:(?:ba|z|da|k|fi)?sh|eval|source|xargs|\.)(?=$|[\s;&|)])/

function scanShell(cmd: string): ShellScan {
  const t = expandHomeVars(cmd).split("")
  const n = t.length
  const code = t.slice()
  const quiet = t.slice()
  const blank = (arr: string[], a: number, b: number) => {
    for (let i = a; i < b; i++) arr[i] = "_"
  }
  const win = (arr: string[], a: number, b: number) => arr.slice(Math.max(a, b - SCAN_WINDOW), b).join("")
  type Frame = { kind: "dq" | "sub" | "arith" | "bt"; start: number; depth: number; exec: boolean; saved: number }
  const stack: Frame[] = []
  const spans: Span[] = []
  const echoSpans: Span[] = []
  const inert: { a: number; b: number; pat?: string }[] = []
  const pending: { strip: boolean; quoted: boolean; delim: string; owner: boolean; head: string | null; at: number; exec: boolean; sub: boolean; headEnd: number }[] = []
  let heredocs = 0
  let whole: string | undefined // the text, for inertHeredoc's "is that file run later" search
  let cmdStart = 0 // start of the current simple command (for context checks)
  const execHere = () => stack.some((f) => f.exec)
  const join = (i: number) => {
    t[i] = t[i + 1] = code[i] = code[i + 1] = quiet[i] = quiet[i + 1] = " "
  }
  const push = (kind: Frame["kind"], start: number, depth: number, exec: boolean, nextCmd: number) => {
    stack.push({ kind, start, depth, exec, saved: cmdStart })
    cmdStart = nextCmd
  }
  // A finished quoted span [i+1, j) opened at i.
  const span = (i: number, j: number, q: string) => {
    if (stack.some((f) => f.kind === "dq")) return // inside an outer "…": that one decides
    let data = false
    let echo = false
    const dyn =
      q === '"' &&
      /\$\(|`/.test(
        code
          .slice(i + 1, j)
          .join("")
          .replace(/\$\(\s*cat\s+<<-?\s*['"]?\w+['"]?/g, ""),
      )
    if (!dyn) {
      const head = quiet.slice(cmdStart, Math.min(i, cmdStart + SCAN_WINDOW)).join("")
      if (/^\s*(?:echo|printf)\b/.test(head)) data = echo = true
      else if (/(?:^|[\s;&|(])(?:\\|\S*\/)?git\b/.test(head) && /(?:\s-[a-zA-Z]*m|\s--message=?)\s*$/.test(win(quiet, cmdStart, i))) data = true
    }
    const sp: Span = { a: i + 1, b: j, data, shellArg: SHELL_ARG_CTX.test(win(quiet, cmdStart, i)) }
    // A pattern command's argument — unless it is a redirection's target, or
    // a "…" that itself runs commands (`grep "$(cp x ~/.zshrc)" f`).
    const pm = PATTERN_CMD.exec(quiet.slice(cmdStart, Math.min(i, cmdStart + SCAN_WINDOW)).join(""))
    if (pm && !/[<>][|!&]?\s*$/.test(win(quiet, cmdStart, i)) && !(q === '"' && /(?<!\\)(?:\$\(|`)/.test(t.slice(i + 1, j).join(""))))
      sp.pat = pm[1]
    if (data) blank(code, i + 1, j)
    blank(quiet, i + 1, j)
    spans.push(sp)
    if (echo) echoSpans.push(sp)
  }
  // Heredoc bodies start on the line after their header; returns where the
  // shell resumes (after the last delimiter line).
  const readBodies = (from: number): number => {
    let pos = from
    for (const h of pending) {
      const bodyStart = pos
      let end = n
      let after = n
      let found = false
      while (pos < n) {
        let e = pos
        while (e < n && t[e] !== "\n") e++
        const line = t.slice(pos, e).join("")
        if ((h.strip ? line.replace(/^\t+/, "") : line).trim() === h.delim) {
          end = pos
          after = e < n ? e + 1 : n
          found = true
          break
        }
        pos = e + 1
      }
      pos = after
      const tail = t.slice(h.headEnd, from - 1).join("")
      const body = h.quoted ? "" : t.slice(bodyStart, end).join("")
      // No terminator line: the delimiter was misread, or the body runs to the
      // end. Either way nothing after the header is taken for data.
      const data = found && h.owner && !h.exec && !tail.includes("|") && (h.quoted || !/\$\(|`/.test(body))
      // Never inside `$( … )` / backticks: what is captured may be run later
      // (`s=$(cat <<EOF …); eval "$s"`).
      if (found && !h.exec && !h.sub && h.head !== null && (h.quoted || !/(?<!\\)(?:\$\(|`)/.test(body)) && ++heredocs <= INERT_HEREDOC_CAP) {
        const owner = inertHeredoc(h.head, tail, t.slice(h.at - h.head.length, from - 1).join(""), (whole ??= t.join("")), after)
        // A perl / ruby script's own `> "/abs/file"` is still read (scriptWriteTargets).
        if (owner) inert.push(owner === "perl" || owner === "ruby" ? { a: bodyStart, b: end, pat: owner } : { a: bodyStart, b: end })
      }
      blank(quiet, bodyStart, end)
      if (data) blank(code, bodyStart, end)
    }
    pending.length = 0
    return pos
  }
  let i = 0
  while (i < n) {
    const f = stack[stack.length - 1]
    const c = t[i]
    if (f?.kind === "arith") {
      if (c === "(") f.depth++
      else if (c === ")" && --f.depth === 0) {
        stack.pop()
        cmdStart = f.saved
      }
      i++
      continue
    }
    if (f?.kind === "dq") {
      if (c === "\\") {
        if (t[i + 1] === "\n") join(i)
        i += 2
      } else if (c === '"') {
        stack.pop()
        cmdStart = f.saved
        span(f.start, i, '"')
        i++
      } else if (c === "$" && t[i + 1] === "(" && t[i + 2] === "(") {
        push("arith", i, 2, false, cmdStart)
        i += 3
      } else if (c === "$" && t[i + 1] === "(") {
        push("sub", i, 1, EXEC_CTX.test(win(quiet, f.saved, f.start)), i + 2)
        i += 2
      } else if (c === "`") {
        push("bt", i, 0, EXEC_CTX.test(win(quiet, f.saved, f.start)), i + 1)
        i++
      } else i++
      continue
    }
    // command context: top level, `$( … )`, `<( … )`, backticks
    if (c === "\\") {
      if (t[i + 1] === "\n") join(i)
      i += 2
    } else if (c === "\n") {
      i = pending.length > 0 ? readBodies(i + 1) : i + 1
      cmdStart = i
    } else if (c === "'") {
      let j = i + 1
      while (j < n && t[j] !== "'") j++
      span(i, j, "'")
      i = j + 1
    } else if (c === '"') {
      push("dq", i, 0, false, cmdStart)
      i++
    } else if (c === "#" && (i === 0 || /[\s;&|(]/.test(t[i - 1]))) {
      let e = i
      while (e < n && t[e] !== "\n") e++
      blank(code, i, e)
      blank(quiet, i, e)
      i = e
    } else if (c === "<" && t[i + 1] === "<") {
      if (t[i + 2] === "<") {
        i += 3 // here-string
        continue
      }
      const m = parseHeredocHead(t.slice(i, i + 128).join(""))
      if (!m) {
        i += 2
        continue
      }
      pending.push({
        strip: m.strip,
        quoted: m.quoted,
        delim: m.delim,
        owner: DATA_HEREDOC_OWNER.test(win(quiet, cmdStart, i)),
        // the whole simple command before `<<` (null = too long to judge)
        head: i - cmdStart <= 2 * SCAN_WINDOW ? quiet.slice(cmdStart, i).join("") : null,
        at: i,
        exec: execHere(),
        sub: stack.some((f) => f.kind === "sub" || f.kind === "bt"),
        headEnd: i + m.len,
      })
      i += m.len
    } else if (c === "$" && t[i + 1] === "(" && t[i + 2] === "(") {
      push("arith", i, 2, false, cmdStart)
      i += 3
    } else if (c === "$" && t[i + 1] === "(") {
      push("sub", i, 1, EXEC_CTX.test(win(quiet, cmdStart, i)), i + 2)
      i += 2
    } else if ((c === "<" || c === ">") && t[i + 1] === "(") {
      push("sub", i, 1, EXEC_CTX.test(win(quiet, cmdStart, i)), i + 2)
      i += 2
    } else if (c === "(" && t[i + 1] === "(" && /^\s*$/.test(win(quiet, cmdStart, i))) {
      push("arith", i, 2, false, cmdStart) // `(( … ))` arithmetic command
      i += 2
    } else if (c === "`") {
      if (f?.kind === "bt") {
        stack.pop()
        cmdStart = f.saved
      } else push("bt", i, 0, EXEC_CTX.test(win(quiet, cmdStart, i)), i + 1)
      i++
    } else if (c === "(") {
      if (f?.kind === "sub") f.depth++
      cmdStart = i + 1
      i++
    } else if (c === ")") {
      if (f?.kind === "sub" && --f.depth === 0) {
        stack.pop()
        cmdStart = f.saved
      }
      i++
    } else {
      if (c === ";" || c === "|" || c === "&") cmdStart = i + 1
      i++
    }
  }
  // An unterminated "…" runs to the end.
  const dq = stack.find((f) => f.kind === "dq")
  if (dq) {
    stack.length = 0
    span(dq.start, n, '"')
  }
  // echo/printf text piped into a shell is code after all.
  if (echoSpans.length > 0) {
    const q = quiet.join("")
    let p = 0
    for (const r of segmentRanges(q)) {
      let feeds: boolean | undefined
      for (; p < echoSpans.length && echoSpans[p].a < r.b; p++) {
        const sp = echoSpans[p]
        if (sp.a < r.a) continue
        feeds ??= FEEDS_SHELL.test(q.slice(r.a, r.b))
        if (!feeds) continue
        for (let k = sp.a; k < sp.b; k++) code[k] = t[k]
        sp.data = false
        sp.shellArg = true // its text is the commands the shell runs
      }
    }
  }
  return { text: t.join(""), code: code.join(""), quiet: quiet.join(""), spans, inert }
}

// A segment's text with what is not this shell's code replaced by MASK_CH
// (same length): the quoted arguments of pattern commands (Span.pat) and
// heredoc bodies no shell runs (ShellScan.inert). Spans that are shell code
// of their own (`sh -c '…'`) stay, and are walked separately as well.
function maskData(scan: ShellScan, s: SegCwd): string {
  let arr: string[] | undefined
  const fill = (a: number, b: number) => {
    const x = Math.max(a, s.a)
    const y = Math.min(b, s.b)
    if (x >= y) return
    arr ??= scan.text.slice(s.a, s.b).split("")
    for (let i = x; i < y; i++) if (arr[i - s.a] !== "\n") arr[i - s.a] = MASK_CH
  }
  for (let k = firstEndingAfter(scan.inert, s.a); k < scan.inert.length && scan.inert[k].a < s.b; k++) fill(scan.inert[k].a, scan.inert[k].b)
  for (let k = firstEndingAfter(scan.spans, s.a); k < scan.spans.length && scan.spans[k].a < s.b; k++) {
    const sp = scan.spans[k]
    if (sp.pat && !sp.shellArg) fill(sp.a, sp.b)
  }
  return arr ? arr.join("") : s.seg
}

// Index of the first range (sorted by position) that ends after `at`.
function firstEndingAfter(ranges: { a: number; b: number }[], at: number): number {
  let lo = 0
  let hi = ranges.length
  while (lo < hi) {
    const mid = (lo + hi) >> 1
    if (ranges[mid].b <= at) lo = mid + 1
    else hi = mid
  }
  return lo
}

// What a pattern command's script may write by itself, read out of its
// (masked) quoted arguments between `a` and `b`: awk / perl / ruby
// `> "/abs/file"` and sed's `w /abs/file`. Absolute and ~ paths only.
const SCRIPT_REDIRECT_RE = />>?\s*\\?["']?([~/][^\s"'\\;|&<>(){}]*)/g
const SED_WRITE_RE = /(?:^|[;{}/\s])w[ \t]+([~/][^\s'";}]*)/g

function scriptWriteTargets(text: string, spans: { a: number; b: number; pat?: string; shellArg?: boolean }[], a: number, b: number): string[] {
  const out: string[] = []
  for (let k = firstEndingAfter(spans, a); k < spans.length && spans[k].a < b && out.length < 64; k++) {
    const sp = spans[k]
    if (!sp.pat || sp.shellArg) continue
    const re = /^(?:g?awk|perl|ruby)$/.test(sp.pat) ? SCRIPT_REDIRECT_RE : /^g?sed$/.test(sp.pat) ? SED_WRITE_RE : null
    if (!re) continue
    for (const m of text.slice(sp.a, sp.b).matchAll(re)) {
      out.push(m[1])
      if (out.length >= 64) break
    }
  }
  return out
}

// Command boundaries in `quiet`: newline, `;`, `&&`, `||`, and a single `&`
// (which also backgrounds what precedes it: `bg`). `>&`, `&>`, `|&` are
// redirections, not separators. `sep` = what ended the range.
function segmentRanges(quiet: string): { a: number; b: number; bg: boolean; sep: string }[] {
  const out: { a: number; b: number; bg: boolean; sep: string }[] = []
  let start = 0
  const cut = (end: number, next: number, sep: string) => {
    out.push({ a: start, b: end, bg: sep === "&", sep })
    start = next
  }
  for (let i = 0; i < quiet.length; i++) {
    const c = quiet[i]
    if (c === "\n" || c === ";") cut(i, i + 1, c)
    else if (c === "|" && quiet[i + 1] === "|") {
      cut(i, i + 2, "||")
      i++
    } else if (c === "&") {
      if (quiet[i + 1] === "&") {
        cut(i, i + 2, "&&")
        i++
      } else if (!"<>|".includes(quiet[i - 1] ?? "") && quiet[i + 1] !== ">") cut(i, i + 1, "&")
    }
  }
  cut(quiet.length, quiet.length, "")
  return out
}

type SegCwd = {
  seg: string // the segment's text (trimmed)
  code: string // the same range of ShellScan.code
  a: number // its range in ShellScan.text
  b: number
  cur: string[] | null // where the shell stands while it runs (null = unknown)
  all: string[] // every directory the shell may have stood in so far
  evalCd: boolean // `eval "… cd …"`: an unfollowable hop in the current shell
}

// Cap on `all`: past it every relative hop is unknown (resolving each one
// against every directory seen doubles the set); absolute hops still count.
const CWD_SET_CAP = 64

// `git rev-parse --show-toplevel` from `dir`, by the filesystem alone (no
// git fork): the nearest ancestor holding `.git`. null = not in a repo.
function repoRoot(dir: string): string | null {
  for (let d = dir; ; d = dirname(d)) {
    if (existsSync(d + "/.git")) return d
    if (d === dirname(d)) return null
  }
}

// Walk a command's segments in order, tracking where its shell stands.
//   cur: known only while every hop so far was followable: a literal `cd` /
//        `pushd` to an existing directory (bare `cd` = $HOME). Unknown after
//        `cd -`, `cd $X`, popd, a zoxide hop (`z`, `\cd`, or a cd target that
//        isn't an existing directory — `cd` is zoxide here), or from an
//        unknown start.
//   all: the start dirs plus every hop, resolved against everything seen —
//        what a relative path may mean once cur is unknown.
// Scoping: a cd inside `( … )` / `$( … )` ends at the `)`; a cd in a
// backgrounded (`&`) segment or a pipeline moves only that child shell; a cd
// inside quotes or a heredoc is data (or another shell's business — see
// cwdHazard), never this shell's.
// What the DENY checks (cwdHazard, managedWriteHit) may read out of a
// command's own text to follow a `cd` (2026-12-17; the audit's "unfollowable
// cd" denials were `S=/private/tmp/…; cd $S && git init r && cd r && …`).
// Attribution walks without it, as before.
//   vars: NAME -> the literal absolute / ~ path it is assigned, when the
//         command assigns NAME exactly once, as a command of its own
//         (`V=/abs/path;`, `V=~/x &&`, `export V=/x`, on its own line), at
//         the top level (not inside `( … )`, `{ … }`, `$( … )`, quotes, a
//         heredoc or an if/for/while/case), with no expansion or glob in the
//         value — and nothing else in the command can set it (`for V in`,
//         `read V`, `unset V`, `V+=`, a second `V=`).
//   made: bare names the command itself creates before it may cd into them
//         (`mkdir -p sources && cd sources`, `git init -q r && cd r`).
// until: where the assignment stops being certain — the end of its `&&`
// chain when it follows `&&` (`make && V=/y && use $V; later $V`: only the
// first use is sure to see it; the later one may see what the pty's shell
// held before); Infinity otherwise, and when all that precedes it in the
// chain is one `cd` to an existing absolute directory.
type LiteralVars = Map<string, { val: string; end: number; until: number; firstUse?: number }>
type CdHints = { vars: LiteralVars; made: Set<string> }
// More assignments / mkdirs than this in one command: nothing is resolved.
const LITERAL_VAR_CAP = 256

// `quiet` = `text` with quoted spans, heredoc bodies and comments blanked.
// Every pass below is linear in the command's length.
function literalVars(text: string, quiet: string): LiteralVars {
  const vars: LiteralVars = new Map()
  if (!text.includes("=")) return vars
  // `eval`, `source` and `.` can set anything.
  if (/(?:^|[;&|({\n]|\b(?:then|do|else)[ \t])[ \t]*(?:[A-Za-z_]\w*=[^\s;&|]*[ \t]+)*(?:eval|source|\.)(?=[ \t])/.test(quiet)) return vars
  type Cand = { val: string; end: number; until: number }
  const cands = new Map<string, Cand | null>() // null = seen, but not a usable assignment
  const re = /(?<![\w$])([A-Za-z_]\w*)=(?:(['"])([~/][^'"$`\\\n]*)\2|([~/][^\s;&|()<>'"$`\\*?[{]*))(?=[ \t]*(?:$|[;&\n]))/g
  let opens: number[] | undefined
  let closes: number[] | undefined
  let oi = 0
  let ci = 0
  let pos = 0
  let paren = 0
  let brace = 0
  let seen = 0
  let m: RegExpExecArray | null
  while ((m = re.exec(text)) !== null) {
    if (++seen > LITERAL_VAR_CAP) return new Map()
    const name = m[1]
    const at = m.index
    if (quiet.startsWith(name + "=", at) === false) continue // inside quotes / a heredoc / a comment
    // What precedes it: nothing, `;`, a newline or a single `&` (it always
    // runs), `&&` (it runs if the chain got this far), optionally through
    // `export` & co. Anything else (`||`, `|`, `{`, `then`, a command word:
    // a prefix assignment) is not an assignment this can rely on.
    let j = at - 1
    while (j >= 0 && (quiet[j] === " " || quiet[j] === "\t")) j--
    const kw = /(?:^|[\s;&])(?:export|local|typeset|declare|readonly)$/.exec(quiet.slice(Math.max(0, j - 9), j + 1))
    if (kw && j < at - 1) {
      j -= kw[0].replace(/^[\s;&]/, "").length
      while (j >= 0 && (quiet[j] === " " || quiet[j] === "\t")) j--
    }
    const prev = j < 0 ? "" : quiet[j]
    const chained = prev === "&" && quiet[j - 1] === "&"
    if (!(prev === "" || prev === ";" || prev === "\n" || prev === "&") || (prev === "&" && !chained && /[<>|]/.test(quiet[j - 1] ?? ""))) {
      cands.set(name, null)
      continue
    }
    // At the top level: not inside ( … ), { … } or an if / for / while / case.
    for (; pos < at; pos++) {
      const c = quiet[pos]
      if (c === "(") paren++
      else if (c === ")") paren--
      else if (c === "{") brace++
      else if (c === "}") brace--
    }
    opens ??= [...quiet.matchAll(/(?:^|[\s;&|(])(?:if|case|for|while|until|select)(?=$|[\s;(])/g)].map((x) => x.index!)
    closes ??= [...quiet.matchAll(/(?:^|[\s;&|(])(?:fi|esac|done)(?=$|[\s;&|)])/g)].map((x) => x.index!)
    while (oi < opens.length && opens[oi] < at) oi++
    while (ci < closes.length && closes[ci] < at) ci++
    if (paren !== 0 || brace !== 0 || oi !== ci || cands.has(name)) {
      cands.set(name, null)
      continue
    }
    const end = at + m[0].length
    let until = Infinity
    // `cd /existing/dir && V=/x; …`: that cd doesn't fail, so V is set.
    let sure = false
    if (chained) {
      let k = j - 2
      while (k >= 0 && j - k < 4096 && quiet[k] !== ";" && quiet[k] !== "\n") k--
      const first = (k < 0 || quiet[k] === ";" || quiet[k] === "\n") && /^\s*cd[ \t]+(['"]?)([~/][^\s'"$`*?[\]{}\\;&|()<>]*)\1\s*$/.exec(text.slice(k + 1, j - 1))
      sure = !!first && isDirectory(normalizePath(first[2]))
    }
    if (chained && !sure) {
      until = quiet.length
      for (let k = end; k < quiet.length; k++) {
        const c = quiet[k]
        if (c === ";" || c === "\n" || c === ")" || c === "}" || (c === "|" && quiet[k + 1] === "|")) {
          until = k
          break
        }
        if (c === "&") {
          if (quiet[k + 1] === "&") k++
          else if (quiet[k + 1] !== ">" && !"<>|".includes(quiet[k - 1])) {
            until = k
            break
          }
        }
      }
    }
    cands.set(name, { val: m[3] ?? m[4], end, until })
  }
  if (cands.size === 0) return vars
  // Every other `V=` / `V+=` in the command is a second assignment — a prefix
  // one too (`V=/x cd $V`) — except re-exporting it to one command unchanged
  // (`V=$V python3 …`; `V=$V-2`, `V=$V.bak`, `V="$V"x` are new values).
  const sets = new Map<string, number>()
  for (const x of quiet.matchAll(/(?<![\w$])([A-Za-z_]\w*)\+?=(?!=)/g)) {
    const name = x[1]
    if (!cands.get(name)) continue
    const v = text.slice(x.index! + x[0].length, x.index! + x[0].length + name.length + 6)
    const self = ["$" + name, '"$' + name + '"', "${" + name + "}", '"${' + name + '}"'].some(
      (r) => v.startsWith(r) && /^$|[\s;&|)]/.test(v[r.length] ?? ""),
    )
    if (!self) sets.set(name, (sets.get(name) ?? 0) + 1)
  }
  // … and so is anything else that binds a name.
  for (const x of quiet.matchAll(/(?:^|[\s;&|(])(?:for|select)\s+([A-Za-z_]\w*)/g)) if (cands.has(x[1])) cands.set(x[1], null)
  for (const x of quiet.matchAll(/(?:^|[\s;&|(])(?:read|unset|getopts|printf|mapfile|readarray)(?=[ \t])([^;&|\n]*)/g))
    for (const w of x[1].slice(0, 4096).split(/[^\w]+/)) if (cands.has(w)) cands.set(w, null)
  for (const [name, c] of cands) if (c && sets.get(name) === 1) vars.set(name, c)
  return vars
}

function cdHints(scan: ShellScan): CdHints {
  const { text, quiet } = scan
  const made = new Set<string>()
  try {
    const vars = literalVars(text, quiet)
    const kw = /(?:^|[\s;&|(])(?:mkdir|git[ \t]+(?:init|clone))(?=[ \t])/g
    const tail = /[^;&|\n()<>]*/y
    let n = 0
    while (kw.exec(quiet) !== null) {
      if (++n > LITERAL_VAR_CAP) {
        made.clear()
        break
      }
      tail.lastIndex = kw.lastIndex
      const t = tail.exec(quiet)![0]
      kw.lastIndex = tail.lastIndex // the next keyword is past this command
      const next = quiet[tail.lastIndex]
      if (next !== undefined && !";&\n)".includes(next)) continue
      const w = /[ \t]([A-Za-z0-9_][\w.-]*)[ \t]*$/.exec(t.slice(-256))
      if (w) made.add(w[1])
    }
    return { vars, made }
  } catch {
    return { vars: new Map(), made: new Set() }
  }
}

// `$V`, `${V}`, `$V/sub/dir` with V in `vars`, assigned before `at` (and, for
// an assignment in an `&&` chain, within that chain).
function resolveLiteralVar(t: string, at: number, vars: LiteralVars): string | undefined {
  const m = /^\$(?:(\w+)|\{(\w+)\})((?:\/[^\s$`*?[\]{}'"\\]*)?)$/.exec(t)
  const v = m && vars.get(m[1] ?? m[2])
  return m && v && v.end <= at && at < v.until ? v.val.replace(/\/+$/, "") + m[3] || "/" : undefined
}

function walkSegmentCwds(cmd: string, start: string[] | null, scan: ShellScan = scanShell(cmd), hints?: CdHints): SegCwd[] {
  const { text, code, quiet, spans } = scan
  const home = normalizePath(process.env.HOME || "/")
  let cur: string[] | null = start && start.length > 0 ? [...new Set(start.map(normalizePath))] : null
  const all = new Set<string>(cur ?? [])
  const stack: (string[] | null)[] = []
  // `sep`: what ends the cd's segment. A literal path that doesn't exist (yet)
  // is entered after `&&` (`git worktree add ../wt && cd ../wt`), but after
  // `;` / newline the cd may fail and the old cwd still counts.
  // `{` depth up to the last cd looked at (a cd in a function body is not a
  // cd this command makes; hops come in order, so one running count).
  let bracePos = 0
  let braceDepth = 0
  const hop = (t: string | undefined, sep: string, at = 0) => {
    let next: string[]
    let literal = true
    let viaVar: { name: string; v: { end: number; firstUse?: number } } | undefined
    if (hints && hints.vars.size > 0 && t && t.startsWith("$")) {
      for (; bracePos < at; bracePos++) {
        if (quiet[bracePos] === "{") braceDepth++
        else if (quiet[bracePos] === "}") braceDepth--
      }
      const r = braceDepth === 0 ? resolveLiteralVar(t, at, hints.vars) : undefined
      if (r !== undefined) {
        const name = /\w+/.exec(t)![0]
        viaVar = { name, v: hints.vars.get(name)! }
        t = r
      }
    }
    if (t === undefined || t === "" || t.startsWith("#")) next = [home]
    else if (t.startsWith("-") || /[$`*?[]/.test(t) || (t.startsWith("~") && t !== "~" && !t.startsWith("~/"))) {
      cur = null
      return
    } else if (t.startsWith("/") || t.startsWith("~")) next = [normalizePath(t)] // still followed past the cap
    else {
      literal = t.includes("/") || t === "." || t === ".." || (hints?.made.has(t) ?? false)
      if (all.size >= CWD_SET_CAP) {
        cur = null
        return
      }
      if (!cur) {
        for (const d of [...all]) {
          if (all.size >= CWD_SET_CAP) break
          all.add(normalizePath(resolve(d, t)))
        }
        return // still unknown
      }
      next = [...new Set(cur.map((d) => normalizePath(resolve(d, t))))]
    }
    for (const d of next) if (all.size < CWD_SET_CAP) all.add(d)
    const dirs = next.filter(isDirectory)
    if (dirs.length === 0 && viaVar) {
      // `D=/tmp/new; cd $D && …` with nothing having named $D yet (no
      // `mkdir -p $D`, `git worktree add $D`): the cd fails, the shell stays.
      const { name, v } = viaVar
      if (v.firstUse === undefined) {
        const x = text.indexOf("$" + name, v.end)
        const y = text.indexOf("${" + name + "}", v.end)
        v.firstUse = Math.min(x < 0 ? Infinity : x, y < 0 ? Infinity : y)
      }
      if (v.firstUse >= at) {
        cur = null
        return
      }
    }
    if (dirs.length > 0) cur = dirs
    else if (!literal) cur = null // a bare word that isn't a directory: a zoxide query
    else if (sep === "&&") cur = next
    else cur = cur ? [...new Set([...cur, ...next])] : null
  }
  // `cd "$(git rev-parse --show-toplevel)"`: the repo root holding cur.
  const toTop = () => {
    const roots = cur ? [...new Set(cur.map(repoRoot).filter((r): r is string => r !== null))] : []
    cur = roots.length > 0 ? roots : null
    for (const r of roots) if (all.size < CWD_SET_CAP) all.add(r)
  }
  const out: SegCwd[] = []
  const CD_KW = /(?<=^|[\s|;&({])(?:cd|pushd)(?=$|[\s;&|)])/g
  const ZOXIDE_KW = /(?<=^|[\s|;&({])(?:popd|z|zi|\\cd|__zoxide_zi?)(?=$|[\s;&|)])/g
  const CD_OPTS = String.raw`(?:[ \t]+(?:-[LPe@]+|--)(?=[\s;&|)]|$))*`
  const CD_TARGET = new RegExp(CD_OPTS + String.raw`(?:[ \t]+(?:'([^']*)'|"([^"]*)"|([^\s;&|()]+)))?`, "y")
  const CD_TOPLEVEL = new RegExp(
    CD_OPTS + String.raw`[ \t]+(["']?)(?:\$\(\s*git\s+rev-parse\s+--show-toplevel\s*\)|` + "`" + String.raw`\s*git\s+rev-parse\s+--show-toplevel\s*` + "`" + String.raw`)\1(?=$|[\s;&|)])`,
    "y",
  )
  // `cd "$(chezmoi source-path)"` (no argument): the source dir itself.
  const CD_SOURCEPATH = new RegExp(
    CD_OPTS + String.raw`[ \t]+(["']?)(?:\$\(\s*chezmoi\s+source-path\s*\)|` + "`" + String.raw`\s*chezmoi\s+source-path\s*` + "`" + String.raw`)\1(?=$|[\s;&|)])`,
    "y",
  )
  let sp = 0 // spans before this segment are done with (both lists are in order)
  // A cd that may not run — after `&&` / `||`, or inside if/case/while/until/
  // for/select — moves only the rest of its own `&&` chain (which runs only if
  // the cd did). When that chain ends, cur is the union of where the shell
  // was before the chain's first such hop (`chainBase`) and where it is now.
  let prevSep = ""
  let construct = 0
  let chainBase: string[] | null | undefined
  const union = (x: string[] | null, y: string[] | null) => (x && y ? [...new Set([...x, ...y])] : null)
  for (const { a, b, bg, sep } of segmentRanges(quiet)) {
    const q = quiet.slice(a, b)
    if (/^\s*(?:if|while|until|for|case|select)\b/.test(q)) construct++
    const conditional = construct > 0 || prevSep === "&&" || prevSep === "||"
    const events = new Map<number, "cd" | "z">()
    for (const mm of q.matchAll(CD_KW)) events.set(mm.index!, "cd")
    for (const mm of q.matchAll(ZOXIDE_KW)) events.set(mm.index!, "z")
    // Parens after the segment's last real character close a subshell AFTER
    // this command ran; one before it (`$(…)/x`) closes mid-command.
    let last = q.length - 1
    while (last >= 0 && /[\s)]/.test(q[last])) last--
    const pipeline = /(?:^|[^|])\|(?![|&])/.test(q)
    const before = cur
    const beforeDepth = stack.length
    let pops = 0
    for (let i = 0; i < q.length; i++) {
      const c = q[i]
      if (c === "(") stack.push(cur)
      else if (c === ")") {
        if (i > last) pops++
        else if (stack.length > 0) cur = stack.pop()!
      } else {
        const ev = events.get(i)
        if (ev && conditional && chainBase === undefined) chainBase = cur
        if (ev === "z") cur = null
        else if (ev === "cd") {
          const at = a + i + (q.startsWith("pushd", i) ? 5 : 2)
          CD_TOPLEVEL.lastIndex = at
          CD_SOURCEPATH.lastIndex = at
          if (CD_TOPLEVEL.test(text)) toTop()
          else if (CD_SOURCEPATH.test(text)) hop(CHEZMOI_SOURCE_DIR, sep)
          else {
            CD_TARGET.lastIndex = at
            const tm = CD_TARGET.exec(text)
            hop(tm ? (tm[1] ?? tm[2] ?? tm[3]) : undefined, sep, at)
          }
        }
      }
    }
    let a2 = a
    let b2 = b
    while (a2 < b2 && /\s/.test(text[a2])) a2++
    while (b2 > a2 && /\s/.test(text[b2 - 1])) b2--
    while (sp < spans.length && spans[sp].a < a) sp++
    let evalCd = false
    if (/^\s*eval\b/.test(q)) {
      for (let k = sp; k < spans.length && spans[k].a < b; k++) {
        const s = spans[k]
        if (!s.data && /(?:^|[\s;&|({])(?:cd|pushd|popd|z)(?=$|[\s;&|)])/.test(text.slice(s.a, s.b))) evalCd = true
      }
    }
    if (a2 < b2) out.push({ seg: text.slice(a2, b2), code: code.slice(a2, b2), a: a2, b: b2, cur: cur ? [...cur] : null, all: [...all], evalCd })
    for (; pops > 0 && stack.length > 0; pops--) cur = stack.pop()!
    if (bg || pipeline) {
      cur = before
      stack.length = Math.min(stack.length, beforeDepth)
    }
    if (evalCd) cur = null
    if (/^\s*(?:fi|done|esac)\b/.test(q)) construct = Math.max(0, construct - 1)
    if (sep !== "&&" && chainBase !== undefined) {
      cur = union(chainBase, cur)
      chainBase = undefined
    }
    prevSep = sep
  }
  return out
}

// `git -C /abs`, `--git-dir=/abs`, `GIT_DIR=/abs …`: the git call names its
// repo, so the shell's cwd doesn't matter (bashHazardsChezmoiRepo judges
// these when they name the source).
const EXPLICIT_REPO_RE = new RegExp(
  `${GIT_WORD}(?:${GIT_OPT}\\s+)*?(?:-C\\s*|--git-dir(?:=|\\s+)|--work-tree(?:=|\\s+))['"]?[/~]` +
    String.raw`|(?:^|[\s|;&(])(?:export\s+)?GIT_(?:DIR|WORK_TREE)=['"]?[/~]`,
)

// Git hazards judged by where the shell stands, segment by segment (Pattern
// A3/B's successor). `start` = where the shell is when the command begins
// (null = unknown). A hazard segment is denied when its cwd is inside the
// source tree ("src"), or unknown ("unknown": an unknown start, or a hop
// this text can't follow) unless the git call names an absolute repo.
// Commit messages, echo text and data heredocs are blanked (ShellScan.code).
// Shell code inside quotes — the argument of `sh/bash/zsh -c`, `eval`,
// `watch`, or any quoted text that changes directory — is walked again as a
// command of its own from the segment's cwd, so `bash -c 'git stash'` and
// `bash -c 'cd <src> && git stash'` are caught, while `rg 'git reset' x`
// (a search, not a command) is not.
const CD_ISH = /(?:^|[\s;&|({])(?:cd|pushd|popd|z|zi|\\cd)(?=$|[\s;&|)])/
const NESTED_MAX_DEPTH = 3

// Walk `cmd` segment by segment and, for each segment, its quoted spans that
// are shell code of their own (a `sh -c` / `eval` / `watch` argument, or
// quoted text that cds) — `visit(s, inner?)`: inner = such a span's text.
// Linear: segments and spans are both in order.
function walkWithNested(
  cmd: string,
  start: string[] | null,
  depth: number,
  visit: (s: SegCwd, nested: string[], scan: ShellScan, hints: CdHints) => boolean,
): boolean {
  const scan = scanShell(cmd)
  const hints = cdHints(scan)
  let p = 0
  for (const s of walkSegmentCwds(cmd, start, scan, hints)) {
    const nested: string[] = []
    while (p < scan.spans.length && scan.spans[p].a < s.a) p++
    if (depth < NESTED_MAX_DEPTH) {
      for (let k = p; k < scan.spans.length && scan.spans[k].a < s.b; k++) {
        const sp = scan.spans[k]
        if (sp.data) continue
        const inner = scan.text.slice(sp.a, sp.b)
        if (sp.shellArg || CD_ISH.test(inner)) nested.push(inner)
      }
    }
    if (visit(s, nested, scan, hints)) return true
  }
  return false
}

function cwdHazard(cmd: string, start: string[] | null, depth = 0): { kind: "src"; dir: string } | { kind: "unknown" } | null {
  let hit: { kind: "src"; dir: string } | { kind: "unknown" } | null = null
  walkWithNested(cmd, start, depth, (s, nested, _scan, hints) => {
    for (const inner of nested) {
      hit = cwdHazard(inner, s.cur, depth + 1)
      if (hit) return true
    }
    hit = segHazard(s, hints)
    return hit !== null
  })
  return hit
}

function segHazard(s: SegCwd, hints?: CdHints): { kind: "src"; dir: string } | { kind: "unknown" } | null {
  if (!gitHasHazard(s.code, hints?.vars, s.a)) return null
  if (EXPLICIT_REPO_RE.test(s.code)) return null
  if (s.cur === null) return { kind: "unknown" }
  const dir = s.cur.find((d) => isInChezmoiSource(d))
  return dir ? { kind: "src", dir } : null
}

// STEP C's check, per segment and into nested shell code (`bash -c "cd X &&
// echo > f"` resolves f against X): the managed path a segment writes, if
// any. A relative target resolves against where the shell stands (`cur`),
// or every directory it may have reached (`all`) once a hop can't be followed.
function managedWriteHit(cmd: string, start: string[], managed: string[], depth = 0): string | null {
  let hit: string | null = null
  walkWithNested(cmd, start, depth, (s, nested, scan) => {
    for (const inner of nested) {
      hit = managedWriteHit(inner, s.cur ?? s.all, managed, depth + 1)
      if (hit) return true
    }
    // Operators and command words are looked for in `mask` (pattern-command
    // arguments and heredoc bodies no shell runs blanked out), operands read
    // from the segment itself — see bashWriteTargetsForDeny.
    let mask = s.seg
    let writeTargets: WriteTarget[]
    try {
      mask = maskData(scan, s)
      writeTargets = bashWriteTargetsForDeny(s.seg, mask)
      // … and what a masked awk / perl / sed script writes by itself.
      for (const raw of scriptWriteTargets(scan.text, scan.spans, s.a, s.b)) writeTargets.push({ raw, inPlace: false })
      for (const raw of scriptWriteTargets(scan.text, scan.inert, s.a, s.b)) writeTargets.push({ raw, inPlace: false })
    } catch (e) {
      // Never fail open: the targets as they were read before 2026-12-17.
      debugLog("deny-path target parse failed; old reading used", { error: String(e) })
      mask = s.seg
      writeTargets = pathsFromBashWriteTargets(s.seg).map((raw) => ({ raw, inPlace: false }))
    }
    // Only WRITE targets are blocked; a segment that merely reads or names a
    // managed path (e.g. `cat ~/.zshrc`) has no write target -> allowed.
    if (!bashHasWriteIntent(mask) && writeTargets.length === 0) return false
    // Prefer explicit write targets (incl. glued `cmd>~/x` redirects); fall
    // back to all path tokens only when a write-intent segment produced no
    // parseable target (exotic quoting).
    const candidatePaths: WriteTarget[] =
      writeTargets.length > 0 ? writeTargets : pathsFromBashCommandMasked(s.seg, mask).map((raw) => ({ raw, inPlace: false }))
    const where = s.cur ?? s.all
    const dirs: (string | undefined)[] = where.length > 0 ? where : [undefined]
    for (const { raw, inPlace, into, glob } of candidatePaths) {
      for (const d of dirs) {
        if (glob) {
          // `sed -i … *.conf`: the managed files the pattern matches.
          const g = globTarget(raw, d, managed)
          if (g) {
            hit = g
            return true
          }
          continue
        }
        let p = normalizePath(resolveAgainstWorkdir(raw, d))
        // An in-place editor's operand counts only as a file it could edit.
        if (inPlace && !editableFileTarget(p)) continue
        // A copy into an existing directory writes <dir>/<source name>.
        if (into && isDirectory(p)) {
          const inside = into.map((name) => normalizePath(p + "/" + name)).find((q) => touchesManagedPath(q, managed))
          if (!inside) continue
          p = inside
        }
        if (touchesManagedPath(p, managed)) {
          hit = p
          return true
        }
      }
    }
    return false
  })
  return hit
}

// The first managed path a glob operand matches. The directory before the
// first glob character is normalized like any path; the rest is the pattern.
// A pattern too wild to compile (globToRegExp) matches its whole directory.
function globTarget(raw: string, workdir: string | undefined, managed: string[]): string | null {
  const abs = resolveAgainstWorkdir(raw, workdir)
  const g = abs.search(/[*?[{]/)
  const cut = g < 0 ? abs.length : abs.lastIndexOf("/", g)
  if (cut < 0) return null // relative, and nowhere to resolve it against
  const dir = normalizePath(abs.slice(0, cut) || "/").replace(/\/$/, "")
  const re = globToRegExp(dir + abs.slice(cut))
  return (re ? managed.find((m) => re.test(m)) : managed.find((m) => m.startsWith(dir + "/"))) ?? null
}

// managedWriteHit must never fail open: if the scan itself throws, the whole
// command is read the plain way (no cwd walk, no masking).
function managedWriteHitSafe(cmd: string, start: string[], managed: string[]): string | null {
  try {
    return managedWriteHit(cmd, start, managed)
  } catch (e) {
    debugLog("managed-write scan failed; plain reading used", { error: String(e) })
    const dirs: (string | undefined)[] = start.length > 0 ? start : [undefined]
    for (const seg of splitBashSegments(cmd)) {
      const targets = pathsFromBashWriteTargets(seg)
      if (!bashHasWriteIntent(seg) && targets.length === 0) continue
      for (const raw of targets.length > 0 ? targets : pathsFromBashCommand(seg)) {
        for (const d of dirs) {
          const q = normalizePath(resolveAgainstWorkdir(raw, d))
          if (touchesManagedPath(q, managed)) return q
        }
      }
    }
    return null
  }
}

function resolveAgainstWorkdir(raw: string, workdir?: string): string {
  if (!workdir || raw.startsWith("/") || raw.startsWith("~")) return raw
  return resolve(normalizePath(workdir), raw)
}

// Hazards that name the source repo explicitly, wherever the shell stands.
// Dirs are read from the text; the hazard test runs on ShellScan.code (same
// offsets), so a commit message can't trip it. The cwd-dependent forms (the
// old Pattern A3 "workdir is the source" and Pattern B "cd <src> && …") are
// cwdHazard's job: it follows each segment's real cwd.
function bashHazardsChezmoiRepo(cmd: string): boolean {
  const scan = scanShell(cmd)
  const { text, code } = scan
  const vars = cdHints(scan).vars
  const inSrc = (d: string) => {
    const dir = normalizePath(d.replace(/\/\.git$/, ""))
    return dir === CHEZMOI_SOURCE_DIR || dir.startsWith(CHEZMOI_SOURCE_DIR + "/")
  }
  // `chezmoi git [--] <verb ...>` always runs in the source repo: re-test the
  // tail with the same hazard set as a bare `git` (no duplicated alternation).
  const chezmoiGitRe = /(?:^|[\s|;&(])chezmoi\s+git\b\s+(?:--\s+)?/g
  let m: RegExpExecArray | null
  while ((m = chezmoiGitRe.exec(code)) !== null) {
    if (gitHasHazard("git " + code.slice(m.index + m[0].length), vars, m.index + m[0].length - 4)) return true
  }
  // Pattern A1: explicit `git -C <chezmoi-src>` + write-class git verb.
  const gitDashCRe = new RegExp(`${GIT_WORD}(?:${GIT_OPT}\\s+)*?-C\\s*(['"]?)([^\\s'"|;&]+)\\1`, "g")
  while ((m = gitDashCRe.exec(text)) !== null) {
    if (inSrc(m[2]) && gitHasHazard(code.slice(m.index), vars, m.index)) return true
  }
  // Pattern A2: `git --git-dir=<chezmoi-src>/.git` (or --work-tree=) + verb.
  const gitDirRe = /(?:^|[\s|;&(])(?:\\|[^\s|;&()<>'"]*\/)?git\s+(?:[^|;&\n]*?\s+)?(?:--git-dir|--work-tree)(?:=|\s+)(['"]?)([^\s'"|;&]+)\1/g
  while ((m = gitDirRe.exec(text)) !== null) {
    if (inSrc(m[2]) && gitHasHazard(code.slice(m.index), vars, m.index)) return true
  }
  // Pattern A2.5: GIT_DIR / GIT_WORK_TREE env vars in the command preamble.
  const gitEnvRe = /(?:^|[\s|;&(])(?:export\s+)?(?:GIT_DIR|GIT_WORK_TREE)=(['"]?)([^\s'"|;&]+)\1/g
  while ((m = gitEnvRe.exec(text)) !== null) {
    if (inSrc(m[2]) && gitHasHazard(code.slice(m.index), vars, m.index)) return true
  }
  return false
}

// ---------------------------------------------------------------------------
// NEW shape-tolerant tool_input extractors
// ---------------------------------------------------------------------------

// extractShell: pull the command string + workdir from a shell-family tool_input
// across all known shapes. command/cmd may be a STRING or an ARRAY; workdir may
// live under several key names (working_directory is the exec_command/local_shell
// array-family field).
function extractShell(ti: any): { cmd: string; workdir?: string } {
  if (!ti) return { cmd: "" }
  let cmd = ""
  if (typeof ti.command === "string") cmd = ti.command
  else if (Array.isArray(ti.command)) cmd = ti.command.join(" ")
  else if (typeof ti.cmd === "string") cmd = ti.cmd
  else if (Array.isArray(ti.cmd)) cmd = ti.cmd.join(" ")
  else if (typeof ti.script === "string") cmd = ti.script

  let workdir: string | undefined
  for (const key of [
    "workdir",
    "working_directory",
    "cwd",
    "workingDirectory",
    "directory",
    "working_dir",
    "dir",
  ]) {
    if (typeof ti[key] === "string" && ti[key]) {
      workdir = ti[key]
      break
    }
  }
  return { cmd, workdir }
}

// ---------------------------------------------------------------------------
// Output helpers
// ---------------------------------------------------------------------------

function denyPreToolUse(reason: string): never {
  let r = reason
  if (!r || !r.trim()) {
    r = "[chezmoi-guard] blocked: chezmoi-managed path or hazardous git operation."
  }
  process.stdout.write(
    JSON.stringify({
      hookSpecificOutput: {
        hookEventName: "PreToolUse",
        permissionDecision: "deny",
        permissionDecisionReason: r,
      },
    }),
  )
  process.exit(0)
}

function allow(): never {
  process.exit(0) // EMPTY stdout
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

function handlePreToolUse(input: any): void {
  const ti = input.tool_input ?? {}
  const name = input.tool_name
  if (VERBOSE) debugLog("pretool", { session_id: input.session_id, name })
  // Where the shell actually stands (null = unknown): Bash's hook cwd; for a
  // pty run, tmux's pane_current_path of this session's window — the
  // persistent shell keeps every earlier `cd`, so the session cwd says
  // nothing; spawn_pty's cwd param or $HOME. Sampled once, used by the stamp
  // and by STEP B / C.
  const shellCmd = isShellTool(name) ? extractShell(ti).cmd : ""
  const shellAt: string[] | null = shellCmd ? shellCwds(input, name, ti) : null
  // Start of this call's attribution window. Written before any deny below
  // (a denied call never gets a PostToolUse; GC sweeps its stamp). For a call
  // that can time-attribute it also carries the shell's cwd and the source
  // repo's dirty-set snapshot (see the attribution section).
  if (isShellTool(name)) stampToolStart(input, name, ti, shellCmd ? shellAt : undefined)

  // STEP A: edit-class tools (Edit/Write/MultiEdit/NotebookEdit). EXACT managed
  // match (mirrors the opencode BLOCKED_TOOLS path — NOT prefix; prefix on
  // edit-class would over-block directories). NotebookEdit uses a FORWARD-COMPAT
  // dual-key read: notebook_path OR file_path, so a CC build that sends file_path
  // for notebooks still triggers the block.
  const editPaths: string[] = []
  if (name === "Edit" || name === "Write" || name === "MultiEdit") {
    if (typeof ti.file_path === "string" && ti.file_path) editPaths.push(ti.file_path)
  } else if (name === "NotebookEdit") {
    const nb =
      typeof ti.notebook_path === "string" && ti.notebook_path
        ? ti.notebook_path
        : typeof ti.file_path === "string" && ti.file_path
          ? ti.file_path
          : ""
    if (nb) editPaths.push(nb)
  }
  if (editPaths.length > 0) {
    const managed = loadManaged({ coldSpawnOnly: true })
    for (const raw of editPaths) {
      const p = normalizePath(raw)
      if (managedHas(p, managed)) {
        debugLog("deny edit managed", { session_id: input.session_id, path: p })
        denyPreToolUse(managedPathError(p))
      }
    }
  }

  // Shell branch: Bash and the MCP pty shell tools. Every check runs against
  // the session cwd (as before) AND where the shell really stands (shellAt) —
  // see the CWD note in the header.
  const { cmd, workdir } = isShellTool(name) ? extractShell(ti) : { cmd: "", workdir: undefined }
  const resolvedWorkdir = workdir || input.cwd
  const bases = [...new Set([...(resolvedWorkdir ? [resolvedWorkdir] : []), ...(shellAt ?? [])])]

  // STEP B: git-hazard against the chezmoi source repo: named explicitly
  // (bashHazardsChezmoiRepo), or by where each segment runs (cwdHazard, from
  // the session cwd and the shell's real cwd; from nowhere known when a pty's
  // cwd can't be determined).
  if (cmd) {
    const unknownPtyCwd = name === "mcp__pty__run" && shellAt === null
    let note = ""
    let hazard = bashHazardsChezmoiRepo(cmd)
    if (!hazard) {
      const h = cwdHazard(cmd, unknownPtyCwd ? null : bases)
      if (h) {
        hazard = true
        if (h.kind === "unknown" && unknownPtyCwd) {
          note =
            `\nThe pty shell's cwd could not be determined, so it may be the source repo.\n` +
            `If this is another repo, start the command with \`cd /abs/path/to/repo && \`.`
        } else if (h.kind === "unknown") {
          note =
            `\nThe command changes directory in a way this guard can't follow (\`cd "$d"\`,\n` +
            `\`cd $VAR\`, z, \`cd -\`, popd, or a bare name that isn't an existing directory),\n` +
            `so the git command may run in the source repo. Use a literal absolute path:\n` +
            `\`cd /abs/path/to/repo && git …\` (or \`git -C /abs/path/to/repo …\`).`
        } else if (name === "mcp__pty__run" && (shellAt ?? []).some((d) => normalizePath(d) === h.dir)) {
          note = `\nThe pty shell is in ${h.dir} (the persistent shell keeps earlier \`cd\`s).`
        }
      }
    }
    if (hazard) {
      debugLog("deny git hazard", { session_id: input.session_id, unknownPtyCwd })
      denyPreToolUse(GIT_HAZARD_MESSAGE + note + "\nCommand (truncated): " + cmd.slice(0, 240))
    }
  }

  // STEP C: per-segment write check (PREFIX-aware touchesManagedPath). A
  // relative target resolves against where the shell stands at that segment
  // (walkSegmentCwds `cur`: the session cwd and the shell's real cwd, moved by
  // every followable `cd`), or — once a hop can't be followed — against every
  // directory it may have reached (`all`).
  if (cmd) {
    const managed = loadManaged({ coldSpawnOnly: true })
    const p = managedWriteHitSafe(cmd, bases, managed)
    if (p) {
      debugLog("deny bash write managed", { session_id: input.session_id, path: p })
      denyPreToolUse(managedPathError(p))
    }
  }

  allow()
}

function handlePostToolUse(input: any): void {
  const ti = input.tool_input ?? {}
  const name = input.tool_name
  const sid = input.session_id
  if (VERBOSE) debugLog("posttool", { session_id: sid, name })
  // A failed edit-class call wrote nothing; a failed SHELL call may have.
  const failed = input.hook_event_name === "PostToolUseFailure"
  const stamp = isShellTool(name) ? takeToolStart(input) : undefined

  // Managed-set TTL refresh lives here (non-blocking event): cheap when fresh,
  // one `chezmoi managed` spawn per 300s otherwise. PreToolUse never spawns.
  refreshManagedIfStale()

  // Does this call time-attribute? Write-capable shell call AND it could
  // reach chezmoi files: named them, or its shell stood somewhere that
  // reaches them at the call's start (stamp) or end (sampled now; outside
  // the session lock — it may ask tmux). No stamp -> start unknown -> yes.
  let callAttributes = false
  const attribCmd = isShellTool(name) ? extractShell(ti).cmd : ""
  if (shouldAttribute(name, attribCmd)) {
    const pre = stamp ? stamp.cwds : null
    try {
      callAttributes =
        chezmoiRelevant(attribCmd) ||
        shellReachesChezmoi(attribCmd, pre) ||
        shellReachesChezmoi(attribCmd, shellCwds(input, name, ti))
    } catch (e) {
      callAttributes = true // the gate fails toward attributing, never toward a blind spot
      debugLog("attribution gate error (attributing)", { session_id: sid, error: String(e) })
    }
    if (!callAttributes && VERBOSE) debugLog("attribution gated: cwd cannot reach chezmoi", { session_id: sid, cwds: pre })
  }

  withSessionLock(sid, (state) => {
    // STEP remember (always; no exit_code skip — git status self-heals).
    // Edit-class tools use the SAME dual-key path logic as PreToolUse STEP A.
    const editPaths: string[] = []
    if (name === "Edit" || name === "Write" || name === "MultiEdit") {
      if (typeof ti.file_path === "string" && ti.file_path) editPaths.push(ti.file_path)
    } else if (name === "NotebookEdit") {
      const nb =
        typeof ti.notebook_path === "string" && ti.notebook_path
          ? ti.notebook_path
          : typeof ti.file_path === "string" && ti.file_path
            ? ti.file_path
            : ""
      if (nb) editPaths.push(nb)
    }
    let shellCmd = ""
    if (editPaths.length > 0) {
      if (!failed) claimExactWrites(state, editPaths)
    } else if (isShellTool(name)) {
      const { cmd, workdir } = extractShell(ti)
      shellCmd = cmd
      const resolvedWorkdir = workdir || input.cwd
      if (cmd) {
        // Only parsed WRITE TARGETS are remembered. Until 2026-12-03 a
        // write-intent segment remembered every path it named, reads
        // included, so `grep -rl x ~/.local/share/chezmoi 2>/dev/null` put
        // the whole source tree on the session's record. A writer the
        // parser can't see (a heredoc'd script, an editor) is the evidence
        // attribution's job: it records what actually changed.
        const targets: string[] = []
        // Relative targets resolve against the source-tree directories the
        // shell stands in at that segment (walkSegmentCwds `cur`, from the
        // session cwd and the pty's cwd at the call's start; `all` once a hop
        // can't be followed).
        const bases = [...(resolvedWorkdir ? [resolvedWorkdir] : []), ...(stamp?.cwds ?? [])]
        for (const { seg, cur, all } of walkSegmentCwds(cmd, bases)) {
          const srcDirs = (cur ?? all).filter((d) => isInChezmoiSource(d))
          const targetPaths = pathsFromBashWriteTargets(seg)
          if (!bashHasWriteIntent(seg) && !(srcDirs.length > 0 && targetPaths.length > 0)) continue
          const resolveSeg = (ps: string[]) =>
            srcDirs.length === 0
              ? ps
              : ps.flatMap((p) => (p.startsWith("/") || p.startsWith("~") ? [p] : srcDirs.map((d) => resolveAgainstWorkdir(p, d))))
          targets.push(...resolveSeg(targetPaths.filter((p) => !/^\/dev\//.test(p))))
        }
        rememberSourceWrites(state, targets)
        if (!shellCallFailed(input)) claimExactWrites(state, targets)
      }
    }
    // STEP attribute by evidence: what actually changed on disk while this
    // shell call ran — or, while something we started may still be running
    // (lingerUntil), since the previous hook event (source tree, source
    // commits, managed live targets). Catches every writer the text
    // heuristics above cannot see. Gated on reachability (the shell named
    // chezmoi, or stood somewhere it could reach chezmoi files from, at the
    // call's start or end), and filtered by content against the PreToolUse
    // snapshot — see the attribution section.
    // Two windows, attributed separately: this call's run time (its own
    // snapshot and command), then — while something we left running may
    // still write — everything since the previous hook event, limited to what
    // the lingering commands name (or, for a broad one, newly dirtied). Both
    // passes read commits from the SAME starting HEAD, each with its own
    // window and filters: the call pass moves state.headSha, and a commit our
    // lingering job made before this call began would otherwise be skipped.
    const now = Date.now()
    const managedNow = readManagedCache().paths
    const head0 = state.headSha
    if (callAttributes)
      attributeSessionWrites(state, stamp?.start ?? Math.max(state.lastSeenAt, now - UNSTAMPED_WINDOW_MS), managedNow, stamp?.snap, {
        cmd: shellCmd,
        cwds: stamp?.cwds ?? null,
      })
    if (state.lingerUntil > 0 && state.lastSeenAt > 0) {
      const headAfterCall = state.headSha
      state.headSha = head0
      attributeLingering(state, managedNow)
      if (!state.headSha) state.headSha = headAfterCall
    }
    expireLinger(state, now) // final sweep done for what lapsed
    let scope: LingerCmd | undefined
    try {
      // A broad command's base: what was already dirty (somebody's work in
      // progress) when THIS command started — its PreToolUse snapshot, so a
      // write the job makes before this PostToolUse is not taken for
      // somebody else's; `git status` now only when there is no snapshot.
      const baseOf = () => (stamp?.snap ? [...stamp.snap.keys()] : (sourceDirtyRels() ?? null))
      scope = lingerScope(input, name, ti, shellCmd, stamp?.cwds ?? null, now + LINGER_MS, baseOf)
    } catch (e) {
      debugLog("lingerScope error", { session_id: sid, error: String(e) })
    }
    if (scope) {
      state.lingerUntil = now + LINGER_MS
      state.lingerCmds = addLingerCmd(state.lingerCmds, scope)
    }
    state.lastSeenAt = now
    // STEP recompute: prune + persist via the lock writer.
    pendingTouchedPaths(state)
    // DO NOT touch continuationFiredAt/continuationCount here (Stop backstop).
  })

  process.exit(0) // EMPTY stdout
}

// ---------------------------------------------------------------------------
// External subagents: agent-spawn CHILD mode (2026-11-25)
//
// A tab agent that another agent started with `agent-spawn` (born with env
// AGENT_ROLE=child, AGENT_SPAWN_ID, AGENT_PARENT_PANE, AGENT_PARENT_KEY and
// the window options @agent_parent / @agent_parent_pane / @agent_spawn_id;
// see ~/.config/tmux/docs/agent-tab-indicator.md §8) is a worker: its parent
// reviews its changes and commits them, as a native subagent's writes are its
// parent's to finish. So while a child's parent is there:
//   - Stop demands no commit and does NOT block. It hands the child's pending
//     chezmoi paths (uncommitted, unpushed or drifted) to the PARENT's
//     session state through the handoff inbox below, and records them in the
//     child's agent-spawn dir, <spawn dir>/<id>/chezmoi-paths.json (0600,
//     {paths:[abs], exact:[abs], at:<epoch s>}), which `agent-spawn
//     result`/`wait` append to the child's reply for that turn. No block:
//     the indicator's Stop (a parallel hook) captures the turn's reply and
//     wakes the parent once per turn, so a block's follow-up reply would
//     never reach the parent (or would overwrite the real report).
//   - Only when that hand-over fails (the inbox write; or, for a parent with
//     no guard port, the record) does it block, once per newly pending path,
//     asking the child to list the paths in its final reply instead.
//   - UserPromptSubmit injects no commit complaint.
// Today's behaviour applies when the parent is gone (@agent_kid_orphan set,
// the raw link unset, or the parent's pane missing) or AGENT_CHILD_COMMITS=1
// is in the env. The tmux window decides when it can be read; the env alone
// (no TMUX_PANE: a Codex app-server child) counts only with a real
// agent-spawn registry record for its spawn id (bun loads a project's .env,
// which must not be able to switch the nag off) whose parent.pane tmux still
// finds. Every check here runs only for a session with chezmoi work on
// record, so no other session pays the tmux read.
// Known gap (accepted): a parent that ran /clear has a new session id, while
// the registry may still name the old one until its next turn; a handoff to
// the old owner is then not absorbed - as the parent's own pre-/clear guard
// state is lost on /clear today.
//
// THE HANDOFF INBOX, shared by the three guard ports (Claude, codex,
// opencode), whatever harness the parent runs:
//   HANDOFF_DIR/<sha256(parent owner)[:32]>/<sha256(child owner)[:32]>.json
//     { owner, from, spawn_id, paths:[abs], exact:[abs], live:[abs], at }
// Owners are the claims-ledger owners (claude:<sid>, codex:<sid>,
// opencode:<root id>); the parent's session id comes from the registry's
// meta.json (the latest turn's parent_session_id, else parent.session_id,
// else parent.claude_sid). One file per child, rewritten whole, so children
// never race each other. The parent's guard absorbs its inbox at its next
// prompt or Stop (opencode: idle or system transform), renaming each file
// aside first, so a child's later rewrite lands as a new file, never lost.
// A parent with no guard port (grok, copilot, agy) gets no inbox: the
// chezmoi-paths.json record (in its result) is what it has. Inbox files are
// 0600 in 0700 dirs.
// ---------------------------------------------------------------------------

// agent-spawn's own dir: $AGENT_SPAWN_DIR, else $AGENT_SPAWN_STATE, as it reads them.
const SPAWN_DIR =
  ENV("SPAWN_DIR") ??
  [process.env.AGENT_SPAWN_DIR, process.env.AGENT_SPAWN_STATE].find((d) => d && d.startsWith("/")) ??
  "/Users/mackhaymond/.local/state/agent-spawn"
const HANDOFF_DIR = ENV("HANDOFF_DIR") ?? "/Users/mackhaymond/.local/state/chezmoi-guard/handoff"
const SPAWN_ID_RE = /^s-[A-Za-z0-9]{4,40}$/
const CHILD_TMUX_TIMEOUT_MS = 1500

type ChildCtx = { spawnId: string; parentOwner: string; parentLabel: string; hasMeta: boolean }

// Write a small private file atomically: 0600, in a 0700 dir.
function writePrivate(target: string, contents: string): void {
  mkdirSync(dirname(target), { recursive: true, mode: 0o700 })
  const tmp = `${target}.${process.pid}.${Math.random().toString(36).slice(2)}.tmp`
  writeFileSync(tmp, contents, { mode: 0o600 })
  renameSync(tmp, target)
}

function shortHash(s: string): string {
  return createHash("sha256").update(s).digest("hex").slice(0, 32)
}

function tmuxRead(args: string[]): string | undefined {
  try {
    return execFileSync(TMUX_BIN, args, {
      encoding: "utf-8",
      stdio: ["ignore", "pipe", "ignore"],
      timeout: CHILD_TMUX_TIMEOUT_MS,
    })
  } catch {
    return undefined
  }
}

function readSpawnMeta(id: string): any {
  if (!SPAWN_ID_RE.test(id)) return undefined
  try {
    const j = JSON.parse(readFileSync(`${SPAWN_DIR}/${id}/meta.json`, "utf-8"))
    return j && typeof j === "object" && j.id === id ? j : undefined
  } catch {
    return undefined
  }
}

// The parent's claims-ledger owner, or "" (no guard port for its harness, or
// no session id on record).
function parentOwnerOf(meta: any): string {
  const parent = meta?.parent ?? {}
  const kind = String(parent.harness || parent.kind || "")
  const prefix =
    kind === "claude" || kind === "abby" ? "claude" : kind === "codex" ? "codex" : kind === "opencode" ? "opencode" : ""
  if (!prefix) return ""
  const turns = Array.isArray(meta?.turns) ? meta.turns : []
  const last = turns.length > 0 ? turns[turns.length - 1] : undefined
  const sid = [last?.parent_session_id, parent.session_id, prefix === "claude" ? parent.claude_sid : ""].find(
    (s) => typeof s === "string" && s,
  )
  return sid ? `${prefix}:${sid}` : ""
}

// This session's agent-spawn child context while its parent is there, else
// undefined (not a child, parent gone, or AGENT_CHILD_COMMITS=1).
function childContext(): ChildCtx | undefined {
  if (process.env.AGENT_CHILD_COMMITS === "1") return undefined
  const pane = process.env.TMUX_PANE ?? ""
  const own = /^%\d+$/.test(pane)
    ? tmuxRead([
        "display-message", "-p", "-t", pane,
        "#{window_id}\t#{@agent_parent}\t#{@agent_kid_orphan}\t#{@agent_spawn_id}\t#{@agent_parent_pane}",
      ])
    : undefined
  let spawnId = ""
  let parentTarget = ""
  let tmuxKnows = false
  if (own !== undefined) {
    const [win, parent, orphan, sid, parentPane] = own.replace(/\n$/, "").split("\t")
    if (win?.startsWith("@")) {
      tmuxKnows = true
      if (orphan || !parent) return undefined // orphaned, or never (no longer) a child
      parentTarget = parentPane || parent
      spawnId = sid ?? ""
    }
  }
  if (!tmuxKnows) {
    if (process.env.AGENT_ROLE !== "child") return undefined
    spawnId = process.env.AGENT_SPAWN_ID ?? ""
  }
  const meta = readSpawnMeta(spawnId)
  if (!tmuxKnows) {
    if (!meta) return undefined
    // Env path: the registry's parent pane must still be there (no pane on
    // record, or tmux can't find it: the parent counts as gone).
    parentTarget = typeof meta.parent?.pane === "string" && /^%\d+$/.test(meta.parent.pane) ? meta.parent.pane : ""
    if (!parentTarget) return undefined
  }
  if (parentTarget) {
    const out = tmuxRead(["display-message", "-p", "-t", parentTarget, "#{window_id} #{pane_id}"])
    if (!out || !out.trim().split(/\s+/).includes(parentTarget)) return undefined // parent's pane is gone
  }
  const p = meta?.parent ?? {}
  const envKey = process.env.AGENT_PARENT_KEY ?? ""
  const parentLabel = p.key ? `[${p.key}]` : p.handle ? `@${p.handle}` : envKey ? `[${envKey}]` : "your parent"
  return { spawnId: spawnId || "?", parentOwner: meta ? parentOwnerOf(meta) : "", parentLabel, hasMeta: !!meta }
}

// The turn's pending paths, for `agent-spawn result` (see the header).
function writePathsRecord(ctx: ChildCtx, paths: string[], exact: string[]): boolean {
  if (!ctx.hasMeta) return false
  try {
    writePrivate(
      `${SPAWN_DIR}/${ctx.spawnId}/chezmoi-paths.json`,
      JSON.stringify({ paths, exact, at: Math.floor(Date.now() / 1000) }),
    )
    return true
  } catch (e) {
    debugLog("child paths record write failed", { error: String(e) })
    return false
  }
}

function inboxDir(owner: string): string {
  return `${HANDOFF_DIR}/${shortHash(owner)}`
}

function strings(a: unknown): string[] {
  return Array.isArray(a) ? a.filter((x): x is string => typeof x === "string") : []
}

// Append this child's pending paths to its parent's inbox. True if written.
function writeHandoff(ctx: ChildCtx, paths: string[], exact: string[], live: string[]): boolean {
  if (!ctx.parentOwner || !OWNER || ctx.parentOwner === OWNER) return false
  try {
    const f = `${inboxDir(ctx.parentOwner)}/${shortHash(OWNER)}.json`
    let prev: any = {}
    try {
      prev = JSON.parse(readFileSync(f, "utf-8"))
    } catch {
      /* none yet, or the parent took it */
    }
    const union = (a: unknown, b: string[]) => [...new Set([...strings(a), ...b])]
    writePrivate(
      f,
      JSON.stringify({
        owner: ctx.parentOwner,
        from: OWNER,
        spawn_id: ctx.spawnId,
        paths: union(prev.paths, paths),
        exact: union(prev.exact, exact),
        live: union(prev.live, live),
        at: Date.now(),
      }),
    )
    return true
  } catch (e) {
    debugLog("child handoff write failed", { error: String(e) })
    return false
  }
}

// Fold the paths this session's children handed over into its own state.
// Exact paths stay exact (never suppressed as another session's claim).
function absorbHandoffs(state: SessionState): void {
  if (!OWNER) return
  const dir = inboxDir(OWNER)
  let entries: string[]
  try {
    entries = readdirSync(dir)
  } catch {
    return // no inbox: the common case
  }
  for (const entry of entries) {
    if (!entry.endsWith(".json")) continue
    const taken = `${dir}/${entry}.${process.pid}.taken`
    try {
      renameSync(`${dir}/${entry}`, taken)
    } catch {
      continue // another hook of ours took it
    }
    try {
      const j = JSON.parse(readFileSync(taken, "utf-8"))
      if (j?.owner !== OWNER) continue
      const exactIn = new Set(strings(j.exact))
      const touched = new Set(state.touchedPaths)
      const exact = new Set(state.exactPaths)
      let n = 0
      for (const raw of strings(j.paths)) {
        const p = normalizePath(raw)
        if (!isInChezmoiSource(p)) continue
        touched.add(p)
        if (exactIn.has(raw)) exact.add(p)
        n++
      }
      state.touchedPaths = [...touched]
      state.exactPaths = [...exact]
      state.liveTouched = [...new Set([...state.liveTouched, ...strings(j.live).map(normalizePath)])]
      debugLog("absorbed child handoff", { from: j.from, spawn_id: j.spawn_id, paths: n })
    } catch {
      /* torn or foreign: dropped */
    } finally {
      try {
        unlinkSync(taken)
      } catch {
        /* ignore */
      }
    }
  }
}

function hasInbox(): boolean {
  return !!OWNER && existsSync(inboxDir(OWNER))
}

// The child's memory of what it already handed over: path -> epoch ms. A path
// counts as new again once its mtime passes that (written again since).
function handedFile(sid: string): string {
  return `${SESSIONS_DIR}/${sessionKey(sid)}.handed.json`
}

function handleChildStop(sid: string, ctx: ChildCtx): void {
  let pending: string[] = []
  let exactPending: string[] = []
  let live: string[] = []
  let drifted: string[] = []
  withSessionLock(sid, (state) => {
    sweepLingering(state)
    absorbHandoffs(state) // an intermediate child passes its own children's paths up
    const foreign = foreignClaimed(state)
    state.touchedPaths = state.touchedPaths.filter((p) => !foreign.has(p))
    try {
      let keepSources: Set<string>
      ;({ drifted, keepSources } = driftedTargets(state))
      pendingTouchedPaths(state, keepSources) // prunes what is committed + pushed
    } finally {
      pending = [...state.touchedPaths]
      state.touchedPaths = [...new Set([...state.touchedPaths, ...foreign])]
    }
    const ex = new Set(state.exactPaths)
    exactPending = pending.filter((p) => ex.has(p))
    live = [...state.liveTouched]
  })
  if (pending.length === 0 && drifted.length === 0) {
    debugLog("child stop: nothing pending", { session_id: sid, spawn_id: ctx.spawnId })
    process.exit(0)
  }
  // Hand over every Stop (idempotent unions), and record the turn's list
  // for `agent-spawn result`. Done: no block (see the header).
  const handed = writeHandoff(ctx, pending, exactPending, live)
  const recorded = writePathsRecord(ctx, pending, exactPending)
  if (handed || (!ctx.parentOwner && recorded)) {
    debugLog("child stop: handed over", { session_id: sid, spawn_id: ctx.spawnId, paths: pending.length, handed, recorded })
    process.exit(0)
  }
  // FALLBACK, the hand-over failed: ask the child itself to list them, once
  // per newly pending path (a path is new again once written since).
  let memo: Record<string, number> = {}
  try {
    const j = JSON.parse(readFileSync(handedFile(sid), "utf-8"))
    if (j && typeof j === "object") memo = j
  } catch {
    /* never asked yet */
  }
  const fresh = pending.filter((p) => {
    const at = memo[p]
    if (typeof at !== "number") return true
    try {
      return lstatSync(p).mtimeMs > at
    } catch {
      return false // deleted after we asked: nothing new to say
    }
  })
  const driftKey = `drift:${drifted.join("\n")}`
  if (fresh.length === 0 && (drifted.length === 0 || typeof memo[driftKey] === "number")) process.exit(0)
  const now = Date.now()
  const nextMemo: Record<string, number> = {}
  for (const p of pending) nextMemo[p] = now
  if (drifted.length > 0) nextMemo[driftKey] = now
  try {
    atomicWrite(handedFile(sid), JSON.stringify(nextMemo))
  } catch {
    /* worst case: asked again next Stop */
  }
  const rels = pending.map(sourceRelativePath).filter((p) => p && !p.startsWith("..")).sort()
  const shown = rels.slice(0, 20).map((p) => `- ${p}`).join("\n") + (rels.length > 20 ? `\n- ...and ${rels.length - 20} more` : "")
  let reason =
    `chezmoi-guard: you are an agent-spawn subagent (${ctx.spawnId}) of ${ctx.parentLabel}, so don't commit or push ` +
    `your dotfile changes: your parent reviews and commits them. ` +
    `In your final reply, list the chezmoi source paths you changed (one line each, saying what changed), then stop.`
  if (rels.length > 0) reason += `\n${shown}`
  if (drifted.length > 0) {
    reason += `\nLIVE != SOURCE drift on paths you worked on (home-relative): ${drifted.slice(0, 12).join(", ")}. Say in your reply which side is right.`
  }
  reason += `\n(If your task explicitly told you to commit, do that instead.)`
  debugLog("child stop: hand-over failed, asking the child", { session_id: sid, spawn_id: ctx.spawnId, paths: pending.length })
  process.stdout.write(JSON.stringify({ decision: "block", reason }))
  process.exit(0)
}

function handleUserPromptSubmit(input: any): void {
  const sid = input.session_id
  if (VERBOSE) debugLog("userpromptsubmit", { session_id: sid })
  refreshManagedIfStale()
  let complaint: string | undefined
  withSessionLock(sid, (state) => {
    sweepLingering(state)
    absorbHandoffs(state)
    complaint = uncommittedChezmoiComplaint(state) // calls pendingTouchedPaths -> prune + persist
  })
  // A child whose parent is there commits nothing: no complaint (see CHILD
  // mode). Asked only when there is one, so other sessions pay nothing.
  if (complaint) {
    try {
      if (childContext()) complaint = undefined
    } catch {
      /* fail open: the complaint stands */
    }
  }
  if (!complaint) {
    process.exit(0) // EMPTY stdout — omit additionalContext entirely
  }
  process.stdout.write(
    JSON.stringify({
      hookSpecificOutput: {
        hookEventName: "UserPromptSubmit",
        additionalContext: complaint,
      },
    }),
  )
  process.exit(0)
}

function handleStop(input: any): void {
  const sid = input.session_id

  // GUARD 1 (primary, confirmed): stop_hook_active short-circuit.
  if (input.stop_hook_active === true) {
    debugLog("stop loop guard (stop_hook_active)", { session_id: sid })
    process.exit(0) // allow stop, empty stdout
  }

  refreshManagedIfStale()

  // CHILD MODE (see above): asked only for a session with chezmoi work on
  // record (its own, or its children's in its inbox).
  try {
    const pre = readSessionState(sid)
    if (pre.touchedPaths.length > 0 || pre.liveTouched.length > 0 || hasInbox()) {
      const ctx = childContext()
      if (ctx) handleChildStop(sid, ctx) // exits
    }
  } catch (e) {
    debugLog("child check failed (normal stop)", { session_id: sid, error: String(e) })
  }

  let prompt: string | undefined
  let block = false
  let lockedOk = true
  try {
    withSessionLock(sid, (state) => {
      sweepLingering(state)
      absorbHandoffs(state)
      const now = Date.now()
      // GUARD 2a: within the 2-min window -> allow stop.
      if (state.continuationFiredAt && now - state.continuationFiredAt < CONTINUATION_WINDOW_MS) {
        debugLog("stop within continuation window", { session_id: sid })
        return
      }
      // GUARD 2b: absolute cap -> allow stop.
      if ((state.continuationCount ?? 0) >= MAX_CONTINUATIONS) {
        debugLog("stop continuation cap reached", { session_id: sid })
        return
      }
      prompt = uncommittedChezmoiContinuationPrompt(state) // prune + persist inside
      if (!prompt) {
        // Clean -> reset backstop, allow stop.
        state.continuationFiredAt = 0
        state.continuationCount = 0
        debugLog("stop clean", { session_id: sid })
        return
      }
      state.continuationFiredAt = now
      state.continuationCount = (state.continuationCount ?? 0) + 1
      block = true
    })
  } catch (e) {
    lockedOk = false
    debugLog("stop state error (fail-safe allow)", { session_id: sid, error: String(e) })
  }

  // FAIL-SAFE: unreadable state / not blocking -> allow stop.
  if (!lockedOk || !block) {
    process.exit(0) // empty stdout, allow stop
  }
  if (!prompt || !prompt.trim()) {
    process.exit(0) // defensive: never block with empty reason
  }
  debugLog("stop blocking continuation", { session_id: sid })
  // Claude Code renders a Stop block's `reason` in the user's chat (as "Stop
  // hook feedback"), and no documented field hides it. So the visible reason is
  // one line pointing at a file holding the full instructions, which Claude
  // reads. If that file can't be written, fall back to the full text inline:
  // Claude seeing the instructions matters more than keeping the chat quiet.
  let reason = prompt
  try {
    mkdirSync(CONTINUATIONS_DIR, { recursive: true })
    const f = `${CONTINUATIONS_DIR}/${sessionKey(sid)}.md`
    atomicWrite(f, prompt)
    reason = `chezmoi-guard: unfinished dotfile work — read ${f} and act on it.`
  } catch (e) {
    debugLog("continuation file write failed (inline fallback)", { session_id: sid, error: String(e) })
  }
  process.stdout.write(JSON.stringify({ decision: "block", reason }))
  process.exit(0)
}

// ---------------------------------------------------------------------------
// Opportunistic GC (best-effort, never throws)
// ---------------------------------------------------------------------------

function opportunisticGc(): void {
  try {
    const now = Date.now()
    const tmpMaxAge = 5 * 60 * 1000 // 5 min for *.tmp orphans
    const sessionMaxAge = 7 * 24 * 60 * 60 * 1000 // 7 days for session files
    // Log rotation: single generation, rename over any existing `.1`.
    try {
      if (statSync(LOG_FILE).size > LOG_ROTATE_BYTES) renameSync(LOG_FILE, LOG_FILE + ".1")
    } catch {
      /* no log yet, or rename failed: ignore */
    }
    // STATE_DIR-level *.tmp orphans
    for (const entry of readdirSync(STATE_DIR)) {
      if (!entry.endsWith(".tmp")) continue
      const full = `${STATE_DIR}/${entry}`
      try {
        if (now - statSync(full).mtimeMs > tmpMaxAge) unlinkSync(full)
      } catch {
        /* ignore */
      }
    }
    if (existsSync(SESSIONS_DIR)) {
      for (const entry of readdirSync(SESSIONS_DIR)) {
        const full = `${SESSIONS_DIR}/${entry}`
        try {
          const st = statSync(full)
          if (entry.endsWith(".tmp") && now - st.mtimeMs > tmpMaxAge) {
            unlinkSync(full)
          } else if (entry.endsWith(".json") && now - st.mtimeMs > sessionMaxAge) {
            unlinkSync(full)
          } else if (entry.endsWith(".calls")) {
            // Start stamps whose PostToolUse never came (denied / crashed
            // calls). Nothing legitimately runs longer than a day.
            for (const stamp of readdirSync(full)) {
              try {
                if (now - statSync(`${full}/${stamp}`).mtimeMs > CLAIM_TTL_MS) unlinkSync(`${full}/${stamp}`)
              } catch {
                /* ignore */
              }
            }
            if (now - st.mtimeMs > sessionMaxAge) rmdirSync(full) // throws if non-empty: fine
          }
        } catch {
          /* ignore */
        }
      }
    }
    // Expired exact claims (readClaimOwner already ignores them; this only
    // keeps the shared dir small). Shared with the codex/opencode guards.
    if (existsSync(CLAIMS_DIR)) {
      for (const entry of readdirSync(CLAIMS_DIR)) {
        const full = `${CLAIMS_DIR}/${entry}`
        try {
          if (now - statSync(full).mtimeMs > CLAIM_TTL_MS) unlinkSync(full)
        } catch {
          /* ignore */
        }
      }
    }
    // Child handoffs nobody absorbed (the parent session ended first), and
    // `.taken` leftovers of a crashed absorb. Shared with the other guards.
    if (existsSync(HANDOFF_DIR)) {
      for (const sub of readdirSync(HANDOFF_DIR)) {
        const d = `${HANDOFF_DIR}/${sub}`
        try {
          for (const entry of readdirSync(d)) {
            try {
              if (now - statSync(`${d}/${entry}`).mtimeMs > sessionMaxAge) unlinkSync(`${d}/${entry}`)
            } catch {
              /* ignore */
            }
          }
          // An idle day old, so a child's mkdir-then-write never loses the dir.
          if (now - statSync(d).mtimeMs > CLAIM_TTL_MS) rmdirSync(d) // throws if non-empty: fine
        } catch {
          /* ignore */
        }
      }
    }
  } catch {
    /* best-effort */
  }
}

// ---------------------------------------------------------------------------
// main / dispatch
// ---------------------------------------------------------------------------

function main(): void {
  let text = ""
  try {
    text = readFileSync(0, "utf-8") // read ALL of stdin (fd 0)
  } catch {
    process.exit(0) // fail open
  }

  let input: any
  try {
    input = JSON.parse(text)
  } catch {
    process.exit(0) // fail open on parse error
  }

  try {
    mkdirSync(STATE_DIR, { recursive: true })
    mkdirSync(SESSIONS_DIR, { recursive: true })
  } catch {
    /* ignore */
  }

  opportunisticGc()

  if (CHEZMOI_BIN === "chezmoi" && !isExecutable("/opt/homebrew/bin/chezmoi")) {
    debugLog("chezmoi binary not at /opt/homebrew/bin/chezmoi; using PATH lookup")
  }

  const ev = input?.hook_event_name
  if (typeof input?.session_id === "string" && input.session_id) OWNER = CLAIM_OWNER(input.session_id)
  try {
    switch (ev) {
      case "PreToolUse":
        handlePreToolUse(input)
        break
      case "PostToolUse":
      case "PostToolUseFailure": // a failed command may still have written
        handlePostToolUse(input)
        break
      case "UserPromptSubmit":
        handleUserPromptSubmit(input)
        break
      case "Stop":
        handleStop(input)
        break
      default:
        process.exit(0)
    }
  } catch (e) {
    debugLog("handler error", { ev, error: String(e) })
    process.exit(0) // FAIL OPEN
  }
}

main()
