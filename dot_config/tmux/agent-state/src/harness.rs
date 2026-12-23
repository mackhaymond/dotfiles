//! Claude session files -> [`HarnessRec`] (contract section 2.2), with no
//! fork: every `*.json` in the dirs of `$AGENT_STATUS_CLAUDE_SESSIONS` (colon
//! list; default `$HOME/.claude/sessions:$HOME/.claude-abby/sessions` and the
//! `cswap run` profiles', see [`session_dirs`]), cached by (path, mtime, size). Also the one `--deep` input (`ps`, section 3
//! `safe_to_close`).
//!
//! CODEX (2026-12-14) has an H too: `codex-<pid>.json`, the record
//! `codex-session-track` writes per frontend (in
//! `$AGENT_STATUS_CODEX_RECORDS`, else its own state dir, see
//! [`codex_record_dirs`]) gives the pid (`ppid`), the session and the pane
//! (`env.tmux_pane`); the status comes from the thread's rollout - the
//! window's `@agent_rollout`, else the record's `transcript_path` - read
//! by [`rollout_status`] (cached by (path, mtime, size), bounded tail).
//!
//! OWNER: A.

use crate::input::WindowRow;
use crate::json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The env var listing the session dirs (colon separated).
pub const SESSIONS_ENV: &str = "AGENT_STATUS_CLAUDE_SESSIONS";
/// The env var naming the codex record dirs (colon separated).
pub const CODEX_RECORDS_ENV: &str = "AGENT_STATUS_CODEX_RECORDS";
/// [`HarnessRec::tool`] of a codex record (a Claude session file's is "").
pub const CODEX: &str = "codex";
/// [`HarnessInfo`](crate::record::HarnessInfo) `source` of a codex H.
pub const CODEX_SOURCE: &str = "codex-rollout";
/// How much of a rollout's end [`rollout_status`] reads (the watcher's
/// CODEX_TAIL_BYTES: the end of a turn fits with room to spare).
pub const ROLLOUT_TAIL: u64 = 65536;

/// One Claude session file. Keys used: `pid`, `sessionId`, `tmux`
/// (`"<session>:@W.%P"`), `status` (`busy|idle|waiting`), `statusUpdatedAt`
/// (ms), `updatedAt` (ms).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HarnessRec {
    /// The file it came from.
    pub path: PathBuf,
    /// `pid`.
    pub pid: Option<i32>,
    /// `sessionId` ("" when missing).
    pub session_id: String,
    /// `tmux` split: `<session>` part.
    pub tmux_session: String,
    /// `tmux` split: `@W` part ("" when missing).
    pub window_id: String,
    /// `tmux` split: `%P` part ("" when missing).
    pub pane_id: String,
    /// `status` as written: `busy|idle|waiting` ("" when missing).
    pub status: String,
    /// `statusUpdatedAt` (epoch ms).
    pub status_at_ms: Option<i64>,
    /// `updatedAt` (epoch ms).
    pub updated_at_ms: Option<i64>,
    /// `kill(pid, 0)` is 0 or EPERM, checked at each scan (never cached);
    /// false without a pid. Record `alive` (section 2.3) reads this, so tests
    /// can set it directly.
    pub alive: bool,
    /// Whose record: "" = a Claude session file, [`CODEX`] = a codex one
    /// (its `window_id` filled from the window holding its pane, and
    /// `status` / `status_at_ms` from the rollout, by
    /// [`HarnessCache::records_for`]).
    pub tool: String,
    /// A codex record's `transcript_path` (its rollout; "" otherwise).
    pub transcript: String,
    /// A codex record's `env.tmux_socket` (codex-terminal-owner's
    /// `realpath` of the server's socket; "" otherwise).
    pub socket: String,
    /// A codex record's `frontend_start`: the frontend's start as `ps -o
    /// lstart=` prints it, whitespace collapsed ("" otherwise).
    pub frontend_start: String,
    /// A codex record's `timestamp` (when it was written), epoch ms.
    pub written_ms: Option<i64>,
    /// A codex record: the rollout's last `task_started` turn_id
    /// ([`rollout_scan`]; "" unknown or not codex).
    pub turn_id: String,
    /// A codex record: that turn carries a `turn_attribution` (not a
    /// compaction's own turn; None unknown: [`RolloutScan::attributed`]).
    pub turn_attributed: Option<bool>,
}

impl HarnessRec {
    /// A codex record (else a Claude session file).
    pub fn is_codex(&self) -> bool {
        self.tool == CODEX
    }
}

/// `codex-session-track`'s `state_dir()`, in its order:
/// `$TMUX_ASSISTANT_RESURRECT_DIR`, `$XDG_RUNTIME_DIR`, `$TMPDIR`, `/tmp`
/// (the first set), with `tmux-assistant-resurrect` appended unless it
/// already ends so. `$AGENT_STATUS_CODEX_RECORDS` (colon list, non-empty)
/// overrides it (tests).
pub fn codex_record_dirs() -> Vec<PathBuf> {
    if let Ok(v) = std::env::var(CODEX_RECORDS_ENV) {
        if !v.is_empty() {
            return v.split(':').filter(|p| !p.is_empty()).map(PathBuf::from).collect();
        }
    }
    let base = ["TMUX_ASSISTANT_RESURRECT_DIR", "XDG_RUNTIME_DIR", "TMPDIR"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "/tmp".to_string());
    let base = PathBuf::from(base);
    if base.file_name().and_then(|n| n.to_str()) == Some("tmux-assistant-resurrect") {
        vec![base]
    } else {
        vec![base.join("tmux-assistant-resurrect")]
    }
}

/// One codex record's text (`codex-session-track`: the SessionStart payload
/// plus `tool`, `ppid` = the frontend pid, `env.tmux_pane`) -> its record:
/// pid, session id, pane, transcript; status unknown until
/// [`HarnessCache::records_for`]. None unless a JSON object with tool codex.
pub fn parse_codex(path: &Path, text_in: &str) -> Option<HarnessRec> {
    let v = json::parse(text_in).ok()?;
    if !matches!(v, Value::Obj(_)) || v.get("tool").and_then(Value::as_str) != Some(CODEX) {
        return None;
    }
    let pane = text(v.get("env").and_then(|e| e.get("tmux_pane")));
    let pane_ok = pane.len() > 1 && pane.starts_with('%') && pane[1..].bytes().all(|b| b.is_ascii_digit());
    Some(HarnessRec {
        path: path.to_path_buf(),
        pid: int(v.get("ppid")).and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 0),
        session_id: text(v.get("session_id")),
        pane_id: if pane_ok { pane } else { String::new() },
        tool: CODEX.to_string(),
        transcript: text(v.get("transcript_path")),
        socket: text(v.get("env").and_then(|e| e.get("tmux_socket"))),
        frontend_start: text(v.get("frontend_start")).split_whitespace().collect::<Vec<_>>().join(" "),
        written_ms: iso_ms(&text(v.get("timestamp"))),
        ..HarnessRec::default()
    })
}

/// A process's start (epoch seconds), from the kernel (`proc_pidinfo`
/// PROC_PIDTBSDINFO's `pbi_start_tvsec`, no fork); None when it is gone or
/// unreadable.
#[cfg(target_os = "macos")]
pub fn pid_start(pid: i32) -> Option<i64> {
    extern "C" {
        fn proc_pidinfo(pid: i32, flavor: i32, arg: u64, buffer: *mut u8, buffersize: i32) -> i32;
    }
    const PROC_PIDTBSDINFO: i32 = 3;
    // sizeof(struct proc_bsdinfo); pbi_start_tvsec at byte 120.
    const SIZE: usize = 136;
    if pid <= 0 {
        return None;
    }
    let mut buf = [0u8; SIZE];
    // SAFETY: the buffer is SIZE bytes, as passed; the kernel writes at most that.
    let n = unsafe { proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, buf.as_mut_ptr(), SIZE as i32) };
    if n != SIZE as i32 {
        return None;
    }
    let sec = u64::from_ne_bytes(buf[120..128].try_into().ok()?);
    i64::try_from(sec).ok().filter(|s| *s > 0)
}

