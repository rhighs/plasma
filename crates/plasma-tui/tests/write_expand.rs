//! Expanding a `write` call: what it wrote, its diff when it overwrote, the
//! caps, and the toggle that expands every call.

mod common;

use common as fixture;
use plasma_protocol::{AssistantPart, MessageTime, ToolContent, ToolState};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Fold, Renderer};
use plasma_tui_core::BlockKind;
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
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![fixture::assistant("msg_a", 1_100.0, 2_500.0, vec![part])],
    );
    let blocks = state.blocks();
    let Some(block) = blocks
        .iter()
        .find(|block| matches!(block.kind, BlockKind::ToolRun(_)))
    else {
        return "no tool run".to_string();
    };
    let mut renderer = Renderer::new(Theme::new(tier, glyphs, true));
    if open {
        renderer.toggle(Fold::Call("call_w".to_string()));
    }
    text_of(&renderer.render_item(transcript::Item::Block(block), 5_000.0, 80))
}

#[test]
fn a_new_file_previews_eight_lines_and_expands_to_all_in_every_tier() {
    let part = write_call(
        json!({ "path": "src/a.rs", "content": "x" }),
        json!(added_patch("/work/src/a.rs", 12)),
    );
    for tier in TIERS {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let out = render(part.clone(), false, tier, glyphs);
            assert!(out.contains("src/a.rs") && out.contains("+12"), "{out}");
            assert!(out.contains("line 8") && !out.contains("line 9"), "{out}");
            assert!(out.contains("4 more lines"), "{out}");
            let out = render(part.clone(), true, tier, glyphs);
            assert!(out.contains("new file") && out.contains("line 12"), "{out}");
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
fn long_content_stops_at_the_cap_and_a_huge_write_shows_only_its_size() {
    let part = write_call(
        json!({ "path": "src/a.rs", "content": "x" }),
        json!(added_patch("/w/a.rs", 260)),
    );
    let out = render(part, true, ColorTier::TrueColor, GlyphTier::Blocks);
    assert!(
        out.contains("line 199") && !out.contains("line 200"),
        "{out}"
    );
    assert!(out.contains("61 more lines"), "{out}");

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
fn expand_all_opens_every_call_without_a_click() -> Result<(), String> {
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
    for on in [false, true, false] {
        renderer.set_expand_all(on);
        let out = text_of(&renderer.render_item(transcript::Item::Block(block), 5_000.0, 80));
        assert_eq!(out.contains("line 12"), on, "{out}");
    }
    Ok(())
}
