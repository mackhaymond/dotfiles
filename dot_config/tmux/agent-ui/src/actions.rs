//! Everything that changes something: moves, park/unpark, close, peek, the
//! watcher restart. Shells out exactly like agent-roster.py does, so the
//! scripts stay the one implementation of each move:
//!
//! | action            | runs                                                     | Python            |
//! |-------------------|----------------------------------------------------------|-------------------|
//! | go to a window    | `bash agent-jump.sh goto <tty> <win> <session>` (10 s)   | `Roster.go/jump`  |
//! | go to a parked one| `tmux run-shell -b "stash.sh unstash <win> <tty>"`       | `Roster.go`       |
//! | go to a stashed entry | `run-shell -b "closed-tabs.sh reopen <sess> <tty> <id>"` | (none)        |
//! | go to a pending one| `tmux run-shell -b "space.sh pending-open <win> <tty>"` | (none)            |
//! | next              | `bash agent-jump.sh next <tty>`                          | `Roster.jump`     |
//! | back (⌥X)         | `bash nav.sh back <tty>` (docs/nav.md)                   | (none)            |
//! | go to a space     | goto on its HOME window (else its active one), there     | `Strip.click`     |
//! | park              | `run-shell -b "stash.sh stash <win>"`                    | `Roster.act` H    |
//! | close             | `run-shell -b "closed-tabs.sh close --ask-space <tty> <pane>"` (agent pane) | `Roster.act` x |
//! | discard (parked)  | `run-shell -b "stash.sh kill-many <win>"`                | `Roster.act` x    |
//! | discard (entry)   | `run-shell -b "closed-tabs.sh unpin <id>"` (→ the backlog) | (none)          |
//! | snooze            | `run-shell -b "snooze.sh menu <tty> <w:@N or p:id>"` (after the popup) | (none) |
//! | restart watcher   | `run-shell -b "bash agent-tab-watcher.sh"`               | `Roster.act` r    |
//! | peek              | `capture-pane -p -e -J -S -N -t <agent pane>`            | `peek_lines`      |
//!
//! Every action that names a window re-checks it against the CURRENT
//! snapshot first (a row may come from a frame drawn before the latest
//! refresh): gone → [`PANE_GONE`]; no longer in the session the row showed
//! (parked or unparked meanwhile) → [`TAB_MOVED`], and nothing runs.
//!
//! A STASHED entry ([`crate::stashed`]: a pinned closed-tabs.sh history
//! line, no window) is a parked row whose window id is
//! `entry:<id>`; it is never re-checked against the snapshot (it has no
//! window): closed-tabs.sh says "nothing to reopen" for one gone meanwhile.
//!
//! "Never guess which pane": `x` closes the pane running the agent, matched
//! by TTY against `ps` like the watcher, never by pane_current_command (codex
//! via npm shows up as `node`). A split window where no pane, or several and
//! none of them active, runs an agent is refused with [`PANE_UNSURE`].

use crate::ansi::{self, StyledLine};
use crate::proc::{self, RunError};
use crate::tmux::{Snapshot, Tmux, Window, HOLD, US};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

pub const PANE_GONE: &str = "that window is gone";
pub const PANE_UNSURE: &str = "can't tell which pane is the agent · close it from the tab";
/// The Python adds the key to press again: "that tab moved · press x again"
/// (close/park) or "that tab moved · pick it again" (go).
pub const TAB_MOVED: &str = "that tab moved";
/// agent-roster.py `PEEK_LINES`.
pub const PEEK_LINES: usize = 15;
/// agent-roster.py `Roster.jump`'s timeout.
pub const JUMP_TIMEOUT: Duration = Duration::from_secs(10);
/// agent-roster.py `WATCHER_STALE`: same grace as ensure_watcher.
pub const WATCHER_STALE: f64 = 30.0;

/// The installed scripts directory: `$AGENT_UI_SCRIPTS`, else
/// `~/.config/tmux/scripts` (agent-roster.py `SCRIPTS`).
pub fn scripts_dir() -> PathBuf {
    if let Ok(d) = std::env::var("AGENT_UI_SCRIPTS") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".config/tmux/scripts")
}

/// Single-quote for /bin/sh, and double every `#` because run-shell expands
/// its command as a tmux format first.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''").replace('#', "##"))
}

/// The watcher's pidfile (agent-roster.py `PIDFILE`).
pub fn watcher_pidfile() -> PathBuf {
    let base = std::env::var("TMPDIR").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/tmp".into());
    PathBuf::from(base).join(format!("agent-tab-watcher.{}.pid", crate::tmux::uid()))
}

/// agent-roster.py `watcher_age`: seconds since the watcher touched its
/// pidfile, None when there is none.
pub fn watcher_age() -> Option<f64> {
    let m = std::fs::metadata(watcher_pidfile()).ok()?.modified().ok()?;
    let age = std::time::SystemTime::now().duration_since(m).map(|d| d.as_secs_f64()).unwrap_or(0.0);
    Some(age)
}

/// None while the watcher is healthy; else "not running" / "stalled 42s"
/// (the popup's banner words; the strip says "off" / "stalled").
pub fn watcher_problem(age: Option<f64>) -> Option<String> {
    match age {
        None => Some("not running".into()),
        Some(a) if a > WATCHER_STALE => Some(format!("stalled {}s", a as i64)),
        _ => None,
    }
}

