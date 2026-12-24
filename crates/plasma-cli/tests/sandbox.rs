#![cfg(unix)]

mod common;

use std::error::Error;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::Path;
use std::process::Output;
use std::sync::{Arc, Mutex};

use common::TestEnv;
use plasma_tools::docker::Runner;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

type R<T = ()> = Result<T, Box<dyn Error>>;

const ID: &str = "00000000-0000-4000-8000-000000000001";
const CONTEXT: &str = "plasma-test";
const DAEMON: &str = "recorded-daemon";

struct Docker {
    env: TestEnv,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Docker {
    fn start(daemon: &'static str, container: Option<Value>) -> R<Option<Self>> {
        let runner = Runner {
            context: CONTEXT.into(),
            daemon: DAEMON.into(),
            image: "test".into(),
            image_id: format!("sha256:{}", "a".repeat(64)),
            container: "b".repeat(64),
            network: "default".into(),
        };
        if !Path::new(runner.cmd().get_program()).is_file() {
            eprintln!("skipped: the Docker CLI is not installed");
            return Ok(None);
        }
        let env = TestEnv::new()?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let name: String = Sha256::digest(CONTEXT)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let meta = env.home().join(".docker/contexts/meta").join(name);
        fs::create_dir_all(&meta)?;
        fs::write(
            meta.join("meta.json"),
            json!({
                "Name": CONTEXT,
                "Metadata": {},
                "Endpoints": {"docker": {
                    "Host": format!("tcp://{}", listener.local_addr()?),
                    "SkipTLSVerify": false
                }}
            })
            .to_string(),
        )?;
        let dir = env.home().join("data/plasma/sandboxes").join(ID);
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(dir.join("record.json"))?
            .write_all(
                json!({
                    "version": 1, "id": ID, "phase": "ready", "root": null,
                    "settings_dir": null, "mcp": "disabled", "device": 0, "inode": 0,
                    "context": CONTEXT, "runner": runner
                })
                .to_string()
                .as_bytes(),
            )?;
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let _ = answer(conn, daemon, container.as_ref(), &log);
            }
        });
        Ok(Some(Self { env, requests }))
    }

    fn plasma(&self, args: &[&str]) -> R<Output> {
        Ok(self.env.cmd().arg("sandbox").args(args).output()?)
    }

    fn listed(&self) -> R<bool> {
        let out = self.plasma(&["list"])?;
        assert!(out.status.success(), "{out:?}");
        Ok(String::from_utf8(out.stdout)?.contains(ID))
    }

    fn requested(&self, part: &str) -> R<bool> {
        let log = self.requests.lock().map_err(|e| e.to_string())?;
        Ok(log.iter().any(|line| line.contains(part)))
    }
}

fn answer(
    mut conn: TcpStream,
    daemon: &str,
    container: Option<&Value>,
    log: &Mutex<Vec<String>>,
) -> R {
    let mut head = BufReader::new(conn.try_clone()?).lines();
    let line = head.next().ok_or("empty request")??;
    while head.next().transpose()?.is_some_and(|l| !l.is_empty()) {}
    log.lock().map_err(|e| e.to_string())?.push(line.clone());
    let path = line.split([' ', '?']).nth(1).unwrap_or_default();
    let (status, body) = if path.ends_with("/_ping") {
        ("200 OK", String::new())
    } else if path.ends_with("/info") {
        (
            "200 OK",
            json!({"ID": daemon, "NCPU": 4, "MemTotal": 8_u64 << 30}).to_string(),
        )
    } else if path.ends_with("/containers/json") {
        let found: Vec<_> = container.iter().map(|c| json!({"Id": c["Id"]})).collect();
        ("200 OK", json!(found).to_string())
    } else if let Some(c) = container.filter(|_| line.starts_with("GET ")) {
        ("200 OK", c.to_string())
    } else {
        ("404 Not Found", json!({"message": "not found"}).to_string())
    };
    write!(
        conn,
        "HTTP/1.1 {status}\r\nApi-Version: 1.44\r\nOSType: linux\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    Ok(())
}

#[test]
fn discard_clears_a_record_whose_container_is_gone() -> R {
    let Some(docker) = Docker::start(DAEMON, None)? else {
        return Ok(());
    };
    assert!(docker.listed()?);
    let out = docker.plasma(&["discard", ID, "--yes"])?;
    assert!(out.status.success(), "{out:?}");
    assert!(!docker.listed()?);
    Ok(())
}

#[test]
fn discard_on_a_different_daemon_only_forgets_the_record_once_confirmed() -> R {
    let Some(docker) = Docker::start("other-daemon", None)? else {
        return Ok(());
    };
    let out = docker.plasma(&["discard", ID])?;
    assert!(!out.status.success(), "{out:?}");
    assert!(docker.listed()?);
    let out = docker.plasma(&["discard", ID, "--yes"])?;
    assert!(out.status.success(), "{out:?}");
    assert!(
        String::from_utf8(out.stdout)?
            .contains("Container bbbbbbbbbbbb on the original daemon was not removed.")
    );
    assert!(!docker.listed()?);
    assert!(!docker.requested("/containers/")?);
    Ok(())
}

#[test]
fn discard_refuses_a_container_with_foreign_labels() -> R {
    let foreign = json!({
        "Id": "b".repeat(64),
        "Image": format!("sha256:{}", "a".repeat(64)),
        "Config": {"Labels": {"dev.plasma.sandbox.id": "someone-else"}}
    });
    let Some(docker) = Docker::start(DAEMON, Some(foreign))? else {
        return Ok(());
    };
    let out = docker.plasma(&["discard", ID, "--yes"])?;
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8(out.stderr)?.contains("ownership labels do not match"),);
    assert!(docker.listed()?);
    assert!(docker.requested("/containers/bbbb")?);
    assert!(!docker.requested("DELETE ")?);
    Ok(())
}
