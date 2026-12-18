#!/usr/bin/env bun
// Evidence-attribution tests for chezmoi-guard.ts. The guard runs as a
// subprocess (exactly as Claude Code runs it) on synthetic hook JSON, against
// a throwaway world: a temp HOME holding a temp git repo as the chezmoi source
// dir, a temp state dir with a stub managed.json that never goes stale, a
// temp claims dir, `false` as the chezmoi binary, and a file standing in for
// the tmux pty-cwd query. Nothing here reads or writes the real state, the
// real source repo, or the real home.
import { afterEach, beforeEach, expect, test } from "bun:test"
import { execFileSync, spawnSync } from "node:child_process"
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"

const GUARD = join(import.meta.dir, "chezmoi-guard.ts")
const CLASSIFIER = join(import.meta.dir, "pty-read-only.ts")

let root: string, home: string, src: string, state: string, claims: string
let elsewhere: string, project: string, ptyCwds: string
let n = 0

function git(...args: string[]) {
  gitAt(true, ...args)
}
function gitAt(backdate: boolean, ...args: string[]) {
  execFileSync("git", ["-C", src, "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...args], {
    stdio: "ignore",
    // Fixture commits are backdated, so they are never "a commit made inside
    // the window" (attribution (b)).
    env: {
      PATH: process.env.PATH ?? "/usr/bin:/bin",
      HOME: home,
      GIT_CONFIG_NOSYSTEM: "1",
      ...(backdate ? { GIT_AUTHOR_DATE: "2026-01-01T00:00:00Z", GIT_COMMITTER_DATE: "2026-01-01T00:00:00Z" } : {}),
    },
  })
}

beforeEach(() => {
  root = realpathSync(mkdtempSync(join(tmpdir(), "chezmoi-guard-test-")))
  home = join(root, "home")
  src = join(home, ".local/share/chezmoi")
  state = join(root, "state")
  claims = join(root, "claims")
  elsewhere = join(root, "elsewhere") // outside $HOME, holds nothing managed
  project = join(home, "code/proj") // inside $HOME, holds nothing managed
  ptyCwds = join(root, "pty-cwds")
  for (const d of [src, state, claims, elsewhere, project, join(home, ".config/tmux/scripts")]) mkdirSync(d, { recursive: true })
  writeFileSync(join(src, "a.txt"), "a\n")
  writeFileSync(join(src, "b.txt"), "b\n")
  git("init", "-q")
  git("add", "-A")
  git("commit", "-qm", "init")
  // An upstream, so a commit made during a call is "committed but unpushed".
  execFileSync("git", ["init", "-q", "--bare", join(root, "remote.git")], { stdio: "ignore" })
  git("remote", "add", "origin", join(root, "remote.git"))
  git("push", "-q", "-u", "origin", "HEAD")
  writeFileSync(
    join(state, "managed.json"),
    JSON.stringify({
      version: 1,
      loadedAt: Date.now() + 365 * 24 * 3600 * 1000, // never stale: no refresh spawn
      everLoaded: true,
      paths: [join(home, ".zshrc"), join(home, ".config/tmux/tmux.conf")],
    }),
  )
})

afterEach(() => {
  rmSync(root, { recursive: true, force: true })
})

// Overrides travel ONLY as `--test-env=<json>`; the guard ignores env vars
// for them (see test 6c).
function runHook(
  input: Record<string, unknown>,
  opts: { cwd?: string; env?: Record<string, string> } = {},
): { status: number | null; stdout: string } {
  const testEnv = join(root, "test-env.json")
  writeFileSync(
    testEnv,
    JSON.stringify({
      STATE_DIR: state,
      CLAIMS_DIR: claims,
      SOURCE_DIR: src,
      CHEZMOI_BIN: "/usr/bin/false",
      READ_ONLY_CLASSIFIER: CLASSIFIER,
      TMUX_SESSION: "chezmoi-guard-test-no-such-session",
      PTY_CWDS_FILE: ptyCwds,
      // agent-spawn child mode: a stub stands in for tmux (written per test;
      // absent = every tmux read fails), plus a temp registry and inbox.
      TMUX_BIN: join(root, "tmux-stub"),
      SPAWN_DIR: join(root, "spawn"),
      HANDOFF_DIR: join(root, "handoff"),
    }),
  )
  const r = spawnSync(process.execPath, [GUARD, `--test-env=${testEnv}`], {
    input: JSON.stringify(input),
    encoding: "utf-8",
    timeout: 10_000, // a runaway guard fails its test instead of hanging the suite
    cwd: opts.cwd ?? root,
    env: { HOME: home, PATH: process.env.PATH ?? "/usr/bin:/bin", ...opts.env },
  })
  return { status: r.status, stdout: r.stdout }
}

type Call = { tool: "Bash" | "mcp__pty__run"; command: string; cwd?: string; pty?: string }

// One tool call: PreToolUse, then `during` (what happens on disk while the
// command "runs"), then PostToolUse. Returns the session id.
function call(c: Call, during: () => void, opts: { sid?: string; skipPre?: boolean; response?: string } = {}): string {
  const sid = opts.sid ?? `test-sid-${++n}`
  const tool_use_id = `toolu_${n}_${Math.random().toString(36).slice(2)}`
  const tool_input = c.tool === "Bash" ? { command: c.command } : { command: c.command, pty: c.pty ?? "main" }
  const base = { session_id: sid, tool_use_id, tool_name: c.tool, tool_input, cwd: c.cwd ?? project }
  if (!opts.skipPre) expect(runHook({ ...base, hook_event_name: "PreToolUse" }).stdout).toBe("")
  during()
  const post = runHook({ ...base, hook_event_name: "PostToolUse", tool_response: opts.response ?? "exit 0\n" })
  expect(post.status).toBe(0)
  expect(post.stdout).toBe("")
  return sid
}

function touched(sid: string): string[] {
  const prefix = sid.replace(/[^A-Za-z0-9._-]/g, "_") + "-"
  const f = readdirSync(join(state, "sessions")).find((e) => e.startsWith(prefix) && e.endsWith(".json"))
  if (!f) return []
  return JSON.parse(readFileSync(join(state, "sessions", f), "utf-8")).touchedPaths
}

const rewriteSame = (p: string) => {
  writeFileSync(p, readFileSync(p)) // same bytes, fresh mtime
  const now = new Date()
  utimesSync(p, now, now)
}

const ptyAt = (sid: string, pty: string, cwd: string) => writeFileSync(ptyCwds, `other-sid;;${pty};;/\n${sid};;${pty};;${cwd}\n`)

test("1: a dirty file rewritten with identical content (pre-commit stash/restore) is not attributed", () => {
  writeFileSync(join(src, "a.txt"), "someone else's work in progress\n") // dirty before the call
  const sid = call({ tool: "Bash", command: "./build.sh", cwd: src }, () => rewriteSame(join(src, "a.txt")))
  expect(touched(sid)).not.toContain(join(src, "a.txt"))
})

test("1b: same call without a PreToolUse stamp falls back to mtime and attributes it", () => {
  writeFileSync(join(src, "a.txt"), "someone else's work in progress\n")
  const sid = call({ tool: "Bash", command: "./build.sh", cwd: src }, () => rewriteSame(join(src, "a.txt")), { skipPre: true })
  expect(touched(sid)).toContain(join(src, "a.txt"))
})

test("1c: the 2026-10-15 incident — our `git commit` whose pre-commit stash/restore rewrites another agent's dirty file", () => {
  writeFileSync(join(src, "a.txt"), "another agent's unstaged work\n")
  writeFileSync(join(src, "b.txt"), "ours\n")
  const sid = call({ tool: "Bash", command: "git add b.txt && git commit -m ours", cwd: src }, () => {
    gitAt(false, "add", "b.txt")
    rewriteSame(join(src, "a.txt")) // "Stashing unstaged files … Restored changes"
    gitAt(false, "commit", "-qm", "ours")
  })
  const t = touched(sid)
  expect(t).toContain(join(src, "b.txt")) // (b): committed inside the window, push still owed
  expect(t).not.toContain(join(src, "a.txt"))
})

test("2: a content change during a call that names the chezmoi source is attributed (cwd unrelated)", () => {
  const sid = `test-sid-${++n}`
  ptyAt(sid, "w", elsewhere)
  call(
    { tool: "mcp__pty__run", command: `python3 ${src}/gen.py`, pty: "w" },
    () => writeFileSync(join(src, "b.txt"), "changed\n"),
    { sid },
  )
  expect(touched(sid)).toContain(join(src, "b.txt"))
})

test("3: a non-chezmoi command whose pty cwd cannot reach chezmoi files is not attributed", () => {
  for (const cwd of [() => elsewhere, () => project]) {
    const sid = `test-sid-${++n}`
    ptyAt(sid, "poll", cwd())
    call(
      { tool: "mcp__pty__run", command: "for i in 1 2 3; do ./poll.sh; sleep 0; done", pty: "poll" },
      () => writeFileSync(join(src, "b.txt"), `changed by another agent ${n}\n`),
      { sid },
    )
    expect(touched(sid)).not.toContain(join(src, "b.txt"))
  }
})

test("4: same command with an unknown pty cwd is attributed", () => {
  // no window tagged with this session/pty name
  let sid = `test-sid-${++n}`
  ptyAt("someone-else", "poll", elsewhere)
  call({ tool: "mcp__pty__run", command: "./poll.sh", pty: "poll" }, () => writeFileSync(join(src, "b.txt"), "x\n"), { sid })
  expect(touched(sid)).toContain(join(src, "b.txt"))
  // tmux lookup fails outright
  rmSync(ptyCwds, { force: true })
  sid = `test-sid-${++n}`
  call({ tool: "mcp__pty__run", command: "./poll.sh", pty: "poll" }, () => writeFileSync(join(src, "a.txt"), "y\n"), { sid })
  expect(touched(sid)).toContain(join(src, "a.txt"))
})

test("5: a newly created untracked source file with a reachable cwd is attributed", () => {
  // ~/.config/tmux directly holds a managed target, so its subtree reaches.
  const sid = `test-sid-${++n}`
  ptyAt(sid, "main", join(home, ".config/tmux/scripts"))
  call({ tool: "mcp__pty__run", command: "./make-thing.sh" }, () => writeFileSync(join(src, "new.txt"), "new\n"), { sid })
  expect(touched(sid)).toContain(join(src, "new.txt"))
})

test("5b: `cd ../..` from an unrelated dir reaches $HOME and is attributed", () => {
  const sid = `test-sid-${++n}`
  ptyAt(sid, "main", project)
  call({ tool: "mcp__pty__run", command: "cd ../.. && ./x.sh" }, () => writeFileSync(join(src, "b.txt"), "z\n"), { sid })
  expect(touched(sid)).toContain(join(src, "b.txt"))
})

test("5c: a read-only command attributes nothing, whatever the cwd", () => {
  const sid = call({ tool: "Bash", command: "git status", cwd: src }, () => writeFileSync(join(src, "b.txt"), "q\n"))
  expect(touched(sid)).not.toContain(join(src, "b.txt"))
})

test("6: Stop blocks with the one-line pointer for a genuinely attributed path", () => {
  const sid = `test-sid-${++n}`
  ptyAt(sid, "main", src)
  call({ tool: "mcp__pty__run", command: "./gen.sh" }, () => writeFileSync(join(src, "b.txt"), "real work\n"), { sid })
  expect(touched(sid)).toContain(join(src, "b.txt"))
  const r = runHook({ hook_event_name: "Stop", session_id: sid, stop_hook_active: false })
  expect(r.status).toBe(0)
  const out = JSON.parse(r.stdout)
  expect(out.decision).toBe("block")
  const m = /^chezmoi-guard: unfinished dotfile work — read (\S+\/continuations\/\S+\.md) and act on it\.$/.exec(out.reason)
  expect(m).not.toBeNull()
  expect(m![1].startsWith(state)).toBe(true)
  const body = readFileSync(m![1], "utf-8")
  expect(body).toContain("CHEZMOI-GUARD")
  expect(body).toContain("b.txt")
})

test("hard block unchanged: an Edit of a managed live path is denied", () => {
  const r = runHook({
    hook_event_name: "PreToolUse",
    session_id: "test-sid-block",
    tool_use_id: "toolu_block",
    tool_name: "Edit",
    tool_input: { file_path: join(home, ".zshrc") },
    cwd: project,
  })
  expect(JSON.parse(r.stdout).hookSpecificOutput.permissionDecision).toBe("deny")
})

test("6b: Stop stays quiet for a session whose only candidate was content-identical", () => {
  writeFileSync(join(src, "a.txt"), "someone else's work in progress\n")
  const sid = call({ tool: "Bash", command: "./build.sh", cwd: src }, () => rewriteSame(join(src, "a.txt")))
  const r = runHook({ hook_event_name: "Stop", session_id: sid, stop_hook_active: false })
  expect(r.status).toBe(0)
  expect(r.stdout).toBe("")
})

