mod common;

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
type Routes = HashMap<String, (u16, &'static str, Vec<u8>)>;

fn binary_name() -> String {
    format!("plasma{}", std::env::consts::EXE_SUFFIX)
}

fn target_triple() -> Option<&'static str> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        Some("aarch64-apple-darwin")
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        Some("x86_64-apple-darwin")
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    {
        Some("x86_64-unknown-linux-gnu")
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64", target_env = "gnu"))]
    {
        Some("aarch64-unknown-linux-gnu")
    }
    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    {
        Some("aarch64-linux-android")
    }
    #[cfg(all(target_os = "android", target_arch = "x86_64"))]
    {
        Some("x86_64-linux-android")
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        Some("x86_64-pc-windows-msvc")
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        Some("aarch64-pc-windows-msvc")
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
        None
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    let digest = h.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn make_tar_gz(dir: &Path, binary_body: &str) -> R<Vec<u8>> {
    let src_dir = dir.join("tar-src");
    std::fs::create_dir_all(&src_dir)?;
    let bin_name = binary_name();
    let bin_path = src_dir.join(&bin_name);
    std::fs::write(&bin_path, binary_body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755))?;
    }
    let archive = dir.join("out.tar.gz");
    let status = Command::new("tar")
        .arg("-czf")
        .arg(&archive)
        .arg("-C")
        .arg(&src_dir)
        .arg(&bin_name)
        .status()?;
    assert!(status.success(), "tar failed creating test archive");
    Ok(std::fs::read(&archive)?)
}

async fn start_server(
    build_routes: impl FnOnce(&str) -> R<Routes>,
) -> R<(String, tokio::task::JoinHandle<()>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let base = format!("http://{addr}");
    let routes = Arc::new(build_routes(&base)?);
    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let routes = Arc::clone(&routes);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let Ok(n) = stream.read(&mut buf).await else {
                    return;
                };
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let (status, ctype, body) = routes.get(path).cloned().unwrap_or_else(|| {
                    (
                        404,
                        "application/json",
                        b"{\"message\":\"Not Found\"}".to_vec(),
                    )
                });
                let reason = match status {
                    200 => "OK",
                    404 => "Not Found",
                    _ => "Error",
                };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    Ok((base, handle))
}

fn run_plasma_with(
    home: &Path,
    cwd: &Path,
    install_dir: &Path,
    bin_dir: &Path,
    api_base: Option<&str>,
    args: &[&str],
) -> R<Output> {
    let mut cmd = common::plasma(home);
    cmd.args(args)
        .current_dir(cwd)
        .env("PLASMA_INSTALL_DIR", install_dir)
        .env("PLASMA_BIN_DIR", bin_dir)
        .env("PLASMA_SKIP_CODESIGN", "1")
        .env("NO_COLOR", "1");
    if let Some(base) = api_base {
        cmd.env("PLASMA_UPDATE_API_BASE", base);
    }
    Ok(cmd.output()?)
}

fn run_plasma(
    env: &common::TestEnv,
    cwd: &Path,
    install_dir: &Path,
    bin_dir: &Path,
    api_base: Option<&str>,
    args: &[&str],
) -> R<Output> {
    let mut cmd = env.cmd();
    cmd.args(args)
        .current_dir(cwd)
        .env("PLASMA_INSTALL_DIR", install_dir)
        .env("PLASMA_BIN_DIR", bin_dir)
        .env("PLASMA_SKIP_CODESIGN", "1")
        .env("NO_COLOR", "1");
    if let Some(base) = api_base {
        cmd.env("PLASMA_UPDATE_API_BASE", base);
    }
    Ok(cmd.output()?)
}

async fn run_plasma_async(
    home: &Path,
    cwd: &Path,
    install_dir: &Path,
    bin_dir: &Path,
    api_base: Option<&str>,
    args: &[&str],
) -> R<Output> {
    let home = home.to_path_buf();
    let cwd = cwd.to_path_buf();
    let install_dir = install_dir.to_path_buf();
    let bin_dir = bin_dir.to_path_buf();
    let api_base = api_base.map(str::to_owned);
    let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
    tokio::task::spawn_blocking(move || {
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run_plasma_with(
            &home,
            &cwd,
            &install_dir,
            &bin_dir,
            api_base.as_deref(),
            &arg_refs,
        )
    })
    .await?
}

fn current_binary_version(env: &common::TestEnv, install_dir: &Path, bin_dir: &Path) -> R<String> {
    let out = run_plasma(env, env.home(), install_dir, bin_dir, None, &["--version"])?;
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout)?;
    Ok(text
        .trim()
        .strip_prefix("plasma ")
        .unwrap_or(text.trim())
        .to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn update_check_and_install_verifies_sha256_and_symlinks() -> R {
    let Some(target) = target_triple() else {
        return Ok(());
    };
    let bin_name = binary_name();
    let env = common::TestEnv::new()?;
    let home = env.home();
    let install_dir = home.join("install");
    let bin_dir = home.join("bin");

    let asset_name = format!("plasma-{target}.tar.gz");
    let tarball = make_tar_gz(home, "#!/bin/sh\necho updated-plasma-dev\n")?;
    let checksum = format!("{}  {asset_name}\n", sha256_hex(&tarball));

    let (base, server) = start_server(|base| {
        let mut routes = HashMap::new();
        routes.insert(
            format!("/download/{asset_name}"),
            (200, "application/gzip", tarball),
        );
        routes.insert(
            "/download/checksums.txt".to_owned(),
            (200, "text/plain", checksum.into_bytes()),
        );
        let dev_release = serde_json::json!({
            "tag_name": "dev",
            "name": "v99.0.0-dev.9999+abcdef1234",
            "assets": [
                {
                    "name": asset_name,
                    "browser_download_url": format!("{base}/download/{asset_name}")
                },
                {
                    "name": "checksums.txt",
                    "browser_download_url": format!("{base}/download/checksums.txt")
                }
            ]
        });
        let stable_release = serde_json::json!({
            "tag_name": "v99.1.0",
            "name": "v99.1.0",
            "assets": []
        });
        routes.insert(
            "/releases/tags/dev".to_owned(),
            (200, "application/json", serde_json::to_vec(&dev_release)?),
        );
        routes.insert(
            "/releases/latest".to_owned(),
            (
                200,
                "application/json",
                serde_json::to_vec(&stable_release)?,
            ),
        );
        Ok(routes)
    })
    .await?;

    let check = run_plasma_async(
        home,
        home,
        &install_dir,
        &bin_dir,
        Some(&base),
        &["update", "--check", "--channel", "stable"],
    )
    .await?;
    assert!(
        check.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&check.stderr)
    );
    let check_out = String::from_utf8(check.stdout)?;
    assert!(
        check_out.contains("99.1.0 available (stable)"),
        "{check_out}"
    );
    assert!(!install_dir.join(&bin_name).exists());

    let apply = run_plasma_async(
        home,
        home,
        &install_dir,
        &bin_dir,
        Some(&base),
        &["update", "--channel", "dev"],
    )
    .await?;
    assert!(
        apply.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&apply.stderr)
    );
    let apply_out = String::from_utf8(apply.stdout)?;
    assert!(
        apply_out.contains("99.0.0-dev.9999+abcdef1234 (dev)"),
        "{apply_out}"
    );

    let installed = install_dir.join(&bin_name);
    let linked = bin_dir.join(&bin_name);
    assert!(installed.is_file());
    assert!(linked.exists());
    #[cfg(unix)]
    {
        assert_eq!(std::fs::read_link(&linked)?, installed);
        let exec = Command::new(&linked).output()?;
        assert!(exec.status.success());
        assert_eq!(String::from_utf8(exec.stdout)?.trim(), "updated-plasma-dev");
    }

    for entry in std::fs::read_dir(&install_dir)? {
        let name = entry?.file_name();
        assert_eq!(name.to_string_lossy(), bin_name);
    }

    server.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn update_rejects_checksum_mismatch_without_replacing_existing_binary() -> R {
    let Some(target) = target_triple() else {
        return Ok(());
    };
    let bin_name = binary_name();
    let env = common::TestEnv::new()?;
    let home = env.home();
    let install_dir = home.join("install");
    let bin_dir = home.join("bin");
    std::fs::create_dir_all(&install_dir)?;
    std::fs::write(install_dir.join(&bin_name), "#!/bin/sh\necho old-binary\n")?;

    let asset_name = format!("plasma-{target}.tar.gz");
    let tarball = make_tar_gz(home, "#!/bin/sh\necho tampered\n")?;
    let wrong_checksum =
        format!("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff  {asset_name}\n");

    let (base, server) = start_server(|base| {
        let mut routes = HashMap::new();
        routes.insert(
            format!("/download/{asset_name}"),
            (200, "application/gzip", tarball),
        );
        routes.insert(
            "/download/checksums.txt".to_owned(),
            (200, "text/plain", wrong_checksum.into_bytes()),
        );
        let release = serde_json::json!({
            "tag_name": "v99.2.0",
            "name": "v99.2.0",
            "assets": [
                {
                    "name": asset_name,
                    "browser_download_url": format!("{base}/download/{asset_name}")
                },
                {
                    "name": "checksums.txt",
                    "browser_download_url": format!("{base}/download/checksums.txt")
                }
            ]
        });
        routes.insert(
            "/releases/latest".to_owned(),
            (200, "application/json", serde_json::to_vec(&release)?),
        );
        Ok(routes)
    })
    .await?;

    let out = run_plasma_async(
        home,
        home,
        &install_dir,
        &bin_dir,
        Some(&base),
        &["update", "--channel", "stable"],
    )
    .await?;
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr)?;
    assert!(stderr.contains("checksum mismatch"), "{stderr}");
    let kept = std::fs::read_to_string(install_dir.join(&bin_name))?;
    assert!(kept.contains("old-binary"), "{kept}");

    server.abort();
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn update_reports_up_to_date_when_versions_match() -> R {
    if target_triple().is_none() {
        return Ok(());
    }
    let env = common::TestEnv::new()?;
    let home = env.home();
    let install_dir = home.join("install");
    let bin_dir = home.join("bin");

    let current = current_binary_version(&env, &install_dir, &bin_dir)?;
    let (base, server) = start_server(|_| {
        let release = serde_json::json!({
            "tag_name": "dev",
            "name": format!("v{current}"),
            "assets": []
        });
        let mut routes = HashMap::new();
        routes.insert(
            "/releases/tags/dev".to_owned(),
            (200, "application/json", serde_json::to_vec(&release)?),
        );
        Ok(routes)
    })
    .await?;

    let out = run_plasma_async(
        home,
        home,
        &install_dir,
        &bin_dir,
        Some(&base),
        &["update", "--channel", "dev"],
    )
    .await?;
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout)?;
    assert!(stdout.contains("is up to date (dev)"), "{stdout}");

    std::fs::create_dir_all(home.join(".plasma"))?;
    std::fs::write(home.join(".plasma/config.toml"), "broken = [")?;
    let explicit = run_plasma_async(
        home,
        home,
        &install_dir,
        &bin_dir,
        Some(&base),
        &["update", "--check", "--channel", "dev"],
    )
    .await?;
    assert!(
        explicit.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&explicit.stderr)
    );

    server.abort();
    Ok(())
}

