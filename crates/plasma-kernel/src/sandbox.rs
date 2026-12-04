use std::io;
use std::path::{Path, PathBuf};

use plasma_tools::docker::{DaemonCapacity, Runner};

use crate::{Config, Error, Kernel, Result};

const MARKER: &str = "sandbox-runner.json";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InteractiveSandboxMcpPolicy {
    #[default]
    Legacy,
    Configured,
    Disabled,
}

pub(crate) struct Sandbox {
    pub runner: Runner,
    pub staging: PathBuf,
    pub daemon_cap: Option<DaemonCapacity>,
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

fn configure_mcp(
    sandbox: &Sandbox,
    policy: InteractiveSandboxMcpPolicy,
    run: &mut Vec<plasma_mcp::ServerCfg>,
    off: &mut Vec<(String, String)>,
) {
    use plasma_mcp::Transport;
    run.retain_mut(|cfg| {
        let reason = match &mut cfg.transport {
            _ if policy == InteractiveSandboxMcpPolicy::Disabled => {
                "MCP disabled for this Docker sandbox"
            }
            Transport::Stdio { env, .. } if !env.is_empty() => {
                "explicit MCP environment is disabled in Docker sandbox"
            }
            Transport::Stdio { cwd: Some(dir), .. }
                if dir != Path::new(".")
                    && dir != Path::new("/workspace")
                    && dir != &sandbox.staging =>
            {
                "MCP working directory cannot be mapped to /workspace"
            }
            Transport::Stdio { command, args, .. } => {
                cfg.transport = Transport::DockerStdio {
                    runner: sandbox.runner.clone(),
                    command: std::mem::take(command),
                    args: std::mem::take(args),
                };
                return true;
            }
            Transport::DockerStdio { runner, .. } => {
                *runner = sandbox.runner.clone();
                return true;
            }
            Transport::Http { .. } if policy == InteractiveSandboxMcpPolicy::Configured => {
                return true;
            }
            Transport::Http { .. } => "external HTTP MCP requires explicit sandbox opt-in",
        };
        off.push((cfg.name.clone(), reason.into()));
        false
    });
}

impl Kernel {
    pub fn open_sandbox(store: &Path, cfg: Config, runner: Runner) -> Result<Self> {
        Self::open_interactive_sandbox(store, cfg, runner, InteractiveSandboxMcpPolicy::Legacy)
    }

