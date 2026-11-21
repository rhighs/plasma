//! `plasma`: attaches to the persistent local server, starting it detached
//! when none runs, and hands the terminal to the `plasma-tui` client next to
//! this binary.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use plasma_kernel::cache::{Cache, Interval};
use plasma_kernel::permission::Entry as RuleCfg;
use plasma_kernel::{Buffer, Kernel, Provider, Rules, Search, Web};
use plasma_provider::{Cell, Effort};
use plasma_server::Opts;
use serde::Deserialize;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

mod aclp;
#[cfg(unix)]
mod daemon;
mod diagnostics;
mod incident;
mod insights;
mod keys;
mod lifecycle;
mod mcp;
mod otlp;
mod paint;
mod profile;
mod run;
mod service;
mod stem;
mod update;

const VERSION: &str = env!("PLASMA_VERSION");

/// The version the server reports. Debug builds read it from the file named
/// by `PLASMA_TEST_VERSION_FILE`, so a test can restart a server as another
/// build.
fn served_version() -> String {
    if cfg!(debug_assertions)
        && let Some(f) = std::env::var_os("PLASMA_TEST_VERSION_FILE")
        && let Ok(v) = std::fs::read_to_string(f)
        && !v.trim().is_empty()
    {
        return v.trim().to_owned();
    }
    VERSION.to_owned()
}
const HELP: &str = "plasma {v}
  plasma [-c|--continue] [-s|--session <id>] [--inline] [--yolo]
  plasma run|ask [--model <cell>/<model>] <prompt>
  plasma serve|stop|init|trust|doctor|sessions|trace|insights
  plasma update
  plasma incident <session-id|last> --output <new-file>
  plasma profile [--samples <1-30>] [--json]
  plasma config|login|logout|mcp|aclp|stem|service <subcommand>
