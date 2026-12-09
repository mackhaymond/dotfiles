//! The MACHINE line: CPU, memory, battery, on the right of the overview's
//! bottom row (`cpu 23% · mem 31/48G · bat 64% ↓ 3:12`).
//!
//! Cheap by construction (the overview's battery budget, ~1% CPU while
//! open, nothing while closed): no new daemon, no fork. All three are
//! syscalls the open overview makes on its own tick:
//! - CPU: `host_statistics(HOST_CPU_LOAD_INFO)`, the machine's tick
//!   counters; the % is the busy share of the ticks since the last sample
//!   (the first sample has none: `cpu …`).
//! - memory: `host_statistics64(HOST_VM_INFO64)` as Activity Monitor's
//!   "Memory Used" (app memory, wired, compressed) over `hw.memsize`.
//! - battery: IOKit's power-source list (`IOPSCopyPowerSourcesInfo`), read
//!   at most every [`BATTERY_EVERY`] (it moves slowly); none (a desktop
//!   Mac): left out.
//!
//! [`Sampler::sample`] is rate-limited to [`EVERY`]: the caller may ask on
//! every redraw.

use std::time::{Duration, Instant};

/// The least time between two CPU/memory samples.
pub const EVERY: Duration = Duration::from_secs(2);
/// The least time between two battery reads.
pub const BATTERY_EVERY: Duration = Duration::from_secs(30);

/// One battery reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    /// 0-100.
    pub pct: u8,
    /// On the charger (charging or full).
    pub ac: bool,
    pub charging: bool,
    /// Minutes to empty (on battery) or to full (charging), when known.
    pub mins: Option<u32>,
}

/// What the line shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Machine {
    /// Busy share of the CPU since the last sample, 0-100 (None: no
    /// earlier sample yet).
    pub cpu: Option<u8>,
    /// Memory used and installed, bytes.
    pub mem_used: Option<u64>,
    pub mem_total: Option<u64>,
    pub battery: Option<Battery>,
}

impl Machine {
    /// The line's text: `cpu 23% · mem 31/48G · bat 64% ↓ 3:12`; what is
    /// unknown is left out (all unknown: "").
    pub fn text(&self) -> String {
        let mut v: Vec<String> = Vec::new();
        v.push(match self.cpu {
            Some(c) => format!("cpu {c}%"),
            None => "cpu …".into(),
        });
        if let (Some(u), Some(t)) = (self.mem_used, self.mem_total) {
            let g = |b: u64| (b as f64) / (1u64 << 30) as f64;
            v.push(format!("mem {:.0}/{:.0}G", g(u), g(t)));
        }
        if let Some(b) = self.battery {
            let mut s = format!("bat {}%", b.pct);
            if b.charging {
                s.push_str(" ↑");
            } else if b.ac {
                s.push_str(" AC");
            } else {
                s.push_str(" ↓");
            }
            if let Some(m) = b.mins.filter(|_| !b.ac || b.charging) {
                s.push_str(&format!(" {}:{:02}", m / 60, m % 60));
            }
            v.push(s);
        }
        v.join(" · ")
    }

    /// Worth a warning colour: the CPU pinned, or the battery low and not
    /// charging.
    pub fn hot(&self) -> bool {
        self.cpu.is_some_and(|c| c >= 90) || self.battery.is_some_and(|b| !b.ac && b.pct <= 15)
    }
}

/// The busy share of the ticks between two `[user, system, idle, nice]`
/// samples (None: no ticks passed).
pub fn cpu_pct(prev: [u32; 4], cur: [u32; 4]) -> Option<u8> {
    let d: Vec<u64> = (0..4).map(|i| u64::from(cur[i].wrapping_sub(prev[i]))).collect();
    let total: u64 = d.iter().sum();
    if total == 0 {
        return None;
    }
    let busy = d[0] + d[1] + d[3];
    Some(((busy * 100 + total / 2) / total).min(100) as u8)
}

/// Samples the machine, at most every [`EVERY`] (the battery every
/// [`BATTERY_EVERY`]).
#[derive(Debug, Default)]
pub struct Sampler {
    ticks: Option<[u32; 4]>,
    at: Option<Instant>,
    bat_at: Option<Instant>,
    last: Machine,
}

impl Sampler {
    /// The next [`Sampler::sample`] samples again, however soon.
    pub fn force(&mut self) {
        self.at = None;
    }

