mod common;

use common::{Test, ready};
use plasma_protocol::CommandInfo;
use plasma_tui_core::{
    AppState, BlockKind, Composer, Editor, Effect, Mode, Msg, PASTE_LIMIT, prepare_paste, update,
};
use serde_json::json;

fn command(name: &str) -> Result<CommandInfo, Box<dyn std::error::Error>> {
    Ok(serde_json::from_value(json!({
        "name": name,
        "description": format!("run {name}")
    }))?)
}

#[test]
fn multiline_editing_preserves_newlines_and_submit_clears_the_draft() -> Test {
    let mut composer = Composer::default();
    composer.set_draft("first");
    composer.editor_mut().insert_newline();
    composer.editor_mut().insert("second");
    composer.editor_mut().move_up();
    composer.editor_mut().move_down();
    composer.editor_mut().move_home();
    composer.editor_mut().move_end();
    assert_eq!(composer.draft(), "first\nsecond");

    let submitted = composer
        .submit("ses_1")
        .ok_or("a non-empty draft submits")?;
    assert_eq!(submitted.text, "first\nsecond");
    assert_eq!(composer.draft(), "");
    assert_eq!(composer.pending().count(), 1);
    Ok(())
}

#[test]
fn cursor_movement_and_selection_are_char_indexed() {
    let mut editor = Editor::default();
    editor.set_text("hello world");
    editor.set_cursor(5);
    editor.select_right();
    assert_eq!(editor.selection(), Some((5, 6)));
    assert!(editor.delete_selection());
    assert_eq!(editor.text(), "helloworld");
    assert_eq!(editor.cursor(), 5);

    editor.select_all();
    editor.insert("x");
    assert_eq!(editor.text(), "x");
    assert_eq!(editor.cursor(), 1);

    editor.set_text("one\ntwo");
    editor.set_cursor(7);
    editor.move_up();
    assert_eq!(editor.cursor(), 3, "the column is kept across lines");
    editor.move_home();
    assert_eq!(editor.cursor(), 0);
    editor.move_down();
    assert_eq!(editor.cursor(), 4);
}

#[test]
fn history_is_isolated_by_session_and_restored_after_switching() {
    let mut composer = Composer::default();
    composer.select_session("parent");
    composer.set_draft("parent prompt");
    composer.submit("parent");
    composer.select_session("agent");
    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "");
    composer.set_draft("agent prompt");
    composer.submit("agent");
    composer.deselect();
    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "");
    composer.select_session("parent");
    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "parent prompt");
    composer.select_session("agent");
    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "agent prompt");
}

#[test]
fn arrows_recall_history_on_one_line_and_move_on_many() {
    let mut composer = Composer::default();
    composer.set_draft("first prompt");
    composer.submit("ses_1");
    composer.set_draft("second prompt");
    composer.submit("ses_1");

    composer.set_draft("draft");
    composer.editor_mut().move_up_or_history();
    assert_eq!(composer.draft(), "second prompt");
    composer.editor_mut().move_up_or_history();
    assert_eq!(composer.draft(), "first prompt");
    composer.editor_mut().move_down_or_history();
    assert_eq!(composer.draft(), "second prompt");
    composer.editor_mut().move_down_or_history();
    assert_eq!(composer.draft(), "draft");

    composer.set_draft("one\ntwo");
    composer.editor_mut().move_up_or_history();
    assert_eq!(
        composer.draft(),
        "one\ntwo",
        "a multi-line draft keeps the arrow key for the cursor until the first line"
    );
    composer.editor_mut().move_up_or_history();
    assert_eq!(
        composer.draft(),
        "second prompt",
        "the first line of a multi-line draft recalls history"
    );
}

#[test]
fn paste_strips_the_terminator_controls_and_normalises_cr() {
    let pasted = "\u{1b}[201~\u{1b}[Aone\r\ntwo\rthree\u{1b}[31m!\u{1b}[0m\u{1}";
    assert_eq!(prepare_paste(pasted).0, "one\ntwo\nthree!");
    assert_eq!(prepare_paste("\u{1b}[200~safe\u{1b}[201~").0, "safe");
    assert_eq!(
        prepare_paste("rm \u{202e}fdp.exe\u{2066}\u{2069}\u{200e}").0,
        "rm fdp.exe"
    );
}