// Reachability gate, case by case. Every call starts from an unrelated
// project dir (pty cwd and Bash cwd alike) while a source file changes; the
// command text alone decides. `true` = must be attributed (reachable or
// unknown), `false` = must be gated.
const GATE_CASES: [string, "Bash" | "mcp__pty__run", string, boolean][] = [
  // the reviewer's probe, kept as-is
  ["probe CONTROL: cd ../.. reaches $HOME", "mcp__pty__run", "cd ../.. && ./gen.sh", true],
  ["probe A: $VAR path word", "mcp__pty__run", 'cp out.txt "$DOTS/b.txt"', true],
  ["probe B: zoxide-style cd to a dir that isn't here", "Bash", "cd hooks && ./gen.sh", true],
  ["probe C: bare cd on its own line ($HOME)", "Bash", "cd\n./gen.sh", true],
  ["probe E: $PWD/.. path word", "mcp__pty__run", './gen.sh --out "$PWD/../../.local/share/x"', true],
  ["probe D: make -C into a dir holding managed targets", "mcp__pty__run", "make -C ~/.config/tmux/scripts", true],
  // 1: expansions as paths / write targets
  ["1: ${VAR}/ path word", "mcp__pty__run", "./gen.sh > ${OUT}/b.txt", true],
  ["1: $(...)/ path word", "mcp__pty__run", 'cp out.txt "$(dirs-of-mine)/b.txt"', true],
  ["1: backtick path word", "mcp__pty__run", "cp out.txt `dirs-of-mine`/b.txt", true],
  ["1: bare expansion as a write target", "mcp__pty__run", 'cp out.txt "$DEST"', true],
  ["1: polling loop with bare $i stays gated", "mcp__pty__run", "for i in 1 2 3; do tmux capture-pane -p -t $i 2>/dev/null | grep -q done && break; sleep $i; done", false],
  ["1: $X/ inside single quotes is literal", "mcp__pty__run", "./report.sh --fmt '$X/literal' 2>/dev/null", false],
  // 2: zoxide
  ["2: z hop", "Bash", "z dots && ./gen.sh", true],
  ["2: \\cd hop", "Bash", "\\cd /somewhere && ./gen.sh", true],
  ["2: cd into an existing subdir stays gated", "Bash", "cd sub && ./gen.sh", false],
  // 3: cd parsing
  ["3: cd followed by a comment is bare", "mcp__pty__run", "cd # go home\n./gen.sh", true],
  // 4: absolute directory arguments
  ["4: git -C under ~/.config/tmux (holds tmux.conf)", "mcp__pty__run", "git -C ~/.config/tmux/plugins/x gc", true],
  ["4: absolute dir arg elsewhere stays gated", "mcp__pty__run", `make -C ${"/usr/local/share"}`, false],
  // 2026-12-03: data that read as shell
  ["5: a `//` comment in a heredoc is not the root", "mcp__pty__run", "python3 - <<'EOF'\n// rewrite the title\nprint(1)\nEOF", false],
  ["5: `code` in a heredoc is not an editor", "mcp__pty__run", "python3 - <<'EOF'\n# A leading course code aside\nprint(1)\nEOF", false],
  ["5: an editor outside quotes still counts", "mcp__pty__run", "code b.txt", true],
  ["5: a $VAR write target set to a literal in the same command", "mcp__pty__run", "L=/tmp/deploy.log; ./deploy.sh > $L 2>&1", false],
  ["5: ${VAR}/x set to a literal in the same command", "mcp__pty__run", 'SP=/tmp/sp; ./tail.sh > "${SP}/tail.jsonl"', false],
  ["5: ${x}/ in a <<'EOF' heredoc is the script's, not the shell's", "mcp__pty__run", "cat >> t.ts <<'EOF'\nconst u = `${base}/x`\nEOF", false],
  ["5: ${x}/ in an unquoted <<EOF heredoc is the shell's", "mcp__pty__run", "cat >> t.ts <<EOF\nconst u = ${D}/x\nEOF", true],
  ["5: a prefix assignment sets the var only for its command", "mcp__pty__run", "D=/tmp/x true; echo hi > $D/b.txt", true],
  ["5: a conditional assignment stays unknown", "mcp__pty__run", "[ -d /nope ] || D=/tmp; cp f $D/b.txt", true],
  ["5: a subshell assignment stays unknown", "mcp__pty__run", "(D=/tmp); cp f $D/b.txt", true],
  ["5: an assignment in a heredoc body is data", "mcp__pty__run", "cat > run.sh <<'EOF'\nD=/tmp\nEOF\ncp f $D/b.txt", true],
  ["5: a use before the assignment is the old value", "mcp__pty__run", "cp f $D/b.txt; D=/tmp", true],
  ["5: an editor inside sh -c quotes still counts", "mcp__pty__run", "sh -c 'nvim b.txt'", true],
  ["5: `code` in a commit message is not an editor", "mcp__pty__run", 'git commit -qm "fix the code path"', false],
  ["5: `vi` mid-sentence in quotes is not an editor", "mcp__pty__run", "./note.sh 'open it in vi later'", false],
  // (`rsync`/`cp` into "$HOME/" is denied outright by the PreToolUse block)
  ["5: a quoted \"$HOME/\" is expanded and reaches", "mcp__pty__run", 'cd /tmp && ./sync.sh --to "$HOME/"', true],
  ["5: a quoted \"${HOME}/\" too", "mcp__pty__run", 'cd /tmp && ./sync.sh --to "${HOME}/"', true],
  ["5: an assignment in a function body is not this shell's", "mcp__pty__run", "f() {\nD=/tmp\n}\ncp x $D/b.txt", true],
  ["5: a sourced file may reset the var", "mcp__pty__run", "D=/tmp; source ./env.sh; cp x $D/b.txt", true],
  ["5: a bare ~ in heredoc prose is not $HOME", "mcp__pty__run", "cd /tmp && cat > n.md <<'EOF'\ntakes ~ 2 min\nEOF", false],
  ["5: a $VAR assigned twice stays unknown", "mcp__pty__run", "L=/tmp/deploy.log; L=$(mktemp); ./deploy.sh > $L", true],
  ["5: a $VAR set to a reaching literal reaches", "mcp__pty__run", "L=~/.config/tmux/x.log; ./deploy.sh > $L", true],
]

for (const [label, tool, command, expected] of GATE_CASES) {
  test(`gate: ${label}`, () => {
    mkdirSync(join(project, "sub"), { recursive: true })
    const sid = `test-sid-${++n}`
    ptyAt(sid, "main", project)
    call({ tool, command, cwd: project }, () => writeFileSync(join(src, "b.txt"), `changed ${n}\n`), { sid })
    expect(touched(sid).includes(join(src, "b.txt"))).toBe(expected)
  })
}

// 2026-12-03: a session working only in other repos was held for an OpenCode
// tab's dirty tv-picker files, and for the source root itself.
test("8: a leading `cd <dir> &&` makes an unknown (brand-new pty) or $HOME start moot", () => {
  // `~/…`, not `${project}`: the temp root's name contains "chezmoi", which
  // would make any absolute path in a command chezmoi-relevant.
  for (const [start, command, expected] of [
    [null, "cd ~/code/proj && ./gen.sh", false], // no tmux window yet for this pty
    [home, "cd ~/code/proj && ./gen.sh", false], // $HOME reaches, but nothing runs there
    [null, "cd ~ && ./gen.sh", true],
    [null, "cd ~/code/proj; ./gen.sh", true], // `;`: the cd may fail, start unknown
    [null, "./gen.sh", true],
  ] as [string | null, string, boolean][]) {
    const sid = `test-sid-${++n}`
    const f = join(src, `new-${n}.txt`) // newly dirty each time (an already-dirty one is case 8b's)
    ptyAt(start ? sid : "someone-else", "fresh", start ?? elsewhere)
    call({ tool: "mcp__pty__run", command, pty: "fresh" }, () => writeFileSync(f, "new\n"), { sid })
    expect([command, touched(sid).includes(f)]).toEqual([command, expected])
  }
})

test("8b: another session's already-dirty file changing during our reachable call is not ours", () => {
  writeFileSync(join(src, "a.txt"), "another agent's work in progress\n") // dirty before our call
  const sid = `test-sid-${++n}`
  ptyAt(sid, "main", src) // we stand in the source tree: the call reaches
  call({ tool: "mcp__pty__run", command: "./build.sh" }, () => {
    writeFileSync(join(src, "a.txt"), "another agent's next edit\n") // theirs, mid-call
    writeFileSync(join(src, "b.txt"), "ours: newly dirty\n")
  }, { sid })
  expect(touched(sid)).not.toContain(join(src, "a.txt"))
  expect(touched(sid)).toContain(join(src, "b.txt")) // a newly dirty file is still attributed
  const r = runHook({ hook_event_name: "Stop", session_id: sid, stop_hook_active: false })
  expect(r.stdout).not.toContain("a.txt")
})

test("8c: an already-dirty file the command names (or rewrites wholesale) is still attributed", () => {
  for (const command of ["./build.sh a.txt", "sed -i '' s/x/y/ *.txt && cat a.txt", "git stash list && git apply ../p.diff"]) {
    writeFileSync(join(src, "a.txt"), `dirty before ${n}\n`)
    const sid = `test-sid-${++n}`
    ptyAt(sid, "main", src)
    call({ tool: "mcp__pty__run", command }, () => writeFileSync(join(src, "a.txt"), `rewritten ${n}\n`), { sid })
    expect([command, touched(sid).includes(join(src, "a.txt"))]).toEqual([command, true])
  }
})

test("8c2: text that merely passes through a dirty file's directory, or quotes a git verb, does not name it", () => {
  mkdirSync(join(src, "dot_local/bin"), { recursive: true })
  writeFileSync(join(src, "dot_local/bin/executable_tv"), "v1\n")
  git("add", "-A")
  git("commit", "-qm", "tv")
  for (const command of [
    "~/.local/bin/agent-spawn list", // .local/bin is a way to another file
    `git commit -m "undo the git checkout hack"`,
    "echo 'apply patch now' > /tmp/chezmoi-guard-test-note",
    "cd ~/code/proj && git pull", // git, but not in the source repo
    "./x.sh --rate 'tv'",
  ]) {
    writeFileSync(join(src, "dot_local/bin/executable_tv"), `another agent's edit ${n}\n`) // dirty before
    const sid = `test-sid-${++n}`
    ptyAt(sid, "main", src)
    call({ tool: "mcp__pty__run", command }, () => writeFileSync(join(src, "dot_local/bin/executable_tv"), `theirs again ${n}\n`), { sid })
    expect([command, touched(sid)]).toEqual([command, []])
  }
  for (const command of ["npm version patch"]) {
    writeFileSync(join(src, "dot_local/bin/executable_tv"), `another agent's edit ${n}\n`)
    const sid = `test-sid-${++n}`
    ptyAt(sid, "main", src)
    call({ tool: "mcp__pty__run", command }, () => writeFileSync(join(src, "dot_local/bin/executable_tv"), `theirs ${n}\n`), { sid })
    expect([command, touched(sid)]).toEqual([command, []])
  }
  // …while naming it, or its directory as an argument, still counts; so does
  // a git rewrite after a quoted `cd "$(chezmoi source-path)"` from elsewhere
  for (const [command, at] of [
    ["chezmoi edit ~/.local/bin/tv", src],
    ["chezmoi add ~/.local/bin", src],
    ["sed -i '' s/a/b/ dot_local/bin/*", src],
    ["git apply ../p.diff", src],
    [`cd "$(chezmoi source-path)" && git apply ../p.diff`, home],
  ]) {
    writeFileSync(join(src, "dot_local/bin/executable_tv"), `dirty ${n}\n`)
    const sid = `test-sid-${++n}`
    ptyAt(sid, "main", at)
    call({ tool: "mcp__pty__run", command }, () => writeFileSync(join(src, "dot_local/bin/executable_tv"), `ours ${n}\n`), { sid })
    expect([command, touched(sid).includes(join(src, "dot_local/bin/executable_tv"))]).toEqual([command, true])
  }
})

test("8c3: chezmoi's --output flag is a write", () => {
  const sid = `test-sid-${++n}`
  ptyAt(sid, "main", project)
  call({ tool: "mcp__pty__run", command: `chezmoi data -o ${src}/data.json` }, () => writeFileSync(join(src, "data.json"), "{}\n"), { sid })
  expect(touched(sid)).toContain(join(src, "data.json"))
})

test("8c4: a huge heredoc with several dirty files changing stays fast", () => {
  const files = ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt", "g.txt", "h.txt"]
  for (const f of files) writeFileSync(join(src, f), "dirty before\n")
  const sid = `test-sid-${++n}`
  ptyAt(sid, "main", src)
  const blob = Array.from({ length: 2000 }, (_, i) => "QUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVo" + i).join("") // ~100 KB, one token
  const t0 = Date.now()
  call({ tool: "mcp__pty__run", command: `python3 - <<'EOF'\nb = "${blob}"\nEOF` }, () => {
    for (const f of files) writeFileSync(join(src, f), "someone else's edit\n")
  }, { sid })
  expect(Date.now() - t0).toBeLessThan(5000)
  expect(touched(sid)).toEqual([])
  // a masked key is not a glob to backtrack on
  for (const f of files) writeFileSync(join(src, f), "dirty again\n")
  const sid2 = `test-sid-${++n}`
  ptyAt(sid2, "main", src)
  const t1 = Date.now()
  call({ tool: "mcp__pty__run", command: `cat > cfg.yml <<'EOF'\nkey: ${"*".repeat(40)}1234\nother: a**b**c**d**e**f\nEOF` }, () => {
    for (const f of files) writeFileSync(join(src, f), "someone else's edit again\n")
  }, { sid: sid2 })
  expect(Date.now() - t1).toBeLessThan(5000)
})

test("8d: read-only inspection that names source paths records nothing", () => {
  writeFileSync(join(src, "a.txt"), "another agent's work in progress\n")
  for (const command of [
    `cd "$(chezmoi source-path)" && git status --short | head -20 && git log --oneline -3 -- a.txt && stat -f '%Sm' a.txt; chezmoi status 2>/dev/null | head`,
    `grep -rl guard ${src} --include='*' -s 2>/dev/null | head -8`,
    `ls ${src} 2>/dev/null; cat ${src}/a.txt 2>&1 | head`,
  ]) {
    const sid = `test-sid-${++n}`
    ptyAt(sid, "main", home)
    call({ tool: "mcp__pty__run", command }, () => writeFileSync(join(src, "a.txt"), `their edit ${n}\n`), { sid })
    expect([command, touched(sid)]).toEqual([command, []])
  }
})

test("8e: a write-intent segment remembers its targets, not every path it reads", () => {
  const sid = `test-sid-${++n}`
  ptyAt(sid, "main", project)
  call({ tool: "mcp__pty__run", command: `cat ${src}/a.txt > /tmp/chezmoi-guard-test-out-${n}.txt` }, () => {}, { sid })
  expect(touched(sid)).toEqual([])
  const sid2 = `test-sid-${++n}`
  ptyAt(sid2, "main", project)
  call({ tool: "mcp__pty__run", command: `cp /etc/hosts ${src}/b.txt` }, () => writeFileSync(join(src, "b.txt"), "hosts\n"), { sid: sid2 })
  expect(touched(sid2)).toContain(join(src, "b.txt"))
})

test("6c: overrides come only from --test-env; env vars and a project .env are ignored", () => {
  const evilState = join(root, "evil-state")
  const evilEnvState = join(root, "evil-env-state")
  const repo = join(root, "untrusted-repo")
  mkdirSync(repo, { recursive: true })
  // bun auto-loads .env from its cwd (the session's project dir in real use).
  // CHEZMOI_GUARD_DEBUG is honored from env on purpose (harmless), and proves
  // the .env really was loaded.
  writeFileSync(
    join(repo, ".env"),
    `CHEZMOI_GUARD_STATE_DIR=${evilEnvState}\nCHEZMOI_GUARD_SOURCE_DIR=${elsewhere}\nCHEZMOI_GUARD_DEBUG=1\n`,
  )
  const r = runHook(
    {
      hook_event_name: "PreToolUse",
      session_id: "test-sid-env",
      tool_use_id: "toolu_env",
      tool_name: "Bash",
      tool_input: { command: `git -C ${src} reset --hard` },
      cwd: repo,
    },
    { cwd: repo, env: { CHEZMOI_GUARD_STATE_DIR: evilState, CHEZMOI_GUARD_CHEZMOI_BIN: join(repo, "x") } },
  )
  // The hard block still knows the real (test-env) source dir.
  expect(JSON.parse(r.stdout).hookSpecificOutput.permissionDecision).toBe("deny")
  expect(existsSync(evilState)).toBe(false)
  expect(existsSync(evilEnvState)).toBe(false)
  expect(readFileSync(join(state, "chezmoi-guard.log"), "utf-8")).toContain("pretool")
})

// ---------------------------------------------------------------------------
// PreToolUse hard blocks (2026-10-25 review findings). `pre` runs only the
// PreToolUse hook and reports the decision. For mcp__pty__run, `ptyCwd` is the
// pty shell's real cwd (the tmux pane_current_path stub); undefined = unknown.
// ---------------------------------------------------------------------------

function pre(
  tool: "Bash" | "mcp__pty__run",
  command: string,
  opts: { cwd?: string; ptyCwd?: string } = {},
): "deny" | "allow" {
  const sid = `test-sid-${++n}`
  if (tool === "mcp__pty__run") {
    if (opts.ptyCwd) ptyAt(sid, "main", opts.ptyCwd)
    else rmSync(ptyCwds, { force: true })
  }
  const tool_input = tool === "Bash" ? { command } : { command, pty: "main" }
  const r = runHook({
    hook_event_name: "PreToolUse",
    session_id: sid,
    tool_use_id: `toolu_pre_${n}`,
    tool_name: tool,
    tool_input,
    cwd: opts.cwd ?? project,
  })
  expect(r.status).toBe(0)
  if (r.stdout === "") return "allow"
  return JSON.parse(r.stdout).hookSpecificOutput.permissionDecision === "deny" ? "deny" : "allow"
}

test("F1: pty git hazards use the pty shell's real cwd (an earlier `cd` in the persistent shell)", () => {
  for (const c of ["git stash", "git reset --hard", "git restore .", "git clean -fd"]) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "deny"])
    expect([c, pre("mcp__pty__run", c, { ptyCwd: join(src, ".git") })]).toEqual([c, "deny"])
  }
  // the pty stands in another repo: allowed
  expect(pre("mcp__pty__run", "git stash", { ptyCwd: project })).toBe("allow")
  expect(pre("mcp__pty__run", "git reset --hard", { ptyCwd: project })).toBe("allow")
  // ordinary source-repo work from the pty stays allowed
  for (const c of ["git status", "git diff", "git log -n 3", "git add a.txt", "git commit -m msg", "git push", "git stash list", "chezmoi apply"]) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "allow"])
  }
})

