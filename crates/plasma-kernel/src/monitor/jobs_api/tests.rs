use std::fs::{self, File, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{
    check,
    jobs::{self, Job, Launchd},
};

fn script(path: &Path, content: &str) -> io::Result<()> {
    fs::write(path, format!("#!/bin/sh\n{content}\n"))?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
}

fn scheduler(tmp: &Path) -> io::Result<Launchd> {
    let ctl = tmp.join("launchctl");
    script(
        &ctl,
        "printf '%s\\n' \"$@\" >> \"$0.log\"; test ! -f \"$0.fail\"",
    )?;
    Ok(Launchd {
        agents: tmp.join("LaunchAgents"),
        ctl,
        domain: "gui/7777".into(),
    })
}

fn job(dir: &Path, program: &str, args: &[&str]) -> Job {
    Job {
        program: program.into(),
        args: args.iter().map(|s| (*s).into()).collect(),
        dir: dir.into(),
        path: Some(PathBuf::from("/usr/bin:/bin")),
    }
}

#[test]
fn installation_escapes_paths_and_keeps_command_out_of_plist() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let tmp = tmp.path();
    let agent = scheduler(tmp)?;
    let data = tmp.join("a&b/plasma");
    let root = data.join("monitors/sid");
    let exe = Path::new("/a/<plasma>");
    let check = job(tmp, "/bin/echo", &["$(touch injected)", "--help"]);
    agent.add(&data, "sid", "ok_1", 31, &check, exe)?;
    let plist = agent.agents.join("com.plasma.monitor.sid.ok_1.plist");
    let xml = fs::read_to_string(&plist)?;
    assert!(xml.contains("/a/&lt;plasma&gt;"));
    assert!(xml.contains("a&amp;b"));
    assert!(xml.contains("<integer>31</integer>"));
    assert!(!xml.contains("injected"));
    assert!(
        xml.contains("<string>_monitor-tick</string><string>sid</string><string>ok_1</string>")
    );
    agent.add(&data, "other-sid", "ok_1", 31, &check, exe)?;
    assert!(
        agent
            .agents
            .join("com.plasma.monitor.other-sid.ok_1.plist")
            .exists()
    );
    assert!(agent.add(&data, "sid", "ok_1", 2, &check, exe).is_err());
    assert_eq!(
        super::list(&data, "sid")?,
        [("ok_1".to_owned(), String::new())]
    );
    fs::write(tmp.join("launchctl.fail"), "")?;
    assert!(agent.remove(&data, "sid", "ok_1").is_err());
    assert!(plist.exists());
    assert!(agent.add(&data, "sid", "other", 1, &check, exe).is_err());
    assert!(!root.join("other").exists());
    assert!(
        !agent
            .agents
            .join("com.plasma.monitor.sid.other.plist")
            .exists()
    );
    fs::remove_file(tmp.join("launchctl.fail"))?;
    agent.remove(&data, "sid", "ok_1")?;
    assert!(!plist.exists());
    assert!(super::list(&data, "sid")?.is_empty());
    let log = fs::read_to_string(tmp.join("launchctl.log"))?;
    assert!(log.contains(&format!("bootstrap\ngui/7777\n{}\n", plist.display())));
    assert!(log.contains("bootout\ngui/7777/com.plasma.monitor.sid.ok_1\n"));
    Ok(())
}

