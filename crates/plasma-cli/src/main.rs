//! The foreground Plasma command.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use plasma_kernel::cache::{Cache, Interval};
use plasma_kernel::permission::Entry as RuleCfg;
use plasma_kernel::{Buffer, Kernel, Provider as SearchProvider, Rules, Search, Web};
use plasma_provider::{Effort, Provider};
use plasma_server::Opts;
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};

mod aclp;
mod diagnostics;
mod help;
mod insights;
mod keys;
mod mcp;
mod paint;
mod run;
mod secret;

const VERSION: &str = env!("PLASMA_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(text) = help::request(&args, VERSION) {
        print!("{text}");
        return ExitCode::SUCCESS;
    }
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return fail(&format!("cannot start the runtime: {e}")),
    };
    let res = rt.block_on(async {
        match args.first().map(String::as_str) {
            Some("--version" | "-V") => {
                println!("plasma {VERSION}");
                Ok(0)
            }
            Some("run") => run::exec(&args[1..]).await,
            Some("ask") => run::ask(&args[1..]).await,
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
            Some("sessions") => insights::sessions(&Paths::get()?.data, &args[1..]),
            Some("trace") => insights::trace(&Paths::get()?.data, &args[1..]),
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
    // Keep old config files readable without accepting other unknown keys.
    #[serde(default, rename = "fast")]
    _legacy_fast: serde::de::IgnoredAny,
    yolo: Option<bool>,
    memory: Option<bool>,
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
    /// Only the user-level layer (`~/.plasma/config.toml`) may define
    /// `[providers]`; project layers are rejected below.
    providers: Option<plasma_provider::Patches>,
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
    fast: Option<String>,
    strong: Option<String>,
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
    at: Option<String>,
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
            .or_else(|| {
                std::env::var_os("APPDATA")
                    .filter(|v| !v.is_empty() && cfg!(windows))
                    .map(PathBuf::from)
            })
            .or_else(|| plasma_store::home_dir().map(|h| h.join(".config")))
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

    fn creds(&self) -> PathBuf {
        self.data.join("credentials")
    }
}

struct Loaded {
    paths: Paths,
    providers: Vec<Provider>,
    configured_providers: std::collections::HashSet<String>,
    model: Option<String>,
    effort: Option<Effort>,
    cache: Cache,
    buffer: Buffer,
    max_agents: Option<usize>,
    fast_model: Option<String>,
    strong_model: Option<String>,
    resources: plasma_kernel::resources::Settings,
    yolo: bool,
    memory: bool,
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
    let legacy_dir = paths.config.join("cells");
    let migrated =
        plasma_provider::migrate_cells(&legacy_dir, &paths.file()).map_err(|e| e.to_string())?;
    for name in &migrated.moved {
        eprintln!(
            "plasma: migrated provider `{name}` into {}",
            paths.file().display()
        );
    }
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))?;
    let list = trusted();
    let global = plasma_kernel::prompt::global();
    let mut layers = Vec::new();
    let mut model = None;
    let mut effort = None;
    let mut cache = Cache::default();
    let mut buffer = Buffer::default();
    let mut max_agents = None;
    let mut fast_model = None;
    let mut strong_model = None;
    let mut resources = plasma_kernel::resources::Settings::default();
    let mut yolo = false;
    let mut memory = true;
    let mut suggestion_preferences = None;
    let mut skills = plasma_kernel::skills::Settings::default();
    let mut rules = Rules::default();
    let mut rule_count = 0;
    let mut providers = plasma_provider::Patches::new();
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
            if let Some(c) = cfg.compaction {
                if let Some(b) = c.buffer {
                    buffer = b.parse().map_err(at)?;
                }
                if let Some(a) = c.at {
                    buffer = Buffer::at(&a).map_err(at)?;
                }
            }
            if let Some(a) = &cfg.agents {
                let tier = |v: &Option<String>, key: &str| match v {
                    Some(m) if !m.contains('/') => Err(format!(
                        "{}: agents.{key} must be <provider>/<model>",
                        file.display()
                    )),
                    v => Ok(v.clone()),
                };
                fast_model = tier(&a.fast, "fast")?.or(fast_model);
                strong_model = tier(&a.strong, "strong")?.or(strong_model);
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
                memory = cfg.memory.unwrap_or(true);
                suggestion_preferences = cfg
                    .prompt_suggestions
                    .unwrap_or(false)
                    .then(|| dir.join("APPEND.md"));
                if let Some(p) = cfg.providers {
                    providers = p;
                }
            } else if cfg.memory.is_some() {
                return Err(format!(
                    "{}: memory is only allowed in ~/.plasma/config.toml",
                    file.display()
                ));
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
            } else if cfg.providers.is_some() {
                return Err(format!(
                    "{}: [providers] is only allowed in {}",
                    file.display(),
                    paths.file().display()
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
    let configured_providers: std::collections::HashSet<String> =
        providers.keys().cloned().collect();
    let providers =
        plasma_provider::catalog(&providers, &paths.file()).map_err(|e| e.to_string())?;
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
        providers,
        configured_providers,
        model,
        effort,
        cache,
        buffer,
        max_agents,
        fast_model,
        strong_model,
        resources,
        yolo,
        memory,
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
        Some(s) if s.provider == SearchProvider::Exa && s.key.is_none() => {
            "exa (keyless)".to_owned()
        }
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
        "exa" => SearchProvider::Exa,
        "brave" => SearchProvider::Brave,
        "tavily" => SearchProvider::Tavily,
        "searxng" => SearchProvider::Searxng,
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
    let key = if provider == SearchProvider::Searxng {
        if s.url.is_none() {
            return Err("web.search: searxng needs `url`".to_owned());
        }
        None
    } else {
        let name = s
            .key_env
            .as_deref()
            .or((provider == SearchProvider::Exa).then_some("EXA_API_KEY"));
        let env = name.and_then(|n| std::env::var(n).ok());
        let file = std::fs::read_to_string(creds.join("web-search")).ok();
        let key = [env, file]
            .into_iter()
            .flatten()
            .map(|k| k.trim().to_owned())
            .find(|k| !k.is_empty());
        if key.is_none() && provider != SearchProvider::Exa {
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

# [cache]                             # Anthropic prompt-cache warming: idle pings that refresh the cached prefix
# warm = false
# interval = "auto"                   # "auto" (4m for the 5m cache) or 45s, 4m, 1h
# duration = "30m"                    # stop warming after this much idle time
# [compaction]
# buffer = "20%"                      # context kept free before compacting: tokens or a percentage; default 33000
# at = "80%"                          # or compact once this much of the window is filled, 50% to 95%; wins over buffer
# [agents]
# max_concurrent = 16                 # subagents running at once across all sessions; the rest wait; default unlimited
# fast = "gemini/gemini-3-flash"      # model for subagents spawned with model = "fast" (search, triage, reads)
# strong = "anthropic/claude-opus-5"  # model for subagents spawned with model = "strong"; unset tiers inherit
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
        let found: Vec<&str> = ["config.toml", "SYSTEM.md", "APPEND.md", "agents"]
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
    kernel: Kernel,
    local: plasma_server::Local,
    yolo: bool,
}

impl Running {
    async fn stop(self) {
        let Self { kernel, local, .. } = self;
        drop(local);
        kernel.shutdown().await;
    }
}

fn start(l: &Loaded, yolo: bool, memory: plasma_kernel::Memory) -> Result<Running, String> {
    std::fs::create_dir_all(&l.paths.data).map_err(|e| e.to_string())?;
    let mut cfg = plasma_kernel::Config::new(l.providers.clone(), l.paths.creds());
    cfg.model = l.model.clone();
    if let Some(e) = &l.effort {
        cfg.effort = e.clone();
    }
    cfg.cache = l.cache;
    cfg.suggestion_preferences = l.suggestion_preferences.clone();
    cfg.buffer = l.buffer;
    cfg.max_agents = l.max_agents;
    cfg.fast_model = l.fast_model.clone();
    cfg.strong_model = l.strong_model.clone();
    cfg.resources = l.resources.clone();
    #[cfg(debug_assertions)]
    {
        cfg.resources.fake = std::env::var_os("PLASMA_TEST_RESOURCES_FILE").map(PathBuf::from);
        if let Ok(v) = std::env::var("PLASMA_TEST_RESOURCES_INTERVAL_MS") {
            let ms = v
                .parse()
                .map_err(|e| format!("PLASMA_TEST_RESOURCES_INTERVAL_MS: {e}"))?;
            cfg.resources.interval = Duration::from_millis(ms);
        }
    }
    cfg.skills = l.skills;
    cfg.rules = l.rules.clone();
    cfg.discover = true;
    cfg.web = Arc::clone(&l.web);
    cfg.mcp = l.mcp.clone();
    cfg.mcp_off = l.mcp_off.clone();
    cfg.aclp = plasma_kernel::bindings::resolve(&l.aclp, |v| std::env::var(v).ok())?;
    cfg.rules.set_yolo(yolo);
    cfg.memory = if l.memory {
        memory
    } else {
        plasma_kernel::Memory::Off
    };
    diagnostics::init();
    let kernel = Kernel::open(&l.paths.data, cfg).map_err(|e| e.to_string())?;
    let local = plasma_server::Local::new(
        kernel.clone(),
        Opts {
            dir: l.dir.clone(),
            version: VERSION.to_owned(),
            model: l.model.clone(),
            config: Some(l.paths.file()),
            oauth: plasma_provider::OAuth::default(),
        },
    );
    Ok(Running {
        kernel,
        local,
        yolo,
    })
}

async fn run(args: &[String]) -> Result<u8, String> {
    let mut launch = plasma_tui::wiring::LaunchArgs::default();
    let mut yolo = false;
    let mut private = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-c" | "--continue" => launch.continue_session = true,
            "-s" | "--session" => {
                launch.session_id = Some(it.next().ok_or("--session needs an id")?.clone());
            }
            "--inline" => launch.screen = Some("inline".into()),
            "--yolo" => yolo = true,
            "--private" => private = true,
            other => return Err(format!("unknown argument `{other}`; see plasma --help")),
        }
    }
    let l = load()?;
    launch.directory = Some(l.dir.clone());
    let memory = if private {
        plasma_kernel::Memory::Off
    } else if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
        plasma_kernel::Memory::Interactive
    } else {
        plasma_kernel::Memory::ReadOnly
    };
    let runtime = start(&l, yolo || l.yolo, memory)?;
    let result = plasma_tui::run(runtime.local.client(), runtime.local.events(), launch).await;
    runtime.stop().await;
    result.map(|()| 0)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

async fn login(sub: Option<&str>) -> Result<u8, String> {
    let provider = sub.ok_or("usage: plasma login <provider>")?;
    if provider != "chatgpt" {
        return login_key(provider).await;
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

async fn login_key(provider: &str) -> Result<u8, String> {
    let key = secret::read_secret(&format!("{provider} API key: "))?;
    if key.is_empty() {
        return Err("no key given".into());
    }
    let l = load()?;
    let runtime = start(&l, l.yolo, plasma_kernel::Memory::Off)?;
    let result = runtime
        .local
        .client()
        .connect_key(None, provider, &key)
        .await;
    runtime.stop().await;
    result.map_err(|e| e.to_string())?;
    println!("logged in to {provider}");
    Ok(0)
}

fn logout(sub: Option<&str>) -> Result<u8, String> {
    let provider = sub.ok_or("usage: plasma logout <provider>")?;
    let creds = Paths::get()?.creds();
    if provider == "chatgpt" {
        plasma_provider::logout(&creds).map_err(|e| e.to_string())?;
    } else {
        if !provider
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(format!("no provider named {provider}"));
        }
        match std::fs::remove_file(creds.join(provider)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("cannot remove the {provider} key: {e}"));
            }
            _ => {}
        }
    }
    println!("logged out of {provider}");
    Ok(0)
}

async fn doctor() -> Result<u8, String> {
    let l = load()?;
    let p = paint::Paint::stdout();
    let row = |label: &str, val: String| println!("{} {val}", p.bold(&format!("{label:<10}")));
    row("plasma", VERSION.to_owned());
    row("data", l.paths.data.display().to_string());
    row("config", l.paths.file().display().to_string());
    for backup in plasma_provider::migrated_backups(&l.paths.config) {
        row(
            "migration",
            p.yellow(&format!(
                "backup of legacy providers at {} (safe to delete once verified)",
                backup.display()
            )),
        );
    }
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
    println!("{}", p.bold("providers:"));
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    for c in &l.providers {
        let source = if l.configured_providers.contains(&c.name) {
            "config"
        } else {
            "preset"
        };
        let auth = match plasma_provider::key(&http, c, &l.paths.creds()).await {
            Ok(Some(_)) => p.green("key present"),
            Ok(None) => p.dim("no key needed"),
            Err(_) => p.yellow("no key"),
        };
        println!(
            "  {} {} {} {} {auth} {}",
            p.bold(&format!("{:<18}", c.name)),
            p.dim(&format!("{:<7}", source)),
            p.dim(&format!("{:<16}", c.wire.as_str())),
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
    let Some(provider) = l.providers.iter().find(|c| c.name == name) else {
        return;
    };
    if let Ok(key) = plasma_provider::key(&http, provider, &l.paths.creds()).await {
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            plasma_provider::discover(&http, provider, key.as_ref(), None),
        )
        .await;
    }
    let lv = provider.levels(id);
    println!("{}", p.bold("effort:"));
    let text = if lv.efforts.is_empty() {
        p.yellow(
            "none; declare [[providers.<name>.models]] efforts in config.toml or set discovery",
        )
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
        Ok(())
    }

    #[test]
    fn legacy_fast_keys_do_not_prevent_loading_valid_configs() -> Result<(), toml::de::Error> {
        for value in [true, false] {
            let cfg: FileCfg = toml::from_str(&format!(
                "model = \"openai/gpt-5\"\nfast = {value}\nreasoning = \"high\"\nyolo = true"
            ))?;
            assert_eq!(cfg.model.as_deref(), Some("openai/gpt-5"));
            assert!(cfg.effort.is_some());
            assert_eq!(cfg.yolo, Some(true));
        }
        assert!(toml::from_str::<FileCfg>("fats = true").is_err());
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

    #[test]
    fn compaction_at_parses_a_percentage_from_50_to_95() -> Result<(), toml::de::Error> {
        let at = |v: &str| -> Result<Option<String>, toml::de::Error> {
            let c = toml::from_str::<FileCfg>(&format!("[compaction]\nat = {v}\n"))?;
            Ok(c.compaction.and_then(|c| c.at))
        };
        for ok in ["50%", "80%", "95%"] {
            let v = at(&format!("\"{ok}\""))?.unwrap_or_default();
            assert_eq!(
                Buffer::at(&v).ok(),
                Some(Buffer::At(ok.trim_end_matches('%').parse().unwrap_or(0)))
            );
        }
        for bad in ["\"40%\"", "\"100%\"", "80", "\"80\""] {
            let r = at(bad).ok().flatten().map(|v| Buffer::at(&v));
            assert!(r.is_none_or(|r| r.is_err()), "{bad}");
        }
        Ok(())
    }
}
