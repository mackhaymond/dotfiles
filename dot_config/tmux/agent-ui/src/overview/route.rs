//! The `/` line's executor: the typed text handed to the `route` CLI
//! (`~/.local/bin/route`, docs/route.md) byte for byte on its stdin
//! (`route --client <tty> -f -`), never through a shell or on its argv.
//! route parses the target itself (`@k …`, `space: …`, `new: …`, bare text
//! = a new desk tab). Its one-line answer (stdout on 0 and 3, `route: …` on
//! stderr otherwise) is what the bottom line shows.
//!
//! It runs on a thread of its own ([`start`]): a typed send's dry run can
//! take a second or two, and the overview keeps drawing meanwhile.
//!
//! NEVER KILLED. route can take minutes in the worst case (each of its
//! children may take up to 60 s, one after another), and killing it in the
//! middle of a launch can leave a half-made tab. So route runs in a session
//! of its own (`setsid`: closing the overview's popup hangs up nothing of
//! it), its answer goes to a private file rather than a pipe (no SIGPIPE
//! when the overview is gone), and past [`PATIENCE`] the overview only stops
//! waiting ([`Outcome::Running`]): route goes on, its receipt says how it
//! ended, and a thread still reaps it.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// How long the bottom line waits for route's answer (longer than route's
/// own worst case of a few sequential 60 s steps). Past it: "still running".
pub const PATIENCE: Duration = Duration::from_secs(240);

/// How it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Exit 0: delivered (sent, messaged, started, asked).
    Done(String),
    /// Exit 3: kept, nothing sent (busy, a dialog, …); `route --drafts`.
    Kept(String),
    /// Past [`PATIENCE`]: still running, left to finish on its own.
    Running(String),
    /// Anything else: refused, an error, or route could not run.
    Failed(String),
}

impl Outcome {
    pub fn text(&self) -> &str {
        match self {
            Outcome::Done(s) | Outcome::Kept(s) | Outcome::Running(s) | Outcome::Failed(s) => s,
        }
    }
}

/// `name` on `path` (a `PATH` value): the first executable file, never in
/// a system directory (macOS ships an unrelated `/sbin/route`).
pub fn find_on(name: &str, path: &str) -> Option<PathBuf> {
    const SYSTEM: [&str; 4] = ["/sbin", "/usr/sbin", "/usr/bin", "/bin"];
    std::env::split_paths(path)
        .filter(|d| !SYSTEM.iter().any(|s| d.as_os_str() == *s || d.as_os_str().to_str().is_some_and(|x| x.trim_end_matches('/') == *s)))
        .map(|d| d.join(name))
        .find(|p| is_exec(p))
}

fn is_exec(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// The route binary: `$AGENT_UI_ROUTE`, else `~/.local/bin/route`, else
/// `route` on `$PATH` outside the system directories ([`find_on`]). None:
/// not found.
pub fn binary() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("AGENT_UI_ROUTE").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/bin/route");
    if is_exec(&home) {
        return Some(home);
    }
    find_on("route", &std::env::var("PATH").unwrap_or_default())
}

/// The first non-empty line of `s`, without route's `route: ` prefix.
fn first_line(s: &str) -> Option<String> {
    s.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| l.strip_prefix("route: ").unwrap_or(l).to_string())
}

extern "C" {
    fn setsid() -> i32;
}

/// A private file for route's answer (0600, in the temp dir).
fn answer_file() -> std::io::Result<(PathBuf, std::fs::File)> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let p = std::env::temp_dir().join(format!("agent-ui-route-{}-{}.out", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&p)?;
    Ok((p, f))
}

/// Run `bin --client <client> -f -` with `text` on its stdin, byte for
/// byte, in a session of its own, and wait at most `patience` (never kill:
/// past it, [`Outcome::Running`]).
pub fn run(bin: &Path, client: Option<&str>, text: &str, patience: Duration) -> Outcome {
    use std::io::Write;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let (out_path, out) = match answer_file() {
        Ok(x) => x,
        Err(e) => return Outcome::Failed(format!("can't make route's answer file: {e}")),
    };
    let err = match out.try_clone() {
        Ok(e) => e,
        Err(e) => return Outcome::Failed(format!("can't make route's answer file: {e}")),
    };
    let mut cmd = Command::new(bin);
    if let Some(c) = client.filter(|c| !c.is_empty()) {
        cmd.args(["--client", c]);
    }
    cmd.args(["-f", "-"]).stdin(Stdio::piped()).stdout(out).stderr(err);
    // SAFETY: setsid is async-signal-safe; nothing else runs between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = std::fs::remove_file(&out_path);
            return Outcome::Failed(format!("can't run {}: {e}", bin.display()));
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        // (route reads all of it first; a closed pipe ends it.)
        let _ = stdin.write_all(text.as_bytes());
    }
    let pid = child.id();
    // The reaper: waits as long as route takes, then hands the status on.
    // When nobody waits any more (past the patience), it removes the
    // answer file itself once route ends.
    let (tx, rx) = mpsc::channel();
    let late = out_path.clone();
    std::thread::spawn(move || {
        if tx.send(child.wait()).is_err() {
            let _ = std::fs::remove_file(&late);
        }
    });
    let status = match rx.recv_timeout(patience) {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            let _ = std::fs::remove_file(&out_path);
            return Outcome::Failed(format!("route: {e}"));
        }
        Err(_) => {
            drop(rx);
            return Outcome::Running(format!("route is still running after {}s (pid {pid}): its receipt will say how it ended", patience.as_secs()));
        }
    };
    let said = std::fs::read_to_string(&out_path).ok().and_then(|s| first_line(&s));
    let _ = std::fs::remove_file(&out_path);
    match status.code() {
        Some(0) => Outcome::Done(said.unwrap_or_else(|| "routed".into())),
        Some(3) => Outcome::Kept(said.unwrap_or_else(|| "kept: route --drafts".into())),
        Some(c) => Outcome::Failed(said.unwrap_or_else(|| format!("route exited {c}"))),
        None => Outcome::Failed("route was killed".into()),
    }
}