    /// The latest reading, sampled again when [`EVERY`] has passed.
    pub fn sample(&mut self) -> Machine {
        let now = Instant::now();
        if self.at.is_some_and(|t| now.duration_since(t) < EVERY) {
            return self.last;
        }
        self.at = Some(now);
        if let Some(cur) = sys::cpu_ticks() {
            if let Some(prev) = self.ticks {
                self.last.cpu = cpu_pct(prev, cur).or(self.last.cpu);
            }
            self.ticks = Some(cur);
        }
        if let Some((used, total)) = sys::memory() {
            self.last.mem_used = Some(used);
            self.last.mem_total = Some(total);
        }
        if self.bat_at.is_none_or(|t| now.duration_since(t) >= BATTERY_EVERY) {
            self.bat_at = Some(now);
            self.last.battery = sys::battery();
        }
        self.last
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::Battery;
    use std::ffi::{c_char, c_void, CStr};
    use std::sync::OnceLock;

    type KernReturn = i32;
    type MachPort = u32;
    type CFTypeRef = *const c_void;
    type CFIndex = isize;

    const HOST_CPU_LOAD_INFO: i32 = 3;
    const HOST_VM_INFO64: i32 = 4;

    /// `vm_statistics64` (mach/vm_statistics.h).
    #[repr(C)]
    #[derive(Default)]
    struct VmStats64 {
        free_count: u32,
        active_count: u32,
        inactive_count: u32,
        wire_count: u32,
        zero_fill_count: u64,
        reactivations: u64,
        pageins: u64,
        pageouts: u64,
        faults: u64,
        cow_faults: u64,
        lookups: u64,
        hits: u64,
        purges: u64,
        purgeable_count: u32,
        speculative_count: u32,
        decompressions: u64,
        compressions: u64,
        swapins: u64,
        swapouts: u64,
        compressor_page_count: u32,
        throttled_count: u32,
        external_page_count: u32,
        internal_page_count: u32,
        total_uncompressed_pages_in_compressor: u64,
    }

    extern "C" {
        fn mach_host_self() -> MachPort;
        fn host_statistics(host: MachPort, flavor: i32, info: *mut i32, count: *mut u32) -> KernReturn;
        fn host_statistics64(host: MachPort, flavor: i32, info: *mut i32, count: *mut u32) -> KernReturn;
        fn sysctlbyname(name: *const c_char, oldp: *mut c_void, oldlenp: *mut usize, newp: *mut c_void, newlen: usize) -> i32;
    }

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
        fn IOPSCopyPowerSourcesList(blob: CFTypeRef) -> CFTypeRef;
        fn IOPSGetPowerSourceDescription(blob: CFTypeRef, ps: CFTypeRef) -> CFTypeRef;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFArrayGetCount(a: CFTypeRef) -> CFIndex;
        fn CFArrayGetValueAtIndex(a: CFTypeRef, i: CFIndex) -> CFTypeRef;
        fn CFDictionaryGetValue(d: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        fn CFNumberGetValue(n: CFTypeRef, kind: CFIndex, out: *mut c_void) -> u8;
        fn CFBooleanGetValue(b: CFTypeRef) -> u8;
        fn CFStringCreateWithCString(alloc: CFTypeRef, s: *const c_char, enc: u32) -> CFTypeRef;
        fn CFEqual(a: CFTypeRef, b: CFTypeRef) -> u8;
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFStringGetTypeID() -> usize;
    }

    const UTF8: u32 = 0x0800_0100;
    const SINT32: CFIndex = 3;

    /// One host port for the process (each `mach_host_self` adds a right).
    fn host() -> MachPort {
        static H: OnceLock<MachPort> = OnceLock::new();
        *H.get_or_init(|| unsafe { mach_host_self() })
    }

    fn sysctl_u64(name: &CStr) -> Option<u64> {
        let mut v: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        let rc = unsafe { sysctlbyname(name.as_ptr(), (&mut v as *mut u64).cast(), &mut len, std::ptr::null_mut(), 0) };
        (rc == 0).then_some(match len {
            4 => v & 0xffff_ffff,
            _ => v,
        })
    }

    pub fn cpu_ticks() -> Option<[u32; 4]> {
        let mut t = [0u32; 4];
        let mut n: u32 = 4;
        let rc = unsafe { host_statistics(host(), HOST_CPU_LOAD_INFO, t.as_mut_ptr().cast(), &mut n) };
        (rc == 0).then_some(t)
    }

    /// (used, installed) bytes: app memory (internal less purgeable),
    /// wired and compressed, as Activity Monitor counts "Memory Used".
    pub fn memory() -> Option<(u64, u64)> {
        static TOTAL: OnceLock<Option<(u64, u64)>> = OnceLock::new();
        let (total, page) = (*TOTAL.get_or_init(|| Some((sysctl_u64(c"hw.memsize")?, sysctl_u64(c"hw.pagesize")?))))?;
        let mut s = VmStats64::default();
        let mut n = (std::mem::size_of::<VmStats64>() / 4) as u32;
        let rc = unsafe { host_statistics64(host(), HOST_VM_INFO64, (&mut s as *mut VmStats64).cast(), &mut n) };
        if rc != 0 {
            return None;
        }
        let pages = u64::from(s.internal_page_count.saturating_sub(s.purgeable_count)) + u64::from(s.wire_count) + u64::from(s.compressor_page_count);
        Some(((pages * page).min(total), total))
    }

    struct Cf(CFTypeRef);
    impl Drop for Cf {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) }
            }
        }
    }

    fn key(s: &CStr) -> Cf {
        Cf(unsafe { CFStringCreateWithCString(std::ptr::null(), s.as_ptr(), UTF8) })
    }

    fn get(d: CFTypeRef, k: &CStr) -> CFTypeRef {
        let k = key(k);
        if k.0.is_null() {
            return std::ptr::null();
        }
        unsafe { CFDictionaryGetValue(d, k.0) }
    }

    fn int(d: CFTypeRef, k: &CStr) -> Option<i32> {
        let v = get(d, k);
        if v.is_null() || unsafe { CFGetTypeID(v) != CFNumberGetTypeID() } {
            return None;
        }
        let mut out: i32 = 0;
        (unsafe { CFNumberGetValue(v, SINT32, (&mut out as *mut i32).cast()) } != 0).then_some(out)
    }

    fn boolean(d: CFTypeRef, k: &CStr) -> Option<bool> {
        let v = get(d, k);
        if v.is_null() || unsafe { CFGetTypeID(v) != CFBooleanGetTypeID() } {
            return None;
        }
        Some(unsafe { CFBooleanGetValue(v) } != 0)
    }

    fn string_is(d: CFTypeRef, k: &CStr, want: &CStr) -> bool {
        let v = get(d, k);
        if v.is_null() || unsafe { CFGetTypeID(v) != CFStringGetTypeID() } {
            return false;
        }
        let w = key(want);
        !w.0.is_null() && unsafe { CFEqual(v, w.0) } != 0
    }

    /// The first internal battery, if any.
    pub fn battery() -> Option<Battery> {
        let blob = Cf(unsafe { IOPSCopyPowerSourcesInfo() });
        if blob.0.is_null() {
            return None;
        }
        let list = Cf(unsafe { IOPSCopyPowerSourcesList(blob.0) });
        if list.0.is_null() {
            return None;
        }
        for i in 0..unsafe { CFArrayGetCount(list.0) } {
            let ps = unsafe { CFArrayGetValueAtIndex(list.0, i) };
            let d = unsafe { IOPSGetPowerSourceDescription(blob.0, ps) };
            if d.is_null() || !string_is(d, c"Type", c"InternalBattery") {
                continue;
            }
            let cur = int(d, c"Current Capacity")?;
            let max = int(d, c"Max Capacity").filter(|m| *m > 0).unwrap_or(100);
            let pct = ((i64::from(cur) * 100 + i64::from(max) / 2) / i64::from(max)).clamp(0, 100) as u8;
            let ac = string_is(d, c"Power Source State", c"AC Power");
            let charging = boolean(d, c"Is Charging").unwrap_or(false);
            let mins = if charging { int(d, c"Time to Full Charge") } else { int(d, c"Time to Empty") };
            let mins = mins.filter(|m| *m > 0).map(|m| m as u32);
            return Some(Battery { pct, ac, charging, mins });
        }
        None
    }
}