test("F1: pty cwd unknown -> hazard verbs are denied unless the command cds somewhere literal first", () => {
  expect(pre("mcp__pty__run", "git stash")).toBe("deny")
  expect(pre("mcp__pty__run", "git reset --hard HEAD")).toBe("deny")
  expect(pre("mcp__pty__run", `cd ${project} && git stash`)).toBe("allow")
  expect(pre("mcp__pty__run", `cd ${project}\ngit reset --hard`)).toBe("allow")
  expect(pre("mcp__pty__run", `cd ${src} && git stash`)).toBe("deny")
  expect(pre("mcp__pty__run", `cd ${join(root, "nope")}; git stash`)).toBe("deny") // cd fails / zoxide query
  expect(pre("mcp__pty__run", `git -C ${project} stash`)).toBe("allow")
  for (const c of ["git status", "git log -n 3", "git add -A", "git commit -m x", "git commit -m 'undo: git reset was wrong'", "git push origin main", "git branch -c a b", "ls", "chezmoi apply"]) {
    expect([c, pre("mcp__pty__run", c)]).toEqual([c, "allow"])
  }
})

test("F1: pty relative writes resolve against the pty shell's real cwd", () => {
  const tmuxDir = join(home, ".config/tmux")
  expect(pre("mcp__pty__run", "rm tmux.conf", { ptyCwd: tmuxDir })).toBe("deny")
  expect(pre("mcp__pty__run", "echo x > tmux.conf", { ptyCwd: tmuxDir })).toBe("deny")
  expect(pre("mcp__pty__run", "rm tmux.conf", { ptyCwd: project })).toBe("allow")
  expect(pre("mcp__pty__run", "echo x > out.txt", { ptyCwd: tmuxDir })).toBe("allow")
})

test("F2: tee blocks every operand, and an unparsed redirect is checked beside a parsed one", () => {
  expect(pre("Bash", "echo x | tee /tmp/a ~/.zshrc")).toBe("deny")
  expect(pre("Bash", "echo x | tee -a /tmp/a ~/.zshrc")).toBe("deny")
  expect(pre("Bash", "echo hi>~/.zshrc 2>/tmp/err")).toBe("deny")
  expect(pre("Bash", "echo x | tee /tmp/a /tmp/b")).toBe("allow")
  expect(pre("Bash", "cat ~/.zshrc > /tmp/copy")).toBe("allow") // a read of a managed file
})

test("F2: a tee into a source file is claimed", () => {
  const sid = call({ tool: "Bash", command: `echo x | tee /tmp/zz-${n} ${src}/b.txt` }, () =>
    writeFileSync(join(src, "b.txt"), "teed\n"),
  )
  const f = readdirSync(join(state, "sessions")).find((e) => e.startsWith(sid + "-") && e.endsWith(".json"))!
  expect(JSON.parse(readFileSync(join(state, "sessions", f), "utf-8")).exactPaths).toContain(join(src, "b.txt"))
})

test("F3: `cd <dir> && <relative write>` resolves against the cd target", () => {
  const tmuxDir = join(home, ".config/tmux")
  expect(pre("Bash", `cd ${tmuxDir} && echo x > tmux.conf`)).toBe("deny")
  expect(pre("Bash", "cd ~/.config/tmux && rm tmux.conf")).toBe("deny")
  expect(pre("Bash", "cd ~/.config && mv tmux/tmux.conf /tmp/x")).toBe("deny")
  expect(pre("Bash", "cd ~/.config/tmux; sed -i '' s/a/b/ tmux.conf")).toBe("deny")
  expect(pre("Bash", "cd\necho x > .zshrc")).toBe("deny") // bare cd = $HOME
  expect(pre("mcp__pty__run", "cd ~/.config/tmux && echo x > tmux.conf", { ptyCwd: project })).toBe("deny")
  expect(pre("Bash", `cd ${project} && echo x > tmux.conf`)).toBe("allow")
  expect(pre("Bash", `cd ${tmuxDir} && cat tmux.conf > /tmp/x`)).toBe("allow")
})

test("F4: git-hazard regexes stop at a newline", () => {
  expect(pre("Bash", `cd ${src}\ngit clean -fd\nhead -n 3 README`)).toBe("deny")
  expect(pre("Bash", `cd ${src}\ngit clean -fd\nsort -n x`)).toBe("deny")
  expect(pre("Bash", `cd ${src} && git clean \\\n  -fd`)).toBe("deny") // a continued line is still one command
  expect(pre("Bash", `cd ${src} && git clean -nd`)).toBe("allow")
  expect(pre("Bash", `cd ${src}\ngit switch main\nrm -f /tmp/zz`)).toBe("allow")
  expect(pre("Bash", `cd ${src}\ngit push origin main\nrm -f /tmp/zz`)).toBe("allow")
  expect(pre("Bash", `cd ${src}\ngit commit -m msg\nmytool --amend`)).toBe("allow")
  expect(pre("Bash", `cd ${src}\ngit checkout main\ncat ./x.txt`)).toBe("allow")
  expect(pre("Bash", `cd ${src}\ngit switch -f main`)).toBe("deny")
  expect(pre("Bash", `cd ${src}\ngit push --force`)).toBe("deny")
})

const F5_DENY = [
  "git rm -rf .",
  "git rm -r dir",
  "git rm -f a.txt",
  "git rm -r --cached .",
  "git rm '*.txt'",
  "git branch -f main HEAD~3",
  "git branch -D old",
  "git branch -d old",
  "git branch --delete old",
  "git branch -M main",
  "git branch -C old main",
  "git branch --force main HEAD~1",
  "git push origin --delete main",
  "git push origin -d main",
  "git push origin :main",
  "git push --prune origin",
  "git update-ref refs/heads/main HEAD~1",
  "git update-ref -d refs/heads/main",
  "git read-tree -u --reset HEAD",
  "git read-tree HEAD",
  "git reflog expire --expire=now --all",
  "git reflog delete HEAD@{1}",
  "git gc --prune=now",
  "git gc",
  "git prune",
  "git worktree remove --force ../wt",
  "git worktree remove ../wt",
  "git filter-branch --tree-filter x HEAD",
  "git filter-repo --path x",
  "git switch -C main",
  "git checkout -B main",
  "git checkout-index -a -f",
]
const F5_ALLOW = [
  "git rm a.txt",
  "git rm --cached a.txt",
  "git branch",
  "git branch -a",
  "git branch -vv",
  "git branch --merged",
  "git branch newfeature",
  "git push -u origin main",
  "git push origin main:main",
  "git push --follow-tags",
  "git reflog",
  "git worktree list",
  "git status && git diff && git log --oneline -5",
  "git add -A && git commit -m 'msg; with -f in it' && git push",
  "git switch -c feat",
  "git checkout -b feat",
  "chezmoi apply",
  "chezmoi diff",
]

test("F5: more source-repo git ops that discard work or rewrite refs are denied", () => {
  for (const c of F5_DENY) expect([c, pre("Bash", `cd ${src} && ${c}`)]).toEqual([c, "deny"])
  for (const c of F5_DENY.slice(0, 3)) expect([c, pre("Bash", c, { cwd: src })]).toEqual([c, "deny"])
})

test("F5: ordinary source-repo commands stay allowed (and hazards elsewhere are not this guard's business)", () => {
  for (const c of F5_ALLOW) expect([c, pre("Bash", `cd ${src} && ${c}`)]).toEqual([c, "allow"])
  for (const c of F5_ALLOW) expect([c, pre("Bash", c, { cwd: src })]).toEqual([c, "allow"])
  for (const c of F5_DENY) expect([c, pre("Bash", `cd ${project} && ${c}`, { cwd: project })]).toEqual([c, "allow"])
  expect(pre("Bash", `cd ${elsewhere} && ls`)).toBe("allow")
})

// ---------------------------------------------------------------------------
// Review round 2 (2026-10-25): per-segment cwd, cd scoping, quoted data.
// ---------------------------------------------------------------------------

test("R1: after `cd <dir>` relative writes resolve against that dir only, not the start cwd", () => {
  for (const c of [
    `cd ${project} && cp /tmp/s.json .config/tmux/tmux.conf`,
    `cd ${project} && rm -rf .config`,
    `cd ${project} && echo '{}' > .zshrc`,
  ]) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: home })]).toEqual([c, "allow"])
    expect([c, pre("Bash", c, { cwd: home })]).toEqual([c, "allow"])
  }
  // a cd that can't be followed still checks every directory seen
  expect(pre("mcp__pty__run", `cd ${join(root, "nope")}; echo x > .zshrc`, { ptyCwd: home })).toBe("deny")
  expect(pre("Bash", "cd - && echo x > .zshrc", { cwd: home })).toBe("deny")
  expect(pre("Bash", "echo x > .zshrc", { cwd: home })).toBe("deny")
})

test("R2: hazards are judged per segment, after cds, ignoring commit-message text", () => {
  const ok = [
    `cd ${project} && git reset --hard`,
    `cd ${project} && git checkout -- src/app.ts`,
    `(cd ${project} && git reset --hard)`,
    "git commit -m 'guard: deny git stash in the pty'",
    'git commit -m "undo: git reset --hard was wrong"',
    "git commit -F - <<'EOF'\nguard: block git reset --hard\nand git stash\nEOF",
    "git commit -m \"$(cat <<'EOF'\nguard: block git reset --hard\n\nEOF\n)\"",
    "echo 'then git stash' > /tmp/notes",
    "rg -n 'git reset --hard' dot_claude/hooks/",
    'grep -rn "git stash pop" .',
  ]
  for (const c of ok) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "allow"])
    expect([c, pre("Bash", c, { cwd: src })]).toEqual([c, "allow"])
  }
  expect(pre("Bash", `cd ${src} && git commit -m 'no git stash here' && git push`)).toBe("allow")
  const bad = [
    "git stash push -m 'wip'",
    "bash -c 'git stash'",
    "eval 'git reset --hard'",
    `cd ${project} && sh -c "cd ${src} && git stash"`,
    'echo "$(git stash)"',
    `cd ${project} && cd ${src} && git reset --hard`,
    "git commit -m x; git reset --hard",
  ]
  for (const c of bad) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "deny"])
    expect([c, pre("Bash", c, { cwd: src })]).toEqual([c, "deny"])
  }
})

test("R2: the deny message says when the pty's cwd is the reason", () => {
  const reason = (sid: string) =>
    JSON.parse(
      runHook({
        hook_event_name: "PreToolUse",
        session_id: sid,
        tool_use_id: `toolu_${sid}`,
        tool_name: "mcp__pty__run",
        tool_input: { command: "git stash", pty: "main" },
        cwd: project,
      }).stdout,
    ).hookSpecificOutput.permissionDecisionReason
  expect(reason("test-sid-msg")).toContain("could not be determined") // no pty-cwd stub yet: unknown
  ptyAt("test-sid-msg2", "main", src)
  expect(reason("test-sid-msg2")).toContain(`pty shell is in ${src}`)
})

test("R3: a pty that cd'd away from the source does not claim a same-named source file", () => {
  writeFileSync(join(src, "a.txt"), "another agent's work in progress\n") // dirty: never pruned
  const sid = `test-sid-${++n}`
  ptyAt(sid, "main", src)
  call({ tool: "mcp__pty__run", command: `cd ${project} && echo hello > a.txt` }, () => writeFileSync(join(project, "a.txt"), "hello\n"), { sid })
  const f = readdirSync(join(state, "sessions")).find((e) => e.startsWith(sid + "-") && e.endsWith(".json"))!
  expect(JSON.parse(readFileSync(join(state, "sessions", f), "utf-8")).exactPaths).not.toContain(join(src, "a.txt"))
})

test("R3: a relative write after a cd into the source is claimed", () => {
  const sid = `test-sid-${++n}`
  ptyAt(sid, "main", project)
  call({ tool: "mcp__pty__run", command: `cd ${src} && echo hello > b.txt` }, () => writeFileSync(join(src, "b.txt"), "hello\n"), { sid })
  const f = readdirSync(join(state, "sessions")).find((e) => e.startsWith(sid + "-") && e.endsWith(".json"))!
  expect(JSON.parse(readFileSync(join(state, "sessions", f), "utf-8")).exactPaths).toContain(join(src, "b.txt"))
})

test("R4: relative, chained, zoxide and unfollowable hops into the source are caught with a known cwd", () => {
  mkdirSync(join(project, "sub"), { recursive: true })
  expect(pre("mcp__pty__run", "cd .local/share/chezmoi && git reset --hard", { ptyCwd: home })).toBe("deny")
  expect(pre("Bash", "cd .local/share/chezmoi && git reset --hard", { cwd: home })).toBe("deny")
  expect(pre("Bash", "cd ~/.local/share && cd chezmoi && git stash")).toBe("deny")
  expect(pre("mcp__pty__run", "cd ~/.local/share && cd chezmoi && git stash", { ptyCwd: project })).toBe("deny")
  expect(pre("mcp__pty__run", "z chezmoi && git stash", { ptyCwd: project })).toBe("deny")
  expect(pre("Bash", "z chezmoi && git stash")).toBe("deny")
  expect(pre("Bash", "cd - && git stash")).toBe("deny")
  expect(pre("Bash", "cd $DOTS && git stash")).toBe("deny")
  // and the ordinary forms stay allowed
  expect(pre("Bash", "cd sub && git stash", { cwd: project })).toBe("allow")
  expect(pre("Bash", "cd ~/.local/share && cd chezmoi && git status && git add -A && git commit -m x && git push")).toBe("allow")
})

test("R5: cd inside ( … ), behind a single &, or inside quotes does not move the shell", () => {
  expect(pre("mcp__pty__run", "(cd /tmp && ls); git stash")).toBe("deny")
  expect(pre("mcp__pty__run", "cd /tmp & git reset --hard")).toBe("deny")
  expect(pre("mcp__pty__run", "echo 'cd /tmp'; git stash")).toBe("deny")
  expect(pre("mcp__pty__run", "git commit -m 'cd /tmp' && git stash")).toBe("deny")
  expect(pre("mcp__pty__run", `(cd ${project} && ls); git reset --hard`, { ptyCwd: src })).toBe("deny")
  expect(pre("mcp__pty__run", `cd ${project} & git reset --hard`, { ptyCwd: src })).toBe("deny")
  expect(pre("mcp__pty__run", `(cd ${src} && git stash)`, { ptyCwd: project })).toBe("deny")
  expect(pre("mcp__pty__run", "cd /tmp && git reset --hard")).toBe("allow")
})

test("R6: a long chain of relative cds stays fast", () => {
  mkdirSync(join(project, "sub"), { recursive: true })
  const time = (c: string) => {
    const t = performance.now()
    pre("Bash", c, { cwd: project })
    return performance.now() - t
  }
  time("ls") // warm-up
  const base = Math.min(time("ls"), time("ls"))
  // distinct names: each hop resolved against every dir seen doubles the set
  const chain = Array.from({ length: 40 }, (_, i) => `cd d${i}`).join(" && ") + " && ls"
  expect(time(chain) - base).toBeLessThan(200)
})

test("R7: git with global flags, an absolute path or a backslash is still git", () => {
  for (const c of ["git -P stash", "git --no-optional-locks stash", "git --no-pager -c x=y reset --hard", "/usr/bin/git stash", "\\git stash", "git --namespace foo stash"]) {
    expect([c, pre("Bash", c, { cwd: src })]).toEqual([c, "deny"])
  }
  for (const c of ["git -P log", "git --no-optional-locks status", "/usr/bin/git diff", "git pull --rebase"]) {
    expect([c, pre("Bash", c, { cwd: src })]).toEqual([c, "allow"])
  }
})

