//! `agent-status [-L NAME | -S PATH] COMMAND ...` (contract section 4): no
//! logic beyond argument parsing and printing. Commands: `list [--all]`,
//! `list --json`, `get TARGET [--json | --field NAME...]`, `check TARGET
//! VERDICT [--deep]`, `check TARGET show=L1[,L2...]`, `batch [--deep]`,
//! `returned`, `publish [-v]`, `serve`.
//!
//! Exit codes: 0 ok / true; 1 false / no record; 2 error (tmux unreachable:
//! `agent-status: tmux unreachable: ...` on stderr, nothing on stdout, no
//! file touched; a usage error, unknown verdict/field, malformed target);
//! 3 no such window/pane (`get` / `check`: reason on stderr, nothing on
//! stdout; `batch`: the line's CODE column).
//!
//! OWNER: C.

use agent_state::harness::{self, HarnessCache};
use agent_state::json::Value;
use agent_state::publish::{self, World};
use agent_state::record::Record;
use agent_state::tmux::{Socket, Tmux};
use agent_state::verdict::{self, VerdictOut, VERDICT_NAMES};
use std::collections::HashSet;
use std::io::{Read, Write};

const USAGE: &str = "usage: agent-status [-L NAME | -S PATH] [-v] COMMAND
  list [--all] [--json]
  get TARGET [--json | --field NAME ...]
  check TARGET VERDICT|show=L1[,L2...] [--deep]
  batch [--deep]            (stdin: TARGET VERDICT per line)
  returned
  publish [-v]
  serve
TARGET: @N, %N, SESSION:INDEX or . ($TMUX_PANE's window)
VERDICT: working pausable paused_by_parent stopped_for_pause safe_to_close family_busy busy returned final_for_spawn dialog asleep
EXIT: 0 ok/true, 1 false/no record, 2 error (tmux unreachable, usage), 3 no such window";

/// Exit code (and `batch` CODE) for a target that names no window (section 4).
const EXIT_NO_WINDOW: i32 = 3;
/// Exit code for every other error.
const EXIT_ERR: i32 = 2;

/// A query error: (reason, exit code).
type QErr = (String, i32);

fn err2(e: String) -> QErr {
    (e, EXIT_ERR)
}

/// [`publish::resolve_target`] with its exit code: 3 for no such window, 2
/// for a malformed target.
fn target(world: &World, t: &str) -> Result<usize, QErr> {
    publish::resolve_target(world, t).map_err(|e| {
        let c = if publish::is_no_such_window(&e) { EXIT_NO_WINDOW } else { EXIT_ERR };
        (e, c)
    })
}

/// The `list` TSV columns, in order (section 4).
const LIST_COLS: [&str; 16] = [
    "window_id", "pane_id", "session", "window_index", "kind", "show", "loud", "working", "pausable",
    "stopped_for_pause", "safe_to_close", "busy", "family_busy", "returned", "final_for_spawn", "label",
];

#[derive(Debug, Clone, PartialEq)]
enum Cmd {
    List { all: bool, json: bool },
    Get { target: String, json: bool, fields: Vec<String> },
    Check { target: String, verdict: String, deep: bool },
    Batch { deep: bool },
    Returned,
    Publish,
    Serve,
    Help,
}

#[derive(Debug, Clone, PartialEq)]
struct Cli {
    socket: Option<Socket>,
    verbose: bool,
    cmd: Cmd,
}

/// argv (without argv[0]) -> the command. Err = a usage error (exit 2).
fn parse_args(args: &[String]) -> Result<Cli, String> {
    let mut socket = None;
    let mut verbose = false;
    let mut it = args.iter().map(String::as_str).peekable();
    // Global options, before the command.
    let name = loop {
        let Some(a) = it.next() else { return Err("no command".into()) };
        match a {
            "-L" | "-S" => {
                let v = it.next().filter(|v| !v.is_empty()).ok_or_else(|| format!("{a} needs a value"))?;
                socket = Some(if a == "-L" { Socket::Name(v.into()) } else { Socket::Path(v.into()) });
            }
            _ if a.len() > 2 && (a.starts_with("-L") || a.starts_with("-S")) => {
                let v = &a[2..];
                socket = Some(if a.starts_with("-L") { Socket::Name(v.into()) } else { Socket::Path(v.into()) });
            }
            "-v" => verbose = true,
            "-h" | "--help" | "help" => return Ok(Cli { socket, verbose, cmd: Cmd::Help }),
            _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ => break a,
        }
    };
    let rest: Vec<&str> = it.collect();
    let mut pos: Vec<&str> = Vec::new();
    let (mut all, mut json, mut deep) = (false, false, false);
    let mut fields: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let a = rest[i];
        match a {
            "--all" => all = true,
            "--json" => json = true,
            "--deep" => deep = true,
            "-v" => verbose = true,
            "--field" => {
                i += 1;
                let f = rest.get(i).filter(|f| !f.is_empty()).ok_or("--field needs a NAME")?;
                fields.push(f.to_string());
            }
            _ if a.starts_with("--field=") => {
                let f = &a["--field=".len()..];
                if f.is_empty() {
                    return Err("--field needs a NAME".into());
                }
                fields.push(f.to_string());
            }
            _ if a.starts_with('-') && a.len() > 1 => return Err(format!("{name}: unknown option {a}")),
            _ => pos.push(a),
        }
        i += 1;
    }
    let flags_ok = |allowed: &[&str]| -> Result<(), String> {
        let used = [("--all", all), ("--json", json), ("--deep", deep), ("--field", !fields.is_empty())];
        match used.iter().find(|(f, on)| *on && !allowed.contains(f)) {
            Some((f, _)) => Err(format!("{name}: {f} does not apply")),
            None => Ok(()),
        }
    };
    let npos = |n: usize, what: &str| -> Result<(), String> {
        if pos.len() == n {
            Ok(())
        } else {
            Err(format!("{name}: want {what}"))
        }
    };
    let cmd = match name {
        "list" => {
            flags_ok(&["--all", "--json"])?;
            npos(0, "no arguments")?;
            Cmd::List { all, json }
        }
        "get" => {
            flags_ok(&["--json", "--field"])?;
            npos(1, "TARGET")?;
            if json && !fields.is_empty() {
                return Err("get: --json and --field do not mix".into());
            }
            Cmd::Get { target: pos[0].into(), json, fields }
        }
        "check" => {
            flags_ok(&["--deep"])?;
            npos(2, "TARGET VERDICT")?;
            Cmd::Check { target: pos[0].into(), verdict: pos[1].into(), deep }
        }
        "batch" => {
            flags_ok(&["--deep"])?;
            npos(0, "no arguments (lines on stdin)")?;
            Cmd::Batch { deep }
        }
        "returned" => {
            flags_ok(&[])?;
            npos(0, "no arguments")?;
            Cmd::Returned
        }
        "publish" => {
            flags_ok(&[])?;
            npos(0, "no arguments")?;
            Cmd::Publish
        }
        "serve" => {
            flags_ok(&[])?;
            npos(0, "no arguments")?;
            Cmd::Serve
        }
        _ => return Err(format!("unknown command {name}")),
    };
    Ok(Cli { socket, verbose, cmd })
}

