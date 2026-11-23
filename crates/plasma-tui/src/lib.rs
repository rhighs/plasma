//! The Rust client: inline transcript rendering, terminal lifecycle and the
//! runtime that joins the protocol client to the pure core reducer.
//!
//! The binary entry point lives in `main.rs`; every module here is also a
//! library so the rendering rules can be tested without a terminal.

pub mod agents;
mod cards;
pub mod cascade;
pub mod composer;
pub mod config;
pub mod diagram;
pub mod diff;
mod drafts;
pub mod export;
pub mod highlight;
pub mod home;
#[cfg(unix)]
mod incident;
mod internals;
pub mod keys;
pub mod layout;
pub mod link;
pub mod logging;
pub mod markdown;
pub mod overlays;
pub mod runtime;
pub mod sanitise;
pub mod select;
pub mod state;
mod system_stats;
pub mod terminal;
pub mod theme;
pub mod transcript;
pub mod wiring;
pub mod workflow;
