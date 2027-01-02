//! Record -> `v.*` (contract section 3): pure. Also [`derive`], the whole
//! pipeline from parsed inputs to finished Records (build, family, kids,
//! verdicts), since kid counts need the descendants' verdicts first.
//!
//! `v.<name> = {value, why}`; `why` is one line (tabs/newlines stripped),
//! always set. `W` = `v.working.value`. Precedence is first match.
//!
//! OWNER: B.

use crate::family::{self, Graph};
use crate::files::{PauseFiles, PausedKid};
use crate::harness::{self, HarnessRec};
use crate::input::WindowRow;
use crate::json::Value;
use crate::record::{self, AskKind, AskRaised, Record, TurnState};
use std::collections::{HashMap, HashSet};

/// Section 3 `busy`: `now - @agent_kid_since < 60`.
pub const KIDS_START_GRACE: i64 = 60;

/// The verdict names `check` / `batch` / `get --field` accept (section 4),
/// besides `show=L1[,L2...]`.
pub const VERDICT_NAMES: [&str; 11] = [
    "working",
    "pausable",
    "paused_by_parent",
    "stopped_for_pause",
    "safe_to_close",
    "family_busy",
    "busy",
    "returned",
    "final_for_spawn",
    "dialog",
    "asleep",
];

/// `{value, why}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Verdict<T> {
    pub value: T,
    /// One line, never empty for a derived record.
    pub why: String,
}

/// `show` = `{value, loud, why}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Show {
    pub value: ShowValue,
    pub loud: bool,
    pub why: String,
}

/// `show.value`: `failed|needs-you|working|limited|paused|done|idle|""`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShowValue {
    /// `""`: no record (plain shell).
    #[default]
    None,
    Failed,
    NeedsYou,
    Working,
    Limited,
    Paused,
    Done,
    Idle,
}

impl ShowValue {
    pub fn as_str(self) -> &'static str {
        match self {
            ShowValue::None => "",
            ShowValue::Failed => "failed",
            ShowValue::NeedsYou => "needs-you",
            ShowValue::Working => "working",
            ShowValue::Limited => "limited",
            ShowValue::Paused => "paused",
            ShowValue::Done => "done",
            ShowValue::Idle => "idle",
        }
    }
}

/// `busy` (published as `@agent_busy`): `starting|ask|run|paused|""`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Busy {
    #[default]
    None,
    Starting,
    Ask,
    Run,
    Paused,
}

impl Busy {
    pub fn as_str(self) -> &'static str {
        match self {
            Busy::None => "",
            Busy::Starting => "starting",
            Busy::Ask => "ask",
            Busy::Run => "run",
            Busy::Paused => "paused",
        }
    }
}

/// `final_for_spawn` when non-null: `needs-input|failed|limited|paused|done`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Final {
    NeedsInput,
    Failed,
    Limited,
    Paused,
    Done,
}

impl Final {
    pub fn as_str(self) -> &'static str {
        match self {
            Final::NeedsInput => "needs-input",
            Final::Failed => "failed",
            Final::Limited => "limited",
            Final::Paused => "paused",
            Final::Done => "done",
        }
    }
}

/// Tab-bar `tint` (`@agent_tint`): `fail|ask|done|""`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tint {
    #[default]
    None,
    Fail,
    Ask,
    Done,
}

impl Tint {
    pub fn as_str(self) -> &'static str {
        match self {
            Tint::None => "",
            Tint::Fail => "fail",
            Tint::Ask => "ask",
            Tint::Done => "done",
        }
    }
}

/// Tab-bar `glyph` (`@agent_glyph`): `gear|limit|paused|cua|ask|""`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Glyph {
    #[default]
    None,
    Gear,
    Limit,
    Paused,
    Cua,
    Ask,
}

impl Glyph {
    pub fn as_str(self) -> &'static str {
        match self {
            Glyph::None => "",
            Glyph::Gear => "gear",
            Glyph::Limit => "limit",
            Glyph::Paused => "paused",
            Glyph::Cua => "cua",
            Glyph::Ask => "ask",
        }
    }
}

