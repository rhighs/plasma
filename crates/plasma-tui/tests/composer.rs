//! Slash and `@` completion and the rendered prompt.

mod common;

use common as fixture;
use plasma_tui::composer::{self, POPUP_ROWS, PopupKind};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::{Mode, ModeState, Msg, update};
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

/// A state whose server answers every operation, so every manifest command
/// completes.
fn ready() -> plasma_tui_core::AppState {
    let mut state = fixture::ready();
    state.unsupported = plasma_tui_core::Unsupported(&[]);
    state
}

#[test]
fn a_command_the_server_cannot_answer_does_not_complete() -> Test {
    let mut state = fixture::ready();
    state.composer.set_draft("/fork");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    assert!(
        popup
            .selected_item()
            .is_none_or(|item| item.value != "fork" || !item.known)
    );
    Ok(())
}

fn line_text(line: &ratatui::text::Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn a_slash_popup_completes_without_submitting() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::CommandsLoaded(vec![
            fixture::command("compact"),
            fixture::command("review"),
        ]),
    );
    state.composer.set_draft("/compa");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    assert_eq!(popup.kind, PopupKind::Slash);
    assert_eq!(
        popup.selected_item().map(|item| item.label.as_str()),
        Some("/compact")
    );
    assert!(popup.selected_item().is_some_and(|item| item.known));

    assert!(composer::accept(&mut state, &popup));
    assert_eq!(state.composer.draft(), "/compact");
    assert_eq!(
        state.composer.outbox_len(),
        0,
        "completion never submits a prompt"
    );
    Ok(())
}

#[test]
fn an_unknown_slash_command_is_marked_and_not_accepted() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::CommandsLoaded(vec![fixture::command("compact")]),
    );
    state.composer.set_draft("/nope");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    let first = popup.selected_item().ok_or("the unknown row is present")?;
    assert_eq!(first.label, "/nope");
    assert!(!first.known);
    assert_eq!(first.detail.as_deref(), Some("unknown command"));
    assert!(!composer::accept(&mut state, &popup));
    assert_eq!(state.composer.draft(), "/nope");
    Ok(())
}

#[test]
fn an_at_popup_completes_agents_and_references() -> Test {
    let mut state = ready();
    let mut build = fixture::agent("build");
    build.mode = plasma_protocol::AgentMode::Primary;
    update(
        &mut state,
        Msg::AgentsLoaded(vec![fixture::agent("explore"), build]),
    );
    update(
        &mut state,
        Msg::ReferencesLoaded(vec![fixture::reference("guide")]),
    );
    state.composer.set_draft("look at @ex");
    let popup = composer::popup(&state, 0).ok_or("an @ popup opens")?;
    assert_eq!(popup.kind, PopupKind::Mention);
    assert_eq!(
        popup.selected_item().map(|item| item.label.as_str()),
        Some("@explore")
    );
    assert!(composer::accept(&mut state, &popup));
    assert_eq!(state.composer.draft(), "look at @explore ");

    state.composer.set_draft("@gu");
    let popup = composer::popup(&state, 0).ok_or("a reference popup opens")?;
    assert_eq!(
        popup.selected_item().map(|item| item.label.as_str()),
        Some("@guide")
    );

    state.composer.set_draft("@build");
    assert!(
        composer::popup(&state, 0).is_none_or(|p| p.items.iter().all(|i| i.value != "build")),
        "the primary agent is not an agent type to mention"
    );
    Ok(())
}

#[test]
fn a_popup_closes_once_whitespace_follows_the_mention() -> Test {
    let mut state = ready();
    update(
        &mut state,
        Msg::AgentsLoaded(vec![fixture::agent("explore")]),
    );
    state.composer.set_draft("@explore done");
    assert!(composer::popup(&state, 0).is_none());
    Ok(())
}

