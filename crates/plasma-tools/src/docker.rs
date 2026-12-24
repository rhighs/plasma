use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const IMAGE: &str = "plasma-sandbox:alpine-3.23-v1";
const RECIPE: &[u8] = include_bytes!("../image/Dockerfile");
const PREFIX: &str = "dev.plasma.sandbox.";
const PROXIES: &[&str] = &[
    "http_proxy",
    "https_proxy",
    "ftp_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "FTP_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
];

pub type ContainerLimits = crate::limits::ProcessLimits;

const MIN_DOCKER_MEM: u64 = 6 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DaemonCapacity {
    pub total_mem_bytes: u64,
    pub total_cpus: u32,
}

pub fn clamp_to_daemon(limits: ContainerLimits, cap: DaemonCapacity) -> ContainerLimits {
    let max_cpu = cap.total_cpus.max(1).saturating_mul(1000);
    ContainerLimits {
        memory_bytes: limits.memory_bytes.map(|m| {
            if cap.total_mem_bytes > 0 {
                m.min(cap.total_mem_bytes)
            } else {
                m
            }
        }),
        cpu_milli: limits.cpu_milli.map(|c| {
            if cap.total_cpus > 0 {
                c.min(max_cpu)
            } else {
                c
            }
        }),
        max_processes: limits.max_processes,
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContainerStats {
    pub cpu_milli: u32,
    pub memory_bytes: u64,
    pub memory_limit_bytes: Option<u64>,
    pub processes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Runner {
    pub context: String,
    pub daemon: String,
    pub image: String,
    pub image_id: String,
    pub container: String,
    pub network: String,
}

fn cli() -> Command {
    #[cfg(not(windows))]
    let (bins, path) = (
        &[
            "/usr/bin/docker",
            "/usr/local/bin/docker",
            "/opt/homebrew/bin/docker",
            "/Applications/Docker.app/Contents/Resources/bin/docker",
        ][..],
        "/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/bin:/opt/homebrew/bin",
    );
    #[cfg(windows)]
    let (bins, path) = (
        &[r"C:\Program Files\Docker\Docker\resources\bin\docker.exe"][..],
        r"C:\Windows\System32;C:\Program Files\Docker\Docker\resources\bin",
    );
    let bin = bins
        .iter()
        .find(|p| Path::new(p).is_file())
        .unwrap_or(&bins[0]);
    let mut c = Command::new(bin);
    c.env_clear().env("PATH", path).env("LC_ALL", "C");
    #[cfg(not(windows))]
    c.current_dir("/");
    #[cfg(windows)]
    c.current_dir(r"C:\").env("SystemRoot", r"C:\Windows");
    if let Some(home) = std::env::home_dir().filter(|p| p.is_absolute()) {
        c.env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, home);
    }
    c
}

fn run(c: &mut Command) -> Result<Output, String> {
    c.output().map_err(|e| format!("cannot run Docker: {e}"))
}

fn checked(out: Output, action: &str) -> Result<String, String> {
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        let tail = msg.trim().lines().rev().take(4).collect::<Vec<_>>();
        return Err(format!(
            "Docker {action} failed ({}): {}",
            out.status,
            tail.into_iter().rev().collect::<Vec<_>>().join("\n")
        ));
    }
    String::from_utf8(out.stdout)
        .map(|s| s.trim().to_owned())
        .map_err(|_| format!("invalid Docker {action} response"))
}

fn text(c: &mut Command, action: &str) -> Result<String, String> {
    checked(run(c)?, action)
}

fn name(s: &str) -> bool {
    s.len() <= 255
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn valid_image_ref(s: &str) -> bool {
    s.len() <= 512
        && s.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '[')
        && !s.split('/').any(|part| matches!(part, "" | "." | ".."))
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"./_:@-[]".contains(&c))
}

fn empty(v: &Value) -> bool {
    v.is_null()
        || v.as_object().is_some_and(|x| x.is_empty())
        || v.as_array().is_some_and(|x| x.is_empty())
}

impl Runner {
    pub fn cmd(&self) -> Command {
        let mut c = cli();
        c.arg("--context").arg(&self.context);
        c
    }

    pub fn create(
        context: Option<&str>,
        image: Option<&str>,
        network: &str,
    ) -> Result<Self, String> {
        Self::create_inner(
            context,
            image,
            network,
            None,
            |_| ContainerLimits::default(),
            |_| Ok(()),
            |_| {},
        )
    }

    pub fn create_for(
        context: Option<&str>,
        image: Option<&str>,
        network: &str,
        id: &str,
    ) -> Result<Self, String> {
        Self::create_inner(
            context,
            image,
            network,
            Some(id),
            |_| ContainerLimits::default(),
            |_| Ok(()),
            |_| {},
        )
    }

    pub fn create_for_with_options(
        context: Option<&str>,
        image: Option<&str>,
        network: &str,
        id: &str,
        limits: impl FnOnce(Option<DaemonCapacity>) -> ContainerLimits,
        on_progress: impl FnMut(&str),
    ) -> Result<Self, String> {
        Self::create_inner(
            context,
            image,
            network,
            Some(id),
            limits,
            |_| Ok(()),
            on_progress,
        )
    }

    pub fn create_for_recorded_with_resolver(
        image: Option<&str>,
        id: &str,
        limits: impl FnOnce(Option<DaemonCapacity>) -> ContainerLimits,
        record: impl FnMut(&Runner) -> Result<(), String>,
    ) -> Result<Self, String> {
        Self::create_inner(None, image, "none", Some(id), limits, record, |_| {})
    }

    fn create_inner(
        context: Option<&str>,
        image: Option<&str>,
        network: &str,
        id: Option<&str>,
        resolve_limits: impl FnOnce(Option<DaemonCapacity>) -> ContainerLimits,
        mut record: impl FnMut(&Runner) -> Result<(), String>,
        mut on_progress: impl FnMut(&str),
    ) -> Result<Self, String> {
        if id.is_some_and(|id| !name(id)) {
            return Err("invalid sandbox ID".into());
        }
        let context = match context {
            Some(s) => s.to_owned(),
            None => text(cli().args(["context", "show"]), "context show")?,
        };
        let mut r = Self {
            context,
            daemon: String::new(),
            image: image.unwrap_or(IMAGE).to_owned(),
            image_id: String::new(),
            container: String::new(),
            network: network.into(),
        };
        r.check_options()?;
        let (daemon_id, daemon_cap) = r.daemon_info()?;
        r.daemon = daemon_id;
        let info = match r.image_info()? {
            Some(info) => info,
            None => {
                if image.is_none() {
                    on_progress(&format!("Building sandbox image {}...", r.image));
                    r.build()?;
                } else {
                    on_progress(&format!("Pulling sandbox image {}...", r.image));
                    text(
                        r.cmd().args(["image", "pull", "--", &r.image]),
                        "image pull",
                    )?;
                }
                r.image_info()?
                    .ok_or("Docker did not load the requested image")?
            }
        };
        r.image_id = inspect_image(&info, image.is_none())?;
        record(&r)?;
        on_progress("Starting sandbox...");
        let resolved = resolve_limits(daemon_cap);
        let limits = match daemon_cap {
            Some(cap) => clamp_to_daemon(resolved, cap),
            None => resolved,
        };
        let mut create = r.cmd();
        create.args([
            "container",
            "create",
            "--pull=never",
            "--init",
            "--network",
            network,
            "--user",
            "1000:1000",
            "--workdir",
            "/workspace",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--no-healthcheck",
            "--entrypoint",
            "/bin/sleep",
        ]);
        for (k, v) in r.labels().into_iter().chain(id.map(|s| ("id", s))) {
            create.arg("--label").arg(format!("{PREFIX}{k}={v}"));
        }
        for var in PROXIES {
            create.arg("--env").arg(format!("{var}="));
        }
        apply_container_limits(&mut create, limits);
        r.container = text(
            create.args(["--", &r.image_id, "infinity"]),
            "container create",
        )?;
        let ready = record(&r)
            .and_then(|()| r.start_for(id))
            .and_then(|()| r.preflight());
        if let Err(e) = ready {
            if let Err(cleanup) = r.remove_for(id) {
                return Err(format!(
                    "{e}; could not confirm cleanup of {} on context {}: {cleanup}",
                    r.container, r.context
                ));
            }
            return Err(e);
        }
        Ok(r)
    }

    pub fn mcp_command(&self, command: &str, args: &[String]) -> Result<Command, String> {
        if !self.running()? {
            return Err("Docker sandbox is stopped".into());
        }
        Ok(self.mcp_exec(command, args))
    }

    fn mcp_exec(&self, command: &str, args: &[String]) -> Command {
        let mut cmd = self.cmd();
        cmd.args([
            "exec",
            "-i",
            "-w",
            "/workspace",
            "--",
            &self.container,
            "/usr/bin/env",
            "-i",
            "--",
            "PATH=/usr/local/bin:/usr/bin:/bin",
            "HOME=/tmp",
            command,
        ])
        .args(args);
        cmd
    }

    fn check_options(&self) -> Result<(), String> {
        if !name(&self.context)
            || !valid_image_ref(&self.image)
            || !matches!(self.network.as_str(), "none" | "default")
        {
            return Err(
                "invalid Docker context, image, or network (expected none or default)".into(),
            );
        }
        Ok(())
    }

    fn daemon_info(&self) -> Result<(String, Option<DaemonCapacity>), String> {
        let raw = text(
            self.cmd()
                .args(["info", "--format", "{{.ID}}\t{{.NCPU}}\t{{.MemTotal}}"]),
            "daemon info",
        )?;
        parse_daemon_info(&raw)
    }

    fn daemon_id(&self) -> Result<String, String> {
        self.daemon_info().map(|(id, _)| id)
    }

    pub fn daemon_capacity(&self) -> Option<DaemonCapacity> {
        self.daemon_info().ok().and_then(|(_, cap)| cap)
    }

    fn image_info(&self) -> Result<Option<Value>, String> {
        let out = run(self.cmd().args([
            "image",
            "inspect",
            "--format",
            "{{json .}}",
            "--",
            &self.image,
        ]))?;
        if !out.status.success()
            && String::from_utf8_lossy(&out.stderr).lines().any(|line| {
                let line = line.trim();
                line.strip_prefix("Error response from daemon: No such image: ")
                    .or_else(|| line.strip_prefix("Error: No such image: "))
                    .is_some_and(|missing| {
                        missing == self.image
                            || missing.strip_suffix(":latest") == Some(self.image.as_str())
                    })
            })
        {
            return Ok(None);
        }
        serde_json::from_str(&checked(out, "image inspect")?)
            .map(Some)
            .map_err(|e| format!("invalid Docker image inspection: {e}"))
    }

    fn build(&self) -> Result<(), String> {
        let mut c = self.cmd();
        c.args([
            "build",
            "--builder",
            &self.context,
            "--output",
            "type=image,rewrite-timestamp=true,unpack=false,push=false",
            "--pull=false",
            "--provenance=false",
            "--build-arg",
            "SOURCE_DATE_EPOCH=1787616000",
            "--tag",
            IMAGE,
        ]);
        for var in PROXIES {
            c.arg("--build-arg").arg(format!("{var}="));
        }
        let mut child = c
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start Docker build: {e}"))?;
        let write = child
            .stdin
            .take()
            .ok_or("missing Docker build stdin")?
            .write_all(RECIPE);
        let out = child
            .wait_with_output()
            .map_err(|e| format!("cannot wait for Docker build: {e}"))?;
        checked(out, "build")?;
        write.map_err(|e| format!("cannot send embedded Dockerfile: {e}"))
    }

    fn labels(&self) -> [(&'static str, &str); 6] {
        [
            ("version", "1"),
            ("context", &self.context),
            ("daemon", &self.daemon),
            ("image", &self.image),
            ("image-id", &self.image_id),
            ("network", &self.network),
        ]
    }

    fn state_with_capacity(
        &self,
        id: Option<&str>,
    ) -> Result<(bool, Option<DaemonCapacity>), String> {
        self.check_options()?;
        if !digest(&self.container) || !self.image_id.strip_prefix("sha256:").is_some_and(digest) {
            return Err("invalid full Docker container or image ID".into());
        }
        let (daemon, cap) = self.daemon_info()?;
        if daemon != self.daemon {
            return Err("Docker daemon ID no longer matches sandbox record".into());
        }
        let raw = text(
            self.cmd().args([
                "container",
                "inspect",
                "--format",
                "{{json .}}",
                "--",
                &self.container,
            ]),
            "container inspect",
        )?;
        let v: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("invalid Docker container inspection: {e}"))?;
        let cfg = &v["Config"];
        if v["Id"] != self.container
            || v["Image"] != self.image_id
            || !self
                .labels()
                .into_iter()
                .chain(id.map(|s| ("id", s)))
                .all(|(k, val)| cfg["Labels"][format!("{PREFIX}{k}")] == val)
        {
            return Err(
                "Docker container identity or ownership labels do not match sandbox record".into(),
            );
        }
        let host = &v["HostConfig"];
        let nets = &v["NetworkSettings"]["Networks"];
        let net = if self.network == "none" {
            "none"
        } else {
            "bridge"
        };
        if !matches!(host["NetworkMode"].as_str(), Some(s) if s == net || (s == "default" && net == "bridge"))
            || !nets
                .as_object()
                .is_some_and(|m| m.len() == 1 && m.contains_key(net))
            || cfg["User"] != "1000:1000"
            || cfg["WorkingDir"] != "/workspace"
            || cfg["Entrypoint"] != json!(["/bin/sleep"])
            || cfg["Cmd"] != json!(["infinity"])
            || host["Privileged"] != false
            || host["PublishAllPorts"] != false
            || host["CapDrop"] != json!(["ALL"])
            || host["SecurityOpt"] != json!(["no-new-privileges"])
            || v["Mounts"] != json!([])
            || ![
                "PortBindings",
                "Binds",
                "Mounts",
                "VolumesFrom",
                "CapAdd",
                "Devices",
                "DeviceRequests",
            ]
            .iter()
            .all(|k| empty(&host[k]))
        {
            return Err("Docker sandbox isolation settings no longer match".into());
        }
        let running = v["State"]["Running"]
            .as_bool()
            .ok_or_else(|| "missing Docker container state".to_owned())?;
        Ok((running, cap))
    }

    fn state(&self, id: Option<&str>) -> Result<bool, String> {
        self.state_with_capacity(id).map(|(running, _)| running)
    }

    fn preflight(&self) -> Result<(), String> {
        let script = r#"set -eu
[ "$(id -u):$(id -g)" = '1000:1000' ]
for cmd in sh env git rg tar python3; do command -v "$cmd" >/dev/null; done
python3 -I -c 'import os, stat, sys
s = os.lstat("/workspace")
assert sys.version_info >= (3,8) and stat.S_ISDIR(s.st_mode) and (s.st_uid,s.st_gid)==(1000,1000) and stat.S_IMODE(s.st_mode)==0o700 and os.access("/workspace",os.W_OK|os.X_OK) and not os.listdir("/workspace"), "expected empty private writable /workspace owned by 1000:1000"'"#;
        text(
            self.cmd()
                .args(["exec", "--", &self.container, "/bin/sh", "-c", script]),
            "workspace/tool preflight",
        )?;
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        self.state(None).map(|_| ())
    }
    pub fn validate_for(&self, id: &str) -> Result<(), String> {
        self.state(Some(id)).map(|_| ())
    }
    pub fn running(&self) -> Result<bool, String> {
        self.state(None)
    }

    pub fn running_with_capacity(&self) -> Result<(bool, Option<DaemonCapacity>), String> {
        self.state_with_capacity(None)
    }

    pub fn start(&self) -> Result<(), String> {
        self.start_for(None)
    }

    fn start_for(&self, id: Option<&str>) -> Result<(), String> {
        if !self.state(id)? {
            text(
                self.cmd()
                    .args(["container", "start", "--", &self.container]),
                "container start",
            )?;
        }
        Ok(())
    }

    pub fn stop(&self) -> Result<(), String> {
        if self.running()? {
            text(
                self.cmd()
                    .args(["container", "stop", "--", &self.container]),
                "container stop",
            )?;
        }
        Ok(())
    }

    pub async fn stats_async(&self, max_wait: Duration) -> Option<ContainerStats> {
        let mut cmd = tokio::process::Command::from(self.cmd());
        cmd.args([
            "stats",
            "--no-stream",
            "--format",
            "{{.CPUPerc}}\t{{.MemUsage}}\t{{.PIDs}}",
            "--",
            &self.container,
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
        let out = tokio::time::timeout(max_wait, cmd.output())
            .await
            .ok()?
            .ok()?;
        if !out.status.success() {
            return None;
        }
        parse_container_stats(&String::from_utf8_lossy(&out.stdout))
    }

    pub fn update_limits(
        &self,
        limits: ContainerLimits,
        daemon_cap: Option<DaemonCapacity>,
    ) -> Result<(), String> {
        let cap = daemon_cap.or_else(|| self.daemon_capacity());
        let with_swap_args = build_update_args(limits, cap, true);
        if with_swap_args.is_empty() {
            return Ok(());
        }
        let has_swap = with_swap_args.iter().any(|a| a == "--memory-swap");
        let mut with_swap = self.cmd();
        with_swap
            .args(["container", "update"])
            .args(&with_swap_args)
            .args(["--", &self.container]);
        let first = text(&mut with_swap, "container update");
        if first.is_ok() || !has_swap {
            return first.map(|_| ());
        }
        let fallback_args = build_update_args(limits, cap, false);
        let mut fallback = self.cmd();
        fallback
            .args(["container", "update"])
            .args(&fallback_args)
            .args(["--", &self.container]);
        text(&mut fallback, "container update").map(|_| ())
    }

    pub fn remove_recorded_worker(&self, id: &str) -> Result<bool, String> {
        if self.network != "none" {
            return Err("invalid Docker worker record".into());
        }
        self.remove_recorded(id)
    }

    pub fn on_recorded_daemon(&self) -> Result<bool, String> {
        self.check_options()?;
        Ok(self.daemon_id()? == self.daemon)
    }

    pub fn remove_recorded(&self, id: &str) -> Result<bool, String> {
        if !name(id) {
            return Err("invalid Docker container record".into());
        }
        if !self.on_recorded_daemon()? {
            return Err("Docker daemon ID no longer matches container record".into());
        }
        let pending = self.container.is_empty();
        let filter = if pending {
            format!("label={PREFIX}id={id}")
        } else if digest(&self.container) {
            format!("id={}", self.container)
        } else {
            return Err("invalid recorded Docker container ID".into());
        };
        let found = text(
            self.cmd().args([
                "container",
                "ls",
                "--all",
                "--quiet",
                "--no-trunc",
                "--filter",
                &filter,
            ]),
            "locate container",
        )?;
        if found.is_empty() {
            return Ok(!pending);
        }
        if !digest(&found) || (!pending && found != self.container) {
            return Err("ambiguous or mismatched Docker container identity".into());
        }
        let mut r = self.clone();
        r.container = found;
        r.remove_for(Some(id))?;
        Ok(true)
    }

    pub fn remove(&self) -> Result<(), String> {
        self.remove_for(None)
    }

    fn remove_for(&self, id: Option<&str>) -> Result<(), String> {
        self.state(id)?;
        text(
            self.cmd()
                .args(["container", "rm", "--force", "--", &self.container]),
            "container remove",
        )?;
        Ok(())
    }
}

fn parse_daemon_info(raw: &str) -> Result<(String, Option<DaemonCapacity>), String> {
    let mut parts = raw.trim().split('\t');
    let id = parts.next().unwrap_or_default().trim();
    if id.is_empty()
        || id.len() > 255
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":-".contains(&b))
    {
        return Err("Docker daemon did not report an ID".into());
    }
    let cpus = parts
        .next()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&c| c > 0);
    let mem = parts
        .next()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&m| m >= 16 * 1024 * 1024);
    let cap = match (mem, cpus) {
        (Some(total_mem_bytes), Some(total_cpus)) => Some(DaemonCapacity {
            total_mem_bytes,
            total_cpus,
        }),
        _ => None,
    };
    Ok((id.to_owned(), cap))
}

