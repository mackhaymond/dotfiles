//! LEFTOVERS: things running that no open tab owns, and ⇧X's cleanup.
//!
//! Two kinds, read every [`EVERY`] while the overview is open (one tmux
//! call, a directory of small files, `kill(pid, 0)`s; never a fork):
//!
//! - **Orphan ptys**: tmux-pty-mcp windows (the hidden `agents` session)
//!   that the server itself has tagged `@pty_orphaned_at`. It sets that tag
//!   only once its identity-checked owner test says the owning Claude is
//!   gone (`~/code/tmux-pty-mcp`, `windowSweep`), clears it when the owner
//!   comes back, and reaps the window itself [`GRACE_MS`] later (its 5 min
//!   sweep). Until then a `claude --resume` adopts it back, so it stays.
//! - **Tabless sessions**: a live Claude (`~/.claude/sessions/<pid>.json`,
//!   its pid alive and its argv a claude) whose recorded pane (`"tmux":
//!   "s:@w.%p"`) no longer exists in this server.
//!
//! ⇧X cleans up ONLY what is proven orphaned ([`Verdict::Clean`]): a pty
//! window tagged orphaned longer ago than the grace period, not `persist`,
//! its last Claude pid (`@pty_claude_pid`) dead, its Claude session id
//! (`@pty_claude_sid`) held by no live process (pty-mcp's `sids/<pid>`
//! files, Claude's session files), and EVERY pane of it an idle shell with
//! nothing else on its terminal (no background job: libproc's processes by
//! tty). Everything else is listed with why it stays: still in its grace
//! period (resumable), kept on purpose (`persist`), running something, its
//! owner possibly alive. A tabless Claude is never stopped: it is a live
//! session (its tab may be in another tmux server or a GUI terminal; that
//! cannot be told apart cheaply). No GUI app is ever touched; neither is a
//! parked tab (the `stash` session is a tab).
//!
//! THE TEARDOWN ([`tear_down`]) stands in for pty-mcp's grace reap (it has
//! no endpoint to tear down another session's window): read the window
//! again and judge it again; leave it if anything but its shell is on a
//! pane's terminal (nothing is ever signalled: a Clean window has nothing
//! to hang up); then a `kill-window` that tmux runs only while the window
//! is still in `agents` with the very orphan tag just judged (one
//! `if-shell -F`: no gap for a resume to slip into); then, once tmux no
//! longer lists it, the exit record pty-mcp writes for its own teardowns
//! (the armed-trap line included), in `exits.log` and the pty's log, the
//! reason naming the overview.

use crate::json::{self, Value};
use crate::tmux::Tmux;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How often the open overview reads them again.
pub const EVERY: Duration = Duration::from_secs(10);
/// tmux-pty-mcp's grace period (`PTY_MCP_GRACE_MS`, its default 1 h; the
/// LaunchAgent sets none).
pub const GRACE_MS: i64 = 60 * 60 * 1000;
/// The tmux session pty-mcp keeps its windows in.
pub const PTY_SESSION: &str = "agents";
/// Foreground commands that mean "an idle shell".
const SHELLS: [&str; 6] = ["zsh", "-zsh", "bash", "-bash", "sh", "fish"];
const SEP: &str = ";;";
/// pty-mcp rotates `exits.log` past this (its `EXITS_MAX_BYTES`).
const EXITS_MAX: u64 = 2 * 1024 * 1024;

/// The one tmux read: every pane of the server, its window's pty tags. No
/// free text but the last field (the foreground command; `splitn` keeps a
/// separator inside it): never `window_name`, which may hold anything.
pub const FORMAT: &str = "#{session_name};;#{window_id};;#{pane_id};;#{pane_pid};;#{pane_tty};;#{@pty_session};;#{@pty_name};;#{@pty_persist};;#{@pty_orphaned_at};;#{@pty_claude_sid};;#{@pty_claude_pid};;#{pane_current_command}";
const FIELDS: usize = 12;

/// One pane of a pty window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pane {
    /// Its shell.
    pub pid: i32,
    /// `/dev/ttysNNN`.
    pub tty: String,
    /// Its foreground command.
    pub fg: String,
}

/// One pty-mcp window whose owner is gone (or, `persist`, kept anyway).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrphanPty {
    pub wid: String,
    /// `@pty_session` (the owning pty-mcp session id).
    pub session: String,
    /// `@pty_name`, else the window id.
    pub name: String,
    /// `@pty_name` as set ("" when none).
    pub pty_name: String,
    pub persist: bool,
    /// When pty-mcp tagged it orphaned (epoch ms), and the tag as written.
    pub orphaned_at: Option<i64>,
    pub tag: String,
    pub claude_sid: String,
    pub claude_pid: i32,
    /// Every pane (a window may have been split).
    pub panes: Vec<Pane>,
}

/// A live Claude whose tab is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tabless {
    pub pid: i32,
    pub sid: String,
    pub cwd: String,
    /// Epoch ms.
    pub started_at: i64,
    /// The pane it last ran in (`session:@w.%p`).
    pub pane: String,
}

