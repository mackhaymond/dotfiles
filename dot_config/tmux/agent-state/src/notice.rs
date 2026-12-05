//! Darwin notifications (notify(3)) without a fork: the daemon's input as a
//! pollable fd, and the post after each new snapshot file. A copy of agent-ui
//! src/sidebar/notice.rs (contract section 1), with agent-status's two names
//! (sections 5.3, 6) and its own poll(2) (agent-ui borrows the sidebar's).
//!
//! - [`STATE_NOTICE`] (`com.mackhaymond.tmux.agent-state`): hooks and the
//!   watcher post it on every state write. `agent-status serve` listens to
//!   it. `${AGENT_STATE_NOTICE-…}`: unset = the default, EMPTY = no fd.
//! - [`STATUS_NOTICE`] (`com.mackhaymond.agent-status`): posted after each
//!   new `snapshot.json`. `${AGENT_STATUS_NOTICE-…}`: empty = none; on a
//!   non-default server none unless the variable is set.
//!
//! `notify_register_file_descriptor` hands back an fd per [`Notices`] (the
//! names given to one `register` share it, `NOTIFY_REUSE`); each post writes
//! a 4-byte token to it. Off macOS, or if registering fails, there is no fd.

use std::os::fd::RawFd;
use std::time::Duration;

/// The agent-state notice: the daemon's input (section 5.3).
pub const STATE_NOTICE: &str = "com.mackhaymond.tmux.agent-state";
/// The agent-status notice: a new snapshot.json was written (section 6).
pub const STATUS_NOTICE: &str = "com.mackhaymond.agent-status";

/// Section 5.3: "`poll(2)` on the notify fd of
/// `${AGENT_STATE_NOTICE-com.mackhaymond.tmux.agent-state}` (empty: no fd)".
/// None = listen to nothing (poll on the timer alone).
pub fn state_notice_name() -> Option<String> {
    match std::env::var("AGENT_STATE_NOTICE") {
        Ok(v) if v.is_empty() => None,
        Ok(v) => Some(v),
        Err(_) => Some(STATE_NOTICE.to_string()),
    }
}

/// Section 6: "`${AGENT_STATUS_NOTICE-com.mackhaymond.agent-status}` (empty
/// = none; on a non-default server none unless set)". None = post nothing.
pub fn status_notice_name(default_server: bool) -> Option<String> {
    match std::env::var("AGENT_STATUS_NOTICE") {
        Ok(v) if v.is_empty() => None,
        Ok(v) => Some(v),
        Err(_) if default_server => Some(STATUS_NOTICE.to_string()),
        Err(_) => None,
    }
}

/// Section 5.3: "A token: drain the burst for 25 ms, `publish`."
pub const DEBOUNCE: Duration = Duration::from_millis(25);

#[cfg(target_os = "macos")]
mod sys {
    use std::os::raw::{c_char, c_int};
    pub const NOTIFY_STATUS_OK: u32 = 0;
    pub const NOTIFY_REUSE: c_int = 1;
    extern "C" {
        pub fn notify_register_file_descriptor(name: *const c_char, fd: *mut c_int, flags: c_int, token: *mut c_int) -> u32;
        pub fn notify_cancel(token: c_int) -> u32;
        pub fn notify_post(name: *const c_char) -> u32;
    }
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}
const POLLIN: i16 = 0x0001;
const POLLERR: i16 = 0x0008;
const POLLHUP: i16 = 0x0010;
const EINTR: i32 = 4;

/// `fd` readable within `timeout` (zero: right now)? poll(2), retried on
/// EINTR with the time left. A hang-up or error counts as readable (the
/// caller's read then says what happened).
pub fn readable(fd: RawFd, timeout: Duration) -> std::io::Result<bool> {
    extern "C" {
        fn poll(fds: *mut PollFd, nfds: u32, timeout: i32) -> i32;
    }
    let deadline = std::time::Instant::now() + timeout;
    loop {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        let ms = left.as_millis().min(i32::MAX as u128) as i32;
        let mut p = PollFd { fd, events: POLLIN, revents: 0 };
        // SAFETY: one valid pollfd we own.
        let rc = unsafe { poll(&mut p, 1, ms) };
        if rc >= 0 {
            return Ok(rc > 0 && p.revents & (POLLIN | POLLERR | POLLHUP) != 0);
        }
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() != Some(EINTR) {
            return Err(e);
        }
    }
}

