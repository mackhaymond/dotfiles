//! Contract section 8.2: the built `agent-status` binary against a private
//! tmux server. Skipped when `tmux` is not on PATH.
//!
//! Every test owns a [`Srv`]: a temp dir, a private server `tmux -f
//! /dev/null -L as<pid>-<n>` whose socket lives under that dir
//! (`TMUX_TMPDIR=<tmp>`), and env for every child (`TMUX` removed, state,
//! pause and session dirs under `<tmp>`, `AGENT_STATUS_NOTICE` empty, a
//! per-test `AGENT_STATE_NOTICE`). `Drop` kills THAT server (`-L` + the same
//! `TMUX_TMPDIR`, never a bare kill-server) and removes the dir. Nothing
//! here reads or writes Mack's state files or touches his server.

use agent_state::json::{self, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_agent-status");
static SEQ: AtomicUsize = AtomicUsize::new(0);

fn have_tmux() -> bool {
    Command::new("tmux").arg("-V").output().map(|o| o.status.success()).unwrap_or(false)
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64
}

fn uid() -> u32 {
    extern "C" {
        fn getuid() -> u32;
    }
    // SAFETY: no preconditions.
    unsafe { getuid() }
}

/// Epoch seconds -> `YYYY-MM-DDTHH:MM:SSZ` (civil-from-days).
fn rfc3339(t: i64) -> String {
    let (days, secs) = (t.div_euclid(86_400), t.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", secs / 3600, secs % 3600 / 60, secs % 60)
}

/// One private server + its temp dir.
struct Srv {
    dir: PathBuf,
    name: String,
    notice: String,
}

impl Srv {
    /// None when tmux is missing (the test is skipped).
    fn start() -> Option<Srv> {
        if !have_tmux() {
            eprintln!("tmux not on PATH: skipped");
            return None;
        }
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let base = std::env::var("TMUX_TMPDIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let dir = std::fs::canonicalize(&base).unwrap_or(base).join(format!("ast{pid}-{n}"));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["state", "pause", "sessions"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let s = Srv { dir, name: format!("as{pid}-{n}"), notice: format!("com.mackhaymond.agent-state.test.{pid}.{n}") };
        let o = s.tmux(&["new-session", "-d", "-s", "main", "-x", "100", "-y", "30", "sleep 86400"]);
        assert!(o.status.success(), "new-session: {}", String::from_utf8_lossy(&o.stderr));
        // Before any write: the server's socket is ours, under <tmp>.
        let sock = s.out(&["display-message", "-p", "#{socket_path}"]);
        assert!(Path::new(sock.trim()).starts_with(&s.dir), "socket {sock:?} not under {:?}", s.dir);
        assert_eq!(PathBuf::from(sock.trim()), s.socket());
        Some(s)
    }

    fn socket(&self) -> PathBuf {
        self.dir.join(format!("tmux-{}", uid())).join(&self.name)
    }

    fn tmux(&self, args: &[&str]) -> Output {
        Command::new("tmux")
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env("TMUX_TMPDIR", &self.dir)
            .args(["-f", "/dev/null", "-L", &self.name])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn out(&self, args: &[&str]) -> String {
        let o = self.tmux(args);
        assert!(o.status.success(), "tmux {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    fn state(&self) -> PathBuf {
        self.dir.join("state")
    }

    /// The binary with the test env.
    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .env_remove("XDG_STATE_HOME")
            .env("TMUX_TMPDIR", &self.dir)
            .env("AGENT_STATUS_TMUX_SOCKET", &self.name)
            .env("AGENT_STATUS_DIR", self.state())
            .env("AGENT_STATUS_NOTICE", "")
            .env("AGENT_STATE_NOTICE", &self.notice)
            .env("AGENT_PAUSE_STATE_DIR", self.dir.join("pause"))
            .env("AGENT_STATUS_CLAUDE_SESSIONS", self.dir.join("sessions"))
            .args(args);
        c
    }

    /// (exit code, stdout, stderr).
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        self.run_in(args, "")
    }

    fn run_in(&self, args: &[&str], stdin: &str) -> (i32, String, String) {
        let mut child = self.cmd(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
        let o = child.wait_with_output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned())
    }

    /// A new window in `main` running `sleep`, with these options set ->
    /// (window_id, pane_id).
    fn win(&self, name: &str, opts: &[(&str, String)]) -> (String, String) {
        let o = self.out(&["new-window", "-d", "-t", "main:", "-n", name, "-P", "-F", "#{window_id} #{pane_id}", "sleep 86400"]);
        let (w, p) = o.trim().split_once(' ').unwrap();
        self.set(w, opts);
        (w.to_string(), p.to_string())
    }

    /// Set window options on `w` in one tmux call.
    fn set(&self, w: &str, opts: &[(&str, String)]) {
        if opts.is_empty() {
            return;
        }
        let mut a: Vec<&str> = Vec::new();
        for (k, v) in opts {
            if !a.is_empty() {
                a.push(";");
            }
            a.extend(["set-option", "-w", "-t", w, k, v.as_str()]);
        }
        self.out(&a);
    }

    /// The six derived options on `w` ("" = unset).
    fn derived(&self, w: &str) -> HashMap<&'static str, String> {
        const NAMES: [&str; 6] = ["show", "loud", "tint", "motion", "glyph", "busy"];
        let f: Vec<String> = NAMES.iter().map(|n| format!("#{{@agent_{n}}}")).collect();
        let o = self.out(&["display-message", "-p", "-t", w, &f.join("|")]);
        NAMES.into_iter().zip(o.trim_end_matches('\n').split('|').map(String::from)).collect()
    }

    fn snapshot(&self) -> Option<Value> {
        let t = std::fs::read_to_string(self.state().join("snapshot.json")).ok()?;
        Some(json::parse(&t).expect("snapshot.json parses"))
    }

    fn gen(&self) -> u64 {
        self.snapshot().and_then(|v| v.get("gen").and_then(Value::as_f64)).map(|g| g as u64).unwrap_or(0)
    }
}

impl Drop for Srv {
    fn drop(&mut self) {
        let _ = self.tmux(&["kill-server"]);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn kv(pairs: &[(&str, &str)]) -> Vec<(&'static str, String)> {
    pairs.iter().map(|(k, v)| (leak(k), v.to_string())).collect()
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_string().into_boxed_str())
}

/// The section 8.1 cases the integration runs, by name -> window id.
struct Fix {
    ids: HashMap<&'static str, String>,
}

impl Fix {
    fn id(&self, n: &str) -> &str {
        &self.ids[n]
    }
}

/// Windows for 8.1 cases 1 (working), 2, 5, 8 (held parent + busy child),
/// 12, 16 (seen gate), 18 (done + cua tail), 21 (paused flag on done) and
/// 35 (plain shell). Times relative to the real clock.
fn fixture(s: &Srv) -> Fix {
    let n = now();
    let (ts, te_old) = ((n - 800).to_string(), n - 700);
    let te = |v: &str| format!("{te_old} t1 {v}");
    let mut ids: HashMap<&'static str, String> = HashMap::new();
    macro_rules! add {
        ($name:expr, $opts:expr $(,)?) => {{
            let id = s.win($name, &$opts).0;
            ids.insert($name, id);
        }};
    }
    add!("work", kv(&[("@agent_kind", "codex"), ("@agent_state", "running"), ("@agent_turn_start", &(n - 50).to_string()), ("@agent_turn_origin", "user t1")]));
    add!(
        "pausedstop",
        kv(&[("@agent_kind", "codex"), ("@agent_state", "paused"), ("@agent_turn_start", &ts), ("@agent_turn_origin", "user t1"), ("@agent_turn_end", &te("paused"))]),
    );
    add!(
        "turnover",
        kv(&[
            ("@agent_kind", "codex"),
            ("@agent_state", "running"),
            ("@agent_turn_start", &ts),
            ("@agent_turn_origin", "user t1"),
            ("@agent_turn_end", &te("loud")),
            ("@agent_workflow", "wf"),
            ("@agent_bg_owner", "user"),
        ]),
    );
    add!(
        "gate",
        kv(&[
            ("@agent_kind", "claude"),
            ("@agent_state", "needs-input"),
            ("@agent_detail_kind", "perm"),
            ("@agent_detail", "Bash: rm -rf build"),
            ("@agent_ask_from", "main"),
            // IND's real form: "<epoch> <state>".
            ("@agent_since", &format!("{} needs-input", n - 100)),
        ]),
    );
    add!(
        "flagdone",
        kv(&[
            ("@agent_kind", "codex"),
            ("@agent_state", "done"),
            ("@agent_turn_start", &ts),
            ("@agent_turn_origin", "user t1"),
            ("@agent_turn_end", &te("loud")),
            ("@agent_paused", &(te_old + 10).to_string()),
        ]),
    );
    add!(
        "parent",
        kv(&[
            ("@agent_kind", "codex"),
            ("@agent_state", "running"),
            ("@agent_turn_start", &ts),
            ("@agent_turn_origin", "user t1"),
            ("@agent_turn_end", &te("loud")),
            ("@agent_kids_hold", "1"),
            ("@agent_workflow", "wf"),
        ]),
    );
    let parent = ids["parent"].clone();
    add!(
        "child",
        kv(&[
            ("@agent_kind", "codex"),
            ("@agent_state", "running"),
            ("@agent_turn_start", &(n - 60).to_string()),
            ("@agent_turn_origin", "agent t9"),
            ("@agent_parent", &parent),
        ]),
    );
    add!(
        "seengate",
        kv(&[("@agent_kind", "codex"), ("@agent_state", "idle"), ("@agent_pending", &(n - 30).to_string()), ("@agent_since", &format!("{} idle", n - 200))]),
    );
    add!(
        "cuatail",
        kv(&[
            ("@agent_kind", "codex"),
            ("@agent_state", "done"),
            ("@agent_turn_start", &ts),
            ("@agent_turn_origin", "user t1"),
            ("@agent_turn_end", &te("loud")),
            ("@agent_cua", "1"),
        ]),
    );
    add!("shell", Vec::new());
    Fix { ids }
}

/// The `list` row of window `w` as column -> value.
fn list_row(list: &str, w: &str) -> Option<HashMap<&'static str, String>> {
    const COLS: [&str; 16] = [
        "window_id", "pane_id", "session", "window_index", "kind", "show", "loud", "working", "pausable",
        "stopped_for_pause", "safe_to_close", "busy", "family_busy", "returned", "final_for_spawn", "label",
    ];
    let line = list.lines().find(|l| l.split('\t').next() == Some(w))?;
    let vals: Vec<&str> = line.split('\t').collect();
    assert_eq!(vals.len(), COLS.len(), "list line {line:?}");
    Some(COLS.into_iter().zip(vals.into_iter().map(String::from)).collect())
}

fn expect(case: &str, got: &HashMap<&'static str, String>, want: &[(&str, &str)]) {
    for (k, v) in want {
        assert_eq!(got.get(k).map(String::as_str), Some(*v), "{case}: {k} (row {got:?})");
    }
}

/// The six derived options expected per fixture window.
fn derived_want() -> Vec<(&'static str, [(&'static str, &'static str); 6])> {
    let o = |show, loud, tint, motion, glyph, busy| {
        [("show", show), ("loud", loud), ("tint", tint), ("motion", motion), ("glyph", glyph), ("busy", busy)]
    };
    vec![
        ("work", o("working", "", "", "1", "", "run")),
        ("pausedstop", o("paused", "", "", "", "paused", "paused")),
        ("turnover", o("working", "", "", "1", "gear", "run")),
        ("gate", o("needs-you", "1", "ask", "", "", "ask")),
        ("flagdone", o("paused", "", "", "", "paused", "paused")),
        ("parent", o("working", "", "", "1", "gear", "run")),
        ("child", o("working", "", "", "1", "", "run")),
        ("seengate", o("needs-you", "", "", "", "ask", "ask")),
        ("cuatail", o("done", "1", "done", "", "", "")),
        ("shell", o("", "", "", "", "", "")),
    ]
}

/// 8.2 (1) and (2): publish writes the six options and snapshot.json gen 1;
/// an unchanged publish writes nothing (no `-v` lines, gen stays 1); a
/// change bumps the gen.
#[test]
fn publish_options_and_snapshot() {
    let Some(s) = Srv::start() else { return };
    let f = fixture(&s);
    // A trusted saved pause set naming the paused window.
    let paused_at = now();
    std::fs::write(
        s.dir.join("pause/paused.json"),
        format!(r#"{{"version":1,"paused_at":"{}","targets":[{{"window_id":"{}"}}]}}"#, rfc3339(paused_at), f.id("pausedstop")),
    )
    .unwrap();

    let (rc, out, err) = s.run(&["publish", "-v"]);
    assert_eq!(rc, 0, "publish: {err}");
    assert!(out.contains("snapshot.json gen 1"), "publish -v: {out}");
    for (name, want) in derived_want() {
        let got = s.derived(f.id(name));
        for (k, v) in want {
            assert_eq!(got[k], v, "{name}: @agent_{k} (got {got:?})");
        }
    }
    // The initial window (plain shell) gets nothing either.
    let first = s.out(&["display-message", "-p", "-t", "main:0", "#{window_id}"]);
    assert_eq!(s.derived(first.trim())["show"], "");

    let snap = s.snapshot().expect("snapshot.json written");
    assert_eq!(snap.get("version").and_then(Value::as_f64), Some(1.0));
    assert_eq!(s.gen(), 1);
    let agents = snap.get("agents").and_then(Value::as_array).unwrap();
    assert_eq!(agents.len(), 9, "tracked records only");
    let ids: Vec<&str> = agents.iter().map(|a| a.get("window_id").and_then(Value::as_str).unwrap()).collect();
    assert!(!ids.contains(&f.id("shell")));
    let gate = agents.iter().find(|a| a.get("window_id").and_then(Value::as_str) == Some(f.id("gate"))).unwrap();
    assert_eq!(gate.get("ask").and_then(|a| a.get("kind")).and_then(Value::as_str), Some("perm"));
    assert_eq!(gate.get("v").and_then(|v| v.get("show")).and_then(|v| v.get("value")).and_then(Value::as_str), Some("needs-you"));
    let server = snap.get("server").unwrap();
    assert_eq!(server.get("socket").and_then(Value::as_str).map(PathBuf::from), Some(s.socket()));
    let pause = snap.get("pause").unwrap();
    assert_eq!(pause.get("targets").and_then(Value::as_f64), Some(1.0));
    assert_eq!(pause.get("stopped").and_then(Value::as_f64), Some(1.0));
    assert_eq!(pause.get("phase").and_then(Value::as_str), Some("safe"), "pause {pause:?}");
    let ps = agents.iter().find(|a| a.get("window_id").and_then(Value::as_str) == Some(f.id("pausedstop"))).unwrap();
    assert_eq!(ps.get("pause").and_then(|p| p.get("in_saved_set")).and_then(Value::as_bool), Some(true));

    // (2) unchanged: no tmux write, no new file.
    let before = std::fs::read(s.state().join("snapshot.json")).unwrap();
    let (rc, out, _) = s.run(&["publish", "-v"]);
    assert_eq!(rc, 0);
    assert_eq!(out, "", "an unchanged publish reports nothing");
    assert_eq!(s.gen(), 1);
    assert_eq!(std::fs::read(s.state().join("snapshot.json")).unwrap(), before, "file left alone");

    // A raw change: the option and the gen move.
    s.set(f.id("work"), &kv(&[("@agent_state", "failed")]));
    let (rc, out, _) = s.run(&["publish", "-v"]);
    assert_eq!(rc, 0);
    assert!(out.contains(&format!("{} @agent_show=failed", f.id("work"))), "{out}");
    assert!(out.contains("snapshot.json gen 2"), "{out}");
    assert_eq!(s.derived(f.id("work"))["tint"], "fail");
    assert_eq!(s.gen(), 2);
    // `list --json` reports the file's gen.
    let (rc, out, _) = s.run(&["list", "--json"]);
    assert_eq!(rc, 0);
    assert_eq!(json::parse(&out).unwrap().get("gen").and_then(Value::as_f64), Some(2.0));
}

/// 8.2 (3): list / get / check / batch / returned.
#[test]
fn cli_queries() {
    let Some(s) = Srv::start() else { return };
    let f = fixture(&s);
    let (rc, list, err) = s.run(&["list"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(list.lines().count(), 9, "tracked only:\n{list}");
    assert!(list_row(&list, f.id("shell")).is_none());
    let row = |n: &str| list_row(&list, f.id(n)).unwrap_or_else(|| panic!("{n} missing:\n{list}"));
    expect("work", &row("work"), &[("show", "working"), ("working", "1"), ("pausable", "1"), ("stopped_for_pause", "0"), ("safe_to_close", "0"), ("busy", "run"), ("final_for_spawn", ""), ("kind", "codex"), ("session", "main"), ("label", "work")]);
    expect("2", &row("pausedstop"), &[("show", "paused"), ("pausable", "0"), ("stopped_for_pause", "1"), ("safe_to_close", "0"), ("busy", "paused"), ("final_for_spawn", "paused")]);
    expect("5", &row("turnover"), &[("show", "working"), ("pausable", "1"), ("returned", "")]);
    expect("12", &row("gate"), &[("show", "needs-you"), ("loud", "1"), ("working", "1"), ("pausable", "0"), ("safe_to_close", "0"), ("busy", "ask"), ("returned", "1"), ("final_for_spawn", "needs-input")]);
    expect("21", &row("flagdone"), &[("show", "paused"), ("returned", ""), ("safe_to_close", "0")]);
    expect("8 P", &row("parent"), &[("show", "working"), ("pausable", "0"), ("family_busy", "1")]);
    expect("8 C", &row("child"), &[("show", "working"), ("pausable", "1"), ("family_busy", "0"), ("returned", "")]);
    expect("16", &row("seengate"), &[("show", "needs-you"), ("loud", "0"), ("busy", "ask"), ("returned", "1")]);
    expect("18", &row("cuatail"), &[("show", "done"), ("loud", "1"), ("pausable", "0"), ("safe_to_close", "1"), ("returned", "2"), ("final_for_spawn", "done")]);
    let (rc, all, _) = s.run(&["list", "--all"]);
    assert_eq!(rc, 0);
    assert_eq!(all.lines().count(), 11, "every window:\n{all}");
    expect("35", &list_row(&all, f.id("shell")).unwrap(), &[("show", ""), ("safe_to_close", "1"), ("working", "0")]);

    // get
    let (rc, out, _) = s.run(&["get", f.id("cuatail")]);
    assert_eq!(rc, 0);
    for l in ["show=done", "loud=1", "tint=done", "glyph=", "motion=0", "turn.state=done", "turn.open=0"] {
        assert!(out.lines().any(|x| x == l), "get cuatail lacks {l}:\n{out}");
    }
    let (rc, out, _) = s.run(&["get", f.id("shell")]);
    assert_eq!(rc, 1, "plain shell: exit 1");
    assert!(out.lines().any(|x| x == "show="), "{out}");
    let (rc, out, _) = s.run(&["get", f.id("seengate"), "--field", "turn.open", "--field", "show.why", "--field", "ask.seen", "--field", "busy"]);
    assert_eq!(rc, 0);
    let v: Vec<&str> = out.lines().collect();
    assert_eq!((v[0], v[2], v[3]), ("1", "1", "ask"), "{out}");
    assert!(!v[1].is_empty());
    let (rc, out, _) = s.run(&["get", f.id("gate"), "--json"]);
    assert_eq!(rc, 0);
    let rec = json::parse(&out).unwrap();
    assert_eq!(rec.get("window_id").and_then(Value::as_str), Some(f.id("gate")));
    assert_eq!(rec.get("turn").and_then(|t| t.get("open")).and_then(Value::as_bool), Some(true));
    let (rc, out, _) = s.run(&["get", f.id("child"), "--field", "family.parent"]);
    assert_eq!((rc, out.trim()), (0, f.id("parent")));
    let (rc, out, err) = s.run(&["get", f.id("gate"), "--field", "no.such.field"]);
    assert_eq!(rc, 2, "unknown field");
    assert_eq!(out, "");
    assert!(err.starts_with("agent-status: "), "{err}");
    let (rc, out, err) = s.run(&["get", "@9999"]);
    assert_eq!((rc, out.as_str()), (3, ""), "no such window: exit 3");
    assert!(err.contains("no such window"), "{err}");
    for bad in ["nonsense", "@abc", "%abc", "@", "%", "s:x"] {
        let (rc, _, err) = s.run(&["get", bad]);
        assert_eq!(rc, 2, "malformed target {bad}: exit 2 ({err})");
    }
    assert_eq!(s.run(&["get", "%99999"]).0, 3, "well-formed pane that is not there: exit 3");
    let (rc, out, _) = s.run(&["get", f.id("gate"), "--field", "dialog", "--field", "dialog.why"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("1\npermission prompt"), "{out}");
    let (rc, out, _) = s.run(&["get", "main:0", "--field", "show"]);
    assert_eq!((rc, out.as_str()), (1, "\n"), "SESSION:INDEX target, plain shell");

    // check
    let check = |t: &str, v: &str| s.run(&["check", t, v]);
    let (rc, out, _) = check(f.id("work"), "working");
    assert_eq!(rc, 0);
    let (val, why) = out.trim_end().split_once('\t').unwrap();
    assert_eq!(val, "1");
    assert!(why.contains("turn running"), "{why}");
    assert_eq!(check(f.id("pausedstop"), "working").0, 1);
    assert_eq!(check(f.id("cuatail"), "safe_to_close").0, 0);
    let (rc, out, _) = check(f.id("flagdone"), "safe_to_close");
    assert_eq!(rc, 1);
    assert!(out.contains("paused"), "{out}");
    assert_eq!(check(f.id("parent"), "family_busy").0, 0);
    assert_eq!(check(f.id("child"), "family_busy").0, 1);
    assert_eq!(check(f.id("gate"), "final_for_spawn").0, 0);
    assert_eq!(check(f.id("work"), "final_for_spawn").0, 1, "null = false");
    assert_eq!(check(f.id("pausedstop"), "show=paused,limited").0, 0);
    assert_eq!(check(f.id("pausedstop"), "show=done").0, 1);
    assert_eq!(check(f.id("shell"), "show=").0, 0, "plain shell's show is empty");
    let (rc, out, _) = check("@9999", "working");
    assert_eq!((rc, out.as_str()), (3, ""), "unknown window");
    assert_eq!(check(f.id("work"), "frob").0, 2, "unknown verdict");
    assert_eq!(check(f.id("gate"), "dialog").0, 0, "a gate is a dialog");
    assert_eq!(check(f.id("work"), "dialog").0, 1);
    // The pane target names its window.
    let pane = s.out(&["display-message", "-p", "-t", f.id("work"), "#{pane_id}"]);
    assert_eq!(check(pane.trim(), "pausable").0, 0);

    // batch: one run, one line per input line.
    let input = format!(
        "# comment\n{} working\n\n{} safe_to_close\n{} returned\n@9999 working\n{} frob\n",
        f.id("work"),
        f.id("cuatail"),
        f.id("child"),
        f.id("work")
    );
    let (rc, out, _) = s.run_in(&["batch"], &input);
    assert_eq!(rc, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 5, "{out}");
    assert!(lines[0].starts_with("0\t1\t"), "{out}");
    assert!(lines[1].starts_with("0\t1\t"), "{out}");
    assert!(lines[2].starts_with("1\t\t"), "{out}");
    assert!(lines[3].starts_with("3\t\tno such window"), "no such window: CODE 3: {out}");
    assert!(lines[4].starts_with("2\t\tunknown verdict"), "{out}");

    // returned: tier, then since (seengate's "<epoch> idle" is older than
    // gate's, though gate has the lower window index), missing since last.
    let (rc, out, _) = s.run(&["returned"]);
    assert_eq!(rc, 0);
    let order: Vec<(&str, &str, &str)> = out
        .lines()
        .map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            assert_eq!(c.len(), 9, "{l}");
            (c[0], c[4], c[1])
        })
        .collect();
    let ids: Vec<(&str, &str)> = order.iter().map(|(t, w, _)| (*t, *w)).collect();
    assert_eq!(ids, vec![("1", f.id("seengate")), ("1", f.id("gate")), ("2", f.id("cuatail"))], "{out}");
    assert!(!order[0].2.is_empty() && !order[1].2.is_empty() && order[2].2.is_empty(), "since column: {out}");
}

/// 8.2 (5): a dead server: exit 2, nothing on stdout, no file touched.
#[test]
fn server_gone() {
    let Some(s) = Srv::start() else { return };
    let f = fixture(&s);
    assert_eq!(s.run(&["publish"]).0, 0);
    let path = s.state().join("snapshot.json");
    let (bytes, mtime) = (std::fs::read(&path).unwrap(), std::fs::metadata(&path).unwrap().modified().unwrap());
    s.out(&["kill-server"]);
    for args in [&["list"][..], &["list", "--json"], &["get", f.id("work")], &["returned"], &["publish"]] {
        let (rc, out, err) = s.run(args);
        assert_eq!(rc, 2, "{args:?}");
        assert_eq!(out, "", "{args:?}: nothing on stdout");
        assert!(err.starts_with("agent-status: tmux unreachable: "), "{args:?}: {err}");
    }
    let (rc, out, _) = s.run_in(&["batch"], &format!("{} working\n", f.id("work")));
    assert_eq!((rc, out.as_str()), (2, ""), "batch: fatal");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), mtime);
}

/// 8.2 (7): a fake Claude session file drives case 6 (blocked Stop, [A1])
/// and case 17 (dead process) end to end.
#[test]
fn session_file_drives_claude_records() {
    let Some(s) = Srv::start() else { return };
    let n = now();
    let (blocked, bpane) = s.win(
        "blocked",
        &kv(&[
            ("@agent_kind", "claude"),
            ("@agent_state", "done"),
            ("@agent_turn_start", &(n - 100).to_string()),
            ("@agent_turn_origin", "user t1"),
            ("@agent_turn_end", &format!("{} t1 loud", n - 10)),
        ]),
    );
    let (dead, dpane) = s.win(
        "dead",
        &kv(&[
            ("@agent_kind", "claude"),
            ("@agent_state", "running"),
            ("@agent_turn_start", &(n - 50).to_string()),
            ("@agent_turn_origin", "user t1"),
        ]),
    );
    let gone_pid = {
        let mut c = Command::new("true").spawn().unwrap();
        let pid = c.id();
        c.wait().unwrap();
        pid
    };
    let file = |pid: u32, w: &str, p: &str, at: i64| {
        format!(r#"{{"pid":{pid},"sessionId":"sess-{w}","tmux":"main:{w}.{p}","status":"busy","statusUpdatedAt":{},"updatedAt":{}}}"#, at * 1000, at * 1000)
    };
    std::fs::write(s.dir.join("sessions/1.json"), file(std::process::id(), &blocked, &bpane, n - 5)).unwrap();
    std::fs::write(s.dir.join("sessions/2.json"), file(gone_pid, &dead, &dpane, n - 40)).unwrap();

    let (rc, out, err) = s.run(&["get", &blocked, "--json"]);
    assert_eq!(rc, 0, "{err}");
    let r = json::parse(&out).unwrap();
    let path = |r: &Value, p: &str| p.split('.').try_fold(r.clone(), |v, k| v.get(k).cloned());
    assert_eq!(path(&r, "alive").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(path(&r, "pid").and_then(|v| v.as_f64()), Some(f64::from(std::process::id())));
    assert_eq!(path(&r, "agent_session_id").and_then(|v| v.as_str().map(String::from)), Some(format!("sess-{blocked}")));
    assert_eq!(path(&r, "pane_id").and_then(|v| v.as_str().map(String::from)), Some(bpane.clone()));
    assert_eq!(path(&r, "turn.open").and_then(|v| v.as_bool()), Some(true));
    assert_eq!(path(&r, "harness_record.status").and_then(|v| v.as_str().map(String::from)).as_deref(), Some("busy"));
    let approx: Vec<String> = path(&r, "approx").unwrap().as_array().unwrap().iter().filter_map(|a| a.as_str().map(String::from)).collect();
    assert!(approx.iter().any(|a| a == "A1"), "approx {approx:?}");
    let (rc, list, _) = s.run(&["list"]);
    assert_eq!(rc, 0);
    expect("6", &list_row(&list, &blocked).unwrap(), &[("show", "working"), ("working", "1"), ("pausable", "1"), ("safe_to_close", "0"), ("final_for_spawn", ""), ("pane_id", &bpane)]);
    expect("17", &list_row(&list, &dead).unwrap(), &[("safe_to_close", "1")]);
    let (rc, out, _) = s.run(&["check", &dead, "safe_to_close"]);
    assert_eq!(rc, 0);
    assert!(out.contains("agent process gone"), "{out}");
    assert_eq!(s.run(&["get", &dead, "--field", "alive"]).1, "0\n");

    // --deep on the live one: the ps fork runs; no caffeinate child of the test.
    let (rc, out, _) = s.run(&["check", &blocked, "safe_to_close", "--deep"]);
    assert_eq!(rc, 1, "still working: {out}");

    // Claude goes idle: the blocked Stop is over -> done.
    std::fs::write(
        s.dir.join("sessions/1.json"),
        format!(r#"{{"pid":{},"sessionId":"x","tmux":"main:{blocked}.{bpane}","status":"idle","statusUpdatedAt":{},"updatedAt":{}}}"#, std::process::id(), (n - 1) * 1000, (n - 1) * 1000),
    )
    .unwrap();
    assert_eq!(s.run(&["get", &blocked, "--field", "show"]).1, "done\n");
}

/// 8.2 (6): serve republishes on a notice, is a singleton, and exits when
/// its server is gone.
#[test]
fn serve_republishes_and_exits_with_the_server() {
    let Some(s) = Srv::start() else { return };
    let f = fixture(&s);
    let mut child: Child = s.cmd(&["serve"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    struct Reap<'a>(&'a mut Child);
    impl Drop for Reap<'_> {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let reap = Reap(&mut child);
    let t0 = Instant::now();
    while s.gen() < 1 {
        assert!(t0.elapsed() < Duration::from_secs(10), "serve's first publish");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(s.derived(f.id("gate"))["show"], "needs-you");
    let pid_file = s.state().join("serve.pid");
    assert_eq!(std::fs::read_to_string(&pid_file).unwrap().trim(), reap.0.id().to_string());

    // A second serve: the lock is held -> exit 0 at once.
    let t = Instant::now();
    let (rc, _, _) = s.run(&["serve"]);
    assert_eq!(rc, 0);
    assert!(t.elapsed() < Duration::from_secs(3));

    // A raw change + the producer's notice -> options within 500 ms.
    s.set(f.id("pausedstop"), &kv(&[("@agent_state", "failed")]));
    let posted = Instant::now();
    let st = Command::new("notifyutil").args(["-p", &s.notice]).status();
    if !st.map(|x| x.success()).unwrap_or(false) {
        assert!(agent_state::notice::post(&s.notice), "notify_post");
    }
    loop {
        if s.derived(f.id("pausedstop"))["show"] == "failed" {
            break;
        }
        assert!(posted.elapsed() < Duration::from_millis(500), "serve did not republish within 500 ms");
        std::thread::sleep(Duration::from_millis(10));
    }
    let t = Instant::now();
    while s.gen() < 2 {
        assert!(t.elapsed() < Duration::from_secs(2), "snapshot gen bump");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(s.derived(f.id("pausedstop"))["tint"], "fail");

    // The server goes: 30 unreachable tries spanning >= 60 s, then exit 0
    // with serve.pid removed.
    s.out(&["kill-server"]);
    let killed = Instant::now();
    let status = loop {
        if let Some(st) = reap.0.try_wait().unwrap() {
            break st;
        }
        assert!(killed.elapsed() < Duration::from_secs(90), "serve still running 90 s after the server died");
        std::thread::sleep(Duration::from_millis(200));
    };
    assert_eq!(status.code(), Some(0));
    assert!(killed.elapsed() >= Duration::from_secs(58), "exited too early: {:?}", killed.elapsed());
    assert!(!pid_file.exists(), "serve.pid removed");
}

/// 8.2 (8): serve on a non-default server without AGENT_STATUS_DIR exits 0
/// at once and writes nothing.
#[test]
fn serve_non_default_server_exits() {
    let Some(s) = Srv::start() else { return };
    let t = Instant::now();
    let o = s.cmd(&["serve"]).env_remove("AGENT_STATUS_DIR").stdin(Stdio::null()).output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(t.elapsed() < Duration::from_secs(3));
    assert_eq!(std::fs::read_dir(s.state()).unwrap().count(), 0, "nothing written");
    // publish there writes the options only: no snapshot anywhere.
    let f = fixture(&s);
    let o = s.cmd(&["publish"]).env_remove("AGENT_STATUS_DIR").output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(s.derived(f.id("work"))["show"], "working");
    assert_eq!(std::fs::read_dir(s.state()).unwrap().count(), 0);
}

/// Review fix: a window linked into a hidden session resolves by either
/// SESSION:INDEX address; the record keeps the visible one.
#[test]
fn linked_window_resolves_by_every_address() {
    let Some(s) = Srv::start() else { return };
    let (w, _) = s.win("linked", &kv(&[("@agent_state", "running"), ("@agent_kind", "codex")]));
    let idx = s.out(&["display-message", "-p", "-t", &w, "#{window_index}"]).trim().to_string();
    s.out(&["new-session", "-d", "-s", "agents", "sleep 86400"]);
    s.out(&["set-option", "-t", "agents", "@space_hidden", "1"]);
    s.out(&["link-window", "-d", "-s", &w, "-t", "agents:7"]);
    for t in [format!("main:{idx}"), "agents:7".to_string(), w.clone()] {
        let (rc, out, err) = s.run(&["get", &t, "--field", "window_id", "--field", "session"]);
        assert_eq!((rc, out.as_str()), (0, format!("{w}\nmain\n").as_str()), "{t}: {err}");
    }
    assert_eq!(s.run(&["get", "agents:8", "--field", "window_id"]).0, 3, "no such window: exit 3");
}

/// Review fix: hostile epoch options (17+ digits) neither panic (this is
/// the debug binary: overflow checks on) nor hold an ask open.
#[test]
fn mangled_epochs_do_not_panic() {
    let Some(s) = Srv::start() else { return };
    let (w, p) = s.win(
        "mangled",
        &kv(&[
            ("@agent_state", "done"),
            ("@agent_kind", "claude"),
            ("@agent_turn_end", "99999999999999999 t1 loud"),
            ("@agent_turn_origin", "user t1"),
            ("@agent_since", "9223372036854775807"),
        ]),
    );
    let (g, _) = s.win(
        "msgate",
        &kv(&[("@agent_state", "idle"), ("@agent_kind", "claude"), ("@agent_pending", &(now() * 1000).to_string())]),
    );
    let at = now() * 1000;
    let file = format!(
        r#"{{"pid":{},"sessionId":"x","tmux":"main:{w}.{p}","status":"busy","statusUpdatedAt":{at},"updatedAt":{at}}}"#,
        std::process::id()
    );
    std::fs::write(s.dir.join("sessions").join("m.json"), file).unwrap();
    let (rc, out, err) = s.run(&["list"]);
    assert_eq!(rc, 0, "list: {err}");
    assert!(out.contains(&w) && out.contains(&g), "{out}");
    let (rc, out, err) = s.run(&["get", &g, "--field", "show"]);
    assert_eq!((rc, out.as_str()), (0, "idle\n"), "a ms pending stamp is no gate: {err}");
}

/// A `serve` child, killed and reaped on drop.
struct Serve(Child);

impl Serve {
    fn spawn(s: &Srv) -> Serve {
        Serve(s.cmd(&["serve"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap())
    }
    fn running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Wait up to `secs` for `f`; Some(elapsed) when it held.
fn within(secs: u64, mut f: impl FnMut() -> bool) -> Option<Duration> {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) {
        if f() {
            return Some(t.elapsed());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

fn pid_in(s: &Srv) -> String {
    std::fs::read_to_string(s.state().join("serve.pid")).unwrap_or_default().trim().to_string()
}

/// The backstop (section 5.3): a raw write that posts NO notice is published
/// within about 2 s (a full re-read, not a re-derive of the last rows); and
/// with nothing changing, the backstop's re-reads write nothing (gen and the
/// options stay as they are).
#[test]
fn serve_backstop_publishes_raw_writes_without_a_notice() {
    let Some(s) = Srv::start() else { return };
    // Codex windows only: no record needs the old fast tick.
    let (w, _) = s.win(
        "done",
        &kv(&[("@agent_state", "done"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_end", "300 - loud")]),
    );
    for i in 0..4 {
        s.win(&format!("idle{i}"), &kv(&[("@agent_state", "idle"), ("@agent_kind", "codex")]));
    }
    let mut d = Serve::spawn(&s);
    within(10, || s.gen() >= 1).expect("first publish");
    assert_eq!(s.derived(&w)["show"], "done");
    // Nothing changes: several backstop periods, no new snapshot.
    let gen = s.gen();
    std::thread::sleep(Duration::from_millis(5_000));
    assert_eq!(s.gen(), gen, "a backstop re-read that found no change rewrote the snapshot");
    // The pause flag written raw, no notice: paused within the backstop.
    s.set(&w, &kv(&[("@agent_paused", &(now() - 5).to_string())]));
    let took = within(5, || s.derived(&w)["show"] == "paused").expect("not published within 5 s without a notice");
    assert!(took <= Duration::from_millis(2_600), "took {took:?}, the backstop is 2 s");
    // The same publish rewrites the snapshot just after the options: a read
    // in between sees the new options and the old gen.
    within(1, || s.gen() > gen).expect("the backstop publish did not rewrite the snapshot");
    assert!(d.running());
}

/// serve.pid: deleted or overwritten, the running serve rewrites it at its
/// next wake.
#[test]
fn serve_rewrites_its_pidfile() {
    let Some(s) = Srv::start() else { return };
    let mut d = Serve::spawn(&s);
    let me = d.0.id().to_string();
    within(10, || pid_in(&s) == me).expect("serve.pid written");
    std::fs::remove_file(s.state().join("serve.pid")).unwrap();
    within(4, || pid_in(&s) == me).expect("deleted serve.pid not rewritten");
    std::fs::write(s.state().join("serve.pid"), "1\n").unwrap();
    within(4, || pid_in(&s) == me).expect("overwritten serve.pid not corrected");
    assert!(d.running());
}

/// The state dir removed and recreated: the running serve re-takes the lock
/// at the path (so a later serve exits at once), and when another serve got
/// the new lock first, the old one exits: exactly one serve either way.
#[test]
fn serve_singleton_survives_a_removed_state_dir() {
    let Some(s) = Srv::start() else { return };
    let mut a = Serve::spawn(&s);
    let ida = a.0.id().to_string();
    within(10, || pid_in(&s) == ida).expect("serve.pid written");
    // The dir goes; no other serve: a re-takes the lock and its pidfile.
    std::fs::remove_dir_all(s.state()).unwrap();
    within(4, || pid_in(&s) == ida).expect("serve did not re-take the removed dir");
    assert!(a.running());
    let t = Instant::now();
    let (rc, _, _) = s.run(&["serve"]);
    assert_eq!(rc, 0);
    assert!(t.elapsed() < Duration::from_secs(3), "a second serve must exit at once");
    // The lock file goes and a new serve takes the new one before a wakes:
    // a exits, b stays (or, if a won the race, b exits at once).
    std::fs::remove_file(s.state().join("serve.lock")).unwrap();
    let mut b = Serve::spawn(&s);
    let idb = b.0.id().to_string();
    within(6, || a.running() != b.running()).expect("two serves still running");
    std::thread::sleep(Duration::from_millis(2_500));
    let (alive, id) = if a.running() { (&mut a, ida) } else { (&mut b, idb) };
    assert!(alive.running());
    within(4, || pid_in(&s) == id).expect("serve.pid names the survivor");
}