docs: docs/cli.md";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return fail(&format!("cannot start the runtime: {e}")),
    };
    if args.first().is_some_and(|arg| arg == "profile") {
        return match profile::run(rt, &args[1..]) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        };
    }
    let res = rt.block_on(async {
        match args.first().map(String::as_str) {
            Some("--version" | "-V") => {
                println!("plasma {VERSION}");
                Ok(0)
            }
            Some(a)
                if matches!(a, "--help" | "-h")
                    || matches!(args.get(1).map(String::as_str), Some("--help" | "-h")) =>
            {
                println!("{}", HELP.replace("{v}", VERSION));
                Ok(0)
            }
            Some("run") => run::exec(&args[1..]).await,
            Some("ask") => run::ask(&args[1..]).await,
            Some("serve") => serve(&args[1..]).await,
            Some("stop") => stop(&args[1..]).await,
            Some("login") => login(args.get(1).map(String::as_str)).await,
            Some("logout") => logout(args.get(1).map(String::as_str)),
            Some("doctor") => doctor().await,
            Some("init") => init(),
            Some("config")
                if matches!(
                    args.get(1).map(String::as_str),
                    Some("get" | "set" | "path")
                ) =>
            {
                keys::run(&args[1..])
            }
            Some("config") => config(args.get(1).map(String::as_str)),
            Some("trust") => trust(args.get(1).map(String::as_str)),
            Some("aclp") => aclp::run(&args[1..]).await,
            Some("mcp") => mcp::run(&args[1..]).await,
            Some("service") => service::main(&args[1..]).await,
            Some("update") => update::main(&args[1..]).await,
            Some("stem") => stem::run(&args[1..]).await,
            Some("sessions") => insights::sessions(&Paths::get()?.data, &args[1..]),
            Some("trace") => insights::trace(&Paths::get()?.data, &args[1..]),
            Some("incident") => incident::run(&Paths::get()?.data, &args[1..]),
            Some("insights") => insights::insights(&Paths::get()?.data, &args[1..]),
            _ => run(&args).await,
        }
    });
    rt.shutdown_timeout(std::time::Duration::from_secs(2));
    match res {
        Ok(code) => ExitCode::from(code),
        Err(e) => fail(&e),
    }
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("{} {msg}", paint::Paint::stderr().red("plasma:"));
    ExitCode::FAILURE
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileCfg {
    model: Option<String>,
    #[serde(alias = "reasoning")]
    effort: Option<Effort>,
    fast: Option<bool>,
    yolo: Option<bool>,
    prompt_suggestions: Option<bool>,
    cache: Option<CacheCfg>,
    compaction: Option<CompactionCfg>,
    agents: Option<AgentsCfg>,
    resources: Option<ResourcesCfg>,
    #[serde(default)]
    rule: Vec<RuleCfg>,
    web: Option<WebCfg>,
    skills: Option<SkillsCfg>,
    #[serde(rename = "wording")]
    _wording: Option<plasma_kernel::wording::Patch>,
    /// Read and validated by `plasma_kernel::mcpcfg`.
    #[serde(default, rename = "mcp")]
    _mcp: serde::de::IgnoredAny,
    /// Read and validated by `plasma_kernel::bindings`.
    #[serde(default, rename = "aclp")]
    _aclp: Vec<serde::de::IgnoredAny>,
    /// Read by the terminal client.
    #[serde(default, rename = "tui")]
    _tui: serde::de::IgnoredAny,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CacheCfg {
    warm: Option<bool>,
    interval: Option<String>,
    duration: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentsCfg {
    max_concurrent: Option<usize>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourcesCfg {
    enabled: Option<bool>,
    disk_min_free: Option<SizeCfg>,
    memory_min_available: Option<SizeCfg>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum SizeCfg {
    Bytes(u64),
    Text(String),
}

impl SizeCfg {
    fn parse(&self) -> Result<plasma_kernel::resources::Min, plasma_kernel::Error> {
        match self {
            Self::Bytes(n) => n.to_string().parse(),
            Self::Text(s) => s.parse(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillsCfg {
    enabled: Option<bool>,
    model: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompactionCfg {
    buffer: Option<BufferCfg>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum BufferCfg {
    Tokens(u64),
    Text(String),
}

impl BufferCfg {
    fn parse(&self) -> Result<Buffer, plasma_kernel::Error> {
        match self {
            Self::Tokens(n) => n.to_string().parse(),
            Self::Text(s) => s.parse(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WebCfg {
    allow_private: Option<bool>,
    search: Option<SearchCfg>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchCfg {
    provider: String,
    key_env: Option<String>,
    url: Option<String>,
}

struct Paths {
    data: PathBuf,
    config: PathBuf,
}

impl Paths {
    fn get() -> Result<Self, String> {
        let data = plasma_store::default_dir().ok_or("set HOME or XDG_DATA_HOME")?;
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .ok_or("set HOME or XDG_CONFIG_HOME")?
            .join("plasma");
        Ok(Self { data, config })
    }

    /// `~/.plasma/config.toml`, the outermost layer's settings.
    fn file(&self) -> PathBuf {
        plasma_kernel::prompt::global()
            .unwrap_or_else(|| self.config.clone())
            .join("config.toml")
    }

    fn cells(&self) -> PathBuf {
        self.config.join("cells")
    }

    fn creds(&self) -> PathBuf {
        self.data.join("credentials")
    }

    fn registration(&self) -> PathBuf {
        self.data.join("server.toml")
    }
}

struct Loaded {
    paths: Paths,
    cells: Vec<Cell>,
    model: Option<String>,
    effort: Option<Effort>,
    fast: bool,
    cache: Cache,
    buffer: Buffer,
    max_agents: Option<usize>,
    resources: plasma_kernel::resources::Settings,
    yolo: bool,
    suggestion_preferences: Option<PathBuf>,
    skills: plasma_kernel::skills::Settings,
    rules: Rules,
    rule_count: usize,
    web: Arc<Web>,
    mcp: Vec<plasma_mcp::ServerCfg>,
    mcp_off: Vec<(String, String)>,
    aclp: Vec<plasma_kernel::bindings::Found>,
    dir: String,
    /// Every `.plasma` layer, outermost first.
    layers: Vec<Layer>,
}

struct Layer {
    dir: PathBuf,
    trusted: bool,
    /// Allow rules skipped because the layer is untrusted.
    ignored: usize,
    /// MCP servers skipped for the same reason: a server is a command to run.
    mcp_ignored: usize,
}

/// `config.toml` from every `.plasma` layer, outermost first: the innermost
/// `model` wins and rules add up in order. Allow rules apply only from
/// `~/.plasma` and from layers whose directory `plasma trust` listed, so a
/// cloned repository cannot grant itself tools.
fn load() -> Result<Loaded, String> {
    let paths = Paths::get()?;
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))?;
    let list = trusted();
    let global = plasma_kernel::prompt::global();
    let mut layers = Vec::new();
    let mut model = None;
    let mut effort = None;
    let mut fast = false;
    let mut cache = Cache::default();
    let mut buffer = Buffer::default();
    let mut max_agents = None;
    let mut resources = plasma_kernel::resources::Settings::default();
    let mut yolo = false;
    let mut suggestion_preferences = None;
    let mut skills = plasma_kernel::skills::Settings::default();
    let mut rules = Rules::default();
    let mut rule_count = 0;
    let mut web = WebCfg {
        allow_private: None,
        search: None,
    };
    let mcp_all = plasma_kernel::mcpcfg::find(&cwd, &list)?;
    for dir in plasma_kernel::prompt::layers(&cwd) {
        let trusted = global.as_ref() == Some(&dir)
            || dir.parent().is_some_and(|p| list.iter().any(|t| t == p));
        let mut ignored = 0;
        let mcp_ignored = mcp_all
            .iter()
            .filter(|f| !f.trusted && f.cfg.enabled != Some(false) && f.file.parent() == Some(&dir))
            .count();
        let file = dir.join("config.toml");
        if file.is_file() {
            let text =
                std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
            let cfg: FileCfg =
                toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
            for r in &cfg.rule {
                if let Some(rule) = r
                    .rule(trusted)
                    .map_err(|e| format!("{}: {e}", file.display()))?
                {
                    if global.as_ref() == Some(&dir) {
                        rules.push(rule);
                    }
                    rule_count += 1;
                } else {
                    ignored += 1;
                }
            }
            if let (true, Some(w)) = (trusted, cfg.web) {
                web.allow_private = w.allow_private.or(web.allow_private);
                web.search = w.search.or(web.search);
            }
            model = cfg.model.or(model);
            effort = cfg.effort.or(effort);
            fast = cfg.fast.unwrap_or(fast);
            let at = |e: plasma_kernel::Error| format!("{}: {e}", file.display());
            if let Some(c) = cfg.cache {
                cache.warm = c.warm.unwrap_or(cache.warm);
                if let Some(i) = c.interval {
                    cache.interval = Interval::parse(&i).map_err(at)?;
                }
                if let Some(d) = c.duration {
                    cache.duration = plasma_kernel::cache::duration(&d).map_err(at)?;
                }
            }
            if let Some(s) = cfg.skills {
                skills.enabled = s.enabled.unwrap_or(skills.enabled);
                skills.model = s.model.unwrap_or(skills.model);
            }
            if let Some(b) = cfg.compaction.and_then(|c| c.buffer) {
                buffer = b.parse().map_err(at)?;
            }
            if let Some(n) = cfg.agents.and_then(|a| a.max_concurrent) {
                if n == 0 {
                    return Err(format!(
                        "{}: agents.max_concurrent must be at least 1",
                        file.display()
                    ));
                }
                max_agents = Some(n);
            }
            if let Some(r) = cfg.resources {
                let key = |k: &str, e: plasma_kernel::Error| {
                    format!("{}: resources.{k}: {e}", file.display())
                };
                resources.enabled = r.enabled.unwrap_or(resources.enabled);
                if let Some(d) = r.disk_min_free {
                    resources.disk = Some(d.parse().map_err(|e| key("disk_min_free", e))?);
                }
                if let Some(m) = r.memory_min_available {
                    resources.memory = Some(m.parse().map_err(|e| key("memory_min_available", e))?);
                }
            }
            if global.as_ref() == Some(&dir) {
                yolo = cfg.yolo.unwrap_or(false);
                suggestion_preferences = cfg
                    .prompt_suggestions
                    .unwrap_or(false)
                    .then(|| dir.join("APPEND.md"));
            } else if cfg.prompt_suggestions.is_some() {
                return Err(format!(
                    "{}: prompt_suggestions is only allowed in ~/.plasma/config.toml",
                    file.display()
                ));
            } else if cfg.yolo.is_some() {
                return Err(format!(
                    "{}: yolo is only allowed in ~/.plasma/config.toml",
                    file.display()
                ));
            }
        }
        layers.push(Layer {
            dir,
            trusted,
            ignored,
            mcp_ignored,
        });
    }
    let plasma_kernel::mcpcfg::Resolved {
        run: mcp,
        off: mcp_off,
    } = plasma_kernel::mcpcfg::resolve(&mcp_all)?;
    let cells = plasma_provider::catalog(&paths.cells()).map_err(|e| e.to_string())?;
    let search = match web.search {
        Some(s) => search(s, &paths.creds())?,
        None => Some(Search::exa(
            std::env::var("EXA_API_KEY")
                .ok()
                .map(|k| k.trim().to_owned())
                .filter(|k| !k.is_empty()),
        )),
    };
    let web = Arc::new(Web::new(web.allow_private.unwrap_or(false), search));
    let model = std::env::var("PLASMA_MODEL")
        .ok()
        .filter(|m| !m.is_empty())
        .or(model);
    Ok(Loaded {
        paths,
        cells,
        model,
        effort,
        fast,
        cache,
        buffer,
        max_agents,
        resources,
        yolo,
        suggestion_preferences,
        skills,
        rules,
        rule_count,
        web,
        mcp,
        mcp_off,
        aclp: plasma_kernel::bindings::find(&cwd, &list)?,
        dir: cwd.to_string_lossy().into_owned(),
        layers,
    })
}

fn agents_text(l: &Loaded) -> String {
    l.max_agents.map_or_else(
        || "unlimited".to_owned(),
        |n| format!("at most {n} subagents at once"),
    )
}

fn web_text(l: &Loaded) -> String {
    let search = match l.web.search.as_ref() {
        None => "off".to_owned(),
        Some(s) if s.provider == Provider::Exa && s.key.is_none() => "exa (keyless)".to_owned(),
        Some(s) => s.provider.name().to_owned(),
    };
    let private = if l.web.allow_private {
        ", private hosts allowed"
    } else {
        ""
    };
    format!("web_fetch on; web_search {search}{private}")
}

/// `[web.search]`: the key is read once here, from `key_env` or
/// `<creds>/web-search`, so a missing key fails at startup and not mid-turn.
/// Exa takes an optional key; `none` turns the tool off.
fn search(s: SearchCfg, creds: &Path) -> Result<Option<Search>, String> {
    let provider = match s.provider.as_str() {
        "none" => return Ok(None),
        "exa" => Provider::Exa,
        "brave" => Provider::Brave,
        "tavily" => Provider::Tavily,
        "searxng" => Provider::Searxng,
        p => {
            return Err(format!(
                "web.search: unknown provider `{p}`; use exa, brave, tavily, searxng or none"
            ));
        }
    };
    if let Some(u) = &s.url
        && !(u.starts_with("http://") || u.starts_with("https://"))
    {
        return Err(format!(
            "web.search: url `{u}` must start with http:// or https://"
        ));
    }
    let key = if provider == Provider::Searxng {
        if s.url.is_none() {
            return Err("web.search: searxng needs `url`".to_owned());
        }
        None
    } else {
        let name = s
            .key_env
            .as_deref()
            .or((provider == Provider::Exa).then_some("EXA_API_KEY"));
        let env = name.and_then(|n| std::env::var(n).ok());
        let file = std::fs::read_to_string(creds.join("web-search")).ok();
        let key = [env, file]
            .into_iter()
            .flatten()
            .map(|k| k.trim().to_owned())
            .find(|k| !k.is_empty());
        if key.is_none() && provider != Provider::Exa {
            return Err(format!(
                "web.search: {} needs a key in the env var named by `key_env` or in {}",
                s.provider,
                creds.join("web-search").display()
            ));
        }
        key
    };
    Ok(Some(Search {
        provider,
        key,
        url: s.url,
    }))
}

/// `~/.plasma/trusted`: one absolute directory per line.
fn trust_file() -> Result<PathBuf, String> {
    plasma_kernel::prompt::global()
        .map(|g| g.join("trusted"))
        .ok_or_else(|| "set HOME".to_owned())
}

fn trusted() -> Vec<PathBuf> {
    plasma_kernel::prompt::trusted()
}

fn trust(arg: Option<&str>) -> Result<u8, String> {
    match arg {
        Some("--list") => {
            for d in trusted() {
                println!("{}", d.display());
            }
            return Ok(0);
        }
        Some(a) => return Err(format!("unknown argument `{a}`; see plasma --help")),
        None => {}
    }
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))?;
    let root = plasma_kernel::prompt::root(&cwd);
    if trusted().contains(&root) {
        println!("already trusted: {}", root.display());
        return Ok(0);
    }
    let file = trust_file()?;
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let sep = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    std::fs::write(&file, format!("{text}{sep}{}\n", root.display()))
        .map_err(|e| format!("{}: {e}", file.display()))?;
    println!("trusted {}", root.display());
    Ok(0)
}

const INIT: &str = r#"# Settings for plasma in this directory and below. Every .plasma folder from
# ~/.plasma down to the working directory is a layer, read outermost first:
# the innermost `model` wins and rules add up (deny > ask > allow).
# Allow rules outside ~/.plasma apply only after `plasma trust` in the project.

# model = "anthropic/claude-sonnet-5-5"
# effort = "high"                    # a level of your model; /effort lists them
# fast = false                       # GPT priority tier: faster, costs more; /fast toggles a session

# [cache]                             # Anthropic prompt-cache warming: idle pings that refresh the cached prefix
# warm = false
# interval = "auto"                   # "auto" (4m for the 5m cache) or 45s, 4m, 1h
# duration = "30m"                    # stop warming after this much idle time
# [compaction]
# buffer = "20%"                      # context kept free before compacting: tokens or a percentage; default 33000
# [agents]
# max_concurrent = 16                 # subagents running at once across all sessions; the rest wait; default unlimited
# [resources]                         # warn the agent and the status line when disk or memory runs low
# enabled = true
# disk_min_free = "10GiB"             # a size or a percentage; default 10GiB or 5% of the volume, the smaller
# memory_min_available = "10%"        # default 10% of physical memory

# [[rule]]
# tool = "shell"
# pattern = "cargo test*"
# action = "allow"

# Web access applies only from ~/.plasma and trusted layers.
# [web]
# allow_private = false               # let web_fetch reach localhost and private networks
# [web.search]                        # web_search uses Exa with no key unless you set this
# provider = "exa"                    # exa, brave, tavily, searxng or none (turns web_search off)
# key_env = "BRAVE_API_KEY"           # env var holding the key, else credentials/web-search
# url = "http://localhost:8080"       # searxng instance; optional endpoint override otherwise
# MCP servers, from ~/.plasma and trusted projects only (a server is a command
# to run). Their tools are named mcp__<server>__<tool> and ask by default; allow
# a server with a rule: tool = "mcp", pattern = "mcp__github__*".
# [mcp.github]
# url = "https://api.githubcopilot.com/mcp/"
# headers = { Authorization = "Bearer ${GITHUB_TOKEN}" }
# [mcp.files]
# command = "npx"
# args = ["-y", "@modelcontextprotocol/server-filesystem", "."]
# tools = ["read_text_file"]         # optional allowlist; timeout_s = 60

# Other files plasma reads from this folder:
#   SYSTEM.md        replaces the built-in system prompt (innermost wins)
#   APPEND.md        appended to the system prompt (every layer, outermost first)
#   agents/*.md      agent definitions (frontmatter: name, description, tools, model)
#   workflows/*.js   workflow scripts
# `plasma config` shows what is in effect; `plasma config --prompt` prints the prompt.
"#;

fn init() -> Result<u8, String> {
    let file = Path::new(".plasma/config.toml");
    if file.exists() {
        return Err(format!("{} already exists", file.display()));
    }
    std::fs::create_dir_all(".plasma").map_err(|e| e.to_string())?;
    std::fs::write(file, INIT).map_err(|e| format!("{}: {e}", file.display()))?;
    println!("created {}", file.display());
    println!("add SYSTEM.md or APPEND.md next to it to change the system prompt");
    Ok(0)
}

fn config(arg: Option<&str>) -> Result<u8, String> {
    let l = load()?;
    let env = plasma_kernel::prompt::Env::detect(Path::new(&l.dir))?;
    let system = plasma_kernel::prompt::build(&env);
    match arg {
        Some("--prompt") => {
            println!("{system}");
            return Ok(0);
        }
        Some(a) => return Err(format!("unknown argument `{a}`; see plasma --help")),
        None => {}
    }
    let root = plasma_kernel::prompt::root(Path::new(&l.dir));
    println!("project    {}", root.display());
    println!(
        "model      {}",
        l.model
            .as_deref()
            .unwrap_or("none (set `model` in config.toml)")
    );
    println!("wording    {}", env.wording.label());
    println!("rules      {}", l.rule_count);
    if !l.mcp.is_empty() {
        let names: Vec<&str> = l.mcp.iter().map(|s| s.name.as_str()).collect();
        println!("mcp        {}", names.join(", "));
    }
    println!("web        {}", web_text(&l));
    println!("agents     {}", agents_text(&l));
    println!(
        "system     {}",
        env.base
            .as_ref()
            .map_or("built-in".to_owned(), |(p, _)| p.display().to_string())
    );
    println!(
        "prefix     ~{} tokens",
        plasma_kernel::prompt::estimate(&plasma_kernel::prompt::prefix(&system, &l.web))
    );
    println!("layers (outermost first):");
    if l.layers.is_empty() {
        println!("  none: run `plasma init` here or in ~ to create one");
    }
    for x in &l.layers {
        let d = &x.dir;
        let found: Vec<&str> = [
            "config.toml",
            "SYSTEM.md",
            "APPEND.md",
            "agents",
            "workflows",
        ]
        .into_iter()
        .filter(|f| d.join(f).exists())
        .collect();
        let mut trust = match (x.trusted, x.ignored) {
            (true, _) => "trusted".to_owned(),
            (false, 0) => "untrusted".to_owned(),
            (false, 1) => "untrusted, 1 allow rule ignored".to_owned(),
            (false, n) => format!("untrusted, {n} allow rules ignored"),
        };
        match x.mcp_ignored {
            0 => {}
            1 => trust.push_str(", 1 mcp server ignored"),
            n => trust.push_str(&format!(", {n} mcp servers ignored")),
        }
        println!("  {}  {}  ({trust})", d.display(), found.join(" "));
    }
    let agents = root.join("AGENTS.md");
    let agents = agents.is_file().then_some(agents);
    if let Some(p) = agents {
        println!("instructions {}", p.display());
    }
    Ok(0)
}

struct Running {
    exporter: Option<otlp::Worker>,
    kernel: Kernel,
    stop: CancellationToken,
    server: tokio::task::JoinHandle<Result<(), plasma_kernel::Error>>,
    url: String,
    #[cfg_attr(unix, allow(dead_code))]
    password: String,
    registration: PathBuf,
    /// Open event streams: this TUI's and any other `plasma` attached to it.
    clients: watch::Receiver<usize>,
}

impl Running {
    /// The registration stays until the store is released, so a stop that
    /// hangs leaves a server that `plasma stop` and the TUI can still find.
    /// Only a file that still names this process is removed: a server that
    /// started after the release has written its own.
    async fn stop(self) {
        lifecycle::exit_after_stop_wait();
        self.stop.cancel();
        let _ = self.server.await;
        self.kernel.shutdown().await;
        let ours = std::fs::read_to_string(&self.registration)
            .ok()
            .and_then(|t| toml::from_str::<serde_json::Value>(&t).ok())
            .is_some_and(|v| v["pid"].as_u64() == Some(u64::from(std::process::id())));
        if ours {
            let _ = std::fs::remove_file(&self.registration);
        }
        if let Some(exporter) = self.exporter {
            exporter.finish().await;
        }
    }
}

#[derive(serde::Serialize)]
struct RegFile<'a> {
    version: &'a str,
    url: &'a str,
    pid: u32,
    password: &'a str,
    yolo: bool,
    exe: Option<String>,
    started: u64,
}

/// Opens the store and serves it. `None` when another process holds the
/// store; its registration names the server to use instead.
async fn start(l: &Loaded, port: u16, yolo: bool) -> Result<Option<Running>, String> {
    std::fs::create_dir_all(&l.paths.data).map_err(|e| e.to_string())?;
    let mut cfg = plasma_kernel::Config::new(l.cells.clone(), l.paths.creds());
    cfg.model = l.model.clone();
    if let Some(e) = &l.effort {
        cfg.effort = e.clone();
    }
    cfg.fast = l.fast;
    cfg.cache = l.cache;
    cfg.suggestion_preferences = l.suggestion_preferences.clone();
    cfg.buffer = l.buffer;
    cfg.max_agents = l.max_agents;
    cfg.resources = l.resources.clone();
    if cfg!(debug_assertions) {
        cfg.resources.fake = std::env::var_os("PLASMA_TEST_RESOURCES_FILE").map(PathBuf::from);
        if let Some(ms) = std::env::var("PLASMA_TEST_RESOURCES_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            cfg.resources.interval = Duration::from_millis(ms);
        }
    }
    cfg.skills = l.skills;
    cfg.stems = plasma_kernel::prompt::global().map(|g| g.join("stems"));
    cfg.rules = l.rules.clone();
    cfg.discover = true;
    cfg.web = Arc::clone(&l.web);
    cfg.mcp = l.mcp.clone();
    cfg.mcp_off = l.mcp_off.clone();
    cfg.aclp = plasma_kernel::bindings::resolve(&l.aclp, |v| std::env::var(v).ok())?;
    cfg.rules.set_yolo(yolo);
    let kernel = match Kernel::open(&l.paths.data, cfg) {
        Ok(k) => k,
        Err(plasma_kernel::Error::Store(plasma_store::Error::Locked(_))) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| format!("cannot listen on 127.0.0.1:{port}: {e}"))?;
    let url = format!(
        "http://{}/",
        listener.local_addr().map_err(|e| e.to_string())?
    );
    let password = password()?;
    let registration = l.paths.registration();
    write_private(
        &registration,
        &toml::to_string(&RegFile {
            version: &served_version(),
            url: &url,
            pid: std::process::id(),
            password: &password,
            yolo,
            exe: std::env::current_exe()
                .ok()
                .map(|p| p.display().to_string()),
            started: now_ms(),
        })
        .map_err(|e| e.to_string())?,
    )?;
    let exporter = diagnostics::init();
    let stop = CancellationToken::new();
    let (clients, watching) = watch::channel(0);
    let opts = Opts {
        dir: l.dir.clone(),
        password: password.clone(),
        version: served_version(),
        model: l.model.clone(),
        config: Some(l.paths.file()),
        cells: l.paths.cells(),
        oauth: plasma_provider::OAuth::default(),
        clients,
    };
    let server = tokio::spawn(plasma_server::serve(
        kernel.clone(),
        listener,
        opts,
        stop.clone(),
    ));
    Ok(Some(Running {
        exporter,
        kernel,
        stop,
        server,
        url,
        password,
        registration,
        clients: watching,
    }))
}

async fn run(args: &[String]) -> Result<u8, String> {
    let mut launch = json!({});
    let mut yolo = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-c" | "--continue" => launch["continue"] = json!(true),
            "-s" | "--session" => {
                launch["sessionID"] = json!(it.next().ok_or("--session needs an id")?);
            }
            "--inline" => launch["screen"] = json!("inline"),
            "--yolo" => yolo = true,
            other => return Err(format!("unknown argument `{other}`; see plasma --help")),
        }
    }
    let l = load()?;
    yolo |= l.yolo;
    let tui = tui_bin()?;
    #[cfg(unix)]
    let (url, password, running) = {
        let (url, password) = daemon::ensure(&l, yolo).await?;
        (url, password, None::<Running>)
    };
    #[cfg(not(unix))]
    let (url, password, running) = {
        let running = start(&l, 0, yolo).await?;
        let (url, password) = match &running {
            Some(r) => (r.url.clone(), r.password.clone()),
            None => discover(&l.paths.registration(), yolo).await?,
        };
        (url, password, running)
    };
    tokio::spawn(async { while tokio::signal::ctrl_c().await.is_ok() {} });
    launch["directory"] = json!(l.dir);
    let handshake = json!({
        "version": 1,
        "endpoint": { "url": url, "auth": { "username": "plasma", "password": password } },
        "clientVersion": VERSION,
        "tuiBin": tui,
        "registrationFile": cfg!(unix).then(|| l.paths.registration()),
        "args": launch,
    });
    let stop = terminated(true);
    tokio::pin!(stop);
    let handshake = handshake.to_string();
    let (code, signalled) = {
        let tui = launch_tui(&tui, &handshake, &mut stop);
        tokio::pin!(tui);
        let mut poll = tokio::time::interval(POLL);
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut failed = String::new();
        loop {
            tokio::select! {
                biased;
                r = &mut tui => break r,
                _ = poll.tick() => {
                    match revive_server(&l, yolo).await {
                        Ok(()) => failed.clear(),
                        Err(e) if failed != e => {
                            eprintln!("plasma: {e}");
                            failed = e;
                        }
                        Err(_) => {}
                    }
                }
            }
        }
    };
    let Some(mut r) = running else {
        return code;
    };
    // Another `plasma` may be attached to this server mid-turn; keep serving
    // until its stream closes. This TUI's own stream closes as it exits.
    let attached = !signalled
        && tokio::time::timeout(Duration::from_secs(1), r.clients.wait_for(|n| *n == 0))
            .await
            .is_err();
    if attached {
        eprintln!("plasma: another client is attached; serving until it disconnects");
        tokio::select! {
            _ = r.clients.wait_for(|n| *n == 0) => {}
            _ = &mut stop => {}
        }
    }
    r.stop().await;
    code
}

const POLL: std::time::Duration = std::time::Duration::from_secs(2);

/// While the TUI runs, a gone registration with no service that owns the
/// store gets a fresh detached server, the same rules a launch follows, so
/// the TUI follows the new registration instead of staying on `reconnecting`.
/// Returns the failure to report, so a repeated one prints once.
async fn revive_server(l: &Loaded, yolo: bool) -> Result<(), String> {
    #[cfg(unix)]
    return daemon::revive(l, yolo).await;
    #[cfg(not(unix))]
    {
        let _ = (l, yolo);
        std::future::pending().await
    }
}

/// SIGTERM, and SIGHUP when `hup`; otherwise SIGHUP is swallowed. Ctrl-C is
/// not here: in the terminal it belongs to the TUI. Returns the signal's name.
async fn terminated(hup: bool) -> &'static str {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut term), Ok(mut hup_sig)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
        ) else {
            return std::future::pending().await;
        };
        loop {
            tokio::select! {
                _ = term.recv() => return "SIGTERM",
                _ = hup_sig.recv() => if hup { return "SIGHUP" },
            }
        }
    }
    #[cfg(not(unix))]
    std::future::pending().await
}

/// Runs the TUI to its exit. A stop signal is passed on as SIGTERM, so the
/// TUI restores the terminal; the flag says whether one arrived.
async fn launch_tui(
    bin: &Path,
    handshake: &str,
    stop: &mut std::pin::Pin<&mut impl std::future::Future<Output = &'static str>>,
) -> (Result<u8, String>, bool) {
    let mut child = match tokio::process::Command::new(bin)
        .stdin(std::process::Stdio::piped())
        .env_remove("PLASMA_PASSWORD")
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return (Err(format!("cannot start {}: {e}", bin.display())), false),
    };
    if let Some(mut stdin) = child.stdin.take()
        && let Err(e) = stdin.write_all(format!("{handshake}\n").as_bytes()).await
    {
        let _ = child.kill().await;
        return (Err(format!("cannot write the handshake: {e}")), false);
    }
    let (status, signalled) = tokio::select! {
        s = child.wait() => (s, false),
        _ = stop.as_mut() => {
            if let Some(pid) = child.id() {
                let _ = tokio::process::Command::new("kill")
                    .arg("-TERM")
                    .arg(pid.to_string())
                    .status()
                    .await;
            }
            (child.wait().await, true)
        }
    };
    if status.as_ref().is_ok_and(|s| s.code().is_none()) {
        reset_terminal();
    }
    let code = status
        .map_err(|e| e.to_string())
        .map(|s| s.code().and_then(|c| u8::try_from(c).ok()).unwrap_or(1));
    (code, signalled)
}

/// What the TUI turns on, off again, for a TUI that was killed before it could
/// restore the terminal: mouse, focus, paste, keyboard protocol, cursor, alt screen.
const TERMINAL_RESET: &str =
    "\x1b[?1006l\x1b[?1003l\x1b[?1002l\x1b[?1000l\x1b[?1004l\x1b[?2004l\x1b[<u\x1b[?25h\x1b[?1049l";

fn reset_terminal() {
    use std::io::{IsTerminal, Write};
    let mut out = std::io::stdout();
    if out.is_terminal() {
        let _ = out.write_all(TERMINAL_RESET.as_bytes());
        let _ = out.flush();
    }
}

fn tui_bin() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("PLASMA_TUI_BIN").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(p));
    }
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|e| e.to_string())?;
    let p = exe.with_file_name("plasma-tui");
    if p.is_file() {
        return Ok(p);
    }
    Err(missing_tui(
        &exe,
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
    ))
}