/// agent-roster.py `is_agent_comm`: a ps comm whose basename is claude,
/// codex, opencode, copilot (GitHub Copilot CLI) or agy (Antigravity CLI),
/// Claude's version-named binary ("2.1.291"), or a [`is_grok_comm`] one.
pub fn is_agent_comm(comm: &str) -> bool {
    let base = comm.rsplit('/').next().unwrap_or(comm);
    if matches!(base, "claude" | "codex" | "opencode" | "copilot" | "agy") || is_grok_comm(base) {
        return true;
    }
    let parts: Vec<&str> = base.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// agent-roster.py `GROK_COMM` (`^grok(-(macos|linux|windows)-[a-z0-9_]+)?$`):
/// a basename that is the Grok Build CLI, `grok` (the `~/.grok/bin` symlink)
/// or its real binary (`grok-macos-aarch64`). The os is one of the three, so
/// `grok-mcp-server` is not it. Never `agent`, the same binary's other, too
/// generic, name.
pub fn is_grok_comm(base: &str) -> bool {
    let Some(rest) = base.strip_prefix("grok") else { return false };
    if rest.is_empty() {
        return true;
    }
    let Some((os, arch)) = rest.strip_prefix('-').and_then(|r| r.split_once('-')) else { return false };
    matches!(os, "macos" | "linux" | "windows")
        && !arch.is_empty()
        && arch.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The Grok TUI rule (agent-pause.py `grok_tui_args`, the watcher's own,
/// ported identically): `argv` (argv[0] first) is the interactive TUI, an
/// agent, unless it runs a headless turn (`-p`/`--single`/`--prompt-*`),
/// asks for help or the version, or its first bare word names a non-TUI
/// subcommand (`grok agent stdio`, `grok sessions`). The [`GROK_VALUE_OPTS`]
/// take a value; [`GROK_OPTIONAL_VALUE`] take one only when the next word
/// is not a flag nor a subcommand. Any word starting with `-` (a bare `-`
/// too) is a flag, never the first word. `grok`, `grok "fix x"`, `grok -c`,
/// `grok -r ID`, `grok dashboard`: the TUI.
///
/// This port reads the REAL argv (`KERN_PROCARGS2`, [`crate::pins::Procs`]),
/// so a quoted prompt is one word; the bash and Python ports are moving off
/// splitting `ps -o args` on whitespace to the real argv as well.
///
/// Amendment (v2): a subcommand-word "no" is overruled by a session record
/// ([`grok_tui`]); a headless flag never is.
pub fn grok_tui_args(argv: &[String]) -> bool {
    grok_argv_verdict(argv) == GrokArgs::Tui
}

/// What a Grok argv alone says ([`grok_tui_args`]'s rule, one step finer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrokArgs {
    /// The interactive TUI.
    Tui,
    /// A headless turn, help or the version: never an agent.
    Headless,
    /// Its first bare word names a non-TUI subcommand: no agent, unless the
    /// pid has a session record ([`grok_tui`]).
    Subcommand,
}

/// The Grok TUI rule with the v2 amendment: [`GrokArgs::Tui`], or a
/// [`GrokArgs::Subcommand`] verdict whose pid has a session record
/// (`has_record`: its `grok-<pid>.json` resurrect record, which
/// grok-session-track.sh writes at SessionStart and no utility subcommand
/// ever fires, or its row in Grok's `active_sessions.json`). `ps -o args`
/// loses quoting (`grok "help me"` reads as `grok help me`), so the record
/// is what tells; a headless flag stays a firm no. `has_record` is only
/// asked when it matters.
pub fn grok_tui(argv: &[String], has_record: impl FnOnce() -> bool) -> bool {
    match grok_argv_verdict(argv) {
        GrokArgs::Tui => true,
        GrokArgs::Headless => false,
        GrokArgs::Subcommand => has_record(),
    }
}

/// [`GrokArgs`] for `argv` (argv[0] first). A single-dash word starting
/// with `-p`, `-h` or `-v` is headless / help / version even with its value
/// glued on (clap: `-phi`, `-p=hi`, `-hx`). `--` only ends the option scan:
/// a subcommand word before it still decides (`grok mcp add x -- -y srv`).
pub fn grok_argv_verdict(argv: &[String]) -> GrokArgs {
    let (mut i, mut first): (usize, Option<&str>) = (1, None);
    while i < argv.len() {
        let w = argv[i].as_str();
        if w == "--" {
            break;
        }
        if w.starts_with('-') {
            let glued = w.contains('=');
            let name = if w.starts_with("--") { w.split('=').next().unwrap_or(w) } else { w };
            let short_headless = !w.starts_with("--") && ["-p", "-h", "-v"].iter().any(|f| w.starts_with(f));
            if short_headless || GROK_HEADLESS.contains(&name) {
                return GrokArgs::Headless;
            }
            if GROK_VALUE_OPTS.contains(&name) && !glued {
                i += 2;
                continue;
            }
            if GROK_OPTIONAL_VALUE.contains(&name)
                && !glued
                && argv.get(i + 1).is_some_and(|n| !n.starts_with('-') && !GROK_NOT_TUI.contains(&n.as_str()))
            {
                i += 2;
                continue;
            }
        } else if first.is_none() {
            first = Some(w);
        }
        i += 1;
    }
    if first.is_some_and(|f| GROK_NOT_TUI.contains(&f)) {
        GrokArgs::Subcommand
    } else {
        GrokArgs::Tui
    }
}

/// Grok options that take a value ([`grok_tui_args`]).
pub const GROK_VALUE_OPTS: [&str; 26] = [
    "--add-dir", "--agent", "--agents", "--allow", "--cwd", "--debug-file", "--deny", "--disallowed-tools",
    "--json-schema", "--leader-socket", "-m", "--model", "--max-turns", "--output-format", "--permission-mode",
    "--reasoning-effort", "--effort", "--rules", "-s", "--session-id", "--sandbox", "--system-prompt-override",
    "--system-prompt", "--tools", "--worktree-ref", "--ref",
];
/// Grok options whose value is optional: `-r [ID]`, `-w [NAME]`.
pub const GROK_OPTIONAL_VALUE: [&str; 4] = ["-r", "--resume", "-w", "--worktree"];
/// Grok flags that make it no agent: a headless turn, help, the version.
pub const GROK_HEADLESS: [&str; 8] = ["-p", "--single", "--prompt-file", "--prompt-json", "-h", "--help", "-v", "--version"];
/// Grok's first words that are no TUI: its daemons and utility commands.
pub const GROK_NOT_TUI: [&str; 26] = [
    "agent", "leader", "worker", "clone", "completions", "doctor", "du", "disk-usage", "export", "help", "inspect",
    "login", "logout", "mcp", "memory", "models", "plugin", "sessions", "setup", "trace", "update", "usage", "version",
    "v", "worktree", "wrap",
];

/// agent-roster.py `comm_kind`: the `@agent_kind` an [`is_agent_comm`] comm
/// names: codex, opencode, grok, copilot, agy, else claude.
pub fn comm_kind(comm: &str) -> &'static str {
    match comm.rsplit('/').next().unwrap_or(comm) {
        "codex" => "codex",
        "opencode" => "opencode",
        "copilot" => "copilot",
        "agy" => "agy",
        b if is_grok_comm(b) => "grok",
        _ => "claude",
    }
}

/// The `list-panes` format [`pick_agent_pane`] reads: id, tty, active, the
/// dashboard mark ([`crate::tmux::DASH_OPTION`]) and the home-shell mark
/// (`@space_home_pane`: [`is_home_pane`]).
pub fn pane_rows_format() -> String {
    ["#{pane_id}", "#{pane_tty}", "#{pane_active}", "#{@space_dash_pane}", "#{@space_home_pane}"].join(&US.to_string())
}

/// The rows of a `list-panes` ([`pane_rows_format`], or the Python's three
/// fields) that can be the agent: a space's DASHBOARD pane never is.
fn pane_rows(panes_text: &str) -> Vec<Vec<&str>> {
    panes_text
        .lines()
        .filter(|l| matches!(l.matches(US).count(), 2..=4))
        .map(|l| l.split(US).collect::<Vec<_>>())
        .filter(|r| r.get(3).is_none_or(|d| d.is_empty() || *d == "0"))
        .collect()
}

/// agent-roster.py `pick_agent_pane`: the pane `x` closes → Ok(pane_id) or
/// Err(why). `panes_text`: `list-panes -F pane_id US pane_tty US pane_active
/// [US @space_dash_pane]` (dashboard panes are left out first);
/// `ps_text`: `ps -ax -o tty=,comm=` (None when not needed or it failed);
/// `kind`: the window's `@agent_kind` ("" when unknown).
///
/// An `opencode` comm counts only when `kind` is opencode (`opencode serve`
/// in a split beside a claude must not be what `x` closes), a `grok` one
/// only when `kind` is grok (`grok -p`, `grok sessions` alike: only the comm
/// is read here, never the argv, so the TUI rule and its session-record
/// amendment do not apply), a `copilot` or `agy` one only in a window of
/// that kind (`copilot -p`, `agy --print` alike), and among
/// several agent panes the one whose comm matches `kind` wins before the
/// active one.
pub fn pick_agent_pane(panes_text: &str, ps_text: Option<&str>, kind: &str) -> Result<String, &'static str> {
    let rows = pane_rows(panes_text);
    if rows.is_empty() {
        return Err(PANE_GONE);
    }
    if rows.len() == 1 {
        return Ok(rows[0][0].to_string());
    }
    // tty → the kinds running on it.
    let mut agent_ttys: std::collections::HashMap<&str, std::collections::HashSet<&str>> = Default::default();
    for l in ps_text.unwrap_or("").lines() {
        let l = l.trim();
        if let Some((tty, comm)) = l.split_once(char::is_whitespace) {
            let comm = comm.trim();
            if tty != "??" && is_agent_comm(comm) {
                let k = comm_kind(comm);
                if matches!(k, "opencode" | "grok" | "copilot" | "agy") && kind != k {
                    continue;
                }
                agent_ttys.entry(tty).or_default().insert(k);
            }
        }
    }
    let mut hits: Vec<(&str, &str, &std::collections::HashSet<&str>)> = rows
        .iter()
        .filter(|r| !r[1].is_empty())
        .filter_map(|r| agent_ttys.get(r[1].strip_prefix("/dev/").unwrap_or(r[1])).map(|ks| (r[0], r[2], ks)))
        .collect();
    if hits.len() == 1 {
        return Ok(hits[0].0.to_string());
    }
    if !kind.is_empty() {
        let same: Vec<_> = hits.iter().filter(|h| h.2.contains(kind)).cloned().collect();
        if same.len() == 1 {
            return Ok(same[0].0.to_string());
        }
        if !same.is_empty() {
            hits = same;
        }
    }
    let active: Vec<&str> = hits.iter().filter(|h| h.1 == "1").map(|h| h.0).collect();
    if active.len() == 1 {
        return Ok(active[0].to_string());
    }
    Err(PANE_UNSURE)
}

/// `pane` is a space's HOME shell pane (`@space_home_pane` set in its
/// [`pane_rows_format`] row): never closed by hand (spaces.conf's prefix x
/// / C-l refuse it; prefix Q closes the space).
pub fn is_home_pane(panes_text: &str, pane: &str) -> bool {
    pane_rows(panes_text).iter().any(|r| r[0] == pane && r.get(4).is_some_and(|h| !h.is_empty() && *h != "0"))
}

/// The refusals of parking a space's home window or closing its home pane.
pub const HOME_PARK: &str = "a space's home is never parked · prefix Q closes the space";
pub const HOME_CLOSE: &str = "home is this space's main shell · prefix Q closes the space";

/// stash.sh's refusal up front: an agent tab may go only when the status
/// library's `safe_to_close` verdict holds (what stash.sh's `gate_one`
/// asks `agent-status` before a park: still working, needs you, paused or
/// rate-limited, just started are refused). Some(the verdict's reason) when
/// refused; a plain shell (no `@agent_state`) never is. stash.sh's `--deep`
/// scan (caffeinate) and its unavailable-binary refusal are its own.
pub fn park_refused_busy(w: &Window) -> Option<String> {
    (!w.state.is_empty() && !w.rec.v.safe_to_close.value).then(|| crate::text::sanitize(&w.rec.v.safe_to_close.why))
}

/// stash.sh's refusal of a SPLIT tab with an agent in it (an agent tab is
/// parked by closing it into the stash, which only a one-pane tab can be).
pub const SPLIT_AGENT_PARK: &str = "split tab with an agent — can't park it yet";

/// [`SPLIT_AGENT_PARK`] from the tab's own options: an agent state and more
/// than one pane (a space home's dashboard not counted, [`Window::panes`]).
/// The other refusals stash.sh adds (unsent text in the composer, ssh in the
/// foreground) need the pane's contents or its processes: stash.sh's call.
pub fn park_refused_split(w: &Window) -> bool {
    !w.state.is_empty() && w.panes > 1
}

/// The action runner. Cheap to clone; holds no state.
#[derive(Debug, Clone)]
pub struct Actions {
    pub tmux: Tmux,
    pub scripts: PathBuf,
}

impl Actions {
    pub fn new(tmux: Tmux) -> Actions {
        Actions { tmux, scripts: scripts_dir() }
    }

    fn script(&self, name: &str) -> PathBuf {
        self.scripts.join(name)
    }

    /// The shell line `run-shell -b` gets for `<scripts>/<name> <args…>`.
    fn script_line(&self, name: &str, args: &[&str]) -> String {
        let mut cmd = sh_quote(&self.script(name).to_string_lossy());
        for a in args {
            cmd.push(' ');
            cmd.push_str(&sh_quote(a));
        }
        cmd
    }

    fn run_bg_script(&self, name: &str, args: &[&str]) {
        self.tmux.run_bg(&self.script_line(name, args));
    }

    /// An asking KEPT card's click ([`crate::sidebar::layout::Target::Kept`]):
    /// `kept.sh menu <win> --client <client>`, its "Still need …?" menu on
    /// that client (run-shell -b: tmux draws it once this returns).
    pub fn kept_menu(&self, client: &str, win: &str) {
        self.run_bg_script("kept.sh", &["menu", win, "--client", client]);
    }

    /// The menu's Space k: keep or unkeep window `win` (`kept.sh toggle
    /// --no-ask <win>`: never its question's menu, the popup is up), run
    /// here and waited for (3 s). Ok = what it says (its stdout), for the
    /// footer; Err when it refused (exit 1) or could not run.
    pub fn keep(&self, win: &str) -> Result<String, String> {
        self.keep_with(win, std::time::Duration::from_secs(3))
    }