#[cfg(not(target_os = "macos"))]
mod sys {
    pub fn cpu_ticks() -> Option<[u32; 4]> {
        None
    }
    pub fn memory() -> Option<(u64, u64)> {
        None
    }
    pub fn battery() -> Option<super::Battery> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_share_of_the_ticks_between_samples() {
        assert_eq!(cpu_pct([10, 10, 80, 0], [20, 20, 140, 0]), Some(25));
        assert_eq!(cpu_pct([0, 0, 0, 0], [0, 0, 0, 0]), None);
        // (A counter that wrapped still counts forward.)
        assert_eq!(cpu_pct([u32::MAX, 0, 0, 0], [9, 0, 10, 0]), Some(50));
    }

    #[test]
    fn the_line() {
        let gb = 1u64 << 30;
        let m = Machine { cpu: Some(23), mem_used: Some(31 * gb), mem_total: Some(48 * gb), battery: Some(Battery { pct: 64, ac: false, charging: false, mins: Some(192) }) };
        assert_eq!(m.text(), "cpu 23% · mem 31/48G · bat 64% ↓ 3:12");
        assert!(!m.hot());
        let m = Machine { battery: Some(Battery { pct: 80, ac: true, charging: true, mins: Some(25) }), ..m };
        assert_eq!(m.text(), "cpu 23% · mem 31/48G · bat 80% ↑ 0:25");
        let m = Machine { battery: Some(Battery { pct: 100, ac: true, charging: false, mins: None }), cpu: None, ..m };
        assert_eq!(m.text(), "cpu … · mem 31/48G · bat 100% AC");
        assert!(Machine { cpu: Some(95), ..Machine::default() }.hot());
        assert!(Machine { battery: Some(Battery { pct: 9, ac: false, charging: false, mins: None }), ..Machine::default() }.hot());
    }

    #[test]
    fn the_real_machine_answers() {
        let mut s = Sampler::default();
        let m = s.sample();
        assert!(m.mem_total.is_some_and(|t| t > 0) && m.mem_used.is_some());
        assert!(sys::cpu_ticks().is_some());
    }
}
