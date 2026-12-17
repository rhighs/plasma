use plasma_tui::keys::{Action, KeyContext, KeyMap, KeyState, KeybindError};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn ch(c: char) -> KeyEvent {
    key(KeyCode::Char(c))
}

fn expect(ctx: &KeyContext, cases: &[(KeyEvent, Option<Action>)]) {
    let map = KeyMap::default();
    let mut keys = KeyState::default();
    for (ev, action) in cases {
        assert_eq!(keys.dispatch(*ev, &map, ctx), *action, "{ev:?} in {ctx:?}");
    }
}

fn drafting() -> KeyContext {
    KeyContext {
        draft_empty: false,
        ..KeyContext::default()
    }
}

#[test]
fn ctrl_x_t_toggles_reasoning_and_escape_cancels_the_chord() {
    let map = KeyMap::default();
    let mut keys = KeyState::default();
    assert_eq!(keys.handle(ctrl('x'), &map), None);
    assert!(keys.pending());
    assert_eq!(keys.handle(ch('t'), &map), Some(Action::ToggleReasoning));
    assert!(!keys.pending());

    assert_eq!(keys.handle(ctrl('x'), &map), None);
    assert_eq!(keys.handle(key(KeyCode::Esc), &map), None);
    assert!(!keys.pending());
    assert_eq!(keys.handle(ch('t'), &map), Some(Action::Insert('t')));
}

#[test]
fn a_configured_ctrl_thinking_binding_fires_once_and_keeps_the_next_character()
-> Result<(), Box<dyn std::error::Error>> {
    let cfg = plasma_tui_core::CliConfig::parse(
        "[tui.keybinds]\n\"session.toggle.thinking\" = \"ctrl+y\"",
    )?;
    let map = KeyMap::from_config(&cfg)?;
    let mut keys = KeyState::default();
    for _ in 0..2 {
        assert_eq!(
            keys.dispatch(ctrl('y'), &map, &drafting()),
            Some(Action::ToggleReasoning)
        );
        assert!(!keys.pending());
        assert_eq!(
            keys.dispatch(ch('z'), &map, &drafting()),
            Some(Action::Insert('z'))
        );
    }
    Ok(())
}

#[test]
fn unsupported_configured_modifiers_cannot_register_a_bare_key()
-> Result<(), Box<dyn std::error::Error>> {
    let map = KeyMap::default();
    for modifier in ["alt", "meta", "super", "typo"] {
        for value in [
            format!("\"{modifier}+z\""),
            format!("[\"ctrl+z\", \"{modifier}+z\"]"),
            format!("[\"{modifier}+z\", \"ctrl+z\"]"),
        ] {
            let cfg = plasma_tui_core::CliConfig::parse(&format!(
                "[tui.keybinds]\n\"session.toggle.thinking\" = {value}"
            ))?;
            let error = KeyMap::from_config(&cfg)
                .err()
                .ok_or("unsupported modifier accepted")?;
            assert_eq!(
                error,
                KeybindError::UnsupportedModifier {
                    chord: format!("{modifier}+z"),
                    modifier: modifier.to_string(),
                }
            );
            assert!(error.to_string().contains("unsupported key modifier"));
            let mut keys = KeyState::default();
            assert_eq!(
                keys.dispatch(ch('z'), &map, &drafting()),
                Some(Action::Insert('z'))
            );
        }
    }
    let cfg = plasma_tui_core::CliConfig::parse(
        "[tui.keybinds]\n\"session.toggle.thinking\" = [\"ctrl+z\", \"ctrl+y\"]",
    )?;
    let map = KeyMap::from_config(&cfg)?;
    let mut keys = KeyState::default();
    assert_eq!(
        keys.dispatch(ctrl('z'), &map, &KeyContext::idle()),
        Some(Action::ToggleReasoning)
    );
    assert_ne!(
        keys.dispatch(ctrl('y'), &map, &KeyContext::idle()),
        Some(Action::ToggleReasoning)
    );
    for binding in ["leader", "session.toggle.thinking"] {
        let cfg = plasma_tui_core::CliConfig::parse(&format!(
            "[tui.keybinds]\n\"{binding}\" = \"alt+z\""
        ))?;
        assert!(KeyMap::from_config(&cfg).is_err());
    }
    Ok(())
}

