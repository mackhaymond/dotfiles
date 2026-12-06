//! The live pane's capture, on a thread of its own so no frame ever waits
//! for tmux (the menu's peeker, `menu.rs`, is the model): the selected
//! agent's pane in colour (`capture-pane -p -e -J`), every
//! [`PEEK_EVERY`] while it is selected, a new selection at once.
//!
//! The worker runs the newest request it has, and wakes the loop through a
//! socket pair ([`Worker::fd`]) when a result is in.

use crate::actions::{peek_from_capture, Actions};
use crate::ansi::StyledLine;
use crate::menu::PaneCache;
use crate::tmux::{Tmux, Window};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

pub const PEEK_EVERY: Duration = Duration::from_secs(1);

/// A capture: the window, how many lines.
pub struct Req(pub Window, pub usize);

/// A capture's result: the window id, its lines (None: tmux could not).
pub struct Got(pub String, pub Option<Vec<StyledLine>>);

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
                // The newest asked.
                let Req(w, n) = wrx.try_iter().last().unwrap_or(first);
                let lines = peek_lines(&actions, &mut cache, &w, n);
                if wtx.send(Got(w.id.clone(), lines)).is_err() {
                    return;
                }
                let _ = ping.write_all(b"p");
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

/// `w`'s last `n` lines in colour, or None when tmux could not capture it
/// (the cache resolves a split window's agent pane once in a while).
fn peek_lines(actions: &Actions, cache: &mut PaneCache, w: &Window, n: usize) -> Option<Vec<StyledLine>> {
    let t = cache.target(w, |win| actions.agent_pane(win, &w.kind).ok());
    let start = format!("-{n}");
    match actions.tmux.run(&["capture-pane", "-p", "-e", "-J", "-S", &start, "-t", &t]) {
        Ok(o) if o.ok() => Some(peek_from_capture(&o.stdout, n)),
        _ => {
            cache.forget(&w.id);
            None
        }
    }
}

/// A capture, at once (`--once`: read-only, it may wait).
pub fn peek_now(tmux: Tmux, w: &Window, n: usize) -> Option<Vec<StyledLine>> {
    peek_lines(&Actions::new(tmux), &mut PaneCache::default(), w, n)
}
