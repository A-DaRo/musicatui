//! musicatui as a library: one core behind the terminal frontend.
//!
//! The modules stay private; the public API is exactly the entry points the
//! bin shim in `src/bin/` needs, nothing else.

mod cli;
mod core;
mod infra;
mod runtime;
#[cfg(feature = "tui")]
mod tui;

pub use runtime::run_cli;