fn build_update_args(
    limits: ContainerLimits,
    daemon_cap: Option<DaemonCapacity>,
    include_swap: bool,
) -> Vec<String> {
    let mut args = Vec::new();
    if limits.is_empty() {
        if let Some(mem) = daemon_cap
            .map(|c| c.total_mem_bytes)
            .filter(|&m| m >= MIN_DOCKER_MEM)
        {
            args.push("--memory".into());
            args.push(mem.to_string());
            if include_swap {
                args.push("--memory-swap".into());
                args.push("-1".into());
            }
        }
        args.push("--cpus".into());
        args.push("0".into());
        args.push("--pids-limit".into());
        args.push("-1".into());
        return args;
    }
    let clamped = match daemon_cap {
        Some(c) => clamp_to_daemon(limits, c),
        None => limits,
    };
    if let Some(mem) = clamped.memory_bytes.filter(|&m| m >= MIN_DOCKER_MEM) {
        args.push("--memory".into());
        args.push(mem.to_string());
        if include_swap {
            args.push("--memory-swap".into());
            args.push("-1".into());
        }
    }
    if let Some(cpu_milli) = clamped.cpu_milli.filter(|&c| c >= 10) {
        let whole = cpu_milli / 1000;
        let frac = cpu_milli % 1000;
        args.push("--cpus".into());
        args.push(format!("{whole}.{frac:03}"));
    }
    if let Some(pids) = clamped.max_processes.filter(|&p| p > 0) {
        args.push("--pids-limit".into());
        args.push(pids.to_string());
    }
    args
}