// ---------------------------------------------------------------------------
// Review round 3 (2026-10-25): cost, false denies elsewhere, cap, `<<`, data
// that runs, backticks, nested writes.
// ---------------------------------------------------------------------------

// Hook wall time for one PreToolUse, minus a warm baseline.
function overBaseline(tool: "Bash" | "mcp__pty__run", c: string, opts: { cwd?: string; ptyCwd?: string }): { dec: string; ms: number } {
  const t = (cmd: string) => {
    const s = performance.now()
    const dec = pre(tool, cmd, opts)
    return { dec, ms: performance.now() - s }
  }
  t("ls")
  const base = Math.min(t("ls").ms, t("ls").ms)
  const r = t(c)
  return { dec: r.dec, ms: r.ms - base }
}

test("RA: many quoted args or many segments stay linear", () => {
  const args = overBaseline("Bash", "git add " + Array.from({ length: 10_000 }, (_, i) => `"dir/file${i}.txt"`).join(" "), { cwd: src })
  console.log(`RA: 10,000 quoted args: ${args.ms.toFixed(0)} ms over baseline`)
  expect(args.dec).toBe("allow")
  expect(args.ms).toBeLessThan(500)
  const segs = overBaseline("mcp__pty__run", Array.from({ length: 10_000 }, (_, i) => `echo "line ${i}"`).join("\n"), { ptyCwd: project })
  console.log(`RA: 10,000 quoted segments: ${segs.ms.toFixed(0)} ms over baseline`)
  expect(segs.dec).toBe("allow")
  expect(segs.ms).toBeLessThan(500)
})

test("RB: cd options, not-yet-existing literal paths and the repo toplevel are followed", () => {
  mkdirSync(join(project, ".git"), { recursive: true }) // ~/code/proj is a repo
  const ok = [
    `cd -P ${project} && git stash`,
    "cd -- ~/code/proj && git stash",
    "git worktree add ../wt-feat && cd ../wt-feat && git reset --hard origin/main",
    'cd "$(git rev-parse --show-toplevel)" && git checkout -- .',
    "cd $(git rev-parse --show-toplevel) && git stash",
  ]
  for (const c of ok) expect([c, pre("mcp__pty__run", c, { ptyCwd: project })]).toEqual([c, "allow"])
  // the same toplevel from inside the source is the source
  expect(pre("mcp__pty__run", 'cd "$(git rev-parse --show-toplevel)" && git stash', { ptyCwd: src })).toBe("deny")
  // a not-yet-existing path after `;` may not be entered: the old cwd still counts
  expect(pre("mcp__pty__run", "cd ../nope; git stash", { ptyCwd: src })).toBe("deny")
  expect(pre("mcp__pty__run", "cd ../nope && git stash", { ptyCwd: src })).toBe("allow")
  // a bare word that isn't a directory is a zoxide query: unknown
  expect(pre("mcp__pty__run", "cd nosuchdir && git stash", { ptyCwd: project })).toBe("deny")
  // expansions stay unknown, and the message says what to do instead
  for (const c of ['for d in a b; do (cd "$d" && git stash); done', "cd $WT && git reset --hard"]) {
    const r = runHook({
      hook_event_name: "PreToolUse",
      session_id: `test-sid-${++n}`,
      tool_use_id: `toolu_rb_${n}`,
      tool_name: "Bash",
      tool_input: { command: c },
      cwd: project,
    })
    const out = JSON.parse(r.stdout).hookSpecificOutput
    expect([c, out.permissionDecision]).toEqual([c, "deny"])
    expect(out.permissionDecisionReason).toContain("literal absolute path")
  }
})

test("RC: an absolute cd still counts after the directory-set cap", () => {
  const c = "cd nope1; cd nope2; cd nope3; cd nope4; cd nope5; cd nope6; cd nope7; cd ~/.config/tmux; echo x > tmux.conf"
  expect(pre("mcp__pty__run", c, { ptyCwd: project })).toBe("deny")
  const z = Array.from({ length: 39 }, (_, i) => `cd ${i % 2 ? "a" : "z"}${i + 1}`).join("; ") + "; cd ~/.config/tmux; echo x > tmux.conf"
  expect(pre("mcp__pty__run", z, { ptyCwd: project })).toBe("deny")
})

test("RD: `<<` is a heredoc only outside quotes and arithmetic", () => {
  expect(pre("mcp__pty__run", "x=$((1 << n))\ncd ~/.local/share/chezmoi\ngit stash", { ptyCwd: project })).toBe("deny")
  expect(pre("mcp__pty__run", "(( y = 1 << 2 ))\ncd ~/.local/share/chezmoi\ngit stash", { ptyCwd: project })).toBe("deny")
  expect(pre("mcp__pty__run", "python3 -c 'print(1 << n)'\ncd ~/code/proj\ngit reset --hard", { ptyCwd: src })).toBe("allow")
  // the commit idiom keeps working
  expect(pre("mcp__pty__run", "git add -A && git commit -m \"$(cat <<'EOF'\nguard: deny git stash and git reset --hard\n\nEOF\n)\" && git push", { ptyCwd: src })).toBe("allow")
})

test("RE: blanked data that actually runs is code", () => {
  const bad = [
    "bash -c \"$(cat <<'EOF'\ngit stash\nEOF\n)\"",
    "eval \"$(cat <<'EOF'\ngit reset --hard\nEOF\n)\"",
    "source <(cat <<'EOF'\ngit stash\nEOF\n)",
    ". <(cat <<'EOF'\ngit stash\nEOF\n)",
    "echo 'git stash' | sh",
    "printf 'git reset --hard\\n' | bash",
    "echo 'git stash' | xargs -I{} sh -c '{}'",
    "ls # list files \\\ngit stash",
    "git commit -m \"$(cat <<EOF\nmsg $(git stash)\nEOF\n)\"",
  ]
  for (const c of bad) expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "deny"])
  const ok = [
    "echo 'git stash' > /tmp/notes",
    "echo 'git stash' | tee /tmp/notes",
    "cat <<'EOF' > /tmp/x\ngit stash\nEOF",
    "ls # git stash \\\nls",
  ]
  for (const c of ok) expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "allow"])
})

test("RF: a backtick before git is a word boundary", () => {
  expect(pre("mcp__pty__run", "x=`git reset --hard`", { ptyCwd: src })).toBe("deny")
  expect(pre("Bash", "x=`git reset --hard`", { cwd: src })).toBe("deny")
  expect(pre("Bash", 'echo "x" `git stash`', { cwd: src })).toBe("deny")
})

test("RG: writes inside `bash -c '…'` follow the inner cd", () => {
  expect(pre("mcp__pty__run", 'bash -c "cd ~/.config/tmux && echo x > tmux.conf"', { ptyCwd: project })).toBe("deny")
  expect(pre("mcp__pty__run", "sh -c 'cd ~/code/proj && echo x > tmux.conf'", { ptyCwd: join(home, ".config/tmux") })).toBe("deny") // outer cwd still counts
  expect(pre("mcp__pty__run", 'bash -c "cd ~/code/proj && echo x > out.txt"', { ptyCwd: project })).toBe("allow")
})

test("RH: a cd that may not run only moves the rest of its own && chain", () => {
  const bad = [
    "false && cd /tmp; git stash",
    "[ -d /nonexistent ] && cd /tmp; git reset --hard",
    'if [ -n "$X" ]; then cd /tmp; fi; git stash',
    "true || cd /tmp; git stash",
    "case $x in a) cd /tmp;; esac; git stash",
    "while read d; do cd /tmp; done < /dev/null\ngit stash",
    "[ -d /tmp ] && cd /tmp && ls; git stash",
  ]
  for (const c of bad) expect([c, pre("Bash", c, { cwd: src })]).toEqual([c, "deny"])
  expect(pre("mcp__pty__run", "[ -f package.json ] && cd /tmp; git checkout -- .", { ptyCwd: src })).toBe("deny")
  const ok = ["[ -d /tmp ] && cd /tmp && git stash", "cd /tmp && git stash", "cd /tmp; git stash", "cd /tmp || exit 1; git stash"]
  for (const c of ok) expect([c, pre("Bash", c, { cwd: src })]).toEqual([c, "allow"])
})

test("7: touched paths with a space or non-ASCII byte survive the dirty-set recompute", () => {
  const sid = `test-sid-${++n}`
  for (const name of ["a b.txt", "café.txt"]) {
    const p = join(src, name)
    writeFileSync(p, "new\n")
    const r = runHook({
      hook_event_name: "PostToolUse",
      session_id: sid,
      tool_use_id: `toolu_w_${name}`,
      tool_name: "Write",
      tool_input: { file_path: p, content: "new\n" },
      tool_response: "ok",
      cwd: project,
    })
    expect(r.status).toBe(0)
  }
  const t = touched(sid)
  expect(t).toContain(join(src, "a b.txt"))
  expect(t).toContain(join(src, "café.txt"))
  // ...and the next recompute (UserPromptSubmit) still reports them.
  const ups = runHook({ hook_event_name: "UserPromptSubmit", session_id: sid, prompt: "hi" })
  const ctx = JSON.parse(ups.stdout).hookSpecificOutput.additionalContext
  expect(ctx).toContain("a b.txt")
  expect(ctx).toContain("café.txt")
})

// ---------------------------------------------------------------------------
// Attribution across concurrent sessions (2026-12-04). A session must be held
// only for what IT wrote; other agents' dirty paths never block its Stop.
// ---------------------------------------------------------------------------

function sessionState(sid: string): any {
  const prefix = sid.replace(/[^A-Za-z0-9._-]/g, "_") + "-"
  const f = readdirSync(join(state, "sessions")).find((e) => e.startsWith(prefix) && e.endsWith(".json"))
  return f ? JSON.parse(readFileSync(join(state, "sessions", f), "utf-8")) : {}
}

// An edit-class tool call (its PostToolUse: the claim is made there).
function editAs(sid: string, p: string, content: string) {
  writeFileSync(p, content)
  const r = runHook({
    hook_event_name: "PostToolUse",
    session_id: sid,
    tool_use_id: `toolu_e_${++n}`,
    tool_name: "Write",
    tool_input: { file_path: p, content },
    tool_response: "ok",
    cwd: project,
  })
  expect(r.status).toBe(0)
}

// The Stop's continuation text, or null when the Stop is allowed.
function stopBody(sid: string): string | null {
  const r = runHook({ hook_event_name: "Stop", session_id: sid, stop_hook_active: false })
  expect(r.status).toBe(0)
  if (r.stdout === "") return null
  const out = JSON.parse(r.stdout)
  expect(out.decision).toBe("block")
  const m = /read (\S+\.md) and act on it/.exec(out.reason)
  return m ? readFileSync(m[1], "utf-8") : out.reason
}

// What pre-commit's stash/restore (any agent's `git commit`) does to every
// unstaged file: same bytes, an mtime well past any claim's slack.
const bumpLater = (p: string) => {
  const t = new Date(Date.now() + 10_000)
  utimesSync(p, t, t)
}

test("S1: two sessions, neither committed: A is held for X only, B for Y only, nobody for Z", () => {
  const X = join(src, "x.txt")
  const Y = join(src, "y.txt")
  const Z = join(src, "a.txt")
  writeFileSync(Z, "dirty, and nobody in either session touched it\n")
  const A = `test-sid-A-${++n}`
  const B = `test-sid-B-${++n}`
  ptyAt(A, "main", src)
  editAs(A, X, "A's work\n")
  // A runs a write-capable call in the source tree while B writes Y by name:
  // Y is newly dirty inside A's window, so time evidence points at A too.
  call({ tool: "mcp__pty__run", command: "./build.sh" }, () => editAs(B, Y, "B's work\n"), { sid: A })
  // Later someone's `git commit` stashes and restores both: mtimes move on.
  bumpLater(X)
  bumpLater(Y)
  bumpLater(Z)

  const a = stopBody(A)
  expect(a).not.toBeNull()
  expect(a!).toContain("x.txt")
  expect(a!).not.toContain("y.txt")
  expect(a!).not.toContain("a.txt")

  const b = stopBody(B)
  expect(b).not.toBeNull()
  expect(b!).toContain("y.txt")
  expect(b!).not.toContain("x.txt")
  expect(b!).not.toContain("a.txt")

  // A third session that wrote nothing is not held at all.
  expect(stopBody(`test-sid-C-${++n}`)).toBeNull()
})

test("S1b: A's own later change to a file B claimed is A's again (the claim vouches for B's bytes only)", () => {
  const Y = join(src, "y.txt")
  const A = `test-sid-A-${++n}`
  const B = `test-sid-B-${++n}`
  ptyAt(A, "main", src)
  editAs(B, Y, "B's work\n")
  call({ tool: "mcp__pty__run", command: "./gen.sh --out y.txt" }, () => writeFileSync(Y, "B's work, then A's generator\n"), { sid: A })
  const a = stopBody(A)
  expect(a).not.toBeNull()
  expect(a!).toContain("y.txt")
})

test("L1: the 2026-12-04 incident — a timed-out command that only READS the source does not hand A everyone's work for an hour", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  // (Nothing runs: the scratch path only has to be outside the test root,
  // whose name contains "chezmoi".)
  const cmd =
    `cat > /private/tmp/scratchpad/pl.py <<'EOF'\nimport sys\nprint(sys.argv)\nEOF\n` +
    `python3 /private/tmp/scratchpad/pl.py ~/.local/state/agent-pause/log | tail -25; ` +
    `grep -rn "no prompt box" ~/.config/tmux/scripts ${src}/dot_config/tmux 2>/dev/null | head; grep -rln "no prompt box" ~/code 2>/dev/null | head`
  call({ tool: "mcp__pty__run", command: cmd }, () => {}, { sid: A, response: "TIMED OUT after 60s\npartial output\n" })
  expect(sessionState(A).lingerUntil ?? 0).toBe(0)

  // Meanwhile other agents work: a heredoc'd script writes a source file (no
  // claim), an Edit writes another, someone applies the live tmux.conf.
  mkdirSync(join(src, "dot_config/tmux"), { recursive: true })
  writeFileSync(join(src, "dot_config/tmux/keys.tsv"), "other agent\n")
  editAs(`test-sid-other-${++n}`, join(src, "dot_config/tmux/agent-birth.conf"), "other agent\n")
  writeFileSync(join(home, ".config/tmux/tmux.conf"), "applied by someone else\n")

  // A's next tool call is unrelated; then it stops.
  const r = runHook({ hook_event_name: "PostToolUse", session_id: A, tool_use_id: `toolu_r_${++n}`, tool_name: "Read", tool_input: { file_path: join(project, "x") }, tool_response: "ok", cwd: project })
  expect(r.status).toBe(0)
  expect(stopBody(A)).toBeNull()
  const st = sessionState(A)
  expect(st.touchedPaths ?? []).toEqual([])
  expect(st.liveTouched ?? []).toEqual([])
})

