mod common;

use common as fixture;
use plasma_tui::composer::{self, POPUP_ROWS, PopupKind};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::{AppState, Effect, Mode, ModeState, Msg, update};
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks)
}

fn ready() -> AppState {
    fixture::ready()
}

fn line_text(line: &ratatui::text::Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn files_found(query: &str, paths: &[&str]) -> Result<Msg, serde_json::Error> {
    Ok(Msg::FilesFound {
        query: query.to_string(),
        directory: "/work/proj".to_string(),
        entries: paths
            .iter()
            .map(|path| serde_json::from_value(serde_json::json!({ "path": path, "type": "file" })))
            .collect::<Result<_, _>>()?,
    })
}

#[test]
fn an_unfocused_prompt_keeps_the_draft_without_an_editor_cursor() {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            let mut state = ready();
            for draft in ["", "draft text"] {
                state.composer.set_draft(draft);
                for cursor in [0, draft.chars().count()] {
                    state.composer.editor_mut().set_cursor(cursor);
                    let focused = composer::prompt_lines_focused(&state, 60, theme, true, true);
                    let unfocused = composer::prompt_lines_focused(&state, 60, theme, false, true);
                    let text = unfocused
                        .iter()
                        .map(line_text)
                        .collect::<Vec<_>>()
                        .join("\n");
                    assert!(text.contains(draft));
                    assert!(!text.contains(theme.cursor()));
                    assert!(!unfocused.iter().flat_map(|line| &line.spans).any(|span| {
                        span.style
                            .add_modifier
                            .contains(ratatui::style::Modifier::REVERSED)
                    }));
                    assert_ne!(focused, unfocused);
                    assert_eq!(state.composer.draft(), draft);
                    assert_eq!(state.composer.editor().cursor(), cursor);
                }
            }
        }
    }
}

#[test]
fn a_slash_popup_completes_known_commands_without_submitting() -> Test {
    let mut state = fixture::ready();
    state.composer.set_draft("/fork");
    assert!(!values(&state).contains(&"fork".to_string()));

    let mut state = ready();
    update(
        &mut state,
        Msg::CommandsLoaded(vec![fixture::command("compact")]),
    );
    state.composer.set_draft("/compa");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    assert_eq!(popup.kind, PopupKind::Slash);
    assert!(composer::accept(&mut state, &popup));
    assert_eq!(state.composer.draft(), "/compact");
    assert_eq!(
        state.composer.pending().count(),
        0,
        "completion never submits"
    );

    for text in ["/nope", "/tmp", "/usr/local/bin/plasma", "/help/file"] {
        state.composer.set_draft(text);
        assert!(composer::popup(&state, 0).is_none(), "{text}");
        assert_eq!(state.composer.draft(), text);
    }
    Ok(())
}

#[test]
fn accepting_a_slash_completion_replaces_the_whole_token() -> Test {
    let mut state = ready();
    for (draft, cursor, expected) in [
        ("/help", 4, "/help"),
        ("/he now", 3, "/help now"),
        ("α /helpp now", 6, "α /help now"),
    ] {
        state.composer.set_draft(draft);
        state.composer.editor_mut().set_cursor(cursor);
        let popup = composer::popup(&state, 0).ok_or("slash completion")?;
        assert_eq!(popup.selected_item().ok_or("selected")?.value, "help");
        assert!(composer::accept(&mut state, &popup));
        assert_eq!(state.composer.draft(), expected);
    }
    Ok(())
}

#[test]
fn slash_completion_lists_each_command_once() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::CommandsLoaded(
            ["deploy", "review", "connect"]
                .into_iter()
                .map(fixture::command)
                .collect(),
        ),
    );
    state.composer.set_draft("/");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    let mut listed: Vec<&str> = popup.items.iter().map(|i| i.value.as_str()).collect();
    listed.sort_unstable();
    let mut expected: Vec<&str> = plasma_tui_core::commands::discoverable()
        .map(|spec| spec.name)
        .collect();
    expected.push("deploy");
    expected.sort_unstable();
    assert_eq!(listed, expected);
    Ok(())
}

#[test]
fn every_manifest_command_completes() -> Test {
    let state = ready();
    for spec in plasma_tui_core::COMMANDS {
        let name = spec.name;
        let mut state = state.clone();
        state.composer.set_draft(format!("/{name}"));
        let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
        let item = popup.selected_item().ok_or("an item is selected")?;
        assert_eq!(item.value, name, "an exact name ranks first");
    }
    Ok(())
}