/// Every verdict of one record (`Record.v`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Verdicts {
    pub show: Show,
    /// `turn.open || work.out || work.cua_live`.
    pub working: Verdict<bool>,
    /// The pause key messages it: `!dialog && (turn.open || work.own) &&
    /// !(limit != null && !turn.open)` (an ask the agent raised with
    /// agent-needs-you does not block it), or it has subagents to stop; and
    /// not `paused_by_parent` ([`family_pause`]).
    pub pausable: Verdict<bool>,
    /// It has something to stop, but its parent gets the PAUSE and stopping
    /// its subagents is the parent's job ([`family_pause`]).
    pub paused_by_parent: Verdict<bool>,
    /// `dialog || (!turn.open && !work.own)`, and no subagent left that it
    /// has to stop ([`family_pause`], [`hold_for_saved_kids`]).
    pub stopped_for_pause: Verdict<bool>,
    pub busy: Verdict<Busy>,
    /// Without `--deep` ([`safe_to_close_deep`] adds the caffeinate input).
    pub safe_to_close: Verdict<bool>,
    /// Some `d in D(w)` has `v.busy != ""`.
    pub family_busy: Verdict<bool>,
    /// Tier 0 failed, 1 needs-you, 2 done root; else null.
    pub returned: Verdict<Option<u8>>,
    /// Null while `W`.
    pub final_for_spawn: Verdict<Option<Final>>,
    /// A real dialog is on screen: `ask != null && ask.raised != needs-you`
    /// (a permission prompt, AskUserQuestion, plan approval, or a harness
    /// dialog whose hook never landed). why = which. An ask the agent raised
    /// with agent-needs-you puts nothing on screen: false.
    pub dialog: Verdict<bool>,
    /// AGENT SLEEP ([`asleep_dormant`]): the tab is asleep, its agent
    /// process ended and its marker still holding (no live harness answers
    /// for the window). The CLI prints it as a text verdict: `1` asleep, ``
    /// (empty) awake, so `[ -n "$(get --field asleep)" ]` and `= 1` both
    /// work. why: `asleep since <epoch>: <kind> <sid>`, `awake`, or `awake:
    /// <who> is live, the marker is a leftover`.
    pub asleep: Verdict<bool>,
    pub tint: Tint,
    pub glyph: Glyph,
    /// `show == working`.
    pub motion: bool,
}

/// One verdict as the CLI prints it (section 4): `value` as text (booleans
/// `1`/`0`, null as empty), `truthy` (booleans as is; "non-boolean verdicts
/// are true when non-null/non-empty"), `why` (one line).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VerdictOut {
    pub value: String,
    pub truthy: bool,
    pub why: String,
}

fn bool_out(v: &Verdict<bool>) -> VerdictOut {
    VerdictOut { value: if v.value { "1" } else { "0" }.to_string(), truthy: v.value, why: v.why.clone() }
}

fn text_out(value: &str, why: &str) -> VerdictOut {
    VerdictOut { value: value.to_string(), truthy: !value.is_empty(), why: why.to_string() }
}

impl Verdicts {
    /// A verdict by its section 4 name ([`VERDICT_NAMES`] or `show`); None
    /// for an unknown name. (`show=L1,L2` is [`Verdicts::check_show`].)
    /// Also answers the `get` extras `loud`, `tint`, `glyph`, `motion` (why =
    /// show's why, as they are functions of it).
    pub fn by_name(&self, name: &str) -> Option<VerdictOut> {
        let show_why = &self.show.why;
        Some(match name {
            "show" => text_out(self.show.value.as_str(), show_why),
            "working" => bool_out(&self.working),
            "pausable" => bool_out(&self.pausable),
            "paused_by_parent" => bool_out(&self.paused_by_parent),
            "stopped_for_pause" => bool_out(&self.stopped_for_pause),
            "safe_to_close" => bool_out(&self.safe_to_close),
            "family_busy" => bool_out(&self.family_busy),
            "busy" => text_out(self.busy.value.as_str(), &self.busy.why),
            "returned" => {
                text_out(&self.returned.value.map(|t| t.to_string()).unwrap_or_default(), &self.returned.why)
            }
            "final_for_spawn" => {
                text_out(self.final_for_spawn.value.map_or("", Final::as_str), &self.final_for_spawn.why)
            }
            "dialog" => bool_out(&self.dialog),
            "asleep" => text_out(if self.asleep.value { "1" } else { "" }, &self.asleep.why),
            "loud" => bool_out(&Verdict { value: self.show.loud, why: show_why.clone() }),
            "motion" => bool_out(&Verdict { value: self.motion, why: show_why.clone() }),
            "tint" => text_out(self.tint.as_str(), show_why),
            "glyph" => text_out(self.glyph.as_str(), show_why),
            _ => return None,
        })
    }