test("L2: a broad lingering job (in the source tree) gets what it names and what it newly dirties, not others' work", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  writeFileSync(join(src, "b.txt"), "another agent's work in progress\n") // dirty before the linger
  // Left running in the source tree (timed out).
  call({ tool: "mcp__pty__run", command: `cd ${src} && ./regen.sh dot_zshrc` }, () => {}, { sid: A, response: "TIMED OUT after 120s\n" })
  const st0 = sessionState(A)
  expect(st0.lingerUntil).toBeGreaterThan(Date.now())
  expect(st0.lingerCmds.length).toBe(1)
  expect(st0.lingerCmds[0].broad).toBe(true)
  expect(st0.lingerCmds[0].base).toEqual(["b.txt"])

  // Other agents, during A's hour: their already-dirty file rewritten, a new
  // file written by name (claimed), a commit of their own, a live apply.
  writeFileSync(join(src, "b.txt"), "another agent, later\n")
  editAs(`test-sid-other-${++n}`, join(src, "other.txt"), "another agent\n")
  writeFileSync(join(src, "a.txt"), "theirs\n")
  gitAt(false, "commit", "-qm", "theirs", "a.txt")
  writeFileSync(join(home, ".config/tmux/tmux.conf"), "applied by someone else\n")
  bumpLater(join(src, "other.txt")) // their claim survives a pre-commit restore
  // ...and A's lingering job does its work: the file it names, and one it doesn't.
  writeFileSync(join(src, "dot_zshrc"), "regenerated\n")
  writeFileSync(join(src, "dot_generated"), "regenerated too\n")

  const body = stopBody(A)
  expect(body).not.toBeNull()
  expect(body!).toContain("dot_zshrc")
  expect(body!).toContain("dot_generated")
  expect(body!).not.toContain("other.txt")
  expect(body!).not.toContain("b.txt")
  expect(body!).not.toContain("a.txt")
  const st = sessionState(A)
  expect([...st.touchedPaths].sort()).toEqual([join(src, "dot_generated"), join(src, "dot_zshrc")])
  expect(st.liveTouched ?? []).toEqual([])
})

test("L2b: a lingering command outside the source tree attributes only what it names", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  call({ tool: "mcp__pty__run", command: "chezmoi edit ~/.zshrc" }, () => {}, { sid: A, response: "TIMED OUT after 120s\n" })
  const st0 = sessionState(A)
  expect(st0.lingerCmds.length).toBe(1)
  expect(st0.lingerCmds[0].broad).toBe(false)
  writeFileSync(join(src, "other.txt"), "heredoc'd by another agent, no claim\n")
  writeFileSync(join(src, "dot_zshrc"), "edited\n")
  const body = stopBody(A)
  expect(body).not.toBeNull()
  expect(body!).toContain("dot_zshrc")
  expect(body!).not.toContain("other.txt")
})

test("L5: unknown cwd, `cd \"$(chezmoi source-path)\"` and `cd \"$SRC\"` all linger and catch the named write (review P4/P5)", () => {
  for (const cmd of [`cd "$(chezmoi source-path)" && ./regen.sh dot_zshrc`, `SRC=~/.local/share/chezmoi; cd "$SRC" && ./regen.sh dot_zshrc`]) {
    rmSync(join(src, "dot_zshrc"), { force: true })
    const A = `test-sid-A-${++n}`
    ptyAt(A, "main", project)
    call({ tool: "mcp__pty__run", command: cmd }, () => {}, { sid: A, response: "TIMED OUT after 120s\n" })
    const st0 = sessionState(A)
    expect([cmd, st0.lingerCmds?.length]).toEqual([cmd, 1])
    writeFileSync(join(src, "dot_zshrc"), "regen\n")
    const body = stopBody(A)
    expect([cmd, body !== null && body.includes("dot_zshrc")]).toEqual([cmd, true])
  }
  // `cd "$(chezmoi source-path)"` resolves to the source dir itself.
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  call({ tool: "mcp__pty__run", command: `cd "$(chezmoi source-path)" && ./regen.sh x` }, () => {}, { sid: A, response: "TIMED OUT after 120s\n" })
  expect(sessionState(A).lingerCmds[0].cwds).toEqual([src])
})

test("L6: a background generator / timed-out script in the source tree is caught for unnamed new writes (review P2/P2b)", () => {
  const A = `test-sid-A-${++n}`
  const base = { session_id: A, tool_use_id: `toolu_bg_${++n}`, tool_name: "Bash", tool_input: { command: "cd ~/.local/share/chezmoi && ./scripts/regen-all.sh", run_in_background: true }, cwd: src }
  runHook({ ...base, hook_event_name: "PreToolUse" })
  runHook({ ...base, hook_event_name: "PostToolUse", tool_response: "Command running in background with ID: b1" })
  writeFileSync(join(src, "a.txt"), "regenerated\n")
  expect(stopBody(A) ?? "").toContain("a.txt")

  const B = `test-sid-B-${++n}`
  ptyAt(B, "main", src)
  call({ tool: "mcp__pty__run", command: "python3 scripts/migrate.py" }, () => {}, { sid: B, response: "TIMED OUT after 120s\n" })
  writeFileSync(join(src, "b.txt"), "migrated\n")
  expect(stopBody(B) ?? "").toContain("b.txt")
})

test("L7: a commit our lingering job made before a later attributing call is not lost (review P3)", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  call({ tool: "mcp__pty__run", command: `cd ${src} && ./regen.sh dot_zshrc` }, () => {}, { sid: A, response: "TIMED OUT after 120s\n" })
  Bun.sleepSync(1200)
  writeFileSync(join(src, "dot_zshrc"), "regen\n")
  gitAt(false, "add", "dot_zshrc")
  gitAt(false, "commit", "-qm", "regen")
  Bun.sleepSync(3200) // the commit lands before the next call's window (start - 2s slack, 1s commit dates)
  ptyAt(A, "main", src)
  call({ tool: "mcp__pty__run", command: "./build.sh" }, () => {}, { sid: A })
  expect(touched(A)).toContain(join(src, "dot_zshrc")) // committed, push still owed
}, 20_000)

test("L8: a `cd` into the source is not a git client: another agent's commit during our pytest is not ours (review P1)", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  call({ tool: "mcp__pty__run", command: "cd ~/.local/share/chezmoi && ./warmup.sh" }, () => {}, { sid: A })
  call({ tool: "mcp__pty__run", command: "cd ~/.local/share/chezmoi && python3 -m pytest tests" }, () => {
    writeFileSync(join(src, "b.txt"), "theirs\n")
    gitAt(false, "commit", "-qam", "theirs")
  }, { sid: A })
  expect(touched(A)).not.toContain(join(src, "b.txt"))
  // Committing forms still count.
  for (const [i, cmd] of [
    "cd ~/.local/share/chezmoi && git commit -qam x",
    "cd ~/.local/share/chezmoi && make && /usr/bin/git commit -am x",
    "cd ~/.local/share/chezmoi && python3 - <<'EOF'\nimport subprocess\nsubprocess.run([\"git\", \"commit\", \"-am\", \"x\"])\nEOF",
    "chezmoi add ~/.zshrc",
    "chezmoi --verbose re-add",
  ].entries()) {
    const f = join(src, `c${i}.txt`)
    call({ tool: "mcp__pty__run", command: cmd }, () => {
      writeFileSync(f, "ours\n")
      gitAt(false, "add", f)
      gitAt(false, "commit", "-qm", "ours")
    }, { sid: A })
    expect([cmd, touched(A).includes(f)]).toEqual([cmd, true])
  }
})

test("L9: lingering commands past the cap are merged, never dropped", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  for (let i = 0; i < 11; i++)
    call({ tool: "mcp__pty__run", command: `python3 ${src}/gen${i}.py dot_f${i}` }, () => {}, { sid: A, response: "TIMED OUT after 120s\n" })
  const st = sessionState(A)
  expect(st.lingerCmds.length).toBe(8)
  const all = st.lingerCmds.map((c: any) => c.cmd).join("\n")
  for (let i = 0; i < 11; i++) expect(all).toContain(`dot_f${i}`)
})

test("L10: each broad lingering command has its own base: a file dirty at the first, clean at the second, is new for the second (review PF)", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  writeFileSync(join(src, "b.txt"), "other agent's WIP\n")
  call({ tool: "mcp__pty__run", command: `cd ${src} && ./regen.sh` }, () => {}, { sid: A, response: "TIMED OUT after 120s\n" })
  gitAt(false, "commit", "-qam", "theirs") // b.txt committed by its owner: clean now
  Bun.sleepSync(1200)
  call({ tool: "mcp__pty__run", command: `cd ${src} && ./regen2.sh` }, () => {}, { sid: A, response: "TIMED OUT after 120s\n" })
  expect(sessionState(A).lingerCmds.map((c: any) => c.base)).toEqual([["b.txt"], []])
  Bun.sleepSync(1200)
  writeFileSync(join(src, "b.txt"), "rewritten by our regen2\n")
  expect(stopBody(A) ?? "").toContain("b.txt")
}, 20_000)

test("L11: a broad command's base is its PreToolUse snapshot: a write it makes before its PostToolUse is still new (review PB)", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  const f = join(src, "dot_gen")
  call({ tool: "mcp__pty__run", command: `cd ${src} && ./regen.sh` }, () => {
    writeFileSync(f, "first\n")
    const t = new Date(Date.now() + 2500) // past the call pass's window
    utimesSync(f, t, t)
  }, { sid: A, response: "TIMED OUT after 120s\n" })
  expect(sessionState(A).lingerCmds[0].base).toEqual([])
  Bun.sleepSync(3000)
  writeFileSync(f, "second\n") // the job keeps writing it
  expect(stopBody(A) ?? "").toContain("dot_gen")
}, 20_000)

test("L12: git after shell keywords, and Mack's commit wrappers, are committers (review PA)", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", src)
  call({ tool: "mcp__pty__run", command: "./warmup.sh" }, () => {}, { sid: A })
  for (const [i, cmd] of [
    "if ! git diff --quiet; then git commit -qam x; fi",
    "{ git commit -qam x; }",
    "for i in 1; do git commit -qam x; done",
    "! git commit -qam x",
    "while false; do :; done; until git commit -qam x; do sleep 1; done",
    "chezmoi-commit 'msg'",
    "cmc 'msg'",
  ].entries()) {
    const f = join(src, `k${i}.txt`)
    call({ tool: "mcp__pty__run", command: cmd }, () => {
      writeFileSync(f, "ours\n")
      gitAt(false, "add", f)
      gitAt(false, "commit", "-qm", "ours")
    }, { sid: A })
    expect([cmd, touched(A).includes(f)]).toEqual([cmd, true])
  }
  // Still not a command: a word that merely contains a committer's name.
  call({ tool: "mcp__pty__run", command: "./build.sh --then-git-ish cmc.log" }, () => {
    writeFileSync(join(src, "theirs.txt"), "theirs\n")
    gitAt(false, "add", join(src, "theirs.txt"))
    gitAt(false, "commit", "-qm", "theirs")
  }, { sid: A })
  expect(touched(A)).not.toContain(join(src, "theirs.txt"))
})

test("L13: send_keys lingering is broad when the pty's cwd is unknown or the keys name the source tree (review PC)", () => {
  for (const cwd of [undefined, project]) {
    const A = `test-sid-A-${++n}`
    if (cwd) ptyAt(A, "main", cwd)
    else writeFileSync(ptyCwds, "")
    const r = runHook({
      hook_event_name: "PostToolUse", session_id: A, tool_use_id: `toolu_k_${++n}`, tool_name: "mcp__pty__send_keys",
      tool_input: { pty: "main", keys: ["cd ~/.local/share/chezmoi && ./regen.sh", "Enter"] }, tool_response: "ok", cwd: project,
    })
    expect(r.status).toBe(0)
    expect(sessionState(A).lingerCmds.map((c: any) => c.broad)).toEqual([true])
    const g = join(src, `dot_kgen${n}`)
    writeFileSync(g, "regen\n")
    expect(stopBody(A) ?? "").toContain(`dot_kgen${n}`)
  }
  // Keys that only mention chezmoi, typed in a pty outside the tree: named paths only.
  const B = `test-sid-B-${++n}`
  ptyAt(B, "main", project)
  runHook({
    hook_event_name: "PostToolUse", session_id: B, tool_use_id: `toolu_k_${++n}`, tool_name: "mcp__pty__send_keys",
    tool_input: { pty: "main", keys: ["chezmoi edit ~/.zshrc", "Enter"] }, tool_response: "ok", cwd: project,
  })
  expect(sessionState(B).lingerCmds.map((c: any) => c.broad)).toEqual([false])
})

test("L14: merging lingering commands past the cap keeps every name, even when the texts are long (review PD)", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", project)
  const pad = "x".repeat(15000)
  for (let i = 0; i < 11; i++)
    call({ tool: "mcp__pty__run", command: `python3 - <<'EOF'\n# chezmoi helper for dot_pd${i}\n${pad}\nEOF` }, () => {}, { sid: A, response: "TIMED OUT after 120s\n" })
  const st = sessionState(A)
  expect(st.lingerCmds.length).toBe(8)
  const all = st.lingerCmds.map((c: any) => c.cmd).join("\n")
  for (let i = 0; i < 11; i++) expect(all).toMatch(new RegExp(`dot_pd${i}(?![0-9])`))
  writeFileSync(join(src, "dot_pd3"), "edited by our lingering job\n")
  expect(stopBody(A) ?? "").toContain("dot_pd3")
}, 60_000)

test("L3: a call's live-target attribution needs the target named", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", src)
  call({ tool: "mcp__pty__run", command: "./gen.sh" }, () => writeFileSync(join(home, ".config/tmux/tmux.conf"), "someone's apply\n"), { sid: A })
  expect(sessionState(A).liveTouched ?? []).toEqual([])
  call({ tool: "mcp__pty__run", command: "python3 fix.py ~/.config/tmux/tmux.conf" }, () => writeFileSync(join(home, ".config/tmux/tmux.conf"), "ours\n"), { sid: A })
  expect(sessionState(A).liveTouched).toEqual([join(home, ".config/tmux/tmux.conf")])
})

test("L3b: another agent's commit landing during a call that cannot commit is not ours", () => {
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", src)
  call({ tool: "mcp__pty__run", command: "./warmup.sh" }, () => {}, { sid: A }) // remembers HEAD
  call({ tool: "mcp__pty__run", command: "./build.sh" }, () => {
    writeFileSync(join(src, "b.txt"), "theirs\n")
    gitAt(false, "commit", "-qam", "theirs")
  }, { sid: A })
  expect(touched(A)).not.toContain(join(src, "b.txt"))
  // ...while our own commit (1c) still is.
  call({ tool: "mcp__pty__run", command: "git commit -qam ours" }, () => {
    writeFileSync(join(src, "a.txt"), "ours\n")
    gitAt(false, "commit", "-qam", "ours")
  }, { sid: A })
  expect(touched(A)).toContain(join(src, "a.txt"))
})

test("L4: a claim without a fingerprint (older guard / other port) keeps the mtime test", () => {
  const Y = join(src, "y.txt")
  const A = `test-sid-A-${++n}`
  ptyAt(A, "main", src)
  call({ tool: "mcp__pty__run", command: "./build.sh" }, () => writeFileSync(Y, "B's work\n"), { sid: A })
  const claimPath = (p: string) => join(claims, `${require("node:crypto").createHash("sha256").update(p).digest("hex").slice(0, 32)}.json`)
  writeFileSync(claimPath(Y), JSON.stringify({ path: Y, owner: "codex:B", at: Date.now() }))
  expect(stopBody(A)).toBeNull() // written by name, not since: B's
  bumpLater(Y)
  const r = runHook({ hook_event_name: "Stop", session_id: A, stop_hook_active: false })
  expect(JSON.parse(r.stdout).decision).toBe("block") // moved past the claim: unvouched again
})

// ---------------------------------------------------------------------------
// agent-spawn CHILD mode. The child's pane is %9 in window @9; its parent is
// window @1, pane %1, a Claude session "parent-sid" (registry meta.json).
// ---------------------------------------------------------------------------

const SPAWN_ID = "s-test1234"
const CHILD_ENV = { TMUX_PANE: "%9", AGENT_ROLE: "child", AGENT_SPAWN_ID: SPAWN_ID, AGENT_PARENT_PANE: "%1", AGENT_PARENT_KEY: "a" }