/// What the box shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Leftovers {
    pub ptys: Vec<OrphanPty>,
    pub tabless: Vec<Tabless>,
    /// pty-mcp windows with a live owner, and how many run something.
    pub live_ptys: usize,
    pub busy_ptys: usize,
    /// Session ids some live process holds (pty-mcp's `sids/`, Claude's
    /// session files): a pty tagged with one is not orphaned.
    pub live_sids: HashSet<String>,
    /// When it was read (epoch ms).
    pub read_at: i64,
}

/// What ⇧X may do with an orphan pty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Proven orphaned: may be torn down.
    Clean,
    /// Still adoptable by a `claude --resume` for this many more seconds.
    Grace(i64),
    /// `@pty_persist`: kept on purpose.
    Persist,
    /// Its Claude pid answers, or its session id is live: maybe not gone.
    OwnerAlive,
    /// Something other than an idle shell runs in it (a pane's foreground,
    /// or a background job on a pane's terminal).
    Busy(String),
}

impl Verdict {
    /// Why it stays, in a few words (Clean: "").
    pub fn why(&self) -> String {
        match self {
            Verdict::Clean => String::new(),
            Verdict::Grace(s) => format!("resumable {} more", dur(*s)),
            Verdict::Persist => "persist: kept on purpose".into(),
            Verdict::OwnerAlive => "its claude may be alive".into(),
            Verdict::Busy(c) => format!("running {c}"),
        }
    }
}

/// What the liveness checks ask (tests fake it).
pub trait Alive {
    fn alive(&self, pid: i32) -> bool;
    /// Whether `pid`'s argv is a claude's (None: unreadable).
    fn is_claude(&self, pid: i32) -> Option<bool>;
    /// Every process whose controlling terminal is `tty` (None: unreadable).
    fn on_tty(&self, tty: &str) -> Option<Vec<i32>>;
}

/// The kernel's answers (`kill(pid, 0)`, `KERN_PROCARGS2`, libproc's
/// `proc_listpids(PROC_TTY_ONLY)`); never a fork.
pub struct LiveAlive;

impl Alive for LiveAlive {
    fn alive(&self, pid: i32) -> bool {
        pid > 0 && crate::sidebar::term::alive(pid)
    }
    fn is_claude(&self, pid: i32) -> Option<bool> {
        use crate::pins::Procs;
        let a = crate::pins::LiveProcs.argv(pid)?;
        Some(a.iter().take(2).any(|s| Path::new(s).file_name().and_then(|n| n.to_str()).is_some_and(|n| n == "claude" || n.starts_with("claude-") || n == "cli.js")))
    }
    fn on_tty(&self, tty: &str) -> Option<Vec<i32>> {
        sys::on_tty(tty)
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use std::ffi::c_void;
    use std::os::unix::fs::MetadataExt;

    const PROC_TTY_ONLY: u32 = 3;

    extern "C" {
        fn proc_listpids(kind: u32, typeinfo: u32, buffer: *mut c_void, buffersize: i32) -> i32;
    }

    /// The processes whose controlling terminal is `tty`'s device.
    pub fn on_tty(tty: &str) -> Option<Vec<i32>> {
        let dev = std::fs::metadata(tty).ok()?.rdev() as u32;
        // (Asked twice: the size, then the list, with room for a few more.)
        let n = unsafe { proc_listpids(PROC_TTY_ONLY, dev, std::ptr::null_mut(), 0) };
        if n < 0 {
            return None;
        }
        let mut buf = vec![0i32; (n as usize / 4) + 32];
        let got = unsafe { proc_listpids(PROC_TTY_ONLY, dev, buf.as_mut_ptr().cast(), (buf.len() * 4) as i32) };
        if got < 0 {
            return None;
        }
        buf.truncate(got as usize / 4);
        buf.retain(|p| *p > 0);
        Some(buf)
    }
}

#[cfg(not(target_os = "macos"))]
mod sys {
    pub fn on_tty(_: &str) -> Option<Vec<i32>> {
        None
    }
}

/// `p`'s verdict at `now_ms` (the terminals asked last: only for a pty
/// that passed everything else).
pub fn verdict(p: &OrphanPty, l: &Leftovers, now_ms: i64, alive: &dyn Alive) -> Verdict {
    if p.persist {
        return Verdict::Persist;
    }
    let Some(at) = p.orphaned_at else { return Verdict::OwnerAlive };
    let left = GRACE_MS - (now_ms - at);
    if left > 0 {
        return Verdict::Grace((left + 999) / 1000);
    }
    if (!p.claude_sid.is_empty() && l.live_sids.contains(&p.claude_sid)) || alive.alive(p.claude_pid) {
        return Verdict::OwnerAlive;
    }
    if p.panes.is_empty() {
        return Verdict::Busy("?".into());
    }
    for pane in &p.panes {
        if !SHELLS.contains(&pane.fg.as_str()) {
            return Verdict::Busy(if pane.fg.is_empty() { "?".into() } else { pane.fg.clone() });
        }
    }
    for pane in &p.panes {
        match alive.on_tty(&pane.tty) {
            Some(pids) if pids.contains(&pane.pid) => {
                if pids.iter().any(|q| *q != pane.pid) {
                    return Verdict::Busy("a background job".into());
                }
            }
            // (Its shell not on that terminal, or unreadable: can't tell.)
            _ => return Verdict::Busy("? (its terminal unreadable)".into()),
        }
    }
    Verdict::Clean
}

/// `s` seconds as `12s` / `5m` / `3h` / `2d`.
pub fn dur(s: i64) -> String {
    crate::text::ago(Some(0), s.max(0) as f64)
}

/// The epoch ms now.
pub fn now_ms() -> i64 {
    (crate::text::now() * 1000.0) as i64
}

/// pty-mcp's state dir (`$AGENT_UI_PTY_STATE`, else
/// `~/.local/state/tmux-pty-mcp`).
pub fn pty_state_dir() -> PathBuf {
    match std::env::var("AGENT_UI_PTY_STATE") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/tmux-pty-mcp"),
    }
}