#[test]
fn slash_completion_matches_fuzzily_and_ranks_the_best_alignment_first() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::CommandsLoaded(vec![
            fixture::command("review"),
            fixture::command("compact"),
            fixture::command("session-compact"),
        ]),
    );
    state.composer.set_draft("/cmpct");
    let popup = composer::popup(&state, 0).ok_or("a fuzzy slash popup opens")?;
    let labels: Vec<&str> = popup.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["/compact", "/session-compact"]);
    Ok(())
}

#[test]
fn a_skill_completion_shows_its_argument_hint() -> Test {
    let mut state = ready();
    let ship: plasma_protocol::CommandInfo = serde_json::from_value(serde_json::json!({
        "name": "ship", "description": "Ship it", "args": "[version]"
    }))?;
    update(&mut state, Msg::CommandsLoaded(vec![ship]));
    state.composer.set_draft("/shi");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    let item = popup.selected_item().ok_or("an item is selected")?;
    assert_eq!(item.detail.as_deref(), Some("[version] · Ship it"));
    Ok(())
}

#[test]
fn a_plugin_skill_and_its_bare_name_both_complete_with_their_hint() -> Test {
    let mut state = ready();
    let commands: Vec<plasma_protocol::CommandInfo> = serde_json::from_value(serde_json::json!([
        { "name": "toolkit:brainstorm", "description": "Explore", "args": "[idea]" },
        { "name": "brainstorm", "description": "Explore", "args": "[idea]" },
    ]))?;
    update(&mut state, Msg::CommandsLoaded(commands));
    state.composer.set_draft("/brain");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    let labels: Vec<&str> = popup.items.iter().map(|item| item.label.as_str()).collect();
    assert!(labels.contains(&"/brainstorm") && labels.contains(&"/toolkit:brainstorm"));
    assert!(
        popup
            .items
            .iter()
            .all(|item| item.detail.as_deref() == Some("[idea] · Explore"))
    );
    Ok(())
}

#[test]
fn a_slash_mid_prompt_completes_only_its_token() -> Test {
    let mut state = ready();
    state.composer.set_draft("run /comp now");
    state.composer.editor_mut().set_cursor(9);
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens mid-prompt")?;
    assert!(composer::accept(&mut state, &popup));
    assert_eq!(state.composer.editor().text(), "run /compact now");
    assert_eq!(state.composer.editor().cursor(), 12);

    for draft in [
        "see src/a/b",
        "open https://example.com/x",
        "look in /usr/bin",
        "try /zzzzqq",
        "a //b",
    ] {
        state.composer.set_draft(draft);
        assert!(composer::popup(&state, 0).is_none(), "{draft}");
    }
    Ok(())
}

#[test]
fn the_popup_window_follows_the_selection_and_stays_short() -> Test {
    let mut state = ready();
    let commands: Vec<_> = (0..20)
        .map(|index| fixture::command(&format!("command{index}")))
        .collect();
    update(&mut state, Msg::CommandsLoaded(commands));
    state.composer.set_draft("/");
    let last =
        state.catalog.commands.items.len() + plasma_tui_core::commands::discoverable().count() - 1;
    let mut popup = composer::popup(&state, last).ok_or("a slash popup opens")?;
    let lines = composer::popup_lines_in(&popup, 60, POPUP_ROWS, theme());
    assert_eq!(lines.len(), POPUP_ROWS);
    let first = &popup.items[last + 1 - POPUP_ROWS].label;
    assert!(line_text(&lines[0]).contains(first.as_str()));
    popup.move_selection(1);
    assert_eq!(popup.selected, 0, "the selection wraps");
    Ok(())
}

#[test]
fn popup_labels_and_details_from_the_server_are_sanitised_onto_one_line() -> Test {
    let mut state = ready();
    let command: plasma_protocol::CommandInfo = serde_json::from_value(serde_json::json!({
        "name": "deploy\u{202e}gnp.exe",
        "description": "ships it\nrm -rf / \u{2066}hidden\u{2069}"
    }))?;
    update(&mut state, Msg::CommandsLoaded(vec![command]));
    state.composer.set_draft("/dep");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    let text = line_text(&composer::popup_lines_in(&popup, 80, POPUP_ROWS, theme())[0]);
    assert!(text.contains("deploygnp.exe"), "{text:?}");
    assert!(text.contains("ships it rm -rf / hidden"), "{text:?}");
    Ok(())
}

