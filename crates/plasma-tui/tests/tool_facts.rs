mod common;

use common as fixture;
use plasma_protocol::AssistantPart;
use plasma_tui::runtime::fullscreen_tail;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::AppState;
use serde_json::{Value, json};
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn theme(colors: ColorTier, glyphs: GlyphTier) -> Theme {
    Theme::new(colors, glyphs, false)
}

fn rows(call: AssistantPart, expand: bool, width: u16, theme: Theme) -> String {
    let mut state: AppState = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant("msg_a", 1.0, 2.0, vec![call])],
    );
    let mut renderer = Renderer::new(theme);
    renderer.set_expand_all(expand);
    fullscreen_tail(&mut renderer, &mut state, 5_000.0, width, 40, theme)
        .lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

fn shell(failed: bool, output: &str, metadata: Value) -> AssistantPart {
    fixture::tool_with_facts(
        "call",
        "shell",
        json!({"command": "make check"}),
        failed,
        output,
        metadata,
    )
}

fn all_tiers() -> impl Iterator<Item = Theme> {
    [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ]
    .into_iter()
    .flat_map(|colors| [GlyphTier::Blocks, GlyphTier::Ascii].map(|glyphs| theme(colors, glyphs)))
}

#[test]
fn a_shell_row_says_how_the_command_ended_from_typed_facts() {
    for theme in all_tiers() {
        let nonzero = rows(
            shell(true, "boom\nExit code: 2", json!({"exit": 2})),
            false,
            80,
            theme,
        );
        assert!(nonzero.contains("exit 2"), "{nonzero}");
        let signal = rows(
            shell(
                true,
                "x\nExit code: killed by SIGKILL",
                json!({"signal": 9, "exit": null}),
            ),
            false,
            80,
            theme,
        );
        assert!(signal.contains("signal 9"), "{signal}");
        let timeout = rows(
            shell(true, "before", json!({"timed_out": true})),
            false,
            80,
            theme,
        );
        assert!(timeout.contains("timed out"), "{timeout}");
        assert!(
            !timeout.contains("exit"),
            "no invented exit code: {timeout}"
        );
        let ok = rows(
            shell(false, "fine\nExit code: 0", json!({"exit": 0})),
            false,
            80,
            theme,
        );
        assert!(!ok.contains("exit") && ok.contains("make check"), "{ok}");
        let inspected = rows(
            shell(false, "fine\nExit code: 0", json!({"exit": 0})),
            true,
            80,
            theme,
        );
        assert!(inspected.contains("exit 0"), "{inspected}");
    }
}

#[test]
fn a_background_launch_is_not_shown_as_a_finished_command() {
    for theme in all_tiers() {
        let launched = rows(
            shell(
                false,
                "started task task_1; you will be notified when it exits",
                json!({"task_id": "task_1"}),
            ),
            false,
            80,
            theme,
        );
        assert!(launched.contains("started in background"), "{launched}");
        assert!(!launched.contains("· exit"), "{launched}");
    }
}

#[test]
fn producer_truncation_is_not_display_folding() {
    let output = (0..12)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    for theme in all_tiers() {
        let truncated = json!({"exit": 0, "truncated": true, "omitted_bytes": 2048});
        let collapsed = rows(shell(false, &output, truncated.clone()), false, 80, theme);
        assert!(collapsed.contains("truncated"), "{collapsed}");
        assert!(
            collapsed.contains("more lines"),
            "display folding says so: {collapsed}"
        );
        let expanded = rows(shell(false, &output, truncated), true, 80, theme);
        assert!(
            expanded.contains("output truncated by the tool (2048 bytes omitted)"),
            "{expanded}"
        );
        let folded_only = rows(
            shell(false, &output, json!({"exit": 0, "truncated": false})),
            false,
            80,
            theme,
        );
        assert!(!folded_only.contains("truncated"), "{folded_only}");
        assert!(folded_only.contains("more lines"));
    }
}

#[test]
fn an_empty_successful_search_says_no_matches_but_an_error_does_not() {
    let grep = |failed: bool, output: &str, metadata: Value| {
        fixture::tool_with_facts(
            "call",
            "grep",
            json!({"pattern": "needle"}),
            failed,
            output,
            metadata,
        )
    };
    for theme in all_tiers() {
        let none = rows(
            grep(false, "", json!({"no_matches": true, "truncated": false})),
            false,
            80,
            theme,
        );
        assert!(none.contains("no matches"), "{none}");
        let bad = rows(grep(true, "invalid regex: (", json!({})), false, 80, theme);
        assert!(
            !bad.contains("no matches") && bad.contains("invalid regex"),
            "{bad}"
        );
        let prose = rows(
            grep(false, "No matches found", Value::Null),
            false,
            80,
            theme,
        );
        assert!(
            !prose.contains("· no matches"),
            "prose is not a fact: {prose}"
        );
    }
}

#[test]
fn old_events_without_facts_keep_their_text_derived_exit_and_claim_nothing_else() {
    for theme in all_tiers() {
        let old = rows(
            shell(false, "boom\nExit code: 7", Value::Null),
            false,
            80,
            theme,
        );
        assert!(old.contains("exit 7"), "{old}");
        assert!(
            !old.contains("truncated") && !old.contains("timed out"),
            "{old}"
        );
    }
}

#[test]
fn tags_fit_and_wrap_at_narrow_widths() {
    for theme in all_tiers() {
        for width in [24u16, 40, 80] {
            let text = rows(
                shell(true, "x", json!({"timed_out": true, "truncated": true})),
                false,
                width,
                theme,
            );
            assert!(
                text.lines()
                    .all(|line| plasma_tui::layout::measure(line) <= usize::from(width)),
                "{width}: {text}"
            );
        }
    }
}
