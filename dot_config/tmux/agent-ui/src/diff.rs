//! `agent-ui diff WINDOW_ID --client <tty>`: one agent's uncommitted diff
//! in a popup. ⌥W then a CAPITAL letter (spaces.conf's `jump` table), the
//! menu's Space d and a click on a sidebar card's diff badge run it.
//!
//! Several agents often share one checkout, so this is NOT the folder's
//! `git diff`: only the files the agent's own transcript says it edited
//! that are still dirty ([`crate::insight`]: `Insight::dirty_files`, the
//! files behind its `+48 −12 · 3f` badge), grouped by repo.
//!
//! - **Which files** ([`files_of`]), first that applies:
//!   1. `AGENT_UI_DIFF_FILES=<file>` (the sidebar's click passes its own
//!      file; tests): the `agent-ui insight-files` format, a work tree on a
//!      line of its own, then its files one per line after a TAB.
//!   2. The publishing sidebar's ([`insight::files_path`], keyed by the
//!      server's `#{start_time}` and `#{socket_path}`,
//!      [`insight::board::server_key`]): while [`insight::board::verified`]
//!      (its lock held and its `.gen` written after a complete pass: ONE
//!      sidebar per server publishes,
//!      [`insight::Board`]), its file is exactly what the badge counted
//!      (attribution history and all), and no file means none dirty. The
//!      sidebar rewrites it only when the list changes, so its age says
//!      nothing; with no publisher alive a file left behind may be stale,
//!      and is not read.
//!   3. Else a one-off [`insight::Engine`] over that window: no attribution
//!      history, only the transcript's last 32 MB, so it may differ from a
//!      badge; the title says ` · unverified`.
//! - **The diff** ([`repo_diff`]), per repo: `git diff --no-renames <base>
//!   -- <files>` (base HEAD; the empty tree in a repo with no commit yet),
//!   then every untracked one as an addition (`git diff --no-index
//!   /dev/null <file>`, found by `git ls-files --others --exclude-standard`),
//!   at most [`UNTRACKED_MAX`] of them and none over [`UNTRACKED_BYTES`]
//!   (a `# untracked, not shown: …` line says which). Pathspecs go in
//!   batches of at most [`ARG_BYTES`] ([`batches`]), never one argv past
//!   ARG_MAX. `--no-optional-locks`, `--literal-pathspecs`, no colour, no
//!   external diff: plain text, written to a private temp file. With more
//!   than one repo each starts with a `# repo <work tree>` line. A git that
//!   fails says `diff: git failed in <root>: <its first error line>`.
//! - **Nothing dirty**: no popup; notify.sh says `d: no uncommitted changes`
//!   (the agent's letter, else its title) on the client. Exit 1.
//! - **The popup**: `display-popup -w 90% -h 85%`, centred on the whole
//!   WezTerm row (`-x` [`POPUP_X`], tmux.conf.tmpl's `@popup_x`), titled
//!   ` d · <title> · +A −R · Nf ` (the border's header line). Its command
//!   opens the temp file, unlinks it, and pages it ([`Pager`]): `delta`
//!   (git's own `core.pager` on this machine, so its `[delta]` config:
//!   side-by-side, line numbers, Catppuccin) through `less -R`, else `less
//!   -R` over the diff in git's default colours ([`colour`]).
//!   `AGENT_UI_DIFF_PAGER=less` forces the fallback. The command and `-d`
//!   are not formats (only `-T` is: its `#` doubled).
//! - **Closing**: no `-E`, so tmux itself closes the popup on Esc (and C-c)
//!   while the pager runs (with `-E` those keys would go to `less`, where a
//!   bare Esc cannot be told from an arrow key's); `q` quits the pager and
//!   the script's last step closes the popup (`display-popup -C -c <tty>`).
//! - **Nothing to look at for long** (2026-12-17: git could take 2 s with no
//!   sign of life): the work runs on a thread; not done [`GRACE`] after the
//!   start, the popup opens on "reading changes…" ([`Gate`]) and its script
//!   waits on a FIFO for the go-ahead, then pages in the same popup. Its
//!   title is the tab's alone (a popup's title is fixed once open): the
//!   stats are the diff's first line ([`stats_line`]). A refusal closes the
//!   popup, then toasts. Esc meanwhile closes it and drops the work.
//! - **The client** is required: tmux would guess one otherwise (and
//!   notify.sh needs it). Without it: stderr, exit 2.
//! - **Blocking**: tmux's `display-popup` client returns when the popup
//!   closes, so this command does too (spawn it detached, or from
//!   `run-shell -b`). A popup already up on the client keeps tmux from
//!   opening another, silently: the temp file still there afterwards (the
//!   popup never ran to unlink it) says so, and `diff: popup could not
//!   open` is said, exit 1. `--after <pid>` (the menu passes its own pid)
//!   first waits for that process, the popup it runs in, to be gone, and
//!   tries once more [`RETRY_AFTER`] later.
//!
//! `--print` prints the popup's tmux argv (one argument per line) instead
//! of running it, and leaves the temp file.

