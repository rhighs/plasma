use plasma_tui_core::CliConfig;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Loaded {
    pub config: CliConfig,
    pub path: PathBuf,
    pub warning: Option<String>,
}

pub fn load() -> Loaded {
    if let Some(content) = std::env::var_os("PLASMA_CLI_CONFIG_CONTENT") {
        let path = PathBuf::from("<PLASMA_CLI_CONFIG_CONTENT>");
        let text = content.to_string_lossy().to_string();
        return parse(&text, path);
    }
    let Some(path) = path() else {
        return Loaded {
            config: CliConfig::default(),
            path: PathBuf::from("config.toml"),
            warning: None,
        };
    };
    load_from(&path)
}

pub fn path() -> Option<PathBuf> {
    home().map(|home| home.join(".plasma").join("config.toml"))
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| {
            if cfg!(windows) {
                std::env::var_os("USERPROFILE")
            } else {
                None
            }
        })
        .map(PathBuf::from)
}

pub fn data_root(name: &str, rest: &str) -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
    var(name)
        .or_else(|| var("LOCALAPPDATA").filter(|_| cfg!(windows)))
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(rest)))
}

pub fn load_from(path: &Path) -> Loaded {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text, path.to_path_buf()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Loaded {
            config: CliConfig::default(),
            path: path.to_path_buf(),
            warning: None,
        },
        Err(error) => Loaded {
            config: CliConfig::default(),
            path: path.to_path_buf(),
            warning: Some(format!("{}: {error}", path.display())),
        },
    }
}

fn parse(text: &str, path: PathBuf) -> Loaded {
    match CliConfig::parse(text) {
        Ok(config) => Loaded {
            config,
            path,
            warning: None,
        },
        Err(error) => Loaded {
            config: CliConfig::default(),
            warning: Some(format!("{}: {error}", path.display())),
            path,
        },
    }
}