fn apply_container_limits(cmd: &mut Command, limits: ContainerLimits) {
    if let Some(mem) = limits.memory_bytes.filter(|&m| m >= MIN_DOCKER_MEM) {
        cmd.arg("--memory").arg(mem.to_string());
    }
    if let Some(cpu_milli) = limits.cpu_milli.filter(|&c| c >= 10) {
        let whole = cpu_milli / 1000;
        let frac = cpu_milli % 1000;
        cmd.arg("--cpus").arg(format!("{whole}.{frac:03}"));
    }
    if let Some(pids) = limits.max_processes.filter(|&p| p > 0) {
        cmd.arg("--pids-limit").arg(pids.to_string());
    }
}

fn parse_docker_size(raw: &str) -> Option<u64> {
    let s = raw.trim();
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    let num = s[..split].parse::<f64>().ok()?;
    if !num.is_finite() || num < 0.0 {
        return None;
    }
    let unit = s[split..].trim();
    let mult: f64 = match unit {
        "" | "B" | "b" => 1.0,
        "KiB" | "kiB" => 1024.0,
        "MiB" | "miB" => 1024.0 * 1024.0,
        "GiB" | "giB" => 1024.0 * 1024.0 * 1024.0,
        "TiB" | "tiB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        "kB" | "KB" | "K" => 1_000.0,
        "MB" | "M" => 1_000_000.0,
        "GB" | "G" => 1_000_000_000.0,
        "TB" | "T" => 1_000_000_000_000.0,
        _ => return None,
    };
    let bytes = (num * mult).round();
    if bytes > u64::MAX as f64 {
        return None;
    }
    Some(bytes as u64)
}

