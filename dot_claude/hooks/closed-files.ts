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
//
// The two files import each other, so neither may use the other's while it
// loads, only inside functions.
import fs from "node:fs";
import path from "node:path";
import { ALL, ONE, OPEN, STAR, type Word } from "./pty-read-only.ts";

const HOME = process.env.HOME ?? "/Users/mackhaymond";
// A file of any name in a folder that is closed as a whole. (The names that we
// know are listed too, for `cat id*` in a folder that we don't know.)
const ANY = "\uE00F";
const CLOSED = [
  ".local/state/tmux-mcp/user-token", ".local/state/tmux-mcp/token", ".local/state/tmux-pty-mcp/token",
  `.local/state/cua-cred/${ANY}`, `.config/cua-cred/${ANY}`, ".config/mobile-gateway/AuthKey.p8", ".config/mobile-gateway/speech-core.token",
  `.ssh/${ANY}`, ".ssh/id_rsa", ".ssh/id_ed25519", ".aws/credentials", `.gnupg/${ANY}`, ".config/gh/hosts.yml", ".config/rclone/rclone.conf",
  ".claude.json", ".claude/.credentials.json", ".netrc", ".npmrc", ".pypirc", ".git-credentials", ".zsh_history", ".bash_history",
].map((p) => `${HOME}/${p}`);
const CLOSED_FOLDERS = CLOSED.filter((p) => p.endsWith(ANY)).map((p) => path.dirname(p));
// A search through any of these comes by a closed file.
const foldersAbove = (p: string): string[] => (p === "/" ? [] : [path.dirname(p), ...foldersAbove(path.dirname(p))]);
const ABOVE = [...new Set(CLOSED.flatMap(foldersAbove))];

/** In the letters that the disk takes for the same. */
export const asOnDisk = (s: string) => s.normalize("NFKC").replace(/[ßẞ]/g, "ss");

/** An absolute word with the links in its written part followed, and `..` after them. ALL: it can lead anywhere. */
function followed(word: string): string {
  const parts = word.split("/").filter((c) => c && c !== ".");
  let at = "/";
  for (const [i, c] of parts.entries()) {
    if (at === "/" && /^\.(vol|nofollow|resolve)$/i.test(c)) return ALL; // files by number, and the root under another name
    if (OPEN.test(c)) {
      const rest = parts.slice(i);
      return rest.includes("..") || /^\/(Volumes|System\/Volumes)?$/i.test(at) ? ALL : path.posix.join(at, ...rest);
    }
    if (c === "..") { at = path.posix.dirname(at); continue; }
    at = path.posix.join(at, c);
    try { at = fs.realpathSync.native(at); } catch { /* not there: as it is written */ }
  }
  return at.replace(/^\/System\/Volumes\/Data(?=\/|$)/i, "") || "/";
}

/** The paths that a word can stand for, and the folders on the way there. With no folder known, a relative one can begin anywhere. */
function matcher(word: string, cwd: string | null): { path: RegExp; folders: RegExp[] } {
  const hasRoot = (p: string) => p.startsWith("/") || p.startsWith(ALL);
  let p = asOnDisk(word);
  if (!hasRoot(p) && cwd) p = `${cwd}/${p}`;
  if (p.startsWith("/")) p = followed(p);
  else if (p.includes("..") && OPEN.test(p)) p = ALL;
  else p = path.posix.normalize(p).replace(/^(\.\.(\/|$))+/, "").replace(/\/$/, "") || ".";

  const start = hasRoot(p) ? "" : "(?:.*/)?";
  const pattern = (q: string) => new RegExp(`^${start}${q === "." ? ".*" : regexBody(q)}$`, "is");
  const parts = p.split("/");
  const folders = parts.slice(1).map((_, k) => parts.slice(0, k + 1).join("/")).filter(Boolean);
  return { path: pattern(p), folders: folders.map(pattern) };
}
function regexBody(p: string): string {
  return p.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
    .replace(/[\uE001-\uE003]*\uE003[\uE001-\uE003]*/g, ALL) // (a run of them would take the regex for ever)
    .replace(/\uE001+/g, STAR)
    .replace(/(^|\/)(?=[\uE001\uE002])/g, "$1(?!\\.)") // (a glob fits no hidden file)
    .replaceAll(STAR, "[^/]*").replaceAll(ONE, "[^/]").replaceAll(ALL, ".*");
}

// Heads that print names, numbers or what they hold themselves, and nothing of
// the files they are given. Every other one counts as printing those.
const SHOWS_NO_CONTENT = new Set([
  "ls", "echo", "printf", "stat", "find", "file", "tree", "du", "df", "wc", "md5", "md5sum", "shasum", "sha256sum", "locate", "which", "whereis", "type",
  "basename", "dirname", "realpath", "readlink", "pwd", "true", "false", ":", "seq", "test", "[", "sleep", "uname", "hostname", "whoami", "id",
  "env", "printenv", "ps", "uptime", "getconf", "sw_vers", "arch", "groups", "locale", "dig", "host", "nslookup",
  "tmux", "gh", "docker", "brew", "claude", "node", "bun", "python3", "rustc", "swift", "rmk", "rmshare", "rmprint", "rmapi", "lp",
]);

