//! The verdict table (contract section 8.1): pure, no tmux.
//!
//! Two layers:
//! - `table_*`: every 8.1 case and every section 3.1 row, on Records built
//!   directly by the [`B`] builder below, set to what section 2.3 derives
//!   for the case's inputs (the derivation is record.rs's; these tests pin
//!   the verdict rules of section 3, family.rs and kids_of). Families run
//!   through [`fam`], which mirrors `verdict::derive` (Graph, post-order,
//!   kids_of, the `apply_kids` formula, `verdicts`) without record.rs.
//! - `pipeline_*`: the same 8.1 inputs end to end through `verdict::derive`
//!   from `row(&[...])` pairs and HarnessRecs (needs record.rs / input.rs /
//!   harness.rs finished).
//!
//! Times: `now = 1000`; `TS=100`, ids `t1/t2`.

#![allow(dead_code)]

use agent_state::family::{kids_of, Graph, MAX_DEPTH};
use agent_state::files::{parse_paused, PauseFiles};
use agent_state::harness::{self, HarnessRec};
use agent_state::input::WindowRow;
use agent_state::record::{Ask, AskKind, AskRaised, Asleep, HarnessInfo, Kids, Limit, Record, TurnState};
use agent_state::verdict::{self, safe_to_close_deep, Final, ShowValue, VERDICT_NAMES};
use std::collections::{HashMap, HashSet};

const NOW: i64 = 1000;

// ---------------------------------------------------------------------------
// Builder: a WindowRow (the raw inputs verdicts read: S, TS, kid_since,
// parent links, place) plus the Record section 2.3 derives from it.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct B {
    row: WindowRow,
    rec: Record,
    /// H.status == busy and counting for `work.own` (claude, not stale).
    h_busy: bool,
}

fn idx(id: &str) -> i64 {
    id.trim_start_matches('@').parse().unwrap_or(0)
}

/// A tracked claude window `id` in session `s` with `@agent_state` = `state`
/// (turn closed, state idle, until a turn method says otherwise).
fn win(id: &str, state: &str) -> B {
    let row = WindowRow {
        window_id: id.into(),
        session: "s".into(),
        window_index: idx(id),
        linked: 1,
        state: state.into(),
        kind: "claude".into(),
        ..WindowRow::default()
    };
    let mut rec = Record {
        window_id: id.into(),
        session: "s".into(),
        window_index: idx(id),
        linked: 1,
        kind: "claude".into(),
        harness: "claude".into(),
        label: id.into(),
        legacy_state: state.into(),
        tracked: true,
        ..Record::default()
    };
    rec.turn.state = TurnState::Idle;
    B { row, rec, h_busy: false }
}

/// A plain shell: no options, no record.
fn shell(id: &str) -> B {
    let mut b = win(id, "");
    b.row.kind.clear();
    b.rec.kind.clear();
    b.rec.harness.clear();
    b.rec.tracked = false;
    b
}

impl B {
    fn kind(mut self, k: &str) -> Self {
        self.row.kind = k.into();
        self.rec.kind = k.into();
        self.rec.harness = k.into();
        self
    }
    fn session(mut self, s: &str) -> Self {
        self.row.session = s.into();
        self.rec.session = s.into();
        self
    }
    fn index(mut self, i: i64) -> Self {
        self.row.window_index = i;
        self.rec.window_index = i;
        self
    }
    /// TS = 100.
    fn ts(mut self, ts: i64) -> Self {
        self.row.turn_start = ts.to_string();
        self.rec.turn.start = Some(ts);
        self
    }
    /// TO id.
    fn tid(mut self, id: &str) -> Self {
        self.row.turn_origin = format!("user {id}");
        self.rec.turn.id = Some(id.into());
        self
    }
    /// `turn.open` (state running).
    fn open(mut self) -> Self {
        self.rec.turn.open = true;
        self.rec.turn.state = TurnState::Running;
        self
    }
    /// A closed turn: TE = "<end> <id> <result>", `turn.state` = `st`.
    fn ended(mut self, st: TurnState, end: i64, id: &str, result: &str) -> Self {
        self.row.turn_end = format!("{end} {id} {result}");
        self.rec.turn.open = false;
        self.rec.turn.state = st;
        self.rec.turn.end = Some(end);
        self.rec.turn.result = Some(result.into());
        self
    }
    /// Turn state without a TE (failed, paused written directly).
    fn state(mut self, st: TurnState) -> Self {
        self.rec.turn.state = st;
        self
    }
    fn seen(mut self) -> Self {
        self.rec.turn.seen = true;
        self
    }
    fn held(mut self) -> Self {
        self.row.kids_hold = "1".into();
        self.rec.work.held = true;
        self
    }
    fn ask(mut self, kind: AskKind, raised: AskRaised, seen: bool) -> Self {
        self.rec.ask = Some(Ask {
            kind,
            from: "main".into(),
            raised,
            detail: String::new(),
            seen,
            since: self.rec.since,
        });
        self
    }
    fn gear(mut self) -> Self {
        self.row.workflow = "wf".into();
        self.rec.work.gear = true;
        self
    }
    fn owner(mut self, o: &str) -> Self {
        self.row.bg_owner = o.into();
        self.rec.work.owner = o.into();
        self
    }
    /// A claude session file saying `status` at `at_ms`; `counts` = it is
    /// the fresh busy that `work.own` reads.
    fn h(mut self, status: &str, at_ms: i64, counts: bool) -> Self {
        self.rec.harness_record =
            Some(HarnessInfo { status: status.into(), status_at_ms: Some(at_ms), source: "claude-session".into() });
        self.rec.pid = Some(4242);
        self.rec.alive = Some(true);
        self.h_busy = status == "busy" && counts;
        self
    }
    fn cua(mut self) -> Self {
        self.row.cua = "1".into();
        self.rec.work.cua_tail = true;
        self
    }
    fn flag(mut self, at: i64) -> Self {
        self.row.paused = at.to_string();
        self.rec.pause.flagged_at = Some(at);
        self
    }
    /// `@agent_paused` written by limit_mark (equals the limit's 3rd word):
    /// flagged_at stays null.
    fn limit_flag(mut self, at: i64) -> Self {
        self.row.paused = at.to_string();
        self
    }
    fn voided(mut self) -> Self {
        self.row.pause_voided = "1".into();
        self.rec.pause.voided = true;
        self
    }
    fn saved(mut self) -> Self {
        self.rec.pause.in_saved_set = true;
        self
    }
    fn limit(mut self, raw: &str) -> Self {
        self.row.limit = raw.into();
        self.rec.limit = Limit::parse(raw, "");
        self
    }
    fn alive(mut self, a: bool) -> Self {
        self.rec.alive = Some(a);
        self
    }
    fn parent(mut self, p: &str) -> Self {
        self.row.parent = p.into();
        self
    }
    /// `@agent_asleep` = "<at> claude <sid>" (agent sleep).
    fn asleep(self, at: i64, sid: &str) -> Self {
        self.asleep_k(at, "claude", sid)
    }
    /// `@agent_asleep` = "<at> <kind> <sid>".
    fn asleep_k(mut self, at: i64, kind: &str, sid: &str) -> Self {
        self.row.asleep = format!("{at} {kind} {sid}");
        self.rec.asleep = Some(Asleep { since: at, kind: kind.into(), sid: sid.into() });
        self
    }
    /// A non-Claude kind's pane runs `cmd` (not a shell, not the viewer):
    /// record.rs's `fg` (its harness is back).
    fn fg(mut self, cmd: &str) -> Self {
        self.rec.fg = Some(cmd.into());
        self
    }
    fn kid_since(mut self, t: i64) -> Self {
        self.row.kid_since = t.to_string();
        self
    }
    fn since(mut self, t: i64) -> Self {
        self.row.since = t.to_string();
        self.rec.since = Some(t);
        if let Some(a) = self.rec.ask.as_mut() {
            a.since = Some(t);
        }
        self
    }
    fn approx(mut self, tag: &str) -> Self {
        self.rec.approx.push(tag.into());
        self
    }
    fn detail_kind(mut self, k: &str) -> Self {
        self.row.detail_kind = k.into();
        self.rec.detail.kind = k.into();
        self
    }
}

/// `record::apply_kids`'s formula (section 2.3 `work.own` [A4] / `work.out`)
/// plus `work.cua_live` = `@agent_cua != "" && turn.open`.
fn finish(b: &B, kids: Kids) -> Record {
    let mut rec = b.rec.clone();
    let quiet_kids = kids.running + kids.asking + kids.paused == 0;
    rec.work.own = (rec.kind == "claude" && !rec.turn.open && b.h_busy) || (rec.work.gear && quiet_kids);
    rec.work.out = rec.work.own || kids.running > 0 || kids.asking > 0;
    // A sleeping record has nothing out of its own (its kids stay in `kids`).
    if verdict::asleep_dormant(&rec) {
        rec.work.own = false;
        rec.work.out = false;
    }
    rec.work.cua_live = rec.work.cua_tail && rec.turn.open;
    rec.kids = kids;
    rec
}

/// One window alone (no family).
fn one(b: B) -> Record {
    fam(vec![b.clone()]).remove(&b.rec.window_id).unwrap()
}

/// A snapshot of windows: `verdict::derive`'s steps on hand-built records.
fn fam(bs: Vec<B>) -> HashMap<String, Record> {
    let rows: Vec<WindowRow> = bs.iter().map(|b| b.row.clone()).collect();
    let g = Graph::build(&rows);
    // As derive: every record exists up front (v default until finished),
    // so a cycle member sees its not-yet-finished relative.
    let mut done: HashMap<String, Record> = bs.iter().map(|b| (b.rec.window_id.clone(), b.rec.clone())).collect();
    let by_id: HashMap<String, &B> = bs.iter().map(|b| (b.rec.window_id.clone(), b)).collect();
    for w in g.order() {
        let b = by_id[&w];
        let desc_ids = g.descendants(&w);
        let desc: Vec<&Record> = desc_ids.iter().filter_map(|d| done.get(d)).collect();
        let mut rec = finish(b, kids_of(&desc));
        rec.family = g.family(&w, &b.row.spawn_id);
        rec.v = verdict::verdicts(&rec, &b.row, &desc, NOW);
        done.insert(w, rec);
    }
    assert_eq!(done.len(), bs.len(), "every window gets a record");
    let mut recs: Vec<Record> = done.into_values().collect();
    verdict::family_pause(&mut recs);
    recs.into_iter().map(|r| (r.window_id.clone(), r)).collect()
}

/// Assert `(name, value)` pairs by the CLI's text form (`by_name`: booleans
/// 1/0, null ""), plus the invariants every record keeps.
fn ck(case: &str, r: &Record, exp: &[(&str, &str)]) {
    for (name, want) in exp {
        let got = r.v.by_name(name).unwrap_or_else(|| panic!("{case}: unknown verdict {name}"));
        assert_eq!(&got.value, want, "case {case}: {name} (why: {})", got.why);
    }
    invariants(case, r);
}

fn invariants(case: &str, r: &Record) {
    for name in VERDICT_NAMES.iter().chain(&["show"]) {
        let o = r.v.by_name(name).unwrap();
        assert!(!o.why.is_empty(), "case {case}: {name}.why empty");
        assert!(!o.why.contains(['\t', '\n', '\r']), "case {case}: {name}.why not one line: {:?}", o.why);
    }
    let v = &r.v;
    // gear vs paused: exclusive by construction.
    assert_eq!(v.glyph.as_str() == "gear", r.work.out, "case {case}: gear iff work.out");
    if v.show.value == ShowValue::Paused {
        assert!(!v.working.value, "case {case}: paused never covers live work");
    }
    assert_eq!(v.motion, v.show.value == ShowValue::Working, "case {case}: motion = show working");
    assert_eq!(v.working.value, r.turn.open || r.work.out || r.work.cua_live, "case {case}: W");
    // the JSON object carries every verdict.
    let j = v.to_json();
    for name in VERDICT_NAMES.iter().chain(&["show"]) {
        assert!(j.get(name).and_then(|o| o.get("why")).is_some(), "case {case}: v.{name} in JSON");
    }
}

// ---------------------------------------------------------------------------
// Section 8.1 table, cases 1-35 (on hand-built records).
// ---------------------------------------------------------------------------

#[test]
fn table_01_mid_turn_flagged() {
    let r = one(win("@1", "running").ts(100).tid("t1").open().flag(200));
    ck(
        "1",
        &r,
        &[
            ("show", "working"),
            ("working", "1"),
            ("pausable", "1"),
            ("stopped_for_pause", "0"),
            ("safe_to_close", "0"),
            ("final_for_spawn", ""),
            ("motion", "1"),
            ("busy", "run"),
            ("returned", ""),
        ],
    );
}

#[test]
fn table_02_paused_at_stop() {
    let r = one(win("@1", "paused").ts(100).tid("t1").ended(TurnState::Paused, 300, "t1", "paused"));
    ck(
        "2",
        &r,
        &[
            ("show", "paused"),
            ("working", "0"),
            ("pausable", "0"),
            ("stopped_for_pause", "1"),
            ("safe_to_close", "0"),
            ("busy", "paused"),
            ("final_for_spawn", "paused"),
            ("glyph", "paused"),
            ("returned", ""),
            ("tint", ""),
        ],
    );
    assert_eq!(r.v.safe_to_close.why, "paused: prefix P resumes it");
}

#[test]
fn table_03_held_under_pause_own_work() {
    let r = one(
        win("@1", "running")
            .ts(100)
            .tid("t1")
            .ended(TurnState::Paused, 300, "t1", "paused")
            .held()
            .gear()
            .owner("user")
            .h("busy", 400_000, true),
    );
    assert!(r.work.own);
    ck(
        "3",
        &r,
        &[("show", "working"), ("glyph", "gear"), ("pausable", "1"), ("stopped_for_pause", "0"), ("motion", "1")],
    );
}