#[test]
fn tab_completes_the_slash_selection_and_enter_submits_the_draft() -> Test {
    use plasma_tui::keys::{Action, KeyContext, KeyMap, KeyState};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    let mut state = ready();
    state.composer.set_draft("/");
    let mut popup = composer::popup(&state, 0).ok_or("missing slash popup")?;
    let selected = popup
        .items
        .iter()
        .position(|item| item.label == "/help")
        .ok_or("missing help completion")?;
    for _ in 0..selected {
        popup.move_selection(1);
    }
    assert_eq!(popup.items[popup.selected].label, "/help");
    let context = KeyContext {
        popup: true,
        slash_popup: true,
        ..KeyContext::default()
    };
    let map = KeyMap::default();
    let mut keys = KeyState::default();
    assert_eq!(
        keys.dispatch(
            KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
            &map,
            &context
        ),
        Some(Action::PopupAccept)
    );
    composer::accept(&mut state, &popup);
    assert_eq!(state.composer.draft(), "/help");
    assert!(state.overlays.is_empty());
    assert_eq!(
        keys.dispatch(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &map,
            &context
        ),
        Some(Action::Submit)
    );
    update(&mut state, Msg::SubmitPrompt);
    assert!(state.composer.draft().is_empty());
    assert_eq!(state.overlays.top(), Some(plasma_tui_core::Overlay::Help));
    Ok(())
}

#[test]
fn unmatched_slash_input_has_no_completion_and_submits_as_text() {
    let mut state = ready();
    state.composer.set_draft("/tmp/plasma-example");
    assert!(composer::popup(&state, 0).is_none());
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert!(
        matches!(effects.as_slice(), [Effect::AdmitPrompt { text, .. }] if text == "/tmp/plasma-example")
    );
}

#[test]
fn an_at_popup_completes_agents() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::AgentsLoaded(vec![fixture::agent("explore")]),
    );
    state.composer.set_draft("look at @ex");
    let popup = composer::popup(&state, 0).ok_or("an @ popup opens")?;
    assert_eq!(popup.kind, PopupKind::Mention);
    assert!(composer::accept(&mut state, &popup));
    assert_eq!(state.composer.draft(), "look at @explore ");
    assert!(
        composer::popup(&state, 0).is_none(),
        "whitespace closes the popup"
    );
    Ok(())
}

#[test]
fn an_at_mention_completes_a_file_and_attaches_it_on_submit() -> Test {
    let mut state = ready();
    state.composer.set_draft("read @src/mod");
    assert_eq!(composer::mention_query(&state).as_deref(), Some("src/mod"));
    state.catalog.files.requested = Some("src/mod".to_string());
    update(
        &mut state,
        files_found(
            "src/mod",
            &["docs/source/model-notes.md", "src/main.rs", "src/model.rs"],
        )?,
    );
    let popup = composer::popup(&state, 0).ok_or("the @ popup lists files")?;
    let labels: Vec<&str> = popup.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["@src/model.rs", "@docs/source/model-notes.md"]);
    assert!(composer::accept(&mut state, &popup));
    assert_eq!(state.composer.draft(), "read @src/model.rs ");

    let effects = update(&mut state, Msg::SubmitPrompt);
    let Some(Effect::AdmitPrompt { files, .. }) = effects.last() else {
        return Err(format!("expected an admission, got {effects:?}").into());
    };
    assert_eq!(
        files,
        &vec![plasma_tui_core::AttachedFile {
            path: "src/model.rs".to_string(),
            absolute: std::path::Path::new("/work/proj")
                .join("src/model.rs")
                .display()
                .to_string(),
            start: 5,
            end: 18,
        }]
    );
    Ok(())
}