/// A TSV cell / one output line: tabs and line breaks become spaces.
fn cell(s: &str) -> String {
    if s.contains(['\t', '\n', '\r']) {
        s.replace(['\t', '\n', '\r'], " ")
    } else {
        s.to_string()
    }
}

fn bit(b: bool) -> String {
    if b { "1" } else { "0" }.to_string()
}

/// A JSON value as one output field: booleans `1`/`0`, null empty, whole
/// numbers without a fraction, strings as is, lists/objects as JSON.
fn value_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => bit(*b),
        Value::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => format!("{}", *n as i64),
        Value::Num(n) => n.to_string(),
        Value::Str(s) => cell(s),
        Value::Arr(_) | Value::Obj(_) => v.to_json(),
    }
}

/// The `list` columns of one record, as `(name, value)`.
fn columns(rec: &Record) -> Vec<(&'static str, String)> {
    let v = &rec.v;
    let vals = [
        cell(&rec.window_id),
        cell(rec.pane_id.as_deref().unwrap_or("")),
        cell(&rec.session),
        rec.window_index.to_string(),
        cell(&rec.kind),
        v.show.value.as_str().to_string(),
        bit(v.show.loud),
        bit(v.working.value),
        bit(v.pausable.value),
        bit(v.stopped_for_pause.value),
        bit(v.safe_to_close.value),
        v.busy.value.as_str().to_string(),
        bit(v.family_busy.value),
        v.returned.value.map(|t| t.to_string()).unwrap_or_default(),
        v.final_for_spawn.value.map(|f| f.as_str().to_string()).unwrap_or_default(),
        cell(&rec.label),
    ];
    LIST_COLS.into_iter().zip(vals).collect()
}

