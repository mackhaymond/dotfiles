//! Observe, publish, serve (contract sections 4, 5, 6): the one snapshot +
//! files -> derived Records ([`World`]); the derived-option diff and its ONE
//! tmux write; `snapshot.json` (gen, atomic rename, notice); the `serve`
//! daemon loop. main.rs only parses arguments and prints.
//!
//! OWNER: C.

use crate::clock;
use crate::files::{self, PauseFiles, PausedFile, ProgressFile};
use crate::harness::HarnessCache;
use crate::input::{self, DerivedOpts, WindowRow};
use crate::json::{self, Value};
use crate::notice;
use crate::obj;
use crate::record::Record;
use crate::tmux::{one_line, Tmux};
use crate::verdict::{self, Busy};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// Section 6 `"version"`.
pub const SNAPSHOT_VERSION: u64 = 1;
/// Section 6: the dir override (tests; also lets `serve` run on a
/// non-default server).
pub const STATUS_DIR_ENV: &str = "AGENT_STATUS_DIR";
/// Section 6 `pause.phase`: a press is in flight while `progress.json` has
/// `done:false` and its mtime age < 600 s (PY:2202).
pub const PRESS_TTL: f64 = 600.0;
/// Section 5.3 timeouts: 2 s while any record depends on a clock or a
/// harness file, else 30 s.
pub const FAST_TICK_MS: u64 = 2_000;
pub const SLOW_TICK_MS: u64 = 30_000;
/// Section 5.3: "tmux unreachable 30 times in a row and for >= 60 s".
pub const GONE_TRIES: u32 = 30;
pub const GONE_SECS: u64 = 60;
/// Section 3 `returned`: agent-jump's `EXCLUDE`, byte for byte; a session
/// is excluded when `" <session> "` is a substring.
pub const EXCLUDE: &str = " agents tasks stash scratch btop-popup ";
/// Section 3 `returned`: the sort key of a missing `since`.
pub const MISSING_SINCE: i64 = 9_999_999_999;

/// The prefix of every "tmux unreachable" error (section 4).
const UNREACHABLE: &str = "tmux unreachable: ";

fn env_nonempty(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|s| !s.is_empty())
}

/// Section 6: `<dir>` = `$AGENT_STATUS_DIR`, else
/// `${XDG_STATE_HOME:-$HOME/.local/state}/agent-status` (default server
/// only: None on another server without the override).
pub fn state_dir(tmux: &Tmux) -> Option<PathBuf> {
    if let Some(d) = env_nonempty(STATUS_DIR_ENV) {
        return Some(PathBuf::from(d));
    }
    if !tmux.is_default_server() {
        return None;
    }
    let base = env_nonempty("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env_nonempty("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("agent-status"))
}

/// One observation: the snapshot's rows, the pause files, and the derived
/// Records (one per row, `tracked` or not, ordered by session then
/// window_index).
#[derive(Debug, Clone, Default)]
pub struct World {
    pub rows: Vec<WindowRow>,
    pub records: Vec<Record>,
    pub files: PauseFiles,
    /// The server's `#{start_time}` (from any row).
    pub start_time: Option<i64>,
    /// Epoch seconds the derivation used.
    pub now: i64,
}

/// One tmux snapshot (2.1) + files (2.2) -> derived World. Err = "tmux
/// unreachable: ..." text (section 4: exit 2, nothing on stdout).
pub fn observe(tmux: &Tmux, cache: &mut HarnessCache) -> Result<World, String> {
    let raw = tmux.snapshot().map_err(|e| format!("{UNREACHABLE}{e}"))?;
    Ok(derive_world(input::rows(&raw), cache))
}

/// Section 5.3 timeout path: re-derive from `last.rows` with re-read
/// harness / pause files and a new now (0 forks).
pub fn rederive(last: &World, cache: &mut HarnessCache) -> World {
    derive_world(last.rows.clone(), cache)
}

fn derive_world(rows: Vec<WindowRow>, cache: &mut HarnessCache) -> World {
    cache.scan();
    let harness = cache.records();
    let files = files::read(&files::pause_dir());
    let now = clock::now_secs();
    let start_time = rows.iter().find_map(|r| r.start_time);
    let records = verdict::derive(&rows, &harness, &files, now);
    World { rows, records, files, start_time, now }
}

/// Section 4 TARGET -> the index of its record in `world.records`: `@N`
/// window, `%N` pane (its window), `SESSION:INDEX`, or `.` (the window of
/// `$TMUX_PANE`). Err = the reason: no such window/pane (it starts with
/// [`NO_SUCH_WINDOW`]: [`is_no_such_window`], exit 3), or a malformed
/// target / `.` without `$TMUX_PANE` (exit 2).
pub fn resolve_target(world: &World, target: &str) -> Result<usize, String> {
    let t = target.trim();
    let missing = || format!("{NO_SUCH_WINDOW}: {}", one_line(t));
    if t == "." {
        let pane = env_nonempty("TMUX_PANE").ok_or_else(|| "target .: $TMUX_PANE is not set".to_string())?;
        return pane_window(world, &pane).ok_or_else(|| format!("{NO_SUCH_WINDOW}: . ({})", one_line(&pane)));
    }
    // `@N` / `%N` need N all digits: `@abc` / `%` are malformed (exit 2);
    // only a well-formed id that is not there is "no such window" (exit 3).
    let bad = || format!("bad target: {} (want @N, %N, SESSION:INDEX or .)", one_line(t));
    let digits = |rest: &str| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    if let Some(rest) = t.strip_prefix('@') {
        if !digits(rest) {
            return Err(bad());
        }
        return world.records.iter().position(|r| r.window_id == t).ok_or_else(missing);
    }
    if let Some(rest) = t.strip_prefix('%') {
        if !digits(rest) {
            return Err(bad());
        }
        return pane_window(world, t).ok_or_else(missing);
    }
    if let Some((session, index)) = t.rsplit_once(':') {
        if let Ok(index) = index.parse::<i64>() {
            // The record's own place first, then any session the window is
            // linked into (a linked window's record keeps only the winner).
            return world
                .records
                .iter()
                .position(|r| r.session == session && r.window_index == index)
                .or_else(|| {
                    let row = world.rows.iter().find(|r| r.at_place(session, index))?;
                    world.records.iter().position(|r| r.window_id == row.window_id)
                })
                .ok_or_else(missing);
        }
    }
    Err(bad())
}