#[test]
fn a_stale_file_answer_is_not_offered_and_a_deleted_mention_is_not_sent() -> Test {
    let mut state = ready();
    state.catalog.files.requested = Some("src".to_string());
    update(&mut state, files_found("src", &["src/lib.rs"])?);
    state.composer.set_draft("@src/l");
    assert!(
        composer::popup(&state, 0).is_none(),
        "an answer for another query is not shown"
    );

    state.composer.set_draft("@src");
    update(&mut state, files_found("sr", &["scripts/run.sh"])?);
    assert_eq!(
        state.catalog.files.query, "src",
        "a late older answer is dropped"
    );

    state.composer.attach_file(
        "src/lib.rs".to_string(),
        "/work/proj/src/lib.rs".to_string(),
    );
    state.composer.set_draft("no mention left");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert!(matches!(
        effects.last(),
        Some(Effect::AdmitPrompt { files, .. }) if files.is_empty()
    ));
    Ok(())
}

#[test]
fn the_prompt_renders_multiline_text_a_shell_marker_and_a_selection() -> Test {
    let mut state = ready();
    state.composer.set_draft("first line\nsecond line");
    let lines = composer::prompt_lines(&state, 40, theme());
    assert_eq!(lines.len(), 2);
    assert!(line_text(&lines[0]).starts_with("› first line"));
    assert!(
        line_text(&lines[1]).ends_with('█'),
        "the cursor ends the last line"
    );
    let hidden = composer::prompt_lines_focused(&state, 40, theme(), true, false);
    assert_eq!(
        line_text(&hidden[1]),
        line_text(&lines[1]).trim_end_matches('█'),
        "the blink's off phase hides only the cursor"
    );

    state.composer.editor_mut().select_all();
    let lines = composer::prompt_lines(&state, 40, theme());
    for (line, text) in lines.iter().zip(["first line", "second line"]) {
        let marked: String = line
            .spans
            .iter()
            .filter(|span| span.style.add_modifier == ratatui::style::Modifier::REVERSED)
            .map(|span| span.content.as_ref())
            .collect();
        assert!(
            marked.contains(text),
            "{text:?} is highlighted, got {marked:?}"
        );
    }

    state.composer.set_draft("ls");
    state.composer.editor_mut().set_mode(Mode::Shell);
    let shell = composer::prompt_lines(&state, 40, theme());
    assert!(line_text(&shell[0]).starts_with("! "));
    Ok(())
}

#[test]
fn slash_rows_show_the_goal_state() -> Test {
    let mut state = ready();
    state.composer.set_draft("/goal");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    let item = popup.selected_item().ok_or("an item is selected")?;
    assert_eq!(
        item.mode,
        Some(ModeState {
            text: "off".to_string(),
            on: Some(false),
        })
    );
    let mono = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    assert!(
        composer::popup_lines_in(&popup, 90, POPUP_ROWS, mono)
            .iter()
            .any(|row| line_text(row).contains("/goal off"))
    );
    Ok(())
}

fn values(state: &AppState) -> Vec<String> {
    composer::popup(state, 0)
        .map(|popup| popup.items.into_iter().map(|item| item.value).collect())
        .unwrap_or_default()
}

fn effort_model() -> Result<plasma_protocol::ModelInfo, serde_json::Error> {
    let mut model = fixture::model("claude");
    model.provider_id = "anthropic".into();
    model.variants = serde_json::from_value(serde_json::json!([
        { "id": "low" }, { "id": "high" }, { "id": "max" }
    ]))?;
    Ok(model)
}

#[test]
fn model_arguments_complete_fuzzily_and_tab_accepts() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::ModelsLoaded(vec![fixture::model("alpha"), fixture::model("beta")]),
    );
    state.composer.set_draft("/models ");
    assert_eq!(values(&state), vec!["p/alpha", "p/beta"]);
    state.composer.set_draft("/models pbt");
    let popup = composer::popup(&state, 0).ok_or("an argument popup opens")?;
    assert_eq!(popup.kind, PopupKind::Arg);
    assert_eq!(values(&state), vec!["p/beta"]);
    assert!(composer::accept(&mut state, &popup));
    assert_eq!(state.composer.draft(), "/models p/beta");
    assert_eq!(state.composer.pending().count(), 0);
    Ok(())
}

#[test]
fn effort_arguments_list_the_model_levels() -> Test {
    let mut state = ready();
    update(&mut state, Msg::ModelsLoaded(vec![effort_model()?]));
    update(
        &mut state,
        Msg::SessionsLoaded(vec![fixture::session("ses_1", None, 1.0)]),
    );
    state.composer.set_draft("/effort ");
    assert_eq!(values(&state), vec!["low", "high", "max"]);
    state.composer.set_draft("/effort mx");
    assert_eq!(values(&state), vec!["max"]);
    Ok(())
}