/// `get TARGET`: the list columns plus `tint glyph motion turn.state
/// turn.open asleep` (`asleep`: `1` or empty, the verdict's text form).
fn get_lines(rec: &Record) -> String {
    let mut cols = columns(rec);
    cols.extend([
        ("tint", rec.v.tint.as_str().to_string()),
        ("glyph", rec.v.glyph.as_str().to_string()),
        ("motion", bit(rec.v.motion)),
        ("turn.state", rec.turn.state.as_str().to_string()),
        ("turn.open", bit(rec.turn.open)),
        ("asleep", if rec.v.asleep.value { "1" } else { "" }.to_string()),
    ]);
    cols.iter().map(|(k, v)| format!("{k}={v}\n")).collect()
}

/// `get --field NAME`: a verdict name (its value), `NAME.why`, a dotted
/// Record path, or a path under `v` (`show.loud`, `tint`). None = unknown.
fn field_value(rec: &Record, name: &str) -> Option<String> {
    if let Some(o) = rec.v.by_name(name) {
        return Some(cell(&o.value));
    }
    if let Some(base) = name.strip_suffix(".why") {
        if let Some(o) = rec.v.by_name(base) {
            return Some(cell(&o.why));
        }
    }
    rec.field(name).or_else(|| rec.field(&format!("v.{name}"))).map(|v| value_text(&v))
}

/// `--deep`'s one `ps` fork, run at most once per invocation.
#[derive(Default)]
struct Deep {
    parents: Option<Result<HashSet<i32>, String>>,
}

impl Deep {
    fn get(&mut self) -> Result<&HashSet<i32>, String> {
        self.parents.get_or_insert_with(harness::caffeinate_parents).as_ref().map_err(Clone::clone)
    }
}

/// One `check` / `batch` line: VERDICT on `rec`. Err = unknown verdict or a
/// failed `--deep` input.
fn check_one(rec: &Record, name: &str, deep: bool, d: &mut Deep) -> Result<VerdictOut, String> {
    if let Some(list) = name.strip_prefix("show=") {
        return Ok(rec.v.check_show(list));
    }
    if !VERDICT_NAMES.contains(&name) && name != "show" {
        return Err(format!("unknown verdict {}", cell(name)));
    }
    if deep && name == "safe_to_close" {
        let parents = d.get().map_err(|e| format!("--deep: {e}"))?;
        let v = verdict::safe_to_close_deep(rec, parents);
        return Ok(VerdictOut { value: bit(v.value), truthy: v.value, why: verdict::clean_why(&v.why) });
    }
    rec.v.by_name(name).ok_or_else(|| format!("unknown verdict {}", cell(name)))
}

fn code(o: &VerdictOut) -> i32 {
    if o.truthy {
        0
    } else {
        1
    }
}

/// `batch` stdin -> the `(TARGET, VERDICT)` lines; `#` and blank lines
/// skipped. A line without exactly two words is kept as Err (its own
/// `2<TAB><TAB>reason` output line).
fn batch_lines(input: &str) -> Vec<Result<(String, String), String>> {
    input
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            match w.as_slice() {
                [t, v] => Ok((t.to_string(), v.to_string())),
                _ => Err(format!("bad line: {} (want TARGET VERDICT)", cell(l))),
            }
        })
        .collect()
}

fn fail(msg: &str) -> i32 {
    eprintln!("agent-status: {}", cell(msg));
    2
}

fn emit(out: &str) {
    let mut so = std::io::stdout().lock();
    let _ = so.write_all(out.as_bytes());
    let _ = so.flush();
}

/// The `list --json` gen: the file's current gen, or 0.
fn current_gen(tmux: &Tmux) -> u64 {
    publish::state_dir(tmux).and_then(|d| publish::read_snapshot(&d)).map(|v| publish::snapshot_gen(&v)).unwrap_or(0)
}