use crate::insight::{self, DiffStat};
use crate::pins::Procs;
use crate::proc;
use crate::sidebar::status::POPUP_X;
use crate::tmux::{Socket, Tmux, Window};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

const USAGE: &str = "usage: agent-ui diff WINDOW_ID --client <tty> [--after <pid>] [--print]";

/// The most pathspec bytes handed to one git command.
pub const ARG_BYTES: usize = 128 << 10;
/// A git command still running after this is killed.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(10);
/// git's empty tree: the base in a repo with no commit yet.
pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
/// Untracked files shown per repo, at most...
pub const UNTRACKED_MAX: usize = 200;
/// ...and none bigger than this.
pub const UNTRACKED_BYTES: u64 = 1 << 20;
/// The line a repo's diff starts with when there are several.
pub const REPO_MARK: &str = "# repo ";
/// The line an untracked file left out gets.
pub const SKIP_MARK: &str = "# untracked, not shown: ";
/// How long `--after` waits for its process to go...
const AFTER_MAX: Duration = Duration::from_secs(3);
/// ...and, the popup refused once, before the one retry.
pub const RETRY_AFTER: Duration = Duration::from_millis(300);

/// The work done within this: no "reading changes…" first (no flicker).
pub const GRACE: Duration = Duration::from_millis(150);
/// How often the early popup's client is looked at while the work runs.
const POLL: Duration = Duration::from_millis(20);

/// The command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Args {
    pub win: String,
    pub client: String,
    pub after: Option<i32>,
    pub print: bool,
}

pub fn parse_args(args: &[String]) -> Result<Args, String> {
    let (mut win, mut client, mut after, mut print) = (None, None, None, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || it.next().cloned().ok_or_else(|| format!("{a} needs a value"));
        match a.as_str() {
            "--client" => client = Some(val()?),
            "--after" => {
                let v = val()?;
                after = Some(v.parse::<i32>().ok().filter(|p| *p > 0).ok_or_else(|| format!("bad pid {v:?}"))?);
            }
            "--print" => print = true,
            w if w.starts_with('@') && win.is_none() => win = Some(w.to_string()),
            _ => return Err(format!("unexpected argument {a:?}")),
        }
    }
    let win = win.ok_or("no window id")?;
    // (Never a guess: tmux would pick some client for the popup.)
    let client = client.filter(|c| !c.is_empty()).ok_or("no --client: whose popup?")?;
    Ok(Args { win, client, after, print })
}

/// One repo's part: its work tree and the files, repo-relative.
pub type Files = Vec<(PathBuf, Vec<String>)>;

/// The `agent-ui insight-files` format back into [`Files`]: a line without
/// a leading TAB starts a repo, a TAB line is one of its files.
pub fn parse_files(text: &str) -> Files {
    let mut out: Files = Vec::new();
    for l in text.lines() {
        match l.strip_prefix('\t') {
            Some(f) if !f.is_empty() => {
                if let Some((_, v)) = out.last_mut() {
                    v.push(f.to_string());
                }
            }
            Some(_) => {}
            None if !l.trim().is_empty() => out.push((PathBuf::from(l), Vec::new())),
            None => {}
        }
    }
    out.retain(|(_, v)| !v.is_empty());
    out
}

