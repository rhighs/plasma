//! The `cascade` keyword, the workflow permission ask, the run row and the
//! run notes, in every colour tier and both glyph tiers.

mod common;

use common as fixture;
use plasma_protocol::{PermissionRequest, TaskStatus};
use plasma_tui::composer;
use plasma_tui::overlays::permission;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{Block, BlockId, BlockKind, ToolCall, ToolRunBlock, ToolStatus};
use ratatui::style::{Color, Modifier};
use ratatui::text::{Line, Span};
use std::sync::Arc;

type Test = Result<(), Box<dyn std::error::Error>>;

const TIERS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];
const GLYPHS: [GlyphTier; 2] = [GlyphTier::Blocks, GlyphTier::Ascii];

fn text(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn rendered(r: &mut Renderer, b: Block, width: u16) -> Vec<Line<'static>> {
    let plan = r.plan(&[Arc::new(b)], &[], false, 1000.0, width);
    plan.commit
        .into_iter()
        .chain(plan.tail)
        .flat_map(|x| x.lines)
        .collect()
}

fn block(kind: BlockKind) -> Block {
    Block {
        id: BlockId::new("msg_c", 0),
        kind,
        complete: true,
        version: 1,
    }
}

fn rainbow_letters<'a>(line: &Line<'a>, theme: Theme) -> Vec<Span<'a>> {
    let mono = theme.color_tier() == ColorTier::Mono;
    line.spans
        .iter()
        .filter(|s| {
            if mono {
                s.style.add_modifier.contains(Modifier::UNDERLINED)
            } else {
                s.content.chars().count() == 1
                    && s.content.chars().all(char::is_alphabetic)
                    && (0..8).any(|i| s.style.fg == theme.rainbow(i).fg)
            }
        })
        .cloned()
        .collect()
}

