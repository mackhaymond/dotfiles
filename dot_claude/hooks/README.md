# chezmoi-guard (Claude Code native hook)

A single `bun` dispatcher (`chezmoi-guard.ts`) wired into four Claude Code hook
events. It is the Claude Code port of the opencode in-process plugin
(`~/.config/opencode/plugins/chezmoi-guard.ts`) and the codex native-hook port
(`~/.codex/hooks/chezmoi-guard.ts`). It keeps chezmoi the source of truth for
tracked dotfiles by hard-blocking direct edits to managed files and nudging the
agent to commit + push its chezmoi source changes before it stops.

The script is invoked fresh per hook call as
`/Users/mackhaymond/.bun/bin/bun /Users/mackhaymond/.claude/hooks/chezmoi-guard.ts`,
reads the hook JSON from stdin, and branches on `hook_event_name`.

## Behaviors

| Event | Matcher | Behavior |
|---|---|---|
| **PreToolUse** | `Edit\|Write\|MultiEdit\|NotebookEdit\|Bash\|mcp__pty__run\|mcp__pty__spawn_pty` | HARD-BLOCK (1) edit-class tools targeting a chezmoi-**managed** path (exact match), (2) shell commands that write to a managed live file (prefix-aware), and (3) destructive / history-rewriting git against the chezmoi source repo (see the git-hazard table below). Emits `permissionDecision:"deny"`. |
| **PostToolUse** / **PostToolUseFailure** | `Edit\|Write\|MultiEdit\|NotebookEdit\|Bash\|mcp__pty__run\|mcp__pty__spawn_pty` | Bookkeeping. Remembers chezmoi-**source** writes this session made — by command-text heuristics AND by evidence (see *Evidence attribution* below) — and recomputes the dirty set via `git status` (self-healing). Also runs the managed-set TTL refresh. Empty stdout. |
| **UserPromptSubmit** | *(none)* | If session-touched chezmoi source paths are still uncommitted, injects an "uncommitted chezmoi changes" complaint as `additionalContext`. Per-turn analog of opencode's `system.transform`. Also runs the managed-set TTL refresh. |
| **Stop** | *(none)* | If session-touched chezmoi paths are still uncommitted, unpushed, **or `chezmoi status` reports live≠source for a target this session worked on** (what the zsh prompt's `~` glyph shows, scoped to this session), blocks the stop with a continuation prompt (`{"decision":"block","reason":...}`) telling the agent to apply/re-add, commit + push. Loop-guarded. Also runs the managed-set TTL refresh. |

The shell tools are the built-in `Bash` **and** the MCP pty shell
(`mcp__pty__run`, `mcp__pty__spawn_pty`) — on this machine `Bash` is
deny-listed and every shell command goes through `mcp__pty__run`, so the
matcher must name it or the shell guard never runs. `mcp__pty__send_keys` is
not matched by PreToolUse (its `keys`/`text` are keystrokes, not a command
line); it IS matched by PostToolUse, only to notice keys that start chezmoi
work in a pty (see *Commands that outlive their tool call*).

### Evidence attribution (why an opaque writer can't slip past the Stop guard)

The shell-text heuristics only see writes spelled as redirects / `cp` / `mv` /
`sed -i`. On 2026-08-30 a session edited the source tree with a
`python3 - <<'PY' … write_text()` heredoc after `cd $(chezmoi source-path) &&`
(a command substitution the hook cannot expand), left two commits unpushed and
a source edit unapplied — and Stop logged `stop clean`, because `touchedPaths`
was empty. So PostToolUse now ALSO attributes by what changed on disk while
a write-capable shell call RAN — `[startedAt − 2s, now]`, where `startedAt` is
stamped by that call's PreToolUse (`sessions/<key>.calls/<tool_use_id>`;
without a stamp, the last 10 min, never reaching back past the previous
PostToolUse):

1. source working tree: `git status --porcelain -uall` paths whose mtime (for a
   deletion, the parent dir's mtime) is inside the window AND whose content
   differs from the call's PreToolUse snapshot (see *Content and reachability*
   below);
2. source commits: if HEAD moved since last look, every path in `old..new`
   committed inside the window;
3. managed **live** targets whose mtime is inside the window → `liveTouched`.

Edit-class tools never time-attribute (they write exactly their `file_path`,
remembered by name), and neither does a shell command the pty read-only
classifier (`pty-read-only.ts` → `isReadOnlyCommand`) accepts (a leading
`VAR=value` always counts as write-capable: it can point git or a pager at any
program). `PostToolUseFailure` runs the same bookkeeping for shell calls — a
failed command may still have written — but a failed Edit wrote nothing and
claims nothing.

**Commands that outlive their tool call** (`outlivesCall`): a pty `run` that
TIMED OUT or an interrupted shell call (always), and a `spawn_pty`, `cmd &` /
`nohup` / `disown` / `setsid`, `run_in_background`, or keys typed with
`mcp__pty__send_keys` (only when chezmoi-relevant: names chezmoi or its source
tree, opens an editor, or names a managed path — a dev server must not
re-widen anything). These set `lingerUntil = now + 1 h`, during which EVERY
hook event (PostToolUse of any matched tool, UserPromptSubmit, Stop)
attributes continuously since the previous one — the old wide window, only
while something we started may still be writing. `send_keys` is in the
PostToolUse matcher for this alone. Commits are checked by `--since` the
window start, falling back to the newest 50 commits when no HEAD was
remembered, so a session's first write-capable call still sees its commit.