#[test]
fn table_04_held_under_pause_detector_only() {
    // [A4]: gear with no busy kids is taken as own work.
    let r = one(
        win("@1", "running")
            .ts(100)
            .tid("t1")
            .ended(TurnState::Paused, 300, "t1", "paused")
            .held()
            .gear()
            .owner("user")
            .h("idle", 400_000, false)
            .approx("A4"),
    );
    assert!(r.work.own, "own via gear");
    ck("4", &r, &[("show", "working"), ("working", "1"), ("stopped_for_pause", "0"), ("pausable", "1")]);
}

#[test]
fn table_05_turn_over_work_out() {
    let r = one(win("@1", "running").ts(100).tid("t1").ended(TurnState::Done, 300, "t1", "loud").held().gear().owner("user"));
    assert_eq!(r.turn.state, TurnState::Done);
    ck(
        "5",
        &r,
        &[("show", "working"), ("working", "1"), ("glyph", "gear"), ("pausable", "1"), ("returned", ""), ("tint", "")],
    );
}

#[test]
fn table_06_blocked_stop() {
    // [A1]: done + TE 300 + claude busy at 301000 ms -> the turn reads open.
    let mut b = win("@1", "done").ts(100).tid("t1").h("busy", 301_000, true).approx("A1");
    b.row.turn_end = "300 t1 loud".into();
    let r = one(b.open());
    assert_eq!(r.approx, vec!["A1".to_string()]);
    ck(
        "6",
        &r,
        &[
            ("show", "working"),
            ("working", "1"),
            ("pausable", "1"),
            ("safe_to_close", "0"),
            ("final_for_spawn", ""),
            ("returned", ""),
        ],
    );
}

#[test]
fn table_07_stop_race() {
    // claude busy at 299000 ms is older than TE 300 and now-TE < 3: stale,
    // so neither A1 nor work.own fires (see the contract-deviation note).
    let r = one(win("@1", "done").ts(100).tid("t1").ended(TurnState::Done, 300, "t1", "loud").h("busy", 299_000, false));
    ck(
        "7",
        &r,
        &[
            ("show", "done"),
            ("loud", "1"),
            ("returned", "2"),
            ("tint", "done"),
            ("safe_to_close", "1"),
            ("final_for_spawn", "done"),
        ],
    );
}

/// P: running, TE closed loud, kids_hold, gear; C: child of P, `c` built.
fn held_parent(h_status: &str) -> B {
    win("@1", "running")
        .ts(100)
        .tid("t1")
        .ended(TurnState::Done, 300, "t1", "loud")
        .held()
        .gear()
        .h(h_status, 400_000, h_status == "busy")
}

#[test]
fn table_08_held_parent_kid_running() {
    let m = fam(vec![held_parent("idle"), win("@2", "running").ts(500).tid("t9").open().parent("@1").kid_since(500)]);
    let (p, c) = (&m["@1"], &m["@2"]);
    assert_eq!((p.kids.total, p.kids.running), (1, 1));
    assert!(!p.work.own);
    ck("8P", p, &[("show", "working"), ("working", "1"), ("pausable", "1"), ("stopped_for_pause", "0"), ("family_busy", "1"), ("glyph", "gear")]);
    assert_eq!(p.v.pausable.why, "1 subagent to stop");
    ck("8C", c, &[("pausable", "0"), ("paused_by_parent", "1"), ("busy", "run"), ("returned", "")]);
    assert_eq!((c.v.pausable.why.as_str(), c.v.paused_by_parent.why.as_str()), ("its parent stops it", "turn running"));
    assert_eq!(c.family.parent.as_deref(), Some("@1"));
    assert_eq!(c.family.root, "@1");
    assert_eq!(p.family.children, vec!["@2".to_string()]);
}

#[test]
fn table_09_parent_with_own_work_is_pausable() {
    let m = fam(vec![held_parent("busy"), win("@2", "running").ts(500).open().parent("@1")]);
    let p = &m["@1"];
    assert!(p.work.own);
    ck("9P", p, &[("working", "1"), ("pausable", "1"), ("family_busy", "1"), ("stopped_for_pause", "0")]);
}

#[test]
fn table_10_all_kids_paused() {
    let m = fam(vec![
        held_parent("idle"),
        win("@2", "paused").ts(500).tid("t9").ended(TurnState::Paused, 600, "t9", "paused").parent("@1"),
    ]);
    let p = &m["@1"];
    assert_eq!((p.kids.paused, p.kids.running), (1, 0));
    ck(
        "10P",
        p,
        &[
            ("show", "paused"),
            ("glyph", "paused"),
            ("stopped_for_pause", "1"),
            ("working", "0"),
            ("family_busy", "1"),
            ("safe_to_close", "0"),
            ("busy", "paused"),
        ],
    );
}

#[test]
fn table_11_unheld_idle_gear_parent() {
    let m = fam(vec![
        win("@1", "idle").gear().h("idle", 400_000, false),
        win("@2", "running").ts(500).open().parent("@1"),
    ]);
    ck("11P", &m["@1"], &[("show", "working"), ("working", "1"), ("pausable", "1")]);
}

#[test]
fn table_12_gate_open() {
    let r = one(win("@1", "needs-input").ts(100).tid("t1").open().since(900).ask(AskKind::Perm, AskRaised::Gate, false));
    ck(
        "12",
        &r,
        &[
            ("show", "needs-you"),
            ("loud", "1"),
            ("tint", "ask"),
            ("working", "1"),
            ("pausable", "0"),
            ("safe_to_close", "0"),
            ("busy", "ask"),
            ("returned", "1"),
            ("final_for_spawn", "needs-input"),
            ("glyph", ""),
            ("motion", "0"),
        ],
    );
    assert_eq!(r.v.pausable.why, "asking: a PAUSE would answer its prompt");
    assert_eq!(r.v.safe_to_close.why, "needs you");
}

#[test]
fn table_13_seen_gate() {
    // idle + pending 970 + claude waiting: the idle+pending ask (seen) and
    // [A2] an open turn.
    let r = one(
        win("@1", "idle").ts(100).open().h("waiting", 975_000, false).ask(AskKind::Perm, AskRaised::Gate, true).approx("A2"),
    );
    assert!(r.turn.open);
    ck(
        "13",
        &r,
        &[
            ("show", "needs-you"),
            ("loud", "0"),
            ("working", "1"),
            ("pausable", "0"),
            ("busy", "ask"),
            ("tint", ""),
            ("glyph", "ask"),
            ("returned", "1"),
            ("safe_to_close", "0"),
        ],
    );
    // settle's wording: a seen gate says "needs you", not "still working".
    assert_eq!(r.v.safe_to_close.why, "needs you");
}

#[test]
fn table_14_approved_gate() {
    let r = one(win("@1", "idle").ts(100).open().h("busy", 980_000, true).approx("A2"));
    ck("14", &r, &[("show", "working"), ("working", "1"), ("busy", "run"), ("pausable", "1")]);
}

#[test]
fn table_15_denied_gate() {
    let r = one(win("@1", "idle").ts(100).h("idle", 980_000, false));
    ck("15", &r, &[("show", "idle"), ("busy", ""), ("working", "0"), ("safe_to_close", "1"), ("returned", "")]);
}

#[test]
fn table_16_non_claude_seen_gate_and_expired() {
    let seen = one(win("@1", "idle").kind("codex").ts(100).open().ask(AskKind::Perm, AskRaised::Gate, true));
    ck("16a", &seen, &[("show", "needs-you"), ("loud", "0"), ("returned", "1"), ("glyph", "ask")]);
    let expired = one(win("@1", "idle").kind("codex").ts(100));
    ck("16b", &expired, &[("show", "idle"), ("busy", ""), ("returned", "")]);
}

#[test]
fn table_17_dead_process() {
    let r = one(win("@1", "running").ts(100).tid("t1").open().h("busy", 900_000, true).alive(false));
    assert_eq!(r.alive, Some(false));
    ck("17", &r, &[("safe_to_close", "1")]);
    assert_eq!(r.v.safe_to_close.why, "agent process gone");
}

#[test]
fn table_18_cua_tail() {
    let r = one(win("@1", "done").ts(100).tid("t1").ended(TurnState::Done, 300, "t1", "loud").cua());
    assert!(!r.work.cua_live);
    ck(
        "18",
        &r,
        &[
            ("show", "done"),
            ("motion", "0"),
            ("glyph", ""),
            ("pausable", "0"),
            ("safe_to_close", "1"),
            ("returned", "2"),
            ("working", "0"),
        ],
    );
}

#[test]
fn table_19_cua_live() {
    let r = one(win("@1", "running").ts(100).tid("t1").open().cua());
    ck("19", &r, &[("show", "working"), ("glyph", "cua"), ("motion", "1")]);
    assert!(r.v.working.why.contains("driving an app"));
}

#[test]
fn table_20_ask_while_work_out() {
    let mut b = win("@1", "needs-input")
        .ts(100)
        .tid("t1")
        .ended(TurnState::Done, 300, "t1", "loud")
        .gear()
        .since(900)
        .ask(AskKind::Ask, AskRaised::NeedsYou, false);
    b.row.ask_bg = "1".into();
    let r = one(b);
    ck(
        "20",
        &r,
        &[
            ("show", "needs-you"),
            ("loud", "1"),
            ("glyph", "gear"),
            ("working", "1"),
            // A raised ask (agent-needs-you) puts no dialog on screen: its own
            // work out makes it a PAUSE target (2026-12-05).
            ("dialog", "0"),
            ("pausable", "1"),
            ("stopped_for_pause", "0"),
            ("safe_to_close", "0"),
            ("final_for_spawn", "needs-input"),
            ("tint", "ask"),
        ],
    );
}

#[test]
fn table_21_done_plus_flag() {
    let r = one(win("@1", "done").ts(100).tid("t1").ended(TurnState::Done, 300, "t1", "loud").flag(290));
    ck(
        "21",
        &r,
        &[
            ("show", "paused"),
            ("returned", ""),
            ("safe_to_close", "0"),
            ("tint", ""),
            ("glyph", "paused"),
            ("final_for_spawn", "paused"),
            ("busy", "paused"),
        ],
    );
}

#[test]
fn table_22_done_plus_voided_flag() {
    let r = one(win("@1", "done").ts(100).tid("t1").ended(TurnState::Done, 300, "t1", "loud").flag(290).voided());
    ck("22", &r, &[("show", "done"), ("loud", "1"), ("returned", "2"), ("tint", "done"), ("safe_to_close", "1")]);
}

#[test]
fn table_23_limited() {
    let r = one(
        win("@1", "paused")
            .ts(100)
            .tid("t1")
            .ended(TurnState::Paused, 300, "t1", "limited")
            .limit("500 seven_day 300")
            .limit_flag(300),
    );
    assert_eq!(r.pause.flagged_at, None);
    ck(
        "23",
        &r,
        &[
            ("show", "limited"),
            ("glyph", "limit"),
            ("pausable", "0"),
            ("safe_to_close", "0"),
            ("final_for_spawn", "limited"),
            ("busy", "paused"),
            ("returned", ""),
        ],
    );
    assert_eq!(r.v.safe_to_close.why, "rate-limited: auto-resume pending");
    assert_eq!(r.v.pausable.why, "rate-limited");
}

#[test]
fn table_24_limited_resumed() {
    let r = one(win("@1", "running").ts(400).tid("t2").open().limit("500 seven_day 300"));
    ck("24", &r, &[("show", "working"), ("pausable", "1")]);
}

#[test]
fn table_25_wake_up_turn() {
    // TO t2 vs TE "150 t1 quiet": ids differ -> open.
    let mut b = win("@1", "running").ts(100).tid("t2").open();
    b.row.turn_end = "150 t1 quiet".into();
    let r = one(b);
    ck("25", &r, &[("show", "working"), ("working", "1")]);
}

#[test]
fn table_26_seen_done() {
    let r = one(win("@1", "idle").ts(100).tid("t1").ended(TurnState::Done, 300, "t1", "loud").detail_kind("done").seen());
    assert!(r.turn.seen && r.turn.state == TurnState::Done);
    ck("26", &r, &[("show", "idle"), ("returned", ""), ("tint", ""), ("safe_to_close", "1")]);
}

#[test]
fn table_27_kid_asking() {
    let m = fam(vec![
        held_parent("idle"),
        win("@2", "needs-input").ts(500).open().since(600).ask(AskKind::Perm, AskRaised::Gate, false).parent("@1"),
    ]);
    let (p, c) = (&m["@1"], &m["@2"]);
    assert_eq!(p.kids.asking, 1);
    assert_eq!(p.kids.ask.as_ref().map(|k| (k.window_id.as_str(), k.state.as_str())), Some(("@2", "needs-input")));
    ck("27P", p, &[("show", "working"), ("tint", "ask"), ("returned", ""), ("family_busy", "1")]);
    ck("27C", c, &[("returned", "1"), ("busy", "ask")]);
}

#[test]
fn table_28_kid_starting() {
    let fresh = fam(vec![win("@1", "idle"), win("@2", "").kid_since(950).parent("@1")]);
    ck("28a-C", &fresh["@2"], &[("busy", "starting"), ("show", "idle"), ("safe_to_close", "0")]);
    assert_eq!(fresh["@2"].v.show.why, "starting");
    ck("28a-P", &fresh["@1"], &[("family_busy", "1")]);
    assert_eq!(fresh["@1"].kids.running, 1, "starting counts as running");

    let old = fam(vec![win("@1", "idle"), win("@2", "").kid_since(900).parent("@1")]);
    ck("28b-C", &old["@2"], &[("busy", ""), ("show", "idle")]);
    ck("28b-P", &old["@1"], &[("family_busy", "0")]);

    // idle with no TS is also stateless.
    let idle = fam(vec![win("@1", "idle"), win("@2", "idle").kid_since(950).parent("@1")]);
    ck("28c-C", &idle["@2"], &[("busy", "starting")]);
}