    /// [`keep`](Self::keep) with its deadline. Past it (or not run at all),
    /// `@agent_kept` is read again: changed, the toggle took (`kept` /
    /// `let go`), whatever its words; unchanged, it did not.
    pub fn keep_with(&self, win: &str, deadline: std::time::Duration) -> Result<String, String> {
        let kept = || -> Option<String> {
            let o = self.tmux.run(&["show-options", "-wqv", "-t", win, crate::pins::KEPT_OPTION]).ok().filter(|o| o.ok())?;
            Some(o.stdout.trim().to_string())
        };
        let before = kept();
        let mut c = std::process::Command::new("/bin/bash");
        c.arg(self.script("kept.sh")).args(["toggle", "--no-ask", "--print", win]);
        self.tmux.script_env(&mut c);
        match crate::proc::run(c, None, deadline) {
            Ok(o) if o.ok() => Ok(o.stdout.trim().to_string()),
            Ok(o) if o.status.code().is_some() => {
                Err(Some(o.stdout.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "keep: refused".into()))
            }
            // (Cut off at the deadline, or never started: what is set now says.)
            _ => match kept() {
                Some(now) if Some(&now) != before.as_ref() => Ok(if now.is_empty() { format!("let go of {win}") } else { format!("kept {win}") }),
                _ => Err("keep: kept.sh did not finish · nothing changed".into()),
            },
        }
    }

    /// What [`park`](Self::park) hands `run-shell -b`: `stash.sh stash <win>`
    /// (prefix H's command for one given window; it records @stash_origin).
    pub fn park_line(&self, win: &str) -> String {
        self.script_line("stash.sh", &["stash", win])
    }

    /// What [`resume_paused`](Self::resume_paused) hands `run-shell -b`:
    /// `agent-pause.py resume <client>`, the pause key's resume half alone
    /// (docs/agent-pause.md), never `toggle`: `resume` does nothing when no
    /// set is saved, so a click on a stale banner cannot start a pause.
    pub fn resume_line(&self, client: &str) -> String {
        self.script_line("agent-pause.py", &["resume", client])
    }

    /// The sidebar's pause banner, clicked: resume the saved set, with its
    /// popup on `client`. `run-shell -b` as prefix P's own binding (the
    /// delivery waits on tmux-mcp; tmux runs it, so it outlives nothing
    /// here). Fire and forget; the line handed over is returned (the
    /// sidebar keeps it for the record).
    pub fn resume_paused(&self, client: &str) -> String {
        let line = self.resume_line(client);
        self.tmux.run_bg(&line);
        line
    }

    /// What [`limit_resume`](Self::limit_resume) hands `run-shell -b`:
    /// `agent-pause.py limit-resume <win>` (docs/agent-pause.md), the
    /// manual resume of ONE rate-limited agent. The script decides: it
    /// refuses with "rate-limited until <t>" while the agent is not
    /// eligible.
    pub fn limit_resume_line(&self, win: &str) -> String {
        self.script_line("agent-pause.py", &["limit-resume", win])
    }

    /// A rate-limited agent's resume (the sidebar's `⏎ resume` chip): never
    /// the pause key's `resume`, which only ever hands such an agent to
    /// limited.json. Checked first against the window as `snap` has it at
    /// `now`, so a stale card cannot ask for what the script would refuse:
    /// gone, no longer rate-limited, or not yet resumable
    /// ([`crate::model::Limit::resumable`], the script's own rule) is the
    /// footer's text, worded as agent-pause.py words it: before the reset
    /// "rate-limited until <t>", inside its grace "limit just reset ·
    /// auto-continue first, try after <t>". Else `run-shell -b` as the
    /// pause's resume (the delivery waits on tmux-mcp). Ok = the footer's text.
    pub fn limit_resume(&self, snap: &Snapshot, win: &str, now: f64) -> Result<String, String> {
        use crate::model::{Stage, LIMIT_GRACE};
        let Some(w) = snap.rows(win).next() else {
            return Err(PANE_GONE.into());
        };
        let Some(l) = w.limit.as_ref().filter(|_| w.limited()) else {
            return Err("not rate-limited any more".into());
        };
        match l.stage(now) {
            Stage::Resets(r) => return Err(format!("rate-limited until {}", crate::text::when(r, now))),
            Stage::Resetting => {
                let after = crate::text::when(l.resets_at + LIMIT_GRACE, now);
                return Err(format!("limit just reset · auto-continue first, try after {after}"));
            }
            _ => {}
        }
        self.tmux.run_bg(&self.limit_resume_line(win));
        Ok(format!("resuming {}…", crate::text::sanitize(&w.label)))
    }

    /// What [`void_paused`](Self::void_paused) hands `run-shell -b`:
    /// `agent-pause.py void <client>` (docs/agent-pause.md "Dismiss and
    /// void"): the saved set is forgotten and no RESUME sent; the agents
    /// stay paused (each flag marked `@agent_pause_voided`, which Mack's own
    /// prompt into that window ends); nothing when no set is saved.
    pub fn void_line(&self, client: &str) -> String {
        self.script_line("agent-pause.py", &["void", client])
    }

    /// The pause banner's void chip, confirmed: void the saved set, its
    /// message on `client`; `run-shell -b` exactly as the resume. Fire and
    /// forget; the line handed over is returned.
    pub fn void_paused(&self, client: &str) -> String {
        let line = self.void_line(client);
        self.tmux.run_bg(&line);
        line
    }

    /// agent-roster.py `Roster.jump`:`bash agent-jump.sh <mode> <tty> [args]`.
    /// Ok once it ran (the popup then closes; a miss is the script's own
    /// toast, exit 0); Err with the footer text when it could not ([`ran`]).
    pub fn jump(&self, mode: &str, client: &str, rest: &[&str]) -> Result<(), String> {
        let mut c = Command::new("bash");
        c.arg(self.script("agent-jump.sh")).arg(mode).arg(client).args(rest);
        self.tmux.script_env(&mut c);
        ran(&format!("agent-jump.sh {mode}"), proc::run(c, None, JUMP_TIMEOUT))
    }

    /// agent-roster.py `Roster.go`: go to window `win` as listed under
    /// `session`. A parked row comes back through `stash.sh unstash`. The
    /// session is passed on, so a linked window lands in the session the row
    /// showed, not whichever agent-jump.sh would prefer.
    pub fn go(&self, snap: &Snapshot, client: &str, win: &str, session: &str) -> Result<(), String> {
        if let Some(id) = crate::stashed::entry_id(win) {
            self.tmux.run_bg(&self.reopen_line(&client_session(snap, client), client, id));
            return Ok(());
        }
        if snap.rows(win).next().is_none() {
            return Err(PANE_GONE.into());
        }
        let Some(w) = snap.row_in(win, session) else {
            return Err(format!("{TAB_MOVED} · pick it again"));
        };
        if session == HOLD {
            self.unstash(client, win);
            return Ok(());
        }
        // A pending space's claude lives in a hidden session: its popup,
        // never a select (the client stays where it is).
        if w.is_pending() {
            self.tmux.run_bg(&self.pending_open_line(win, client));
            return Ok(());
        }
        self.jump("goto", client, &[win, session])?;
        self.focus_shell(w);
        Ok(())
    }

    /// The tmux command that moves focus off a space home's DASHBOARD pane
    /// to the shell under it, when the dashboard is the active pane
    /// ([`Window::focus_pane`]); None when focus is already right.
    pub fn focus_shell_command(w: &Window) -> Option<Vec<String>> {
        w.focus_pane().map(|p| vec!["select-pane".into(), "-t".into(), p.to_string()])
    }

    /// After landing on `w`: focus on its shell, never its dashboard. A
    /// failure (the pane went meanwhile) changes nothing.
    fn focus_shell(&self, w: &Window) {
        if let Some(cmd) = Self::focus_shell_command(w) {
            let _ = self.tmux.run(&cmd);
        }
    }

    /// What going to a pending space's claude hands `run-shell -b`: `space.sh
    /// pending-open <win> <client>` (docs/spaces.md "Pending spaces": its
    /// popup on that client, as ⌘N on its number and ⌥W on its letter do).
    pub fn pending_open_line(&self, win: &str, client: &str) -> String {
        self.script_line("space.sh", &["pending-open", win, client])
    }

    /// A pending space (its header, its dock row or chip) clicked: the
    /// popup of the claude building it, when that window is still pending
    /// in the CURRENT snapshot (adopted meanwhile: [`TAB_MOVED`]).
    pub fn open_pending(&self, snap: &Snapshot, client: &str, win: &str) -> Result<(), String> {
        if snap.rows(win).next().is_none() {
            return Err(PANE_GONE.into());
        }
        if !snap.rows(win).any(Window::is_pending) {
            return Err(format!("{TAB_MOVED} · pick it again"));
        }
        self.tmux.run_bg(&self.pending_open_line(win, client));
        Ok(())
    }

    /// What opening a pending space's popup from INSIDE a popup hands
    /// `run-shell -b`: `space.sh pending-popup <win> <client> <picker>`,
    /// which waits for process `picker` (the popup asking) to exit first,
    /// since tmux opens no popup while one is still up.
    pub fn pending_popup_line(&self, win: &str, client: &str, picker: u32) -> String {
        self.script_line("space.sh", &["pending-popup", win, client, &picker.to_string()])
    }

    /// [`Actions::open_pending`] from a popup (process `picker`, about to
    /// exit): the same checks, then [`Actions::pending_popup_line`].
    pub fn open_pending_after(&self, snap: &Snapshot, client: &str, win: &str, picker: u32) -> Result<(), String> {
        if snap.rows(win).next().is_none() {
            return Err(PANE_GONE.into());
        }
        if !snap.rows(win).any(Window::is_pending) {
            return Err(format!("{TAB_MOVED} · pick it again"));
        }
        self.tmux.run_bg(&self.pending_popup_line(win, client, picker));
        Ok(())
    }

    /// `stash.sh unstash <win> <client>` on the tmux server (outlives us).
    pub fn unstash(&self, client: &str, win: &str) {
        self.run_bg_script("stash.sh", &["unstash", win, client]);
    }

    /// What going to a stashed entry hands `run-shell -b`: `closed-tabs.sh
    /// reopen <client_session> <client> <id>`, the picker's own reopen of
    /// that one entry (back in its space, its session id resumed; the
    /// client's session is where it lands when its space is gone).
    pub fn reopen_line(&self, client_session: &str, client: &str, id: &str) -> String {
        self.script_line("closed-tabs.sh", &["reopen", client_session, client, id])
    }

    /// What discarding a stashed entry hands `run-shell -b`: `closed-tabs.sh
    /// unpin <id>`: off the shelf into ⌘Z's backlog (undoable, pruned later
    /// like any closed tab).
    pub fn unpin_line(&self, id: &str) -> String {
        self.script_line("closed-tabs.sh", &["unpin", id])
    }