#[cfg(not(target_os = "macos"))]
pub fn pid_start(_: i32) -> Option<i64> {
    None
}

/// Epoch seconds as `ps -o lstart=` prints them in local time, whitespace
/// collapsed: `"Mon Dec 14 20:50:01 2026"`, `"Tue Dec 1 09:01:02 2026"`.
pub fn lstart(epoch: i64) -> Option<String> {
    #[repr(C)]
    struct Tm {
        sec: i32,
        min: i32,
        hour: i32,
        mday: i32,
        mon: i32,
        year: i32,
        wday: i32,
        yday: i32,
        isdst: i32,
        gmtoff: i64,
        zone: *const std::ffi::c_char,
    }
    extern "C" {
        fn localtime_r(t: *const i64, tm: *mut Tm) -> *mut Tm;
    }
    let mut tm = Tm { sec: 0, min: 0, hour: 0, mday: 0, mon: 0, year: 0, wday: 0, yday: 0, isdst: 0, gmtoff: 0, zone: std::ptr::null() };
    // SAFETY: both pointers are valid for the call; localtime_r is reentrant.
    if unsafe { localtime_r(&epoch, &mut tm) }.is_null() {
        return None;
    }
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    Some(format!(
        "{} {} {} {:02}:{:02}:{:02} {}",
        DAYS.get(tm.wday as usize)?,
        MONS.get(tm.mon as usize)?,
        tm.mday,
        tm.hour,
        tm.min,
        tm.sec,
        tm.year + 1900
    ))
}

/// Is `pid` the very process a codex record names: alive, and started when
/// the record says (`frontend_start`)? A pid the kernel reused for another
/// process fails the start check.
pub fn frontend_live(pid: i32, frontend_start: &str) -> bool {
    !frontend_start.is_empty() && pid_start(pid).and_then(lstart).is_some_and(|s| s == frontend_start)
}

/// A rollout's tail -> (`busy|idle|waiting|""`, that marker's epoch ms):
/// the LAST of its turn markers decides - event_msg `task_started` busy,
/// `task_complete` / `turn_aborted` idle - and an open question to the user
/// (a `request_user_input` function_call with no function_call_output of
/// the same call_id, and no turn end, after it) waiting, as Claude's
/// session status says `waiting` while a dialog is up. An answered question
/// is busy (the turn goes on). No marker in a tail that holds the file's
/// start (its `session_meta` line) or nothing: "" (unknown). No marker in
/// a tail that does NOT reach the start: busy, time None - a turn that has
/// written more than the tail since its task_started (624 of 856 real
/// turns wrote > 64 KB; the first task_started follows session_meta
/// within ~22 KB, so a file's start always shows one). The
/// line shapes are the watcher's `codex_tail`'s (agent-tab-watcher.sh),
/// matched the same way: as literal substrings of the whole line, the
/// line's own first-key `timestamp` (`"YYYY-MM-DDTHH:MM:SS"` UTC; a line
/// the tail cut has none: marker kept, time None).
pub fn rollout_status(tail: &str) -> (String, Option<i64>) {
    let s = rollout_scan(tail);
    (s.status, s.at)
}

/// [`rollout_scan`]'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RolloutScan {
    /// `busy|idle|waiting|""`, as [`rollout_status`].
    pub status: String,
    /// That marker's epoch ms.
    pub at: Option<i64>,
    /// The last `task_started`'s `turn_id` ("" when none is in the tail).
    pub turn_id: String,
    /// That `task_started` carries codex 0.177's `"turn_attribution"`: a
    /// turn a user or an agent started. A COMPACTION's task_started has
    /// none (/compact runs as a turn of its own: task_started, compacted,
    /// task_complete; no prompt hook) - the watcher's cx_attr. None when no
    /// task_started in the tail has one (a codex before 0.177 writes none:
    /// unknown).
    pub attributed: Option<bool>,
    /// The first time in the tail, epoch ms.
    pub first: Option<i64>,
}

impl RolloutScan {
    /// What the rollout says of a frontend that started at `start_ms`: a
    /// marker (or, for a turn older than the tail, the tail itself) from
    /// before it is another process's turn. A `codex resume` has a record
    /// from its launch and writes no turn until its first prompt, so its
    /// thread's old open turn, question or end must not read as its own:
    /// unknown, as with no record.
    fn since(self, start_ms: i64) -> RolloutScan {
        match self.at.or(self.first) {
            Some(t) if t < start_ms && !self.status.is_empty() => RolloutScan { first: self.first, ..RolloutScan::default() },
            _ => self,
        }
    }
}

/// [`rollout_status`] plus the last turn's id and attribution - the
/// watcher's `codex_tail` (cx_mark/cx_ts, cx_tid, cx_attr), the same rule.
/// A question is a top-level `request_user_input` function_call, or (CODE
/// MODE, codex 0.177) a `custom_tool_call` `exec` cell whose JS input calls
/// `tools.<ns>request_user_input(` (not `_async`) once its strings and
/// comments are blanked ([`strip_js`]: a mention asks nothing); it stays
/// open until a `retained_context` `verified_answer`, an output of the same
/// call_id that is not the cell yielding ("Script running with cell ID"),
/// or a turn marker - never another cell's output.
pub fn rollout_scan(tail: &str) -> RolloutScan {
    const STARTED: &str = "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"";
    const COMPLETE: &str = "\"type\":\"event_msg\",\"payload\":{\"type\":\"task_complete\"";
    const ABORTED: &str = "\"type\":\"event_msg\",\"payload\":{\"type\":\"turn_aborted\"";
    const CALL: &str = "\"type\":\"response_item\",\"payload\":{\"type\":\"function_call\",";
    const CCALL: &str = "\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call\",";
    const OUTPUT: &str = "\"type\":\"response_item\",\"payload\":{\"type\":\"function_call_output\"";
    const COUTPUT: &str = "\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call_output\"";
    const VERIFIED: &str = "\"type\":\"retained_context\",\"payload\":{\"type\":\"verified_answer\"";
    const ASK: &str = "\"name\":\"request_user_input\"";
    let call_id = |l: &str| -> Option<String> {
        let i = l.find("\"call_id\":\"")? + 11;
        let rest = &l[i..];
        Some(rest[..rest.find('"')?].to_string())
    };
    let field = |l: &str, k: &str| -> String {
        l.find(k).and_then(|i| {
            let rest = &l[i + k.len()..];
            rest.find('"').map(|e| rest[..e].to_string())
        }).unwrap_or_default()
    };
    // `tools.` + [A-Za-z0-9_]* + `request_user_input` + spaces + `(` in the
    // cell's input with strings and comments blanked: a call, not a mention
    // and not the _async one (the watcher's exec_asks).
    let exec_asks = |l: &str| -> bool {
        let Some(p) = l.find("\"input\":\"") else { return false };
        let s = strip_js(&l[p + 9..]);
        s.match_indices("request_user_input").any(|(i, m)| {
            let after = s[i + m.len()..].trim_start_matches(' ').starts_with('(');
            let pre = s[..i].trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
            after && pre.ends_with("tools.")
        })
    };
    let mut st = "";
    let mut at: Option<i64> = None;
    // (call id, its time)
    let mut ask: Option<(String, Option<i64>)> = None;
    let mut meta = false;
    let mut any = false;
    let mut turn_id = String::new();
    let mut attr = false;
    let mut any_attr = false;
    let first = tail.lines().find_map(line_ms);
    for l in tail.lines() {
        any |= !l.trim().is_empty();
        meta |= l.contains("\"type\":\"session_meta\"");
        if l.contains(STARTED) {
            (st, at, ask) = ("busy", line_ms(l), None);
            turn_id = field(l, "\"turn_id\":\"");
            attr = l.contains("\"turn_attribution\":{");
            any_attr |= attr;
        } else if l.contains(COMPLETE) || l.contains(ABORTED) {
            (st, at, ask) = ("idle", line_ms(l), None);
        } else if (l.contains(CALL) && l.contains(ASK))
            || (l.contains(CCALL) && l.contains("\"name\":\"exec\"") && exec_asks(l))
        {
            if let Some(id) = call_id(l) {
                ask = Some((id, line_ms(l)));
            }
        } else if ask.is_some() && l.contains(VERIFIED) {
            ask = None;
            st = "busy";
        } else if l.contains(OUTPUT) || l.contains(COUTPUT) {
            if let Some((id, _)) = &ask {
                if call_id(l).as_deref() == Some(id.as_str()) && !l.contains("Script running with cell ID") {
                    ask = None;
                    st = "busy";
                }
            }
        }
    }
    let attributed = any_attr.then_some(attr);
    if let Some((_, t)) = ask {
        return RolloutScan { status: "waiting".into(), at: t, turn_id, attributed, first };
    }
    if st.is_empty() && any && !meta {
        return RolloutScan { status: "busy".into(), at: None, turn_id, attributed, first };
    }
    RolloutScan { status: st.to_string(), at, turn_id, attributed, first }
}