#[tokio::test]
async fn session_delete_boots_out_only_owned_jobs_and_retries_after_failure()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::{Config, Kernel, NewSession};

    let tmp = tempfile::tempdir()?;
    let data = tmp.path().join("data");
    let k = Kernel::open(&data, Config::new(Vec::new(), tmp.path().join("creds")))?;
    let sid = k
        .create(NewSession {
            directory: tmp.path().display().to_string(),
            ..Default::default()
        })
        .await?;
    let agent = scheduler(tmp.path())?;
    let check = job(tmp.path(), "/bin/echo", &[]);
    for (owner, name) in [(sid.as_str(), "a"), (sid.as_str(), "b"), ("other", "a")] {
        agent.add(&data, owner, name, 5, &check, Path::new("/plasma"))?;
    }
    let delete = || {
        let ctl = agent.ctl.clone();
        let agents = agent.agents.clone();
        let domain = agent.domain.clone();
        k.delete_with(&sid, move |data, owner| {
            jobs::remove_session_with(data, owner, || {
                Ok(Launchd {
                    ctl,
                    agents,
                    domain,
                })
            })
        })
    };
    k.admit(
        &sid,
        crate::Job {
            request_id: Some("parked".into()),
            synthetic: Some(crate::Synthetic {
                description: None,
                metadata: Some(serde_json::json!({"type":"monitor"})),
            }),
            ..Default::default()
        },
    )?;
    fs::write(tmp.path().join("launchctl.fail"), "")?;
    assert!(delete().await.is_err());
    assert!(k.session(&sid).is_ok());
    assert_eq!(
        k.runs()[&sid]
            .queue
            .front()
            .and_then(|j| j.request_id.as_deref()),
        Some("parked")
    );
    assert_eq!(super::list(&data, &sid)?.len(), 2);
    fs::remove_file(tmp.path().join("launchctl.fail"))?;
    delete().await?;
    assert!(k.session(&sid).is_err());
    let log = fs::read_to_string(tmp.path().join("launchctl.log"))?;
    for name in ["a", "b"] {
        let label = format!("com.plasma.monitor.{sid}.{name}");
        assert!(log.contains(&format!("bootout\ngui/7777/{label}\n")));
        assert!(!agent.agents.join(format!("{label}.plist")).exists());
    }
    assert!(!data.join("monitors").join(&sid).exists());
    assert!(!log.contains("bootout\ngui/7777/com.plasma.monitor.other.a\n"));
    assert!(
        agent
            .agents
            .join("com.plasma.monitor.other.a.plist")
            .exists()
    );
    assert_eq!(super::list(&data, "other")?.len(), 1);
    assert!(jobs::registration_guard(&data, &sid).is_err());
    k.shutdown().await;
    Ok(())
}

#[test]
fn names_do_not_allow_paths_or_option_injection() {
    for name in [
        "",
        ".",
        "../a",
        "-x",
        "a/b",
        "a\\b",
        "a\n",
        "a;",
        &"a".repeat(65),
    ] {
        assert!(super::list(Path::new("/tmp/unused"), name).is_err());
        assert!(jobs::validate("monitor name", name).is_err());
    }
    assert!(jobs::validate("monitor name", "1-A_b").is_ok());
    assert!(jobs::validate("monitor name", &"a".repeat(64)).is_ok());
}

#[tokio::test]
async fn stop_boots_out_a_running_check_before_it_finishes() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let tmp = tmp.path();
    let data = tmp.join("plasma");
    let agent = scheduler(tmp)?;
    let check = job(tmp, "/bin/sh", &["wait.sh"]);
    agent.add(&data, "sid", "x", 1, &check, Path::new("/plasma"))?;
    let dir = data.join("monitors/sid/x");
    let started = tmp.join("started");
    let release = tmp.join("release");
    fs::write(
        tmp.join("wait.sh"),
        format!(
            "/usr/bin/touch '{}'; while test ! -e '{}'; do /bin/sleep 0.01; done; echo late",
            started.display(),
            release.display()
        ),
    )?;

    let ticking_dir = dir.clone();
    let ticking =
        tokio::spawn(async move { check::tick(&ticking_dir, Duration::from_secs(30)).await });
    tokio::time::timeout(Duration::from_secs(5), async {
        while !started.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|e| io::Error::other(e.to_string()))?;

    let stopping = {
        let agent = Launchd {
            agents: agent.agents.clone(),
            ctl: agent.ctl.clone(),
            domain: agent.domain.clone(),
        };
        let data = data.to_path_buf();
        tokio::task::spawn_blocking(move || agent.remove(&data, "sid", "x"))
    };
    let log = tmp.join("launchctl.log");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !fs::read_to_string(&log)
            .is_ok_and(|log| log.contains("bootout\ngui/7777/com.plasma.monitor.sid.x\n"))
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .map_err(|e| io::Error::other(format!("stop did not boot out the running check: {e}")))?;
    assert!(!stopping.is_finished());

    fs::write(release, "")?;
    ticking.await.map_err(io::Error::other)??;
    stopping.await.map_err(io::Error::other)??;
    assert!(!dir.exists());
    assert!(!dir.join("status.json").exists());
    assert!(!dir.join("pending.json").exists());
    Ok(())
}

