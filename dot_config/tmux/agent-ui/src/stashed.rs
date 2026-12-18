//! The STASHED agents that are no window: the pinned entries of
//! closed-tabs.sh's history (docs: the stash-backlog plan, "the stash is the
//! kept shelf inside ⌘Z's backlog"). Parking a one-pane agent tab closes it
//! through `closed-tabs.sh close --pin`, so the agent lives on only as a
//! line of `$XDG_STATE_HOME/tmux-closed-tabs/history.jsonl` with
//! `"pinned": true` and `stashed_ts`; the Parked rows ([`crate::view::Parked`])
//! list those beside the live `stash` windows.
//!
//! The file is read directly (no `closed-tabs.sh pinned-json` per tick), and
//! only again once its mtime, size or inode changed ([`Stash::entries`]). A
//! missing file is no entry; a line that is not JSON, half written, not
//! pinned or without a usable id is skipped, never an error.
//!
//! An entry's row carries the window id [`ENTRY_PREFIX`]`<id>`, never a tmux
//! id (`@N`), so every place that acts on a parked row tells it apart
//! ([`entry_id`]): go reopens it (`closed-tabs.sh reopen`), discard unpins it
//! (`closed-tabs.sh unpin`: back into the backlog, undoable).

use crate::json::{self, Value};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Overrides the history file's path (tests; "" = the default).
pub const HISTORY_ENV: &str = "AGENT_UI_CLOSED_TABS_HISTORY";

/// The window id a stashed entry's row carries: this prefix and the entry id.
pub const ENTRY_PREFIX: &str = "entry:";

/// The entry id behind a row's window id, None for a real window.
pub fn entry_id(win: &str) -> Option<&str> {
    win.strip_prefix(ENTRY_PREFIX).filter(|id| !id.is_empty())
}

/// closed-tabs.sh's `HISTORY`: `$AGENT_UI_CLOSED_TABS_HISTORY`, else
/// `${XDG_STATE_HOME:-$HOME/.local/state}/tmux-closed-tabs/history.jsonl`.
pub fn history_path() -> PathBuf {
    if let Some(p) = std::env::var_os(HISTORY_ENV).filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let state = std::env::var_os("XDG_STATE_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"));
    state.join("tmux-closed-tabs/history.jsonl")
}

/// An id is used in a shell line (quoted), a file name (its preview) and a
/// row's window id: closed-tabs.sh writes `<epoch>-<pid>`; anything outside
/// `[A-Za-z0-9._-]`, or starting with a dot, is no entry.
fn usable_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('.')
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// One pinned history entry, as closed-tabs.sh wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StashEntry {
    pub id: String,
    /// When the tab was closed (epoch seconds; 0 when missing).
    pub ts: i64,
    /// When it was pinned (`stashed_ts`); None in an entry pinned without it.
    pub stashed_ts: Option<i64>,
    /// The space (session) it came from.
    pub session: String,
    /// Its window index there.
    pub index: u32,
    pub cwd: String,
    /// The tab's name at close.
    pub label: String,
    /// claude | codex | opencode | grok | copilot | agy | "" (closed-tabs.sh
    /// records abby as claude: [`StashEntry::harness`]).
    pub tool: String,
    pub session_id: String,
    /// The resume command.
    pub cmd: String,
    /// The model's one-liner (do_describe), "" while missing.
    pub desc: String,
    /// `wake_at`: a SNOOZED entry's wake time (epoch seconds); None when it
    /// is only stashed. snooze.sh reopens it then.
    pub wake_at: Option<i64>,
    /// `group` / `group_ord`: a family that was parked together (closed-tabs.sh
    /// FAMILIES); "" and 0 outside one. 0 is the family's root.
    pub group: String,
    pub group_ord: i64,
}

