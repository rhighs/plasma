use std::process::Command;

fn start_error(error: std::io::Error) -> String {
    if error.kind() == std::io::ErrorKind::NotFound {
        "cannot start external `bfm`: executable not found in PATH; install the BFM CLI separately and ensure `bfm` is in PATH (Plasma's BFM MCP connection does not provide this command)".to_owned()
    } else {
        format!(
            "cannot start external `bfm` from PATH: {error}; check the BFM CLI installation and executable permissions"
        )
    }
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let mut command = Command::new("bfm");
    command.args(args);
    if args.first().is_some_and(|arg| arg == "status") {
        eprintln!(
            "plasma: delegating status to external `bfm` from PATH, using its own configuration"
        );
        eprintln!(
            "plasma: a missing local daemon record does not establish BFM service or MCP health; check the backend's service status and `plasma mcp test bfm` separately"
        );
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(start_error(command.exec()))
    }
    #[cfg(not(unix))]
    {
        let status = command.status().map_err(start_error)?;
        Ok(status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(1))
    }
}
