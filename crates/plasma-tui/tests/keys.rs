//! Key bindings, the chord prefix and paste sanitisation.

use plasma_tui::keys::{Action, Chord, KeyContext, KeyMap, KeyState, paste_text};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::CONTROL)
}

#[test]
fn the_reasoning_toggle_is_ctrl_x_t() {
    let map = KeyMap::default();
    assert_eq!(
        map.reasoning,
        Chord::Sequence(KeyCode::Char('x'), KeyCode::Char('t'))
    );
    let mut state = KeyState::default();
    assert_eq!(state.handle(ctrl(KeyCode::Char('x')), &map), None);
    assert!(state.pending());
    assert_eq!(
        state.handle(key(KeyCode::Char('t')), &map),
        Some(Action::ToggleReasoning)
    );
    assert!(!state.pending());
}

#[test]
fn escape_cancels_a_pending_chord() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    assert_eq!(state.handle(ctrl(KeyCode::Char('x')), &map), None);
    assert_eq!(state.handle(key(KeyCode::Esc), &map), None);
    assert!(!state.pending());
    assert_eq!(
        state.handle(key(KeyCode::Char('t')), &map),
        Some(Action::Insert('t')),
        "a bare t is typing, not the toggle"
    );
    assert_eq!(state.handle(key(KeyCode::Esc), &map), Some(Action::Back));
}

#[test]
fn the_fixed_keys_map_to_their_actions() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    assert_eq!(
        state.handle(ctrl(KeyCode::Char('l')), &map),
        Some(Action::Reemit)
    );
    assert_eq!(
        state.handle(ctrl(KeyCode::Char('a')), &map),
        Some(Action::OpenAgents)
    );
    assert_eq!(
        state.handle(ctrl(KeyCode::Char('o')), &map),
        Some(Action::ToggleExpand)
    );
    assert_eq!(
        state.handle(ctrl(KeyCode::Char('c')), &map),
        Some(Action::Quit)
    );
    assert_eq!(
        state.handle(ctrl(KeyCode::Char('r')), &map),
        Some(Action::RetryRejected)
    );
    assert_eq!(
        state.handle(ctrl(KeyCode::Char('s')), &map),
        Some(Action::OpenSessions)
    );
    assert_eq!(
        state.handle(ctrl(KeyCode::Char('t')), &map),
        Some(Action::OpenModels)
    );
    assert_eq!(
        state.handle(ctrl(KeyCode::Char('p')), &map),
        Some(Action::OpenPalette)
    );
    assert_eq!(
        state.handle(ctrl(KeyCode::Char('w')), &map),
        Some(Action::OpenWorkflows)
    );
    assert_eq!(
        state.handle(key(KeyCode::Enter), &map),
        Some(Action::OpenChild)
    );
    assert_eq!(state.handle(key(KeyCode::Up), &map), Some(Action::Up));
    assert_eq!(state.handle(key(KeyCode::Down), &map), Some(Action::Down));
    assert_eq!(
        state.handle(key(KeyCode::Char('x')), &map),
        Some(Action::Insert('x'))
    );
}

#[test]
fn key_releases_are_ignored() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let mut release = ctrl(KeyCode::Char('l'));
    release.kind = KeyEventKind::Release;
    assert_eq!(state.handle(release, &map), None);
    let mut repeat = key(KeyCode::Enter);
    repeat.kind = KeyEventKind::Repeat;
    assert_eq!(state.handle(repeat, &map), None);
}

#[test]
fn paste_strips_the_terminator_controls_and_arrows() {
    let pasted = "\u{1b}[201~\u{1b}[Ahello\r\nworld\u{1b}[31m!\u{1b}[0m";
    let text = paste_text(pasted);
    assert_eq!(text, "hello\nworld!");
    assert!(!text.contains('\u{1b}'));
    assert!(!text.contains('\r'));
    assert!(!text.contains("[201"));
    assert!(!text.is_empty());
}

