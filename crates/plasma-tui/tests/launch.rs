//! The launch directory from the handshake scopes requests made before the
//! first location read, so a client attached to another directory's server
//! still works where it was started. Its own binary: the directory is
//! process-wide.

use plasma_tui::wiring::{Handshake, connect, execute};
use plasma_tui_core::{Effect, Msg};
use serde_json::json;
use std::error::Error;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

#[tokio::test]
async fn the_first_location_read_asks_for_the_launch_directory() -> Result<(), Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    let served = std::thread::spawn(move || -> std::io::Result<String> {
        let (stream, _) = listener.accept()?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let mut header = String::from("x");
        while !header.trim().is_empty() {
            header.clear();
            reader.read_line(&mut header)?;
        }
        let body = json!({
            "directory": "/work/launch",
            "project": { "id": "prj_1", "directory": "/work/launch", "canonical": "/work/launch" }
        })
        .to_string();
        let mut stream = stream;
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )?;
        Ok(line)
    });
    let handshake: Handshake = serde_json::from_value(json!({
        "version": 1,
        "endpoint": { "url": url },
        "args": { "directory": "/work/launch" }
    }))?;
    let session = connect(&handshake)?;
    let msg = execute(&session.client, None, Effect::FetchLocation).await;
    assert!(matches!(msg, Msg::LocationLoaded(_)), "{msg:?}");
    let line = served.join().map_err(|_| "the server panicked")??;
    assert!(
        line.contains("location[directory]=%2Fwork%2Flaunch")
            || line.contains("location%5Bdirectory%5D=%2Fwork%2Flaunch"),
        "{line}"
    );
    Ok(())
}
