//! The overview's pane captures, on a thread of their own so no frame ever
//! waits for tmux (the menu's peeker, `menu.rs`, is the model):
//!
//! - PEEK: the peeked agent's pane in colour (`capture-pane -p -e -J`),
//!   every second while peeking ([`PEEK_EVERY`]).
//! - TAILS: a plain tail (`capture-pane -p -J`) of every tile whose agent
//!   has no transcript (not Claude, not Codex), all of them in ONE chained
//!   tmux call, at most every [`TAILS_EVERY`].
//! - EARLIER: for an agent on a new turn with no reply yet, the turn
//!   before's reply ([`earlier_reply`]), once per new prompt.
//!
//! The worker runs the newest request of each kind it has, and wakes the
//! loop through a socket pair ([`Worker::fd`]) when a result is in.

use crate::actions::{peek_from_capture, Actions};
use crate::ansi::StyledLine;
use crate::insight::{feed_claude, feed_codex, open_regular, Facts, Kind};
use crate::menu::PaneCache;
use crate::tmux::{Tmux, Window};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

pub const PEEK_EVERY: Duration = Duration::from_secs(1);
pub const TAILS_EVERY: Duration = Duration::from_secs(5);
/// How many lines back a tail reaches.
pub const TAIL_LINES: usize = 80;

/// The line that splits the chained call's output: this, a per-call
/// random nonce (pane text cannot guess it), then the window id.
const CUT: &str = "@@agent-ui-overview-cut@@";

pub enum Req {
    /// The window and how many lines.
    Peek(Window, usize),
    Tails(Vec<Window>),
    /// Turns with no reply yet ([`super::feed::Content::want_earlier`]).
    Earlier(Vec<(String, Kind, PathBuf, Option<String>)>),
}

pub enum Got {
    Peek(String, Option<Vec<StyledLine>>),
    Tails(HashMap<String, Vec<String>>),
    Earlier(HashMap<String, (Option<String>, String)>),
}

/// How far back [`earlier_reply`] reads.
pub const EARLIER_READ: u64 = 4 << 20;

/// The reply of the turn before the newest one in the transcript at
/// `path` (its last [`EARLIER_READ`] bytes): the newest real prompt found
/// going back line by line, then what was said before it. None: no reply,
/// or the turn before is not in the bytes read.
pub fn earlier_reply(kind: Kind, path: &Path) -> Option<String> {
    let mut file = open_regular(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(EARLIER_READ);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    file.take(EARLIER_READ).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    if start > 0 && !lines.is_empty() {
        lines.remove(0); // (begun mid-line)
    }
    let feed = |chunk: &str| {
        let mut f = Facts::default();
        match kind {
            Kind::Claude => feed_claude(&mut f, chunk, true),
            Kind::Codex => feed_codex(&mut f, chunk),
        }
        f
    };
    // (Only lines that can be a prompt are worth a parse.)
    let maybe = |l: &str| match kind {
        Kind::Claude => l.contains("\"type\":\"user\""),
        Kind::Codex => l.contains("user"),
    };
    let p = (0..lines.len()).rev().find(|&i| maybe(lines[i]) && feed(lines[i]).prompt_full.is_some())?;
    if p == 0 {
        return None;
    }
    feed(&lines[..p].join("\n")).reply()
}

pub struct Worker {
    tx: Sender<Req>,
    rx: Receiver<Got>,
    wake: UnixStream,
}

impl Worker {
    pub fn spawn(actions: Actions) -> std::io::Result<Worker> {
        let (wake, ping) = UnixStream::pair()?;
        wake.set_nonblocking(true)?;
        let (tx, wrx) = mpsc::channel::<Req>();
        let (wtx, rx) = mpsc::channel::<Got>();
        std::thread::spawn(move || {
            let mut cache = PaneCache::default();
            let mut ping = ping;
            while let Ok(first) = wrx.recv() {
                // The newest of each kind.
                let (mut peek, mut tails, mut earlier) = (None, None, None);
                for r in std::iter::once(first).chain(wrx.try_iter()) {
                    match r {
                        Req::Peek(w, n) => peek = Some((w, n)),
                        Req::Tails(ws) => tails = Some(ws),
                        Req::Earlier(es) => earlier = Some(es),
                    }
                }
                if let Some(es) = earlier {
                    let got = es.into_iter().map(|(win, kind, path, prompt)| (win, (prompt, earlier_reply(kind, &path).unwrap_or_default()))).collect();
                    if wtx.send(Got::Earlier(got)).is_err() {
                        return;
                    }
                    let _ = ping.write_all(b"e");
                }
                if let Some((w, n)) = peek {
                    let lines = peek_lines(&actions, &mut cache, &w, n);
                    if wtx.send(Got::Peek(w.id.clone(), lines)).is_err() {
                        return;
                    }
                    let _ = ping.write_all(b"p");
                }
                if let Some(ws) = tails {
                    let got = tails_of(&actions, &mut cache, &ws);
                    if wtx.send(Got::Tails(got)).is_err() {
                        return;
                    }
                    let _ = ping.write_all(b"t");
                }
            }
        });
        Ok(Worker { tx, rx, wake })
    }

    pub fn ask(&self, r: Req) {
        let _ = self.tx.send(r);
    }

    /// The fd that turns readable when a result is in.
    pub fn fd(&self) -> i32 {
        self.wake.as_raw_fd()
    }

    /// Every result in (the wake pipe drained).
    pub fn take(&self) -> Vec<Got> {
        let mut buf = [0u8; 64];
        while matches!((&self.wake).read(&mut buf), Ok(n) if n > 0) {}
        self.rx.try_iter().collect()
    }
}

/// The capture target of `w`: its agent's pane (the cache resolves a split
/// window once in a while).
fn target(actions: &Actions, cache: &mut PaneCache, w: &Window) -> String {
    cache.target(w, |win| actions.agent_pane(win, &w.kind).ok())
}

/// `w`'s last `n` lines in colour, or None when tmux could not capture it.
fn peek_lines(actions: &Actions, cache: &mut PaneCache, w: &Window, n: usize) -> Option<Vec<StyledLine>> {
    let t = target(actions, cache, w);
    let start = format!("-{n}");
    match actions.tmux.run(&["capture-pane", "-p", "-e", "-J", "-S", &start, "-t", &t]) {
        Ok(o) if o.ok() => Some(peek_from_capture(&o.stdout, n)),
        _ => {
            cache.forget(&w.id);
            None
        }
    }
}

/// A fresh random nonce for one chained call's cut lines.
pub fn nonce() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    h.write_u32(std::process::id());
    format!("{:016x}", h.finish())
}

