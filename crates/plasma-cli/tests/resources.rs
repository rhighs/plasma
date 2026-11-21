use std::path::Path;
use std::process::{Command, Output};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn config(home: &Path) -> R<Output> {
    Ok(Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("config")
        .current_dir(home)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("PLASMA_MODEL")
        .output()?)
}

fn with(text: &str) -> R<(tempfile::TempDir, Output)> {
    let home = tempfile::tempdir()?;
    std::fs::create_dir_all(home.path().join(".plasma"))?;
    std::fs::write(home.path().join(".plasma/config.toml"), text)?;
    let out = config(home.path())?;
    Ok((home, out))
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn sizes_percentages_and_the_switch_are_accepted() -> R {
    for text in [
        "[resources]\nenabled = false\n",
        "[resources]\ndisk_min_free = \"5GiB\"\nmemory_min_available = \"500MB\"\n",
        "[resources]\ndisk_min_free = \"5%\"\nmemory_min_available = \"2.5%\"\n",
    ] {
        let (_home, out) = with(text)?;
        assert!(out.status.success(), "{text}: {}", stderr(&out));
    }
    Ok(())
}

#[test]
fn a_bad_value_fails_naming_the_file_and_the_key() -> R {
    for (text, key) in [
        ("[resources]\ndisk_min_free = \"lots\"\n", "disk_min_free"),
        ("[resources]\ndisk_min_free = \"150%\"\n", "disk_min_free"),
        ("[resources]\ndisk_min_free = \"0\"\n", "disk_min_free"),
        ("[resources]\ndisk_min_free = \"5\"\n", "disk_min_free"),
        (
            "[resources]\nmemory_min_available = \"1024\"\n",
            "memory_min_available",
        ),
        (
            "[resources]\nmemory_min_available = \"5XB\"\n",
            "memory_min_available",
        ),
    ] {
        let (_home, out) = with(text)?;
        let err = stderr(&out);
        assert!(!out.status.success(), "{text}");
        assert!(err.contains("config.toml"), "{err}");
        assert!(err.contains(&format!("resources.{key}")), "{err}");
    }
    for text in [
        "[resources]\nenabled = \"yes\"\n",
        "[resources]\ndisk_min = \"5GiB\"\n",
        "[resources]\ndisk_min_free = true\n",
        "[resources]\ndisk_min_free = 5000000000\n",
    ] {
        let (_home, out) = with(text)?;
        assert!(!out.status.success(), "{text}");
        assert!(stderr(&out).contains("config.toml"), "{}", stderr(&out));
    }
    Ok(())
}