#[tokio::test]
async fn ticks_coalesce_changed_nonempty_details_and_ack_only_matching_ids() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let tmp = tmp.path();
    let agent = scheduler(tmp)?;
    let data = tmp.join("plasma");
    let root = data.join("monitors/sid");
    let check = job(tmp, "/bin/cat", &["result"]);
    agent.add(&data, "sid", "A", 1, &check, Path::new("/plasma"))?;
    let dir = root.join("A");
    let notice = || -> io::Result<super::jobs::Pending> {
        Ok(serde_json::from_reader(File::open(
            dir.join("pending.json"),
        )?)?)
    };
    let tick = || super::tick(&data, "sid", "A");
    let result = tmp.join("result");
    fs::write(&result, "\x1b[31mhello\x1b[0m\n\u{202e}$(echo 'hi')")?;
    let lock = File::open(dir.join("job.json"))?;
    lock.lock()?;
    tick().await?;
    assert!(jobs::status(&dir)?.detail.is_empty());
    assert!(!dir.join("pending.json").exists());
    lock.unlock()?;
    tick().await?;
    let first = notice()?;
    assert!(!first.id.is_empty());
    assert_eq!(first.detail, "hello $(echo 'hi')");
    assert_eq!(jobs::status(&dir)?.detail, first.detail);
    tick().await?;
    assert_eq!(notice()?.id, first.id);
    fs::write(&result, "done")?;
    tick().await?;
    let next = notice()?;
    assert_eq!(next.detail, "done");
    assert_ne!(first.id, next.id);
    super::ack(&dir, &first.id)?;
    assert_eq!(notice()?.id, next.id);
    fs::write(&result, "")?;
    tick().await?;
    assert!(jobs::status(&dir)?.detail.is_empty());
    assert_eq!(notice()?.id, next.id);
    super::ack(&dir, &next.id)?;
    super::ack(&dir, &next.id)?;
    assert!(!dir.join("pending.json").exists());
    Ok(())
}

#[tokio::test]
async fn checks_bound_output_and_time_and_report_failure() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let tmp = tmp.path();
    let data = tmp.join("plasma");
    let root = data.join("monitors/sid");
    let agent = scheduler(tmp)?;
    let dir = root.join("x");
    let check = job(tmp, "/bin/sh", &["test.sh"]);
    agent.add(&data, "sid", "x", 1, &check, Path::new("/plasma"))?;
    let run = |limit| check::tick(&dir, limit);
    let script = tmp.join("test.sh");
    fs::write(&script, "/usr/bin/printf '%099999d' 1 >&2; exit 17")?;
    run(Duration::from_secs(5)).await?;
    let detail = jobs::status(&dir)?.detail;
    assert!(detail.starts_with("exit 17: "));
    assert_eq!(detail.len(), 160);
    fs::write(&script, "/bin/sleep 30 & echo $! > pid; wait")?;
    run(Duration::from_secs(1)).await?;
    assert_eq!(jobs::status(&dir)?.detail, "timed out after 1s");
    let pid = fs::read_to_string(tmp.join("pid"))?;
    let alive = std::process::Command::new("/bin/kill")
        .args(["-0", pid.trim()])
        .output()?;
    assert!(!alive.status.success());
    Ok(())
}

#[tokio::test]
async fn successful_check_terminates_helpers_with_redirected_or_inherited_stdio() -> io::Result<()>
{
    use rustix::fs::{Mode, OFlags, open};
    use std::io::Read;

    let tmp = tempfile::tempdir()?;
    let fifo = tmp.path().join("helper-output");
    assert!(
        std::process::Command::new("/usr/bin/mkfifo")
            .arg(&fifo)
            .status()?
            .success()
    );
    let mut reader = fs::File::from(open(
        &fifo,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?);
    let data = tmp.path().join("plasma");
    let check = job(tmp.path(), "/bin/sh", &["test.sh"]);
    scheduler(tmp.path())?.add(&data, "sid", "x", 1, &check, Path::new("/plasma"))?;
    let dir = data.join("monitors/sid/x");
    for redirects in [">/dev/null 2>&1", ""] {
        fs::write(
            tmp.path().join("test.sh"),
            format!("exec 3>helper-output; printf x >&3; /bin/sleep 30 {redirects} & echo healthy"),
        )?;
        check::tick(&dir, Duration::from_secs(5)).await?;
        assert_eq!(jobs::status(&dir)?.detail, "healthy");
        let mut byte = [0];
        reader.read_exact(&mut byte)?;
        assert_eq!(byte, *b"x");
        let n = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                match reader.read(&mut byte) {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        tokio::time::sleep(Duration::from_millis(10)).await
                    }
                    result => return result,
                }
            }
        })
        .await??;
        assert_eq!(n, 0);
    }
    Ok(())
}
