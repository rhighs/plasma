use std::path::PathBuf;
use std::process::{Command, Output};

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const SECTIONS: [&str; 7] = [
    "Start:",
    "Run:",
    "Server:",
    "Inspect:",
    "Configure:",
    "Maintain:",
    "Options:",
];

const COMMANDS: [&str; 20] = [
    "run", "ask", "serve", "stop", "service", "doctor", "sessions", "trace", "insights",
    "incident", "profile", "init", "trust", "config", "login", "logout", "mcp", "aclp", "stem",
    "update",
];

fn home() -> R<PathBuf> {
    let dir = std::env::temp_dir().join(format!("plasma-help-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

fn plasma(args: &[&str]) -> R<Output> {
    let home = home()?;
    Ok(Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env_remove("NO_COLOR")
        .output()?)
}

fn text(args: &[&str]) -> R<String> {
    let out = plasma(args)?;
    assert!(out.status.success(), "{args:?}: {:?}", out.status);
    assert!(out.stderr.is_empty(), "{args:?} wrote to stderr");
    let out = String::from_utf8(out.stdout)?;
    assert!(out.lines().any(|l| l == "Usage:"), "{args:?}: no Usage:");
    Ok(out)
}

#[test]
fn top_level_has_every_section() -> R {
    for flag in ["--help", "-h", "help"] {
        let out = text(&[flag])?;
        for s in SECTIONS {
            assert!(out.lines().any(|l| l == s), "{flag}: missing {s}");
        }
        assert!(out.contains("Usage:"));
        assert!(out.contains("an all-Rust, TUI-first coding agent"));
        assert!(out.contains("Run `plasma <command> --help` for a command's options."));
    }
    Ok(())
}

#[test]
fn top_level_lists_every_command() -> R {
    let out = text(&["--help"])?;
    for c in COMMANDS {
        assert!(
            out.lines().any(|l| l.trim_start().starts_with(c)),
            "missing {c}"
        );
    }
    Ok(())
}

#[test]
fn docs_line_is_gone() -> R {
    assert!(!text(&["--help"])?.contains("docs/cli.md"));
    Ok(())
}

#[test]
fn every_command_answers_help() -> R {
    for c in COMMANDS {
        for flag in ["--help", "-h"] {
            let out = text(&[c, flag])?;
            assert!(out.lines().any(|l| l == "Usage:"), "{c} {flag}");
            assert!(out.contains(&format!("plasma {c}")), "{c} {flag}");
            assert!(out.contains("Options:"), "{c} {flag}");
        }
    }
    Ok(())
}

#[test]
fn help_touches_no_state() -> R {
    for c in COMMANDS {
        text(&[c, "--help"])?;
    }
    let home = home()?;
    assert_eq!(std::fs::read_dir(home)?.count(), 0);
    Ok(())
}

#[test]
fn no_line_exceeds_80_columns() -> R {
    let mut all = vec![text(&["--help"])?];
    for c in COMMANDS {
        all.push(text(&[c, "--help"])?);
    }
    for out in all {
        for l in out.lines() {
            assert!(
                l.chars().count() <= 80,
                "{} columns: {l}",
                l.chars().count()
            );
        }
    }
    Ok(())
}

#[test]
fn no_ansi_when_piped() -> R {
    let mut all = vec![text(&["--help"])?];
    for c in COMMANDS {
        all.push(text(&[c, "--help"])?);
    }
    for out in all {
        assert!(!out.contains('\x1b'));
    }
    Ok(())
}
