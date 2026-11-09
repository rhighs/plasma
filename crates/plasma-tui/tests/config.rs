//! `cli.json` stays read-only and every write lands in the Rust-owned
//! `state.json` at mode 0600.

use plasma_tui::config;
use plasma_tui::keys::Chord;
use plasma_tui::state::{self, Preferences};
use plasma_tui_core::CliConfig;
use plasma_tui_core::config::{Grouping, KeybindValue, Markdown, Verbosity};
use ratatui::crossterm::event::KeyCode;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

fn directory(label: &str) -> Result<PathBuf, std::io::Error> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "plasma-tui-config-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

// Windows has no mode bits to assert; the profile ACL is the boundary there.
#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
    std::fs::metadata(path)
        .map(|metadata| metadata.permissions().mode() & 0o777)
        .unwrap_or(0)
}

#[test]
fn a_jsonc_file_with_unknown_and_retired_keys_loads() -> Result<(), Box<dyn std::error::Error>> {
    let text = r#"{
      // the CLI writes JSONC
      "theme": { "name": "brightened" },
      "session": { "thinking": "hide", "markdown": "source", "verbosity": "low",
                   "grouping": "none", "sidebar": "auto", },
      "terminal": { "title": false, "kitty_keyboard": false, "copy": "select" },
      "keybinds": {
        "session.list": "ctrl+y",
        "workflow.stop": false,
        "session.child.next": "ctrl+n",
        "which-key.toggle": "none",
        "app.exit": ["ctrl+d", "<leader>q"],
      },
      /* an unknown top-level key is ignored */
      "animations": true,
    }"#;
    let config = CliConfig::parse(text)?;
    assert_eq!(config.theme.as_deref(), Some("brightened"));
    assert_eq!(config.session.thinking, Some(false));
    assert_eq!(config.session.markdown, Some(Markdown::Source));
    assert_eq!(config.session.verbosity, Some(Verbosity::Low));
    assert_eq!(config.session.grouping, Some(Grouping::None));
    assert_eq!(config.terminal.title, Some(false));
    assert_eq!(config.terminal.kitty_keyboard, Some(false));
    assert_eq!(config.chord("session.list"), Some("ctrl+y"));
    assert_eq!(
        config.keybind("workflow.stop"),
        Some(&KeybindValue::Disabled)
    );
    assert_eq!(
        config.keybind("app.exit"),
        Some(&KeybindValue::Chords(vec![
            "ctrl+d".to_string(),
            "<leader>q".to_string()
        ]))
    );
    // Unmapped and retired ids still parse; ignoring them is the keymap's job.
    assert_eq!(config.chord("which-key.toggle"), None);
    Ok(())
}

#[test]
fn a_missing_config_yields_defaults_without_a_warning() -> Result<(), Box<dyn std::error::Error>> {
    let directory = directory("missing")?;
    let loaded = config::load_from(&directory.join("cli.json"));
    assert_eq!(loaded.config, CliConfig::default());
    assert_eq!(loaded.warning, None);
    let _ = std::fs::remove_dir_all(directory);
    Ok(())
}

#[test]
fn an_unreadable_config_names_the_path_and_continues() -> Result<(), Box<dyn std::error::Error>> {
    let directory = directory("unreadable")?;
    // Reading a directory as a file fails with a real I/O error.
    let loaded = config::load_from(&directory);
    assert_eq!(loaded.config, CliConfig::default());
    let warning = loaded.warning.unwrap_or_default();
    assert!(
        warning.contains(&directory.display().to_string()),
        "the warning names the file: {warning}"
    );
    let _ = std::fs::remove_dir_all(directory);
    Ok(())
}

#[test]
fn a_retired_keybind_id_is_ignored_by_the_keymap() -> Result<(), String> {
    let config = CliConfig::parse(
        r#"{"keybinds":{"which-key.toggle":"ctrl+k","session.child.next":"ctrl+n"}}"#,
    )?;
    let map = plasma_tui::keys::KeyMap::from_config(&config);
    assert_eq!(map.sessions, Chord::Ctrl(KeyCode::Char('s')));
    assert_eq!(
        map.reasoning,
        Chord::Sequence(KeyCode::Char('x'), KeyCode::Char('t'))
    );
    Ok(())
}

