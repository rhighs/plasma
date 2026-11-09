//! The `plasma` process around its server: attaching a second client,
//! keeping the server for it, and cleaning the registration on signals.
//! A shell script stands in for `plasma-tui`: it records the handshake and
//! exits when its quit file appears.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

const FAKE_TUI: &str = "#!/bin/sh\nIFS= read -r line\nprintf '%s\\n' \"$line\" > \"$TUI_OUT.tmp\"\nmv \"$TUI_OUT.tmp\" \"$TUI_OUT\"\nwhile [ ! -e \"$TUI_QUIT\" ] && [ -d \"${TUI_QUIT%/*}\" ]; do sleep 0.05; done\n";

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    tui: PathBuf,
}

/// Killed on drop, so a failing test leaves no server behind. `Child`
/// knows when it was reaped, so this never signals a reused pid.
struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Env {
    fn new() -> R<Self> {
        let tmp = tempfile::tempdir()?;
        let root = std::fs::canonicalize(tmp.path())?;
        let tui = root.join("fake-tui");
        std::fs::write(&tui, FAKE_TUI)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tui, std::fs::Permissions::from_mode(0o755))?;
        }
        Ok(Self {
            _tmp: tmp,
            root,
            tui,
        })
    }

    fn registration(&self) -> PathBuf {
        self.root.join("home/.local/share/plasma/server.json")
    }

    fn plasma(&self, cwd: &Path, name: &str, args: &[&str]) -> R<Proc> {
        std::fs::create_dir_all(cwd)?;
        let child = Command::new(env!("CARGO_BIN_EXE_plasma"))
            .args(args)
            .current_dir(cwd)
            .env("HOME", self.root.join("home"))
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_DATA_HOME")
            .env_remove("PLASMA_MODEL")
            .env("PLASMA_TUI_BIN", &self.tui)
            .env("TUI_OUT", self.root.join(format!("{name}.handshake")))
            .env("TUI_QUIT", self.root.join(format!("{name}.quit")))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        Ok(Proc(child))
    }

    fn handshake(&self, name: &str) -> R<Value> {
        let p = self.root.join(format!("{name}.handshake"));
        until(|| p.exists())?;
        Ok(serde_json::from_str(&std::fs::read_to_string(p)?)?)
    }

    fn quit(&self, name: &str) -> R {
        Ok(std::fs::write(self.root.join(format!("{name}.quit")), "")?)
    }
}

fn until(mut f: impl FnMut() -> bool) -> R {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        if Instant::now() > end {
            return Err("timed out".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

fn exited(p: &mut Proc) -> bool {
    matches!(p.0.try_wait(), Ok(Some(_)))
}

fn connect(url: &str) -> R<TcpStream> {
    let addr = url.trim_start_matches("http://").trim_end_matches('/');
    Ok(TcpStream::connect(addr)?)
}

fn request(url: &str, password: &str, path: &str) -> R<TcpStream> {
    let mut s = connect(url)?;
    write!(
        s,
        "GET {path} HTTP/1.1\r\nhost: x\r\nauthorization: {}\r\n\r\n",
        plasma_protocol::basic_authorization("plasma", password)
    )?;
    Ok(s)
}

fn info_status(url: &str, password: &str) -> R<String> {
    let s = request(url, password, "/api/info")?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line)?;
    Ok(line)
}

#[test]
fn clients_refuse_a_server_with_a_different_yolo_mode() -> R {
    for first_yolo in [false, true] {
        let env = Env::new()?;
        let cwd = env.root.join("project");
        let first_args = if first_yolo { vec!["--yolo"] } else { vec![] };
        let second_args = if first_yolo { vec![] } else { vec!["--yolo"] };
        let _first = env.plasma(&cwd, "first", &first_args)?;
        env.handshake("first")?;
        let mut second = env.plasma(&cwd, "second", &second_args)?;
        until(|| exited(&mut second))?;
        let mut stderr = String::new();
        second
            .0
            .stderr
            .take()
            .ok_or("no stderr")?
            .read_to_string(&mut stderr)?;
        assert!(stderr.contains("YOLO mode differs"), "{stderr}");
        assert!(!env.root.join("second.handshake").exists());
    }
    Ok(())
}

#[test]
fn a_second_plasma_works_in_its_own_directory_and_keeps_the_first_server_up() -> R {
    let env = Env::new()?;
    let (one, two) = (env.root.join("one"), env.root.join("two"));
    let mut first = env.plasma(&one, "first", &[])?;
    let h1 = env.handshake("first")?;
    assert_eq!(h1["args"]["directory"], one.to_string_lossy().as_ref());
    let mut second = env.plasma(&two, "second", &[])?;
    let h2 = env.handshake("second")?;
    assert_eq!(h2["endpoint"]["url"], h1["endpoint"]["url"]);
    assert_eq!(h2["args"]["directory"], two.to_string_lossy().as_ref());

    let url = h1["endpoint"]["url"].as_str().ok_or("no url")?;
    let password = h1["endpoint"]["auth"]["password"]
        .as_str()
        .ok_or("no password")?;
    let mut stream = request(url, password, "/api/event")?;
    let mut buf = [0u8; 4096];
    let mut seen = String::new();
    while !seen.contains("server.connected") {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            return Err("the event stream closed".into());
        }
        seen.push_str(&String::from_utf8_lossy(&buf[..n]));
    }

    env.quit("first")?;
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        !exited(&mut first),
        "the first plasma stopped the server under an attached client"
    );
    assert!(info_status(url, password)?.contains(" 200 "));

    drop(stream);
    until(|| exited(&mut first))?;
    assert!(!env.registration().exists());
    env.quit("second")?;
    until(|| exited(&mut second))?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn sigterm_stops_serve_and_removes_the_registration() -> R {
    let env = Env::new()?;
    let mut serve = env.plasma(&env.root.join("w"), "serve", &["serve"])?;
    until(|| env.registration().exists())?;
    let reg: Value = serde_json::from_str(&std::fs::read_to_string(env.registration())?)?;
    let url = reg["url"].as_str().ok_or("no url")?;
    let password = reg["password"].as_str().ok_or("no password")?;
    until(|| info_status(url, password).is_ok_and(|l| l.contains(" 200 ")))?;
    Command::new("kill")
        .arg("-TERM")
        .arg(serve.0.id().to_string())
        .status()?;
    until(|| exited(&mut serve))?;
    assert!(!env.registration().exists());
    Ok(())
}

#[test]
fn a_registration_that_does_not_answer_is_not_handed_to_the_tui() -> R {
    let env = Env::new()?;
    let serve = env.plasma(&env.root.join("w"), "serve", &["serve"])?;
    until(|| env.registration().exists())?;
    let mut reg: Value = serde_json::from_str(&std::fs::read_to_string(env.registration())?)?;
    reg["password"] = "stale".into();
    std::fs::write(env.registration(), reg.to_string())?;
    env.quit("client")?;
    let started = Instant::now();
    let mut client = env.plasma(&env.root.join("w"), "client", &[])?;
    let status = client.0.wait()?;
    let mut err = String::new();
    if let Some(e) = client.0.stderr.as_mut() {
        e.read_to_string(&mut err)?;
    }
    assert!(!status.success());
    assert!(err.contains("did not answer"), "{err}");
    assert!(
        started.elapsed() >= Duration::from_secs(4),
        "no retry: {err}"
    );
    assert!(!env.root.join("client.handshake").exists());
    drop(serve);
    Ok(())
}
