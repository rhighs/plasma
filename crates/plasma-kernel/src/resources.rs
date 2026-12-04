use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::str::FromStr;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use plasma_protocol::{ResourceSettings, ResourceStatus};
use plasma_tools::docker::{ContainerLimits, DaemonCapacity, Runner};
use plasma_tools::{Error as ToolError, ProcessLimits, ShellControl};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;
const GIB: u64 = 1024 * MIB;
const TIB: u64 = 1024 * GIB;
const MIN_MEM_BYTES: u64 = 16 * MIB;
const MAX_MEM_BYTES: u64 = 64 * TIB;
const DEFAULT_FALLBACK_MEM: u64 = 8 * GIB;
const PRESSURE_TTL: Duration = Duration::from_millis(1500);
const PRESSURE_STALE: Duration = Duration::from_secs(3);
const PRESSURE_CARRY_MAX: Duration = Duration::from_secs(10);
const QUEUE_RECHECK: Duration = Duration::from_millis(500);
const MONITOR_INTERVAL: Duration = Duration::from_secs(1);
const DOCKER_STATS_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Host,
    Sandbox,
}

impl Environment {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Sandbox => "sandbox",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Foreground,
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemBudget {
    Percent(u8),
    Bytes(u64),
}

impl MemBudget {
    pub fn resolve(self, total_mem_bytes: u64) -> u64 {
        let total = total_mem_bytes.max(MIN_MEM_BYTES);
        match self {
            Self::Percent(p) => {
                let bytes = (u128::from(total) * u128::from(p) / 100) as u64;
                bytes.clamp(MIN_MEM_BYTES.min(total), total)
            }
            Self::Bytes(b) => b.clamp(MIN_MEM_BYTES.min(total), total),
        }
    }

    pub fn toml_literal(self) -> String {
        format!("\"{self}\"")
    }
}

impl fmt::Display for MemBudget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Percent(p) => write!(f, "{p}%"),
            Self::Bytes(b) => write!(f, "{}", format_bytes_exact(b)),
        }
    }
}

impl FromStr for MemBudget {
    type Err = crate::Error;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let s = raw.trim();
        if let Some(pct) = s.strip_suffix('%') {
            let p: u8 = pct
                .trim()
                .parse()
                .map_err(|_| crate::Error::Config(format!("invalid memory budget `{raw}`")))?;
            if !(10..=95).contains(&p) {
                return Err(crate::Error::Config(
                    "memory percentage must be between 10% and 95%".into(),
                ));
            }
            return Ok(Self::Percent(p));
        }
        let bytes = parse_size_bytes(s)
            .ok_or_else(|| crate::Error::Config(format!("invalid memory budget `{raw}`")))?;
        if !(MIN_MEM_BYTES..=MAX_MEM_BYTES).contains(&bytes) {
            return Err(crate::Error::Config(
                "memory budget must be between 16MiB and 64TiB".into(),
            ));
        }
        Ok(Self::Bytes(bytes))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuBudget {
    Percent(u8),
    MilliCores(u32),
}

impl CpuBudget {
    pub fn resolve(self, total_cpus: u32) -> u32 {
        let max_milli = total_cpus.max(1).saturating_mul(1000);
        match self {
            Self::Percent(p) => {
                let milli = (u64::from(max_milli) * u64::from(p) / 100).max(100);
                u32::try_from(milli).unwrap_or(max_milli).min(max_milli)
            }
            Self::MilliCores(m) => m.clamp(100, max_milli),
        }
    }

    pub fn toml_literal(self) -> String {
        match self {
            Self::Percent(p) => format!("\"{p}%\""),
            Self::MilliCores(_) => self.to_string(),
        }
    }
}

impl fmt::Display for CpuBudget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Percent(p) => write!(f, "{p}%"),
            Self::MilliCores(m) if m.is_multiple_of(1000) => write!(f, "{}", m / 1000),
            Self::MilliCores(m) => {
                let s = format!("{:.3}", f64::from(m) / 1000.0);
                let trimmed = s.trim_end_matches('0').trim_end_matches('.');
                f.write_str(trimmed)
            }
        }
    }
}

