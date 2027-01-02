#!/usr/bin/env bun
// PreToolUse hook: give mcp__pty__run the per-command read-only treatment
// Claude Code gives the native Bash tool, in plan mode AND auto mode.
//
// WHY THIS EXISTS
// Bash computes read-only-ness PER COMMAND (`ls` yes, `rm -rf` no). An MCP
// tool can't: its isReadOnly() is the static `annotations.readOnlyHint`,
// which ignores the input. With Bash deny-listed and mcp__pty__run as its
// replacement, that cost two things:
//   • plan mode had no shell at all, not even `ls`;
//   • auto mode sent EVERY command — `ls`, `dig`, `git status` — to the
//     classifier, which native Bash skips for read-only commands. The
//     classifier then blocked plain reads as "scouting" for an earlier
//     denied action (2026-09-23, mack.link session: `ls <file>` and `dig`
//     denied as [Production Deploy]).
// This hook restores the per-command half: it classifies the command and
// returns `allow` for read-only ones, which resolves before the classifier.
//
// It only ever WIDENS and never narrows:
//   • plan/auto + read-only cmd → allow
//   • anything else             → silent passthrough, so plan mode's
//                                 "Cannot call <tool>" gate or the auto-mode
//                                 classifier still judges it.
// Classification failure of any kind falls through, so the failure mode is
// "the classifier looks at it", never "a write ran unreviewed".
//
// HOW IT DECIDES
//   1. extractSubstitutions takes out what `$(…)` and backticks run (each is a
//      command line of its own), splitSegments cuts the rest at ; & | && ||.
//   2. shellWords reads the words of each part as zsh does, and marks in them
//      what only the shell will fill in.
//   3. segmentIsReadOnly looks at the program, its arguments and, for git, gh
//      and the like, the subcommand.
// Every part must pass, and what isn't modeled does not.
//
// Auto mode adds one gate plan mode doesn't need (isSensitive): a command that
// touches credentials or personal data stores, or that could open one of the
// closed files without naming it (closed-files.ts), falls through to the
// classifier even when it's read-only, because reading a secret is the risk
// there, not writing.
//
// One deliberate exception to "read-only": a short list of reMarkable
// commands Mack approved for auto mode on 2026-12-09 (see REMARKABLE_AUTO).
// They write only their own outputs or put a PDF on his tablet. They are
// auto-mode-only: plan mode and isReadOnlyCommand (which chezmoi-guard also
// uses to skip write attribution) never accept them.
//
// The read_pty / list_ptys / spawn_pty / send_keys / kill_pty tools need no
// hook: they carry honest readOnlyHint annotations in the server itself.

import { asOnDisk, opensClosedFile } from "./closed-files.ts";

interface HookInput {
  permission_mode?: string;
  tool_name?: string;
  tool_input?: { command?: string };
}

// Mack's home folder, also as the value of `~` and `$HOME`.
const HOME = process.env.HOME ?? "/Users/mackhaymond";

// ── read-only command vocabulary ──────────────────────────────────────────
// Heads that cannot mutate anything on their own. Mirrors Claude Code's own
// read-only sets (src/utils/shell/readOnlyCommandValidation.ts), plus the
// obvious inspection tools. Heads whose flags can write or execute are
// narrowed per-head in REFUSED_ARGS and segmentIsReadOnly.
const READ_ONLY_HEADS = new Set([
  // search
  "find", "grep", "rg", "locate", "which", "whereis", "type",
  // read / slice / transform on stdout
  "cat", "bat", "head", "tail", "wc", "stat", "file", "strings", "jq", "yq",
  "awk", "cut", "sort", "uniq", "tr", "column", "fold", "nl", "rev",
  "diff", "cmp", "comm", "md5", "md5sum", "shasum", "sha256sum", "base64",
  "xxd", "od", "sed",
  // listing / paths
  "ls", "tree", "du", "df", "basename", "dirname", "realpath", "readlink",
  "pwd", "cd",
  // trivial output
  "echo", "printf", "true", "false", ":", "seq", "test", "[", "sleep",
  // machine / process facts
  "date", "uname", "hostname", "whoami", "id", "env", "printenv", "ps",
  "uptime", "getconf", "sw_vers", "arch", "groups", "locale",
  // DNS lookups (see NETWORK_HEADS)
  "dig", "host", "nslookup",
  // version probes are read-only regardless of the binary
  "node", "bun", "python3", "git", "gh", "docker", "tmux", "npm", "cargo",
  "go", "rustc", "swift", "brew", "kubectl", "terraform", "claude",
]);

// ── reMarkable tools ──────────────────────────────────────────────────────
// Mack's own CLIs for his tablet (rmk, rmshare, rmprint) plus rmapi. Mack
// approved these on 2026-12-09 so agents can grab his screen, read and render
// his documents, and put PDFs on the tablet without a prompt. The word right
// after the head must be the subcommand (none of these take a global flag
// that could swallow it). Anything else, including rmk rm/mv/mkdir,
// rmapi rm/mv/put/mkdir/get, rmprint pair/unpair/install/uninstall/cancel/
// retry/serve and rmshare login/start/stop, goes to the classifier.
//
// READ: list or inspect only. These count as read-only everywhere (plan
// mode, auto mode, chezmoi-guard). `-h`/`--help` only as the sole argument.
const REMARKABLE_READ: Record<string, Set<string>> = {
  rmk: new Set(["ls", "stat", "status", "wait", "-h", "--help"]),
  rmshare: new Set(["status", "-h", "--help"]),
  rmprint: new Set(["status", "wait"]),
  rmapi: new Set(["ls", "stat"]),
};
// AUTO: write their own outputs or put a PDF on the tablet. Auto mode only;
// never read-only. Each has an argument checker below, because the args are
// where the risk is (2026-12-09 review):
//   • put / lp send FILE CONTENTS to the cloud. CUPS turns any text file into
//     a PDF, so `lp -d reMarkable ~/.ss''h/id_rsa` was credential exfiltration.
//     Operands must be literal .pdf paths (pdfOperandOk), at least one, never
//     stdin, and lp may not sit after a `|`.
//   • grab takes --out PATH (any file); only the default output is allowed.
//   • render clears manifest.json/p*.png in OUTDIR, get writes into OUTDIR
//     (default: cwd); OUTDIR must be absent or under a temp dir.
type ArgCheck = (args: string[]) => boolean;
const REMARKABLE_AUTO: Record<string, Record<string, ArgCheck>> = {
  rmk: {
    put: (a) => putArgsOk(a),
    get: (a) => docOutdirArgsOk(a, { json: "bare" }),
    render: (a) => docOutdirArgsOk(a, { json: "bare", all: "bare", pages: "value", dpi: "value" }),
    grab: (a) => grabArgsOk(a, { json: "bare", out: "deny", wait: "value", "no-notify": "bare" }),
    doctor: (a) => a.every((x) => x === "--json"),
  },
  rmshare: {
    grab: (a) => grabArgsOk(a, { out: "deny", wait: "value", "no-notify": "bare" }),
  },
};

// A head counts only as a bare name or at its known install path: `./rmk` or
// `/tmp/x/lp` could be any program.
const REMARKABLE_PATHS: Record<string, string[]> = {
  rmk: ["~/.local/bin/rmk", `${HOME}/.local/bin/rmk`],
  rmshare: ["~/.local/bin/rmshare", `${HOME}/.local/bin/rmshare`],
  rmprint: ["~/.local/bin/rmprint", `${HOME}/.local/bin/rmprint`],
  rmapi: ["~/bin/rmapi", `${HOME}/bin/rmapi`],
  lp: ["/usr/bin/lp"],
};

