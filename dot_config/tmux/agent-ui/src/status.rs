//! Every agent status agent-ui shows comes from here: the shared
//! `agent_state` library (contract sections 2 and 3), fed from agent-ui's
//! OWN `list-windows` snapshot, so a refresh stays one tmux call.
//!
//! - [`raw_row`]: one agent-ui row (its [`crate::tmux::FIELDS`] values) as
//!   the library's row (`agent_state::tmux::FIELDS`, in its order). Every
//!   option the library reads rides in agent-ui's format.
//! - [`derive`]: the snapshot's rows → `input::rows` (a linked window's
//!   first non-hidden row wins) → `verdict::derive` (records, families, kid
//!   counts, verdicts) → each [`Window::rec`], and the two fields that are
//!   pure functions of it: [`Window::state`] (the `show` verdict as a word)
//!   and [`Window::kids`].
//! - [`derive_live`]: [`derive`] with the Claude session files (the
//!   library's cached `HarnessCache`, no fork) and the pause files.
//!
//! Nothing in agent-ui decides what an agent IS: it reads `rec.v` (the
//! verdicts) through [`Window`]'s accessors below. `rec.turn` / `rec.work`
//! are read only for words and marks (display text), never for a state.

use crate::model::Cat;
use crate::tmux::Window;
use agent_state::files::PauseFiles;
use agent_state::harness::{HarnessCache, HarnessRec};
use agent_state::record::Record;
use agent_state::tmux::RawRow;
use agent_state::verdict::ShowValue;
use std::collections::HashMap;
use std::sync::Mutex;

/// Each library field (`agent_state::tmux::FIELDS`, by name) → the index of
/// its value in an agent-ui row ([`crate::tmux::FIELDS`]); None: a field
/// agent-ui does not read (the six options the library itself publishes,
/// which no derivation reads).
fn ui_index(field: &str) -> Option<usize> {
    let name = match field {
        "window_id" => "id",
        "session_name" => "session",
        "window_index" => "index",
        "start_time" => "start_time",
        "@space_hidden" => "space_hidden",
        "@space_home" => "home",
        "panes" => "pane_flags",
        "window_name" => "name",
        "@agent_state" => "state",
        "@agent_since" => "since",
        "@agent_kind" => "kind",
        "@agent_harness" => "harness",
        "@agent_session_id" => "session_id",
        "@agent_summary" => "summary",
        "@agent_detail_kind" => "detail_kind",
        "@agent_detail" => "detail",
        "@agent_workflow" => "workflow",
        "@agent_cua" => "cua",
        "@agent_pending" => "pending",
        "@agent_ask_from" => "ask_from",
        "@agent_ask_bg" => "ask_bg",
        "@agent_ask_open" => "ask_open",
        "@agent_paused" => "paused",
        "@agent_pause_voided" => "pause_voided",
        "@agent_limit" => "limit",
        "@agent_limit_lifted" => "limit_lifted",
        "@agent_turn_start" => "turn_start",
        "@agent_turn_end" => "turn_end",
        "@agent_turn_next" => "turn_next",
        "@agent_turn_result" => "turn_result",
        "@agent_turn_origin" => "turn_origin",
        "@agent_bg_owner" => "bg_owner",
        "@agent_kids_hold" => "kids_hold",
        "@agent_child" => "child",
        "@agent_parent" => "parent",
        "@agent_kid_orphan" => "kid_orphan",
        "@agent_kid_since" => "kid_since",
        "@agent_spawn_id" => "spawn_id",
        "@agent_seen_at" => "seen_at",
        "@agent_progress" => "progress",
        "@agent_progress_eta" => "progress_eta",
        "@agent_key" => "key",
        "@agent_slot" => "slot",
        "@agent_asleep" => "asleep",
        // A codex window's rollout: its H status (`records_for`).
        "@agent_rollout" => "rollout",
        "pane_cmds" => "pane_cmds",
        _ => return None,
    };
    crate::tmux::FIELDS.iter().position(|f| *f == name)
}

/// One agent-ui row's values (restored, in [`crate::tmux::FIELDS`] order) →
/// the library's row. Values are verbatim (the library trims and parses).
pub fn raw_row(p: &[&str]) -> RawRow {
    let values = agent_state::tmux::FIELDS
        .iter()
        .map(|f| ui_index(f).and_then(|i| p.get(i)).map_or_else(String::new, |v| v.to_string()))
        .collect();
    RawRow { values }
}

/// The `show` verdict as the state word agent-ui's rows carry
/// ([`Window::state`]): needs-you `needs-input`, working `running`, limited
/// and paused `paused`, the rest as named.
pub fn word(show: ShowValue) -> &'static str {
    match show {
        ShowValue::Failed => "failed",
        ShowValue::NeedsYou => "needs-input",
        ShowValue::Working => "running",
        ShowValue::Limited | ShowValue::Paused => "paused",
        ShowValue::Done => "done",
        ShowValue::Idle => "idle",
        ShowValue::None => "",
    }
}