impl FromStr for CpuBudget {
    type Err = crate::Error;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let s = raw.trim();
        if let Some(pct) = s.strip_suffix('%') {
            let p: u8 = pct
                .trim()
                .parse()
                .map_err(|_| crate::Error::Config(format!("invalid cpu budget `{raw}`")))?;
            if !(10..=100).contains(&p) {
                return Err(crate::Error::Config(
                    "cpu percentage must be between 10% and 100%".into(),
                ));
            }
            return Ok(Self::Percent(p));
        }
        let cores: f64 = s
            .parse()
            .map_err(|_| crate::Error::Config(format!("invalid cpu budget `{raw}`")))?;
        if !cores.is_finite() || !(0.1..=1024.0).contains(&cores) {
            return Err(crate::Error::Config(
                "cpu core budget must be between 0.1 and 1024".into(),
            ));
        }
        let milli = (cores * 1000.0).round() as u32;
        Ok(Self::MilliCores(milli.clamp(100, 1_024_000)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvBudget {
    pub memory: MemBudget,
    pub cpu: CpuBudget,
    pub max_processes: Option<u32>,
}

impl EnvBudget {
    pub fn host_default() -> Self {
        Self {
            memory: MemBudget::Percent(75),
            cpu: CpuBudget::Percent(80),
            max_processes: None,
        }
    }

    pub fn sandbox_default() -> Self {
        Self {
            memory: MemBudget::Percent(50),
            cpu: CpuBudget::Percent(50),
            max_processes: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommandBudget {
    pub memory: Option<MemBudget>,
    pub cpu: Option<CpuBudget>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceConfig {
    pub enabled: bool,
    pub host: EnvBudget,
    pub sandbox: EnvBudget,
    pub command: CommandBudget,
}

impl Default for ResourceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: EnvBudget::host_default(),
            sandbox: EnvBudget::sandbox_default(),
            command: CommandBudget::default(),
        }
    }
}

impl ResourceConfig {
    pub fn budget(&self, env: Environment) -> EnvBudget {
        match env {
            Environment::Host => self.host,
            Environment::Sandbox => self.sandbox,
        }
    }

    pub fn budget_mut(&mut self, env: Environment) -> &mut EnvBudget {
        match env {
            Environment::Host => &mut self.host,
            Environment::Sandbox => &mut self.sandbox,
        }
    }

    pub fn sandbox_container_limits(&self) -> ContainerLimits {
        self.sandbox_container_limits_for(MachineCapacity::detect())
    }

    pub fn sandbox_container_limits_for_daemon(
        &self,
        daemon: Option<DaemonCapacity>,
    ) -> ContainerLimits {
        let cap = daemon.map_or_else(MachineCapacity::detect, |d| MachineCapacity {
            total_mem_bytes: d.total_mem_bytes,
            total_cpus: d.total_cpus,
        });
        self.sandbox_container_limits_for(cap)
    }

    pub fn sandbox_container_limits_for(&self, cap: MachineCapacity) -> ContainerLimits {
        if !self.enabled {
            return ContainerLimits::default();
        }
        ContainerLimits {
            memory_bytes: Some(self.sandbox.memory.resolve(cap.total_mem_bytes)),
            cpu_milli: Some(self.sandbox.cpu.resolve(cap.total_cpus)),
            max_processes: self.sandbox.max_processes,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MachineCapacity {
    pub total_mem_bytes: u64,
    pub total_cpus: u32,
}

impl MachineCapacity {
    pub fn detect() -> Self {
        static DETECTED: OnceLock<MachineCapacity> = OnceLock::new();
        *DETECTED.get_or_init(|| {
            let total_cpus = std::thread::available_parallelism()
                .ok()
                .and_then(|n| u32::try_from(n.get()).ok())
                .filter(|&n| n > 0)
                .unwrap_or(4);
            let total_mem_bytes = detect_total_memory().unwrap_or(DEFAULT_FALLBACK_MEM);
            Self {
                total_mem_bytes,
                total_cpus,
            }
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostPressure {
    pub mem_pct: Option<u8>,
    pub cpu_pct: Option<u8>,
}

type PressureFuture = Pin<Box<dyn Future<Output = HostPressure> + Send>>;
type PressureProbe = Arc<dyn Fn() -> PressureFuture + Send + Sync>;
type StatusSink = Arc<dyn Fn(ResourceStatus) + Send + Sync>;

#[derive(Clone)]
pub struct Governor {
    inner: Arc<Inner>,
}

struct Inner {
    env: Environment,
    host_cap: MachineCapacity,
    runner: Option<Runner>,
    probe: PressureProbe,
    sink: Mutex<Option<StatusSink>>,
    state: Mutex<State>,
    wake: Notify,
}

struct State {
    cfg: ResourceConfig,
    env_cap: MachineCapacity,
    next_id: u64,
    active: HashMap<u64, Lease>,
    fg_queue: VecDeque<u64>,
    bg_queue: VecDeque<u64>,
    pressure: HostPressure,
    pressure_at: Option<Instant>,
    pressure_mem_at: Option<Instant>,
    pressure_cpu_at: Option<Instant>,
    monitor_running: bool,
    sandbox_mem_bytes: u64,
    sandbox_cpu_milli: u32,
    sandbox_procs: u32,
    sandbox_mem_limit: Option<u64>,
}

struct Lease {
    priority: Priority,
    reserved_mem: u64,
    reserved_cpu: u32,
    measured_mem: u64,
    measured_cpu: u32,
    processes: u32,
    pid: Option<u32>,
    breach: CancellationToken,
    breach_reason: Arc<Mutex<Option<String>>>,
}

pub struct Permit {
    gov: Option<Arc<Inner>>,
    id: u64,
    limits: Option<ProcessLimits>,
    breach: CancellationToken,
    breach_reason: Arc<Mutex<Option<String>>>,
    waited: Duration,
}

impl Permit {
    fn bypass() -> Self {
        Self {
            gov: None,
            id: 0,
            limits: None,
            breach: CancellationToken::new(),
            breach_reason: Arc::new(Mutex::new(None)),
            waited: Duration::ZERO,
        }
    }

    pub fn waited(&self) -> Duration {
        self.waited
    }

    pub fn breach_token(&self) -> CancellationToken {
        self.breach.clone()
    }

    pub fn is_breached(&self) -> bool {
        self.breach.is_cancelled()
    }

    pub fn breach_reason(&self) -> Option<String> {
        self.breach_reason
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn shell_control(&self) -> ShellControl {
        let Some(gov) = &self.gov else {
            return ShellControl::default();
        };
        let gov_clone = Arc::clone(gov);
        let id = self.id;
        ShellControl {
            on_spawn: Some(Arc::new(move |pid| {
                let mut st = gov_clone
                    .state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(lease) = st.active.get_mut(&id) {
                    lease.pid = Some(pid);
                }
            })),
            limits: self.limits,
            breach: Some(self.breach.clone()),
            breach_reason: Some(Arc::clone(&self.breach_reason)),
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let Some(gov) = self.gov.take() else {
            return;
        };
        let status = {
            let mut st = gov.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.active.remove(&self.id);
            if st.active.is_empty() {
                st.sandbox_mem_bytes = 0;
                st.sandbox_cpu_milli = 0;
                st.sandbox_procs = 0;
                st.sandbox_mem_limit = None;
            }
            snapshot_locked(&gov, &st)
        };
        gov.wake.notify_waiters();
        emit(&gov, status);
    }
}

struct QueueGuard {
    gov: Arc<Inner>,
    id: u64,
    priority: Priority,
    armed: bool,
}

impl Drop for QueueGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let status = {
            let mut st = self
                .gov
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let q = match self.priority {
                Priority::Foreground => &mut st.fg_queue,
                Priority::Background => &mut st.bg_queue,
            };
            q.retain(|&w| w != self.id);
            snapshot_locked(&self.gov, &st)
        };
        self.gov.wake.notify_waiters();
        emit(&self.gov, status);
    }
}

impl Governor {
    pub fn new(env: Environment, cfg: ResourceConfig, runner: Option<Runner>) -> Self {
        Self::new_with_env_cap(env, cfg, None, runner)
    }

    pub fn new_with_env_cap(
        env: Environment,
        cfg: ResourceConfig,
        env_cap: Option<MachineCapacity>,
        runner: Option<Runner>,
    ) -> Self {
        let host_cap = MachineCapacity::detect();
        let prev_cpu: Arc<Mutex<Option<[u64; 8]>>> = Arc::new(Mutex::new(None));
        Self::with_capacities_and_probe(
            env,
            cfg,
            host_cap,
            env_cap.unwrap_or(host_cap),
            runner,
            Arc::new(move || {
                let prev = Arc::clone(&prev_cpu);
                Box::pin(sample_host_pressure(prev))
            }),
        )
    }

    pub fn with_capacity_and_probe(
        env: Environment,
        cfg: ResourceConfig,
        cap: MachineCapacity,
        runner: Option<Runner>,
        probe: PressureProbe,
    ) -> Self {
        Self::with_capacities_and_probe(env, cfg, cap, cap, runner, probe)
    }

    pub fn with_capacities_and_probe(
        env: Environment,
        cfg: ResourceConfig,
        host_cap: MachineCapacity,
        env_cap: MachineCapacity,
        runner: Option<Runner>,
        probe: PressureProbe,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                env,
                host_cap,
                runner,
                probe,
                sink: Mutex::new(None),
                state: Mutex::new(State {
                    cfg,
                    env_cap,
                    next_id: 0,
                    active: HashMap::new(),
                    fg_queue: VecDeque::new(),
                    bg_queue: VecDeque::new(),
                    pressure: HostPressure::default(),
                    pressure_at: None,
                    pressure_mem_at: None,
                    pressure_cpu_at: None,
                    monitor_running: false,
                    sandbox_mem_bytes: 0,
                    sandbox_cpu_milli: 0,
                    sandbox_procs: 0,
                    sandbox_mem_limit: None,
                }),
                wake: Notify::new(),
            }),
        }
    }

    pub fn env_capacity(&self) -> MachineCapacity {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .env_cap
    }

    pub fn set_sink(&self, sink: StatusSink) {
        *self
            .inner
            .sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(sink);
    }

    pub fn environment(&self) -> Environment {
        self.inner.env
    }

    pub fn config(&self) -> ResourceConfig {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cfg
    }

    pub fn update_config(&self, cfg: ResourceConfig) -> ResourceStatus {
        let (status, spawn_monitor) = {
            let mut st = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            st.cfg = cfg;
            let spawn = st.cfg.enabled
                && !st.active.is_empty()
                && !st.monitor_running
                && tokio::runtime::Handle::try_current().is_ok();
            if spawn {
                st.monitor_running = true;
            }
            (snapshot_locked(&self.inner, &st), spawn)
        };
        if spawn_monitor {
            start_monitor(Arc::clone(&self.inner));
        }
        self.inner.wake.notify_waiters();
        emit(&self.inner, status.clone());
        status
    }

    pub fn settings(&self, persisted: bool) -> ResourceSettings {
        let st = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let budget = st.cfg.budget(self.inner.env);
        ResourceSettings {
            enabled: st.cfg.enabled,
            environment: self.inner.env.as_str().to_owned(),
            memory: budget.memory.to_string(),
            cpu: budget.cpu.to_string(),
            max_processes: budget.max_processes,
            persisted,
            status: Some(snapshot_locked(&self.inner, &st)),
        }
    }

    pub fn status(&self) -> ResourceStatus {
        let st = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        snapshot_locked(&self.inner, &st)
    }

    pub fn is_enabled(&self) -> bool {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cfg
            .enabled
    }

    pub fn try_acquire(&self, priority: Priority) -> Option<Permit> {
        let (permit, status, spawn_monitor) = {
            let mut st = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !st.cfg.enabled {
                return Some(Permit::bypass());
            }
            if !queue_allows_immediate(&st, priority) {
                return None;
            }
            let (req_mem, req_cpu, limits) = command_request(&self.inner, &st);
            if !can_admit(&self.inner, &st, req_mem, req_cpu) {
                return None;
            }
            let (permit, spawn) = admit_locked(
                &self.inner,
                &mut st,
                priority,
                req_mem,
                req_cpu,
                limits,
                Duration::ZERO,
            );
            (permit, snapshot_locked(&self.inner, &st), spawn)
        };
        if spawn_monitor {
            start_monitor(Arc::clone(&self.inner));
        }
        emit(&self.inner, status);
        Some(permit)
    }

    pub async fn try_acquire_fresh(
        &self,
        priority: Priority,
        cancel: &CancellationToken,
    ) -> Result<Option<Permit>, ToolError> {
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        if !self.is_enabled() {
            return Ok(Some(Permit::bypass()));
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(ToolError::Cancelled),
            () = self.refresh_pressure_if_stale() => {}
        }
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        Ok(self.try_acquire(priority))
    }

    pub async fn acquire<F>(
        &self,
        priority: Priority,
        cancel: &CancellationToken,
        mut on_queued: F,
    ) -> Result<Permit, ToolError>
    where
        F: FnMut(String),
    {
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        if !self.is_enabled() {
            return Ok(Permit::bypass());
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(ToolError::Cancelled),
            () = self.refresh_pressure_if_stale() => {}
        }
        if cancel.is_cancelled() {
            return Err(ToolError::Cancelled);
        }
        if let Some(permit) = self.try_acquire(priority) {
            return Ok(permit);
        }

        let started = Instant::now();
        let (waiter_id, status, reason) = {
            let mut st = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if cancel.is_cancelled() {
                return Err(ToolError::Cancelled);
            }
            if !st.cfg.enabled {
                return Ok(Permit::bypass());
            }
            if queue_allows_immediate(&st, priority) {
                let (req_mem, req_cpu, limits) = command_request(&self.inner, &st);
                if can_admit(&self.inner, &st, req_mem, req_cpu) {
                    let (permit, spawn) = admit_locked(
                        &self.inner,
                        &mut st,
                        priority,
                        req_mem,
                        req_cpu,
                        limits,
                        Duration::ZERO,
                    );
                    let status = snapshot_locked(&self.inner, &st);
                    drop(st);
                    if spawn {
                        start_monitor(Arc::clone(&self.inner));
                    }
                    emit(&self.inner, status);
                    return Ok(permit);
                }
            }
            st.next_id += 1;
            let id = st.next_id;
            match priority {
                Priority::Foreground => st.fg_queue.push_back(id),
                Priority::Background => st.bg_queue.push_back(id),
            }
            let reason = queue_reason(&self.inner, &st);
            let status = snapshot_locked(&self.inner, &st);
            (id, status, reason)
        };
        let mut guard = QueueGuard {
            gov: Arc::clone(&self.inner),
            id: waiter_id,
            priority,
            armed: true,
        };
        emit(&self.inner, status);
        on_queued(reason);

        loop {
            let notified = self.inner.wake.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut st = self
                    .inner
                    .state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if cancel.is_cancelled() {
                    remove_waiter(&mut st, priority, waiter_id);
                    guard.armed = false;
                    let status = snapshot_locked(&self.inner, &st);
                    drop(st);
                    self.inner.wake.notify_waiters();
                    emit(&self.inner, status);
                    return Err(ToolError::Cancelled);
                }
                if !st.cfg.enabled {
                    remove_waiter(&mut st, priority, waiter_id);
                    guard.armed = false;
                    let status = snapshot_locked(&self.inner, &st);
                    drop(st);
                    self.inner.wake.notify_waiters();
                    emit(&self.inner, status);
                    return Ok(Permit::bypass());
                }
                if is_next_waiter(&st, priority, waiter_id) {
                    let (req_mem, req_cpu, limits) = command_request(&self.inner, &st);
                    if can_admit(&self.inner, &st, req_mem, req_cpu) {
                        remove_waiter(&mut st, priority, waiter_id);
                        guard.armed = false;
                        let (permit, spawn) = admit_locked(
                            &self.inner,
                            &mut st,
                            priority,
                            req_mem,
                            req_cpu,
                            limits,
                            started.elapsed(),
                        );
                        let status = snapshot_locked(&self.inner, &st);
                        drop(st);
                        if spawn {
                            start_monitor(Arc::clone(&self.inner));
                        }
                        self.inner.wake.notify_waiters();
                        emit(&self.inner, status);
                        return Ok(permit);
                    }
                }
            }
            tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(ToolError::Cancelled),
                () = &mut notified => {}
                () = tokio::time::sleep(QUEUE_RECHECK) => {
                    tokio::select! {
                        biased;
                        () = cancel.cancelled() => return Err(ToolError::Cancelled),
                        () = self.refresh_pressure_if_stale() => {}
                    }
                }
            }
        }
    }

    async fn refresh_pressure_if_stale(&self) {
        let stale = {
            let st = self
                .inner
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            st.pressure_at.is_none_or(|at| at.elapsed() >= PRESSURE_TTL)
        };
        if !stale {
            return;
        }
        let sample = (self.inner.probe)().await;
        let mut st = self
            .inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        apply_pressure_sample(&mut st, sample, Instant::now());
    }
}

fn queue_allows_immediate(st: &State, priority: Priority) -> bool {
    match priority {
        Priority::Foreground => st.fg_queue.is_empty(),
        Priority::Background => st.fg_queue.is_empty() && st.bg_queue.is_empty(),
    }
}

fn is_next_waiter(st: &State, priority: Priority, id: u64) -> bool {
    match priority {
        Priority::Foreground => st.fg_queue.front().is_some_and(|&w| w == id),
        Priority::Background => {
            st.fg_queue.is_empty() && st.bg_queue.front().is_some_and(|&w| w == id)
        }
    }
}

fn remove_waiter(st: &mut State, priority: Priority, id: u64) {
    let q = match priority {
        Priority::Foreground => &mut st.fg_queue,
        Priority::Background => &mut st.bg_queue,
    };
    q.retain(|&w| w != id);
}

fn apply_pressure_sample(st: &mut State, sample: HostPressure, now: Instant) {
    if let Some(m) = sample.mem_pct {
        st.pressure.mem_pct = Some(m);
        st.pressure_mem_at = Some(now);
    } else if st
        .pressure_mem_at
        .is_none_or(|at| now.saturating_duration_since(at) >= PRESSURE_CARRY_MAX)
    {
        st.pressure.mem_pct = None;
    }
    if let Some(c) = sample.cpu_pct {
        st.pressure.cpu_pct = Some(c);
        st.pressure_cpu_at = Some(now);
    } else if st
        .pressure_cpu_at
        .is_none_or(|at| now.saturating_duration_since(at) >= PRESSURE_CARRY_MAX)
    {
        st.pressure.cpu_pct = None;
    }
    st.pressure_at = Some(now);
}

fn fresh_pressure(st: &State) -> HostPressure {
    let fresh = st
        .pressure_at
        .is_some_and(|at| at.elapsed() < PRESSURE_STALE);
    if fresh {
        st.pressure
    } else {
        HostPressure::default()
    }
}

fn env_limits(gov: &Inner, st: &State) -> (u64, u32, Option<u32>) {
    let budget = st.cfg.budget(gov.env);
    let mut mem = budget.memory.resolve(st.env_cap.total_mem_bytes);
    if gov.env == Environment::Sandbox
        && let Some(lim) = st.sandbox_mem_limit
        && lim >= MIN_MEM_BYTES
    {
        mem = mem.min(lim);
    }
    (
        mem,
        budget.cpu.resolve(st.env_cap.total_cpus),
        budget.max_processes,
    )
}

fn command_request(gov: &Inner, st: &State) -> (u64, u32, Option<ProcessLimits>) {
    let (env_mem, env_cpu, max_procs) = env_limits(gov, st);
    let default_mem = (env_mem / 4).clamp(256 * MIB, 2 * GIB).min(env_mem);
    let req_mem = st.cfg.command.memory.map_or(default_mem, |m| {
        m.resolve(st.env_cap.total_mem_bytes).min(env_mem)
    });
    let req_cpu = st.cfg.command.cpu.map_or_else(
        || 1000.min(env_cpu),
        |c| c.resolve(st.env_cap.total_cpus).min(env_cpu),
    );
    let limits = ProcessLimits {
        memory_bytes: st
            .cfg
            .command
            .memory
            .map(|m| m.resolve(st.env_cap.total_mem_bytes).min(env_mem))
            .or(Some(env_mem)),
        cpu_milli: st
            .cfg
            .command
            .cpu
            .map(|c| c.resolve(st.env_cap.total_cpus).min(env_cpu)),
        max_processes: max_procs,
    };
    (req_mem, req_cpu, (!limits.is_empty()).then_some(limits))
}

fn env_usage_locked(gov: &Inner, st: &State) -> (u64, u32, u32) {
    let mut mem = 0_u64;
    let mut cpu = 0_u32;
    let mut procs = 0_u32;
    for lease in st.active.values() {
        mem = mem.saturating_add(lease.reserved_mem.max(lease.measured_mem));
        cpu = cpu.saturating_add(lease.reserved_cpu.max(lease.measured_cpu));
        procs = procs.saturating_add(lease.processes.max(1));
    }
    if gov.env == Environment::Sandbox {
        mem = mem.max(st.sandbox_mem_bytes);
        cpu = cpu.max(st.sandbox_cpu_milli);
        procs = procs.max(st.sandbox_procs);
    }
    (mem, cpu, procs)
}

fn machine_ceilings(gov: &Inner, cfg: &ResourceConfig) -> (u8, u8) {
    let mem_pct = match cfg.host.memory {
        MemBudget::Percent(p) => p.clamp(10, 95),
        MemBudget::Bytes(b) => {
            let host_mem = MemBudget::Bytes(b).resolve(gov.host_cap.total_mem_bytes);
            ((u128::from(host_mem) * 100) / u128::from(gov.host_cap.total_mem_bytes.max(1)))
                .clamp(75, 95) as u8
        }
    };
    let cpu_pct = match cfg.host.cpu {
        CpuBudget::Percent(p) => p.clamp(10, 100),
        CpuBudget::MilliCores(m) => {
            let host_cpu = CpuBudget::MilliCores(m).resolve(gov.host_cap.total_cpus);
            let total_cpu_milli = u64::from(gov.host_cap.total_cpus.max(1)) * 1000;
            ((u64::from(host_cpu) * 100) / total_cpu_milli.max(1)).clamp(80, 100) as u8
        }
    };
    (mem_pct, cpu_pct)
}

fn can_admit(gov: &Inner, st: &State, req_mem: u64, req_cpu: u32) -> bool {
    if st.active.is_empty() {
        return true;
    }
    let (env_mem, env_cpu, max_procs) = env_limits(gov, st);
    let (used_mem, used_cpu, used_procs) = env_usage_locked(gov, st);
    if used_mem.saturating_add(req_mem) > env_mem {
        return false;
    }
    if used_cpu.saturating_add(req_cpu) > env_cpu {
        return false;
    }
    if let Some(max_p) = max_procs
        && used_procs.saturating_add(1) > max_p
    {
        return false;
    }
    let pressure = fresh_pressure(st);
    let (mem_ceil, cpu_ceil) = machine_ceilings(gov, &st.cfg);
    if let Some(p) = pressure.mem_pct
        && p >= mem_ceil
    {
        return false;
    }
    if let Some(p) = pressure.cpu_pct
        && p >= cpu_ceil
    {
        return false;
    }
    true
}

fn queue_reason(gov: &Inner, st: &State) -> String {
    let (env_mem, env_cpu, max_procs) = env_limits(gov, st);
    let (used_mem, used_cpu, used_procs) = env_usage_locked(gov, st);
    let (mem_ceil, cpu_ceil) = machine_ceilings(gov, &st.cfg);
    let pressure = fresh_pressure(st);
    let queued = st.fg_queue.len() + st.bg_queue.len();
    let active = st.active.len();
    if let Some(p) = pressure.mem_pct
        && p >= mem_ceil
    {
        return format!("host memory {p}% >= {mem_ceil}% ({active} running, {queued} queued)");
    }
    if let Some(p) = pressure.cpu_pct
        && p >= cpu_ceil
    {
        return format!("host cpu {p}% >= {cpu_ceil}% ({active} running, {queued} queued)");
    }
    if let Some(max_p) = max_procs
        && used_procs.saturating_add(1) > max_p
    {
        return format!(
            "{} processes {used_procs}/{max_p} ({active} running, {queued} queued)",
            gov.env.as_str()
        );
    }
    format!(
        "{} mem {}/{}, cpu {:.1}/{:.1} ({active} running, {queued} queued)",
        gov.env.as_str(),
        format_bytes(used_mem),
        format_bytes(env_mem),
        f64::from(used_cpu) / 1000.0,
        f64::from(env_cpu) / 1000.0,
    )
}

fn admit_locked(
    gov: &Arc<Inner>,
    st: &mut State,
    priority: Priority,
    req_mem: u64,
    req_cpu: u32,
    limits: Option<ProcessLimits>,
    waited: Duration,
) -> (Permit, bool) {
    st.next_id += 1;
    let id = st.next_id;
    let breach = CancellationToken::new();
    let breach_reason = Arc::new(Mutex::new(None));
    st.active.insert(
        id,
        Lease {
            priority,
            reserved_mem: req_mem,
            reserved_cpu: req_cpu,
            measured_mem: 0,
            measured_cpu: 0,
            processes: 1,
            pid: None,
            breach: breach.clone(),
            breach_reason: Arc::clone(&breach_reason),
        },
    );
    let spawn = !st.monitor_running && tokio::runtime::Handle::try_current().is_ok();
    if spawn {
        st.monitor_running = true;
    }
    (
        Permit {
            gov: Some(Arc::clone(gov)),
            id,
            limits,
            breach,
            breach_reason,
            waited,
        },
        spawn,
    )
}

fn snapshot_locked(gov: &Inner, st: &State) -> ResourceStatus {
    let (mem_limit_bytes, cpu_limit_milli, _) = env_limits(gov, st);
    let (mem_used_bytes, cpu_used_milli, _) = env_usage_locked(gov, st);
    let q_fg = u32::try_from(st.fg_queue.len()).unwrap_or(u32::MAX);
    let q_bg = u32::try_from(st.bg_queue.len()).unwrap_or(u32::MAX);
    ResourceStatus {
        enabled: st.cfg.enabled,
        environment: gov.env.as_str().to_owned(),
        active: u32::try_from(st.active.len()).unwrap_or(u32::MAX),
        queued: q_fg.saturating_add(q_bg),
        queued_foreground: q_fg,
        queued_background: q_bg,
        mem_used_bytes,
        mem_limit_bytes,
        cpu_used_milli,
        cpu_limit_milli,
        host_mem_pct: st.pressure.mem_pct,
        host_cpu_pct: st.pressure.cpu_pct,
        total_mem_bytes: st.env_cap.total_mem_bytes,
        total_cpus: st.env_cap.total_cpus,
    }
}

fn breach_lease(lease: &Lease, reason: String) {
    if lease.breach.is_cancelled() {
        return;
    }
    *lease
        .breach_reason
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(reason);
    lease.breach.cancel();
}

fn enforce_aggregate_limits(
    gov: &Inner,
    st: &mut State,
    env_mem_limit: u64,
    max_procs: Option<u32>,
) {
    if gov.env == Environment::Sandbox {
        if st.sandbox_mem_bytes > env_mem_limit {
            let reason = format!(
                "sandbox exceeded memory budget (used {} > limit {})",
                format_bytes(st.sandbox_mem_bytes),
                format_bytes(env_mem_limit)
            );
            if let Some(victim) = st
                .active
                .iter()
                .filter(|(_, l)| !l.breach.is_cancelled())
                .max_by_key(|(id, l)| (l.priority == Priority::Background, **id))
                .map(|(&id, _)| id)
                && let Some(lease) = st.active.get(&victim)
            {
                breach_lease(lease, reason);
            }
        } else if let Some(max_p) = max_procs
            && st.sandbox_procs > max_p
        {
            let reason = format!(
                "sandbox exceeded process limit ({} > {max_p})",
                st.sandbox_procs
            );
            if let Some(victim) = st
                .active
                .iter()
                .filter(|(_, l)| !l.breach.is_cancelled())
                .max_by_key(|(id, l)| (l.priority == Priority::Background, **id))
                .map(|(&id, _)| id)
                && let Some(lease) = st.active.get(&victim)
            {
                breach_lease(lease, reason);
            }
        }
        return;
    }

    let mut total_mem: u64 = st
        .active
        .values()
        .filter(|l| !l.breach.is_cancelled())
        .map(|l| l.measured_mem)
        .fold(0, u64::saturating_add);
    while total_mem > env_mem_limit {
        let Some(victim) = st
            .active
            .iter()
            .filter(|(_, l)| !l.breach.is_cancelled() && l.measured_mem > 0)
            .max_by_key(|(id, l)| (l.priority == Priority::Background, l.measured_mem, **id))
            .map(|(&id, _)| id)
        else {
            break;
        };
        let Some(lease) = st.active.get(&victim) else {
            break;
        };
        let reason = format!(
            "environment exceeded memory budget (used {} > limit {})",
            format_bytes(total_mem),
            format_bytes(env_mem_limit)
        );
        total_mem = total_mem.saturating_sub(lease.measured_mem);
        breach_lease(lease, reason);
    }

    if let Some(max_p) = max_procs {
        let mut total_procs: u32 = st
            .active
            .values()
            .filter(|l| !l.breach.is_cancelled())
            .map(|l| l.processes)
            .fold(0, u32::saturating_add);
        while total_procs > max_p {
            let Some(victim) = st
                .active
                .iter()
                .filter(|(_, l)| !l.breach.is_cancelled())
                .max_by_key(|(id, l)| (l.priority == Priority::Background, l.processes, **id))
                .map(|(&id, _)| id)
            else {
                break;
            };
            let Some(lease) = st.active.get(&victim) else {
                break;
            };
            let reason = format!("environment exceeded process limit ({total_procs} > {max_p})");
            total_procs = total_procs.saturating_sub(lease.processes);
            breach_lease(lease, reason);
        }
    }
}

fn emit(gov: &Inner, status: ResourceStatus) {
    let sink = gov
        .sink
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(sink) = sink {
        sink(status);
    }
}

fn start_monitor(gov: Arc<Inner>) {
    tokio::spawn(async move {
        let mut last_status: Option<ResourceStatus> = None;
        let mut tick = 0_u64;
        loop {
            tokio::time::sleep(MONITOR_INTERVAL).await;
            tick = tick.wrapping_add(1);
            let (pids, runner) = {
                let mut st = gov.state.lock().unwrap_or_else(PoisonError::into_inner);
                if !st.cfg.enabled || st.active.is_empty() {
                    if st.active.is_empty() {
                        st.sandbox_mem_bytes = 0;
                        st.sandbox_cpu_milli = 0;
                        st.sandbox_procs = 0;
                        st.sandbox_mem_limit = None;
                    }
                    st.monitor_running = false;
                    return;
                }
                let pids: Vec<(u64, u32)> = st
                    .active
                    .iter()
                    .filter_map(|(&id, l)| l.pid.map(|p| (id, p)))
                    .collect();
                (pids, gov.runner.clone())
            };
            let pressure = (gov.probe)().await;
            let raw_pids: Vec<u32> = pids.iter().map(|&(_, p)| p).collect();
            let tree = if gov.env == Environment::Host && !raw_pids.is_empty() {
                plasma_tools::sample_process_groups(&raw_pids).await
            } else {
                HashMap::new()
            };
            let sandbox_stats = if gov.env == Environment::Sandbox && tick.is_multiple_of(2) {
                match runner {
                    Some(r) => r.stats_async(DOCKER_STATS_TIMEOUT).await,
                    None => None,
                }
            } else {
                None
            };
            let (status, has_waiters) = {
                let mut st = gov.state.lock().unwrap_or_else(PoisonError::into_inner);
                if !st.cfg.enabled || st.active.is_empty() {
                    if st.active.is_empty() {
                        st.sandbox_mem_bytes = 0;
                        st.sandbox_cpu_milli = 0;
                        st.sandbox_procs = 0;
                        st.sandbox_mem_limit = None;
                    }
                    st.monitor_running = false;
                    return;
                }
                apply_pressure_sample(&mut st, pressure, Instant::now());
                if let Some(cs) = sandbox_stats {
                    st.sandbox_mem_bytes = cs.memory_bytes;
                    st.sandbox_cpu_milli = cs.cpu_milli;
                    st.sandbox_procs = cs.processes;
                    st.sandbox_mem_limit = cs.memory_limit_bytes;
                }
                let (env_mem_limit, _, max_procs) = env_limits(&gov, &st);
                let cmd_mem_limit = st
                    .cfg
                    .command
                    .memory
                    .map(|m| m.resolve(st.env_cap.total_mem_bytes).min(env_mem_limit));
                for (id, pid) in &pids {
                    let Some(usage) = tree.get(pid) else {
                        continue;
                    };
                    let Some(lease) = st.active.get_mut(id) else {
                        continue;
                    };
                    lease.measured_mem = usage.memory_bytes;
                    lease.measured_cpu = usage.cpu_milli;
                    lease.processes = usage.processes.max(1);
                    let limit = cmd_mem_limit.unwrap_or(env_mem_limit);
                    if usage.memory_bytes > limit && !lease.breach.is_cancelled() {
                        breach_lease(
                            lease,
                            format!(
                                "command exceeded memory budget (used {} > limit {})",
                                format_bytes(usage.memory_bytes),
                                format_bytes(limit)
                            ),
                        );
                    } else if let Some(max_p) = max_procs
                        && usage.processes > max_p
                        && !lease.breach.is_cancelled()
                    {
                        breach_lease(
                            lease,
                            format!(
                                "command exceeded process limit ({} > {max_p})",
                                usage.processes
                            ),
                        );
                    }
                }
                enforce_aggregate_limits(&gov, &mut st, env_mem_limit, max_procs);
                (
                    snapshot_locked(&gov, &st),
                    !st.fg_queue.is_empty() || !st.bg_queue.is_empty(),
                )
            };
            if has_waiters {
                gov.wake.notify_waiters();
            }
            if last_status.as_ref() != Some(&status) {
                last_status = Some(status.clone());
                emit(&gov, status);
            }
        }
    });
}

fn parse_size_bytes(s: &str) -> Option<u64> {
    let split = s
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(s.len());
    if split == 0 {
        return None;
    }
    let num = s[..split].parse::<f64>().ok()?;
    if !num.is_finite() || num <= 0.0 {
        return None;
    }
    let unit = s[split..].trim().to_ascii_lowercase();
    let mult: f64 = match unit.as_str() {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => KIB as f64,
        "m" | "mb" | "mib" => MIB as f64,
        "g" | "gb" | "gib" => GIB as f64,
        "t" | "tb" | "tib" => TIB as f64,
        _ => return None,
    };
    let val = (num * mult).round();
    if val > u64::MAX as f64 {
        return None;
    }
    Some(val as u64)
}

fn format_bytes_exact(bytes: u64) -> String {
    if bytes >= TIB && bytes.is_multiple_of(TIB) {
        format!("{}TiB", bytes / TIB)
    } else if bytes >= GIB && bytes.is_multiple_of(GIB) {
        format!("{}GiB", bytes / GIB)
    } else if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{}MiB", bytes / MIB)
    } else if bytes >= KIB && bytes.is_multiple_of(KIB) {
        format!("{}KiB", bytes / KIB)
    } else {
        format!("{bytes}B")
    }
}

pub fn format_bytes(bytes: u64) -> String {
    if bytes >= TIB && bytes.is_multiple_of(TIB) {
        format!("{}TiB", bytes / TIB)
    } else if bytes >= GIB && bytes.is_multiple_of(GIB) {
        format!("{}GiB", bytes / GIB)
    } else if bytes >= GIB {
        let g = bytes as f64 / GIB as f64;
        format!("{g:.1}GiB").replace(".0GiB", "GiB")
    } else if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{}MiB", bytes / MIB)
    } else if bytes >= MIB {
        let m = bytes as f64 / MIB as f64;
        format!("{m:.0}MiB")
    } else {
        format!("{}KiB", bytes.div_ceil(KIB))
    }
}

fn detect_total_memory() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                let kib = rest.split_whitespace().next()?.parse::<u64>().ok()?;
                return kib.checked_mul(KIB).filter(|&b| b > 0);
            }
        }
        None
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|&b| b > 0)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        None
    }
}