    /// `check TARGET show=L1[,L2...]`: truthy when show is one of `list`
    /// (comma separated; an empty item matches show "").
    pub fn check_show(&self, list: &str) -> VerdictOut {
        let s = self.show.value.as_str();
        VerdictOut { value: s.to_string(), truthy: list.split(',').any(|l| l == s), why: self.show.why.clone() }
    }

    /// Section 6 `"v"` object: `{"show": {"value","loud","why"}, "working":
    /// {"value","why"}, ..., "tint": "", "glyph": "gear", "motion": true}`.
    /// null values as JSON null.
    pub fn to_json(&self) -> Value {
        let b = |v: &Verdict<bool>| crate::obj![("value", v.value), ("why", v.why.as_str())];
        crate::obj![
            (
                "show",
                crate::obj![
                    ("value", self.show.value.as_str()),
                    ("loud", self.show.loud),
                    ("why", self.show.why.as_str())
                ]
            ),
            ("working", b(&self.working)),
            ("pausable", b(&self.pausable)),
            ("paused_by_parent", b(&self.paused_by_parent)),
            ("stopped_for_pause", b(&self.stopped_for_pause)),
            ("busy", crate::obj![("value", self.busy.value.as_str()), ("why", self.busy.why.as_str())]),
            ("safe_to_close", b(&self.safe_to_close)),
            ("family_busy", b(&self.family_busy)),
            ("returned", crate::obj![("value", self.returned.value), ("why", self.returned.why.as_str())]),
            (
                "final_for_spawn",
                crate::obj![
                    ("value", self.final_for_spawn.value.map(Final::as_str)),
                    ("why", self.final_for_spawn.why.as_str())
                ]
            ),
            ("dialog", b(&self.dialog)),
            ("asleep", b(&self.asleep)),
            ("tint", self.tint.as_str()),
            ("glyph", self.glyph.as_str()),
            ("motion", self.motion),
        ]
    }
}

/// A reason as one line: tabs and newlines stripped (section 3, 4).
pub fn clean_why(s: &str) -> String {
    crate::tmux::one_line(s)
}

/// Why an [A6] record is not closed on yet.
const ESC_UNCHECKED: &str = "just stopped: what it left running is not checked yet";

/// The whole pipeline: for every row, `record::build` with its H
/// (`harness::pick`) and the pause files; family links (`family::Graph`);
/// then, descendants before ancestors, kid counts (`family::kids_of`) ->
/// `record::apply_kids` -> [`verdicts`]. One Record per row (plain shells
/// too: `tracked` false, show ""), ordered by session then window_index.
/// `now` = epoch seconds.
pub fn derive(rows: &[WindowRow], harness: &[HarnessRec], files: &PauseFiles, now: i64) -> Vec<Record> {
    let graph = Graph::build(rows);
    let mut recs: Vec<Record> = rows
        .iter()
        .map(|row| {
            let mut rec = record::build(row, harness::pick(harness, row), files, now);
            rec.family = graph.family(&row.window_id, &row.spawn_id);
            rec
        })
        .collect();
    let index: HashMap<&str, usize> = rows.iter().enumerate().map(|(i, r)| (r.window_id.as_str(), i)).collect();
    for w in graph.order() {
        let Some(&i) = index.get(w.as_str()) else { continue };
        let mut rec = std::mem::take(&mut recs[i]);
        let desc_ids = graph.descendants(&w);
        {
            let desc: Vec<&Record> =
                desc_ids.iter().filter_map(|d| index.get(d.as_str())).filter(|&&j| j != i).map(|&j| &recs[j]).collect();
            record::apply_kids(&mut rec, family::kids_of(&desc));
            rec.v = verdicts(&rec, &rows[i], &desc, now);
        }
        recs[i] = rec;
    }
    family_pause(&mut recs);
    if let Some(saved) = rows.first().and_then(|r| files.trusted_paused(r.start_time)) {
        hold_for_saved_kids(&mut recs, &saved.kids);
    }
    recs.sort_by(|a, b| a.session.cmp(&b.session).then(a.window_index.cmp(&b.window_index)));
    recs
}