#[test]
fn an_empty_paste_is_empty() {
    assert_eq!(paste_text(""), "");
    assert_eq!(paste_text("\u{1b}[201~\u{01}"), "");
}

fn shift(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::SHIFT)
}

#[test]
fn over_slash_commands_enter_submits_and_only_tab_completes() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let context = KeyContext {
        popup: true,
        slash_popup: true,
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Enter), &map, &context),
        Some(Action::Submit),
        "one Enter runs what is typed"
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Tab), &map, &context),
        Some(Action::PopupAccept)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Down), &map, &context),
        Some(Action::PopupNext)
    );
}

#[test]
fn the_popup_owns_enter_and_escape_before_the_draft() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let context = KeyContext {
        popup: true,
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Enter), &map, &context),
        Some(Action::PopupAccept),
        "accepting completion must not submit"
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Esc), &map, &context),
        Some(Action::PopupDismiss)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Char('c')), &map, &context),
        Some(Action::Insert('c'))
    );
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('c')), &map, &context),
        None,
        "ctrl+c never interrupts while a popup owns input"
    );
}

#[test]
fn a_pending_permission_owns_typing_and_leaves_the_draft_alone() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let context = KeyContext {
        permission: true,
        draft_empty: false,
        ..KeyContext::default()
    };
    for code in [
        KeyCode::Char('x'),
        KeyCode::Char('y'),
        KeyCode::Char('n'),
        KeyCode::Enter,
    ] {
        assert_eq!(
            state.dispatch(key(code), &map, &context),
            None,
            "{code:?} is not a permission answer"
        );
    }
    assert_eq!(
        state.dispatch(key(KeyCode::Char('a')), &map, &context),
        Some(Action::RequestAllowOnce)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Char('s')), &map, &context),
        Some(Action::RequestAllowAlways)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Char('d')), &map, &context),
        Some(Action::RequestReject)
    );
    for (digit, action) in [
        ('1', Action::RequestAllowOnce),
        ('2', Action::RequestAllowAlways),
        ('3', Action::RequestReject),
    ] {
        assert_eq!(
            state.dispatch(key(KeyCode::Char(digit)), &map, &context),
            Some(action),
            "{digit} answers by its number"
        );
    }
    assert_eq!(
        state.dispatch(key(KeyCode::Char('4')), &map, &context),
        None
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Esc), &map, &context),
        Some(Action::RequestReject)
    );
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('c')), &map, &context),
        Some(Action::RequestReject),
        "ctrl+c rejects rather than interrupting or quitting"
    );
}

#[test]
fn a_form_owns_typing_and_its_submit_keys() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let context = KeyContext {
        form: true,
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Char('n')), &map, &context),
        Some(Action::Insert('n'))
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Tab), &map, &context),
        Some(Action::FormNext)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::BackTab), &map, &context),
        Some(Action::FormPrevious)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Char(' ')), &map, &context),
        Some(Action::FormToggle)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Char('2')), &map, &context),
        Some(Action::FormChoose(2))
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Char('0')), &map, &context),
        Some(Action::FormChoose(0))
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Up), &map, &context),
        Some(Action::FormOption(-1))
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Down), &map, &context),
        Some(Action::FormOption(1))
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Left), &map, &context),
        Some(Action::FormPrevious)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Right), &map, &context),
        Some(Action::FormNext)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Enter), &map, &context),
        Some(Action::FormSubmit)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Esc), &map, &context),
        Some(Action::FormCancel)
    );
}

#[test]
fn ctrl_b_backgrounds_the_session_and_rebinds_through_its_id()
-> Result<(), Box<dyn std::error::Error>> {
    let mut state = KeyState::default();
    let context = KeyContext {
        running: true,
        ..KeyContext::idle()
    };
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('b')), &KeyMap::default(), &context),
        Some(Action::Background)
    );
    assert!(plasma_tui::keys::bound_ids().contains(&"session.background"));
    let config =
        plasma_tui_core::CliConfig::parse("[tui.keybinds]\n\"session.background\" = \"none\"")?;
    let map = KeyMap::from_config(&config);
    assert_ne!(
        state.dispatch(ctrl(KeyCode::Char('b')), &map, &context),
        Some(Action::Background),
        "an unbound id never fires"
    );
    Ok(())
}

