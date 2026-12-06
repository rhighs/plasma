use std::path::{Path, PathBuf};
use std::process::Command;

pub struct TestEnv {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl TestEnv {
    pub fn new() -> Result<Self, std::io::Error> {
        let tmp = tempfile::tempdir()?;
        let root = std::fs::canonicalize(tmp.path())?;
        Ok(Self { _tmp: tmp, root })
    }

    pub fn home(&self) -> &Path {
        &self.root
    }

    pub fn cmd(&self) -> Command {
        plasma(self.home())
    }
}

pub fn plasma(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_plasma"));
    cmd.env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("PATH", std::env::var_os("PATH").unwrap_or_default());
    cmd
}
