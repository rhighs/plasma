use plasma_tui::config;
use plasma_tui::keys::{Chord, KeyMap};
use plasma_tui::state::{self, Preferences};
use plasma_tui_core::config::KeybindValue;
use plasma_tui_core::{CliConfig, Setting};
use ratatui::crossterm::event::KeyCode;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

type R = Result<(), Box<dyn std::error::Error>>;

fn dir(label: &str) -> Result<PathBuf, std::io::Error> {
    let path =
        std::env::temp_dir().join(format!("plasma-tui-config-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

#[test]
fn a_config_with_unknown_and_retired_keys_loads() -> R {
    let cfg = CliConfig::parse(
        r#"
      model = "server/side"
      [tui.theme]
      name = "brightened"
      [tui.session]
      thinking = "hide"
      markdown = "source"
      sidebar = "auto"
      [tui.terminal]
      screen = "split"
      [tui.keybinds]
      "session.list" = "ctrl+y"
      "session.interrupt" = false
      "session.child.next" = "ctrl+n"
      "which-key.toggle" = "ctrl+k"
      "app.exit" = ["ctrl+d", "<leader>q"]
    "#,
    )?;
    assert_eq!(cfg.session.thinking, Some(false));
    assert_eq!(cfg.terminal.screen, None);
    assert_eq!(
        cfg.keybind("session.interrupt"),
        Some(&KeybindValue::Disabled)
    );
    assert_eq!(
        cfg.keybind("app.exit"),
        Some(&KeybindValue::Chords(vec![
            "ctrl+d".to_string(),
            "<leader>q".to_string()
        ]))
    );
    let map = KeyMap::from_config(&cfg)?;
    assert_eq!(map.sessions, Chord::Ctrl(KeyCode::Char('y')));
    assert_eq!(
        map.reasoning,
        Chord::Sequence(KeyCode::Char('x'), KeyCode::Char('t'))
    );
    Ok(())
}

#[test]
fn subagent_rows_uses_saved_preference_then_config_then_ten() -> R {
    let mut app = plasma_tui_core::AppState::default();
    for (value, limit) in [
        ("0", Some(10)),
        ("-1", Some(10)),
        ("3.5", Some(10)),
        (r#""invalid""#, Some(10)),
        ("16", Some(16)),
        (r#""fit""#, None),
    ] {
        app.configured_subagent_rows =
            CliConfig::parse(&format!("[tui]\nsubagent_rows = {value}\n"))?.subagent_rows;
        assert_eq!(app.subagent_rows(), limit, "{value}");
    }

    let dir = dir("subagent-rows")?;
    let file = dir.join("state.toml");
    for (input, expected, limit) in [("1", "1", Some(1)), ("fit", r#""fit""#, None)] {
        app.settings.subagent_rows = Some(input.parse()?);
        state::save_settings_to(&file, Setting::SubagentRows, &app.settings)?;
        let saved: toml::Value = toml::from_str(&std::fs::read_to_string(&file)?)?;
        assert_eq!(
            saved["preferences"]["settings"]["subagent_rows"].to_string(),
            expected
        );
        app.settings = state::load_preferences_from(&file)?.settings;
        assert_eq!(app.subagent_rows(), limit);
    }
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn two_terminals_keep_each_others_preferences() -> R {
    let dir = dir("two-terminals")?;
    let file = dir.join("state.toml");
    let mut first = state::load_preferences_from(&file)?.settings;
    let mut second = first.clone();
    first.theme = Some("mono".into());
    state::save_settings_to(&file, Setting::Theme, &first)?;
    second.tools = Some("full".into());
    state::save_settings_to(&file, Setting::Tools, &second)?;
    let both = plasma_tui_core::Settings {
        theme: Some("mono".into()),
        tools: Some("full".into()),
        ..Default::default()
    };
    assert_eq!(state::load_preferences_from(&file)?.settings, both);

    first.theme = None;
    state::save_settings_to(&file, Setting::Theme, &first)?;
    assert_eq!(
        state::load_preferences_from(&file)?.settings,
        plasma_tui_core::Settings {
            theme: None,
            ..both
        }
    );
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn motion_uses_saved_preference_then_config_then_on() -> R {
    let mut app = plasma_tui_core::AppState::default();
    for (value, motion) in [
        (r#""off""#, false),
        (r#""on""#, true),
        (r#""slow""#, true),
        ("false", true),
    ] {
        app.configured_motion = CliConfig::parse(&format!("[tui]\nmotion = {value}\n"))?.motion;
        assert_eq!(app.motion(), motion, "{value}");
    }

    let dir = dir("motion")?;
    let file = dir.join("state.toml");
    for saved in [true, false] {
        app.configured_motion = Some(!saved);
        app.settings.motion = Some(saved);
        state::save_settings_to(&file, Setting::Motion, &app.settings)?;
        app.settings = state::load_preferences_from(&file)?.settings;
        assert_eq!(app.motion(), saved);
    }
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn a_missing_or_unreadable_config_yields_defaults() -> R {
    let dir = dir("missing")?;
    let loaded = config::load_from(&dir.join("config.toml"));
    assert_eq!(loaded.config, CliConfig::default());
    assert_eq!(loaded.warning, None);
    let loaded = config::load_from(&dir);
    assert_eq!(loaded.config, CliConfig::default());
    let warning = loaded.warning.unwrap_or_default();
    assert!(warning.contains(&dir.display().to_string()), "{warning}");
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn config_toml_is_never_modified_and_state_writes_are_owner_only() -> R {
    let dir = dir("ownership")?;
    let cli = dir.join("config.toml");
    let original = "[tui.theme]\nname = \"console\"\n";
    std::fs::write(&cli, original)?;
    let before = std::fs::metadata(&cli)?.modified()?;
    assert_eq!(config::load_from(&cli).config, CliConfig::default());

    let state_file = dir.join("state.toml");
    let settings = plasma_tui_core::Settings {
        thinking: Some(false),
        ..plasma_tui_core::Settings::default()
    };
    state::save_settings_to(&state_file, Setting::Thinking, &settings)?;
    assert_eq!(std::fs::read_to_string(&cli)?, original);
    assert_eq!(std::fs::metadata(&cli)?.modified()?, before);
    #[cfg(unix)]
    assert_eq!(
        std::fs::metadata(&state_file)?.permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        state::load_preferences_from(&state_file)?,
        Preferences { settings }
    );
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}
