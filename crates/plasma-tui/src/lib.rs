pub mod agents;
mod cards;
pub mod composer;
pub mod config;
pub mod diff;
pub mod highlight;
pub mod home;
mod internals;
pub mod keys;
pub mod layout;
pub mod link;
pub mod logging;
pub mod markdown;
mod monitors;
pub mod orb;
pub mod overlays;
pub mod runtime;
pub mod sanitise;
pub mod screen;
pub mod shell_view;
pub mod state;
pub mod system_stats;
pub mod terminal;
pub mod theme;
pub mod todo;
pub mod transcript;
pub mod wiring;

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
