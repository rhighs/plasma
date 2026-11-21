//! ACLP decision, plasma injection and skill strips: header, bounded body
//! behind a fold, failure bursts, every colour and glyph tier.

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
    lines(theme, BlockKind::Hook(note), true, width)
}

fn lines(
    theme: Theme,
    kind: BlockKind,
    open: bool,
    width: u16,
) -> Vec<ratatui::text::Line<'static>> {
    let block = Arc::new(Block {
        id: BlockId::new("msg_aclp_1", 0),
        kind,
        complete: true,
        version: 1,
    });
    let mut renderer = Renderer::new(theme);
    renderer.set_expand_all(open);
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
            let rows = render(theme, context(&["use tabs", "be brief"], 16), 80);
            let all: Vec<String> = rows.iter().map(text).collect();
            let head = format!(
                "{} aclp(style) injected 2 lines (16 bytes) at input.submitted",
                theme.flow()
            );
            assert!(all[0].contains(&head), "{tier:?} {glyphs:?}: {all:?}");
            assert!(all.iter().any(|l| l.contains("use tabs")), "{all:?}");
            assert!(all.iter().any(|l| l.contains("be brief")), "{all:?}");
            assert!(all.iter().all(|l| measure(l) <= 80), "{all:?}");
            let kind = BlockKind::Injection {
                text: "2 files changed on disk".into(),
                body: "a.rs changed on disk\nb.rs changed on disk".into(),
            };
            let head = format!("{} plasma injected: 2 files changed on disk", theme.flow());
            let open: Vec<String> = lines(theme, kind, true, 80).iter().map(text).collect();
            assert!(open[0].contains(&head), "{open:?}");
            assert!(open.iter().any(|l| l.contains("b.rs changed on disk")));
            if glyphs == GlyphTier::Ascii {
                assert!(all.iter().chain(&open).all(|l| l.is_ascii()), "{all:?}");
            }
            if tier == ColorTier::Mono {
                let mut spans = rows.iter().flat_map(|l| l.spans.iter());
                assert!(spans.all(|s| s.style.fg.is_none() && s.style.bg.is_none()));
            }
        }
    }
    let narrow = render(
        Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true),
        context(&["a long line of injected context that must wrap"], 46),
        24,
    );
    assert!(narrow.iter().all(|l| measure(&text(l)) <= 24));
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
    assert!(
        all.iter().any(|l| l.ends_with(r#"│   - {"path":"a"}"#)),
        "{all:?}"
    );
    assert!(
        all.iter().any(|l| l.ends_with(r#"│   + {"path":"safe"}"#)),
        "{all:?}"
    );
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
    let deny = render(
        theme,
        HookEffect::Deny {
            reason: "no".into(),
        },
        80,
    );
    assert_eq!(
        deny[0].spans.last().map(|s| s.style),
        Some(theme.style(TextRole::Failed))
    );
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
            .is_some_and(|l| l.contains("+24 more rows") && l.contains("latest 12 loaded"))
    );
}

#[test]
fn a_context_the_kernel_cut_says_the_rest_was_never_sent_even_when_rows_are_hidden() {
    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let theme = Theme::new(ColorTier::TrueColor, glyphs, true);
        let many: Vec<String> = (0..30).map(|i| format!("rule {i}")).collect();
        let effect = HookEffect::Context {
            lines: many,
            bytes: 300,
            truncated: true,
        };
        let all: Vec<String> = render(theme, effect, 80).iter().map(text).collect();
        assert_eq!(all.len(), 1 + 6 + 1 + 1, "{all:?}");
        assert!(all[7].contains("+24 more rows"), "{all:?}");
        assert!(
            all[8].contains("the kernel cut the rest") && all[8].contains("never sent"),
            "{all:?}"
        );
    }
}

mod common;

#[test]
fn the_aclp_overlay_lists_servers_with_state_stats_and_a_hint()
-> Result<(), Box<dyn std::error::Error>> {
    let theme = Theme::new(ColorTier::Ansi16, GlyphTier::Ascii, true);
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
    Ok(())
}

fn strip(kind: BlockKind, width: u16) -> Result<(Vec<String>, Vec<String>), String> {
    use plasma_tui::transcript::{Fold, sequence};
    let block = Arc::new(Block {
        id: BlockId::new("msg_strip_1", 0),
        kind,
        complete: true,
        version: 1,
    });
    let blocks = [block];
    let items = sequence(&blocks, &[]);
    let mut renderer = Renderer::new(Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true));
    renderer.set_clickable(true);
    let view = |renderer: &mut Renderer| {
        let total = renderer.measure(&items, 1000.0, width);
        let rows: Vec<String> = renderer.rows(&items, 0..total).iter().map(text).collect();
        (rows, renderer.targets(&items, 0..total))
    };
    let (closed, targets) = view(&mut renderer);
    let Some(Some(fold @ Fold::Item(_))) = targets.first().cloned() else {
        return Err(format!("the strip row is not clickable: {closed:?}"));
    };
    renderer.toggle(fold.clone());
    let (open, targets) = view(&mut renderer);
    if targets.first() != Some(&Some(fold.clone())) {
        return Err(format!("the open strip keeps its click target: {open:?}"));
    }
    renderer.toggle(fold);
    let (again, _) = view(&mut renderer);
    if again != closed {
        return Err(format!("a second click folds it again: {again:?}"));
    }
    Ok((closed, open))
}

