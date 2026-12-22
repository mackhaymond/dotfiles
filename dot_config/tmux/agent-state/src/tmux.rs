//! The tmux side: which server to talk to, and the ONE snapshot call
//! (contract sections 2.1, 4). Server selection, `guarded` / `restore`,
//! `US`, `PANE_FLAGS` and the subprocess deadline are copies of agent-ui's
//! src/tmux.rs and src/proc.rs.
//!
//! # Which server
//! `-L NAME` / `-S PATH` on the command line > `$AGENT_STATUS_TMUX_SOCKET`
//! (contains `/` = a socket PATH, else a NAME; agent-ui's parse) > ambient
//! (plain `tmux`: `$TMUX`'s socket, else tmux's default, which honours
//! `TMUX_TMPDIR`).

use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// The unit separator every multi-field format uses.
pub const US: char = '\x1f';
/// The env var naming a non-default tmux server (name, or path with a `/`).
pub const SOCKET_ENV: &str = "AGENT_STATUS_TMUX_SOCKET";
/// Section 4: "tmux unreachable (no server, timeout 5 s)".
pub const TMUX_TIMEOUT: Duration = Duration::from_secs(5);

/// A tmux server other than the ambient one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Socket {
    /// `tmux -L <name>`
    Name(String),
    /// `tmux -S <path>`
    Path(String),
}

impl Socket {
    /// Parse an `AGENT_STATUS_TMUX_SOCKET` value; "" means none.
    pub fn parse(v: &str) -> Option<Socket> {
        if v.is_empty() {
            None
        } else if v.contains('/') {
            Some(Socket::Path(v.to_string()))
        } else {
            Some(Socket::Name(v.to_string()))
        }
    }

    /// The socket's filesystem path, computed the way tmux does for `-L`:
    /// `realpath(${TMUX_TMPDIR:-/tmp})/tmux-<uid>/<name>`.
    pub fn path(&self) -> PathBuf {
        match self {
            Socket::Path(p) => PathBuf::from(p),
            Socket::Name(n) => tmpdir_base().join(format!("tmux-{}", uid())).join(n),
        }
    }
}

/// `realpath(${TMUX_TMPDIR:-/tmp})`.
fn tmpdir_base() -> PathBuf {
    let base = std::env::var("TMUX_TMPDIR").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/tmp".into());
    std::fs::canonicalize(&base).unwrap_or_else(|_| PathBuf::from(&base))
}

/// The real uid (`getuid(2)`).
pub fn uid() -> u32 {
    extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { getuid() }
}

/// What a finished command left behind.
#[derive(Debug, Clone)]
pub struct Output {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn ok(&self) -> bool {
        self.status.success()
    }
}

/// Why a command produced no [`Output`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunError {
    /// Could not start (missing binary, fork failure); the OS error text.
    Spawn(String),
    /// Still running at the deadline; it was killed.
    Timeout,
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::Spawn(e) => write!(f, "{e}"),
            RunError::Timeout => write!(f, "timed out"),
        }
    }
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}
const POLLIN: i16 = 0x1;
#[cfg(target_os = "macos")]
type NFds = std::os::raw::c_uint;
#[cfg(not(target_os = "macos"))]
type NFds = std::os::raw::c_ulong;

extern "C" {
    fn killpg(pgrp: i32, sig: i32) -> i32;
    fn poll(fds: *mut PollFd, n: NFds, timeout: i32) -> i32;
}
const SIGKILL: i32 = 9;

/// How often a drain blocked on a silent pipe looks at its stop flag (ms).
const DRAIN_POLL_MS: i32 = 25;

/// Wait until `fd` has data, EOF or an error for `read` to report (true), or
/// `stop` is set or poll(2) fails (false).
fn readable(fd: i32, stop: &AtomicBool) -> bool {
    loop {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let mut p = PollFd { fd, events: POLLIN, revents: 0 };
        // SAFETY: one valid pollfd we own; fd stays open for the call.
        let n = unsafe { poll(&mut p, 1, DRAIN_POLL_MS) };
        if n > 0 {
            return true;
        }
        if n < 0 && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
            return false;
        }
    }
}