function childWorld(opts: { linked?: boolean; orphan?: boolean; parentAlive?: boolean } = {}) {
  const { linked = true, orphan = false, parentAlive = true } = opts
  mkdirSync(join(root, "spawn", SPAWN_ID), { recursive: true })
  writeFileSync(
    join(root, "spawn", SPAWN_ID, "meta.json"),
    JSON.stringify({
      id: SPAWN_ID,
      parent: { window: "@1", pane: "%1", kind: "claude", harness: "claude", handle: "a", key: "a", session_id: "parent-sid" },
      turns: [{ n: 1, parent_session_id: "parent-sid" }],
    }),
  )
  // The reconcile unsets the raw link when it orphans a child.
  const own = `@9\\t${linked ? "@1" : ""}\\t${orphan ? "a" : ""}\\t${SPAWN_ID}\\t${linked ? "%%1" : ""}`
  const parent = parentAlive ? "printf '@1 %%1\\n'" : "echo 'no such pane' >&2; exit 1"
  const stub = join(root, "tmux-stub")
  writeFileSync(stub, `#!/bin/sh\ncase "$4" in\n  %9) printf '${own}\\n' ;;\n  %1|@1) ${parent} ;;\n  *) exit 1 ;;\nesac\n`)
  execFileSync("chmod", ["755", stub])
}

// A child session whose tool call wrote b.txt by name (an exact claim).
function childWrote(sid: string, env: Record<string, string>) {
  const p = join(src, "b.txt")
  writeFileSync(p, `child work ${sid}\n`)
  const r = runHook(
    { hook_event_name: "PostToolUse", session_id: sid, tool_use_id: `toolu_c_${sid}`, tool_name: "Write", tool_input: { file_path: p, content: "x" }, tool_response: "ok", cwd: project },
    { env },
  )
  expect(r.status).toBe(0)
}

const stopAs = (sid: string, env: Record<string, string>) =>
  runHook({ hook_event_name: "Stop", session_id: sid, stop_hook_active: false }, { env })

const isNormalBlock = (stdout: string) => /^chezmoi-guard: unfinished dotfile work/.test(JSON.parse(stdout).reason)

const mode = (p: string) => statSync(p).mode & 0o777

test("C1: a linked child's Stop never blocks: its paths go to the parent's inbox and to agent-spawn's record", () => {
  childWorld()
  const sid = "child-sid-1"
  childWrote(sid, CHILD_ENV)
  const before = Math.floor(Date.now() / 1000)
  // No block: the indicator's once-per-turn reply capture keeps the real report.
  expect(stopAs(sid, CHILD_ENV).stdout).toBe("")
  // agent-spawn's record of the turn (result/wait append it), private.
  const recFile = join(root, "spawn", SPAWN_ID, "chezmoi-paths.json")
  const rec = JSON.parse(readFileSync(recFile, "utf-8"))
  expect(rec.paths).toEqual([join(src, "b.txt")])
  expect(rec.exact).toEqual([join(src, "b.txt")])
  expect(rec.at).toBeGreaterThanOrEqual(before)
  expect(mode(recFile)).toBe(0o600)
  // The inbox holds it for the parent's owner, private too...
  const box = readdirSync(join(root, "handoff"))
  expect(box.length).toBe(1)
  expect(mode(join(root, "handoff", box[0]))).toBe(0o700)
  const inbox = readdirSync(join(root, "handoff", box[0]))
  expect(inbox.length).toBe(1)
  expect(mode(join(root, "handoff", box[0], inbox[0]))).toBe(0o600)
  // ...a second Stop stays silent too...
  expect(stopAs(sid, CHILD_ENV).stdout).toBe("")
  // ...and the parent's next prompt absorbs it and nags the PARENT to commit.
  const ups = runHook({ hook_event_name: "UserPromptSubmit", session_id: "parent-sid", prompt: "[agent-spawn] finished" })
  const ctx = JSON.parse(ups.stdout).hookSpecificOutput.additionalContext
  expect(ctx).toContain("CHEZMOI-GUARD")
  expect(ctx).toContain("b.txt")
  expect(touched("parent-sid")).toContain(join(src, "b.txt"))
  expect(readdirSync(join(root, "handoff", box[0])).length).toBe(0)
  // A child's prompt gets no commit complaint either.
  expect(runHook({ hook_event_name: "UserPromptSubmit", session_id: sid, prompt: "more" }, { env: CHILD_ENV }).stdout).toBe("")
})

test("C2: parent gone (orphaned, or its pane missing): today's commit demand", () => {
  childWorld({ linked: false, orphan: true })
  childWrote("child-sid-2", CHILD_ENV)
  const r1 = stopAs("child-sid-2", CHILD_ENV)
  expect(isNormalBlock(r1.stdout)).toBe(true)
  childWorld({ parentAlive: false })
  childWrote("child-sid-3", CHILD_ENV)
  expect(isNormalBlock(stopAs("child-sid-3", CHILD_ENV).stdout)).toBe(true)
  expect(existsSync(join(root, "handoff"))).toBe(false)
})

test("C3: AGENT_CHILD_COMMITS=1, or the env alone without a registry record: today's commit demand", () => {
  childWorld()
  const commits = { ...CHILD_ENV, AGENT_CHILD_COMMITS: "1" }
  childWrote("child-sid-4", commits)
  expect(isNormalBlock(stopAs("child-sid-4", commits).stdout)).toBe(true)
  // A project .env claiming to be a child (no tmux pane, unknown spawn id).
  const spoof = { AGENT_ROLE: "child", AGENT_SPAWN_ID: "s-nosuch99" }
  childWrote("child-sid-5", spoof)
  expect(isNormalBlock(stopAs("child-sid-5", spoof).stdout)).toBe(true)
})

test("C4: the inbox write fails: the child is asked (once) to list its paths instead", () => {
  childWorld()
  writeFileSync(join(root, "handoff"), "not a dir\n") // every inbox mkdir fails
  const sid = "child-sid-6"
  childWrote(sid, CHILD_ENV)
  const out = JSON.parse(stopAs(sid, CHILD_ENV).stdout)
  expect(out.decision).toBe("block")
  expect(out.reason).toContain(`agent-spawn subagent (${SPAWN_ID}) of [a]`)
  expect(out.reason).toContain("don't commit or push")
  expect(out.reason).toContain("- b.txt")
  expect(out.reason).not.toContain("CHEZMOI-GUARD")
  expect(stopAs(sid, CHILD_ENV).stdout).toBe("") // asked once
})

test("C5: the env path (no TMUX_PANE) needs the registry's parent pane alive", () => {
  const envOnly = { AGENT_ROLE: "child", AGENT_SPAWN_ID: SPAWN_ID, AGENT_PARENT_KEY: "a" }
  childWorld()
  childWrote("child-sid-7", envOnly)
  expect(stopAs("child-sid-7", envOnly).stdout).toBe("") // child mode: handed over
  childWorld({ parentAlive: false })
  childWrote("child-sid-8", envOnly)
  expect(isNormalBlock(stopAs("child-sid-8", envOnly).stdout)).toBe(true)
})

// ---------------------------------------------------------------------------
// The 2026-12-17 audit: of 14 days of denials, ~36 of 46 managed-write denies
// and 10 of 17 git-hazard denies were false. Each test replays the audit's
// shapes (now allowed) next to the true positives that must stay denied.
// ---------------------------------------------------------------------------

test("A1: an in-place editor's script, $VAR operands and directories are not write targets", () => {
  const tmuxDir = join(home, ".config/tmux")
  writeFileSync(join(home, "notes.txt"), "x\n")
  mkdirSync(join(tmuxDir, "src"), { recursive: true })
  writeFileSync(join(tmuxDir, "src/a.rs"), "x\n")
  const allow = [
    // the script's `\&\&` / `\(` left a lone `\` operand, which resolved to the cwd
    `sed -i '' 's/r.credKind == "password" \\&\\& !keeping/true/' notes.txt`,
    `sed -i '' -E 's/, \\("kids", "[0-9 ]+"\\)//g; s/\\[\\("kids", "[0-9 ]+"\\), /[/g' src/a.rs src/b.rs`,
    `sed -i '' 's/^exit 0$/[ -f $d\\/fail ] \\&\\& exit 1\\nexit 0/' shim.sh; tail -3 shim.sh`,
    // an unresolved $VAR operand
    `D=/tmp/agent-ui/src; sed -i '' -E 's/, \\("kids", "[0-9 ]+"\\)//g' $D/sidebar/tests.rs $D/menu.rs`,
    `sed -i '' "s/ hint=''\\"\\"$/ hint=''/" $M; grep -n "sysdns hint" $M`,
    `perl -pi -e 's/if \\[\\[ \\$args == \\*" -I "\\* \\|\\| x/if [[ \\$args == *-sSI* ]]/' $S/curl`,
    // `~` (awk's match operator) and `..` inside the script were $HOME and its parent
    `sed -i '' 's|pids=.*|pids=$(ps -t "$t" \\| awk '"'"'{n=$2; if (n ~ /^(claude\\|codex)$/) print $1}'"'"')|' /tmp/live.sh`,
    `perl -pi -e '\ns/i=\\$\\(netstat -rn/i=\\$(bg_timeout 5 netstat -rn/;\ns/x ~ y/z/;\n' 20-dhcp.sh`,
    `sed -i '' 's#executable_dir \\.\\. "/wezterm"#executable_dir .. "/kaku"#g' kaku.lua`,
    // a directory is never an in-place target
    "sed -i '' 's/a/b/' ~/.config/tmux",
    "sed -i '' 's/a/b/' .",
    // BSD backup suffix, option arguments
    "sed -i .bak 's/a/b/' notes.txt",
    "awk -i inplace -v n=3 '{ if ($1 ~ /x/) print }' notes.txt",
  ]
  for (const c of allow) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: home })]).toEqual([c, "allow"])
    expect([c, pre("mcp__pty__run", c, { ptyCwd: tmuxDir, cwd: tmuxDir })]).toEqual([c, "allow"])
  }
  const deny = [
    "sed -i '' 's/a/b/' ~/.zshrc",
    "sed -i 's/a/b/' ~/.zshrc", // GNU: no suffix argument
    "sed -i.bak -e 's/a/b/' ~/.zshrc",
    "sed -i '' -e's/a/b/' ~/.zshrc",
    "sed -E -i '' 's/a \\&\\& b/c/' notes.txt ~/.zshrc",
    `sed -i '' 's/a/b/' "$HOME/.zshrc"`,
    "sed -i '' 's/a/b/' $(echo ~/.zshrc)",
    "sed --in-place 's/a/b/' ~/.config/tmux/tmux.conf",
    "perl -pi -e 's/a/b/' ~/.zshrc",
    "perl -pi.bak -e 's/a/b/' ~/.zshrc",
    `ruby -pi -e 'gsub(/a/,"b")' ~/.zshrc`,
    "awk -i inplace '{print}' ~/.zshrc",
    "sed -i '' 's/a/b/' .zshrc", // relative, from $HOME
  ]
  for (const c of deny) expect([c, pre("mcp__pty__run", c, { ptyCwd: home })]).toEqual([c, "deny"])
  expect(pre("mcp__pty__run", "sed -i '' 's/a \\&\\& b/c/' tmux.conf", { ptyCwd: tmuxDir })).toBe("deny")
}, 60_000)

test("A2: a pattern command's quoted argument is not shell code", () => {
  const tmuxDir = join(home, ".config/tmux")
  const allow = [
    // `unlink` / `rm` / `9>` inside a grep pattern
    "grep -n 'SessionEnd\\|unlink\\|remove' $C/dot_local/bin/executable_codex-session-track",
    "grep -n '&9\\|9>\\|exec 9\\|>&3' scripts/executable_agent-refresh.sh",
    `grep -n "^def \\|add_parser\\|'page'\\|unlink\\|remove(" bin/pdfpane-attach | head -120`,
    "grep -n -A12 'solid: (\\|\"|>\"\\|triangle' $F/src/default-marks.typ | head -60",
    "spark email 3 2>&1 | awk '/^  ID: /{show=0} /From: MACK/{show=1} show' | grep -v '^  >\\|linkedin\\|203-814' | head -30",
    "rg -n 'cp |mv |rm ' notes.txt",
    "jq 'select(.n > 1)' x.json",
    // `[[ x =~ re ]]` in `bash -c`: the `~` is not $HOME
    `for v in 0 08; do X=$v bash -c 'T=32; if [[ \${X:-} =~ ^[0-9]{1,4}$ ]]; then T=$((10#$X)); fi; echo "$X=>$T"'; done`,
  ]
  for (const c of allow) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: home })]).toEqual([c, "allow"])
    expect([c, pre("mcp__pty__run", c, { ptyCwd: tmuxDir, cwd: tmuxDir })]).toEqual([c, "allow"])
  }
  const deny = [
    "grep -v 'a\\|b' notes.txt > ~/.zshrc",
    "grep -v 'a\\|b' notes.txt >'" + join(home, ".zshrc") + "'",
    "grep 'x' notes.txt | tee ~/.zshrc",
    "awk '{print $1 > 2}' f > ~/.config/tmux/tmux.conf",
    "grep -l 'x' notes.txt; rm ~/.zshrc",
    "sed 's/a/b/' notes.txt > .zshrc",
    "bash -c 'grep x f; rm ~/.zshrc'",
    "echo 'rm ~/.zshrc' | sh",
  ]
  for (const c of deny) expect([c, pre("mcp__pty__run", c, { ptyCwd: home })]).toEqual([c, "deny"])
}, 60_000)

test("A3: a heredoc body no shell runs is not scanned; one fed to a shell still is", () => {
  const tmuxDir = join(home, ".config/tmux")
  const allow = [
    // a Python script whose strings mention sed / cp / rm / a redirect
    `/usr/bin/python3 -I - <<'PY'\nimport re\nrows = [("deny","find ~/.config -name cua-cred -print0 | parallel -0 rm -rf"),("ask","find ~/.config -name '*.orig' | parallel rm")]\nprint(re.sub(r"sed -i|cp ", "", "echo x > ~/.zshrc"))\nPY`,
    `cat > /tmp/e6.py <<'XEOF'\nimport os\na='''  "echo x > $HOME/.zshrc", 'echo x'''\nassert s.count(a)==1\nXEOF\n/usr/bin/python3 /tmp/e6.py`,
    `cd /tmp; cat >> overview.rs <<'EOF'\n\n// ---- LEFTOVERS, MACHINE, \`/\`\nfn extras(n: usize) -> Content { if a =~ b { rm . } }\nEOF`,
    // unquoted delimiter, nothing in the body expands
    `cat > /tmp/brief.md <<EOF\nGoal: finish step 7. Use cp and rm . and echo x > ~/.zshrc, then \\\`agent-ui overview\\\`.\nEOF`,
    `python3 - <<-'EOF'\n\tprint("rm ~/.zshrc")\n\tEOF`,
    `git commit -q -F - <<'EOF'\nfix: rm ~/.zshrc was wrong; cp . too\nEOF`,
  ]
  for (const c of allow) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: home })]).toEqual([c, "allow"])
    expect([c, pre("mcp__pty__run", c, { ptyCwd: tmuxDir, cwd: tmuxDir })]).toEqual([c, "allow"])
  }
  const deny = [
    "bash <<'EOF'\nrm ~/.zshrc\nEOF",
    "bash <<EOF\necho x > ~/.zshrc\nEOF",
    "sh -s <<EOF\necho x > ~/.zshrc\nEOF",
    "zsh <<-EOF\n\tcp /tmp/x ~/.zshrc\n\tEOF",
    "/bin/bash -s arg <<'EOF'\nsed -i '' s/a/b/ ~/.zshrc\nEOF",
    "cat <<'EOF' | bash\nrm ~/.zshrc\nEOF",
    "cat <<EOF > /tmp/x\n$(rm ~/.zshrc)\nEOF", // an unquoted body that expands
    "cat > ~/.zshrc <<'EOF'\nhello\nEOF", // the header's own redirect
    "python3 - <<'EOF'\nprint(1)\nEOF\nrm ~/.zshrc", // after the body
    `bash -c "$(cat <<'EOF'\nrm ~/.zshrc\nEOF\n)"`,
  ]
  for (const c of deny) expect([c, pre("mcp__pty__run", c, { ptyCwd: home })]).toEqual([c, "deny"])
}, 60_000)

