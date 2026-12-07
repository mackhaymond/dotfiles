//! `agent-ui order`: the windows the sidebar lists for a client, top to
//! bottom, in the view and scope it is drawn in (`@sidebar_view`,
//! `@strip_scope`), so a script can walk the rows Mack sees: ⌥L / ⌥H in the
//! inbox view (space.sh `step`), and the close landing's fallback there
//! (closed-tabs.sh, stash.sh, settle.sh via `inbox-nav.sh`).
//!
//! ```text
//! agent-ui [--socket <name|path>] order --client <tty> [--json]
//! ```
//!
//! Plain: one window id per line. `--json`: an array of
//! `{"window","session","band","letter"}` (`band`: needs, pinned, kept,
//! desk, space, working, open, shell).
//!
//! THE SAME ROWS AS THE FRAME: one tmux snapshot, prepared exactly as the
//! live sidebar prepares its view ([`super::hide_homes`], the stamps laid
//! over it read only, [`super::build_view`]'s letters and scope, the spaces
//! kept open by hand), then the renderers' own prep ([`layout::unscoped`],
//! [`layout::prepared`]) and [`crate::bands::listed`] over
//! [`crate::bands::bands`]: no second copy of any ordering. No git status,
//! no event log, no insight (none of them moves a row). Fast: one tmux call.

use super::layout;
use super::status::Bar;
use crate::bands::{listed, BandOpts, Listed};
use crate::json::Value;
use crate::obj;
use crate::text;
use crate::tmux::Tmux;
use crate::view::{Core, ViewModel};
use std::io::Write;
use std::process::ExitCode;

const USAGE: &str = "usage: agent-ui order --client <tty> [--json]";

/// The rows of `prep` ([`prepare`]d), top to bottom, with `bar`'s
/// thresholds (the dormant spaces' rule): what [`layout::layout`] would list.
pub fn rows<'a>(prep: &'a ViewModel, bar: &Bar) -> Vec<Listed<'a>> {
    let o = BandOpts {
        now: prep.now,
        fold_after: bar.fold_after.unwrap_or(crate::view::FOLD_AFTER_DEFAULT),
        stale_after: bar.stale_after.unwrap_or(crate::view::STALE_AFTER_DEFAULT),
        shells: prep.shells,
    };
    listed(prep, prep.view, o)
}

/// `view` prepared as the layout prepares it (the inbox unscoped, the kids,
/// pins and desk tabs split out): own it, so [`rows`] can borrow it.
pub fn prepare(view: &ViewModel) -> ViewModel {
    let un = layout::unscoped(view);
    layout::prepared(&un, false).into_owned()
}

pub fn run(tmux: Tmux, args: &[String]) -> ExitCode {
    let mut client: Option<String> = None;
    let mut json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--client" if i + 1 < args.len() => {
                client = Some(args[i + 1].clone());
                i += 2;
            }
            "--json" => {
                json = true;
                i += 1;
            }
            _ => {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            }
        }
    }
    let Some(client) = client.filter(|c| !c.is_empty()) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let mut core = Core::new(tmux.clone());
    core.git.branch_wait = std::time::Duration::ZERO;
    let Some(snap) = tmux.try_snapshot() else {
        // No server: nothing listed.
        return ExitCode::SUCCESS;
    };
    core.snapshot = snap;
    let bar = Bar::build(&core.snapshot, Some(&client));
    super::hide_homes(&mut core.snapshot);
    crate::stamps::apply_once(crate::stamps::store_for(&core.tmux).as_deref(), &mut core.snapshot, text::now(),
        &crate::pins::LiveProcs);
    let (mut view, _) = super::build_view(&mut core, Some(&client), None);
    super::fold::Store::new(super::fold::store_for(&core.tmux)).apply(&mut view);
    let prep = prepare(&view);
    let rs = rows(&prep, &bar);
    let mut out = std::io::stdout().lock();
    if json {
        let letter = |id: &str| {
            prep.agents()
                .chain(prep.spaces.iter().flat_map(|s| s.plain.iter()))
                .chain(&prep.pinned)
                .chain(&prep.desk)
                .chain(prep.needs.iter().flat_map(|n| std::iter::once(&n.agent).chain(&n.via)))
                .find(|a| a.window_id == id)
                .and_then(|a| a.letter)
                .map(|l| l.to_string())
        };
        let v = Value::Arr(
            rs.iter()
                .map(|r| obj![("window", r.window_id), ("session", r.session), ("band", r.kind.word()), ("letter", letter(r.window_id))])
                .collect(),
        );
        let _ = writeln!(out, "{}", v.to_json());
    } else {
        for r in &rs {
            let _ = writeln!(out, "{}", r.window_id);
        }
    }
    ExitCode::SUCCESS
}
