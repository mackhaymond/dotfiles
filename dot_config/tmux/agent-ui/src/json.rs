//! A small JSON value with a writer and a parser, without serde: agent-state's
//! ([`agent_state::json`], its tests there), re-used here so the two crates
//! keep one copy (it was a verbatim duplicate). `obj!` is re-exported at the
//! crate root (`crate::obj`).

pub use agent_state::json::*;