#[test]
fn alt_bindings_in_tables_report_the_same_error_as_strings()
-> Result<(), Box<dyn std::error::Error>> {
    for value in [
        r#"{ key = "y", alt = true }"#,
        r#"{ key = { name = "y", alt = true } }"#,
    ] {
        let cfg =
            plasma_tui_core::CliConfig::parse(&format!("[tui.keybinds]\n\"help.show\" = {value}"))?;
        let error = KeyMap::from_config(&cfg)
            .err()
            .ok_or("unsupported Alt modifier was accepted")?;
        assert_eq!(
            error,
            KeybindError::UnsupportedModifier {
                chord: "alt+y".into(),
                modifier: "alt".into(),
            }
        );
    }
    Ok(())
}

#[test]
fn unknown_keys_and_modified_leader_keys_report_config_errors()
-> Result<(), Box<dyn std::error::Error>> {
    let cases = [
        (
            r#""ctrl+notakey""#,
            KeybindError::UnknownKey("ctrl+notakey".into()),
        ),
        (r#""bogus""#, KeybindError::UnknownKey("bogus".into())),
        (
            r#""<leader>bogus""#,
            KeybindError::UnknownKey("bogus".into()),
        ),
        (
            r#""<leader>ctrl+x""#,
            KeybindError::ModifiedLeaderKey("<leader>ctrl+x".into()),
        ),
        (
            r#""<leader>""#,
            KeybindError::ModifiedLeaderKey("<leader>".into()),
        ),
        (
            r#"{ key = "y", cmd = true }"#,
            KeybindError::UnsupportedModifier {
                chord: "cmd+y".into(),
                modifier: "cmd".into(),
            },
        ),
        (
            r#"{ key = { name = "y", cmd = true } }"#,
            KeybindError::UnsupportedModifier {
                chord: "cmd+y".into(),
                modifier: "cmd".into(),
            },
        ),
    ];
    for (value, expected) in cases {
        let cfg =
            plasma_tui_core::CliConfig::parse(&format!("[tui.keybinds]\n\"help.show\" = {value}"))?;
        assert_eq!(KeyMap::from_config(&cfg).err(), Some(expected), "{value}");
    }
    for value in [r#""none""#, "false", r#"{ key = "y", cmd = false }"#] {
        let cfg =
            plasma_tui_core::CliConfig::parse(&format!("[tui.keybinds]\n\"help.show\" = {value}"))?;
        KeyMap::from_config(&cfg)?;
    }
    Ok(())
}

#[test]
fn space_leader_reports_a_config_error_for_default_and_explicit_sequences()
-> Result<(), Box<dyn std::error::Error>> {
    for binding in ["", r#""session.toggle.thinking" = "<leader>t""#] {
        let cfg = plasma_tui_core::CliConfig::parse(&format!(
            "[tui.keybinds]\nleader = \"space\"\n{binding}"
        ))?;
        let error = KeyMap::from_config(&cfg).unwrap_err();
        assert_eq!(
            error.to_string(),
            r#"leader must be a ctrl+key chord, got "space""#
        );
    }
    Ok(())
}

#[test]
fn supported_configured_ctrl_shift_and_sequence_bindings_keep_working()
-> Result<(), Box<dyn std::error::Error>> {
    for (chord, event) in [
        ("ctrl+z", ctrl('z')),
        ("control+z", ctrl('z')),
        (
            "shift+z",
            KeyEvent::new(KeyCode::Char('Z'), KeyModifiers::SHIFT),
        ),
    ] {
        let cfg = plasma_tui_core::CliConfig::parse(&format!(
            "[tui.keybinds]\n\"session.toggle.thinking\" = \"{chord}\""
        ))?;
        let map = KeyMap::from_config(&cfg)?;
        let mut keys = KeyState::default();
        assert_eq!(
            keys.dispatch(event, &map, &KeyContext::idle()),
            Some(Action::ToggleReasoning)
        );
        assert_ne!(
            keys.dispatch(ch('z'), &map, &KeyContext::idle()),
            Some(Action::ToggleReasoning)
        );
    }
    for text in [
        "",
        "[tui.keybinds]\nleader = \"ctrl+y\"",
        "[tui.keybinds]\nleader = \"ctrl+y\"\n\"session.toggle.thinking\" = \"<leader>t\"",
    ] {
        let cfg = plasma_tui_core::CliConfig::parse(text)?;
        let map = KeyMap::from_config(&cfg)?;
        let mut keys = KeyState::default();
        let prefix = if text.is_empty() { 'x' } else { 'y' };
        if prefix != 'x' {
            assert_eq!(keys.dispatch(ctrl('x'), &map, &drafting()), None);
            assert_eq!(
                keys.dispatch(ch('t'), &map, &drafting()),
                Some(Action::Insert('t'))
            );
        }
        assert_eq!(keys.dispatch(ctrl(prefix), &map, &drafting()), None);
        assert!(keys.pending());
        assert_eq!(
            keys.dispatch(ch('t'), &map, &drafting()),
            Some(Action::ToggleReasoning)
        );
        assert!(!keys.pending());
        assert_eq!(
            keys.dispatch(ch('z'), &map, &drafting()),
            Some(Action::Insert('z'))
        );
    }
    Ok(())
}

#[test]
fn the_fixed_keys_map_to_their_actions_and_releases_are_ignored() {
    let map = KeyMap::default();
    let mut keys = KeyState::default();
    for (ev, action) in [
        (ctrl('l'), Action::Reemit),
        (ctrl('o'), Action::ToggleExpand),
        (ctrl('r'), Action::RetryRejected),
        (ctrl('s'), Action::OpenSessions),
        (ctrl('t'), Action::OpenModels),
        (ctrl('p'), Action::OpenPalette),
        (key(KeyCode::Up), Action::Up),
        (ch('x'), Action::Insert('x')),
    ] {
        assert_eq!(keys.handle(ev, &map), Some(action));
    }
    let mut release = ctrl('l');
    release.kind = KeyEventKind::Release;
    assert_eq!(keys.handle(release, &map), None);
    let mut repeat = key(KeyCode::Enter);
    repeat.kind = KeyEventKind::Repeat;
    assert_eq!(keys.handle(repeat, &map), None);
}

#[test]
fn a_popup_owns_enter_and_escape_and_slash_commands_submit_on_enter() {
    expect(
        &KeyContext {
            popup: true,
            running: true,
            ..drafting()
        },
        &[
            (key(KeyCode::Enter), Some(Action::PopupAccept)),
            (key(KeyCode::Esc), Some(Action::PopupDismiss)),
            (ch('c'), Some(Action::Insert('c'))),
            (ctrl('c'), Some(Action::ClearDraft)),
            (ctrl('a'), Some(Action::SelectAll)),
        ],
    );
    expect(
        &KeyContext {
            popup: true,
            slash_popup: true,
            ..drafting()
        },
        &[
            (key(KeyCode::Enter), Some(Action::Submit)),
            (key(KeyCode::Tab), Some(Action::PopupAccept)),
            (key(KeyCode::Down), Some(Action::PopupNext)),
        ],
    );
}

#[test]
fn a_form_owns_typing_and_its_navigation_keys() {
    expect(
        &KeyContext {
            form: true,
            ..drafting()
        },
        &[
            (ch('n'), Some(Action::Insert('n'))),
            (key(KeyCode::Tab), Some(Action::FormNext)),
            (key(KeyCode::BackTab), Some(Action::FormPrevious)),
            (ch(' '), Some(Action::FormToggle)),
            (ch('2'), Some(Action::FormChoose(2))),
            (key(KeyCode::Up), Some(Action::FormOption(-1))),
            (key(KeyCode::Right), Some(Action::FormNext)),
            (key(KeyCode::Enter), Some(Action::FormSubmit)),
            (key(KeyCode::Esc), Some(Action::FormCancel)),
        ],
    );
}

#[test]
fn ctrl_c_clears_without_interrupting_or_quitting() {
    for running in [false, true] {
        for draft_empty in [false, true] {
            for shell in [false, true] {
                expect(
                    &KeyContext {
                        running,
                        draft_empty,
                        shell,
                        ..KeyContext::default()
                    },
                    &[
                        (ctrl('c'), Some(Action::ClearDraft)),
                        (ctrl('c'), Some(Action::ClearDraft)),
                    ],
                );
            }
        }
    }
}

#[test]
fn escape_interrupts_only_a_running_turn() {
    for draft_empty in [false, true] {
        for shell in [false, true] {
            expect(
                &KeyContext {
                    running: true,
                    draft_empty,
                    shell,
                    ..KeyContext::default()
                },
                &[
                    (key(KeyCode::Esc), Some(Action::Interrupt)),
                    (key(KeyCode::Esc), Some(Action::Interrupt)),
                ],
            );
        }
    }
    expect(&drafting(), &[(key(KeyCode::Esc), Some(Action::Back))]);
    expect(
        &KeyContext::idle(),
        &[(key(KeyCode::Esc), Some(Action::Back))],
    );
}

#[test]
fn escape_leaves_a_focused_agent_panel_instead_of_interrupting_the_run() {
    for draft_empty in [false, true] {
        expect(
            &KeyContext {
                running: true,
                agents: true,
                draft_empty,
                ..KeyContext::default()
            },
            &[(key(KeyCode::Esc), Some(Action::Back))],
        );
    }
}

#[test]
fn a_rebound_interrupt_still_stops_a_running_session() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = plasma_tui_core::CliConfig::parse("[tui.keybinds]\n\"session.interrupt\" = \"f12\"")?;
    let ctx = KeyContext {
        running: true,
        ..drafting()
    };
    let mut keys = KeyState::default();
    assert_eq!(
        keys.dispatch(key(KeyCode::F(12)), &KeyMap::from_config(&cfg)?, &ctx),
        Some(Action::Interrupt)
    );
    Ok(())
}