/// Read them now: the panes from tmux (None: tmux did not answer).
pub fn read(tmux: &Tmux) -> Option<Leftovers> {
    let out = tmux.run(&["list-panes", "-a", "-F", FORMAT]).ok().filter(|o| o.ok())?;
    Some(build(&out.stdout, &crate::pins::claude_sessions_dir(), &pty_state_dir().join("sids"), now_ms(), &LiveAlive))
}

/// The pure half of [`read`]: `panes` is [`FORMAT`]'s output.
pub fn build(panes: &str, sessions: &Path, sids: &Path, now_ms: i64, alive: &dyn Alive) -> Leftovers {
    let mut l = Leftovers { read_at: now_ms, ..Leftovers::default() };
    let mut pane_ids: HashSet<String> = HashSet::new();
    let mut wins: Vec<OrphanPty> = Vec::new();
    for line in panes.lines() {
        let f: Vec<&str> = line.splitn(FIELDS, SEP).collect();
        if f.len() < FIELDS {
            continue;
        }
        pane_ids.insert(f[2].to_string());
        let (sess, wid, owner, tag) = (f[0], f[1], f[5], f[8]);
        if sess != PTY_SESSION || (owner.is_empty() && tag.is_empty()) {
            continue;
        }
        let pane = Pane { pid: f[3].parse().unwrap_or(0), tty: f[4].to_string(), fg: f[11].to_string() };
        if let Some(w) = wins.iter_mut().find(|w| w.wid == wid) {
            w.panes.push(pane);
            continue;
        }
        wins.push(OrphanPty {
            wid: wid.to_string(),
            session: owner.to_string(),
            name: if f[6].is_empty() { wid.to_string() } else { f[6].to_string() },
            pty_name: f[6].to_string(),
            persist: !f[7].is_empty() && f[7] != "0",
            orphaned_at: tag.parse().ok(),
            tag: tag.to_string(),
            claude_sid: f[9].to_string(),
            claude_pid: f[10].parse().unwrap_or(0),
            panes: vec![pane],
        });
    }
    for p in wins {
        let gone = p.orphaned_at.is_some() || (p.persist && !alive.alive(p.claude_pid));
        if gone {
            l.ptys.push(p);
        } else {
            l.live_ptys += 1;
            l.busy_ptys += usize::from(p.panes.iter().any(|q| !SHELLS.contains(&q.fg.as_str())));
        }
    }
    // pty-mcp's sids/<pid> (the claude session id each live pid holds).
    if let Ok(rd) = std::fs::read_dir(sids) {
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
            if alive.alive(pid) {
                if let Ok(s) = std::fs::read_to_string(e.path()) {
                    let s = s.trim();
                    if !s.is_empty() {
                        l.live_sids.insert(s.to_string());
                    }
                }
            }
        }
    }
    // Claude's session files: live sids, and the tabless.
    if let Ok(rd) = std::fs::read_dir(sessions) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let Ok(v) = json::parse(&text) else { continue };
            let pid = v.get("pid").and_then(Value::as_f64).map_or(0, |n| n as i32);
            if !alive.alive(pid) {
                continue;
            }
            let sid = v.get("sessionId").and_then(Value::as_str).unwrap_or("").to_string();
            if !sid.is_empty() {
                l.live_sids.insert(sid.clone());
            }
            let Some(pane) = v.get("tmux").and_then(Value::as_str) else { continue };
            let Some(pid_pane) = pane.rsplit_once('.').map(|(_, p)| p).filter(|p| p.starts_with('%')) else { continue };
            if pane_ids.contains(pid_pane) || alive.is_claude(pid) != Some(true) {
                continue;
            }
            l.tabless.push(Tabless {
                pid,
                sid,
                cwd: v.get("cwd").and_then(Value::as_str).unwrap_or("").to_string(),
                started_at: v.get("startedAt").and_then(Value::as_f64).map_or(0, |n| n as i64),
                pane: pane.to_string(),
            });
        }
    }
    l.ptys.sort_by(|a, b| a.orphaned_at.cmp(&b.orphaned_at).then(a.wid.cmp(&b.wid)));
    l.tabless.sort_by_key(|t| (t.started_at, t.pid));
    l
}