impl StashEntry {
    /// One history line → the entry, when it is PINNED (`"pinned": true`)
    /// with a usable id; None for anything else (garbled, partial, unpinned).
    pub fn parse(line: &str) -> Option<StashEntry> {
        let v = json::parse(line.trim()).ok()?;
        if v.get("pinned").and_then(Value::as_bool) != Some(true) {
            return None;
        }
        let id = v.get("id").and_then(Value::scalar_string).filter(|id| usable_id(id))?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let n = |k: &str| v.get(k).and_then(Value::as_f64).filter(|f| f.is_finite() && *f >= 0.0).map(|f| f as i64);
        Some(StashEntry {
            id,
            ts: n("ts").unwrap_or(0),
            stashed_ts: n("stashed_ts"),
            session: s("session"),
            index: n("index").and_then(|i| u32::try_from(i).ok()).unwrap_or(0),
            cwd: s("cwd"),
            label: s("label"),
            tool: s("tool"),
            session_id: s("session_id"),
            cmd: s("cmd"),
            desc: s("desc"),
            // A JSON number only, as snooze.sh reads it: anything else is an
            // alarm its timer never fires, so it is not shown as snoozed.
            wake_at: n("wake_at"),
            group: s("group"),
            group_ord: n("group_ord").unwrap_or(0),
        })
    }

    /// When it went on the shelf: `stashed_ts`, else its close time.
    pub fn when(&self) -> i64 {
        self.stashed_ts.unwrap_or(self.ts)
    }

    /// The row's window id ([`ENTRY_PREFIX`]).
    pub fn window_id(&self) -> String {
        format!("{ENTRY_PREFIX}{}", self.id)
    }

    /// The harness id its mark shows: `abby` for a claude entry whose resume
    /// command names abby (closed-tabs.sh's picker rule: `claude-abby` or
    /// `command abby `), else the tool.
    pub fn harness(&self) -> &str {
        if self.tool == "claude" && (self.cmd.contains("claude-abby") || self.cmd.starts_with("command abby ")) {
            "abby"
        } else {
            &self.tool
        }
    }

    /// closed-tabs.sh `pick_title`: (title, the rest). A generic label (a
    /// shell's name, `New Session`, a harness's name, the tool's own) gives
    /// way to the model's one-liner; with none yet, the row is named by where
    /// it lived. A specific label keeps the lead, the one-liner after it.
    pub fn title(&self) -> (String, String) {
        pick_title(&self.label, &self.desc, &self.tool, &self.session, self.index, &self.cwd)
    }
}

/// closed-tabs.sh `pick_title <label> <desc> <tool> <session> <index> <cwd>`,
/// ported word for word: (title, rest).
pub fn pick_title(label: &str, desc: &str, tool: &str, sess: &str, widx: u32, cwd: &str) -> (String, String) {
    // `${label##*/}`: after the last slash.
    let bare = label.rsplit('/').next().unwrap_or(label);
    // (`new`: a desk tab's fresh agent, the placeholder its title starts as.)
    const GENERIC: [&str; 20] = [
        "", "zsh", "bash", "sh", "fish", "-zsh", "home", "login", "New Session", "New session", "new", "Claude Code", "claude",
        "codex", "grok", "copilot", "agy", "opencode", "abby", "gemini",
    ];
    // A bare version number (`2.1.341`, `v1.2`) is no name either: a Claude
    // tab closed before it had a title is named by what its pane printed.
    if !(GENERIC.contains(&bare) || bare == tool || is_version(bare)) {
        return (label.to_string(), desc.to_string());
    }
    if !desc.is_empty() {
        return (desc.to_string(), String::new());
    }
    if bare == "home" {
        return (format!("home shell of {sess}"), String::new());
    }
    let place = crate::view::tilde(cwd);
    let base = place.rsplit('/').next().unwrap_or(&place);
    let tool = if tool.is_empty() { "shell" } else { tool };
    (format!("{tool} in {base} ({sess}:{widx})"), String::new())
}