/// Who stops whom when the pause key is pressed: the PAUSE goes to the top of
/// a family and each parent stops its own subagents (Mack, 2027-01-01). So an
/// agent over one that has something to stop (its own `pausable`, or it just
/// started and its first turn is about to open) is `pausable` too and has not
/// stopped before that one has, and the one below is `paused_by_parent`.
///
/// A parent that gets no PAUSE (a dialog, rate-limited, asleep, its process
/// gone) stops nobody: what is below it is the key's, and no business of what
/// is above it. So is one in another session, whose work the parent's verdicts
/// leave out (`D(w)`), and one in a parent loop, which has no top.
pub fn family_pause(recs: &mut [Record]) {
    let index: HashMap<&str, usize> = recs.iter().enumerate().map(|(i, r)| (r.window_id.as_str(), i)).collect();
    let takes_pause = |r: &Record| {
        r.tracked && r.alive != Some(false) && !r.v.asleep.value && !r.v.dialog.value && !limited_closed(r)
    };
    // The parent that stops it, if any. Never a cycle: a window in a parent
    // loop, or below one, is its own root.
    let stopper: Vec<Option<usize>> = recs
        .iter()
        .map(|r| {
            let &p = index.get(r.family.parent.as_deref()?)?;
            (r.family.root != r.window_id && recs[p].session == r.session && takes_pause(&recs[p])).then_some(p)
        })
        .collect();
    let starting = |i: usize| stopper[i].is_some() && recs[i].v.busy.value == Busy::Starting;
    let to_stop: Vec<bool> = (0..recs.len()).map(|i| recs[i].v.pausable.value || starting(i)).collect();
    let mut below = vec![0u32; recs.len()];
    for i in (0..recs.len()).filter(|&i| to_stop[i]) {
        let mut at = i;
        while let Some(p) = stopper[at] {
            below[p] += 1;
            at = p;
        }
    }
    for (i, r) in recs.iter_mut().enumerate() {
        if !to_stop[i] && below[i] == 0 {
            continue;
        }
        let v = &mut r.v;
        let mut terms = Vec::new();
        if v.pausable.value {
            terms.push(v.pausable.why.clone());
        } else if to_stop[i] {
            terms.push(v.busy.why.clone());
        }
        if below[i] > 0 {
            terms.push(format!("{} to stop", plural(below[i], "subagent", "subagents")));
        }
        let yes = Verdict { value: true, why: terms.join(", ") };
        v.stopped_for_pause = Verdict { value: false, why: yes.why.clone() };
        if stopper[i].is_some() {
            v.pausable = Verdict { value: false, why: "its parent stops it".to_string() };
            v.paused_by_parent = yes;
        } else {
            v.pausable = yes;
        }
    }
}

/// Stopped by a usage limit, with no turn open: a PAUSE would only spend a
/// turn on the same error.
fn limited_closed(r: &Record) -> bool {
    r.limit.is_some() && !r.turn.open
}

/// While a pause holds, a target has not stopped before every subagent it was
/// told to stop has (`paused.json`'s `kids`), even one that [`family_pause`]
/// no longer calls its own: a parent that got a dialog or hit its limit right
/// after the PAUSE counts as stopped, and "safe to close" would show over a
/// subagent nobody told.
pub fn hold_for_saved_kids(recs: &mut [Record], kids: &[PausedKid]) {
    let at_work: HashSet<&str> = recs.iter().filter(|r| !r.v.stopped_for_pause.value).map(|r| r.window_id.as_str()).collect();
    let mut working: HashMap<&str, u32> = HashMap::new();
    for k in kids.iter().filter(|k| at_work.contains(k.agent.window_id.as_str())) {
        *working.entry(k.root.as_str()).or_default() += 1;
    }
    for r in recs.iter_mut().filter(|r| r.v.stopped_for_pause.value) {
        if let Some(&n) = working.get(r.window_id.as_str()) {
            r.v.stopped_for_pause = Verdict { value: false, why: format!("{} still working", plural(n, "subagent", "subagents")) };
        }
    }
}