/// A pipe drained on its own thread into a shared buffer (agent-ui proc.rs).
/// Dropping it stops the thread within [`DRAIN_POLL_MS`], so a grandchild
/// that left the group (setsid) with the pipe open cannot pin it in `read`.
struct Drain {
    buf: Arc<Mutex<Vec<u8>>>,
    done: mpsc::Receiver<()>,
    stop: Arc<AtomicBool>,
}

impl Drain {
    /// Start draining `r`; the thread's handle goes to `threads`.
    fn start<R: Read + AsRawFd + Send + 'static>(r: Option<R>, threads: &mut Vec<thread::JoinHandle<()>>) -> Drain {
        let buf = Arc::new(Mutex::new(Vec::new()));
        let (tx, done) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (b, s) = (buf.clone(), stop.clone());
        threads.push(thread::spawn(move || {
            if let Some(mut r) = r {
                let mut chunk = [0u8; 8192];
                while readable(r.as_raw_fd(), &s) {
                    match r.read(&mut chunk) {
                        Ok(0) => break,
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                        Ok(n) => b.lock().map(|mut v| v.extend_from_slice(&chunk[..n])).unwrap_or(()),
                    }
                }
            }
            let _ = tx.send(());
        }));
        Drain { buf, done, stop }
    }

    fn wait(&self, deadline: Instant) -> bool {
        let left = deadline.saturating_duration_since(Instant::now());
        self.done.recv_timeout(left).is_ok()
    }

    fn take(&self) -> String {
        let v = self.buf.lock().map(|v| v.clone()).unwrap_or_default();
        String::from_utf8_lossy(&v).into_owned()
    }
}

impl Drop for Drain {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Run `cmd` to completion or `timeout` (agent-ui proc::run, without stdin):
/// the child runs in its own process group, SIGKILLed as a group at the
/// deadline; stdout/stderr drained on their own threads, decoded lossily.
/// Those threads end once this returns, even if an escaped (setsid)
/// grandchild still holds a pipe.
pub fn run_with_timeout(cmd: Command, timeout: Duration) -> Result<Output, RunError> {
    run_drained(cmd, timeout, &mut Vec::new())
}

/// [`run_with_timeout`], handing the two drain threads' handles to `threads`
/// (tests check that they end; the public call detaches them).
fn run_drained(mut cmd: Command, timeout: Duration, threads: &mut Vec<thread::JoinHandle<()>>) -> Result<Output, RunError> {
    use std::os::unix::process::CommandExt;
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0);
    let deadline = Instant::now() + timeout;
    let mut child = cmd.spawn().map_err(|e| RunError::Spawn(e.to_string()))?;
    let pgid = child.id() as i32;
    let out = Drain::start(child.stdout.take(), threads);
    let err = Drain::start(child.stderr.take(), threads);
    let kill_group = || {
        // SAFETY: plain syscall; pgid is our child's own group (process_group(0)).
        unsafe { killpg(pgid, SIGKILL) };
    };
    let mut sleep = Duration::from_millis(1);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if Instant::now() >= deadline => {
                kill_group();
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Timeout);
            }
            Ok(None) => {
                thread::sleep(sleep);
                sleep = (sleep * 2).min(Duration::from_millis(20));
            }
            Err(e) => {
                // Not left running unbounded (nor its group) for nobody.
                kill_group();
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::Spawn(e.to_string()));
            }
        }
    };
    let closed = out.wait(deadline) && err.wait(deadline);
    if !closed {
        kill_group();
        let grace = Instant::now() + Duration::from_millis(100);
        out.wait(grace);
        err.wait(grace);
    }
    Ok(Output { status, stdout: out.take(), stderr: err.take() })
}

/// A handle on one tmux server. Cheap to clone.
#[derive(Debug, Clone, Default)]
pub struct Tmux {
    pub socket: Option<Socket>,
}

impl Tmux {
    /// Section 4: `-L`/`-S` (`cli`) > `$AGENT_STATUS_TMUX_SOCKET` > ambient.
    pub fn select(cli: Option<Socket>) -> Tmux {
        let socket = cli.or_else(|| std::env::var(SOCKET_ENV).ok().as_deref().and_then(Socket::parse));
        Tmux { socket }
    }

    /// The server named by `AGENT_STATUS_TMUX_SOCKET`, else the ambient one.
    pub fn from_env() -> Tmux {
        Tmux::select(None)
    }

    pub fn with_socket(socket: Option<Socket>) -> Tmux {
        Tmux { socket }
    }

