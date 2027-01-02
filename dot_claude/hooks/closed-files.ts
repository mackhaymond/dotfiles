// Could a read-only command open one of Mack's keys without naming it?
//
// pty-read-only.ts sends a command that NAMES a secret to auto mode's
// classifier (its SENSITIVE list). But `cat ~/.local/state/tmux-m*/us*`,
// `grep -r "" ~/.local` and `cat $F` name none. So this works out, for every
// word that can be a file, which paths it can stand for, and holds them
// against the closed ones. Whatever it cannot know counts as able to: a wrong
// "yes" costs one classifier call, a wrong "no" a key in a transcript.
//
// This is a net, not a wall: what holds for good is a key that lies in no file.
import fs from "node:fs";
import path from "node:path";

const HOME = process.env.HOME ?? "/Users/mackhaymond";
// A file of any name in a folder that is closed as a whole.
const ANY = "\uE00F";
const CLOSED = [
  ".local/state/tmux-mcp/user-token", ".local/state/tmux-mcp/token", ".local/state/tmux-pty-mcp/token",
  `.local/state/cua-cred/${ANY}`, `.config/cua-cred/${ANY}`, ".config/mobile-gateway/AuthKey.p8", ".config/mobile-gateway/speech-core.token",
  `.ssh/${ANY}`, ".ssh/id_rsa", ".ssh/id_ed25519", ".aws/credentials", `.gnupg/${ANY}`, ".config/gh/hosts.yml", ".config/rclone/rclone.conf",
  ".claude.json", ".claude/.credentials.json", ".netrc", ".npmrc", ".pypirc", ".git-credentials", ".zsh_history", ".bash_history",
].map((p) => `${HOME}/${p}`);
// A search through any of these comes by a closed file.
const ABOVE = [...new Set(CLOSED.flatMap((p) => { const up = []; for (let d = path.dirname(p); d !== "/"; d = path.dirname(d)) up.push(d); return [...up, "/"]; }))];

// What the shell fills in, as one character each in a word.
const STAR = "\uE001"; // * : within one folder
const ONE = "\uE002"; // ?
const ALL = "\uE003"; // anything, also more folders: a variable, a brace, [ ], ** …
const LIVE = /[\uE001-\uE003]/;