/// `install.sh` puts the pair in `~/.local/share/plasma/bin`; a copy of
/// `plasma` somewhere else is told where its TUI is.
fn missing_tui(exe: &Path, home: Option<&Path>) -> String {
    let mut msg = format!(
        "plasma-tui not found next to {}; install it with `cargo install plasma-tui`, build it with `cargo build -p plasma-tui`, or set PLASMA_TUI_BIN",
        exe.display()
    );
    let installed = home.map(|h| h.join(".local/share/plasma/bin/plasma-tui"));
    if let Some(p) = installed.filter(|p| p.is_file()) {
        msg.push_str(&format!("; an installed one is at {}", p.display()));
    }
    msg
}

#[cfg(not(unix))]
/// The server another process registered, once it answers with the
/// registered credentials. The file can lag behind the store lock (a server
/// still starting, or one killed before it removed the file), so it is read
/// again until the deadline.
async fn discover(path: &Path, yolo: bool) -> Result<(String, String), String> {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let err = match registered(path) {
            Ok((u, p, active)) => match probe(&u, &p).await {
                Ok(()) if active != yolo => {
                    return Err(
                        "existing server YOLO mode differs; run `plasma stop` before changing modes".into(),
                    );
                }
                Ok(()) => return Ok((u, p)),
                Err(e) => format!("another plasma holds the store, but its server at {u} {e}"),
            },
            Err(e) => e,
        };
        if std::time::Instant::now() >= deadline {
            return Err(err);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(not(unix))]
fn registered(path: &Path) -> Result<(String, String, bool), String> {
    let text = std::fs::read_to_string(path).map_err(|e| {
        format!(
            "another plasma holds the store but {} is unreadable: {e}",
            path.display()
        )
    })?;
    let v: serde_json::Value = toml::from_str(&text).map_err(|e| e.to_string())?;
    match (v["url"].as_str(), v["password"].as_str()) {
        (Some(u), Some(p)) => Ok((
            u.to_owned(),
            p.to_owned(),
            v["yolo"].as_bool().unwrap_or(false),
        )),
        _ => Err(format!("{} has no url or password", path.display())),
    }
}

async fn probe(url: &str, password: &str) -> Result<(), String> {
    let endpoint = plasma_protocol::Endpoint::parse(url)
        .map_err(|e| e.to_string())?
        .with_password(password);
    let client = plasma_protocol::Client::new(endpoint)
        .map_err(|e| e.to_string())?
        .with_timeout(Duration::from_secs(1));
    client
        .server_info()
        .await
        .map(|_| ())
        .map_err(|e| format!("did not answer: {e}"))
}

async fn serve(args: &[String]) -> Result<u8, String> {
    let mut port = 0;
    let mut yolo = false;
    let mut detached = false;
    let mut managed = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--yolo" => yolo = true,
            "--detached" => detached = true,
            "--managed" => managed = true,
            "--port" => {
                let n = it.next().ok_or("--port needs a number")?;
                port = n.parse().map_err(|_| format!("bad port `{n}`"))?;
            }
            _ => return Err("usage: plasma serve [--port <n>] [--yolo]".into()),
        }
    }
    #[cfg(unix)]
    {
        if detached {
            daemon::detach();
        }
        daemon::raise_nofile();
    }
    lifecycle::log_panics();
    let l = load()?;
    yolo |= l.yolo;
    let mut waiting = false;
    let r = loop {
        match start(&l, port, yolo).await? {
            Some(r) => break r,
            None if managed => {
                if !std::mem::replace(&mut waiting, true) {
                    eprintln!(
                        "plasma: {} server pid {} waiting for the store held by pid {}",
                        now_ms() / 1000,
                        std::process::id(),
                        plasma_store::lock_holder(&l.paths.data)
                            .map_or_else(|| "?".to_owned(), |p| p.to_string())
                    );
                }
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            None if detached => return Ok(0),
            None => return Err("another plasma already serves this store".into()),
        }
    };
    if yolo {
        eprintln!(
            "plasma: YOLO mode: permission prompts bypassed, including outside the project; deny rules and safety checks still apply"
        );
    }
    if !detached {
        println!(
            "{}",
            json!({ "url": r.url, "registration": r.registration })
        );
    }
    let pid = std::process::id();
    eprintln!(
        "plasma: {} server pid {pid} serving {}",
        now_ms() / 1000,
        r.url
    );
    let signal = tokio::select! {
        _ = tokio::signal::ctrl_c() => "SIGINT",
        signal = terminated(!detached) => signal,
    };
    eprintln!(
        "plasma: {} server pid {pid} stopping on {signal}",
        now_ms() / 1000
    );
    r.stop().await;
    eprintln!("plasma: {} server pid {pid} stopped", now_ms() / 1000);
    Ok(0)
}