async fn sample_host_pressure(prev_cpu: Arc<Mutex<Option<[u64; 8]>>>) -> HostPressure {
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let _ = &prev_cpu;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mem_pct = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| parse_linux_mem_pct(&s));
        let cpu_pct = std::fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| parse_linux_cpu_ticks(&s))
            .and_then(|now| {
                let mut prev = prev_cpu.lock().unwrap_or_else(PoisonError::into_inner);
                let out = prev.and_then(|before| linux_cpu_delta(before, now));
                *prev = Some(now);
                out
            });
        HostPressure { mem_pct, cpu_pct }
    }
    #[cfg(target_os = "macos")]
    {
        let cap = MachineCapacity::detect();
        let vm = tokio::time::timeout(
            Duration::from_millis(1500),
            tokio::process::Command::new("/usr/bin/vm_stat")
                .env("LC_ALL", "C")
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .output(),
        );
        let ps = tokio::time::timeout(
            Duration::from_millis(1500),
            tokio::process::Command::new("/bin/ps")
                .args(["-A", "-o", "%cpu="])
                .env("LC_ALL", "C")
                .stdin(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .output(),
        );
        let (vm_res, ps_res) = tokio::join!(vm, ps);
        let mem_pct = vm_res
            .ok()
            .and_then(Result::ok)
            .filter(|o| o.status.success())
            .and_then(|o| {
                parse_macos_vm_pct(&String::from_utf8_lossy(&o.stdout), cap.total_mem_bytes)
            });
        let cpu_pct = ps_res
            .ok()
            .and_then(Result::ok)
            .filter(|o| o.status.success())
            .and_then(|o| parse_macos_cpu_pct(&String::from_utf8_lossy(&o.stdout), cap.total_cpus));
        HostPressure { mem_pct, cpu_pct }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos")))]
    {
        HostPressure::default()
    }
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "android", test)),
    expect(
        dead_code,
        reason = "Linux proc stat parser also exercised by unit tests on all targets"
    )
)]
fn parse_linux_cpu_ticks(output: &str) -> Option<[u64; 8]> {
    let mut fields = output.lines().next()?.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let mut ticks = [0; 8];
    for tick in &mut ticks {
        *tick = fields.next()?.parse().ok()?;
    }
    Some(ticks)
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "android", test)),
    expect(
        dead_code,
        reason = "Linux proc stat delta also exercised by unit tests on all targets"
    )
)]
fn linux_cpu_delta(before: [u64; 8], after: [u64; 8]) -> Option<u8> {
    let mut total = 0_u64;
    let mut idle = 0_u64;
    for (index, (b, a)) in before.into_iter().zip(after).enumerate() {
        let delta = a.checked_sub(b)?;
        total = total.checked_add(delta)?;
        if index == 3 || index == 4 {
            idle = idle.checked_add(delta)?;
        }
    }
    if total == 0 {
        return None;
    }
    let busy = total.checked_sub(idle)?;
    let pct = ((u128::from(busy) * 100 + u128::from(total) / 2) / u128::from(total)).min(100);
    u8::try_from(pct).ok()
}