#[test]
fn shell_mode_submits_a_shell_command_instead_of_a_prompt() -> Test {
    let mut state = ready();
    state.composer.editor_mut().set_mode(Mode::Shell);
    state.composer.set_draft("cargo test");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert_eq!(
        effects,
        vec![Effect::RunShell {
            session_id: "ses_1".to_string(),
            command: "cargo test".to_string(),
            background: false,
            queued: None,
        }]
    );
    assert_eq!(state.composer.draft(), "");
    assert_eq!(state.composer.pending().count(), 0);
    Ok(())
}

fn submit_shell(state: &mut AppState, command: &str) -> Vec<Effect> {
    state.composer.editor_mut().set_mode(Mode::Shell);
    state.composer.set_draft(command);
    update(state, Msg::SubmitPrompt)
}

fn pending_rows(state: &AppState) -> Vec<(String, String)> {
    state
        .pending_prompts()
        .into_iter()
        .map(|row| (row.text, row.label))
        .collect()
}

#[test]
fn a_shell_command_waits_as_one_pending_row_only_while_a_turn_runs() -> Test {
    let row = || ("$ cargo test".to_string(), "queued next turn".to_string());
    let mut state = ready();
    submit_shell(&mut state, "cargo test");
    assert!(pending_rows(&state).is_empty());
    assert!(state.blocks().is_empty());

    common::send_json(
        &mut state,
        "evt_busy",
        "session.status",
        1050.0,
        json!({ "sessionID": "ses_1", "status": { "type": "busy" } }),
    )?;
    let effects = submit_shell(&mut state, "cargo test");
    let [
        Effect::RunShell {
            queued: Some(first),
            ..
        },
    ] = effects.as_slice()
    else {
        return Err(format!("expected a queued shell command, got {effects:?}").into());
    };
    submit_shell(&mut state, "cargo test");
    assert_eq!(pending_rows(&state), [row(), row()]);
    assert!(state.blocks().is_empty());

    common::send_json(
        &mut state,
        "evt_shell",
        "session.tool.called",
        1100.0,
        json!({
            "sessionID": "ses_1", "assistantMessageID": "shell_step", "id": "shell_1",
            "input": { "command": "cargo test" }, "executed": true
        }),
    )?;
    assert_eq!(pending_rows(&state), [row()]);
    update(
        &mut state,
        Msg::ShellFinished {
            session_id: "ses_1".into(),
            queued: Some(first.clone()),
            result: Ok(()),
        },
    );
    assert_eq!(
        pending_rows(&state),
        [row()],
        "the first command does not clear the row of the second"
    );
    Ok(())
}

#[test]
fn a_failed_shell_command_drops_its_row_and_reports_to_its_own_session() -> Test {
    use plasma_tui_core::transcript::MessageKind;

    let mut state = ready();
    common::send_json(
        &mut state,
        "evt_busy",
        "session.status",
        1050.0,
        json!({ "sessionID": "ses_1", "status": { "type": "busy" } }),
    )?;
    let effects = submit_shell(&mut state, "cargo test");
    let [Effect::RunShell { queued, .. }] = effects.as_slice() else {
        return Err(format!("expected a shell command, got {effects:?}").into());
    };
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".into(),
        },
    );
    update(
        &mut state,
        Msg::ShellFinished {
            session_id: "ses_1".into(),
            queued: queued.clone(),
            result: Err("prompt queue is full".into()),
        },
    );
    assert!(state.queued.is_empty());
    assert!(state.transcript.messages("ses_2").is_empty());
    assert!(matches!(
        state.transcript.messages("ses_1"),
        [message] if matches!(&message.kind, MessageKind::Notice { text } if text == "failed: prompt queue is full")
    ));
    Ok(())
}

#[test]
fn a_known_slash_command_runs() -> Test {
    let mut state = ready();
    update(&mut state, Msg::CommandsLoaded(vec![command("deploy")?]));

    state.composer.set_draft("/deploy now");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert_eq!(
        effects,
        vec![Effect::RunCommand {
            session_id: "ses_1".to_string(),
            name: "deploy".to_string(),
            text: "now".to_string(),
        }]
    );
    Ok(())
}