/// A bare version number, closed-tabs.sh's `^v?[0-9]+(\.[0-9]+)+$`.
fn is_version(s: &str) -> bool {
    let s = s.strip_prefix('v').unwrap_or(s);
    let mut parts = s.split('.');
    let n = parts.clone().count();
    n >= 2 && parts.all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Every PINNED entry of a history file's text, in file order; any other
/// line skipped ([`StashEntry::parse`]). An id seen twice keeps its last line
/// (closed-tabs.sh never writes two, but a half-finished rewrite might).
pub fn parse_pinned(text: &str) -> Vec<StashEntry> {
    let mut out: Vec<StashEntry> = Vec::new();
    // jq -c writes `"pinned":true`; a line without the key is never parsed.
    for e in text.lines().filter(|l| l.contains("\"pinned\"")).filter_map(StashEntry::parse) {
        out.retain(|o| o.id != e.id);
        out.push(e);
    }
    // No subagent is an item (closed-tabs.sh VISIBLE_JQ): a family's members
    // go with their root, so only the root is listed while it is there.
    let roots: Vec<String> = out.iter().filter(|e| !e.group.is_empty() && e.group_ord == 0).map(|e| e.group.clone()).collect();
    out.retain(|e| e.group.is_empty() || e.group_ord == 0 || !roots.contains(&e.group));
    out
}

/// The LAST CLOSE of ⌘Z's backlog: the history's last unpinned line, the one
/// a bare ⌘Z reopens (closed-tabs.sh `do_reopen`: `select(.pinned != true)
/// | tail -n 1`). A reopened entry is gone from the file, so it is never
/// this one. The inbox shelf's CLOSED line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    pub id: String,
    /// When it closed (epoch seconds).
    pub ts: i64,
    /// Its title as closed-tabs.sh's picker names it ([`pick_title`]).
    pub title: String,
}

/// [`Closed`] of a history file's text: scanned from the end, only the lines
/// after the last close parsed (a pinned line is skipped by its key before
/// any parse; a garbled or id-less line is skipped).
pub fn last_closed(text: &str) -> Option<Closed> {
    text.lines().rev().filter(|l| !l.trim().is_empty()).find_map(|l| {
        let v = json::parse(l.trim()).ok()?;
        if v.get("pinned").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let id = v.get("id").and_then(Value::scalar_string).filter(|id| usable_id(id))?;
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        // A subagent that closed on its own is no item and never what a bare
        // ⌘Z reopens (closed-tabs.sh LONE_KID_JQ).
        if !s("spawn_id").is_empty() && s("group").is_empty() {
            return None;
        }
        let ts = v.get("ts").and_then(Value::as_f64).filter(|f| f.is_finite() && *f >= 0.0).map_or(0, |f| f as i64);
        let index = v.get("index").and_then(Value::as_f64).and_then(|f| u32::try_from(f as i64).ok()).unwrap_or(0);
        let title = pick_title(&s("label"), &s("desc"), &s("tool"), &s("session"), index, &s("cwd")).0;
        Some(Closed { id, ts, title })
    })
}

/// What tells a changed file: (mtime, size, inode).
type Stamp = (Option<SystemTime>, u64, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok(), m.len(), m.ino()))
}

/// The pinned entries of one history file, read again only when it
/// changed. Cheap to keep in a UI's core; a tick costs one `stat`.
#[derive(Debug, Clone, Default)]
pub struct Stash {
    /// None: no file at all (unit tests; nothing is ever listed).
    path: Option<PathBuf>,
    seen: Option<Stamp>,
    entries: Vec<StashEntry>,
    /// The last close ([`last_closed`]), from the same read.
    closed: Option<Closed>,
}

impl Stash {
    /// The entries of the history file at `path` (None: none, ever).
    pub fn at(path: Option<PathBuf>) -> Stash {
        Stash { path, seen: None, entries: Vec::new(), closed: None }
    }

    /// The last close as last read ([`Stash::entries`] reads it, with the
    /// pinned ones, only when the file changed; no `stat` here).
    pub fn closed(&self) -> Option<&Closed> {
        self.closed.as_ref()
    }

