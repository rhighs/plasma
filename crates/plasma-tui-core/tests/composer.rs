//! The multiline editor, paste rules, history, shell mode and drafts.

mod common;

use common::{Test, ready};
use plasma_protocol::CommandInfo;
use plasma_tui_core::{
    AppState, Composer, Editor, Effect, Mode, Msg, PASTE_CHARS, PASTE_LIMIT, placeholders,
    prepare_paste, update,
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
    assert!(!submitted.shell);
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
    assert_eq!(editor.selected_text().as_deref(), Some(" "));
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
fn select_all_covers_every_line_and_the_next_edit_replaces_it() {
    let mut editor = Editor::default();
    editor.select_all();
    assert_eq!(
        editor.selection(),
        None,
        "an empty draft has nothing to select"
    );

    editor.set_text("one\ntwo\nthree");
    editor.set_cursor(2);
    editor.select_all();
    assert_eq!(editor.selection(), Some((0, 13)));
    assert_eq!(editor.selected_text().as_deref(), Some("one\ntwo\nthree"));
    assert!(editor.delete_selection());
    assert!(editor.is_empty());
    assert_eq!(editor.cursor(), 0);

    editor.set_text("alpha\nbeta");
    editor.select_all();
    editor.insert("x");
    assert_eq!(editor.text(), "x");

    editor.set_text("alpha\nbeta");
    editor.select_all();
    editor.move_left();
    assert_eq!(
        editor.selection(),
        None,
        "an arrow key collapses the selection"
    );
    assert_eq!(editor.text(), "alpha\nbeta");
}

#[test]
fn history_steps_through_submissions_and_restores_the_draft() {
    let mut composer = Composer::default();
    composer.set_draft("alpha");
    composer.submit("ses_1");
    composer.set_draft("beta");
    composer.submit("ses_1");

    composer.set_draft("typing");
    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "beta");
    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "alpha");
    composer.editor_mut().history_next();
    assert_eq!(composer.draft(), "beta");
    composer.editor_mut().history_next();
    assert_eq!(composer.draft(), "typing");
    assert_eq!(composer.editor().history().len(), 2);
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
fn submit_text_records_history_for_its_target_session() {
    let mut composer = Composer::default();
    composer.select_session("agent");
    composer.submit_text("parent", "first prompt".into());
    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "");
    composer.select_session("parent");
    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "first prompt");
}

#[test]
fn rejection_after_switch_restores_only_the_original_session() -> Test {
    let mut composer = Composer::default();
    composer.select_session("parent");
    composer.set_draft("parent prompt");
    let submitted = composer.submit("parent").ok_or("submitted")?;
    composer.select_session("agent");
    composer.reject(&submitted.client_id);
    assert_eq!(composer.draft(), "");
    composer.select_session("parent");
    assert_eq!(composer.draft(), "parent prompt");
    Ok(())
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
fn history_skips_an_immediate_duplicate() {
    let mut composer = Composer::default();
    composer.set_draft("same");
    composer.submit("ses_1");
    composer.set_draft("same");
    composer.submit("ses_1");
    assert_eq!(composer.editor().history(), ["same"]);
}

#[test]
fn paste_strips_the_terminator_controls_and_normalises_cr() {
    let pasted = "\u{1b}[201~one\r\ntwo\rthree\u{1b}[31m!\u{1b}[0m\u{1}";
    assert_eq!(prepare_paste(pasted), "one\ntwo\nthree!");
    assert_eq!(prepare_paste("\u{1b}[200~safe\u{1b}[201~"), "safe");
    assert_eq!(
        prepare_paste("rm \u{202e}fdp.exe\u{2066}\u{2069}\u{200e}"),
        "rm fdp.exe"
    );
}

#[test]
fn paste_is_capped() {
    let long = "a".repeat(PASTE_LIMIT.saturating_add(64));
    let cleaned = prepare_paste(&long);
    assert_eq!(cleaned.chars().count(), PASTE_LIMIT);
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
        }]
    );
    assert_eq!(state.composer.draft(), "");
    assert_eq!(state.composer.outbox_len(), 0);
    Ok(())
}

#[test]
fn a_known_slash_command_runs_and_an_unknown_one_is_marked() -> Test {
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

    state.composer.set_draft("/nope with args");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert!(effects.is_empty(), "an unknown command is never sent");
    assert_eq!(
        state.composer.draft(),
        "/nope with args",
        "the operator keeps the text to fix it"
    );
    let notice = state.notice.as_ref().ok_or("unknown commands are marked")?;
    assert!(notice.text.contains("unknown command /nope"));
    Ok(())
}

#[test]
fn a_double_slash_is_not_a_command() -> Test {
    let mut state = ready();
    state.composer.set_draft("//tmp/app");
    let effects = update(&mut state, Msg::SubmitPrompt);
    assert_eq!(effects.len(), 1);
    assert!(matches!(effects[0], Effect::AdmitPrompt { .. }));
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
    assert_eq!(composer.draft(), "short [Pasted text #1 +42 lines] done");

    let submitted = composer.submit("ses_1").ok_or("the draft submits")?;
    assert_eq!(submitted.text, format!("short {pasted} done"));

    composer.editor_mut().history_previous();
    assert_eq!(composer.draft(), "short [Pasted text #1 +42 lines] done");
    let again = composer
        .submit("ses_1")
        .ok_or("the recalled draft submits")?;
    assert_eq!(again.text, format!("short {pasted} done"));
    Ok(())
}

#[test]
fn a_long_single_line_paste_counts_its_characters() {
    let mut composer = Composer::default();
    composer.paste(&"x".repeat(PASTE_CHARS + 1));
    assert_eq!(
        composer.draft(),
        format!("[Pasted text #1 +{} chars]", PASTE_CHARS + 1)
    );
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
fn a_shell_command_and_unknown_placeholders_are_left_as_typed() {
    let mut composer = Composer::default();
    composer.set_draft("echo [Pasted text #9 +3 lines]");
    assert_eq!(
        composer.take_for_command().as_deref(),
        Some("echo [Pasted text #9 +3 lines]")
    );
    composer.paste(&long_paste(11));
    assert_eq!(composer.take_for_command(), Some(long_paste(11)));
    assert_eq!(
        placeholders("[Pasted text #2 +5 lines] [Pasted text #x]").len(),
        1
    );
}
