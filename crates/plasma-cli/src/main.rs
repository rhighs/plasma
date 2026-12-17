use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use plasma_kernel::local::{Local, Opts};
use plasma_kernel::{Buffer, Kernel, Provider as SearchProvider, Search, Web};
use plasma_provider::{Effort, Provider};
use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, BufReader};

mod acp;
mod diagnostics;
mod flags;
mod help;
mod keys;
mod mcp;
mod paint;
mod run;
mod sandbox;
mod secret;
mod serve;
mod update;

const VERSION: &str = env!("PLASMA_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(result) = help::request(&args, VERSION) {
        return match result {
            Ok(text) => {
                print!("{text}");
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e),
        };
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
                if let Some(extra) = args.get(1) {
                    return Err(format!("unknown argument `{extra}`; see plasma --help"));
                }
                println!("plasma {VERSION}");
                Ok(0)
            }
            Some("sandbox") => sandbox::exec(&args[1..]).await,
            Some("run") => run::exec(&args[1..]).await,
            Some("ask") => run::ask(&args[1..]).await,
            Some("acp") => acp::exec(&args[1..]).await,
            Some("serve") => serve::exec(&args[1..]).await,
            Some("login") => login(&args[1..]).await,
            Some("logout") => logout(&args[1..]),
            Some("doctor") => {
                if let Some(extra) = args.get(1) {
                    return Err(format!(
                        "unknown argument `{extra}`; see plasma doctor --help"
                    ));
                }
                doctor().await
            }
            Some("init") => {
                if let Some(extra) = args.get(1) {
                    return Err(format!(
                        "unknown argument `{extra}`; see plasma init --help"
                    ));
                }
                init()
            }
            Some("config")
                if matches!(
                    args.get(1).map(String::as_str),
                    Some("get" | "set" | "unset" | "path")
                ) =>
            {
                keys::run(&args[1..])
            }
            Some("config") => config(&args[1..]),
            Some("mcp") => mcp::run(&args[1..]).await,
            Some("update") => update::run(&args[1..], VERSION, configured_update_channel).await,
            _ => run(&args).await,
        }
    });
    rt.shutdown_background();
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
    image_model: Option<String>,
    #[serde(alias = "reasoning")]
    effort: Option<Effort>,
    activity: Option<bool>,
    compaction: Option<CompactionCfg>,
    agents: Option<AgentsCfg>,
    web: Option<WebCfg>,
    skills: Option<SkillsCfg>,
    update: Option<UpdateCfg>,
    sandbox: Option<SandboxCfg>,
    resources: Option<ResourcesCfg>,
    providers: Option<plasma_provider::Patches>,
    #[serde(default, rename = "mcp")]
    _mcp: serde::de::IgnoredAny,
    #[serde(default, rename = "tui")]
    _tui: serde::de::IgnoredAny,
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
struct SkillsCfg {
    enabled: Option<bool>,
    model: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SandboxCfg {
    image: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResourcesCfg {
    enabled: Option<bool>,
    memory: Option<String>,
    cpu: Option<CpuBudgetCfg>,
    max_processes: Option<u32>,
    host: Option<EnvResourcesCfg>,
    sandbox: Option<EnvResourcesCfg>,
    command: Option<CommandResourcesCfg>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvResourcesCfg {
    memory: Option<String>,
    cpu: Option<CpuBudgetCfg>,
    max_processes: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CommandResourcesCfg {
    memory: Option<String>,
    cpu: Option<CpuBudgetCfg>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum CpuBudgetCfg {
    Int(u32),
    Float(f64),
    Text(String),
}

impl CpuBudgetCfg {
    fn parse(&self) -> Result<plasma_kernel::CpuBudget, plasma_kernel::Error> {
        match self {
            Self::Int(n) => n.to_string().parse(),
            Self::Float(n) => n.to_string().parse(),
            Self::Text(s) => s.parse(),
        }
    }
}

fn parse_resources_cfg(
    raw: ResourcesCfg,
) -> Result<plasma_kernel::ResourceConfig, plasma_kernel::Error> {
    let mut out = plasma_kernel::ResourceConfig::default();
    if let Some(enabled) = raw.enabled {
        out.enabled = enabled;
    }
    if let Some(m) = raw.memory {
        out.host.memory = m.parse()?;
    }
    if let Some(c) = raw.cpu {
        out.host.cpu = c.parse()?;
    }
    if let Some(p) = raw.max_processes {
        if p == 0 {
            return Err(plasma_kernel::Error::Config(
                "resources.max_processes must be at least 1".into(),
            ));
        }
        out.host.max_processes = Some(p);
    }
    if let Some(host) = raw.host {
        if let Some(m) = host.memory {
            out.host.memory = m.parse()?;
        }
        if let Some(c) = host.cpu {
            out.host.cpu = c.parse()?;
        }
        if let Some(p) = host.max_processes {
            if p == 0 {
                return Err(plasma_kernel::Error::Config(
                    "resources.host.max_processes must be at least 1".into(),
                ));
            }
            out.host.max_processes = Some(p);
        }
    }
    if let Some(sb) = raw.sandbox {
        if let Some(m) = sb.memory {
            out.sandbox.memory = m.parse()?;
        }
        if let Some(c) = sb.cpu {
            out.sandbox.cpu = c.parse()?;
        }
        if let Some(p) = sb.max_processes {
            if p == 0 {
                return Err(plasma_kernel::Error::Config(
                    "resources.sandbox.max_processes must be at least 1".into(),
                ));
            }
            out.sandbox.max_processes = Some(p);
        }
    }
    if let Some(cmd) = raw.command {
        if let Some(m) = cmd.memory {
            out.command.memory = Some(m.parse()?);
        }
        if let Some(c) = cmd.cpu {
            out.command.cpu = Some(c.parse()?);
        }
    }
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateCfg {
    channel: Option<update::Channel>,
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
    provider: Option<String>,
    key_env: Option<String>,
    url: Option<String>,
}

pub(crate) fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

pub(crate) struct ModelSlug<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub effort: Option<&'a str>,
}

pub(crate) fn parse_model_slug(s: &str) -> Result<ModelSlug<'_>, String> {
    let (base, effort) = match s.rsplit_once('#') {
        Some((_, "")) => {
            return Err("--model effort after `#` cannot be empty".into());
        }
        Some((base, effort)) => (base, Some(effort)),
        None => (s, None),
    };
    let (provider, model) = base
        .split_once('/')
        .filter(|(p, m)| !p.is_empty() && !m.is_empty())
        .ok_or_else(|| format!("invalid --model `{s}`: expected <provider>/<model>[#<effort>]"))?;
    Ok(ModelSlug {
        provider,
        model,
        effort,
    })
}

struct Paths {
    data: PathBuf,
    config: PathBuf,
}

impl Paths {
    fn get() -> Result<Self, String> {
        let data = plasma_store::default_dir().ok_or("set HOME or XDG_DATA_HOME")?;
        let config = env_path("XDG_CONFIG_HOME")
            .or_else(|| env_path("APPDATA").filter(|_| cfg!(windows)))
            .or_else(|| plasma_store::home_dir().map(|h| h.join(".config")))
            .ok_or("set HOME or XDG_CONFIG_HOME")?
            .join("plasma");
        Ok(Self { data, config })
    }

    fn file(&self) -> PathBuf {
        plasma_kernel::prompt::global()
            .unwrap_or_else(|| self.config.clone())
            .join("config.toml")
    }

    fn creds(&self) -> PathBuf {
        self.data.join("credentials")
    }
}

fn configured_update_channel() -> Result<Option<update::Channel>, String> {
    let paths = Paths::get()?;
    let file = paths.file();
    if !file.is_file() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let cfg: FileCfg = toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(cfg.update.and_then(|u| u.channel))
}

struct Loaded {
    paths: Paths,
    providers: Vec<Provider>,
    configured_providers: std::collections::HashSet<String>,
    docker_child_image: Option<String>,
    model: Option<String>,
    effort: Option<Effort>,
    buffer: Buffer,
    max_agents: Option<usize>,
    fast_model: Option<String>,
    strong_model: Option<String>,
    image_model: Option<String>,
    activity: bool,
    skills: plasma_kernel::skills::Settings,
    resources: plasma_kernel::ResourceConfig,
    web: Arc<Web>,
    mcp: Vec<plasma_mcp::ServerCfg>,
    mcp_off: Vec<(String, String)>,
    dir: String,
    layers: Vec<PathBuf>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfigMode {
    Runtime,
    Validate,
}

fn validate_global_config_str(text: &str) -> Result<(), String> {
    let paths = Paths::get()?;
    let file = paths.file();
    let global_dir = file
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| paths.config.clone());
    let layers = vec![global_dir.clone()];
    let _ = load_from_with_override(
        &global_dir,
        paths,
        Some(global_dir.clone()),
        layers,
        &[],
        Some((file.as_path(), text)),
        ConfigMode::Validate,
    )?;
    Ok(())
}

fn load() -> Result<Loaded, String> {
    let cwd =
        std::env::current_dir().map_err(|e| format!("cannot read the working directory: {e}"))?;
    load_in(&cwd)
}

fn load_in(cwd: &Path) -> Result<Loaded, String> {
    let paths = Paths::get()?;
    let global = plasma_kernel::prompt::global();
    let mcp_all = plasma_kernel::mcpcfg::find(cwd)?;
    let layer_dirs = plasma_kernel::prompt::layers(cwd);
    load_from(cwd, paths, global, layer_dirs, &mcp_all)
}

fn load_from(
    cwd: &Path,
    paths: Paths,
    global: Option<PathBuf>,
    layer_dirs: Vec<PathBuf>,
    mcp_all: &[plasma_kernel::mcpcfg::Found],
) -> Result<Loaded, String> {
    load_from_with_override(
        cwd,
        paths,
        global,
        layer_dirs,
        mcp_all,
        None,
        ConfigMode::Runtime,
    )
}

fn load_from_with_override(
    cwd: &Path,
    paths: Paths,
    global: Option<PathBuf>,
    layer_dirs: Vec<PathBuf>,
    mcp_all: &[plasma_kernel::mcpcfg::Found],
    override_file: Option<(&Path, &str)>,
    mode: ConfigMode,
) -> Result<Loaded, String> {
    let global_file = global
        .as_deref()
        .map_or_else(|| paths.file(), |g| g.join("config.toml"));
    let mut layers = Vec::new();
    let mut model = None;
    let mut effort = None;
    let mut buffer = Buffer::default();
    let mut max_agents = None;
    let mut image_model = None;
    let mut docker_child_image = None;
    let mut activity = true;
    let mut fast_model = None;
    let mut strong_model = None;
    let mut skills = plasma_kernel::skills::Settings::default();
    let mut resources = plasma_kernel::ResourceConfig::default();
    let mut providers = plasma_provider::Patches::new();
    let mut web = WebCfg {
        allow_private: None,
        search: None,
    };
    for dir in layer_dirs {
        let file = dir.join("config.toml");
        let text = if let Some((path, raw)) = override_file
            && path == file
        {
            Some(raw.to_owned())
        } else if file.is_file() {
            Some(std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?)
        } else {
            None
        };
        if let Some(text) = text {
            let cfg: FileCfg =
                toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
            if let Some(w) = cfg.web {
                web.allow_private = w.allow_private.or(web.allow_private);
                if let Some(s) = w.search {
                    web.search = Some(match web.search {
                        Some(cur)
                            if s.provider.is_none()
                                || cur.provider.is_none()
                                || s.provider == cur.provider =>
                        {
                            SearchCfg {
                                provider: s.provider.or(cur.provider),
                                key_env: s.key_env.or(cur.key_env),
                                url: s.url.or(cur.url),
                            }
                        }
                        _ => s,
                    });
                }
            }
            if let Some(m) = &cfg.model
                && !m.contains('/')
            {
                return Err(format!(
                    "{}: model must be <provider>/<model>",
                    file.display()
                ));
            }
            model = cfg.model.or(model);
            if let Some(m) = cfg.image_model {
                if !m.contains('/') {
                    return Err(format!(
                        "{}: image_model must be <provider>/<model>",
                        file.display()
                    ));
                }
                image_model = Some(m);
            }
            effort = cfg.effort.or(effort);
            activity = cfg.activity.unwrap_or(activity);
            let at = |e: plasma_kernel::Error| format!("{}: {e}", file.display());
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
            if global.as_ref() == Some(&dir) {
                docker_child_image = cfg.sandbox.and_then(|s| s.image);
                if let Some(r) = cfg.resources {
                    resources = parse_resources_cfg(r).map_err(at)?;
                }
                if let Some(p) = cfg.providers {
                    providers = p;
                }
            } else if cfg.providers.is_some() {
                return Err(format!(
                    "{}: [providers] is only allowed in {}",
                    file.display(),
                    global_file.display()
                ));
            } else if cfg.sandbox.is_some() {
                return Err(format!(
                    "{}: [sandbox] is only allowed in {}",
                    file.display(),
                    global_file.display()
                ));
            } else if cfg.resources.is_some() {
                return Err(format!(
                    "{}: [resources] is only allowed in {}",
                    file.display(),
                    global_file.display()
                ));
            } else if cfg.update.is_some() {
                return Err(format!(
                    "{}: [update] is only allowed in {}",
                    file.display(),
                    global_file.display()
                ));
            }
        }
        layers.push(dir);
    }
    let plasma_kernel::mcpcfg::Resolved {
        run: mcp,
        off: mcp_off,
    } = plasma_kernel::mcpcfg::resolve(mcp_all)?;
    let configured_providers: std::collections::HashSet<String> =
        providers.keys().cloned().collect();
    let providers =
        plasma_provider::catalog(&providers, &global_file).map_err(|e| e.to_string())?;
    let search = match (mode, web.search) {
        (ConfigMode::Validate, Some(s)) => {
            validate_search_cfg(&s)?;
            None
        }
        (ConfigMode::Validate, None) => None,
        (ConfigMode::Runtime, Some(s)) => search(s, &paths.creds())?,
        (ConfigMode::Runtime, None) => Some(Search::exa(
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
        docker_child_image,
        model,
        effort,
        buffer,
        max_agents,
        fast_model,
        strong_model,
        image_model,
        activity,
        skills,
        resources,
        web,
        mcp,
        mcp_off,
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

fn resources_text(l: &Loaded) -> String {
    let r = l.resources;
    let state = if r.enabled { "on" } else { "off" };
    format!(
        "{state} (host {} mem, {} cpu; sandbox {} mem, {} cpu)",
        r.host.memory, r.host.cpu, r.sandbox.memory, r.sandbox.cpu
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

fn parse_search_provider(name: &str) -> Result<Option<SearchProvider>, String> {
    match name {
        "none" => Ok(None),
        "exa" => Ok(Some(SearchProvider::Exa)),
        "brave" => Ok(Some(SearchProvider::Brave)),
        "tavily" => Ok(Some(SearchProvider::Tavily)),
        "searxng" => Ok(Some(SearchProvider::Searxng)),
        p => Err(format!(
            "web.search: unknown provider `{p}`; use exa, brave, tavily, searxng or none"
        )),
    }
}

fn validate_search_url(url: Option<&str>) -> Result<(), String> {
    if let Some(u) = url
        && !(u.starts_with("http://") || u.starts_with("https://"))
    {
        return Err(format!(
            "web.search: url `{u}` must start with http:// or https://"
        ));
    }
    Ok(())
}

fn validate_search_cfg(s: &SearchCfg) -> Result<Option<SearchProvider>, String> {
    let provider = parse_search_provider(s.provider.as_deref().unwrap_or("exa"))?;
    validate_search_url(s.url.as_deref())?;
    Ok(provider)
}

fn search(s: SearchCfg, creds: &Path) -> Result<Option<Search>, String> {
    let Some(provider) = validate_search_cfg(&s)? else {
        return Ok(None);
    };
    let provider_name = s.provider.as_deref().unwrap_or("exa");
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
                "web.search: {provider_name} needs a key in the env var named by `key_env` or in {}",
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

const INIT: &str = r#"# Settings for plasma in this directory and below. Every .plasma folder from
# ~/.plasma down to the working directory is a layer, read outermost first:
# innermost settings win.

# model = "openai/gpt-5.4"
# effort = "high"                    # a level of your model; /effort lists them
# activity = true                    # false turns off the short model-written strip that says what the agent is doing
# image_model = "openai/gpt-image-1" # enables the image tool

# [compaction]
# buffer = "20%"                      # context kept free before compacting: tokens or a percentage; default 33000
# at = "80%"                          # or compact once this much of the window is filled, 50% to 95%; wins over buffer
# [agents]
# max_concurrent = 16                 # subagents running at once across all sessions; the rest wait; default unlimited
# fast = "openai/gpt-5.4-mini"        # model for subagents spawned with model = "fast" (search, triage, reads)
# strong = "openai/gpt-5.4-pro"       # model for subagents spawned with model = "strong"; unset tiers inherit

# [resources]                         # global ~/.plasma/config.toml only; disabled by default, also in /settings
# enabled = false                     # schedule commands against environment and machine budgets
# [resources.host]
# memory = "75%"                      # percentage ("10%".."95%") or size ("16GiB")
# cpu = "80%"                         # percentage ("10%".."100%") or core count (4)
# [resources.sandbox]
# memory = "50%"                      # applied per sandbox scheduler and Docker container cap
# cpu = "50%"

# [web]
# allow_private = false               # let web_fetch reach localhost and private networks
# [web.search]                        # Exa works without a key; set EXA_API_KEY for higher limits
# provider = "exa"                    # exa, brave, tavily, searxng or none (turns web_search off)
# For brave, set key_env = "BRAVE_API_KEY" or store the key in credentials/web-search.
# For searxng, set url to your instance, e.g. "http://localhost:8080".

# MCP servers. Their tools are named mcp__<server>__<tool>.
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

fn effective_model(l: &Loaded) -> Result<Option<String>, String> {
    plasma_kernel::effective_model(
        &l.paths.data,
        l.model.as_deref(),
        &l.providers,
        l.effort.as_ref().unwrap_or(&Effort::HIGH),
    )
    .map_err(|e| e.to_string())
}

fn config(args: &[String]) -> Result<u8, String> {
    let show_prompt = match args {
        [] => false,
        [a] if a == "--prompt" => true,
        [a] => {
            return Err(format!(
                "unknown argument `{a}`; see `plasma config --help`"
            ));
        }
        [_, extra, ..] => {
            return Err(format!(
                "unknown argument `{extra}`; see `plasma config --help`"
            ));
        }
    };
    let l = load()?;
    let env = plasma_kernel::prompt::Env::detect(Path::new(&l.dir))?;
    let system = plasma_kernel::prompt::build(&env);
    if show_prompt {
        println!("{system}");
        return Ok(0);
    }
    let root = plasma_kernel::prompt::root(Path::new(&l.dir));
    let p = paint::Paint::stdout();
    let row = |label: &str, val: String| println!("{} {val}", p.bold(&format!("{label:<10}")));
    row("project", root.display().to_string());
    row(
        "model",
        match effective_model(&l)? {
            Some(m) => m,
            None => p.yellow("none (set `model` in config.toml)"),
        },
    );
    row(
        "configured",
        l.model.as_deref().unwrap_or("none").to_owned(),
    );
    if !l.mcp.is_empty() {
        let names: Vec<&str> = l.mcp.iter().map(|s| s.name.as_str()).collect();
        row("mcp", names.join(", "));
    }
    row("web", web_text(&l));
    row("agents", agents_text(&l));
    row("resources", resources_text(&l));
    row(
        "system",
        env.base
            .as_ref()
            .map_or("built-in".to_owned(), |(f, _)| f.display().to_string()),
    );
    row(
        "prefix",
        format!(
            "~{} tokens",
            plasma_kernel::prompt::estimate(&plasma_kernel::prompt::prefix(&system, &l.web))
        ),
    );
    println!("{}", p.bold("layers (outermost first):"));
    if l.layers.is_empty() {
        println!(
            "  {}",
            p.dim("none: run `plasma init` here or in ~ to create one")
        );
    }
    for d in &l.layers {
        let found: Vec<&str> = ["config.toml", "SYSTEM.md", "APPEND.md", "agents"]
            .into_iter()
            .filter(|f| d.join(f).exists())
            .collect();
        if found.is_empty() {
            println!("  {}", d.display());
        } else {
            println!("  {}  {}", d.display(), p.dim(&found.join(" ")));
        }
    }
    let agents = root.join("AGENTS.md");
    let agents = agents.is_file().then_some(agents);
    if let Some(path) = agents {
        println!("{} {}", p.bold("instructions"), path.display());
    }
    Ok(0)
}

struct Running {
    kernel: Kernel,
    local: Local,
}

impl Running {
    async fn stop(self) {
        let Self { kernel, local } = self;
        drop(local);
        kernel.shutdown().await;
    }
}

fn start(l: &Loaded) -> Result<Running, String> {
    start_with_recovery(l, true)
}

fn kernel_config(l: &Loaded, recover: bool) -> plasma_kernel::Config {
    let mut cfg = plasma_kernel::Config::new(l.providers.clone(), l.paths.creds());
    cfg.model = l.model.clone();
    if let Some(e) = &l.effort {
        cfg.effort = e.clone();
    }
    cfg.buffer = l.buffer;
    cfg.max_agents = l.max_agents;
    cfg.docker_child_image.clone_from(&l.docker_child_image);
    cfg.fast_model = l.fast_model.clone();
    cfg.strong_model = l.strong_model.clone();
    cfg.image_model = l.image_model.clone();
    cfg.activity = l.activity;
    cfg.recover = recover;
    cfg.skills = l.skills;
    cfg.resources = l.resources;
    cfg.discover = true;
    cfg.web = Arc::clone(&l.web);
    cfg.mcp = l.mcp.clone();
    cfg.mcp_off = l.mcp_off.clone();
    cfg
}

fn start_with_recovery(l: &Loaded, recover: bool) -> Result<Running, String> {
    std::fs::create_dir_all(&l.paths.data).map_err(|e| e.to_string())?;
    let cfg = kernel_config(l, recover);
    diagnostics::init();
    let kernel = Kernel::open(&l.paths.data, cfg).map_err(|e| e.to_string())?;
    let local = Local::new(
        kernel.clone(),
        Opts {
            dir: l.dir.clone(),
            model: l.model.clone(),
            config: Some(l.paths.file()),
            oauth: plasma_provider::OAuth::default(),
        },
    );
    Ok(Running { kernel, local })
}

async fn run(args: &[String]) -> Result<u8, String> {
    let mut launch = plasma_tui::wiring::LaunchArgs::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-c" | "--continue" => launch.continue_session = true,
            "-s" | "--session" => {
                launch.session_id = Some(it.next().ok_or("--session needs an id")?.clone());
            }
            "--inline" => launch.screen = Some("inline".into()),
            other => return Err(format!("unknown argument `{other}`; see plasma --help")),
        }
    }
    let l = load()?;
    launch.directory = Some(l.dir.clone());
    launch.data_dir = Some(l.paths.data.clone());
    launch.version = Some(VERSION.to_owned());
    let runtime = start(&l)?;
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

fn parse_login_args(args: &[String]) -> Result<(&str, bool), String> {
    const LOGIN_USAGE: &str = "usage: plasma login <provider> [--key]";
    match args {
        [] => Err(LOGIN_USAGE.into()),
        [flag] if flag == "--key" => Err(format!("missing provider; {LOGIN_USAGE}")),
        [flag] if flag.starts_with('-') => Err(format!("unknown argument `{flag}`; {LOGIN_USAGE}")),
        [p] => Ok((p.as_str(), false)),
        [p, flag] | [flag, p] if flag == "--key" && !p.starts_with('-') => Ok((p.as_str(), true)),
        [flag, p, extra, ..] if flag == "--key" && !p.starts_with('-') => {
            Err(format!("unknown argument `{extra}`; {LOGIN_USAGE}"))
        }
        [flag, other, ..] if flag == "--key" => {
            Err(format!("unknown argument `{other}`; {LOGIN_USAGE}"))
        }
        [first, ..] if first.starts_with('-') => {
            Err(format!("unknown argument `{first}`; {LOGIN_USAGE}"))
        }
        [_, flag, extra, ..] if flag == "--key" => {
            Err(format!("unknown argument `{extra}`; {LOGIN_USAGE}"))
        }
        [_, extra, ..] => Err(format!("unknown argument `{extra}`; {LOGIN_USAGE}")),
    }
}

async fn login(args: &[String]) -> Result<u8, String> {
    let (provider, force_key) = parse_login_args(args)?;
    if provider == "anthropic" && !force_key {
        let paths = Paths::get()?;
        let oauth = plasma_provider::OAuth::anthropic();
        let login = plasma_provider::anthropic_login_url(&oauth).map_err(|e| e.to_string())?;
        println!(
            "Open this URL to sign in with Claude, then paste the code shown on the callback page:\n\n  {}\n",
            login.url
        );
        plasma_kernel::open_url(&login.url);
        let tty = std::io::stdin().is_terminal();
        if tty {
            eprint!("Code: ");
            let _ = std::io::stderr().flush();
        }
        let mut line = String::new();
        let mut stdin = BufReader::new(tokio::io::stdin());
        let n = stdin
            .read_line(&mut line)
            .await
            .map_err(|e| e.to_string())?;
        if n == 0 {
            if tty {
                eprintln!();
            }
            return Ok(1);
        }
        let input = line.trim();
        if input.is_empty() && tty {
            return Ok(1);
        }
        let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
        plasma_provider::complete_anthropic_login(&http, &oauth, &login, input, &paths.creds())
            .await
            .map_err(|e| e.to_string())?;
        println!("Logged in to anthropic. Use model anthropic/<model>.");
        return Ok(0);
    }
    if !force_key
        && let Ok(l) = load()
        && let Some(spec) = l.providers.iter().find(|p| p.name == provider)
        && matches!(spec.auth, plasma_provider::Auth::Google { .. })
    {
        return login_google(spec, &l.paths.creds()).await;
    }
    if provider != "chatgpt" || force_key {
        return login_key(provider);
    }
    let paths = Paths::get()?;
    let oauth = plasma_provider::OAuth::default();
    let login = plasma_provider::login_url(&oauth).map_err(|e| e.to_string())?;
    println!(
        "Open this URL to log in, or paste the redirect URL here:\n\n  {}\n",
        login.url
    );
    plasma_kernel::open_url(&login.url);
    let mut stdin = BufReader::new(tokio::io::stdin());
    let read_pasted = async {
        let mut line = String::new();
        loop {
            line.clear();
            match stdin.read_line(&mut line).await {
                Ok(0) => return std::future::pending::<Result<String, String>>().await,
                Ok(_) => {
                    let trimmed = line.trim();
                    if !trimmed.is_empty() {
                        return Ok(trimmed.to_owned());
                    }
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    };
    let input = tokio::select! {
        r = plasma_provider::callback(&oauth, &login) => r.map_err(|e| e.to_string())?,
        r = read_pasted => r?,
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

async fn login_google(
    spec: &plasma_provider::Provider,
    creds: &std::path::Path,
) -> Result<u8, String> {
    let client = plasma_provider::google_client(spec).map_err(|e| e.to_string())?;
    let oauth = plasma_provider::OAuth::google().map_err(|e| e.to_string())?;
    let login = plasma_provider::google_login_url(&oauth, &client).map_err(|e| e.to_string())?;
    println!(
        "{}\n\nOpen this URL to sign in with Google, or paste the redirect URL here:\n\n  {}\n",
        plasma_provider::GOOGLE_TERMS_NOTICE,
        login.url
    );
    plasma_kernel::open_url(&login.url);
    let mut stdin = BufReader::new(tokio::io::stdin());
    let read_pasted = async {
        let mut line = String::new();
        loop {
            line.clear();
            match stdin.read_line(&mut line).await {
                Ok(0) => return std::future::pending::<Result<String, String>>().await,
                Ok(_) if !line.trim().is_empty() => return Ok(line.trim().to_owned()),
                Ok(_) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
    };
    let input = tokio::select! {
        r = plasma_provider::callback(&oauth, &login) => r.map_err(|e| e.to_string())?,
        r = read_pasted => r?,
    };
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    let cred = plasma_provider::complete_google_login(
        &http, &oauth, &client, &login, &input, creds, &spec.name,
    )
    .await
    .map_err(|e| e.to_string())?;
    println!(
        "Logged in{}. Next: plasma --model {}/gemini-4-hydrogen",
        cred.account()
            .map(|a| format!(" as {a}"))
            .unwrap_or_default(),
        spec.name
    );
    Ok(0)
}

fn login_key(provider: &str) -> Result<u8, String> {
    let l = load()?;
    let Some(spec) = l.providers.iter().find(|p| p.name == provider) else {
        return Err(format!("no provider named {provider}"));
    };
    match spec.auth {
        plasma_provider::Auth::Key { .. }
        | plasma_provider::Auth::Anthropic
        | plasma_provider::Auth::Google { .. } => {}
        plasma_provider::Auth::ChatGpt => {
            return Err("chatgpt uses OAuth; run `plasma login chatgpt` without --key".into());
        }
        plasma_provider::Auth::None => {
            return Err(format!("{provider} does not use an API key"));
        }
    }
    let Some(key) = secret::read_secret(&format!("{provider} API key: "))? else {
        return Ok(1);
    };
    if key.is_empty() {
        if std::io::stdin().is_terminal() {
            return Ok(1);
        }
        return Err("no key given".into());
    }
    plasma_provider::save_key(&l.paths.creds(), provider, &key).map_err(|e| e.to_string())?;
    println!("logged in to {provider}");
    Ok(0)
}

fn logout(args: &[String]) -> Result<u8, String> {
    let [provider] = args else {
        return Err("usage: plasma logout <provider>".into());
    };
    let provider = provider.as_str();
    let creds = Paths::get()?.creds();
    if provider.is_empty()
        || provider.starts_with('-')
        || !provider
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err(format!("no provider named {provider}"));
    }
    plasma_provider::logout_provider(&creds, provider).map_err(|e| e.to_string())?;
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
    let model = effective_model(&l);
    row(
        "model",
        match &model {
            Ok(Some(model)) => model.clone(),
            Ok(None) => p.yellow("none (set `model` in config.toml or PLASMA_MODEL)"),
            Err(err) => p.red(err),
        },
    );
    row(
        "configured",
        l.model.as_deref().unwrap_or("none").to_owned(),
    );
    for d in &l.layers {
        row("layer", d.display().to_string());
    }
    row("web", web_text(&l));
    row("agents", agents_text(&l));
    row("resources", resources_text(&l));
    let env = plasma_kernel::prompt::Env::detect(Path::new(&l.dir))?;
    let system = plasma_kernel::prompt::build(&env);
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
    let mut auth_err = false;
    for c in &l.providers {
        let source = if l.configured_providers.contains(&c.name) {
            "config"
        } else {
            "preset"
        };
        let auth = match plasma_provider::key(&http, c, &l.paths.creds()).await {
            Ok(Some(_)) => p.green("key present"),
            Ok(None) => p.dim("no key needed"),
            Err(plasma_provider::Error::MissingKey { .. }) => p.yellow("no key"),
            Err(plasma_provider::Error::Auth(msg)) if msg.ends_with("is not logged in") => {
                p.yellow("not logged in")
            }
            Err(e) => {
                auth_err = true;
                p.red(&format!("auth error: {e}"))
            }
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
    effort_status(&l, model.as_ref().ok().and_then(|m| m.as_deref())).await;
    Ok(u8::from(!mcp_ok || model.is_err() || auth_err))
}

async fn effort_status(l: &Loaded, model: Option<&str>) {
    let p = paint::Paint::stdout();
    let Ok(http) = plasma_provider::http_client() else {
        return;
    };
    let Some(slug) = model.and_then(|m| parse_model_slug(m).ok()) else {
        return;
    };
    let (name, id) = (slug.provider, slug.model);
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

async fn mcp_status(l: &Loaded) -> Result<bool, String> {
    if l.mcp.is_empty() {
        return Ok(true);
    }
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    let servers = plasma_mcp::Servers::start_with(
        l.mcp.clone(),
        &http,
        PathBuf::from(&l.dir),
        Some(l.paths.creds()),
    );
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
            "failed" => Some("connection failed"),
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
    fn reasoning_parses_and_legacy_keys_are_rejected() -> Result<(), toml::de::Error> {
        let cfg: FileCfg = toml::from_str("reasoning = \"high\"")?;
        assert!(cfg.effort.is_some());
        assert!(toml::from_str::<FileCfg>("reasoning = \"Not Valid!\"").is_err());
        assert!(toml::from_str::<FileCfg>("reasoning = \"high\"\neffort = \"low\"").is_err());
        for legacy in [
            "yolo = true",
            "memory = true",
            "[[rule]]\ntool = \"shell\"\npattern = \"*\"\naction = \"deny\"",
        ] {
            assert!(
                toml::from_str::<FileCfg>(legacy).is_err(),
                "legacy key should be rejected: {legacy}"
            );
        }
        Ok(())
    }

    #[test]
    fn compaction_table_parses_and_rejects_unknown_keys() -> Result<(), toml::de::Error> {
        let n = toml::from_str::<FileCfg>("[compaction]\nbuffer = 30000\n")?;
        let b = n
            .compaction
            .and_then(|c| c.buffer)
            .ok_or_else(|| serde::de::Error::custom("no buffer"))?;
        assert_eq!(b.parse().ok(), Some(Buffer::Tokens(30_000)));
        assert!(toml::from_str::<FileCfg>("[compaction]\nbuffer = 1.5\n").is_err());
        assert!(toml::from_str::<FileCfg>("fats = true").is_err());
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

    #[test]
    fn project_layer_overrides_skills_settings() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path().join("home");
        let global = home.join(".plasma");
        let repo = tmp.path().join("repo");
        let proj = repo.join(".plasma");
        std::fs::create_dir_all(&global)?;
        std::fs::create_dir_all(&proj)?;
        std::fs::write(
            global.join("config.toml"),
            "[skills]\nenabled = false\nmodel = false\n",
        )?;
        std::fs::write(
            proj.join("config.toml"),
            "[skills]\nenabled = true\nmodel = true\n",
        )?;

        let paths = || super::Paths {
            data: tmp.path().join("data"),
            config: tmp.path().join("config"),
        };
        let loaded = super::load_from(
            &repo,
            paths(),
            Some(global.clone()),
            vec![global.clone(), proj.clone()],
            &[],
        )?;
        assert!(loaded.skills.enabled);
        assert!(loaded.skills.model);

        std::fs::write(global.join("config.toml"), "")?;
        std::fs::write(
            proj.join("config.toml"),
            "[skills]\nenabled = false\nmodel = false\n",
        )?;
        let loaded = super::load_from(
            &repo,
            paths(),
            Some(global.clone()),
            vec![global, proj],
            &[],
        )?;
        assert!(!loaded.skills.enabled);
        assert!(!loaded.skills.model);
        Ok(())
    }

    #[test]
    fn parse_login_args_accepts_both_key_positions_and_rejects_flag_as_provider() {
        let a = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            super::parse_login_args(&a(&["openai"])),
            Ok(("openai", false))
        );
        assert_eq!(
            super::parse_login_args(&a(&["anthropic", "--key"])),
            Ok(("anthropic", true))
        );
        assert_eq!(
            super::parse_login_args(&a(&["--key", "anthropic"])),
            Ok(("anthropic", true))
        );
        assert!(super::parse_login_args(&a(&[])).is_err());
        let bare = super::parse_login_args(&a(&["--key"])).unwrap_err();
        assert!(bare.contains("missing provider"), "{bare}");
        for bad in [
            &["--bogus"][..],
            &["--bogus", "openai"],
            &["openai", "--bogus"],
            &["--key", "--key"],
            &["--key", "--bogus"],
            &["--key", "openai", "extra"],
            &["openai", "--key", "extra"],
        ] {
            let err = super::parse_login_args(&a(bad)).unwrap_err();
            assert!(err.contains("unknown argument"), "{bad:?}: {err}");
        }
    }

    #[test]
    fn parse_model_slug_handles_efforts_and_rejects_trailing_hash() -> Result<(), String> {
        let slug = super::parse_model_slug("openai/gpt-5#high")?;
        assert_eq!(slug.provider, "openai");
        assert_eq!(slug.model, "gpt-5");
        assert_eq!(slug.effort, Some("high"));

        let slug = super::parse_model_slug("openrouter/anthropic/claude-sonnet-4")?;
        assert_eq!(slug.provider, "openrouter");
        assert_eq!(slug.model, "anthropic/claude-sonnet-4");
        assert_eq!(slug.effort, None);

        for bad in ["openai/gpt-5#", "openai/", "/gpt-5", "gpt-5", "#high", "/"] {
            assert!(super::parse_model_slug(bad).is_err(), "{bad}");
        }
        Ok(())
    }

    #[test]
    fn config_validation_skips_live_search_credentials_and_keeps_schema_checks()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let global = tmp.path().join(".plasma");
        std::fs::create_dir_all(&global)?;
        let file = global.join("config.toml");
        let validate = |text: &str| {
            super::load_from_with_override(
                &global,
                super::Paths {
                    data: tmp.path().join("data"),
                    config: tmp.path().join("config"),
                },
                Some(global.clone()),
                vec![global.clone()],
                &[],
                Some((file.as_path(), text)),
                super::ConfigMode::Validate,
            )
            .map(|_| ())
        };
        assert!(validate(
            "model = \"openai/gpt-5\"\n[web.search]\nprovider = \"brave\"\nkey_env = \"PLASMA_TEST_MISSING_BRAVE_KEY\"\n"
        )
        .is_ok());
        assert!(validate("[web.search]\nprovider = \"searxng\"\n").is_ok());
        assert!(
            validate("[web.search]\nprovider = \"searxng\"\nurl = \"http://localhost:8080\"\n")
                .is_ok()
        );
        assert!(validate("[web.search]\nprovider = \"bogus\"\n").is_err());
        assert!(
            validate("[web.search]\nprovider = \"searxng\"\nurl = \"ftp://localhost:8080\"\n")
                .is_err()
        );
        assert!(validate("[web.search]\nunknown = true\n").is_err());
        assert!(validate("[web.search]\nprovider = 123\n").is_err());
        Ok(())
    }
}