/// A command that reads one snapshot -> (stdout text, exit code), or Err =
/// fatal (its exit code: 3 no such window, else 2; nothing on stdout).
fn query(tmux: &Tmux, world: &World, cmd: &Cmd, stdin: &str) -> Result<(String, i32), QErr> {
    let recs = &world.records;
    let mut out = String::new();
    match cmd {
        Cmd::List { all, json: true } => {
            let v = publish::snapshot_value_with(tmux, world, current_gen(tmux), agent_state::clock::now(), *all);
            out.push_str(&v.to_json());
            out.push('\n');
            Ok((out, 0))
        }
        Cmd::List { all, json: false } => {
            for r in recs.iter().filter(|r| *all || r.tracked) {
                let cols: Vec<String> = columns(r).into_iter().map(|(_, v)| v).collect();
                out.push_str(&cols.join("\t"));
                out.push('\n');
            }
            Ok((out, 0))
        }
        Cmd::Get { target, json, fields } => {
            let rec = &recs[self::target(world, target)?];
            let rc = if rec.tracked { 0 } else { 1 };
            if *json {
                out.push_str(&rec.to_json().to_json_pretty());
                out.push('\n');
            } else if !fields.is_empty() {
                for f in fields {
                    let v = field_value(rec, f).ok_or_else(|| err2(format!("unknown field {}", cell(f))))?;
                    out.push_str(&v);
                    out.push('\n');
                }
            } else {
                out.push_str(&get_lines(rec));
            }
            Ok((out, rc))
        }
        Cmd::Check { target, verdict, deep } => {
            let rec = &recs[self::target(world, target)?];
            let o = check_one(rec, verdict, *deep, &mut Deep::default()).map_err(err2)?;
            out.push_str(&format!("{}\t{}\n", cell(&o.value), cell(&o.why)));
            Ok((out, code(&o)))
        }
        Cmd::Batch { deep } => {
            let mut d = Deep::default();
            for line in batch_lines(stdin) {
                let res = line.map_err(err2).and_then(|(t, v)| {
                    let i = self::target(world, &t)?;
                    check_one(&recs[i], &v, *deep, &mut d).map_err(err2)
                });
                match res {
                    Ok(o) => out.push_str(&format!("{}\t{}\t{}\n", code(&o), cell(&o.value), cell(&o.why))),
                    Err((e, c)) => out.push_str(&format!("{c}\t\t{}\n", cell(&e))),
                }
            }
            Ok((out, 0))
        }
        Cmd::Returned => {
            for i in publish::returned_order(world) {
                let r = &recs[i];
                let cols = [
                    r.v.returned.value.map(|t| t.to_string()).unwrap_or_default(),
                    r.since.map(|s| s.to_string()).unwrap_or_default(),
                    cell(&r.session),
                    r.window_index.to_string(),
                    cell(&r.window_id),
                    r.v.show.value.as_str().to_string(),
                    bit(r.v.show.loud),
                    cell(&r.family.root),
                    cell(&r.label),
                ];
                out.push_str(&cols.join("\t"));
                out.push('\n');
            }
            Ok((out, 0))
        }
        Cmd::Publish | Cmd::Serve | Cmd::Help => unreachable!("not a query"),
    }
}

