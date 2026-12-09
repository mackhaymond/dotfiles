//! The overview's LEFTOVERS against a REAL private tmux server (`tmux -S
//! <short dir>/s -f /dev/null`, TMUX/TMUX_PANE unset, its own
//! TMUX_TMPDIR), never the user's: pty-mcp-tagged windows in an `agents`
//! session, read as the overview reads them, ⇧X's cleanup killing only the
//! one proven orphaned (and re-checking each right before its kill), and
//! `overview --once` drawing the box and the MACHINE line.
//!
//! The server is killed (and its directory removed) by a Drop guard.

use agent_ui::overview::leftovers::{self, Alive, LiveAlive, Torn, Verdict};
use std::cell::Cell;
use agent_ui::{Socket, Tmux};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_agent-ui");

struct Server {
    dir: PathBuf,
    sock: PathBuf,
}

impl Server {
    fn start() -> Server {
        // (Short: a unix socket path has ~100 bytes.)
        let dir = PathBuf::from(format!("/tmp/auL{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = Server { sock: dir.join("s"), dir };
        s.tmux(&["-f", "/dev/null", "new-session", "-d", "-s", "boot", "-x", "120", "-y", "40", "sleep 600"]);
        s.tmux(&["set-option", "-g", "default-shell", "/bin/sh"]);
        s
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new("tmux");
        c.arg("-S").arg(&self.sock).env_remove("TMUX").env_remove("TMUX_PANE").env("TMUX_TMPDIR", &self.dir);
        c
    }

    fn tmux(&self, args: &[&str]) -> String {
        let o = self.cmd().args(args).output().expect("run tmux");
        assert!(o.status.success(), "tmux {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim_end().to_string()
    }

    /// A window in `agents` running `cmd`, tagged as pty-mcp tags its own.
    fn pty(&self, name: &str, cmd: &str, tags: &[(&str, &str)]) -> String {
        let has = self.cmd().args(["has-session", "-t", "agents"]).output().unwrap().status.success();
        let wid = if has {
            self.tmux(&["new-window", "-d", "-t", "agents:", "-P", "-F", "#{window_id}", cmd])
        } else {
            self.tmux(&["new-session", "-d", "-s", "agents", "-P", "-F", "#{window_id}", cmd])
        };
        self.tmux(&["set-option", "-w", "-t", &wid, "@pty_session", "c-test"]);
        self.tmux(&["set-option", "-w", "-t", &wid, "@pty_name", name]);
        for (k, v) in tags {
            self.tmux(&["set-option", "-w", "-t", &wid, k, v]);
        }
        wid
    }

    fn windows(&self) -> Vec<String> {
        self.tmux(&["list-windows", "-t", "agents", "-F", "#{@pty_name}"]).lines().map(String::from).collect()
    }

    /// Wait until every pane's foreground command is what it runs.
    fn settle(&self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let fg = self.tmux(&["list-panes", "-t", "agents", "-s", "-F", "#{pane_current_command}"]);
            // (macOS's /bin/sh is bash in sh mode.)
            if fg.lines().all(|l| ["sh", "bash", "zsh", "sleep"].contains(&l)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.cmd().arg("kill-server").output();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A pid that is surely dead: above macOS's pid limit (99998), so never
/// handed out (a just-reaped child's pid can be reused at once).
fn dead_pid() -> String {
    "99999999".into()
}

/// The kernel's answers, but from the `after`-th terminal question on, a
/// process (pid 999999) has appeared on every terminal.
struct Late {
    after: usize,
    calls: Cell<usize>,
}

impl Alive for Late {
    fn alive(&self, pid: i32) -> bool {
        LiveAlive.alive(pid)
    }
    fn is_claude(&self, pid: i32) -> Option<bool> {
        LiveAlive.is_claude(pid)
    }
    fn on_tty(&self, tty: &str) -> Option<Vec<i32>> {
        let n = self.calls.get();
        self.calls.set(n + 1);
        let mut v = LiveAlive.on_tty(tty)?;
        if n >= self.after {
            v.push(999_999);
        }
        Some(v)
    }
}

#[test]
fn leftovers_on_a_private_server() {
    let s = Server::start();
    let state = s.dir.join("state");
    let (sessions, ptystate, xdg) = (state.join("sessions"), state.join("pty"), state.join("xdg"));
    for d in [&sessions, &ptystate.join("sids"), &xdg] {
        std::fs::create_dir_all(d).unwrap();
    }
    // (One test in this binary: nothing else reads these meanwhile.)
    std::env::set_var("AGENT_UI_CLAUDE_SESSIONS", &sessions);
    std::env::set_var("AGENT_UI_PTY_STATE", &ptystate);

    let now = leftovers::now_ms();
    let old = (now - 2 * leftovers::GRACE_MS).to_string();
    let fresh = (now - 60_000).to_string();
    let dead = dead_pid();
    let me = std::process::id().to_string();
    let gone = [("@pty_claude_pid", dead.as_str()), ("@pty_claude_sid", "s-gone")];
    s.pty("live", "/bin/sh", &[("@pty_claude_pid", &me), ("@pty_claude_sid", "s-live")]);
    s.pty("clean-me", "/bin/sh", &[gone[0], gone[1], ("@pty_orphaned_at", &old)]);
    let also = s.pty("also-clean", "/bin/sh", &[gone[0], gone[1], ("@pty_orphaned_at", &old)]);
    s.pty("in-grace", "/bin/sh", &[gone[0], gone[1], ("@pty_orphaned_at", &fresh)]);
    s.pty("busy", "sleep 600", &[gone[0], gone[1], ("@pty_orphaned_at", &old)]);
    s.pty("kept", "/bin/sh", &[gone[0], gone[1], ("@pty_persist", "1")]);
    // An idle shell with a job behind it on its terminal.
    s.pty("bg-job", "sleep 600 & exec /bin/sh", &[gone[0], gone[1], ("@pty_orphaned_at", &old)]);
    // Split: its second pane runs something.
    let split = s.pty("split", "/bin/sh", &[gone[0], gone[1], ("@pty_orphaned_at", &old)]);
    s.tmux(&["split-window", "-d", "-t", &split, "sleep 600"]);
    // A window name holding the separator breaks nothing (tmux refuses a
    // newline in one; window_name is not read anyway).
    s.tmux(&["rename-window", "-t", &also, "odd;;x"]);
    s.settle();
    // The pty's own log, as pty-mcp keeps it.
    let logs = ptystate.join("logs.noindex");
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(logs.join("c-test.clean-me.log"), "$ ls\n").unwrap();
    // Its trap snapshot, as each command's epilogue writes it.
    let traps = ptystate.join("traps.noindex");
    std::fs::create_dir_all(&traps).unwrap();
    std::fs::write(traps.join("c-test.clean-me.trap"), "trap -- 'cp backup orig' EXIT\ntrap -- 'x' INT\n").unwrap();

    let tmux = Tmux::with_socket(Socket::parse(&s.sock.display().to_string()));
    let l = leftovers::read(&tmux).expect("tmux answers");
    assert_eq!((l.live_ptys, l.busy_ptys), (1, 0));
    let names: Vec<&str> = l.ptys.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names.len(), 7, "{names:?}");
    let v = |n: &str| leftovers::verdict(l.ptys.iter().find(|p| p.name == n).unwrap(), &l, now, &LiveAlive);
    assert_eq!(v("clean-me"), Verdict::Clean);
    assert!(matches!(v("in-grace"), Verdict::Grace(_)));
    assert_eq!(v("busy"), Verdict::Busy("sleep".into()));
    assert_eq!(v("kept"), Verdict::Persist);
    assert_eq!(v("bg-job"), Verdict::Busy("a background job".into()));
    assert_eq!(v("split"), Verdict::Busy("sleep".into()));
    assert_eq!(v("also-clean"), Verdict::Clean);
    let (plan, _) = leftovers::plan(&l, now, &LiveAlive);
    let mut planned: Vec<&str> = plan.iter().map(|(_, n)| n.as_str()).collect();
    planned.sort();
    assert_eq!(planned, ["also-clean", "clean-me"]);

    // `--once` draws the box (⇧X offered) and the MACHINE line.
    let o = Command::new(BIN)
        .args(["--socket", &s.sock.display().to_string(), "overview", "--once", "140x40", "--plain"])
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .env("XDG_STATE_HOME", &xdg)
        .env("AGENT_UI_NO_INSIGHT", "1")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(out.contains("◌ LEFTOVERS  7") && out.contains("⇧X clean up") && out.contains("cpu "), "{out}");

    // Between the plan and the cleanup, one is adopted back (pty-mcp clears
    // its tag): the re-check right before the kill leaves it.
    s.tmux(&["set-option", "-w", "-u", "-t", &also, "@pty_orphaned_at"]);
    let (n, skipped) = leftovers::clean(&tmux, &plan, &LiveAlive);
    assert_eq!(n, 1, "{skipped:?}");
    assert_eq!(skipped, vec!["also-clean: no longer orphaned".to_string()]);
    let mut left = s.windows();
    left.sort();
    assert_eq!(left, ["also-clean", "bg-job", "busy", "in-grace", "kept", "live", "split"]);
    // Its exit recorded as pty-mcp records its own: exits.log and its log.
    let exits = std::fs::read_to_string(ptystate.join("exits.log")).unwrap();
    assert!(exits.starts_with("-- [tmux-pty-mcp] pty \"clean-me\" (c-test) torn down at 20") && exits.contains("— reason: overview ⇧X cleanup (orphaned 120 min ago, owning claude gone)\n-- [tmux-pty-mcp]   traps armed as of its last command, about to run unobserved — EXIT: cp backup orig\n"), "{exits}");
    let log = std::fs::read_to_string(logs.join("c-test.clean-me.log")).unwrap();
    assert!(log.starts_with("$ ls\n\n-- [tmux-pty-mcp] pty \"clean-me\""), "{log}");
    // Asked again for what is not proven: every one stays, and says why.
    let all: Vec<(String, String)> = leftovers::read(&tmux).unwrap().ptys.iter().map(|p| (p.wid.clone(), p.name.clone())).collect();
    let (n, skipped) = leftovers::clean(&tmux, &all, &LiveAlive);
    assert_eq!(n, 0);
    assert!(skipped.iter().any(|s| s.starts_with("in-grace: resumable")), "{skipped:?}");
    assert!(skipped.iter().any(|s| s == "busy: running sleep"), "{skipped:?}");
    assert!(skipped.iter().any(|s| s == "kept: persist: kept on purpose"), "{skipped:?}");
    assert!(skipped.iter().any(|s| s == "bg-job: running a background job"), "{skipped:?}");
    assert_eq!(s.windows().len(), 7);

    // The kill's guard: tmux kills only while the window is in `agents`
    // with the very tag judged.
    let g = s.pty("guarded", "/bin/sh", &[("@pty_orphaned_at", "1000")]);
    let kill = format!("kill-window -t {g}");
    s.tmux(&["if-shell", "-F", "-t", &g, &leftovers::guard("999").unwrap(), &kill]);
    assert!(s.windows().contains(&"guarded".to_string()), "another tag: kept");
    s.tmux(&["if-shell", "-F", "-t", &g, &leftovers::guard("1000").unwrap(), &kill]);
    assert!(!s.windows().contains(&"guarded".to_string()), "the tag judged: killed");

    let records = || std::fs::read_to_string(ptystate.join("exits.log")).unwrap().lines().count();
    let before = records();
    // A process on its terminal after the verdict: left, nothing signalled,
    // nothing recorded.
    let w = s.pty("late", "/bin/sh", &[gone[0], gone[1], ("@pty_orphaned_at", &old)]);
    s.settle();
    let late = Late { after: 1, calls: Cell::new(0) };
    assert_eq!(leftovers::tear_down(&tmux, &w, &ptystate, &late), Torn::Left("something started on its terminal".into()));
    assert!(s.windows().contains(&"late".to_string()));
    assert_eq!(records(), before);
    // tmux not answering: never a teardown.
    let deaf = Tmux::with_socket(Socket::parse(&s.dir.join("nobody").display().to_string()));
    assert_eq!(leftovers::tear_down(&deaf, &w, &ptystate, &LiveAlive), Torn::Left("tmux did not answer".into()));
    assert_eq!(records(), before);
    // A gone window: said so, not a teardown either.
    assert_eq!(leftovers::tear_down(&tmux, "@99999", &ptystate, &LiveAlive), Torn::Left("gone already".into()));
    // Tagged but no @pty_session / @pty_name: pty-mcp's base, the window's
    // name then "" (`<name>..log`, `<name>..trap`).
    let bare = s.tmux(&["new-window", "-d", "-t", "agents:", "-n", "bare-win", "-P", "-F", "#{window_id}", "/bin/sh"]);
    for (k, v) in [("@pty_orphaned_at", old.as_str()), gone[0], gone[1]] {
        s.tmux(&["set-option", "-w", "-t", &bare, k, v]);
    }
    s.settle();
    std::fs::write(logs.join("bare-win..log"), "").unwrap();
    std::fs::write(traps.join("bare-win..trap"), "trap -- 'rm -f lock' HUP\n").unwrap();
    assert_eq!(leftovers::tear_down(&tmux, &bare, &ptystate, &LiveAlive), Torn::Done);
    let log = std::fs::read_to_string(logs.join("bare-win..log")).unwrap();
    assert!(log.starts_with("\n-- [tmux-pty-mcp] pty \"\" () torn down at ") && log.ends_with("unobserved — HUP: rm -f lock\n"), "{log:?}");
    assert_eq!(records(), before + 2);
}