    pub fn open_interactive_sandbox(
        store: &Path,
        cfg: Config,
        runner: Runner,
        policy: InteractiveSandboxMcpPolicy,
    ) -> Result<Self> {
        let (running, daemon_cap) = runner.running_with_capacity().map_err(Error::Unavailable)?;
        if !running {
            return Err(Error::Unavailable("Docker sandbox is stopped".into()));
        }
        Self::open_validated_sandbox_with_cap(store, cfg, runner, policy, daemon_cap)
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "used by sandbox unit tests"))]
    fn open_validated_sandbox(
        store: &Path,
        cfg: Config,
        runner: Runner,
        policy: InteractiveSandboxMcpPolicy,
    ) -> Result<Self> {
        Self::open_validated_sandbox_with_cap(store, cfg, runner, policy, None)
    }

    fn open_validated_sandbox_with_cap(
        store: &Path,
        mut cfg: Config,
        runner: Runner,
        policy: InteractiveSandboxMcpPolicy,
        daemon_cap: Option<DaemonCapacity>,
    ) -> Result<Self> {
        let staging = bind(store, &runner).map_err(|e| Error::Invalid(e.to_string()))?;
        let sandbox = Sandbox {
            runner,
            staging,
            daemon_cap,
        };
        configure_mcp(&sandbox, policy, &mut cfg.mcp, &mut cfg.mcp_off);
        if policy != InteractiveSandboxMcpPolicy::Configured {
            cfg.mcp_lazy = true;
        }
        cfg.skills = crate::skills::Settings {
            enabled: false,
            model: false,
        };
        cfg.recover = false;
        cfg.system = None;
        Self::open_inner(store, cfg, Some(sandbox))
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

    pub(crate) fn sandbox_runner(&self) -> Option<Runner> {
        self.inner.sandbox.as_ref().map(|s| s.runner.clone())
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
    use crate::{NewSession, monitor};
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

    fn open_legacy(store: &Path, cfg: Config, runner: Runner) -> Result<Kernel> {
        Kernel::open_validated_sandbox(store, cfg, runner, InteractiveSandboxMcpPolicy::Legacy)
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

    #[test]
    fn sandbox_mcp_policy_preserves_disabled_entries_and_reasons() {
        use plasma_mcp::Transport;
        let mut cfg = config();
        let base = cfg.mcp[0].clone();
        let sandbox = Sandbox {
            runner: runner("a"),
            staging: PathBuf::from("/staging"),
            daemon_cap: None,
        };
        for (name, dir) in [
            ("workspace", "/workspace"),
            ("stage", "/staging"),
            ("relative", "."),
            ("bad-cwd", "/host"),
        ] {
            let mut s = base.clone();
            s.name = name.into();
            if let Transport::Stdio { cwd, .. } = &mut s.transport {
                *cwd = Some(dir.into());
            }
            cfg.mcp.push(s);
        }
        let mut s = base.clone();
        s.name = "with-env".into();
        if let Transport::Stdio { env, .. } = &mut s.transport {
            env.push(("EXAMPLE".into(), "dummy".into()));
        }
        cfg.mcp.push(s);
        cfg.mcp.push(plasma_mcp::ServerCfg {
            name: "external".into(),
            transport: Transport::Http {
                url: "https://example.invalid".into(),
                headers: vec![("Authorization".into(), "test-canary".into())],
            },
            tools: Some(vec!["echo".into()]),
            ..base
        });
        cfg.mcp_off.push(("already-off".into(), "by config".into()));
        let mut configured = cfg.clone();
        configure_mcp(
            &sandbox,
            InteractiveSandboxMcpPolicy::Legacy,
            &mut cfg.mcp,
            &mut cfg.mcp_off,
        );
        assert_eq!(cfg.mcp.len(), 4);
        assert!(cfg.mcp.iter().all(|s| matches!(&s.transport, Transport::DockerStdio { runner, .. } if runner == &sandbox.runner)));
        assert_eq!(
            cfg.mcp_off
                .iter()
                .map(|(n, r)| (n.as_str(), r.as_str()))
                .collect::<Vec<_>>(),
            [
                ("already-off", "by config"),
                (
                    "bad-cwd",
                    "MCP working directory cannot be mapped to /workspace"
                ),
                (
                    "with-env",
                    "explicit MCP environment is disabled in Docker sandbox"
                ),
                (
                    "external",
                    "external HTTP MCP requires explicit sandbox opt-in"
                ),
            ]
        );
        let http = configured.mcp.last().unwrap().clone();
        configure_mcp(
            &sandbox,
            InteractiveSandboxMcpPolicy::Configured,
            &mut configured.mcp,
            &mut configured.mcp_off,
        );
        assert_eq!(configured.mcp.pop(), Some(http));
        assert_eq!(configured.mcp, cfg.mcp);
        assert_eq!(configured.mcp_off, cfg.mcp_off[..3]);
    }

    #[tokio::test]
    async fn disabled_cannot_start_or_install_any_transport() {
        let d = private_parent().unwrap();
        let mut cfg = config();
        for (name, transport) in [
            (
                "http",
                plasma_mcp::Transport::Http {
                    url: "https://example.invalid".into(),
                    headers: vec![("Authorization".into(), "test-canary".into())],
                },
            ),
            (
                "docker",
                plasma_mcp::Transport::DockerStdio {
                    runner: runner("other"),
                    command: "never-start-me".into(),
                    args: vec![],
                },
            ),
        ] {
            cfg.mcp.push(plasma_mcp::ServerCfg {
                name: name.into(),
                transport,
                ..cfg.mcp[0].clone()
            });
        }
        let replacement = crate::mcpcfg::Resolved {
            run: cfg.mcp.clone(),
            off: vec![],
        };
        let k = Kernel::open_validated_sandbox(
            &d.path().join("kernel"),
            cfg,
            runner("a"),
            InteractiveSandboxMcpPolicy::Disabled,
        )
        .unwrap();
        k.mcp_apply(replacement).await;
        k.mcp_ensure_started();
        assert!(k.inner.mcp.is_empty());
        let rows = k.mcp_status();
        assert_eq!(rows.len(), 3);
        for row in rows {
            assert_eq!(row.state, "disabled");
            assert_eq!(
                row.error.as_deref(),
                Some("MCP disabled for this Docker sandbox")
            );
            assert!(k.mcp_connect(&row.name).is_err());
        }
        k.shutdown().await;
    }

    #[tokio::test]
    async fn policy_precedes_startup_and_ignores_workspace_settings() {
        let d = private_parent().unwrap();
        fs::write(d.path().join("AGENTS.md"), "parent-settings-canary").unwrap();
        let data = d.path().join("kernel");
        let k = open_legacy(&data, config(), runner("a")).unwrap();
        assert!(!k.inner.cfg.recover && !k.inner.cfg.discover);
        assert!(matches!(
            &k.inner.cfg.mcp[0].transport,
            plasma_mcp::Transport::DockerStdio { runner: r, command, .. }
                if *r == runner("a") && command == "never-start-me"
        ));
        assert!(k.mcp_status().iter().any(|s| s.name == "host-only"));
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
        assert_eq!(names, ["agent", "edit", "read", "shell", "write"]);
        let child = k
            .create(NewSession {
                parent_id: Some(sid.clone()),
                ..new(&stage)
            })
            .await
            .unwrap();
        let (_, child_tools) = k.prefix(&k.session(&child).unwrap()).unwrap();
        assert!(!child_tools.iter().any(|t| t.name == "agent"));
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
        let k = open_legacy(&a, config(), runner("a")).unwrap();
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
        assert!(open_legacy(&a, config(), runner("b")).is_err());
        fs::create_dir(&b).unwrap();
        assert!(open_legacy(&b, config(), runner("b")).is_err());
        let other = open_legacy(&d.path().join("other"), config(), runner("b")).unwrap();
        assert!(other.session(&sid).is_err());
        let resumed = open_legacy(&a, config(), runner("a")).unwrap();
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
        assert!(open_legacy(&a, config(), runner("a")).is_err());
    }
}
