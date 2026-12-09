//! The sidebar's WezTerm plumbing (agent-roster.py `Strip`): how it marks its
//! pane, finds the tmux client next to it, and hands focus back after a click.
//!
//! - Marking: [`strip_marker`] sets the user var `agent_strip=1` (OSC 1337,
//!   base64 "MQ==") that wezterm.lua's CMD+B looks for, and the pane title
//!   `agent-strip` as a second marker. Write it once at start, before the
//!   alternate screen.
//! - Width: [`mode_var`] sets the user var `agent_strip_mode` (the width
//!   mode's word, [`crate::sidebar::mode`]); wezterm.lua resizes the split on
//!   it. The sidebar never resizes itself.
//! - Mouse: the Python enables ONLY button tracking + SGR reports
//!   ([`MOUSE_ON`] = DECSET 1000 + 1006). crossterm's `EnableMouseCapture`
//!   also turns on 1002/1003 (motion), which floods a sidebar with events;
//!   write these sequences instead.
//! - Client: [`WeztermLink`] resolves `wezterm cli list` → the other pane in
//!   this tab whose tty is an attached tmux client (several: the CMD+B hint
//!   pane, then the active one, then the first). Re-resolved at most every
//!   [`RESOLVE_EVERY`] s while the client is missing; `--client` pins it.
//! - Focus: a click makes WezTerm focus the sidebar, and every CMD shortcut
//!   in wezterm.lua is a SendKey to the ACTIVE pane, so each click hands focus
//!   straight back ([`WeztermLink::focus_back`]: `wezterm cli activate-pane`),
//!   forwarding any keys that landed in the sidebar (`send-text --no-paste`).

use crate::json::{self, Value};
use crate::proc::{self, Output, RunError};
use crate::tmux::Snapshot;
use std::process::Command;
use std::time::Duration;

/// The user var wezterm.lua's CMD+B finds the sidebar pane by.
pub const STRIP_VAR: &str = "agent_strip";
pub const STRIP_TITLE: &str = "agent-strip";
/// While there is no tmux client: one `wezterm cli list` per 5 s.
pub const RESOLVE_EVERY: f64 = 5.0;
/// `wezterm cli` calls give up after 3 s.
pub const CLI_TIMEOUT: Duration = Duration::from_secs(3);
/// Button presses/releases as SGR reports, nothing else (Python's enter).
pub const MOUSE_ON: &str = "\x1b[?1000h\x1b[?1006h";
pub const MOUSE_OFF: &str = "\x1b[?1006l\x1b[?1000l";

/// OSC 1337 SetUserVar=agent_strip=MQ== (base64 "1") + OSC 2 title.
pub fn strip_marker() -> String {
    format!("\x1b]1337;SetUserVar={STRIP_VAR}=MQ==\x07\x1b]2;{STRIP_TITLE}\x07")
}

/// The user var the sidebar tells WezTerm its width mode by
/// ([`crate::sidebar::mode`]); wezterm.lua's user-var-changed handler
/// resizes the split on it (compact 24 columns, rail 4, full the width
/// remembered for that tab).
pub const MODE_VAR: &str = "agent_strip_mode";

/// OSC 1337 SetUserVar=agent_strip_mode=<base64 of the mode's word>, BEL
/// terminated like [`strip_marker`]. The sidebar writes it once at start
/// and then only when the mode it shows changes.
pub fn mode_var(m: crate::sidebar::mode::Mode) -> String {
    format!("\x1b]1337;SetUserVar={MODE_VAR}={}\x07", base64(m.name().as_bytes()))
}

/// Standard base64 (RFC 4648, `=` padded): what SetUserVar's value is.
pub(crate) fn base64(data: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The wezterm binary: `--wezterm <path>`, else
/// `$WEZTERM_EXECUTABLE_DIR/wezterm`, used only if absolute and executable;
/// otherwise plain `wezterm` from PATH (agent-roster.py `main`).
pub fn wezterm_exe(arg: Option<&str>) -> String {
    use std::os::unix::fs::PermissionsExt;
    let cand = match arg {
        Some(a) => a.to_string(),
        None => std::path::Path::new(&std::env::var("WEZTERM_EXECUTABLE_DIR").unwrap_or_default())
            .join("wezterm")
            .to_string_lossy()
            .into_owned(),
    };
    let p = std::path::Path::new(&cand);
    let exec = std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false);
    if p.is_absolute() && exec {
        cand
    } else {
        "wezterm".into()
    }
}