fn run(argv: &[String]) -> i32 {
    let cli = match parse_args(argv.get(1..).unwrap_or(&[])) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("agent-status: {e}\n{USAGE}");
            return 2;
        }
    };
    let tmux = Tmux::select(cli.socket.clone());
    match &cli.cmd {
        Cmd::Help => {
            emit(&format!("{USAGE}\n"));
            0
        }
        Cmd::Serve => publish::serve(&tmux, argv),
        Cmd::Publish => match publish::publish(&tmux, &mut HarnessCache::from_env()) {
            Ok(lines) => {
                if cli.verbose && !lines.is_empty() {
                    emit(&lines.iter().map(|l| format!("{}\n", cell(l))).collect::<String>());
                }
                0
            }
            Err(e) => fail(&e),
        },
        cmd => {
            let mut stdin = String::new();
            if matches!(cmd, Cmd::Batch { .. }) {
                if let Err(e) = std::io::stdin().read_to_string(&mut stdin) {
                    return fail(&format!("cannot read stdin: {e}"));
                }
            }
            let world = match publish::observe(&tmux, &mut HarnessCache::from_env()) {
                Ok(w) => w,
                Err(e) => return fail(&e),
            };
            match query(&tmux, &world, cmd, &stdin) {
                Ok((out, rc)) => {
                    emit(&out);
                    rc
                }
                Err((e, c)) => {
                    fail(&e);
                    c
                }
            }
        }
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().collect();
    std::process::exit(run(&argv));
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_state::verdict::{Busy, Final, ShowValue};

    fn p(s: &str) -> Result<Cli, String> {
        let v: Vec<String> = s.split_whitespace().map(String::from).collect();
        parse_args(&v)
    }

    #[test]
    fn parses_commands() {
        assert_eq!(p("list").unwrap().cmd, Cmd::List { all: false, json: false });
        assert_eq!(p("list --all --json").unwrap().cmd, Cmd::List { all: true, json: true });
        let c = p("-L test get @3 --field turn.open --field=show.why").unwrap();
        assert_eq!(c.socket, Some(Socket::Name("test".into())));
        assert_eq!(c.cmd, Cmd::Get { target: "@3".into(), json: false, fields: vec!["turn.open".into(), "show.why".into()] });
        assert_eq!(p("-S/a/b get . --json").unwrap().socket, Some(Socket::Path("/a/b".into())));
        assert_eq!(
            p("check %4 safe_to_close --deep").unwrap().cmd,
            Cmd::Check { target: "%4".into(), verdict: "safe_to_close".into(), deep: true }
        );
        assert_eq!(p("check main:2 show=done,idle").unwrap().cmd, Cmd::Check { target: "main:2".into(), verdict: "show=done,idle".into(), deep: false });
        assert_eq!(p("batch --deep").unwrap().cmd, Cmd::Batch { deep: true });
        assert_eq!(p("returned").unwrap().cmd, Cmd::Returned);
        let c = p("publish -v").unwrap();
        assert!(c.verbose && c.cmd == Cmd::Publish);
        assert!(p("-v publish").unwrap().verbose);
        assert_eq!(p("serve").unwrap().cmd, Cmd::Serve);
        assert_eq!(p("--help").unwrap().cmd, Cmd::Help);
    }

    #[test]
    fn rejects_bad_usage() {
        for bad in [
            "", "-L", "frob", "list extra", "list --deep", "get", "get @1 @2", "get @1 --json --field x", "get @1 --field",
            "check @1", "check @1 working --json", "batch x", "publish --all", "-x list", "list --nope",
        ] {
            assert!(p(bad).is_err(), "{bad:?} should be a usage error");
        }
    }

    #[test]
    fn list_columns_and_get_lines() {
        let mut r = Record { window_id: "@4".into(), session: "main".into(), window_index: 3, kind: "claude".into(), ..Record::default() };
        r.pane_id = Some("%9".into());
        r.label = "fix\tthe\nbug".into();
        r.v.show.value = ShowValue::NeedsYou;
        r.v.show.loud = true;
        r.v.working.value = true;
        r.v.busy.value = Busy::Ask;
        r.v.returned.value = Some(1);
        r.v.final_for_spawn.value = Some(Final::NeedsInput);
        let cols: Vec<String> = columns(&r).into_iter().map(|(_, v)| v).collect();
        assert_eq!(cols.join("\t"), "@4\t%9\tmain\t3\tclaude\tneeds-you\t1\t1\t0\t0\t0\task\t0\t1\tneeds-input\tfix the bug");
        let g = get_lines(&r);
        assert!(g.starts_with("window_id=@4\npane_id=%9\n"));
        assert!(g.contains("\nshow=needs-you\n"));
        assert!(g.ends_with("tint=\nglyph=\nmotion=0\nturn.state=idle\nturn.open=0\nasleep=\n"));
        assert_eq!(g.lines().count(), 22);
        r.v.asleep.value = true;
        assert!(get_lines(&r).ends_with("\nasleep=1\n"));
        assert_eq!(field_value(&r, "asleep").as_deref(), Some("1"));
        let shell = Record::default();
        assert!(get_lines(&shell).contains("\nshow=\n"));
    }

    #[test]
    fn values_print_flat() {
        assert_eq!(value_text(&Value::Null), "");
        assert_eq!(value_text(&Value::Bool(true)), "1");
        assert_eq!(value_text(&Value::Num(42.0)), "42");
        assert_eq!(value_text(&Value::Num(1.5)), "1.5");
        assert_eq!(value_text(&Value::Str("a\tb".into())), "a b");
        assert_eq!(value_text(&Value::Arr(vec![Value::from("@1")])), r#"["@1"]"#);
        assert_eq!(cell("plain"), "plain");
    }

    #[test]
    fn batch_input() {
        let l = batch_lines("# head\n\n@1 working\n  %2   show=done  \nbad\n@1 a b\n");
        assert_eq!(l.len(), 4);
        assert_eq!(l[0], Ok(("@1".into(), "working".into())));
        assert_eq!(l[1], Ok(("%2".into(), "show=done".into())));
        assert!(l[2].is_err() && l[3].is_err());
    }

    #[test]
    fn unknown_verdict_is_an_error_before_any_lookup() {
        let r = Record::default();
        let e = check_one(&r, "frob", false, &mut Deep::default()).unwrap_err();
        assert!(e.starts_with("unknown verdict"));
    }
}
