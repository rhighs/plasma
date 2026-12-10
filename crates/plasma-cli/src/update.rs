use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::flags::{no_val, split_flag, val};
use crate::paint::Paint;

pub const USAGE: &str = "usage: plasma update [--channel stable|dev] [--check] [--source <dir>]";

const DEFAULT_API_BASE: &str = "https://api.github.com/repos/rhighs/plasma";
const META_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_META_BYTES: usize = 1024 * 1024;
const MAX_CHECKSUMS_BYTES: usize = 64 * 1024;
const MAX_ARCHIVE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Stable,
    Dev,
}

impl Channel {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Dev => "dev",
        }
    }

    pub const fn other(self) -> Self {
        match self {
            Self::Stable => Self::Dev,
            Self::Dev => Self::Stable,
        }
    }

    pub fn default_for_version(version: &str) -> Self {
        if version.contains("-dev.") {
            Self::Dev
        } else {
            Self::Stable
        }
    }
}

impl FromStr for Channel {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "stable" => Ok(Self::Stable),
            "dev" | "latest" => Ok(Self::Dev),
            other => Err(format!(
                "unknown update channel `{other}`; use `stable` or `dev`"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Check,
    Apply,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    Release,
    Git(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Args {
    channel: Option<Channel>,
    mode: Mode,
    source: Source,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodesignPolicy {
    Sign,
    Skip,
}

#[derive(Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

struct StagingDir(PathBuf);

impl StagingDir {
    fn create(parent: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = parent.join(format!(".plasma-update-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn parse_args(args: &[String]) -> Result<Args, String> {
    let mut channel = None;
    let mut mode = Mode::Apply;
    let mut source = Source::Release;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let (k, inline) = split_flag(arg, &[]);
        match k {
            "--channel" | "-c" => {
                let raw = val("--channel", inline, &mut it, Some(USAGE))?;
                channel = Some(raw.parse()?);
            }
            "--check" => {
                no_val(k, inline, USAGE)?;
                mode = Mode::Check;
            }
            "--source" => {
                let raw = val(k, inline, &mut it, Some(USAGE))?;
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(format!("--source needs a non-empty value\n{USAGE}"));
                }
                source = Source::Git(PathBuf::from(trimmed));
            }
            other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
        }
    }
    Ok(Args {
        channel,
        mode,
        source,
    })
}

pub async fn run(
    args: &[String],
    current_version: &str,
    configured_channel: impl FnOnce() -> Result<Option<Channel>, String>,
) -> Result<u8, String> {
    let parsed = parse_args(args)?;
    let channel = match parsed.channel {
        Some(ch) => ch,
        None => {
            configured_channel()?.unwrap_or_else(|| Channel::default_for_version(current_version))
        }
    };

    match parsed.source {
        Source::Release => update_from_release(channel, parsed.mode, current_version).await,
        Source::Git(dir) => update_from_source(&dir, channel, parsed.mode, current_version).await,
    }
}

fn api_base() -> Result<String, String> {
    let raw = std::env::var("PLASMA_UPDATE_API_BASE")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_API_BASE.to_owned());
    if !(raw.starts_with("https://") || raw.starts_with("http://")) {
        return Err(format!(
            "PLASMA_UPDATE_API_BASE `{raw}` must start with http:// or https://"
        ));
    }
    Ok(raw)
}

fn binary_name() -> String {
    format!("plasma{}", std::env::consts::EXE_SUFFIX)
}

fn is_github_https_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    host == "github.com" || host == "api.github.com" || host.ends_with(".githubusercontent.com")
}

fn github_token_for(url: &str) -> Option<String> {
    if !is_github_https_url(url) {
        return None;
    }
    std::env::var("GITHUB_TOKEN")
        .ok()
        .or_else(|| std::env::var("GH_TOKEN").ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn target_triple() -> Result<&'static str, String> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Ok("aarch64-apple-darwin")
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Ok("x86_64-apple-darwin")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    {
        Ok("x86_64-unknown-linux-gnu")
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64", target_env = "gnu"))]
    {
        Ok("aarch64-unknown-linux-gnu")
    }
    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    {
        Ok("aarch64-linux-android")
    }
    #[cfg(all(target_os = "android", target_arch = "x86_64"))]
    {
        Ok("x86_64-linux-android")
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Ok("x86_64-pc-windows-msvc")
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        Ok("aarch64-pc-windows-msvc")
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"),
        all(target_os = "linux", target_arch = "aarch64", target_env = "gnu"),
        all(target_os = "android", target_arch = "aarch64"),
        all(target_os = "android", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
    )))]
    {
        Err("prebuilt binaries are not published for this target; pass --source <repo-dir> to build from git".to_owned())
    }
}

fn normalize_version(raw: &str) -> &str {
    raw.trim().trim_start_matches('v')
}

fn release_version(release: &Release, channel: Channel) -> String {
    match channel {
        Channel::Stable => normalize_version(&release.tag_name).to_owned(),
        Channel::Dev => {
            if let Some(name) = release
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let stripped = name
                    .strip_prefix("dev ")
                    .or_else(|| name.strip_prefix("plasma "))
                    .unwrap_or(name);
                return normalize_version(stripped).to_owned();
            }
            normalize_version(&release.tag_name).to_owned()
        }
    }
}

fn same_release(current: &str, target: &str) -> bool {
    !target.is_empty() && normalize_version(current) == normalize_version(target)
}

async fn read_bounded(
    mut res: reqwest::Response,
    limit: usize,
    label: &str,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(chunk) = res
        .chunk()
        .await
        .map_err(|e| format!("failed reading {label}: {e}"))?
    {
        if out.len().saturating_add(chunk.len()) > limit {
            return Err(format!("{label} exceeds maximum size of {limit} bytes"));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn download_and_hash(
    http: &reqwest::Client,
    url: &str,
    user_agent: &str,
    dest: &Path,
    limit: usize,
    label: &str,
) -> Result<String, String> {
    let mut req = http
        .get(url)
        .header(reqwest::header::USER_AGENT, user_agent)
        .timeout(DOWNLOAD_TIMEOUT);
    if let Some(token) = github_token_for(url) {
        req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let mut res = req
        .send()
        .await
        .map_err(|e| format!("failed downloading {label}: {e}"))?;
    let status = res.status();
    if !status.is_success() {
        return Err(format!("failed downloading {label}: HTTP {status}"));
    }
    let mut file = std::fs::File::create(dest).map_err(|e| format!("{}: {e}", dest.display()))?;
    let mut hasher = Sha256::new();
    let mut total = 0usize;
    while let Some(chunk) = res
        .chunk()
        .await
        .map_err(|e| format!("failed reading {label}: {e}"))?
    {
        total = total.saturating_add(chunk.len());
        if total > limit {
            return Err(format!("{label} exceeds maximum size of {limit} bytes"));
        }
        hasher.update(&chunk);
        file.write_all(&chunk)
            .map_err(|e| format!("{}: {e}", dest.display()))?;
    }
    file.flush()
        .map_err(|e| format!("{}: {e}", dest.display()))?;
    Ok(crate::hex_lower(&hasher.finalize()))
}

fn parse_checksum(text: &str, asset_name: &str) -> Result<String, String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(file) = parts.next() else {
            continue;
        };
        let file = file.trim_start_matches('*').trim_start_matches("./");
        if file == asset_name {
            let lower = hash.to_ascii_lowercase();
            if lower.len() != 64 || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(format!(
                    "invalid sha256 entry for {asset_name} in checksums.txt"
                ));
            }
            return Ok(lower);
        }
    }
    Err(format!("checksums.txt has no entry for {asset_name}"))
}

async fn update_from_release(
    channel: Channel,
    mode: Mode,
    current_version: &str,
) -> Result<u8, String> {
    let target = target_triple()?;
    let base = api_base()?;
    let endpoint = match channel {
        Channel::Stable => format!("{base}/releases/latest"),
        Channel::Dev => format!("{base}/releases/tags/dev"),
    };
    let user_agent = format!("plasma/{current_version}");
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    let mut req = http
        .get(&endpoint)
        .header(reqwest::header::USER_AGENT, &user_agent)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(META_TIMEOUT);
    if let Some(token) = github_token_for(&endpoint) {
        req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let res = req
        .send()
        .await
        .map_err(|e| format!("failed checking {} updates: {e}", channel.as_str()))?;
    if res.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(format!(
            "no {} release is published yet; pass --source <repo-dir> to build from git or try --channel {}",
            channel.as_str(),
            channel.other().as_str()
        ));
    }
    if !res.status().is_success() {
        return Err(format!("release check failed with HTTP {}", res.status()));
    }
    let body = read_bounded(res, MAX_META_BYTES, "release metadata").await?;
    let release: Release =
        serde_json::from_slice(&body).map_err(|e| format!("invalid release metadata: {e}"))?;
    let next_version = release_version(&release, channel);
    let paint = Paint::stdout();

    if same_release(current_version, &next_version) {
        println!(
            "{}",
            paint.green(&format!(
                "plasma {} is up to date ({})",
                normalize_version(current_version),
                channel.as_str()
            ))
        );
        return Ok(0);
    }

    if mode == Mode::Check {
        println!(
            "plasma {} -> {} available ({})",
            normalize_version(current_version),
            next_version,
            channel.as_str()
        );
        println!(
            "run `plasma update --channel {}` to install",
            channel.as_str()
        );
        return Ok(0);
    }

    let asset_name = format!("plasma-{target}.tar.gz");
    let archive_asset = release
        .assets
        .iter()
        .find(|a| a.name == asset_name)
        .ok_or_else(|| {
            let hint = if channel == Channel::Stable {
                "; try `plasma update --channel dev`"
            } else {
                ""
            };
            format!(
                "release {} has no asset `{asset_name}` for this platform{hint}",
                release.tag_name
            )
        })?;
    let checksums_asset = release
        .assets
        .iter()
        .find(|a| a.name == "checksums.txt")
        .ok_or_else(|| format!("release {} is missing checksums.txt", release.tag_name))?;

    let mut checksums_req = http
        .get(&checksums_asset.browser_download_url)
        .header(reqwest::header::USER_AGENT, &user_agent)
        .timeout(META_TIMEOUT);
    if let Some(token) = github_token_for(&checksums_asset.browser_download_url) {
        checksums_req =
            checksums_req.header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let checksums_res = checksums_req
        .send()
        .await
        .map_err(|e| format!("failed downloading checksums.txt: {e}"))?;
    if !checksums_res.status().is_success() {
        return Err(format!(
            "failed downloading checksums.txt: HTTP {}",
            checksums_res.status()
        ));
    }
    let checksums_bytes = read_bounded(checksums_res, MAX_CHECKSUMS_BYTES, "checksums.txt").await?;
    let checksums_text = String::from_utf8(checksums_bytes)
        .map_err(|e| format!("checksums.txt is not valid UTF-8: {e}"))?;
    let expected_sha = parse_checksum(&checksums_text, &asset_name)?;

    let (install_dir, bin_dir) = install_dirs()?;
    let staging = StagingDir::create(&install_dir)?;
    let archive_path = staging.path().join(&asset_name);

    println!(
        "downloading plasma {} ({}, {target})...",
        next_version,
        channel.as_str()
    );
    let actual_sha = download_and_hash(
        &http,
        &archive_asset.browser_download_url,
        &user_agent,
        &archive_path,
        MAX_ARCHIVE_BYTES,
        &asset_name,
    )
    .await?;

    if actual_sha != expected_sha {
        return Err(format!(
            "checksum mismatch for {asset_name}: expected {expected_sha}, got {actual_sha}"
        ));
    }

    let extract_dir = staging.path().join("extract");
    std::fs::create_dir(&extract_dir).map_err(|e| format!("{}: {e}", extract_dir.display()))?;
    extract_tar_gz(&archive_path, &extract_dir).await?;

    let bin_name = binary_name();
    let extracted_bin = extract_dir.join(&bin_name);
    let meta = std::fs::symlink_metadata(&extracted_bin)
        .map_err(|_| format!("{asset_name} did not contain a `{bin_name}` binary"))?;
    if !meta.is_file() {
        return Err(format!(
            "{asset_name} extracted `{bin_name}`, but it is not a regular file"
        ));
    }

    install_binary(&extracted_bin, &install_dir, &bin_dir, codesign_policy()).await?;
    println!(
        "{}",
        paint.green(&format!(
            "updated plasma {} -> {} ({}) in {}",
            normalize_version(current_version),
            next_version,
            channel.as_str(),
            install_dir.join(&bin_name).display()
        ))
    );
    Ok(0)
}

async fn update_from_source(
    repo: &Path,
    channel: Channel,
    mode: Mode,
    current_version: &str,
) -> Result<u8, String> {
    let repo = repo.to_path_buf();
    if !repo.is_dir() {
        return Err(format!("{}: not a directory", repo.display()));
    }
    let dirty = run_cmd(&repo, "git", &["status", "--porcelain"]).await?;
    if !dirty.trim().is_empty() {
        return Err(format!(
            "{} has uncommitted changes; commit or stash them before running plasma update --source",
            repo.display()
        ));
    }

    run_cmd(&repo, "git", &["fetch", "--tags", "origin"]).await?;
    let target_ref = match channel {
        Channel::Dev => "origin/main".to_owned(),
        Channel::Stable => {
            let tags = run_cmd(
                &repo,
                "git",
                &[
                    "-c",
                    "versionsort.suffix=-",
                    "tag",
                    "--list",
                    "v*",
                    "--sort=-v:refname",
                ],
            )
            .await?;
            tags.lines()
                .map(str::trim)
                .find(|t| !t.is_empty() && !t.contains('-'))
                .map(str::to_owned)
                .ok_or_else(|| {
                    format!(
                        "{} has no stable `v*` release tags; try --channel dev",
                        repo.display()
                    )
                })?
        }
    };
    let target_sha = run_cmd(&repo, "git", &["rev-parse", "--short=10", &target_ref]).await?;
    let target_sha = target_sha.trim().to_owned();
    let paint = Paint::stdout();

    if mode == Mode::Check {
        println!(
            "source {} target {} ({}, {}), running {}",
            repo.display(),
            target_ref,
            target_sha,
            channel.as_str(),
            normalize_version(current_version)
        );
        return Ok(0);
    }

    match channel {
        Channel::Dev => {
            let branch = run_cmd(&repo, "git", &["symbolic-ref", "--short", "-q", "HEAD"])
                .await
                .unwrap_or_default();
            if branch.trim() == "main" {
                run_cmd(&repo, "git", &["merge", "--ff-only", "origin/main"]).await?;
            } else {
                run_cmd(&repo, "git", &["checkout", "--detach", "origin/main"]).await?;
            }
        }
        Channel::Stable => {
            run_cmd(&repo, "git", &["checkout", "--detach", &target_ref]).await?;
        }
    }

    println!(
        "building plasma from {} ({}, {})...",
        repo.display(),
        target_ref,
        target_sha
    );
    run_cmd(
        &repo,
        "cargo",
        &[
            "build",
            "--release",
            "--locked",
            "-p",
            "plasma-cli",
            "--bin",
            "plasma",
        ],
    )
    .await?;

    let bin_name = binary_name();
    let target_dir = resolve_target_dir(&repo).await;
    let built = target_dir.join("release").join(&bin_name);
    if !built.is_file() {
        return Err(format!("expected built binary at {}", built.display()));
    }
    let (install_dir, bin_dir) = install_dirs()?;
    install_binary(&built, &install_dir, &bin_dir, codesign_policy()).await?;
    println!(
        "{}",
        paint.green(&format!(
            "updated plasma from {} ({}, {}) in {}",
            repo.display(),
            target_ref,
            target_sha,
            install_dir.join(&bin_name).display()
        ))
    );
    Ok(0)
}

async fn resolve_target_dir(repo: &Path) -> PathBuf {
    if let Some(p) = crate::env_path("CARGO_TARGET_DIR") {
        return if p.is_absolute() { p } else { repo.join(p) };
    }
    if let Ok(out) = run_cmd(
        repo,
        "cargo",
        &["metadata", "--format-version", "1", "--no-deps"],
    )
    .await
        && let Ok(meta) = serde_json::from_str::<serde_json::Value>(&out)
        && let Some(dir) = meta
            .get("target_directory")
            .and_then(serde_json::Value::as_str)
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    repo.join("target")
}

fn resolve_install_dirs(
    windows: bool,
    android: bool,
    get: impl Fn(&str) -> Option<PathBuf>,
    home: Option<PathBuf>,
    default_data: Option<PathBuf>,
) -> Result<(PathBuf, PathBuf), String> {
    let install_dir = get("PLASMA_INSTALL_DIR")
        .or_else(|| default_data.map(|d| d.join("bin")))
        .ok_or("set HOME or PLASMA_INSTALL_DIR")?;
    let bin_dir = get("PLASMA_BIN_DIR")
        .or_else(|| {
            if windows {
                Some(install_dir.clone())
            } else if (android || get("TERMUX_VERSION").is_some())
                && let Some(prefix) = get("PREFIX")
            {
                Some(prefix.join("bin"))
            } else {
                home.map(|h| h.join(".local/bin"))
            }
        })
        .ok_or("set HOME or PLASMA_BIN_DIR")?;
    Ok((install_dir, bin_dir))
}

fn install_dirs() -> Result<(PathBuf, PathBuf), String> {
    resolve_install_dirs(
        cfg!(windows),
        cfg!(target_os = "android"),
        crate::env_path,
        plasma_store::home_dir(),
        plasma_store::default_dir(),
    )
}

fn codesign_policy() -> CodesignPolicy {
    match std::env::var("PLASMA_SKIP_CODESIGN").ok().as_deref() {
        Some("1" | "true" | "TRUE") => CodesignPolicy::Skip,
        _ => CodesignPolicy::Sign,
    }
}

async fn extract_tar_gz(archive: &Path, dest: &Path) -> Result<(), String> {
    let archive = archive.to_path_buf();
    let dest = dest.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let out = Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&dest)
            .output()
            .map_err(|e| format!("failed to run `tar`: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("`tar` failed extracting archive: {}", err.trim()));
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("extract task failed: {e}"))?
}

async fn install_binary(
    src: &Path,
    install_dir: &Path,
    bin_dir: &Path,
    codesign: CodesignPolicy,
) -> Result<(), String> {
    let src = src.to_path_buf();
    let install_dir = install_dir.to_path_buf();
    let bin_dir = bin_dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&install_dir)
            .map_err(|e| format!("{}: {e}", install_dir.display()))?;
        std::fs::create_dir_all(&bin_dir).map_err(|e| format!("{}: {e}", bin_dir.display()))?;

        let staged = install_dir.join(format!(".plasma.new.{}", std::process::id()));
        if let Err(e) = std::fs::copy(&src, &staged) {
            let _ = std::fs::remove_file(&staged);
            return Err(format!("{}: {e}", staged.display()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(e) =
                std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
            {
                let _ = std::fs::remove_file(&staged);
                return Err(format!("{}: {e}", staged.display()));
            }
        }
        #[cfg(target_os = "macos")]
        if codesign == CodesignPolicy::Sign
            && let Err(e) = codesign_macos(&staged)
        {
            let _ = std::fs::remove_file(&staged);
            return Err(e);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = codesign;

        let bin_name = binary_name();
        let dst = install_dir.join(&bin_name);
        #[cfg(windows)]
        let moved_old = {
            if let Ok(rd) = std::fs::read_dir(&install_dir) {
                for entry in rd.flatten() {
                    if entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".plasma.old.")
                    {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
            if dst.exists() {
                let old = install_dir.join(format!(".plasma.old.{}.exe", std::process::id()));
                let _ = std::fs::remove_file(&old);
                if let Err(e) = std::fs::rename(&dst, &old) {
                    let _ = std::fs::remove_file(&staged);
                    return Err(format!("{}: {e}", dst.display()));
                }
                Some(old)
            } else {
                None
            }
        };
        if let Err(e) = std::fs::rename(&staged, &dst) {
            let _ = std::fs::remove_file(&staged);
            #[cfg(windows)]
            if let Some(old) = moved_old {
                let _ = std::fs::rename(&old, &dst);
            }
            return Err(format!("{}: {e}", dst.display()));
        }

        let same_dir = match (
            std::fs::canonicalize(&install_dir),
            std::fs::canonicalize(&bin_dir),
        ) {
            (Ok(a), Ok(b)) => a == b,
            _ => install_dir == bin_dir,
        };
        if !same_dir {
            let link = bin_dir.join(&bin_name);
            replace_symlink(&dst, &link)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("install task failed: {e}"))?
}

#[cfg(unix)]
fn replace_symlink(target: &Path, link: &Path) -> Result<(), String> {
    let Some(parent) = link.parent() else {
        return Err(format!("{}: missing parent directory", link.display()));
    };
    let tmp = parent.join(format!(".plasma.link.{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(target, &tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    if let Err(e) = std::fs::rename(&tmp, link) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", link.display()));
    }
    Ok(())
}

#[cfg(not(unix))]
fn replace_symlink(target: &Path, link: &Path) -> Result<(), String> {
    let Some(parent) = link.parent() else {
        return Err(format!("{}: missing parent directory", link.display()));
    };
    let tmp = parent.join(format!(".plasma.copy.{}", std::process::id()));
    std::fs::copy(target, &tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    let moved_old = if link.exists() {
        let old = parent.join(format!(".plasma.old.{}.exe", std::process::id()));
        let _ = std::fs::remove_file(&old);
        std::fs::rename(link, &old).ok().map(|()| old)
    } else {
        None
    };
    if let Err(e) = std::fs::rename(&tmp, link) {
        let _ = std::fs::remove_file(&tmp);
        if let Some(old) = moved_old {
            let _ = std::fs::rename(&old, link);
        }
        return Err(format!("{}: {e}", link.display()));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn codesign_macos(path: &Path) -> Result<(), String> {
    let id = std::env::var("PLASMA_CODESIGN_IDENTITY")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(find_macos_codesign_identity)
        .unwrap_or_else(|| "-".to_owned());
    let sign = Command::new("codesign")
        .args([
            "--force",
            "--sign",
            &id,
            "--identifier",
            "dev.plasma.plasma",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("failed to run `codesign`: {e}"))?;
    if !sign.status.success() {
        let err = String::from_utf8_lossy(&sign.stderr);
        return Err(format!("`codesign` failed: {}", err.trim()));
    }
    let verify = Command::new("codesign")
        .arg("--verify")
        .arg(path)
        .output()
        .map_err(|e| format!("failed to verify code signature: {e}"))?;
    if !verify.status.success() {
        let err = String::from_utf8_lossy(&verify.stderr);
        return Err(format!("`codesign --verify` failed: {}", err.trim()));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn find_macos_codesign_identity() -> Option<String> {
    let out = Command::new("security")
        .args(["find-identity", "-v", "-p", "codesigning"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    for line in text.lines() {
        if !line.contains("Plasma Local Signing") {
            continue;
        }
        let trimmed = line.trim_start();
        let Some((_, rest)) = trimmed.split_once(')') else {
            continue;
        };
        let Some(hash) = rest.split_whitespace().next() else {
            continue;
        };
        if hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_owned());
        }
    }
    None
}

async fn run_cmd(dir: &Path, bin: &str, args: &[&str]) -> Result<String, String> {
    let dir = dir.to_path_buf();
    let bin = bin.to_owned();
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    tokio::task::spawn_blocking(move || {
        let out = Command::new(&bin)
            .args(&args)
            .current_dir(&dir)
            .output()
            .map_err(|e| format!("failed to run `{bin}`: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let msg = err.trim();
            return Err(if msg.is_empty() {
                format!("`{bin} {}` exited with {}", args.join(" "), out.status)
            } else {
                format!("`{bin} {}` failed: {msg}", args.join(" "))
            });
        }
        String::from_utf8(out.stdout).map_err(|e| format!("`{bin}` output was not UTF-8: {e}"))
    })
    .await
    .map_err(|e| format!("command task failed: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_parses_stable_dev_and_latest_alias() {
        assert_eq!("stable".parse::<Channel>(), Ok(Channel::Stable));
        assert_eq!("dev".parse::<Channel>(), Ok(Channel::Dev));
        assert_eq!("latest".parse::<Channel>(), Ok(Channel::Dev));
        assert!("nightly".parse::<Channel>().is_err());
    }

    #[test]
    fn default_channel_follows_running_build_kind() {
        assert_eq!(Channel::default_for_version("0.2.0"), Channel::Stable);
        assert_eq!(
            Channel::default_for_version("0.2.0-dev.412+abcdef0123"),
            Channel::Dev
        );
    }

    #[test]
    fn parse_checksum_matches_asset_and_rejects_malformed_hashes() {
        let sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let txt = format!("{sha}  plasma-aarch64-apple-darwin.tar.gz\n");
        assert_eq!(
            parse_checksum(&txt, "plasma-aarch64-apple-darwin.tar.gz"),
            Ok(sha.to_owned())
        );
        assert!(parse_checksum(&txt, "plasma-x86_64-unknown-linux-gnu.tar.gz").is_err());
        assert!(
            parse_checksum(
                "not-a-hash  plasma-aarch64-apple-darwin.tar.gz\n",
                "plasma-aarch64-apple-darwin.tar.gz"
            )
            .is_err()
        );
    }

    #[test]
    fn release_version_extracts_stable_tag_and_dev_name() {
        let stable = Release {
            tag_name: "v0.3.0".to_owned(),
            name: Some("Release 0.3.0".to_owned()),
            assets: Vec::new(),
        };
        assert_eq!(release_version(&stable, Channel::Stable), "0.3.0");

        let dev = Release {
            tag_name: "dev".to_owned(),
            name: Some("v0.2.0-dev.500+1234567890".to_owned()),
            assets: Vec::new(),
        };
        assert_eq!(
            release_version(&dev, Channel::Dev),
            "0.2.0-dev.500+1234567890"
        );
        assert!(same_release(
            "0.2.0-dev.500+1234567890",
            &release_version(&dev, Channel::Dev)
        ));
    }

    #[tokio::test]
    async fn install_binary_skips_symlink_when_install_and_bin_dirs_match()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("plasma-src");
        let body = b"#!/bin/sh\necho plasma-ok\n";
        std::fs::write(&src, body)?;

        let same = tmp.path().join("same");
        install_binary(&src, &same, &same, CodesignPolicy::Skip).await?;
        let installed = same.join(binary_name());
        let meta = std::fs::symlink_metadata(&installed)?;
        assert!(
            !meta.file_type().is_symlink(),
            "installed binary must not be replaced by a symlink"
        );
        assert_eq!(std::fs::read(&installed)?, body);

        let install_dir = tmp.path().join("install");
        let bin_dir = tmp.path().join("bin");
        install_binary(&src, &install_dir, &bin_dir, CodesignPolicy::Skip).await?;
        assert_eq!(std::fs::read(bin_dir.join(binary_name()))?, body);

        #[cfg(unix)]
        {
            assert!(
                std::fs::symlink_metadata(bin_dir.join("plasma"))?
                    .file_type()
                    .is_symlink()
            );

            let alias = tmp.path().join("alias");
            std::os::unix::fs::symlink(&same, &alias)?;
            install_binary(&src, &same, &alias, CodesignPolicy::Skip).await?;
            let meta = std::fs::symlink_metadata(&installed)?;
            assert!(
                !meta.file_type().is_symlink(),
                "alias dir resolving to install_dir must not overwrite binary with a symlink loop"
            );
            assert_eq!(std::fs::read(&installed)?, body);
        }
        Ok(())
    }

    #[test]
    fn github_url_check_rejects_spoofed_hosts_and_userinfo() {
        for ok in [
            "https://github.com/rhighs/plasma/releases/latest",
            "https://api.github.com/repos/rhighs/plasma/releases",
            "https://objects.githubusercontent.com/bucket/file",
            "https://API.GITHUB.COM/repos/x/y",
        ] {
            assert!(is_github_https_url(ok), "expected allowed: {ok}");
        }
        for bad in [
            "http://github.com/rhighs/plasma",
            "https://github.com:pass@evil.example/x",
            "https://github.com@evil.example/x",
            "https://evil.example?.githubusercontent.com",
            "https://evil.example/.githubusercontent.com",
            "https://notgithub.com/rhighs/plasma",
            "https://evilgithubusercontent.com/x",
        ] {
            assert!(!is_github_https_url(bad), "expected rejected: {bad}");
        }
    }

    #[test]
    fn parse_args_rejects_empty_source_and_validates_flags() -> Result<(), String> {
        let a = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let parsed = parse_args(&a(&["-c", "dev", "--check", "--source", " /tmp/repo "]))?;
        assert_eq!(parsed.channel, Some(Channel::Dev));
        assert_eq!(parsed.mode, Mode::Check);
        assert_eq!(parsed.source, Source::Git(PathBuf::from("/tmp/repo")));

        let parsed = parse_args(&a(&["--channel=stable", "--source=/tmp/repo"]))?;
        assert_eq!(parsed.channel, Some(Channel::Stable));
        assert_eq!(parsed.source, Source::Git(PathBuf::from("/tmp/repo")));

        for bad in [
            &["--source", ""][..],
            &["--source", "   "],
            &["--source="],
            &["--source=   "],
            &["--source"],
            &["--channel"],
            &["--channel="],
            &["--check=true"],
            &["--bogus"],
        ] {
            assert!(parse_args(&a(bad)).is_err(), "{bad:?}");
        }
        Ok(())
    }

    #[test]
    fn resolve_install_dirs_prefers_termux_prefix_and_respects_overrides() -> Result<(), String> {
        let home = PathBuf::from("/data/data/com.termux/files/home");
        let data = home.join(".local/share/plasma");
        let prefix = PathBuf::from("/data/data/com.termux/files/usr");

        let (install_dir, bin_dir) = resolve_install_dirs(
            false,
            false,
            |k| match k {
                "TERMUX_VERSION" => Some(PathBuf::from("0.118.3")),
                "PREFIX" => Some(prefix.clone()),
                _ => None,
            },
            Some(home.clone()),
            Some(data.clone()),
        )?;
        assert_eq!(install_dir, data.join("bin"));
        assert_eq!(bin_dir, prefix.join("bin"));

        let (_, android_bin) = resolve_install_dirs(
            false,
            true,
            |k| (k == "PREFIX").then(|| prefix.clone()),
            Some(home.clone()),
            Some(data.clone()),
        )?;
        assert_eq!(android_bin, prefix.join("bin"));

        let (_, override_bin) = resolve_install_dirs(
            false,
            true,
            |k| match k {
                "PLASMA_BIN_DIR" => Some(home.join("custom-bin")),
                "PREFIX" => Some(prefix.clone()),
                _ => None,
            },
            Some(home.clone()),
            Some(data),
        )?;
        assert_eq!(override_bin, home.join("custom-bin"));

        let (_, unix_bin) = resolve_install_dirs(
            false,
            false,
            |k| (k == "PREFIX").then(|| PathBuf::from("/usr/local")),
            Some(PathBuf::from("/home/dev")),
            Some(PathBuf::from("/home/dev/.local/share/plasma")),
        )?;
        assert_eq!(unix_bin, PathBuf::from("/home/dev/.local/bin"));
        Ok(())
    }
}