#[test]
fn cli_json_is_never_modified_and_state_writes_are_owner_only()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = directory("ownership")?;
    let cli = directory.join("cli.json");
    let original = r#"{"theme":{"name":"console"},"session":{"thinking":"hide"}}"#;
    std::fs::write(&cli, original)?;
    let before = std::fs::metadata(&cli)?.modified()?;

    let loaded = config::load_from(&cli);
    assert_eq!(loaded.config.theme.as_deref(), Some("console"));

    let state_file = directory.join("state.json");
    let mut approvals = plasma_tui_core::Approvals::default();
    approvals.grant("/work/proj", "review", "digest");
    state::save_to(&state_file, &approvals)?;
    let preferences = Preferences {
        model: Some("anthropic/claude-sonnet-4-6".to_string()),
        recent_models: vec!["anthropic/claude-sonnet-4-6".to_string()],
        settings: plasma_tui_core::Settings::default(),
    };
    state::save_preferences_to(&state_file, &preferences)?;

    assert_eq!(std::fs::read_to_string(&cli)?, original);
    assert_eq!(
        std::fs::metadata(&cli)?.modified()?,
        before,
        "cli.json is read-only in Rust"
    );
    #[cfg(unix)]
    assert_eq!(mode(&state_file), 0o600);
    assert_eq!(
        state::load_from(&state_file)?,
        approvals,
        "preferences preserve approvals"
    );
    assert_eq!(state::load_preferences_from(&state_file)?, preferences);
    assert!(std::fs::read_to_string(&state_file)?.contains("anthropic/claude-sonnet-4-6"));
    let _ = std::fs::remove_dir_all(directory);
    Ok(())
}

#[test]
fn a_picked_model_survives_a_restart_and_keeps_approvals_and_settings() -> Result<(), String> {
    let directory = std::env::temp_dir().join(format!("plasma-model-{}", std::process::id()));
    let state_file = directory.join("state.json");
    let mut approvals = plasma_tui_core::Approvals::default();
    approvals.grant("/work/proj", "review", "digest");
    state::save_to(&state_file, &approvals)?;
    for slug in ["a/one", "b/two#high", "a/one"] {
        state::save_model_to(&state_file, slug)?;
    }
    let prefs = state::load_preferences_from(&state_file)?;
    assert_eq!(prefs.model.as_deref(), Some("a/one"));
    assert_eq!(prefs.recent_models, ["a/one", "b/two#high"]);
    assert_eq!(state::load_from(&state_file)?, approvals);
    assert_eq!(
        prefs
            .model
            .as_deref()
            .and_then(plasma_tui_core::parse_model_slug)
            .map(|m| m.id),
        Some("one".to_string())
    );
    let _ = std::fs::remove_dir_all(directory);
    Ok(())
}

#[test]
fn a_config_directory_path_is_resolved_without_touching_the_environment() {
    // The resolver is pure enough to exercise through the public path: absent
    // HOME means no path rather than a panic.
    let home = std::env::var_os("HOME");
    assert!(home.is_some(), "the test environment has a home directory");
    let resolved = config::path().unwrap_or_default();
    assert!(resolved.ends_with("plasma/cli.json"), "{resolved:?}");
}

#[test]
fn the_large_run_thresholds_come_from_cli_json() -> Result<(), String> {
    let defaults = CliConfig::parse("{}")?.workflow.thresholds();
    assert_eq!(
        defaults,
        plasma_tui_core::LargeRunThresholds::default(),
        "an absent block keeps the defaults"
    );
    let config = CliConfig::parse(r#"{"workflow":{"large_run":{"agents":4,"tokens":2000}}}"#)?;
    let thresholds = config.workflow.thresholds();
    assert_eq!(thresholds.agents, 4);
    assert_eq!(thresholds.tokens, 2000);
    let partial = CliConfig::parse(r#"{"workflow":{"large_run":{"agents":0,"tokens":9}}}"#)?;
    assert_eq!(
        partial.workflow.thresholds().agents,
        plasma_tui_core::LARGE_RUN_AGENTS,
        "a zero threshold is ignored"
    );
    assert_eq!(partial.workflow.thresholds().tokens, 9);
    Ok(())
}

#[test]
fn terminal_screen_selects_the_inline_viewport() -> Result<(), Box<dyn std::error::Error>> {
    use plasma_tui_core::ScreenMode;
    let inline = CliConfig::parse(r#"{ "terminal": { "screen": "inline" } }"#)?;
    assert_eq!(inline.terminal.screen, Some(ScreenMode::Inline));
    let fullscreen = CliConfig::parse(r#"{ "terminal": { "screen": "fullscreen" } }"#)?;
    assert_eq!(fullscreen.terminal.screen, Some(ScreenMode::Fullscreen));
    // An unknown value leaves the default rather than failing the file.
    let unknown = CliConfig::parse(r#"{ "terminal": { "screen": "split" } }"#)?;
    assert_eq!(unknown.terminal.screen, None);
    Ok(())
}
