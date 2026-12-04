mod workspace;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::fs::{self, DirBuilder, File};
use std::io::{self, IsTerminal, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Component, Path, PathBuf};

use crate::paint::Paint;
use plasma_kernel::local::{Local, Opts};
use plasma_kernel::{InteractiveSandboxMcpPolicy as McpPolicy, Kernel};
use plasma_tools::docker::Runner;
use rustix::fs::{Mode, OFlags, open};
use serde::{Deserialize, Serialize};

type Result<T> = std::result::Result<T, String>;

#[derive(Default)]
struct Create {
    context: Option<String>,
    image: Option<String>,
    network: Option<String>,
    includes: Vec<String>,
    yes: bool,
    no_mcp: bool,
    temp: bool,
}

impl Create {
    fn network(&self) -> &str {
        self.network.as_deref().unwrap_or("default")
    }

    fn mcp(&self) -> McpPolicy {
        if self.no_mcp {
            McpPolicy::Disabled
        } else {
            McpPolicy::Configured
        }
    }
}

enum Command<'a> {
    Create(Create),
    List,
    Manage(&'a str, &'a str, bool),
}

fn is_yes(flag: &str) -> bool {
    matches!(flag, "-y" | "--yes")
}

fn parse(args: &[String]) -> Result<Command<'_>> {
    if let Some((op, rest)) = args.split_first().filter(|(s, _)| !s.starts_with('-')) {
        return match (op.as_str(), rest) {
            ("list", []) => Ok(Command::List),
            ("resume" | "status" | "diff" | "apply" | "discard", [id]) if valid_id(id) => {
                Ok(Command::Manage(op, id, false))
            }
            ("apply" | "discard", [id, flag]) if valid_id(id) && is_yes(flag) => {
                Ok(Command::Manage(op, id, true))
            }
            ("apply" | "discard", [flag, id]) if is_yes(flag) && valid_id(id) => {
                Ok(Command::Manage(op, id, true))
            }
            _ => Err("invalid sandbox command or ID; see `plasma sandbox --help`".into()),
        };
    }
    let mut opts = Create::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if is_yes(arg) && !opts.yes {
            opts.yes = true;
            continue;
        }
        if arg == "--temp" && !opts.temp {
            opts.temp = true;
            continue;
        }
        if arg == "--no-mcp" && !opts.no_mcp {
            opts.no_mcp = true;
            continue;
        }
        if arg == "--no-net" {
            if opts.network.replace("none".into()).is_some() {
                return Err("specify --no-net or --network only once".into());
            }
            continue;
        }
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
        if !matches!(key, "--include" | "--context" | "--image" | "--network") {
            return Err(format!(
                "unknown or repeated sandbox flag `{arg}`; see `plasma sandbox --help`"
            ));
        }
        let val = inline
            .or_else(|| it.next().map(String::as_str))
            .filter(|v| !v.is_empty() && !v.starts_with('-'))
            .ok_or_else(|| format!("{key} needs a value"))?;
        let slot = match key {
            "--include" => {
                opts.includes.push(val.into());
                continue;
            }
            "--context" => &mut opts.context,
            "--image" => &mut opts.image,
            "--network" if matches!(val, "none" | "default") => &mut opts.network,
            _ => return Err("--network must be none or default".into()),
        };
        if slot.replace(val.into()).is_some() {
            return Err(format!("repeated {key}"));
        }
    }
    Ok(Command::Create(opts))
}

fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(&b),
        })
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Creating,
    Importing,
    Ready,
}

impl Phase {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Creating => "creating",
            Self::Importing => "importing",
            Self::Ready => "ready",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u8,
    id: String,
    phase: Phase,
    root: Option<PathBuf>,
    settings_dir: Option<PathBuf>,
    #[serde(default)]
    mcp: McpPolicy,
    device: u64,
    inode: u64,
    context: Option<String>,
    runner: Option<Runner>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn checked_dir(path: &Path, private: bool) -> Result<()> {
    let m = path.symlink_metadata().map_err(err)?;
    if m.is_dir()
        && m.uid() == rustix::process::geteuid().as_raw()
        && m.mode() & (if private { 0o077 } else { 0o022 }) == 0
    {
        Ok(())
    } else {
        Err(format!(
            "unsafe owner, permissions or type for {}",
            path.display()
        ))
    }
}

fn make_dir(path: &Path) -> Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn resolved(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(format!(
            "expected absolute path without '..': {}",
            path.display()
        ));
    }
    match path.canonicalize() {
        Ok(p) => Ok(p),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            Ok(resolved(path.parent().ok_or_else(|| err(e))?)?
                .join(path.file_name().ok_or("invalid path")?))
        }
        Err(e) => Err(err(e)),
    }
}

fn separate(path: &Path, root: &Path) -> Result<()> {
    let path = resolved(path)?;
    if path.starts_with(root) || root.starts_with(&path) {
        Err(format!(
            "sandbox refuses overlapping project and private paths: {}, {}",
            root.display(),
            path.display()
        ))
    } else {
        Ok(())
    }
}