#[cfg(unix)]
async fn stop(args: &[String]) -> Result<u8, String> {
    let force = match args {
        [] => false,
        [f] if f == "--force" => true,
        _ => return Err("usage: plasma stop [--force]".into()),
    };
    daemon::stop(&load()?, force).await
}

#[cfg(not(unix))]
async fn stop(_: &[String]) -> Result<u8, String> {
    Err("plasma stop needs a unix platform; here the server ends with plasma".into())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

async fn login(sub: Option<&str>) -> Result<u8, String> {
    let cell = sub.ok_or("usage: plasma login <provider>")?;
    if cell != "chatgpt" {
        return login_key(cell).await;
    }
    let paths = Paths::get()?;
    let oauth = plasma_provider::OAuth::default();
    let login = plasma_provider::login_url(&oauth).map_err(|e| e.to_string())?;
    println!(
        "Open this URL to log in, or paste the redirect URL here:\n\n  {}\n",
        login.url
    );
    plasma_kernel::open_url(&login.url);
    let mut line = String::new();
    let mut stdin = BufReader::new(tokio::io::stdin());
    let input = tokio::select! {
        r = plasma_provider::callback(&oauth, &login) => r.map_err(|e| e.to_string())?,
        r = stdin.read_line(&mut line) => {
            r.map_err(|e| e.to_string())?;
            line.trim().to_owned()
        }
    };
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    let cred = plasma_provider::complete_login(&http, &oauth, &login, &input, &paths.creds())
        .await
        .map_err(|e| e.to_string())?;
    println!(
        "Logged in{}. Use model chatgpt/<model>.",
        cred.account()
            .map(|a| format!(" as {a}"))
            .unwrap_or_default()
    );
    Ok(0)
}

#[cfg(unix)]
async fn login_key(cell: &str) -> Result<u8, String> {
    let key = read_secret(&format!("{cell} API key: "))?;
    if key.is_empty() {
        return Err("no key given".into());
    }
    let l = load()?;
    let (url, password) = daemon::ensure(&l, l.yolo).await?;
    let ep = plasma_protocol::Endpoint::parse(&url)
        .map_err(|e| e.to_string())?
        .with_password(password);
    plasma_protocol::Client::new(ep)
        .map_err(|e| e.to_string())?
        .connect_key(None, cell, &key)
        .await
        .map_err(|e| e.to_string())?;
    println!("logged in to {cell}");
    Ok(0)
}

#[cfg(not(unix))]
async fn login_key(_: &str) -> Result<u8, String> {
    Err("plasma login <provider> needs a Unix server".into())
}

/// A line from stdin; typed without echo when stdin is a terminal.
fn read_secret(label: &str) -> Result<String, String> {
    use std::io::{BufRead, IsTerminal, Write};
    let tty = std::io::stdin().is_terminal();
    let stty = |arg: &str| {
        let _ = std::process::Command::new("stty")
            .arg(arg)
            .stdin(std::process::Stdio::inherit())
            .status();
    };
    if tty {
        eprint!("{label}");
        let _ = std::io::stderr().flush();
        stty("-echo");
    }
    let mut line = String::new();
    let res = std::io::stdin().lock().read_line(&mut line);
    if tty {
        stty("echo");
        eprintln!();
    }
    res.map_err(|e| format!("cannot read the key: {e}"))?;
    Ok(line.trim().to_owned())
}

fn logout(sub: Option<&str>) -> Result<u8, String> {
    let cell = sub.ok_or("usage: plasma logout <provider>")?;
    let creds = Paths::get()?.creds();
    if cell == "chatgpt" {
        plasma_provider::logout(&creds).map_err(|e| e.to_string())?;
    } else {
        if !cell
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(format!("no provider named {cell}"));
        }
        match std::fs::remove_file(creds.join(cell)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("cannot remove the {cell} key: {e}"));
            }
            _ => {}
        }
    }
    println!("logged out of {cell}");
    Ok(0)
}