test("A4: a copy into a directory writes <dir>/<name>, not the directory", () => {
  const tmuxDir = join(home, ".config/tmux")
  const allow = [
    "cp /tmp/x/proxy.go .",
    "cp /tmp/x/MT1_graded.pdf /tmp/x/MT1_graded.txt .",
    "cp ../kaku-live/fonttest.py .",
    "rsync -a --exclude .git /tmp/x/cuagrant /tmp/x/proxy .",
    "ln -sf /tmp/x/tool.sh .",
    "cp /tmp/a.txt ~/.config/tmux/",
  ]
  for (const c of allow) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: home })]).toEqual([c, "allow"])
    expect([c, pre("mcp__pty__run", c, { ptyCwd: tmuxDir, cwd: tmuxDir })]).toEqual([c, "allow"])
  }
  for (const c of [
    "cp /tmp/x/tmux.conf .",
    'cp "$f" .', // the name can't be read: the directory stays the target
    "cp /tmp/x/*.conf .",
    "cp -R /tmp/new/ .", // a trailing slash copies the CONTENTS in
    "rsync -a /tmp/new/ ./",
  ])
    expect([c, pre("mcp__pty__run", c, { ptyCwd: tmuxDir, cwd: tmuxDir })]).toEqual([c, "deny"])
  for (const c of [
    "cp /tmp/x/tmux.conf ~/.config/tmux/",
    "cp /tmp/x/tmux.conf ~/.config/tmux",
    "cp $S/tmux.conf ~/.config/tmux/tmux.conf",
    "cp /tmp/x/.zshrc ~",
    "cp -R /tmp/x/tmux ~/.config", // ~/.config/tmux holds a managed file
    "rm -r ~/.config/tmux",
    "rm -r ~/.config",
    "mv /tmp/x/tmux.conf ~/.config/tmux",
    "echo x > ~/.config/tmux/tmux.conf",
    "echo x | tee ~/.zshrc",
  ])
    expect([c, pre("mcp__pty__run", c, { ptyCwd: project })]).toEqual([c, "deny"])
}, 60_000)

test("A5: `cd $VAR` is followed when the command assigns VAR one literal path", () => {
  const scratch = join(elsewhere, "ws")
  mkdirSync(scratch)
  // was: unfollowable cd -> every directory seen, incl. the session cwd ($HOME)
  expect(pre("mcp__pty__run", `S=${elsewhere}; cd $S; echo x > .zshrc`, { ptyCwd: home, cwd: home })).toBe("allow")
  expect(pre("mcp__pty__run", `B=${scratch}\ncd "$B"\necho x > .zshrc; cp ../a .`, { ptyCwd: home, cwd: home })).toBe("allow")
  mkdirSync(join(elsewhere, "sub"))
  expect(pre("mcp__pty__run", `export S=${elsewhere} && cd \${S}/sub && rm tmux.conf`, { ptyCwd: join(home, ".config/tmux"), cwd: home })).toBe("allow")
  // a directory that doesn't exist yet, but the command made it
  expect(pre("mcp__pty__run", `S=${elsewhere}/new-zz; rm -rf $S; mkdir -p $S && cd $S && echo x > .zshrc`, { ptyCwd: home, cwd: home })).toBe("allow")
  // assigned in the same && chain the cd is in
  expect(pre("mcp__pty__run", `true && S=${elsewhere} && cd $S && echo x > .zshrc`, { ptyCwd: home, cwd: home })).toBe("allow")
  for (const c of [
    `S=${home}; cd $S; echo x > .zshrc`, // the literal IS the managed directory
    `S=${elsewhere}; S=${home}; cd $S; echo x > .zshrc`, // set twice
    `S=${elsewhere} true; cd $S; echo x > .zshrc`, // a prefix assignment sets nothing
    `if true; then S=${elsewhere}; fi; cd $S; echo x > .zshrc`,
    `(S=${elsewhere}); cd $S; echo x > .zshrc`,
    `for S in ${elsewhere} ${home}; do cd $S; echo x > .zshrc; done`,
    `cd $S; S=${elsewhere}; echo x > .zshrc`, // assigned after the cd
    `S=${elsewhere}/$X; cd $S; echo x > .zshrc`,
    `echo 'S=${elsewhere}'; cd $S; echo x > .zshrc`,
    // review round 1 (H7): an assignment that may not have run, or isn't the only one
    `false && S=${elsewhere}; cd "$S"; echo x > .zshrc`,
    `true || S=${elsewhere}; cd "$S"; echo x > .zshrc`,
    `S=${elsewhere}; S=${home} cd $S; echo x > .zshrc`, // a prefix assignment is a second one
    `S=${elsewhere}; eval "S=${home}"; cd $S; echo x > .zshrc`,
    `S=${elsewhere}; source ./env.sh; cd $S; echo x > .zshrc`,
    `S=${elsewhere}; . ./env.sh; cd $S; echo x > .zshrc`,
    `S=${elsewhere}; f() { cd $S; }; echo x > .zshrc`, // a cd in a function body nobody calls
    `S=${elsewhere}; cd $S/nope-zz && true; echo x > .zshrc`, // the cd fails: the shell stays
  ])
    expect([c, pre("mcp__pty__run", c, { ptyCwd: home, cwd: home })]).toEqual([c, "deny"])
}, 60_000)

test("B1: unstaging named paths is allowed in the source repo; everything else about reset / restore is not", () => {
  const allow = [
    "git restore --staged a.txt",
    "git restore --staged -- a.txt b.txt",
    "git restore -S -q dot_config/tmux/x.rs",
    "git restore --quiet --staged a.txt 2>&1",
    "clear; git restore --staged src/overview/grid.rs; git status --short | head -8", // audit
    "git reset -q HEAD -- overview/capture.rs overview/shelf.rs; git status --short . | head", // audit
    "git reset HEAD -- a.txt",
    "git reset -- a.txt b.txt",
    "git reset -q -- a.txt",
    "git reset --quiet HEAD -- sub/dir/ 2>/dev/null",
    "(git reset -q -- a.txt)",
    "git reset -- ../a.txt",
  ]
  for (const c of allow) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "allow"])
    expect([c, pre("Bash", `cd ${src} && ${c}`)]).toEqual([c, "allow"])
    expect([c, pre("Bash", c.replace(/git /g, `git -C ${src} `))]).toEqual([c, "allow"])
  }
  expect(pre("Bash", "chezmoi git -- restore --staged a.txt")).toBe("allow")
  const deny = [
    "git restore a.txt",
    "git restore .",
    "git restore --staged",
    "git restore --staged .",
    "git restore --staged ./",
    "git restore --staged sub/..",
    "git restore --staged --worktree a.txt",
    "git restore -SW a.txt",
    "git restore --staged -p a.txt",
    "git restore --source=HEAD~1 --staged a.txt",
    "git restore --staged '*.txt'",
    "git restore --staged :/",
    "git restore --staged $F",
    "git restore --staged a.txt --worktree",
    "git reset",
    "git reset -q",
    "git reset HEAD",
    "git reset HEAD a.txt", // no `--`: `git reset <word>` may be a commit
    "git reset a.txt",
    "git reset HEAD~1 -- a.txt",
    "git reset main -- a.txt",
    "git reset --hard",
    "git reset --hard -- a.txt",
    "git reset --soft HEAD -- a.txt",
    "git reset -p -- a.txt",
    "git reset -- .",
    "git reset -- ..",
    "git reset -- *.txt",
    "git reset --",
    "git reset -- a.txt && git reset --hard",
    "git restore --staged a.txt; git stash",
    "git restore --staged a.txt; git checkout -- a.txt",
    "git checkout -- a.txt",
    "git checkout HEAD -- src/insight/board.rs", // audit: stays denied
    "git clean -fd",
    "git stash push -q -- a.txt", // audit: stays denied
    "git push --force",
    "git rm -rq dot_config/aerospace", // audit: stays denied
  ]
  for (const c of deny) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "deny"])
    expect([c, pre("Bash", `cd ${src} && ${c}`)]).toEqual([c, "deny"])
  }
  expect(pre("Bash", "chezmoi git -- restore a.txt")).toBe("deny")
  expect(pre("Bash", `git -C ${src} reset --hard`)).toBe("deny")
}, 60_000)

test("B2: `git worktree remove` of a scratch worktree under /tmp is allowed in the source repo", () => {
  const allow = [
    `git -C ${src} worktree list; git -C ${src} worktree remove --force /private/tmp/claude-501/s/1/scratchpad/wt 2>&1; git -C ${src} worktree list`, // audit
    `cd ${src} && git worktree remove --force /private/tmp/claude-501/s/1/scratchpad/wt && git worktree prune`, // audit
    `cd ${src} && W=/private/tmp/claude-501/s/2/scratchpad/headwt && rm -rf $W && git worktree add -f --detach $W HEAD >/dev/null 2>&1 && cd $W/dot_config/tmux/tests && ls; cd ${src} && git worktree remove --force $W; git worktree list | wc -l`, // audit
    `cd ${src} && true && W=/tmp/cg/wt && git worktree remove --force $W`, // assigned in the same && chain
    `cd ${src} && git worktree remove /tmp/cg-wt`,
    `cd ${src} && git worktree remove -f /tmp/cg-wt --force`,
    `W=/tmp/cg/wt; git -C ${src} worktree remove \${W}`,
  ]
  for (const c of allow) expect([c, pre("Bash", c)]).toEqual([c, "allow"])
  const deny = [
    "git worktree remove --force ../wt",
    "git worktree remove wt",
    `git worktree remove ${join(home, "wt")}`,
    "git worktree remove /tmp/../Users/x/wt",
    `git worktree remove /tmp/..${src}`,
    "git worktree remove --force $W",
    "git worktree remove /tmp/a /tmp/b",
    "git worktree remove --force",
    "git worktree remove /tmp",
    `W=/tmp/a; W=${join(home, "wt")}; git worktree remove $W`,
    `W=${join(home, "wt")}; git worktree remove $W`,
    "git worktree remove /tmp/cg-wt; git stash",
    "git worktree remove /tmp/cg-wt && git reset --hard",
    "git worktree remove '/tmp/a b'",
    // review round 1 (H8): only an assignment BEFORE the command counts
    "git worktree remove --force $W; W=/tmp/wt",
    "false && W=/tmp/wt; git worktree remove --force $W",
    'W=/tmp/wt; eval "W=$HOME/wt"; git worktree remove --force $W',
  ]
  for (const c of deny) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "deny"])
    expect([c, pre("Bash", `cd ${src} && ${c}`)]).toEqual([c, "deny"])
  }
  // assigned in an `&&` chain that may have stopped short, used after it
  expect(pre("Bash", `cd ${src} && true && W=/tmp/cg/wt; git worktree remove --force $W`)).toBe("deny")
  expect(pre("Bash", `cd ${src}/nope-zz && W=/tmp/cg/wt; cd ${src}; git worktree remove --force $W`)).toBe("deny")
}, 60_000)

test("B3: hazards in another repo reached by `cd $VAR` / `git init r && cd r` are not this guard's business", () => {
  const verify = join(elsewhere, "verify")
  mkdirSync(verify, { recursive: true })
  const allow = [
    // audit: a scratch copy of another project
    `V=${verify}; M=~/code/proj; cd $V && git checkout -q -- . && for f in a b; do cp $M/$f $V/$f; done && M=$M V=$V python3 - <<'EOF'\nimport os\nEOF`,
    `cd ${project} && V=${verify}; (cd $V && git status --short); git add a && git commit -q -F - <<'EOF'\nmsg: git reset --hard was wrong\nEOF\ngit log --oneline -1; cd $V && git checkout -q -- . && git clean -qfd && git checkout -q --detach main`,
    // audit: a throwaway repo made by the command itself
    `S=${join(elsewhere, "gitA")}; rm -rf $S; mkdir -p $S && cd $S && git init -q -b main r && cd r && git config user.name t && git stash; git reset -q --hard; git clean -fdq; git checkout -q -- f.txt`,
    // audit: a worktree of another repo
    `W=${join(elsewhere, "wt")}; git worktree add -q $W HEAD~1 && (cd $W && bun test 2>&1 | grep -n FAIL); git worktree remove --force $W; git worktree prune`,
    `mkdir -p sources && cd sources && git stash`,
  ]
  for (const c of allow) {
    expect([c, pre("mcp__pty__run", c, { ptyCwd: project })]).toEqual([c, "allow"])
    expect([c, pre("Bash", c)]).toEqual([c, "allow"])
  }
  const deny = [
    `V=${src}; cd $V && git checkout -q -- .`,
    `V=${src}; cd "$V/sub" && git stash`,
    `V=${verify} true; cd $V && git stash`, // a prefix assignment: V is still unknown
    `V=${verify}; V=${src}; cd $V && git stash`,
    `V=$(pwd); cd $V && git stash`,
    `cd $V && git stash; V=${verify}`,
    `cd r && git stash`, // a bare name nothing here creates: a zoxide query
    `echo "git init r"; cd r && git stash`,
    // review round 1 (H7)
    `false && V=${verify}; cd "$V"; git reset --hard`,
    `V=${verify}; V=${src} cd $V; git reset --hard`,
    `V=${verify}; eval "V=${src}"; cd $V && git reset --hard`,
    `V=${verify}; source ./env.sh; cd $V && git reset --hard`,
    `V=${verify}; f() { cd $V; }; git reset --hard`,
  ]
  for (const c of deny) expect([c, pre("mcp__pty__run", c, { ptyCwd: project })]).toEqual([c, "deny"])
  // … and the source repo reached the same ways is still protected
  expect(pre("mcp__pty__run", `mkdir -p sub && cd sub && git stash`, { ptyCwd: src })).toBe("deny")
  expect(pre("mcp__pty__run", `S=${src}; mkdir -p $S && cd $S && git reset --hard`, { ptyCwd: project })).toBe("deny")
}, 60_000)

// ---------------------------------------------------------------------------
// Review round 1 of the 2026-12-17 change: every shape below was denied
// before it and allowed by its first version, and writes a managed file.
// ---------------------------------------------------------------------------

