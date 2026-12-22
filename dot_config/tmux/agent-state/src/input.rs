//! tmux rows -> [`WindowRow`]: the raw options, restored and lightly parsed
//! (contract section 2.1). Step 2 replaces this module's source (events
//! instead of `@agent_*` options); nothing here interprets state: that is
//! record.rs.
//!
//! OWNER: A.

use crate::tmux::{Pane, RawRow};

/// Section 2.2: `pend` = `@agent_pending` epoch when `now - pend < 600`.
pub const SLOT_PENDING_TTL: i64 = 600;

/// A freshness stamp (`@agent_pending`, `@agent_kid_since`) more than this
/// many seconds ahead of now is not fresh: it is a mangled value or one
/// written in ms, and would otherwise hold a TTL window open forever.
pub const FUTURE_SLACK: i64 = 60;

/// `stamp` is within `[now - ttl, now + FUTURE_SLACK]` exclusive of the old
/// end: `now - stamp < ttl` and not far in the future. Overflow-safe for any
/// i64 inputs.
pub fn fresh(now: i64, stamp: i64, ttl: i64) -> bool {
    let age = now.saturating_sub(stamp);
    age < ttl && age >= -FUTURE_SLACK
}

/// One window (section 2.1): "A window linked into several sessions: the
/// first row whose session is not hidden wins (else the first row); `linked`
/// = row count." Every `@agent_*` / `@space_*` option is kept verbatim
/// (restored, untrimmed); the few tmux variables are parsed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct WindowRow {
    // --- tmux variables -------------------------------------------------
    /// `window_id` (`@N`), the key.
    pub window_id: String,
    /// `session_name` of the winning row.
    pub session: String,
    /// `window_index` of the winning row (0 when it would not parse).
    pub window_index: i64,
    /// Rows this window appeared in (>= 1 from tmux; 1 from `from_pairs`).
    pub linked: u32,
    /// Every `(session_name, window_index)` this window appeared under, in
    /// row order (a linked window has several; `SESSION:INDEX` targets match
    /// any of them). Empty from `from_pairs`.
    pub places: Vec<(String, i64)>,
    /// `#{start_time}`: when the tmux server started (paused.json trust rule).
    pub start_time: Option<i64>,
    /// `window_name`.
    pub window_name: String,
    /// `panes` ([`crate::tmux::PANE_FLAGS`]) parsed, in pane_index order.
    pub panes: Vec<Pane>,
    // --- session / space options (verbatim) ----------------------------
    /// `@space_hidden` (session option).
    pub space_hidden: String,
    /// `@space_home`.
    pub space_home: String,
    // --- @agent_* options (verbatim) ------------------------------------
    pub state: String,
    pub since: String,
    pub kind: String,
    pub harness: String,
    pub session_id: String,
    pub summary: String,
    pub detail_kind: String,
    pub detail: String,
    pub workflow: String,
    pub cua: String,
    pub pending: String,
    pub ask_from: String,
    pub ask_bg: String,
    pub ask_open: String,
    pub paused: String,
    pub pause_voided: String,
    pub limit: String,
    pub limit_lifted: String,
    pub turn_start: String,
    pub turn_end: String,
    pub turn_result: String,
    pub turn_origin: String,
    /// `@agent_turn_next` `"<TE epoch> <TE id>"`: the Stop that wrote TE saw
    /// a prompt still waiting in Claude's queue (a hand-back, a
    /// <task-notification>, a peer's message, Mack's queued prompt), so the
    /// harness starts the next turn at once (record.rs, STOP SETTLE).
    pub turn_next: String,
    pub bg_owner: String,
    pub kids_hold: String,
    pub child: String,
    pub parent: String,
    pub kid_orphan: String,
    pub kid_since: String,
    pub spawn_id: String,
    pub seen_at: String,
    pub progress: String,
    pub progress_eta: String,
    pub key: String,
    pub slot: String,
    /// `@agent_asleep` `"<epoch> <kind> <sid>"`: agent-sleep.sh ended this
    /// tab's agent process to free its memory; the pane shows the sleep
    /// viewer until it is woken (`--resume`). [`WindowRow::asleep`] parses it.
    pub asleep: String,
    /// `@agent_rollout`: a codex window's thread rollout (JSONL), stamped by
    /// the indicator on every codex hook; the codex H's status is read from
    /// it (`harness::HarnessCache::records_for`).
    pub rollout: String,
    /// `pane_cmds` ([`crate::tmux::PANE_CMDS`]) parsed: every pane's
    /// `(pane_id, pane_current_command)`; empty when the snapshot had none
    /// (an older caller, a test row): then nothing is known from it.
    pub pane_cmds: Vec<(String, String)>,
    // --- the six derived options as the snapshot read them (5.2 diff) ---
    pub published: DerivedOpts,
}