async fn doctor() -> Result<u8, String> {
    let l = load()?;
    let tui = tui_bin();
    let tui_version = match &tui {
        Ok(p) => match tokio::time::timeout(
            Duration::from_secs(5),
            tokio::process::Command::new(p)
                .arg("--version")
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true)
                .output(),
        )
        .await
        {
            Ok(Ok(o)) => String::from_utf8_lossy(&o.stdout).trim().to_owned(),
            Ok(Err(e)) => format!("cannot run: {e}"),
            Err(_) => "did not answer --version".into(),
        },
        Err(e) => e.clone(),
    };
    let p = paint::Paint::stdout();
    let row = |label: &str, val: String| println!("{} {val}", p.bold(&format!("{label:<10}")));
    row("plasma", VERSION.to_owned());
    row("tui", tui_version);
    #[cfg(unix)]
    row("server", daemon::status(&l).await);
    row("data", l.paths.data.display().to_string());
    row("config", l.paths.file().display().to_string());
    row("cells dir", l.paths.cells().display().to_string());
    row(
        "model",
        l.model
            .clone()
            .unwrap_or_else(|| p.yellow("none (set `model` in config.toml or PLASMA_MODEL)")),
    );
    for x in &l.layers {
        let trust = if x.trusted {
            p.green("trusted")
        } else {
            p.yellow("untrusted")
        };
        row("layer", format!("{} ({trust})", x.dir.display()));
    }
    row("rules", format!("{} from config.toml", l.rule_count));
    let applied = l
        .aclp
        .iter()
        .filter(|f| f.entry.enabled && f.trusted)
        .count();
    row(
        "aclp",
        format!("{} configured, {applied} apply", l.aclp.len()),
    );
    row("web", web_text(&l));
    row("agents", agents_text(&l));
    let env = plasma_kernel::prompt::Env::detect(Path::new(&l.dir))?;
    let system = plasma_kernel::prompt::build(&env);
    row("wording", env.wording.label());
    row(
        "system",
        format!(
            "{} ({} bytes)",
            env.base
                .as_ref()
                .map_or("built-in".to_owned(), |(f, _)| f.display().to_string()),
            system.len()
        ),
    );
    row(
        "prefix",
        format!(
            "~{} tokens (system prompt and tool specs, first request)",
            plasma_kernel::prompt::estimate(&plasma_kernel::prompt::prefix(&system, &l.web))
        ),
    );
    let mcp_ok = mcp_status(&l).await?;
    println!("{}", p.bold("cells:"));
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    for c in &l.cells {
        let auth = match plasma_provider::key(&http, c, &l.paths.creds()).await {
            Ok(Some(_)) => p.green("ready"),
            Ok(None) => p.dim("no credential needed"),
            Err(_) => p.yellow("no credential"),
        };
        println!(
            "  {} {} {auth} {}",
            p.bold(&format!("{:<18}", c.name)),
            p.dim(&format!("{:<40}", c.base_url)),
            p.dim(&format!(
                "effort discovery {}",
                c.reasoning.discovery.as_str()
            ))
        );
    }
    effort_status(&l).await;
    Ok(u8::from(!mcp_ok))
}