impl Window {
    /// Take `rec` (this window's record): [`Window::rec`], the state word and
    /// the kid counts. Agent or shell is the LIBRARY's call (its record:
    /// `@agent_state`, `@agent_kind`, `@agent_parent` or `@agent_spawn_id`
    /// set), never raw `@agent_state`'s: a child agent-spawn just made (a
    /// parent and a spawn id, no state yet) is the idle "starting" agent the
    /// tab and its parent's kid count already show, not a shell.
    pub fn apply(&mut self, rec: &Record) {
        self.rec = rec.clone();
        self.state = word(rec.v.show.value).to_string();
        self.kids = (rec.kids.total > 0).then_some(crate::model::Kids { total: rec.kids.total, running: rec.kids.running });
    }

    /// Its `show` verdict; [`ShowValue::None`] for a plain shell.
    pub fn show(&self) -> ShowValue {
        if self.state.is_empty() {
            ShowValue::None
        } else {
            self.rec.v.show.value
        }
    }

    /// Its count bucket ([`Cat::of_show`]); None for a plain shell.
    pub fn cat(&self) -> Option<Cat> {
        Cat::of_show(self.show())
    }

    /// Waiting on Mack or back to him: failed, needs-you (loud or seen), or
    /// done.
    pub fn attention(&self) -> bool {
        matches!(self.show(), ShowValue::Failed | ShowValue::NeedsYou | ShowValue::Done)
    }

    /// The `working` verdict (turn open, work out, or driving an app); false
    /// for a plain shell.
    pub fn working(&self) -> bool {
        !self.state.is_empty() && self.rec.v.working.value
    }

    /// DISPLAY ONLY (a spinner, a blue card, a fold or sort order; never a
    /// decision: those read `working` / `safe_to_close` / `dialog`): work in
    /// flight beside the turn's own show: `show` working, or its work out
    /// (`work.out`: own background work or busy children) or a live drive
    /// (`work.cua_live`). Unlike the `working` verdict, an ask alone (whose
    /// turn the library holds open) does not spin.
    pub fn in_flight(&self) -> bool {
        !self.state.is_empty()
            && (self.rec.v.show.value == ShowValue::Working || self.rec.work.out || self.rec.work.cua_live)
    }

    /// A permission prompt is ON SCREEN, what allow / deny answer: the
    /// library's `dialog` verdict (a real dialog up, not an ask the agent
    /// raised with agent-needs-you) for a permission gate (`ask.kind` perm,
    /// raised by the gate's hook, not a harness dialog whose hook never
    /// landed). Holds for idle + a fresh `@agent_pending` too: that stamp is
    /// set when Mack FOCUSES the asking tab, not when he answers, so the
    /// prompt is usually still up.
    pub fn perm_dialog(&self) -> bool {
        use agent_state::record::{AskKind, AskRaised};
        !self.state.is_empty()
            && self.rec.v.dialog.value
            && self.rec.ask.as_ref().is_some_and(|a| a.kind == AskKind::Perm && a.raised == AskRaised::Gate)
    }

    /// Safe to close (the library's `safe_to_close`: nothing running, no
    /// ask up, not paused or rate-limited, not just started); false for a
    /// plain shell (no verdict of its own here).
    pub fn safe_to_close(&self) -> bool {
        !self.state.is_empty() && self.rec.v.safe_to_close.value
    }

    /// Rate-limited: `show` limited.
    pub fn limited(&self) -> bool {
        self.show() == ShowValue::Limited
    }

    /// The show is loud (an unseen ask or finish, a failure).
    pub fn loud(&self) -> bool {
        !self.state.is_empty() && self.rec.v.show.loud
    }
}

/// Derive every window's record and verdicts together (families, kid
/// counts) and give each row its own ([`Window::apply`]). `harness`: the
/// Claude session records (`HarnessCache::records`), `files`: the pause
/// files, `now`: epoch seconds. A linked window's rows all get its one record.
pub fn derive(windows: &mut [Window], harness: &[HarnessRec], files: &PauseFiles, now: i64) {
    let raws: Vec<RawRow> = windows.iter().map(|w| w.raw.clone()).collect();
    let rows = agent_state::input::rows(&raws);
    let recs = agent_state::verdict::derive(&rows, harness, files, now);
    let by: HashMap<&str, &Record> = recs.iter().map(|r| (r.window_id.as_str(), r)).collect();
    for w in windows.iter_mut() {
        if let Some(r) = by.get(w.id.as_str()) {
            w.apply(r);
        }
    }
}