#[test]
fn fixed_value_commands_complete_and_others_do_not() {
    let mut state = ready();
    state.composer.set_draft("/review br");
    assert_eq!(values(&state), vec!["branch"]);
    state.composer.set_draft("/goal st");
    assert_eq!(values(&state), vec!["status"]);
    for draft in ["/help ", "/cd ", "/models /x", "text /goal "] {
        state.composer.set_draft(draft);
        assert!(composer::popup(&state, 0).is_none_or(|p| p.kind != PopupKind::Arg));
    }
}

#[test]
fn argument_lists_are_capped() {
    let mut state = ready();
    let models = (0..80).map(|i| fixture::model(&format!("m{i}"))).collect();
    update(&mut state, Msg::ModelsLoaded(models));
    state.composer.set_draft("/models ");
    assert_eq!(values(&state).len(), composer::ARG_CAP);
}

#[test]
fn command_typos_find_the_command_and_unrelated_queries_do_not() {
    let mut state = ready();
    for (draft, want) in [
        ("/resme", "resume"),
        ("/modles", "models"),
        ("/sttings", "settings"),
    ] {
        state.composer.set_draft(draft);
        assert_eq!(
            values(&state).first().map(String::as_str),
            Some(want),
            "{draft}"
        );
    }
    state.composer.set_draft("/xq");
    assert!(composer::popup(&state, 0).is_none());
}

