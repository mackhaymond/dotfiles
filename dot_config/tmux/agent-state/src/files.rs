//! Pause files (contract section 2.2) in
//! `${AGENT_PAUSE_STATE_DIR:-$HOME/.local/state/agent-pause}`: `paused.json`
//! (`paused_at` RFC 3339, `targets[].window_id/pane_id`) and `progress.json`
//! (`press`, `mode`, `done`, and its mtime). Read-only; no forks. A
//! malformed file reads as absent (section 4).
//!
//! OWNER: A.

use crate::clock;
use crate::json::{self, Value};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The env var naming the pause state dir.
pub const PAUSE_DIR_ENV: &str = "AGENT_PAUSE_STATE_DIR";

/// A file's (mtime, size), for change detection (None: missing).
pub type Stamp = Option<(Option<SystemTime>, u64)>;

/// One saved target of `paused.json`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PausedTarget {
    pub window_id: String,
    /// `pane_id` when given (non-empty).
    pub pane_id: Option<String>,
}

/// `paused.json`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PausedFile {
    /// `paused_at` as epoch seconds (`clock::parse_rfc3339`); None when
    /// missing or unreadable.
    pub paused_at: Option<f64>,
    pub targets: Vec<PausedTarget>,
}

/// `progress.json`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProgressFile {
    /// `press` as written ("" when missing).
    pub press: String,
    /// `pause` / `resume` (anything else: the file reads as absent).
    pub mode: String,
    /// `done` (missing reads as true: a half-understood record never holds
    /// a phase up; agent-ui pause.rs's rule).
    pub done: bool,
    /// The file's mtime, epoch seconds (section 6: press `age`, the 600 s
    /// in-flight window).
    pub mtime: Option<f64>,
}

/// Both pause files as last read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PauseFiles {
    pub paused: Option<PausedFile>,
    pub progress: Option<ProgressFile>,
    pub paused_stamp: Stamp,
    pub progress_stamp: Stamp,
}

/// `${AGENT_PAUSE_STATE_DIR:-$HOME/.local/state/agent-pause}`.
/// (An empty value counts as unset.)
pub fn pause_dir() -> PathBuf {
    match std::env::var(PAUSE_DIR_ENV) {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/agent-pause"),
    }
}

/// A non-empty string (or integral number, as text) field.
fn str_field(v: &Value, key: &str) -> Option<String> {
    let s = match v.get(key)? {
        Value::Str(s) => s.clone(),
        n @ Value::Num(_) => n.scalar_string()?,
        _ => return None,
    };
    (!s.is_empty()).then_some(s)
}

/// `paused.json` text -> the file; None unless an object whose `targets` is
/// a list (entries that are not objects are skipped). `paused_at` is the
/// RFC 3339 text agent-pause.py writes (an epoch number is also read).
/// Targets without a `window_id` are skipped (they can match no window).
pub fn parse_paused(text: &str) -> Option<PausedFile> {
    let v = json::parse(text).ok()?;
    let targets = v.get("targets")?.as_array()?;
    let paused_at = match v.get("paused_at") {
        Some(Value::Str(s)) => clock::parse_rfc3339(s),
        Some(Value::Num(n)) if n.is_finite() => Some(*n),
        _ => None,
    };
    let targets = targets
        .iter()
        .filter(|t| matches!(t, Value::Obj(_)))
        .filter_map(|t| Some(PausedTarget { window_id: str_field(t, "window_id")?, pane_id: str_field(t, "pane_id") }))
        .collect();
    Some(PausedFile { paused_at, targets })
}

/// `progress.json` text (+ its mtime) -> the file; None unless an object
/// with mode `pause`/`resume`.
pub fn parse_progress(text: &str, mtime: Option<f64>) -> Option<ProgressFile> {
    let v = json::parse(text).ok()?;
    let mode = v.get("mode")?.as_str()?;
    if mode != "pause" && mode != "resume" {
        return None;
    }
    Some(ProgressFile {
        press: str_field(&v, "press").unwrap_or_default(),
        mode: mode.to_string(),
        done: v.get("done").and_then(Value::as_bool).unwrap_or(true),
        mtime,
    })
}

/// (mtime, size) of `path`; None when missing.
pub fn stamp(path: &Path) -> Stamp {
    std::fs::metadata(path).ok().map(|m| (m.modified().ok(), m.len()))
}

/// Read both files from `dir` (missing or malformed: None).
pub fn read(dir: &Path) -> PauseFiles {
    let (pp, gp) = (dir.join("paused.json"), dir.join("progress.json"));
    let paused_stamp = stamp(&pp);
    let paused = paused_stamp.and_then(|_| std::fs::read_to_string(&pp).ok()).and_then(|t| parse_paused(&t));
    let progress_md = std::fs::metadata(&gp).ok();
    let progress_stamp = progress_md.as_ref().map(|m| (m.modified().ok(), m.len()));
    let progress = progress_md
        .as_ref()
        .and_then(|m| Some((std::fs::read_to_string(&gp).ok()?, clock::mtime_secs(m))))
        .and_then(|(t, mt)| parse_progress(&t, mt));
    PauseFiles { paused, progress, paused_stamp, progress_stamp }
}