Stop / UserPromptSubmit then run `chezmoi status --recursive=false` over
`liveTouched ∪ target-path(touched sources)` (filtered through a fresh
`chezmoi managed`, since one unmanaged arg aborts `status`) and report any
drifted target; a touched source whose target is drifted is never pruned as
"done" even once committed and pushed. Session-state fields: `lastSeenAt`,
`headSha`, `liveTouched`, `exactPaths`, `lingerUntil`.

**Cross-session claims (2026-10-06).** Until then the window ran from the END
of the previous tool call (or session start), so it spanned model think-time,
the user's idle time and read-only commands; every session got blamed for
whatever other agents wrote meanwhile (four sessions held the same four tmux
files at once). Besides the narrowed window, every path a session certainly
WROTE by name (`exactPaths`: a successful Edit/Write, or a shell segment's
parsed write target — never the all-path-tokens fallback, so
`cat <src>/x > /tmp/y` claims nothing) is published to a ledger shared with the
codex and opencode guards,
`~/.local/state/chezmoi-guard/claims/<sha256(path)[:32]>.json`
`{path, owner: "claude:<sid>"|"codex:<sid>"|"opencode:<root>", at}` (last
writer wins). A claim vouches only for the write it records: before
reporting, a path this session holds only by time evidence is SUPPRESSED (not
deleted — it reports again if the claim lapses) when another session claims
it AND the file's mtime is not later than the claim (`foreignClaimed`). A
write after the claim is not the claimant's, so it stays ours. Claims are
released when their owner's path is committed + pushed (pruned); the 24 h TTL
is only a backstop. A session's own exact claims are never suppressed, nor is
a deleted file. What remains misattributable: a write-capable command of ours
running at the same moment another agent writes a path it never names (e.g.
via its own opaque heredoc). Claude Code itself offers no
per-command file list (as of 2.1.291: PostToolUse carries only stdout,
checkpoints exclude Bash writes, `FileChanged` has no writer attribution).

**Content and reachability (2026-10-15).** A session that only edited two
files was nagged about ~8 others: (1) its `git commit` ran pre-commit, which
stashes and restores every unstaged file in the tree — other agents' dirty
files, same bytes, fresh mtime, inside the commit's window; (2) long
non-chezmoi shell calls the read-only classifier won't vouch for (a 4-minute
tmux polling loop) collected whatever anyone else wrote meanwhile. Now:

- The PreToolUse of a write-capable shell call snapshots the source repo's
  dirty set with a content fingerprint per path (sha1; symlink target; `-` for
  deleted; size+mtime above 5 MB or past a 32 MB per-snapshot budget) into the
  call's stamp file, `{"v":2,"start","cwds","snap":[[rel,fp],…]}`.
  PostToolUse attributes a working-tree path only if it is newly dirty or its
  fingerprint changed (mtime stays as the prefilter). No snapshot (old stamp,
  git failure, >2000 dirty paths) or a lingering window → mtime only.
- A shell call time-attributes only if it names chezmoi (`chezmoiRelevant`)
  or its shell stood, at PreToolUse or PostToolUse, somewhere that reaches
  chezmoi files: inside the source tree, containing it or a managed target
  (`$HOME` and above), or inside a directory that directly holds a managed
  target other than `$HOME` (`~/.config/tmux/**`, `~/.claude/**`). `cd` /
  `pushd` hops and `..` paths in the command count too. The cwd is Bash's
  hook `cwd`, a pty's tmux `pane_current_path` (window in session `agents`
  tagged `@pty_claude_sid` = session_id and `@pty_name`), or spawn_pty's
  `cwd` (default `$HOME`). Unknown anywhere → reachable. Live targets (3)
  keep the mtime test behind this gate.

Tests: `bun test ~/.local/share/chezmoi/dot_claude/hooks/` runs the guard as
a subprocess against a temp repo/state. Its overrides (state/claims/source
dir, chezmoi binary, classifier, tmux stub) are accepted ONLY from a
`--test-env=<abs json path>` argument with absolute-path values — never from
env vars, because bun auto-loads `.env` from the session's project dir.

### Block detail

- **Edit-class** (`Edit`/`Write`/`MultiEdit` -> `file_path`; `NotebookEdit` ->
  `notebook_path`, with a forward-compat fallback to `file_path`): **exact**
  match against the managed-files set. Never prefix — prefix would over-block
  directories.