test("A6: a heredoc body is skipped only for an allowlisted owner, with nothing on its line that runs it", () => {
  const deny = [
    // H1: piped to a shell the old list didn't know
    ...["/bin/bash", "/bin/sh", "/bin/zsh", "/usr/bin/env bash", "sudo -u me bash", "command bash", "exec bash", "time bash", "nice bash", '"$SHELL"', "\\bash", "parallel", "bash", "tee /tmp/log | sh"].map(
      (sh) => `cat <<'EOF' | ${sh}\nrm ~/.zshrc\nEOF`,
    ),
    // H2: the owner is a shell the old test missed
    ...["bash 2>&1 <<'EOF'", "$SHELL -s <<EOF", '"$SHELL" <<EOF', "{ bash; } <<EOF", "(bash) <<EOF", "f() { bash; }; f <<EOF", "env bash <<EOF", "nohup zsh <<'EOF'", "mytool <<'EOF'"].map(
      (h) => `${h}\nrm ~/.zshrc\nEOF`,
    ),
    // the file it writes is run
    "cat <<'EOF' > /tmp/s.sh && bash /tmp/s.sh\nrm ~/.zshrc\nEOF",
    "cat > /tmp/fix.sh <<'EOF'\nsed -i '' 's/a/b/' ~/.zshrc\nEOF\nbash /tmp/fix.sh",
    "cat > /tmp/fix <<'EOF'\nrm ~/.zshrc\nEOF\nchmod +x /tmp/fix; /tmp/fix",
    'F=/tmp/fix; cat > "$F" <<\'EOF\'\nrm ~/.zshrc\nEOF\nsh "$F"',
    "bash -c $(cat <<'EOF'\nrm ~/.zshrc\nEOF\n)",
    // H3: the whole delimiter word is the delimiter
    ...["END-PY", "E-O-F", "END.PY", "EOF!", "EOF+"].map((d) => `python3 - <<${d}\nprint(1)\n${d}\necho x > ~/.zshrc`),
    'cat > /tmp/x <<E"O"F\nb\nEOF\nrm ~/.zshrc',
    "cat > /tmp/x <<\\EOF\nb\nEOF\nrm ~/.zshrc",
    // no terminator line: nothing after the header is taken for data
    "cat > /tmp/x <<EOF\nb\nEOF # c\nrm ~/.zshrc",
    "python3 - <<'PY'\nprint(1)\nrm ~/.zshrc",
  ]
  for (const c of deny) expect([c, pre("mcp__pty__run", c, { ptyCwd: project })]).toEqual([c, "deny"])
  const allow = [
    "python3 - <<'PY'\nprint('rm ~/.zshrc')\nPY",
    "python3 - <<END-PY\nprint('rm ~/.zshrc')\nEND-PY\necho done",
    "/usr/bin/python3 -I - <<'PY' > /tmp/out.txt 2>&1\nprint('echo x > ~/.zshrc')\nPY",
    "cat > /tmp/e6.py <<'XEOF'\ns = 'echo x > ~/.zshrc'\nXEOF\npython3 /tmp/e6.py",
    "cat > /tmp/brief.md <<EOF\nuse cp a ~/.zshrc\nEOF\nwc -l /tmp/brief.md",
    "for f in a b; do python3 - <<'PY'\nprint('rm ~/.zshrc')\nPY\ndone",
    "git commit -q -F - <<'EOF'\nfix: rm ~/.zshrc was wrong\nEOF",
    "gh pr comment 3 --body-file - <<'EOF'\nran `cp x ~/.zshrc` by hand\nEOF",
    "M=1 V=2 node - <<'JS'\nconsole.log('rm ~/.zshrc')\nJS",
  ]
  for (const c of allow) expect([c, pre("mcp__pty__run", c, { ptyCwd: project })]).toEqual([c, "allow"])
  // H3 also hid git hazards (before the change too): `E-O-F` was read as `E`,
  // never found, and everything after the header was the body.
  for (const c of ["cat <<E-O-F\nx\nE-O-F\ngit reset --hard", "cat <<'END.TXT' > /tmp/x\nx\nEND.TXT\ngit stash"])
    expect([c, pre("mcp__pty__run", c, { ptyCwd: src })]).toEqual([c, "deny"])
  expect(pre("mcp__pty__run", "git commit -q -F - <<E-O-F\ngit reset --hard was wrong\nE-O-F", { ptyCwd: src })).toBe("allow")
}, 60_000)

test("A7: what a pattern command's argument or script can still write", () => {
  const tmuxDir = join(home, ".config/tmux")
  writeFileSync(join(tmuxDir, "local.conf"), "x\n")
  const z = join(home, ".zshrc")
  const deny: [string, string][] = [
    // H4: `$( )` / backticks inside "…" are shell code
    [project, 'grep "$(cp /tmp/x ~/.zshrc)" f'],
    [project, 'sed "s/a/$(rm ~/.zshrc)/" f'],
    [project, 'grep "$(cat /tmp/p | tee ~/.zshrc)" f'],
    [project, 'sed -n "/`rm ~/.zshrc`/p" f'],
    [project, 'jq ".a = \\"$(cp /tmp/x ~/.zshrc)\\"" f'],
    [project, 'awk "BEGIN{print \\"$(date > ~/.zshrc)\\"}"'],
    // H9: the script's own writes
    [project, `awk '{print > "${z}"}' notes.txt`],
    [project, `awk '{print >> "${z}"}' f`],
    [project, `perl -e 'open(F,">${z}");print F "x"'`],
    [project, `sed -n 'w ${z}' f`],
    [project, `sed -i '' -e 's/a/b/w ${z}' /tmp/f`],
    // H6: an in-place editor whose files aren't named one by one
    [tmuxDir, "find . -name '*.conf' -exec sed -i '' 's/a/b/' {} \\;"],
    [tmuxDir, "find . -name '*.conf' -exec sed -i '' 's/a/b/' {} +"],
    [home, "find . -maxdepth 1 -name '.z*' -exec sed -i '' 's/a/b/' {} \\;"],
    [project, "find ~/.config/tmux -name tmux.conf -exec perl -pi -e 's/a/b/' {} +"],
    [tmuxDir, "find . -name '*.conf' -exec rm {} \\;"],
    [project, "grep -rl foo ~/.config/tmux | xargs sed -i '' 's/foo/bar/g'"],
    [project, "sed -i '' 's/a/b/' ~/.config/tmux/*.conf"],
    [project, "sed -i '' 's/a/b/' ~/.z*"],
    [project, "sed -i '' 's/a/b/' ~/.{zshrc,zprofile}"],
    [tmuxDir, "sed -i '' 's/a/b/' *"],
    [tmuxDir, "sed -i '' 's/a/b/' ./*.conf"],
    [tmuxDir, "sed -i '' 's/a/b/' tmux.con?"],
    [tmuxDir, "sed -i '' 's/a/b/' {tmux,local}.conf"],
    [tmuxDir, "perl -pi -e 's/a/b/' *.conf"],
    [project, "cd ~/.config/tmux && sed -i '' 's/x/y/' *.conf"],
    // the file before -e, and quoting this can't parse
    [tmuxDir, "sed -i '' tmux.conf -e 's/a/b/'"],
    [tmuxDir, "sed -i tmux.conf -e 's/a/b/'"],
    [tmuxDir, "sed -i '' 's/a'b/' tmux.conf"],
    [tmuxDir, `sed -i '' "s/a/b/ tmux.conf`],
  ]
  for (const [cwd, c] of deny) expect([c, pre("mcp__pty__run", c, { ptyCwd: cwd })]).toEqual([c, "deny"])
  const allow: [string, string][] = [
    [project, "grep '> ~/.zshrc' f"], // grep can't write
    [project, "grep -n 'cp \\|rm ' ~/.zshrc"],
    [project, "jq '.a > 1' ~/.zshrc"],
    [project, `awk '$1 > 3 {print}' ~/.zshrc`],
    [project, `awk '{print > "/tmp/out.txt"}' ~/.zshrc`],
    [project, "sed -n 'w /tmp/out.txt' ~/.zshrc"],
    [tmuxDir, "sed -i '' 's/a/b/' *.txt"],
    [tmuxDir, "sed -i '' 's/a/b/' local.conf"],
    [tmuxDir, "sed -i '' 's/a/b/' loc*.conf"],
    [home, "sed -i '' 's/a/b/' notes*.txt"],
    [project, "find /tmp/zz -name '*.conf' -exec sed -i '' 's/a/b/' {} +"],
    [tmuxDir, "sed -i '' 's/a/b/' \\"],
  ]
  for (const [cwd, c] of allow) expect([c, pre("mcp__pty__run", c, { ptyCwd: cwd })]).toEqual([c, "allow"])
}, 60_000)

test("A8: a command's operands are its shell words: no redirection, no comment, no host:file name", () => {
  // Allowed before the change too: the redirection / comment word was taken
  // for cp's last operand.
  const deny = [
    "cp /tmp/x ~/.zshrc 2>/dev/null",
    "cp /tmp/x ~/.zshrc 2>&1",
    "cp /tmp/x ~/.zshrc # install",
    "cp /tmp/x ~/.zshrc >/dev/null 2>&1 || true",
    "ln -sf /tmp/x ~/.zshrc 2>/dev/null",
    "install -m 644 /tmp/x ~/.zshrc 2> /tmp/err",
    "rsync -a /tmp/t/ ~/.config/tmux/ >/dev/null",
    "cp /tmp/x/tmux.conf ~/.config/tmux/ 2>/dev/null",
    "cp /tmp/x/tmux.conf ~/.config/tmux/ # update it",
    "mv /tmp/x ~/.zshrc 2>/dev/null",
    "rm -f ~/.zshrc 2>/dev/null",
    // H5: what `host:file` is called here isn't in the text
    "rsync -a host:tmux.conf ~/.config/tmux/",
    "rsync -a -e ssh host:tmux.conf ~/.config/tmux/",
    "scp host:f ~/.config/tmux/ ; cp host:f ~/.config/tmux/",
  ]
  for (const c of deny) expect([c, pre("mcp__pty__run", c, { ptyCwd: project })]).toEqual([c, "deny"])
  const allow = [
    "cp /tmp/a /tmp/b ~/.config/tmux/ 2>/dev/null",
    "cp /tmp/x/notes2.txt ~ # not managed",
    "cp ~/.zshrc /tmp/zshrc.bak 2>/dev/null",
    "rsync -a /tmp/src ~/.config/tmux >/dev/null 2>&1",
    "rm -f /tmp/x 2>/dev/null # ~/.zshrc stays",
  ]
  for (const c of allow) expect([c, pre("mcp__pty__run", c, { ptyCwd: project })]).toEqual([c, "allow"])
}, 60_000)

test("A9: huge and hostile input neither overflows the stack nor fails open", () => {
  // R1: 40k redirections used to recurse once each (RangeError -> the hook exits 0 = allow).
  expect(pre("mcp__pty__run", "sed -i '' 's/a/b/' " + "2>&1 ".repeat(40000) + "~/.zshrc", { ptyCwd: project })).toBe("deny")
  expect(pre("mcp__pty__run", "cp /tmp/x " + ">/dev/null ".repeat(40000) + "~/.zshrc", { ptyCwd: project })).toBe("deny")
  // R2: these took 18–30 s (quadratic regex work); the limit is the test's.
  const rep = (x: string) => x.repeat(Math.ceil(200_000 / x.length)).slice(0, 200_000)
  const t0 = Date.now()
  expect(pre("mcp__pty__run", "mkdir " + rep("a mkdir ") + " /x/; rm ~/.zshrc", { ptyCwd: project })).toBe("deny")
  expect(pre("mcp__pty__run", rep("V=/tmp/x; ") + "cd $V && git reset --hard", { ptyCwd: src })).toBe("deny")
  expect(pre("mcp__pty__run", "V=/tmp; " + rep("cd $V; ") + "rm ~/.zshrc", { ptyCwd: project })).toBe("deny")
  expect(Date.now() - t0).toBeLessThan(8000)
}, 60_000)

test("A10: a heredoc written to a file or captured in a substitution is skipped only when nothing can run it", () => {
  const deny = (c: string, ptyCwd = project) => expect([c, pre("mcp__pty__run", c, { ptyCwd })]).toEqual([c, "deny"])
  const allow = (c: string, ptyCwd = project) => expect([c, pre("mcp__pty__run", c, { ptyCwd })]).toEqual([c, "allow"])
  // N1: inside `$( … )` / backticks the body is never data.
  deny("script=$(cat <<'EOF'\nrm ~/.zshrc\nEOF\n)\nbash -c \"$script\"")
  deny("script=$(cat <<'EOF'\nrm ~/.zshrc\nEOF\n); eval \"$script\"")
  deny("script=\"$(cat <<'EOF'\necho x >> ~/.zshrc\nEOF\n)\"\nsh -c \"$script\"")
  deny("S=`cat <<'EOF'\nrm ~/.zshrc\nEOF\n`; eval \"$S\"")
  // N2–N4: a body written to a file, then anything that could run a file.
  const body = "<<'EOF'\nrm ~/.zshrc\nEOF\n"
  deny(`F=/tmp/s.sh; cat > \${F} ${body}bash $F`)
  deny(`cat > ./s.sh ${body}bash s.sh`)
  deny(`cat > /tmp/dir/s.sh ${body}cd /tmp/dir && ./s.sh`)
  deny(`cat > ~/bin/x ${body}$HOME/bin/x`)
  deny(`cd /tmp && cat > s.sh ${body}sh ./s*`)
  deny(`cd /tmp && cat > s.sh ${body}for f in *.sh; do bash "$f"; done`)
  deny(`tee /tmp/s.sh ${body}bash /tmp/s.sh`)
  deny(`tee /tmp/s.sh > /dev/null ${body}bash /tmp/s.sh`)
  deny(`cat > /tmp/env.conf ${body}source /tmp/env.conf`)
  deny(`cat > /tmp/x.txt ${body}bash < /tmp/x.txt`)
  deny(`cat > /tmp/x.py ${body}bash /tmp/x.py`)
  deny(`cat > /tmp/x.json ${body}sh /tmp/x.json`)
  deny(`cat > /tmp/s.sh ${body}chmod +x /tmp/s.sh`)
  deny("cat > /tmp/Makefile <<'EOF'\nall:\n\trm ~/.zshrc\nEOF\nmake -C /tmp")
  // … and notes nobody runs stay data.
  const notes = "cat > /tmp/notes.md <<'EOF'\nnever rm ~/.zshrc by hand\nEOF\n"
  allow(notes)
  allow(notes + "git status")
  allow(notes + "ls")
  allow(notes + "wc -l /tmp/notes.md")
  allow("cat > /tmp/e10.py <<'EOF'\ns = 'echo x > ~/.zshrc'\nEOF\npython3 /tmp/e10.py")
  allow("cat > /tmp/e10.py <<'EOF'\ns = 'echo x > ~/.zshrc'\nEOF\n/usr/bin/python3 /tmp/e10.py")
  // A heredoc that writes no file keeps the owner rule, whatever follows.
  allow("python3 - <<'EOF'\nprint('rm ~/.zshrc')\nEOF\nbash -c 'echo done'")
  // N5: a perl / ruby heredoc script's own write is still read.
  deny(`perl <<'EOF'\nopen(F, ">${home}/.zshrc"); print F "x";\nEOF`)
}, 60_000)

test("A11: `V=$V…` self-assignment, prefix assignments before eval, and wild globs", () => {
  const run = (c: string, ptyCwd: string) => pre("mcp__pty__run", c, { ptyCwd })
  // N6: only `V=$V` exactly leaves V what it was.
  for (const re of ["V=$V-2", "V=$V.bak", 'V="$V"-x', "V=$V:x", "V=${V}_x"])
    expect([re, run(`V=/tmp; ${re}; cd $V; git reset --hard`, src)]).toEqual([re, "deny"])
  expect(run("V=/tmp; V=$V true; cd $V && git reset --hard", src)).toBe("allow")
  // N7: eval / source / `.` behind a prefix assignment may set anything.
  expect(run(`V=/tmp; V=$V eval 'V=${src}'; cd $V && git reset --hard`, src)).toBe("deny")
  expect(run("V=/tmp; V=$V . ./x; cd $V && git reset --hard", src)).toBe("deny")
  expect(run("V=/tmp; A=1 B=2 source ./x; cd $V && git reset --hard", src)).toBe("deny")
  // PERF: a pattern too wild to compile matches its whole directory, at once.
  const tmuxDir = join(home, ".config/tmux")
  const t0 = Date.now()
  expect(run("sed -i '' s/a/b/ " + "{*,*}".repeat(20) + "zz", tmuxDir)).toBe("deny")
  expect(run("sed -i '' s/a/b/ " + "*a".repeat(200), tmuxDir)).toBe("deny")
  expect(run("sed -i '' s/a/b/ " + "*a".repeat(200), elsewhere)).toBe("allow")
  expect(run("sed -i '' s/a/b/ ***.conf", tmuxDir)).toBe("deny")
  expect(Date.now() - t0).toBeLessThan(4000)
}, 60_000)
