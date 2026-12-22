//! `agent-ui answer` end to end against a REAL private tmux server (`tmux -L
//! agentui-answer-<pid>`, `-f /dev/null`, killed by a Drop guard): panes
//! that draw a captured Claude Code permission dialog or Codex approval
//! overlay (or another screen)
//! and record the first key they get. allow types the Yes option's digit,
//! deny Escape; a pane without the dialog gets nothing, and the refusal
//! goes through notify.sh (`$NOTIFY_SH`, a stub here). A sent answer
//! discharges the window through the real agent-tab-indicator.sh
//! (`clear-current`, from the chezmoi source); its server runs with a
//! private HOME and TMPDIR, so the indicator's watcher watchdog finds no
//! pidfile and "respawns" a stub, never touching the real watcher.

use agent_ui::answer::{answer_seen, plan, plan_nonce, Asked, Dialog, PaneState, Seen, Verdict, SPENT};
use agent_ui::{Actions, Socket, Tmux};
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_agent-ui");
const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/answer/fixtures");
const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts");

struct Server {
    name: String,
    dir: PathBuf,
}

impl Server {
    /// `tag`: one server per test (they run in parallel).
    fn start(tag: &str) -> Server {
        isolate_status();
        let name = format!("agentui-answer-{tag}-{}", std::process::id());
        let dir = std::env::temp_dir().join(&name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home/.config/tmux/scripts")).unwrap();
        let fake = "#!/bin/bash\nclear; cat \"$1\"\nstty -echo -icanon min 1\n\
                    k=$(dd bs=1 count=1 2>/dev/null | od -An -tx1 | tr -d ' \\n')\nprintf '%s' \"$k\" > \"$2\"\nclear\n\
                    [ -z \"$3\" ] || cat \"$3\"\nexec sleep 600\n";
        let notify = format!("#!/bin/bash\nprintf '%s\\n' \"$*\" >> {}\n", dir.join("notify.log").display());
        let watcher = format!("#!/bin/bash\necho spawned >> {}\n", dir.join("watcher.log").display());
        for (f, body) in [("fake.sh", fake.to_string()), ("notify.sh", notify), ("home/.config/tmux/scripts/agent-tab-watcher.sh", watcher)] {
            std::fs::write(dir.join(f), body).unwrap();
            Command::new("chmod").arg("+x").arg(dir.join(f)).status().unwrap();
        }
        let s = Server { name, dir };
        // The server's environment is what run-shell children (the
        // indicator) get: a private HOME and TMPDIR, no state notices.
        let o = s.cmd()
            .args(["new-session", "-d", "-s", "main", "-x", "120", "-y", "40", "sleep 600"])
            .env("HOME", s.dir.join("home"))
            .env("TMPDIR", &s.dir)
            .env("AGENT_STATE_NOTICE", "")
            .output()
            .unwrap();
        assert!(o.status.success(), "{o:?}");
        s
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new("tmux");
        c.args(["-L", &self.name, "-f", "/dev/null"]).env_remove("TMUX").env_remove("TMUX_PANE");
        c
    }

    fn tmux(&self, args: &[&str]) -> String {
        let o: Output = self.cmd().args(args).output().expect("run tmux");
        assert!(o.status.success(), "tmux {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// A window drawing `screen` (a fixture) as agent `kind` with detail
    /// kind `dk`, needs-input → its id. Waits until the screen is drawn.
    fn agent(&self, name: &str, screen: &str, kind: &str, dk: &str) -> String {
        self.agent_then(name, screen, "", kind, dk)
    }

    /// [`Server::agent`] whose pane, once it took a key, draws `next` (a
    /// fixture; "" clears), as Codex draws a queued approval in place of the
    /// answered one.
    fn agent_then(&self, name: &str, screen: &str, next: &str, kind: &str, dk: &str) -> String {
        let next = if next.is_empty() { String::new() } else { format!(" {FIXTURES}/{next}.txt") };
        let cmd = format!("{} {FIXTURES}/{screen}.txt {}{next}", self.dir.join("fake.sh").display(), self.out(name).display());
        let id = self.tmux(&["new-window", "-d", "-P", "-F", "#{window_id}", "-t", "main:", &cmd]);
        for (k, v) in [("state", "needs-input"), ("kind", kind), ("detail_kind", dk), ("summary", name),
            ("since", "1700000000 needs-input")] {
            self.tmux(&["set-option", "-w", "-t", &id, &format!("@agent_{k}"), v]);
        }
        let t0 = Instant::now();
        while !self.tmux(&["capture-pane", "-p", "-t", &id]).contains(if screen == "answered" { "manual mode" } else { "to cancel" }) {
            assert!(t0.elapsed() < Duration::from_secs(5), "{name} never drew");
            std::thread::sleep(Duration::from_millis(50));
        }
        id
    }

    fn out(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.key"))
    }

    /// The key the pane got (hex), waiting a moment for it; "" for none.
    fn got(&self, name: &str) -> String {
        let t0 = Instant::now();
        while t0.elapsed() < Duration::from_millis(1500) {
            if let Ok(s) = std::fs::read_to_string(self.out(name)) {
                return s;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        String::new()
    }

    fn answer(&self, win: &str, verdict: &str) -> Output {
        self.answer_with(win, verdict, &[])
    }

    /// `answer` with more arguments after the verdict (`--since …`).
    fn answer_with(&self, win: &str, verdict: &str, more: &[&str]) -> Output {
        Command::new(BIN)
            .args(["--socket", &self.name, "answer", win, verdict])
            .args(more)
            .env("NOTIFY_SH", self.dir.join("notify.sh"))
            .env("AGENT_UI_SCRIPTS", SCRIPTS)
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .output()
            .expect("run agent-ui")
    }

    fn opt(&self, win: &str, name: &str) -> String {
        self.tmux(&["show-options", "-wqv", "-t", win, name])
    }

    fn notified(&self) -> String {
        std::fs::read_to_string(self.dir.join("notify.log")).unwrap_or_default()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.cmd().arg("kill-server").output();
        let _ = std::fs::remove_file(Socket::Name(self.name.clone()).path());
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn answers_only_a_dialog_on_screen() {
    let s = Server::start("a");
    let allow = s.agent("allow", "perm_bash", "claude", "perm");
    let deny = s.agent("deny", "perm_write", "claude", "perm");
    let plain = s.agent("plain", "answered", "claude", "perm");
    let ask = s.agent("ask", "ask", "claude", "perm");
    // A Codex window drawing Claude's dialog: not its overlay, refused.
    let codex = s.agent("codex", "perm_bash", "codex", "perm");
    // Codex windows drawing Codex 0.177.4's own overlay (live captures).
    let cx_allow = s.agent("cxallow", "codex_exec", "codex", "perm");
    let cx_deny = s.agent("cxdeny", "codex_narrow", "codex", "perm");
    // Their detail: what Codex's PermissionRequest named (the indicator's).
    s.tmux(&["set-option", "-w", "-t", &cx_allow, "@agent_detail", "Bash touch hello.txt"]);
    s.tmux(&["set-option", "-w", "-t", &cx_deny, "@agent_detail", "Bash touch bye.txt"]);

    let o = s.answer(&allow, "allow");
    assert!(o.status.success(), "{o:?}");
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "allowed allow");
    assert_eq!(s.got("allow"), "31"); // "1": the single-use Yes
    let o = s.answer(&deny, "deny");
    assert!(o.status.success(), "{o:?}");
    assert_eq!(s.got("deny"), "1b"); // Escape

    // Both discharged as a look at the tab would: idle, @agent_pending
    // stamped (the indicator's clear-current). (The status library reads
    // that as a focused, still-open gate, so the cards stay, quiet, until the
    // turn resumes: the pane read below is what tells an answered one.)
    for w in [&allow, &deny] {
        assert_eq!(s.opt(w, "@agent_state"), "idle", "{w}");
        assert!(s.opt(w, "@agent_pending").parse::<i64>().is_ok_and(|t| t > 1_700_000_000), "{w}");
    }
    // A second click on the old card: the fake cleared its dialog on the
    // key, as Claude does, so the pane read refuses it; nothing sent.
    let o = s.answer(&deny, "allow");
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("deny: no permission prompt on screen"), "{o:?}");

    for (win, name, why) in [
        (&plain, "plain", "plain: no permission prompt on screen"),
        (&ask, "ask", "ask: that's a question, not a permission prompt"),
        (&codex, "codex", "codex: no permission prompt on screen"),
    ] {
        let o = s.answer(win, "allow");
        assert_eq!(o.status.code(), Some(1), "{name}: {o:?}");
        assert_eq!(s.got(name), "", "{name} got a key");
        assert_eq!(s.opt(win, "@agent_state"), "needs-input", "{name}");
        assert!(s.notified().contains(&format!("-k warn -- {why}")), "{name}: {}", s.notified());
    }
    // Codex: allow types the single-use yes row's digit, deny Escape, and
    // both are discharged the same way.
    let o = s.answer(&cx_allow, "allow");
    assert!(o.status.success(), "{o:?}");
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "allowed cxallow");
    assert_eq!(s.got("cxallow"), "31"); // "1": `› 1. Yes, proceed (y)`
    let o = s.answer(&cx_deny, "deny");
    assert!(o.status.success(), "{o:?}");
    assert_eq!(s.got("cxdeny"), "1b");
    for w in [&cx_allow, &cx_deny] {
        assert_eq!(s.opt(w, "@agent_state"), "idle", "{w}");
    }
    // Usage.
    assert_eq!(s.answer(&allow, "maybe").status.code(), Some(2));
}

/// The dialog that was refused on 2026-12-22 (a subagent's MCP call a hook
/// asks about, beside a side panel), in a pane its size: allow presses the
/// plain Yes. In a pane too short for it, neither verdict sends anything,
/// and the refusal says why.
#[test]
fn a_tall_mcp_dialog() {
    let s = Server::start("mcp");
    for (name, verdict, key) in [("tall", "allow", "31"), ("tallno", "deny", "1b")] {
        let w = s.agent(name, "perm_mcp_hook", "claude", "perm");
        s.tmux(&["resize-window", "-t", &w, "-x", "222", "-y", "80"]);
        s.tmux(&["set-option", "-w", "-t", &w, "@agent_prompt_nonce", "0123456789abcdef"]);
        s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail", "mcp__pty__run cp $T/Widget.orig.txt src/widgets/list/Widget.txt; git diff --stat…"]);
        let o = s.answer_with(&w, verdict, &["--nonce", "0123456789abcdef"]);
        assert!(o.status.success(), "{o:?}");
        assert_eq!(s.got(name), key);
    }

    let w = s.agent("short", "perm_mcp_hook", "claude", "perm");
    s.tmux(&["resize-window", "-t", &w, "-x", "222", "-y", "25"]);
    for verdict in ["allow", "deny"] {
        let o = s.answer(&w, verdict);
        assert_eq!(o.status.code(), Some(1), "{o:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("short: the top of that prompt is off screen · answer it in its tab"), "{o:?}");
    }
    assert_eq!(s.got("short"), "");
    assert_eq!(s.opt(&w, "@agent_state"), "needs-input");
}

/// Another tool's dialog than the window's detail names (one no hook told
/// of, drawn over a listed gate). An answer by nonce, which matches, sends
/// nothing and does not spend it; one without a nonce (the sidebar, the
/// menu, CuaNotch) presses as it always has.
#[test]
fn another_tools_dialog_over_the_gate() {
    let s = Server::start("over");
    let nonce = "0123456789abcdef";
    let gate = |name: &str, detail: &str| {
        let w = s.agent(name, "perm_bash", "claude", "perm");
        s.tmux(&["set-option", "-w", "-t", &w, "@agent_prompt_nonce", nonce]);
        s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail", detail]);
        w
    };
    let detail = "mcp__pty__run git push";
    let w = gate("phone", detail);
    for verdict in ["allow", "deny"] {
        let o = s.answer_with(&w, verdict, &["--nonce", nonce, "--detail", detail]);
        assert_eq!(o.status.code(), Some(1), "{o:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("phone: its screen shows another prompt · answer it in its tab"), "{o:?}");
    }
    assert_eq!(s.got("phone"), "");
    assert_eq!(s.opt(&w, "@agent_state"), "needs-input");
    assert_eq!(s.opt(&w, SPENT), "");
    // The gate's own tool: the same nonce answers.
    s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail", "Bash git push"]);
    let o = s.answer_with(&w, "allow", &["--nonce", nonce]);
    assert!(o.status.success(), "{o:?}");
    assert_eq!(s.got("phone"), "31");

    for (name, more) in [("sidebar", &[][..]), ("cuanotch", &["--detail", detail])] {
        let w = gate(name, detail);
        let o = s.answer_with(&w, "allow", more);
        assert!(o.status.success(), "{o:?}");
        assert_eq!(s.got(name), "31", "{name}");
    }
}

/// A pane left in copy mode captures its live screen but would take the
/// keys as copy-mode commands: the mode is cancelled in the same command,
/// then the key lands. Synchronized panes are refused (every pane would
/// get it).
#[test]
fn copy_mode_and_synchronized_panes() {
    let s = Server::start("c");
    let copy = s.agent("copy", "perm_bash", "claude", "perm");
    s.tmux(&["copy-mode", "-t", &copy]);
    assert_eq!(s.tmux(&["display-message", "-p", "-t", &copy, "#{pane_in_mode}"]), "1");
    let o = s.answer(&copy, "allow");
    assert!(o.status.success(), "{o:?}");
    assert_eq!(s.got("copy"), "31");
    assert_eq!(s.tmux(&["display-message", "-p", "-t", &copy, "#{pane_in_mode}"]), "0");

    let sync = s.agent("sync", "perm_bash", "claude", "perm");
    s.tmux(&["set-option", "-w", "-t", &sync, "synchronize-panes", "on"]);
    let o = s.answer(&sync, "deny");
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("synchronize-panes on"), "{o:?}");
    assert_eq!(s.got("sync"), "");
}

/// The send is conditional on the state read with the capture: a pane that
/// moved in between (a stale cursor_y), or a window asked again in between
/// (another `@agent_since` or `@agent_detail`), gets nothing.
#[test]
fn a_pane_that_changed_gets_nothing() {
    let s = Server::start("m");
    let w = s.agent("moved", "perm_bash", "claude", "perm");
    let detail = "Bash a,b {x} }y \"q\" $(id)";
    s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail", detail]);
    let since = s.opt(&w, "@agent_since");
    let pane = s.tmux(&["display-message", "-p", "-t", &w, "#{pane_id}"]);
    let line = s.tmux(&["display-message", "-p", "-t", &pane, agent_ui::answer::STATE_FMT]);
    let st = PaneState::parse(&line).unwrap();
    let tmux = Tmux::with_socket(Some(Socket::Name(s.name.clone())));
    let d = Dialog { yes: 1, no: 4 };
    let asked = Asked { since: &since, detail };
    let run = |st: &PaneState, asked: Asked| tmux.run(&plan(st, d, Verdict::Allow, &pane, asked).unwrap()).unwrap().stdout;
    assert_eq!(run(&PaneState { cursor_y: st.cursor_y + 1, ..st.clone() }, asked).trim(), "changed");
    // Re-asked: the window's options moved on from what the snapshot read.
    assert_eq!(run(&st, Asked { since: "1700000001 needs-input", ..asked }).trim(), "changed");
    assert_eq!(run(&st, Asked { detail: "Bash a,b {x} }y \"q\" $(id) ", ..asked }).trim(), "changed");
    assert_eq!(s.got("moved"), "");
    assert_eq!(run(&st, asked).trim(), "sent");
    assert_eq!(s.got("moved"), "31");
}

/// A detail with everything tmux's command and format parsers care about:
/// quotes, `#{…}`, `#(…)`, braces, `,`, `;`, `$`, backticks, a backslash.
const NASTY: &str = "Bash a,b {x} }y \"q\" 'sq' $(id) ${HOME} `id` #{pane_id} ##x #(echo pwned) ;x \\ end";

/// CuaNotch names the prompt it drew (`--since` / `--detail`, raw): another
/// one by now is refused (exit 1, said through notify.sh, nothing sent); a
/// flag without its value or an unknown flag is usage (exit 2, the old
/// builds' fallback); the same prompt, written differently (the since's
/// number alone, the detail with a trailing newline), is answered.
#[test]
fn cuanotch_names_the_prompt_it_drew() {
    let s = Server::start("s");
    let w = s.agent("stale", "perm_bash", "claude", "perm");
    s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail", NASTY]);
    assert_eq!(s.opt(&w, "@agent_detail"), NASTY);
    let since = s.opt(&w, "@agent_since");
    let why = "stale: that prompt changed · look again";
    for more in [
        &["--since", "1699999999 needs-input"][..],
        &["--detail", "Bash ls"],
        &["--since", &since, "--detail", &NASTY.replace('#', "##")],
        &["--since", "", "--detail", NASTY],
        &["--detail", NASTY, "--since", "1700000000.5"],
    ] {
        let o = s.answer_with(&w, "allow", more);
        assert_eq!(o.status.code(), Some(1), "{more:?}: {o:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains(why), "{more:?}: {o:?}");
    }
    assert!(s.notified().contains(&format!("-k warn -- {why}")), "{}", s.notified());
    for more in [&["--since"][..], &["--detail"], &["--since", &since, "--detail"], &["--bogus", "1"], &["--since=1700000000"]] {
        let o = s.answer_with(&w, "allow", more);
        assert_eq!(o.status.code(), Some(2), "{more:?}: {o:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("--since <raw @agent_since>"), "{o:?}");
    }
    assert_eq!(s.got("stale"), "");
    assert_eq!(s.opt(&w, "@agent_state"), "needs-input");

    let detail = format!("{NASTY}\n");
    let o = s.answer_with(&w, "allow", &["--since", "1700000000", "--detail", &detail, "--client", "/dev/null"]);
    assert!(o.status.success(), "{o:?}");
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "allowed stale");
    assert_eq!(s.got("stale"), "31");
    assert_eq!(s.opt(&w, "@agent_state"), "idle");
}

/// The race: CuaNotch's values match the snapshot `answer` read, then the
/// window is asked again before the send. The guard (the snapshot's raw
/// values, checked by tmux at the send) refuses; when the window no longer
/// matches what CuaNotch drew that is said as "that prompt changed", and a
/// re-ask that reads the same to CuaNotch is still refused (the screen).
#[test]
fn a_re_ask_after_the_read_is_refused_at_the_send() {
    let s = Server::start("r");
    let w = s.agent("race", "perm_bash", "claude", "perm");
    s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail", NASTY]);
    let since = s.opt(&w, "@agent_since");
    let tmux = Tmux::with_socket(Some(Socket::Name(s.name.clone())));
    let actions = Actions::new(tmux.clone());
    let seen = Seen { since: Some(&since), detail: Some(NASTY) };
    let read = || {
        let snap = tmux.snapshot();
        assert!(seen.matches(snap.rows(&w).next().expect("the window")), "{snap:?}");
        snap
    };
    let set = |k: &str, v: &str| s.tmux(&["set-option", "-w", "-t", &w, k, v]);
    let changed = Err("race: that prompt changed · look again".to_string());

    let snap = read();
    set("@agent_since", "1700000001 needs-input");
    assert_eq!(answer_seen(&actions, &snap, &w, Verdict::Allow, None, seen), changed);

    set("@agent_since", &since);
    let snap = read();
    set("@agent_detail", "Bash rm -rf ~");
    assert_eq!(answer_seen(&actions, &snap, &w, Verdict::Deny, None, seen), changed);

    // Asked again with what normalises to the same prompt: still not the
    // one the snapshot (and so the guard) pinned.
    set("@agent_detail", NASTY);
    let snap = read();
    set("@agent_detail", &format!("{NASTY} "));
    assert_eq!(answer_seen(&actions, &snap, &w, Verdict::Allow, None, seen), Err("race: its screen changed · try again".into()));

    assert_eq!(s.got("race"), "");
    assert_eq!(s.opt(&w, "@agent_state"), "needs-input");
}

/// `--nonce`: another gate's (the same since and detail), an empty one, or a
/// window without a nonce is refused with its own exit status and nothing
/// sent; the gate's own nonce answers. Other refusals keep exit 1.
#[test]
fn a_nonce_names_the_gate() {
    let s = Server::start("n");
    let w = s.agent("gate", "perm_bash", "claude", "perm");
    let why = "gate: not the prompt you answered · look again";
    let refused = |nonce: &str| {
        let o = s.answer_with(&w, "allow", &["--nonce", nonce, "--since", "1700000000 needs-input"]);
        assert_eq!(o.status.code(), Some(3), "{nonce:?}: {o:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains(why), "{nonce:?}: {o:?}");
    };
    refused("0123456789abcdef"); // none on the window
    refused("");
    s.tmux(&["set-option", "-w", "-t", &w, "@agent_prompt_nonce", "0123456789abcdef"]);
    refused("0123456789abcdee");
    refused("0123456789");
    refused("");
    assert!(s.notified().contains(&format!("-k warn -- {why}")), "{}", s.notified());
    let o = s.answer_with(&w, "allow", &["--nonce", "0123456789abcdef", "--since", "1"]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert_eq!(s.got("gate"), "");
    assert_eq!(s.opt(&w, "@agent_state"), "needs-input");

    let o = s.answer_with(&w, "allow", &["--nonce", "0123456789abcdef"]);
    assert!(o.status.success(), "{o:?}");
    assert_eq!(s.got("gate"), "31");
}

/// A nonce answers once. The same request again finds the next dialog on
/// screen, reading the same, with the gate's nonce still published: refused
/// before the send, and by tmux in the send itself. The next gate's own
/// nonce answers, and the spent list stays short.
#[test]
fn a_nonce_answers_once() {
    let s = Server::start("no");
    let w = s.agent_then("twice", "perm_bash", "perm_bash", "claude", "perm");
    let set = |k: &str, v: &str| s.tmux(&["set-option", "-w", "-t", &w, k, v]);
    let n = |i: u32| format!("{i:016x}");
    set("@agent_prompt_nonce", &n(1));
    let pane = s.tmux(&["display-message", "-p", "-t", &w, "#{pane_id}"]);
    let o = s.answer_with(&w, "allow", &["--nonce", &n(1)]);
    assert!(o.status.success(), "{o:?}");
    assert_eq!(s.got("twice"), "31");
    assert_eq!(s.opt(&w, "@agent_prompt_nonce"), n(1), "the indicator's option is its own");
    assert_eq!(s.opt(&w, SPENT), format!(".{}.", n(1)));

    set("@agent_state", "needs-input");
    set("@agent_since", "1700000000 needs-input");
    let o = s.answer_with(&w, "allow", &["--nonce", &n(1)]);
    assert_eq!(o.status.code(), Some(3), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("twice: that prompt was already answered"), "{o:?}");

    let asked = Asked { since: "1700000000 needs-input", detail: "" };
    let send = |nonce: &str| {
        let st = PaneState::parse(&s.tmux(&["display-message", "-p", "-t", &pane, agent_ui::answer::STATE_FMT])).unwrap();
        let cmd = plan_nonce(&st, Dialog { yes: 1, no: 3 }, Verdict::Allow, &pane, asked, Some(nonce)).unwrap();
        s.tmux(&cmd.iter().map(String::as_str).collect::<Vec<_>>())
    };
    assert_eq!(send(&n(1)), "changed");
    for i in 2..12 {
        set("@agent_prompt_nonce", &n(i));
        assert_eq!(send(&n(i)), "sent", "{i}");
        assert_eq!(send(&n(i)), "changed", "{i}");
    }
    let spent = s.opt(&w, SPENT);
    assert!(spent.len() <= 144 && spent.ends_with(&format!(".{}..{}.", n(10), n(11))), "{spent}");
}

/// The nonce moves between the check and the send, everything else the
/// same: tmux itself refuses, in the command that carries the keys.
#[test]
fn a_nonce_that_moved_before_the_send_gets_nothing() {
    let s = Server::start("nm");
    let w = s.agent("moved", "perm_bash", "claude", "perm");
    let pane = s.tmux(&["display-message", "-p", "-t", &w, "#{pane_id}"]);
    let st = PaneState::parse(&s.tmux(&["display-message", "-p", "-t", &pane, agent_ui::answer::STATE_FMT])).unwrap();
    let asked = Asked { since: "1700000000 needs-input", detail: "" };
    let cmd = plan_nonce(&st, Dialog { yes: 1, no: 3 }, Verdict::Allow, &pane, asked, Some("aaaaaaaaaaaaaaaa")).unwrap();
    let send = || s.tmux(&cmd.iter().map(String::as_str).collect::<Vec<_>>());
    let set = |v: &str| s.tmux(&["set-option", "-w", "-t", &w, "@agent_prompt_nonce", v]);
    set("bbbbbbbbbbbbbbbb");
    assert_eq!(send(), "changed");
    s.tmux(&["set-option", "-uw", "-t", &w, "@agent_prompt_nonce"]);
    assert_eq!(send(), "changed");
    assert_eq!(s.got("moved"), "");
    set("aaaaaaaaaaaaaaaa");
    assert_eq!(send(), "sent");
    assert_eq!(s.got("moved"), "31");
}

/// CuaNotch drew a perm prompt; by the click it is a question (same
/// `@agent_since`, `@agent_detail_kind` ask, a new detail): "that prompt
/// changed", not "no permission prompt pending", and nothing sent.
#[test]
fn a_perm_prompt_that_became_a_question() {
    let s = Server::start("q");
    let w = s.agent("asked", "perm_bash", "claude", "perm");
    s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail", "Bash touch probe.txt"]);
    let since = s.opt(&w, "@agent_since");
    s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail_kind", "ask"]);
    s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail", "Which deck?"]);
    let o = s.answer_with(&w, "allow", &["--since", &since, "--detail", "Bash touch probe.txt"]);
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stderr).contains("asked: that prompt changed · look again"), "{o:?}");
    assert_eq!(s.got("asked"), "");
    assert_eq!(s.opt(&w, "@agent_state"), "needs-input");
}

/// The global `--socket` / `-L` is read only before the subcommand: a raw
/// detail that reads `-L` (or `--socket`) is the detail, never the socket.
#[test]
fn a_detail_reading_like_the_socket_flag() {
    let s = Server::start("l");
    for (name, detail) in [("dashl", "-L"), ("dashsock", "--socket")] {
        let w = s.agent(name, "perm_bash", "claude", "perm");
        s.tmux(&["set-option", "-w", "-t", &w, "@agent_detail", detail]);
        let since = s.opt(&w, "@agent_since");
        let o = s.answer_with(&w, "allow", &["--detail", detail, "--since", &since]);
        assert!(o.status.success(), "{name}: {o:?}");
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), format!("allowed {name}"));
        assert_eq!(s.got(name), "31", "{name}");
    }
    // After the subcommand, a stray `-L` is the subcommand's: usage.
    let o = s.answer_with("@1", "allow", &["-L", &s.name]);
    assert_eq!(o.status.code(), Some(2), "{o:?}");
}

/// The status library reads Claude's session files and the pause files
/// besides the snapshot: point both at an empty dir for this whole test
/// process (its children inherit it), so a private server's window ids
/// never join Mack's real sessions or pause.
fn isolate_status() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let d = std::env::temp_dir().join(format!("agentui-test-status-{}", std::process::id()));
        let _ = std::fs::create_dir_all(d.join("sessions"));
        let _ = std::fs::create_dir_all(d.join("pause"));
        std::env::set_var("AGENT_STATUS_CLAUDE_SESSIONS", d.join("sessions"));
        std::env::set_var("AGENT_PAUSE_STATE_DIR", d.join("pause"));
    });
}

/// Codex queues approvals: the card (the window's detail, the LATEST
/// PermissionRequest) can name one the screen does not show yet. Allow /
/// deny then sends nothing. After an answer, a queued overlay drawn in the
/// answered one's place keeps the tab needs-input (no discharge); the next
/// answer, for it, goes through.
#[test]
fn codex_queued_approvals() {
    let s = Server::start("cxq");
    // The card says `rm -rf build`; the screen asks `touch hello.txt`.
    let other = s.agent("other", "codex_exec", "codex", "perm");
    s.tmux(&["set-option", "-w", "-t", &other, "@agent_detail", "Bash rm -rf build"]);
    let o = s.answer(&other, "allow");
    assert_eq!(o.status.code(), Some(1), "{o:?}");
    assert_eq!(s.got("other"), "", "a key went to another prompt");
    assert!(s.notified().contains("other: its screen shows another prompt · answer it in its tab"), "{}", s.notified());
    assert_eq!(s.opt(&other, "@agent_state"), "needs-input");

    // Answering the shown one, with another queued behind it.
    let q = s.agent_then("queued", "codex_exec", "codex_narrow", "codex", "perm");
    s.tmux(&["set-option", "-w", "-t", &q, "@agent_detail", "Bash touch hello.txt"]);
    let o = s.answer(&q, "allow");
    assert!(o.status.success(), "{o:?}");
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "allowed queued · another prompt is up");
    assert_eq!(s.got("queued"), "31");
    // Not discharged: still needs-input, no @agent_pending stamp; renamed
    // for the overlay now on screen (Codex fires no PermissionRequest for
    // a queued one), with a new @agent_since (old chips no longer match).
    assert_eq!(s.opt(&q, "@agent_state"), "needs-input");
    assert_eq!(s.opt(&q, "@agent_pending"), "");
    assert_eq!(s.opt(&q, "@agent_detail"), "Bash touch bye.txt");
    assert_ne!(s.opt(&q, "@agent_since"), "1700000000 needs-input");
    assert!(s.opt(&q, "@agent_since").ends_with(" needs-input"));
}