#[test]
fn table_29_failed_root_and_child() {
    let root = one(win("@1", "failed").ts(100).state(TurnState::Failed));
    let exp = [("show", "failed"), ("loud", "1"), ("tint", "fail"), ("safe_to_close", "1"), ("returned", "0"), ("final_for_spawn", "failed")];
    ck("29root", &root, &exp);
    let m = fam(vec![win("@1", "idle"), win("@2", "failed").ts(100).state(TurnState::Failed).parent("@1")]);
    ck("29child", &m["@2"], &exp);
    // the parent's tint comes from kids.ask.
    assert_eq!(m["@1"].kids.ask.as_ref().map(|k| k.state.as_str()), Some("failed"));
    ck("29parent", &m["@1"], &[("tint", "fail"), ("show", "idle")]);
}

#[test]
fn table_30_done_child() {
    let m = fam(vec![win("@1", "idle"), win("@2", "done").ts(100).ended(TurnState::Done, 300, "t1", "loud").parent("@1")]);
    ck("30", &m["@2"], &[("show", "done"), ("returned", ""), ("tint", "done")]);
}

#[test]
fn table_31_quiet_held_then_drained() {
    let held = one(win("@1", "running").ts(100).tid("t1").ended(TurnState::Idle, 300, "t1", "quiet").held().gear());
    ck("31a", &held, &[("show", "working"), ("glyph", "gear")]);
    let drained = one(win("@1", "idle").ts(100).tid("t1").ended(TurnState::Idle, 300, "t1", "quiet"));
    ck("31b", &drained, &[("show", "idle"), ("returned", "")]);
}

#[test]
fn table_32_codex_no_ids() {
    // TE "300 - loud", TS 100: closed by epoch -> done.
    let r = one(win("@1", "running").kind("codex").ts(100).ended(TurnState::Done, 300, "-", "loud"));
    ck("32", &r, &[("show", "done"), ("working", "0"), ("returned", "2")]);
}

#[test]
fn table_33_missed_hook() {
    // [A3]: running, since 900, claude waiting at 905000.
    let r = one(
        win("@1", "running")
            .ts(100)
            .tid("t1")
            .open()
            .since(900)
            .h("waiting", 905_000, false)
            .ask(AskKind::Perm, AskRaised::Harness, false)
            .approx("A3"),
    );
    ck("33", &r, &[("show", "needs-you"), ("loud", "1"), ("final_for_spawn", "needs-input"), ("busy", "ask")]);
}

#[test]
fn table_34_family_walk() {
    // A cycle P<->C: no hang.
    let m = fam(vec![win("@1", "running").open().parent("@2"), win("@2", "running").open().parent("@1")]);
    assert_eq!(m["@1"].kids.total, 1);
    assert_eq!(m["@2"].kids.total, 1);
    ck("34cycle", &m["@1"], &[("working", "1")]);

    // Another session's child is not in D(w) (but is a direct child).
    let rows = vec![
        win("@1", "idle").row,
        win("@2", "running").session("other").parent("@1").row,
        win("@3", "running").parent("@1").row,
    ];
    let g = Graph::build(&rows);
    assert_eq!(g.descendants("@1"), vec!["@3".to_string()]);
    assert_eq!(g.children("@1").len(), 2);
    let m = fam(vec![
        win("@1", "idle"),
        win("@2", "running").open().session("other").parent("@1"),
        win("@3", "idle").parent("@1"),
    ]);
    ck("34xsess", &m["@1"], &[("family_busy", "0"), ("working", "0")]);

    // A chain of depth 40: D(root) stops at MAX_DEPTH.
    let mut chain = vec![win("@1", "idle")];
    for i in 2..=41 {
        chain.push(win(&format!("@{i}"), "idle").parent(&format!("@{}", i - 1)));
    }
    let rows: Vec<WindowRow> = chain.iter().map(|b| b.row.clone()).collect();
    let g = Graph::build(&rows);
    assert_eq!(g.descendants("@1").len(), MAX_DEPTH);
    assert_eq!(g.root("@41"), "@1");
    let m = fam(chain);
    assert_eq!(m["@1"].kids.total as usize, MAX_DEPTH);
    assert_eq!(m["@40"].kids.total, 1);
}

#[test]
fn table_35_plain_shell() {
    let r = one(shell("@1"));
    assert!(!r.tracked);
    ck("35", &r, &[("show", ""), ("safe_to_close", "1"), ("working", "0"), ("busy", ""), ("returned", "")]);
}

// ---------------------------------------------------------------------------
// Section 3.1: one case per row (rows 8.1 already covers are re-asserted
// here on their own terms).
// ---------------------------------------------------------------------------

#[test]
fn rule_a_mid_turn_then_paused_then_held() {
    // working until the Stop; paused at it; working + gear if own work out.
    let mid = one(win("@1", "running").ts(100).tid("t1").open().flag(200));
    let stop = one(win("@1", "paused").ts(100).tid("t1").ended(TurnState::Paused, 300, "t1", "paused").flag(200));
    let held = one(
        win("@1", "running").ts(100).tid("t1").ended(TurnState::Paused, 300, "t1", "paused").held().gear().h("busy", 400_000, true),
    );
    ck("3.1 a mid", &mid, &[("show", "working")]);
    ck("3.1 a stop", &stop, &[("show", "paused")]);
    ck("3.1 a held", &held, &[("show", "working"), ("glyph", "gear")]);
}

#[test]
fn rule_a_done_or_idle_plus_flag() {
    for (st, ts, case) in [("done", TurnState::Done, "done"), ("idle", TurnState::Idle, "idle")] {
        let r = one(win("@1", st).ts(100).tid("t1").ended(ts, 300, "t1", "loud").flag(290));
        ck(case, &r, &[("show", "paused"), ("returned", ""), ("safe_to_close", "0")]);
    }
}

#[test]
fn rule_a_stash_refuses_paused() {
    // in the saved RESUME set but otherwise idle: refused.
    let r = one(win("@1", "idle").ts(100).saved());
    ck("3.1 stash", &r, &[("show", "idle"), ("safe_to_close", "0")]);
    assert_eq!(r.v.safe_to_close.why, "paused: prefix P resumes it");
}

#[test]
fn rule_a_spawn_wait_on_paused_child_is_final() {
    let m = fam(vec![
        win("@1", "idle"),
        win("@2", "paused").ts(100).tid("t1").ended(TurnState::Paused, 300, "t1", "paused").parent("@1"),
    ]);
    assert_eq!(m["@2"].v.final_for_spawn.value, Some(Final::Paused));
}

#[test]
fn rule_b_turn_ended_work_out() {
    let r = one(win("@1", "running").ts(100).tid("t1").ended(TurnState::Done, 300, "t1", "loud").held().gear());
    ck("3.1 b", &r, &[("show", "working"), ("glyph", "gear"), ("pausable", "1"), ("returned", "")]);
}

#[test]
fn rule_c_blocked_stop() {
    let r = one(win("@1", "done").ts(100).tid("t1").open().h("busy", 301_000, true).approx("A1"));
    ck("3.1 c", &r, &[("working", "1"), ("pausable", "1"), ("safe_to_close", "0"), ("returned", ""), ("final_for_spawn", "")]);
}

#[test]
fn rule_d_a_parent_stops_its_kids() {
    let m = fam(vec![held_parent("idle"), win("@2", "running").open().parent("@1")]);
    ck("3.1 d parent", &m["@1"], &[("working", "1"), ("glyph", "gear"), ("pausable", "1"), ("paused_by_parent", "0")]);
    ck("3.1 d kid", &m["@2"], &[("pausable", "0"), ("paused_by_parent", "1")]);
}

#[test]
fn rule_d_only_the_top_of_a_family_is_the_keys() {
    // A grandchild works, nobody above it does: the top is told, and each
    // level stops the next.
    let m = fam(vec![win("@1", "idle"), win("@2", "idle").parent("@1"), win("@3", "running").ts(500).open().parent("@2")]);
    ck("top", &m["@1"], &[("pausable", "1"), ("paused_by_parent", "0"), ("stopped_for_pause", "0")]);
    ck("middle", &m["@2"], &[("pausable", "0"), ("paused_by_parent", "1"), ("stopped_for_pause", "0")]);
    ck("bottom", &m["@3"], &[("pausable", "0"), ("paused_by_parent", "1")]);
}

#[test]
fn rule_d_a_parent_that_gets_no_pause_leaves_its_kid_to_the_key() {
    // A dialog, a usage limit, asleep: nobody there to stop the kid.
    let gate = win("@1", "needs-input").ts(100).tid("t1").open().ask(AskKind::Perm, AskRaised::Gate, false);
    let kid = || win("@2", "running").ts(500).open().parent("@1");
    let m = fam(vec![gate, kid()]);
    ck("gate parent", &m["@1"], &[("pausable", "0")]);
    ck("gate kid", &m["@2"], &[("pausable", "1"), ("paused_by_parent", "0")]);
    let row = |id: &str, o: &[(&str, &str)]| prow(id, o);
    let busy = || row("@2", &[("@agent_state", "running"), ("@agent_kind", "codex"), ("@agent_turn_start", "500"), ("@agent_parent", "@1")]);
    let limited = row("@1", &[("@agent_state", "paused"), ("@agent_kind", "codex"), ("@agent_limit", "500 seven_day 300"), ("@agent_paused", "300")]);
    let m = derive_map(vec![limited, busy()], &[]);
    ck("limited parent", &m["@1"], &[("pausable", "0")]);
    ck("limited kid", &m["@2"], &[("pausable", "1"), ("paused_by_parent", "0")]);
}

#[test]
fn rule_d_a_parent_has_stopped_once_no_kid_runs() {
    // An asking kid has nothing to stop; a parent over only such kids is no target.
    let asking = win("@2", "needs-input").ts(500).open().ask(AskKind::Perm, AskRaised::Gate, false).parent("@1");
    let m = fam(vec![win("@1", "idle"), asking]);
    ck("asking kid", &m["@1"], &[("pausable", "0"), ("stopped_for_pause", "1")]);
    assert_eq!(m["@1"].v.pausable.why, "its subagents have nothing it could stop");
    // Nor at depth: the one between is busy only through the asking one.
    let m = fam(vec![
        win("@1", "idle"),
        win("@2", "idle").parent("@1"),
        win("@3", "needs-input").ts(500).open().ask(AskKind::Perm, AskRaised::Gate, false).parent("@2"),
    ]);
    for w in ["@1", "@2"] {
        ck("over an asking grandkid", &m[w], &[("pausable", "0"), ("paused_by_parent", "0"), ("stopped_for_pause", "1")]);
    }
}

#[test]
fn rule_d_work_under_an_agent_with_a_dialog_is_the_keys() {
    let gate = win("@2", "needs-input").ts(500).open().ask(AskKind::Perm, AskRaised::Gate, false).parent("@1");
    let m = fam(vec![win("@1", "idle"), gate, win("@3", "running").ts(500).open().parent("@2")]);
    ck("top", &m["@1"], &[("pausable", "0"), ("stopped_for_pause", "1")]);
    ck("gate", &m["@2"], &[("pausable", "0"), ("paused_by_parent", "0"), ("stopped_for_pause", "1")]);
    ck("below", &m["@3"], &[("pausable", "1"), ("paused_by_parent", "0")]);
}

#[test]
fn rule_d_a_kid_that_raised_its_ask_and_works_on_is_not_stopped() {
    let kid = win("@2", "running").ts(500).open().ask(AskKind::Perm, AskRaised::NeedsYou, false).parent("@1");
    let m = fam(vec![win("@1", "idle"), kid]);
    ck("raised kid", &m["@2"], &[("busy", "ask"), ("paused_by_parent", "1"), ("stopped_for_pause", "0")]);
    ck("its parent", &m["@1"], &[("pausable", "1"), ("stopped_for_pause", "0")]);
}

#[test]
fn rule_d_a_kid_just_started_is_its_parents_to_stop() {
    let m = fam(vec![win("@1", "idle"), win("@2", "").parent("@1").kid_since(NOW - 5)]);
    ck("starting", &m["@2"], &[("busy", "starting"), ("pausable", "0"), ("paused_by_parent", "1"), ("stopped_for_pause", "0")]);
    assert_eq!(m["@2"].v.paused_by_parent.why, "just started");
    ck("its parent", &m["@1"], &[("pausable", "1"), ("stopped_for_pause", "0")]);
}

#[test]
fn rule_d_a_parent_loop_has_no_top_so_each_is_the_keys() {
    let m = fam(vec![win("@1", "running").ts(1).open().parent("@2"), win("@2", "running").ts(1).open().parent("@1")]);
    ck("loop 1", &m["@1"], &[("pausable", "1"), ("paused_by_parent", "0")]);
    ck("loop 2", &m["@2"], &[("pausable", "1"), ("paused_by_parent", "0")]);
}

#[test]
fn rule_d_all_kids_paused_parent_paused() {
    let m = fam(vec![
        held_parent("idle"),
        win("@2", "paused").ts(500).ended(TurnState::Paused, 600, "t9", "paused").parent("@1"),
        win("@3", "idle").ts(500).saved().ended(TurnState::Idle, 600, "t8", "quiet").flag(590).parent("@1"),
    ]);
    // @3: idle turn + flag -> show paused -> busy paused.
    assert_eq!(m["@1"].kids.paused, 2);
    ck("3.1 d paused", &m["@1"], &[("show", "paused"), ("glyph", "paused")]);
}

#[test]
fn rule_e_permission_prompt() {
    let r = one(win("@1", "needs-input").ts(100).open().ask(AskKind::Perm, AskRaised::Gate, false));
    ck(
        "3.1 e perm",
        &r,
        &[
            ("show", "needs-you"),
            ("loud", "1"),
            ("working", "1"),
            ("pausable", "0"),
            ("safe_to_close", "0"),
            ("final_for_spawn", "needs-input"),
        ],
    );
}

#[test]
fn rule_e_seen_gate_still_returned() {
    let r = one(win("@1", "idle").ts(100).open().ask(AskKind::Perm, AskRaised::Gate, true));
    ck("3.1 e seen", &r, &[("show", "needs-you"), ("loud", "0"), ("returned", "1")]);
}