#[test]
fn interrupt_can_be_rebound_or_disabled() -> Result<(), Box<dyn std::error::Error>> {
    let ctx = KeyContext {
        running: true,
        ..drafting()
    };
    for (chord, ev) in [("ctrl+i", ctrl('i')), ("f12", key(KeyCode::F(12)))] {
        let cfg = plasma_tui_core::CliConfig::parse(&format!(
            "[tui.keybinds]\n\"session.interrupt\" = \"{chord}\""
        ))?;
        let map = KeyMap::from_config(&cfg)?;
        let mut keys = KeyState::default();
        assert_eq!(keys.dispatch(ev, &map, &ctx), Some(Action::Interrupt));
        assert_eq!(
            keys.dispatch(key(KeyCode::Esc), &map, &ctx),
            Some(Action::Back)
        );
        assert_eq!(
            keys.dispatch(ctrl('c'), &map, &ctx),
            Some(Action::ClearDraft)
        );
    }
    let cfg =
        plasma_tui_core::CliConfig::parse("[tui.keybinds]\n\"session.interrupt\" = \"none\"")?;
    let mut keys = KeyState::default();
    assert_eq!(
        keys.dispatch(key(KeyCode::Esc), &KeyMap::from_config(&cfg)?, &ctx),
        Some(Action::Back)
    );
    Ok(())
}