impl PauseFiles {
    /// Section 2.2: "`paused.json` is trusted only when `paused_at >=
    /// start_time` (pause.rs's rule: window ids restart at @0 in a new
    /// server)". None when absent, `paused_at` unknown, or `start_time`
    /// unknown.
    pub fn trusted_paused(&self, start_time: Option<i64>) -> Option<&PausedFile> {
        let p = self.paused.as_ref()?;
        (p.paused_at? >= start_time? as f64).then_some(p)
    }

    /// Section 2.3 `pause.in_saved_set`: "trusted `paused.json` lists this
    /// window_id (and pane_id when given)". A target's pane_id, when it has
    /// one, must equal `pane_id`.
    pub fn in_saved_set(&self, start_time: Option<i64>, window_id: &str, pane_id: Option<&str>) -> bool {
        let Some(p) = self.trusted_paused(start_time) else { return false };
        !window_id.is_empty()
            && p.targets.iter().any(|t| t.window_id == window_id && t.pane_id.as_deref().is_none_or(|tp| Some(tp) == pane_id))
    }

    /// True when either file's [`Stamp`] differs from `dir`'s files now
    /// (the daemon's timeout re-stat, section 5.3).
    pub fn changed_on_disk(&self, dir: &Path) -> bool {
        stamp(&dir.join("paused.json")) != self.paused_stamp || stamp(&dir.join("progress.json")) != self.progress_stamp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAUSED: &str = r#"{"version":1,"paused_at":"2026-10-19T14:03:22-07:00","targets":[
        {"window_id":"@3","pane_id":"%7","label":"a"},{"window_id":"@4"},{"pane_id":"%9"},5,
        {"window_id":"@5","pane_id":""}],"failed":[]}"#;

    #[test]
    fn paused_file() {
        let p = parse_paused(PAUSED).unwrap();
        assert_eq!(p.paused_at, Some(1_792_443_802.0));
        assert_eq!(
            p.targets,
            vec![
                PausedTarget { window_id: "@3".into(), pane_id: Some("%7".into()) },
                PausedTarget { window_id: "@4".into(), pane_id: None },
                PausedTarget { window_id: "@5".into(), pane_id: None },
            ]
        );
        assert_eq!(parse_paused(r#"{"targets":{}}"#), None);
        assert_eq!(parse_paused("junk"), None);
        assert_eq!(parse_paused(r#"{"targets":[]}"#).unwrap().paused_at, None);
    }

    #[test]
    fn progress_file() {
        let p = parse_progress(r#"{"press":"171-x","mode":"pause","done":false,"targets":[]}"#, Some(5.0)).unwrap();
        assert_eq!((p.press.as_str(), p.mode.as_str(), p.done, p.mtime), ("171-x", "pause", false, Some(5.0)));
        assert!(parse_progress(r#"{"mode":"resume"}"#, None).unwrap().done, "missing done reads true");
        assert_eq!(parse_progress(r#"{"mode":"dismiss"}"#, None), None);
        assert_eq!(parse_progress("[]", None), None);
    }

    #[test]
    fn trust_and_saved_set() {
        let f = PauseFiles { paused: parse_paused(PAUSED), ..PauseFiles::default() };
        let at = 1_792_443_802;
        assert!(f.trusted_paused(Some(at)).is_some(), "paused_at >= start_time");
        assert!(f.trusted_paused(Some(at + 1)).is_none(), "older than the server: ids restarted");
        assert!(f.trusted_paused(None).is_none());
        assert!(f.in_saved_set(Some(at), "@3", Some("%7")));
        assert!(!f.in_saved_set(Some(at), "@3", Some("%8")), "pane given and different");
        assert!(!f.in_saved_set(Some(at), "@3", None));
        assert!(f.in_saved_set(Some(at), "@4", Some("%1")), "no pane in the target");
        assert!(!f.in_saved_set(Some(at), "@6", None));
        assert!(!f.in_saved_set(Some(at + 1), "@4", None), "untrusted");
        assert!(!PauseFiles::default().in_saved_set(Some(0), "@4", None));
    }

    #[test]
    fn read_dir_and_restat() {
        let base = std::env::var("TMUX_TMPDIR").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let dir = base.join(format!("as-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        struct Rm(PathBuf);
        impl Drop for Rm {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _rm = Rm(dir.clone());
        let f = read(&dir);
        assert_eq!(f, PauseFiles::default());
        assert!(!f.changed_on_disk(&dir));
        std::fs::write(dir.join("paused.json"), PAUSED).unwrap();
        std::fs::write(dir.join("progress.json"), "{bad").unwrap();
        assert!(f.changed_on_disk(&dir));
        let f = read(&dir);
        assert_eq!(f.paused.as_ref().unwrap().targets.len(), 3);
        assert_eq!(f.progress, None, "malformed reads as absent");
        assert!(f.progress_stamp.is_some());
        assert!(!f.changed_on_disk(&dir));
        std::fs::write(dir.join("progress.json"), r#"{"mode":"pause","done":false}"#).unwrap();
        let f = read(&dir);
        let p = f.progress.unwrap();
        assert!(!p.done);
        assert!(p.mtime.unwrap() > 1.7e9);
    }
}