#[test]
fn the_prompt_renders_multiline_text_with_a_shell_marker() -> Test {
    let mut state = ready();
    state.composer.set_draft("first line\nsecond line");
    let lines = composer::prompt_lines(&state, 40, theme());
    assert_eq!(lines.len(), 2);
    assert!(line_text(&lines[0]).starts_with("› first line"));
    assert!(line_text(&lines[1]).contains("second line"));
    assert!(
        line_text(&lines[1]).ends_with('▊'),
        "the cursor sits at the end of the last line"
    );

    state.composer.editor_mut().set_mode(Mode::Shell);
    let shell = composer::prompt_lines(&state, 40, theme());
    assert!(line_text(&shell[0]).starts_with("! "));
    Ok(())
}

#[test]
fn a_selection_is_rendered_in_reverse_video() -> Test {
    let mut state = ready();
    state.composer.set_draft("abc");
    state.composer.editor_mut().set_cursor(0);
    state.composer.editor_mut().select_right();
    state.composer.editor_mut().select_right();
    let lines = composer::prompt_lines(&state, 40, theme());
    let reversed = lines[0].spans.iter().any(|span| {
        span.style.add_modifier == ratatui::style::Modifier::REVERSED
            || span.style.fg == theme().style(TextRole::User).fg
    });
    assert!(reversed, "selected text carries a style change");
    Ok(())
}

#[test]
fn select_all_highlights_every_character_of_a_multiline_draft() -> Test {
    let mut state = ready();
    state.composer.set_draft("first line\nsecond line");
    state.composer.editor_mut().select_all();
    let lines = composer::prompt_lines(&state, 40, theme());
    assert_eq!(lines.len(), 2);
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
    state.composer.editor_mut().delete_selection();
    assert_eq!(state.composer.draft(), "");
    Ok(())
}

fn commands_len(state: &plasma_tui_core::AppState) -> usize {
    state.catalog.commands.items.len()
        + plasma_tui_core::COMMANDS
            .iter()
            .map(|spec| 1 + spec.aliases.len())
            .sum::<usize>()
}

#[test]
fn the_popup_window_follows_the_selection_and_stays_short() -> Test {
    let mut state = ready();
    let commands: Vec<_> = (0..20)
        .map(|index| fixture::command(&format!("command{index}")))
        .collect();
    update(&mut state, Msg::CommandsLoaded(commands));
    state.composer.set_draft("/");
    // The server's commands come first, then the client's own.
    let last = commands_len(&state) - 1;
    let mut popup = composer::popup(&state, last).ok_or("a slash popup opens")?;
    assert_eq!(popup.items[19].label, "/command19");
    let lines = composer::popup_lines(&popup, 60, theme());
    assert!(lines.len() <= POPUP_ROWS);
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
    let lines = composer::popup_lines(&popup, 80, theme());
    let text = line_text(&lines[0]);
    for control in ['\u{202e}', '\u{2066}', '\u{2069}', '\n'] {
        assert!(!text.contains(control), "{text:?}");
    }
    assert!(text.contains("deploygnp.exe"), "{text:?}");
    assert!(text.contains("ships it rm -rf / hidden"), "{text:?}");
    Ok(())
}

#[test]
fn an_at_mention_completes_a_file_and_attaches_it_on_submit() -> Test {
    let mut state = ready();
    state.composer.set_draft("read @src/ma");
    assert_eq!(composer::mention_query(&state).as_deref(), Some("src/ma"));
    state.catalog.files.requested = Some("src/ma".to_string());
    update(
        &mut state,
        Msg::FilesFound {
            query: "src/ma".to_string(),
            directory: "/work/proj".to_string(),
            entries: vec![serde_json::from_value(serde_json::json!({
                "path": "src/main.rs",
                "type": "file"
            }))?],
        },
    );
    let popup = composer::popup(&state, 0).ok_or("the @ popup lists the file")?;
    let item = popup.selected_item().ok_or("a file item")?;
    assert_eq!(item.label, "@src/main.rs");
    assert_eq!(item.file.as_deref(), Some("/work/proj/src/main.rs"));
    assert!(composer::accept(&mut state, &popup));
    assert_eq!(state.composer.draft(), "read @src/main.rs ");

    let effects = update(&mut state, Msg::SubmitPrompt);
    let Some(plasma_tui_core::Effect::AdmitPrompt { files, .. }) = effects.last() else {
        return Err(format!("expected an admission, got {effects:?}").into());
    };
    assert_eq!(
        files,
        &vec![plasma_tui_core::AttachedFile {
            path: "src/main.rs".to_string(),
            absolute: "/work/proj/src/main.rs".to_string(),
            start: 5,
            end: 17,
        }]
    );
    Ok(())
}