// A file operand, without its quotes (Word.raw): literal text only.
// Plain quoting ("My Exam.pdf") is fine; anything the shell could still expand
// (globs, braces, $, a substitution, ~ past the start, history `!`, a leading
// `=`) is not, and neither is `..` or a secret-looking path.
const EXPANDABLE = /[*?[\]{}$`<>|&;!^#\\]|SUBST/;
function literalPathOk(p: string): boolean {
  if (!p || p === "-" || p.startsWith("-") || p.startsWith("=")) return false;
  if (EXPANDABLE.test(p) || p.indexOf("~", 1) >= 0) return false;
  if (p.startsWith("~") && !p.startsWith("~/")) return false; // ~user
  if (p.split("/").includes("..")) return false;
  return !SENSITIVE.test(p);
}
const pdfOperandOk = (p: string) => literalPathOk(p) && /\.pdf$/i.test(p);

// OUTDIR under /tmp, /private/tmp or this process's $TMPDIR (by its literal
// value: a `$TMPDIR` in the command is the shell's, which an agent can change).
const TEMP_ROOTS = ["/tmp/", "/private/tmp/", ...(process.env.TMPDIR ? [process.env.TMPDIR.replace(/\/?$/, "/")] : [])];
const tempDirOk = (p: string) => literalPathOk(p) && TEMP_ROOTS.some((r) => p.startsWith(r) && p.length > r.length);

// argparse long options: `--name`, `--name=v`, or any unambiguous prefix.
// Returns the full name, or null (unknown or ambiguous).
function argparseLong(a: string, names: string[]): string | null {
  if (!a.startsWith("--") || a === "--") return null;
  const n = a.slice(2).split("=")[0];
  if (names.includes(n)) return n;
  const hits = names.filter((x) => x.startsWith(n));
  return n && hits.length === 1 ? hits[0] : null;
}
type OptKind = "bare" | "value" | "deny";
// Walk argparse-style args: returns the positionals, or null when any option
// is unknown, denied, or missing its value. `-h` is fine anywhere (it exits).
function argparsePositionals(args: string[], opts: Record<string, OptKind>): string[] | null {
  const names = Object.keys(opts);
  const pos: string[] = [];
  for (let k = 0; k < args.length; k++) {
    const a = args[k];
    if (a === "-h" || a === "--help") continue;
    if (!a.startsWith("-")) { pos.push(a); continue; }
    const name = argparseLong(a, names);
    if (!name || opts[name] === "deny") return null;
    if (opts[name] === "bare") { if (a.includes("=")) return null; continue; }
    if (!a.includes("=") && args[++k] === undefined) return null;
  }
  return pos;
}

function grabArgsOk(args: string[], opts: Record<string, OptKind>): boolean {
  const pos = argparsePositionals(args, opts);
  return !!pos && pos.length === 0;
}

// rmk get|render DOC [OUTDIR]: DOC literal (a glob could expand into an extra
// OUTDIR), OUTDIR absent or a temp dir.
function docOutdirArgsOk(args: string[], opts: Record<string, OptKind>): boolean {
  const pos = argparsePositionals(args, opts);
  if (!pos || pos.length < 1 || pos.length > 2) return false;
  if (!literalPathOk(pos[0])) return false;
  return pos.length === 1 || tempDirOk(pos[1]);
}

// rmk put FILE…: at least one, every one a literal .pdf.
function putArgsOk(args: string[]): boolean {
  const pos = argparsePositionals(args, { json: "bare", title: "value", folder: "value", "no-wait": "bare", timeout: "value" });
  return !!pos && pos.length > 0 && pos.every(pdfOperandOk);
}

// `lp` printing to the reMarkable CUPS queue (rmprint's printer) and nowhere
// else: exactly one `-d reMarkable`, only flags that shape the job, and at
// least one file operand, every one a literal .pdf (no stdin). -h (another
// server), -i (modify an existing job), -U, -H, -E, -m and anything unknown
// are rejected.
const LP_VALUE_FLAGS = new Set(["-d", "-t", "-n", "-o", "-q", "-P"]);
const LP_BARE_FLAGS = new Set(["-s", "-c"]);
function lpToRemarkable(args: string[]): boolean {
  let dests = 0;
  const files: string[] = [];
  for (let k = 0; k < args.length; k++) {
    const a = args[k];
    if (a === "--") { files.push(...args.slice(k + 1)); break; }
    if (a === "-" || !a.startsWith("-")) { files.push(a); continue; }
    const flag = a.slice(0, 2);
    if (LP_BARE_FLAGS.has(a)) continue;
    if (!LP_VALUE_FLAGS.has(flag)) return false;
    const v = a.length > 2 ? a.slice(2) : args[++k];
    if (v === undefined) return false;
    if (flag === "-d") {
      if (v !== "reMarkable") return false;
      dests++;
    }
  }
  return dests === 1 && files.length > 0 && files.every(pdfOperandOk);
}

type Level = "read" | "auto";

// null: not a reMarkable head, decide as usual. `piped`: this segment reads
// the previous one's output (it follows a `|`).
function remarkableAllowed(argv0: string, head: string, args: string[], level: Level, piped: boolean): boolean | null {
  if (!Object.hasOwn(REMARKABLE_PATHS, head)) return null;
  const paths = REMARKABLE_PATHS[head];
  if (argv0 !== head && !paths.includes(argv0)) return false;
  if (head === "lp") return level === "auto" && !piped && lpToRemarkable(args);
  const read = REMARKABLE_READ[head];
  const sub = args[0];
  if (sub === undefined) return false; // bare rmapi is an interactive shell
  if (sub === "-h" || sub === "--help") return args.length === 1 && read.has(sub);
  if (read.has(sub)) return true;
  const auto = REMARKABLE_AUTO[head] ?? {};
  const check = Object.hasOwn(auto, sub) ? auto[sub] : undefined;
  if (level !== "auto" || !check) return false;
  if (piped && sub === "put") return false;
  return check(args.slice(1));
}

// Heads that send their arguments off the machine. A literal hostname is
// fine; anything expanded into it ($VAR, $(…)) could carry data out.
const NETWORK_HEADS = new Set(["dig", "host", "nslookup"]);

// ── arguments that write or run something ─────────────────────────────────
// `--out=x` is `--output=x` to GNU getopt_long and to git, which take any
// unambiguous start of a long option. True when `arg` is `--full` or can be
// such a start of it.
function longOpt(arg: string, full: string): boolean {
  if (!arg.startsWith("--")) return false;
  const name = arg.slice(2).split("=")[0];
  return name.length > 0 && full.startsWith(name);
}

// What an argument may not look like, and then the long options that it may not
// be, whole or cut short. `head` looks at all its arguments, `head subcommand`
// at those after the subcommand. A letter counts anywhere in a cluster: `-do`
// is `-d -o`. Rules that need more than one argument are in segmentIsReadOnly
// and gitIsReadOnly. Being in here also means that the arguments of this head
// may not be made by the shell (isMadeLater).
type Refused = [RegExp, ...string[]];
// For the git subcommands that only read as a bare listing: what turns one into
// a write. (--set, --unset, --edit and --rename are the start of a longer one
// here, and --no-list undoes a --list.)
const GIT_WRITES: Refused = [
  /^-([dDmMfiwcCue]=|[a-zA-Z]*[dDmMfiwcCue][a-zA-Z]*$)/,
  "force", "delete", "add", "replace-all", "move", "copy", "create", "prune", "in-place", "write", "fix", "set-upstream-to",
  "unset-upstream", "unset-all", "edit-description", "rename-section", "remove-section", "no-list",
];
const REFUSED_ARGS: Record<string, Refused> = {
  env: [/^/], // runs what it is given
  arch: [/^/], // the same
  find: [/^-(exec|execdir|delete|ok|okdir|fprint|fprint0|fprintf|fls)$/],
  // system(), getline from a command, pipes; and every flag but -F/-v: -f/-E/-i
  // load program files (gawk -i inplace edits files), -l loads a shared
  // library, -d/-o/-p write dump/profile files
  awk: [/^-(?!$|-version$|[Fv])|system|getline|\|/],
  file: [/^-[a-zA-Z]*C/, "compile"], // writes a compiled magic file
  sort: [/^-[a-zA-Z]*o/, "output", "compress-program"],
  tree: [/^-[a-zA-Z]*[oR]/, "output"], // -R re-runs tree with -o 00Tree.html per directory
  base64: [/^-[a-zA-Z]*o/, "output"],
  xxd: [/^-[a-zA-Z]*r/], // patches
  yq: [/^-[a-zA-Z]*[is]|^--(inplace|split)/],
  rg: [/^--(pre|hostname-bin)/], // run a program on every file, or one for links
  bat: [/^--pager/],
  dig: [/^-[a-zA-Z]*[fk]/], // -f asks for every line of a file, -k reads a key
  date: [/^(?![-+])|^-[a-zA-Z]*s/, "set"], // anything but +FORMAT sets the clock
  hostname: [/^(?!-)|^-[a-zA-Z]*F/, "file"], // any operand sets the name
  git: [
    /^-[^-]*O/, "output", "output-directory", "ext-diff", "open-files-in-pager", "textconv",
    "exec", "exec-path", "upload-pack", "receive-pack", "config-env",
  ],
  "git ls-remote": [/^-[a-zA-Z]*u/], // --upload-pack
  "git branch": GIT_WRITES, "git tag": GIT_WRITES, "git config": GIT_WRITES, "git remote": GIT_WRITES,
  "git stash": GIT_WRITES, "git worktree": GIT_WRITES, "git notes": GIT_WRITES, "git bisect": GIT_WRITES,
  "gh auth": [/^-[a-zA-Z]*t/, "show-token"],
  // pflag accepts attached short values (-XDELETE, -ftitle=x) and short
  // clusters (-iXPOST); any -f/-F field also makes gh default to POST
  "gh api": [/^-(?!-)[^]*[XfF]|^--(method|field|raw-field|input)(=|$)/],
  // -I forwards stdin into a pane, i.e. types into it
  "tmux display-message": [/^-[a-zA-Z]*I/], "tmux display": [/^-[a-zA-Z]*I/],
  go: [/^--?(vettool|toolexec|exec|fix)(=|$)/], // run a program, edit
  "go env": [/^--?[wu](=|$)/],
  cargo: [/^--config/], // can name a program
  kubectl: [/^--kubeconfig/], // the same
};
function isRefused(key: string, args: string[]): boolean {
  const [shape, ...long] = REFUSED_ARGS[key] ?? [];
  return !!shape && args.some((a) => shape.test(a) || long.some((o) => longOpt(a, o)));
}

// ── subcommands ───────────────────────────────────────────────────────────
// Heads reachable only via an explicit read-only subcommand allowlist. One
// with an empty list is good for a version probe only (isVersionProbe).
const SUBCOMMANDS: Record<string, Set<string>> = {
  git: new Set([
    "status", "log", "diff", "show", "blame", "branch", "tag", "remote",
    "rev-parse", "rev-list", "describe", "ls-files", "ls-remote", "ls-tree",
    "shortlog", "reflog", "cat-file", "name-rev", "whatchanged", "grep",
    "count-objects", "symbolic-ref", "check-ignore", "config", "stash",
    "worktree", "notes", "bisect",
  ]),
  gh: new Set(["pr", "issue", "run", "repo", "release", "api", "auth", "search", "workflow"]),
  docker: new Set(["ps", "images", "logs", "inspect", "version", "info", "top", "port", "stats", "diff", "history"]),
  tmux: new Set([
    "list-windows", "list-panes", "list-sessions", "list-clients", "list-keys",
    "list-commands", "capture-pane", "display-message", "show-options",
    "show-environment", "has-session", "info", "lsw", "lsp", "ls",
    // aliases, same rules as their long forms; show-window-options is
    // show-options -w
    "show", "show-window-options", "showw", "display", "showenv", "lsk", "lscm",
  ]),
  npm: new Set(["ls", "list", "view", "info", "outdated", "why", "config", "root", "prefix", "bin", "search", "audit"]),
  cargo: new Set(["tree", "search", "metadata", "verify-project", "locate-project"]),
  go: new Set(["list", "env", "version", "doc", "vet"]),
  brew: new Set(["list", "info", "search", "config", "deps", "outdated", "--prefix"]),
  kubectl: new Set(["get", "describe", "logs", "explain", "top", "api-resources", "api-versions", "version", "config"]),
  terraform: new Set(["show", "output", "providers", "validate", "version", "fmt"]),
  claude: new Set(["--version", "-v", "mcp", "config", "doctor"]),
  node: new Set(), bun: new Set(), python3: new Set(), rustc: new Set(), swift: new Set(),
};

// Where a verb decides between read and write: the ones that read. "": also
// without one. It must come straight after the subcommand: a flag in between
// may take a separate value and swallow the word we'd check (`gh pr -R list
// merge 42` runs merge).
const GIT_READS = ["list", "show", "get", "get-all", "get-regexp", "log"];
const GH_READS = ["view", "list", "diff", "checks", "status", "ls"]; // of each but `gh api`
const READ_VERBS: Record<string, string[]> = {
  "git stash": GIT_READS, "git worktree": GIT_READS, "git notes": GIT_READS, "git bisect": GIT_READS,
  "git reflog": ["", "show", "list", "exists"], // expire, delete and drop rewrite it
  "kubectl config": ["view", "get-contexts", "current-context"],
  "npm config": ["get", "list", "ls"],
  "npm audit": [""], // `npm audit fix`
  "terraform providers": ["", "schema"], // lock writes files, mirror a directory
  "claude mcp": ["list", "get"],
  "claude config": ["get", "list", "ls"],
};

// (-v is "verbose" to python3, tmux and rustc, which then go on.)
const SHORT_VERSION: Record<string, string> = {
  node: "-v", bun: "-v", git: "-v", npm: "-v", docker: "-v", brew: "-v", claude: "-v", python3: "-V", cargo: "-V", rustc: "-V", tmux: "-V",
};
const isVersionProbe = (head: string, args: string[]) =>
  args.length === 1 && ["--version", "--help", "-h", SHORT_VERSION[head]].includes(args[0]);

// Global flags that may sit between a head and its subcommand. Anything else
// there could take a separate value and swallow the word we read as the
// subcommand (`tmux -f ls kill-server`, `git -C status commit`), so it's
// rejected. `--flag=value` takes nothing and may stay.
const SAFE_GLOBAL_FLAGS: Record<string, Set<string>> = {
  git: new Set(["--no-pager", "-P", "--paginate", "-p", "--no-optional-locks", "--literal-pathspecs", "--no-replace-objects"]),
  tmux: new Set(["-2", "-u"]),
  npm: new Set(["-g", "--global"]),
};

// Value-taking global flags we understand, consumed as flag+value pairs
// before looking for the subcommand. tmux `-L name` / `-S path` only pick
// the server; `-f` loads a config that can run-shell, so only `-f /dev/null`.
// git `-C dir` (repeatable) only changes directory; `-c k=v` is NOT here
// (it can set core.pager and friends).
const GLOBAL_PAIRS: Record<string, (flag: string, value: string | undefined) => boolean> = {
  tmux: (f, v) => (f === "-L" || f === "-S") ? v !== undefined : f === "-f" && v === "/dev/null",
  git: (f, v) => f === "-C" && v !== undefined,
};
const GLOBAL_ATTACHED: Record<string, RegExp> = {
  tmux: /^-(L.+|S.+|f\/dev\/null)$/,
};

// Drop leading global flags (safe ones and understood pairs) so the first
// remaining word is the subcommand. A `-f` that isn't /dev/null → null.
function stripGlobalPairs(head: string, args: string[]): string[] | null {
  const pair = GLOBAL_PAIRS[head];
  if (!pair) return args;
  let k = 0;
  while (k < args.length && args[k].startsWith("-")) {
    const f = args[k];
    if (SAFE_GLOBAL_FLAGS[head]?.has(f) || GLOBAL_ATTACHED[head]?.test(f)) { k++; continue; }
    if (pair(f, args[k + 1])) { k += 2; continue; }
    if (head === "tmux" && f.startsWith("-f")) return null;
    break; // leave it for the caller's checks
  }
  return args.slice(k);
}

// Leading VAR=value assignments that can't point the command at a program
// (GIT_PAGER, GIT_EXTERNAL_DIFF, DYLD_INSERT_LIBRARIES, LESSOPEN … all can).
const SAFE_ASSIGNMENT = /^((LC_[A-Z]+|LANG|LANGUAGE|TZ|NO_COLOR|CLICOLOR|FORCE_COLOR|COLUMNS|LINES)=|(GIT_)?PAGER=cat$)/;

const positionals = (args: string[]) => args.filter((a) => !a.startsWith("-"));
// The same with `-` (stdin or stdout) and all that follows a `--`.
const operandsOf = (args: string[]) => args.filter((a, k) => a === "-" || !a.startsWith("-") || args.slice(0, k).includes("--"));

// ── the parts of a line ───────────────────────────────────────────────────
interface Segment { text: string; piped: boolean; op: string }
// Split on shell separators that are OUTSIDE quotes. Anything hidden inside
// quotes stays in its segment, where it either parses as a normal argument or
// trips the head check — both safe outcomes.
// `piped` marks a segment that reads the previous one's output (after `|` or
// zsh's `|&`, not `||`); `op` is the separator before it ("" for the first, ";"
// also for a new line).
function splitSegments(command: string): Segment[] | null {
  const segs: Segment[] = [];
  let op = "";
  let cur = "";
  let quote: string | null = null;
  let pipeNext = false;
  const push = (text: string, nextPiped: boolean, nextOp = "") => {
    // (`a &&` with b on the next line: the && stays what is before b)
    if (text.trim()) { segs.push({ text, piped: pipeNext, op }); op = nextOp; }
    // an empty segment (the `&` of `|&`) keeps a pending pipe
    pipeNext = text.trim() ? nextPiped : pipeNext || nextPiped;
  };
  for (let i = 0; i < command.length; i++) {
    const c = command[i];
    if (quote) {
      if (c === "\\" && quote === '"') { cur += c + (command[++i] ?? ""); continue; }
      if (c === quote) quote = null;
      cur += c;
      continue;
    }
    if (c === "'" || c === '"') { quote = c; cur += c; continue; }
    if (c === "\\") { cur += c + (command[++i] ?? ""); continue; }
    // `2>&1`, `<&0`, `&>/dev/null` are redirections, not separators
    if (c === "&" && (command[i - 1] === ">" || command[i - 1] === "<" || command[i + 1] === ">")) { cur += c; continue; }
    if (c === ";" || c === "\n" || c === "&" || c === "|") {
      const doubled = (c === "&" || c === "|") && command[i + 1] === c;
      if (doubled) i++; // && ||
      push(cur, c === "|" && !doubled, doubled ? c + c : c === "\n" ? ";" : c);
      cur = "";
      continue;
    }
    cur += c;
  }
  if (quote) return null;
  push(cur, false);
  return segs;
}

// Unquoted constructs whose quoting or extent this parser doesn't model.
// Each one lets the shell's idea of "quoted" drift from ours, which is how a
// live `;` ends up looking like argument text, so reject them outright:
//   $'…'  ANSI-C quoting, where \' does NOT close the string
//   #     a comment at word start hides its quotes from the shell, not from us
//         (a trailing one on the LAST line is handled by classifyCommand)
//   <<    a heredoc body is data to the shell, commands-and-quotes to us
//         (`<<<` herestrings are a single word and stay allowed)
const isCommentStart = (s: string, i: number) => s[i] === "#" && (i === 0 || /[\s;&|()<>]/.test(s[i - 1]));
function unmodeled(s: string, i: number, hashLiteral = false): boolean {
  const c = s[i];
  if (c === "$" && s[i + 1] === "'") return true;
  if (!hashLiteral && isCommentStart(s, i)) return true;
  if (c === "<" && s[i + 1] === "<" && s[i + 2] !== "<" && s[i - 1] !== "<") return true;
  return false;
}

// End of a ` … ` body starting at `start`, or -1. A backslash-escaped
// backtick inside one is a NESTED substitution the shell runs after
// unescaping, which we can't see; reject it.
function findBacktick(s: string, start: number): number {
  for (let i = start; i < s.length; i++) {
    if (s[i] === "\\" && s[i + 1] === "`") return -1;
    if (s[i] === "`") return i;
  }
  return -1;
}

// Index of the `)` closing a $( … ) body that starts at `start`, or -1.
// Quote-aware: parens inside quotes don't count, and a $( … ) inside double
// quotes opens a fresh quoting context.
function findClose(s: string, start: number): number {
  let depth = 1;
  let quote: '"' | "'" | null = null;
  for (let i = start; i < s.length; i++) {
    const c = s[i];
    if (quote === "'") { if (c === "'") quote = null; continue; }
    if (c === "\\") { i++; continue; }
    if (!quote && unmodeled(s, i)) return -1;
    if (quote && c === "$" && s[i + 1] === "(") {
      const end = findClose(s, i + 2);
      if (end < 0) return -1;
      i = end;
      continue;
    }
    if (c === "`") {
      const end = findBacktick(s, i + 1);
      if (end < 0) return -1;
      i = end;
      continue;
    }
    if (c === '"') { quote = quote ? null : '"'; continue; }
    if (c === "'" && !quote) { quote = "'"; continue; }
    if (quote) continue;
    if (c === "(") depth++;
    else if (c === ")" && --depth === 0) return i;
  }
  return -1;
}

// Pull out $( … ) and ` … ` bodies so they get classified as commands in
// their own right rather than passing as inert argument text. <( … ), >( … )
// and zsh's =( … ) are process substitutions — same treatment. Tracks quotes
// the way the shell does: nothing is live inside single quotes, $( … ) and
// backticks are still live inside double quotes, process substitutions only
// outside quotes. Anything it can't model → null (reject).
//
// A trailing comment (unquoted word-start `#` with no newline after it) ends
// the scan and sets `comment`. With `hashLiteral`, `#` is ordinary text
// instead: that's how zsh reads it when interactive_comments is off, which
// is the default for an interactive shell like the pty's.
function extractSubstitutions(
  command: string,
  hashLiteral = false,
): { stripped: string; inner: string[]; comment: boolean } | null {
  const inner: string[] = [];
  let stripped = "";
  let quote: '"' | "'" | null = null;
  for (let i = 0; i < command.length; i++) {
    const c = command[i];
    if (quote === "'") { if (c === "'") quote = null; stripped += c; continue; }
    if (c === "\\") { // (at the end of a line it joins that with the next)
      if (command[i + 1] !== "\n") stripped += c + (command[i + 1] ?? "");
      i++;
      continue;
    }
    if (!quote && !hashLiteral && isCommentStart(command, i) && !command.includes("\n", i))
      return { stripped, inner, comment: true };
    if (!quote && unmodeled(command, i, hashLiteral)) return null;
    if (command[i + 1] === "(" && (c === "$" || (!quote && "<>=".includes(c)))) {
      const end = findClose(command, i + 2);
      if (end < 0) return null; // unbalanced or unmodeled — reject
      inner.push(command.slice(i + 2, end));
      i = end;
      stripped += c === "<" ? "PROCSUBST" : "SUBST";
      continue;
    }
    if (c === "`") {
      const end = findBacktick(command, i + 1);
      if (end < 0) return null;
      inner.push(command.slice(i + 1, end));
      i = end;
      stripped += "SUBST";
      continue;
    }
    if (c === '"') quote = quote ? null : '"';
    else if (c === "'" && !quote) quote = "'";
    stripped += c;
  }
  if (quote) return null;
  return { stripped, inner, comment: false };
}

// A redirection writes to the filesystem. /dev/null and fd-dup are fine.
// The target must END there (`> /dev/nullx`, `> /dev/null/../x` are files).
function hasWritingRedirect(segment: string): boolean {
  const END = String.raw`(?=[\s;|&)]|$)`;
  const cleaned = segment
    .replace(new RegExp(String.raw`[12]?>>?\s*\/dev\/(null|stderr|stdout)` + END, "g"), "")
    .replace(new RegExp(String.raw`[12]>&[12]` + END, "g"), "")
    .replace(new RegExp(String.raw`&>\s*\/dev\/null` + END, "g"), "");
  return />/.test(cleaned);
}

// ── the words of a segment ────────────────────────────────────────────────
// A check on the text of an argument is worth nothing where zsh makes the
// argument later: `find x {-delete,}`, `sort $O`, `cat ~/.s*/id*`. So a word
// is read twice: `raw`, as it is written (without its quotes), and `text`, with
// one character for each thing that is still open in it.
export const STAR = "\uE001"; // * : within one folder
export const ONE = "\uE002"; // ? and [abc]
export const ALL = "\uE003"; // anything, also more folders or nothing: a variable, a substitution, a brace, **
export const OPEN = /[\uE001-\uE003]/;
export interface Word {
  raw: string;
  text: string;
  /** A file that is read with `<`: no argument. */
  read: boolean;
  /** It can become several words: a live `{…}`, an unquoted `$(…)`, `${=x}`. Its text is open then too. */
  many: boolean;
}
const isOpen = (w: Word) => OPEN.test(w.text);

/** A piece of a word. */
interface Piece {
  raw: string;
  /** When that is not what is written. */
  text?: string;
  /** What is around it changes with it (`$HOME:h` is another folder), so the whole word can be anything. */
  any?: boolean;
  /** It can make several words of the one it is in. */
  many?: boolean;
}

// The expansions that only give a value. Every other one is refused: `${x=1}`,
// `$[…]`, `${x:y}` and `$x[…]` do arithmetic, which can assign (the shell is
// persistent) and run a `$(…)` that is in a value; `${(e)…}`, `${~x}` and a
// nested `${…${…}}` can run what is in the value.
const PLAIN_EXPANSION = new RegExp(String.raw`^\$(?:` + [
  String.raw`[A-Za-z_]\w*(?!\w|\[)`,
  String.raw`\d+`,
  String.raw`[?$!#@*-]`,
  String.raw`\{[=#^+]?(?:\w+|[@*#?!$-])(?:\[(?:[@*]|-?\d+)(?:,-?\d+)?\])?(?:` + [ // ${x}, ${#x}, ${x[1]}, and of those
    String.raw`:-?\d+(?::\d+)?`, // ${x:0:8}
    String.raw`(?::[hrtealuAPqQ])+`, // ${x:t}
    String.raw`(?::?[-+?]|:[#|*^]|%%?|##?|\/)[^{}$` + "`" + String.raw`'"()]*`, // ${x:-word}, ${x%.ts}, ${x/a/b}
  ].join("|") + String.raw`)?\}`,
].join("|") + ")");

/** The piece that starts at `i` with a `$`, or with what extractSubstitutions left. "odd": not one that we let pass. null: it is ordinary text. */
function expansion(s: string, i: number, quoted: boolean): Piece | "odd" | null {
  const sub = /^(?:PROC)?SUBST/.exec(s.slice(i, i + 9))?.[0];
  if (sub) return sub === "SUBST" ? { raw: sub, text: ALL, any: !quoted, many: !quoted } : { raw: sub, text: "/dev/fd/0" };
  if (s[i] !== "$") return null;
  const raw = PLAIN_EXPANSION.exec(s.slice(i, i + 400))?.[0];
  if (!raw) return /[\w{([=~^+]/.test(s[i + 1] ?? "") ? "odd" : null;
  const splits = !quoted && raw.startsWith("${=");
  return { raw, text: /^\$(HOME|\{HOME\})$/.test(raw) ? HOME : ALL, any: splits || s[i + raw.length] === ":", many: splits };
}

/** The piece that starts at `i`, outside quotes, with a `~`, a glob or a brace. `first`: it begins the word. null: it is ordinary text. */
function pattern(s: string, i: number, first: boolean): Piece | null {
  const c = s[i];
  const match = (re: RegExp) => re.exec(s.slice(i))?.[0];
  switch (c) {
    case "~": // (else ~name or ~+)
      if (!first) return null;
      return match(/^~(?=[\s/]|$)/) ? { raw: c, text: HOME } : { raw: c, any: true };
    case "*": {
      const folders = match(/^\*{2,}\/?/);
      return folders ? { raw: folders, text: ALL } : { raw: c, text: STAR };
    }
    case "?":
      return { raw: c, text: ONE };
    case "[": { // (by itself it is a command)
      const set = match(/^\[(?![!^]?\])[^\][\s'"\\]+\]/);
      return set ? { raw: set, text: ONE } : { raw: c, any: !first || /\S/.test(s[i + 1] ?? "") };
    }
    case "{": { // (`@{u}` and `{}` are no list)
      const list = match(/^\{[^{}\s'"\\]*\}/);
      if (!list) return { raw: c, text: ALL, any: true, many: true };
      return /,|\.\./.test(list) ? { raw: list, text: ALL, many: true } : { raw: list };
    }
  }
  return null;
}

/** The words of a segment (its substitutions taken out), without what it writes to. null: something in it is not modeled. */
export function shellWords(segment: string): Word[] | null {
  const words: Word[] = [];
  let i = 0;
  let pieces: Piece[] = []; // of the word we are in: none between words, an empty one for `''`
  let redirect: "<" | ">" | null = null; // it stands before that word
  const take = (p: Piece) => { pieces.push(p); i += p.raw.length; };
  const written = () => pieces.map((p) => p.raw).join("");
  const end = () => {
    if (!pieces.length) return;
    const raw = written();
    let text = pieces.map((p) => p.text ?? p.raw).join("");
    if (pieces.some((p) => p.any)) text = raw.startsWith("-") ? `-${ALL}` : ALL;
    if (redirect !== ">") words.push({ raw, text, read: redirect === "<", many: pieces.some((p) => p.many) });
    pieces = [];
    redirect = null;
  };
  while (i < segment.length) {
    const c = segment[i];
    if (c === "\\") { i++; take({ raw: segment[i] ?? "" }); continue; }
    if (c === "'") {
      const close = segment.indexOf("'", ++i);
      if (close < 0) return null;
      take({ raw: segment.slice(i, close) });
      i++;
      continue;
    }
    if (c === '"') {
      i++;
      take({ raw: "" });
      while (segment[i] !== '"') {
        if (i >= segment.length) return null;
        // (Before anything else the backslash stays, and a sed script has it.)
        if (segment[i] === "\\" && /[$`"\\]/.test(segment[i + 1] ?? "")) { i++; take({ raw: segment[i] }); continue; }
        const piece = expansion(segment, i, true);
        if (piece === "odd") return null;
        take(piece ?? { raw: segment[i] });
      }
      i++;
      continue;
    }
    if (/\s/.test(c)) { end(); i++; continue; }
    // Parens left after extractSubstitutions are subshells or zsh glob
    // qualifiers (`*(e:'cmd':)` runs cmd).
    if (c === "(" || c === ")") return null;
    if (c === "<" || c === ">") {
      if (c === "<" && segment[i + 1] === "<") { if (segment[i + 2] !== "<") return null; i += 2; } // <<<
      if (/^(\d+|&)$/.test(written())) pieces = []; // 2>, &>
      end();
      redirect = c;
      i++;
      continue;
    }
    if (c === "$" && /['"]/.test(segment[i + 1] ?? "")) return null; // $'…', $"…"
    const piece = expansion(segment, i, false) ?? pattern(segment, i, !pieces.length);
    if (piece === "odd") return null;
    take(piece ?? { raw: c });
  }
  end();
  return words;
}

// ── sed ───────────────────────────────────────────────────────────────────
// sed's w/W commands and s///w write files; e and s///e run a command. Its
// delimiters can be any character (sXaXbXw f), so a regex over the script
// can't find them reliably: parse the script instead. Anything the parser
// doesn't recognise, and anything GNU and BSD sed read differently, is
// rejected — a false "unsafe" only costs a classifier call.

// Flags allowed on the command line: -n -E -r -s -u -z (no value), and -e
// with a script. -i/-I edit in place, -f reads a script file, and -l takes a
// value on GNU but not BSD, so the next word may or may not be the script.
const SED_SHORT_OK = new Set(["n", "E", "r", "s", "u", "z"]);
const SED_LONG_OK = new Set([
  "--quiet", "--silent", "--regexp-extended", "--separate", "--unbuffered",
  "--null-data", "--zero-terminated", "--posix", "--debug", "--sandbox", "--version", "--help",
]);

function sedArgsAreSafe(args: string[]): boolean {
  const scripts: string[] = [];
  const operands: string[] = [];
  let sawE = false;
  for (let k = 0; k < args.length; k++) {
    const a = args[k];
    if (a === "--") { operands.push(...args.slice(k + 1)); break; }
    if (a === "-" || !a.startsWith("-")) { operands.push(a); continue; }
    if (a === "--expression" || a.startsWith("--expression=")) {
      const v = a === "--expression" ? args[++k] : a.slice("--expression=".length);
      if (v === undefined) return false;
      scripts.push(v);
      sawE = true;
      continue;
    }
    if (a.startsWith("--")) { if (!SED_LONG_OK.has(a)) return false; continue; }
    // short cluster: `-ne script`, `-es/a/b/`
    for (let j = 1; j < a.length; j++) {
      if (a[j] === "e") {
        const v = a.slice(j + 1) || args[++k];
        if (v === undefined) return false;
        scripts.push(v);
        sawE = true;
        break;
      }
      if (!SED_SHORT_OK.has(a[j])) return false;
    }
  }
  if (!sawE) {
    if (!operands.length) return args.length === 1 && (args[0] === "--version" || args[0] === "--help");
    scripts.push(operands[0]);
  }
  return scripts.every(sedScriptIsSafe);
}

// Parse one sed script. True only if every command is a known one that
// neither writes nor executes.
function sedScriptIsSafe(script: string): boolean {
  const s = script;
  let i = 0;
  const ws = () => { while (i < s.length && (s[i] === " " || s[i] === "\t")) i++; };

  // Read a delimited part (regex or replacement) up to the closing `d`.
  // In a regex, a delimiter inside a bracket expression is literal to BSD
  // sed but not to GNU, so that case is rejected rather than guessed.
  const part = (d: string, isRegex: boolean): boolean => {
    let bracket = false;
    for (; i < s.length; i++) {
      const c = s[i];
      if (c === "\\") { i++; continue; }
      if (c === "\n" && !isRegex) return false;
      if (isRegex && !bracket && c === "[") { bracket = true; if (s[i + 1] === "^") i++; if (s[i + 1] === "]") i++; continue; }
      if (bracket && c === "[" && /[:.=]/.test(s[i + 1] ?? "")) {
        // [:alpha:] / [.x.] / [=e=] inside a bracket: its `]` doesn't close it
        const close = s.indexOf(s[i + 1] + "]", i + 2);
        if (close < 0) return false;
        i = close + 1;
        continue;
      }
      if (bracket && c === "]") { bracket = false; continue; }
      if (c === d) { if (bracket) return false; i++; return true; }
    }
    return false;
  };
  // A delimiter that is a word character or whitespace reads differently
  // across seds (and `sXaXbXw` is exactly how the old regex was dodged).
  const delim = (): string | null => {
    const d = s[i];
    if (d === undefined || /[\sA-Za-z0-9_\\]/.test(d)) return null;
    i++;
    return d;
  };
  const address = (): boolean => {
    if (/[0-9]/.test(s[i] ?? "")) { while (/[0-9~]/.test(s[i] ?? "")) i++; return true; }
    if (s[i] === "$") { i++; return true; }
    if (s[i] === "/" || s[i] === "\\") {
      if (s[i] === "\\") i++;
      const d = delim();
      if (!d || !part(d, true)) return false;
      while (s[i] === "I" || s[i] === "M") i++;
      return true;
    }
    return true; // no address
  };
  // After a command: optional blanks, then end, newline, `;`, `}` or `#`.
  const end = (): boolean => {
    ws();
    return i >= s.length || s[i] === "\n" || s[i] === ";" || s[i] === "}" || s[i] === "#";
  };
  // Only a/i/c text continues past a backslash-newline; after `#`, BSD
  // ends the line there and runs the next one as a command.
  const toEol = (cont = false) => { while (i < s.length && s[i] !== "\n") { if (cont && s[i] === "\\") i++; i++; } };

  while (i < s.length) {
    ws();
    const c0 = s[i];
    if (c0 === undefined) break;
    if (c0 === "\n" || c0 === ";" || c0 === "}") { i++; continue; }
    if (c0 === "#") { toEol(); continue; }
    if (!address()) return false;
    if (s[i] === ",") {
      i++;
      if (s[i] === "+" || s[i] === "~") { i++; if (!/[0-9]/.test(s[i] ?? "")) return false; }
      if (!address()) return false;
    }
    ws();
    while (s[i] === "!") { i++; ws(); }
    const cmd = s[i++];
    switch (cmd) {
      case "{":
        continue;
      case "s": {
        const d = delim();
        if (!d || !part(d, true) || !part(d, false)) return false;
        // flags: g p N i I m M; w writes, e executes
        while (i < s.length && /[gpiImM0-9]/.test(s[i])) i++;
        if (!end()) return false;
        continue;
      }
      case "y": {
        const d = delim();
        if (!d || !part(d, false) || !part(d, false)) return false;
        if (!end()) return false;
        continue;
      }
      case "a": case "i": case "c": // text runs to the end of the line, `\`-newline continues it
        toEol(true);
        continue;
      case ":": case "b": case "t": case "T": {
        // Label. BSD runs it to the end of the line, GNU stops at `;`: stop
        // at the earlier one so a command after `;` still gets checked.
        ws();
        while (i < s.length && !/[\s;}]/.test(s[i])) i++;
        if (!end()) return false;
        continue;
      }
      case "l": case "q": case "Q": case "L":
        ws();
        while (/[0-9]/.test(s[i] ?? "")) i++;
        if (!end()) return false;
        continue;
      case "=": case "d": case "D": case "g": case "G": case "h": case "H":
      case "n": case "N": case "p": case "P": case "x": case "z": case "F":
        if (!end()) return false;
        continue;
      default: // w W e, r R (a file that no other check sees), and anything unknown
        return false;
    }
  }
  return true;
}

// ── one segment ───────────────────────────────────────────────────────────
// Where a program of that name is the one we know. `./test` can be anything.
const KNOWN_PLACE = new RegExp(String.raw`^(/usr(/local)?|/opt/homebrew(/opt/[\w@.-]+(/libexec/gnu)?)?|${HOME}/\.(bun|cargo|local))?/?s?bin/[^/]+$`);

// Where arguments are judged, none may become a flag only in the shell, and a
// program among them must be all there.
const HAS_PROGRAM = new Set(["sed", "awk", "yq"]);
function isMadeLater(head: string, args: Word[]): boolean {
  if (head === "tmux") return args.some((a) => a.many); // tmuxArgIsInert has the rest
  if (!REFUSED_ARGS[head] && !SUBCOMMANDS[head] && !HAS_PROGRAM.has(head)) return false;
  return args.some((a, k) =>
    OPEN.test(a.text[0] ?? "") || // (`*` can be a file named -delete; a word that splits is ALL as a whole)
    (a.text.startsWith("-") && OPEN.test(a.text.split("=")[0])) ||
    (HAS_PROGRAM.has(head) && a.text.includes(ALL) && !(head === "awk" && /^-[vF]$/.test(args[k - 1]?.raw ?? ""))));
}

// zsh's printf and [ evaluate a number as arithmetic, which can assign and
// run a `$(…)` in a subscript.
const isNumber = (w: Word) => /^[-+]?\d*$/.test(w.text);
function printfIsSafe(args: Word[]): boolean {
  const [format, ...values] = args;
  if (!format || isOpen(format)) return false;
  if (args.some((a) => a.raw.startsWith("-v"))) return false; // assigns in the shell, also to `x[$(cmd)]`
  const onlyText = !/%(?!%|[-+ 0#]*\d*(\.\d+)?[sbqc])/.test(format.raw.replace(/%%/g, ""));
  return onlyText || values.every(isNumber);
}
function testIsSafe(args: Word[]): boolean {
  if (args.some((a) => /\$\(|`/.test(a.raw))) return false; // (quoted, and still run from a subscript)
  const hasNumbers = args.some((a) => /^-(eq|ne|lt|le|gt|ge|t|v)$/.test(a.raw));
  return !hasNumbers || args.every((a) => isNumber(a) || /^(-[a-z]+|!|\]|&&|\|\|)$/.test(a.text));
}

// One that is or ends in `;` (`\;`, `';'`) chains another tmux command.
// #(…) in a tmux format runs a shell command, and a format can build one that
// isn't written there: E: and T: expand their result once more, a: makes any
// character (`#{E:#{a:35}(cmd)}`), and display-message puts the whole through
// strftime first (`#%(cmd)`). What a variable holds can't be seen at all.
// (Modifiers stand right after `#{`, or after the `;` of the one before.)
function tmuxArgIsInert(a: string): boolean {
  if (a === "$TMUX_PANE") return true;
  return !(a.endsWith(";") || /#\(|[{;][ETa]\W|\$|`|SUBST/.test(a) || (a.includes("#") && a.includes("%")));
}

function segmentIsReadOnly(segment: string, level: Level, piped: boolean): boolean {
  if (hasWritingRedirect(segment)) return false;
  const words = shellWords(segment)?.filter((w) => !w.read);
  if (!words) return false;
  while (/^[A-Za-z_]\w*=/.test(words[0]?.raw ?? "")) if (!SAFE_ASSIGNMENT.test(words.shift()!.raw)) return false;
  const [program, ...argWords] = words;
  if (!program) return false; // bare assignment mutates shell state
  const argv0 = program.raw;
  const head = argv0.replace(/^.*\//, ""); // /bin/ls → ls
  const args = argWords.map((w) => w.raw);

  const approved = remarkableAllowed(argv0, head, args, level, piped);
  if (approved !== null) return approved && !argWords.some(isOpen); // what is sent stands there
  if (!READ_ONLY_HEADS.has(head)) return false;
  if (argv0 !== head && !KNOWN_PLACE.test(argv0.replace(/^~(?=\/)/, HOME))) return false;
  if (isMadeLater(head, argWords) || isRefused(head, args)) return false;
  switch (head) {
    case "sed":
      return sedArgsAreSafe(args);
    case "printf":
      return printfIsSafe(argWords);
    case "test": case "[":
      return testIsSafe(argWords);
    case "uniq": case "xxd": // a second operand is a file that they write
      return operandsOf(args).length <= 1 && !argWords.some(isOpen);
    case "bat":
      return args[0] !== "cache";
    case "tmux":
      if (!args.every(tmuxArgIsInert)) return false;
  }
  return !SUBCOMMANDS[head] || isVersionProbe(head, args) || subcommandIsReadOnly(head, args);
}

function subcommandIsReadOnly(head: string, args: string[]): boolean {
  const own = stripGlobalPairs(head, args);
  const sub = own?.find((a) => !a.startsWith("-")) ?? own?.[0]; // (`brew --prefix` has only a flag)
  if (!own || !sub || !SUBCOMMANDS[head].has(sub)) return false;
  const at = own.indexOf(sub);
  if (own.slice(0, at).some((f) => !f.includes("=") && !SAFE_GLOBAL_FLAGS[head]?.has(f))) return false;
  const rest = own.slice(at + 1);
  const verb = rest.find((a) => !a.startsWith("-"));
  if (isRefused(`${head} ${sub}`, rest)) return false;
  const reads = READ_VERBS[`${head} ${sub}`] ?? (head === "gh" && sub !== "api" ? GH_READS : null);
  if (reads && !(verb ? rest[0] === verb && reads.includes(verb) : reads.includes(""))) return false;
  if (head === "git") return gitIsReadOnly(sub, args, rest, verb);
  return `${head} ${sub}` !== "terraform fmt" || rest.includes("-check");
}

// `git branch foo` / `git tag v1` CREATE; with one of these flags a
// positional is a filter instead.
const GIT_REF_LIST_FLAGS = new Set([
  "-l", "--list", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at",
]);

/** The rules for git that fit no table. `args` is all of them, `rest` what follows the subcommand. */
function gitIsReadOnly(sub: string, args: string[], rest: string[], verb: string | undefined): boolean {
  // (--git-dir and --work-tree are as -C; another one can name a program)
  if (args.slice(0, args.indexOf(sub)).some((a) => /^--(?!(git-dir|work-tree)=)[^]*=/.test(a))) return false;
  switch (sub) {
    case "config":
      return gitConfigIsRead(rest);
    case "branch": case "tag":
      // --format/--sort/-F take a separate value, which can swallow the list
      // flag (`git branch --format --list newbranch` creates newbranch)
      return !verb || (rest.some((a) => GIT_REF_LIST_FLAGS.has(a.split("=")[0])) && !rest.some((a) => ["--format", "--sort", "-F", "--file"].includes(a)));
    case "remote": // add, set-url, remove, rename and prune write
      return !verb || ["show", "get-url"].includes(verb);
    case "symbolic-ref": // `git symbolic-ref HEAD <ref>` repoints HEAD, -d deletes
      // it; reading takes exactly one name and no other flags
      return positionals(rest).length === 1 && rest.every((a) => !a.startsWith("-") || ["-q", "--quiet", "--short", "--no-recurse", "--recurse"].includes(a));
  }
  return true;
}

// `git config` reads only as new-style `list`/`get` (the very next word) or
// legacy `--get`/`-l`/`--list`. A read word anywhere else is just a value:
// `git config user.name get` sets user.name to "get". Write actions
// (--add, --unset, -e …) are already refused through GIT_WRITES.
function gitConfigIsRead(rest: string[]): boolean {
  if (rest[0] === "list" || rest[0] === "get") return true;
  const verb = positionals(rest)[0];
  if (verb && ["set", "unset", "rename-section", "remove-section", "edit"].includes(verb)) return false;
  return rest.some((a) => a === "--get" || a === "-l" || a === "--list");
}

// ── a whole line ──────────────────────────────────────────────────────────
function classify(ex: ReturnType<typeof extractSubstitutions>, level: Level): boolean {
  if (!ex) return false;
  // each substitution body is a full command line of its own (fresh quoting,
  // possibly more substitutions inside)
  if (!ex.inner.every((c) => classifyCommand(c, level))) return false;
  const segs = splitSegments(ex.stripped);
  if (!segs || !segs.length) return false;
  return segs.every((s) => segmentIsReadOnly(s.text, level, s.piped));
}

function classifyCommand(command: string, level: Level): boolean {
  if (!command.trim()) return false;
  // A blank that zsh takes for a letter and another program for a blank.
  if (/[\x00-\x08\x0b-\x1f\x7f]|[^\S \t\n]/.test(command)) return false;
  const ex = extractSubstitutions(command);
  // A trailing comment is a comment only if the shell has
  // interactive_comments on; otherwise its words are more arguments
  // (`tmux ls # \; kill-server`). Both readings must be read-only.
  if (ex?.comment && !classify(extractSubstitutions(command, true), level)) return false;
  return classify(ex, level);
}

export function isReadOnlyCommand(command: string): boolean {
  return classifyCommand(command, "read");
}

// Read-only, or built only from read-only parts and the reMarkable commands
// Mack approved for auto mode (REMARKABLE_AUTO, lp -d reMarkable). Same
// parser, same chaining and substitution rules: every segment must pass.
export function isAutoAllowedCommand(command: string): boolean {
  return classifyCommand(command, "auto");
}

// ── auto mode: reads that still deserve the classifier ────────────────────
// Credential stores, secret-shaped names, personal data stores, and the pty
// server's own plaintext command/output logs. Deliberately loose: a false
// match only costs one classifier call.
const SENSITIVE = new RegExp(
  [
    String.raw`\.ssh\b`, String.raw`\.aws\b`, String.raw`\.gnupg`, String.raw`\.netrc`,
    String.raw`\.npmrc`, String.raw`\.pypirc`, String.raw`\.git-credentials`,
    String.raw`(^|[\s/'"=])\.(env|envrc|dev\.vars)\b`,String.raw`\.(pem|p8|p12|pfx|key)\b`, String.raw`id_(rsa|ed25519|ecdsa|dsa)`,
    String.raw`\.kube/config`, String.raw`\.docker/config`, String.raw`gh/hosts\.yml`,
    String.raw`\.config/op\b`, "1password", "op://", String.raw`\.claude\.json`,
    "tmux-pty-mcp/", String.raw`state/tmux-mcp\b`, String.raw`apns\.json`, "keychain", "cookies", "login data",
    String.raw`library/(messages|mail)\b`, String.raw`chat\.db`,
    "credential", String.raw`secrets?([^a-z]|$)`, "passw",
    // token-bearing configs and shell history (pasted secrets live there)
    String.raw`rmapi\.conf`, String.raw`rclone\.conf`, String.raw`_history\b`,
    String.raw`(^|[^a-z])(api[_-]?)?tokens?([^a-z]|$)`,
    // environment dumps and secret-named variables
    String.raw`(^|[\s;|&(])(env|printenv)(\s|$|;|\|)`, String.raw`\$ENV\b`, String.raw`(^|[^.\w])env\.`,
    String.raw`\$\{?[A-Z_]*(TOK|KEY|SECRET|PASS|AUTH|CRED|SESSION|COOKIE)`,
  ].join("|"),
  "i",
);

// A closed file that the command can open without naming it (closed-files.ts).
// A `#` is read as an ordinary word here, as the pty's shell does.
function reachesClosedFile(command: string): boolean {
  const ex = extractSubstitutions(command, true);
  const segs = ex && splitSegments(ex.stripped);
  return !ex || !segs || ex.inner.some(reachesClosedFile) || opensClosedFile(segs.map((s) => ({ words: shellWords(s.text), op: s.op })));
}

export function isSensitive(command: string): boolean {
  if (SENSITIVE.test(command)) return true;
  // and with quoting and escapes removed, which the shell does before the
  // path is opened: `~/.ss''h/id_rsa`, `~/.s\sh/id_rsa`, `.e""nv`, a name on
  // two lines; and in the letters that the disk takes for the same
  if (SENSITIVE.test(asOnDisk(command).replace(/\\\n|['"\\]/g, ""))) return true;
  if (reachesClosedFile(command)) return true;
  // DNS lookups carry their argument off the machine: literal names only
  const heads = command.split(/[;&|\n(`]/).map((s) => s.trim().split(/\s+/)[0]?.replace(/^.*\//, ""));
  if (heads.some((h) => h && NETWORK_HEADS.has(h)) && /[$`]/.test(command)) return true;
  return false;
}

export function decide(input: HookInput): "allow" | null {
  const mode = input.permission_mode;
  if (mode !== "plan" && mode !== "auto") return null;
  const command = input.tool_input?.command;
  if (typeof command !== "string") return null;
  if (!(mode === "plan" ? isReadOnlyCommand(command) : isAutoAllowedCommand(command))) return null;
  if (mode === "auto" && isSensitive(command)) return null;
  return "allow";
}

// ── hook entrypoint ───────────────────────────────────────────────────────
if (import.meta.main) {
  let raw = "";
  for await (const chunk of Bun.stdin.stream()) raw += Buffer.from(chunk).toString();
  let input: HookInput = {};
  try {
    input = JSON.parse(raw);
  } catch {
    process.exit(0); // unparseable → no opinion
  }
  if (decide(input) !== "allow") process.exit(0);
  console.log(
    JSON.stringify({
      hookSpecificOutput: {
        hookEventName: "PreToolUse",
        permissionDecision: "allow",
        permissionDecisionReason: isReadOnlyCommand(input.tool_input!.command!)
          ? `Read-only command is allowed in ${input.permission_mode} mode (same rule Claude Code applies to Bash)`
          : "reMarkable command Mack approved for auto mode (2026-12-09: rmshare grab, rmk get/render/grab/put/doctor, lp -d reMarkable)",
      },
    }),
  );
}