    /// agent-jump.sh next: the next window that needs you.
    pub fn next(&self, client: &str) -> Result<(), String> {
        self.jump("next", client, &[])
    }

    /// nav.sh back: Option-X everywhere (the root key, this menu, the
    /// sidebar's back button) is the one browser-style history, one step
    /// back through every tab the client was on (docs/nav.md). The client is
    /// the tty the popup was opened for, which is the client's name too.
    pub fn back(&self, client: &str) -> Result<(), String> {
        let mut c = Command::new("bash");
        c.arg(self.script("nav.sh")).arg("back").arg(client);
        self.tmux.script_env(&mut c);
        ran("nav.sh back", proc::run(c, None, JUMP_TIMEOUT))
    }

    /// Strip.click on a space (its header in AGENTS, its dock row or chip): goto that
    /// space's HOME window (`@space_home`: going to a space goes to its home
    /// shell, as ⌘N does), else, for a session with no home, its ACTIVE
    /// window; in THAT session (even for a linked window). Select-then-
    /// switch, so the visit discharges the tint like a tab click.
    pub fn goto_session(&self, snap: &Snapshot, client: &str, session: &str) -> Result<(), String> {
        let w = space_landing(snap, session).ok_or_else(|| format!("session {session} is gone"))?;
        self.jump("goto", client, &[&w.id, session])?;
        self.focus_shell(w);
        Ok(())
    }

}

/// How a jump script (`what`) ended. They exit 0 on every path that ran,
/// their misses toasted by themselves: anything else (the script missing, a
/// usage error, killed) said nothing, so it is said here.
fn ran(what: &str, r: Result<proc::Output, RunError>) -> Result<(), String> {
    match r {
        Ok(o) if o.ok() => Ok(()),
        Ok(o) => {
            let why = o.stderr.lines().map(str::trim).find(|l| !l.is_empty()).map(crate::text::sanitize);
            Err(format!("{what} failed: {}", why.unwrap_or_else(|| o.status.to_string())))
        }
        Err(RunError::Timeout) => Err(format!("{what} timed out")),
        Err(RunError::Spawn(e)) => Err(format!("{what} failed: {e}")),
    }
}

/// A close on its way (its script runs on the tmux server): what to say
/// now, and what once the tab is really gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub ing: String,
    pub done: String,
    /// The one pane it closes, if it closes a pane: a split's window stays.
    pub pane: Option<String>,
}

/// Where going to `session` lands ([`Actions::goto_session`]): its home
/// window (`@space_home` 1), else its active window; None when the session
/// is gone.
pub fn space_landing<'a>(snap: &'a Snapshot, session: &str) -> Option<&'a Window> {
    let mut ws = snap.windows.iter().filter(|w| w.session == session);
    let home = ws.clone().find(|w| w.home);
    home.or_else(|| ws.find(|w| w.active))
}

/// Why tab `w` (not in the stash) can't be parked, mirroring stash.sh up
/// front: a hidden session, a space's home, a working agent, a split with
/// an agent. Snoozing a tab parks it, so the same refusals hold (`verb`:
/// what the footer says can't be done, park or snooze).
pub fn park_refusal(w: &Window, verb: &str) -> Result<(), String> {
    if w.space_hidden || crate::model::HIDDEN.contains(&w.session.as_str()) {
        return Err(format!("{} isn't in a space, can't {verb}", w.label));
    }
    // (2026-10-22: the ⌥W menu lists a home running an agent, and
    // stash.sh does not check; parked, the space lost its home.)
    if w.home {
        return Err(HOME_PARK.into());
    }
    if let Some(why) = park_refused_busy(w) {
        return Err(if w.in_flight() {
            format!("{} is working, can't {verb}", w.label)
        } else {
            format!("{}: {why}, can't {verb}", w.label)
        });
    }
    if park_refused_split(w) {
        return Err(SPLIT_AGENT_PARK.into());
    }
    Ok(())
}

/// The footer once stash window `w` is discarded (`stash.sh kill-many`).
/// - A window suspended the OLDER way (`@stash_session`, before the
///   migration): kill-many does a plain kill-window (no closed-tabs.sh, so
///   nothing in ⌘Z's history); its session id is logged to tmux-stash.log.
/// - A FROZEN or COLD window (`@stash_frozen` / `@stash_cold`): closed
///   through closed-tabs.sh, but each pane is recorded as a shell (no
///   command), so ⌘Z reopens a shell in its cwd, never the stopped program
///   (and a split comes back as one entry per pane).
/// - Anything else (an idle shell): closed through closed-tabs.sh, ⌘Z
///   brings it back.
pub fn discard_words(w: &Window) -> String {
    if !w.stash_session.is_empty() {
        format!("discarded {} · its session id is in the stash log", w.label)
    } else if !w.stash_frozen.trim().is_empty() || !w.stash_cold.trim().is_empty() {
        format!("closed {} · ⌘Z reopens a shell there", w.label)
    } else {
        format!("discarded {} · ⌘Z brings it back", w.label)
    }
}

/// The session `client` is on, as `snap` has it: its client row's session,
/// else its window's session; "" when unknown (closed-tabs.sh then reopens
/// into the entry's own space only).
pub fn client_session(snap: &Snapshot, client: &str) -> String {
    let Some(c) = snap.client(client) else { return String::new() };
    if !c.session.is_empty() {
        return c.session.clone();
    }
    snap.rows(&c.window_id).next().map(|w| w.session.clone()).unwrap_or_default()
}