fn registry(data: &Path, create: bool) -> Result<PathBuf> {
    let parent = data.parent().ok_or("invalid sandbox data path")?;
    if !data.is_absolute() {
        return Err("sandbox data path must be absolute".into());
    }
    if create {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .map_err(err)?;
    }
    let parent = parent.canonicalize().map_err(err)?;
    for p in parent.ancestors() {
        let m = p.metadata().map_err(err)?;
        if (m.uid() != 0 && m.uid() != rustix::process::geteuid().as_raw())
            || (m.mode() & 0o022 != 0
                && m.mode() & 0o1000 == 0
                && !(cfg!(target_os = "macos")
                    && m.uid() == 0
                    && m.gid() == 80
                    && m.mode() & 0o002 == 0))
        {
            return Err(format!("untrusted sandbox data ancestor: {}", p.display()));
        }
    }
    let data = parent.join(data.file_name().ok_or("invalid sandbox data path")?);
    let dir = data.join("sandboxes");
    if create {
        make_dir(&data)?;
    }
    checked_dir(&data, false)?;
    if create {
        make_dir(&dir)?;
    }
    checked_dir(&dir, true)?;
    Ok(dir)
}

fn read_record(dir: &Path, id: &str) -> Result<Record> {
    checked_dir(dir, true)?;
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let f = File::from(open(dir.join("record.json"), flags, Mode::empty()).map_err(err)?);
    let m = f.metadata().map_err(err)?;
    if !m.is_file()
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o077 != 0
        || m.nlink() != 1
        || m.len() > 65536
    {
        return Err("unsafe sandbox record".into());
    }
    let r: Record = serde_json::from_reader(f.take(65537)).map_err(err)?;
    if r.version != 1
        || r.id != id
        || !valid_id(id)
        || r.root.as_ref().is_some_and(|p| !p.is_absolute())
        || r.settings_dir.as_ref().is_some_and(|p| !p.is_absolute())
        || (r.phase == Phase::Creating) != r.runner.is_none()
    {
        return Err("invalid sandbox record".into());
    }
    Ok(r)
}

fn save(dir: &Path, r: &Record) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    serde_json::to_writer(&mut tmp, r).map_err(err)?;
    tmp.as_file().sync_all().map_err(err)?;
    tmp.persist(dir.join("record.json")).map_err(err)?;
    File::open(dir).and_then(|d| d.sync_all()).map_err(err)
}

struct SandboxLock(File);

impl Drop for SandboxLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn reserve(dir: &Path, record: &Record) -> Result<SandboxLock> {
    let parent = dir.parent().ok_or("invalid sandbox directory")?;
    let tmp = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)
        .map_err(err)?;
    let guard = lock(tmp.path())?;
    save(tmp.path(), record)?;
    if dir.symlink_metadata().is_ok() {
        return Err("sandbox ID already exists".into());
    }
    fs::rename(tmp.path(), dir).map_err(err)?;
    let _ = tmp.keep();
    File::open(parent).and_then(|d| d.sync_all()).map_err(err)?;
    Ok(guard)
}

fn lock(dir: &Path) -> Result<SandboxLock> {
    checked_dir(dir, true)?;
    let file = File::open(dir).map_err(err)?;
    file.try_lock()
        .map_err(|e| format!("cannot lock sandbox (another command may be active): {e}"))?;
    Ok(SandboxLock(file))
}

struct Interrupt {
    reader: UnixStream,
    handlers: Vec<signal_hook::SigId>,
}

impl Interrupt {
    fn arm() -> Result<Self> {
        use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
        let (reader, writer) = UnixStream::pair().map_err(err)?;
        let mut guard = Self {
            reader,
            handlers: Vec::new(),
        };
        for sig in [SIGINT, SIGHUP, SIGTERM] {
            guard.handlers.push(
                signal_hook::low_level::pipe::register(sig, writer.try_clone().map_err(err)?)
                    .map_err(err)?,
            );
        }
        Ok(guard)
    }

    fn poll_signal(&self, tty: bool) -> Result<bool> {
        let stdin = io::stdin();
        let mut fds = [
            PollFd::new(&self.reader, PollFlags::IN),
            PollFd::new(&stdin, PollFlags::IN),
        ];
        let timeout = (!tty).then_some(Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        });
        loop {
            let watched = if tty { &mut fds[..] } else { &mut fds[..1] };
            match poll(watched, timeout.as_ref()) {
                Err(rustix::io::Errno::INTR) => continue,
                Err(e) => return Err(err(e)),
                Ok(_) if !fds[0].revents().is_empty() => return Ok(true),
                Ok(_) => return Ok(false),
            }
        }
    }

    fn wait(&self, tty: bool) -> Result<()> {
        if self.poll_signal(tty)? {
            Err("sandbox interrupted".into())
        } else {
            Ok(())
        }
    }
}

impl Drop for Interrupt {
    fn drop(&mut self) {
        for id in self.handlers.drain(..) {
            signal_hook::low_level::unregister(id);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Yes,
    No,
    Eof,
    Interrupted,
}

fn confirm(question: &str, yes: bool, interrupt: &Interrupt) -> Result<Confirm> {
    if interrupt.poll_signal(false)? {
        return Ok(Confirm::Interrupted);
    }
    if yes {
        return Ok(Confirm::Yes);
    }
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err("confirmation needs a terminal or explicit --yes".into());
    }
    eprint!("{question} [y/N] ");
    io::stderr().flush().map_err(err)?;
    if interrupt.poll_signal(true)? {
        eprintln!();
        return Ok(Confirm::Interrupted);
    }
    let mut line = String::new();
    let n = io::stdin().read_line(&mut line).map_err(err)?;
    if n == 0 {
        eprintln!();
        return Ok(Confirm::Eof);
    }
    if !line.ends_with('\n') {
        eprintln!();
    }
    if matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(Confirm::Yes)
    } else {
        Ok(Confirm::No)
    }
}