/// The clock a derivation reads: epoch seconds. (Fixtures with fixed
/// stamps pass their own "now" instead: [`crate::tmux::Snapshot::parse_at`].)
pub fn now() -> i64 {
    agent_state::clock::now_secs()
}

/// The session files, scanned once per process and re-read only when one
/// changed (the library's cache: no fork, cached by mtime and size), and
/// the codex records joined to `windows` with their rollout status
/// (`records_for`, exactly as agent-state's publisher reads them, so the
/// sidebar and the published state agree on a Codex tab).
fn harness(windows: &[Window], socket: &std::path::Path) -> Vec<HarnessRec> {
    static CACHE: Mutex<Option<HarnessCache>> = Mutex::new(None);
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let c = g.get_or_insert_with(HarnessCache::from_env);
    c.scan();
    harness_for(c, windows, socket)
}

/// `cache`'s records for `windows` of the server at `socket` (the
/// Claude files, and the codex records joined to them by `records_for`).
fn harness_for(c: &mut HarnessCache, windows: &[Window], socket: &std::path::Path) -> Vec<HarnessRec> {
    let raws: Vec<RawRow> = windows.iter().map(|w| w.raw.clone()).collect();
    c.records_for(&agent_state::input::rows(&raws), socket)
}

/// [`derive`] with everything the library reads besides the snapshot: the
/// Claude session files, the codex records of the server at `socket` and
/// the pause files (`paused.json`, `progress.json`), at the clock's now.
/// No fork.
pub fn derive_live(windows: &mut [Window], socket: &std::path::Path) {
    if windows.is_empty() {
        return;
    }
    let files = agent_state::files::read(&agent_state::files::pause_dir());
    let h = harness(windows, socket);
    derive(windows, &h, &files, agent_state::clock::now_secs());
}

/// Tests: set `@agent_state` of the windows with id `id` to `state` (the
/// raw option, as a hook would) and derive the whole set again at `now`, so
/// every status (and the family's) follows.
#[cfg(test)]
pub fn restate(windows: &mut [Window], id: &str, state: &str, now: i64) {
    set_raw(windows, id, &[("@agent_state", state)], now);
}