#[test]
fn rule_e_approved_gate_working() {
    let r = one(win("@1", "idle").ts(100).open().h("busy", 980_000, true).approx("A2"));
    ck("3.1 e approved", &r, &[("show", "working")]);
}

#[test]
fn rule_f_crash_alive_false_safe() {
    let r = one(win("@1", "running").ts(100).open().gear().h("busy", 900_000, true).alive(false));
    // step 1: show unchanged (working), but safe to close.
    ck("3.1 f", &r, &[("show", "working"), ("safe_to_close", "1")]);
}

#[test]
fn rule_cua_tail_ignored() {
    let r = one(win("@1", "idle").ts(100).cua());
    ck("3.1 cua tail", &r, &[("working", "0"), ("motion", "0"), ("glyph", ""), ("pausable", "0")]);
}

#[test]
fn rule_done_plus_cua() {
    let r = one(win("@1", "done").ts(100).ended(TurnState::Done, 300, "t1", "loud").cua());
    ck("3.1 done+cua", &r, &[("show", "done"), ("returned", "2"), ("safe_to_close", "1")]);
}

#[test]
fn rule_needs_input_plus_gear() {
    let r = one(win("@1", "needs-input").ts(100).open().gear().ask(AskKind::Perm, AskRaised::Gate, false));
    ck(
        "3.1 ask+gear",
        &r,
        &[
            ("show", "needs-you"),
            ("loud", "1"),
            ("glyph", "gear"),
            ("working", "1"),
            ("dialog", "1"),
            ("pausable", "0"),
            ("stopped_for_pause", "1"),
            ("safe_to_close", "0"),
        ],
    );
}

// ---------------------------------------------------------------------------
// Fixes of 2026-12-05 (pause-interrupt audit): quiet-restored done, live
// parents, loop roots, raised asks vs dialogs.
// ---------------------------------------------------------------------------

/// A quiet follow-up that restored an UNSEEN `done` (TE "<e> t2 quiet", S
/// done) still shows done, loud, returned 2: it stays in the jump queue and
/// agent-refresh (show=idle) leaves it alone.
#[test]
fn fix_quiet_restored_done_still_shows_done() {
    let r = one(win("@1", "done").ts(100).tid("t2").ended(TurnState::Done, 300, "t2", "quiet"));
    ck("quiet-restored done", &r, &[("show", "done"), ("loud", "1"), ("returned", "2"), ("tint", "done")]);
    assert!(!r.v.check_show("idle").truthy, "agent-refresh's show=idle must say no");
    // A quiet turn that ended idle (seen or held-then-drained) stays idle.
    let r = one(win("@1", "running").ts(100).tid("t2").ended(TurnState::Idle, 300, "t2", "quiet"));
    ck("quiet idle", &r, &[("show", "idle"), ("returned", "")]);
}

#[test]
fn pipeline_quiet_restored_done() {
    // The audit's case: @agent_since "<9h ago> done", TE "<e> t2 quiet".
    let now = 100_000;
    let since = (now - 9 * 3600).to_string();
    let since_v = format!("{since} done");
    let end = (now - 60).to_string();
    let te = format!("{end} t2 quiet");
    let rows = vec![prow(
        "@1",
        &[
            ("@agent_kind", "codex"),
            ("@agent_state", "done"),
            ("@agent_since", &since_v),
            ("@agent_turn_start", &since),
            ("@agent_turn_origin", "agent t2 @5"),
            ("@agent_turn_end", &te),
        ],
    )];
    let r = verdict::derive(&rows, &[], &Default::default(), now).remove(0);
    assert_eq!(r.turn.result.as_deref(), Some("quiet"));
    ck("p quiet-restored", &r, &[("show", "done"), ("loud", "1"), ("returned", "2")]);
}

/// A parent parked in stash (hidden), a home or with no state is not LIVE:
/// its done child is returned as a root, labelled as itself.
#[test]
fn fix_child_of_parked_parent_is_its_own_root() {
    let done_kid = |pairs: &[(&'static str, &'static str)]| {
        let mut v = vec![("@agent_state", "done"), ("@agent_kind", "codex"), ("@agent_turn_end", "300 - loud")];
        v.extend_from_slice(pairs);
        prow("@2", &v)
    };
    let parked = prow("@1", &[("session_name", "stash"), ("@space_hidden", "1"), ("@agent_state", "idle"), ("@agent_kind", "codex")]);
    let home = prow("@1", &[("@space_home", "1"), ("@agent_state", "idle"), ("@agent_kind", "codex")]);
    let stateless = prow("@1", &[("@agent_kind", "codex")]);
    for (case, p) in [("parked", parked), ("home", home), ("stateless", stateless)] {
        for link in ["@agent_parent", "@agent_child"] {
            let m = derive_map(vec![p.clone(), done_kid(&[(link, "@1")])], &[]);
            let c = &m["@2"];
            assert_eq!(c.family.parent, None, "{case} {link}");
            assert_eq!(c.family.root, "@2", "{case} {link}");
            ck(case, c, &[("show", "done"), ("returned", "2")]);
            assert_eq!(m["@1"].kids.total, 0, "{case} {link}");
        }
    }
    // A live parent keeps it (done child: its parent reports it).
    let m = derive_map(vec![prow("@1", &[("@agent_state", "idle"), ("@agent_kind", "codex")]), done_kid(&[("@agent_parent", "@1")])], &[]);
    assert_eq!(m["@2"].family.root, "@1");
    ck("live parent", &m["@2"], &[("returned", "")]);
}

/// A parent loop has no root: each window is its own (the old jump script,
/// test_agent_kids.py "A loop: no root, its own label").
#[test]
fn fix_loop_root_is_the_window_itself() {
    let m = fam(vec![
        win("@4", "failed").state(TurnState::Failed).parent("@5"),
        win("@5", "running").open().parent("@4"),
        win("@6", "running").open().parent("@4"),
    ]);
    assert_eq!(m["@4"].family.root, "@4");
    assert_eq!(m["@5"].family.root, "@5");
    assert_eq!(m["@6"].family.root, "@6", "a chain into a loop: no root either");
    ck("loop", &m["@4"], &[("show", "failed"), ("returned", "0")]);
}

/// An ask the agent raised with agent-needs-you (ask.raised needs-you) puts
/// no dialog on screen: a running turn or own work out with it is pausable;
/// with nothing running it is stopped and not pausable. A real dialog (gate
/// or harness) blocks pausing.
#[test]
fn fix_raised_ask_does_not_block_pause() {
    let raised = |b: B| {
        let mut b = b.since(900).ask(AskKind::Ask, AskRaised::NeedsYou, false);
        b.row.ask_bg = "1".into();
        b
    };
    // A wake-up turn running over the raised ask.
    let r = one(raised(win("@1", "needs-input").ts(100).tid("t2").open()));
    ck(
        "raised+turn",
        &r,
        &[("show", "needs-you"), ("working", "1"), ("dialog", "0"), ("pausable", "1"), ("stopped_for_pause", "0"), ("busy", "ask")],
    );
    assert!(r.v.dialog.why.contains("agent-needs-you"), "{}", r.v.dialog.why);
    // Nothing running: waiting on Mack only.
    let r = one(raised(win("@1", "needs-input").ts(100).tid("t1").ended(TurnState::Done, 300, "t1", "loud")));
    ck("raised idle", &r, &[("working", "0"), ("dialog", "0"), ("pausable", "0"), ("stopped_for_pause", "1")]);
    assert_eq!(r.v.pausable.why, "waiting on you, nothing running");
    assert_eq!(r.v.stopped_for_pause.why, "waiting on you");
    // Rate-limited and closed: still not pausable.
    let r = one(raised(win("@1", "needs-input").gear().limit("500 seven_day 300")));
    ck("raised limited", &r, &[("pausable", "0")]);
    // A real dialog: gate (from a subagent too) and a harness dialog.
    let mut g = win("@1", "needs-input").ts(100).open().ask(AskKind::Perm, AskRaised::Gate, false);
    if let Some(a) = g.rec.ask.as_mut() {
        a.from = "agent-7".into();
        a.detail = "Bash: ls".into();
    }
    let r = one(g);
    ck("gate", &r, &[("dialog", "1"), ("pausable", "0"), ("stopped_for_pause", "1")]);
    assert_eq!(r.v.dialog.why, "permission prompt from subagent agent-7: Bash: ls");
    let r = one(win("@1", "running").ts(100).open().ask(AskKind::Perm, AskRaised::Harness, false).approx("A3"));
    ck("harness", &r, &[("dialog", "1"), ("pausable", "0")]);
    let r = one(win("@1", "running").ts(100).open());
    ck("no ask", &r, &[("dialog", "0"), ("pausable", "1")]);
    assert_eq!(r.v.dialog.why, "no dialog");
    let j = r.v.to_json();
    assert_eq!(j.get("dialog").and_then(|d| d.get("value")).and_then(|v| v.as_bool()), Some(false));
}

/// A raised ask end to end. TE.id != TO.id alone never opens the turn: only
/// Claude's own status busy (a wake-up turn running over the ask) does, or
/// own work out (gear) makes it pausable. Waiting on Mack only: not working,
/// not pausable, stopped.
#[test]
fn pipeline_raised_ask_wake_up_turn() {
    let raised = |kind: &'static str, to: &'static str, te: &'static str, extra: &[(&'static str, &'static str)]| {
        let mut v = vec![
            ("@agent_state", "needs-input"),
            ("@agent_kind", kind),
            ("@agent_ask_bg", "1"),
            ("@agent_ask_from", "main"),
            ("@agent_detail_kind", "ask"),
            ("@agent_detail", "Desk section?"),
            ("@agent_since", "900 needs-input"),
            ("@agent_turn_start", "100"),
            ("@agent_turn_origin", to),
            ("@agent_turn_end", te),
        ];
        v.extend_from_slice(extra);
        let mut r = prow("@1", &v);
        r.panes = vec![agent_state::tmux::Pane { id: "%1".into(), index: 0, active: true, dash: false, pid: Some(4001) }];
        r
    };
    let one_h = |row: WindowRow, h: Option<HarnessRec>| -> Record {
        let hs: Vec<HarnessRec> = h.into_iter().collect();
        derive_map(vec![row], &hs).remove("@1").unwrap()
    };
    let waiting = [("show", "needs-you"), ("working", "0"), ("dialog", "0"), ("pausable", "0"), ("stopped_for_pause", "1")];
    // The Stop that raised it: closed, nothing running.
    let r = one_h(raised("claude", "user t1 -", "300 t1 loud", &[]), Some(hrec("@1", "idle", 300_000, true)));
    assert!(!r.turn.open);
    ck("p raised", &r, &waiting);
    // (a) Claude split-case raise: TO t1, TE t2 (loud / quiet), Claude idle.
    for te in ["300 t2 loud", "300 t2 quiet"] {
        let r = one_h(raised("claude", "user t1 -", te, &[]), Some(hrec("@1", "idle", 300_000, true)));
        assert!(!r.turn.open, "(a) {te}");
        ck("p split-case", &r, &waiting);
    }
    // (b) An Esc'd Claude wake-up over the ask: TO t2, TE t1, Claude idle /
    // no session file.
    let r = one_h(raised("claude", "agent t2 -", "300 t1 loud", &[]), Some(hrec("@1", "idle", 500_000, true)));
    ck("p esc'd wake-up", &r, &waiting);
    let r = one_h(raised("claude", "agent t2 -", "300 t1 loud", &[]), None);
    ck("p esc'd wake-up, no H", &r, &waiting);
    // The legitimate case: a wake-up turn running over it, Claude busy.
    let r = one_h(raised("claude", "agent t2 -", "300 t1 loud", &[]), Some(hrec("@1", "busy", 500_000, true)));
    assert!(r.turn.open);
    ck("p raised+wake", &r, &[("show", "needs-you"), ("working", "1"), ("dialog", "0"), ("pausable", "1"), ("stopped_for_pause", "0")]);
    // No harness signal (codex): ids apart stays closed...
    let r = one_h(raised("codex", "agent t2 @7", "300 t1 loud", &[]), None);
    assert!(!r.turn.open);
    ck("p codex ids apart", &r, &waiting);
    // ...but its own work out (gear) makes it pausable.
    let r = one_h(raised("codex", "agent t2 @7", "300 t1 loud", &[("@agent_workflow", "wf")]), None);
    ck("p codex gear", &r, &[("working", "1"), ("dialog", "0"), ("pausable", "1"), ("stopped_for_pause", "0")]);
    // ...and with codex's own H (its record + rollout, 2026-12-14): the
    // wake-up turn running over the ask reads open, exactly as Claude's.
    let cx = |status: &str| HarnessRec { tool: harness::CODEX.into(), ..hrec("@1", status, 500_000, true) };
    let r = one_h(raised("codex", "agent t2 @7", "300 t1 loud", &[]), Some(cx("busy")));
    assert!(r.turn.open);
    ck("p codex raised+wake", &r, &[("show", "needs-you"), ("working", "1"), ("dialog", "0"), ("pausable", "1"), ("stopped_for_pause", "0")]);
    let r = one_h(raised("codex", "agent t2 @7", "300 t1 loud", &[]), Some(cx("idle")));
    assert!(!r.turn.open);
    ck("p codex raised, idle", &r, &waiting);
    // A Claude session file never answers for a codex window.
    let r = one_h(raised("codex", "agent t2 @7", "300 t1 loud", &[]), Some(hrec("@1", "busy", 500_000, true)));
    assert!(!r.turn.open);
}

#[test]
fn rule_gear_vs_paused_exclusive() {
    // A paused-turn window whose own gear is out: gear, never paused.
    let r = one(win("@1", "paused").ts(100).ended(TurnState::Paused, 300, "t1", "paused").gear());
    ck("3.1 gear/paused", &r, &[("glyph", "gear"), ("show", "working")]);
    // (the invariant itself is checked in every `ck`.)
}