/// agent-roster.py `wezterm_cli`: `wezterm cli --no-auto-start ...` → output
/// or None. `--no-auto-start`: with no GUI running, a plain `wezterm cli`
/// would start a mux server (which outlives us) instead of failing.
pub fn wezterm_cli(exe: &str, args: &[&str], input: Option<&[u8]>) -> Option<Output> {
    cli_run(exe, args, input).ok()
}

/// [`wezterm_cli`] with the failure kept: a timed-out call may still have
/// done its work.
fn cli_run(exe: &str, args: &[&str], input: Option<&[u8]>) -> Result<Output, RunError> {
    let mut c = Command::new(exe);
    c.args(["cli", "--no-auto-start"]).args(args);
    proc::run(c, input, CLI_TIMEOUT)
}

/// agent-roster.py `wezterm_panes`: `wezterm cli list --format json`, parsed.
pub fn wezterm_panes(exe: &str) -> Option<Vec<Value>> {
    let o = wezterm_cli(exe, &["list", "--format", "json"], None)?;
    if !o.ok() {
        return None;
    }
    json::parse(&o.stdout).ok()?.as_array().map(|a| a.to_vec())
}

fn field(p: &Value, k: &str) -> Option<String> {
    p.get(k).and_then(Value::scalar_string)
}

/// agent-roster.py `pick_tmux_pane`: the strip's tmux client → (client tty,
/// wezterm pane id), or None. `panes`: wezterm_panes(); `own`: this pane's id
/// ($WEZTERM_PANE); `snap`: for the attached client ttys; `hint`: the pane
/// CMD+B was pressed in.
pub fn pick_tmux_pane(panes: &[Value], own: Option<&str>, snap: &Snapshot, hint: Option<&str>) -> Option<(String, String)> {
    let own = own?;
    let me = panes.iter().find(|p| field(p, "pane_id").as_deref() == Some(own))?;
    let tab = me.get("tab_id");
    let cands: Vec<&Value> = panes
        .iter()
        .filter(|p| {
            p.get("tab_id") == tab
                && field(p, "pane_id").as_deref() != Some(own)
                && p.get("tty_name").and_then(Value::as_str).is_some_and(|t| snap.client(t).is_some())
        })
        .collect();
    let best = hint
        .and_then(|h| cands.iter().find(|p| field(p, "pane_id").as_deref() == Some(h)))
        .or_else(|| cands.iter().find(|p| p.get("is_active").and_then(Value::as_bool) == Some(true)))
        .or(cands.first())?;
    Some((best.get("tty_name")?.as_str()?.to_string(), field(best, "pane_id")?))
}

/// Whether the sidebar pane (`own`) sits LEFT of its tmux client's pane
/// (`tmux_pane`), as with wezterm.lua's `STRIP_SIDE = "Left"`: its
/// `left_col` is the smaller. None when either pane or column is missing.
pub fn strip_left_of(panes: &[Value], own: Option<&str>, tmux_pane: Option<&str>) -> Option<bool> {
    let col = |id: &str| {
        let p = panes.iter().find(|p| field(p, "pane_id").as_deref() == Some(id))?;
        field(p, "left_col")?.parse::<i64>().ok()
    };
    Some(col(own?)? < col(tmux_pane?)?)
}

/// The sidebar has nothing to sit beside: per a good `wezterm cli list`,
/// the pane CMD+B split it from (`hint`) is gone, or no other pane is left
/// in its tab. False when its own pane is not listed (nothing is known).
pub fn alone_in(panes: &[Value], own: Option<&str>, hint: Option<&str>) -> bool {
    let Some(own) = own else { return false };
    let Some(me) = panes.iter().find(|p| field(p, "pane_id").as_deref() == Some(own)) else { return false };
    let tab = me.get("tab_id");
    let hint_gone = hint.is_some_and(|h| !panes.iter().any(|p| field(p, "pane_id").as_deref() == Some(h)));
    let others = panes.iter().any(|p| p.get("tab_id") == tab && field(p, "pane_id").as_deref() != Some(own));
    hint_gone || !others
}