/// An exec cell's input as the rollout line holds it (JSON-escaped JS) with
/// its strings and comments blanked, in the watcher's `exec_asks` order of
/// passes: `\"..\"` (the escaped double quote; inside, any char but a
/// backslash, or a backslash and a non-quote) -> `""`; `'..'` (no quote or
/// backslash inside) -> `''`; backquoted -> two backquotes; `/*..*/` and
/// `//` to the escaped `\n` (or the end) -> nothing. An unclosed opener is
/// kept as text.
pub fn strip_js(s: &str) -> String {
    let b = s.as_bytes();
    // pass 1: \"...\"
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && b.get(i + 1) == Some(&b'"') {
            let mut j = i + 2;
            let mut end = None;
            while j < b.len() {
                if b[j] == b'\\' {
                    match b.get(j + 1) {
                        Some(b'"') => { end = Some(j + 2); break; }
                        Some(_) => j += 2,
                        None => break,
                    }
                } else {
                    j += 1;
                }
            }
            if let Some(e) = end {
                out.extend_from_slice(b"\"\"");
                i = e;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    // passes 2 and 3: '...' and `...`, nothing special inside but the
    // closer (and, for '...', no backslash).
    for q in [b'\'', b'`'] {
        let b = std::mem::take(&mut out);
        let mut i = 0;
        while i < b.len() {
            if b[i] == q {
                let close = b[i + 1..].iter().position(|&c| c == q || (q == b'\'' && c == b'\\'));
                if let Some(k) = close.filter(|&k| b[i + 1 + k] == q) {
                    out.extend_from_slice(&[q, q]);
                    i += k + 2;
                    continue;
                }
            }
            out.push(b[i]);
            i += 1;
        }
    }
    // pass 4: /* ... */
    let b = std::mem::take(&mut out);
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            if let Some(k) = b[i + 2..].windows(2).position(|w| w == b"*/") {
                i += k + 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    // pass 5: // to the escaped \n
    let b = std::mem::take(&mut out);
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'/' && b.get(i + 1) == Some(&b'/') {
            let mut j = i + 2;
            while j < b.len() {
                if b[j] == b'\\' {
                    match b.get(j + 1) {
                        Some(b'n') | None => break,
                        Some(_) => j += 2,
                    }
                } else {
                    j += 1;
                }
            }
            i = j;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A rollout line's leading `{"timestamp":"YYYY-MM-DDTHH:MM:SS` as epoch ms
/// (UTC, whole seconds); None when the line does not start so.
fn line_ms(l: &str) -> Option<i64> {
    iso_ms(l.strip_prefix("{\"timestamp\":\"")?)
}

/// `"YYYY-MM-DDTHH:MM:SS…"` (UTC) as epoch ms, whole seconds.
fn iso_ms(s: &str) -> Option<i64> {
    let t = s.get(..19)?;
    let b = t.as_bytes();
    let shape = b.len() == 19 && b[4] == b'-' && b[7] == b'-' && b[10] == b'T' && b[13] == b':' && b[16] == b':';
    let n = |r: std::ops::Range<usize>| t.get(r).filter(|s| s.bytes().all(|c| c.is_ascii_digit()))?.parse::<i64>().ok();
    if !shape {
        return None;
    }
    let (y, mo, d, h, mi, s) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm), proleptic Gregorian.
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some((days * 86400 + h * 3600 + mi * 60 + s) * 1000)
}

/// The last [`ROLLOUT_TAIL`] bytes of `path` as text (a split UTF-8
/// sequence at the cut is replaced, never an error); None when unreadable.
fn read_tail(path: &Path) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len > ROLLOUT_TAIL {
        f.seek(SeekFrom::Start(len - ROLLOUT_TAIL)).ok()?;
    }
    let mut buf = Vec::with_capacity(len.min(ROLLOUT_TAIL) as usize);
    f.take(ROLLOUT_TAIL).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// `$AGENT_STATUS_CLAUDE_SESSIONS` split on `:` (empty parts dropped), else
/// `$HOME/.claude/sessions`, `$HOME/.claude-abby/sessions` and every `cswap
/// run N` profile's (`$HOME/.claude-swap-backup/sessions/<N>-<email>/sessions`,
/// the dirs the watcher's `gate_status` reads). A `*` component stands for
/// every directory there: [`expand`] it at each look, profiles come and go.
/// An empty value counts as unset (`${VAR:-default}`), like the pause dir.
pub fn session_dirs() -> Vec<PathBuf> {
    if let Ok(v) = std::env::var(SESSIONS_ENV) {
        if !v.is_empty() {
            return v.split(':').filter(|p| !p.is_empty()).map(PathBuf::from).collect();
        }
    }
    match std::env::var("HOME") {
        Ok(h) if !h.is_empty() => {
            let h = PathBuf::from(h);
            vec![h.join(".claude/sessions"), h.join(".claude-abby/sessions"), h.join(".claude-swap-backup/sessions/*/sessions")]
        }
        _ => Vec::new(),
    }
}

/// `dir` split at its `*` component: (what is before it, what is after).
fn star(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut it = dir.components();
    let before: PathBuf = it.by_ref().take_while(|c| c.as_os_str() != "*").collect();
    (before != dir).then(|| (before, it.as_path().to_path_buf()))
}

/// `dirs` with each `*` one replaced by the directories it names now, sorted.
pub fn expand(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in dirs {
        let Some((before, after)) = star(d) else {
            out.push(d.clone());
            continue;
        };
        let mut hits: Vec<PathBuf> =
            std::fs::read_dir(before).into_iter().flatten().flatten().map(|e| e.path().join(&after)).filter(|p| p.is_dir()).collect();
        hits.sort();
        out.extend(hits);
    }
    out
}

/// Where each `*` dir's matches appear (for watch.rs: a new profile).
pub fn star_roots(dirs: &[PathBuf]) -> Vec<PathBuf> {
    dirs.iter().filter_map(|d| star(d)).map(|(before, _)| before).collect()
}

/// A JSON number (or all-digit string) as an i64.
fn int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Num(n) if n.is_finite() => Some(*n as i64),
        Value::Str(s) => crate::input::digits(s),
        _ => None,
    }
}

/// A JSON string field ("" when missing or not a string).
fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").to_string()
}

/// `"<session>:@W.%P"` -> (session, `@W`, `%P`); the parts that do not
/// have that shape are "".
fn split_tmux(t: &str) -> (String, String, String) {
    let Some((sess, rest)) = t.rsplit_once(':') else { return (String::new(), String::new(), String::new()) };
    let (w, p) = rest.split_once('.').unwrap_or((rest, ""));
    let ok = |s: &str, c: char| s.len() > 1 && s.starts_with(c) && s[1..].bytes().all(|b| b.is_ascii_digit());
    let w = if ok(w, '@') { w } else { "" };
    let p = if ok(p, '%') { p } else { "" };
    (sess.to_string(), w.to_string(), p.to_string())
}

/// One file's text -> its record (`alive` false; the scan sets it). None
/// when it is not a JSON object.
pub fn parse(path: &Path, text_in: &str) -> Option<HarnessRec> {
    let v = json::parse(text_in).ok()?;
    if !matches!(v, Value::Obj(_)) {
        return None;
    }
    let (tmux_session, window_id, pane_id) = split_tmux(&text(v.get("tmux")));
    Some(HarnessRec {
        path: path.to_path_buf(),
        pid: int(v.get("pid")).and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 0),
        session_id: text(v.get("sessionId")),
        tmux_session,
        window_id,
        pane_id,
        status: text(v.get("status")),
        status_at_ms: int(v.get("statusUpdatedAt")),
        updated_at_ms: int(v.get("updatedAt")),
        alive: false,
        ..HarnessRec::default()
    })
}