#[cfg_attr(
    not(any(target_os = "linux", target_os = "android", test)),
    expect(
        dead_code,
        reason = "Linux meminfo parser also exercised by unit tests on all targets"
    )
)]
fn parse_linux_mem_pct(s: &str) -> Option<u8> {
    let mut total: Option<u64> = None;
    let mut avail: Option<u64> = None;
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total = rest.split_whitespace().next()?.parse::<u64>().ok();
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail = rest.split_whitespace().next()?.parse::<u64>().ok();
        }
        if total.is_some() && avail.is_some() {
            break;
        }
    }
    let total = total.filter(|&t| t > 0)?;
    let avail = avail?.min(total);
    let pct = ((total - avail).saturating_mul(100)) / total;
    u8::try_from(pct.min(100)).ok()
}

#[cfg_attr(
    not(any(target_os = "macos", test)),
    expect(
        dead_code,
        reason = "macOS parsers also exercised by unit tests on all targets"
    )
)]
fn parse_macos_vm_pct(s: &str, total_bytes: u64) -> Option<u8> {
    if total_bytes == 0 {
        return None;
    }
    let page_size = s
        .lines()
        .next()?
        .strip_prefix("Mach Virtual Memory Statistics: (page size of ")?
        .strip_suffix(" bytes)")?
        .parse::<u64>()
        .ok()?;
    if !page_size.is_power_of_two() || !(1024..=65536).contains(&page_size) {
        return None;
    }
    let count = |name: &str| {
        s.lines()
            .find_map(|line| line.strip_prefix(name))?
            .trim()
            .strip_suffix('.')?
            .parse::<u64>()
            .ok()
    };
    let to_pct = |used: u128| {
        let pct = ((used.saturating_mul(100) + u128::from(total_bytes) / 2)
            / u128::from(total_bytes))
        .min(100);
        u8::try_from(pct).ok()
    };
    if let (Some(anonymous), Some(wired), Some(compressed)) = (
        count("Anonymous pages:"),
        count("Pages wired down:"),
        count("Pages occupied by compressor:"),
    ) {
        let purgeable = count("Pages purgeable:").unwrap_or(0);
        let app = anonymous.saturating_sub(purgeable);
        let used = u128::from(app.saturating_add(wired).saturating_add(compressed))
            .saturating_mul(u128::from(page_size))
            .min(u128::from(total_bytes));
        return to_pct(used);
    }
    let available = u128::from(
        count("Pages free:")?
            .checked_add(count("Pages inactive:")?)?
            .checked_add(count("Pages speculative:")?)?,
    )
    .saturating_mul(u128::from(page_size));
    to_pct(u128::from(total_bytes).saturating_sub(available))
}