impl Actions {
    /// The current row of `win` in `session`, or the Python's refusal text.
    fn recheck<'a>(&self, snap: &'a Snapshot, win: &str, session: &str) -> Result<&'a Window, String> {
        if snap.rows(win).next().is_none() {
            return Err(PANE_GONE.into());
        }
        snap.row_in(win, session).ok_or_else(|| TAB_MOVED.to_string())
    }

    /// `H`/`s` after its y: park the tab (stash.sh SIGTERMs, i.e. suspends,
    /// an idle agent; it refuses a busy one on the status line). Ok carries
    /// the footer text ("parking <label>…": a request, not a fact).
    pub fn park(&self, snap: &Snapshot, win: &str, session: &str) -> Result<String, String> {
        if crate::stashed::entry_id(win).is_some() {
            return Err("already parked".into());
        }
        let w = self.recheck(snap, win, session)?;
        if w.session == HOLD {
            return Err("already parked".into());
        }
        park_refusal(w, "park")?;
        self.tmux.run_bg(&self.park_line(&w.id));
        Ok(format!("parking {}…", w.label))
    }

    /// What [`snooze`](Self::snooze) hands `run-shell -b`: `snooze.sh menu
    /// <client> <target>` (the durations menu on that client; docs: snooze
    /// plan), once the client has no popup left. tmux draws no menu over a
    /// popup still up, silently (display-menu still returns 0), and no
    /// format tells a client's overlay, so with `wait_pid` (the agents
    /// menu's own process, the popup it runs in):
    /// 1. wait for that process to go (at most 5 s; tmux has reaped it then);
    /// 2. PROBE: a borderless 1×1 popup in the corner whose command touches
    ///    a marker file; it only runs once no overlay is left (the one
    ///    signal tmux gives). `display-popup` returns when its popup has
    ///    CLOSED, or at once when tmux refused it: no marker then → probe
    ///    again 0.05 s later (at most about 5 s);
    /// 3. the marker there, the probe's popup is down too: the menu (opened
    ///    even if every probe failed: nothing is lost by trying).
    ///
    /// No fixed waits (2026-12-17: they were 0.45 s of nothing on screen).
    pub fn snooze_line(&self, client: &str, target: &str, wait_pid: Option<u32>) -> String {
        let menu = self.script_line("snooze.sh", &["menu", client, target]);
        let Some(pid) = wait_pid else { return menu };
        let c = sh_quote(client);
        [
            format!("n=0; while kill -0 {pid} 2>/dev/null && [ $n -lt 250 ]; do sleep 0.02; n=$((n+1)); done"),
            r#"m=$(mktemp -u "${TMPDIR:-/tmp}/agentui-snooze.XXXXXX"); i=0"#.to_string(),
            format!("while [ $i -lt 80 ]; do tmux display-popup -c {c} -B -w 1 -h 1 -x 0 -y 0 -E \"touch '$m'\" 2>/dev/null; \
                [ -e \"$m\" ] && break; sleep 0.05; i=$((i+1)); done"),
            r#"rm -f "$m""#.to_string(),
            menu,
        ]
        .join("; ")
    }

    /// Space z: snooze window `win` as listed under `session` (a tab: it is
    /// parked with a wake time; a stash window: its wake time set) or a
    /// stashed entry: snooze.sh's durations menu on `client`, after process
    /// `wait_pid` is gone. A tab not in the stash is refused up front as
    /// park refuses it (snooze parks it); snooze.sh refuses the rest. Ok =
    /// the footer text.
    pub fn snooze(&self, snap: &Snapshot, client: &str, win: &str, session: &str, wait_pid: Option<u32>)
        -> Result<String, String> {
        let target = match crate::stashed::entry_id(win) {
            Some(id) => format!("p:{id}"),
            None => {
                let w = self.recheck(snap, win, session)?;
                if w.session != HOLD {
                    park_refusal(w, "snooze")?;
                }
                format!("w:{}", w.id)
            }
        };
        self.tmux.run_bg(&self.snooze_line(client, &target, wait_pid));
        Ok("snooze until…".into())
    }

    /// What [`close`](Self::close) hands `run-shell -b`: `closed-tabs.sh
    /// close --ask-space <client> <pane>`, prefix x's close, so a close that
    /// leaves a space with only its home asks on `client` whether the space
    /// goes too (docs/spaces.md "Home: the space's main shell").
    pub fn close_line(&self, client: &str, pane: &str) -> String {
        self.script_line("closed-tabs.sh", &["close", "--ask-space", client, pane])
    }

    /// What [`close`](Self::close) hands `run-shell -b` for an agent with
    /// external subagents (or a child, which may have its own):
    /// `closed-tabs.sh close-ask <client> <pane>`, which asks on `client`
    /// "close + N children / keep them / cancel" once this menu is down, and
    /// closes as `close --ask-space` when there are none (docs/spaces.md
    /// "Closing a parent").
    pub fn close_ask_line(&self, client: &str, pane: &str) -> String {
        self.script_line("closed-tabs.sh", &["close-ask", client, pane])
    }

    /// `x` after its y, from the menu on `client`. A stashed entry is
    /// unpinned (`closed-tabs.sh unpin`: into ⌘Z's backlog); a parked tab
    /// goes through stash.sh's own discard (`kill-many`; what ⌘Z gets back
    /// then: [`discard_words`]); anything else closes the agent's pane through
    /// closed-tabs.sh (⌘Z restores it), or is refused when the pane can't be
    /// told, or is a space's home shell pane (as prefix x refuses it; an
    /// agent in a split of the home window still closes). Ok: on its way
    /// ([`Started`]), not closed yet.
    pub fn close(&self, snap: &Snapshot, client: &str, win: &str, session: &str) -> Result<Started, String> {
        let started = |ing: String, done: String| Ok(Started { ing, done, pane: None });
        if let Some(id) = crate::stashed::entry_id(win) {
            self.tmux.run_bg(&self.unpin_line(id));
            return started("discarding…".into(), "discarded · ⌘Z brings it back".into());
        }
        let w = self.recheck(snap, win, session)?;
        if w.session == HOLD {
            self.run_bg_script("stash.sh", &["kill-many", &w.id]);
            return started(format!("discarding {}…", w.label), discard_words(w));
        }
        let (pane, home) = self.agent_pane_row(&w.id, &w.kind)?;
        if home {
            return Err(HOME_CLOSE.into());
        }
        let done = format!("closed {} · ⌘Z brings it back", w.label);
        let closing = |ing: String| Ok(Started { ing, done: done.clone(), pane: Some(pane.clone()) });
        let kids = w.kids.map_or(0, |k| k.total);
        if kids > 0 || !w.child.is_empty() {
            // Neutral: close-ask counts the children itself and, with none
            // in this space, closes at once without a box.
            self.tmux.run_bg(&self.close_ask_line(client, &pane));
            return closing(format!("closing {} · asks first if its subagents are here", w.label));
        }
        self.tmux.run_bg(&self.close_line(client, &pane));
        closing(format!("closing {}…", w.label))
    }

    /// `r` / the strip's ⟳: restart the tab watcher on the server (asked
    /// for, not up yet: the banner goes once it is).
    pub fn restart_watcher(&self) -> String {
        let cmd = format!("bash {}", sh_quote(&self.script("agent-tab-watcher.sh").to_string_lossy()));
        self.tmux.run_bg(&cmd);
        "restarting the watcher…".into()
    }

    /// agent-roster.py `agent_pane`: pick_agent_pane against the live
    /// server (`kind`: the window's `@agent_kind`); `ps` only runs for a
    /// split window.
    pub fn agent_pane(&self, win: &str, kind: &str) -> Result<String, String> {
        self.agent_pane_row(win, kind).map(|(p, _)| p)
    }

    /// [`agent_pane`](Self::agent_pane), and whether that pane is the
    /// space's home shell pane ([`is_home_pane`]).
    fn agent_pane_row(&self, win: &str, kind: &str) -> Result<(String, bool), String> {
        let out = match self.tmux.run(&["list-panes", "-t", win, "-F", &pane_rows_format()]) {
            Ok(o) if o.ok() => o.stdout,
            _ => return Err(PANE_GONE.into()),
        };
        let n = pane_rows(&out).len();
        let ps = if n > 1 {
            let mut c = Command::new("ps");
            c.args(["-ax", "-o", "tty=,comm="]);
            proc::run(c, None, Duration::from_secs(5)).ok().map(|o| o.stdout)
        } else {
            None
        };
        let pane = pick_agent_pane(&out, ps.as_deref(), kind)?;
        let home = is_home_pane(&out, &pane);
        Ok((pane, home))
    }

    /// agent-roster.py `peek_lines`, with colours: the last `n` lines of the
    /// agent's pane, trailing blank lines dropped → None when tmux could not
    /// capture it. A split window asks [`agent_pane`](Self::agent_pane) first
    /// and falls back to the window's active pane when it can't tell.
    pub fn peek(&self, w: &Window, n: usize) -> Option<Vec<StyledLine>> {
        let mut target = w.capture_target();
        if w.panes > 1 {
            if let Ok(p) = self.agent_pane(&w.id, &w.kind) {
                target = p;
            }
        }
        let start = format!("-{n}");
        let out = match self.tmux.run(&["capture-pane", "-p", "-e", "-J", "-S", &start, "-t", &target]) {
            Ok(o) if o.ok() => o.stdout,
            _ => return None,
        };
        Some(peek_from_capture(&out, n))
    }
}

