//! Subprocesses with a deadline. std has no `Command::output` timeout, and
//! every fork here (tmux, git, ps, wezterm, bash) must never hang a frame or an
//! action forever: the Python passes `timeout=` to every `subprocess.run`.

use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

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
const POLLOUT: i16 = 0x4;
#[cfg(target_os = "macos")]
type NFds = std::os::raw::c_uint;
#[cfg(not(target_os = "macos"))]
type NFds = std::os::raw::c_ulong;

extern "C" {
    fn killpg(pgrp: i32, sig: i32) -> i32;
    fn setsid() -> i32;
    fn poll(fds: *mut PollFd, n: NFds, timeout: i32) -> i32;
    fn fcntl(fd: i32, cmd: i32, ...) -> i32;
}
const SIGKILL: i32 = 9;
const F_GETFL: i32 = 3;
const F_SETFL: i32 = 4;
#[cfg(target_os = "macos")]
const O_NONBLOCK: i32 = 0x4;
#[cfg(not(target_os = "macos"))]
const O_NONBLOCK: i32 = 0x800;

/// How often a pipe thread blocked on a silent (or full) pipe looks at its
/// stop flag (ms).
const DRAIN_POLL_MS: i32 = 25;

/// Wait until `fd` is ready for `events` (or has EOF / an error for the next
/// read or write to report): true; or `stop` is set or poll(2) fails: false.
fn ready(fd: i32, events: i16, stop: &AtomicBool) -> bool {
    loop {
        if stop.load(Ordering::Relaxed) {
            return false;
        }
        let mut p = PollFd { fd, events, revents: 0 };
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

/// A pipe drained on its own thread into a shared buffer, so whatever has
/// arrived can be taken at any moment (even while a grandchild still holds
/// the pipe open), and `done` says whether it reached EOF.
///
/// Dropping the Drain stops the thread within [`DRAIN_POLL_MS`] (it closes
/// its end of the pipe), so a grandchild that left the process group
/// (setsid) with the pipe open cannot pin a thread in `read` forever.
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
                while ready(r.as_raw_fd(), POLLIN, &s) {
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

    /// Wait for EOF until `deadline`; true if it came.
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

/// `data` written to the child's stdin on its own thread, which then closes
/// it. The pipe is non-blocking and written in poll(2) slices, so dropping
/// the Feed stops the thread within [`DRAIN_POLL_MS`] (closing stdin) even
/// when an escaped grandchild holds stdin open without reading it.
struct Feed {
    stop: Arc<AtomicBool>,
}

impl Feed {
    fn start<W: Write + AsRawFd + Send + 'static>(mut w: W, data: Vec<u8>, threads: &mut Vec<thread::JoinHandle<()>>) -> Feed {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        threads.push(thread::spawn(move || {
            let fd = w.as_raw_fd();
            // SAFETY: plain fcntl calls on a pipe fd this thread owns.
            let nonblocking = unsafe {
                let fl = fcntl(fd, F_GETFL);
                fl >= 0 && fcntl(fd, F_SETFL, fl | O_NONBLOCK) >= 0
            };
            if !nonblocking {
                return; // never block unbounded: no input rather than a stuck thread
            }
            let mut left = &data[..];
            while !left.is_empty() && ready(fd, POLLOUT, &s) {
                match w.write(left) {
                    Ok(0) => break,
                    Ok(n) => left = &left[n..],
                    Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                    Err(_) => break, // EPIPE: the reader is gone
                }
            }
        })); // w dropped: stdin closed
        Feed { stop }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Run `cmd` to completion or `timeout`, whichever comes first, feeding it
/// `input` on stdin (none: /dev/null). Output is decoded lossily.
///
/// The deadline holds for the whole call, not just the child's exit: the
/// child runs in its own process group, and when the deadline passes with
/// the child still running (→ [`RunError::Timeout`]) or with its pipes still
/// held open by something it left behind (`sh -c 'sleep 9 & echo hi'`), the
/// whole group is SIGKILLed. In the second case the child's own status and
/// whatever output arrived are returned. stdout/stderr are drained on their
/// own threads, so a chatty child can never block on a full pipe; those
/// threads, and the one feeding stdin, end once `run` returns, even if a
/// grandchild that escaped the group (setsid) still holds a pipe.
pub fn run(cmd: Command, input: Option<&[u8]>, timeout: Duration) -> Result<Output, RunError> {
    run_drained(cmd, input, timeout, &mut Vec::new())
}

/// [`run`], handing its pipe threads' handles to `threads` (stdin's feeder
/// when `input` is given, then the two drains; tests check that they end,
/// `run` detaches them).
fn run_drained(
    mut cmd: Command,
    input: Option<&[u8]>,
    timeout: Duration,
    threads: &mut Vec<thread::JoinHandle<()>>,
) -> Result<Output, RunError> {
    use std::os::unix::process::CommandExt;
    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let deadline = Instant::now() + timeout;
    let mut child = cmd.spawn().map_err(|e| RunError::Spawn(e.to_string()))?;
    let pgid = child.id() as i32;
    let _feed = match (input, child.stdin.take()) {
        (Some(data), Some(stdin)) => Some(Feed::start(stdin, data.to_vec(), threads)),
        _ => None,
    };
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
        // Something the child left in its group still holds a pipe.
        kill_group();
        let grace = Instant::now() + Duration::from_millis(100);
        out.wait(grace);
        err.wait(grace);
    }
    Ok(Output { status, stdout: out.take(), stderr: err.take() })
}