#[test]
fn ctrl_a_depends_on_the_draft() {
    expect(
        &drafting(),
        &[
            (ctrl('a'), Some(Action::SelectAll)),
            (
                KeyEvent::new(
                    KeyCode::Char('a'),
                    KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                ),
                Some(Action::OpenAgents),
            ),
            (key(KeyCode::Backspace), Some(Action::DeleteBackward)),
        ],
    );
    expect(
        &KeyContext::idle(),
        &[(ctrl('a'), Some(Action::OpenAgents))],
    );
}

#[test]
fn escape_precedence_runs_popup_agents_form_overlay_home_then_interrupt() {
    expect(
        &KeyContext {
            popup: true,
            agents: true,
            form: true,
            overlay: true,
            home_selected: true,
            running: true,
            ..KeyContext::default()
        },
        &[(key(KeyCode::Esc), Some(Action::PopupDismiss))],
    );
    expect(
        &KeyContext {
            agents: true,
            form: true,
            overlay: true,
            home_selected: true,
            running: true,
            ..drafting()
        },
        &[(key(KeyCode::Esc), Some(Action::Back))],
    );
    expect(
        &KeyContext {
            form: true,
            overlay: true,
            home_selected: true,
            running: true,
            ..KeyContext::default()
        },
        &[(key(KeyCode::Esc), Some(Action::FormCancel))],
    );
    expect(
        &KeyContext {
            overlay: true,
            home_selected: true,
            running: true,
            ..drafting()
        },
        &[
            (key(KeyCode::Up), Some(Action::Up)),
            (key(KeyCode::Enter), Some(Action::OverlayAccept)),
            (ch('m'), Some(Action::Insert('m'))),
            (key(KeyCode::Esc), Some(Action::Back)),
        ],
    );
    expect(
        &KeyContext {
            home_selected: true,
            running: true,
            ..KeyContext::default()
        },
        &[(key(KeyCode::Esc), Some(Action::HomeClear))],
    );
    expect(
        &KeyContext {
            running: true,
            ..drafting()
        },
        &[(key(KeyCode::Esc), Some(Action::Interrupt))],
    );
    expect(
        &KeyContext {
            overlay: true,
            sideways: true,
            ..KeyContext::default()
        },
        &[
            (key(KeyCode::Left), Some(Action::Sideways(-1))),
            (key(KeyCode::BackTab), Some(Action::Sideways(-1))),
            (key(KeyCode::Tab), Some(Action::Sideways(1))),
            (key(KeyCode::Esc), Some(Action::Back)),
        ],
    );
}