/// The strip's link to its tmux client and WezTerm pane (Strip.__init__ /
/// load / resolve / focus_back).
#[derive(Debug, Clone)]
pub struct WeztermLink {
    pub exe: String,
    /// This pane ($WEZTERM_PANE).
    pub own: Option<String>,
    /// The pane CMD+B was pressed in (`--tmux-pane`).
    pub hint: Option<String>,
    /// `--client` was given: never resolve.
    pub fixed: bool,
    pub client: Option<String>,
    pub tmux_pane: Option<String>,
    /// The last good resolve found the sidebar alone in its tab
    /// ([`alone_in`]): time to go. Never set when pinned.
    pub alone: bool,
    /// The last resolve found this sidebar LEFT of its client
    /// ([`strip_left_of`]); false (right, the default side) when unknown or
    /// pinned. The leader's `@sidebar_width` is negative then.
    pub left: bool,
    next_resolve: f64,
}

impl WeztermLink {
    pub fn new(exe: String, client: Option<String>, hint: Option<String>, own: Option<String>) -> WeztermLink {
        let fixed = client.is_some();
        let tmux_pane = if fixed { hint.clone() } else { None };
        WeztermLink { exe, own, tmux_pane, hint, fixed, client, alone: false, left: false, next_resolve: 0.0 }
    }

    /// Strip.load: after each snapshot, re-resolve if our client is gone
    /// (rate-limited to RESOLVE_EVERY).
    pub fn on_snapshot(&mut self, snap: &Snapshot, now: f64) {
        let missing = self.client.as_deref().is_none_or(|c| snap.client(c).is_none());
        if !self.fixed && missing && now >= self.next_resolve {
            self.resolve(snap, now);
        }
    }

    /// Strip.resolve. A failed `wezterm cli list` keeps what we had, and so
    /// does a snapshot that lists no client at all (a failed or timed-out
    /// one, as focus_back's or `--once`'s can be; 2026-10-22).
    pub fn resolve(&mut self, snap: &Snapshot, now: f64) {
        self.next_resolve = now + RESOLVE_EVERY;
        if self.fixed {
            return;
        }
        let Some(panes) = wezterm_panes(&self.exe) else { return };
        self.alone = alone_in(&panes, self.own.as_deref(), self.hint.as_deref());
        match pick_tmux_pane(&panes, self.own.as_deref(), snap, self.hint.as_deref()) {
            Some((c, p)) => {
                self.left = strip_left_of(&panes, self.own.as_deref(), Some(&p)).unwrap_or(false);
                self.client = Some(c);
                self.tmux_pane = Some(p);
            }
            None if snap.clients.is_empty() => {}
            None => {
                self.client = None;
                self.tmux_pane = None;
            }
        }
    }