/// `kill(pid, 0)` is 0 or EPERM (alive), ESRCH (gone). False for pid <= 0.
pub fn pid_alive(pid: i32) -> bool {
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    const EPERM: i32 = 1;
    if pid <= 0 {
        return false;
    }
    // SAFETY: signal 0 only checks that the process exists; pid > 0 names one
    // process (never a group).
    let rc = unsafe { kill(pid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(EPERM)
}

/// A file's change stamp: (mtime, size).
type Stamp = (Option<SystemTime>, u64);

/// The session files, scanned without forks and cached by (path, mtime,
/// size): an unchanged file is not re-read or re-parsed. The codex records
/// the same way, and the rollouts their status is read from.
#[derive(Debug, Default)]
pub struct HarnessCache {
    dirs: Vec<PathBuf>,
    /// path -> ((mtime, size), parsed record or None for a malformed file).
    entries: HashMap<PathBuf, (Stamp, Option<HarnessRec>)>,
    /// The codex record dirs ([`codex_record_dirs`]; none from `with_dirs`).
    codex_dirs: Vec<PathBuf>,
    /// Codex records, as `entries`.
    codex: HashMap<PathBuf, (Stamp, Option<HarnessRec>)>,
    /// rollout path -> (stamp, [`rollout_status`]); kept for the rollouts
    /// the last [`HarnessCache::records_for`] asked about only.
    rollouts: HashMap<PathBuf, (Stamp, RolloutScan)>,
}

/// Every `*.json` file in `dirs` whose name starts with `prefix` (any, for
/// ""), into `cache` (re-read only when its stamp moved; a removed one
/// forgotten), each parsed by `parse_one`.
fn scan_dirs(
    dirs: &[PathBuf],
    prefix: &str,
    cache: &mut HashMap<PathBuf, (Stamp, Option<HarnessRec>)>,
    parse_one: fn(&Path, &str) -> Option<HarnessRec>,
) {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for e in rd.flatten() {
            let path = e.path();
            if path.extension().and_then(|x| x.to_str()) != Some("json")
                || !path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(prefix))
            {
                continue;
            }
            // stat follows a symlink; a vanished or non-file entry is skipped.
            let Ok(md) = std::fs::metadata(&path) else { continue };
            if !md.is_file() || !seen.insert(path.clone()) {
                continue;
            }
            let st = (md.modified().ok(), md.len());
            if cache.get(&path).is_some_and(|(s, _)| *s == st) {
                continue;
            }
            // A file that cannot be read now (mid-rename) is malformed for
            // this scan; its stamp is kept so the next change re-reads it.
            let rec = std::fs::read_to_string(&path).ok().and_then(|t| parse_one(&path, &t));
            cache.insert(path, (st, rec));
        }
    }
    cache.retain(|p, _| seen.contains(p));
}

impl HarnessCache {
    /// A cache over [`session_dirs`] and [`codex_record_dirs`].
    pub fn from_env() -> HarnessCache {
        HarnessCache { codex_dirs: codex_record_dirs(), ..HarnessCache::with_dirs(session_dirs()) }
    }

    /// A cache over `dirs` (Claude session files only).
    pub fn with_dirs(dirs: Vec<PathBuf>) -> HarnessCache {
        HarnessCache { dirs, ..HarnessCache::default() }
    }

    /// A cache over Claude session `dirs` and codex record `codex_dirs`.
    pub fn with_codex_dirs(dirs: Vec<PathBuf>, codex_dirs: Vec<PathBuf>) -> HarnessCache {
        HarnessCache { codex_dirs, ..HarnessCache::with_dirs(dirs) }
    }

    /// Re-list the dirs and re-stat every file; re-read only changed ones
    /// and forget removed ones. A missing dir is empty, never an error.
    /// Codex records: `codex-*.json` in the codex dirs.
    pub fn scan(&mut self) {
        scan_dirs(&expand(&self.dirs), "", &mut self.entries, parse);
        scan_dirs(&self.codex_dirs, "codex-", &mut self.codex, parse_codex);
    }

    /// [`HarnessCache::records`], then every codex record OF THIS SERVER
    /// (`socket`, the server `rows` came from: the record's `tmux_socket`
    /// must name the same file) whose pane is in one of `rows` and that was
    /// written after that server started (pane ids restart with a server, so
    /// a record a killed codex left behind from an earlier server would
    /// otherwise join whatever pane now has its id): `window_id` that
    /// window's, `alive` checked now - the pid alive AND started when the
    /// record says ([`frontend_live`]: a reused pid is not the frontend) -
    /// and, alive only (a dead frontend's record says nothing about a
    /// turn), `status` / `status_at_ms` from [`rollout_status`] over the
    /// window's `@agent_rollout`, else the record's transcript, of a turn
    /// since that frontend started ([`RolloutScan::since`]). The rollout
    /// is read only when its (mtime, size) moved since the last call. A
    /// codex record no window holds is left out (no window to answer for).
    /// A codex record's `alive` false is NOT "gone" (records outlive a
    /// killed frontend): record.rs reads it as unknown.
    pub fn records_for(&mut self, rows: &[WindowRow], socket: &Path) -> Vec<HarnessRec> {
        let mut v = self.records();
        let mut asked: HashSet<PathBuf> = HashSet::new();
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let sock = canon(socket);
        let mut codex: Vec<HarnessRec> = self.codex.values().filter_map(|(_, r)| r.clone()).collect();
        codex.sort_by(|a, b| a.path.cmp(&b.path));
        for mut r in codex {
            if r.pane_id.is_empty() || r.socket.is_empty() || canon(Path::new(&r.socket)) != sock {
                continue;
            }
            let Some(row) = rows.iter().find(|w| w.panes.iter().any(|p| p.id == r.pane_id)) else { continue };
            if let (Some(w), Some(st)) = (r.written_ms, row.start_time) {
                if w < st * 1000 {
                    continue;
                }
            }
            r.window_id = row.window_id.clone();
            r.alive = r.pid.is_some_and(|p| frontend_live(p, &r.frontend_start));
            if r.alive {
                let rp = Some(row.rollout.trim()).filter(|s| !s.is_empty()).unwrap_or(r.transcript.as_str());
                if !rp.is_empty() {
                    let rp = PathBuf::from(rp);
                    if let Ok(md) = std::fs::metadata(&rp) {
                        let st = (md.modified().ok(), md.len());
                        let hit = self.rollouts.get(&rp).filter(|(s, _)| *s == st).map(|(_, x)| x.clone());
                        let sc = match hit {
                            Some(x) => x,
                            None => {
                                let x = read_tail(&rp).map(|t| rollout_scan(&t)).unwrap_or_default();
                                self.rollouts.insert(rp.clone(), (st, x.clone()));
                                x
                            }
                        };
                        // (Alive: its pid's start is its record's.)
                        let sc = match r.pid.and_then(pid_start) {
                            Some(s) => sc.since(s * 1000),
                            None => sc,
                        };
                        r.status = sc.status;
                        r.status_at_ms = sc.at;
                        r.turn_id = sc.turn_id;
                        r.turn_attributed = sc.attributed;
                        r.updated_at_ms = md.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
                        asked.insert(rp);
                    }
                }
            }
            v.push(r);
        }
        self.rollouts.retain(|p, _| asked.contains(p));
        v
    }