#[test]
fn focused_agents_with_a_non_empty_draft_handles_enter_esc_stop_and_typing() {
    let shift_x = KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT);
    expect(
        &KeyContext {
            agents: true,
            running: true,
            ..drafting()
        },
        &[
            (key(KeyCode::Esc), Some(Action::Back)),
            (key(KeyCode::Enter), Some(Action::OpenChild)),
            (key(KeyCode::Up), Some(Action::Up)),
            (key(KeyCode::Down), Some(Action::Down)),
            (ch('x'), Some(Action::StopAgent)),
            (shift_x, Some(Action::StopAgents)),
            (ch('a'), Some(Action::Insert('a'))),
            (ch('!'), Some(Action::Insert('!'))),
        ],
    );
}

#[test]
fn enter_submits_shift_enter_adds_a_line_and_no_default_is_a_legacy_enter() {
    for (id, label) in KeyMap::default().labels() {
        assert!(
            !matches!(label.as_str(), "ctrl+m" | "ctrl+enter" | "shift+enter"),
            "{id} defaults to {label}"
        );
    }
    expect(
        &drafting(),
        &[
            (key(KeyCode::Enter), Some(Action::Submit)),
            (
                KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT),
                Some(Action::Newline),
            ),
            (ch('!'), Some(Action::Insert('!'))),
        ],
    );
    expect(
        &KeyContext::idle(),
        &[
            (key(KeyCode::Enter), Some(Action::OpenChild)),
            (ch('!'), Some(Action::ToggleShell)),
        ],
    );
    expect(
        &KeyContext {
            shell: true,
            draft_empty: true,
            ..KeyContext::default()
        },
        &[
            (key(KeyCode::Esc), Some(Action::ToggleShell)),
            (ctrl('c'), Some(Action::ClearDraft)),
        ],
    );
}

