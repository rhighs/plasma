//! Entry point for the Rust client.
//!
//! `plasma` spawns this binary, writes one JSON handshake on stdin and
//! closes it. The client owns the terminal from that point until it restores it
//! on quit, panic or signal.

fn main() {
    let code = match execute() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("plasma-tui: {error}");
            1
        }
    };
    std::process::exit(code);
}

fn execute() -> Result<(), String> {
    if let Some(argument) = std::env::args().nth(1) {
        match argument.as_str() {
            // The CLI probes this before it writes the handshake, so it must
            // answer without a terminal, a server or stdin.
            "--version" | "-V" => {
                println!("{}", plasma_tui::wiring::version_line());
                return Ok(());
            }
            "--help" | "-h" => {
                println!(
                    "plasma-tui {}\n\nLaunched by `plasma`; it reads the server handshake on stdin.\n  --version  print the client version\n  --help     print this message",
                    plasma_tui::wiring::CLIENT_VERSION
                );
                return Ok(());
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| format!("could not start the async runtime: {error}"))?;
    runtime.block_on(async {
        let client = plasma_tui::runtime::Runtime::start().await?;
        client.run().await
    })
}