/// The prefix of [`resolve_target`]'s reason for a target that names no
/// window in the snapshot (consumers such as agent-pause.py match it).
pub const NO_SUCH_WINDOW: &str = "no such window";

/// A [`resolve_target`] error is "no such window" (exit 3), not a broken
/// target (exit 2).
pub fn is_no_such_window(reason: &str) -> bool {
    reason.starts_with(NO_SUCH_WINDOW)
}

/// The record index of the window holding pane `%N`.
fn pane_window(world: &World, pane: &str) -> Option<usize> {
    let row = world.rows.iter().find(|r| r.panes.iter().any(|p| p.id == pane))?;
    world.records.iter().position(|r| r.window_id == row.window_id)
}

/// agent-jump's EXCLUDE test: `index(ex, " " sess " ")`.
pub fn excluded(session: &str) -> bool {
    EXCLUDE.contains(&format!(" {session} "))
}

/// Section 3 `returned` / section 4 `returned`: indices of the records with a
/// non-null `v.returned`, sorted by tier, then `since` (missing =
/// 9999999999), then session and window_index; sessions matching
/// agent-jump's `EXCLUDE` (" agents tasks stash scratch btop-popup ",
/// substring test, byte for byte) dropped.
pub fn returned_order(world: &World) -> Vec<usize> {
    let recs = &world.records;
    let mut idx: Vec<usize> =
        (0..recs.len()).filter(|&i| recs[i].v.returned.value.is_some() && !excluded(&recs[i].session)).collect();
    let key = |r: &Record| (r.v.returned.value, r.since.unwrap_or(MISSING_SINCE), r.session.clone(), r.window_index);
    idx.sort_by(|&a, &b| key(&recs[a]).cmp(&key(&recs[b])));
    idx
}

/// Section 5.1: the six options a record should carry (all "" for an
/// untracked window: unset).
pub fn desired(rec: &Record) -> DerivedOpts {
    if !rec.tracked {
        return DerivedOpts::default();
    }
    let v = &rec.v;
    let flag = |b: bool| if b { "1".to_string() } else { String::new() };
    DerivedOpts {
        show: v.show.value.as_str().to_string(),
        loud: flag(v.show.loud),
        tint: v.tint.as_str().to_string(),
        motion: flag(v.motion),
        glyph: v.glyph.as_str().to_string(),
        busy: v.busy.value.as_str().to_string(),
    }
}

/// One derived option that differs from what the snapshot read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub window_id: String,
    pub option: &'static str,
    /// "" = unset it.
    pub value: String,
}

impl Change {
    /// The `-v` line.
    pub fn describe(&self) -> String {
        if self.value.is_empty() {
            format!("{} {} unset", self.window_id, self.option)
        } else {
            format!("{} {}={}", self.window_id, self.option, self.value)
        }
    }
}

/// Every option whose [`desired`] value differs from `row.published`, in
/// record order (session, window_index), options in DERIVED_OPTIONS order.
pub fn changes(world: &World) -> Vec<Change> {
    let rows: HashMap<&str, &WindowRow> = world.rows.iter().map(|r| (r.window_id.as_str(), r)).collect();
    let mut out = Vec::new();
    for rec in &world.records {
        let Some(row) = rows.get(rec.window_id.as_str()) else { continue };
        let want = desired(rec);
        for ((option, w), (_, have)) in want.pairs().into_iter().zip(row.published.pairs()) {
            if w != have {
                out.push(Change { window_id: rec.window_id.clone(), option, value: w.to_string() });
            }
        }
    }
    out
}

/// [`changes`] -> ONE tmux argv: `set-option -w -t @N <opt> <val>` /
/// `set-option -uw -t @N <opt>`, each followed by a `;` argument, ending in
/// `refresh-client -S` (last, so a server with no client fails harmlessly
/// after every set). Empty for no changes.
pub fn commands_for(changes: &[Change]) -> Vec<String> {
    if changes.is_empty() {
        return Vec::new();
    }
    let mut a: Vec<String> = Vec::with_capacity(changes.len() * 7 + 2);
    for c in changes {
        if c.value.is_empty() {
            a.extend(["set-option", "-uw", "-t", &c.window_id, c.option].map(String::from));
        } else {
            a.extend(["set-option", "-w", "-t", &c.window_id, c.option, &c.value].map(String::from));
        }
        a.push(";".into());
    }
    a.extend(["refresh-client", "-S"].map(String::from));
    a
}

/// Section 5.2 step 3: diff [`desired`] against `row.published` for every
/// window -> ONE tmux argv: `set-option -w -t @N <opt> <val>` /
/// `set-option -uw -t @N <opt>` joined by `;`, ending in
/// `refresh-client -S`. Empty when nothing changed (no call).
pub fn option_commands(world: &World) -> Vec<String> {
    commands_for(&changes(world))
}

/// After a successful write: the rows now carry what was desired (the
/// daemon diffs its next re-derive against these).
fn mark_published(world: &mut World) {
    let want: HashMap<String, DerivedOpts> = world.records.iter().map(|r| (r.window_id.clone(), desired(r))).collect();
    for row in &mut world.rows {
        if let Some(w) = want.get(&row.window_id) {
            row.published = w.clone();
        }
    }
}

/// tmux's error for `refresh-client -S` on a server with no client. tmux
/// stops a command list at its first error, and refresh-client is last, so
/// this error means every set before it was applied.
fn only_no_client(stderr: &str) -> bool {
    stderr.contains("no current client") || stderr.contains("no clients")
}