#[test]
fn the_manifest_chords_match_the_default_keymap() {
    let labels = KeyMap::default().labels();
    for spec in plasma_tui_core::COMMANDS {
        let (Some(keybind), Some(chord)) = (spec.keybind, spec.chord) else {
            continue;
        };
        assert_eq!(labels.get(keybind).map(String::as_str), Some(chord));
    }
    for (keybind, chord, _) in plasma_tui_core::overlay::KEYS {
        if let Some(keybind) = keybind {
            assert_eq!(labels.get(*keybind).map(String::as_str), Some(*chord));
        }
    }
}

mod cheatsheet {

    use std::collections::BTreeSet;
    use std::error::Error;
    use std::path::PathBuf;

    #[test]
    fn the_cheatsheet_matches_the_bound_ids() -> Result<(), Box<dyn Error>> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let page = std::fs::read_to_string(root.join("docs/cheatsheet.md"))?;
        let mut documented = BTreeSet::new();
        for line in page.lines().filter(|line| line.starts_with('|')) {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let [_, _, _, id, ..] = cells.as_slice() else {
                continue;
            };
            if let Some(id) = id.strip_prefix('`').and_then(|s| s.strip_suffix('`')) {
                documented.insert(id.to_string());
            }
        }
        let mut bound_set: BTreeSet<String> = plasma_tui::keys::KeyMap::default()
            .labels()
            .into_keys()
            .collect();
        bound_set.insert("leader".to_string());
        assert_eq!(documented, bound_set, "rebind table and bound ids differ");
        Ok(())
    }
}

#[test]
fn x_and_shift_x_stop_agents_only_while_a_panel_row_is_selected() {
    let shift_x = KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT);
    expect(
        &KeyContext {
            agents: true,
            ..KeyContext::idle()
        },
        &[
            (ch('x'), Some(Action::StopAgent)),
            (shift_x, Some(Action::StopAgents)),
            (ch('y'), Some(Action::Insert('y'))),
        ],
    );
    expect(
        &KeyContext::idle(),
        &[
            (ch('x'), Some(Action::Insert('x'))),
            (shift_x, Some(Action::Insert('X'))),
        ],
    );
}

#[test]
fn a_stop_question_takes_the_next_key_and_only_y_confirms() {
    expect(
        &KeyContext {
            agents: true,
            stop_ask: true,
            ..KeyContext::idle()
        },
        &[
            (ch('y'), Some(Action::StopAnswer(true))),
            (ch('n'), Some(Action::StopAnswer(false))),
            (ch('x'), Some(Action::StopAnswer(false))),
            (key(KeyCode::Esc), Some(Action::StopAnswer(false))),
            (key(KeyCode::Enter), Some(Action::StopAnswer(false))),
            (ctrl('c'), Some(Action::StopAnswer(false))),
        ],
    );
}

#[test]
fn shifted_navigation_uses_selection_actions() {
    expect(
        &drafting(),
        &[
            (
                KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT),
                Some(Action::SelectUp),
            ),
            (
                KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT),
                Some(Action::SelectDown),
            ),
            (
                KeyEvent::new(KeyCode::Home, KeyModifiers::SHIFT),
                Some(Action::SelectHome),
            ),
            (
                KeyEvent::new(KeyCode::End, KeyModifiers::SHIFT),
                Some(Action::SelectEnd),
            ),
        ],
    );
}