#[test]
fn home_placeholder_truncates_cjk_directory_once_within_composer_width() -> Test {
    use plasma_tui::layout::{self, COMPOSER_INSET, composer_row, measured};

    let long_cjk = "/private/var/folders/jx/p0000YvyQ/日本語ディレクトリ名テストテストテスト";
    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::TrueColor, glyphs);
        let mut state = AppState {
            home_on: true,
            ..AppState::default()
        };
        assert!(state.home_visible());
        update(
            &mut state,
            Msg::LocationLoaded(Box::new(serde_json::from_value(serde_json::json!({
                "directory": long_cjk,
                "project": { "id": "prj_1", "directory": long_cjk, "canonical": long_cjk }
            }))?)),
        );

        for term_width in [60u16, 80u16] {
            let inner = term_width.saturating_sub(COMPOSER_INSET);
            let lines = composer::prompt_lines_focused(&state, inner, theme, true, true);
            assert_eq!(lines.len(), 1);
            assert!(
                measured(&lines[0]) <= usize::from(inner),
                "w={term_width} inner={inner} prompt exceeded inner width: {:?}",
                line_text(&lines[0])
            );
            let prompt = line_text(&lines[0]);
            let (_, dir_part) = prompt
                .split_once("start a new session in ")
                .ok_or("missing home placeholder prefix")?;
            assert_eq!(
                dir_part.matches(theme.overflow()).count(),
                1,
                "w={term_width} expected single ellipsis in placeholder dir: {prompt:?}"
            );

            let boxed = composer_row(&lines[0], term_width, theme);
            let boxed_text = line_text(&boxed);
            assert!(
                layout::measure(&boxed_text) <= usize::from(term_width),
                "w={term_width} boxed overflow: {boxed_text:?}"
            );
            assert!(
                boxed_text.contains(dir_part),
                "w={term_width} composer_row double-truncated placeholder: {boxed_text:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn home_placeholder_sanitises_unclean_directory() -> Test {
    use plasma_tui::layout::{self, COMPOSER_INSET, composer_row, measured};
    use plasma_tui::sanitise::is_clean;

    let dirty_dir = "/tmp/\x1b[31mred\x1b[0m/dir\tname\nline";
    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::TrueColor, glyphs);
        let mut state = AppState {
            home_on: true,
            ..AppState::default()
        };
        update(
            &mut state,
            Msg::LocationLoaded(Box::new(serde_json::from_value(serde_json::json!({
                "directory": dirty_dir,
                "project": { "id": "prj_1", "directory": dirty_dir, "canonical": dirty_dir }
            }))?)),
        );

        for term_width in [60u16, 80u16] {
            let inner = term_width.saturating_sub(COMPOSER_INSET);
            let lines = composer::prompt_lines_focused(&state, inner, theme, true, true);
            assert_eq!(lines.len(), 1);
            let prompt = line_text(&lines[0]);
            assert!(is_clean(&prompt), "{glyphs:?} w={term_width}: {prompt:?}");
            assert!(!prompt.contains('\u{1b}'), "{prompt:?}");
            assert!(!prompt.contains('\n'), "{prompt:?}");
            assert!(!prompt.contains('\t'), "{prompt:?}");
            assert!(
                measured(&lines[0]) <= usize::from(inner),
                "{glyphs:?} w={term_width}: {prompt:?}"
            );

            let boxed = composer_row(&lines[0], term_width, theme);
            let boxed_text = line_text(&boxed);
            assert!(
                is_clean(&boxed_text)
                    && !boxed_text.contains('\u{1b}')
                    && !boxed_text.contains('\n')
                    && !boxed_text.contains('\t'),
                "{glyphs:?} w={term_width}: {boxed_text:?}"
            );
            assert!(
                layout::measure(&boxed_text) <= usize::from(term_width),
                "{glyphs:?} w={term_width}: {boxed_text:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn composer_sanitises_completions_and_expands_tabs_with_cursor_on_first_space() -> Test {
    use plasma_tui::sanitise::is_clean;
    use ratatui::style::Modifier;

    let mut state = ready();
    let mut command = fixture::command("deploy\x1b[31m\u{202e}\x07now");
    command.description = Some("safe".into());
    update(&mut state, Msg::CommandsLoaded(vec![command]));
    state.composer.set_draft("/dep");
    let popup = composer::popup(&state, 0).ok_or("missing slash popup")?;
    assert!(composer::accept(&mut state, &popup));
    let draft = state.composer.draft();
    assert!(
        is_clean(draft),
        "accepted completion leaked controls: {draft:?}"
    );
    assert_eq!(draft, "/deploynow");

    let mut state = ready();
    state.composer.set_draft("a\tb\x1b\u{202e}\x07c");
    state.composer.editor_mut().move_home();
    state.composer.editor_mut().move_right();
    let lines = composer::prompt_lines(&state, 40, theme());
    let rendered = line_text(&lines[0]);
    assert!(is_clean(&rendered), "prompt leaked controls: {rendered:?}");
    assert!(!rendered.contains('\t'), "raw tab leaked: {rendered:?}");
    assert!(
        rendered.contains("a   bc"),
        "expected 4-col tab stop with control/bidi/esc stripped: {rendered:?}"
    );
    let cursor_spans: Vec<_> = lines[0]
        .spans
        .iter()
        .filter(|span| span.style.add_modifier.contains(Modifier::REVERSED))
        .collect();
    assert_eq!(
        cursor_spans.len(),
        1,
        "only first space of tab should carry cursor: {cursor_spans:?}"
    );
    assert_eq!(cursor_spans[0].content.as_ref(), " ");
    Ok(())
}

#[test]
fn prompt_highlights_user_invocable_skills_and_case_insensitive_commands() -> Test {
    use plasma_tui::theme::TextRole;

    let mut state = ready();
    let skills: Vec<plasma_protocol::SkillInfo> = serde_json::from_value(serde_json::json!([
        {
            "id": "deploy",
            "name": "Deploy",
            "path": "/skills/deploy/SKILL.md",
            "userInvocable": true
        },
        {
            "id": "internal",
            "name": "internal",
            "path": "/skills/internal/SKILL.md",
            "userInvocable": false
        }
    ]))?;
    update(&mut state, Msg::SkillsLoaded(skills));
    update(
        &mut state,
        Msg::CommandsLoaded(vec![fixture::command("Review")]),
    );
    state.composer.set_draft("/deploy /review /internal");
    let t = theme();
    let command_style = t.style(TextRole::ComposerCommand);
    let lines = composer::prompt_lines_focused(&state, 80, t, false, true);
    let highlighted: Vec<String> = lines
        .iter()
        .flat_map(|line| &line.spans)
        .filter(|span| span.style == command_style)
        .map(|span| span.content.to_string())
        .collect();
    assert!(
        highlighted.iter().any(|s| s == "/deploy"),
        "expected /deploy highlighted: {highlighted:?}"
    );
    assert!(
        highlighted.iter().any(|s| s == "/review"),
        "expected /review highlighted: {highlighted:?}"
    );
    assert!(
        !highlighted.iter().any(|s| s.contains("/internal")),
        "non-user-invocable skill must not be highlighted: {highlighted:?}"
    );
    Ok(())
}