/// Tests: set library fields (`agent_state::tmux::FIELDS` names) of the
/// windows with id `id`, as tmux would show them, and derive the whole set
/// again at `now`. (agent-ui's own parsed copies are the caller's.)
#[cfg(test)]
pub fn set_raw(windows: &mut [Window], id: &str, set: &[(&str, &str)], now: i64) {
    for w in windows.iter_mut().filter(|w| w.id == id) {
        for (f, v) in set {
            let i = agent_state::tmux::FIELDS.iter().position(|x| x == f).unwrap_or_else(|| panic!("no library field {f}"));
            w.raw.values[i] = v.to_string();
            if *f == "@agent_state" {
                w.raw_state = v.to_string();
            }
        }
    }
    derive(windows, &[], &PauseFiles::default(), now);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmux::tests::row;

    /// Every field the library reads rides in agent-ui's row (none is
    /// left empty for want of a slot), but the six it publishes.
    #[test]
    fn every_library_field_has_a_slot() {
        for f in agent_state::tmux::FIELDS {
            let published = agent_state::tmux::DERIVED_OPTIONS.contains(&f);
            assert_eq!(ui_index(f).is_some(), !published, "{f}");
        }
        // The values land under the library's names.
        let w = Window::parse(&row("main", 4, "@9", &[("state", "running"), ("turn_end", "300 t1 loud"),
            ("seen_at", "77"), ("start_time", "12")])).unwrap();
        let get = |f: &str| w.raw.get(f).to_string();
        assert_eq!((get("@agent_state"), get("@agent_turn_end"), get("@agent_seen_at")), ("running".into(), "300 t1 loud".into(), "77".into()));
        assert_eq!((get("window_id"), get("session_name"), get("window_index"), get("start_time")), ("@9".into(), "main".into(), "4".into(), "12".into()));
    }

    /// The state word is the `show` verdict's, and so is agent-or-shell:
    /// no record (nothing set), a plain shell.
    #[test]
    fn the_state_word_is_the_show_verdict() {
        let w = |set: &[(&str, &str)]| Window::parse(&row("main", 1, "@1", set)).unwrap();
        assert_eq!(w(&[("state", "running")]).state, "running");
        assert_eq!(w(&[("state", "needs-input")]).state, "needs-input");
        // Nothing set: a shell.
        let sh = w(&[("path", "/tmp")]);
        assert_eq!((sh.state.as_str(), sh.cat()), ("", None));
        // A child agent-spawn just made (parent + spawn id, no state yet):
        // the library's idle agent, as on its tab, not a shell.
        let kid = w(&[("parent", "@5"), ("spawn_id", "s-1")]);
        assert_eq!((kid.state.as_str(), kid.cat().is_some()), ("idle", true));
        // Done with the pause flag set: paused (contract 3.1 (a)).
        assert_eq!(w(&[("state", "done"), ("paused", "290")]).state, "paused");
        // Done with work out: working.
        let held = w(&[("state", "done"), ("workflow", "1")]);
        assert_eq!((held.state.as_str(), held.cat()), ("running", Some(Cat::Working)));
    }

    /// A CODEX tab reads the same H here as in agent-state's publisher
    /// (`records_for` over the same rows, `@agent_rollout` riding in the
    /// row), so the sidebar and the published state agree: a blocked Stop's
    /// turn going on is working, an open request_user_input needs you.
    #[test]
    fn codex_windows_read_the_publishers_h() {
        use agent_state::harness::{lstart, pid_start};
        let dir = std::env::temp_dir().join(format!("aui-codex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        struct Rm(std::path::PathBuf);
        impl Drop for Rm {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _rm = Rm(dir.clone());
        // A minute on, so its turns come after the frontend (this process)
        // started: an older one is another process's (RolloutScan::since).
        let now = now() + 60;
        let iso = |e: i64| {
            let o = std::process::Command::new("date").args(["-u", "-r", &e.to_string(), "+%Y-%m-%dT%H:%M:%S"]).output().unwrap();
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        let me = std::process::id();
        let started = lstart(pid_start(me as i32).unwrap()).unwrap();
        let sock = dir.join("sock");
        std::fs::write(&sock, "").unwrap();
        let roll = dir.join("rollout.jsonl");
        let rec = format!(
            r#"{{"session_id":"s1","transcript_path":"{}","tool":"codex","ppid":{me},"timestamp":"{}Z","env":{{"tmux_pane":"%7","tmux_socket":"{}"}},"frontend_start":"{started}"}}"#,
            dir.join("not-the-rollout.jsonl").display(),
            iso(now - 60),
            sock.display()
        );
        std::fs::write(dir.join(format!("codex-{me}.json")), rec).unwrap();
        let mut cache = HarnessCache::with_codex_dirs(vec![], vec![dir.clone()]);
        cache.scan();
        let line = |t: i64, body: &str| format!("{{\"timestamp\":\"{}.000Z\",\"ordinal\":1,{body}}}\n", iso(t));
        let started_l = line(now - 40, r#""type":"event_msg","payload":{"type":"task_started","turn_id":"t1"}"#);
        let both = |set: &[(&str, &str)], cache: &mut HarnessCache| {
            let mut ws = vec![Window::parse_row(&row("main", 2, "@3", set)).unwrap()];
            let h = harness_for(cache, &ws, &sock);
            derive(&mut ws, &h, &PauseFiles::default(), now);
            let rows = agent_state::input::rows(&[ws[0].raw.clone()]);
            let published = agent_state::verdict::derive(&rows, &h, &PauseFiles::default(), now);
            (ws.remove(0).show(), published[0].v.show.value)
        };
        let rp = roll.display().to_string();
        let (te, since_done) = (format!("{} t1 loud", now - 5), format!("{} done", now - 5));
        // A blocked Stop (done, its turn end 5 s old) whose turn goes on.
        std::fs::write(&roll, format!("{started_l}{}", line(now - 1, r#""type":"response_item","payload":{"type":"reasoning"}"#))).unwrap();
        let done = [("kind", "codex"), ("state", "done"), ("since", since_done.as_str()), ("turn_end", te.as_str()),
            ("turn_origin", "user t1"), ("turn_start", "100"), ("rollout", rp.as_str()), ("pane_flags", "A0%7:10 "), ("start_time", "1000")];
        assert_eq!(both(&done, &mut cache), (ShowValue::Working, ShowValue::Working));
        // Without `@agent_rollout` in the row (the record's own transcript
        // names no file here): no status, the done it says.
        let mut bare = done.to_vec();
        bare.retain(|(k, _)| *k != "rollout");
        assert_eq!(both(&bare, &mut cache), (ShowValue::Done, ShowValue::Done));
        // An open request_user_input on a running window: needs you.
        std::fs::write(&roll, format!("{started_l}{}", line(now - 5,
            r#""type":"response_item","payload":{"type":"function_call","name":"request_user_input","arguments":"{}","call_id":"call_1"}"#))).unwrap();
        let since_run = format!("{} running", now - 30);
        let running = [("kind", "codex"), ("state", "running"), ("since", since_run.as_str()), ("turn_origin", "user t1"),
            ("turn_start", "100"), ("rollout", rp.as_str()), ("pane_flags", "A0%7:10 "), ("start_time", "1000")];
        assert_eq!(both(&running, &mut cache), (ShowValue::NeedsYou, ShowValue::NeedsYou));
    }
}