#[test]
fn every_injection_strip_opens_on_click_and_folds_on_a_second() -> Result<(), String> {
    let hook = |effect| {
        BlockKind::Hook(HookNote {
            actor: "memory".into(),
            method: "input.submitted".into(),
            effect,
        })
    };
    let cases = [
        (
            hook(context(&["prefer short answers"], 20)),
            "prefer short answers",
        ),
        (hook(context(&[], 0)), "the server returned no context"),
        (
            hook(HookEffect::Failed {
                reason: "ACLP transport failed: operation timed out".into(),
                count: 1,
            }),
            "operation timed out",
        ),
        (
            hook(HookEffect::Deny {
                reason: "no shell in this repo".into(),
            }),
            "no shell in this repo",
        ),
        (hook(HookEffect::Allow), "the request continued unchanged"),
        (
            hook(HookEffect::Rewrite {
                tool: Some("read".into()),
                before: None,
                after: "{}".into(),
            }),
            "+ {}",
        ),
        (
            BlockKind::Injection {
                text: "a.rs changed on disk".into(),
                body: String::new(),
            },
            "a.rs changed on disk",
        ),
    ];
    for (kind, shown) in cases {
        let (closed, open) = strip(kind, 100)?;
        assert_eq!(closed.len(), 1, "{closed:?}");
        assert!(open.len() > 1, "{open:?}");
        assert!(
            open[1..].iter().any(|l| l.contains(shown)),
            "{shown}: {open:?}"
        );
    }
    Ok(())
}

#[test]
fn a_skill_expansion_is_a_strip_that_opens_to_its_text_in_every_tier() {
    let kind = || BlockKind::Skill {
        name: "review".into(),
        body: "Review code changes.\nInput: HEAD~1".into(),
    };
    for tier in TIERS {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(tier, glyphs, true);
            let shut: Vec<String> = lines(theme, kind(), false, 80).iter().map(text).collect();
            let head = format!("{} skill(review) 2 lines", theme.flow());
            assert_eq!(shut.len(), 1, "{shut:?}");
            assert!(shut[0].contains(&head), "{tier:?} {glyphs:?}: {shut:?}");
            let rows = lines(theme, kind(), true, 30);
            let open: Vec<String> = rows.iter().map(text).collect();
            assert!(open.iter().any(|l| l.contains("Input: HEAD~1")), "{open:?}");
            assert!(open.iter().all(|l| measure(l) <= 30), "{open:?}");
            if glyphs == GlyphTier::Ascii {
                assert!(open.iter().all(|l| l.is_ascii()), "{open:?}");
            }
            let head_style = rows[0].spans.iter().find(|s| s.content.contains("skill("));
            let want = theme.style(TextRole::Injection).fg;
            assert_eq!(head_style.map(|s| s.style.fg), Some(want), "{tier:?}");
            if tier == ColorTier::Mono {
                let mut spans = rows.iter().flat_map(|l| l.spans.iter());
                assert!(spans.all(|s| s.style.fg.is_none() && s.style.bg.is_none()));
            }
        }
    }
}

#[test]
fn a_long_injection_or_skill_counts_the_rows_it_leaves_out() {
    let body = (0..250)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    for kind in [
        BlockKind::Injection {
            text: "context".into(),
            body: body.clone(),
        },
        BlockKind::Skill {
            name: "review".into(),
            body: body.clone(),
        },
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(ColorTier::TrueColor, glyphs, true);
            let all: Vec<String> = lines(theme, kind.clone(), true, 80)
                .iter()
                .map(text)
                .collect();
            assert_eq!(all.len(), 1 + 200 + 1, "{glyphs:?}");
            let last = all.last().cloned().unwrap_or_default();
            assert!(last.contains("+50 more rows"), "{last}");
            if glyphs == GlyphTier::Ascii {
                assert!(last.is_ascii(), "{last}");
            }
        }
    }
}