/// What ⇧X would do: the ptys proven orphaned (window id, name), and when
/// there are none, why not (one line).
pub fn plan(l: &Leftovers, now_ms: i64, alive: &dyn Alive) -> (Vec<(String, String)>, String) {
    let mut clean = Vec::new();
    let mut why: Vec<String> = Vec::new();
    for p in &l.ptys {
        match verdict(p, l, now_ms, alive) {
            Verdict::Clean => clean.push((p.wid.clone(), p.name.clone())),
            v => why.push(format!("{}: {}", p.name, v.why())),
        }
    }
    if !l.tabless.is_empty() {
        let n = l.tabless.len();
        why.push(format!("{n} claude{} with no tab: still running, ⇧X never stops one", if n == 1 { "" } else { "s" }));
    }
    let why = if !clean.is_empty() {
        String::new()
    } else if why.is_empty() {
        "nothing to clean up".into()
    } else {
        format!("nothing proven orphaned: {}", why.join(" · "))
    };
    (clean, why)
}

/// One line of the box.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// `pty <name>` / `claude <sid head>`.
    pub what: String,
    /// What it is: `zsh · owner gone 11m`, `~/x · tab gone · pid 3 · up 2d`.
    pub detail: String,
    /// Why it stays ("" when ⇧X cleans it).
    pub why: String,
    pub clean: bool,
}

/// What the overview draws: the box's rows, the live pty count, and ⇧X's
/// [`plan`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub rows: Vec<Row>,
    pub live_ptys: usize,
    pub busy_ptys: usize,
    pub clean: Vec<(String, String)>,
    pub why: String,
}

/// `p` with `$HOME` written `~`.
fn tilde(p: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() && (p == h || p.starts_with(&format!("{h}/"))) => format!("~{}", &p[h.len()..]),
        _ => p.to_string(),
    }
}

/// `l` as the box shows it at `now_ms`.
pub fn summary(l: &Leftovers, now_ms: i64, alive: &dyn Alive) -> Summary {
    let mut rows = Vec::new();
    for p in &l.ptys {
        let v = verdict(p, l, now_ms, alive);
        let fgs: Vec<&str> = p.panes.iter().map(|q| if q.fg.is_empty() { "?" } else { q.fg.as_str() }).collect();
        let mut d = vec![if fgs.is_empty() { "?".to_string() } else { fgs.join("+") }];
        match p.orphaned_at {
            Some(at) => d.push(format!("owner gone {}", dur((now_ms - at) / 1000))),
            None => d.push("owner gone".into()),
        }
        rows.push(Row { what: format!("pty {}", p.name), detail: d.join(" · "), why: v.why(), clean: v == Verdict::Clean });
    }
    for t in &l.tabless {
        let mut d = Vec::new();
        if !t.cwd.is_empty() {
            d.push(tilde(&t.cwd));
        }
        d.push(format!("tab gone · pid {}", t.pid));
        if t.started_at > 0 {
            d.push(format!("up {}", dur((now_ms - t.started_at) / 1000)));
        }
        let head: String = t.sid.chars().take(8).collect();
        rows.push(Row { what: format!("claude {head}"), detail: d.join(" · "), why: "still running: ⇧X leaves it".into(), clean: false });
    }
    // The ones ⇧X cleans first.
    rows.sort_by_key(|r| !r.clean);
    let (clean, why) = plan(l, now_ms, alive);
    Summary { rows, live_ptys: l.live_ptys, busy_ptys: l.busy_ptys, clean, why }
}

/// How one teardown went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Torn {
    /// Gone, its exit recorded.
    Done,
    /// Left as it is, and why.
    Left(String),
}

/// The `if-shell -F` condition: still in `agents`, still tagged `tag`.
pub fn guard(tag: &str) -> Option<String> {
    (!tag.is_empty() && tag.bytes().all(|b| b.is_ascii_digit())).then(|| format!("#{{&&:#{{==:#{{session_name}},{PTY_SESSION}}},#{{==:#{{@pty_orphaned_at}},{tag}}}}}"))
}

/// Whether `wid` is still a window of the server: Some(false) only when
/// tmux answered and no longer lists it; None when tmux did not answer.
fn listed(tmux: &Tmux, wid: &str) -> Option<bool> {
    let o = tmux.run(&["list-windows", "-a", "-F", "#{window_id}"]).ok().filter(|o| o.ok())?;
    Some(o.stdout.lines().any(|l| l.trim() == wid))
}