#[test]
fn shift_question_and_bang_require_empty_draft_and_leader_and_plain_bindings_dispatch()
-> Result<(), Box<dyn std::error::Error>> {
    let shift_q = KeyEvent::new(KeyCode::Char('?'), KeyModifiers::SHIFT);
    let shift_bang = KeyEvent::new(KeyCode::Char('!'), KeyModifiers::SHIFT);
    expect(
        &KeyContext::idle(),
        &[
            (shift_q, Some(Action::OpenHelp)),
            (shift_bang, Some(Action::ToggleShell)),
        ],
    );
    expect(
        &drafting(),
        &[
            (shift_q, Some(Action::Insert('?'))),
            (shift_bang, Some(Action::Insert('!'))),
        ],
    );

    let cfg = plasma_tui_core::CliConfig::parse(
        r#"
[tui.keybinds]
leader = "ctrl+x"
"session.list" = "<leader>s"
"model.list" = "<leader>m"
"command.palette.show" = "<leader>p"
"help.show" = "<leader>h"
"transcript.expand" = "f2"
"session.retry" = "f3"
"#,
    )?;
    let map = KeyMap::from_config(&cfg)?;
    let ctx = KeyContext::idle();
    let mut keys = KeyState::default();
    for (suffix, want) in [
        ('s', Action::OpenSessions),
        ('m', Action::OpenModels),
        ('p', Action::OpenPalette),
        ('h', Action::OpenHelp),
    ] {
        assert_eq!(keys.dispatch(ctrl('x'), &map, &ctx), None);
        assert_eq!(keys.dispatch(ch(suffix), &map, &ctx), Some(want));
    }
    assert_eq!(
        keys.dispatch(key(KeyCode::F(2)), &map, &ctx),
        Some(Action::ToggleExpand)
    );
    assert_eq!(
        keys.dispatch(key(KeyCode::F(3)), &map, &ctx),
        Some(Action::RetryRejected)
    );
    Ok(())
}

#[test]
fn altgr_ctrl_alt_characters_are_not_hijacked_by_ctrl_shortcuts_or_leader() {
    let map = KeyMap::default();
    let altgr =
        |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL | KeyModifiers::ALT);
    for ctx in [KeyContext::idle(), drafting()] {
        let mut keys = KeyState::default();
        assert_eq!(
            keys.dispatch(altgr('c'), &map, &ctx),
            Some(Action::Insert('c'))
        );
        assert_eq!(
            keys.dispatch(altgr('x'), &map, &ctx),
            Some(Action::Insert('x'))
        );
        assert!(!keys.pending(), "AltGr+x must not start leader sequence");
        assert_eq!(
            keys.dispatch(altgr('j'), &map, &ctx),
            Some(Action::Insert('j'))
        );
        assert_eq!(
            keys.dispatch(altgr('@'), &map, &ctx),
            Some(Action::Insert('@'))
        );
    }
    let overlay = KeyContext {
        overlay: true,
        ..KeyContext::idle()
    };
    assert_eq!(
        KeyState::default().dispatch(altgr('c'), &map, &overlay),
        Some(Action::Insert('c'))
    );
}

#[test]
fn escape_in_running_child_steps_back_without_interrupting() {
    let map = KeyMap::default();
    let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

    let running_root = KeyContext {
        running: true,
        ..KeyContext::idle()
    };
    assert_eq!(
        KeyState::default().dispatch(esc, &map, &running_root),
        Some(Action::Interrupt)
    );

    let running_child = KeyContext {
        running: true,
        in_child: true,
        ..KeyContext::idle()
    };
    assert_eq!(
        KeyState::default().dispatch(esc, &map, &running_child),
        Some(Action::Back)
    );

    let running_child_shell = KeyContext {
        running: true,
        in_child: true,
        shell: true,
        draft_empty: true,
        ..KeyContext::idle()
    };
    assert_eq!(
        KeyState::default().dispatch(esc, &map, &running_child_shell),
        Some(Action::ToggleShell)
    );
}