#[test]
fn rule_done_flag_and_space_dot_share_tint() {
    let flagged = one(win("@1", "done").ts(100).ended(TurnState::Done, 300, "t1", "loud").flag(290));
    let plain = one(win("@1", "done").ts(100).ended(TurnState::Done, 300, "t1", "loud"));
    ck("3.1 tint flagged", &flagged, &[("tint", "")]);
    ck("3.1 tint done", &plain, &[("tint", "done")]);
}

#[test]
fn rule_press_age_is_600s() {
    assert_eq!(agent_state::publish::PRESS_TTL, 600.0);
}

#[test]
fn rule_family_busy_over_busy() {
    // each busy value of a kid makes the family busy; "" does not.
    for (kid, want) in [
        (win("@2", "running").open().parent("@1"), "1"),
        (win("@2", "needs-input").open().ask(AskKind::Perm, AskRaised::Gate, false).parent("@1"), "1"),
        (win("@2", "paused").ended(TurnState::Paused, 300, "t1", "paused").parent("@1"), "1"),
        (win("@2", "").kid_since(990).parent("@1"), "1"),
        (win("@2", "idle").ts(100).parent("@1"), "0"),
    ] {
        let m = fam(vec![win("@1", "idle"), kid]);
        ck("3.1 family_busy", &m["@1"], &[("family_busy", want)]);
    }
    // a grandchild counts too (D(w), not only children); the idle middle
    // window held by it is busy `run` as well.
    let m = fam(vec![win("@1", "idle"), win("@2", "idle").ts(100).parent("@1"), win("@3", "running").open().parent("@2")]);
    ck("3.1 grandchild", &m["@1"], &[("family_busy", "1")]);
    assert_eq!(m["@1"].v.family_busy.why, "2 subagents busy (2 working, 0 asking, 0 paused, 0 starting)");
    // only the grandchild busy: a paused grandchild under an idle child.
    let m = fam(vec![
        win("@1", "idle"),
        win("@2", "idle").ts(100).parent("@1"),
        win("@3", "paused").ended(TurnState::Paused, 300, "t1", "paused").parent("@2"),
    ]);
    assert_eq!(m["@1"].v.family_busy.why, "1 subagent busy (0 working, 0 asking, 1 paused, 0 starting)");
}

// ---------------------------------------------------------------------------
// Helpers of section 3 / 4 that the table does not reach.
// ---------------------------------------------------------------------------

#[test]
fn kids_ask_rank() {
    // unseen before seen, failed before needs-you, oldest since, lowest id.
    let m = fam(vec![
        win("@1", "idle"),
        win("@5", "needs-input").open().since(100).ask(AskKind::Perm, AskRaised::Gate, true).parent("@1"),
        win("@4", "needs-input").open().since(300).ask(AskKind::Perm, AskRaised::Gate, false).parent("@1"),
        win("@3", "failed").since(400).state(TurnState::Failed).parent("@1"),
        win("@2", "failed").since(400).state(TurnState::Failed).parent("@1"),
    ]);
    assert_eq!(m["@1"].kids.ask.as_ref().unwrap().window_id, "@2");
    let m = fam(vec![
        win("@1", "idle"),
        win("@5", "needs-input").open().since(100).ask(AskKind::Perm, AskRaised::Gate, false).parent("@1"),
        win("@4", "needs-input").open().since(300).ask(AskKind::Perm, AskRaised::Gate, false).parent("@1"),
    ]);
    assert_eq!(m["@1"].kids.ask.as_ref().unwrap().window_id, "@5", "oldest since first");
    let m = fam(vec![
        win("@1", "idle"),
        win("@5", "needs-input").open().since(100).ask(AskKind::Perm, AskRaised::Gate, true).parent("@1"),
        win("@4", "needs-input").open().since(300).ask(AskKind::Perm, AskRaised::Gate, false).parent("@1"),
    ]);
    assert_eq!(m["@1"].kids.ask.as_ref().unwrap().window_id, "@4", "unseen first");
}

#[test]
fn check_show_and_by_name() {
    let r = one(win("@1", "done").ts(100).ended(TurnState::Done, 300, "t1", "loud"));
    assert!(r.v.check_show("idle,done").truthy);
    assert!(!r.v.check_show("idle,working").truthy);
    assert_eq!(r.v.check_show("done").value, "done");
    let s = one(shell("@1"));
    assert!(s.v.check_show("idle,").truthy, "an empty item matches show \"\"");
    assert!(r.v.by_name("nope").is_none());
    let o = r.v.by_name("returned").unwrap();
    assert_eq!((o.value.as_str(), o.truthy), ("2", true));
    let o = r.v.by_name("final_for_spawn").unwrap();
    assert_eq!((o.value.as_str(), o.truthy), ("done", true));
    let o = r.v.by_name("working").unwrap();
    assert_eq!((o.value.as_str(), o.truthy), ("0", false));
    let j = r.v.to_json();
    assert_eq!(j.get("returned").and_then(|o| o.get("value")).and_then(|v| v.as_f64()), Some(2.0));
    assert_eq!(j.get("tint").and_then(|v| v.as_str()), Some("done"));
    let w = one(win("@1", "running").open());
    assert_eq!(w.v.to_json().get("final_for_spawn").and_then(|o| o.get("value")), Some(&agent_state::json::Value::Null));
}

#[test]
fn deep_caffeinate() {
    let idle = one(win("@1", "idle").ts(100).h("idle", 900_000, false));
    let mut set = HashSet::new();
    assert!(safe_to_close_deep(&idle, &set).value);
    set.insert(4242);
    let d = safe_to_close_deep(&idle, &set);
    assert_eq!((d.value, d.why.as_str()), (false, "Claude holds caffeinate"));
    let gone = one(win("@1", "idle").ts(100).h("idle", 900_000, false).alive(false));
    assert!(safe_to_close_deep(&gone, &set).value, "agent process gone wins");
    let working = one(win("@1", "running").open().h("busy", 900_000, true));
    assert_eq!(safe_to_close_deep(&working, &set), working.v.safe_to_close);
}

// ---------------------------------------------------------------------------
// The 8.1 inputs end to end through `verdict::derive` (record.rs, input.rs,
// harness.rs).
// ---------------------------------------------------------------------------

fn row(pairs: &[(&str, &str)]) -> WindowRow {
    WindowRow::from_pairs(pairs)
}

/// A row in session "s" at index N of `@N`, plus `pairs`.
fn prow(id: &str, pairs: &[(&str, &str)]) -> WindowRow {
    let i = idx(id).to_string();
    let mut all: Vec<(&str, &str)> = vec![("window_id", id), ("session_name", "s"), ("window_index", &i)];
    all.extend_from_slice(pairs);
    row(&all)
}

/// A claude session file for window `id` (pane %N), status at `at_ms`.
fn hrec(id: &str, status: &str, at_ms: i64, alive: bool) -> HarnessRec {
    let n = idx(id);
    HarnessRec {
        path: format!("/sessions/{n}.json").into(),
        pid: Some(4000 + n as i32),
        session_id: format!("sess-{n}"),
        tmux_session: "s".into(),
        window_id: id.into(),
        pane_id: format!("%{n}"),
        status: status.into(),
        status_at_ms: Some(at_ms),
        updated_at_ms: Some(at_ms),
        alive,
        ..HarnessRec::default()
    }
}

/// 8.1 case 7 end to end: done, TE 300, claude busy at 299000 ms, now 301
/// -> done, loud, returned 2. A stale busy (older than TE, < 3 s after it)
/// must not open the turn [A1] nor count as `work.own`.
#[test]
fn pipeline_07_stop_race() {
    let mut r = prow(
        "@1",
        &[
            ("@agent_kind", "claude"),
            ("@agent_state", "done"),
            ("@agent_turn_start", "100"),
            ("@agent_turn_origin", "user t1"),
            ("@agent_turn_end", "300 t1 loud"),
        ],
    );
    r.panes = vec![agent_state::tmux::Pane { id: "%1".into(), index: 0, active: true, dash: false, pid: Some(4001) }];
    let recs = verdict::derive(&[r], &[hrec("@1", "busy", 299_000, true)], &Default::default(), 301);
    assert!(recs[0].harness_record.is_some(), "H joined");
    assert!(!recs[0].turn.open, "no A1");
    ck("p7", &recs[0], &[("show", "done"), ("loud", "1"), ("returned", "2")]);
}

/// STOP SETTLE (record.rs, 2026-12-08): a turn that ends while the agent is
/// not finished must never flash done / NEEDS YOU. Each sequence is the
/// tmux options as the hooks leave them, read at the seconds after the Stop
/// (TE = 1000), the way `agent-status serve` reads them.
#[test]
fn pipeline_stop_settle_no_false_done() {
    let at = |pairs: &[(&str, &str)], h: Option<HarnessRec>, now: i64| -> Record {
        let mut r = prow("@1", pairs);
        r.panes = vec![agent_state::tmux::Pane { id: "%1".into(), index: 0, active: true, dash: false, pid: Some(4001) }];
        let hs: Vec<HarnessRec> = h.into_iter().collect();
        verdict::derive(&[r], &hs, &Default::default(), now).remove(0)
    };
    let working = [("show", "working"), ("working", "1"), ("returned", ""), ("tint", ""), ("loud", "0"), ("stopped_for_pause", "0")];
    let finished = [("show", "done"), ("working", "0"), ("returned", "2"), ("tint", "done"), ("loud", "1")];

    // (1) A TURN THAT ENDS WITH A QUEUED WAKE ABOUT TO START (window @76 /
    // @47 / @9, 2026-12-08): a subagent's hand-back was queued while the
    // turn wrote its reply; the detectors counted its notification as
    // delivered, so the Stop wrote `done`, loud. The next turn's
    // UserPromptSubmit lands ~0.3 s later. Claude's status still the busy
    // it wrote at turn start (stamped before TE).
    let stop = [
        ("@agent_kind", "claude"),
        ("@agent_state", "done"),
        ("@agent_turn_start", "900"),
        ("@agent_turn_origin", "user t1 -"),
        ("@agent_turn_end", "1000 t1 loud"),
        ("@agent_detail_kind", "done"),
    ];
    let mut queued = stop.to_vec();
    queued.push(("@agent_turn_next", "1000 t1"));
    let stale_busy = || Some(hrec("@1", "busy", 900_500, true));
    // The flash, as it was: no marker -> done, loud, NEEDS YOU (returned 2).
    ck("q before fix", &at(&stop, stale_busy(), 1000), &finished);
    // With the Stop's own verdict: working through the gap.
    for now in [1000, 1001, 1002, 1004] {
        let r = at(&queued, stale_busy(), now);
        assert!(r.turn.open, "queued, +{}s", now - 1000);
        ck("q settle", &r, &working);
        assert_eq!(r.v.show.why, "turn running (next queued)");
    }
    // The next turn's UserPromptSubmit: running, TO t2 - an ordinary open turn.
    let mut next = queued.clone();
    next.retain(|(k, _)| *k != "@agent_state" && *k != "@agent_turn_origin");
    next.extend([("@agent_state", "running"), ("@agent_turn_origin", "agent t2 -")]);
    ck("q next turn", &at(&next, stale_busy(), 1001), &working);
    // No UserPromptSubmit at all (Mack's queued prompt ran its hook mid-turn):
    // past the window Claude's own busy carries it ([A1], 3 s rule)...
    ck("q no UPS, A1", &at(&queued, stale_busy(), 1006), &working);
    // ...and a marker that was wrong (nothing ran: Claude idle after TE)
    // costs the finish only the window: done again from TE + STOP_SETTLE.
    let idle_after = || Some(hrec("@1", "shell", 1000_400, true));
    ck("q wrong, in window", &at(&queued, idle_after(), 1004), &working);
    ck("q wrong, after", &at(&queued, idle_after(), 1000 + agent_state::record::STOP_SETTLE), &finished);
    // Claude's split case: the queued prompt's hook already moved TO to t2,
    // so TE t1 != TO t2 while the Stop wrote `done` under it.
    let mut split = queued.clone();
    split.retain(|(k, _)| *k != "@agent_turn_origin");
    split.push(("@agent_turn_origin", "user t2 -"));
    ck("q split", &at(&split, idle_after(), 1001), &working);
    // Viewed: the Stop wrote idle (a quiet restore or Mack looking): working
    // through the gap too (was `idle` for the whole next turn on @76).
    let mut viewed = queued.clone();
    viewed.retain(|(k, _)| *k != "@agent_state");
    viewed.push(("@agent_state", "idle"));
    ck("q viewed", &at(&viewed, idle_after(), 1001), &working);
    // The marker must name THIS turn end: an older one is ignored.
    let mut old = stop.to_vec();
    old.push(("@agent_turn_next", "990 t0"));
    ck("q other TE", &at(&old, idle_after(), 1001), &finished);
    // A paused turn end stays paused (the indicator writes no marker there;
    // nor does agent-state honor one).
    let mut paused = queued.clone();
    paused.retain(|(k, _)| *k != "@agent_turn_end" && *k != "@agent_state");
    paused.extend([("@agent_state", "paused"), ("@agent_turn_end", "1000 t1 paused")]);
    ck("q paused", &at(&paused, idle_after(), 1001), &[("show", "paused")]);

    // (2) A TURN THAT ENDS WITH WORK STILL OUT: the Stop held `running` for
    // a background task (@agent_bg_owner) before the watcher's gear lit
    // (asked only once Claude reads idle: a tick and an agent-bg-pending
    // fork after the Stop). Claude's status: shell after TE.
    let held = [
        ("@agent_kind", "claude"),
        ("@agent_state", "running"),
        ("@agent_turn_start", "900"),
        ("@agent_turn_origin", "user t1 -"),
        ("@agent_turn_end", "1000 t1 loud"),
        ("@agent_bg_owner", "user"),
        ("@agent_detail_kind", "done"),
    ];
    for now in [1000, 1001, 1002, 1004] {
        let r = at(&held, idle_after(), now);
        assert!(!r.turn.open && r.work.own && r.work.held, "held, +{}s", now - 1000);
        ck("h settle", &r, &working);
        assert_eq!(r.v.show.why, "own background work out (Stop held)");
    }
    // The gear lands: working as before, by the gear.
    let mut geared = held.to_vec();
    geared.push(("@agent_workflow", "1"));
    let r = at(&geared, idle_after(), 1002);
    ck("h gear", &r, &working);
    assert_eq!(r.v.show.why, "own background work out");
    ck("h gear later", &at(&geared, idle_after(), 1060), &working);
    // The work drained within the window and the gear never lit: done from
    // TE + STOP_SETTLE (the cost), exactly as before the fix after it.
    ck("h drained", &at(&held, idle_after(), 1000 + agent_state::record::STOP_SETTLE), &finished);
    // A Stop that was NOT held (no @agent_bg_owner): finished at once - a
    // genuinely finished agent is never delayed.
    let mut plain = held.to_vec();
    plain.retain(|(k, _)| *k != "@agent_bg_owner");
    ck("h not held", &at(&plain, idle_after(), 1000), &finished);
    // A Stop held FOR its children (@agent_kids_hold) is not its own work:
    // no settle, so show rule 5 decides it (a 5 s "working, gear" flash
    // before `paused` was the regression).
    let mut for_kids = held.to_vec();
    for_kids.push(("@agent_kids_hold", "1"));
    let r = at(&for_kids, idle_after(), 1001);
    assert!(r.settle != agent_state::record::Settle::Held && !r.work.own, "held for kids is not own work");
    assert_ne!(r.v.show.why, "own background work out (Stop held)");
}