/// Digits of a verbatim option (trimmed); None when empty or not all digits.
fn digits(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The `working` terms (section 3): "turn running", "own background work
/// out", "N subagents busy", "driving an app". `with_kids` false leaves the
/// subagent term out (for `pausable` / `stopped_for_pause` [`family_pause`]
/// counts the kids: a busy one may have nothing a PAUSE could stop).
fn working_terms(rec: &Record, with_kids: bool) -> Vec<String> {
    let mut t = Vec::new();
    // The STOP SETTLE terms (record.rs) say which Stop verdict holds.
    if rec.turn.open {
        t.push(if rec.settle == crate::record::Settle::Queued { "turn running (next queued)" } else { "turn running" }.to_string());
    }
    if rec.work.own {
        t.push(
            if rec.settle == crate::record::Settle::Held && !rec.work.gear && !rec.h_busy_fresh {
                "own background work out (Stop held)"
            } else {
                "own background work out"
            }
            .to_string(),
        );
    }
    let kids = rec.kids.running + rec.kids.asking;
    if with_kids && kids > 0 {
        t.push(format!("{} busy", plural(kids, "subagent", "subagents")));
    }
    if rec.work.cua_live {
        t.push("driving an app".to_string());
    }
    t
}

/// Show rule 5's quiet arm: a closed `running` held FOR its children
/// (`@agent_kids_hold`) whose turn ended quiet (`turn.state == idle`, held: an
/// agent-originated turn waiting on its kids), with no pause flag of its own
/// (`@agent_paused` empty: a flagged window is rule 5's pause-flag arm, or the
/// limit's). The watcher's old PAUSED DRAIN condition, read instead of written.
fn quiet_kids_hold(rec: &Record, row: &WindowRow) -> bool {
    rec.turn.state == TurnState::Idle
        && rec.work.held
        && !row.kids_hold.trim().is_empty()
        && row.paused.trim().is_empty()
}

/// A SLEEPING tab (agent sleep): `@agent_asleep` is set and no live harness
/// answers for the window. "Live", per kind (record.rs `build`): claude and
/// abby, the window's Claude session file with its pid alive (`alive`
/// true); every other kind, a pane running something that is neither a
/// shell nor the sleep viewer (`fg`). Sleep only ever takes a tab at
/// show=idle, so whatever its stale options still say (`@agent_state` done
/// / failed / needs-input left over from before), it is that idle agent. A
/// LIVE harness means the wake already happened and the marker is just not
/// cleared yet: the marker is ignored.
pub fn asleep_dormant(rec: &Record) -> bool {
    rec.asleep.is_some() && rec.alive != Some(true) && rec.fg.is_none()
}

/// The `asleep` verdict of any record: why it is or is not asleep.
fn asleep_verdict(rec: &Record) -> Verdict<bool> {
    let Some(a) = rec.asleep.as_ref() else {
        return Verdict { value: false, why: "awake".into() };
    };
    if asleep_dormant(rec) {
        let what = [a.kind.as_str(), a.sid.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
        let what = if what.is_empty() { String::new() } else { format!(": {what}") };
        return Verdict { value: true, why: clean_why(&format!("asleep since {}{what}", a.since)) };
    }
    let who = match rec.fg.as_deref() {
        Some(c) => format!("{} ({c})", if rec.kind.is_empty() { "an agent" } else { rec.kind.as_str() }),
        None => format!("{}'s process", if rec.kind.is_empty() { "the agent" } else { rec.kind.as_str() }),
    };
    Verdict { value: false, why: clean_why(&format!("awake: {who} is live, the marker is a leftover")) }
}

/// The verdicts of an [`asleep_dormant`] tab: exactly an idle agent's
/// published values (show idle, quiet, no tint, no glyph, no motion), never
/// working or busy, not pausable (nothing runs), stopped, safe to close
/// ("asleep: resumable": closing loses nothing, closed-tabs.sh can resume
/// the session), not returned, its spawn final (`done`: a sleeping child's
/// job is over, sleep took it only then). These rules come before every
/// other, for every kind: `alive == false`'s "agent process gone", "just
/// started", a stale ask, a stale limit or pause flag, a stale `failed`.
/// `family_busy` is computed as for any window (its children's truth: a
/// sleeping parent with a busy child still says so), and it decides
/// `safe_to_close`: a child woken by a message works while its parent
/// sleeps, and closing the parent would orphan it, so a sleeping parent
/// with a busy family is NOT safe to close ("asleep, but 1 subagent busy
/// (...)"), whatever its own resumable session.
fn asleep_verdicts(family_busy: Verdict<bool>, asleep: Verdict<bool>) -> Verdicts {
    let why = |s: &str| s.to_string();
    let safe_to_close = if family_busy.value {
        Verdict { value: false, why: clean_why(&format!("asleep, but {}", family_busy.why)) }
    } else {
        Verdict { value: true, why: why("asleep: resumable") }
    };
    Verdicts {
        asleep,
        show: Show { value: ShowValue::Idle, loud: false, why: why("asleep") },
        working: Verdict { value: false, why: why("asleep: no agent process") },
        pausable: Verdict { value: false, why: why("asleep: nothing running") },
        paused_by_parent: Verdict { value: false, why: why("asleep: nothing running") },
        stopped_for_pause: Verdict { value: true, why: why("asleep: nothing running") },
        busy: Verdict { value: Busy::None, why: why("asleep") },
        safe_to_close,
        family_busy,
        returned: Verdict { value: None, why: why("not returned: asleep") },
        final_for_spawn: Verdict { value: Some(Final::Done), why: why("turn over (asleep)") },
        dialog: Verdict { value: false, why: why("no dialog: asleep") },
        tint: Tint::None,
        glyph: Glyph::None,
        motion: false,
    }
}

/// One record's verdicts (section 3), given its own row (for `S`, `TS`,
/// `@agent_kid_since`) and its descendants `D(w)` with their `v` already
/// set (for `family_busy`; `kids` is already applied to `rec`).
pub fn verdicts(rec: &Record, row: &WindowRow, descendants: &[&Record], now: i64) -> Verdicts {
    let s = row.state.trim();
    let turn = &rec.turn;
    let ask = rec.ask.as_ref();
    let shell = !rec.tracked;

    // working
    let terms = working_terms(rec, true);
    let w = turn.open || rec.work.out || rec.work.cua_live;
    let working = Verdict {
        value: w,
        why: clean_why(&if shell {
            "no record (plain shell)".to_string()
        } else if w {
            terms.join(", ")
        } else {
            "nothing running".to_string()
        }),
    };

    // show (first match)
    let ts = turn.state;
    let (value, loud, why): (ShowValue, bool, String) = if shell {
        (ShowValue::None, false, "no record (plain shell)".into())
    } else if ts == TurnState::Failed {
        (ShowValue::Failed, true, "turn failed".into())
    } else if let Some(a) = ask {
        let what = match a.kind {
            AskKind::Perm => "permission prompt",
            AskKind::Ask => "question",
            AskKind::Note => "note",
        };
        let seen = if a.seen { " (seen)" } else { "" };
        (ShowValue::NeedsYou, !a.seen, format!("needs you: {what}{seen}"))
    } else if w {
        (ShowValue::Working, false, terms.join(", "))
    } else if rec.limit.is_some() && matches!(ts, TurnState::Paused | TurnState::Idle) {
        (ShowValue::Limited, false, "rate-limited".into())
    } else if ts == TurnState::Paused {
        (ShowValue::Paused, false, "turn stopped for pause".into())
    } else if rec.pause.flagged_at.is_some() && !rec.pause.voided && matches!(ts, TurnState::Done | TurnState::Idle) {
        (ShowValue::Paused, false, "pause flag set, turn ended".into())
    } else if rec.kids.paused > 0
        && rec.kids.running == 0
        && rec.kids.asking == 0
        && ((ts == TurnState::Done && !turn.seen) || quiet_kids_hold(rec, row))
    {
        (ShowValue::Paused, false, format!("{} paused", plural(rec.kids.paused, "subagent", "subagents")))
    } else if ts == TurnState::Done && !turn.seen && (turn.result.as_deref() != Some("quiet") || s == "done") {
        // A quiet turn's result hides a finish only when the window did not
        // stay `done`: a quiet follow-up restores an UNSEEN `done` (its prior)
        // with TE "<e> <id> quiet", and that finish is still Mack's to see.
        (ShowValue::Done, true, "turn done, unseen".into())
    } else if s.is_empty() && rec.family.parent.is_some() {
        (ShowValue::Idle, false, "starting".into())
    } else if ts == TurnState::Done && turn.seen {
        (ShowValue::Idle, false, "done, seen".into())
    } else {
        (ShowValue::Idle, false, "idle".into())
    };
    let show = Show { value, loud, why: clean_why(&why) };
    let sv = show.value;

    // dialog: a real dialog on screen (any ask but one the agent raised with
    // agent-needs-you, which puts nothing on screen).
    let dialog_ask = ask.filter(|a| a.raised != AskRaised::NeedsYou);
    let dialog_why = match (dialog_ask, ask) {
        (Some(a), _) => {
            let what = match (a.raised, a.kind) {
                (AskRaised::Harness, _) => "a dialog whose hook never landed",
                (_, AskKind::Perm) => "permission prompt",
                (_, AskKind::Ask) => "question",
                (_, AskKind::Note) => "note",
            };
            let from = match a.from.trim() {
                "" | "main" => String::new(),
                f => format!(" from subagent {f}"),
            };
            let detail = a.detail.trim();
            if detail.is_empty() {
                format!("{what}{from}")
            } else {
                format!("{what}{from}: {detail}")
            }
        }
        (None, Some(_)) => "no dialog: the agent raised its ask with agent-needs-you".to_string(),
        (None, None) if shell => "no record (plain shell)".to_string(),
        (None, None) => "no dialog".to_string(),
    };
    let dialog = Verdict { value: dialog_ask.is_some(), why: clean_why(&dialog_why) };

    // pausable: a dialog blocks it (the PAUSE's Escape would answer it); an
    // ask the agent raised does not (nothing on screen to answer). Of its
    // own only: family_pause adds its subagents.
    let own_terms = working_terms(rec, false);
    let limited_closed = limited_closed(rec);
    let pausable_v = dialog_ask.is_none() && (turn.open || rec.work.own) && !limited_closed;
    let pausable_why = if shell {
        "no record (plain shell)".to_string()
    } else if dialog_ask.is_some() {
        "asking: a PAUSE would answer its prompt".to_string()
    } else if limited_closed {
        "rate-limited".to_string()
    } else if pausable_v {
        own_terms.join(", ")
    } else if rec.kids.running + rec.kids.asking > 0 {
        "its subagents have nothing it could stop".to_string()
    } else if ask.is_some() {
        "waiting on you, nothing running".to_string()
    } else {
        "nothing running".to_string()
    };
    let pausable = Verdict { value: pausable_v, why: clean_why(&pausable_why) };
    let paused_by_parent = Verdict { value: false, why: "the pause key's own to tell, or nothing to stop".to_string() };

    // stopped_for_pause: a dialog counts as stopped; a raised ask does only
    // once nothing of its own runs (the mirror of pausable).
    // [A6] an Esc read off Claude's status, the watcher's own look at what it
    // left behind (a background shell, agents) still to come: idle to SHOW,
    // but nothing is closed or called stopped on it for that tick or three.
    let esc_unchecked = rec.approx.iter().any(|a| a == crate::record::A6);
    let stopped_v = dialog_ask.is_some() || (!turn.open && !rec.work.own && !esc_unchecked);
    let stopped_why = if stopped_v && ask.is_some() {
        "waiting on you".to_string()
    } else if stopped_v {
        "turn ended, nothing of its own out".to_string()
    } else if esc_unchecked && own_terms.is_empty() {
        ESC_UNCHECKED.to_string()
    } else {
        own_terms.join(", ")
    };
    let stopped_for_pause = Verdict { value: stopped_v, why: clean_why(&stopped_why) };

    // busy
    let kid_since = digits(&row.kid_since);
    let fresh_kid = rec.family.parent.is_some() && kid_since.is_some_and(|k| crate::input::fresh(now, k, KIDS_START_GRACE));
    let stateless = s.is_empty() || (s == "idle" && row.turn_start.trim().is_empty());
    let (bv, bwhy): (Busy, String) = if stateless && fresh_kid {
        (Busy::Starting, "just started".into())
    } else if ask.is_some() {
        (Busy::Ask, "needs you".into())
    } else if w {
        (Busy::Run, terms.join(", "))
    } else if matches!(sv, ShowValue::Paused | ShowValue::Limited) {
        (Busy::Paused, if sv == ShowValue::Limited { "rate-limited" } else { "paused" }.into())
    } else {
        (Busy::None, "not busy".into())
    };
    let busy = Verdict { value: bv, why: clean_why(&bwhy) };

    // safe_to_close (without --deep)
    let (safe_v, safe_why): (bool, String) = if rec.alive == Some(false) {
        (true, "agent process gone".into())
    } else if ask.is_some() {
        (false, "needs you".into())
    } else if w {
        (false, format!("still working: {}", terms.join(", ")))
    } else if sv == ShowValue::Limited {
        (false, "rate-limited: auto-resume pending".into())
    } else if sv == ShowValue::Paused || rec.pause.in_saved_set {
        (false, "paused: prefix P resumes it".into())
    } else if bv == Busy::Starting {
        (false, "just started".into())
    } else if esc_unchecked {
        (false, ESC_UNCHECKED.into())
    } else if shell {
        (true, "no record (plain shell)".into())
    } else {
        (true, "nothing running".into())
    };
    let safe_to_close = Verdict { value: safe_v, why: clean_why(&safe_why) };

    // family_busy over D(w)'s busy
    let (mut run, mut asking, mut paused, mut starting) = (0u32, 0u32, 0u32, 0u32);
    for d in descendants {
        match d.v.busy.value {
            Busy::Run => run += 1,
            Busy::Ask => asking += 1,
            Busy::Paused => paused += 1,
            Busy::Starting => starting += 1,
            Busy::None => {}
        }
    }
    let n = run + asking + paused + starting;
    let family_busy = Verdict {
        value: n > 0,
        why: clean_why(&if n > 0 {
            format!(
                "{} busy ({run} working, {asking} asking, {paused} paused, {starting} starting)",
                plural(n, "subagent", "subagents")
            )
        } else if descendants.is_empty() {
            "no subagents".to_string()
        } else {
            "no subagents busy".to_string()
        }),
    };

    // returned
    let tier = match sv {
        ShowValue::Failed => Some(0),
        ShowValue::NeedsYou => Some(1),
        ShowValue::Done if rec.family.parent.is_none() => Some(2),
        _ => None,
    };
    let returned_why = match (tier, sv) {
        (Some(0), _) => "failed".to_string(),
        (Some(1), _) => "needs you".to_string(),
        (Some(_), _) => "done".to_string(),
        (None, ShowValue::Done) => "done child: its parent reports it".to_string(),
        (None, ShowValue::None) => "no record (plain shell)".to_string(),
        (None, v) => format!("not returned: {}", v.as_str()),
    };
    let returned = Verdict { value: tier, why: clean_why(&returned_why) };

    // final_for_spawn
    let (fv, fwhy): (Option<Final>, String) = if ask.is_some() {
        (Some(Final::NeedsInput), "needs you".into())
    } else if sv == ShowValue::Failed {
        (Some(Final::Failed), "turn failed".into())
    } else if w {
        (None, format!("still working: {}", terms.join(", ")))
    } else if sv == ShowValue::Limited {
        (Some(Final::Limited), "rate-limited".into())
    } else if sv == ShowValue::Paused {
        (Some(Final::Paused), "paused".into())
    } else if shell {
        (Some(Final::Done), "no record (plain shell)".into())
    } else {
        (Some(Final::Done), format!("turn over ({})", sv.as_str()))
    };
    let final_for_spawn = Verdict { value: fv, why: clean_why(&fwhy) };

    // tab-bar values
    let tint = if sv == ShowValue::Failed {
        Tint::Fail
    } else if sv == ShowValue::NeedsYou && show.loud {
        Tint::Ask
    } else if let Some(k) = rec.kids.ask.as_ref().filter(|_| !matches!(sv, ShowValue::Failed | ShowValue::NeedsYou)) {
        match k.state.as_str() {
            "failed" => Tint::Fail,
            "needs-input" => Tint::Ask,
            _ if sv == ShowValue::Done => Tint::Done,
            _ => Tint::None,
        }
    } else if sv == ShowValue::Done {
        Tint::Done
    } else {
        Tint::None
    };
    let glyph = if rec.work.out {
        Glyph::Gear
    } else if sv == ShowValue::Limited {
        Glyph::Limit
    } else if sv == ShowValue::Paused {
        Glyph::Paused
    } else if rec.work.cua_live {
        Glyph::Cua
    } else if sv == ShowValue::NeedsYou && !show.loud {
        Glyph::Ask
    } else {
        Glyph::None
    };
    let motion = sv == ShowValue::Working;

    let asleep = asleep_verdict(rec);
    if asleep.value {
        return asleep_verdicts(family_busy, asleep);
    }

    Verdicts {
        asleep,
        show,
        working,
        pausable,
        paused_by_parent,
        stopped_for_pause,
        busy,
        safe_to_close,
        family_busy,
        returned,
        final_for_spawn,
        dialog,
        tint,
        glyph,
        motion,
    }
}

/// Section 3 `safe_to_close` with `--deep`: as `rec.v.safe_to_close`, but a
/// `caffeinate` child of `rec.pid` (`caffeinate_parents` from
/// `harness::caffeinate_parents`) means not safe ("Claude holds caffeinate").
/// "agent process gone" still wins (it is checked "before any other rule").
pub fn safe_to_close_deep(rec: &Record, caffeinate_parents: &HashSet<i32>) -> Verdict<bool> {
    let base = &rec.v.safe_to_close;
    if base.value && rec.alive != Some(false) && rec.pid.is_some_and(|p| caffeinate_parents.contains(&p)) {
        return Verdict { value: false, why: "Claude holds caffeinate".to_string() };
    }
    base.clone()
}