/// The registered names and their shared fd.
#[derive(Debug, Default)]
pub struct Notices {
    fd: Option<RawFd>,
    tokens: Vec<i32>,
}

impl Notices {
    /// Register every name on one fd. Names that fail are skipped; with none
    /// registered there is no fd ([`fd`](Self::fd) None).
    #[cfg(target_os = "macos")]
    pub fn register(names: &[String]) -> Notices {
        let mut n = Notices::default();
        for name in names {
            let Ok(c) = std::ffi::CString::new(name.as_str()) else { continue };
            let mut fd = n.fd.unwrap_or(-1);
            let mut token = 0;
            let flags = if n.fd.is_some() { sys::NOTIFY_REUSE } else { 0 };
            // SAFETY: a NUL-terminated name and two valid out-pointers.
            let st = unsafe { sys::notify_register_file_descriptor(c.as_ptr(), &mut fd, flags, &mut token) };
            if st == sys::NOTIFY_STATUS_OK && fd >= 0 {
                n.fd = Some(fd);
                n.tokens.push(token);
            }
        }
        n
    }

    #[cfg(not(target_os = "macos"))]
    pub fn register(_names: &[String]) -> Notices {
        Notices::default()
    }

    /// The fd to poll (None: no notices; poll on a timer).
    pub fn fd(&self) -> Option<RawFd> {
        self.fd
    }

    /// Read every token waiting (call after poll says the fd is readable)
    /// -> how many notices that was. Never blocks: it reads only while poll
    /// says there is more.
    pub fn drain(&self) -> usize {
        let Some(fd) = self.fd else { return 0 };
        let mut n = 0;
        let mut buf = [0u8; 256];
        while readable(fd, Duration::ZERO).unwrap_or(false) {
            match read_fd(fd, &mut buf) {
                Some(k) if k > 0 => n += k.div_ceil(4),
                _ => break,
            }
        }
        n
    }
}

fn read_fd(fd: RawFd, buf: &mut [u8]) -> Option<usize> {
    extern "C" {
        fn read(fd: i32, buf: *mut u8, n: usize) -> isize;
    }
    // SAFETY: `buf` is a valid, exclusively borrowed buffer of `buf.len()` bytes.
    let k = unsafe { read(fd, buf.as_mut_ptr(), buf.len()) };
    (k >= 0).then_some(k as usize)
}

impl Drop for Notices {
    /// Cancelling the last token closes the fd (notify(3)).
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        for &t in &self.tokens {
            // SAFETY: a token notify_register_file_descriptor returned.
            unsafe {
                sys::notify_cancel(t);
            }
        }
    }
}

/// Post `name` (notifyutil -p, without the fork). False if it failed or
/// there is no notify(3) here.
pub fn post(name: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        let Ok(c) = std::ffi::CString::new(name) else { return false };
        // SAFETY: a NUL-terminated name.
        unsafe { sys::notify_post(c.as_ptr()) == sys::NOTIFY_STATUS_OK }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = name;
        false
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_post_wakes_the_fd_and_drains() {
        let a = format!("com.mackhaymond.agent-state.test.{}.a", std::process::id());
        let b = format!("com.mackhaymond.agent-state.test.{}.b", std::process::id());
        let n = Notices::register(&[a.clone(), b.clone()]);
        let fd = n.fd().expect("notify fd");
        assert_eq!(n.tokens.len(), 2);
        assert!(!readable(fd, Duration::from_millis(20)).unwrap());
        for name in [&a, &b] {
            let t = Instant::now();
            assert!(post(name));
            assert!(readable(fd, Duration::from_secs(2)).unwrap(), "{name}");
            assert!(t.elapsed() < Duration::from_millis(500));
            assert!(n.drain() >= 1);
            assert!(!readable(fd, Duration::ZERO).unwrap());
        }
        for _ in 0..5 {
            post(&a);
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(n.drain() >= 1);
        assert_eq!(n.drain(), 0);
    }
}