/// The `@agent_asleep` marker parsed ([`WindowRow::asleep`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Marker {
    /// When it was put to sleep (0 when the epoch did not parse).
    pub since: i64,
    /// The marker's kind, as closed-tabs.sh names the tool (`claude`,
    /// `abby`, `codex`, `opencode`, `grok`, `copilot`, `agy`; "" when
    /// missing).
    pub kind: String,
    /// The session the wake resumes ("" when missing).
    pub sid: String,
}

/// The six derived options (section 5.1), as text: "" = unset. Both what the
/// snapshot read ([`WindowRow::published`]) and what publish wants
/// (`publish::desired`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DerivedOpts {
    /// `@agent_show`: `failed needs-you working limited paused done idle` / "".
    pub show: String,
    /// `@agent_loud`: `1` / "".
    pub loud: String,
    /// `@agent_tint`: `fail ask done` / "".
    pub tint: String,
    /// `@agent_motion`: `1` / "".
    pub motion: String,
    /// `@agent_glyph`: `gear limit paused cua ask` / "".
    pub glyph: String,
    /// `@agent_busy`: `run ask paused starting` / "".
    pub busy: String,
}

impl DerivedOpts {
    /// `(option name, value)` in [`crate::tmux::DERIVED_OPTIONS`] order.
    pub fn pairs(&self) -> [(&'static str, &str); 6] {
        [
            ("@agent_show", &self.show),
            ("@agent_loud", &self.loud),
            ("@agent_tint", &self.tint),
            ("@agent_motion", &self.motion),
            ("@agent_glyph", &self.glyph),
            ("@agent_busy", &self.busy),
        ]
    }
}

/// `TE` = `@agent_turn_end` `"<epoch> <id> <verdict>"` (section 2.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnEnd {
    pub epoch: i64,
    /// `-` when the harness has no turn ids (Codex).
    pub id: String,
    /// `loud|quiet|paused|failed|limited` as written.
    pub verdict: String,
}

/// `TO` = `@agent_turn_origin` `"<who> <id> ..."` (section 2.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnOrigin {
    /// `user|agent|...` as written.
    pub who: String,
    /// "" when missing.
    pub id: String,
}