- **Shell write targets**: **prefix-aware** match (`managed.has(p)` or any
  managed path under `p/`), gated by write-intent heuristics (`>`, `tee`, `cp`,
  `mv`, `rm`, `dd of=`, etc.). `sed`/`perl`/`ruby`/`awk` count as writes ONLY
  with an in-place flag (`sed -i`/`--in-place`, `perl -i`/`-pi`, `ruby -i`,
  `awk -i inplace`) or a `>` redirect at the managed path — bare `sed -n`,
  `awk '{print}' file`, `perl -ne`, `perl -Mstrict`, `ruby -Ilib` are reads
  and pass, and a later `| grep -i` cannot be mistaken for the editor's flag.
  BSD `sed -i ''`'s empty backup-suffix operand is skipped (it is not a
  target; it used to normalize to the cwd and deny everything under `$HOME`).
  A relative target resolves against where the shell stands at that segment
  (`walkSegmentCwds`). It starts at the hook's top-level `cwd` plus where the
  shell really is (Bash: that same `cwd`; `mcp__pty__run`: tmux's
  `pane_current_path` of this session's pty window, since the persistent pty
  keeps every earlier `cd`; `spawn_pty`: its `cwd` param or `$HOME`), and
  every followable `cd`/`pushd` in the command moves it. Followable means:
  - a literal path, relative ones included, with `-P`/`-L`/`-e`/`-@`/`--`
    skipped (bare `cd` = `$HOME`);
  - a literal path that doesn't exist yet, entered when the cd is followed by
    `&&` (`git worktree add ../wt && cd ../wt`). After `;` the cd may fail,
    so the old cwd counts too;
  - `cd "$(git rev-parse --show-toplevel)"`, resolved to the nearest
    ancestor holding `.git` (a filesystem walk, no git fork).

  After `cd ~/code/proj &&` only `~/code/proj` counts. A cd that may not run
  (after `&&` or `||`, or inside if/case/while/until/for/select) moves only
  the rest of its own `&&` chain. Once that chain ends, the old and new cwd
  both count: `[ -d x ] && cd /tmp && git stash` judges `/tmp`, but
  `false && cd /tmp; git stash` judges both. Once a hop can't be
  followed (`cd -`, `cd "$d"`, `cd $X`, `z`, popd, a bare name that isn't an
  existing directory — `cd` is zoxide here) every directory seen so far
  counts, capped at 64 (past that a relative hop is unknown, an absolute one
  still counts). A cd inside `( … )` ends at the `)`, and one behind a single
  `&` or in a pipeline moves only that child shell. Shell code in quotes
  (`bash -c "cd ~/.config/tmux && echo x > tmux.conf"`) is walked the same
  way. So `cd ~/.config/tmux && echo x > tmux.conf`, and `rm tmux.conf` in a
  pty that cd'd there in an earlier call, are both denied. `tee` checks every
  operand, and a redirect glued to the word before it (`echo hi>~/.zshrc`)
  is a target even beside a parsed harmless one.

  What is not this shell's code is not read as commands (2026-12-17 audit:
  ~36 of 46 managed-write denials in 14 days were false). These rules apply to
  the deny decision only; what a session is remembered to have written still
  uses the old, wider reading. If any of this parsing throws, the segment (or
  the whole command) is read the old way: it never fails open.
  - **Operands are shell words** (`shellWords`): quotes removed, and no
    redirection (`cp x ~/.zshrc 2>/dev/null` writes `~/.zshrc`, not
    `2>/dev/null`) or trailing `# comment`.
  - **In-place editors.** The operands of `sed -i` / `perl -i` / `ruby -i` /
    `awk -i inplace` are those words minus options, option arguments and the
    script (`sed`: the `-e`/`-f` argument wherever it stands, else the first
    operand; the word after a bare `-i` is the BSD suffix when empty, and
    otherwise stays an operand; `perl`/`ruby`: the `-e` argument; `awk`:
    `-f`/`-v`/`-F`/`-i` arguments, else the first operand). A word holding an
    unresolved expansion (`$F`, `$D/x.rs`) is never an operand. An operand
    counts only if it is an existing regular file, or a path that doesn't
    exist yet in an existing directory; never a directory. So the `\`, `~`
    and `..` inside `'s/a \&\& b/c/'` are no longer `$PWD`, `$HOME` and its
    parent. A glob operand (`*.conf`, `~/.z*`, `{a,b}.conf`) is matched
    against the managed paths (a pattern with more than 16 `*`/`?`/`[`/`{`
    is not compiled: it matches every managed file in its directory); a `{}`
    operand (`find <dirs> -exec sed -i … {}
    \;`, also `-exec rm {}`) means whatever `find` walks, so its start
    directories are the targets. Quoting that can't be parsed (an
    unterminated quote) falls back to the old reading.
  - **Pattern commands.** The quoted arguments of `grep`/`egrep`/`fgrep`/
    `rg`/`ag`/`sed`/`awk`/`perl`/`ruby`/`jq` are patterns or scripts of that
    program: `grep 'a\|unlink\|9>' f` has no `unlink` and no redirect. Still
    read: a quoted redirect target (`> '/path'`), everything outside the
    quotes, a `"…"` that holds `$(…)` or a backtick (that is shell code:
    `grep "$(cp x ~/.zshrc)" f`), and what an awk/perl/ruby script writes by
    itself to an absolute or `~` path (`print > "/abs/file"`) or sed's
    `w /abs/file`. `[[ x =~ re ]]`: that `~` is not `$HOME`.
  - **Heredoc bodies** are skipped only when ALL of these hold; otherwise the
    body is scanned as shell, as before:
    - the owner — the first word of the simple command before `<<`, after
      `VAR=x` prefixes and `do`/`then`/`else`, with an optional absolute path
      — is on an allowlist of programs that read stdin as data or as a script
      in their own language: `cat`, `tee`, `python*`, `node`, `bun`, `deno`,
      `ruby`, `perl`, `php`, `git`, `gh`, `jq`, `osascript`, `swift`,
      `sqlite3`, `psql`, `mysql`, `curl`, `wc`, the grep/sed/awk family,
      `typst`, `tr`, `cut`, `sort`, `head`, `tail`, `base64`, `xxd`,
      `column`, `pbcopy`. So not a shell, `"$SHELL"`, a function, `{ bash; }`,
      `(bash)`, or `sudo`/`env`/`time`/`nice`/`exec`/`command` wrappers;
    - the header line holds no pipe, no `$SHELL`, and no shell or command
      runner by name (`sh`/`bash`/`zsh`…, `source`, `eval`, `exec`, `xargs`,
      `parallel`, `sudo`, `su`, `ssh`, `env`, `command`, `nohup`, `time`,
      `nice`, `watch`): `cat <<EOF | /bin/bash`, `cat <<EOF > s.sh && bash
      s.sh`;
    - if the heredoc is written to a file (a `>`/`>>` target on the header
      other than `/dev/null`, or the owner is `tee`), nothing after the body
      could run a file: no `sh`/`bash`/`zsh`/`dash`/`ksh`, `source`, `chmod`,
      `make`, `eval`, `exec`, `xargs`, `env`, `command`, `sudo`, `nohup`,
      `time` or `for` word; no `.`, `./x`, `/abs/x`, `~/x`
      or `$X` in command position (an absolute path to an allowlisted
      program, `/usr/bin/python3 f`, is fine); no `<` input redirect. The
      file's name is not compared, so `cat > ${F} <<EOF … EOF⏎bash $F`, `sh
      ./s*` and `cd /tmp/dir && ./s.sh` are all scanned, while notes followed
      by `git status` / `wc -l notes.md` / `python3 /tmp/x.py` are not. A
      heredoc that writes no file (`python3 - <<EOF`) has no such condition;
    - the heredoc is not inside any `$( )` or backticks (what is captured may
      be run later: `s=$(cat <<EOF …); eval "$s"`) nor `bash -c "…"`, and is
      quoted or holds no `$(…)`/backtick itself;
    - a terminator line exists. The delimiter is the whole word after `<<`
      with quotes removed (`<<END-PY`, `<<E"O"F`, `<<\EOF`, `<<EOF!`); with
      no terminator line nothing after the header is taken for data (this
      also un-hides git hazards after `cat <<E-O-F … E-O-F`).

    The header's own redirect (`cat > ~/.zshrc <<EOF`) and the lines after
    the body are read as before, and so is what a skipped perl/ruby body
    writes by itself (`open(F, ">/abs/file")`). Only the first 64 heredocs of
    a command can be skipped.
  - **Copies into a directory.** For `cp`/`ln`/`install`/`rsync` whose last
    operand is an existing directory, the targets are `<dir>/<source name>`
    for each source, when every name can be read from the text (no
    expansion, glob, brace list, trailing `/`, or `host:file`). `cp
    /tmp/proxy.go .` in a directory holding a managed `tmux.conf` passes; `cp
    /tmp/tmux.conf .`, `cp "$f" .`, `rsync -a new/ ./` and `rsync
    host:tmux.conf .` do not.
  - **`cd $VAR`** (and `git worktree remove $VAR`) is resolved when the
    command assigns `VAR` exactly once, to a literal absolute or `~` path,
    before the use, as a command of its own at the top level, after nothing,
    `;`, a newline or `&` (`S=/abs/path;`, `export S=~/x;`). After `&&` the
    assignment only counts for the rest of that `&&` chain — later, the pty's
    old `$S` may be what is used — unless all that precedes it in the chain
    is one `cd` to an existing absolute directory (`cd ~/proj && S=/x; …`).
    Never resolved: after `||`; a prefix assignment (`S=/x cmd`, which also
    counts as a second assignment, except `S=$S cmd` exactly — `S=$S-2`,
    `S=$S.bak`, `S="$S"x` are new values); a second `S=`/`S+=`;
    inside `( )`/`{ }`/`if`/`for`; `for S in`/`read S`/`unset S`; any command
    with `eval`, `source` or `.` (also behind prefix assignments: `S=$S eval
    …`); a `cd $S` inside `{ }` (a function body);
    more than 256 literal assignments in one command. A resolved directory
    that doesn't exist counts only if the command named `$S` before the cd
    (`mkdir -p $S && cd $S`); otherwise the cd is unfollowable. A bare name
    the command itself creates (`mkdir -p sub && cd sub`, `git init r && cd
    r`) is a literal directory, not a zoxide query.
- **Git hazard**: aimed at the chezmoi source repo explicitly (`git -C
  <src>`, `--git-dir=`/`--work-tree=`, `GIT_DIR=` env, `chezmoi git -- ...`),
  or by where the git command runs: each segment is judged by its own cwd
  from the same walk (the session `cwd` and the shell's real cwd, moved by
  the command's cds). So `cd ~/code/proj && git reset --hard` is fine even
  from a pty standing in the source, and `cd .local/share/chezmoi && git
  stash` from `$HOME` is not. A segment whose cwd is unknown — a pty whose cwd
  tmux can't report, or after a hop the walk can't follow (`z chezmoi`,
  `cd -`, `cd $DOTS`, `eval "cd …"`) — is treated as possibly the source: a
  hazard verb there is denied unless the git call names an absolute repo
  (`git -C /abs ...`). Starting the command with a literal `cd /abs/repo &&`
  avoids it, and the deny message says which case applied and to use a
  literal absolute path. Git is recognized as `git`, `\git` or
  `/usr/bin/git`, also right after a backtick, with any global options
  before the verb (`-P`, `--no-optional-locks`, `-c k=v`, `--git-dir=…`).

  Data is not a command. `scanShell` is a single linear lexer pass (quotes,
  `$( )`, `<( )`, backticks, arithmetic, heredocs, comments) that blanks
  data before matching:
  - commit messages: `-m '…'`, `--message=…`, and the
    `-m "$(cat <<'EOF' … EOF)"` idiom;
  - `echo`/`printf` arguments, unless the pipeline feeds `sh`/`bash`/`eval`/
    `source`/`xargs`;
  - a heredoc fed to `cat`/`tee`/`git` that expands nothing, unless its
    output runs (`bash -c "$(cat <<EOF…)"`, `eval "$(cat …)"`,
    `source <(cat …)`, `cat <<EOF | sh`);
  - comments. These are found before continuations are joined, so a trailing
    `\` in a comment doesn't swallow the next line.

  `<<` is a heredoc only in command context, not inside quotes or
  `$(( ))`/`(( ))` (`1 << n` is a shift). Shell code in quotes (`bash -c
  '…'`, `sh -c "…"`, `eval '…'`, `watch '…'`, echo text piped into a shell, or
  any quoted text that cds) is judged as a command of its own from the
  segment's cwd. A search such as `rg 'git reset' dir` is neither. Each scan
  stops at a newline or a closing backtick, so a later line's `-n`/`-f` is
  not read as this git command's flag; backslash-newline continuations
  outside comments are joined.

  | Blocked | Allowed |
  |---|---|
  | `reset`, `rebase`, `merge` (any form) | `add`, `commit`, non-force `push` |
  | `push --force` / `--force-with-lease` / `+ref` / `--mirror` / `--delete` / `-d` / `:ref` / `--prune` | `status`, `diff`, `log`, `show`, `reflog` (show) |
  | `restore` (any form) | `checkout <branch>`, `checkout -b <name>`, `checkout HEAD~1` |
  | `checkout -- <path>`, `checkout .`, `checkout <path-like>`, `checkout -f`/`-p`/`-B`, `checkout <treeish> -- <path>`, `checkout HEAD .` | `clean -n` / `--dry-run` (on the same line, incl. `-nd` / `-n -d`) |
  | `clean -f` / `-d` / `-x` / `--force` (without a dry-run flag) | `stash list`, `stash show` |
  | `stash` (push/pop/apply/drop/clear/bare — anchored to the subcommand, so `stash push -m 'list'` is still blocked) | `switch <branch>`, `switch -c <name>` |
  | `switch -f` / `--force` / `--discard-changes` / `-C` / `--force-create` | `rm <file>`, `rm --cached <file>` (git itself refuses these when the file has uncommitted changes) |
  | `commit --amend` | `branch` (list, `-a`, `-vv`, `--merged`), `branch <new>`, `branch -c` |
  | `rm -r` / `-f` / `--force` / `--recursive`, or a `.`/`..`/`:`/glob operand (incl. with `--cached`) | `worktree list` |
  | `branch -d`/`-D`/`-f`/`-m`/`-M`/`-C`/`--delete`/`--force`/`--move` | |
  | `update-ref`, `read-tree`, `filter-branch`, `filter-repo`, `gc`, `prune` (any form) | |
  | `reflog expire`/`delete`, `worktree remove`, `checkout-index -f`/`--force` | |

  Three forms of blocked verbs lose nobody's work and are allowed in the
  source repo (2026-12-17 audit). The whole argument list must fit; anything
  else stays blocked:

  ```
  git restore (--staged | -S) [-q | --quiet]... [--] <path>...
  git reset [-q | --quiet]... [HEAD] -- <path>...
  git worktree remove [--force | -f]... <abs-path>
  ```

  `<path>` is a plain word: no quote, glob, expansion or `:` pathspec, and not
  `.`/`..`/anything that normalizes to the cwd or above. `git reset` needs the
  `--` (`git reset HEAD a.txt` and `git reset a.txt` could name a commit).
  `<abs-path>` is exactly one absolute path that is under `/private/tmp` or
  `/tmp` after resolving `..` and symlinks, literal or a `$VAR` the command
  assigns once BEFORE the git command (as for `cd $VAR` above; `git worktree
  remove $W; W=/tmp/wt` is denied). Trailing redirections (`2>&1`) are
  ignored. So `git restore <path>`, `--worktree`, `--source`, `-p`,
  `git reset --hard`, `git reset HEAD~1 -- <path>`, `git restore --staged .`
  and `git worktree remove ../wt` are all still denied. The Codex and
  OpenCode ports take the same two unstage forms (their hazard set never held
  `worktree remove`).

  "Path-like" for `checkout` means `.`, `./x`, `~`, anything containing `/`, or
  anything with a file extension — a branch named `feature/x` is therefore
  blocked too (conservative; the deny message says so). A git command that
  demonstrably runs in another repo is never blocked. One that may run in the
  source is: the session `cwd` is the source (kept as a candidate even when a
  pty stands elsewhere), or its cwd is unknown (see above).

### Fail-open

Any parse/read/handler error -> exit 0 with empty stdout (tool allowed). The two
hard blocks depend only on `(tool_input, managed.json)` and the shell's cwd
(tmux, for a pty; unreachable tmux makes a hazard verb STRICTER, never
looser), and never on session state, so a corrupt/locked session file cannot
weaken a block. A broken
bun/chezmoi binary disables the guard silently (by design — never wedge the
agent).

## State files

All runtime state lives under **`/Users/mackhaymond/.claude/.chezmoi-guard/`**
(created lazily; fully disposable; separate from CC's own `~/.claude` state and
from the codex `~/.codex/.tmp/chezmoi-guard` dir — they never share state).

| Path | Purpose |
|---|---|
| `chezmoi-guard.log` | Append-only best-effort debug log (never throws). Rotated once to `chezmoi-guard.log.1` (overwritten) when it exceeds 1 MB. Only deny / continuation / refresh / error lines are written by default; set `CHEZMOI_GUARD_DEBUG=1` in the hook's environment to also get the per-tool-call `pretool`/`posttool`/`userpromptsubmit` lines. |
| `chezmoi-guard.log.1` | Previous log generation. |
| `managed.json` | Managed-set cache `{ version, loadedAt, everLoaded, paths[] }`. TTL 300s steady / 15s cold. `everLoaded` latches true after the first success; a transient failure preserves stale paths and only advances the clock. **Who refreshes it**: PostToolUse, UserPromptSubmit and Stop each check the TTL and re-run `chezmoi managed` when it has lapsed (logged as `managed set refreshed`). PreToolUse only ever reads the cache (it spawns solely on a genuine cold start), so the block decision never waits on a refresh; a file added to chezmoi is guarded within ~5 min of the next tool call. |
| `managed.refresh.lock/` | `mkdir`-based de-dupe lock around the `chezmoi managed` spawn (avoids a cold-start herd). |
| `sessions/<key>.json` | Per-session state `{ version, touchedPaths[], exactPaths[], liveTouched[], lastSeenAt, headSha, continuationFiredAt, continuationCount, updatedAt }`. `key = sanitize(session_id) + "-" + sha256(session_id)[:16]`. |
| `sessions/<key>.calls/<tool_use_id>` | Start stamp (ms) of an in-flight shell call, written by PreToolUse, consumed by PostToolUse. Orphans (denied calls) GC'd after 24 h. |
| `~/.local/state/chezmoi-guard/claims/*.json` | Exact-claims ledger shared with the codex/opencode guards (see *Cross-session claims*). Expired entries GC'd after 24 h. |
| `sessions/<key>.lock/` | Per-session `mkdir` lock + `holder.json {pid,ts}`. Safe stale-break when age > 3s AND the holder pid is dead. |
| `*.tmp` | Orphaned atomic-write temp files (GC'd after 5 min). |

**Subagents share the parent `session_id`**, so parent + N subagents all read and
write the SAME `sessions/<key>.json`. This is intended: the parent Stop sees
dirty paths created by subagents. Continuation enforcement happens ONLY at
top-level **Stop** — `SubagentStop` is deliberately **not** registered (a
subagent cannot meaningfully commit/push mid-parent-task).

**GC**: every invocation runs an opportunistic, best-effort GC that removes
`*.tmp` orphans older than 5 min and `sessions/*.json` older than 7 days. Live
sessions are never touched. Deleting `STATE_DIR` forces a cold managed-set
re-fetch (<=15s) and drops continuation history — nothing else.

## Binaries (hardcoded)

- `bun`: `/Users/mackhaymond/.bun/bin/bun` (all four hook commands).
- `chezmoi`: `/opt/homebrew/bin/chezmoi`, with a PATH fallback to bare `chezmoi`.
  The interactive shell `chezmoi` function wrapper is absent in the
  non-interactive hook subprocess, so the real binary is resolved directly.
- `git`: `/usr/bin/git`.

If `bun` relocates, all four hooks silently fail-open and must be updated
together in `~/.claude/settings.json`.

## Configuration

The four hook groups live in `~/.claude/settings.json` under the `hooks` key.
**Do not edit the live file** — it is generated by the chezmoi `modify_`
script `dot_claude/modify_settings.json.tmpl` (chezmoi replaces the whole
`hooks` key on apply; Claude's own runtime keys like `model`/`effortLevel`
are passed through). Edit the JSON block in that script and `chezmoi apply`.
See OPERATIONS.md, "`modify_` files".

## Activation (manual — do NOT bypass)

Editing `settings.json` does **not** make these hooks fire immediately. Newly
added hook commands are held for review as an anti-tampering safeguard. To
activate, do **one** of:

1. **Restart the Claude Code session** (quit and relaunch), or
2. Run **`/hooks`** in Claude Code and review/approve the new chezmoi-guard
   entries.

Do not run anything that auto-trusts, auto-restarts, or programmatically
dismisses the hooks review — that approval is owned by you.

After activating, confirm with:

```
tail -f /Users/mackhaymond/.claude/.chezmoi-guard/chezmoi-guard.log
```

You should see a `managed set refreshed` line within a few tool calls (and
`deny ...` lines when a block fires). Per-tool-call `pretool`/`posttool` lines
only appear with `CHEZMOI_GUARD_DEBUG=1`.

Changing a hook's **matcher** in `settings.json` (e.g. adding `mcp__pty__run`)
is subject to the same hold-for-review: approve via `/hooks` or restart.

# agent-gate.sh (unattended-usage gate)

Plain `sh`, wired as `PreToolUse` (no matcher, `timeout: 86400`) and
`UserPromptSubmit` (`timeout: 5`). Fails open on any unreadable input and never
signals a process (its predecessor, claude-sleep-guard, SIGSTOPped agents and
broke tabs; removed in 8154d44).

- **DarkWake hold** (`pre-tool`): while `pmset -g systemstate` lacks
  `Graphics` (a DarkWake), loop on `sleep 5` so the agent sleeps with the Mac
  instead of re-sending a ~450k-token context on every background wake
  (2026-10-11: 29% of a week in 15.6 awake minutes). Releases within ~5 s of a
  real wake.
  A DarkWake that something is holding up does not wait: `SleepDisabled 1`
  (Awake's lid protection), or on AC a `PreventSystemSleep` held by Awake or
  `caffeinate -s`. Without that an agent froze for 11 hours on a Mac that was
  up and online with the lid shut (2026-12-17).
- **Weekly reserve**: when this session's account (`.claude.json`
  `oauthAccount`) is mackhaymond@gmail.com and `~/.cache/codexbar-tmux/claude-live.json`
  shows it at >=90% weekly before `resets_at`, return `continue:false`.
  `touch ~/.claude/reserve-override` bypasses until the next reset.

# agent-question.sh (a question or plan answered from the phone)

A Claude Code `PermissionRequest` hook. It opens a question dialog (AskUserQuestion) or a plan dialog
(ExitPlanMode) to the mobile gateway and waits, while the dialog on the Mac stays live: the first answer
wins. It touches no tmux, no screen and no key. What the phone and the gateway do is in
`docs/api-v2.md`, "Questions" and "Signed plans".

## Settings entry

One group in `hooks.PermissionRequest` of Claude's `settings.json` (written here for the chezmoi template):

```json
{
  "matcher": "AskUserQuestion|ExitPlanMode",
  "hooks": [
    {
      "type": "command",
      "command": "AGENT_QUESTION_WAIT=86370 bash '{{ .chezmoi.homeDir }}/.claude/hooks/agent-question.sh'",
      "timeout": 86400
    }
  ]
}
```

- Never `async`: the answer is the hook's output.
- **Two numbers, changed together** (seconds):
  - `timeout`: when Claude Code kills the hook. Its default is 600.
  - `AGENT_QUESTION_WAIT`: when the hook ends by itself and cleans up, counted from its start. Keep it 30 below
    `timeout`. The hook cannot see `timeout`, so it cannot derive it. Unset or not a number of at most 7 digits:
    570, right for the default `timeout`.

  Both are how long the phone can answer. `expires` in `request.json` is the hook's real end, and the phone gets
  it as `expires_at`. After it, the dialog stays open on the Mac.
- Naming ExitPlanMode has a side effect in Claude Code: `/plan` enters plan mode without its sidebar.
- Install the hook and the gateway together. An older gateway sends unsigned plan answers, which are refused.

## When it runs

Only for an interactive Claude in its own tmux pane: the first `claude` above the hook is in the foreground of a
terminal, and `~/.claude/sessions/<pid>.json` says `"kind":"interactive"` and names this `$TMUX_PANE`. Never
for `claude -p` or a subagent.

It fails open: on anything else (another tool, an unknown shape, no `jq`, an unreadable transcript) it
prints nothing and exits 0, and Claude asks on the Mac as it always did.

## Files

`${XDG_STATE_HOME:-~/.local/state}/agent-question/<16 hex>/` (0700, files 0600), there only while the dialog
is open. It appears complete, by a rename.

| File | Written by | What |
| --- | --- | --- |
| `request.json` | hook | `{v:1, id, pane, session_id, tool_name, tool_input, pid, pid_start, claude, session_file, created, expires, call, transcript, can_answer, can_skip}`. `pid_start` is when the hook's process started (`ps -o lstart=`, UTC): with another start, that pid is no longer this hook. `can_skip` is true for a question, false for a plan. For the gateway to read; the hook never reads it back |
| `answer.json` | gateway | the answer, put there by a rename |
| `claimed` | hook | `answer.json`, renamed. Until then the gateway can take the answer back |
| `transcript` | hook | a hard link to the transcript, to notice when another file takes its place |
| `tick` | hook | a pipe nobody writes to; its read timeout is the hook's sleep |

The hook appends one word to `claimed`; the gateway reads it through the file it still holds open.

| Word | Meaning | Gateway |
| --- | --- | --- |
| `printed` | the decision went to Claude. The Mac may still have been first | waits for the call's result in the transcript |
| `rejected` | the answer was not valid. The dialog stays open, on the phone too | 422 `not_answerable` |
| `changed` | the plan's file holds another text now. The hook ends; only the Mac can answer | 409 `prompt_changed` |
| none, directory gone | the dialog was over first | 409 `prompt_changed` |

`answer.json` and `claimed` must be regular files. A link, pipe or directory there is never read or written to.

## Answers

A question: `{"answers":[{"question","labels":["…"],"other"?}]}`, every question once, only labels it has.
Or exactly `{"skip":true}`: Claude is told "The user skipped this question." and goes on. Never for a plan.

A plan: only the request the phone signed.

```json
{ "plan": "approve",
  "signed": { "device": "…", "method": "POST", "path": "/v1/agents/%40299/answer", "timestamp": "…",
              "nonce": "…", "body": "<the exact body>", "confirm_signature": "<base64 DER>" } }
```

Only `signed` counts. The body is
`{"prompt_id","plan":"approve"|"keep_planning","message"?,"plan_sha256","plan_source_sha256"}`.

To take either answer, the hook checks that:

1. the confirm signature (P-256, behind Face ID) over
   `confirm\nPOST\n<path>\n<timestamp>\n<nonce>\n<hex sha256 of body>` is by a paired, not revoked phone of the
   gateway's `devices.json` (`${MOBILE_GATEWAY_STATE:-~/.local/state/mobile-gateway}`);
2. it is at most 2 minutes old;
3. its nonce was in no earlier answer to this dialog, taken or not (kept in the hook's memory);
4. `prompt_id` is this dialog, and `plan_source_sha256` is the hash of the plan the hook has held in memory
   since the dialog opened.

To approve, also that:

5. `plan_sha256`, the hash of the text on the phone, is that of the plan itself, with LF line ends and no
   white space around it. A plan with shortened paths, links or emails fails this;
6. the plan is at most `plan_max` (24000) UTF-16 units. The number stands in the hook and as `PLAN_MAX` in
   `gateway/src/adapters/questions.ts`; a test compares them;
7. Claude named the plan's file (`planFilePath`), and just before the approval that file still holds this
   plan. Claude reads it again after the hook.

"Keep planning" needs only 1 to 4. Its message is trimmed as JavaScript's `trim()` does, like the gateway; with nothing
left, Claude gets the default words. The hook never returns `updatedPermissions`: no rule and no mode is ever
set from the phone.

**What it cannot check:** that he read the plan. The app keeps Approve off until its end was on screen. The hook
knows only that the phone signed the hash of the whole text.

**What it does not stop:** a process of this user that rewrites `devices.json`, this script or Claude's settings,
that types into the terminal, or that changes the plan's file between the last check and Claude's own read.

## When it ends

Silently, with its directory removed: the call's result is in the transcript (answered on the Mac), SIGTERM
(Esc on the Mac), the directory was removed (the gateway cancels), Claude is gone, or its time is up. After
that only the Mac can answer.

A dialog can close without a result there: a plan approved with a cleared context goes on in a new session. So it
also ends when, for 3 ticks, Claude's `sessions/<pid>.json` is gone or names another session, or the transcript
was removed or replaced; in those ticks it takes no answer. The gateway watches the tab as well, and removes the
directory when the dialog is gone from it (`docs/api-v2.md`, "Questions").

The call it waits for is the last matching `tool_use` without a result, unless another message of Claude's or
the user's follows it or it is from before this Claude started: such a call was abandoned. With no call found the
dialog is shown on the phone but not answered there.

It can wait for hours: one tick is a few bash builtins and forks nothing (a test takes the right to fork away
from it). A tick is 0.3 s in the first 10 minutes, then 1 s; always 1 s under bash 3.2.

## Tests

```sh
bash agent-question.test.sh
AGENT_QUESTION_BASH=/bin/bash bash agent-question.test.sh   # macOS's bash 3.2
```

`bun test` in `gateway/` runs the first one too.

**Source of truth.** This hook is developed and tested in `~/code/projects/mobile/gateway/hooks/` (with the
gateway that reads its spool); the copy here is what is installed. Change both together.

**A second writer: `agent-ask`** (`~/.local/bin`), the question tool of the harnesses without one (Codex, agy,
Copilot, Grok). It writes the same `request.json` (`tool_name` AskUserQuestion, one question; its extra
`other` key is a hint nobody reads yet) and claims `answer.json` the same way. Those harnesses have no
session file with a `tool_result`, so `transcript` names its own `<state>/agent-ask/<id>.jsonl`, where it writes
the result line the gateway looks for; kept a day. It also raises the tab to NEEDS YOU while it waits. A change
to these files' format must be made in both.

