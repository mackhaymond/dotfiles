//! agent-state: the one agent-status service. Every agent window's Record
//! (contract section 2) and its verdicts (section 3), the derived tmux
//! options and snapshot file it publishes (sections 5, 6), and the
//! `agent-status` CLI (section 4, src/main.rs).
//!
//! Data flow (step 1):
//! `tmux::Tmux::snapshot` (the ONE tmux call) -> `input::rows` (WindowRow)
//! + `harness::HarnessCache` (HarnessRec) + `files::read` (PauseFiles)
//! -> `verdict::derive` (which calls `record::build`, `family::Graph`,
//! `record::apply_kids`) -> `Vec<Record>` with `v` filled
//! -> `publish` (options diff, snapshot.json, notice) / `main` (CLI output).

pub mod json;
pub mod tmux;
pub mod input;
pub mod harness;
pub mod files;
pub mod record;
pub mod verdict;
pub mod watch;
pub mod family;
pub mod publish;
pub mod notice;
pub mod clock;