fn derive_map(rows: Vec<WindowRow>, hs: &[HarnessRec]) -> HashMap<String, Record> {
    verdict::derive(&rows, hs, &Default::default(), NOW).into_iter().map(|r| (r.window_id.clone(), r)).collect()
}

fn d1(pairs: &[(&str, &str)]) -> Record {
    derive_map(vec![prow("@1", pairs)], &[]).remove("@1").unwrap()
}

#[test]
fn pipeline_mid_turn_paused_and_done_flag() {
    let r = d1(&[("@agent_state", "running"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1"), ("@agent_paused", "200")]);
    ck("p1", &r, &[("show", "working"), ("pausable", "1"), ("stopped_for_pause", "0"), ("safe_to_close", "0"), ("final_for_spawn", "")]);
    let r = d1(&[("@agent_state", "paused"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1"), ("@agent_turn_end", "300 t1 paused")]);
    ck("p2", &r, &[("show", "paused"), ("pausable", "0"), ("stopped_for_pause", "1"), ("busy", "paused"), ("final_for_spawn", "paused"), ("glyph", "paused")]);
    let r = d1(&[("@agent_state", "done"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1"), ("@agent_turn_end", "300 t1 loud"), ("@agent_paused", "290")]);
    ck("p21", &r, &[("show", "paused"), ("returned", ""), ("safe_to_close", "0")]);
    let r = d1(&[("@agent_state", "done"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1"), ("@agent_turn_end", "300 t1 loud"), ("@agent_paused", "290"), ("@agent_pause_voided", "1")]);
    ck("p22", &r, &[("show", "done"), ("returned", "2")]);
}

#[test]
fn pipeline_turn_over_work_out_and_quiet() {
    let r = d1(&[("@agent_state", "running"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1"), ("@agent_turn_end", "300 t1 loud"), ("@agent_workflow", "wf"), ("@agent_bg_owner", "user")]);
    assert_eq!(r.turn.state, TurnState::Done);
    ck("p5", &r, &[("show", "working"), ("glyph", "gear"), ("pausable", "1"), ("returned", "")]);
    let r = d1(&[("@agent_state", "running"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t2"), ("@agent_turn_end", "150 t1 quiet")]);
    ck("p25", &r, &[("show", "working")]);
    let r = d1(&[("@agent_state", "running"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_end", "300 - loud")]);
    ck("p32", &r, &[("show", "done"), ("working", "0")]);
    let r = d1(&[("@agent_state", "idle"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1"), ("@agent_turn_end", "300 t1 loud"), ("@agent_detail_kind", "done")]);
    ck("p26", &r, &[("show", "idle"), ("returned", "")]);
}

#[test]
fn pipeline_gates() {
    let r = d1(&[("@agent_state", "needs-input"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_detail_kind", "perm"), ("@agent_ask_from", "main"), ("@agent_since", "900")]);
    ck("p12", &r, &[("show", "needs-you"), ("loud", "1"), ("tint", "ask"), ("working", "1"), ("pausable", "0"), ("safe_to_close", "0"), ("busy", "ask"), ("returned", "1"), ("final_for_spawn", "needs-input")]);
    let r = d1(&[("@agent_state", "idle"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_pending", "970")]);
    ck("p16a", &r, &[("show", "needs-you"), ("loud", "0"), ("returned", "1")]);
    let r = d1(&[("@agent_state", "idle"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_pending", "300")]);
    ck("p16b", &r, &[("show", "idle")]);
    let r = d1(&[("@agent_state", "needs-input"), ("@agent_kind", "codex"), ("@agent_ask_bg", "1"), ("@agent_workflow", "wf"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1"), ("@agent_turn_end", "300 t1 loud"), ("@agent_since", "900")]);
    ck("p20", &r, &[("show", "needs-you"), ("loud", "1"), ("glyph", "gear"), ("working", "1"), ("dialog", "0"), ("pausable", "1"), ("safe_to_close", "0")]);
}

#[test]
fn pipeline_limit_cua_failed_shell() {
    let r = d1(&[("@agent_state", "paused"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_limit", "500 seven_day 300"), ("@agent_paused", "300")]);
    assert_eq!(r.pause.flagged_at, None);
    ck("p23", &r, &[("show", "limited"), ("glyph", "limit"), ("pausable", "0"), ("safe_to_close", "0"), ("final_for_spawn", "limited")]);
    let r = d1(&[("@agent_state", "done"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1"), ("@agent_turn_end", "300 t1 loud"), ("@agent_cua", "1")]);
    ck("p18", &r, &[("show", "done"), ("motion", "0"), ("glyph", ""), ("pausable", "0"), ("safe_to_close", "1"), ("returned", "2")]);
    let r = d1(&[("@agent_state", "running"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_cua", "1")]);
    ck("p19", &r, &[("show", "working"), ("glyph", "cua")]);
    let r = d1(&[("@agent_state", "failed"), ("@agent_kind", "codex")]);
    ck("p29", &r, &[("show", "failed"), ("tint", "fail"), ("safe_to_close", "1"), ("returned", "0"), ("final_for_spawn", "failed")]);
    let r = d1(&[]);
    assert!(!r.tracked);
    ck("p35", &r, &[("show", ""), ("safe_to_close", "1"), ("working", "0")]);
}

#[test]
fn pipeline_a_saved_subagent_at_work_holds_its_target() {
    // The parent got a dialog right after the PAUSE: it stops nobody now, but
    // the pause is not over while the subagent it was to stop works.
    let gate = || prow("@1", &[("@agent_state", "needs-input"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_detail_kind", "perm"), ("@agent_ask_from", "main"), ("@agent_since", "900"), ("start_time", "400")]);
    let kid = |state: &'static str| prow("@2", &[("@agent_state", state), ("@agent_kind", "codex"), ("@agent_turn_start", "500"), ("@agent_parent", "@1"), ("start_time", "400")]);
    let files = |at: f64, root: &str| PauseFiles {
        paused: parse_paused(&format!(r#"{{"paused_at":{at},"targets":[{{"window_id":"@1"}}],"kids":[{{"window_id":"@2","root":"{root}"}}]}}"#)),
        ..PauseFiles::default()
    };
    let start = 400.0;
    let run = |state, f: PauseFiles| verdict::derive(&[gate(), kid(state)], &[], &f, NOW).into_iter().find(|r| r.window_id == "@1").unwrap();
    let held = run("running", files(start, "@1"));
    ck("held", &held, &[("stopped_for_pause", "0"), ("pausable", "0"), ("dialog", "1")]);
    assert_eq!(held.v.stopped_for_pause.why, "1 subagent still working");
    ck("the subagent stopped", &run("paused", files(start, "@1")), &[("stopped_for_pause", "1")]);
    ck("another target's", &run("running", files(start, "@9")), &[("stopped_for_pause", "1")]);
    ck("no pause", &run("running", PauseFiles::default()), &[("stopped_for_pause", "1")]);
    ck("another server's pause", &run("running", files(start - 1.0, "@1")), &[("stopped_for_pause", "1")]);
}

#[test]
fn pipeline_families() {
    let p = |extra: &[(&'static str, &'static str)]| {
        let mut v = vec![
            ("@agent_state", "running"),
            ("@agent_kind", "codex"),
            ("@agent_turn_start", "100"),
            ("@agent_turn_origin", "user t1"),
            ("@agent_turn_end", "300 t1 loud"),
            ("@agent_kids_hold", "1"),
            ("@agent_workflow", "wf"),
        ];
        v.extend_from_slice(extra);
        prow("@1", &v)
    };
    // 8: held parent, kid running.
    let m = derive_map(vec![p(&[]), prow("@2", &[("@agent_state", "running"), ("@agent_kind", "codex"), ("@agent_turn_start", "500"), ("@agent_parent", "@1")])], &[]);
    ck("p8P", &m["@1"], &[("show", "working"), ("pausable", "1"), ("family_busy", "1")]);
    ck("p8C", &m["@2"], &[("pausable", "0"), ("paused_by_parent", "1")]);
    // 10: all kids paused.
    let m = derive_map(
        vec![p(&[]), prow("@2", &[("@agent_state", "paused"), ("@agent_kind", "codex"), ("@agent_turn_start", "500"), ("@agent_turn_end", "600 - paused"), ("@agent_parent", "@1")])],
        &[],
    );
    ck("p10P", &m["@1"], &[("show", "paused"), ("glyph", "paused"), ("stopped_for_pause", "1")]);
    // 10, the Stop that held it just now (within STOP_SETTLE, @agent_bg_owner
    // set as the indicator writes it for a kids hold): still paused, never
    // the "own background work out (Stop held)" working of a settle.
    let fresh = vec![
        ("@agent_state", "running"),
        ("@agent_kind", "claude"),
        ("@agent_turn_start", "900"),
        ("@agent_turn_origin", "user t1 -"),
        ("@agent_turn_end", "999 t1 loud"),
        ("@agent_kids_hold", "1"),
        ("@agent_bg_owner", "user"),
    ];
    let m = derive_map(
        vec![prow("@1", &fresh), prow("@2", &[("@agent_state", "paused"), ("@agent_kind", "codex"), ("@agent_turn_start", "500"), ("@agent_turn_end", "600 - paused"), ("@agent_parent", "@1")])],
        &[],
    );
    ck("p10P held now", &m["@1"], &[("show", "paused"), ("glyph", "paused")]);
    // 27: kid asking.
    let m = derive_map(vec![p(&[]), prow("@2", &[("@agent_state", "needs-input"), ("@agent_kind", "codex"), ("@agent_parent", "@1"), ("@agent_since", "600")])], &[]);
    ck("p27P", &m["@1"], &[("show", "working"), ("tint", "ask"), ("returned", "")]);
    ck("p27C", &m["@2"], &[("returned", "1")]);
    // 28: kid starting / not.
    for (since, busy, fb) in [("950", "starting", "1"), ("900", "", "0")] {
        let m = derive_map(
            vec![prow("@1", &[("@agent_state", "idle"), ("@agent_kind", "codex")]), prow("@2", &[("@agent_parent", "@1"), ("@agent_kid_since", since)])],
            &[],
        );
        ck("p28C", &m["@2"], &[("busy", busy)]);
        ck("p28P", &m["@1"], &[("family_busy", fb)]);
    }
    // 30: done child not returned.
    let m = derive_map(
        vec![prow("@1", &[("@agent_state", "idle"), ("@agent_kind", "codex")]), prow("@2", &[("@agent_state", "done"), ("@agent_kind", "codex"), ("@agent_turn_end", "300 - loud"), ("@agent_parent", "@1")])],
        &[],
    );
    ck("p30", &m["@2"], &[("show", "done"), ("returned", "")]);
    // ordering: session then window_index.
    let recs = verdict::derive(
        &[prow("@3", &[("session_name", "b")]), prow("@2", &[("session_name", "a"), ("window_index", "9")]), prow("@1", &[("session_name", "a")])],
        &[],
        &Default::default(),
        NOW,
    );
    let ids: Vec<&str> = recs.iter().map(|r| r.window_id.as_str()).collect();
    assert_eq!(ids, vec!["@1", "@2", "@3"]);
}

#[test]
fn pipeline_kids_paused_without_drain() {
    // Rule 5 for a parent held for its kids, every one of them paused: the
    // held `running` reads exactly as the watcher's old PAUSED DRAIN (raw
    // `paused` written over it) did, for a loud AND a quiet turn end (an
    // agent-originated turn: turn.state idle, held). Every verdict value but
    // show's why matches.
    let parent = |raw: &'static str, verdict: &str, extra: &[(&'static str, &'static str)]| {
        let (origin, te, result) = match verdict {
            "quiet" => ("agent t1 x", "300 t1 quiet", "t1 quiet running"),
            _ => ("user t1", "300 t1 loud", "t1 loud"),
        };
        let mut v = vec![
            ("@agent_state", raw),
            ("@agent_kind", "codex"),
            ("@agent_turn_start", "100"),
            ("@agent_turn_origin", origin),
            ("@agent_turn_end", te),
            ("@agent_turn_result", result),
            ("@agent_kids_hold", "1"),
            ("@agent_workflow", "wf"),
        ];
        v.extend_from_slice(extra);
        prow("@1", &v)
    };
    let paused_kid = |id: &str| {
        prow(id, &[("@agent_state", "paused"), ("@agent_kind", "codex"), ("@agent_turn_start", "500"), ("@agent_turn_end", "600 - paused"), ("@agent_parent", "@1")])
    };
    let running_kid = |id: &str| prow(id, &[("@agent_state", "running"), ("@agent_kind", "codex"), ("@agent_turn_start", "500"), ("@agent_parent", "@1")]);
    let asking_kid = |id: &str| prow(id, &[("@agent_state", "needs-input"), ("@agent_kind", "codex"), ("@agent_parent", "@1"), ("@agent_since", "600")]);
    let names: Vec<&str> =
        VERDICT_NAMES.iter().copied().chain(["show", "loud", "tint", "glyph", "motion"]).collect();
    let vals = |r: &Record| -> Vec<(String, String)> {
        names.iter().map(|n| (n.to_string(), r.v.by_name(n).unwrap().value)).collect()
    };
    for verdict in ["loud", "quiet"] {
        let held = derive_map(vec![parent("running", verdict, &[]), paused_kid("@2")], &[]);
        let drained = derive_map(vec![parent("paused", verdict, &[]), paused_kid("@2")], &[]);
        assert_eq!(vals(&held["@1"]), vals(&drained["@1"]), "{verdict}: held running vs drained paused");
        ck(
            &format!("kp-{verdict}"),
            &held["@1"],
            &[
                ("show", "paused"),
                ("busy", "paused"),
                ("glyph", "paused"),
                ("safe_to_close", "0"),
                ("final_for_spawn", "paused"),
                ("pausable", "0"),
                ("stopped_for_pause", "1"),
                ("working", "0"),
            ],
        );
        assert_eq!(held["@1"].v.show.why, "1 subagent paused", "{verdict}");
        // Mixed kids: one paused, one running -> working through its kid.
        let m = derive_map(vec![parent("running", verdict, &[]), paused_kid("@2"), running_kid("@3")], &[]);
        ck(&format!("kp-{verdict}-mixed"), &m["@1"], &[("show", "working"), ("busy", "run"), ("safe_to_close", "0"), ("final_for_spawn", "")]);
        // One paused, one asking -> working (the asking kid is busy).
        let m = derive_map(vec![parent("running", verdict, &[]), paused_kid("@2"), asking_kid("@3")], &[]);
        ck(&format!("kp-{verdict}-ask"), &m["@1"], &[("show", "working"), ("tint", "ask")]);
        // No kids at all: the gear is its own work.
        let m = derive_map(vec![parent("running", verdict, &[])], &[]);
        ck(&format!("kp-{verdict}-none"), &m["@1"], &[("show", "working"), ("pausable", "1")]);
    }
    // The quiet arm stays as narrow as the drain was. Not held FOR the kids
    // (no @agent_kids_hold): idle, as the drain never wrote it.
    let m = derive_map(vec![prow("@1", &[("@agent_state", "running"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "agent t1 x"), ("@agent_turn_end", "300 t1 quiet"), ("@agent_workflow", "wf")]), paused_kid("@2")], &[]);
    ck("kp-quiet-nohold", &m["@1"], &[("show", "idle"), ("safe_to_close", "1"), ("final_for_spawn", "done")]);
    // Its own (voided) pause flag set: the drain left it alone, so does rule 5.
    let m = derive_map(vec![parent("running", "quiet", &[("@agent_paused", "250"), ("@agent_pause_voided", "1")]), paused_kid("@2")], &[]);
    ck("kp-quiet-voided", &m["@1"], &[("show", "idle")]);
    // A plain idle parent (not held) with a stale hold mark: idle.
    let m = derive_map(
        vec![
            prow("@1", &[("@agent_state", "idle"), ("@agent_kind", "codex"), ("@agent_turn_start", "100"), ("@agent_turn_origin", "agent t1 x"), ("@agent_turn_end", "300 t1 quiet"), ("@agent_kids_hold", "1")]),
            paused_kid("@2"),
        ],
        &[],
    );
    ck("kp-idle-plain", &m["@1"], &[("show", "idle"), ("safe_to_close", "1")]);
}

#[test]
fn pipeline_claude_harness_cases() {
    // Claude rows join H by window_id and a pane in the window (`panes` set
    // directly). The H-driven rules: A1 (6), stop race (7), A2
    // approved/denied/seen (13-15), dead process (17), A3 (33).
    let claude = |id: &str, pairs: &[(&str, &str)]| {
        let mut v = vec![("@agent_kind", "claude")];
        v.extend_from_slice(pairs);
        prow(id, &v)
    };
    let mk = |pairs: &[(&str, &str)], h: HarnessRec| -> Option<Record> {
        let mut r = claude("@1", pairs);
        r.panes = vec![agent_state::tmux::Pane { id: "%1".into(), index: 0, active: true, dash: false, pid: Some(4001) }];
        let m = derive_map(vec![r], &[h]);
        let rec = m.get("@1").cloned()?;
        Some(rec).filter(|r| r.harness_record.is_some())
    };
    let te = [("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1"), ("@agent_turn_end", "300 t1 loud")];
    let with = |extra: &[(&'static str, &'static str)]| {
        let mut v: Vec<(&str, &str)> = te.to_vec();
        v.extend_from_slice(extra);
        v
    };
    // 6: blocked Stop.
    let r = mk(&with(&[("@agent_state", "done")]), hrec("@1", "busy", 301_000, true)).expect("H joined");
    assert!(r.approx.iter().any(|a| a == "A1"), "approx {:?}", r.approx);
    ck("p6", &r, &[("show", "working"), ("pausable", "1"), ("safe_to_close", "0"), ("final_for_spawn", "")]);
    // 13: seen gate (claude waiting).
    let r = mk(&[("@agent_state", "idle"), ("@agent_turn_start", "100"), ("@agent_pending", "970")], hrec("@1", "waiting", 975_000, true)).unwrap();
    assert!(r.turn.open);
    ck("p13", &r, &[("show", "needs-you"), ("loud", "0"), ("working", "1"), ("pausable", "0"), ("busy", "ask"), ("tint", ""), ("glyph", "ask"), ("returned", "1")]);
    // 14: approved.
    let r = mk(&[("@agent_state", "idle"), ("@agent_turn_start", "100"), ("@agent_pending", "970")], hrec("@1", "busy", 980_000, true)).unwrap();
    ck("p14", &r, &[("show", "working")]);
    // 15: denied.
    let r = mk(&[("@agent_state", "idle"), ("@agent_turn_start", "100"), ("@agent_pending", "970")], hrec("@1", "idle", 980_000, true)).unwrap();
    ck("p15", &r, &[("show", "idle"), ("busy", "")]);
    // 17: dead process.
    let r = mk(&[("@agent_state", "running"), ("@agent_turn_start", "100")], hrec("@1", "busy", 900_000, false)).unwrap();
    assert_eq!(r.alive, Some(false));
    ck("p17", &r, &[("safe_to_close", "1")]);
    // 33: missed hook.
    let r = mk(&[("@agent_state", "running"), ("@agent_turn_start", "100"), ("@agent_since", "900")], hrec("@1", "waiting", 905_000, true)).unwrap();
    ck("p33", &r, &[("show", "needs-you")]);
    assert!(r.approx.iter().any(|a| a == "A3"));
    // 33b: `running` written over a gate still up (a subagent's heartbeat
    // over the main agent's seen permission prompt): still his to answer,
    // and still only seen, not loud again.
    let lost = |status: &str, at: i64| {
        mk(&[("@agent_state", "running"), ("@agent_turn_start", "100"), ("@agent_since", "900"), ("@agent_seen_at", "895"),
             ("@agent_detail_kind", "perm"), ("@agent_detail", "Bash git push")], hrec("@1", status, at, true)).unwrap()
    };
    let r = lost("waiting", 890_000);
    assert_eq!(r.ask.as_ref().unwrap().detail, "Bash git push");
    ck("p33b", &r, &[("show", "needs-you"), ("loud", "0"), ("pausable", "0"), ("busy", "ask"), ("dialog", "1"), ("safe_to_close", "0")]);
    // 33c: the same window once the gated tool proceeds.
    let r = lost("busy", 899_900);
    assert!(r.ask.is_none());
    ck("p33c", &r, &[("show", "working"), ("dialog", "0")]);
}

// ---------------------------------------------------------------------------
// Agent sleep: `@agent_asleep` set, no live harness process. The tab is the
// idle agent it was put to sleep as (no new show value), safe to close
// ("asleep: resumable"), never working, busy or pausable; a LIVE harness
// (a woken agent whose marker is not cleared yet) wins over the marker.
// ---------------------------------------------------------------------------

/// What an asleep tab's verdicts are, whatever its stale options say.
const ASLEEP: [(&str, &str); 13] = [
    ("show", "idle"), ("loud", "0"), ("working", "0"), ("busy", ""), ("pausable", "0"), ("stopped_for_pause", "1"),
    ("safe_to_close", "1"), ("returned", ""), ("dialog", "0"), ("tint", ""), ("glyph", ""),
    ("final_for_spawn", "done"), ("asleep", "1"),
];

#[test]
fn table_asleep_idle() {
    let r = one(win("@1", "idle").ts(100).asleep(900, "sid-1"));
    ck("asleep-idle", &r, &ASLEEP);
    assert_eq!((r.v.safe_to_close.why.as_str(), r.v.motion), ("asleep: resumable", false));
    // safe_to_close --deep: no process, nothing holds caffeinate.
    assert!(safe_to_close_deep(&r, &HashSet::from([4242])).value);
}

#[test]
fn table_asleep_beats_stale_state_and_dead_process() {
    // A stale unseen done: still idle (sleep only ever takes an idle tab).
    let r = one(win("@1", "done").ts(100).tid("t1").ended(TurnState::Done, 300, "t1", "loud").asleep(900, "s"));
    ck("asleep-done", &r, &ASLEEP);
    // The killed process's session file lingers (alive false): asleep wins
    // over "agent process gone".
    let r = one(win("@1", "idle").ts(100).h("idle", 800_000, false).alive(false).asleep(900, "s"));
    ck("asleep-dead-h", &r, &ASLEEP);
    assert_eq!(r.v.safe_to_close.why, "asleep: resumable");
    // A stale limit: not limited.
    let r = one(win("@1", "idle").ts(100).limit("2000 five_hour 500").asleep(900, "s"));
    ck("asleep-limit", &r, &ASLEEP);
    // A just-started child's grace (stateless, fresh kid_since): not "starting".
    let r = fam(vec![win("@1", "idle").ts(100), win("@2", "").parent("@1").kid_since(990).asleep(900, "s")]);
    ck("asleep-starting", &r["@2"], &ASLEEP);
}

#[test]
fn table_asleep_marker_ignored_when_alive() {
    // A woken agent (live harness) whose marker is not cleared yet: its own
    // verdicts, not the asleep ones.
    let r = one(win("@1", "idle").ts(100).h("idle", 950_000, false).asleep(900, "s"));
    ck("woken-idle", &r, &[("show", "idle"), ("safe_to_close", "1")]);
    assert_eq!(r.v.safe_to_close.why, "nothing running");
    let r = one(win("@1", "running").ts(100).tid("t1").open().h("busy", 990_000, true).asleep(900, "s"));
    ck("woken-running", &r, &[("show", "working"), ("working", "1"), ("pausable", "1"), ("safe_to_close", "0"), ("asleep", "")]);
    assert_eq!(r.v.asleep.why, "awake: claude's process is live, the marker is a leftover");
    // Every other kind: the pane's foreground (`fg`) is its harness, back.
    for k in ["codex", "opencode", "grok", "copilot", "agy"] {
        let r = one(win("@1", "running").kind(k).ts(100).tid("t1").open().asleep_k(900, k, "s").fg("node"));
        ck(&format!("woken-{k}"), &r, &[("show", "working"), ("safe_to_close", "0"), ("pausable", "1"), ("asleep", "")]);
        assert_eq!(r.v.asleep.why, format!("awake: {k} (node) is live, the marker is a leftover"));
        // No foreground of its own: asleep (record.rs closes its stale turn;
        // the pipeline test below runs that end to end).
        let r = one(win("@1", "running").kind(k).ts(100).tid("t1").asleep_k(900, k, "s"));
        ck(&format!("asleep-{k}"), &r, &ASLEEP);
    }
    // No marker: "awake".
    let r = one(win("@1", "idle"));
    assert_eq!((r.v.asleep.value, r.v.asleep.why.as_str()), (false, "awake"));
}

// --- Round 2: every harness kind, end to end (record.rs's per-kind
// liveness: claude/abby by their session file, the rest by the pane's
// foreground command, `pane_cmds`). ---------------------------------------

/// (kind as `@agent_kind`, `@agent_harness`, the marker's kind, a live
/// foreground command of that harness).
const KINDS: [(&str, &str, &str, &str); 7] = [
    ("claude", "", "claude", "2.1.3"),
    ("claude", "abby", "abby", "2.1.3"),
    ("codex", "", "codex", "node"),
    ("opencode", "", "opencode", "opencode"),
    ("grok", "", "grok", "grok"),
    ("copilot", "", "copilot", "node"),
    ("agy", "", "agy", "agy"),
];

/// A one-pane window `@1` (pane %1) of `kind`, idle with a stale running
/// turn, an old `@agent_session_id`, the marker, and the pane running `cmd`.
fn kind_row(kind: &str, harness: &str, mk: &str, cmd: &str, extra: &[(&str, &str)]) -> WindowRow {
    let marker = format!("900 {mk} sid-{mk}");
    let cmds = format!("%1={cmd} ");
    let mut pairs: Vec<(&str, &str)> = vec![
        ("@agent_kind", kind),
        ("@agent_state", "running"),
        ("@agent_turn_start", "100"),
        ("@agent_turn_origin", "user t1"),
        ("@agent_since", "800"),
        ("@agent_session_id", "old-sid"),
        ("@agent_asleep", &marker),
        ("panes", "A0%1:4001 "),
        ("pane_cmds", &cmds),
    ];
    if !harness.is_empty() {
        pairs.push(("@agent_harness", harness));
    }
    pairs.extend_from_slice(extra);
    prow("@1", &pairs)
}

#[test]
fn pipeline_asleep_every_kind() {
    for (kind, harness, mk, live) in KINDS {
        let claude = kind == "claude";
        let case = |s: &str| format!("{mk}-{s}");
        // The sleep viewer in the pane, no live session file: asleep. Kind
        // and harness are the window options'; the session is the marker's.
        for viewer in ["agent-ui", "zsh", "-zsh", "clear", ""] {
            let r = derive_map(vec![kind_row(kind, harness, mk, viewer, &[])], &[]).remove("@1").unwrap();
            ck(&case(&format!("viewer {viewer:?}")), &r, &ASLEEP);
            assert_eq!(r.v.safe_to_close.why, "asleep: resumable", "{mk}");
            assert_eq!(r.agent_session_id.as_deref(), Some(format!("sid-{mk}").as_str()), "{mk}: the marker's sid");
            assert_eq!((r.kind.as_str(), r.harness.as_str()), (kind, if harness.is_empty() { kind } else { harness }), "{mk}");
            assert_eq!(r.asleep.as_ref().map(|a| a.kind.as_str()), Some(mk));
            assert!(!r.turn.open && !r.work.out && r.ask.is_none() && r.fg.is_none(), "{mk}");
            assert_eq!(r.v.asleep.why, format!("asleep since 900: {mk} sid-{mk}"));
        }
        // Claude's killed process's file lingers (alive false): asleep.
        if claude {
            let r = derive_map(vec![kind_row(kind, harness, mk, "agent-ui", &[])], &[hrec("@1", "idle", 800_000, false)]).remove("@1").unwrap();
            ck(&case("dead-file"), &r, &ASLEEP);
        }
        // LIVE (woken, marker not cleared yet): the marker is ignored, its
        // own verdicts. Claude / abby: a live session file; the rest: the
        // harness in the pane.
        let hs = if claude { vec![hrec("@1", "busy", 990_000, true)] } else { Vec::new() };
        let r = derive_map(vec![kind_row(kind, harness, mk, live, &[])], &hs).remove("@1").unwrap();
        ck(&case("live"), &r, &[("show", "working"), ("working", "1"), ("safe_to_close", "0"), ("pausable", "1"), ("final_for_spawn", ""), ("asleep", "")]);
        assert_eq!(r.agent_session_id.as_deref(), Some("old-sid"), "{mk}: awake, the window's own session id");
        if !claude {
            assert_eq!(r.fg.as_deref(), Some(live));
        } else {
            // Claude by its session file only: a foreground command alone
            // (no live file) is no proof (a test viewer is a script).
            let r = derive_map(vec![kind_row(kind, harness, mk, live, &[])], &[]).remove("@1").unwrap();
            ck(&case("fg-no-file"), &r, &ASLEEP);
        }
        // A dashboard pane running something does not count.
        let dash = [("panes", "D0%2:4002 A1%1:4001 "), ("pane_cmds", "%2=btop %1=agent-ui ")];
        let r = derive_map(vec![kind_row(kind, harness, mk, "agent-ui", &dash)], &[]).remove("@1").unwrap();
        ck(&case("dash"), &r, &ASLEEP);
        // Only the AGENT's pane counts, never a split Mack opened beside it:
        // vim (or a dev server) in a split, focused or not, leaves the tab
        // asleep while the viewer runs in a pane.
        for panes in ["A0%1:4001 p1%2:4002 ", "p0%1:4001 A1%2:4002 "] {
            let split = [("panes", panes), ("pane_cmds", "%1=agent-ui %2=vim ")];
            let r = derive_map(vec![kind_row(kind, harness, mk, "agent-ui", &split)], &[]).remove("@1").unwrap();
            ck(&case(&format!("split-vim {panes}")), &r, &ASLEEP);
        }
        if !claude {
            // Woken: the harness back in the agent's pane, a shell in a split.
            let cmds = format!("%1={live} %2=zsh ");
            let split = [("panes", "A0%1:4001 p1%2:4002 "), ("pane_cmds", cmds.as_str())];
            let r = derive_map(vec![kind_row(kind, harness, mk, "", &split)], &[]).remove("@1").unwrap();
            ck(&case("split-live"), &r, &[("asleep", ""), ("show", "working")]);
        }
    }
    // Every option lost but the marker: the marker's kind (abby: claude
    // with harness abby).
    for (mk, kind, harness) in [("codex", "codex", "codex"), ("abby", "claude", "abby"), ("agy", "agy", "agy")] {
        let r = d1(&[("@agent_asleep", &format!("900 {mk} s-{mk}")), ("panes", "A0%1:1 "), ("pane_cmds", "%1=agent-ui ")]);
        ck(&format!("bare-{mk}"), &r, &ASLEEP);
        assert_eq!((r.kind.as_str(), r.harness.as_str(), r.agent_session_id.as_deref()), (kind, harness, Some(&*format!("s-{mk}"))));
    }
    // Harness verdict rules that fire on "process gone" or stale marks
    // never outrank it: a stale codex limit, a stale failed, a stale
    // startup ask, a fresh child's "just started".
    for extra in [
        &[("@agent_limit", "2000 codex 500"), ("@agent_paused", "500")][..],
        &[("@agent_state", "failed")][..],
        &[("@agent_state", "needs-input"), ("@agent_detail_kind", "startup")][..],
        &[("@agent_paused", "700")][..],
    ] {
        let r = derive_map(vec![kind_row("codex", "", "codex", "agent-ui", extra)], &[]).remove("@1").unwrap();
        ck(&format!("codex-stale {extra:?}"), &r, &ASLEEP);
    }
}

/// A CODEX record that does not prove its frontend live (a killed codex's
/// leftover, a reused pid: harness.rs sets `alive` false) never means
/// "gone": a running codex window is not safe to close on its word, and a
/// marked tab whose pane runs codex is awake.
#[test]
fn pipeline_dead_codex_record_is_unknown() {
    let dead = HarnessRec { tool: harness::CODEX.into(), ..hrec("@1", "", 800_000, false) };
    // Running, no marker, the pane running codex: still working.
    let running = prow("@1", &[("@agent_kind", "codex"), ("@agent_state", "running"), ("@agent_turn_start", "100"),
        ("@agent_turn_origin", "user t1"), ("@agent_since", "800"), ("panes", "A0%1:4001 "), ("pane_cmds", "%1=node ")]);
    let r = derive_map(vec![running], std::slice::from_ref(&dead)).remove("@1").unwrap();
    assert_eq!(r.alive, None);
    assert!(!r.v.safe_to_close.value, "{}", r.v.safe_to_close.why);
    assert!(r.v.safe_to_close.why.starts_with("still working"), "{}", r.v.safe_to_close.why);
    // Marked asleep, but the pane runs codex (woken before its record):
    // awake, by the foreground command.
    let r = derive_map(vec![kind_row("codex", "", "codex", "node", &[])], std::slice::from_ref(&dead)).remove("@1").unwrap();
    ck("dead-record-live-fg", &r, &[("show", "working"), ("safe_to_close", "0"), ("asleep", "")]);
    // Marked asleep, the viewer in the pane: asleep (as with no record).
    let r = derive_map(vec![kind_row("codex", "", "codex", "agent-ui", &[])], std::slice::from_ref(&dead)).remove("@1").unwrap();
    ck("dead-record-viewer", &r, &ASLEEP);
}

// --- Round 2: families with sleeping members. --------------------------

#[test]
fn pipeline_asleep_families() {
    let p = |id: &str, pairs: &[(&str, &str)]| {
        let mut all: Vec<(&str, &str)> = vec![("@agent_kind", "claude"), ("panes", "A0%9:1 ")];
        all.extend_from_slice(pairs);
        prow(id, &all)
    };
    let idle = [("@agent_state", "idle")];
    let asleep_codex = |parent: &'static str| {
        vec![("@agent_kind", "codex"), ("@agent_state", "running"), ("@agent_turn_start", "100"), ("@agent_asleep", "900 codex k-1"),
            ("@agent_parent", parent), ("@agent_spawn_id", "s-1"), ("pane_cmds", "%9=agent-ui ")]
    };
    // A sleeping CHILD (a codex tab subagent whose stale turn says running):
    // not busy, its spawn final (done); its parent's counts and family_busy
    // leave it out, and its parent shows idle (no spinner).
    let m = derive_map(vec![p("@1", &idle), p("@2", &asleep_codex("@1"))], &[]);
    ck("kid-asleep", &m["@2"], &ASLEEP);
    assert_eq!(m["@2"].family.parent.as_deref(), Some("@1"));
    assert_eq!((m["@1"].kids.total, m["@1"].kids.running), (1, 0));
    ck("parent-of-sleeper", &m["@1"], &[("show", "idle"), ("family_busy", "0"), ("working", "0"), ("asleep", "")]);
    // A sleeping PARENT with a running child (a child woken by a message
    // while its parent sleeps): family_busy stays truthful, and it makes
    // the parent NOT safe to close (closing it would orphan a working
    // child); it shows idle, not working: its own work.out stays false, no
    // gear, no motion.
    let kid_running = [("@agent_state", "running"), ("@agent_turn_start", "100"), ("@agent_parent", "@1")];
    let parent_asleep = [("@agent_state", "idle"), ("@agent_asleep", "900 claude p-1")];
    let m = derive_map(vec![p("@1", &parent_asleep), p("@2", &kid_running)], &[]);
    let busy_family: Vec<(&str, &str)> = ASLEEP.iter().copied().filter(|(k, _)| *k != "safe_to_close").collect();
    ck("sleeping-parent", &m["@1"], &busy_family);
    ck("sleeping-parent-fb", &m["@1"], &[("family_busy", "1"), ("safe_to_close", "0")]);
    assert!(m["@1"].v.safe_to_close.why.starts_with("asleep, but 1 subagent busy"), "{}", m["@1"].v.safe_to_close.why);
    assert!(!m["@1"].work.out && !m["@1"].work.own && !m["@1"].v.motion);
    assert_eq!((m["@1"].kids.total, m["@1"].kids.running), (1, 1));
    ck("kid-of-sleeper", &m["@2"], &[("show", "working"), ("busy", "run")]);
    // ...and its child is no orphan, even when the parent's @agent_state
    // was lost: the marker keeps it a live parent.
    let m = derive_map(vec![p("@1", &[("@agent_asleep", "900 claude p-1")]), p("@2", &kid_running)], &[]);
    assert_eq!(m["@2"].family.parent.as_deref(), Some("@1"));
    assert_eq!(m["@1"].family.children, vec!["@2".to_string()]);
    // Parent and child both asleep: nothing busy anywhere.
    let m = derive_map(vec![p("@1", &parent_asleep), p("@2", &asleep_codex("@1"))], &[]);
    ck("both-asleep-parent", &m["@1"], &ASLEEP);
    ck("both-asleep-parent-fb", &m["@1"], &[("family_busy", "0")]);
    ck("both-asleep-kid", &m["@2"], &ASLEEP);
    // A woken child (codex back in its pane, marker not cleared): busy again.
    let mut woken = asleep_codex("@1");
    woken.retain(|(k, _)| *k != "pane_cmds");
    woken.push(("pane_cmds", "%9=node "));
    let m = derive_map(vec![p("@1", &idle), p("@2", &woken)], &[]);
    ck("kid-woken", &m["@2"], &[("busy", "run"), ("asleep", "")]);
    ck("parent-of-woken", &m["@1"], &[("family_busy", "1")]);
}

#[test]
fn pipeline_asleep() {
    // Stale needs-input (a permission prompt left over): no ask, no dialog,
    // turn closed, idle.
    let r = d1(&[("@agent_kind", "claude"), ("@agent_state", "needs-input"), ("@agent_detail_kind", "perm"), ("@agent_since", "800"),
        ("@agent_turn_start", "100"), ("@agent_asleep", "900 claude sid-1"), ("@agent_session_id", "sid-1")]);
    ck("p-asleep-ask", &r, &ASLEEP);
    assert!(r.ask.is_none() && !r.turn.open && !r.work.out && r.tracked);
    assert_eq!(r.asleep, Some(Asleep { since: 900, kind: "claude".into(), sid: "sid-1".into() }));
    // Stale failed, and a stale workflow gear: idle, no gear.
    let r = d1(&[("@agent_kind", "claude"), ("@agent_state", "failed"), ("@agent_workflow", "wf"), ("@agent_asleep", "900 claude s")]);
    ck("p-asleep-failed", &r, &ASLEEP);
    // A claude tab has no `@agent_session_id` (codex-only) and no live
    // session file asleep: the marker's sid is its session (desk-sweep.sh's
    // "resumable" reads it).
    assert_eq!(r.agent_session_id.as_deref(), Some("s"));
    // Every other option lost: the marker alone keeps it a tracked agent,
    // and its sid is the session id.
    let r = d1(&[("@agent_asleep", "900 claude sid-9")]);
    ck("p-asleep-bare", &r, &ASLEEP);
    assert_eq!(r.agent_session_id.as_deref(), Some("sid-9"));
    // Woken: a live claude harness for the window wins over the marker.
    let mut w = prow("@1", &[("@agent_kind", "claude"), ("@agent_state", "running"), ("@agent_turn_start", "100"), ("@agent_asleep", "900 claude s")]);
    w.panes = vec![agent_state::tmux::Pane { id: "%1".into(), index: 0, active: true, dash: false, pid: Some(4001) }];
    let m = derive_map(vec![w], &[hrec("@1", "busy", 990_000, true)]);
    ck("p-woken", &m["@1"], &[("show", "working"), ("safe_to_close", "0")]);
    // No marker: as before.
    let r = d1(&[("@agent_kind", "claude"), ("@agent_state", "failed")]);
    ck("p-awake-failed", &r, &[("show", "failed")]);
    assert_eq!(r.asleep, None);
}