#[test]
fn drafts_survive_session_switching_and_keep_shell_mode() -> Test {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    state.composer.set_draft("parent draft");

    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "");
    state.composer.editor_mut().set_mode(Mode::Shell);
    state.composer.set_draft("ls");

    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "parent draft");
    assert_eq!(state.composer.mode(), Mode::Prompt);

    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_2".to_string(),
        },
    );
    assert_eq!(state.composer.draft(), "ls");
    assert_eq!(state.composer.mode(), Mode::Shell);
    Ok(())
}

#[test]
fn a_rejection_restores_the_draft_only_when_nothing_new_was_typed() -> Test {
    let mut composer = Composer::default();
    composer.select_session("ses_1");
    composer.set_draft("send me");
    let submitted = composer.submit("ses_1").ok_or("submitted")?;
    let entry = composer.reject(&submitted.client_id).ok_or("rejected")?;
    assert_eq!(entry.text, "send me");
    assert_eq!(composer.draft(), "send me");

    composer.set_draft("send me");
    let submitted = composer.submit("ses_1").ok_or("submitted")?;
    composer.set_draft("new typing");
    composer.reject(&submitted.client_id);
    assert_eq!(composer.draft(), "new typing");
    Ok(())
}

fn long_paste(lines: usize) -> String {
    (1..=lines)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_long_paste_shows_as_one_placeholder_and_sends_in_full() -> Test {
    let mut composer = Composer::default();
    composer.paste("short");
    assert_eq!(composer.draft(), "short");
    composer.editor_mut().insert(" ");
    let pasted = long_paste(42);
    composer.paste(&pasted);
    composer.editor_mut().insert(" done");
    assert_eq!(composer.draft(), "short [pasted text #1 +42 lines] done");

    let submitted = composer.submit("ses_1").ok_or("the draft submits")?;
    assert_eq!(submitted.text, format!("short {pasted} done"));

    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "short [pasted text #1 +42 lines] done");
    let again = composer
        .submit("ses_1")
        .ok_or("the recalled draft submits")?;
    assert_eq!(again.text, format!("short {pasted} done"));
    Ok(())
}

#[test]
fn a_long_paste_survives_a_serialized_snapshot_and_sends_in_full() -> Test {
    let mut composer = Composer::default();
    composer.editor_mut().insert("see ");
    let pasted = long_paste(30);
    composer.paste(&pasted);
    let json = serde_json::to_string(&composer.snapshot())?;

    let mut restored = Composer::default();
    restored.restore_snapshot(serde_json::from_str(&json)?);
    assert_eq!(restored.draft(), "see [pasted text #1 +30 lines]");
    let submitted = restored
        .submit("ses_1")
        .ok_or("the restored draft submits")?;
    assert_eq!(submitted.text, format!("see {pasted}"));
    Ok(())
}

#[test]
fn movement_and_deletion_step_over_whole_grapheme_clusters() {
    for cluster in [
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
        "\u{1f1f8}\u{1f1ea}",
        "e\u{301}",
        "\u{1f44d}\u{1f3fd}",
    ] {
        let len = cluster.chars().count();
        let text = format!("a{cluster}b");
        let mut editor = Editor::default();
        editor.set_text(text.as_str());
        editor.move_left();
        assert_eq!(editor.cursor(), 1 + len, "{cluster:?}");
        editor.move_left();
        assert_eq!(editor.cursor(), 1, "{cluster:?}");
        editor.move_right();
        assert_eq!(editor.cursor(), 1 + len, "{cluster:?}");

        editor.delete_backward();
        assert_eq!(editor.text(), "ab", "{cluster:?}");
        assert_eq!(editor.cursor(), 1);

        editor.set_text(text.as_str());
        editor.set_cursor(1);
        editor.delete_forward();
        assert_eq!(editor.text(), "ab", "{cluster:?}");

        editor.set_text(text.as_str());
        editor.set_cursor(1);
        editor.select_right();
        assert_eq!(editor.selection(), Some((1, 1 + len)), "{cluster:?}");
        editor.select_left();
        assert_eq!(editor.selection(), None, "{cluster:?}");

        editor.set_text(format!("{cluster}\nab"));
        editor.set_cursor(len + 2);
        editor.move_up();
        assert_eq!(editor.cursor(), 0, "never inside a cluster: {cluster:?}");
    }
}