    /// Strip.focus_back: give the keyboard back to the tmux pane, passing it
    /// `data` (keys that landed in the sidebar). One re-resolve if the pane
    /// id went stale. → None on success (or when pinned with no pane to hand
    /// to: silent, as in Python), else the message to show.
    ///
    /// The keys are typed at most once (2026-10-22: a retry used to resend
    /// them, so `y` Enter reached the agent twice): the retry resends them
    /// only when the first `send-text` surely typed nothing (it could not
    /// start, or wezterm refused it); delivered, or timed out (it may well
    /// have typed them), only the activate is retried.
    pub fn focus_back(&mut self, data: &[u8], snap: &Snapshot, now: f64) -> Option<String> {
        let mut unsent = !data.is_empty();
        for attempt in 0..2 {
            let Some(pane) = self.tmux_pane.clone() else {
                if attempt == 1 || self.fixed {
                    break;
                }
                self.resolve(snap, now);
                continue;
            };
            let mut ok = true;
            if unsent {
                match cli_run(&self.exe, &["send-text", "--pane-id", &pane, "--no-paste"], Some(data)) {
                    Ok(o) if o.ok() => unsent = false,
                    Err(RunError::Timeout) => (unsent, ok) = (false, false),
                    _ => ok = false,
                }
            }
            let r = wezterm_cli(&self.exe, &["activate-pane", "--pane-id", &pane], None);
            if ok && r.is_some_and(|o| o.ok()) {
                return None;
            }
            if attempt == 1 || self.fixed {
                break;
            }
            self.resolve(snap, now);
        }
        if self.fixed && self.tmux_pane.is_none() {
            None
        } else {
            Some("couldn't focus tmux · click it".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker() {
        assert_eq!(strip_marker(), "\x1b]1337;SetUserVar=agent_strip=MQ==\x07\x1b]2;agent-strip\x07");
    }

    /// The mode var's exact bytes (base64 checked against `base64(1)`).
    #[test]
    fn mode_var_bytes() {
        use crate::sidebar::mode::Mode;
        assert_eq!(mode_var(Mode::Full), "\x1b]1337;SetUserVar=agent_strip_mode=ZnVsbA==\x07");
        assert_eq!(mode_var(Mode::Compact), "\x1b]1337;SetUserVar=agent_strip_mode=Y29tcGFjdA==\x07");
        assert_eq!(mode_var(Mode::Rail), "\x1b]1337;SetUserVar=agent_strip_mode=cmFpbA==\x07");
        assert_eq!([base64(b""), base64(b"1"), base64(b"ab"), base64(b"abc")], ["", "MQ==", "YWI=", "YWJj"]);
    }

    #[test]
    fn picks_the_client_pane() {
        let snap = Snapshot::parse("\x1fclient\x1f/dev/ttys004\x1f@1\x1fmain\n\x1fclient\x1f/dev/ttys005\x1f@2\x1fmain");
        let panes = json::parse(
            r#"[{"tab_id":1,"pane_id":10,"tty_name":"/dev/ttys003","is_active":true},
                {"tab_id":1,"pane_id":11,"tty_name":"/dev/ttys004","is_active":false},
                {"tab_id":1,"pane_id":12,"tty_name":"/dev/ttys005","is_active":true},
                {"tab_id":2,"pane_id":13,"tty_name":"/dev/ttys006","is_active":true}]"#,
        )
        .unwrap();
        let panes = panes.as_array().unwrap();
        let got = |own, hint| pick_tmux_pane(panes, own, &snap, hint);
        assert_eq!(got(Some("10"), None), Some(("/dev/ttys005".into(), "12".into()))); // the active one
        assert_eq!(got(Some("10"), Some("11")), Some(("/dev/ttys004".into(), "11".into()))); // the hint
        assert_eq!(got(Some("13"), None), None); // nothing in that tab is a client
        assert_eq!(got(None, None), None);
        assert_eq!(got(Some("99"), None), None);
        // Alone: the hint pane gone, or nothing else in the tab; unknown
        // (own pane unlisted, or no own id) is never alone.
        assert!(!alone_in(panes, Some("10"), Some("11")));
        assert!(!alone_in(panes, Some("10"), None));
        assert!(alone_in(panes, Some("10"), Some("77")));
        assert!(alone_in(panes, Some("13"), None));
        assert!(!alone_in(panes, Some("99"), Some("77")));
        assert!(!alone_in(panes, None, Some("77")));
    }

    /// A stand-in `wezterm` in a fresh directory: it logs each subcommand,
    /// appends what `send-text` is handed to `typed`, fails `send-text`
    /// once if `send-fails` exists, fails the first `activate-pane`, and
    /// lists `panes.json` (no file: the list fails).
    fn fake_wezterm(tag: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("agentui-wez-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("wezterm");
        std::fs::write(&exe, "#!/bin/sh\nd=$(dirname \"$0\"); shift 2; echo \"$1\" >> \"$d/log\"\ncase \"$1\" in\n\
            send-text) cat >> \"$d/typed\"; [ -e \"$d/send-fails\" ] && { rm \"$d/send-fails\"; exit 1; }; exit 0;;\n\
            activate-pane) [ -e \"$d/act-ok\" ] && exit 0; touch \"$d/act-ok\"; exit 1;;\n\
            list) exec cat \"$d/panes.json\";;\nesac\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        d
    }

    /// focus_back types the keys once: a failed activate retries only the
    /// activate; a refused send-text (nothing typed) is sent again.
    #[test]
    fn focus_back_types_the_keys_once() {
        let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap_or_default();
        for refused in [false, true] {
            let d = fake_wezterm(if refused { "refused" } else { "once" });
            if refused {
                std::fs::write(d.join("send-fails"), "").unwrap();
            }
            let mut link = WeztermLink::new(d.join("wezterm").to_string_lossy().into(), None, None, Some("10".into()));
            link.tmux_pane = Some("11".into());
            assert_eq!(link.focus_back(b"y\r", &Snapshot::default(), 100.0), None);
            let log = read(d.join("log"));
            let sends = log.lines().filter(|l| *l == "send-text").count();
            // (Between the attempts, the re-resolve's list fails: no panes.json.)
            assert_eq!(log.lines().filter(|l| *l == "activate-pane").count(), 2, "{log}");
            if refused {
                assert_eq!((sends, read(d.join("typed"))), (2, "y\ry\r".to_string()));
            } else {
                assert_eq!((sends, read(d.join("typed"))), (1, "y\r".to_string()));
            }
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    /// A resolve against a snapshot that lists no client (failed) keeps the
    /// client; one that lists other clients only lets it go.
    #[test]
    fn resolve_keeps_the_client_over_a_failed_snapshot() {
        let d = fake_wezterm("resolve");
        std::fs::write(d.join("panes.json"), r#"[{"tab_id":1,"pane_id":10,"tty_name":"/dev/ttys003"},
            {"tab_id":1,"pane_id":11,"tty_name":"/dev/ttys004"}]"#).unwrap();
        let mut link = WeztermLink::new(d.join("wezterm").to_string_lossy().into(), None, None, Some("10".into()));
        link.client = Some("/dev/ttys004".into());
        link.tmux_pane = Some("11".into());
        link.resolve(&Snapshot::default(), 100.0);
        assert_eq!((link.client.as_deref(), link.tmux_pane.as_deref()), (Some("/dev/ttys004"), Some("11")));
        link.resolve(&Snapshot::parse("\x1fclient\x1f/dev/ttys009\x1f@1\x1fmain"), 200.0);
        assert_eq!((link.client.as_deref(), link.tmux_pane.as_deref()), (None, None));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn which_side_of_its_client() {
        // wezterm.lua's STRIP_SIDE: "Right" (the tmux pane at 0, the sidebar
        // past it and the divider) or "Left" (the sidebar first).
        let panes = json::parse(
            r#"[{"tab_id":0,"pane_id":0,"left_col":0,"tty_name":"/dev/ttys001"},
                {"tab_id":0,"pane_id":25,"left_col":226,"tty_name":"/dev/ttys002"},
                {"tab_id":1,"pane_id":30,"left_col":47,"tty_name":"/dev/ttys003"},
                {"tab_id":1,"pane_id":31,"left_col":0,"tty_name":"/dev/ttys004"},
                {"tab_id":2,"pane_id":40,"tty_name":"/dev/ttys005"}]"#,
        )
        .unwrap();
        let panes = panes.as_array().unwrap();
        assert_eq!(strip_left_of(panes, Some("25"), Some("0")), Some(false)); // right of it
        assert_eq!(strip_left_of(panes, Some("31"), Some("30")), Some(true)); // left of it
        // Unknown: a pane or its column missing.
        assert_eq!(strip_left_of(panes, Some("40"), Some("30")), None);
        assert_eq!(strip_left_of(panes, Some("99"), Some("0")), None);
        assert_eq!(strip_left_of(panes, None, Some("0")), None);
        assert_eq!(strip_left_of(panes, Some("25"), None), None);
        // A new link knows nothing yet: right, the default side.
        assert!(!WeztermLink::new("wezterm".into(), None, None, None).left);
    }

    #[test]
    fn exe_resolution() {
        assert_eq!(wezterm_exe(Some("relative/wezterm")), "wezterm");
        assert_eq!(wezterm_exe(Some("/nonexistent/wezterm")), "wezterm");
        assert_eq!(wezterm_exe(Some("/bin/sh")), "/bin/sh");
    }
}