/** Does it search whole folders? "here": also the one it is in, when it is given none. */
function searches(head: string, args: string[]): "here" | "given" | null {
  const has = (...options: string[]) => args.some((a) => options.some((o) => a.startsWith(o)));
  switch (head) {
    case "rg":
      return "here";
    case "grep":
      return has("--r", "--d") || args.some((a) => /^-[^-]*[rRd]/.test(a)) ? "here" : null;
    case "diff": // two folders need no -r
      return "given";
    case "git": // outside a repository `git diff A B` compares two folders
      if (has("--no-i", "--unt", "--git-dir", "--work-tree")) return "here";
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

// What takes names out of a file or a pipe, or can build one in its program.
const FINDS_NAMES: Record<string, RegExp> = {
  sort: /^--fi/, wc: /^--f/, du: /^--f/, tree: /^--(from|info)/, file: /^(-[a-zA-Z]*f|--f)/,
  awk: /ARGV|SYMTAB|ENVIRON|@/, yq: /load|eval\s*\(/,
  jq: /\b(import|include)\b|\uE003/, // (ALL: a part of the program is not there yet)
};

/** The folder that `dir` is from `cwd`, if one can go there and that can be known. As the shell names it, links and all. */
function folder(dir: string, cwd: string | null): string | null {
  if (OPEN.test(dir) || dir === "-" || (!dir.startsWith("/") && !cwd)) return null;
  const to = path.posix.resolve(cwd ?? "/", dir);
  try { fs.accessSync(to, fs.constants.X_OK); return fs.statSync(to).isDirectory() ? to : null; } catch { return null; }
}

/** Git's folder after its `-C`s, and its other arguments. (Only before its subcommand: later -C is another option.) */
function gitFolder(args: string[], cwd: string | null): { here: string | null; args: string[] } {
  const left = [...args];
  let here = cwd;
  for (let k = 0; left[k]?.startsWith("-");) {
    if (left[k] === "-C") here = folder(left.splice(k, 2)[1] ?? "-", here);
    else k++;
  }
  return { here, args: left };
}

/** The program of a part, its arguments, and the files that it gets with `<`. */
function commandOf(words: Word[]): { head: string; args: string[]; read: string[] } {
  const own = [...words];
  while (own.length && !own[0].read && /^[A-Za-z_]\w*=/.test(own[0].text)) own.shift();
  const head = own.length && !own[0].read ? own.shift()!.text.replace(/^.*\//, "") : "";
  const texts = (read: boolean) => own.filter((w) => w.read === read).map((w) => w.text);
  return { head, args: texts(false), read: texts(true) };
}

/** What in an argument can be a file: in an option, what is attached to it (`-ix`, `--file=x`). */
function filesIn(arg: string): string[] {
  if (!arg.startsWith("-")) return [arg];
  return arg.includes("=") ? [arg.slice(2), arg.slice(arg.indexOf("=") + 1)] : [arg.slice(2)];
}

/** Can this command, run in `cwd`, open a closed file? */
function commandOpens(head: string, given: string[], read: string[], cwd: string | null): boolean {
  if (given.some((a) => FINDS_NAMES[head]?.test(a))) return true;
  const { here, args } = head === "git" ? gitFolder(given, cwd) : { here: cwd, args: given };
  const through = searches(head, args);
  for (const file of [...read, ...(SHOWS_NO_CONTENT.has(head) ? [] : args.flatMap(filesIn))]) {
    if (!file) continue;
    const can = matcher(file, here);
    if (CLOSED.some((p) => can.path.test(p))) return true;
    if (can.folders.some((d) => CLOSED_FOLDERS.some((p) => d.test(p)))) return true;
    if (through && ABOVE.some((p) => can.path.test(p))) return true;
  }
  if (through !== "here" || operands(head, args) >= 2) return false;
  const place = here && followed(here).toLowerCase(); // that it is in, and searches
  return !place || ABOVE.some((p) => p.toLowerCase() === place);
}

/** A part of a line, and what stands before it: "" (the first), ";" (also a new line), "&&", "||", "|" or "&". */
export interface Part { words: Word[] | null; op: string }

/**
 * Can this line, in its parts and with its substitutions taken out, open a
 * closed file? `cd` is followed where it is sure to have happened: the shell
 * stays in a folder between calls, so without one the folder is not known.
 */
export function opensClosedFile(parts: Part[]): boolean {
  let cwd: string | null = null;
  let chained = false; // by a cd that only holds as long as the && goes on
  for (const [n, { words, op }] of parts.entries()) {
    if (chained && op !== "&&" && op !== "|") { cwd = null; chained = false; }
    if (!words) return true;
    const { head, args, read } = commandOf(words);
    if (head === "cd") {
      const to = args.filter((a) => !/^-[a-zA-Z]+$/.test(a));
      if (to.length > 1) return true; // `cd OLD NEW` makes up a folder
      const sure = ["", ";", "&&"].includes(op) && !["|", "&"].includes(parts[n + 1]?.op ?? "");
      cwd = sure ? folder(to[0] ?? HOME, cwd) : null;
      chained = op === "&&";
    } else if (commandOpens(head, args, read, cwd)) return true;
  }
  return false;
}