/// Tear the window `wid` down if it is (still) proven orphaned: read it
/// again, judge it again, check nothing started on its terminals since,
/// kill it under the tag guard, and only once tmux no longer lists it,
/// record the exit. Nothing is ever signalled: the Clean verdict proved
/// each terminal holds only its shell, so the kill is the whole teardown.
/// `state`: pty-mcp's state dir.
pub fn tear_down(tmux: &Tmux, wid: &str, state: &Path, alive: &dyn Alive) -> Torn {
    if wid.len() < 2 || !wid.starts_with('@') || !wid[1..].bytes().all(|b| b.is_ascii_digit()) {
        return Torn::Left("not a window id".into());
    }
    let now = now_ms();
    let text = match tmux.run(&["list-panes", "-t", wid, "-F", FORMAT]).ok().filter(|o| o.ok()) {
        Some(o) => o.stdout,
        None => {
            return Torn::Left(if listed(tmux, wid) == Some(false) { "gone already" } else { "tmux did not answer" }.into());
        }
    };
    // (The live sids read again too: a resume since is seen.)
    let l = build(&text, &crate::pins::claude_sessions_dir(), &state.join("sids"), now, alive);
    let Some(p) = l.ptys.iter().find(|p| p.wid == wid) else { return Torn::Left("no longer orphaned".into()) };
    match verdict(p, &l, now, alive) {
        Verdict::Clean => {}
        v => return Torn::Left(v.why()),
    }
    let Some(cond) = guard(&p.tag) else { return Torn::Left("its orphan tag is not a time".into()) };
    // Anything on a terminal but its shell (and this process) since the
    // verdict: leave it be.
    let me = std::process::id() as i32;
    for pane in &p.panes {
        match alive.on_tty(&pane.tty) {
            Some(pids) if pids.contains(&pane.pid) => {
                if pids.iter().any(|q| *q != pane.pid && *q != me) {
                    return Torn::Left("something started on its terminal".into());
                }
            }
            _ => return Torn::Left("its terminal unreadable".into()),
        }
    }
    // pty-mcp's log base: `${session || windowName}.${ptyName || ""}`; the
    // window name read for this one window by id, only when needed.
    let first = if p.session.is_empty() {
        match tmux.run(&["display-message", "-p", "-t", wid, "#{window_name}"]).ok().filter(|o| o.ok()) {
            Some(o) => o.stdout.trim_end_matches('\n').to_string(),
            None => return Torn::Left("tmux did not answer".into()),
        }
    } else {
        p.session.clone()
    };
    let base = format!("{first}.{}", p.pty_name);
    // (Read before the kill: the record names what the dying shell runs.)
    let traps = armed_trap_lines(&state.join("traps.noindex").join(format!("{base}.trap")));
    let kill = format!("kill-window -t {wid}");
    let _ = tmux.run(&["if-shell", "-F", "-t", wid, &cond, &kill]);
    match listed(tmux, wid) {
        Some(false) => {}
        Some(true) => return Torn::Left("changed just before the kill".into()),
        None => return Torn::Left("tmux did not answer".into()),
    }
    let mins = p.orphaned_at.map_or(0, |at| round_mins(now - at));
    let mut lines = vec![format!(
        "pty \"{}\" ({}) torn down at {} — reason: overview ⇧X cleanup (orphaned {mins} min ago, owning claude gone)",
        p.pty_name,
        p.session,
        crate::text::iso_stamp(now / 1000)
    )];
    lines.extend(traps);
    record_exit(state, &base, &lines);
    Torn::Done
}

/// `ms` in whole minutes as JavaScript's `Math.round` rounds them (half up).
pub fn round_mins(ms: i64) -> i64 {
    (ms + 30_000).div_euclid(60_000)
}

/// One `trap -- <body> SIG` of zsh's listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trap {
    pub sig: String,
    pub body: String,
}

/// pty-mcp's `parseTraps`: records split on a line STARTING `trap -- `
/// (a body may span lines); a `$'…'` body unescaped as it does, a `'…'`
/// one unquoted.
pub fn parse_traps(raw: &str) -> Vec<Trap> {
    let mut starts = Vec::new();
    let mut i = 0;
    while let Some(j) = raw[i..].find("trap -- ") {
        let at = i + j;
        if at == 0 || raw.as_bytes()[at - 1] == b'\n' {
            starts.push(at);
        }
        i = at + 1;
    }
    let mut out = Vec::new();
    for (k, &a) in starts.iter().enumerate() {
        let end = starts.get(k + 1).map_or(raw.len(), |&b| b);
        let chunk = raw[a..end].trim_end_matches('\n');
        let rest = &chunk["trap -- ".len()..];
        let Some(sp) = rest.rfind(' ') else { continue };
        let (body, sig) = (&rest[..sp], &rest[sp + 1..]);
        let mut sc = sig.chars();
        if !sc.next().is_some_and(|c| c.is_ascii_alphabetic()) || !sc.all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let body = if body.len() >= 3 && body.starts_with("$'") && body.ends_with('\'') {
            let b = body[2..body.len() - 1].replace("\\n", "\n").replace("\\t", "\t");
            let mut o = String::with_capacity(b.len());
            let mut cs = b.chars().peekable();
            while let Some(c) = cs.next() {
                if c == '\\' && matches!(cs.peek(), Some('\'' | '"' | '\\')) {
                    o.push(cs.next().unwrap_or('\\'));
                } else {
                    o.push(c);
                }
            }
            o
        } else if body.len() >= 2 && body.starts_with('\'') && body.ends_with('\'') {
            body[1..body.len() - 1].to_string()
        } else {
            body.to_string()
        };
        out.push(Trap { sig: sig.to_string(), body });
    }
    out
}