fn spelled(spans: &[Span<'_>]) -> String {
    spans.iter().map(|s| s.content.as_ref()).collect()
}

fn assert_rainbow(spans: &[Span<'_>], theme: Theme, word: &str) {
    assert_eq!(spelled(spans), word, "{:?}", theme.color_tier());
    for (i, s) in spans.iter().enumerate() {
        if theme.color_tier() != ColorTier::Mono {
            assert_eq!(s.style.fg, theme.rainbow(i % 7).fg);
        }
        assert!(s.style.add_modifier.contains(Modifier::BOLD));
    }
    match theme.color_tier() {
        ColorTier::Mono => {
            assert!(spans.iter().all(
                |s| s.style.fg.is_none() && s.style.add_modifier.contains(Modifier::UNDERLINED)
            ))
        }
        ColorTier::TrueColor => {
            assert!(
                spans
                    .iter()
                    .all(|s| matches!(s.style.fg, Some(Color::Rgb(..))))
            );
            assert!(spans.windows(2).all(|w| w[0].style.fg != w[1].style.fg));
        }
        ColorTier::Ansi256 => assert!(
            spans
                .iter()
                .all(|s| matches!(s.style.fg, Some(Color::Indexed(_))))
        ),
        ColorTier::Ansi16 => assert!(spans.iter().all(|s| s.style.fg.is_some())),
    }
}

#[test]
fn the_rainbow_has_a_hue_per_letter_and_cycles() {
    for glyphs in GLYPHS {
        let t = Theme::new(ColorTier::TrueColor, glyphs);
        let hues: Vec<_> = (0..8).map(|i| t.rainbow(i).fg).collect();
        for i in 0..8 {
            for j in i + 1..8 {
                assert_ne!(hues[i], hues[j]);
            }
        }
        assert_eq!(t.rainbow(0), t.rainbow(8));
        let s = Theme::new(ColorTier::Mono, glyphs).rainbow(3);
        assert_eq!(s.fg, None);
        assert!(
            s.add_modifier
                .contains(Modifier::BOLD | Modifier::UNDERLINED)
        );
    }
}

#[test]
fn the_composer_paints_the_whole_word_in_every_tier() {
    for tier in TIERS {
        for glyphs in GLYPHS {
            let theme = Theme::new(tier, glyphs);
            let mut state = fixture::ready();
            state.composer.set_draft("Cascade review this");
            let lines = composer::prompt_lines(&state, 60, theme);
            assert_rainbow(&rainbow_letters(&lines[0], theme), theme, "Cascade");
        }
    }
}

#[test]
fn near_misses_stay_plain_in_the_composer_and_the_transcript() {
    for tier in TIERS {
        let theme = Theme::new(tier, GlyphTier::Blocks);
        for draft in ["cascading now", "cascade_x", "uncascade", "cascades"] {
            let mut state = fixture::ready();
            state.composer.set_draft(draft);
            let lines = composer::prompt_lines(&state, 60, theme);
            assert!(rainbow_letters(&lines[0], theme).is_empty(), "{draft}");
            let mut r = Renderer::new(theme);
            let rows = rendered(&mut r, block(BlockKind::User { text: draft.into() }), 60);
            assert!(rainbow_letters(&rows[0], theme).is_empty(), "{draft}");
        }
    }
}

#[test]
fn a_user_prompt_row_paints_every_keyword_in_every_tier() {
    for tier in TIERS {
        for glyphs in GLYPHS {
            let theme = Theme::new(tier, glyphs);
            let mut r = Renderer::new(theme);
            let rows = rendered(
                &mut r,
                block(BlockKind::User {
                    text: "cascade review this".into(),
                }),
                60,
            );
            assert!(text(&rows[0]).ends_with("cascade review this"));
            assert_rainbow(&rainbow_letters(&rows[0], theme), theme, "cascade");

            if tier == ColorTier::Ansi16 {
                continue;
            }
            let mut r = Renderer::new(theme);
            let rows = rendered(
                &mut r,
                block(BlockKind::User {
                    text: "cascade a CASCADE".into(),
                }),
                60,
            );
            assert_rainbow(&rainbow_letters(&rows[0], theme), theme, "cascadeCASCADE");
        }
    }
}

fn ask(subject: &str) -> Result<PermissionRequest, serde_json::Error> {
    serde_json::from_value(serde_json::json!({
        "id": "req_1", "sessionID": "ses_1", "action": "workflow",
        "resources": [subject],
    }))
}

#[test]
fn the_workflow_ask_lays_out_name_description_phases_path_and_hash() -> Test {
    let subject = "audit-auth: Audit authentication and verify every finding across the \
        whole service (phases: Map, Verify) /home/u/.plasma/workflows/ses_1/wfs_1.js \
        sha256:0123456789ab";
    for tier in TIERS {
        for glyphs in GLYPHS {
            let theme = Theme::new(tier, glyphs);
            let lines = permission::lines(&ask(subject)?, 50, theme);
            let rows: Vec<String> = lines.iter().map(text).collect();
            let at = |label: &str| rows.iter().position(|r| r.trim_start().starts_with(label));
            let name = at("name").ok_or("name")?;
            let about = at("about").ok_or("about")?;
            let phases = at("phases").ok_or("phases")?;
            let from = at("from").ok_or("from")?;
            let hash = at("sha256").ok_or("sha256")?;
            assert!(name < about && about < phases && phases < from && from < hash);
            assert!(rows[name].contains("audit-auth"));
            assert!(rows[phases].contains("Map, Verify"));
            assert!(rows[from].contains("/home/u/.plasma/workflows/"));
            assert!(rows[hash].ends_with("0123456789ab"));
            assert!(about + 1 < phases, "the description wraps: {rows:?}");
            assert!(rows.iter().all(|r| r.chars().count() <= 50), "{rows:?}");
            assert!(rows.iter().any(|r| r.contains("allow once")));
            if glyphs == GlyphTier::Ascii {
                assert!(rows.iter().all(|r| r.is_ascii()));
            }
        }
    }
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let lines = permission::lines(&ask("audit: Look inline sha256:abc")?, 60, theme);
    let rows: Vec<String> = lines.iter().map(text).collect();
    assert!(
        rows.iter()
            .any(|r| r.trim_start().starts_with("from") && r.contains("inline"))
    );
    assert!(!rows.iter().any(|r| r.trim_start().starts_with("phases")));
    Ok(())
}

fn call(output: &str) -> ToolCall {
    ToolCall {
        id: "call_1".into(),
        name: "workflow".into(),
        part_index: 0,
        status: ToolStatus::Completed,
        executed: true,
        started: Some(0.0),
        completed: Some(1.0),
        detail: plasma_tui_core::transcript::workflow_run(output)
            .map(|(name, id)| format!("{name} {id}")),
        files: Vec::new(),
        output: Some(output.to_owned()),
        endurance_ticket: None,
        error: None,
        facts: Default::default(),
    }
}

#[test]
fn the_workflow_call_row_names_the_run_and_its_id() {
    let out = r#"{"run_id":"wfr_9","script_path":null,"name":"audit-auth","phases":[]}"#;
    for tier in TIERS {
        for glyphs in GLYPHS {
            let theme = Theme::new(tier, glyphs);
            let mut r = Renderer::new(theme);
            let rows = rendered(
                &mut r,
                block(BlockKind::ToolRun(ToolRunBlock {
                    calls: vec![call(out)],
                    live: false,
                    complete: true,
                    started: Some(0.0),
                    completed: Some(1.0),
                })),
                80,
            );
            let row = text(&rows[0]);
            assert!(row.contains("workflow"), "{row}");
            assert!(row.contains("audit-auth wfr_9"), "{row}");
        }
    }
}

#[test]
fn the_workflow_row_is_a_click_target_that_names_its_call() {
    let out = r#"{"run_id":"wfr_9","name":"audit-auth"}"#;
    let mut r = Renderer::new(Theme::new(ColorTier::Mono, GlyphTier::Ascii));
    let b = block(BlockKind::ToolRun(ToolRunBlock {
        calls: vec![call(out)],
        live: false,
        complete: true,
        started: Some(0.0),
        completed: Some(1.0),
    }));
    let items = [plasma_tui::transcript::Item::Block(&b)];
    let total = r.measure(&items, 1000.0, 80);
    let targets = r.targets(&items, 0..total);
    assert!(
        matches!(&targets[0], Some(plasma_tui::transcript::Fold::Call(id)) if id == "call_1"),
        "{targets:?}"
    );
}

#[test]
fn the_run_ref_comes_from_the_tool_output() {
    let out = r#"{"run_id":"wfr_9","name":"audit-auth"}"#;
    assert_eq!(
        plasma_tui_core::transcript::workflow_run(out),
        Some(("audit-auth".to_string(), "wfr_9".to_string()))
    );
    assert_eq!(plasma_tui_core::transcript::workflow_run("not json"), None);
}

#[test]
fn run_notes_are_one_compact_row_in_every_tier() {
    let rows = [
        (
            TaskStatus::Completed,
            "review finished",
            "4/4 agents",
            "$0.31",
        ),
        (TaskStatus::Waiting, "review paused", "2/4 agents", "$0.10"),
    ];
    for tier in TIERS {
        for glyphs in GLYPHS {
            for (status, what, agents, cost) in rows {
                let theme = Theme::new(tier, glyphs);
                let sep = theme.separator();
                let line = format!("cascade \u{b7} {what} \u{b7} {agents} \u{b7} {cost}");
                let want = format!("cascade {sep} {what} {sep} {agents} {sep} {cost}");
                let mut r = Renderer::new(theme);
                let out = rendered(
                    &mut r,
                    block(BlockKind::TaskNote {
                        text: line.clone(),
                        status,
                        body: "done".into(),
                    }),
                    80,
                );
                assert_eq!(out.len(), 1);
                assert!(text(&out[0]).ends_with(&want));
                assert_rainbow(&rainbow_letters(&out[0], theme), theme, "cascade");
                if glyphs == GlyphTier::Ascii {
                    assert!(text(&out[0]).is_ascii());
                }
            }
        }
    }
}