/// Start `cmd` in a new session (`setsid`, the Python's
/// `start_new_session=True`), no stdio, for a child that may outlive the
/// caller (display-popup -E holds its client until the popup closes).
/// The CALLER must reap it: `try_wait` it each tick (the sidebar keeps a
/// list), or a finished child stays a zombie. Prefer [`spawn_reaped`].
pub fn spawn_detached(mut cmd: Command) -> Result<std::process::Child, String> {
    use std::os::unix::process::CommandExt;
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe; nothing else runs between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn().map_err(|e| e.to_string())
}

/// [`spawn_detached`], reaped by a detached thread that waits on it: fire
/// and forget, no zombie. → the child's pid.
pub fn spawn_reaped(cmd: Command) -> Result<u32, String> {
    let mut child = spawn_detached(cmd)?;
    let pid = child.id();
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_and_timeout() {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "printf hi; printf err >&2; exit 3"]);
        let o = run(c, None, Duration::from_secs(5)).unwrap();
        assert_eq!((o.stdout.as_str(), o.stderr.as_str(), o.status.code()), ("hi", "err", Some(3)));
        let mut c = Command::new("/bin/sleep");
        c.arg("5");
        let t = Instant::now();
        assert_eq!(run(c, None, Duration::from_millis(100)).unwrap_err(), RunError::Timeout);
        assert!(t.elapsed() < Duration::from_secs(3));
        let mut c = Command::new("/bin/cat");
        let o = run(c, Some(b"abc"), Duration::from_secs(5)).unwrap();
        assert_eq!(o.stdout, "abc");
        // Input bigger than the pipe: the non-blocking feeder writes it all.
        let big = "0123456789abcdef".repeat(32 * 1024);
        let o = run(Command::new("/bin/cat"), Some(big.as_bytes()), Duration::from_secs(5)).unwrap();
        assert!(o.stdout == big, "cat echoed {} of {} bytes", o.stdout.len(), big.len());
        c = Command::new("/nonexistent/binary");
        assert!(matches!(run(c, None, Duration::from_secs(1)), Err(RunError::Spawn(_))));
    }

    #[test]
    fn a_grandchild_holding_the_pipe_cannot_outlast_the_deadline() {
        let tag = format!("sleep 4.{}", std::process::id());
        let mut c = Command::new("/bin/sh");
        // The background sleep keeps stdout open after sh exits.
        c.args(["-c", &format!("{tag} & echo started")]);
        let t = Instant::now();
        let o = run(c, None, Duration::from_secs(1)).expect("sh itself exited");
        let took = t.elapsed();
        assert!(took >= Duration::from_millis(900) && took < Duration::from_millis(2500), "{took:?}");
        assert_eq!(o.stdout, "started\n");
        assert_eq!(o.status.code(), Some(0));
        // ...and the leftover was killed with its group.
        thread::sleep(Duration::from_millis(100));
        let ps = Command::new("pgrep").args(["-f", &tag]).output().unwrap();
        assert!(String::from_utf8_lossy(&ps.stdout).trim().is_empty(), "leftover sleep survived");
    }

    /// `perl -e`: fork; the parent runs `parent`; the child setsid()s out of
    /// the group (so the killpg misses it), writes its pid to `pidfile`, and
    /// holds every pipe it inherited for 5 s, never reading stdin.
    fn escaping(parent: &str, pidfile: &std::path::Path) -> Command {
        let _ = std::fs::remove_file(pidfile);
        let mut c = Command::new("perl");
        c.args([
            "-e",
            &format!(
                "use POSIX; if (fork) {{ {parent} }} POSIX::setsid(); \
                 open(my $f, '>', $ARGV[0]) or die; print $f $$; close $f; sleep 5;"
            ),
        ]);
        c.arg(pidfile);
        c
    }

    /// Kill the escaped grandchild by the pid it wrote (never by pattern),
    /// then remove the file.
    fn kill_escaped(pidfile: &std::path::Path) {
        let deadline = Instant::now() + Duration::from_secs(2);
        let pid = loop {
            let p = std::fs::read_to_string(pidfile).ok().and_then(|s| s.trim().parse::<i32>().ok());
            if p.is_some() || Instant::now() >= deadline {
                break p;
            }
            thread::sleep(Duration::from_millis(10));
        };
        if let Some(pid) = pid.filter(|p| *p > 1) {
            let _ = Command::new("/bin/kill").args(["-KILL", &pid.to_string()]).status();
        }
        let _ = std::fs::remove_file(pidfile);
    }

    /// Up to 1 s for every thread to end; true if they all did.
    fn all_end(threads: &[thread::JoinHandle<()>]) -> bool {
        let deadline = Instant::now() + Duration::from_secs(1);
        while !threads.iter().all(|h| h.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        threads.iter().all(|h| h.is_finished())
    }

    /// A grandchild that escapes the group holds stdout/stderr for 5 s.
    /// Whether the child exits at once (the pipe-still-held path) or
    /// outlives the deadline (the timeout path), `run` returns promptly and
    /// both drain threads end soon after.
    #[test]
    fn drain_threads_end_when_an_escaped_grandchild_holds_the_pipes() {
        for (case, parent) in [("held", "print \"hi\\n\"; exit 0"), ("timeout", "sleep 5; exit 0")] {
            let pidfile = std::env::temp_dir().join(format!("agentui-proc-drain-{case}-{}.pid", std::process::id()));
            let mut threads = Vec::new();
            let t = Instant::now();
            let r = run_drained(escaping(parent, &pidfile), None, Duration::from_millis(300), &mut threads);
            let took = t.elapsed();
            let ended = all_end(&threads);
            kill_escaped(&pidfile);
            match case {
                "held" => assert_eq!(r.unwrap().stdout, "hi\n"),
                _ => assert_eq!(r.unwrap_err(), RunError::Timeout),
            }
            assert!(took < Duration::from_secs(2), "{case}: run took {took:?}");
            assert_eq!(threads.len(), 2);
            assert!(ended, "{case}: a drain thread is still blocked on the escaped grandchild's pipe");
        }
    }

    /// The escaped grandchild holds stdin open and never reads it; 256 KiB of
    /// input overfills the pipe. `run` returns promptly and the stdin feeder
    /// ends instead of blocking in write(2) until the grandchild dies.
    #[test]
    fn the_stdin_feeder_ends_when_an_escaped_grandchild_holds_stdin() {
        let pidfile = std::env::temp_dir().join(format!("agentui-proc-feed-{}.pid", std::process::id()));
        let input = vec![b'x'; 256 * 1024];
        let mut threads = Vec::new();
        let t = Instant::now();
        let r = run_drained(escaping("exit 0", &pidfile), Some(&input), Duration::from_millis(300), &mut threads);
        let took = t.elapsed();
        let ended = all_end(&threads);
        kill_escaped(&pidfile);
        assert_eq!(r.unwrap().status.code(), Some(0));
        assert!(took < Duration::from_secs(2), "run took {took:?}");
        assert_eq!(threads.len(), 3, "feeder + two drains");
        assert!(threads[0].is_finished(), "the stdin feeder is still blocked on the escaped grandchild's stdin");
        assert!(ended);
    }

    #[test]
    fn detached_children_get_their_own_session_and_are_reaped() {
        let mut child = spawn_detached({
            let mut c = Command::new("/bin/sh");
            c.args(["-c", "exit 0"]);
            c
        })
        .unwrap();
        assert!(child.wait().unwrap().success());
        let mut probe = Command::new("/bin/sh");
        let out = std::env::temp_dir().join(format!("agentui-sid-{}", std::process::id()));
        // After setsid the child leads its own session AND process group.
        probe.args(["-c", &format!("ps -o pgid= -p $$ > '{}'", out.display())]);
        let pid = spawn_reaped(probe).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !std::fs::read_to_string(&out).is_ok_and(|s| !s.trim().is_empty()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        let got = std::fs::read_to_string(&out).unwrap_or_default();
        let _ = std::fs::remove_file(&out);
        let pgid: Vec<&str> = got.split_whitespace().collect();
        assert_eq!(pgid.last().copied(), Some(pid.to_string().as_str()), "not its own group/session leader: {got}");
        // Reaped: no zombie left with that pid once it exits.
        thread::sleep(Duration::from_millis(200));
        let st = Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).output().unwrap();
        assert!(!String::from_utf8_lossy(&st.stdout).contains('Z'), "zombie left");
    }
}