/// pty-mcp's `armedTrapLines`: the EXIT/HUP/TERM traps of the shell's last
/// snapshot, as the one line its records carry (none: no line).
pub fn armed_trap_lines(trap_file: &Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(trap_file) else { return vec![] };
    let traps: Vec<String> = parse_traps(&raw)
        .into_iter()
        .filter(|t| ["EXIT", "HUP", "TERM"].contains(&t.sig.as_str()))
        .map(|t| {
            let body = t.body.split_whitespace().collect::<Vec<_>>().join(" ");
            let body = if body.chars().count() > 300 { body.chars().take(300).collect::<String>() + "…" } else { body };
            format!("{}: {body}", t.sig)
        })
        .collect();
    if traps.is_empty() {
        return vec![];
    }
    vec![format!("  traps armed as of its last command, about to run unobserved — {}", traps.join("; "))]
}

/// pty-mcp's `recordExit`: the lines, each `-- [tmux-pty-mcp] `-prefixed,
/// onto `exits.log` (moved to `exits.log.1` past [`EXITS_MAX`]) and onto
/// the pty's own log (`logs.noindex/<base>.log`) when it exists.
pub fn record_exit(state: &Path, base: &str, lines: &[String]) {
    use std::io::Write;
    let block = lines.iter().map(|l| format!("-- [tmux-pty-mcp] {l}")).collect::<Vec<_>>().join("\n") + "\n";
    let exits = state.join("exits.log");
    if std::fs::metadata(&exits).is_ok_and(|m| m.len() > EXITS_MAX) {
        let _ = std::fs::rename(&exits, state.join("exits.log.1"));
    }
    let open = |p: &Path, create: bool| {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().append(true).create(create).mode(0o600).open(p)
    };
    if let Ok(mut f) = open(&exits, true) {
        let _ = f.write_all(block.as_bytes());
    }
    let log = state.join("logs.noindex").join(format!("{base}.log"));
    if log.exists() {
        if let Ok(mut f) = open(&log, false) {
            let _ = f.write_all(format!("\n{block}").as_bytes());
        }
    }
}