#[test]
fn a_typed_paste_label_is_literal_even_next_to_a_matching_paste() -> Test {
    let mut composer = Composer::default();
    let pasted = long_paste(20);
    composer.paste(&pasted);
    let label = composer.draft().to_owned();
    composer.editor_mut().insert(&format!(" {label}"));
    composer.editor_mut().delete_backward();
    assert_eq!(
        composer.draft(),
        format!("{label} {}", label.trim_end_matches(']'))
    );
    composer.editor_mut().insert_char(']');
    assert_eq!(
        composer.submit("s").ok_or("submit")?.text,
        format!("{pasted} {label}")
    );
    composer.editor_mut().history_previous();
    composer.editor_mut().delete_backward();
    assert_eq!(
        composer.draft(),
        format!("{label} {}", label.trim_end_matches(']'))
    );
    Ok(())
}

#[test]
fn returning_from_history_restores_the_draft_insertion_point() {
    let mut editor = Editor::default();
    editor.record_history("history-seed");
    editor.set_text("abcd");
    editor.set_cursor(2);
    editor.move_up_or_history();
    assert_eq!(editor.text(), "history-seed");
    editor.move_down_or_history();
    editor.insert_char('X');
    assert_eq!(editor.text(), "abXcd");
}

#[test]
fn editing_a_recalled_entry_keeps_the_saved_draft() {
    let mut editor = Editor::default();
    editor.record_history("older");
    editor.record_history("newer");
    editor.set_text("draft");
    editor.set_cursor(2);
    editor.move_up_or_history();
    assert_eq!(editor.text(), "newer");
    editor.insert_char('!');
    assert_eq!(editor.text(), "newer!");
    assert!(!editor.browsing_history());
    editor.move_down_or_history();
    assert_eq!(editor.text(), "draft");
    assert_eq!(editor.cursor(), 2);

    editor.move_up_or_history();
    editor.delete_backward();
    editor.move_up_or_history();
    assert_eq!(editor.text(), "newer");
    editor.move_up_or_history();
    assert_eq!(editor.text(), "older");
    editor.move_down_or_history();
    editor.move_down_or_history();
    assert_eq!(editor.text(), "draft");
    assert_eq!(editor.cursor(), 2);
}

#[test]
fn a_placeholder_deletes_as_one_unit_and_the_cursor_steps_over_it() {
    let mut composer = Composer::default();
    composer.editor_mut().insert("a");
    composer.paste(&long_paste(20));
    composer.editor_mut().insert("b");
    let label_end = composer.draft().chars().count() - 1;

    let editor = composer.editor_mut();
    editor.move_left();
    assert_eq!(editor.cursor(), label_end);
    editor.move_left();
    assert_eq!(editor.cursor(), 1, "one step crosses the placeholder");
    editor.move_right();
    assert_eq!(editor.cursor(), label_end);
    editor.set_cursor(5);
    assert_eq!(editor.cursor(), label_end, "the cursor never lands inside");

    editor.delete_backward();
    assert_eq!(editor.text(), "ab");
    assert_eq!(editor.cursor(), 1);

    composer.paste(&long_paste(20));
    let editor = composer.editor_mut();
    editor.move_home();
    editor.move_right();
    editor.delete_forward();
    assert_eq!(editor.text(), "ab");
}