    /// Every parsed record of the last scan, `alive` re-checked now, in
    /// path order.
    pub fn records(&self) -> Vec<HarnessRec> {
        let mut v: Vec<HarnessRec> = self
            .entries
            .values()
            .filter_map(|(_, r)| r.clone())
            .map(|mut r| {
                r.alive = r.pid.is_some_and(pid_alive);
                r
            })
            .collect();
        v.sort_by(|a, b| a.path.cmp(&b.path));
        v
    }
}

/// Section 2.2: the H for one window. None unless `@agent_kind` is `claude`
/// (a Claude session file) or `codex` (a codex record, see
/// [`HarnessCache::records_for`]).
/// Joined by `@W` == window_id and `%P` in its panes. "Several files for one
/// window: prefer a live pid (`kill(pid,0)` is 0 or EPERM), then the greatest
/// `updatedAt`." (`alive` is read from the record, as the scan set it; a
/// tie goes to the first in `recs` order.)
pub fn pick<'a>(recs: &'a [HarnessRec], row: &WindowRow) -> Option<&'a HarnessRec> {
    let codex = match row.kind.trim() {
        "claude" => false,
        CODEX => true,
        _ => return None,
    };
    let mut best: Option<&HarnessRec> = None;
    for r in recs {
        if r.is_codex() != codex
            || r.window_id.is_empty()
            || r.window_id != row.window_id
            || !row.panes.iter().any(|p| p.id == r.pane_id)
        {
            continue;
        }
        let key = |r: &HarnessRec| (r.alive, r.updated_at_ms.unwrap_or(i64::MIN));
        if best.is_none_or(|b| key(r) > key(b)) {
            best = Some(r);
        }
    }
    best
}

/// `ps -eo ppid=,comm=` output -> the ppids of `caffeinate` processes
/// (`comm` may be a full path).
fn parse_caffeinate(ps: &str) -> HashSet<i32> {
    ps.lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (ppid, comm) = l.split_once(char::is_whitespace)?;
            let comm = comm.trim();
            let base = comm.rsplit('/').next().unwrap_or(comm);
            (base == "caffeinate").then(|| ppid.parse::<i32>().ok()).flatten()
        })
        .collect()
}