/// The reasoning levels of the selected model, learned the way a session
/// learns them, and where they came from.
async fn effort_status(l: &Loaded) {
    let p = paint::Paint::stdout();
    let Ok(http) = plasma_provider::http_client() else {
        return;
    };
    let Some((name, id)) = l
        .model
        .as_deref()
        .and_then(|m| m.split('#').next()?.split_once('/'))
    else {
        return;
    };
    let Some(cell) = l.cells.iter().find(|c| c.name == name) else {
        return;
    };
    if let Ok(key) = plasma_provider::key(&http, cell, &l.paths.creds()).await {
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            plasma_provider::discover(&http, cell, key.as_ref(), None),
        )
        .await;
    }
    let lv = cell.levels(id);
    println!("{}", p.bold("effort:"));
    let text = if lv.efforts.is_empty() {
        p.yellow("none; declare [[models]] efforts in the cell file or set discovery")
    } else {
        lv.efforts
            .iter()
            .map(|e| {
                if lv.default.as_ref() == Some(e) {
                    format!("{e} (default)")
                } else {
                    e.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "  {} {} {}",
        p.bold(&format!("{name}/{id}")),
        text,
        p.dim(&format!("from {}", lv.source.as_str()))
    );
}

/// Connects each configured MCP server and prints what its tools add to
/// every request, next to the first-request estimate. Returns whether all checks passed.
async fn mcp_status(l: &Loaded) -> Result<bool, String> {
    if l.mcp.is_empty() {
        return Ok(true);
    }
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    let servers = plasma_mcp::Servers::start(l.mcp.clone(), &http, PathBuf::from(&l.dir));
    servers.settled(Duration::from_secs(30)).await;
    let p = paint::Paint::stdout();
    println!("{}", p.bold("mcp:"));
    let mut total = 0;
    let mut ok = true;
    for s in servers.status() {
        total += s.tokens;
        let name = p.bold(&format!("{:<18}", s.name));
        let err = s.error.as_deref().or(match s.state {
            "connecting" => Some("did not settle within 30 seconds"),
            "needs_auth" => Some("authentication required"),
            _ => None,
        });
        match err {
            Some(e) => {
                ok = false;
                println!("  {name} {}", p.red(&format!("failed: {e}")));
            }
            None => {
                let rev = if s.protocol.is_empty() {
                    String::new()
                } else {
                    format!(", MCP {}", s.protocol)
                };
                println!(
                    "  {name} {} tools, {}",
                    s.tools,
                    p.dim(&format!("~{} tokens in every request{rev}", s.tokens))
                );
            }
        }
    }
    println!(
        "  {} {}",
        p.bold(&format!("{:<18}", "total")),
        p.dim(&format!("~{total} tokens added to the prefix"))
    );
    servers.shutdown().await;
    Ok(ok)
}

fn password() -> Result<String, String> {
    let mut b = [0u8; 24];
    getrandom::fill(&mut b).map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(b))
}

#[cfg(unix)]
fn write_private(p: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = p.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(text.as_bytes())
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, p).map_err(|e| format!("{}: {e}", p.display()))
}