/// `rels` cut into runs whose bytes (each path plus its NUL) stay within
/// `max`; a single path longer than that still gets a run of its own.
pub fn batches(rels: &[String], max: usize) -> Vec<&[String]> {
    let mut out = Vec::new();
    let (mut start, mut size) = (0, 0);
    for (i, r) in rels.iter().enumerate() {
        let n = r.len() + 1;
        if i > start && size + n > max {
            out.push(&rels[start..i]);
            (start, size) = (i, 0);
        }
        size += n;
    }
    if start < rels.len() {
        out.push(&rels[start..]);
    }
    out
}

fn git(root: &Path) -> Command {
    let mut c = Command::new("git");
    c.args(["--no-optional-locks", "--literal-pathspecs", "-c", "core.quotepath=off", "-C"])
        .arg(root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0");
    c
}

const DIFF_FLAGS: [&str; 4] = ["--no-color", "--no-ext-diff", "--no-renames", "--no-textconv"];

/// Run one git command: its stdout when its exit status is one of `ok`,
/// else `diff: git failed in <root>: <first stderr line>`.
fn run_git(root: &Path, c: Command, ok: &[i32]) -> Result<String, String> {
    let failed = |why: &str| format!("diff: git failed in {}: {why}", root.display());
    match proc::run(c, None, GIT_TIMEOUT) {
        Ok(o) if o.status.code().is_some_and(|c| ok.contains(&c)) => Ok(o.stdout),
        Ok(o) => Err(failed(o.stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("no reason given").trim())),
        Err(e) => Err(failed(&e.to_string())),
    }
}

/// The untracked (and not ignored) files among `rels`, in `rels`' order.
pub fn untracked(root: &Path, rels: &[String]) -> Result<Vec<String>, String> {
    let mut found = std::collections::HashSet::new();
    for b in batches(rels, ARG_BYTES) {
        let mut c = git(root);
        c.args(["ls-files", "-z", "--others", "--exclude-standard", "--"]).args(b);
        found.extend(run_git(root, c, &[0])?.split('\0').filter(|p| !p.is_empty()).map(String::from));
    }
    Ok(rels.iter().filter(|r| found.contains(*r)).cloned().collect())
}

/// `1.3 MB`.
fn size(n: u64) -> String {
    format!("{:.1} MB", n as f64 / (1 << 20) as f64)
}

/// `root`'s uncommitted diff of `rels`: the tracked files against HEAD (the
/// empty tree with no commit yet), then each untracked one as all added
/// (capped: [`UNTRACKED_MAX`], [`UNTRACKED_BYTES`], a [`SKIP_MARK`] line
/// for each left out). Err: a git that failed.
pub fn repo_diff(root: &Path, rels: &[String]) -> Result<String, String> {
    let mut c = git(root);
    c.args(["rev-parse", "--verify", "-q", "HEAD"]);
    let has_head = proc::run(c, None, GIT_TIMEOUT).is_ok_and(|o| o.ok());
    let base = if has_head { "HEAD" } else { EMPTY_TREE };
    let mut out = String::new();
    for b in batches(rels, ARG_BYTES) {
        let mut c = git(root);
        c.arg("diff").args(DIFF_FLAGS).args([base, "--"]).args(b);
        out.push_str(&run_git(root, c, &[0])?);
    }
    let new = untracked(root, rels)?;
    for (i, f) in new.iter().enumerate() {
        if i == UNTRACKED_MAX {
            out.push_str(&format!("{SKIP_MARK}{} more untracked files\n", new.len() - i));
            break;
        }
        let len = std::fs::metadata(root.join(f)).map_or(0, |m| m.len());
        if len > UNTRACKED_BYTES {
            out.push_str(&format!("{SKIP_MARK}{f} ({})\n", size(len)));
            continue;
        }
        // (--no-index exits 1 when the two differ: that is the answer.)
        let mut c = git(root);
        c.args(["diff", "--no-index"]).args(DIFF_FLAGS).args(["--", "/dev/null", f]);
        out.push_str(&run_git(root, c, &[0, 1])?);
    }
    Ok(out)
}

/// Every repo's diff, one after the other; with more than one repo each
/// starts with a [`REPO_MARK`] line.
pub fn all_diffs(files: &Files) -> Result<String, String> {
    let mut out = String::new();
    for (root, rels) in files {
        let d = repo_diff(root, rels)?;
        if d.is_empty() {
            continue;
        }
        if files.len() > 1 {
            out.push_str(&format!("{REPO_MARK}{}\n", root.display()));
        }
        out.push_str(&d);
    }
    Ok(out)
}

/// A unified diff's lines added and removed (hunk bodies only) and its
/// files (`diff --git` headers, a binary file with no lines; an untracked
/// file left out counts as one, with none).
pub fn stat(diff: &str) -> DiffStat {
    let mut s = DiffStat::default();
    let mut hunk = false;
    for l in diff.lines() {
        if l.starts_with("diff --git ") {
            (s.files, hunk) = (s.files + 1, false);
        } else if let Some(rest) = l.strip_prefix(SKIP_MARK) {
            let more = rest.strip_suffix(" more untracked files").and_then(|n| n.parse::<usize>().ok());
            (s.files, hunk) = (s.files + more.unwrap_or(1), false);
        } else if l.starts_with("@@") {
            hunk = true;
        } else if hunk && l.starts_with('+') {
            s.added += 1;
        } else if hunk && l.starts_with('-') {
            s.removed += 1;
        }
    }
    s
}

/// The diff in git's default colours (bold headers, cyan hunk lines, green
/// additions, red removals) for the `less -R` fallback; a repo's line
/// becomes a magenta rule, a left-out file's a yellow note.
pub fn colour(diff: &str) -> String {
    let mut out = String::with_capacity(diff.len() + diff.len() / 4);
    let mut hunk = false;
    for l in diff.lines() {
        if let Some(root) = l.strip_prefix(REPO_MARK) {
            hunk = false;
            out.push_str(&format!("\x1b[1;35m━━ {root} {}\x1b[m\n", "━".repeat(60)));
            continue;
        }
        let sgr = if l.starts_with(SKIP_MARK) {
            hunk = false;
            "33"
        } else if l.starts_with("diff --git ") {
            hunk = false;
            "1"
        } else if l.starts_with("@@") {
            hunk = true;
            "36"
        } else if !hunk {
            "1"
        } else if l.starts_with('+') {
            "32"
        } else if l.starts_with('-') {
            "31"
        } else {
            ""
        };
        if sgr.is_empty() {
            out.push_str(l);
        } else {
            out.push_str(&format!("\x1b[{sgr}m{l}\x1b[m"));
        }
        out.push('\n');
    }
    out
}

/// Single-quote for /bin/sh. Unlike [`crate::actions::sh_quote`], `#` is
/// left alone: display-popup's command is not a format.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// What pages the diff in the popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pager {
    /// delta over the plain diff, paging through less.
    Delta { delta: PathBuf, less: PathBuf },
    /// less over the diff in git's colours.
    Less(PathBuf),
}