/// Section 3 `safe_to_close` `--deep`: ONE `ps -eo ppid=,comm=` fork -> the
/// set of ppids that have a `caffeinate` child ("Claude holds caffeinate").
/// Err when ps fails (the caller treats it as an error, exit 2).
pub fn caffeinate_parents() -> Result<HashSet<i32>, String> {
    let mut c = std::process::Command::new("ps");
    c.args(["-eo", "ppid=,comm="]);
    let o = crate::tmux::run_with_timeout(c, crate::tmux::TMUX_TIMEOUT).map_err(|e| format!("ps: {e}"))?;
    if !o.ok() {
        let e = crate::tmux::one_line(&o.stderr);
        return Err(if e.is_empty() { "ps failed".into() } else { format!("ps: {e}") });
    }
    Ok(parse_caffeinate(&o.stdout))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"{"pid":12499,"sessionId":"a740","cwd":"/x","tmux":"agents:@135.%142","status":"busy","updatedAt":1796500644837,"statusUpdatedAt":1796500644830}"#;

    #[test]
    fn parse_session_file() {
        let r = parse(Path::new("/s/12499.json"), FILE).unwrap();
        assert_eq!(r.pid, Some(12499));
        assert_eq!(r.session_id, "a740");
        assert_eq!((r.tmux_session.as_str(), r.window_id.as_str(), r.pane_id.as_str()), ("agents", "@135", "%142"));
        assert_eq!(r.status, "busy");
        assert_eq!((r.status_at_ms, r.updated_at_ms), (Some(1796500644830), Some(1796500644837)));
        assert!(!r.alive);
        assert_eq!(parse(Path::new("x"), "[1]"), None);
        assert_eq!(parse(Path::new("x"), "{"), None);
        let r = parse(Path::new("x"), r#"{"tmux":"junk","pid":"7"}"#).unwrap();
        assert_eq!((r.window_id.as_str(), r.pane_id.as_str(), r.pid), ("", "", Some(7)));
        assert_eq!(split_tmux("a:b:@1.%2"), ("a:b".into(), "@1".into(), "%2".into()));
    }

    #[test]
    fn alive_check() {
        assert!(pid_alive(std::process::id() as i32));
        assert!(pid_alive(1), "launchd: EPERM counts as alive");
        assert!(!pid_alive(0));
        assert!(!pid_alive(-5));
        assert!(!pid_alive(i32::MAX - 7));
    }

    fn rec(w: &str, p: &str, alive: bool, upd: i64, path: &str) -> HarnessRec {
        HarnessRec {
            path: PathBuf::from(path),
            window_id: w.into(),
            pane_id: p.into(),
            alive,
            updated_at_ms: Some(upd),
            ..HarnessRec::default()
        }
    }

    #[test]
    fn pick_rules() {
        let row = WindowRow::from_pairs(&[("window_id", "@1"), ("@agent_kind", "claude"), ("panes", "A0%5:10 p1%6:11")]);
        let recs = vec![
            rec("@1", "%5", false, 900, "a"),
            rec("@1", "%6", true, 100, "b"),
            rec("@1", "%9", true, 999, "c"),  // pane not in the window
            rec("@2", "%5", true, 999, "d"),  // other window
        ];
        assert_eq!(pick(&recs, &row).unwrap().path, PathBuf::from("b"), "a live pid first");
        let recs = vec![rec("@1", "%5", false, 100, "a"), rec("@1", "%6", false, 900, "b")];
        assert_eq!(pick(&recs, &row).unwrap().path, PathBuf::from("b"), "then the greatest updatedAt");
        let codex = WindowRow::from_pairs(&[("window_id", "@1"), ("@agent_kind", "codex"), ("panes", "A0%5:10")]);
        assert_eq!(pick(&recs, &codex), None, "claude only");
        assert_eq!(pick(&[], &row), None);
    }

    // Real codex rollout lines (trimmed bodies, shapes as written): 0.171
    // turn markers (rollout-2026-12-03T09-26-02-01a23cf1…) and a 2026-06
    // request_user_input call and its answer (rollout-2026-06-01T20-05-45-
    // 019e864b…, 0.163+'s "status"/"id" keys added to one call).
    const STARTED: &str = r#"{"timestamp":"2026-12-03T17:26:08.137Z","ordinal":5,"type":"event_msg","payload":{"type":"task_started","turn_id":"t1","started_at":1796318768}}"#;
    const COMPLETE: &str = r#"{"timestamp":"2026-12-03T17:26:41.501Z","ordinal":40,"type":"event_msg","payload":{"type":"task_complete","turn_id":"t1","last_agent_message":"done \"error\":{x}"}}"#;
    const ABORTED: &str = r#"{"timestamp":"2026-10-04T21:53:53.001Z","ordinal":594,"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"t1","reason":"interrupted"}}"#;
    const ASK: &str = r#"{"timestamp":"2026-06-02T03:08:58.924Z","ordinal":118,"type":"response_item","payload":{"type":"function_call","name":"request_user_input","arguments":"{\"questions\":[{\"header\":\"Direction\",\"id\":\"layout_direction\",\"question\":\"Which?\",\"call_id\":\"decoy\"}]}","call_id":"call_CHeX"}}"#;
    const ASK_NEW: &str = r#"{"timestamp":"2026-06-02T03:08:58.924Z","ordinal":118,"type":"response_item","payload":{"type":"function_call","status":"completed","id":"fc_1","name":"request_user_input","namespace":"functions","arguments":"{}","call_id":"call_CHeX"}}"#;
    const ANSWER: &str = r#"{"timestamp":"2026-06-02T03:10:44.790Z","ordinal":119,"type":"response_item","payload":{"type":"function_call_output","call_id":"call_CHeX","output":"{\"answers\":{}}"}}"#;
    const OTHER_OUT: &str = r#"{"timestamp":"2026-06-02T03:10:44.790Z","ordinal":119,"type":"response_item","payload":{"type":"function_call_output","id":"fco_1","call_id":"call_other","output":"x"}}"#;
    const TOOLS: &str = r#"{"timestamp":"2026-12-03T17:26:08.137Z","ordinal":2,"type":"response_item","payload":{"type":"additional_tools","tools":[{"type":"function","name":"request_user_input"}]}}"#;
    const META: &str = r#"{"timestamp":"2026-12-03T17:26:07.406Z","ordinal":0,"type":"session_meta","payload":{"account_scoped":true}}"#;

    #[test]
    fn rollout_markers() {
        let j = |ls: &[&str]| ls.join("\n") + "\n";
        let t1 = line_ms(STARTED).unwrap();
        assert_eq!(t1, 1_796_318_768_000, "17:26:08Z on 2026-12-03");
        assert_eq!(rollout_status(&j(&[TOOLS, STARTED])), ("busy".into(), Some(t1)));
        assert_eq!(rollout_status(&j(&[STARTED, COMPLETE])), ("idle".into(), line_ms(COMPLETE)));
        assert_eq!(rollout_status(&j(&[STARTED, ABORTED])).0, "idle");
        assert_eq!(rollout_status(&j(&[COMPLETE, STARTED])).0, "busy", "the last marker decides");
        assert_eq!(rollout_status(""), (String::new(), None), "no marker: unknown");
        assert_eq!(rollout_status(&j(&[META, TOOLS])).0, "", "the file's start, no turn yet: unknown");
        // A tail with no turn marker that does not reach the file's start:
        // a long turn whose task_started fell out of it (open).
        assert_eq!(rollout_status(&j(&[TOOLS, ANSWER])), ("busy".into(), None), "no marker, cut tail: open");
        assert_eq!(rollout_status(&j(&[META, STARTED, TOOLS])).0, "busy");
        // An open question: waiting, at the call; answered: busy again.
        for ask in [ASK, ASK_NEW] {
            assert_eq!(rollout_status(&j(&[STARTED, ask])), ("waiting".into(), line_ms(ask)));
            assert_eq!(rollout_status(&j(&[STARTED, ask, OTHER_OUT])).0, "waiting", "another call's output");
            assert_eq!(rollout_status(&j(&[STARTED, ask, ANSWER])).0, "busy");
            assert_eq!(rollout_status(&j(&[ask, ANSWER])).0, "busy", "answered: the turn goes on");
            assert_eq!(rollout_status(&j(&[STARTED, ask, ABORTED])).0, "idle", "Esc on the question");
        }
        // A line the tail cut: marker kept, no time.
        assert_eq!(rollout_status(&STARTED[5..]), ("busy".into(), None));
        assert_eq!(line_ms("{\"timestamp\":\"2026-13-03T17:26:08"), None);
    }

    // A REAL codex 0.177.4 run (2026-12-14, thread 01a277dd-0d01-…),
    // scrubbed: tests/fixtures/codex-0177/, cut at the moments that matter.
    // The watcher's tests read the same files through codex_tail.
    macro_rules! fx {
        ($n:literal) => {
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/codex-0177/", $n))
        };
    }

    #[test]
    fn rollout_scan_real_codex_0177() {
        // CODE MODE: a question asked from inside an exec cell is waiting,
        // at the cell's call; the verified_answer reopens the turn, and the
        // file at the turn's end is idle.
        let open = rollout_scan(fx!("exec-ask-open.jsonl"));
        assert_eq!(open.status, "waiting");
        assert_eq!(open.at, Some(iso_ms("2026-12-15T04:04:19").unwrap()));
        assert_eq!(open.attributed, Some(true));
        let done = fx!("exec-ask-answered.jsonl");
        assert_eq!(rollout_scan(done).status, "idle");
        let upto = |s: &str, pat: &str| -> String {
            let i = s.find(pat).expect(pat);
            s[..i + s[i..].find('\n').unwrap() + 1].to_string()
        };
        assert_eq!(rollout_scan(&upto(done, "\"verified_answer\"")).status, "busy", "answered");
        // The cell yielding while Mack thought ("Script running with cell
        // ID"), before any answer line: still waiting; ANOTHER cell's output
        // saying "Script completed" is not its answer (review 2026-12-15:
        // only the verified_answer or the ask cell's own output closes it).
        let call = open.turn_id.clone();
        let ask_line = open_ask_line(fx!("exec-ask-open.jsonl"));
        let cid = ask_line.split("\"call_id\":\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        let yielded = format!(
            "{}{{\"timestamp\":\"2026-12-15T04:04:30.000Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"custom_tool_call_output\",\"call_id\":\"{cid}\",\"output\":\"Script running with cell ID 3\"}}}}\n",
            fx!("exec-ask-open.jsonl")
        );
        assert_eq!(rollout_scan(&yielded).status, "waiting", "the cell's yield is no answer");
        let ran_out = format!(
            "{yielded}{{\"timestamp\":\"2026-12-15T04:04:40.000Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"function_call_output\",\"call_id\":\"call_w\",\"output\":\"Script completed\"}}}}\n"
        );
        assert_eq!(rollout_scan(&ran_out).status, "waiting", "another cell's output");
        let own_err = format!(
            "{yielded}{{\"timestamp\":\"2026-12-15T04:04:41.000Z\",\"type\":\"response_item\",\"payload\":{{\"type\":\"custom_tool_call_output\",\"call_id\":\"{cid}\",\"output\":\"Script failed\"}}}}\n"
        );
        assert_eq!(rollout_scan(&own_err).status, "busy", "the ask cell's own non-yield output");
        assert!(!call.is_empty());
        // A MENTION is no ask: in a comment, a string, or without `tools.`.
        let body = format!("{STARTED}\n{}\n", open_ask_line(fx!("exec-ask-open.jsonl")));
        assert_eq!(rollout_scan(&body).status, "waiting");
        for (from, to) in [
            ("const r = await tools.message_user__request_user_input(", "// tools.message_user__request_user_input(x)\\nconst r = f("),
            ("const r = await tools.message_user__request_user_input(", "/* tools.request_user_input( */ const r = f("),
            ("const r = await tools.message_user__request_user_input(", "const r = f(\\\"tools.request_user_input(\\\", "),
            ("const r = await tools.message_user__request_user_input(", "const r = f('tools.request_user_input(', "),
            ("const r = await tools.message_user__request_user_input(", "const r = request_user_input("),
            ("const r = await tools.message_user__request_user_input(", "const r = await tools.message_user__request_user_input_async("),
        ] {
            let t = body.replacen(from, to, 1);
            assert_ne!(t, body);
            assert_ne!(rollout_scan(&t).status, "waiting", "{to}");
        }
        // ...while a real call after a comment still is one.
        let t = body.replacen("const r = await", "// a note\\nconst r = await", 1);
        assert_eq!(rollout_scan(&t).status, "waiting");
        // A codex that writes no turn_attribution at all (< 0.177): unknown.
        assert_eq!(rollout_scan(&format!("{STARTED}\n")).attributed, None);
        // NOT A COMPACTION: /compact's own turn is busy, under a NEW turn id
        // with no turn_attribution; the user turn before it had one.
        let c = rollout_scan(fx!("compact-running.jsonl"));
        assert_eq!((c.status.as_str(), c.attributed), ("busy", Some(false)));
        let first = rollout_scan(&upto(fx!("compact-running.jsonl"), "\"type\":\"task_complete\""));
        assert!(first.attributed == Some(true) && first.turn_id != c.turn_id && first.status == "idle");
        assert_eq!(rollout_scan(fx!("compact-done.jsonl")).status, "idle");
        // A /review (codex 0.177.4, real) is an ATTRIBUTED turn (its
        // turn_trigger null): never taken for a compaction. While it runs:
        // busy under its own id.
        let r = rollout_scan(fx!("review-parent.jsonl"));
        assert_eq!((r.status.as_str(), r.attributed), ("idle", Some(true)));
        let rr = rollout_scan(&upto(fx!("review-parent.jsonl"), "\"type\":\"task_started\""));
        assert_eq!((rr.status.as_str(), rr.attributed), ("busy", Some(true)));
        // A background terminal or a subagent outliving its turn: the turn
        // itself is over (idle); the hold is the gear's (codex_bg_scan).
        for f in [fx!("bg-terminal-running.jsonl"), fx!("subagent-running.jsonl")] {
            let s = rollout_scan(f);
            assert_eq!((s.status.as_str(), s.attributed), ("idle", Some(true)));
        }
    }

    fn open_ask_line(s: &str) -> &str {
        s.lines().rev().find(|l| l.contains("\"custom_tool_call\",") && l.contains("request_user_input")).unwrap()
    }

    #[test]
    fn codex_record_and_records_for() {
        let base = std::env::var("TMUX_TMPDIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("as-codex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        struct Rm(PathBuf);
        impl Drop for Rm {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _rm = Rm(dir.clone());
        let me = std::process::id();
        // Turns since this process (the frontend here) started.
        let later = |l: &str| format!("{{\"timestamp\":\"2099-{}", l.split_once('-').unwrap().1);
        let (started_now, complete_now) = (later(STARTED), later(COMPLETE));
        let roll = dir.join("rollout-a.jsonl");
        let roll2 = dir.join("rollout-b.jsonl");
        std::fs::write(&roll, format!("{started_now}\n")).unwrap();
        std::fs::write(&roll2, format!("{started_now}\n{complete_now}\n")).unwrap();
        // This process stands in for the frontend: its real start, as
        // codex-terminal-owner records it (`ps -o lstart=`).
        let started = lstart(pid_start(me as i32).expect("own start")).unwrap();
        let sock = dir.join("sock");
        std::fs::write(&sock, "").unwrap();
        // codex-session-track's record: the SessionStart payload + its keys.
        let rec = format!(
            r#"{{"session_id":"01a2","transcript_path":"{}","cwd":"/x","hook_event_name":"SessionStart","tool":"codex","ppid":{me},"timestamp":"2026-12-03T17:26:08Z","env":{{"tmux_pane":"%7","tmux_socket":"{}","shell":"/bin/zsh"}},"frontend_start":"{started}","owner_token":"t"}}"#,
            roll.display(),
            sock.display()
        );
        let mine = dir.join(format!("codex-{me}.json"));
        std::fs::write(&mine, &rec).unwrap();
        std::fs::write(dir.join("codex-1.json"), rec.replace("\"%7\"", "\"%99\"")).unwrap(); // no window
        std::fs::write(dir.join("claude-5.json"), FILE).unwrap(); // not a codex record
        let r = parse_codex(Path::new("x"), &rec).unwrap();
        assert_eq!((r.pid, r.session_id.as_str(), r.pane_id.as_str(), r.is_codex()), (Some(me as i32), "01a2", "%7", true));
        assert_eq!((r.frontend_start.as_str(), r.written_ms), (started.as_str(), iso_ms("2026-12-03T17:26:08Z")));
        assert_eq!(parse_codex(Path::new("x"), FILE), None, "a claude file is no codex record");
        let mut c = HarnessCache::with_codex_dirs(vec![], vec![dir.clone()]);
        c.scan();
        let row = WindowRow::from_pairs(&[("window_id", "@3"), ("@agent_kind", "codex"), ("panes", "A0%7:10"), ("start_time", "1796300000")]);
        let v = c.records_for(std::slice::from_ref(&row), &sock);
        assert_eq!(v.len(), 1, "only the record a window holds: {v:?}");
        let h = pick(&v, &row).expect("codex H");
        assert_eq!((h.window_id.as_str(), h.alive, h.status.as_str()), ("@3", true, "busy"), "the record's transcript");
        // The window's @agent_rollout wins over the record's transcript.
        let mut row2 = row.clone();
        row2.rollout = roll2.display().to_string();
        let v = c.records_for(std::slice::from_ref(&row2), &sock);
        assert_eq!(pick(&v, &row2).unwrap().status, "idle");
        // Cached: an unchanged rollout is not re-read (a planted answer stays).
        c.rollouts.get_mut(&roll2).unwrap().1.status = "planted".into();
        assert_eq!(pick(&c.records_for(std::slice::from_ref(&row2), &sock), &row2).unwrap().status, "planted");
        std::fs::write(&roll2, format!("{started_now}\n{complete_now}\n{started_now}\n")).unwrap();
        assert_eq!(pick(&c.records_for(std::slice::from_ref(&row2), &sock), &row2).unwrap().status, "busy", "moved: re-read");
        // A RESUMED codex not prompted yet has a record from its launch: its
        // thread's last turn (open, ended, or a question; or one older than
        // the tail) was another process's, and says nothing of this one.
        for old in [format!("{STARTED}\n"), format!("{STARTED}\n{COMPLETE}\n"), "{\"timestamp\":\"2026-01-02T03:04:05.000Z\",\"type\":\"x\"}\n".to_string()] {
            std::fs::write(&roll, &old).unwrap();
            let v = c.records_for(std::slice::from_ref(&row), &sock);
            let h = pick(&v, &row).unwrap();
            assert_eq!((h.alive, h.status.as_str(), h.status_at_ms, h.turn_id.as_str()), (true, "", None, ""), "{old}");
        }
        std::fs::write(&roll, format!("{STARTED}\n{COMPLETE}\n{started_now}\n")).unwrap();
        assert_eq!(pick(&c.records_for(std::slice::from_ref(&row), &sock), &row).unwrap().status, "busy", "its first turn");
        // Not for a claude window, and a claude file never for a codex one.
        let claude_row = WindowRow::from_pairs(&[("window_id", "@3"), ("@agent_kind", "claude"), ("panes", "A0%7:10")]);
        assert_eq!(pick(&v, &claude_row), None);
        // ANOTHER SERVER's record (a test server, or the real one seen from
        // a test server): never joined, whatever its pane id.
        let other = dir.join("other-sock");
        std::fs::write(&other, "").unwrap();
        assert_eq!(pick(&c.records_for(std::slice::from_ref(&row), &other), &row), None, "another server's record");
        // A REUSED PANE ID: the record was written before this server
        // started (a killed codex's, from the server before a restart).
        let mut restarted = row.clone();
        restarted.start_time = Some(1796400000);
        assert_eq!(pick(&c.records_for(std::slice::from_ref(&restarted), &sock), &restarted), None, "older than the server");
        // A REUSED PID: alive, but not the process that started then.
        std::fs::write(&mine, rec.replace(&started, "Mon Jan 5 01:02:03 2026")).unwrap();
        c.scan();
        let v = c.records_for(std::slice::from_ref(&row), &sock);
        let h = pick(&v, &row).unwrap();
        assert_eq!((h.alive, h.status.as_str()), (false, ""), "reused pid: not alive, no status");
        // A dead frontend: its record is there, no status.
        std::fs::write(&mine, rec.replace(&format!("\"ppid\":{me}"), "\"ppid\":2147483000")).unwrap();
        c.scan();
        let v = c.records_for(std::slice::from_ref(&row), &sock);
        let h = pick(&v, &row).unwrap();
        assert_eq!((h.alive, h.status.as_str()), (false, ""));
        // A LIVE codex with no record yet (before its SessionStart): no H.
        std::fs::remove_file(&mine).unwrap();
        c.scan();
        assert_eq!(pick(&c.records_for(std::slice::from_ref(&row), &sock), &row), None);
    }

    #[test]
    fn lstart_matches_ps() {
        let me = std::process::id();
        let ps = std::process::Command::new("ps").args(["-p", &me.to_string(), "-o", "lstart="]).output().unwrap();
        let want = String::from_utf8_lossy(&ps.stdout).split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(lstart(pid_start(me as i32).unwrap()).unwrap(), want);
        assert!(frontend_live(me as i32, &want));
        assert!(!frontend_live(me as i32, ""));
        assert!(!frontend_live(2147483000, &want));
        assert_eq!(pid_start(2147483000), None);
    }

    #[test]
    fn caffeinate_lines() {
        let s = parse_caffeinate("    1 /usr/libexec/x\n  412 /usr/bin/caffeinate\n 99 caffeinate\n 5 notcaffeinate\njunk\n");
        assert_eq!(s, HashSet::from([412, 99]));
    }

    #[test]
    fn swapped_profiles_are_read_and_matched_exactly() {
        let home = std::env::temp_dir().join(format!("as-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let main = home.join(".claude/sessions");
        let swaps = home.join(".claude-swap-backup/sessions");
        std::fs::create_dir_all(&main).unwrap();
        let file = |pid: u32, at: &str, status: &str, up: i64| {
            format!(r#"{{"pid":{pid},"sessionId":"s{pid}","tmux":"main:{at}","status":"{status}","statusUpdatedAt":{up},"updatedAt":{up}}}"#)
        };
        let me = std::process::id();
        let dirs = vec![main.clone(), home.join("missing/*/sessions"), swaps.join("*/sessions")];
        let mut c = HarnessCache::with_dirs(dirs.clone());
        std::fs::write(main.join("9.json"), file(me, "@1.%1", "busy", 5)).unwrap();
        c.scan();
        assert_eq!(c.records().len(), 1, "no profile yet");
        // Profiles made after the cache: two, and one with no sessions/.
        for (p, at, st) in [("2-a_x.com", "@2.%2", "waiting"), ("3-b_x.com", "@3.%3", "idle")] {
            std::fs::create_dir_all(swaps.join(p).join("sessions")).unwrap();
            std::fs::write(swaps.join(p).join("sessions/9.json"), file(me, at, st, 7)).unwrap();
        }
        std::fs::create_dir_all(swaps.join("4-c_x.com")).unwrap();
        assert_eq!(expand(&dirs), vec![main.clone(), swaps.join("2-a_x.com/sessions"), swaps.join("3-b_x.com/sessions")]);
        assert_eq!(star_roots(&dirs), vec![home.join("missing"), swaps.clone()]);
        c.scan();
        let recs = c.records();
        let row = |w: &str, p: &str| WindowRow {
            window_id: w.into(),
            kind: "claude".into(),
            panes: vec![crate::tmux::Pane { id: p.into(), index: 0, active: true, dash: false, pid: None }],
            ..WindowRow::default()
        };
        // The same file name in three dirs: each window gets its own.
        let st = |w: &str, p: &str| pick(&recs, &row(w, p)).map(|r| r.status.clone());
        assert_eq!(st("@1", "%1").as_deref(), Some("busy"));
        assert_eq!(st("@2", "%2").as_deref(), Some("waiting"));
        assert_eq!(st("@3", "%3").as_deref(), Some("idle"));
        assert_eq!(st("@2", "%3"), None, "another window's pane");
        assert_eq!(st("@4", "%4"), None);
        // A dead session's leftover in a profile never beats the live one.
        std::fs::write(swaps.join("2-a_x.com/sessions/8.json"), file(2147483000, "@1.%1", "waiting", 99)).unwrap();
        c.scan();
        assert_eq!(pick(&c.records(), &row("@1", "%1")).unwrap().status, "busy");
        // A removed profile is forgotten.
        std::fs::remove_dir_all(swaps.join("2-a_x.com")).unwrap();
        c.scan();
        assert_eq!(pick(&c.records(), &row("@2", "%2")), None);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn cache_scan() {
        let base = std::env::var("TMUX_TMPDIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("as-harness-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        struct Rm(PathBuf);
        impl Drop for Rm {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _rm = Rm(dir.clone());
        let mut c = HarnessCache::with_dirs(vec![dir.clone(), dir.join("missing")]);
        c.scan();
        assert!(c.entries.is_empty(), "empty dir");
        std::fs::write(dir.join("1.json"), FILE).unwrap();
        std::fs::write(dir.join("2.json"), "not json").unwrap();
        std::fs::write(dir.join("3.txt"), FILE).unwrap();
        c.scan();
        assert_eq!(c.entries.len(), 2, "both json files stamped, the .txt not");
        let r = c.records();
        assert_eq!(r.len(), 1, "malformed and non-json skipped");
        assert_eq!(r[0].window_id, "@135");
        // Unchanged: not re-read (a marker planted in the cache survives).
        let one = dir.join("1.json");
        c.entries.get_mut(&one).unwrap().1.as_mut().unwrap().status = "cached".into();
        c.scan();
        assert_eq!(c.records()[0].status, "cached", "unchanged: no re-read");
        std::fs::write(&one, FILE.replace("busy", "idle!")).unwrap();
        c.scan();
        assert_eq!(c.records()[0].status, "idle!", "size changed: re-read");
        std::fs::remove_file(dir.join("2.json")).unwrap();
        c.scan();
        assert_eq!(c.entries.len(), 1, "removed: forgotten");
    }
}
