//! Key bindings, the chord prefix and paste sanitisation.

use plasma_tui::keys::{Action, KeyContext, KeyMap, KeyState, paste_text};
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
fn unsupported_configured_modifiers_cannot_register_a_bare_stop_key()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = KeyContext {
        workflow: plasma_tui::keys::WorkflowInput::Progress,
        ..KeyContext::idle()
    };
    let map = KeyMap::default();
    for modifier in ["alt", "meta", "super", "typo"] {
        for value in [
            format!("\"{modifier}+z\""),
            format!("[\"ctrl+z\", \"{modifier}+z\"]"),
            format!("[\"{modifier}+z\", \"ctrl+z\"]"),
        ] {
            let cfg = plasma_tui_core::CliConfig::parse(&format!(
                "[tui.keybinds]\n\"workflow.stop\" = {value}"
            ))?;
            let error: plasma_tui::keys::KeybindError = KeyMap::from_config(&cfg)
                .err()
                .ok_or("unsupported modifier accepted")?;
            assert_eq!(error.modifier, modifier);
            assert_eq!(error.chord, format!("{modifier}+z"));
            assert!(error.to_string().contains("unsupported key modifier"));
            let mut keys = KeyState::default();
            assert_ne!(
                keys.dispatch(ch('z'), &map, &ctx),
                Some(Action::WorkflowStop)
            );
            assert_eq!(
                keys.dispatch(ch('z'), &map, &drafting()),
                Some(Action::Insert('z'))
            );
        }
    }
    let cfg = plasma_tui_core::CliConfig::parse(
        "[tui.keybinds]\n\"workflow.stop\" = [\"ctrl+z\", \"ctrl+y\"]",
    )?;
    let map = KeyMap::from_config(&cfg)?;
    let mut keys = KeyState::default();
    assert_eq!(
        keys.dispatch(ctrl('z'), &map, &ctx),
        Some(Action::WorkflowStop)
    );
    assert_ne!(
        keys.dispatch(ctrl('y'), &map, &ctx),
        Some(Action::WorkflowStop)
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
fn supported_configured_ctrl_shift_and_sequence_bindings_keep_working()
-> Result<(), Box<dyn std::error::Error>> {
    let ctx = KeyContext {
        workflow: plasma_tui::keys::WorkflowInput::Progress,
        ..KeyContext::idle()
    };
    for (chord, event) in [
        ("ctrl+z", ctrl('z')),
        ("control+z", ctrl('z')),
        (
            "shift+z",
            KeyEvent::new(KeyCode::Char('Z'), KeyModifiers::SHIFT),
        ),
    ] {
        let cfg = plasma_tui_core::CliConfig::parse(&format!(
            "[tui.keybinds]\n\"workflow.stop\" = \"{chord}\""
        ))?;
        let map = KeyMap::from_config(&cfg)?;
        let mut keys = KeyState::default();
        assert_eq!(keys.dispatch(event, &map, &ctx), Some(Action::WorkflowStop));
        assert_ne!(
            keys.dispatch(ch('z'), &map, &ctx),
            Some(Action::WorkflowStop)
        );
    }
    for text in [
        "",
        "[tui.keybinds]\nleader = \"ctrl+y\"\n\"session.toggle.thinking\" = \"<leader>t\"",
    ] {
        let cfg = plasma_tui_core::CliConfig::parse(text)?;
        let map = KeyMap::from_config(&cfg)?;
        let mut keys = KeyState::default();
        let prefix = if text.is_empty() { 'x' } else { 'y' };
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
        (ctrl('w'), Action::OpenWorkflows),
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
fn paste_strips_the_terminator_controls_and_arrows() {
    assert_eq!(
        paste_text("\u{1b}[201~\u{1b}[Ahello\r\nworld\u{1b}[31m!\u{1b}[0m"),
        "hello\nworld!"
    );
    assert_eq!(paste_text("\u{1b}[201~\u{01}"), "");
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
fn a_pending_permission_answers_by_letter_or_number_and_ignores_other_typing() {
    expect(
        &KeyContext {
            permission: true,
            ..drafting()
        },
        &[
            (ch('x'), None),
            (ch('y'), None),
            (key(KeyCode::Enter), None),
            (ch('4'), None),
            (ch('a'), Some(Action::RequestAllowOnce)),
            (ch('s'), Some(Action::RequestAllowAlways)),
            (ch('d'), Some(Action::RequestReject)),
            (ch('1'), Some(Action::RequestAllowOnce)),
            (ch('2'), Some(Action::RequestAllowAlways)),
            (ch('3'), Some(Action::RequestReject)),
            (key(KeyCode::Esc), Some(Action::RequestReject)),
            (ctrl('c'), Some(Action::RequestReject)),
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
fn ctrl_b_backgrounds_the_session_and_rebinds_through_its_id()
-> Result<(), Box<dyn std::error::Error>> {
    let mut keys = KeyState::default();
    let ctx = KeyContext {
        running: true,
        ..KeyContext::idle()
    };
    assert_eq!(
        keys.dispatch(ctrl('b'), &KeyMap::default(), &ctx),
        Some(Action::Background)
    );
    let cfg =
        plasma_tui_core::CliConfig::parse("[tui.keybinds]\n\"session.background\" = \"none\"")?;
    assert_ne!(
        keys.dispatch(ctrl('b'), &KeyMap::from_config(&cfg)?, &ctx),
        Some(Action::Background)
    );
    Ok(())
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
    expect(
        &KeyContext {
            running: true,
            agents: true,
            ..KeyContext::default()
        },
        &[(key(KeyCode::Esc), Some(Action::Back))],
    );
}

#[test]
fn escape_in_a_running_child_goes_back_and_never_interrupts() {
    for draft_empty in [false, true] {
        let ctx = KeyContext {
            running: true,
            child: true,
            draft_empty,
            ..KeyContext::default()
        };
        expect(&ctx, &[(key(KeyCode::Esc), Some(Action::Back))]);
    }
}

#[test]
fn a_rebound_interrupt_still_stops_a_running_child() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = plasma_tui_core::CliConfig::parse("[tui.keybinds]\n\"session.interrupt\" = \"f12\"")?;
    let ctx = KeyContext {
        running: true,
        child: true,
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
fn escape_precedence_runs_popup_then_request_then_overlay() {
    expect(
        &KeyContext {
            popup: true,
            permission: true,
            overlay: true,
            running: true,
            ..KeyContext::default()
        },
        &[(key(KeyCode::Esc), Some(Action::PopupDismiss))],
    );
    expect(
        &KeyContext {
            permission: true,
            overlay: true,
            running: true,
            ..KeyContext::default()
        },
        &[(key(KeyCode::Esc), Some(Action::RequestReject))],
    );
    expect(
        &KeyContext {
            overlay: true,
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
    //! docs/cheatsheet.md against the committed keybind manifest and the ids
    //! this client binds.

    use serde_json::Value;
    use std::collections::{BTreeMap, BTreeSet};
    use std::error::Error;
    use std::path::PathBuf;

    const SETTINGS: &[&str] = &[
        "terminal.kitty_keyboard",
        "terminal.title",
        "session.thinking",
    ];

    fn spans(line: &str) -> Vec<&str> {
        line.split('`').skip(1).step_by(2).collect()
    }

    fn id_like(span: &str) -> bool {
        span.contains('.')
            && span
                .chars()
                .all(|c| c.is_ascii_lowercase() || matches!(c, '.' | '_' | '*' | '-'))
            && ![".json", ".toml", ".md"]
                .iter()
                .any(|ext| span.ends_with(ext))
    }

    #[test]
    fn the_cheatsheet_matches_the_manifest_and_the_bound_ids() -> Result<(), Box<dyn Error>> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let doc: Value = serde_json::from_str(&std::fs::read_to_string(
            root.join("crates/plasma-tui/keybind-manifest.json"),
        )?)?;
        let mut defaults = BTreeMap::new();
        let mut reserved = BTreeSet::new();
        for kb in doc
            .get("keybinds")
            .and_then(Value::as_array)
            .ok_or("no keybinds")?
        {
            let id = kb.get("id").and_then(Value::as_str).ok_or("no id")?;
            let default = kb
                .get("default")
                .and_then(Value::as_str)
                .unwrap_or_default();
            defaults.insert(id.to_string(), default.to_string());
            if kb.get("reserved").and_then(Value::as_bool) == Some(true) {
                reserved.insert(id.to_string());
            }
        }
        let known = |span: &str| match span.strip_suffix('*') {
            Some(prefix) => defaults.keys().any(|id| id.starts_with(prefix)),
            None => defaults.contains_key(span),
        };
        let page = std::fs::read_to_string(root.join("docs/cheatsheet.md"))?;

        let unknown: Vec<&str> = page
            .lines()
            .flat_map(spans)
            .filter(|span| id_like(span) && !SETTINGS.contains(span) && !known(span))
            .collect();
        assert!(unknown.is_empty(), "unknown ids: {unknown:?}");

        let mut documented = BTreeSet::new();
        for line in page.lines().filter(|line| line.starts_with('|')) {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let [_, _, _, id, default, ..] = cells.as_slice() else {
                continue;
            };
            let (Some(id), Some(default)) = (
                id.strip_prefix('`').and_then(|s| s.strip_suffix('`')),
                default.strip_prefix('`').and_then(|s| s.strip_suffix('`')),
            ) else {
                continue;
            };
            let expected = defaults
                .get(id)
                .ok_or_else(|| format!("{id} is not in the manifest"))?;
            assert_eq!(default, expected, "wrong manifest default for {id}");
            documented.insert(id.to_string());
        }
        let bound = plasma_tui::keys::bound_ids();
        let mut bound_set: BTreeSet<String> = bound.iter().map(|s| s.to_string()).collect();
        bound_set.insert("leader".to_string());
        assert_eq!(documented, bound_set, "rebind table and bound ids differ");

        let line = page
            .lines()
            .find(|line| line.contains("**Tombstoned ids.**"))
            .ok_or("no tombstone list")?;
        let tombstoned: BTreeSet<String> = spans(line)
            .into_iter()
            .filter(|span| (known(span) || id_like(span)) && !span.ends_with(".json"))
            .map(str::to_string)
            .collect();
        assert_eq!(tombstoned, reserved);
        assert!(reserved.iter().all(|id| !bound.contains(&id.as_str())));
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