#[test]
fn update_channel_config_key_validates_and_rejects_project_layer() -> R {
    let env = common::TestEnv::new()?;
    let home = env.home();
    let repo = home.join("repo");
    let install_dir = home.join("install");
    let bin_dir = home.join("bin");
    std::fs::create_dir_all(&repo)?;

    let set = run_plasma(
        &env,
        home,
        &install_dir,
        &bin_dir,
        None,
        &["config", "set", "update.channel", "dev"],
    )?;
    assert!(
        set.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&set.stderr)
    );

    let get = run_plasma(
        &env,
        home,
        &install_dir,
        &bin_dir,
        None,
        &["config", "get", "update.channel"],
    )?;
    assert!(get.status.success());
    assert_eq!(String::from_utf8(get.stdout)?.trim(), "dev");

    let bad = run_plasma(
        &env,
        home,
        &install_dir,
        &bin_dir,
        None,
        &["config", "set", "update.channel", "nightly"],
    )?;
    assert!(!bad.status.success());
    assert!(String::from_utf8(bad.stderr)?.contains("stable or dev"));

    std::fs::create_dir_all(repo.join(".plasma"))?;
    std::fs::write(
        repo.join(".plasma/config.toml"),
        "[update]\nchannel = \"dev\"\n",
    )?;
    let proj = run_plasma(&env, &repo, &install_dir, &bin_dir, None, &["config"])?;
    assert!(!proj.status.success());
    assert!(String::from_utf8(proj.stderr)?.contains("[update] is only allowed in"));
    Ok(())
}

