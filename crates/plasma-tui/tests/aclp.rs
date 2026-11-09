//! ACLP decision lines: header, bounded body, failure bursts, every colour
//! and glyph tier.

use plasma_tui::layout::measure;
use plasma_tui::overlays::view;
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{Block, BlockId, BlockKind, HookEffect, HookNote, Msg, Overlay, update};
use std::sync::Arc;

const TIERS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];

fn render(theme: Theme, effect: HookEffect, width: u16) -> Vec<ratatui::text::Line<'static>> {
    let note = HookNote {
        actor: "style".into(),
        method: "input.submitted".into(),
        effect,
    };
    let block = Arc::new(Block {
        id: BlockId::new("msg_aclp_1", 0),
        kind: BlockKind::Hook(note),
        complete: true,
        version: 1,
    });
    let mut renderer = Renderer::new(theme);
    let plan = renderer.plan(&[block], &[], false, 1000.0, width);
    plan.commit
        .into_iter()
        .chain(plan.tail)
        .flat_map(|r| r.lines)
        .collect()
}

fn text(line: &ratatui::text::Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

fn context(lines: &[&str], bytes: u64) -> HookEffect {
    HookEffect::Context {
        lines: lines.iter().map(|l| (*l).to_string()).collect(),
        bytes,
        truncated: false,
    }
}

#[test]
fn a_context_decision_shows_a_header_and_exactly_what_was_injected() {
    for tier in TIERS {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(tier, glyphs, true);
            let lines = render(theme, context(&["use tabs", "be brief"], 16), 80);
            let all: Vec<String> = lines.iter().map(text).collect();
            assert!(
                all[0].contains("aclp style: injected 2 lines (16 bytes) at input.submitted"),
                "{tier:?} {glyphs:?}: {all:?}"
            );
            assert!(all.iter().any(|l| l.contains("use tabs")), "{all:?}");
            assert!(all.iter().any(|l| l.contains("be brief")), "{all:?}");
            assert!(all.iter().all(|l| measure(l) <= 80), "{all:?}");
            if glyphs == GlyphTier::Ascii {
                assert!(all.iter().all(|l| l.is_ascii()), "{all:?}");
            }
        }
    }
}

#[test]
fn colour_marks_only_a_denial_and_mono_carries_none() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let deny = render(
        theme,
        HookEffect::Deny {
            reason: "no".into(),
        },
        80,
    );
    let last = deny[0].spans.last().map(|s| s.style);
    assert_eq!(last, Some(theme.style(TextRole::Failed)));
    let ok = render(theme, context(&["x"], 1), 80);
    assert_ne!(ok[0].spans.last().map(|s| s.style), last);

    let mono = Theme::new(ColorTier::Mono, GlyphTier::Blocks, true);
    for effect in [
        HookEffect::Deny {
            reason: "no".into(),
        },
        context(&["x"], 1),
        HookEffect::Rewrite {
            tool: Some("write".into()),
            before: Some("{}".into()),
            after: "{}".into(),
        },
    ] {
        for line in render(mono, effect, 80) {
            for span in &line.spans {
                assert_eq!(span.style.fg, None);
                assert_eq!(span.style.bg, None);
            }
        }
    }
}