    /// `tmux -u [-L name | -S path]`. `-u`: a client with a non-UTF-8 locale
    /// and no `$TMUX` would print US (and non-ASCII) as `_`.
    pub fn command(&self) -> Command {
        let mut c = Command::new("tmux");
        c.arg("-u");
        match &self.socket {
            Some(Socket::Name(n)) => {
                c.args(["-L", n]);
            }
            Some(Socket::Path(p)) => {
                c.args(["-S", p]);
            }
            None => {}
        }
        c
    }

    /// Run one tmux command line (may contain `;` separators) with the 5 s
    /// deadline.
    pub fn run<S: AsRef<std::ffi::OsStr>>(&self, args: &[S]) -> Result<Output, RunError> {
        let mut c = self.command();
        c.args(args);
        run_with_timeout(c, TMUX_TIMEOUT)
    }

    /// The server's socket path: the explicit socket's, else `$TMUX`'s first
    /// comma field, else tmux's default (`realpath(${TMUX_TMPDIR:-/tmp})/
    /// tmux-<uid>/default`). For snapshot.json's `server.socket`.
    pub fn socket_path(&self) -> PathBuf {
        if let Some(s) = &self.socket {
            return s.path();
        }
        if let Ok(t) = std::env::var("TMUX") {
            let p = t.split(',').next().unwrap_or("");
            if !p.is_empty() {
                return PathBuf::from(p);
            }
        }
        tmpdir_base().join(format!("tmux-{}", uid())).join("default")
    }

    /// Section 5.3 "Default server only", the watcher's rule (WAT:183-203):
    /// the socket path is exactly `/private/tmp/tmux-$UID/default` or
    /// `/tmp/tmux-$UID/default`. A server under a private TMUX_TMPDIR is also
    /// called "default" and is NOT the default server.
    pub fn is_default_server(&self) -> bool {
        let p = self.socket_path();
        let u = uid();
        p == PathBuf::from(format!("/private/tmp/tmux-{u}/default")) || p == PathBuf::from(format!("/tmp/tmux-{u}/default"))
    }

    /// Section 2.1: the ONE snapshot call, `list-windows -a -F <FMT>`, parsed
    /// into one [`RawRow`] per (session, window) line. Rows with the wrong
    /// field count are skipped. Err = tmux unreachable (no server, non-zero
    /// exit, timeout): the text after "tmux unreachable: " (section 4).
    pub fn snapshot(&self) -> Result<Vec<RawRow>, String> {
        let o = self.run(&["list-windows", "-a", "-F", &fmt()]).map_err(|e| e.to_string())?;
        if !o.ok() {
            let e = o.stderr.trim();
            return Err(one_line(if e.is_empty() { "tmux failed" } else { e }));
        }
        Ok(parse_rows(&o.stdout))
    }
}

/// Tabs and newlines out (every reason is plain one-line text, section 4).
pub fn one_line(s: &str) -> String {
    s.split(['\n', '\r', '\t']).map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Every pane of the window as `<flag><pane_index><pane_id>:<pane_pid> `:
/// flag `A` / `p` for the active / another pane, `D` / `d` for a dashboard
/// pane (`@space_dash_pane`) that is / is not active (agent-ui PANE_FLAGS).
pub const PANE_FLAGS: &str =
    "#{P:#{?#{@space_dash_pane},#{?pane_active,D,d},#{?pane_active,A,p}}#{pane_index}#{pane_id}:#{pane_pid} }";

/// AGENT SLEEP's liveness input for the harnesses with no session file
/// (codex, opencode, grok, copilot, agy): every pane of the window as
/// `<pane_id>=<pane_current_command> `, the command cut to
/// `[A-Za-z0-9._+-]` (anything else `_`, so no separator can appear and the
/// field needs no guard; tmux already stops the name at a space). Verified
/// on tmux 3.8 in a `list-windows` format. [`parse_pane_cmds`] reads it;
/// `record::build` asks it whether a marked (`@agent_asleep`) window's
/// harness is back ([`crate::record::Record::fg`]).
pub const PANE_CMDS: &str = "#{P:#{pane_id}=#{s/[^A-Za-z0-9._+-]/_/:pane_current_command} }";

/// [`PANE_CMDS`]' output -> `(pane_id, command)` pairs; tokens that are not
/// `%<digits>=<command>` are skipped (an empty command is kept: tmux did not
/// say).
pub fn parse_pane_cmds(s: &str) -> Vec<(String, String)> {
    s.split_whitespace()
        .filter_map(|t| {
            let (id, cmd) = t.split_once('=')?;
            let num = id.strip_prefix('%')?;
            (!num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())).then(|| (id.to_string(), cmd.to_string()))
        })
        .collect()
}