#[test]
fn ctrl_c_interrupts_only_a_running_turn() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let running = KeyContext {
        running: true,
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('c')), &map, &running),
        Some(Action::Interrupt)
    );
    let drafting = KeyContext {
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('c')), &map, &drafting),
        Some(Action::ClearDraft)
    );
    let idle = KeyContext::idle();
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('c')), &map, &idle),
        Some(Action::Quit)
    );
}

#[test]
fn ctrl_a_selects_the_draft_and_otherwise_opens_the_tasks_overlay() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let drafting = KeyContext {
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('a')), &map, &drafting),
        Some(Action::SelectAll)
    );
    let idle = KeyContext::idle();
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('a')), &map, &idle),
        Some(Action::OpenAgents)
    );
    let popup = KeyContext {
        popup: true,
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('a')), &map, &popup),
        Some(Action::SelectAll)
    );
    let shifted = KeyEvent::new(
        KeyCode::Char('a'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    );
    assert_ne!(
        state.dispatch(shifted, &map, &drafting),
        Some(Action::SelectAll),
        "only plain ctrl+a selects"
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Backspace), &map, &drafting),
        Some(Action::DeleteBackward),
        "backspace then erases the selection"
    );
}

#[test]
fn escape_precedence_runs_popup_then_request_then_overlay() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let popup = KeyContext {
        popup: true,
        permission: true,
        overlay: true,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Esc), &map, &popup),
        Some(Action::PopupDismiss)
    );
    let request = KeyContext {
        permission: true,
        overlay: true,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Esc), &map, &request),
        Some(Action::RequestReject)
    );
    let overlay = KeyContext {
        overlay: true,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Esc), &map, &overlay),
        Some(Action::Back)
    );
}

#[test]
fn an_overlay_navigates_and_filters_without_submitting() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let context = KeyContext {
        overlay: true,
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Up), &map, &context),
        Some(Action::Up)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Enter), &map, &context),
        Some(Action::OverlayAccept)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Char('m')), &map, &context),
        Some(Action::Insert('m'))
    );
}

#[test]
fn enter_submits_a_draft_and_shift_enter_adds_a_line() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let drafting = KeyContext {
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Enter), &map, &drafting),
        Some(Action::Submit)
    );
    assert_eq!(
        state.dispatch(shift(KeyCode::Enter), &map, &drafting),
        Some(Action::Newline)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Enter), &map, &KeyContext::idle()),
        Some(Action::OpenChild)
    );
}

#[test]
fn escape_and_ctrl_c_leave_an_empty_shell_draft() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let context = KeyContext {
        shell: true,
        draft_empty: true,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Esc), &map, &context),
        Some(Action::ToggleShell)
    );
    assert_eq!(
        state.dispatch(ctrl(KeyCode::Char('c')), &map, &context),
        Some(Action::ToggleShell)
    );
}

#[test]
fn bang_enters_shell_mode_only_at_an_empty_draft() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    assert_eq!(
        state.dispatch(key(KeyCode::Char('!')), &map, &KeyContext::idle()),
        Some(Action::ToggleShell)
    );
    let drafting = KeyContext {
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Char('!')), &map, &drafting),
        Some(Action::Insert('!'))
    );
}

mod cheatsheet {
    //! docs/cheatsheet.md against the committed keybind manifest and the ids
    //! this client binds: every documented id exists, the rebind table is
    //! complete and quotes the manifest defaults, and the tombstone list is
    //! exactly the manifest's reserved ids.

