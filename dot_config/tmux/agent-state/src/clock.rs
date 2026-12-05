//! Clocks: now, the last wake from sleep / boot (`kern.waketime`,
//! `kern.boottime` by sysctlbyname, no fork), and the RFC 3339 parse of
//! paused.json's `paused_at` (contract sections 1, 2.2, 6). The sysctl and
//! the parser are copies of agent-ui src/sidebar/pause.rs.

use std::time::{SystemTime, UNIX_EPOCH};

/// Now, epoch seconds with a fraction.
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

/// Now, whole epoch seconds (the Record's `int` times).
pub fn now_secs() -> i64 {
    now() as i64
}

/// A file's mtime as epoch seconds (None when it cannot be read).
pub fn mtime_secs(m: &std::fs::Metadata) -> Option<f64> {
    m.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs_f64())
}

/// A `struct timeval` sysctl (`kern.waketime`, `kern.boottime`) as epoch
/// seconds; None when unknown or zero (never slept since boot).
#[cfg(target_os = "macos")]
fn sysctl_time(name: &std::ffi::CStr) -> Option<f64> {
    #[repr(C)]
    #[derive(Default)]
    struct Timeval {
        sec: i64,
        usec: i32,
    }
    extern "C" {
        fn sysctlbyname(
            name: *const std::ffi::c_char,
            oldp: *mut std::ffi::c_void,
            oldlenp: *mut usize,
            newp: *mut std::ffi::c_void,
            newlen: usize,
        ) -> i32;
    }
    let mut tv = Timeval::default();
    let mut len = std::mem::size_of::<Timeval>();
    // SAFETY: a NUL-terminated name, a buffer of `len` bytes we own, no new value.
    let rc = unsafe {
        sysctlbyname(name.as_ptr(), (&mut tv as *mut Timeval).cast(), &mut len, std::ptr::null_mut(), 0)
    };
    (rc == 0 && tv.sec > 0).then(|| tv.sec as f64 + f64::from(tv.usec) / 1e6)
}

#[cfg(not(target_os = "macos"))]
fn sysctl_time(_: &std::ffi::CStr) -> Option<f64> {
    None
}

/// The last wake from sleep (`sysctl kern.waketime`).
pub fn waketime() -> Option<f64> {
    sysctl_time(c"kern.waketime")
}

/// The last boot (`sysctl kern.boottime`).
pub fn boottime() -> Option<f64> {
    sysctl_time(c"kern.boottime")
}

/// Section 6 `pause.phase` `ready`: "`kern.waketime` (or boot) is after
/// `paused_at`". The later of the two known clocks.
pub fn woke_at() -> Option<f64> {
    match (waketime(), boottime()) {
        (Some(w), Some(b)) => Some(w.max(b)),
        (w, b) => w.or(b),
    }
}

/// Days from 1970-01-01 to a civil date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// An ISO-8601 / RFC 3339 time WITH an offset (`2026-10-19T14:03:22-07:00`,
/// `…Z`, `…+0530`, fractional seconds allowed; Python's
/// `datetime.now().astimezone().isoformat()`) -> epoch seconds. A time
/// without an offset is local and says nothing certain: None.
pub fn parse_rfc3339(s: &str) -> Option<f64> {
    let s = s.trim();
    let b = s.as_bytes();
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let t = s.get(r)?;
        (!t.is_empty() && t.bytes().all(|c| c.is_ascii_digit())).then(|| t.parse().ok()).flatten()
    };
    if b.len() < 16 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' {
        return None;
    }
    let (y, mo, d, h, mi) = (num(0..4)?, num(5..7)?, num(8..10)?, num(11..13)?, num(14..16)?);
    let mut i = 16;
    let mut sec = 0.0;
    if b.get(i) == Some(&b':') {
        let st = i + 1;
        let mut e = st;
        while e < b.len() && (b[e].is_ascii_digit() || b[e] == b'.') {
            e += 1;
        }
        sec = s.get(st..e)?.parse::<f64>().ok()?;
        i = e;
    }
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || !(0.0..61.0).contains(&sec) {
        return None;
    }
    let off = match s.get(i..)? {
        "Z" | "z" => 0,
        rest if rest.starts_with('+') || rest.starts_with('-') => {
            let sign = if rest.starts_with('-') { -1 } else { 1 };
            let digits: String = rest[1..].chars().filter(|c| *c != ':').collect();
            if digits.len() != 4 || !digits.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let (oh, om): (i64, i64) = (digits[..2].parse().ok()?, digits[2..].parse().ok()?);
            if oh > 23 || om > 59 {
                return None;
            }
            sign * (oh * 3600 + om * 60)
        }
        _ => return None,
    };
    let days = days_from_civil(y, mo, d);
    Some((days * 86_400 + h * 3600 + mi * 60 - off) as f64 + sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339() {
        assert_eq!(parse_rfc3339("1970-01-01T00:00:00Z"), Some(0.0));
        assert_eq!(parse_rfc3339("2026-10-19T14:03:22-07:00"), Some(1_792_443_802.0));
        assert_eq!(parse_rfc3339("2026-10-19T21:03:22.5+00:00"), Some(1_792_443_802.5));
        assert_eq!(parse_rfc3339("2026-10-19T14:03:22"), None);
        assert_eq!(parse_rfc3339("junk"), None);
    }

    #[test]
    fn clocks() {
        assert!(now() > 1.7e9);
        #[cfg(target_os = "macos")]
        assert!(boottime().is_some());
    }
}