#[cfg(test)]
mod config_tests {
    use super::{Buffer, FileCfg};

    #[test]
    fn reasoning_and_yolo_defaults_parse() -> Result<(), toml::de::Error> {
        let cfg: FileCfg = toml::from_str("reasoning = \"high\"\nyolo = true")?;
        assert!(cfg.effort.is_some());
        assert_eq!(cfg.yolo, Some(true));
        assert!(toml::from_str::<FileCfg>("reasoning = \"Not Valid!\"").is_err());
        assert!(toml::from_str::<FileCfg>("reasoning = \"high\"\neffort = \"low\"").is_err());
        assert_eq!(toml::from_str::<FileCfg>("fast = true")?.fast, Some(true));
        assert!(toml::from_str::<FileCfg>("fast = \"yes\"").is_err());
        Ok(())
    }

    #[test]
    fn cache_and_compaction_tables_parse_and_reject_unknown_keys() -> Result<(), toml::de::Error> {
        let c = toml::from_str::<FileCfg>(
            "[cache]\nwarm = true\ninterval = \"4m\"\nduration = \"1h\"\n[compaction]\nbuffer = \"20%\"\n",
        )?;
        assert_eq!(c.cache.and_then(|c| c.warm), Some(true));
        let n = toml::from_str::<FileCfg>("[compaction]\nbuffer = 30000\n")?;
        let b = n
            .compaction
            .and_then(|c| c.buffer)
            .ok_or_else(|| serde::de::Error::custom("no buffer"))?;
        assert_eq!(b.parse().ok(), Some(Buffer::Tokens(30_000)));
        assert!(toml::from_str::<FileCfg>("[cache]\nwarmth = 1\n").is_err());
        assert!(toml::from_str::<FileCfg>("[compaction]\nbuffer = 1.5\n").is_err());
        Ok(())
    }
}

#[cfg(not(unix))]
fn write_private(p: &Path, text: &str) -> Result<(), String> {
    std::fs::write(p, text).map_err(|e| format!("{}: {e}", p.display()))
}