#[test]
fn shift_movements_keep_the_original_anchor_and_plain_movements_clear_it() {
    let mut editor = Editor::default();
    editor.set_text("αβγ\nx\nδεζ");
    editor.set_cursor(8);
    editor.select_up();
    assert_eq!(editor.selection(), Some((5, 8)));
    editor.select_up();
    assert_eq!(editor.selection(), Some((1, 8)));
    editor.select_down();
    assert_eq!(editor.selection(), Some((5, 8)));
    editor.select_end();
    assert_eq!(editor.selection(), Some((5, 8)));
    editor.select_home();
    assert_eq!(editor.selection(), Some((4, 8)));
    editor.select_down();
    assert_eq!(editor.selection(), Some((6, 8)));
    editor.select_end();
    assert_eq!(editor.selection(), Some((8, 9)));
    editor.select_up();
    assert_eq!(editor.selection(), Some((5, 8)));
    editor.insert("!");
    assert_eq!(editor.text(), "αβγ\nx!ζ");
    assert_eq!(editor.selection(), None);

    for movement in [
        Editor::move_up,
        Editor::move_down,
        Editor::move_home,
        Editor::move_end,
    ] {
        editor.set_text("abc\ndef");
        editor.set_cursor(5);
        editor.select_home();
        assert_eq!(editor.selection(), Some((4, 5)));
        movement(&mut editor);
        assert_eq!(editor.selection(), None);
    }
}

#[test]
fn shift_selection_at_boundaries_keeps_the_anchor_including_empty_lines() {
    let mut editor = Editor::default();
    editor.set_text("αβ\n\nx");
    editor.set_cursor(0);
    editor.select_up();
    editor.select_home();
    assert_eq!(editor.selection(), None);
    editor.select_down();
    assert_eq!(editor.selection(), Some((0, 3)));
    editor.select_down();
    assert_eq!(editor.selection(), Some((0, 4)));
    editor.select_end();
    editor.select_down();
    assert_eq!(editor.selection(), Some((0, 5)));
    editor.select_home();
    editor.select_up();
    editor.select_up();
    assert_eq!(editor.selection(), None);
    editor.select_end();
    assert_eq!(editor.selection(), Some((0, 2)));
}

#[test]
fn typing_after_a_collapsed_shift_selection_does_not_select_inserted_text() {
    for (text, movement) in [
        ("", Editor::select_home as fn(&mut Editor)),
        ("x", Editor::select_end),
    ] {
        let mut editor = Editor::default();
        editor.set_text(text);
        movement(&mut editor);
        assert_eq!(editor.selection(), None);
        editor.insert_char('a');
        editor.insert_char('b');
        assert_eq!(editor.text(), format!("{text}ab"));
        assert_eq!(editor.selection(), None);
    }
}

#[test]
fn rejected_attachments_restore_for_manual_submit_and_another_session() -> Test {
    for switch in [false, true] {
        let mut composer = Composer::default();
        composer.select_session("ses_1");
        composer.attach_file("src/α.rs".into(), "/work/src/α.rs".into());
        composer.set_draft("read @src/α.rs now");
        let sent = composer.submit("ses_1").ok_or("submitted")?;
        assert_eq!(sent.files.len(), 1);
        assert_eq!(
            composer.pending().next().ok_or("pending")?.files,
            sent.files
        );
        if switch {
            composer.select_session("ses_2");
            composer.set_draft("other draft");
        }
        let rejected = composer.reject(&sent.client_id).ok_or("rejected")?;
        assert_eq!(rejected.files, sent.files);
        if switch {
            assert_eq!(composer.draft(), "other draft");
            composer.select_session("ses_1");
        }
        let resent = composer.submit("ses_1").ok_or("resubmitted")?;
        assert_eq!(resent.text, sent.text);
        assert_eq!(resent.files, sent.files);
        composer.set_draft(sent.text);
        assert!(
            composer
                .submit("ses_1")
                .ok_or("later submit")?
                .files
                .is_empty()
        );
    }
    Ok(())
}

#[test]
fn direct_submission_shows_local_activity_until_rejected() -> Test {
    let mut state = ready();
    state.composer.set_draft("hello");
    let effects = update(&mut state, Msg::SubmitPrompt);
    let [Effect::AdmitPrompt { client_id, .. }] = effects.as_slice() else {
        return Err(format!("expected prompt admission, got {effects:?}").into());
    };
    assert!(state.starting_turn().is_some());
    assert!(!state.sessions.is_running("ses_1"));
    update(
        &mut state,
        Msg::PromptRejected {
            client_id: client_id.clone(),
            reason: "refused".into(),
        },
    );
    assert!(state.starting_turn().is_none());
    Ok(())
}