/// One pane of a window row ([`PANE_FLAGS`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pane {
    /// `%N`.
    pub id: String,
    /// `pane_index`.
    pub index: u32,
    pub active: bool,
    /// A dashboard pane (`@space_dash_pane`).
    pub dash: bool,
    /// `pane_pid`.
    pub pid: Option<i32>,
}

/// [`PANE_FLAGS`]' output -> the panes in `pane_index` order; tokens that are
/// not `<flag><digits>%<digits>[:<digits>]` are skipped.
pub fn parse_pane_flags(s: &str) -> Vec<Pane> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let mut v: Vec<Pane> = s
        .split_whitespace()
        .filter_map(|t| {
            let (flag, rest) = (t.chars().next()?, t.get(1..)?);
            let (index, num) = rest.split_once('%')?;
            let (num, pid) = match num.split_once(':') {
                Some((n, p)) if digits(p) => (n, p.parse::<i32>().ok()),
                Some(_) => return None,
                None => (num, None),
            };
            if !digits(index) || !digits(num) {
                return None;
            }
            let (active, dash) = match flag {
                'A' => (true, false),
                'p' => (false, false),
                'D' => (true, true),
                'd' => (false, true),
                _ => return None,
            };
            Some(Pane { id: format!("%{num}"), index: index.parse().ok()?, active, dash, pid })
        })
        .collect();
    v.sort_by_key(|p| p.index);
    v
}

/// Stand-ins tmux writes for a newline / US inside a field value, so free
/// text can never split a row or add a field. [`restore`] maps them back.
pub const LF_STANDIN: char = '\u{E00A}';
pub const US_STANDIN: char = '\u{E01F}';

/// The six derived options agent-status publishes (section 5.1), read back
/// in the same snapshot so the diff (5.2) needs no second read.
pub const DERIVED_OPTIONS: [&str; 6] = ["@agent_show", "@agent_loud", "@agent_tint", "@agent_motion", "@agent_glyph", "@agent_busy"];

/// Section 2.1's FMT fields, in order: the names [`RawRow::get`] and
/// `input::WindowRow::set` take. A tmux option keeps its `@` name; a format
/// variable its bare name; `panes` is [`PANE_FLAGS`], `pane_cmds` (last)
/// [`PANE_CMDS`].
pub const FIELDS: [&str; 52] = [
    "window_id", "session_name", "window_index", "start_time", "@space_hidden", "@space_home", "panes",
    "@agent_state", "@agent_since", "@agent_kind", "@agent_harness", "@agent_session_id", "@agent_summary",
    "window_name", "@agent_detail_kind", "@agent_detail", "@agent_workflow", "@agent_cua", "@agent_pending",
    "@agent_ask_from", "@agent_ask_bg", "@agent_paused", "@agent_pause_voided", "@agent_limit",
    "@agent_limit_lifted", "@agent_turn_start", "@agent_turn_end", "@agent_turn_result", "@agent_turn_origin",
    "@agent_turn_next", "@agent_bg_owner", "@agent_kids_hold", "@agent_child", "@agent_parent", "@agent_kid_orphan",
    "@agent_kid_since", "@agent_spawn_id", "@agent_seen_at", "@agent_progress", "@agent_progress_eta", "@agent_key", "@agent_slot",
    "@agent_asleep", "@agent_show", "@agent_loud", "@agent_tint", "@agent_motion", "@agent_glyph", "@agent_busy",
    "@agent_rollout", "@agent_ask_open", "pane_cmds",
];

/// Fields tmux prints as digits / ids only (or sanitized at the source,
/// `pane_cmds`): never guarded.
const PLAIN_FIELDS: [&str; 5] = ["window_id", "window_index", "start_time", "panes", "pane_cmds"];

/// One FIELDS name -> its tmux format.
fn format_of(field: &str) -> String {
    if field == "panes" {
        PANE_FLAGS.to_string()
    } else if field == "pane_cmds" {
        PANE_CMDS.to_string()
    } else {
        format!("#{{{field}}}")
    }
}