/// Tear down the windows of `items` (from [`plan`]) → how many went, and
/// what was left and why.
pub fn clean(tmux: &Tmux, items: &[(String, String)], alive: &dyn Alive) -> (usize, Vec<String>) {
    let state = pty_state_dir();
    let mut done = 0;
    let mut skipped = Vec::new();
    for (wid, name) in items {
        match tear_down(tmux, wid, &state, alive) {
            Torn::Done => done += 1,
            Torn::Left(why) => skipped.push(format!("{name}: {why}")),
        }
    }
    (done, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub struct Fake {
        pub live: Vec<i32>,
        /// tty → the pids on it.
        pub ttys: Vec<(&'static str, Vec<i32>)>,
    }
    impl Alive for Fake {
        fn alive(&self, pid: i32) -> bool {
            self.live.contains(&pid)
        }
        fn is_claude(&self, pid: i32) -> Option<bool> {
            Some(self.live.contains(&pid))
        }
        fn on_tty(&self, tty: &str) -> Option<Vec<i32>> {
            self.ttys.iter().find(|(t, _)| *t == tty).map(|(_, v)| v.clone())
        }
    }

    /// A [`FORMAT`] line: (session, window, pane, pane pid, tty, owner,
    /// name, persist, tag, sid, claude pid, fg).
    fn row(f: [&str; 12]) -> String {
        f.join(SEP)
    }

    fn tmp() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!("agent-ui-left-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const NOW: i64 = 1_800_000_000_000;
    const H: i64 = 3_600_000;

    #[test]
    fn orphans_tabless_and_the_verdicts() {
        let d = tmp();
        let (sessions, sids) = (d.join("sessions"), d.join("sids"));
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::create_dir_all(&sids).unwrap();
        // A live claude whose pane %9 is gone; one in a live pane %1; a dead one.
        std::fs::write(sessions.join("500.json"), r#"{"pid":500,"sessionId":"s-tabless","cwd":"/x","startedAt":1,"tmux":"main:@4.%9"}"#).unwrap();
        std::fs::write(sessions.join("501.json"), r#"{"pid":501,"sessionId":"s-live","cwd":"/y","startedAt":2,"tmux":"main:@1.%1"}"#).unwrap();
        std::fs::write(sessions.join("502.json"), r#"{"pid":502,"sessionId":"s-dead","tmux":"main:@5.%10"}"#).unwrap();
        // pty-mcp: live pid 503 holds sid s-resumed.
        std::fs::write(sids.join("503"), "s-resumed\n").unwrap();
        let old = (NOW - 2 * H).to_string();
        let fresh = (NOW - H / 4).to_string();
        let o = old.as_str();
        let panes = [
            row(["main", "@1", "%1", "1", "/dev/ttys1", "", "", "", "", "", "", "claude"]),
            row(["agents", "@10", "%20", "20", "/dev/ttys20", "c1", "c1", "", "", "s-live", "501", "zsh"]),
            row(["agents", "@11", "%21", "21", "/dev/ttys21", "c1", "c1-build", "", "", "s-live", "501", "cargo"]),
            row(["agents", "@12", "%22", "22", "/dev/ttys22", "c2", "clean-me", "", o, "s-gone", "600", "zsh"]),
            row(["agents", "@13", "%23", "23", "/dev/ttys23", "c3", "in-grace", "", &fresh, "s-gone", "600", "zsh"]),
            row(["agents", "@14", "%24", "24", "/dev/ttys24", "c4", "busy", "", o, "s-gone", "600", "cargo"]),
            row(["agents", "@15", "%25", "25", "/dev/ttys25", "c5", "resumed", "", o, "s-resumed", "601", "zsh"]),
            row(["agents", "@16", "%26", "26", "/dev/ttys26", "c6", "kept", "1", "", "s-gone", "600", "zsh"]),
            row(["agents", "@17", "%27", "27", "/dev/ttys27", "c7", "pid-alive", "", o, "s-x", "503", "zsh"]),
            // Split: its second pane runs something.
            row(["agents", "@19", "%30", "30", "/dev/ttys30", "c8", "split", "", o, "s-gone", "600", "zsh"]),
            row(["agents", "@19", "%31", "31", "/dev/ttys31", "c8", "split", "", o, "s-gone", "600", "node"]),
            // An idle shell with a job behind it on its terminal.
            row(["agents", "@20", "%32", "32", "/dev/ttys32", "c9", "bg-job", "", o, "s-gone", "600", "zsh"]),
            // A free-text foreground command holding the separator.
            row(["agents", "@21", "%33", "33", "/dev/ttys33", "c9", "odd", "", o, "s-gone", "600", "we;;ird"]),
            // Not pty-mcp's: no tags.
            row(["agents", "@18", "%28", "28", "/dev/ttys28", "", "", "", "", "", "", "zsh"]),
        ]
        .join("\n");
        let alive = Fake { live: vec![500, 501, 503], ttys: vec![("/dev/ttys22", vec![22]), ("/dev/ttys30", vec![30]), ("/dev/ttys31", vec![31, 99]), ("/dev/ttys32", vec![32, 77])] };
        let l = build(&panes, &sessions, &sids, NOW, &alive);
        assert_eq!((l.live_ptys, l.busy_ptys), (2, 1));
        let names: Vec<&str> = l.ptys.iter().map(|p| p.name.as_str()).collect();
        // (Oldest orphan first, then by window id; the persist one has no tag.)
        assert_eq!(names, ["kept", "clean-me", "busy", "resumed", "pid-alive", "split", "bg-job", "odd", "in-grace"]);
        assert_eq!(l.tabless.len(), 1);
        assert_eq!((l.tabless[0].pid, l.tabless[0].sid.as_str()), (500, "s-tabless"));
        assert!(l.live_sids.contains("s-resumed") && l.live_sids.contains("s-live") && !l.live_sids.contains("s-dead"));
        let p = |n: &str| l.ptys.iter().find(|p| p.name == n).unwrap();
        assert_eq!(p("split").panes.len(), 2);
        assert_eq!(p("odd").panes[0].fg, "we;;ird");
        let v = |n: &str| verdict(p(n), &l, NOW, &alive);
        assert_eq!(v("clean-me"), Verdict::Clean);
        assert_eq!(v("in-grace"), Verdict::Grace(45 * 60));
        assert_eq!(v("busy"), Verdict::Busy("cargo".into()));
        assert_eq!(v("resumed"), Verdict::OwnerAlive);
        assert_eq!(v("pid-alive"), Verdict::OwnerAlive);
        assert_eq!(v("kept"), Verdict::Persist);
        // Any pane busy: the window is busy.
        assert_eq!(v("split"), Verdict::Busy("node".into()));
        // A job behind an idle shell: busy, never torn down.
        assert_eq!(v("bg-job"), Verdict::Busy("a background job".into()));
        let (clean, why) = plan(&l, NOW, &alive);
        assert_eq!(clean, vec![("@12".to_string(), "clean-me".to_string())]);
        assert!(why.is_empty());
        // Its terminal unreadable (or its shell not on it): can't tell, kept.
        let blind = Fake { ttys: vec![], ..alive };
        assert_eq!(verdict(p("clean-me"), &l, NOW, &blind), Verdict::Busy("? (its terminal unreadable)".into()));
        // Without the clean one: why nothing goes.
        let mut l2 = l.clone();
        l2.ptys.retain(|p| p.name == "in-grace");
        let (clean, why) = plan(&l2, NOW, &blind);
        assert!(clean.is_empty());
        assert!(why.contains("in-grace: resumable 45m more") && why.contains("1 claude with no tab"), "{why}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_guard_and_the_exit_record() {
        assert_eq!(guard("1796788721477").unwrap(), "#{&&:#{==:#{session_name},agents},#{==:#{@pty_orphaned_at},1796788721477}}");
        assert!(guard("").is_none() && guard("12}x").is_none());
        let d = tmp();
        std::fs::create_dir_all(d.join("logs.noindex")).unwrap();
        std::fs::write(d.join("logs.noindex/c2.clean-me.log"), "old\n").unwrap();
        record_exit(&d, "c2.clean-me", &["pty \"clean-me\" (c2) torn down at T — reason: overview ⇧X cleanup".to_string()]);
        record_exit(&d, "c3.no-log", &["pty \"no-log\" (c3) torn down at T — reason: overview ⇧X cleanup".to_string()]);
        let exits = std::fs::read_to_string(d.join("exits.log")).unwrap();
        assert_eq!(exits.lines().count(), 2);
        assert!(exits.starts_with("-- [tmux-pty-mcp] pty \"clean-me\" (c2) torn down at T — reason: overview ⇧X cleanup\n"));
        assert_eq!(std::fs::read_to_string(d.join("logs.noindex/c2.clean-me.log")).unwrap(), "old\n\n-- [tmux-pty-mcp] pty \"clean-me\" (c2) torn down at T — reason: overview ⇧X cleanup\n");
        assert!(!d.join("logs.noindex/c3.no-log.log").exists(), "a missing pty log is not created");
        // Past 2 MiB it rotates first.
        std::fs::write(d.join("exits.log"), vec![b'x'; (EXITS_MAX + 1) as usize]).unwrap();
        record_exit(&d, "c4.x", &["rotated".to_string(), "  traps armed as of its last command, about to run unobserved — EXIT: x".to_string()]);
        assert!(std::fs::metadata(d.join("exits.log.1")).unwrap().len() > EXITS_MAX);
        // Several lines: each prefixed, one block.
        assert_eq!(
            std::fs::read_to_string(d.join("exits.log")).unwrap(),
            "-- [tmux-pty-mcp] rotated\n-- [tmux-pty-mcp]   traps armed as of its last command, about to run unobserved — EXIT: x\n"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The armed-trap line as pty-mcp writes it, from zsh's `trap` listing
    /// (bodies over several lines, `$'…'` escapes, signals it ignores).
    #[test]
    fn armed_traps_read_like_pty_mcps() {
        let raw = "trap -- 'cp backup orig\n  rm -f x' EXIT\ntrap -- $'echo \\'hi\\'\\n\\tbye' HUP\ntrap -- 'true' INT\ntrap -- '' TERM\n";
        let t = parse_traps(raw);
        assert_eq!(t.len(), 4, "{t:?}");
        assert_eq!(t[0], Trap { sig: "EXIT".into(), body: "cp backup orig\n  rm -f x".into() });
        assert_eq!(t[1], Trap { sig: "HUP".into(), body: "echo 'hi'\n\tbye".into() });
        // (A line inside a body that does not START a record stays in it.)
        assert_eq!(parse_traps("trap -- 'a\n echo trap -- b' EXIT")[0].body, "a\n echo trap -- b");
        let d = tmp();
        let f = d.join("c.x.trap");
        std::fs::write(&f, raw).unwrap();
        assert_eq!(
            armed_trap_lines(&f),
            vec!["  traps armed as of its last command, about to run unobserved — EXIT: cp backup orig rm -f x; HUP: echo 'hi' bye; TERM: ".to_string()]
        );
        std::fs::write(&f, format!("trap -- '{}' EXIT\n", "y".repeat(400))).unwrap();
        assert!(armed_trap_lines(&f)[0].ends_with(&format!("EXIT: {}…", "y".repeat(300))));
        std::fs::write(&f, "trap -- 'x' INT\n").unwrap();
        assert!(armed_trap_lines(&f).is_empty());
        assert!(armed_trap_lines(&d.join("none.trap")).is_empty());
        let _ = std::fs::remove_dir_all(&d);
        // Minutes rounded as Math.round does.
        assert_eq!((round_mins(89_999), round_mins(90_000), round_mins(7_200_000)), (1, 2, 120));
    }

    #[test]
    fn the_stamp_reads_like_pty_mcps() {
        let s = crate::text::iso_stamp(1_796_789_389);
        assert_eq!(s.len(), "2026-12-08T20:37:54-0800".len(), "{s}");
        assert!(s.starts_with("2026-12-") && s.as_bytes()[10] == b'T', "{s}");
    }
}