/// The cut line's text before the window id, for `nonce`.
fn cut(nonce: &str) -> String {
    format!("{CUT}{nonce} ")
}

/// The chained call's arguments: for each window a cut line naming it
/// (with `nonce`), then its capture.
pub fn tails_args(targets: &[(String, String)], nonce: &str) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    for (i, (win, t)) in targets.iter().enumerate() {
        if i > 0 {
            a.push(";".into());
        }
        a.extend(["display-message".into(), "-p".into(), format!("{}{win}", cut(nonce))]);
        a.push(";".into());
        a.extend(["capture-pane".into(), "-p".into(), "-J".into(), "-S".into(), format!("-{TAIL_LINES}"), "-t".into(), t.clone()]);
    }
    a
}

/// The chained call's output → each window's lines (trailing blank lines
/// dropped). A window whose capture failed (the chain stops there) has none.
/// Only a cut line with this call's `nonce` cuts: pane text cannot spoof one.
pub fn parse_tails(out: &str, nonce: &str) -> HashMap<String, Vec<String>> {
    let cut = cut(nonce);
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    let mut cur: Option<String> = None;
    for l in out.lines() {
        if let Some(win) = l.strip_prefix(cut.as_str()) {
            cur = Some(win.trim().to_string());
            m.entry(win.trim().to_string()).or_default();
            continue;
        }
        if let Some(c) = &cur {
            m.entry(c.clone()).or_default().push(l.trim_end().to_string());
        }
    }
    for v in m.values_mut() {
        while v.last().is_some_and(|l| l.is_empty()) {
            v.pop();
        }
    }
    m
}

fn tails_of(actions: &Actions, cache: &mut PaneCache, ws: &[Window]) -> HashMap<String, Vec<String>> {
    let targets: Vec<(String, String)> = ws.iter().map(|w| (w.id.clone(), target(actions, cache, w))).collect();
    if targets.is_empty() {
        return HashMap::new();
    }
    let n = nonce();
    match actions.tmux.run(&tails_args(&targets, &n)) {
        Ok(o) => parse_tails(&o.stdout, &n),
        Err(_) => HashMap::new(),
    }
}

/// The tails, at once (`--once`: read-only, it may wait).
pub fn tails_now(tmux: Tmux, ws: &[Window]) -> HashMap<String, Vec<String>> {
    let actions = Actions::new(tmux);
    tails_of(&actions, &mut PaneCache::default(), ws)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_chained_call_and_its_output() {
        let n = nonce();
        assert_ne!(n, nonce(), "a fresh one each call");
        let a = tails_args(&[("@1".into(), "%3".into()), ("@2".into(), "@2".into())], &n);
        assert_eq!(a.iter().filter(|x| *x == "capture-pane").count(), 2);
        assert_eq!(a.iter().filter(|x| *x == ";").count(), 3);
        assert!(a.contains(&format!("{CUT}{n} @1")));
        // A pane printing a cut line without the nonce (or with another)
        // is only text.
        let out = format!("{CUT}{n} @1\nhello\n{CUT} @9\n{CUT}deadbeef @2\nworld\n\n\n{CUT}{n} @2\n$ ls\n");
        let m = parse_tails(&out, &n);
        assert_eq!(m["@1"], ["hello", &format!("{CUT} @9"), &format!("{CUT}deadbeef @2"), "world"]);
        assert_eq!(m["@2"], ["$ ls"]);
        assert_eq!(m.len(), 2);
    }

    #[test]
    fn the_turn_before_says_its_reply() {
        let user = |t: &str| format!(r#"{{"isSidechain":false,"type":"user","message":{{"role":"user","content":"{t}"}},"uuid":"u1"}}"#);
        let says = |t: &str| {
            format!(
                r#"{{"isSidechain":false,"message":{{"model":"claude-opus-5-5","id":"msg_1","type":"message","role":"assistant","content":[{{"type":"text","text":"{t}"}}],"usage":{{"input_tokens":1,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":7}}}},"type":"assistant"}}"#
            )
        };
        let p = std::env::temp_dir().join(format!("agentui-earlier-{}.jsonl", std::process::id()));
        let body = [user("first ask"), says("first answer"), user("second ask"), says("second answer"), user("third ask")].join("\n") + "\n";
        std::fs::write(&p, body).unwrap();
        assert_eq!(earlier_reply(Kind::Claude, &p).as_deref(), Some("second answer"));
        std::fs::write(&p, user("only ask") + "\n").unwrap();
        assert_eq!(earlier_reply(Kind::Claude, &p), None);
        let _ = std::fs::remove_file(&p);
    }
}
