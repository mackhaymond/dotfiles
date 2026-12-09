//! Claude session files -> [`HarnessRec`] (contract section 2.2), with no
//! fork: every `*.json` in the dirs of `$AGENT_STATUS_CLAUDE_SESSIONS` (colon
//! list; default `$HOME/.claude/sessions:$HOME/.claude-abby/sessions`), cached
//! by (path, mtime, size). Also the one `--deep` input (`ps`, section 3
//! `safe_to_close`).
//!
//! OWNER: A.

use crate::input::WindowRow;
use crate::json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The env var listing the session dirs (colon separated).
pub const SESSIONS_ENV: &str = "AGENT_STATUS_CLAUDE_SESSIONS";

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
}

/// `$AGENT_STATUS_CLAUDE_SESSIONS` split on `:` (empty parts dropped), else
/// `$HOME/.claude/sessions` and `$HOME/.claude-abby/sessions`.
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
            vec![h.join(".claude/sessions"), h.join(".claude-abby/sessions")]
        }
        _ => Vec::new(),
    }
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

/// The session files, scanned without forks and cached by (path, mtime,
/// size): an unchanged file is not re-read or re-parsed.
#[derive(Debug, Default)]
pub struct HarnessCache {
    dirs: Vec<PathBuf>,
    /// path -> ((mtime, size), parsed record or None for a malformed file).
    entries: HashMap<PathBuf, ((Option<SystemTime>, u64), Option<HarnessRec>)>,
}

impl HarnessCache {
    /// A cache over [`session_dirs`].
    pub fn from_env() -> HarnessCache {
        HarnessCache::with_dirs(session_dirs())
    }

    /// A cache over `dirs`.
    pub fn with_dirs(dirs: Vec<PathBuf>) -> HarnessCache {
        HarnessCache { dirs, entries: HashMap::new() }
    }

    /// Re-list the dirs and re-stat every file; re-read only changed ones.
    /// True when any file was added, removed or changed since the last scan
    /// (no caller uses it now: the daemon publishes in full on every
    /// backstop, [`crate::publish`], whatever the scan found).
    /// A missing dir is empty, never an error.
    pub fn scan(&mut self) -> bool {
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut changed = false;
        for dir in &self.dirs {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            for e in rd.flatten() {
                let path = e.path();
                if path.extension().and_then(|x| x.to_str()) != Some("json") {
                    continue;
                }
                // stat follows a symlink; a vanished or non-file entry is skipped.
                let Ok(md) = std::fs::metadata(&path) else { continue };
                if !md.is_file() || !seen.insert(path.clone()) {
                    continue;
                }
                let st = (md.modified().ok(), md.len());
                if self.entries.get(&path).is_some_and(|(s, _)| *s == st) {
                    continue;
                }
                // A file that cannot be read now (mid-rename) is malformed for
                // this scan; its stamp is kept so the next change re-reads it.
                let rec = std::fs::read_to_string(&path).ok().and_then(|t| parse(&path, &t));
                self.entries.insert(path, (st, rec));
                changed = true;
            }
        }
        let before = self.entries.len();
        self.entries.retain(|p, _| seen.contains(p));
        changed || self.entries.len() != before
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

/// Section 2.2: the H for one window. None unless `@agent_kind == claude`.
/// Joined by `@W` == window_id and `%P` in its panes. "Several files for one
/// window: prefer a live pid (`kill(pid,0)` is 0 or EPERM), then the greatest
/// `updatedAt`." (`alive` is read from the record, as the scan set it; a
/// tie goes to the first in `recs` order.)
pub fn pick<'a>(recs: &'a [HarnessRec], row: &WindowRow) -> Option<&'a HarnessRec> {
    if row.kind.trim() != "claude" {
        return None;
    }
    let mut best: Option<&HarnessRec> = None;
    for r in recs {
        if r.window_id.is_empty() || r.window_id != row.window_id || !row.panes.iter().any(|p| p.id == r.pane_id) {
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

    #[test]
    fn caffeinate_lines() {
        let s = parse_caffeinate("    1 /usr/libexec/x\n  412 /usr/bin/caffeinate\n 99 caffeinate\n 5 notcaffeinate\njunk\n");
        assert_eq!(s, HashSet::from([412, 99]));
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
        assert!(!c.scan(), "empty dir: nothing changed");
        std::fs::write(dir.join("1.json"), FILE).unwrap();
        std::fs::write(dir.join("2.json"), "not json").unwrap();
        std::fs::write(dir.join("3.txt"), FILE).unwrap();
        assert!(c.scan());
        let r = c.records();
        assert_eq!(r.len(), 1, "malformed and non-json skipped");
        assert_eq!(r[0].window_id, "@135");
        assert!(!c.scan(), "unchanged: no re-read");
        std::fs::write(dir.join("1.json"), FILE.replace("busy", "idle!")).unwrap();
        assert!(c.scan(), "size changed");
        assert_eq!(c.records()[0].status, "idle!");
        std::fs::remove_file(dir.join("2.json")).unwrap();
        assert!(c.scan(), "removed");
        assert!(!c.scan());
    }
}