fn confirmed(outcome: Confirm, declined: &str) -> Option<u8> {
    match outcome {
        Confirm::Yes => None,
        Confirm::No => {
            if io::stderr().is_terminal() {
                eprintln!("{declined}");
            }
            Some(1)
        }
        Confirm::Eof => Some(1),
        Confirm::Interrupted => Some(130),
    }
}

struct Status {
    tty: bool,
    ansi: bool,
    active: bool,
}

impl Status {
    fn new() -> Self {
        let tty = io::stderr().is_terminal();
        let dumb = std::env::var("TERM").as_deref() == Ok("dumb");
        Self {
            tty,
            ansi: tty && !dumb,
            active: false,
        }
    }

    fn show(&mut self, msg: &str) {
        if !self.tty {
            return;
        }
        let text = Paint::stderr().dim(msg);
        if self.ansi {
            let _ = write!(io::stderr(), "\r\x1b[2K{text}");
            self.active = true;
        } else {
            let _ = writeln!(io::stderr(), "{text}");
        }
        let _ = io::stderr().flush();
    }

    fn line(&mut self, msg: &str) {
        if !self.tty {
            return;
        }
        self.clear();
        let text = Paint::stderr().dim(msg);
        let _ = writeln!(io::stderr(), "{text}");
        let _ = io::stderr().flush();
    }

    fn clear(&mut self) {
        if self.ansi && self.active {
            let _ = write!(io::stderr(), "\r\x1b[2K");
            let _ = io::stderr().flush();
            self.active = false;
        }
    }
}

impl Drop for Status {
    fn drop(&mut self) {
        self.clear();
    }
}

fn require_tui() -> Result<()> {
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        Ok(())
    } else {
        Err("sandbox TUI requires an interactive terminal".into())
    }
}

fn mcp_label(mcp: McpPolicy) -> &'static str {
    match mcp {
        McpPolicy::Legacy => "restricted (Docker stdio only)",
        McpPolicy::Configured => "configured (host HTTP and Docker stdio)",
        McpPolicy::Disabled => "disabled",
    }
}

fn short_container(container: &str) -> &str {
    container.get(..12).unwrap_or(container)
}

fn format_status(id: &str, rec: &Record, r: &Runner, running: bool, p: Paint) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let mut row = |label: &str, val: &str| {
        let _ = writeln!(out, "{} {val}", p.bold(&format!("{label:<10}")));
    };
    let run_state = if running {
        p.green("running")
    } else {
        p.dim("stopped")
    };
    let phase = match rec.phase {
        Phase::Ready => rec.phase.as_str().to_owned(),
        Phase::Creating | Phase::Importing => p.yellow(rec.phase.as_str()),
    };
    let source = source_label(rec.root.as_deref());
    let source_val = if rec.root.is_none() {
        p.dim(&source)
    } else {
        source
    };
    row("sandbox", id);
    row("state", &format!("{phase} ({run_state})"));
    row("source", &source_val);
    row("image", &r.image);
    row("context", &r.context);
    row("network", &r.network);
    row("mcp", mcp_label(rec.mcp));
    row("container", &p.dim(short_container(&r.container)));
    out
}

fn print_saved(id: &str, has_root: bool) {
    let p = Paint::stderr();
    let ops = if has_root {
        "resume|diff|apply|discard"
    } else {
        "resume|diff|discard"
    };
    eprintln!("Saved sandbox {id}.");
    eprintln!("{}", p.dim(&format!("Next: plasma sandbox {ops} {id}")));
}

fn missing_sandbox(id: &str) -> String {
    format!("no sandbox found with ID {id}; see `plasma sandbox list`")
}

fn cleanup_result<T>(result: Result<T>, cleanup: Result<()>) -> Result<T> {
    match (result, cleanup) {
        (Ok(v), Ok(())) => Ok(v),
        (Err(e), Ok(())) | (Ok(_), Err(e)) => Err(e),
        (Err(e), Err(c)) => Err(format!("{e}; cleanup also failed: {c}")),
    }
}

fn discard(dir: &Path, id: &str, r: &Runner) -> Result<()> {
    r.validate_for(id)?;
    r.remove()?;
    fs::remove_dir_all(dir).map_err(err)
}

fn recover(r: &Record) -> String {
    format!(
        "sandbox {} has no recorded container ID; inspect Docker context {} for label dev.plasma.sandbox.id={}. Verify the full container ID before manual cleanup. Run `plasma sandbox discard {}` to remove the local reservation.",
        r.id,
        r.context.as_deref().unwrap_or("active"),
        r.id,
        r.id
    )
}