#[test]
fn file_candidates_are_ranked_by_the_client_scorer() -> Test {
    let entries = |paths: &[&str]| -> Result<Vec<plasma_protocol::FileEntry>, serde_json::Error> {
        paths
            .iter()
            .map(|path| serde_json::from_value(serde_json::json!({ "path": path, "type": "file" })))
            .collect()
    };
    let found = [
        "docs/maintenance.md",
        "crates/core/src/domain.rs",
        "src/main.rs",
        "packages/v2api/index.ts",
        "README.md",
    ];
    for (query, best) in [
        ("src/main", "src/main.rs"),
        ("api2", "packages/v2api/index.ts"),
    ] {
        let mut state = ready();
        state.composer.set_draft(format!("read @{query}"));
        state.catalog.files.requested = Some(query.to_string());
        update(
            &mut state,
            Msg::FilesFound {
                query: query.to_string(),
                directory: "/work/proj".to_string(),
                entries: entries(&found)?,
            },
        );
        let popup = composer::popup(&state, 0).ok_or("the @ popup lists files")?;
        let first = popup.selected_item().ok_or("a file item")?;
        assert_eq!(first.value, best, "{query}");
        assert!(
            popup.items.iter().all(|item| item.value != "README.md"),
            "{query}: a path the scorer rejects is not offered"
        );
    }
    Ok(())
}

#[test]
fn a_stale_file_answer_is_not_offered_and_a_deleted_mention_is_not_sent() -> Test {
    let mut state = ready();
    state.catalog.files.requested = Some("src".to_string());
    update(
        &mut state,
        Msg::FilesFound {
            query: "src".to_string(),
            directory: "/work/proj".to_string(),
            entries: vec![serde_json::from_value(serde_json::json!({
                "path": "src/lib.rs",
                "type": "file"
            }))?],
        },
    );
    state.composer.set_draft("@src/l");
    assert!(
        composer::popup(&state, 0).is_none(),
        "an answer for another query is not shown"
    );
    state.composer.attach_file(
        "src/lib.rs".to_string(),
        "/work/proj/src/lib.rs".to_string(),
    );
    state.composer.set_draft("no mention left");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert!(matches!(
        effects.last(),
        Some(plasma_tui_core::Effect::AdmitPrompt { files, .. }) if files.is_empty()
    ));
    Ok(())
}

#[test]
fn the_screen_commands_complete_in_the_slash_popup() -> Test {
    let mut state = ready();
    state.composer.set_draft("/mo");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    assert_eq!(popup.items[0].label, "/mode");
    assert!(popup.items[0].known);
    let labels: Vec<&str> = popup.items.iter().map(|item| item.label.as_str()).collect();
    assert!(labels.contains(&"/models"), "{labels:?}");
    Ok(())
}