/// `name` on `$PATH`, else in Homebrew's or /usr/local's bin.
pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    path.split(':')
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .chain(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from))
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

impl Pager {
    /// delta when there is one (unless `force_less`), else less.
    pub fn choose(delta: Option<PathBuf>, less: PathBuf, force_less: bool) -> Pager {
        match delta {
            Some(delta) if !force_less => Pager::Delta { delta, less },
            _ => Pager::Less(less),
        }
    }

    /// This machine's: `AGENT_UI_DIFF_PAGER=less` forces the fallback.
    pub fn find() -> Pager {
        let force = std::env::var("AGENT_UI_DIFF_PAGER").is_ok_and(|v| v == "less");
        Pager::choose(which("delta"), which("less").unwrap_or_else(|| "less".into()), force)
    }

    /// The temp file's contents for this pager: the plain diff for delta,
    /// coloured for less.
    pub fn content(&self, diff: &str) -> String {
        match self {
            Pager::Delta { .. } => diff.to_string(),
            Pager::Less(_) => colour(diff),
        }
    }

    /// The popup's shell command: [`page`](Self::page) `file`, then run
    /// `close` (the argv that closes the popup) once the pager quits.
    pub fn script(&self, file: &Path, close: &[String]) -> String {
        format!("{}; {}", self.page(file), quoted(close))
    }