/// A trimmed, non-empty, all-ASCII-digit value as an i64 (epoch fields).
pub(crate) fn digits(s: &str) -> Option<i64> {
    let s = s.trim();
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// An option counts as set: non-empty after trimming.
fn set_opt(s: &str) -> bool {
    !s.trim().is_empty()
}

/// A turn id that names a turn: not empty and not `-` (the no-ids
/// harnesses write `-`, IND:3141).
pub(crate) fn real_id(id: &str) -> bool {
    !id.is_empty() && id != "-"
}

impl WindowRow {
    /// The String field a FIELDS option name maps to (everything but the
    /// parsed tmux variables and `panes`).
    fn text_field(&mut self, field: &str) -> Option<&mut String> {
        Some(match field {
            "session_name" => &mut self.session,
            "window_id" => &mut self.window_id,
            "window_name" => &mut self.window_name,
            "@space_hidden" => &mut self.space_hidden,
            "@space_home" => &mut self.space_home,
            "@agent_state" => &mut self.state,
            "@agent_since" => &mut self.since,
            "@agent_kind" => &mut self.kind,
            "@agent_harness" => &mut self.harness,
            "@agent_session_id" => &mut self.session_id,
            "@agent_summary" => &mut self.summary,
            "@agent_detail_kind" => &mut self.detail_kind,
            "@agent_detail" => &mut self.detail,
            "@agent_workflow" => &mut self.workflow,
            "@agent_cua" => &mut self.cua,
            "@agent_pending" => &mut self.pending,
            "@agent_ask_from" => &mut self.ask_from,
            "@agent_ask_bg" => &mut self.ask_bg,
            "@agent_ask_open" => &mut self.ask_open,
            "@agent_paused" => &mut self.paused,
            "@agent_pause_voided" => &mut self.pause_voided,
            "@agent_limit" => &mut self.limit,
            "@agent_limit_lifted" => &mut self.limit_lifted,
            "@agent_turn_start" => &mut self.turn_start,
            "@agent_turn_end" => &mut self.turn_end,
            "@agent_turn_result" => &mut self.turn_result,
            "@agent_turn_origin" => &mut self.turn_origin,
            "@agent_turn_next" => &mut self.turn_next,
            "@agent_bg_owner" => &mut self.bg_owner,
            "@agent_kids_hold" => &mut self.kids_hold,
            "@agent_child" => &mut self.child,
            "@agent_parent" => &mut self.parent,
            "@agent_kid_orphan" => &mut self.kid_orphan,
            "@agent_kid_since" => &mut self.kid_since,
            "@agent_spawn_id" => &mut self.spawn_id,
            "@agent_seen_at" => &mut self.seen_at,
            "@agent_progress" => &mut self.progress,
            "@agent_progress_eta" => &mut self.progress_eta,
            "@agent_key" => &mut self.key,
            "@agent_slot" => &mut self.slot,
            "@agent_asleep" => &mut self.asleep,
            "@agent_rollout" => &mut self.rollout,
            "@agent_show" => &mut self.published.show,
            "@agent_loud" => &mut self.published.loud,
            "@agent_tint" => &mut self.published.tint,
            "@agent_motion" => &mut self.published.motion,
            "@agent_glyph" => &mut self.published.glyph,
            "@agent_busy" => &mut self.published.busy,
            _ => return None,
        })
    }

    /// Set one field by its [`crate::tmux::FIELDS`] name (`"@agent_state"`,
    /// `"window_id"`, `"panes"`, `"session_name"`, ...). `panes` takes
    /// PANE_FLAGS text; the six derived option names fill `published`.
    /// False for an unknown name. tests/rules.rs builds rows with this.
    pub fn set(&mut self, field: &str, value: &str) -> bool {
        match field {
            "window_index" => self.window_index = value.trim().parse().unwrap_or(0),
            "start_time" => self.start_time = digits(value),
            "panes" => self.panes = crate::tmux::parse_pane_flags(value),
            "pane_cmds" => self.pane_cmds = crate::tmux::parse_pane_cmds(value),
            _ => match self.text_field(field) {
                Some(f) => *f = value.to_string(),
                None => return false,
            },
        }
        true
    }

    /// A row from `(FIELDS name, value)` pairs on top of `Default`
    /// (`linked` 1). The unit tests' `row(&[("@agent_state","running"), ...])`.
    /// Panics on a name that is not a FIELDS name (a typo in a test table
    /// would otherwise pass silently).
    pub fn from_pairs(pairs: &[(&str, &str)]) -> WindowRow {
        let mut r = WindowRow { linked: 1, ..WindowRow::default() };
        for (k, v) in pairs {
            assert!(r.set(k, v), "WindowRow::from_pairs: unknown field {k:?} (use a tmux::FIELDS name)");
        }
        r
    }

    /// Section 2: "A window gets a record when it has a non-empty
    /// `@agent_state`, `@agent_kind`, `@agent_parent` or `@agent_spawn_id`."
    /// A sleeping tab (`@agent_asleep`) is one too, whatever else its options
    /// lost.
    pub fn has_record(&self) -> bool {
        set_opt(&self.state)
            || set_opt(&self.kind)
            || set_opt(&self.parent)
            || set_opt(&self.spawn_id)
            || set_opt(&self.asleep)
    }

    /// `@agent_asleep` `"<epoch> <kind> <sid>"` → its [`Marker`]; None when
    /// unset. A marker whose epoch does not parse still counts as asleep
    /// (epoch 0): sleep set it, and only the woken agent clears it.
    pub fn asleep(&self) -> Option<Marker> {
        if !set_opt(&self.asleep) {
            return None;
        }
        let mut it = self.asleep.split_whitespace();
        let since = it.next().and_then(digits).unwrap_or(0);
        let kind = it.next().unwrap_or("").to_string();
        let sid = it.next().unwrap_or("").to_string();
        Some(Marker { since, kind, sid })
    }

    /// AGENT SLEEP: the foreground command of the AGENT's pane when it is
    /// neither a shell nor the sleep viewer (nor the wake line's `clear`):
    /// something else runs there, the woken harness. Only the agent's pane
    /// counts, never a split Mack opened beside it (vim or a dev server in a
    /// split does not wake the tab):
    /// - some non-dashboard pane runs the viewer: that is the agent's pane,
    ///   and it is asleep, whatever the other panes run (None);
    /// - else `pane`, the pane the record picked (its session file's, else
    ///   the active non-dashboard one); with no `pane` (tmux named none),
    ///   any non-dashboard pane.
    /// None also when tmux did not say ([`Self::pane_cmds`] empty).
    /// `viewers`: extra command names that count as the viewer
    /// ([`viewer_comms`]).
    pub fn foreign_fg(&self, pane: Option<&str>, viewers: &[String]) -> Option<String> {
        let viewer = |c: &str| c == VIEWER_COMM || viewers.iter().any(|v| v == c);
        let cmds = || self.pane_cmds.iter().filter(|(id, _)| !self.panes.iter().any(|p| &p.id == id && p.dash));
        if cmds().any(|(_, c)| viewer(c)) {
            return None;
        }
        cmds()
            .filter(|(id, _)| pane.is_none_or(|p| p == id))
            .map(|(_, c)| c.as_str())
            .find(|c| !idle_comm(c) && !viewer(c))
            .map(str::to_string)
    }
}

/// The sleep viewer's binary as `pane_current_command` shows it
/// (`~/.local/bin/agent-ui sleep-view`), the name tmux-mcp matches too.
pub const VIEWER_COMM: &str = "agent-ui";

/// Command names that mean "no harness runs in this pane": an empty name
/// (tmux did not say), a shell (login shells start with `-`), the sleep
/// viewer ([`VIEWER_COMM`]), and the wake line's `clear` (it runs for a
/// moment between the viewer and the resume command).
pub fn idle_comm(c: &str) -> bool {
    let c = c.trim_start_matches('-');
    matches!(c, "" | "sh" | "bash" | "zsh" | "fish" | "dash" | "ksh" | "tcsh" | "csh" | "nu" | "login" | "clear")
        || c == VIEWER_COMM
}

/// Extra viewer names from `$AGENT_SLEEP_VIEWER_COMM` (comma or colon
/// separated): a test's stand-in viewer (a script shows as its
/// interpreter). Empty when unset. Read once per process.
pub fn viewer_comms() -> &'static [String] {
    static V: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    V.get_or_init(|| {
        std::env::var("AGENT_SLEEP_VIEWER_COMM")
            .unwrap_or_default()
            .split([',', ':'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    })
}

impl WindowRow {

    /// `@space_hidden` "non-empty, not 0" (section 2.3 `hidden`).
    pub fn hidden(&self) -> bool {
        let h = self.space_hidden.trim();
        !h.is_empty() && h != "0"
    }

    /// `@space_home` set (section 2.3 `home`): non-empty, not 0 (the same
    /// test as `hidden`).
    pub fn home(&self) -> bool {
        let h = self.space_home.trim();
        !h.is_empty() && h != "0"
    }

    /// `since`: `@agent_since` epoch, its first word (IND writes "<epoch>
    /// <state>", IND:723/783); None when that word is not all digits.
    pub fn since_epoch(&self) -> Option<i64> {
        self.since.split_whitespace().next().and_then(digits)
    }

    /// `TS` = `@agent_turn_start` digits (None when empty / not digits).
    pub fn ts(&self) -> Option<i64> {
        digits(&self.turn_start)
    }

    /// `TE` parsed; None when empty or its epoch does not parse. A missing
    /// id reads `-` (no id: the epoch decides `closed`); a missing verdict "".
    pub fn te(&self) -> Option<TurnEnd> {
        let mut it = self.turn_end.split_whitespace();
        let epoch = digits(it.next()?)?;
        let id = it.next().unwrap_or("-").to_string();
        let verdict = it.next().unwrap_or("").to_string();
        Some(TurnEnd { epoch, id, verdict })
    }

    /// `@agent_turn_next` names this TE: its id when both are real ids, else
    /// its epoch. False when unset or unparseable (record.rs, STOP SETTLE).
    pub fn turn_next_names(&self, te: &TurnEnd) -> bool {
        let mut it = self.turn_next.split_whitespace();
        let Some(epoch) = it.next().and_then(digits) else { return false };
        let id = it.next().unwrap_or("-");
        if real_id(&te.id) && real_id(id) {
            te.id == id
        } else {
            epoch == te.epoch
        }
    }

    /// `TO` parsed; None when empty.
    pub fn to(&self) -> Option<TurnOrigin> {
        let mut it = self.turn_origin.split_whitespace();
        let who = it.next()?.to_string();
        let id = it.next().unwrap_or("").to_string();
        Some(TurnOrigin { who, id })
    }

    /// `pend` = `@agent_pending` epoch when `now - pend < 600`
    /// ([`SLOT_PENDING_TTL`]), else None. A stamp more than
    /// [`FUTURE_SLACK`] s in the future is None too (see [`fresh`]).
    pub fn pend(&self, now: i64) -> Option<i64> {
        digits(&self.pending).filter(|&p| fresh(now, p, SLOT_PENDING_TTL))
    }

    /// Section 2.2: "**closed** = `TE` present and (`TE.id != "-"` and
    /// `TO.id != ""` ? `TE.id == TO.id` : `TE.epoch >= TS`)." (A missing TS
    /// with no usable ids: closed.) A `TO.id` of `-` is no id either (the
    /// no-ids harnesses write `"<kind> - <from>"`, IND:3142).
    pub fn closed(&self) -> bool {
        let Some(te) = self.te() else { return false };
        match self.to() {
            Some(to) if real_id(&te.id) && real_id(&to.id) => te.id == to.id,
            _ => self.ts().map_or(true, |ts| te.epoch >= ts),
        }
    }

    /// `@agent_kid_since` epoch (the `starting` grace, section 3 `busy`).
    pub fn kid_since_epoch(&self) -> Option<i64> {
        digits(&self.kid_since)
    }

    /// `@agent_seen_at` epoch.
    pub fn seen_at_epoch(&self) -> Option<i64> {
        digits(&self.seen_at)
    }

    /// One snapshot row -> a WindowRow (`linked` 1, its one place).
    fn from_raw(raw: &RawRow) -> WindowRow {
        let mut r = WindowRow { linked: 1, ..WindowRow::default() };
        for f in crate::tmux::FIELDS {
            r.set(f, raw.get(f));
        }
        r.places = vec![(r.session.clone(), r.window_index)];
        r
    }

    /// The window appeared as `session:index` (any linked row; with no
    /// places recorded, the winning row's own).
    pub fn at_place(&self, session: &str, index: i64) -> bool {
        (self.session == session && self.window_index == index)
            || self.places.iter().any(|(s, i)| s == session && *i == index)
    }
}

/// Section 2.1: snapshot rows -> one WindowRow per window_id, in first-seen
/// order. Linked windows: "the first row whose session is not hidden wins
/// (else the first row); `linked` = row count." Rows without a window_id
/// are skipped.
pub fn rows(raw: &[RawRow]) -> Vec<WindowRow> {
    let mut out: Vec<WindowRow> = Vec::new();
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for r in raw {
        let id = r.get("window_id");
        if id.is_empty() {
            continue;
        }
        let row = WindowRow::from_raw(r);
        match at.get(id) {
            None => {
                at.insert(id.to_string(), out.len());
                out.push(row);
            }
            Some(&i) => {
                let linked = out[i].linked + 1;
                let mut places = std::mem::take(&mut out[i].places);
                places.extend(row.places.iter().cloned());
                if out[i].hidden() && !row.hidden() {
                    out[i] = row;
                }
                out[i].linked = linked;
                out[i].places = places;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tmux::{FIELDS, US};

    fn raw(pairs: &[(&str, &str)]) -> RawRow {
        let mut values: Vec<String> = FIELDS.iter().map(|_| String::new()).collect();
        for (k, v) in pairs {
            let i = FIELDS.iter().position(|f| f == k).unwrap();
            values[i] = v.to_string();
        }
        RawRow::parse(&values.join(&US.to_string())).unwrap()
    }

    #[test]
    fn set_every_field() {
        let mut r = WindowRow::default();
        for f in FIELDS {
            assert!(r.set(f, "7"), "{f}");
        }
        assert!(!r.set("@agent_kids", "1"));
        assert_eq!(r.window_index, 7);
        assert_eq!(r.start_time, Some(7));
        assert_eq!((r.state.as_str(), r.slot.as_str(), r.published.busy.as_str()), ("7", "7", "7"));
        let r = WindowRow::from_pairs(&[("panes", "A0%5:100 p1%6:200"), ("window_index", "x")]);
        assert_eq!(r.panes.len(), 2);
        assert_eq!((r.window_index, r.linked), (0, 1));
    }

    #[test]
    #[should_panic(expected = "unknown field")]
    fn from_pairs_rejects_typos() {
        WindowRow::from_pairs(&[("@agent_sate", "running")]);
    }

    #[test]
    fn record_hidden_home() {
        assert!(!WindowRow::from_pairs(&[("@agent_summary", "x")]).has_record());
        for k in ["@agent_state", "@agent_kind", "@agent_parent", "@agent_spawn_id"] {
            assert!(WindowRow::from_pairs(&[(k, "x")]).has_record(), "{k}");
        }
        assert!(!WindowRow::from_pairs(&[("@agent_state", " ")]).has_record());
        assert!(WindowRow::from_pairs(&[("@space_hidden", "1")]).hidden());
        assert!(!WindowRow::from_pairs(&[("@space_hidden", "0")]).hidden());
        assert!(!WindowRow::from_pairs(&[]).hidden());
        assert!(WindowRow::from_pairs(&[("@space_home", "1")]).home());
        assert!(!WindowRow::from_pairs(&[]).home());
    }

    #[test]
    fn parsed_helpers() {
        let r = WindowRow::from_pairs(&[
            ("@agent_since", "900"),
            ("@agent_turn_start", "100"),
            ("@agent_turn_end", "300 t1 loud"),
            ("@agent_turn_origin", "user t1 -"),
            ("@agent_kid_since", "950"),
            ("@agent_seen_at", "x"),
        ]);
        assert_eq!((r.since_epoch(), r.ts(), r.kid_since_epoch(), r.seen_at_epoch()), (Some(900), Some(100), Some(950), None));
        assert_eq!(WindowRow::from_pairs(&[("@agent_since", "1796500853 running")]).since_epoch(), Some(1_796_500_853));
        assert_eq!(WindowRow::from_pairs(&[("@agent_since", "x running")]).since_epoch(), None);
        assert_eq!(r.te(), Some(TurnEnd { epoch: 300, id: "t1".into(), verdict: "loud".into() }));
        assert_eq!(r.to(), Some(TurnOrigin { who: "user".into(), id: "t1".into() }));
        assert_eq!(WindowRow::from_pairs(&[("@agent_turn_end", "x t1 loud")]).te(), None);
        assert_eq!(WindowRow::from_pairs(&[("@agent_turn_end", "300")]).te().unwrap().id, "-");
        assert_eq!(WindowRow::from_pairs(&[]).to(), None);
    }

    #[test]
    fn pend_ttl() {
        let r = WindowRow::from_pairs(&[("@agent_pending", "970")]);
        assert_eq!(r.pend(1000), Some(970));
        assert_eq!(r.pend(970 + 599), Some(970));
        assert_eq!(r.pend(970 + 600), None);
        assert_eq!(WindowRow::from_pairs(&[("@agent_pending", "300")]).pend(1000), None);
        assert_eq!(WindowRow::from_pairs(&[]).pend(1000), None);
        // A stamp in the future: a little (clock step) counts, far (ms, mangled) does not.
        assert_eq!(WindowRow::from_pairs(&[("@agent_pending", "1060")]).pend(1000), Some(1060));
        assert_eq!(WindowRow::from_pairs(&[("@agent_pending", "1061")]).pend(1000), None);
        assert_eq!(WindowRow::from_pairs(&[("@agent_pending", "1796500853000")]).pend(1_796_500_853), None);
        assert_eq!(WindowRow::from_pairs(&[("@agent_pending", "9223372036854775807")]).pend(1000), None);
        assert!(!fresh(i64::MIN, i64::MAX, 600) && !fresh(i64::MAX, i64::MIN, 600));
    }

    #[test]
    fn closed_rule() {
        let c = |p: &[(&str, &str)]| WindowRow::from_pairs(p).closed();
        // No TE: open.
        assert!(!c(&[("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1 -")]));
        // Ids decide when both exist.
        assert!(c(&[("@agent_turn_start", "100"), ("@agent_turn_origin", "user t1 -"), ("@agent_turn_end", "300 t1 loud")]));
        // Case 25: a wake-up rewrote TO, not TS: ids differ -> open, though TE >= TS.
        assert!(!c(&[("@agent_turn_start", "100"), ("@agent_turn_origin", "agent t2 -"), ("@agent_turn_end", "150 t1 quiet")]));
        // Case 32: no ids (`-`) -> the epoch decides.
        assert!(c(&[("@agent_turn_start", "100"), ("@agent_turn_end", "300 - loud")]));
        assert!(!c(&[("@agent_turn_start", "400"), ("@agent_turn_end", "300 - loud")]));
        assert!(c(&[("@agent_turn_start", "100"), ("@agent_turn_origin", "user - x"), ("@agent_turn_end", "300 t1 loud")]));
        // A re-armed turn (TE unset) reads open; TE without TS: closed.
        assert!(c(&[("@agent_turn_end", "300 - loud")]));
    }

    #[test]
    fn linked_windows() {
        let rs = rows(&[
            raw(&[("window_id", "@1"), ("session_name", "agents"), ("@space_hidden", "1"), ("window_index", "4")]),
            raw(&[("window_id", "@2"), ("session_name", "main"), ("window_index", "1")]),
            raw(&[("window_id", "@1"), ("session_name", "main"), ("window_index", "2"), ("@agent_state", "running")]),
            raw(&[("window_id", "@1"), ("session_name", "other"), ("window_index", "3")]),
            raw(&[("window_id", ""), ("session_name", "x")]),
        ]);
        assert_eq!(rs.len(), 2);
        assert_eq!((rs[0].window_id.as_str(), rs[0].session.as_str(), rs[0].window_index, rs[0].linked), ("@1", "main", 2, 3));
        assert_eq!(rs[0].state, "running");
        assert_eq!(rs[0].places, vec![("agents".to_string(), 4), ("main".to_string(), 2), ("other".to_string(), 3)]);
        assert!(rs[0].at_place("agents", 4) && rs[0].at_place("main", 2) && !rs[0].at_place("main", 4));
        assert_eq!((rs[1].window_id.as_str(), rs[1].linked), ("@2", 1));
        assert_eq!(rs[1].places, vec![("main".to_string(), 1)]);
        // All hidden: the first row wins.
        let rs = rows(&[
            raw(&[("window_id", "@1"), ("session_name", "a"), ("@space_hidden", "1")]),
            raw(&[("window_id", "@1"), ("session_name", "b"), ("@space_hidden", "1")]),
        ]);
        assert_eq!((rs[0].session.as_str(), rs[0].linked), ("a", 2));
    }
}
