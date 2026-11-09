//! Expanding a `write` call: what it wrote, its diff when it overwrote, the
//! caps, and the keyboard toggle that expands every call.

mod common;

use common as fixture;
use plasma_protocol::{AssistantPart, MessageTime, ToolContent, ToolState};
use plasma_tui::keys::{Action, KeyContext, KeyMap, KeyState};
use plasma_tui::layout::{StatusInput, status_line};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Fold, Renderer};
use plasma_tui_core::BlockKind;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};

const TIERS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];

fn text_of(lines: &[ratatui::text::Line<'static>]) -> String {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn write_call(input: Value, patch: Value) -> AssistantPart {
    AssistantPart::Tool {
        id: "call_w".to_string(),
        name: "write".to_string(),
        executed: Some(true),
        state: ToolState::Completed {
            input,
            content: vec![ToolContent::Text {
                text: "wrote src/a.rs (12 lines)".to_string(),
            }],
            metadata: Some(json!({ "exit": null, "patch": patch })),
        },
        time: MessageTime {
            created: 1_200.0,
            completed: Some(1_500.0),
        },
    }
}

fn added_patch(name: &str, lines: usize) -> String {
    let body: String = (1..=lines).map(|n| format!("+line {n}\n")).collect();
    format!("--- {name}\n+++ {name}\n@@ -0,0 +1,{lines} @@\n{body}")
}

fn render(part: AssistantPart, open: bool, tier: ColorTier, glyphs: GlyphTier) -> String {
    render_run(part, open, tier, glyphs).unwrap_or_else(|| "no tool run".to_string())
}

fn render_run(
    part: AssistantPart,
    open: bool,
    tier: ColorTier,
    glyphs: GlyphTier,
) -> Option<String> {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant("msg_a", 1_100.0, 2_500.0, vec![part])],
    );
    let blocks = state.blocks();
    let block = blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::ToolRun(_)))?;
    let mut renderer = Renderer::new(Theme::new(tier, glyphs, true));
    if open {
        renderer.toggle(Fold::Call("call_w".to_string()));
    }
    Some(text_of(&renderer.render_item(
        transcript::Item::Block(block),
        5_000.0,
        80,
    )))
}

#[test]
fn a_collapsed_write_previews_eight_lines_and_counts_the_rest() {
    let part = write_call(
        json!({ "path": "src/a.rs", "content": "x" }),
        json!(added_patch("/work/src/a.rs", 12)),
    );
    for tier in TIERS {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let out = render(part.clone(), false, tier, glyphs);
            assert!(out.contains("src/a.rs"), "{out}");
            assert!(out.contains("+12"), "{out}");
            assert!(out.contains("line 8"), "{out}");
            assert!(!out.contains("line 9"), "{out}");
            assert!(out.contains("4 more lines"), "{out}");
            assert!(!out.contains("new file"), "{out}");
        }
    }
}

#[test]
fn an_expanded_new_file_shows_what_was_written() {
    let part = write_call(
        json!({ "path": "src/a.rs", "content": "x" }),
        json!(added_patch("/work/src/a.rs", 12)),
    );
    for tier in TIERS {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let out = render(part.clone(), true, tier, glyphs);
            assert!(out.contains("new file"), "{out}");
            assert!(out.contains("line 1"), "{out}");
            assert!(out.contains("line 12"), "{out}");
        }
    }
}

#[test]
fn an_overwrite_expands_to_a_diff_against_the_old_content() {
    let patch = "--- /w/a.rs\n+++ /w/a.rs\n@@ -1,3 +1,3 @@\n keep\n-old line\n+new line\n tail\n";
    let part = write_call(json!({ "path": "src/a.rs", "content": "x" }), json!(patch));
    let out = render(part, true, ColorTier::TrueColor, GlyphTier::Blocks);
    assert!(out.contains("old line"), "{out}");
    assert!(out.contains("new line"), "{out}");
    assert!(out.contains("keep"), "{out}");
    assert!(!out.contains("new file"), "{out}");
}

