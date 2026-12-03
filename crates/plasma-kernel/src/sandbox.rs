use std::io;
use std::path::{Path, PathBuf};

use plasma_tools::docker::Runner;

use crate::{Config, Error, Kernel, Result};

const MARKER: &str = "sandbox-runner.json";

pub(crate) struct Sandbox {
    pub runner: Runner,
    pub staging: PathBuf,
}

pub(crate) fn require_host_store(dir: &Path) -> io::Result<()> {
    match dir.join(MARKER).symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::other("sandbox store requires its Docker runner")),
    }
}

#[cfg(unix)]
fn bind(store: &Path, runner: &Runner) -> io::Result<PathBuf> {
    use std::fs::{self, DirBuilder, OpenOptions};
    use std::io::{Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

    let private = |p: &Path| -> io::Result<()> {
        let m = p.symlink_metadata()?;
        if m.is_dir() && m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0 {
            Ok(())
        } else {
            Err(io::Error::other(
                "sandbox store requires a private owned directory",
            ))
        }
    };
    if !store.is_absolute() || store.file_name().is_none() {
        return Err(io::Error::other(
            "sandbox store requires an absolute directory",
        ));
    }
    private(
        store
            .parent()
            .ok_or_else(|| io::Error::other("missing sandbox parent"))?,
    )?;
    let marker = store.join(MARKER);
    let identity = serde_json::to_vec(runner)?;
    let stage = store.join("staging");
    let make = |p: &Path| DirBuilder::new().mode(0o700).create(p);
    match make(store) {
        Ok(()) => {
            make(&stage)?;
            let mut f = OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(marker)?;
            f.write_all(&identity)?;
            f.sync_all()?;
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            private(store)?;
            let meta = marker.symlink_metadata().map_err(|e| {
                io::Error::new(
                    e.kind(),
                    format!("cannot verify sandbox store identity: {e}"),
                )
            })?;
            if !meta.is_file() || meta.len() != identity.len() as u64 {
                return Err(io::Error::other("sandbox store identity mismatch"));
            }
            let mut actual = Vec::new();
            fs::File::open(marker)?
                .take(identity.len() as u64 + 1)
                .read_to_end(&mut actual)?;
            if actual != identity {
                return Err(io::Error::other(
                    "sandbox store belongs to a different runner",
                ));
            }
            private(&stage)?;
            if stage.read_dir()?.next().is_some() {
                return Err(io::Error::other("sandbox staging directory is not empty"));
            }
        }
        Err(e) => return Err(e),
    }
    stage.canonicalize()
}

#[cfg(not(unix))]
fn bind(_: &Path, _: &Runner) -> io::Result<PathBuf> {
    Err(io::Error::other(
        "private sandbox stores require Unix permissions",
    ))
}

impl Kernel {
    pub fn open_sandbox(store: &Path, cfg: Config, runner: Runner) -> Result<Self> {
        if !runner.running().map_err(Error::Unavailable)? {
            return Err(Error::Unavailable("Docker sandbox is stopped".into()));
        }
        Self::open_validated_sandbox(store, cfg, runner)
    }

    fn open_validated_sandbox(store: &Path, mut cfg: Config, runner: Runner) -> Result<Self> {
        let staging = bind(store, &runner).map_err(|e| Error::Invalid(e.to_string()))?;
        cfg.mcp.clear();
        cfg.mcp_off.clear();
        cfg.mcp_lazy = true;
        cfg.skills = crate::skills::Settings {
            enabled: false,
            model: false,
        };
        cfg.recover = false;
        cfg.discover = false;
        cfg.system = None;
        Self::open_inner(store, cfg, Some(Sandbox { runner, staging }))
    }

    pub fn sandbox_directory(&self) -> Option<&Path> {
        self.inner.sandbox.as_ref().map(|s| s.staging.as_path())
    }

    pub fn sandbox_data_directory(&self) -> Option<&Path> {
        self.inner
            .sandbox
            .as_ref()
            .map(|_| self.inner.dir.as_path())
    }

    pub(crate) fn require_host(&self, feature: &str) -> Result<()> {
        if self.inner.sandbox.is_some() {
            Err(Error::Unavailable(format!(
                "{feature} disabled in Docker sandbox"
            )))
        } else {
            Ok(())
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::{NewSession, mcpcfg, monitor};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    fn runner(container: &str) -> Runner {
        Runner {
            context: "unit-test".into(),
            daemon: "fixture".into(),
            image: "test:latest".into(),
            image_id: "fixture".into(),
            container: container.into(),
            network: "none".into(),
        }
    }

    fn private_parent() -> std::io::Result<tempfile::TempDir> {
        let d = tempfile::tempdir()?;
        fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700))?;
        Ok(d)
    }

    fn config() -> Config {
        let mut cfg = Config::new(vec![], PathBuf::new());
        cfg.system = Some("host-system-canary".into());
        cfg.mcp.push(plasma_mcp::ServerCfg {
            name: "host-only".into(),
            transport: plasma_mcp::Transport::Stdio {
                cwd: None,
                command: "never-start-me".into(),
                args: vec![],
                env: Default::default(),
            },
            tools: None,
            timeout: Duration::from_secs(1),
        });
        cfg
    }

    #[tokio::test]
    async fn policy_precedes_startup_and_ignores_workspace_settings() {
        let d = private_parent().unwrap();
        fs::write(d.path().join("AGENTS.md"), "parent-settings-canary").unwrap();
        let data = d.path().join("kernel");
        let k = Kernel::open_validated_sandbox(&data, config(), runner("a")).unwrap();
        assert!(!k.inner.cfg.recover && !k.inner.cfg.discover);
        assert!(k.inner.cfg.mcp.is_empty());
        k.mcp_apply(mcpcfg::Resolved {
            run: config().mcp,
            off: vec![],
        })
        .await;
        k.mcp_ensure_started();
        assert!(k.mcp_status().is_empty());
        assert!(k.mcp_connect("host-only").is_err());
        k.set_skill_settings(crate::skills::Settings {
            enabled: true,
            model: true,
        });
        assert!(!k.skill_settings().enabled);
        let stage = k.sandbox_directory().unwrap().to_owned();
        assert_eq!(stage.read_dir().unwrap().count(), 0);
        let new = |p: &Path| NewSession {
            directory: p.display().to_string(),
            ..Default::default()
        };
        assert!(k.create(new(d.path())).await.is_err());
        assert!(
            k.create(NewSession {
                parent_id: Some("parent".into()),
                ..new(&stage)
            })
            .await
            .is_err()
        );
        let sid = k.create(new(&stage)).await.unwrap();
        let (system, tools) = k.prefix(&k.session(&sid).unwrap()).unwrap();
        assert!(system.contains("cwd: /workspace"));
        assert!(!system.contains("canary") && !system.contains(&stage.display().to_string()));
        let mut names: Vec<_> = tools.into_iter().map(|t| t.name).collect();
        names.sort();
        assert_eq!(names, ["edit", "read", "shell", "write"]);
        k.set_monitor_session(Some(&sid));
        assert!(k.monitor_token(&sid).is_none());
        assert!(monitor::jobs_api::tick(&data, &sid, "x").await.is_err());
        assert!(monitor::jobs_api::list(&data, &sid).is_err());
        assert!(
            k.synthetic(
                &sid,
                "wake",
                "test",
                None,
                Some(serde_json::json!({"type":"monitor"})),
                false
            )
            .await
            .unwrap_err()
            .to_string()
            .contains("disabled")
        );
        assert!(k.user_shell(&sid, "true", true).await.is_err());
        assert!(
            k.shell(&sid, "true")
                .await
                .unwrap_err()
                .to_string()
                .contains("Docker sandbox shell")
        );
        assert!(
            k.restart_task("missing")
                .await
                .unwrap_err()
                .to_string()
                .contains("disabled")
        );
        assert!(k.move_to(&sid, "/").await.is_err());
        assert!(k.command(&sid, "req", "foo", "").await.is_err());
        assert!(k.agent_defs(d.path()).is_empty());
        k.shutdown().await;
    }

    #[tokio::test]
    async fn stores_are_private_and_bound_to_one_runner_and_staging_directory() {
        let d = private_parent().unwrap();
        let a = d.path().join("a");
        let b = d.path().join("b");
        let k = Kernel::open_validated_sandbox(&a, config(), runner("a")).unwrap();
        let sid = k
            .create(NewSession {
                directory: k.sandbox_directory().unwrap().display().to_string(),
                ..Default::default()
            })
            .await
            .unwrap();
        use crate::{ev, kind, turn};
        use serde_json::json;
        k.append(vec![
            ev(&sid, kind::TURN_STARTED, json!({"turn_id":"t"})),
            ev(
                &sid,
                kind::SESSION_UPDATED,
                json!({"status":"running","claim":{"turn_id":"t"}}),
            ),
            ev(
                &sid,
                kind::STEP_STARTED,
                json!({"turn_id":"t","message_id":"m","step":1}),
            ),
            ev(
                &sid,
                kind::MESSAGE_CREATED,
                json!({"id":"m","role":"assistant"}),
            ),
            turn::part(
                &sid,
                "m",
                "tool",
                "tool",
                json!({"name":"shell","status":"running"}),
            ),
            ev(
                &sid,
                kind::PROMPT_QUEUED,
                json!({"request_id":"never-replay","text":"run again"}),
            ),
        ])
        .await
        .unwrap();
        k.shutdown().await;
        drop(k);
        assert!(Kernel::open(&a, config()).is_err());
        assert!(Kernel::open_validated_sandbox(&a, config(), runner("b")).is_err());
        fs::create_dir(&b).unwrap();
        assert!(Kernel::open_validated_sandbox(&b, config(), runner("b")).is_err());
        let other =
            Kernel::open_validated_sandbox(&d.path().join("other"), config(), runner("b")).unwrap();
        assert!(other.session(&sid).is_err());
        let resumed = Kernel::open_validated_sandbox(&a, config(), runner("a")).unwrap();
        assert_eq!(resumed.session(&sid).unwrap().status, "idle");
        assert!(resumed.runs().is_empty());
        let r = resumed.reader().await.unwrap();
        let msgs = r.messages(&sid).unwrap().val;
        assert_eq!(msgs[0].parts[0].data["status"], "error");
        assert_eq!(
            r.input(&sid, "never-replay").unwrap().val.unwrap()["state"],
            "rejected"
        );
        assert!(!r.recovery().unwrap()[&sid].has_pending_queue);
        let stage = resumed.sandbox_directory().unwrap().to_owned();
        resumed.shutdown().await;
        fs::write(stage.join("unexpected"), "").unwrap();
        assert!(Kernel::open_validated_sandbox(&a, config(), runner("a")).is_err());
    }
}