/// `#{name}` -> `#{s/<LF>/<LF_STANDIN>/:#{s/<US>/<US_STANDIN>/:name}}`
/// (agent-ui's guard; the `s/` modifier matches raw control bytes on tmux 3.7).
pub fn guarded(format: &str) -> String {
    let name = format.trim_start_matches("#{").trim_end_matches('}');
    format!("#{{s/\n/{LF_STANDIN}/:#{{s/{US}/{US_STANDIN}/:{name}}}}}")
}

/// One field as tmux printed it -> its real value.
pub fn restore(field: &str) -> String {
    if field.contains([LF_STANDIN, US_STANDIN]) {
        field.replace(LF_STANDIN, "\n").replace(US_STANDIN, &US.to_string())
    } else {
        field.to_string()
    }
}

/// The section 2.1 FMT: [`FIELDS`] joined by US, every free-text field
/// [`guarded`].
pub fn fmt() -> String {
    FIELDS
        .iter()
        .map(|f| if PLAIN_FIELDS.contains(f) { format_of(f) } else { guarded(&format_of(f)) })
        .collect::<Vec<_>>()
        .join(&US.to_string())
}

/// One `list-windows -a` line: [`FIELDS`]' values in order, [`restore`]d.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawRow {
    pub values: Vec<String>,
}

impl RawRow {
    /// The value of FIELDS name `field` ("" when unknown or missing).
    pub fn get(&self, field: &str) -> &str {
        FIELDS.iter().position(|f| *f == field).and_then(|i| self.values.get(i)).map(String::as_str).unwrap_or("")
    }

    /// One printed line -> a row; None unless it has exactly FIELDS.len()
    /// fields.
    pub fn parse(line: &str) -> Option<RawRow> {
        let values: Vec<String> = line.split(US).map(restore).collect();
        (values.len() == FIELDS.len()).then_some(RawRow { values })
    }
}