#[test]
fn every_manifest_command_and_alias_completes() -> Test {
    let state = ready();
    for spec in plasma_tui_core::COMMANDS {
        for name in std::iter::once(spec.name).chain(spec.aliases.iter().copied()) {
            let mut state = state.clone();
            state.composer.set_draft(format!("/{name}"));
            let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
            let item = popup.selected_item().ok_or("an item is selected")?;
            assert_eq!(item.value, name, "an exact name ranks first");
            assert!(item.known, "/{name} is known");
        }
    }
    let mut state = state;
    state.composer.set_draft("/quit");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    assert_eq!(
        popup
            .selected_item()
            .and_then(|item| item.detail.as_deref()),
        Some("alias of /exit")
    );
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

    state.composer.set_draft("/compact");
    let popup = composer::popup(&state, 0).ok_or("an exact slash popup opens")?;
    assert_eq!(
        popup.items[0].label, "/compact",
        "an exact match ranks first"
    );
    Ok(())
}

#[test]
fn a_late_answer_for_an_older_query_does_not_replace_the_newest() -> Test {
    let found = |query: &str, path: &str| -> Result<Msg, serde_json::Error> {
        Ok(Msg::FilesFound {
            query: query.to_string(),
            directory: "/work/proj".to_string(),
            entries: vec![serde_json::from_value(
                serde_json::json!({ "path": path, "type": "file" }),
            )?],
        })
    };
    let mut state = ready();
    state.composer.set_draft("@src");
    // `sr` was asked first, then `src`; the `src` answer lands before `sr`'s.
    state.catalog.files.requested = Some("src".to_string());
    update(&mut state, found("src", "src/lib.rs")?);
    update(&mut state, found("sr", "scripts/run.sh")?);
    assert_eq!(state.catalog.files.query, "src");
    let popup = composer::popup(&state, 0).ok_or("the @ popup lists files")?;
    assert!(
        popup.items.iter().any(|item| item.value == "src/lib.rs"),
        "the newest answer stays on screen"
    );
    Ok(())
}

#[test]
fn file_completion_requires_every_token_and_ranks_by_score() -> Test {
    let mut state = ready();
    state.composer.set_draft("@src/mod");
    state.catalog.files.requested = Some("src/mod".to_string());
    update(
        &mut state,
        Msg::FilesFound {
            query: "src/mod".to_string(),
            directory: "/work/proj".to_string(),
            entries: ["docs/source/model-notes.md", "src/main.rs", "src/model.rs"]
                .into_iter()
                .map(|path| {
                    serde_json::from_value(serde_json::json!({ "path": path, "type": "file" }))
                })
                .collect::<Result<_, _>>()?,
        },
    );
    let popup = composer::popup(&state, 0).ok_or("the @ popup lists files")?;
    let labels: Vec<&str> = popup.items.iter().map(|item| item.label.as_str()).collect();
    assert_eq!(labels, vec!["@src/model.rs", "@docs/source/model-notes.md"]);
    Ok(())
}

#[test]
fn a_slash_mid_prompt_completes_only_its_token() -> Test {
    let mut state = ready();
    state.composer.set_draft("run /comp now");
    state.composer.editor_mut().set_cursor(9);
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens mid-prompt")?;
    assert_eq!(popup.kind, PopupKind::Slash);
    assert_eq!(
        popup.selected_item().map(|item| item.label.as_str()),
        Some("/compact")
    );
    assert!(composer::accept(&mut state, &popup));
    assert_eq!(state.composer.editor().text(), "run /compact now");
    assert_eq!(state.composer.editor().cursor(), 12);
    Ok(())
}

#[test]
fn paths_urls_and_unknown_words_do_not_open_a_mid_prompt_popup() -> Test {
    let mut state = ready();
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
    state.composer.set_draft("/zzzzqq");
    assert!(
        composer::popup(&state, 0).is_some(),
        "a leading unknown command still shows its marker"
    );
    Ok(())
}