    /// The same before the diff is there ([`Gate`]): say so, wait for a line
    /// on `fifo` (the directory to start in; empty: nothing to show), page
    /// `file` or not, then `close`. (Opening the FIFO, then unlinking it,
    /// says the popup is up. No echo: a key typed meanwhile is the pager's.)
    pub fn early_script(&self, fifo: &Path, file: &Path, close: &[String]) -> String {
        let f = quote(&fifo.to_string_lossy());
        let (r, g, b) = crate::palette::rgb("overlay2");
        format!("exec 3<{f} && rm -f {f}; stty -echo 2>/dev/null; printf '\\033[?25l\\033[38;2;{r};{g};{b}m  reading changes…\\033[m'; \
            read -r d <&3; exec 3<&-; printf '\\033[H\\033[2J\\033[?25h'; \
            [ -n \"$d\" ] && {{ cd \"$d\" 2>/dev/null; {}; }}; {}", self.page(file), quoted(close))
    }

    /// Page `file` (opened, then unlinked, so an Esc that kills the pager
    /// leaves nothing behind).
    fn page(&self, file: &Path) -> String {
        let f = quote(&file.to_string_lossy());
        // -c paints from the top: delta's `navigate` makes less search for
        // the first file at start, which on a diff shorter than the popup
        // otherwise leaves it at the bottom under a screenful of blanks.
        let page = match self {
            // (delta splits $DELTA_PAGER into words itself.)
            Pager::Delta { delta, less } => format!("DELTA_PAGER={} {} --paging=always",
                quote(&format!("{} -R -c --mouse", less.to_string_lossy())), quote(&delta.to_string_lossy())),
            Pager::Less(l) => format!("{} -R -c --mouse", quote(&l.to_string_lossy())),
        };
        format!("exec <{f} && rm -f {f}; {page}")
    }
}

/// `argv` as one shell command.
fn quoted(argv: &[String]) -> String {
    argv.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
}

/// The popup's title: ` d · <title> · +A −R · Nf ` (` · unverified` when
/// the files are the fallback's; `#` doubled: it is a format).
pub fn title(letter: &str, label: &str, s: &DiffStat, verified: bool) -> String {
    format!(" {} · {}{} ", head(letter, label), s.badge(), tail(verified)).replace('#', "##")
}

/// The title of a popup opened before the stats are known.
pub fn early_title(letter: &str, label: &str) -> String {
    format!(" {} ", head(letter, label)).replace('#', "##")
}

/// ...whose diff starts with them.
pub fn stats_line(s: &DiffStat, verified: bool) -> String {
    format!("{}{}\n", s.badge(), tail(verified))
}

/// `d · <title>`.
fn head(letter: &str, label: &str) -> String {
    let label = crate::text::clip(&crate::text::sanitize(label), 48);
    if letter.is_empty() { label } else { format!("{letter} · {label}") }
}

fn tail(verified: bool) -> &'static str {
    if verified { "" } else { " · unverified" }
}

/// `display-popup` (after `tmux -u [-L/-S]`) for `script`: on `client`,
/// 90% × 85%, centred on the whole row, `title` in its border, started in
/// `dir`; no -E (see the module docs).
pub fn popup_args(client: &str, title: &str, dir: &Path, script: &str) -> Vec<String> {
    let mut v: Vec<String> = ["display-popup", "-c", client, "-w", "90%", "-h", "85%", "-x", POPUP_X, "-T", title, "-d"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    v.push(dir.to_string_lossy().into_owned());
    v.push(script.to_string());
    v
}

/// The argv that closes `client`'s popup from inside it, on this server.
pub fn close_argv(tmux: &Tmux, client: &str) -> Vec<String> {
    let mut v = vec![which("tmux").map_or_else(|| "tmux".into(), |p| p.to_string_lossy().into_owned())];
    match &tmux.socket {
        Some(Socket::Name(n)) => v.extend(["-L".into(), n.clone()]),
        Some(Socket::Path(p)) => v.extend(["-S".into(), p.clone()]),
        None => {}
    }
    v.extend(["display-popup".into(), "-C".into(), "-c".into(), client.to_string()]);
    v
}

/// What the messages call the window: its letter, else its title.
fn name_of(w: &Window) -> String {
    if w.key.trim().is_empty() { w.label.clone() } else { w.key.trim().to_string() }
}

/// Where the files come from (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `AGENT_UI_DIFF_FILES`.
    Given,
    /// A live sidebar's file (or its absence: none dirty).
    Sidebar,
    /// A one-off engine: unverified.
    Engine,
}

