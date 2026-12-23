//! CLAUDE'S SESSION FILES, WATCHED (2026-12-22, Mack: "too much delay between
//! state change for real ... and that change reflected in sidebar").
//!
//! Claude writes its status (`busy`, `waiting`, `idle`, `shell`) to
//! `~/.claude/sessions/<pid>.json` within ~10 ms of the change; the hook that
//! writes the raw tmux state runs 0.3-1.5 s later, and some changes have none
//! (Esc, a gate answered over a long tool). [`crate::record`] reads that file
//! already, but nobody looked until some notice came. `serve` runs [`run`] on
//! a thread: it posts the agent-state notice when a session's status flips,
//! so the publisher and every sidebar derive again at once.
//!
//! kqueue (std only, FFI as elsewhere): one vnode watch per directory (files
//! come and go) and per file (Claude rewrites them in place). A flip is the
//! `(status, statusUpdatedAt)` pair moving, so the file's other writes post
//! nothing. No polling: it sleeps until the kernel wakes it.

use crate::harness;
use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

/// path -> (inode, status, status_at_ms).
type Seen = HashMap<PathBuf, (u64, String, Option<i64>)>;

/// The session files of `dirs` ([`harness::expand`]ed) now. An unreadable or half-written one keeps
/// what `was` said: its next write says the rest.
fn look(dirs: &[PathBuf], was: &Seen) -> Seen {
    let mut now = Seen::new();
    for d in &harness::expand(dirs) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Ok(md) = std::fs::metadata(&p) else { continue };
            let rec = std::fs::read_to_string(&p).ok().and_then(|t| harness::parse(&p, &t));
            let (st, at) = match (rec, was.get(&p)) {
                (Some(r), _) => (r.status, r.status_at_ms),
                (None, Some((_, s, a))) => (s.clone(), *a),
                (None, None) => (String::new(), None),
            };
            now.insert(p, (md.ino(), st, at));
        }
    }
    now
}

/// A session's status differs between the two looks (a new or a removed
/// session counts; a rewrite with the same status does not).
fn flipped(a: &Seen, b: &Seen) -> bool {
    let st = |m: &Seen, p: &PathBuf| m.get(p).map(|(_, s, t)| (s.clone(), *t));
    a.keys().chain(b.keys()).any(|p| st(a, p) != st(b, p))
}