#[cfg_attr(
    not(any(target_os = "macos", test)),
    expect(
        dead_code,
        reason = "macOS parsers also exercised by unit tests on all targets"
    )
)]
fn parse_macos_cpu_pct(s: &str, cpus: u32) -> Option<u8> {
    if cpus == 0 {
        return None;
    }
    let mut sum = 0.0_f64;
    let mut seen = false;
    for token in s.split_whitespace() {
        let v = token.parse::<f64>().ok()?;
        if !v.is_finite() || v < 0.0 {
            return None;
        }
        sum += v;
        seen = true;
    }
    seen.then(|| (sum / f64::from(cpus)).clamp(0.0, 100.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    fn test_gov(
        env: Environment,
        cfg: ResourceConfig,
        cap: MachineCapacity,
        mem_pct: Arc<AtomicU8>,
    ) -> Governor {
        Governor::with_capacity_and_probe(
            env,
            cfg,
            cap,
            None,
            Arc::new(move || {
                let p = mem_pct.load(Ordering::Relaxed);
                Box::pin(async move {
                    HostPressure {
                        mem_pct: (p > 0).then_some(p),
                        cpu_pct: None,
                    }
                })
            }),
        )
    }

    #[test]
    fn budgets_parse_validate_clamp_and_format() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!("75%".parse::<MemBudget>()?, MemBudget::Percent(75));
        assert_eq!("8GiB".parse::<MemBudget>()?, MemBudget::Bytes(8 * GIB));
        assert_eq!("512M".parse::<MemBudget>()?, MemBudget::Bytes(512 * MIB));
        assert!("5%".parse::<MemBudget>().is_err());
        assert!("99%".parse::<MemBudget>().is_err());
        assert!("1MiB".parse::<MemBudget>().is_err());

        assert_eq!("80%".parse::<CpuBudget>()?, CpuBudget::Percent(80));
        assert_eq!("4".parse::<CpuBudget>()?, CpuBudget::MilliCores(4000));
        assert_eq!("1.5".parse::<CpuBudget>()?, CpuBudget::MilliCores(1500));
        assert!("5%".parse::<CpuBudget>().is_err());
        assert!("0".parse::<CpuBudget>().is_err());

        let small = MachineCapacity {
            total_mem_bytes: 4 * GIB,
            total_cpus: 2,
        };
        assert_eq!(
            MemBudget::Bytes(8 * GIB).resolve(small.total_mem_bytes),
            4 * GIB
        );
        assert_eq!(CpuBudget::MilliCores(4000).resolve(small.total_cpus), 2000);
        assert_eq!(CpuBudget::MilliCores(4000).toml_literal(), "4");
        assert_eq!(CpuBudget::MilliCores(1500).toml_literal(), "1.5");
        assert_eq!(CpuBudget::MilliCores(1125).toml_literal(), "1.125");
        assert_eq!(
            CpuBudget::MilliCores(1125)
                .to_string()
                .parse::<CpuBudget>()?,
            CpuBudget::MilliCores(1125)
        );
        assert_eq!(CpuBudget::Percent(80).toml_literal(), "\"80%\"");
        assert_eq!(MemBudget::Bytes(8 * GIB).to_string(), "8GiB");
        assert_eq!(MemBudget::Bytes(1500 * MIB).to_string(), "1500MiB");
        assert_eq!(MemBudget::Bytes(1500 * MIB).toml_literal(), "\"1500MiB\"");
        assert_eq!(
            MemBudget::Bytes(1500 * MIB)
                .to_string()
                .parse::<MemBudget>()?,
            MemBudget::Bytes(1500 * MIB)
        );
        assert_eq!(
            parse_linux_mem_pct("MemTotal: 16000 kB\nMemAvailable: 4000 kB\n"),
            Some(75)
        );
        let before = parse_linux_cpu_ticks("cpu 100 10 30 400 10 5 5 0 0 0\n")
            .ok_or("missing before ticks")?;
        let after = parse_linux_cpu_ticks("cpu 120 10 40 460 20 5 5 0 0 0\n")
            .ok_or("missing after ticks")?;
        assert_eq!(linux_cpu_delta(before, after), Some(30));
        assert_eq!(parse_macos_cpu_pct("50.0\n150.0\n", 4), Some(50));
        assert_eq!(
            parse_macos_vm_pct(
                "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nAnonymous pages: 250.\nPages purgeable: 50.\nPages wired down: 200.\nPages occupied by compressor: 100.\n",
                1000 * 16384
            ),
            Some(50)
        );
        assert_eq!(
            parse_macos_vm_pct(
                "Pages wired down: 200.\nAnonymous pages: 200.\nPages occupied by compressor: 100.\n",
                1000 * 16384
            ),
            None
        );
        Ok(())
    }

    #[tokio::test]
    async fn disabled_governor_admits_without_queuing() -> Result<(), Box<dyn std::error::Error>> {
        let gov = test_gov(
            Environment::Host,
            ResourceConfig::default(),
            MachineCapacity {
                total_mem_bytes: 2 * GIB,
                total_cpus: 1,
            },
            Arc::new(AtomicU8::new(95)),
        );
        let cancel = CancellationToken::new();
        let mut queued = false;
        let _p1 = gov
            .acquire(Priority::Background, &cancel, |_| queued = true)
            .await?;
        let _p2 = gov
            .acquire(Priority::Background, &cancel, |_| queued = true)
            .await?;
        assert!(!queued);
        assert_eq!(gov.status().active, 0);
        Ok(())
    }

    #[tokio::test]
    async fn foreground_commands_preempt_background_waiters_and_release_reclaims()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut cfg = ResourceConfig {
            enabled: true,
            ..ResourceConfig::default()
        };
        cfg.host.cpu = CpuBudget::MilliCores(1000);
        cfg.host.memory = MemBudget::Bytes(4 * GIB);
        cfg.command.cpu = Some(CpuBudget::MilliCores(1000));
        cfg.command.memory = Some(MemBudget::Bytes(GIB));
        let gov = test_gov(
            Environment::Host,
            cfg,
            MachineCapacity {
                total_mem_bytes: 16 * GIB,
                total_cpus: 8,
            },
            Arc::new(AtomicU8::new(20)),
        );
        let cancel = CancellationToken::new();
        let first = gov.acquire(Priority::Background, &cancel, |_| {}).await?;
        assert_eq!(gov.status().active, 1);

        let order = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let bg_gov = gov.clone();
        let bg_order = Arc::clone(&order);
        let bg_cancel = cancel.clone();
        let bg_queued = Arc::new(Notify::new());
        let bg_queued_tx = Arc::clone(&bg_queued);
        let bg = tokio::spawn(async move {
            let p = bg_gov
                .acquire(Priority::Background, &bg_cancel, |_| {
                    bg_queued_tx.notify_one();
                })
                .await;
            if let Ok(_p) = p {
                bg_order.lock().unwrap().push("bg");
            }
        });
        bg_queued.notified().await;

        let fg_gov = gov.clone();
        let fg_order = Arc::clone(&order);
        let fg_cancel = cancel.clone();
        let fg_queued = Arc::new(Notify::new());
        let fg_queued_tx = Arc::clone(&fg_queued);
        let fg = tokio::spawn(async move {
            let p = fg_gov
                .acquire(Priority::Foreground, &fg_cancel, |_| {
                    fg_queued_tx.notify_one();
                })
                .await;
            if let Ok(_p) = p {
                fg_order.lock().unwrap().push("fg");
            }
        });
        fg_queued.notified().await;
        assert_eq!(gov.status().queued, 2);
        assert_eq!(gov.status().queued_foreground, 1);
        assert_eq!(gov.status().queued_background, 1);

        drop(first);
        let _ = tokio::join!(bg, fg);
        assert_eq!(*order.lock().unwrap(), vec!["fg", "bg"]);
        assert_eq!(gov.status().active, 0);
        assert_eq!(gov.status().queued, 0);
        Ok(())
    }

    #[tokio::test]
    async fn cancelling_a_queued_command_and_disabling_live_unblock_cleanly()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut cfg = ResourceConfig {
            enabled: true,
            ..ResourceConfig::default()
        };
        cfg.host.cpu = CpuBudget::MilliCores(1000);
        cfg.command.cpu = Some(CpuBudget::MilliCores(1000));
        let gov = test_gov(
            Environment::Host,
            cfg,
            MachineCapacity {
                total_mem_bytes: 16 * GIB,
                total_cpus: 8,
            },
            Arc::new(AtomicU8::new(10)),
        );
        let root_cancel = CancellationToken::new();
        let first = gov
            .acquire(Priority::Foreground, &root_cancel, |_| {})
            .await?;

        let c1 = CancellationToken::new();
        let c1_trigger = c1.clone();
        let q1_seen = Arc::new(Notify::new());
        let q1_tx = Arc::clone(&q1_seen);
        let g1 = gov.clone();
        let t1 = tokio::spawn(async move {
            g1.acquire(Priority::Background, &c1, |_| q1_tx.notify_one())
                .await
        });
        q1_seen.notified().await;
        c1_trigger.cancel();
        assert!(matches!(t1.await?, Err(ToolError::Cancelled)));
        assert_eq!(gov.status().queued, 0);

        let q2_seen = Arc::new(Notify::new());
        let q2_tx = Arc::clone(&q2_seen);
        let g2 = gov.clone();
        let c2 = CancellationToken::new();
        let t2 = tokio::spawn(async move {
            g2.acquire(Priority::Background, &c2, |_| q2_tx.notify_one())
                .await
        });
        q2_seen.notified().await;
        assert_eq!(gov.status().queued, 1);

        let mut off = cfg;
        off.enabled = false;
        gov.update_config(off);
        let p2 = t2.await??;
        drop(p2);
        drop(first);
        assert_eq!(gov.status().active, 0);
        assert_eq!(gov.status().queued, 0);
        Ok(())
    }

    #[tokio::test]
    async fn host_memory_pressure_holds_concurrent_sandbox_admissions()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut cfg = ResourceConfig {
            enabled: true,
            ..ResourceConfig::default()
        };
        cfg.host.memory = MemBudget::Percent(75);
        cfg.sandbox.memory = MemBudget::Bytes(8 * GIB);
        cfg.sandbox.cpu = CpuBudget::MilliCores(4000);
        let pressure = Arc::new(AtomicU8::new(82));
        let gov = test_gov(
            Environment::Sandbox,
            cfg,
            MachineCapacity {
                total_mem_bytes: 32 * GIB,
                total_cpus: 8,
            },
            Arc::clone(&pressure),
        );
        let cancel = CancellationToken::new();
        let first = gov.acquire(Priority::Foreground, &cancel, |_| {}).await?;
        assert!(gov.try_acquire(Priority::Background).is_none());

        pressure.store(40, Ordering::Relaxed);
        {
            let mut st = gov.inner.state.lock().unwrap();
            st.pressure_at = None;
        }
        gov.refresh_pressure_if_stale().await;
        let second = gov.try_acquire(Priority::Background);
        assert!(second.is_some());
        drop(second);
        drop(first);
        Ok(())
    }

    #[tokio::test]
    async fn cancel_during_pressure_probe_aborts_without_admitting()
    -> Result<(), Box<dyn std::error::Error>> {
        let started = Arc::new(Notify::new());
        let started_tx = Arc::clone(&started);
        let gov = Governor::with_capacity_and_probe(
            Environment::Host,
            ResourceConfig {
                enabled: true,
                ..ResourceConfig::default()
            },
            MachineCapacity {
                total_mem_bytes: 16 * GIB,
                total_cpus: 8,
            },
            None,
            Arc::new(move || {
                let s = Arc::clone(&started_tx);
                Box::pin(async move {
                    s.notify_one();
                    tokio::time::sleep(Duration::from_secs(30)).await;
                    HostPressure::default()
                })
            }),
        );
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        let g = gov.clone();
        let task =
            tokio::spawn(async move { g.acquire(Priority::Foreground, &cancel, |_| {}).await });
        started.notified().await;
        trigger.cancel();
        assert!(matches!(task.await?, Err(ToolError::Cancelled)));
        assert_eq!(gov.status().active, 0);
        assert_eq!(gov.status().queued, 0);
        Ok(())
    }

    #[test]
    fn aggregate_breach_evicts_background_before_foreground_and_sandbox_breaches() {
        let mut cfg = ResourceConfig {
            enabled: true,
            ..ResourceConfig::default()
        };
        cfg.host.memory = MemBudget::Bytes(4 * GIB);
        let gov = test_gov(
            Environment::Host,
            cfg,
            MachineCapacity {
                total_mem_bytes: 16 * GIB,
                total_cpus: 8,
            },
            Arc::new(AtomicU8::new(10)),
        );
        let fg = gov.try_acquire(Priority::Foreground).unwrap();
        let bg = gov.try_acquire(Priority::Background).unwrap();
        {
            let mut st = gov.inner.state.lock().unwrap();
            st.active.get_mut(&fg.id).unwrap().measured_mem = 3 * GIB;
            st.active.get_mut(&bg.id).unwrap().measured_mem = 2 * GIB;
            enforce_aggregate_limits(&gov.inner, &mut st, 4 * GIB, None);
        }
        assert!(bg.is_breached());
        assert!(!fg.is_breached());
        assert!(bg.breach_reason().unwrap().contains("memory budget"));
        drop(bg);
        drop(fg);

        let mut scfg = ResourceConfig {
            enabled: true,
            ..ResourceConfig::default()
        };
        scfg.sandbox.memory = MemBudget::Bytes(2 * GIB);
        let sgov = Governor::with_capacities_and_probe(
            Environment::Sandbox,
            scfg,
            MachineCapacity {
                total_mem_bytes: 32 * GIB,
                total_cpus: 10,
            },
            MachineCapacity {
                total_mem_bytes: 4 * GIB,
                total_cpus: 4,
            },
            None,
            Arc::new(|| Box::pin(async { HostPressure::default() })),
        );
        let sp = sgov.try_acquire(Priority::Foreground).unwrap();
        {
            let mut st = sgov.inner.state.lock().unwrap();
            st.sandbox_mem_bytes = 3 * GIB;
            enforce_aggregate_limits(&sgov.inner, &mut st, 2 * GIB, None);
        }
        assert!(sp.is_breached());
        assert!(sp.breach_reason().unwrap().contains("sandbox exceeded"));
        drop(sp);
    }

    #[test]
    fn queue_reason_reports_process_cap_and_pressure_carry_survives_single_timeout() {
        let mut cfg = ResourceConfig {
            enabled: true,
            ..ResourceConfig::default()
        };
        cfg.host.max_processes = Some(2);
        let gov = test_gov(
            Environment::Host,
            cfg,
            MachineCapacity {
                total_mem_bytes: 16 * GIB,
                total_cpus: 8,
            },
            Arc::new(AtomicU8::new(10)),
        );
        let p = gov.try_acquire(Priority::Foreground).unwrap();
        {
            let mut st = gov.inner.state.lock().unwrap();
            st.active.get_mut(&p.id).unwrap().processes = 2;
            let now = Instant::now();
            apply_pressure_sample(
                &mut st,
                HostPressure {
                    mem_pct: Some(55),
                    cpu_pct: Some(40),
                },
                now,
            );
            apply_pressure_sample(
                &mut st,
                HostPressure {
                    mem_pct: None,
                    cpu_pct: None,
                },
                now + Duration::from_secs(1),
            );
            assert_eq!(st.pressure.mem_pct, Some(55));
            assert_eq!(st.pressure.cpu_pct, Some(40));
            let reason = queue_reason(&gov.inner, &st);
            assert!(reason.contains("processes 2/2"), "{reason}");
            assert!(!reason.ends_with('\n'));
            assert!(!reason.starts_with('['));
        }
        drop(p);
    }

    #[test]
    fn absolute_host_budgets_do_not_lower_machine_pressure_ceiling() {
        let mut cfg = ResourceConfig {
            enabled: true,
            ..ResourceConfig::default()
        };
        cfg.host.memory = MemBudget::Bytes(4 * GIB);
        cfg.host.cpu = CpuBudget::MilliCores(2000);
        let gov = test_gov(
            Environment::Host,
            cfg,
            MachineCapacity {
                total_mem_bytes: 32 * GIB,
                total_cpus: 10,
            },
            Arc::new(AtomicU8::new(68)),
        );
        assert_eq!(machine_ceilings(&gov.inner, &cfg), (75, 80));
        let first = gov.try_acquire(Priority::Foreground).unwrap();
        let second = gov.try_acquire(Priority::Foreground);
        assert!(second.is_some());
        drop(second);
        drop(first);
    }
}