    /// The live history ([`history_path`]); a unit-test build reads none, so
    /// no test depends on the machine's own stash.
    pub fn from_env() -> Stash {
        Stash::at(if cfg!(test) { None } else { Some(history_path()) })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// The entries, re-read when the file's stamp changed since the last
    /// call. A missing (or unreadable) file is no entry.
    pub fn entries(&mut self) -> &[StashEntry] {
        let Some(p) = self.path.as_deref() else { return &self.entries };
        let now = stamp(p);
        if now.is_none() {
            self.seen = None;
            self.entries.clear();
            self.closed = None;
        } else if now != self.seen {
            match std::fs::read(p) {
                Ok(bytes) => {
                    let text = String::from_utf8_lossy(&bytes);
                    self.entries = parse_pinned(&text);
                    self.closed = last_closed(&text);
                    self.seen = now;
                }
                Err(_) => {
                    self.seen = None;
                    self.entries.clear();
                    self.closed = None;
                }
            }
        }
        &self.entries
    }

    /// The entries as last read (no `stat`).
    pub fn cached(&self) -> &[StashEntry] {
        &self.entries
    }

    /// The preview closed-tabs.sh captured for entry `id`
    /// (`previews/<id>.ansi` beside the history): its last `n` lines, None
    /// when there is none.
    pub fn preview(&self, id: &str, n: usize) -> Option<Vec<crate::ansi::StyledLine>> {
        if !usable_id(id) {
            return None;
        }
        let dir = self.path.as_deref()?.parent()?;
        let text = std::fs::read(dir.join("previews").join(format!("{id}.ansi"))).ok()?;
        Some(crate::actions::peek_from_capture(&String::from_utf8_lossy(&text), n))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A history: an unpinned entry, two pinned ones (one generic label with
    /// a desc, one abby), a garbled line, a half-written line, a pinned one
    /// with a bad id.
    pub const HISTORY: &str = concat!(
        r#"{"id":"1790000000-11","ts":1790000000,"session":"main","index":2,"cwd":"/tmp/a","label":"zsh","tool":"","session_id":"","cmd":""}"#, "\n",
        r#"{"id":"1790000100-12","ts":1790000100,"session":"work","index":3,"cwd":"/tmp/proj","label":"New Session","tool":"claude","session_id":"sid-1","cmd":"claude --resume sid-1","desc":"Fix the parser","pinned":true,"stashed_ts":1790000500}"#, "\n",
        "this is not json\n",
        r#"{"id":"1790000200-13","ts":1790000200,"session":"main","index":4,"cwd":"/tmp/x","label":"proj/Canvas sync","tool":"claude","session_id":"sid-2","cmd":"command abby --resume sid-2","pinned":true,"stashed_ts":1790000300}"#, "\n",
        r#"{"id":"1790000300-14","ts":1790000300,"pinned":true,"label":"half"#, "\n",
        r#"{"id":"../evil","ts":1,"pinned":true,"label":"x"}"#, "\n",
    );

    #[test]
    fn only_pinned_usable_lines() {
        let v = parse_pinned(HISTORY);
        assert_eq!(v.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["1790000100-12", "1790000200-13"]);
        let e = &v[0];
        assert_eq!((e.ts, e.stashed_ts, e.session.as_str(), e.index, e.tool.as_str()), (1790000100, Some(1790000500), "work", 3, "claude"));
        assert_eq!((e.when(), e.window_id().as_str(), e.harness()), (1790000500, "entry:1790000100-12", "claude"));
        assert_eq!(v[1].harness(), "abby");
        assert_eq!(entry_id(&e.window_id()), Some("1790000100-12"));
        assert_eq!((entry_id("@5"), entry_id("entry:")), (None, None));
        // No stashed_ts: its close time.
        let e = StashEntry::parse(r#"{"id":"9-9","ts":77,"pinned":true}"#).unwrap();
        assert_eq!((e.when(), e.label.as_str()), (77, ""));
        assert!(StashEntry::parse(r#"{"id":"9-9","ts":77,"pinned":false}"#).is_none());
        // Snoozed: pinned with wake_at, a JSON number only (snooze.sh's
        // rule): a string, even of digits, or a negative is none.
        assert_eq!(e.wake_at, None);
        let wake = |w: &str| StashEntry::parse(&format!(r#"{{"id":"9-9","ts":77,"pinned":true,"wake_at":{w}}}"#)).unwrap().wake_at;
        assert_eq!((wake("1790009000"), wake(r#""1790009000""#), wake(r#""soon""#), wake("-5")), (Some(1_790_009_000), None, None, None));
        assert!(StashEntry::parse(r#"{"id":"9-9","ts":77,"wake_at":1790009000}"#).is_none(), "unpinned is never snoozed");
        assert!(StashEntry::parse(r#"{"id":"","pinned":true}"#).is_none());
    }

    /// The last close: the last unpinned line with a usable id (what a bare
    /// ⌘Z reopens), titled as the picker titles it; pinned, garbled and
    /// half-written lines after it are skipped; none without one.
    #[test]
    fn last_close_is_the_last_unpinned_line() {
        let c = last_closed(HISTORY).unwrap();
        assert_eq!((c.id.as_str(), c.ts, c.title.as_str()), ("1790000000-11", 1790000000, "shell in a (main:2)"));
        let more = format!(
            "{HISTORY}{}\n{}\n",
            r#"{"id":"1790000400-15","ts":1790000400,"session":"work","index":5,"cwd":"/x","label":"new","tool":"claude","desc":"Using rmprint"}"#,
            r#"{"id":"1790000500-16","ts":1790000500,"pinned":true}"#
        );
        assert_eq!(last_closed(&more).map(|c| c.title), Some("Using rmprint".into()));
        assert_eq!(last_closed(r#"{"id":"1-1","ts":1,"pinned":true}"#), None);
        assert_eq!(last_closed(""), None);
    }

    /// The live history's shape (2026-12-09): a Claude tab closed before it
    /// had a title is labelled by what its pane printed, Claude's version.
    /// That is no name: its one-liner leads, else where it lived; a label
    /// that only starts with digits stays.
    #[test]
    fn a_version_label_is_no_title() {
        let line = r##"{"id":"1796854718-52450","ts":1796854718,"session":"vlt","tmux_session":"$12","session_created":"1796849895","index":4,"cwd":"/Users/mackhaymond/code/projects/vlt","label":"2.1.341","tool":"claude","session_id":"","cmd":"","space_dir":"/Users/mackhaymond/code/projects/vlt","space_color":"#74c7ec","desc":"Waiting for a prompt to create a utility logging.py file"}"##;
        let text = format!("{HISTORY}{line}\n");
        let c = last_closed(&text).unwrap();
        assert_eq!((c.id.as_str(), c.title.as_str()), ("1796854718-52450", "Waiting for a prompt to create a utility logging.py file"));
        let no_desc = line.replace("Waiting for a prompt to create a utility logging.py file", "");
        assert_eq!(last_closed(&no_desc).map(|c| c.title), Some("claude in vlt (vlt:4)".into()));
        let t = |label: &str| pick_title(label, "d", "claude", "work", 3, "/x").0;
        for v in ["2.1.341", "v1.2", "proj/0.9.10"] {
            assert_eq!(t(v), "d", "{v}");
        }
        for name in ["2.1.341 notes", "3", "1.", "v", "2024 taxes", "v1.x"] {
            assert_eq!(t(name), name, "{name}");
        }
    }

    /// No subagent is an item: a lone one is never the last close, and a
    /// parked family is its root alone (a member whose root is gone stays).
    #[test]
    fn subagents_are_no_items() {
        let text = concat!(
            r#"{"id":"1-1","ts":1,"label":"proj/Real tab"}"#, "\n",
            r#"{"id":"2-2","ts":2,"label":"proj/Kid","spawn_id":"s-abc1","parent_sid":"x"}"#, "\n",
            r#"{"id":"3-3","ts":3,"pinned":true,"group":"g1","group_ord":0}"#, "\n",
            r#"{"id":"3-3-1","ts":3,"pinned":true,"group":"g1","group_ord":1,"spawn_id":"s-abc2"}"#, "\n",
            r#"{"id":"4-4","ts":4,"pinned":true,"group":"g2","group_ord":2,"spawn_id":"s-abc3"}"#, "\n",
        );
        assert_eq!(last_closed(text).map(|c| c.id), Some("1-1".into()));
        assert_eq!(parse_pinned(text).iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["3-3", "4-4"]);
    }

    /// closed-tabs.sh `pick_title`, case by case.
    #[test]
    fn titles_mirror_pick_title() {
        let t = |label: &str, desc: &str, tool: &str, cwd: &str| pick_title(label, desc, tool, "work", 3, cwd);
        assert_eq!(t("proj/Canvas sync", "what it did", "claude", "/x"), ("proj/Canvas sync".into(), "what it did".into()));
        assert_eq!(t("New Session", "Fix the parser", "claude", "/x"), ("Fix the parser".into(), String::new()));
        // A desk tab's placeholder title (`~/new` → `new`) is generic too.
        assert_eq!(t("~/new", "Book the flight", "claude", "/x"), ("Book the flight".into(), String::new()));
        assert_eq!(t("new", "", "claude", "/u/desk"), ("claude in desk (work:3)".into(), String::new()));
        assert_eq!(t("proj/new parser", "d", "claude", "/x"), ("proj/new parser".into(), "d".into()));
        assert_eq!(t("a/codex", "", "codex", "/tmp/proj"), ("codex in proj (work:3)".into(), String::new()));
        assert_eq!(t("home", "", "", "/tmp/proj"), ("home shell of work".into(), String::new()));
        assert_eq!(t("zsh", "", "", "/tmp/proj"), ("shell in proj (work:3)".into(), String::new()));
        assert_eq!(t("mytool", "", "mytool", "/tmp/q"), ("mytool in q (work:3)".into(), String::new()));
    }

    /// Read on first use, again only once the file changed; a missing file
    /// is nothing (and recovers when it comes back).
    #[test]
    fn rereads_on_change_only() {
        let dir = std::env::temp_dir().join(format!("agentui-stashed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("previews")).unwrap();
        let p = dir.join("history.jsonl");
        let mut s = Stash::at(Some(p.clone()));
        assert!(s.entries().is_empty());
        std::fs::write(&p, HISTORY).unwrap();
        assert_eq!(s.entries().len(), 2);
        assert_eq!(s.closed().map(|c| c.id.as_str()), Some("1790000000-11"), "the last close, from the same read");
        // The same stamp: the cached entries, not the file (proved by
        // poking the cache and seeing it kept).
        s.entries.pop();
        assert_eq!(s.entries().len(), 1);
        // Changed (longer): read again.
        std::fs::write(&p, format!("{HISTORY}{}\n", r#"{"id":"5-5","ts":5,"pinned":true}"#)).unwrap();
        assert_eq!(s.entries().len(), 3);
        std::fs::write(dir.join("previews/5-5.ansi"), "one\n\x1b[31mtwo\x1b[0m\n\n").unwrap();
        let lines = s.preview("5-5", 10).unwrap();
        assert_eq!(lines.iter().map(|l| l.plain()).collect::<Vec<_>>(), ["one", "two"]);
        assert!(s.preview("1790000100-12", 10).is_none() && s.preview("../x", 10).is_none());
        std::fs::remove_file(&p).unwrap();
        assert!(s.entries().is_empty() && s.closed().is_none());
        assert!(Stash::from_env().entries().is_empty(), "a test build never reads the live history");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