#[cfg(target_os = "macos")]
mod sys {
    /// `struct kevent` (sys/event.h).
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct Kevent {
        pub ident: usize,
        pub filter: i16,
        pub flags: u16,
        pub fflags: u32,
        pub data: isize,
        pub udata: *mut std::ffi::c_void,
    }
    pub const EVFILT_VNODE: i16 = -4;
    pub const EV_ADD: u16 = 0x1;
    pub const EV_CLEAR: u16 = 0x20;
    /// NOTE_DELETE | NOTE_WRITE | NOTE_EXTEND | NOTE_ATTRIB | NOTE_RENAME.
    pub const NOTES: u32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x20;
    pub const O_EVTONLY: i32 = 0x8000;
    extern "C" {
        pub fn kqueue() -> i32;
        pub fn kevent(kq: i32, ch: *const Kevent, nch: i32, ev: *mut Kevent, nev: i32, ts: *const std::ffi::c_void) -> i32;
        pub fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
}

/// Watch `dirs` for good, calling `on_flip` at each change of a session's
/// status. Returns only when kqueue fails (the caller's backstop goes on).
#[cfg(target_os = "macos")]
pub fn run(dirs: &[PathBuf], mut on_flip: impl FnMut()) {
    use sys::*;
    // SAFETY: a plain syscall; -1 is checked.
    let kq = unsafe { kqueue() };
    if kq < 0 {
        return;
    }
    // (Closed across serve's re-exec: F_SETFD, FD_CLOEXEC.)
    // SAFETY: our own fd.
    unsafe { fcntl(kq, 2, 1) };
    // path -> (inode watched, its open fd). Dropping the File drops its watch.
    let mut open: HashMap<PathBuf, (u64, File)> = HashMap::new();
    let mut seen = look(dirs, &Seen::new());
    loop {
        let mut added = false;
        // (And where a new `cswap run` profile appears.)
        let paths: Vec<(PathBuf, u64)> = harness::expand(dirs)
            .into_iter()
            .chain(harness::star_roots(dirs))
            .filter_map(|d| std::fs::metadata(&d).ok().map(|m| (d, m.ino())))
            .chain(seen.iter().map(|(p, (i, ..))| (p.clone(), *i)))
            .collect();
        open.retain(|p, (i, _)| paths.iter().any(|(q, j)| q == p && i == j));
        for (p, ino) in paths {
            if open.contains_key(&p) {
                continue;
            }
            let Ok(f) = std::fs::OpenOptions::new().read(true).custom_flags(O_EVTONLY).open(&p) else { continue };
            let ev = Kevent {
                ident: f.as_raw_fd() as usize,
                filter: EVFILT_VNODE,
                flags: EV_ADD | EV_CLEAR,
                fflags: NOTES,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            // SAFETY: one valid change, no event buffer.
            if unsafe { kevent(kq, &ev, 1, std::ptr::null_mut(), 0, std::ptr::null()) } == 0 {
                open.insert(p, (ino, f));
                added = true;
            }
        }
        // (A write between the look and its watch would be lost: look again.)
        if open.is_empty() {
            // No directory yet (Claude never ran here): nothing to wake us.
            std::thread::sleep(std::time::Duration::from_secs(10));
        } else if !added {
            // SAFETY: one valid event slot; no timeout (sleep until one comes).
            let mut ev = Kevent { ident: 0, filter: 0, flags: 0, fflags: 0, data: 0, udata: std::ptr::null_mut() };
            if unsafe { kevent(kq, std::ptr::null(), 0, &mut ev, 1, std::ptr::null()) } < 0
                && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
            {
                return;
            }
        }
        let now = look(dirs, &seen);
        if flipped(&seen, &now) {
            on_flip();
        }
        seen = now;
    }
}

#[cfg(not(target_os = "macos"))]
pub fn run(_dirs: &[PathBuf], _on_flip: impl FnMut()) {}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    #[test]
    fn a_status_flip_is_told_at_once_and_other_writes_are_not() {
        let d = std::env::temp_dir().join(format!("agent-state-watch-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("7.json");
        let put = |st: &str, at: i64, up: i64| {
            std::fs::write(&f, format!(r#"{{"pid":7,"status":"{st}","statusUpdatedAt":{at},"updatedAt":{up}}}"#)).unwrap()
        };
        put("idle", 1, 1);
        let (tx, rx) = channel();
        let dirs = vec![d.clone(), d.join("missing")];
        std::thread::spawn(move || run(&dirs, || { let _ = tx.send(Instant::now()); }));
        std::thread::sleep(Duration::from_millis(300));
        while rx.try_recv().is_ok() {}
        let t = Instant::now();
        put("busy", 2, 2);
        let at = rx.recv_timeout(Duration::from_secs(3)).expect("a flip");
        assert!(at - t < Duration::from_millis(500), "{:?}", at - t);
        std::thread::sleep(Duration::from_millis(100));
        while rx.try_recv().is_ok() {}
        put("busy", 2, 3);
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err(), "the same status");
        // A new session, by the directory; then a flip in IT.
        let g = d.join("8.json");
        std::fs::write(&g, r#"{"pid":8,"status":"idle","statusUpdatedAt":1}"#).unwrap();
        rx.recv_timeout(Duration::from_secs(3)).expect("a new session");
        std::thread::sleep(Duration::from_millis(100));
        while rx.try_recv().is_ok() {}
        std::fs::write(&g, r#"{"pid":8,"status":"busy","statusUpdatedAt":2}"#).unwrap();
        rx.recv_timeout(Duration::from_secs(3)).expect("a flip in the new one");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_swapped_profile_made_later_is_watched() {
        let d = std::env::temp_dir().join(format!("agent-state-watch-star-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (tx, rx) = channel();
        let dirs = vec![d.join("*/sessions")];
        std::thread::spawn(move || run(&dirs, || { let _ = tx.send(()); }));
        std::thread::sleep(Duration::from_millis(300));
        // Made whole, then moved in, so one directory event shows all of it.
        let new = d.with_extension("new");
        std::fs::create_dir_all(new.join("sessions")).unwrap();
        std::fs::write(new.join("sessions/7.json"), r#"{"pid":7,"status":"busy","statusUpdatedAt":1}"#).unwrap();
        std::fs::rename(&new, d.join("2-a_x.com")).unwrap();
        rx.recv_timeout(Duration::from_secs(3)).expect("a new profile's session");
        std::thread::sleep(Duration::from_millis(100));
        while rx.try_recv().is_ok() {}
        std::fs::write(d.join("2-a_x.com/sessions/7.json"), r#"{"pid":7,"status":"waiting","statusUpdatedAt":2}"#).unwrap();
        rx.recv_timeout(Duration::from_secs(3)).expect("a flip in it");
        let _ = std::fs::remove_dir_all(&d);
    }
}