fn parse_container_stats(output: &str) -> Option<ContainerStats> {
    let line = output.lines().find(|l| !l.trim().is_empty())?;
    let mut parts = line.split('\t');
    let cpu_str = parts.next()?.trim().trim_end_matches('%');
    let mem_str = parts.next()?.trim();
    let pids_str = parts.next()?.trim();
    let cpu_pct = cpu_str
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)?;
    let cpu_milli = (cpu_pct * 10.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
    let (used_str, limit_str) = mem_str.split_once('/')?;
    let memory_bytes = parse_docker_size(used_str)?;
    let memory_limit_bytes = parse_docker_size(limit_str);
    let processes = pids_str.parse::<u32>().ok().unwrap_or(0);
    Some(ContainerStats {
        cpu_milli,
        memory_bytes,
        memory_limit_bytes,
        processes,
    })
}

fn inspect_image(v: &Value, maintained: bool) -> Result<String, String> {
    let cfg = v["Config"]
        .as_object()
        .ok_or("missing Docker image configuration")?;
    if v["Os"] != "linux"
        || ["Volumes", "Entrypoint", "ExposedPorts"]
            .iter()
            .any(|k| cfg.get(*k).is_some_and(|v| !empty(v)))
    {
        return Err("sandbox requires a Linux image without VOLUME, ENTRYPOINT or EXPOSE".into());
    }
    if cfg
        .get("Labels")
        .and_then(Value::as_object)
        .is_some_and(|labels| {
            labels
                .keys()
                .any(|k| k.starts_with(PREFIX) && k != "dev.plasma.sandbox.recipe")
        })
    {
        return Err("image declares reserved sandbox ownership labels".into());
    }
    if maintained && v["Config"]["Labels"]["dev.plasma.sandbox.recipe"] != "alpine-3.23-v1" {
        return Err(format!(
            "local tag {IMAGE} does not match maintained recipe"
        ));
    }
    v["Id"]
        .as_str()
        .filter(|id| id.strip_prefix("sha256:").is_some_and(digest))
        .map(str::to_owned)
        .ok_or_else(|| "invalid Docker image ID".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_mcp_exec_uses_clean_env_and_literal_args() {
        let r = Runner {
            context: "local".into(),
            container: "fixture".into(),
            daemon: "d".into(),
            image: "i".into(),
            image_id: "id".into(),
            network: "none".into(),
        };
        let cmd = r.mcp_exec("server", &["arg with spaces".into()]);
        assert_eq!(cmd.get_program(), cli().get_program());
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [
                "--context",
                "local",
                "exec",
                "-i",
                "-w",
                "/workspace",
                "--",
                "fixture",
                "/usr/bin/env",
                "-i",
                "--",
                "PATH=/usr/local/bin:/usr/bin:/bin",
                "HOME=/tmp",
                "server",
                "arg with spaces",
            ]
        );
    }

    #[test]
    fn custom_image_cannot_add_mounts_ports_entrypoint_or_ownership() {
        let id = format!("sha256:{}", "a".repeat(64));
        let mut v = json!({"Config": {}, "Os": "linux", "Id": id});
        assert_eq!(inspect_image(&v, false).as_ref(), Ok(&id));
        assert!(inspect_image(&v, true).is_err());
        for cfg in [
            json!({"Volumes": {"/data": {}}}),
            json!({"Entrypoint": ["/bin/true"]}),
            json!({"ExposedPorts": {"80/tcp": {}}}),
            json!({"Labels": {"dev.plasma.sandbox.id": "spoof"}}),
        ] {
            v["Config"] = cfg;
            assert!(inspect_image(&v, false).is_err());
        }
    }

    #[test]
    fn container_limits_and_stats_format_and_parse_cleanly() {
        let mut cmd = Command::new("docker");
        apply_container_limits(
            &mut cmd,
            ContainerLimits {
                memory_bytes: Some(8 * 1024 * 1024 * 1024),
                cpu_milli: Some(2500),
                max_processes: Some(256),
            },
        );
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            [
                "--memory",
                "8589934592",
                "--cpus",
                "2.500",
                "--pids-limit",
                "256"
            ]
        );
        let parsed = parse_container_stats("142.50%\t1.5GiB / 8GiB\t23\n");
        assert_eq!(
            parsed,
            Some(ContainerStats {
                cpu_milli: 1425,
                memory_bytes: 1_610_612_736,
                memory_limit_bytes: Some(8 * 1024 * 1024 * 1024),
                processes: 23,
            })
        );
    }

    #[test]
    fn daemon_info_parses_and_clamps_limits_for_smaller_vm() {
        let (id, cap) = parse_daemon_info("24fe1f4a-988f\t4\t4294967296\n").unwrap();
        assert_eq!(id, "24fe1f4a-988f");
        assert_eq!(
            cap,
            Some(DaemonCapacity {
                total_mem_bytes: 4 * 1024 * 1024 * 1024,
                total_cpus: 4,
            })
        );
        let clamped = clamp_to_daemon(
            ContainerLimits {
                memory_bytes: Some(16 * 1024 * 1024 * 1024),
                cpu_milli: Some(6000),
                max_processes: Some(256),
            },
            cap.unwrap(),
        );
        assert_eq!(
            clamped,
            ContainerLimits {
                memory_bytes: Some(4 * 1024 * 1024 * 1024),
                cpu_milli: Some(4000),
                max_processes: Some(256),
            }
        );
        let (id_only, no_cap) = parse_daemon_info("abc-123").unwrap();
        assert_eq!(id_only, "abc-123");
        assert_eq!(no_cap, None);
        assert!(parse_daemon_info("").is_err());
    }

    #[test]
    fn build_update_args_formats_bounded_updates_and_unbounded_resets() {
        let cap = DaemonCapacity {
            total_mem_bytes: 8 * 1024 * 1024 * 1024,
            total_cpus: 4,
        };
        let bounded = ContainerLimits {
            memory_bytes: Some(12 * 1024 * 1024 * 1024),
            cpu_milli: Some(6000),
            max_processes: Some(128),
        };
        assert_eq!(
            build_update_args(bounded, Some(cap), true),
            [
                "--memory",
                "8589934592",
                "--memory-swap",
                "-1",
                "--cpus",
                "4.000",
                "--pids-limit",
                "128",
            ]
        );
        assert_eq!(
            build_update_args(bounded, Some(cap), false),
            [
                "--memory",
                "8589934592",
                "--cpus",
                "4.000",
                "--pids-limit",
                "128",
            ]
        );

        let reset = ContainerLimits::default();
        assert_eq!(
            build_update_args(reset, Some(cap), true),
            [
                "--memory",
                "8589934592",
                "--memory-swap",
                "-1",
                "--cpus",
                "0",
                "--pids-limit",
                "-1",
            ]
        );
        assert_eq!(
            build_update_args(reset, Some(cap), false),
            [
                "--memory",
                "8589934592",
                "--cpus",
                "0",
                "--pids-limit",
                "-1"
            ]
        );
        assert_eq!(
            build_update_args(reset, None, true),
            ["--cpus", "0", "--pids-limit", "-1"]
        );
        assert!(
            build_update_args(
                ContainerLimits {
                    memory_bytes: Some(1024),
                    cpu_milli: None,
                    max_processes: None,
                },
                None,
                true,
            )
            .is_empty()
        );
    }
}
