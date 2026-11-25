//! The foreground TUI: transcript rendering, terminal lifecycle and the
//! runtime that joins the local protocol client to the pure core reducer.

pub mod agents;
mod cards;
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

/// Run the TUI on the caller's terminal until quit or an error.
pub async fn run(
    client: plasma_protocol::Client,
    mut events: plasma_protocol::EventClient,
    args: wiring::LaunchArgs,
) -> Result<(), String> {
    runtime::Runtime::start(client, &mut events, args)
        .await?
        .run(events)
        .await
}