/// Run one write argv. Ok when every command ran (or only the trailing
/// refresh-client found no client).
fn write_call(tmux: &Tmux, argv: &[String]) -> Result<(), String> {
    match tmux.run(argv) {
        Ok(o) if o.ok() => Ok(()),
        Ok(o) => {
            let e = one_line(&o.stderr);
            if only_no_client(&e) {
                Ok(())
            } else if e.is_empty() {
                Err("tmux failed".into())
            } else {
                Err(e)
            }
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Section 5.2 step 3 with its one retry: write the diff; on failure (a
/// window closed since the read) re-snapshot, re-derive, retry once.
/// `world` ends as the observation the last write was diffed against.
fn write_options(tmux: &Tmux, cache: &mut HarnessCache, world: &mut World, lines: &mut Vec<String>) -> Result<(), String> {
    let first = changes(world);
    if first.is_empty() {
        return Ok(());
    }
    match write_call(tmux, &commands_for(&first)) {
        Ok(()) => {
            lines.extend(first.iter().map(Change::describe));
            mark_published(world);
            return Ok(());
        }
        Err(e) => lines.push(format!("tmux write failed ({e}): re-snapshot, retry once")),
    }
    *world = observe(tmux, cache)?;
    let second = changes(world);
    if second.is_empty() {
        return Ok(());
    }
    match write_call(tmux, &commands_for(&second)) {
        Ok(()) => {
            lines.extend(second.iter().map(Change::describe));
            mark_published(world);
        }
        Err(e) => lines.push(format!("tmux write failed again ({e}): left for the next publish")),
    }
    Ok(())
}

/// Section 6 `pause.phase`, pure: `sending`/`resuming` while a press is in
/// flight; else with trusted saved targets `ready` if the machine woke (or
/// booted) after `paused_at`, `stopping` if some target is not stopped, else
/// `safe`; else `none`.
pub fn pause_phase(
    in_flight: Option<&ProgressFile>,
    trusted: Option<&PausedFile>,
    targets: usize,
    stopped: usize,
    woke_at: Option<f64>,
) -> &'static str {
    if let Some(p) = in_flight {
        return if p.mode == "resume" { "resuming" } else { "sending" };
    }
    match trusted {
        Some(p) => {
            let woke = matches!((woke_at, p.paused_at), (Some(w), Some(at)) if w > at);
            if woke {
                "ready"
            } else if stopped < targets {
                "stopping"
            } else {
                "safe"
            }
        }
        None => "none",
    }
}

/// The press in flight: `progress.json` with `done:false`, and an mtime age
/// < [`PRESS_TTL`].
fn press_in_flight(files: &PauseFiles, now: f64) -> Option<&ProgressFile> {
    files.progress.as_ref().filter(|p| !p.done && p.mtime.is_some_and(|m| now - m < PRESS_TTL))
}

/// Trusted `paused.json` with at least one target.
fn trusted_targets(world: &World) -> Option<&PausedFile> {
    // `paused` absent: nothing to trust (and no call into files.rs).
    world.files.paused.as_ref()?;
    world.files.trusted_paused(world.start_time).filter(|p| !p.targets.is_empty())
}

/// Section 6 `"pause"`: `{phase, paused_at, press: {mode, age} | null,
/// targets, stopped}`. `woke_at` = `clock::woke_at()`.
pub fn pause_value(world: &World, now: f64, woke_at: Option<f64>) -> Value {
    let in_flight = press_in_flight(&world.files, now);
    let trusted = trusted_targets(world);
    let (targets, stopped) = match trusted {
        Some(p) => {
            // A target window no longer in the snapshot has stopped (it is gone).
            let stopped = p
                .targets
                .iter()
                .filter(|t| {
                    world.records.iter().find(|r| r.window_id == t.window_id).is_none_or(|r| r.v.stopped_for_pause.value)
                })
                .count();
            (p.targets.len(), stopped)
        }
        None => (0, 0),
    };
    let phase = pause_phase(in_flight, trusted, targets, stopped, woke_at);
    let press = match in_flight {
        Some(p) => {
            let age = (now - p.mtime.unwrap_or(now)).max(0.0).floor() as i64;
            obj![("mode", p.mode.as_str()), ("age", age)]
        }
        None => Value::Null,
    };
    let paused_at = trusted.and_then(|p| p.paused_at).map(|t| t.floor() as i64);
    obj![("phase", phase), ("paused_at", paused_at), ("press", press), ("targets", targets), ("stopped", stopped)]
}

/// `agents`: the tracked Records' JSON (`all`: every window's).
pub fn agents_value(world: &World, all: bool) -> Value {
    Value::Arr(world.records.iter().filter(|r| all || r.tracked).map(Record::to_json).collect())
}

/// `server`: `{socket, start_time}`.
pub fn server_value(tmux: &Tmux, world: &World) -> Value {
    obj![("socket", tmux.socket_path().to_string_lossy().into_owned()), ("start_time", world.start_time)]
}

fn assemble(gen: u64, now: f64, server: Value, pause: Value, agents: Value) -> Value {
    let published_at = (now * 100.0).round() / 100.0;
    obj![
        ("version", SNAPSHOT_VERSION),
        ("gen", gen),
        ("published_at", published_at),
        ("server", server),
        ("pause", pause),
        ("agents", agents),
    ]
}

/// Section 6 snapshot object: `{version, gen, published_at, server:
/// {socket, start_time}, pause, agents: [tracked Records' JSON]}`.
pub fn snapshot_value(tmux: &Tmux, world: &World, gen: u64, now: f64) -> Value {
    snapshot_value_with(tmux, world, gen, now, false)
}

/// [`snapshot_value`]; `all` = every window's Record (`list --json --all`).
pub fn snapshot_value_with(tmux: &Tmux, world: &World, gen: u64, now: f64, all: bool) -> Value {
    assemble(gen, now, server_value(tmux, world), pause_value(world, now, clock::woke_at()), agents_value(world, all))
}

/// A snapshot's `gen` (0 when missing or not a count).
pub fn snapshot_gen(v: &Value) -> u64 {
    v.get("gen").and_then(Value::as_f64).filter(|g| *g >= 0.0 && g.fract() == 0.0).map(|g| g as u64).unwrap_or(0)
}

/// `pause` for the "did it change" test: `press.age` left out (it grows
/// every second while a press is in flight; the file keeps the age as of
/// `published_at`).
fn pause_key(pause: &Value) -> Value {
    match pause {
        Value::Obj(kv) => Value::Obj(
            kv.iter()
                .map(|(k, v)| match (k.as_str(), v) {
                    ("press", Value::Obj(p)) => (k.clone(), Value::Obj(p.iter().filter(|(pk, _)| pk != "age").cloned().collect())),
                    _ => (k.clone(), v.clone()),
                })
                .collect(),
        ),
        other => other.clone(),
    }
}

/// Section 5.2 step 4's test: does the file on disk (`prev`) differ from
/// these `agents` / `pause` / `server`? A missing or malformed file differs.
pub fn snapshot_differs(prev: Option<&Value>, server: &Value, pause: &Value, agents: &Value) -> bool {
    let Some(p) = prev else { return true };
    p.get("version").and_then(Value::as_f64) != Some(SNAPSHOT_VERSION as f64)
        || p.get("agents") != Some(agents)
        || p.get("server") != Some(server)
        || p.get("pause").map(pause_key) != Some(pause_key(pause))
}

/// `<dir>/snapshot.json` parsed (None: missing or malformed).
pub fn read_snapshot(dir: &Path) -> Option<Value> {
    let text = fs::read_to_string(dir.join("snapshot.json")).ok()?;
    let v = json::parse(&text).ok()?;
    matches!(v, Value::Obj(_)).then_some(v)
}

/// Write `path`'s content to `<dir>/.<name>.<pid>.tmp`, then rename(2) it
/// over `path` (readers never see a partial file).
fn write_atomic(dir: &Path, name: &str, content: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let res = (|| {
        let mut f = File::create(&tmp)?;
        f.write_all(content)?;
        drop(f);
        fs::rename(&tmp, dir.join(name))
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

/// Write `<dir>/.snapshot.json.<pid>.tmp`, then `rename(2)` to
/// `<dir>/snapshot.json`.
pub fn write_snapshot(dir: &Path, value: &Value) -> io::Result<()> {
    let mut text = value.to_json();
    text.push('\n');
    write_atomic(dir, "snapshot.json", text.as_bytes())
}

/// Section 5.2 step 4: write snapshot.json with gen+1 and post the status
/// notice when `agents`, `pause` or `server` changed; else leave it alone.
fn write_snapshot_if_changed(tmux: &Tmux, world: &World, dir: &Path, lines: &mut Vec<String>) -> Result<(), String> {
    let now = clock::now();
    let prev = read_snapshot(dir);
    if prev.is_none() && dir.join("snapshot.json").exists() {
        lines.push("snapshot.json malformed: read as absent".into());
    }
    let server = server_value(tmux, world);
    let pause = pause_value(world, now, clock::woke_at());
    let agents = agents_value(world, false);
    if !snapshot_differs(prev.as_ref(), &server, &pause, &agents) {
        return Ok(());
    }
    let gen = prev.as_ref().map(snapshot_gen).unwrap_or(0) + 1;
    let snap = assemble(gen, now, server, pause, agents);
    write_snapshot(dir, &snap).map_err(|e| format!("cannot write {}: {e}", dir.join("snapshot.json").display()))?;
    lines.push(format!("snapshot.json gen {gen}"));
    if let Some(name) = notice::status_notice_name(tmux.is_default_server()) {
        if !notice::post(&name) {
            lines.push(format!("notice {name}: post failed"));
        }
    }
    Ok(())
}

/// `<dir>/publish.lock`, held (blocking) until the returned File drops.
fn lock_publish(dir: &Path) -> Result<File, String> {
    let path = dir.join("publish.lock");
    let open = || {
        fs::create_dir_all(dir)?;
        let f = OpenOptions::new().create(true).truncate(false).write(true).open(&path)?;
        f.lock()?;
        Ok::<File, io::Error>(f)
    };
    open().map_err(|e| format!("cannot lock {}: {e}", path.display()))
}

/// Section 5.2 `publish`: lock `<dir>/publish.lock` for the run; observe;
/// write the option diff (retry once on failure after a re-snapshot); write
/// snapshot.json with gen+1 and post the status notice only if `agents` or
/// `pause` changed. Ok = what changed (lines for `-v`). Err = tmux
/// unreachable (exit 2).
pub fn publish(tmux: &Tmux, cache: &mut HarnessCache, verbose: bool) -> Result<Vec<String>, String> {
    let _ = verbose; // every line is collected; main prints them only with -v
    publish_world(tmux, cache).map(|(_, lines)| lines)
}

/// [`publish`], also handing back the World the options now match (the
/// daemon re-derives from it on a timeout).
pub fn publish_world(tmux: &Tmux, cache: &mut HarnessCache) -> Result<(World, Vec<String>), String> {
    let dir = state_dir(tmux);
    let _lock = dir.as_deref().map(lock_publish).transpose()?;
    let mut lines = Vec::new();
    let mut world = observe(tmux, cache)?;
    write_options(tmux, cache, &mut world, &mut lines)?;
    if let Some(d) = &dir {
        write_snapshot_if_changed(tmux, &world, d, &mut lines)?;
    }
    Ok((world, lines))
}

/// Section 5.3: a record depends on a clock or a harness file (the 2 s
/// tick): a claude record with `S` running/done/needs-input, a fresh
/// `pend`, a `starting` child; also a pause press in flight (its phase
/// expires by the clock).
pub fn needs_fast_tick(world: &World) -> bool {
    world.records.iter().any(|r| {
        r.tracked
            && ((r.kind == "claude" && matches!(r.legacy_state.as_str(), "running" | "done" | "needs-input"))
                || r.v.busy.value == Busy::Starting)
    }) || world.rows.iter().any(|row| !row.pending.is_empty() && row.pend(world.now).is_some())
        || press_in_flight(&world.files, clock::now()).is_some()
}

/// Section 5.3's exit rule: tmux unreachable [`GONE_TRIES`] times in a row
/// and for >= [`GONE_SECS`].
#[derive(Debug, Default, Clone)]
pub struct Gone {
    pub tries: u32,
    pub since: Option<Instant>,
}

impl Gone {
    pub fn fail(&mut self, at: Instant) {
        self.tries += 1;
        self.since.get_or_insert(at);
    }

    pub fn ok(&mut self) {
        *self = Gone::default();
    }

    pub fn failing(&self) -> bool {
        self.tries > 0
    }

    pub fn should_exit(&self, at: Instant) -> bool {
        self.tries >= GONE_TRIES && self.since.is_some_and(|s| at.duration_since(s) >= Duration::from_secs(GONE_SECS))
    }
}

/// The running binary's identity: (inode, mtime).
fn exe_id(p: &Path) -> Option<(u64, Option<SystemTime>)> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::metadata(p).ok()?;
    Some((m.ino(), m.modified().ok()))
}

/// `serve.pid` holds our pid: remove it.
fn remove_own_pid(path: &Path) {
    let mine = std::process::id().to_string();
    if fs::read_to_string(path).map(|s| s.trim() == mine).unwrap_or(false) {
        let _ = fs::remove_file(path);
    }
}

/// A tmux server accepts connections on `sock` (no fork: one connect(2),
/// closed at once; the server drops a client that never identifies).
fn server_listening(sock: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(sock).is_ok()
}

/// The daemon's backstop (section 5.3): a FULL publish (fresh tmux read,
/// harness and pause files) at least this often, notice or not, so a raw
/// write that posted no notice is published within about this long. Cost:
/// one `tmux list-windows -a` per period; nothing is written when nothing
/// changed (the option diff and the snapshot comparison).
pub const BACKSTOP_MS: u64 = FAST_TICK_MS;

/// The daemon's state between wakes.
struct Daemon<'a> {
    tmux: &'a Tmux,
    dir: PathBuf,
    cache: HarnessCache,
    world: Option<World>,
    gone: Gone,
    /// When the last full publish was attempted (the backstop's clock).
    last_full: Option<Instant>,
}

impl Daemon<'_> {
    /// A full publish (1 tmux read, at most 1 write).
    fn publish(&mut self) {
        self.last_full = Some(Instant::now());
        match publish_world(self.tmux, &mut self.cache) {
            Ok((w, _)) => {
                self.world = Some(w);
                self.gone.ok();
            }
            Err(e) if e.starts_with(UNREACHABLE) => self.gone.fail(Instant::now()),
            // A snapshot write failure: tmux answered; try again next wake.
            Err(_) => self.gone.ok(),
        }
    }

    /// The last full publish is at least [`BACKSTOP_MS`] old (or there was
    /// none).
    fn full_due(&self, at: Instant) -> bool {
        // 50 ms of slack: a poll that returns a hair early still counts.
        self.last_full
            .is_none_or(|t| at.duration_since(t) + Duration::from_millis(50) >= Duration::from_millis(BACKSTOP_MS))
    }

    /// The timeout path. The backstop first: a full publish whenever the
    /// last one is [`BACKSTOP_MS`] old, so a raw write that posted no notice
    /// (or a harness file change on any window) is published within about
    /// 2 s; the option diff and the snapshot comparison keep it write-free
    /// when nothing changed. Otherwise (a wake soon after a notice publish)
    /// re-stat files, re-derive from the last snapshot, and publish only if
    /// an output would change (0 forks otherwise).
    fn tick(&mut self) {
        if self.world.is_none() {
            return self.publish();
        }
        // The server gone: count an unreachable try without a fork. A stat is
        // not enough: tmux leaves its socket file behind on kill-server (and
        // on a SIGKILL), so connect(2) to it; a dead server refuses.
        if !server_listening(&self.tmux.socket_path()) {
            self.gone.fail(Instant::now());
            // Wait a full period before the next try: without this the
            // timeout stays at its 50 ms floor for the whole 60 s.
            self.last_full = Some(Instant::now());
            return;
        }
        if self.gone.failing() || self.full_due(Instant::now()) {
            return self.publish();
        }
        let Some(last) = &self.world else { return };
        let fresh = rederive(last, &mut self.cache);
        let now = clock::now();
        let differs = !changes(&fresh).is_empty() || {
            let prev = read_snapshot(&self.dir);
            snapshot_differs(
                prev.as_ref(),
                &server_value(self.tmux, &fresh),
                &pause_value(&fresh, now, clock::woke_at()),
                &agents_value(&fresh, false),
            )
        };
        if differs {
            self.publish();
        } else {
            self.world = Some(fresh);
        }
    }

    /// Until the next backstop publish (at most [`BACKSTOP_MS`], at least
    /// 50 ms). The old 2 s / 30 s split ([`needs_fast_tick`]) is subsumed:
    /// the backstop's period is the fast tick.
    fn timeout(&self) -> Duration {
        let period = Duration::from_millis(BACKSTOP_MS);
        let left = self.last_full.map_or(Duration::ZERO, |t| period.saturating_sub(t.elapsed()));
        left.max(Duration::from_millis(50))
    }
}

/// `(dev, ino)` of an open file or a path (the serve lock's identity).
fn file_id(m: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (m.dev(), m.ino())
}

/// The serve singleton's lock: `<dir>/serve.lock`, opened (created) and
/// `try_lock`ed. Ok(None) = another serve holds it.
fn take_serve_lock(dir: &Path) -> io::Result<Option<(File, (u64, u64))>> {
    fs::create_dir_all(dir)?;
    let f = OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("serve.lock"))?;
    match f.try_lock() {
        Ok(()) => {
            let id = file_id(&f.metadata()?);
            Ok(Some((f, id)))
        }
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e),
    }
}

/// What a wake's singleton check decided.
#[derive(Debug, PartialEq, Eq)]
enum LockCheck {
    /// `serve.lock` is still the inode we hold.
    Ours,
    /// It was removed (or replaced) and we took the new one: carry on.
    Retaken,
    /// It was replaced and another serve holds the new one: exit.
    Lost,
}

/// Each wake: does `<dir>/serve.lock` still name the inode we hold? If the
/// state dir (or the lock file) was removed, a second serve could start on a
/// fresh lock; so re-take the lock at the path: got it -> keep serving with
/// it (exactly one serve again); held by another serve -> exit and leave it
/// to that one.
fn check_serve_lock(dir: &Path, held: &mut (File, (u64, u64))) -> LockCheck {
    if fs::metadata(dir.join("serve.lock")).is_ok_and(|m| file_id(&m) == held.1) {
        return LockCheck::Ours;
    }
    match take_serve_lock(dir) {
        Ok(Some(new)) => {
            *held = new; // the old File drops: its lock goes with it
            LockCheck::Retaken
        }
        Ok(None) => LockCheck::Lost,
        // Cannot recreate it (dir not writable): keep serving on the old lock.
        Err(_) => LockCheck::Ours,
    }
}

/// Each wake: `serve.pid` must hold our pid (a deleted or overwritten
/// pidfile would make the watcher see a healthy publisher as down). One
/// read; an atomic rewrite only when it is wrong.
fn ensure_own_pid(dir: &Path) {
    let mine = std::process::id().to_string();
    if fs::read_to_string(dir.join("serve.pid")).map(|s| s.trim() == mine).unwrap_or(false) {
        return;
    }
    let _ = write_atomic(dir, "serve.pid", format!("{mine}\n").as_bytes());
}

/// Section 5.3 `agent-status serve`: singleton (`serve.lock`, `serve.pid`),
/// default server only (unless `AGENT_STATUS_DIR`), notify-driven loop,
/// re-exec on a changed binary, exit 0 when the server is gone. `args` =
/// the process's own argv (for the re-exec). Returns the exit code.
pub fn serve(tmux: &Tmux, args: &[String]) -> i32 {
    if env_nonempty(STATUS_DIR_ENV).is_none() && !tmux.is_default_server() {
        return 0;
    }
    let Some(dir) = state_dir(tmux) else { return 0 };
    if let Err(e) = fs::create_dir_all(&dir) {
        eprintln!("agent-status: serve: cannot create {}: {e}", dir.display());
        return 2;
    }
    let mut lock = match take_serve_lock(&dir) {
        Ok(Some(l)) => l,
        Ok(None) => return 0,
        Err(e) => {
            eprintln!("agent-status: serve: cannot lock {}: {e}", dir.join("serve.lock").display());
            return 2;
        }
    };
    let pid_path = dir.join("serve.pid");
    ensure_own_pid(&dir);

    let names: Vec<String> = notice::state_notice_name().into_iter().collect();
    let mut notices = Some(notice::Notices::register(&names));
    let exe = std::env::current_exe().ok();
    let exe_was = exe.as_deref().and_then(exe_id);
    let mut d =
        Daemon { tmux, dir, cache: HarnessCache::from_env(), world: None, gone: Gone::default(), last_full: None };
    d.publish();

    loop {
        if d.gone.should_exit(Instant::now()) {
            remove_own_pid(&pid_path);
            return 0;
        }
        // The singleton, every wake (no fork: a stat, a read).
        if check_serve_lock(&d.dir, &mut lock) == LockCheck::Lost {
            remove_own_pid(&pid_path);
            return 0;
        }
        ensure_own_pid(&d.dir);
        let timeout = d.timeout();
        let fd = notices.as_ref().and_then(|n| n.fd());
        let woke = match fd {
            Some(fd) => notice::readable(fd, timeout).unwrap_or_else(|_| {
                std::thread::sleep(timeout);
                false
            }),
            None => {
                std::thread::sleep(timeout);
                false
            }
        };
        // Each wake: a changed binary re-execs with the same args.
        if let (Some(p), Some(was)) = (exe.as_deref(), exe_was) {
            if exe_id(p).is_some_and(|now| now != was) {
                use std::os::unix::process::CommandExt;
                drop(notices.take()); // cancel the registration (closes its fd)
                let err = std::process::Command::new(p).args(args.iter().skip(1)).exec();
                let _ = err; // exec failed: keep serving with this binary
                notices = Some(notice::Notices::register(&names));
            }
        }
        if woke {
            if let Some(n) = &notices {
                n.drain();
                std::thread::sleep(notice::DEBOUNCE);
                n.drain();
            }
            d.publish();
        } else {
            d.tick();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::PausedTarget;
    use crate::verdict::{Glyph, ShowValue, Tint};

    fn rec(w: &str, session: &str, index: i64, tracked: bool) -> Record {
        let mut r = Record { window_id: w.into(), session: session.into(), window_index: index, tracked, ..Record::default() };
        r.family.root = w.into();
        r
    }

    fn row(w: &str) -> WindowRow {
        WindowRow { window_id: w.into(), linked: 1, ..WindowRow::default() }
    }

    fn world(records: Vec<Record>, rows: Vec<WindowRow>) -> World {
        World { rows, records, ..World::default() }
    }

    #[test]
    fn desired_maps_verdicts_and_untracked_is_unset() {
        let mut r = rec("@1", "a", 1, true);
        r.v.show.value = ShowValue::NeedsYou;
        r.v.show.loud = true;
        r.v.tint = Tint::Ask;
        r.v.glyph = Glyph::Gear;
        r.v.motion = false;
        r.v.busy.value = Busy::Ask;
        let d = desired(&r);
        assert_eq!(
            (d.show.as_str(), d.loud.as_str(), d.tint.as_str(), d.motion.as_str(), d.glyph.as_str(), d.busy.as_str()),
            ("needs-you", "1", "ask", "", "gear", "ask")
        );
        let mut s = rec("@2", "a", 2, false);
        s.v.show.value = ShowValue::Idle; // ignored: untracked
        assert_eq!(desired(&s), DerivedOpts::default());
    }

    #[test]
    fn option_diff_is_one_argv_ending_in_refresh() {
        let mut a = rec("@1", "a", 1, true);
        a.v.show.value = ShowValue::Working;
        a.v.motion = true;
        a.v.busy.value = Busy::Run;
        let mut ra = row("@1");
        ra.published.show = "working".into(); // already right
        ra.published.tint = "done".into(); // stale: unset
        let b = rec("@2", "a", 2, false);
        let mut rb = row("@2");
        rb.published.show = "idle".into(); // a shell now: unset
        let w = world(vec![a, b], vec![ra, rb]);
        let c = changes(&w);
        assert_eq!(
            c.iter().map(Change::describe).collect::<Vec<_>>(),
            ["@1 @agent_tint unset", "@1 @agent_motion=1", "@1 @agent_busy=run", "@2 @agent_show unset"]
        );
        let argv = option_commands(&w);
        assert_eq!(argv.join(" "), "set-option -uw -t @1 @agent_tint ; set-option -w -t @1 @agent_motion 1 ; set-option -w -t @1 @agent_busy run ; set-option -uw -t @2 @agent_show ; refresh-client -S");
        // Published now: no call.
        let mut w2 = w.clone();
        mark_published(&mut w2);
        assert!(option_commands(&w2).is_empty());
        assert!(commands_for(&[]).is_empty());
    }

    #[test]
    fn a_record_without_a_row_is_not_written() {
        let mut a = rec("@9", "a", 1, true);
        a.v.show.value = ShowValue::Idle;
        assert!(option_commands(&world(vec![a], vec![])).is_empty());
    }

    #[test]
    fn targets_resolve() {
        let mut r1 = row("@1");
        r1.panes = crate::tmux::parse_pane_flags("A0%5:100 p1%6:101");
        let r2 = row("@2");
        let w = world(vec![rec("@1", "main", 1, true), rec("@2", "s b", 3, false)], vec![r1, r2]);
        assert_eq!(resolve_target(&w, "@2"), Ok(1));
        assert_eq!(resolve_target(&w, "%6"), Ok(0));
        assert_eq!(resolve_target(&w, "main:1"), Ok(0));
        assert_eq!(resolve_target(&w, "s b:3"), Ok(1));
        assert!(resolve_target(&w, "@7").unwrap_err().starts_with("no such window"));
        assert!(resolve_target(&w, "%9").is_err());
        assert!(resolve_target(&w, "main:x").unwrap_err().starts_with("bad target"));
        // A window linked as main:3 and agents:7 (hidden): both addresses resolve.
        let mut r3 = row("@3");
        r3.places = vec![("agents".into(), 7), ("main".into(), 3)];
        let w = world(vec![rec("@3", "main", 3, true)], vec![r3]);
        assert_eq!(resolve_target(&w, "main:3"), Ok(0));
        assert_eq!(resolve_target(&w, "agents:7"), Ok(0));
        assert!(resolve_target(&w, "agents:3").unwrap_err().starts_with("no such window"));
    }

    #[test]
    fn returned_sorts_by_tier_since_place_and_drops_exclude() {
        let mut v = Vec::new();
        for (w, s, i, tier, since) in [
            ("@1", "main", 2, Some(2u8), Some(100)),
            ("@2", "main", 1, Some(1), None),
            ("@3", "main", 3, Some(1), Some(500)),
            ("@4", "stash", 1, Some(0), Some(1)),
            ("@5", "b", 1, Some(0), Some(50)),
            ("@6", "main", 4, None, Some(1)),
            ("@7", "agents-x", 1, Some(0), Some(1)), // not " agents-x ": kept
            ("@8", "a", 0, Some(1), Some(500)),
        ] {
            let mut r = rec(w, s, i, true);
            r.v.returned.value = tier;
            r.since = since;
            v.push(r);
        }
        let w = world(v, vec![]);
        let ids: Vec<&str> = returned_order(&w).into_iter().map(|i| w.records[i].window_id.as_str()).collect();
        assert_eq!(ids, ["@7", "@5", "@8", "@3", "@2", "@1"]);
        assert!(excluded("btop-popup") && excluded("tasks") && !excluded("task"));
        // Byte for byte like awk's index(): a name spanning two entries matches too.
        assert!(excluded("agents tasks"));
    }

    #[test]
    fn pause_phases() {
        let pf = PausedFile { paused_at: Some(1000.0), targets: vec![PausedTarget { window_id: "@1".into(), pane_id: None }] };
        let press = ProgressFile { press: "x".into(), mode: "resume".into(), done: false, mtime: Some(1.0) };
        assert_eq!(pause_phase(Some(&press), Some(&pf), 1, 0, None), "resuming");
        let press = ProgressFile { mode: "pause".into(), ..press };
        assert_eq!(pause_phase(Some(&press), None, 0, 0, None), "sending");
        assert_eq!(pause_phase(None, Some(&pf), 1, 1, Some(1001.0)), "ready");
        assert_eq!(pause_phase(None, Some(&pf), 1, 0, Some(999.0)), "stopping");
        assert_eq!(pause_phase(None, Some(&pf), 1, 1, None), "safe");
        assert_eq!(pause_phase(None, None, 0, 0, Some(5.0)), "none");
    }

    #[test]
    fn press_in_flight_window() {
        let mut f = PauseFiles::default();
        f.progress = Some(ProgressFile { press: "p".into(), mode: "pause".into(), done: false, mtime: Some(1000.0) });
        assert!(press_in_flight(&f, 1599.0).is_some());
        assert!(press_in_flight(&f, 1600.0).is_none());
        f.progress.as_mut().unwrap().done = true;
        assert!(press_in_flight(&f, 1001.0).is_none());
        f.progress.as_mut().unwrap().done = false;
        f.progress.as_mut().unwrap().mtime = None;
        assert!(press_in_flight(&f, 1001.0).is_none());
    }

    #[test]
    fn pause_value_with_a_press_and_no_saved_set() {
        let mut w = World::default();
        w.files.progress = Some(ProgressFile { press: "p".into(), mode: "pause".into(), done: false, mtime: Some(1000.0) });
        let v = pause_value(&w, 1003.7, None);
        assert_eq!(
            v.to_json(),
            r#"{"phase":"sending","paused_at":null,"press":{"mode":"pause","age":3},"targets":0,"stopped":0}"#
        );
        let none = pause_value(&World::default(), 1003.7, Some(5.0));
        assert_eq!(none.to_json(), r#"{"phase":"none","paused_at":null,"press":null,"targets":0,"stopped":0}"#);
    }

    #[test]
    fn snapshot_shape_and_change_test() {
        let tmux = Tmux::with_socket(Some(crate::tmux::Socket::Path("/x/s".into())));
        let w = World { start_time: Some(77), ..World::default() };
        let s = snapshot_value(&tmux, &w, 4, 1796499160.214);
        assert_eq!(
            s.to_json(),
            r#"{"version":1,"gen":4,"published_at":1796499160.21,"server":{"socket":"/x/s","start_time":77},"pause":{"phase":"none","paused_at":null,"press":null,"targets":0,"stopped":0},"agents":[]}"#
        );
        assert_eq!(snapshot_gen(&s), 4);
        assert_eq!(snapshot_gen(&obj![("gen", "x")]), 0);
        let (server, pause, agents) = (s.get("server").unwrap(), s.get("pause").unwrap(), s.get("agents").unwrap());
        // Round trip through the text: unchanged.
        let back = json::parse(&s.to_json()).unwrap();
        assert!(!snapshot_differs(Some(&back), server, pause, agents));
        assert!(snapshot_differs(None, server, pause, agents));
        assert!(snapshot_differs(Some(&back), server, pause, &Value::Arr(vec![Value::Null])));
        // Only press.age moved: unchanged.
        let p1 = obj![("phase", "sending"), ("press", obj![("mode", "pause"), ("age", 1)])];
        let p2 = obj![("phase", "sending"), ("press", obj![("mode", "pause"), ("age", 9)])];
        let prev = obj![("version", 1), ("server", server.clone()), ("pause", p1), ("agents", agents.clone())];
        assert!(!snapshot_differs(Some(&prev), server, &p2, agents));
        let p3 = obj![("phase", "sending"), ("press", obj![("mode", "resume"), ("age", 9)])];
        assert!(snapshot_differs(Some(&prev), server, &p3, agents));
    }

    #[test]
    fn snapshot_file_round_trip_is_atomic() {
        let dir = std::env::temp_dir().join(format!("as-c-snap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(read_snapshot(&dir).is_none());
        let v = obj![("version", 1), ("gen", 2), ("agents", Value::Arr(vec![]))];
        write_snapshot(&dir, &v).unwrap();
        assert_eq!(read_snapshot(&dir), Some(v.clone()));
        let names: Vec<String> =
            fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["snapshot.json"], "no temp file left");
        fs::write(dir.join("snapshot.json"), "{trunc").unwrap();
        assert!(read_snapshot(&dir).is_none(), "malformed reads as absent");
        fs::write(dir.join("snapshot.json"), "[1]").unwrap();
        assert!(read_snapshot(&dir).is_none(), "not an object");
        // The publish lock is exclusive between handles.
        let l1 = lock_publish(&dir).unwrap();
        let l2 = OpenOptions::new().write(true).open(dir.join("publish.lock")).unwrap();
        assert!(matches!(l2.try_lock(), Err(TryLockError::WouldBlock)));
        drop(l1);
        assert!(l2.try_lock().is_ok());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn serve_lock_and_pidfile_checks() {
        let dir = std::env::temp_dir().join(format!("as-lock-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut held = take_serve_lock(&dir).unwrap().expect("first lock");
        assert!(take_serve_lock(&dir).unwrap().is_none(), "held: a second serve gets WouldBlock");
        assert_eq!(check_serve_lock(&dir, &mut held), LockCheck::Ours);
        // The dir removed: re-taken at the path, and it is held again.
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(check_serve_lock(&dir, &mut held), LockCheck::Retaken);
        assert!(take_serve_lock(&dir).unwrap().is_none());
        assert_eq!(check_serve_lock(&dir, &mut held), LockCheck::Ours);
        // The lock file replaced and someone else holds the new one: lost.
        fs::remove_file(dir.join("serve.lock")).unwrap();
        let other = take_serve_lock(&dir).unwrap().expect("the newcomer's lock");
        assert_eq!(check_serve_lock(&dir, &mut held), LockCheck::Lost);
        drop(other);
        // serve.pid: written when missing or wrong, left alone when right.
        let pid = dir.join("serve.pid");
        ensure_own_pid(&dir);
        assert_eq!(fs::read_to_string(&pid).unwrap(), format!("{}\n", std::process::id()));
        fs::write(&pid, "1\n").unwrap();
        ensure_own_pid(&dir);
        assert_eq!(fs::read_to_string(&pid).unwrap().trim(), std::process::id().to_string());
        let before = fs::metadata(&pid).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(20));
        ensure_own_pid(&dir);
        assert_eq!(fs::metadata(&pid).unwrap().modified().unwrap(), before, "a right pidfile is not rewritten");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gone_needs_thirty_tries_and_sixty_seconds() {
        let t0 = Instant::now();
        let mut g = Gone::default();
        assert!(!g.failing());
        for _ in 0..GONE_TRIES {
            g.fail(t0);
        }
        assert!(g.failing());
        assert!(!g.should_exit(t0 + Duration::from_secs(59)));
        assert!(g.should_exit(t0 + Duration::from_secs(60)));
        let mut h = Gone::default();
        for _ in 0..GONE_TRIES - 1 {
            h.fail(t0);
        }
        assert!(!h.should_exit(t0 + Duration::from_secs(600)));
        h.ok();
        assert!(!h.failing());
    }

    #[test]
    fn no_client_is_a_harmless_failure() {
        assert!(only_no_client("no current client"));
        assert!(!only_no_client("can't find window: @9"));
    }

    #[test]
    fn state_dir_rules() {
        // Not the default server and no override (the env may carry one in a
        // test run: only assert the no-override branch when it is unset).
        if std::env::var(STATUS_DIR_ENV).map(|s| s.is_empty()).unwrap_or(true) {
            let t = Tmux::with_socket(Some(crate::tmux::Socket::Path("/nope/x".into())));
            assert_eq!(state_dir(&t), None);
        }
    }
}