#[test]
fn recognized_commands_are_drawn_in_the_command_role_anywhere() -> Test {
    let mut state = ready();
    state
        .composer
        .set_draft("/effort high and /mcp but /nope src/a");
    let lines = composer::prompt_lines(&state, 80, theme());
    let cmd = theme().style(TextRole::ComposerCommand).fg;
    let text = theme().style(TextRole::ComposerText).fg;
    assert_ne!(cmd, text);
    let cells: Vec<(char, Option<ratatui::style::Color>)> = lines
        .iter()
        .flat_map(|line| line.spans.iter().skip(1))
        .flat_map(|span| span.content.chars().map(|c| (c, span.style.fg)))
        .collect();
    let at = |word: &str| {
        let line: String = cells.iter().map(|(c, _)| *c).collect();
        let from = line.find(word).map(|n| line[..n].chars().count());
        from.map(|n| cells[n..n + word.chars().count()].to_vec())
    };
    for word in ["/effort", "/mcp"] {
        let run = at(word).ok_or("word is drawn")?;
        assert!(run.iter().all(|(_, fg)| *fg == cmd), "{word}");
    }
    for word in ["high", "/nope", "src/a"] {
        let run = at(word).ok_or("word is drawn")?;
        assert!(run.iter().all(|(_, fg)| *fg == text), "{word}");
    }
    Ok(())
}

#[test]
fn slash_rows_show_the_state_of_the_modes_they_switch() -> Test {
    let mut state = ready();
    let mut info = fixture::session("ses_1", None, 1_000.0);
    info.metadata = Some(serde_json::json!({ "fast": true }));
    update(&mut state, Msg::SessionLoaded(Box::new(info)));
    let state_of = |state: &plasma_tui_core::AppState, draft: &str, command: &str| {
        let mut state = state.clone();
        state.composer.set_draft(draft);
        let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
        let item = popup
            .items
            .iter()
            .find(|item| item.value == command)
            .ok_or("the command is listed")?
            .clone();
        Ok::<_, Box<dyn Error>>((item.mode, composer::popup_lines(&popup, 90, theme())))
    };
    let (fast, lines) = state_of(&state, "/fast", "fast")?;
    assert_eq!(
        fast,
        Some(ModeState {
            text: "on".to_string(),
            on: Some(true)
        })
    );
    let row = lines
        .iter()
        .map(line_text)
        .find(|line| line.contains("/fast"))
        .ok_or("row")?;
    assert!(row.contains("/fast on"), "{row}");
    let on_fg = theme().style(TextRole::ModeOn).fg;
    assert!(
        lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .any(|span| span.content.trim() == "on" && span.style.fg == on_fg)
    );
    let (ultra, lines) = state_of(&state, "/ultracode", "ultracode")?;
    assert_eq!(ultra.map(|mode| mode.on), Some(Some(false)));
    let off_fg = theme().style(TextRole::Faint).fg;
    assert!(
        lines
            .iter()
            .flat_map(|line| line.spans.iter())
            .any(|span| span.content.trim() == "off" && span.style.fg == off_fg)
    );
    let (theme_mode, _) = state_of(&state, "/theme", "theme")?;
    assert_eq!(theme_mode.map(|mode| mode.text), Some("auto".to_string()));
    let (alias, _) = state_of(&state, "/themes", "themes")?;
    assert_eq!(alias.map(|mode| mode.text), Some("auto".to_string()));
    let (inline, _) = state_of(&state, "/inline", "inline")?;
    assert_eq!(inline.map(|mode| mode.on), Some(Some(false)));
    Ok(())
}

#[test]
fn mode_states_read_without_colour() -> Test {
    let mono = Theme::new(ColorTier::Mono, GlyphTier::Ascii, false);
    let mut state = ready();
    let mut info = fixture::session("ses_1", None, 1_000.0);
    info.metadata = Some(serde_json::json!({ "fast": true }));
    update(&mut state, Msg::SessionLoaded(Box::new(info)));
    state.composer.set_draft("/fast");
    let popup = composer::popup(&state, 0).ok_or("a slash popup opens")?;
    let text: Vec<String> = composer::popup_lines(&popup, 90, mono)
        .iter()
        .map(line_text)
        .collect();
    assert!(
        text.iter().any(|line| line.contains("/fast on")),
        "{text:?}"
    );
    Ok(())
}
