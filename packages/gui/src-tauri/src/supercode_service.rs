//! Discover the Supercode server the way every other client does: read the
//! channel's service-registration file written by `supercode serve`.
//!
//! The desktop client never starts a server. An explicit URL/password in the
//! UI wins; this command is the fallback the harness uses, and it returns
//! `None` when no live registration exists so the caller shows a connect
//! affordance instead of fabricating an endpoint.

use serde::{Deserialize, Serialize};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::dirs_home;

/// A live Supercode server this client can talk to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SupercodeService {
    pub url: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
struct Registration {
    url: String,
    password: String,
}

/// Source-run servers win over the installed service, matching the CLI's
/// development discovery order.
const CHANNELS: [&str; 2] = ["local", "stable"];
const PROBE_TIMEOUT: Duration = Duration::from_millis(400);

#[tauri::command]
pub async fn supercode_service_endpoint() -> Result<Option<SupercodeService>, String> {
    for channel in CHANNELS {
        let Some(path) = registration_path(channel) else {
            continue;
        };
        let Some(registration) = read_registration(&path) else {
            continue;
        };
        if !is_alive(&registration.url) {
            continue;
        }
        return Ok(Some(SupercodeService {
            url: registration.url,
            password: registration.password,
        }));
    }
    Ok(None)
}

fn registration_path(channel: &str) -> Option<PathBuf> {
    let home = dirs_home()?;
    Some(
        PathBuf::from(home)
            .join(".local/state/supercode")
            .join(format!("service-{channel}.json")),
    )
}

fn read_registration(path: &Path) -> Option<Registration> {
    let text = std::fs::read_to_string(path).ok()?;
    parse_registration(&text)
}

fn parse_registration(text: &str) -> Option<Registration> {
    let registration: Registration = serde_json::from_str(text).ok()?;
    if registration.url.is_empty() || registration.password.is_empty() {
        return None;
    }
    Some(registration)
}

/// A cheap TCP probe: a stale registration must not win over a live one.
fn is_alive(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let Some(port) = parsed.port_or_known_default() else {
        return false;
    };
    let Ok(addresses) = (host, port).to_socket_addrs() else {
        return false;
    };
    addresses
        .into_iter()
        .any(|address| TcpStream::connect_timeout(&address, PROBE_TIMEOUT).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_service_registration() {
        let parsed = parse_registration(
            r#"{"id":"x","version":"local","url":"http://127.0.0.1:49377","pid":61107,"password":"secret"}"#,
        )
        .expect("registration parses");
        assert_eq!(parsed.url, "http://127.0.0.1:49377");
        assert_eq!(parsed.password, "secret");
    }

    #[test]
    fn rejects_registrations_that_cannot_authenticate() {
        assert!(parse_registration(r#"{"url":"http://127.0.0.1:1","password":""}"#).is_none());
        assert!(parse_registration("not json").is_none());
    }

    #[test]
    fn probes_only_listening_ports() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind a port");
        let port = listener.local_addr().expect("local address").port();
        assert!(is_alive(&format!("http://127.0.0.1:{port}")));
        drop(listener);
        assert!(!is_alive("http://127.0.0.1:1"));
        assert!(!is_alive("not a url"));
    }

    #[test]
    fn registration_files_are_per_channel() {
        if dirs_home().is_none() {
            return;
        }
        let path = registration_path("local").expect("a home directory");
        assert!(path.ends_with(".local/state/supercode/service-local.json"));
    }
}