/// The pure half of [`Actions::peek`]: capture text → the last `n` lines,
/// each right-trimmed, trailing blank lines dropped.
pub fn peek_from_capture(out: &str, n: usize) -> Vec<StyledLine> {
    let mut lines: Vec<StyledLine> = out
        .lines()
        .map(|l| {
            let mut s = ansi::parse_line(l);
            s.trim_end();
            s
        })
        .collect();
    while lines.last().is_some_and(|l| l.plain().is_empty()) {
        lines.pop();
    }
    let k = lines.len().saturating_sub(n);
    lines.split_off(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = "%1\x1f/dev/ttys001\x1f1\n%2\x1f/dev/ttys002\x1f0";

    /// The menu's x closes as prefix x does: opted in to the "close the
    /// space?" box, on the menu's own client.
    #[test]
    fn close_asks_on_the_menus_client() {
        let a = Actions { tmux: Tmux::with_socket(None), scripts: PathBuf::from("/s") };
        assert_eq!(a.close_line("/dev/ttys004", "%9"), "'/s/closed-tabs.sh' 'close' '--ask-space' '/dev/ttys004' '%9'");
    }

    #[test]
    fn single_pane_is_it() {
        assert_eq!(pick_agent_pane("%7\x1f/dev/ttys009\x1f1", None, ""), Ok("%7".into()));
        assert_eq!(pick_agent_pane("", None, ""), Err(PANE_GONE));
        assert_eq!(pick_agent_pane("garbage", None, ""), Err(PANE_GONE));
    }

    #[test]
    fn matched_by_tty_not_active() {
        let ps = "ttys001 -zsh\nttys002 /opt/homebrew/bin/claude\n?? claude\n";
        assert_eq!(pick_agent_pane(P, Some(ps), ""), Ok("%2".into()));
        let ps = "ttys002 2.1.291\n";
        assert_eq!(pick_agent_pane(P, Some(ps), ""), Ok("%2".into()));
    }

    #[test]
    fn refuses_to_guess() {
        // No agent at all: never the active pane by default.
        assert_eq!(pick_agent_pane(P, Some("ttys001 zsh\nttys002 node\n"), ""), Err(PANE_UNSURE));
        assert_eq!(pick_agent_pane(P, None, ""), Err(PANE_UNSURE));
        // Two agents: the active one.
        assert_eq!(pick_agent_pane(P, Some("ttys001 claude\nttys002 codex\n"), ""), Ok("%1".into()));
        // Two agents, neither active.
        let p = "%1\x1f/dev/ttys001\x1f0\n%2\x1f/dev/ttys002\x1f0\n%3\x1f/dev/ttys003\x1f1";
        assert_eq!(pick_agent_pane(p, Some("ttys001 claude\nttys002 codex\n"), ""), Err(PANE_UNSURE));
    }

    /// agent-roster.py's test fixture `PS`.
    const PS: &str = "??       launchd\nttys001  -zsh\nttys002  /opt/homebrew/bin/codex\nttys002  node\n\
        ttys003  2.1.291\nttys004  /usr/bin/claude\nttys005  10.0.0.1\nttys006  opencode-helper\n\
        ttys007  /opt/homebrew/bin/opencode\nttys008  /Users/me/.grok/bin/grok";

    fn panes(rows: &[(&str, &str, &str)]) -> String {
        rows.iter().map(|(p, t, a)| [*p, *t, *a].join("\x1f")).collect::<Vec<_>>().join("\n")
    }

    /// agent-roster.py `test_opencode_counts_only_in_an_opencode_window`.
    #[test]
    fn opencode_counts_only_in_an_opencode_window() {
        // `opencode serve` split beside a claude / codex: the active serve pane
        // is not the agent; the kind's own pane is (with or without a kind).
        for (agent_tty, kind) in [("/dev/ttys004", "claude"), ("/dev/ttys002", "codex"), ("/dev/ttys004", "")] {
            let p = panes(&[("%1", agent_tty, "0"), ("%2", "/dev/ttys007", "1")]);
            assert_eq!(pick_agent_pane(&p, Some(PS), kind), Ok("%1".into()), "{kind}");
        }
        // An opencode pane alone in a non-opencode window: nothing to close.
        let p = panes(&[("%1", "/dev/ttys001", "1"), ("%2", "/dev/ttys007", "0")]);
        assert_eq!(pick_agent_pane(&p, Some(PS), "claude"), Err(PANE_UNSURE));
        assert_eq!(pick_agent_pane(&p, Some(PS), ""), Err(PANE_UNSURE));
        assert_eq!((comm_kind("/opt/homebrew/bin/opencode"), comm_kind("codex"), comm_kind("2.1.291")), ("opencode", "codex", "claude"));
    }

    /// agent-roster.py `test_grok_counts_only_in_a_grok_window`.
    #[test]
    fn grok_counts_only_in_a_grok_window() {
        // In a grok window its pane is the one, over an active shell or claude.
        let p = panes(&[("%1", "/dev/ttys001", "1"), ("%2", "/dev/ttys008", "0")]);
        assert_eq!(pick_agent_pane(&p, Some(PS), "grok"), Ok("%2".into()));
        let p = panes(&[("%1", "/dev/ttys008", "0"), ("%2", "/dev/ttys004", "1")]);
        assert_eq!(pick_agent_pane(&p, Some(PS), "grok"), Ok("%1".into()));
        // `grok -p` / `grok sessions` split beside a claude / codex (same comm):
        // the active grok pane is not the agent; the kind's own pane is.
        for (agent_tty, kind) in [("/dev/ttys004", "claude"), ("/dev/ttys002", "codex"), ("/dev/ttys004", "")] {
            let p = panes(&[("%1", agent_tty, "0"), ("%2", "/dev/ttys008", "1")]);
            assert_eq!(pick_agent_pane(&p, Some(PS), kind), Ok("%1".into()), "{kind}");
        }
        // A grok pane alone in a non-grok window: nothing to close.
        let p = panes(&[("%1", "/dev/ttys001", "1"), ("%2", "/dev/ttys008", "0")]);
        assert_eq!(pick_agent_pane(&p, Some(PS), "opencode"), Err(PANE_UNSURE));
        assert_eq!(pick_agent_pane(&p, Some(PS), ""), Err(PANE_UNSURE));
        // agent-roster.py `test_comm_kind`.
        for c in ["/Users/me/.grok/bin/grok", "/Users/me/.grok/downloads/grok-macos-aarch64", "grok"] {
            assert_eq!(comm_kind(c), "grok", "{c}");
        }
    }

    /// agent-roster.py `test_copilot_and_agy_count_only_in_their_windows`.
    #[test]
    fn copilot_and_agy_count_only_in_their_windows() {
        let ps = "ttys001  -zsh\nttys004  /usr/bin/claude\nttys009  /opt/homebrew/bin/copilot\nttys009  copilot\n\
            ttys010  /opt/homebrew/bin/agy";
        for (tty, kind) in [("/dev/ttys009", "copilot"), ("/dev/ttys010", "agy")] {
            // In its own window its pane is the one, over an active shell or claude.
            let p = panes(&[("%1", "/dev/ttys001", "1"), ("%2", tty, "0")]);
            assert_eq!(pick_agent_pane(&p, Some(ps), kind), Ok("%2".into()), "{kind}");
            let p = panes(&[("%1", tty, "0"), ("%2", "/dev/ttys004", "1")]);
            assert_eq!(pick_agent_pane(&p, Some(ps), kind), Ok("%1".into()), "{kind}");
            // `copilot -p` / `agy --print` (same comm) beside a claude: not the agent.
            let p = panes(&[("%1", "/dev/ttys004", "0"), ("%2", tty, "1")]);
            assert_eq!(pick_agent_pane(&p, Some(ps), "claude"), Ok("%1".into()), "{kind}");
            // Alone in a window of another kind, or none: nothing to close.
            let p = panes(&[("%1", "/dev/ttys001", "1"), ("%2", tty, "0")]);
            assert_eq!(pick_agent_pane(&p, Some(ps), ""), Err(PANE_UNSURE), "{kind}");
            assert_eq!(pick_agent_pane(&p, Some(ps), "grok"), Err(PANE_UNSURE), "{kind}");
        }
        assert_eq!((comm_kind("/opt/homebrew/bin/copilot"), comm_kind("agy")), ("copilot", "agy"));
        for c in ["copilot", "/opt/homebrew/Caskroom/copilot-cli/1.0.51/copilot", "agy"] {
            assert!(is_agent_comm(c), "{c}");
        }
        for c in ["copilot-cli", "copilot-language-server", "agy-helper", "gh"] {
            assert!(!is_agent_comm(c), "{c}");
        }
    }

    /// agent-roster.py `test_kind_match_beats_the_active_pane`.
    #[test]
    fn kind_match_beats_the_active_pane() {
        // claude inactive, codex active, window kind claude: the claude pane.
        let p = panes(&[("%1", "/dev/ttys004", "0"), ("%2", "/dev/ttys002", "1")]);
        assert_eq!(pick_agent_pane(&p, Some(PS), "claude"), Ok("%1".into()));
        assert_eq!(pick_agent_pane(&p, Some(PS), "codex"), Ok("%2".into()));
        // opencode window: the TUI over an active claude.
        let p = panes(&[("%1", "/dev/ttys007", "0"), ("%2", "/dev/ttys004", "1")]);
        assert_eq!(pick_agent_pane(&p, Some(PS), "opencode"), Ok("%1".into()));
        // Two of the kind: the active one among them, else refuse.
        let p = panes(&[("%1", "/dev/ttys003", "0"), ("%2", "/dev/ttys004", "1"), ("%3", "/dev/ttys002", "0")]);
        assert_eq!(pick_agent_pane(&p, Some(PS), "claude"), Ok("%2".into()));
        let p = panes(&[("%1", "/dev/ttys003", "0"), ("%2", "/dev/ttys004", "0"), ("%3", "/dev/ttys002", "1")]);
        assert_eq!(pick_agent_pane(&p, Some(PS), "claude"), Err(PANE_UNSURE));
    }

    /// A space home's dashboard pane is never the agent pane, never counted
    /// as a split, and never where a click leaves focus.
    #[test]
    fn dashboard_panes_are_never_targets() {
        use crate::tmux::tests::row;
        assert!(pane_rows_format().ends_with("\x1f#{@space_dash_pane}\x1f#{@space_home_pane}"));
        // Dashboard + shell: the shell is the window's one pane, no ps asked.
        let home = "%3\x1f/dev/ttys003\x1f1\x1f1\n%4\x1f/dev/ttys004\x1f0\x1f";
        assert_eq!(pane_rows(home).len(), 1);
        assert_eq!(pick_agent_pane(home, None, ""), Ok("%4".into()));
        // An agent split with a dashboard: the dashboard's tty never matches.
        let split = "%3\x1f/dev/ttys003\x1f0\x1f1\n%4\x1f/dev/ttys004\x1f1\x1f0\n%5\x1f/dev/ttys005\x1f0\x1f";
        assert_eq!(pick_agent_pane(split, Some("ttys003 claude\nttys005 claude\n"), ""), Ok("%5".into()));
        // Only a dashboard: nothing to close.
        assert_eq!(pick_agent_pane("%3\x1f/dev/ttys003\x1f1\x1f1", None, ""), Err(PANE_GONE));
        // Focus: moved to the shell only while the dashboard is active.
        let w = Window::parse(&row("main", 0, "@1", &[("home", "1"), ("pane_flags", "D0%3 p1%4 ")])).unwrap();
        assert_eq!(Actions::focus_shell_command(&w), Some(vec!["select-pane".into(), "-t".into(), "%4".into()]));
        let w = Window::parse(&row("main", 0, "@1", &[("home", "1"), ("pane_flags", "d0%3 A1%4 ")])).unwrap();
        assert_eq!(Actions::focus_shell_command(&w), None);
        let w = Window::parse(&row("main", 1, "@2", &[])).unwrap();
        assert_eq!(Actions::focus_shell_command(&w), None);
    }

    /// The home shell pane (`@space_home_pane`) is what close refuses: an
    /// agent in the home pane itself, never one in a split beside it.
    #[test]
    fn the_home_pane_is_told() {
        // Dashboard + the home shell running claude: that pane, and it is home.
        let home = "%3\x1f/dev/ttys003\x1f0\x1f1\x1f\n%4\x1f/dev/ttys004\x1f1\x1f\x1f1";
        let pane = pick_agent_pane(home, None, "claude").unwrap();
        assert_eq!((pane.as_str(), is_home_pane(home, &pane)), ("%4", true));
        // A split of the home window: the agent's pane is not home.
        let split = format!("{home}\n%5\x1f/dev/ttys005\x1f0\x1f\x1f");
        let pane = pick_agent_pane(&split, Some("ttys005 claude\n"), "claude").unwrap();
        assert_eq!((pane.as_str(), is_home_pane(&split, &pane)), ("%5", false));
        // The Python's three fields, and an unknown pane: never home.
        assert!(!is_home_pane("%7\x1f/dev/ttys009\x1f1", "%7") && !is_home_pane(home, "%9"));
    }

    /// Going to a space lands on its HOME window, wherever the session's
    /// active window is; a session with no home lands on its active window.
    #[test]
    fn a_space_lands_on_its_home() {
        use crate::tmux::tests::row;
        let snap = Snapshot::parse(&[
            row("main", 1, "@1", &[("home", "1")]),
            row("main", 2, "@2", &[("state", "running"), ("active", "1")]),
            row("work", 1, "@3", &[]),
            row("work", 2, "@4", &[("active", "1")]),
        ].join("\n"));
        assert_eq!(space_landing(&snap, "main").map(|w| w.id.as_str()), Some("@1"));
        assert_eq!(space_landing(&snap, "work").map(|w| w.id.as_str()), Some("@4"));
        assert!(space_landing(&snap, "gone").is_none());
    }

    #[test]
    fn agent_comms() {
        for c in ["claude", "/usr/local/bin/codex", "/opt/homebrew/bin/opencode", "2.1.291", "/x/10.0.1",
                  "grok", "/Users/me/.grok/bin/grok", "grok-macos-aarch64", "grok-linux-x86_64"] {
            assert!(is_agent_comm(c), "{c}");
        }
        // Grok's other name for the same binary (`agent`) is too generic, and
        // lookalikes off the `grok-<os>-<arch>` shape are not it.
        for c in ["node", "claude-code", "opencode-ai", "2.1", "2.1.x", "1..2", "zsh", "v2.1.3",
                  "agent", "/Users/me/.grok/bin/agent", "grok-helper", "grokker", "xgrok", "grok-", "grok--x",
                  "grok-macos-", "grok-macos-aarch64-x", "grok-MacOS-arm", "grok-mcp-server", "grok-darwin-arm64"] {
            assert!(!is_agent_comm(c), "{c}");
        }
    }

    /// The Grok TUI rule (agent-pause.py `grok_tui_args`).
    #[test]
    fn grok_tui_args_tell_the_tui() {
        let v = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        for a in ["grok", "grok fix-x", "grok -c", "grok -r abc", "grok -r", "grok --resume=abc dashboard", "grok dashboard",
                  "grok -m grok-4 sessions-are-a-prompt", "grok -m sessions", "grok -w feat", "grok -r -c",
                  "grok -- sessions", "grok --cwd /x", "/Users/me/.grok/bin/grok -s sid-1"] {
            assert!(grok_tui_args(&v(a)), "{a}");
        }
        for a in ["grok -p hi", "grok --single hi", "grok --prompt-file=x", "grok --prompt-json x", "grok -h", "grok --version",
                  "grok agent stdio", "grok leader list", "grok sessions", "grok -r sessions", "grok -w update",
                  "grok --model x mcp list", "grok --model=x v", "grok worker", "grok -c -p go", "grok - sessions",
                  "grok --help=all", "grok --version=x"] {
            assert!(!grok_tui_args(&v(a)), "{a}");
        }
        // v2: a session record overrules a subcommand word (`ps -o args`
        // lost the quotes of `grok "help me"`), never a headless flag; the
        // record is not even asked of a clear verdict.
        assert_eq!(grok_argv_verdict(&v("grok help me fix x")), GrokArgs::Subcommand);
        assert!(grok_tui(&v("grok help me fix x"), || true));
        assert!(!grok_tui(&v("grok help me fix x"), || false));
        assert!(!grok_tui(&v("grok -p help"), || panic!("not asked")));
        assert!(grok_tui(&v("grok -c"), || panic!("not asked")));
        assert_eq!(grok_argv_verdict(&v("grok --version")), GrokArgs::Headless);
        assert!(!grok_tui(&v("grok --help=all"), || true), "a record never overrules --help=*");
        // v3: glued short flags are headless too, whatever a record says;
        // `--` after a subcommand word keeps the subcommand verdict.
        for a in ["grok -phi", "grok -p=hi", "grok -c -pgo", "grok -hx", "grok -h=all", "grok -vv", "grok -v=1"] {
            assert_eq!(grok_argv_verdict(&v(a)), GrokArgs::Headless, "{a}");
            assert!(!grok_tui(&v(a), || true), "{a}");
        }
        assert_eq!(grok_argv_verdict(&v("grok mcp add x -- -y srv")), GrokArgs::Subcommand);
        assert_eq!(grok_argv_verdict(&v("grok -- -phi")), GrokArgs::Tui, "after `--` nothing is a flag");
        assert_eq!(grok_argv_verdict(&v("grok -- help")), GrokArgs::Tui, "after `--` a word is prompt text");
        assert_eq!(grok_argv_verdict(&v("grok -c -r -m x")), GrokArgs::Tui);
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("/a b/c"), "'/a b/c'");
        assert_eq!(sh_quote("it's#1"), "'it'\\''s##1'");
    }

    #[test]
    fn peeks() {
        let out = "one\n\x1b[31mtwo\x1b[0m   \nthree\n\n   \n";
        let got = peek_from_capture(out, 2);
        assert_eq!(got.iter().map(|l| l.plain()).collect::<Vec<_>>(), ["two", "three"]);
        assert!(peek_from_capture("\n\n", 5).is_empty());
    }

    /// Park refuses up front what stash.sh would refuse (its `safe_to_close`
    /// gate) and any hidden session (in every scope); the
    /// server here does not exist, so an accepted park runs nothing.
    #[test]
    fn park_refuses_busy_and_hidden() {
        use crate::tmux::tests::row;
        let snap = Snapshot::parse(&[
            row("main", 1, "@1", &[("state", "running"), ("summary", "Busy")]),
            row("main", 2, "@2", &[("state", "idle"), ("summary", "Gear"), ("workflow", "1")]),
            row("main", 3, "@3", &[("state", "idle"), ("summary", "Eyes"), ("cua", "1")]),
            row("main", 4, "@4", &[("state", "weird"), ("summary", "Odd")]),
            row("main", 5, "@5", &[("state", "needs-input"), ("summary", "Asks")]),
            row("main", 6, "@6", &[("state", "idle"), ("summary", "Quiet")]),
            row("main", 7, "@7", &[("state", "failed"), ("summary", "Broke")]),
            row("main", 8, "@8", &[("state", "done"), ("summary", "Done")]),
            row("scratch", 1, "@9", &[("state", "idle"), ("summary", "Scr")]),
            row("mine", 1, "@10", &[("state", "idle"), ("summary", "Hid"), ("space_hidden", "1")]),
            row("main", 11, "@11", &[("state", "paused"), ("summary", "Paused")]),
            row("main", 12, "@12", &[("state", "done"), ("paused", "1792418628"), ("summary", "Flagged")]),
            row("main", 13, "@13", &[("state", "running"), ("paused", "1792418628"), ("summary", "Stopping")]),
        ].join("\n"));
        let a = Actions::new(Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-park-none-{}", std::process::id())))));
        for (win, s, label) in [("@1", "main", "Busy"), ("@2", "main", "Gear"), ("@13", "main", "Stopping")] {
            assert_eq!(a.park(&snap, win, s), Err(format!("{label} is working, can't park")));
        }
        for (win, s, label) in [("@9", "scratch", "Scr"), ("@10", "mine", "Hid")] {
            assert_eq!(a.park(&snap, win, s), Err(format!("{label} isn't in a space, can't park")));
        }
        // stash.sh's gate (the library's `safe_to_close`): asking and paused
        // agents are refused with the verdict's reason; quiet ones park.
        // A drive's flag after its turn (contract 3.1) and an unknown
        // state (the library reads it idle) are quiet now.
        for (win, label) in [("@3", "Eyes"), ("@4", "Odd"), ("@6", "Quiet"), ("@7", "Broke"), ("@8", "Done")] {
            assert_eq!(a.park(&snap, win, "main"), Ok(format!("parking {label}…")));
        }
        assert_eq!(a.park(&snap, "@5", "main"), Err("Asks: needs you, can't park".to_string()));
        for (win, label) in [("@11", "Paused"), ("@12", "Flagged")] {
            assert_eq!(a.park(&snap, win, "main"), Err(format!("{label}: paused: prefix P resumes it, can't park")));
        }
        // A space's home (an idle agent in it): never parked.
        let home = Snapshot::parse(&row("main", 0, "@14", &[("state", "idle"), ("summary", "Home"), ("home", "1")]));
        assert_eq!(a.park(&home, "@14", "main"), Err(HOME_PARK.to_string()));
    }

    /// stash.sh's new refusal, mirrored from the tab's options: a SPLIT tab
    /// with an agent in it (a dashboard pane is no split; a split of plain
    /// shells parks). A stashed entry is already parked. The server here does
    /// not exist, so an accepted park runs nothing.
    #[test]
    fn park_refuses_a_split_with_an_agent() {
        use crate::tmux::tests::row;
        let snap = Snapshot::parse(&[
            row("main", 1, "@1", &[("state", "idle"), ("summary", "Split"), ("panes", "2")]),
            row("main", 2, "@2", &[("state", "idle"), ("summary", "Dash"), ("pane_flags", "d0%3 A1%4 ")]),
            row("main", 3, "@3", &[("summary", "Shells"), ("panes", "2")]),
            row("main", 4, "@4", &[("state", "idle"), ("summary", "Three"), ("pane_flags", "A0%5 p1%6 p2%7 ")]),
        ].join("\n"));
        let a = Actions::new(Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-split-none-{}", std::process::id())))));
        assert_eq!(a.park(&snap, "@1", "main"), Err(SPLIT_AGENT_PARK.to_string()));
        assert_eq!(a.park(&snap, "@4", "main"), Err(SPLIT_AGENT_PARK.to_string()));
        assert_eq!(a.park(&snap, "@2", "main"), Ok("parking Dash…".to_string()));
        assert_eq!(a.park(&snap, "@3", "main"), Ok("parking Shells…".to_string()));
        assert_eq!(a.park(&snap, "entry:1790000100-12", "stash"), Err("already parked".to_string()));
        // A busy split says it is working first (stash.sh's order).
        let busy = Snapshot::parse(&row("main", 1, "@1", &[("state", "running"), ("summary", "Busy"), ("panes", "2")]));
        assert_eq!(a.park(&busy, "@1", "main"), Err("Busy is working, can't park".to_string()));
    }

    /// A stashed entry (no window): go reopens it through closed-tabs.sh on
    /// the client's session and tty, discard unpins it into the backlog;
    /// neither looks for a window. (The server does not exist: nothing runs;
    /// tests/parity.rs runs both against a real one.)
    #[test]
    fn a_stashed_entry_reopens_and_unpins() {
        use crate::tmux::tests::row;
        let a = Actions { tmux: Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-entry-none-{}", std::process::id())))),
            scripts: PathBuf::from("/s") };
        assert_eq!(a.reopen_line("main", "/dev/ttys004", "1790000100-12"),
            "'/s/closed-tabs.sh' 'reopen' 'main' '/dev/ttys004' '1790000100-12'");
        assert_eq!(a.unpin_line("1790000100-12"), "'/s/closed-tabs.sh' 'unpin' '1790000100-12'");
        let snap = Snapshot::parse(&[
            row("main", 1, "@1", &[("state", "idle")]),
            row("work", 1, "@2", &[]),
            "\x1fclient\x1f/dev/ttys004\x1f@1\x1fmain".into(),
            "\x1fclient\x1f/dev/ttys005\x1f@2".into(),
        ].join("\n"));
        assert_eq!(client_session(&snap, "/dev/ttys004"), "main");
        assert_eq!(client_session(&snap, "/dev/ttys005"), "work"); // an old row: its window's session
        assert_eq!(client_session(&snap, "/dev/ttys999"), "");
        assert_eq!(a.go(&snap, "/dev/ttys004", "entry:1790000100-12", "stash"), Ok(()));
        assert_eq!(a.close(&snap, "/dev/ttys004", "entry:1790000100-12", "stash"), Ok(Started { ing: "discarding…".into(), done: "discarded · ⌘Z brings it back".into(), pane: None }));
    }

    /// Snooze: snooze.sh's menu on the client for `w:@N` (a tab or a stash
    /// window) or `p:<id>` (a stashed entry), after the menu's popup has
    /// gone; a tab outside the stash is refused up front as park refuses
    /// it, a stash window is not (its wake is only set). The server does not
    /// exist: nothing runs.
    #[test]
    fn snooze_opens_snooze_sh_menu() {
        use crate::tmux::tests::row;
        let a = Actions { tmux: Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-snooze-none-{}", std::process::id())))),
            scripts: PathBuf::from("/s") };
        assert_eq!(a.snooze_line("/dev/ttys004", "w:@5", None), "'/s/snooze.sh' 'menu' '/dev/ttys004' 'w:@5'");
        let waited = a.snooze_line("/dev/ttys004", "p:1-2", Some(4242));
        assert!(waited.starts_with("n=0; while kill -0 4242 2>/dev/null && [ $n -lt 250 ]; do sleep 0.02;"), "{waited}");
        assert!(waited.ends_with("; '/s/snooze.sh' 'menu' '/dev/ttys004' 'p:1-2'") && !waited.contains('#'), "{waited}");
        // The probe: a 1×1 popup on that client, retried while it can't open.
        assert!(waited.contains("done; m=$(mktemp -u ") && waited.contains("tmux display-popup -c '/dev/ttys004' -B -w 1 -h 1"),
            "{waited}");
        // Valid sh (the line run-shell hands to /bin/sh).
        let o = std::process::Command::new("/bin/sh").args(["-n", "-c", &waited]).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let snap = Snapshot::parse(&[
            row("main", 1, "@1", &[("state", "idle"), ("summary", "Quiet")]),
            row("main", 2, "@2", &[("state", "running"), ("summary", "Busy")]),
            row("main", 3, "@3", &[("home", "1")]),
            row("stash", 1, "@4", &[("state", "running"), ("summary", "Parked busy")]),
        ].join("\n"));
        let ok = Ok("snooze until…".to_string());
        assert_eq!(a.snooze(&snap, "/dev/x", "@1", "main", None), ok);
        assert_eq!(a.snooze(&snap, "/dev/x", "@4", "stash", None), ok);
        assert_eq!(a.snooze(&snap, "/dev/x", "entry:1-2", "stash", None), ok);
        assert_eq!(a.snooze(&snap, "/dev/x", "@2", "main", None), Err("Busy is working, can't snooze".to_string()));
        assert_eq!(a.snooze(&snap, "/dev/x", "@3", "main", None), Err(HOME_PARK.to_string()));
        assert_eq!(a.snooze(&snap, "/dev/x", "@9", "main", None), Err(PANE_GONE.to_string()));
        assert_eq!(a.snooze(&snap, "/dev/x", "@1", "work", None), Err(TAB_MOVED.to_string()));
    }

    /// Discarding a stash window: an idle shell, ⌘Z brings it back; a
    /// frozen or cold one, ⌘Z reopens only a shell in its cwd; a window
    /// suspended the older way (`@stash_session`) is a plain kill-window,
    /// its session id in the stash log. (The server does not exist:
    /// kill-many runs nowhere.)
    #[test]
    fn discard_words_tell_a_legacy_suspend() {
        use crate::tmux::tests::row;
        let snap = Snapshot::parse(&[
            row("stash", 1, "@1", &[("stash_label", "Idle sh")]),
            row("stash", 2, "@2", &[("stash_label", "Old agent"), ("stash_session", "sid-9")]),
            row("stash", 3, "@3", &[("stash_label", "Dev server"), ("stash_frozen", "0 42 npm run dev /x")]),
            row("stash", 4, "@4", &[("stash_label", "Cold vim"), ("stash_cold", "1")]),
        ].join("\n"));
        let a = Actions::new(Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-discard-none-{}", std::process::id())))));
        let done = |win: &str| a.close(&snap, "/dev/x", win, "stash").map(|s| s.done);
        assert_eq!(a.close(&snap, "/dev/x", "@1", "stash").map(|s| s.ing), Ok("discarding Idle sh…".to_string()));
        assert_eq!(done("@1"), Ok("discarded Idle sh · ⌘Z brings it back".to_string()));
        assert_eq!(done("@2"), Ok("discarded Old agent · its session id is in the stash log".to_string()));
        assert_eq!(done("@3"), Ok("closed Dev server · ⌘Z reopens a shell there".to_string()));
        assert_eq!(done("@4"), Ok("closed Cold vim · ⌘Z reopens a shell there".to_string()));
    }

    /// A rate-limited agent is paused: quiet, so parkable like any paused
    /// one. Its resume is `agent-pause.py limit-resume <win>` (never the
    /// pause key's `resume`), offered only once allowed: lifted, unknown
    /// (a model limit: only Mack can act), or past the reset; before it,
    /// refused here with "rate-limited until <t>", as the script would. The
    /// server does not exist, so an accepted resume runs nothing.
    #[test]
    fn limited_agents_park_and_resume_through_limit_resume() {
        use crate::tmux::tests::row;
        let now = 1_000_000.0;
        let lim = |r: i64| format!("{r} five_hour 999000");
        let snap = Snapshot::parse(&[
            row("main", 1, "@1", &[("state", "paused"), ("paused", "999000"), ("limit", &lim(1_003_600)), ("summary", "Held")]),
            row("main", 2, "@2", &[("state", "paused"), ("paused", "999000"), ("limit", &lim(999_000)), ("limit_lifted", "999500"),
                ("summary", "Lifted")]),
            row("main", 3, "@3", &[("state", "paused"), ("paused", "999000"), ("limit", "0 model 999000"), ("summary", "Model")]),
            row("main", 4, "@4", &[("state", "paused"), ("paused", "999000"), ("limit", &lim(999_800)), ("summary", "Past")]),
            row("main", 5, "@5", &[("state", "running"), ("limit", &lim(1_003_600)), ("summary", "Again")]),
            row("main", 6, "@6", &[("state", "paused"), ("paused", "999000"), ("summary", "Plain")]),
            // 50 s past its reset: inside agent-pause.py's 120 s grace.
            row("main", 7, "@7", &[("state", "paused"), ("paused", "999000"), ("limit", &lim(999_950)), ("summary", "Grace")]),
        ].join("\n"));
        let a = Actions::new(Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-limit-none-{}", std::process::id())))));
        // Rate-limited: stash.sh's gate (`safe_to_close`) refuses it.
        assert_eq!(park_refused_busy(snap.rows("@1").next().unwrap()).as_deref(), Some("rate-limited: auto-resume pending"));
        assert_eq!(a.park(&snap, "@1", "main"), Err("Held: rate-limited: auto-resume pending, can't park".to_string()));
        let line = a.limit_resume_line("@2");
        assert!(line.ends_with("agent-pause.py' 'limit-resume' '@2'"), "{line}");
        assert_eq!(a.limit_resume(&snap, "@1", now), Err(format!("rate-limited until {}", crate::text::when(1_003_600, now))));
        assert_eq!(a.limit_resume(&snap, "@2", now), Ok("resuming Lifted…".to_string()));
        assert_eq!(a.limit_resume(&snap, "@3", now), Ok("resuming Model…".to_string()));
        assert_eq!(a.limit_resume(&snap, "@4", now), Ok("resuming Past…".to_string()));
        assert_eq!(a.limit_resume(&snap, "@5", now), Err("not rate-limited any more".to_string()));
        assert_eq!(a.limit_resume(&snap, "@6", now), Err("not rate-limited any more".to_string()));
        assert_eq!(a.limit_resume(&snap, "@99", now), Err(PANE_GONE.to_string()));
        assert_eq!(a.limit_resume(&snap, "@7", now),
            Err(format!("limit just reset · auto-continue first, try after {}", crate::text::when(999_950 + 120, now))));
    }

    /// Going to a pending space's claude (its card, a NEEDS YOU card, the
    /// menu's Enter: all [`Actions::go`]) opens its popup, `space.sh
    /// pending-open <win> <client>`, never agent-jump.sh's select; its
    /// header ([`Actions::open_pending`]) the same, only while the window is
    /// still pending. A fake agent-jump.sh records any jump; the server does
    /// not exist, so the popup's run-shell runs nothing.
    #[test]
    fn a_pending_space_opens_its_popup() {
        use crate::tmux::tests::row;
        let dir = std::env::temp_dir().join(format!("agentui-pending-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mark = dir.join("jumped");
        std::fs::write(dir.join("agent-jump.sh"), format!("echo \"$@\" >> '{}'\n", mark.display())).unwrap();
        let mut a = Actions::new(Tmux::with_socket(Some(crate::tmux::Socket::Name(format!("agentui-pend-none-{}", std::process::id())))));
        a.scripts = dir.clone();
        assert_eq!(a.pending_open_line("@7", "/dev/ttys004"),
            format!("'{}/space.sh' 'pending-open' '@7' '/dev/ttys004'", dir.display()));
        let snap = Snapshot::parse(&[
            row("pending", 1, "@7", &[("state", "needs-input"), ("pending_space", "3"), ("space_hidden", "1")]),
            row("pending", 2, "@8", &[("state", "idle"), ("space_hidden", "1")]),
            row("main", 1, "@2", &[("state", "idle")]),
        ].join("\n"));
        assert_eq!(a.go(&snap, "/dev/ttys004", "@7", "pending"), Ok(()));
        assert_eq!(a.open_pending(&snap, "/dev/ttys004", "@7"), Ok(()));
        assert!(!mark.exists(), "a pending window is never selected");
        // Not pending (no number; adopted meanwhile; gone): refused.
        assert_eq!(a.open_pending(&snap, "/dev/ttys004", "@8"), Err(format!("{TAB_MOVED} · pick it again")));
        assert_eq!(a.open_pending(&snap, "/dev/ttys004", "@2"), Err(format!("{TAB_MOVED} · pick it again")));
        assert_eq!(a.open_pending(&snap, "/dev/ttys004", "@9"), Err(PANE_GONE.into()));
        // Any other window: agent-jump.sh goto, as ever.
        assert_eq!(a.go(&snap, "/dev/ttys004", "@2", "main"), Ok(()));
        assert_eq!(std::fs::read_to_string(&mark).unwrap(), "goto /dev/ttys004 @2 main\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_words() {
        assert_eq!(watcher_problem(None).as_deref(), Some("not running"));
        assert_eq!(watcher_problem(Some(42.7)).as_deref(), Some("stalled 42s"));
        assert_eq!(watcher_problem(Some(3.0)), None);
    }

    /// A script that could not run is said: only it knows, and its own toast
    /// never came.
    #[test]
    fn a_jump_that_never_ran_is_an_error() {
        let sh = |line: &str| {
            let mut c = std::process::Command::new("/bin/sh");
            c.args(["-c", line]);
            ran("x.sh goto", proc::run(c, None, Duration::from_secs(5)))
        };
        assert_eq!(sh("exit 0"), Ok(()));
        assert_eq!(sh("echo 'no such file' >&2; exit 127"), Err("x.sh goto failed: no such file".into()));
        assert!(sh("exit 3").unwrap_err().starts_with("x.sh goto failed: "));
    }
}