    use serde_json::Value;
    use std::collections::BTreeSet;
    use std::error::Error;
    use std::path::PathBuf;

    type Test = Result<(), Box<dyn Error>>;

    /// `[tui]` settings the page names in backticks that are not keybinds.
    const SETTINGS: &[&str] = &[
        "terminal.kitty_keyboard",
        "terminal.title",
        "session.thinking",
    ];

    fn workspace() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    struct Manifest {
        defaults: std::collections::BTreeMap<String, String>,
        reserved: BTreeSet<String>,
    }

    fn manifest() -> Result<Manifest, Box<dyn Error>> {
        let text =
            std::fs::read_to_string(workspace().join("crates/plasma-tui/keybind-manifest.json"))?;
        let document: Value = serde_json::from_str(&text)?;
        let keybinds = document
            .get("keybinds")
            .and_then(Value::as_array)
            .ok_or("the manifest has no keybinds")?;
        let mut defaults = std::collections::BTreeMap::new();
        let mut reserved = BTreeSet::new();
        for keybind in keybinds {
            let id = keybind
                .get("id")
                .and_then(Value::as_str)
                .ok_or("a keybind has no id")?;
            let default = keybind
                .get("default")
                .and_then(Value::as_str)
                .unwrap_or_default();
            defaults.insert(id.to_string(), default.to_string());
            if keybind.get("reserved").and_then(Value::as_bool) == Some(true) {
                reserved.insert(id.to_string());
            }
        }
        Ok(Manifest { defaults, reserved })
    }

    fn page() -> Result<String, Box<dyn Error>> {
        Ok(std::fs::read_to_string(
            workspace().join("docs/cheatsheet.md"),
        )?)
    }

    /// Backticked spans of one line.
    fn spans(line: &str) -> Vec<&str> {
        line.split('`').skip(1).step_by(2).collect()
    }

    fn id_like(span: &str) -> bool {
        span.contains('.')
            && span
                .chars()
                .all(|value| value.is_ascii_lowercase() || matches!(value, '.' | '_' | '*' | '-'))
            && !span.ends_with(".json")
            && !span.ends_with(".toml")
            && !span.ends_with(".md")
    }

    fn known(manifest: &Manifest, span: &str) -> bool {
        match span.strip_suffix('*') {
            Some(prefix) => manifest.defaults.keys().any(|id| id.starts_with(prefix)),
            None => manifest.defaults.contains_key(span),
        }
    }

    #[test]
    fn every_documented_keybind_id_exists_in_the_manifest() -> Test {
        let manifest = manifest()?;
        let page = page()?;
        let unknown: Vec<&str> = page
            .lines()
            .flat_map(spans)
            .filter(|span| id_like(span) && !SETTINGS.contains(span))
            .filter(|span| !known(&manifest, span))
            .collect();
        assert!(
            unknown.is_empty(),
            "docs/cheatsheet.md names ids the manifest does not have: {unknown:?}"
        );
        Ok(())
    }

    #[test]
    fn the_rebind_table_lists_every_bound_id_with_its_manifest_default() -> Test {
        let manifest = manifest()?;
        let page = page()?;
        let mut documented = BTreeSet::new();
        for line in page.lines().filter(|line| line.starts_with('|')) {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            // | client default | action | `id` | `manifest default` |
            let [_, _, _, id, default, ..] = cells.as_slice() else {
                continue;
            };
            let (Some(id), Some(default)) = (
                id.strip_prefix('`').and_then(|id| id.strip_suffix('`')),
                default
                    .strip_prefix('`')
                    .and_then(|default| default.strip_suffix('`')),
            ) else {
                continue;
            };
            let expected = manifest
                .defaults
                .get(id)
                .ok_or_else(|| format!("{id} is not in the manifest"))?;
            assert_eq!(
                default, expected,
                "the cheatsheet quotes the wrong manifest default for {id}"
            );
            documented.insert(id.to_string());
        }
        let mut bound: BTreeSet<String> = plasma_tui::keys::bound_ids()
            .into_iter()
            .map(str::to_string)
            .collect();
        bound.insert("leader".to_string());
        for id in &bound {
            assert!(
                manifest.defaults.contains_key(id),
                "the client binds {id}, which the manifest does not define"
            );
        }
        assert_eq!(
            documented, bound,
            "the rebind table and the client's bound ids differ"
        );
        Ok(())
    }