fn load_global_sandbox_cfg(
    paths: &super::Paths,
) -> Result<(Option<String>, plasma_kernel::ResourceConfig)> {
    let path = paths.file();
    let global_cfg = match fs::read_to_string(&path) {
        Ok(text) => Some(
            toml::from_str::<super::FileCfg>(&text)
                .map_err(|e| format!("{}: {e}", path.display()))?,
        ),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    match global_cfg {
        Some(cfg) => {
            let resources = cfg
                .resources
                .map(super::parse_resources_cfg)
                .transpose()
                .map_err(|e| format!("{}: {e}", path.display()))?
                .unwrap_or_default();
            Ok((cfg.sandbox.and_then(|s| s.image), resources))
        }
        None => Ok((None, plasma_kernel::ResourceConfig::default())),
    }
}

fn load_settings(
    dir: &Path,
    paths: super::Paths,
    layers: Vec<PathBuf>,
    policy: McpPolicy,
) -> Result<super::Loaded> {
    let servers = plasma_kernel::mcpcfg::find_layers(&layers)?;
    let global = plasma_kernel::prompt::global();
    if policy != McpPolicy::Disabled {
        return super::load_from(dir, paths, global, layers, &servers);
    }
    let mut loaded = super::load_from(dir, paths, global, layers, &[])?;
    loaded.mcp_off = servers
        .into_iter()
        .map(|s| (s.name, "MCP disabled for this Docker sandbox".into()))
        .collect();
    Ok(loaded)
}

async fn launch(
    dir: &Path,
    record: &mut Record,
    r: &Runner,
    resume: bool,
    interrupt: &Interrupt,
) -> Result<()> {
    let paths = super::Paths::get()?;
    let file = paths.file();
    let creds = paths.creds();
    if let Some(root) = &record.root {
        for path in [&file, &paths.data, &creds] {
            separate(path, root)?;
        }
    }
    let host_dir = match record.root.as_ref().or(record.settings_dir.as_ref()) {
        Some(dir) => dir.clone(),
        None => std::env::current_dir().map_err(err)?,
    };
    let layers = plasma_kernel::prompt::layers(&host_dir);
    let loaded = load_settings(&host_dir, paths, layers, record.mcp)?;
    let mut config = super::kernel_config(&loaded, false);
    config.model = super::effective_model(&loaded)?;
    let model = config.model.clone();
    config.discovery_dir = Some(loaded.paths.data.join("discovery"));
    let store = dir.join("kernel");
    if resume {
        checked_dir(&store, true)?;
    }
    interrupt.wait(false)?;
    let kernel =
        Kernel::open_interactive_sandbox(&store, config, r.clone(), record.mcp).map_err(err)?;
    let stage = kernel
        .sandbox_directory()
        .ok_or("kernel did not enable sandbox staging")?;
    let data_dir = kernel
        .sandbox_data_directory()
        .ok_or("missing sandbox store")?
        .to_path_buf();
    if data_dir != dir.join("kernel") || !stage.starts_with(&data_dir) {
        return Err("unexpected sandbox store or staging directory".into());
    }
    if !resume {
        record.phase = Phase::Ready;
        save(dir, record)?;
    }
    std::env::set_current_dir(stage).map_err(err)?;
    let directory = stage
        .to_str()
        .ok_or("sandbox staging path must be UTF-8")?
        .to_owned();
    let local = Local::new(
        kernel.clone(),
        Opts {
            dir: directory.clone(),
            model,
            config: None,
            oauth: plasma_provider::OAuth::default(),
        },
    );
    let args = plasma_tui::wiring::LaunchArgs {
        data_dir: Some(data_dir),
        directory: Some(directory),
        continue_session: resume,
        sandbox: Some(r.image.clone()),
        ..Default::default()
    };
    interrupt.wait(false)?;
    let result = plasma_tui::run(local.client(), local.events(), args).await;
    drop(local);
    kernel.shutdown().await;
    result
}

async fn create(mut opts: Create, data: &Path) -> Result<()> {
    require_tui()?;
    let interrupt = Interrupt::arm()?;
    let cwd = std::env::current_dir()
        .and_then(|p| p.canonicalize())
        .map_err(err)?;
    let home = plasma_store::home_dir().and_then(|p| p.canonicalize().ok());
    let paths = super::Paths::get()?;
    let mut in_git = false;
    for dir in cwd
        .ancestors()
        .take_while(|dir| Some(*dir) != home.as_deref())
    {
        if dir.file_name().is_some_and(|s| s == ".git") {
            break;
        }
        if dir.join(".git").try_exists().map_err(err)? {
            in_git = true;
            break;
        }
    }
    let mut project = in_git;
    if project {
        for path in [data, &paths.file(), &paths.creds()] {
            let private = resolved(path)?;
            if private.starts_with(&cwd) || cwd.starts_with(&private) {
                project = false;
                break;
            }
        }
    }
    let root = project.then(|| cwd.clone());
    let (default_image, resources) = load_global_sandbox_cfg(&paths)?;
    if opts.image.is_none() {
        opts.image = default_image;
    }
    let manifest = match &root {
        Some(root) => workspace::plan(root, &opts.includes)?,
        None if opts.includes.is_empty() => workspace::empty(),
        None => {
            return Err("--include requires a project directory inside a Git worktree".into());
        }
    };
    let _ = opts.yes;
    let network = opts.network();
    let mcp = opts.mcp();
    let registry = registry(data, true)?;
    let id = plasma_kernel::session_id().map_err(err)?;
    let dir = registry.join(&id);
    let m = root.as_ref().map(fs::metadata).transpose().map_err(err)?;
    let mut record = Record {
        version: 1,
        id: id.clone(),
        root: root.clone(),
        settings_dir: (!project).then_some(cwd),
        mcp,
        device: m.as_ref().map_or(0, |m| m.dev()),
        inode: m.as_ref().map_or(0, |m| m.ino()),
        phase: Phase::Creating,
        context: opts.context.clone(),
        runner: None,
    };
    let mut status = Status::new();
    if root.is_none() {
        if in_git {
            status.line("Starting empty sandbox (directory overlaps Plasma data)...");
        } else {
            status.line("Starting empty sandbox (outside a Git worktree)...");
        }
    } else if manifest.is_empty() {
        status.line("Starting empty sandbox (0 tracked files)...");
    }
    let _lock = reserve(&dir, &record)?;
    let r = Runner::create_for_with_options(
        opts.context.as_deref(),
        opts.image.as_deref(),
        network,
        &id,
        |cap| resources.sandbox_container_limits_for_daemon(cap),
        |msg| status.show(msg),
    )
    .map_err(|e| format!("{e}; {}", recover(&record)))?;
    record.runner = Some(r.clone());
    record.phase = Phase::Importing;
    let imported = (|| {
        save(&dir, &record)?;
        r.validate_for(&id)?;
        let n = manifest.len();
        if n > 0 {
            let noun = if n == 1 { "file" } else { "files" };
            status.show(&format!("Importing {n} {noun}..."));
        }
        workspace::import(&manifest, &r, &dir)?;
        interrupt.wait(false)
    })();
    if let Err(e) = imported {
        drop(status);
        return cleanup_result(Err(e), discard(&dir, &id, &r));
    }
    drop(status);
    let result = launch(&dir, &mut record, &r, false, &interrupt).await;
    if opts.temp {
        let cleanup = discard(&dir, &id, &r)
            .map_err(|e| format!("could not discard temporary sandbox {id}: {e}"));
        let out = cleanup_result(result, cleanup);
        if out.is_ok() {
            eprintln!("Discarded temporary sandbox.");
        }
        return out;
    }
    if result.is_err() && record.phase != Phase::Ready {
        return cleanup_result(result, discard(&dir, &id, &r));
    }
    let stopped = r.stop();
    let out = cleanup_result(result, stopped);
    if out.is_ok() {
        print_saved(&id, record.root.is_some());
    } else if record.phase == Phase::Ready {
        eprintln!("Saved sandbox {id}.");
    }
    out
}

fn source_label(root: Option<&Path>) -> String {
    root.map_or_else(|| "(empty)".into(), |p| p.display().to_string())
}

fn verify_target(record: &Record) -> Result<&Path> {
    let root = record.root.as_deref().ok_or_else(|| {
        format!(
            "this sandbox has no host project; use `plasma sandbox diff {}` to export changes",
            record.id
        )
    })?;
    let m = root.symlink_metadata().map_err(err)?;
    if !m.is_dir()
        || root.canonicalize().map_err(err)? != root
        || m.ino() != record.inode
        || m.dev() != record.device
    {
        return Err(format!(
            "original project directory changed: {}",
            root.display()
        ));
    }
    Ok(root)
}

fn show_patch(bytes: &[u8], mut out: impl Write, terminal: bool) -> Result<()> {
    let bytes = workspace::strip_header(bytes);
    if terminal {
        for c in String::from_utf8_lossy(bytes).chars() {
            if c.is_control() && !matches!(c, '\n' | '\t') {
                write!(out, "{}", c.escape_default()).map_err(err)?;
            } else {
                write!(out, "{c}").map_err(err)?;
            }
        }
        Ok(())
    } else {
        out.write_all(bytes).map_err(err)
    }
}

async fn manage(op: &str, id: &str, yes: bool, registry: &Path) -> Result<u8> {
    let dir = registry.join(id);
    match dir.symlink_metadata() {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(missing_sandbox(id)),
        Err(e) => return Err(err(e)),
    }
    let _lock = if op == "status" {
        None
    } else {
        Some(lock(&dir)?)
    };
    let mut rec = read_record(&dir, id)?;
    let Some(runner) = rec.runner.clone() else {
        let notice = recover(&rec);
        if op == "status" {
            println!("{notice}");
            return Ok(0);
        }
        if op != "discard" {
            return Err(notice);
        }
        let interrupt = Interrupt::arm()?;
        if let Some(code) = confirmed(
            confirm(
                &format!(
                    "{notice}\nForget this local reservation only? No Docker container will be removed."
                ),
                yes,
                &interrupt,
            )?,
            "Not discarded.",
        ) {
            return Ok(code);
        }
        fs::remove_dir_all(&dir).map_err(err)?;
        println!("Discarded reservation {id}.");
        return Ok(0);
    };
    let r = &runner;
    if op == "resume" {
        require_tui()?;
    }
    r.validate_for(id)?;
    if op == "status" {
        print!(
            "{}",
            format_status(id, &rec, r, r.running()?, Paint::stdout())
        );
        return Ok(0);
    }
    let interrupt = Interrupt::arm()?;
    if op == "discard" {
        if let Some(code) = confirmed(
            confirm(&format!("Discard sandbox {id}?"), yes, &interrupt)?,
            "Not discarded.",
        ) {
            return Ok(code);
        }
        discard(&dir, id, r)?;
        println!("Discarded sandbox {id}.");
        return Ok(0);
    }
    if rec.phase != Phase::Ready {
        return Err(format!(
            "incomplete sandbox {id}; use `plasma sandbox discard {id}` after inspecting its status"
        ));
    }
    if op == "resume" {
        let paths = super::Paths::get()?;
        let (_, resources) = load_global_sandbox_cfg(&paths)?;
        let mut status = Status::new();
        let (was_running, cap) = r.running_with_capacity()?;
        if !was_running {
            status.show("Starting sandbox...");
            r.start()?;
        }
        if resources.enabled {
            let limits = resources.sandbox_container_limits_for_daemon(cap);
            let _ = r.update_limits(limits, cap);
        }
        drop(status);
        let result = launch(&dir, &mut rec, r, true, &interrupt).await;
        let out = cleanup_result(result, r.stop());
        if out.is_ok() {
            print_saved(id, rec.root.is_some());
        }
        out?;
        return Ok(0);
    }
    if op == "apply" {
        separate(registry, verify_target(&rec)?)?;
        if !yes && (!io::stdin().is_terminal() || !io::stderr().is_terminal()) {
            return Err("confirmation needs a terminal or explicit --yes".into());
        }
    }
    let mut status = Status::new();
    status.show("Computing diff...");
    r.start()?;
    let patch = cleanup_result(workspace::patch(r, &dir), r.stop())?;
    drop(status);
    interrupt.wait(false)?;
    if op == "diff" {
        show_patch(&patch, io::stdout().lock(), io::stdout().is_terminal())?;
        return Ok(0);
    }
    if patch.is_empty() {
        println!("No changes.");
        return Ok(0);
    }
    if !yes && io::stderr().is_terminal() {
        show_patch(&patch, io::stderr().lock(), true)?;
    }
    if let Some(code) = confirmed(
        confirm(
            &format!("Apply changes to {}?", verify_target(&rec)?.display()),
            yes,
            &interrupt,
        )?,
        "Not applied.",
    ) {
        return Ok(code);
    }
    workspace::apply(verify_target(&rec)?, &patch)?;
    println!("Applied.");
    Ok(0)
}

pub(super) async fn exec(args: &[String]) -> Result<u8> {
    let data = plasma_store::default_dir().ok_or("set HOME or XDG_DATA_HOME")?;
    match parse(args)? {
        Command::Create(opts) => {
            create(opts, &data).await?;
            Ok(0)
        }
        Command::List => {
            let p = Paint::stdout();
            let tty = io::stdout().is_terminal();
            if !data.join("sandboxes").try_exists().map_err(err)? {
                if tty {
                    println!(
                        "{}",
                        p.dim("No sandboxes. Start one with `plasma sandbox`.")
                    );
                }
                return Ok(0);
            }
            let root = registry(&data, false)?;
            let mut ids = Vec::new();
            for entry in root.read_dir().map_err(err)? {
                let entry = entry.map_err(err)?;
                if let Some(id) = entry.file_name().to_str().filter(|s| valid_id(s)) {
                    ids.push(id.to_owned());
                }
            }
            ids.sort();
            if ids.is_empty() {
                if tty {
                    println!(
                        "{}",
                        p.dim("No sandboxes. Start one with `plasma sandbox`.")
                    );
                }
                return Ok(0);
            }
            for id in ids {
                let r =
                    read_record(&root.join(&id), &id).map_err(|e| format!("sandbox {id}: {e}"))?;
                let source = source_label(r.root.as_deref());
                if tty {
                    let phase = format!("{:<10}", r.phase.as_str());
                    let phase = match r.phase {
                        Phase::Ready => p.green(&phase),
                        Phase::Creating | Phase::Importing => p.yellow(&phase),
                    };
                    let source = if r.root.is_none() {
                        p.dim(&source)
                    } else {
                        source
                    };
                    println!("{}  {phase}  {source}", p.bold(&r.id));
                } else {
                    println!("{}\t{}\t{}", r.id, r.phase.as_str(), source);
                }
            }
            Ok(0)
        }
        Command::Manage(op, id, yes) => {
            if !data.join("sandboxes").try_exists().map_err(err)? {
                return Err(missing_sandbox(id));
            }
            let reg = registry(&data, false)?;
            manage(op, id, yes, &reg).await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const ID: &str = "00000000-0000-4000-8000-000000000001";

    fn record(root: &Path) -> Record {
        let root = root.canonicalize().unwrap();
        let m = root.metadata().unwrap();
        Record {
            version: 1,
            id: ID.into(),
            phase: Phase::Creating,
            root: Some(root),
            settings_dir: None,
            mcp: McpPolicy::Configured,
            device: m.dev(),
            inode: m.ino(),
            context: None,
            runner: None,
        }
    }

    #[test]
    fn creation_connectivity_is_independent_of_lifetime() {
        for temp in [false, true] {
            for (flags, network) in [
                (&[][..], "default"),
                (&["--network=default"], "default"),
                (&["--no-net"], "none"),
                (&["--network", "none"], "none"),
            ] {
                for no_mcp in [false, true] {
                    let args: Vec<_> = flags
                        .iter()
                        .copied()
                        .chain(temp.then_some("--temp"))
                        .chain(no_mcp.then_some("--no-mcp"))
                        .map(str::to_owned)
                        .collect();
                    let Command::Create(o) = parse(&args).unwrap() else {
                        panic!()
                    };
                    assert_eq!(o.network(), network);
                    assert_eq!(
                        o.mcp(),
                        if no_mcp {
                            McpPolicy::Disabled
                        } else {
                            McpPolicy::Configured
                        }
                    );
                    assert_eq!(o.temp, temp);
                }
            }
        }
    }

    #[test]
    fn resume_reads_saved_policies_and_defaults_old_records_to_restricted_mcp() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(ID);
        let mut r = record(tmp.path());
        let _guard = reserve(&dir, &r).unwrap();
        r.phase = Phase::Ready;
        r.runner = Some(Runner {
            context: "local".into(),
            daemon: "fake".into(),
            image: "test".into(),
            image_id: "fake".into(),
            container: "fake".into(),
            network: "none".into(),
        });
        for (mcp, network) in [
            (McpPolicy::Disabled, "default"),
            (McpPolicy::Configured, "none"),
        ] {
            r.mcp = mcp;
            r.runner.as_mut().unwrap().network = network.into();
            save(&dir, &r).unwrap();
            let saved = read_record(&dir, ID).unwrap();
            assert_eq!(saved.mcp, mcp);
            assert_eq!(saved.runner.unwrap().network, network);
        }
        let mut old = serde_json::to_value(r).unwrap();
        old.as_object_mut().unwrap().remove("mcp");
        old.as_object_mut().unwrap().remove("settings_dir");
        fs::write(dir.join("record.json"), serde_json::to_vec(&old).unwrap()).unwrap();
        let saved = read_record(&dir, ID).unwrap();
        assert_eq!(saved.mcp, McpPolicy::Legacy);
        assert_eq!(saved.runner.unwrap().network, "none");
    }

    #[test]
    fn no_mcp_does_not_resolve_missing_server_headers() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(dir.join("config.toml"), "[mcp.test]\nurl = 'https://test.invalid/mcp'\n[mcp.test.headers]\nAuthorization = '${PLASMA_TEST_NONEXISTENT_SANDBOX_TOKEN}'").unwrap();
        let load = |policy| {
            load_settings(
                dir,
                crate::Paths {
                    data: dir.join("data"),
                    config: dir.join("config"),
                },
                vec![dir.to_owned()],
                policy,
            )
        };
        assert!(
            load(McpPolicy::Configured)
                .err()
                .unwrap()
                .contains("PLASMA_TEST_NONEXISTENT_SANDBOX_TOKEN")
        );
        let loaded = load(McpPolicy::Disabled).unwrap();
        assert!(loaded.mcp.is_empty());
        assert_eq!(loaded.mcp_off[0].0, "test");
    }

    #[test]
    fn flags_and_ids_are_closed_sets() {
        for args in [
            vec!["diff", "../foreign"],
            vec!["resume", ID, "--yes"],
            vec!["--network", "host"],
            vec!["--network", "none", "--network", "default"],
            vec!["--include"],
            vec!["--image", "--yes"],
            vec!["--session", ID],
            vec!["--temp", "--temp"],
            vec!["--temp=yes"],
            vec!["--no-net", "--no-net"],
            vec!["--network=none", "--no-net"],
            vec!["--no-net", "--network", "default"],
            vec!["--no-net=true"],
            vec!["--no-mcp", "--no-mcp"],
            vec!["--no-mcp=false"],
            vec!["resume", ID, "--no-mcp"],
            vec!["resume", ID, "--network=none"],
            vec!["resume", ID, "--temp"],
        ] {
            assert!(parse(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_err());
        }
        let args = [
            "--context=x",
            "--include",
            "a",
            "--include=b",
            "--network",
            "default",
            "--yes",
            "--temp",
        ]
        .map(str::to_owned);
        let Command::Create(o) = parse(&args).unwrap() else {
            panic!()
        };
        assert_eq!(o.includes, ["a", "b"]);
        assert!(o.yes && o.temp);
        assert!(matches!(parse(&[]), Ok(Command::Create(o)) if !o.temp));
    }

    #[tokio::test]
    async fn interrupted_reservation_is_locked_until_owner_exits_and_can_be_forgotten() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(ID);
        let guard = reserve(&dir, &record(tmp.path())).unwrap();
        assert!(manage("discard", ID, true, tmp.path()).await.is_err());
        assert!(read_record(&dir, ID).is_ok());
        let _inherited = guard.0.try_clone().unwrap();
        drop(guard);
        assert!(manage("resume", ID, false, tmp.path()).await.is_err());
        manage("discard", ID, true, tmp.path()).await.unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn record_rejects_foreign_ids_inconsistent_phases_and_unsafe_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join(ID);
        let mut r = record(tmp.path());
        let _guard = reserve(&dir, &r).unwrap();
        assert!(read_record(&dir, "00000000-0000-4000-8000-000000000002").is_err());
        r.phase = Phase::Ready;
        save(&dir, &r).unwrap();
        assert!(read_record(&dir, ID).is_err());
        r.phase = Phase::Creating;
        save(&dir, &r).unwrap();
        let file = dir.join("record.json");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_record(&dir, ID).is_err());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(&file, dir.join("real")).unwrap();
        symlink("real", &file).unwrap();
        assert!(read_record(&dir, ID).is_err());
    }

    #[test]
    fn apply_refuses_replaced_project_and_store_inside_project() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("project");
        fs::create_dir(&root).unwrap();
        let r = record(&root);
        verify_target(&r).unwrap();
        assert!(separate(&root.join("store"), verify_target(&r).unwrap()).is_err());
        fs::rename(&root, tmp.path().join("old")).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(verify_target(&r).is_err());
    }

    #[test]
    fn show_patch_strips_preimage_header_and_preserves_git_diff() {
        let diff = b"diff --git a/note b/note\n--- a/note\n+++ b/note\n@@ -1 +1 @@\n-old\n+new\n";
        let mut raw = b"Plasma workspace preimages v1: {\"note\":[null,null]}\n".to_vec();
        raw.extend_from_slice(diff);

        let mut piped = Vec::new();
        show_patch(&raw, &mut piped, false).unwrap();
        assert_eq!(piped, diff);

        let mut term = Vec::new();
        show_patch(&raw, &mut term, true).unwrap();
        assert_eq!(term, diff);

        let mut plain = Vec::new();
        show_patch(diff, &mut plain, false).unwrap();
        assert_eq!(plain, diff);
    }

    #[test]
    fn parse_accepts_short_yes_in_both_orders_for_apply_and_discard() {
        for op in ["apply", "discard"] {
            for args in [
                [op, ID, "-y"],
                [op, "-y", ID],
                [op, ID, "--yes"],
                [op, "--yes", ID],
            ] {
                let args = args.map(str::to_owned);
                assert!(matches!(
                    parse(&args),
                    Ok(Command::Manage(got_op, got_id, true)) if got_op == op && got_id == ID
                ));
            }
        }
        let args = ["-y"].map(str::to_owned);
        assert!(matches!(parse(&args), Ok(Command::Create(o)) if o.yes));
        for bad in [
            vec!["-y", "--yes"],
            vec!["--yes", "-y"],
            vec!["resume", "-y", ID],
            vec!["status", ID, "-y"],
            vec!["diff", "-y", ID],
        ] {
            let bad: Vec<String> = bad.into_iter().map(str::to_owned).collect();
            assert!(parse(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn status_formatting_aligns_rows_truncates_container_and_omits_internal_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = record(tmp.path());
        r.phase = Phase::Ready;
        let runner = Runner {
            context: "desktop-linux".into(),
            daemon: "daemon-uuid-should-not-appear".into(),
            image: "plasma-sandbox:alpine-3.23-v1".into(),
            image_id: "sha256:abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"
                .into(),
            container: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            network: "none".into(),
        };
        let plain = Paint::detect(false, |_| None);
        let out = format_status(ID, &r, &runner, false, plain);
        assert!(out.contains(&format!("sandbox    {ID}\n")), "{out}");
        assert!(out.contains("state      ready (stopped)\n"), "{out}");
        assert!(
            out.contains(&format!(
                "source     {}\n",
                r.root.as_ref().unwrap().display()
            )),
            "{out}"
        );
        assert!(
            out.contains("image      plasma-sandbox:alpine-3.23-v1\n"),
            "{out}"
        );
        assert!(out.contains("context    desktop-linux\n"), "{out}");
        assert!(out.contains("network    none\n"), "{out}");
        assert!(
            out.contains("mcp        configured (host HTTP and Docker stdio)\n"),
            "{out}"
        );
        assert!(out.contains("container  0123456789ab\n"), "{out}");
        assert!(!out.contains("daemon-uuid-should-not-appear"), "{out}");
        assert!(!out.contains("sha256:"), "{out}");
        assert!(!out.contains("0123456789abcdef"), "{out}");

        r.root = None;
        r.phase = Phase::Importing;
        let empty = format_status(ID, &r, &runner, true, plain);
        assert!(
            empty.contains("state      importing (running)\n"),
            "{empty}"
        );
        assert!(empty.contains("source     (empty)\n"), "{empty}");
    }

    #[test]
    fn recover_and_verify_target_messages_are_clean_and_interpolated() {
        let tmp = tempfile::tempdir().unwrap();
        let mut r = record(tmp.path());
        let msg = recover(&r);
        assert!(msg.contains("Docker context active for label"), "{msg}");
        assert!(
            msg.contains(&format!(
                "Run `plasma sandbox discard {ID}` to remove the local reservation."
            )),
            "{msg}"
        );
        assert!(!msg.contains('"'), "{msg}");

        r.context = Some("my-ctx".into());
        let msg = recover(&r);
        assert!(msg.contains("Docker context my-ctx for label"), "{msg}");
        assert!(!msg.contains("\"my-ctx\""), "{msg}");

        r.root = None;
        let err = verify_target(&r).unwrap_err();
        assert!(
            err.contains(&format!("`plasma sandbox diff {ID}`")),
            "{err}"
        );
        assert!(!err.contains("<id>"), "{err}");
    }

    #[tokio::test]
    async fn manage_reports_friendly_missing_sandbox_and_checks_tty_before_docker() {
        let tmp = tempfile::tempdir().unwrap();
        let err = manage("status", ID, false, tmp.path()).await.unwrap_err();
        assert_eq!(
            err,
            format!("no sandbox found with ID {ID}; see `plasma sandbox list`")
        );

        let dir = tmp.path().join(ID);
        let mut r = record(tmp.path());
        let _guard = reserve(&dir, &r).unwrap();
        drop(_guard);
        r.phase = Phase::Ready;
        r.runner = Some(Runner {
            context: "nonexistent-context".into(),
            daemon: "fake".into(),
            image: "test".into(),
            image_id: "sha256:0000000000000000000000000000000000000000000000000000000000000000"
                .into(),
            container: "0000000000000000000000000000000000000000000000000000000000000000".into(),
            network: "none".into(),
        });
        save(&dir, &r).unwrap();
        if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
            let err = manage("resume", ID, false, tmp.path()).await.unwrap_err();
            assert_eq!(err, "sandbox TUI requires an interactive terminal");
        }
    }
}
