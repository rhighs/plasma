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
    drop(lock);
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