/// [`run`] on a thread: its outcome arrives on the receiver, then `ring`
/// is called (it wakes the overview's loop).
pub fn start(bin: PathBuf, client: Option<String>, text: String, ring: impl FnOnce() + Send + 'static) -> mpsc::Receiver<Outcome> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(run(&bin, client.as_deref(), &text, PATIENCE));
        ring();
    });
    rx
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A stub `route` in a fresh directory: it writes its argv (one per
    /// line) to `argv` and its stdin to `stdin` beside it, prints `say`,
    /// sleeps `nap` seconds, writes `done`, and exits `code`.
    pub fn stub_slow(code: i32, say: &str, nap: u32) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!("agent-ui-route-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&d).unwrap();
        let script = format!(
            "#!/bin/sh\nd=$(dirname \"$0\")\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > \"$d/argv\"\ncat > \"$d/stdin\"\nprintf '%s\\n' '{say}'\nsleep {nap}\n: > \"$d/done\"\nexit {code}\n"
        );
        let p = d.join("route");
        std::fs::write(&p, script).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        d
    }

    /// [`stub_slow`] that answers at once.
    pub fn stub(code: i32, say: &str) -> PathBuf {
        stub_slow(code, say, 0)
    }

    #[test]
    fn the_text_goes_on_stdin_byte_for_byte() {
        let d = stub(0, "Started y in school-sync");
        let bin = find_on("route", &format!("/nonexistent:{}", d.display())).unwrap();
        let text = "@k it's $(touch /nonexistent/x) `x` \"q\" \\n ünï 🙂;|&\nsecond line\tand a tab";
        let o = run(&bin, Some("/dev/ttys004"), text, Duration::from_secs(10));
        assert_eq!(o, Outcome::Done("Started y in school-sync".into()));
        assert_eq!(std::fs::read(d.join("stdin")).unwrap(), text.as_bytes());
        assert_eq!(std::fs::read_to_string(d.join("argv")).unwrap(), "--client\n/dev/ttys004\n-f\n-\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn kept_and_failed() {
        let d = stub(3, "k is busy; kept");
        assert_eq!(run(&d.join("route"), None, "@k hi", Duration::from_secs(10)), Outcome::Kept("k is busy; kept".into()));
        assert_eq!(std::fs::read_to_string(d.join("argv")).unwrap(), "-f\n-\n");
        let d2 = stub(4, "route: no such tab: q");
        assert_eq!(run(&d2.join("route"), None, "@q hi", Duration::from_secs(10)), Outcome::Failed("no such tab: q".into()));
        assert!(matches!(run(&d2.join("nope"), None, "x", Duration::from_secs(10)), Outcome::Failed(_)));
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&d2);
    }

    /// Past the patience: "still running", and route is NOT killed: it
    /// finishes on its own.
    #[test]
    fn a_slow_route_is_left_running_never_killed() {
        let d = stub_slow(0, "slow-answer-7f3", 2);
        let o = run(&d.join("route"), None, "new: hi", Duration::from_millis(300));
        assert!(matches!(&o, Outcome::Running(s) if s.contains("still running")), "{o:?}");
        assert!(!d.join("done").exists());
        let t = std::time::Instant::now();
        while !d.join("done").exists() && t.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(d.join("done").exists(), "route went on to the end");
        // Nobody read its answer: the reaper removes the file once it ends.
        let mine = || {
            std::fs::read_dir(std::env::temp_dir())
                .unwrap()
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("agent-ui-route-{}-", std::process::id())))
                .any(|e| std::fs::read_to_string(e.path()).is_ok_and(|s| s.contains("slow-answer-7f3")))
        };
        let t = std::time::Instant::now();
        while mine() && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(!mine(), "the late answer file is gone");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The system directories are never searched (macOS's /sbin/route).
    #[test]
    fn never_the_system_route() {
        assert_eq!(find_on("route", "/sbin:/usr/sbin:/usr/bin:/bin:/sbin/"), None);
        let d = stub(0, "x");
        assert_eq!(find_on("route", &format!("/sbin:{}", d.display())), Some(d.join("route")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