/// Which [`Source`] to read, from `$AGENT_UI_DIFF_FILES` being set and a
/// live publisher's files being there ([`insight::board::verified`]).
pub fn source(given: bool, published: bool) -> Source {
    if given {
        Source::Given
    } else if published {
        Source::Sidebar
    } else {
        Source::Engine
    }
}

/// A file in the insight-files format; a missing one is no files.
pub fn read_files(p: &Path) -> Result<Files, String> {
    match std::fs::read_to_string(p) {
        Ok(t) => Ok(parse_files(&t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("diff: {}: {e}", p.display())),
    }
}

/// The window's dirty touched files, and whether they are verified (the
/// badge's own: not the [`Source::Engine`] fallback). Err: why not.
fn files_of(tmux: &Tmux, w: &Window) -> Result<(Files, bool), String> {
    let given = std::env::var("AGENT_UI_DIFF_FILES").ok().filter(|p| !p.is_empty());
    if w.state.is_empty() && given.is_none() {
        return Err(format!("{}: not an agent", name_of(w)));
    }
    // (The server's insight key: its start time and socket path,
    // insight::board::server_key.)
    let info = tmux.run(&["display-message", "-p", "#{start_time}\t#{socket_path}"]).ok().filter(|o| o.ok());
    let info = info.map(|o| o.stdout.trim_end().to_string()).unwrap_or_default();
    let key = info.split_once('\t').filter(|(s, _)| !s.is_empty()).map(|(s, p)| insight::board::server_key(s, p));
    let published = key.as_deref().is_some_and(|k| insight::board::verified(&insight::files_dir(), k));
    match source(given.is_some(), published) {
        Source::Given => read_files(Path::new(given.as_deref().unwrap_or_default())).map(|f| (f, true)),
        Source::Sidebar => read_files(&insight::files_path(key.as_deref().unwrap_or_default(), &w.id)).map(|f| (f, true)),
        Source::Engine => {
            let mut snap = tmux.snapshot();
            snap.windows.retain(|r| r.id == w.id);
            let all = insight::Engine::home().update(&snap, crate::text::now());
            let i = all.get(&w.id).ok_or_else(|| format!("{}: no transcript to read", name_of(w)))?;
            Ok((insight::by_repo(&i.dirty_files), false))
        }
    }
}

/// notify.sh (`$NOTIFY_SH`, else the scripts directory's) on `client`;
/// `#` doubled, notify.sh expands formats.
pub(crate) fn notify(tmux: &Tmux, client: &str, kind: &str, text: &str) {
    let script = std::env::var("NOTIFY_SH").ok().filter(|s| !s.is_empty())
        .map_or_else(|| crate::actions::scripts_dir().join("notify.sh"), PathBuf::from);
    let mut c = Command::new(script);
    c.args(["-c", client, "-k", kind, "--", &text.replace('#', "##")]);
    tmux.script_env(&mut c);
    let _ = proc::run(c, None, Duration::from_secs(5));
}

/// Wait (at most [`AFTER_MAX`]) for `pid` to be gone, then a beat for tmux
/// to take its popup down.
fn wait_gone(pid: i32) {
    let end = Instant::now() + AFTER_MAX;
    while crate::pins::LiveProcs.alive(pid) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(60));
}

/// A new temp name ending in `ext`.
fn temp_name(ext: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    std::env::temp_dir().join(format!("agent-ui-diff-{}-{nanos}{ext}", std::process::id()))
}

/// `text` in the new private (0600) file `p`.
fn write_private(p: &Path, text: &str) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(p)?;
    f.write_all(text.as_bytes())
}

/// A new private temp file holding `text`.
fn temp_file(text: &str) -> std::io::Result<PathBuf> {
    let p = temp_name(".diff");
    write_private(&p, text)?;
    Ok(p)
}

extern "C" {
    fn mkfifo(path: *const std::os::raw::c_char, mode: std::os::raw::c_uint) -> i32;
}