/** The words of a segment as the shell would fill them in, and whether each is read with `<`. null: not understood. */
function words(segment: string): { text: string; read: boolean }[] | null {
  const out: { text: string; read: boolean }[] = [];
  let cur: string | null = null;
  let read = false;
  const add = (s: string) => { cur = (cur ?? "") + s; };
  const end = () => { if (cur !== null) { out.push({ text: cur, read }); cur = null; read = false; } };
  for (let i = 0; i < segment.length; i++) {
    const c = segment[i];
    if (c === "\\") { add(segment[++i] ?? ""); continue; }
    if (c === "'") {
      const close = segment.indexOf("'", i + 1);
      if (close < 0) return null;
      add(segment.slice(i + 1, close));
      i = close;
      continue;
    }
    if (c === '"') {
      add("");
      for (i++; segment[i] !== '"'; i++) {
        if (i >= segment.length) return null;
        if (segment[i] === "\\") { add(segment[++i] ?? ""); continue; }
        const v = expansion(segment, i);
        if (v) { add(v.text); i = v.last; } else add(segment[i]);
      }
      continue;
    }
    if (/\s/.test(c)) { end(); continue; }
    if (c === "<" || c === ">") { end(); read = c === "<"; continue; }
    const v = expansion(segment, i);
    if (v) { add(v.text); i = v.last; continue; }
    if (c === "~" && cur === null) {
      const own = /^~(?=[\s/]|$)/.test(segment.slice(i));
      add(own ? HOME : ALL);
      if (!own) while (i + 1 < segment.length && /[^\s/]/.test(segment[i + 1])) i++;
      continue;
    }
    if (c === "*") { if (segment[i + 1] === "*") { add(ALL); while (segment[i + 1] === "*") i++; if (segment[i + 1] === "/") i++; } else add(STAR); continue; }
    if (c === "?") { add(ONE); continue; }
    if (c === "[" && cur === null && /^\[\s/.test(segment.slice(i))) { add(c); continue; }
    if (c === "[" || c === "{") {
      // The simple form ends at its own bracket. Any other: the rest of the word is anything.
      const simple = (c === "[" ? /^\[[^\]\s'"\\]+\]/ : /^\{[^{}\s'"\\]*\}/).exec(segment.slice(i));
      add(ALL);
      if (simple) i += simple[0].length - 1;
      else while (i + 1 < segment.length && /\S/.test(segment[i + 1])) i++;
      continue;
    }
    if (c === "^") { add(ALL); continue; }
    add(c);
  }
  end();
  return out;
}

/** A variable or a substitution ("SUBST", left by extractSubstitutions) at `i`. */
function expansion(s: string, i: number): { text: string; last: number } | null {
  const m = /^(?:\$HOME\b|\$\{HOME\}|PROCSUBST|SUBST|\$\{[^}]*\}|\$\w+|\$[^\s"'/]?)/.exec(s.slice(i));
  if (!m) return null;
  const text = m[0] === "$HOME" || m[0] === "${HOME}" ? HOME : m[0] === "PROCSUBST" ? "/dev/fd/0" : ALL;
  return { text, last: i + m[0].length - 1 };
}

/** The paths that a word can stand for. With no folder known, a relative one can begin anywhere. */
function matcher(word: string, cwd: string | null): RegExp {
  let p = word.normalize("NFKC");
  if (!p.startsWith("/") && !p.startsWith(ALL) && cwd) p = `${cwd}/${p}`;
  if (p.includes(ALL) && p.includes("..")) p = ALL;
  p = path.posix.normalize(p).replace(/^\/System\/Volumes\/Data(?=\/|$)/i, "").replace(/(.)\/$/, "$1") || "/";
  if (/^\/\.vol(\/|$)/.test(p)) p = ALL;
  if (/^(\.\.\/?)+/.test(p)) p = p.replace(/^(\.\.\/?)+/, "") || ".";
  const body = p === "." ? ".*" : p.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
    .replace(/(^|\/)(?=[\uE001\uE002])/g, "$1(?!\\.)")
    .replaceAll(STAR, "[^/]*").replaceAll(ONE, "[^/]").replaceAll(ALL, ".*");
  return new RegExp(`^${p.startsWith("/") || p.startsWith(ALL) ? "" : "(?:.*/)?"}${body}$`, "is");
}

// Heads that print what is in the files they are given.
const READERS = new Set([
  "cat", "bat", "head", "tail", "grep", "rg", "ag", "ack", "awk", "sed", "cut", "sort", "uniq", "tr", "column", "fold", "nl", "rev",
  "diff", "cmp", "comm", "strings", "base64", "xxd", "od", "jq", "yq", "git",
]);

const isLong = (arg: string, ...prefixes: string[]) => prefixes.some((p) => arg.startsWith(p));

/** Does it search whole folders? "here": also the one it is in, when it is given none. */
function searches(head: string, args: string[]): "here" | "given" | null {
  switch (head) {
    case "rg": case "ag": case "ack":
      return "here";
    case "grep":
      return args.some((a) => /^-[^-]*[rRd]/.test(a) || isLong(a, "--r", "--d")) ? "here" : null;
    case "diff":
      return args.some((a) => /^-[^-]*r/.test(a) || isLong(a, "--r")) ? "given" : null;
    case "git": // outside a repository `git diff A B` compares two folders
      if (args.some((a) => isLong(a, "--no-i"))) return "here";
      return args.includes("diff") ? "given" : null;
  }
  return null;
}

// Options that take the next word, so that it is no folder (`rg -A 3 x` names none).
const VALUE_SHORT: Record<string, RegExp> = { grep: /^-[^-]*[eABCmfdD]$/, rg: /^-[^-]*[eABCmgtTfMjrEd]$/ };
/** How many words can be a pattern or a place to search. Too few is the safe way to be wrong. */
function operands(head: string, args: string[]): number {
  const short = VALUE_SHORT[head] ?? /^-[^-]/;
  return args.filter((a, i) => !a.startsWith("-") && !(i > 0 && (short.test(args[i - 1]) || /^--[^=]+$/.test(args[i - 1])))).length;
}

/** Reads names out of a file or a pipe, or can build one in its program. */
function findsNamesItself(head: string, args: string[]): boolean {
  if (["sort", "wc", "du"].includes(head)) return args.some((a) => isLong(a, "--fi"));
  if (head === "awk") return args.some((a) => /ARGV|SYMTAB|ENVIRON|@/.test(a));
  return head === "yq" && args.some((a) => /load/.test(a));
}

/** The folder that `dir` is from `cwd`, if it is there and that can be known. */
function folder(dir: string, cwd: string | null): string | null {
  if (LIVE.test(dir) || dir === "-" || (!dir.startsWith("/") && !cwd)) return null;
  try { return fs.realpathSync(path.resolve(cwd ?? "/", dir)); } catch { return null; }
}

/** A part of a line, and what stands before it: "" (the first), ";" (also a new line), "&&", "||", "|" or "&". */
export interface Part { text: string; op: string }

/**
 * Can this line, in its parts and with its substitutions taken out, open a
 * closed file? `cd` is followed where it is sure to have happened: the shell
 * stays in a folder between calls, so without one the folder is not known.
 */
export function opensClosedFile(parts: Part[]): boolean {
  let cwd: string | null = null;
  let chained = false; // by a cd that only holds as long as the && goes on
  for (const [n, { text, op }] of parts.entries()) {
    if (chained && op !== "&&" && op !== "|") { cwd = null; chained = false; }
    const all = words(text);
    if (!all) return true;
    while (all.length && !all[0].read && /^[A-Za-z_]\w*=/.test(all[0].text)) all.shift();
    const head = all[0]?.read ? "" : (all.shift()?.text.replace(/^.*\//, "") ?? "");
    const args = all.filter((w) => !w.read).map((w) => w.text);

    if (head === "cd") {
      const to = args.filter((a) => !/^-[a-zA-Z]+$/.test(a));
      if (to.length > 1) return true; // `cd OLD NEW` makes up a folder
      const sure = ["", ";", "&&"].includes(op) && !["|", "&"].includes(parts[n + 1]?.op ?? "");
      cwd = sure ? folder(to[0] ?? HOME, cwd) : null;
      chained = op === "&&";
      continue;
    }
    if (findsNamesItself(head, args)) return true;
    let here = cwd;
    if (head === "git") {
      for (let c; (c = args.indexOf("-C")) >= 0; ) here = folder(args.splice(c, 2)[1] ?? "-", here);
    }
    const files = [
      ...all.filter((w) => w.read).map((w) => w.text),
      ...(READERS.has(head) ? args.flatMap((a) => (a.startsWith("-") ? (a.includes("=") ? [a.slice(a.indexOf("=") + 1)] : []) : [a])) : []),
    ].filter((f) => f !== "");
    const through = searches(head, args);
    for (const f of files) {
      const can = matcher(f, here);
      if (CLOSED.some((p) => can.test(p)) || (through && ABOVE.some((p) => can.test(p)))) return true;
    }
    if (through === "here" && operands(head, args) < 2 && (!here || ABOVE.some((p) => p.toLowerCase() === here!.toLowerCase()))) return true;
  }
  return false;
}