    #[test]
    fn every_reserved_id_is_tombstoned_and_only_those() -> Test {
        let manifest = manifest()?;
        let page = page()?;
        let line = page
            .lines()
            .find(|line| line.contains("**Tombstoned ids.**"))
            .ok_or("the cheatsheet has no tombstone list")?;
        let tombstoned: BTreeSet<String> = spans(line)
            .into_iter()
            .filter(|span| known(&manifest, span) || id_like(span))
            .filter(|span| !span.ends_with(".json"))
            .map(str::to_string)
            .collect();
        assert_eq!(
            tombstoned, manifest.reserved,
            "the tombstone list and the manifest's reserved ids differ"
        );
        let bound = plasma_tui::keys::bound_ids();
        for id in &manifest.reserved {
            assert!(
                !bound.contains(&id.as_str()),
                "{id} is tombstoned but still bound"
            );
        }
        Ok(())
    }
}

#[test]
fn the_manifest_chords_match_the_default_keymap() {
    let labels = KeyMap::default().labels();
    for spec in plasma_tui_core::COMMANDS {
        let (Some(keybind), Some(chord)) = (spec.keybind, spec.chord) else {
            continue;
        };
        assert_eq!(
            labels.get(keybind).map(String::as_str),
            Some(chord),
            "/{} names {keybind}",
            spec.name
        );
    }
    for (keybind, chord, _) in plasma_tui_core::overlay::KEYS {
        if let Some(keybind) = keybind {
            assert_eq!(labels.get(*keybind).map(String::as_str), Some(*chord));
        }
    }
    let map = KeyMap {
        sessions: Chord::None,
        ..KeyMap::default()
    };
    assert_eq!(
        map.labels().get("session.list").map(String::as_str),
        Some("")
    );
}

#[test]
fn no_default_chord_is_a_key_a_legacy_terminal_sends_as_enter() {
    let map = KeyMap::default();
    // Without the Kitty protocol ctrl+m arrives as enter and shift+enter as a
    // bare enter, so neither may carry a default.
    for (id, label) in map.labels() {
        assert!(
            !matches!(label.as_str(), "ctrl+m" | "ctrl+enter" | "shift+enter"),
            "{id} defaults to {label}"
        );
    }
    let mut state = KeyState::default();
    let typing = KeyContext {
        draft_empty: false,
        ..KeyContext::default()
    };
    assert_eq!(
        state.dispatch(key(KeyCode::Enter), &map, &typing),
        Some(Action::Submit)
    );
    assert_eq!(
        state.dispatch(key(KeyCode::Enter), &map, &KeyContext::idle()),
        Some(Action::OpenChild),
        "a bare enter never opens the models overlay"
    );
}

#[test]
fn inspect_keys_cycle_tabs_and_close() {
    let map = KeyMap::default();
    let mut state = KeyState::default();
    let context = KeyContext {
        overlay: true,
        sideways: true,
        ..KeyContext::default()
    };
    for code in [KeyCode::Left, KeyCode::BackTab] {
        assert_eq!(
            state.dispatch(key(code), &map, &context),
            Some(Action::Sideways(-1))
        );
    }
    for code in [KeyCode::Right, KeyCode::Tab] {
        assert_eq!(
            state.dispatch(key(code), &map, &context),
            Some(Action::Sideways(1))
        );
    }
    assert_eq!(
        state.dispatch(key(KeyCode::Esc), &map, &context),
        Some(Action::Back)
    );
}