/// What an early popup waits at: a private directory with the FIFO its
/// script reads one line from ([`Pager::early_script`]) and the diff beside
/// it. Gone on drop.
struct Gate {
    dir: PathBuf,
    /// The FIFO, held open both ways: the line keeps until it is read, and
    /// this process gone is an end of file (nothing to show).
    line: std::fs::File,
}

impl Gate {
    fn new() -> std::io::Result<Gate> {
        use std::os::unix::{ffi::OsStrExt, fs::DirBuilderExt};
        let dir = temp_name(".d");
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        let fifo = dir.join("go");
        let open = || {
            let c = std::ffi::CString::new(fifo.as_os_str().as_bytes())?;
            // SAFETY: a NUL-terminated path.
            if unsafe { mkfifo(c.as_ptr(), 0o600) } != 0 {
                return Err(std::io::Error::last_os_error());
            }
            std::fs::OpenOptions::new().read(true).write(true).open(&fifo)
        };
        match open() {
            Ok(line) => Ok(Gate { dir, line }),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    }

    fn fifo(&self) -> PathBuf {
        self.dir.join("go")
    }

    fn file(&self) -> PathBuf {
        self.dir.join("diff")
    }

    /// The popup's script ran (it unlinked the FIFO).
    fn ran(&self) -> bool {
        !self.fifo().exists()
    }

    /// The go-ahead: page `text`, started in `dir`; None: nothing to show.
    fn go(&mut self, page: Option<(&str, &Path)>) -> std::io::Result<()> {
        let at = match page {
            Some((text, dir)) => {
                write_private(&self.file(), text)?;
                dir.to_string_lossy().into_owned()
            }
            None => String::new(),
        };
        self.line.write_all(format!("{at}\n").as_bytes())
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// What the work came to: the diff, or the toast (text, kind) in its place.
type Done = Result<Ready, (String, &'static str)>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Ready {
    diff: String,
    stat: DiffStat,
    verified: bool,
    /// Where the pager starts: the first repo.
    dir: PathBuf,
    letter: String,
    label: String,
}

enum News {
    /// The tab's letter and label, known early.
    Tab(String, String),
    Done(Done),
}

/// The snapshot, the files and all the git work, for window `win`.
fn work(tmux: &Tmux, win: &str, tell: &Sender<News>) -> Done {
    let warn = |m: String| (m, "warn");
    let snap = tmux.snapshot();
    let w = snap.rows(win).next().ok_or_else(|| warn(format!("diff: {}", crate::actions::PANE_GONE)))?;
    let (letter, label) = (w.key.trim().to_string(), w.label.clone());
    let _ = tell.send(News::Tab(letter.clone(), label.clone()));
    let (files, verified) = files_of(tmux, w).map_err(warn)?;
    let diff = all_diffs(&files).map_err(warn)?;
    let stat = stat(&diff);
    if stat.files == 0 {
        return Err((format!("{}: no uncommitted changes", name_of(w)), "info"));
    }
    let dir = files.first().map_or_else(|| "/".into(), |(r, _)| r.clone());
    Ok(Ready { diff, stat, verified, dir, letter, label })
}

/// The work's news up to `until` (None: until it is done): its result, or
/// None while it is still out. `tab` takes the tab's name on the way.
fn news(rx: &Receiver<News>, until: Option<Instant>, tab: &mut Option<(String, String)>) -> Option<Done> {
    loop {
        let got = match until {
            Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(News::Tab(k, l)) => *tab = Some((k, l)),
            Ok(News::Done(d)) => return Some(d),
            Err(RecvTimeoutError::Timeout) => return None,
            Err(RecvTimeoutError::Disconnected) => return Some(Err(("diff: it died reading the changes".into(), "warn"))),
        }
    }
}

/// How an early popup ended.
enum Early {
    /// It came up and has closed: with the work's result, or None when he
    /// closed it before there was one.
    Shown(Option<Done>),
    /// tmux never opened it (another popup up): the result, if in.
    Never(Option<Done>),
}

/// The popup on "reading changes…" (tried `tries` times), the work's result
/// handed to it when it lands; returns once it has closed.
fn early(tmux: &Tmux, client: &str, pager: &Pager, tab: &(String, String), rx: &Receiver<News>, tries: u32) -> Early {
    let Ok(mut gate) = Gate::new() else { return Early::Never(None) };
    let script = pager.early_script(&gate.fifo(), &gate.file(), &close_argv(tmux, client));
    let argv = popup_args(client, &early_title(&tab.0, &tab.1), Path::new("/"), &script);
    let mut done: Option<Done> = None;
    for n in 0..tries {
        if n > 0 {
            std::thread::sleep(RETRY_AFTER);
        }
        let mut c = tmux.command();
        c.args(&argv);
        let Ok(mut popup) = c.spawn() else { break };
        while let Ok(None) = popup.try_wait() {
            if done.is_some() {
                let _ = popup.wait();
                break;
            }
            done = news(rx, Some(Instant::now() + POLL), &mut None);
            match &done {
                None => {}
                Some(Ok(r)) => {
                    let text = stats_line(&r.stat, r.verified) + &r.diff;
                    if let Err(e) = gate.go(Some((&pager.content(&text), &r.dir))) {
                        done = Some(Err((format!("diff: {e}"), "warn")));
                        let _ = gate.go(None);
                    }
                }
                Some(Err(_)) => {
                    let _ = gate.go(None);
                }
            }
        }
        if gate.ran() {
            return Early::Shown(done);
        }
    }
    Early::Never(done)
}

/// Raise the popup (`argv`) and wait for it to close: true if it ran (its
/// script unlinked `file`), false if tmux never opened it.
fn show(tmux: &Tmux, argv: &[String], file: &Path) -> bool {
    let mut c = tmux.command();
    c.args(argv);
    // (tmux's own status is not success when Esc closed the popup.)
    let _ = c.status();
    !file.exists()
}

/// The subcommand. Exit 0 shown (or printed), 1 nothing to show / refused
/// (said through notify.sh), 2 usage.
pub fn run(tmux: Tmux, args: &[String]) -> ExitCode {
    let a = match parse_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("agent-ui diff: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let client = a.client.as_str();
    let refuse = |m: String, kind: &str| {
        eprintln!("agent-ui diff: {m}");
        notify(&tmux, client, kind, &m);
        ExitCode::from(1)
    };
    let (tx, rx) = mpsc::channel();
    let grace = Instant::now() + GRACE;
    {
        let (tmux, win) = (tmux.clone(), a.win.clone());
        std::thread::spawn(move || {
            let d = work(&tmux, &win, &tx);
            let _ = tx.send(News::Done(d));
        });
    }
    if let Some(pid) = a.after.filter(|_| !a.print) {
        wait_gone(pid);
    }
    let pager = Pager::find();
    let mut tab = None;
    let mut done = news(&rx, (!a.print).then_some(grace), &mut tab);
    if done.is_none() {
        let tab = tab.take().unwrap_or_else(|| (String::new(), "diff".into()));
        match early(&tmux, client, &pager, &tab, &rx, if a.after.is_some() { 2 } else { 1 }) {
            Early::Shown(Some(Err((m, kind)))) => return refuse(m, kind),
            Early::Shown(_) => return ExitCode::SUCCESS,
            // (Once more below, when the work is done.)
            Early::Never(d) => done = d,
        }
    }
    let r = match done.or_else(|| news(&rx, None, &mut tab)) {
        Some(Ok(r)) => r,
        Some(Err((m, kind))) => return refuse(m, kind),
        None => return refuse("diff: no answer".into(), "warn"),
    };
    let file = match temp_file(&pager.content(&r.diff)) {
        Ok(f) => f,
        Err(e) => return refuse(format!("diff: {e}"), "warn"),
    };
    let script = pager.script(&file, &close_argv(&tmux, client));
    let argv = popup_args(client, &title(&r.letter, &r.label, &r.stat, r.verified), &r.dir, &script);
    if a.print {
        let mut out = std::io::stdout().lock();
        for x in &argv {
            let _ = writeln!(out, "{x}");
        }
        return ExitCode::SUCCESS;
    }
    let mut ran = show(&tmux, &argv, &file);
    if !ran && a.after.is_some() {
        std::thread::sleep(RETRY_AFTER);
        ran = show(&tmux, &argv, &file);
    }
    if ran {
        return ExitCode::SUCCESS;
    }
    let _ = std::fs::remove_file(&file);
    refuse("diff: popup could not open".into(), "warn")
}

#[cfg(test)]
mod tests;