#[cfg(all(unix, any(target_arch = "aarch64", target_arch = "x86_64")))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn install_script_supports_termux_prefix_and_dev_fallback() -> R {
    let android_target = if cfg!(target_arch = "aarch64") {
        "aarch64-linux-android"
    } else {
        "x86_64-linux-android"
    };
    let asset_name = format!("plasma-{android_target}.tar.gz");
    let env = common::TestEnv::new()?;
    let home = env.home().to_path_buf();
    let prefix = home.join("usr");
    let prefix_bin = prefix.join("bin");
    let prefix_tmp = prefix.join("tmp");
    let data_home = home.join("data");
    std::fs::create_dir_all(&prefix_tmp)?;

    let tarball = make_tar_gz(&home, "#!/bin/sh\necho termux-installed\n")?;
    let dev_checksums = format!("{}  {asset_name}\n", sha256_hex(&tarball));
    let stable_checksums =
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  plasma-other.tar.gz\n"
            .to_owned();

    let (base, server) = start_server(|_| {
        let mut routes = HashMap::new();
        routes.insert(
            "/rhighs/plasma/releases/latest/download/checksums.txt".to_owned(),
            (200, "text/plain", stable_checksums.into_bytes()),
        );
        routes.insert(
            "/rhighs/plasma/releases/download/dev/checksums.txt".to_owned(),
            (200, "text/plain", dev_checksums.into_bytes()),
        );
        routes.insert(
            format!("/rhighs/plasma/releases/download/dev/{asset_name}"),
            (200, "application/gzip", tarball),
        );
        Ok(routes)
    })
    .await?;

    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../install.sh")
        .canonicalize()?;
    let host_path = std::env::var_os("PATH").unwrap_or_default();
    let path_env = std::env::join_paths(
        std::iter::once(prefix_bin.clone()).chain(std::env::split_paths(&host_path)),
    )?;

    let data_home_env = data_home.clone();
    let out = tokio::task::spawn_blocking(move || {
        Command::new("sh")
            .arg(&script)
            .current_dir(&home)
            .env_remove("TMPDIR")
            .env_remove("GITHUB_TOKEN")
            .env_remove("GH_TOKEN")
            .env_remove("PLASMA_REPO")
            .env_remove("PLASMA_INSTALL_DIR")
            .env_remove("PLASMA_BIN_DIR")
            .env_remove("PLASMA_CHANNEL")
            .env_remove("PLASMA_VERSION")
            .env_remove("PLASMA_RELEASE_BASE")
            .env("PLASMA_FROM_RELEASE", "1")
            .env("PLASMA_GITHUB_BASE", &base)
            .env("HOME", &home)
            .env("XDG_DATA_HOME", &data_home_env)
            .env("TERMUX_VERSION", "0.118.3")
            .env("PREFIX", &prefix)
            .env("PATH", &path_env)
            .output()
    })
    .await??;

    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout)?;
    let stderr = String::from_utf8(out.stderr)?;
    assert!(
        stderr.contains("falling back to dev channel"),
        "expected dev fallback notice, got: {stderr}"
    );
    assert!(
        !stdout.contains("Add "),
        "PREFIX/bin is already on PATH: {stdout}"
    );

    let installed = data_home.join("plasma/bin/plasma");
    let linked = prefix_bin.join("plasma");
    assert!(installed.is_file());
    assert_eq!(
        std::fs::read_link(&linked)?.canonicalize()?,
        installed.canonicalize()?
    );
    let exec = Command::new(&linked).output()?;
    assert!(exec.status.success());
    assert_eq!(String::from_utf8(exec.stdout)?.trim(), "termux-installed");

    server.abort();
    Ok(())
}