/// The snapshot's stdout -> rows (lines that do not parse are skipped).
pub fn parse_rows(text: &str) -> Vec<RawRow> {
    text.lines().filter_map(RawRow::parse).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fmt_has_every_field_once() {
        let f = fmt();
        // FIELDS.len()-1 separators, plus the one US inside each guard.
        assert_eq!(f.matches(US).count(), FIELDS.len() - 1 + FIELDS.len() - PLAIN_FIELDS.len());
        assert!(f.contains("#{window_id}"));
        assert!(f.contains(PANE_FLAGS));
        assert!(f.contains(&guarded("#{@agent_summary}")));
    }

    #[test]
    fn rows_round_trip() {
        let mut vals: Vec<String> = FIELDS.iter().map(|_| String::new()).collect();
        vals[0] = "@3".into();
        vals[7] = format!("running{LF_STANDIN}x{US_STANDIN}y");
        let line = vals.join(&US.to_string());
        let r = RawRow::parse(&line).unwrap();
        assert_eq!(r.get("window_id"), "@3");
        assert_eq!(r.get("@agent_state"), format!("running\nx{US}y"));
        assert_eq!(r.get("nope"), "");
        assert!(RawRow::parse("a\x1fb").is_none());
        assert_eq!(parse_rows(&format!("{line}\njunk\n")).len(), 1);
    }

    #[test]
    fn panes() {
        let p = parse_pane_flags("p1%7:200 A0%5:100 d2%9:300 x");
        assert_eq!(p.len(), 3);
        assert_eq!(p[0].id, "%5");
        assert!(p[0].active);
        assert!(p[2].dash);
        assert_eq!(p[1].pid, Some(200));
    }

    #[test]
    fn sockets() {
        assert_eq!(Socket::parse(""), None);
        assert_eq!(Socket::parse("x"), Some(Socket::Name("x".into())));
        assert_eq!(Socket::parse("/a/b"), Some(Socket::Path("/a/b".into())));
        let t = Tmux::with_socket(Some(Socket::Path(format!("/private/tmp/tmux-{}/default", uid()))));
        assert!(t.is_default_server());
        let t = Tmux::with_socket(Some(Socket::Path("/private/tmp/x/tmux-1/default".into())));
        assert!(!t.is_default_server());
    }

    /// A private server (`-S` under `$TMUX_TMPDIR`, else the temp dir;
    /// `-f /dev/null`), killed by Drop: the ONE call returns one parsed row
    /// per window with free text restored. Skipped without tmux.
    #[test]
    fn snapshot_on_a_private_server() {
        if Command::new("tmux").arg("-V").output().is_err() {
            return;
        }
        let base = std::env::var("TMUX_TMPDIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("as-snap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join("s");
        struct Guard(PathBuf, PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = Command::new("tmux").env_remove("TMUX").arg("-S").arg(&self.0).arg("kill-server").output();
                let _ = std::fs::remove_dir_all(&self.1);
            }
        }
        let _g = Guard(sock.clone(), dir.clone());
        let t = Tmux::with_socket(Some(Socket::Path(sock.to_string_lossy().into_owned())));
        assert!(t.snapshot().is_err(), "no server yet");
        let st = Command::new("tmux")
            .env_remove("TMUX")
            .arg("-S")
            .arg(&sock)
            .args(["-f", "/dev/null", "new-session", "-d", "-s", "a", ";", "new-window", "-d", ";", "set-option", "-w", "@agent_summary", "x\ny\x1fz", ";", "set-option", "-w", "@agent_state", "running"])
            .status()
            .unwrap();
        assert!(st.success());
        let rows = t.snapshot().unwrap();
        assert_eq!(rows.len(), 2);
        let r = rows.iter().find(|r| r.get("@agent_state") == "running").unwrap();
        assert_eq!(r.get("@agent_summary"), "x\ny\x1fz");
        assert_eq!(r.get("session_name"), "a");
        assert!(r.get("window_id").starts_with('@'));
        assert!(r.get("start_time").parse::<i64>().is_ok());
        assert_eq!(parse_pane_flags(r.get("panes")).len(), 1);
        assert!(!t.is_default_server());
    }

    /// A grandchild that setsid()s out of the group (so the killpg misses
    /// it) writes its pid to a file and holds stdout/stderr for 5 s. Whether
    /// the child exits at once (the pipe-still-held path) or outlives the
    /// deadline (the timeout path), the call returns promptly and both drain
    /// threads end soon after. The grandchild is killed by that pid.
    #[test]
    fn drain_threads_end_when_an_escaped_grandchild_holds_the_pipes() {
        for (case, parent) in [("held", "print \"hi\\n\"; exit 0"), ("timeout", "sleep 5; exit 0")] {
            let pidfile = std::env::temp_dir().join(format!("agentstate-tmux-drain-{case}-{}.pid", std::process::id()));
            let _ = std::fs::remove_file(&pidfile);
            let mut c = Command::new("perl");
            c.args([
                "-e",
                &format!(
                    "use POSIX; if (fork) {{ {parent} }} POSIX::setsid(); \
                     open(my $f, '>', $ARGV[0]) or die; print $f $$; close $f; sleep 5;"
                ),
            ]);
            c.arg(&pidfile);
            let mut threads = Vec::new();
            let t = Instant::now();
            let r = run_drained(c, Duration::from_millis(300), &mut threads);
            let took = t.elapsed();
            let deadline = Instant::now() + Duration::from_secs(1);
            while !threads.iter().all(|h| h.is_finished()) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            let ended = threads.iter().all(|h| h.is_finished());
            // Kill the grandchild by the pid it wrote (never by pattern).
            let deadline = Instant::now() + Duration::from_secs(2);
            let pid = loop {
                let p = std::fs::read_to_string(&pidfile).ok().and_then(|s| s.trim().parse::<i32>().ok());
                if p.is_some() || Instant::now() >= deadline {
                    break p;
                }
                thread::sleep(Duration::from_millis(10));
            };
            if let Some(pid) = pid.filter(|p| *p > 1) {
                let _ = Command::new("/bin/kill").args(["-KILL", &pid.to_string()]).status();
            }
            let _ = std::fs::remove_file(&pidfile);
            match case {
                "held" => assert_eq!(r.unwrap().stdout, "hi\n"),
                _ => assert_eq!(r.unwrap_err(), RunError::Timeout),
            }
            assert!(took < Duration::from_secs(2), "{case}: run took {took:?}");
            assert_eq!(threads.len(), 2);
            assert!(ended, "{case}: a drain thread is still blocked on the escaped grandchild's pipe");
        }
    }

    #[test]
    fn one_line_strips() {
        assert_eq!(one_line("a\tb\n c "), "a b c");
    }
}