#[test]
fn long_content_stops_at_the_cap_with_a_tail_row() {
    let part = write_call(
        json!({ "path": "src/a.rs", "content": "x" }),
        json!(added_patch("/w/a.rs", 260)),
    );
    let out = render(part, true, ColorTier::TrueColor, GlyphTier::Blocks);
    assert!(out.contains("line 199"), "{out}");
    assert!(!out.contains("line 200"), "{out}");
    assert!(out.contains("61 more lines"), "{out}");
}

#[test]
fn a_huge_write_shows_its_size_not_its_content() {
    let big = format!(
        "--- /w/a.rs\n+++ /w/a.rs\n@@ -0,0 +1,1 @@\n+{}\n",
        "x".repeat(1_100_000)
    );
    let part = write_call(json!({ "path": "src/a.rs", "content": "x" }), json!(big));
    let out = render(part, true, ColorTier::TrueColor, GlyphTier::Blocks);
    assert!(out.contains("too large to show"), "{out}");
    assert!(!out.contains("xxxxxxxx"), "{out}");
}

#[test]
fn escape_sequences_in_written_content_never_reach_a_cell() {
    let patch = "--- /w/a.rs\n+++ /w/a.rs\n@@ -0,0 +1,1 @@\n+\u{1b}]52;c;SGVsbG8=\u{07}red\u{1b}[31m\u{9b}\n";
    let part = write_call(json!({ "path": "src/a.rs", "content": "x" }), json!(patch));
    let out = render(part, true, ColorTier::TrueColor, GlyphTier::Blocks);
    assert!(out.contains("red"), "{out}");
    assert!(
        !out.chars()
            .any(|ch| ch == '\u{1b}' || ch == '\u{7}' || ch == '\u{9b}'),
        "{out:?}"
    );
}

#[test]
fn expand_all_opens_every_call_without_a_click_and_status_says_so() -> Result<(), String> {
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant(
            "msg_a",
            1_100.0,
            2_500.0,
            vec![write_call(
                json!({ "path": "src/a.rs", "content": "x" }),
                json!(added_patch("/w/a.rs", 12)),
            )],
        )],
    );
    let blocks = state.blocks();
    let block = blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::ToolRun(_)))
        .ok_or("tool run")?;
    let mut renderer = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true));
    let before = text_of(&renderer.render_item(transcript::Item::Block(block), 5_000.0, 80));
    assert!(!before.contains("line 12"), "{before}");
    renderer.set_expand_all(true);
    let after = text_of(&renderer.render_item(transcript::Item::Block(block), 5_000.0, 80));
    assert!(after.contains("line 12"), "{after}");
    renderer.set_expand_all(false);
    let folded = text_of(&renderer.render_item(transcript::Item::Block(block), 5_000.0, 80));
    assert!(!folded.contains("line 12"), "{folded}");

    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let on = StatusInput {
        expanded: true,
        ..StatusInput::default()
    };
    let line = status_line(&on, 80, theme);
    assert!(text_of(&[line]).contains("calls expanded"));
    let off = status_line(&StatusInput::default(), 80, theme);
    assert!(!text_of(&[off]).contains("calls expanded"));
    Ok(())
}

#[test]
fn ctrl_o_toggles_expansion_and_rebinds_through_its_id() -> Result<(), Box<dyn std::error::Error>> {
    let mut state = KeyState::default();
    let event = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
    assert_eq!(
        state.dispatch(event, &KeyMap::default(), &KeyContext::idle()),
        Some(Action::ToggleExpand)
    );
    assert!(plasma_tui::keys::bound_ids().contains(&"transcript.expand"));
    let config =
        plasma_tui_core::CliConfig::parse(r#"{ "keybinds": { "transcript.expand": "none" } }"#)?;
    assert_ne!(
        state.dispatch(event, &KeyMap::from_config(&config), &KeyContext::idle()),
        Some(Action::ToggleExpand)
    );
    Ok(())
}