#[test]
fn a_rewrite_shows_the_arguments_before_and_after_as_a_diff() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let lines = render(
        theme,
        HookEffect::Rewrite {
            tool: Some("write".into()),
            before: Some(r#"{"path":"a"}"#.into()),
            after: r#"{"path":"safe"}"#.into(),
        },
        80,
    );
    let all: Vec<String> = lines.iter().map(text).collect();
    assert!(all[0].contains("rewrote write arguments"), "{all:?}");
    assert!(all.iter().any(|l| l.trim_start() == r#"- {"path":"a"}"#));
    assert!(all.iter().any(|l| l.trim_start() == r#"+ {"path":"safe"}"#));
    let removed = lines
        .iter()
        .find(|l| text(l).contains("- {"))
        .and_then(|l| l.spans.last().map(|s| s.style));
    let added = lines
        .iter()
        .find(|l| text(l).contains("+ {"))
        .and_then(|l| l.spans.last().map(|s| s.style));
    assert_eq!(removed, Some(theme.style(TextRole::DiffRemoved)));
    assert_eq!(added, Some(theme.style(TextRole::DiffAdded)));
}

#[test]
fn a_long_context_is_cut_to_a_bounded_body_with_a_pointer_to_the_rest() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let many: Vec<String> = (0..30).map(|i| format!("rule {i}")).collect();
    let refs: Vec<&str> = many.iter().map(String::as_str).collect();
    let lines = render(theme, context(&refs, 300), 80);
    let all: Vec<String> = lines.iter().map(text).collect();
    assert_eq!(all.len(), 1 + 6 + 1, "{all:?}");
    assert!(
        all.last()
            .is_some_and(|l| l.contains("+24 more rows") && l.contains("/aclp recent"))
    );
}

#[test]
fn a_failure_burst_is_one_dim_line() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let lines = render(
        theme,
        HookEffect::Failed {
            reason: "timed out".into(),
            count: 3,
        },
        80,
    );
    assert_eq!(lines.len(), 1);
    let t = text(&lines[0]);
    assert!(
        t.contains("aclp style: 3 failed deliveries at input.submitted: timed out"),
        "{t}"
    );
    assert_eq!(
        lines[0].spans.last().map(|s| s.style),
        Some(theme.style(TextRole::Faint))
    );
    let one = render(
        theme,
        HookEffect::Failed {
            reason: "x".into(),
            count: 1,
        },
        80,
    );
    assert!(text(&one[0]).contains("1 failed delivery at"));
}

#[test]
fn a_narrow_terminal_wraps_instead_of_overflowing() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let lines = render(
        theme,
        context(&["a long line of injected context that must wrap"], 46),
        24,
    );
    for l in &lines {
        assert!(measure(&text(l)) <= 24, "{}", text(l));
    }
}

mod common;

#[test]
fn the_aclp_overlay_lists_servers_with_state_stats_and_a_hint()
-> Result<(), Box<dyn std::error::Error>> {
    for tier in TIERS {
        let theme = Theme::new(tier, GlyphTier::Ascii, true);
        let mut state = common::ready();
        update(
            &mut state,
            Msg::PushOverlay {
                overlay: Overlay::Aclp,
            },
        );
        let servers: Vec<plasma_protocol::AclpInfo> = serde_json::from_value(serde_json::json!([
            {
                "name": "style", "url": "http://127.0.0.1:8787/aclp",
                "events": ["input.submitted"], "delivery": "request",
                "state": "enabled", "file": "/p/.plasma/config.toml",
                "stats": { "allows": 0, "denies": 1, "contexts": 2, "rewrites": 0,
                           "delivered": 0, "failures": 0, "timeouts": 1, "lastMs": 12, "last": "context" }
            },
            {
                "name": "audit", "url": "https://audit.example/aclp",
                "events": ["tool.finished"], "delivery": "notification",
                "state": "untrusted", "file": "/p/.plasma/config.toml", "stats": null
            }
        ]))?;
        update(&mut state, Msg::AclpLoaded(servers));
        let shown = view(&state, 5_000.0, 120, theme).ok_or("the overlay is drawn")?;
        assert_eq!(shown.title, "aclp servers");
        let body: String = shown.lines.iter().map(text).collect::<Vec<_>>().join("\n");
        assert!(body.contains("style"), "{body}");
        assert!(body.contains("1 denied, 2 injected, 1 failed"), "{body}");
        assert!(body.contains("1 failed"), "{body}");
        assert!(body.contains("untrusted"), "{body}");
        assert!(body.contains("https://audit.example/aclp"), "{body}");
        let hint: String = shown
            .footer
            .ok_or("a footer")?
            .spans
            .iter()
            .map(|s| s.content.as_ref())
            .collect();
        assert!(hint.starts_with("enter details"), "{hint}");
        assert!(hint.contains("a add") && hint.contains("t test"), "{hint}");
    }
    Ok(())
}