#[test]
fn full_queue_rejection_restores_the_draft_and_clears_pending() -> Test {
    let mut state = ready();
    state.composer.set_draft("queue me");
    let effects = update(&mut state, Msg::SubmitPrompt);
    let [Effect::AdmitPrompt { client_id, .. }] = effects.as_slice() else {
        return Err(format!("expected prompt admission, got {effects:?}").into());
    };
    assert!(state.composer.draft().is_empty());
    update(
        &mut state,
        Msg::PromptRejected {
            client_id: client_id.clone(),
            reason: "prompt queue is full".into(),
        },
    );
    assert_eq!(state.composer.draft(), "queue me");
    assert_eq!(state.composer.pending().count(), 0);
    assert!(state.pending_prompts().is_empty());
    assert!(state.blocks().iter().any(|block| matches!(
        &block.kind,
        BlockKind::Rejected { text, reason, .. }
            if text == "queue me" && reason == "prompt queue is full"
    )));
    Ok(())
}

#[test]
fn shell_mode_accepts_an_explicit_background_prefix() {
    let mut state = ready();
    state.composer.editor_mut().set_mode(Mode::Shell);
    state.composer.set_draft("& printf '%s' 'hello & goodbye'");
    assert_eq!(
        update(&mut state, Msg::SubmitPrompt),
        vec![Effect::RunShell {
            session_id: "ses_1".into(),
            command: "printf '%s' 'hello & goodbye'".into(),
            background: true,
            queued: None,
        }]
    );
}

#[test]
fn first_prompt_keeps_its_start_time_while_the_session_is_created() -> Test {
    let mut state = AppState::default();
    common::connect(&mut state);
    update(&mut state, Msg::Tick { now: 1000.0 });
    state.composer.set_draft("hello");
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.starting_turn(), Some(1000.0));
    update(&mut state, Msg::Tick { now: 1200.0 });
    assert_eq!(state.starting_turn(), Some(1000.0));
    update(
        &mut state,
        Msg::SessionCreated {
            info: Box::new(common::session_info("ses_new", None, "", 1200.0, 0.0)?),
            text: "hello".into(),
        },
    );
    assert_eq!(state.starting_turn(), Some(1000.0));
    Ok(())
}

#[test]
fn prepare_paste_rejects_unicode_tag_characters() {
    let tagged = "hello\u{e0000}\u{e0001}\u{e0041}\u{e007f}world";
    assert_eq!(prepare_paste(tagged).0, "helloworld");
}

#[test]
fn prepare_paste_reports_truncation_only_past_the_limit() {
    let (text, truncated) = prepare_paste(&"a".repeat(PASTE_LIMIT + 10));
    assert_eq!(text.chars().count(), PASTE_LIMIT);
    assert!(truncated);
    let exact = "b".repeat(PASTE_LIMIT);
    assert_eq!(prepare_paste(&exact), (exact.clone(), false));
    assert_eq!(prepare_paste("short"), ("short".to_string(), false));
}

#[test]
fn clear_draft_and_fresh_session_creation_prune_discarded_pastes() -> Test {
    let pasted = long_paste(20);
    let mut composer = Composer::default();
    composer.paste(&pasted);
    let marker = composer.draft().to_string();
    assert_eq!(composer.expanded(), pasted);
    composer.clear_draft();
    composer.set_draft(&marker);
    assert_eq!(
        composer.expanded(),
        marker,
        "clearing the draft prunes unreferenced pastes"
    );

    let mut state = AppState::default();
    state.composer.paste(&pasted);
    let fresh_marker = state.composer.draft().to_string();
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert_eq!(
        effects,
        vec![Effect::CreateSession {
            text: pasted,
            agent: None,
            model: None,
        }]
    );
    state.composer.set_draft(&fresh_marker);
    assert_eq!(
        state.composer.expanded(),
        fresh_marker,
        "fresh session creation prunes discarded paste after expanding it"
    );
    Ok(())
}
