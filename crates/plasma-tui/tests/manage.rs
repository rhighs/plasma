//! The `/mcp` add form, import list and the inspect overlay.

use plasma_protocol::ContextBreakdown;
use plasma_tui::keys::{Action, KeyContext, KeyMap, KeyState};
use plasma_tui::layout::measure;
use plasma_tui::overlays::{OverlayView, view_in};
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui_core::{AppState, Msg, Overlay, update};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;
use serde_json::json;

mod common;

const FAKE: &str = "fake-secret-88";

type R = Result<(), Box<dyn std::error::Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

fn body(state: &AppState, theme: Theme) -> Result<String, Box<dyn std::error::Error>> {
    let v = view_in(state, 5_000.0, 120, 24, theme).ok_or("the overlay is drawn")?;
    Ok(v.lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

fn opened() -> AppState {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Mcp,
        },
    );
    update(&mut state, Msg::McpLoaded(Vec::new()));
    state
}

#[test]
fn the_form_masks_a_typed_secret_in_every_tier_and_shows_a_refusal() -> R {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Ascii, GlyphTier::Blocks] {
            let theme = Theme::new(color, glyph, true);
            let mut state = opened();
            update(&mut state, Msg::OverlayKey { key: 'a' });
            for value in "end".chars() {
                update(&mut state, Msg::FormInsert { value });
            }
            for _ in 0..3 {
                update(&mut state, Msg::OverlayAccept);
            }
            for value in format!("Authorization=Bearer {FAKE}").chars() {
                update(&mut state, Msg::FormInsert { value });
            }
            let shown = body(&state, theme)?;
            assert!(
                !shown.contains(FAKE) && !shown.contains("Bearer"),
                "{shown}"
            );
            assert!(shown.contains("Authorization="), "{shown}");
            assert!(shown.contains("[mcp.end]"), "{shown}");
            update(
                &mut state,
                Msg::ManageFailed {
                    message: "url must start with http".into(),
                },
            );
            let shown = body(&state, theme)?;
            assert!(shown.contains("url must start with http"), "{shown}");
            assert!(!shown.contains(FAKE));
        }
    }
    Ok(())
}

#[test]
fn the_import_list_marks_picks_and_notes_skipped_rows() -> R {
    let mut state = opened();
    update(&mut state, Msg::OverlayKey { key: 'i' });
    update(
        &mut state,
        Msg::McpCandidates(serde_json::from_value(serde_json::json!([
            { "id": "codex:a", "source": "codex", "name": "a", "skip": true, "note": "already configured" },
            { "id": "opencode:b", "source": "opencode", "name": "b", "skip": false }
        ]))?),
    );
    update(&mut state, Msg::OverlayMove { delta: 1 });
    update(&mut state, Msg::OverlayKey { key: ' ' });
    let shown = body(&state, theme())?;
    assert!(shown.contains("[x] opencode b"), "{shown}");
    assert!(shown.contains("already configured"), "{shown}");
    Ok(())
}

fn context_fixture() -> Result<ContextBreakdown, Box<dyn std::error::Error>> {
    Ok(serde_json::from_value(json!({
        "limit": { "context": 10_000 },
        "total": 4_000,
        "estimated": true,
        "categories": [
            { "category": "instructions", "tokens": 2_000,
              "items": [{ "label": "AGENTS.md", "tokens": 2_000 }] },
            { "category": "tool_definitions", "tokens": 1_500,
              "items": [{ "label": "read", "tokens": 1_500 }] },
            { "category": "conversation", "tokens": 500,
              "items": [{ "label": "User message", "tokens": 500 }] },
            { "category": "files", "tokens": 0 }
        ]
    }))?)
}

fn context_state() -> AppState {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Inspect,
        },
    );
    update(&mut state, Msg::OverlaySideways { delta: 1 });
    state
}

fn load_context(state: &mut AppState, context: ContextBreakdown) {
    update(
        state,
        Msg::InspectContextLoaded {
            session_id: "ses_1".into(),
            result: Ok(context),
        },
    );
}

fn line_text(line: &Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

fn rendered(
    state: &AppState,
    width: u16,
    theme: Theme,
) -> Result<OverlayView, Box<dyn std::error::Error>> {
    let view = view_in(state, 5_000.0, width, 24, theme).ok_or("inspect overlay")?;
    assert!(view.lines.len() <= 24);
    for line in &view.lines {
        assert!(measure(&line_text(line)) <= usize::from(width), "{line:?}");
    }
    Ok(view)
}

#[test]
fn inspect_renders_all_tabs_without_a_session() -> R {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Inspect,
        },
    );
    update(&mut state, Msg::McpLoaded(Vec::new()));
    for (tab, expected) in [
        (0, "no active session"),
        (1, "no active session"),
        (2, "no active session"),
        (3, "no MCP servers configured"),
        (0, "no active session"),
    ] {
        assert_eq!(
            state.overlays.top_surface().ok_or("inspect")?.inspect_tab(),
            tab
        );
        let shown = body(&state, theme())?;
        assert!(
            shown.contains("overview  context  tools  servers"),
            "{shown}"
        );
        assert!(shown.contains(expected), "{shown}");
        update(&mut state, Msg::OverlaySideways { delta: 1 });
    }
    Ok(())
}

#[test]
fn inspect_overview_shows_session_totals_and_connections() -> R {
    let mut state = common::ready();
    update(
        &mut state,
        Msg::SessionsLoaded(vec![common::session("ses_1", None, 5_000.0)]),
    );
    let map = KeyMap::default();
    let mut keys = KeyState::default();
    for ch in "/inspect".chars() {
        let key = KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE);
        assert_eq!(keys.handle(key, &map), Some(Action::Insert(ch)));
        state.composer.editor_mut().insert_char(ch);
    }
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    let context = plasma_tui::runtime::key_context(&state, false, Default::default());
    assert_eq!(keys.dispatch(enter, &map, &context), Some(Action::Submit));
    update(&mut state, Msg::SubmitPrompt);
    assert_eq!(state.overlays.top(), Some(Overlay::Inspect));
    update(&mut state, Msg::McpLoaded(Vec::new()));
    let shown = body(&state, theme())?;
    for expected in [
        "model",
        "session",
        "ses_1",
        "total input (uncached)",
        "1,200 tokens",
        "total output",
        "300 tokens",
        "$0.1200",
        "connections",
        "0 servers configured",
    ] {
        assert!(shown.contains(expected), "missing {expected}: {shown}");
    }
    Ok(())
}

#[test]
fn context_partitions_are_proportional_and_use_theme_styles_in_every_tier() -> R {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Ascii, GlyphTier::Blocks] {
            let theme = Theme::new(color, glyph, true);
            let mut state = context_state();
            load_context(&mut state, context_fixture()?);
            let view = rendered(&state, 80, theme)?;
            let shown = view
                .lines
                .iter()
                .map(line_text)
                .collect::<Vec<_>>()
                .join("\n");
            for expected in [
                "40% used",
                "4,000 used",
                "6,000 available",
                "1 / 3  instructions",
                "50% of used",
                "AGENTS.md",
                "~2,000",
                "category sizes estimated",
            ] {
                assert!(shown.contains(expected), "missing {expected}: {shown}");
            }
            let (fill, track) = theme.hbar(32, 80);
            assert_eq!(view.lines[3].spans[0].content, fill);
            assert_eq!(view.lines[3].spans[1].content, track);
            let start = view
                .lines
                .iter()
                .position(|line| line_text(line).contains("what’s inside"))
                .ok_or("partition heading")?
                + 1;
            let tiles = &view.lines[start..start + 8];
            let border = theme.partition_border();
            let full = format!(
                "{}{}{}",
                border.top_left,
                border.horizontal_top.repeat(78),
                border.top_right
            );
            let split = format!(
                "{}{}{}{}{}{}",
                border.top_left,
                border.horizontal_top.repeat(58),
                border.top_right,
                border.top_left,
                border.horizontal_top.repeat(18),
                border.top_right
            );
            assert_eq!(line_text(&tiles[0]), full);
            assert_eq!(line_text(&tiles[4]), split);
            assert_eq!(tiles[0].spans[0].style, theme.style(TextRole::Selected));
            assert_eq!(
                tiles[4].spans[0].style,
                theme.style(TextRole::ContextPartition(1))
            );
            assert_eq!(
                tiles[4].spans[60].style,
                theme.style(TextRole::ContextPartition(2))
            );
            for line in tiles {
                assert_eq!(measure(&line_text(line)), 80);
                if glyph == GlyphTier::Ascii {
                    assert!(line_text(line).is_ascii(), "{line:?}");
                }
            }
            for index in 0..3 {
                let fg = theme.fg(TextRole::ContextPartition(index));
                match color {
                    ColorTier::TrueColor => {
                        assert!(matches!(fg, Some(ratatui::style::Color::Rgb(..))))
                    }
                    ColorTier::Ansi256 => {
                        assert!(matches!(fg, Some(ratatui::style::Color::Indexed(_))))
                    }
                    ColorTier::Ansi16 => {
                        assert!(fg.is_some_and(|fg| fg != ratatui::style::Color::Reset))
                    }
                    ColorTier::Mono => assert_eq!(fg, None),
                }
            }
        }
    }
    Ok(())
}

#[test]
fn context_skewed_partitions_use_proportional_bars_not_inflated_rectangles() -> R {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Ascii, GlyphTier::Blocks] {
            let theme = Theme::new(color, glyph, true);
            for tokens in [vec![9_900, 100], vec![5_000, 4_900, 100]] {
                let mut state = context_state();
                let mut context = context_fixture()?;
                context.total = 10_000;
                context.categories.truncate(tokens.len());
                for (category, tokens) in context.categories.iter_mut().zip(&tokens) {
                    category.tokens = *tokens;
                }
                load_context(&mut state, context);
                let view = rendered(&state, 80, theme)?;
                let start = view
                    .lines
                    .iter()
                    .position(|line| line_text(line).contains("what’s inside"))
                    .ok_or("partition heading")?
                    + 1;
                let bar = &view.lines[start];
                let mut used = 0;
                let mut x = 0;
                assert_eq!(bar.spans.len(), tokens.len());
                for (index, (span, tokens)) in bar.spans.iter().zip(&tokens).enumerate() {
                    used += tokens;
                    let end = (80.0 * used as f64 / 10_000.0).round() as usize;
                    assert_eq!(measure(&span.content), end - x);
                    assert_eq!(
                        span.style,
                        theme.style(if index == 0 {
                            TextRole::Selected
                        } else {
                            TextRole::ContextPartition(index)
                        })
                    );
                    x = end;
                }
                assert_eq!(x, 80);
                assert!(view.lines.iter().all(|line| !line_text(line).starts_with(theme.partition_border().top_left)));
                assert!(
                    view.lines.len() <= 14,
                    "compact category list: {:?}",
                    view.lines
                );
                let shown = view
                    .lines
                    .iter()
                    .map(line_text)
                    .collect::<Vec<_>>()
                    .join("\n");
                assert!(
                    shown.contains("1 instructions") && shown.contains("2 tool definitions"),
                    "{shown}"
                );
                assert!(shown.contains("100"), "{shown}");
            }
        }
    }
    Ok(())
}

#[test]
fn context_no_color_keeps_selection_without_coloring_partitions() -> R {
    for glyph in [GlyphTier::Ascii, GlyphTier::Blocks] {
        let detected = Theme::detect(|name| match name {
            "NO_COLOR" => Some("1".into()),
            "COLORTERM" => Some("truecolor".into()),
            _ => None,
        });
        assert_eq!(detected.color_tier(), ColorTier::Mono);
        let theme = Theme::new(detected.color_tier(), glyph, true);
        let mut state = context_state();
        load_context(&mut state, context_fixture()?);
        let view = rendered(&state, 80, theme)?;
        for span in view.lines.iter().flat_map(|line| &line.spans) {
            assert!(
                span.style.fg.is_none() && span.style.bg.is_none(),
                "{span:?}"
            );
        }
        assert_ne!(
            theme.style(TextRole::Selected),
            theme.style(TextRole::ContextPartition(1))
        );
        assert!(
            view.lines
                .iter()
                .flat_map(|line| &line.spans)
                .any(|span| span.style == theme.style(TextRole::Selected))
        );
    }
    Ok(())
}

#[test]
fn context_selection_changes_item_details_and_wraps_only_nonempty_categories() -> R {
    let mut state = context_state();
    load_context(&mut state, context_fixture()?);
    let mut resolver = KeyState::default();
    let map = KeyMap::default();
    let context = KeyContext {
        overlay: true,
        sideways: true,
        ..KeyContext::idle()
    };
    for (code, expected, item) in [
        (KeyCode::Down, "2 / 3  tool definitions", "read"),
        (KeyCode::Down, "3 / 3  conversation", "User message"),
        (KeyCode::Down, "1 / 3  instructions", "AGENTS.md"),
        (KeyCode::Up, "3 / 3  conversation", "User message"),
    ] {
        let delta = match resolver.dispatch(KeyEvent::new(code, KeyModifiers::NONE), &map, &context)
        {
            Some(Action::Up) => -1,
            Some(Action::Down) => 1,
            action => return Err(format!("unexpected category action: {action:?}").into()),
        };
        update(&mut state, Msg::OverlayMove { delta });
        let shown = body(&state, theme())?;
        assert!(shown.contains(expected) && shown.contains(item), "{shown}");
    }
    update(&mut state, Msg::OverlaySideways { delta: 1 });
    update(&mut state, Msg::OverlaySideways { delta: -1 });
    assert_eq!(state.overlays.top_surface().ok_or("inspect")?.selected(), 0);
    assert!(body(&state, theme())?.contains("AGENTS.md"));
    Ok(())
}

#[test]
fn context_handles_loading_errors_empty_and_unknown_limits() -> R {
    let mut state = context_state();
    assert!(body(&state, theme())?.contains("loading context"));
    update(
        &mut state,
        Msg::InspectContextLoaded {
            session_id: "ses_1".into(),
            result: Err("offline".into()),
        },
    );
    let shown = body(&state, theme())?;
    assert!(
        shown.contains("context could not be loaded") && shown.contains("offline"),
        "{shown}"
    );
    let mut context = context_fixture()?;
    context.total = 0;
    context.categories.clear();
    load_context(&mut state, context.clone());
    let shown = body(&state, theme())?;
    assert!(
        shown.contains("0% used")
            && shown.contains("10,000 available")
            && shown.contains("no context content"),
        "{shown}"
    );
    context.limit.context = 0;
    load_context(&mut state, context);
    let shown = body(&state, theme())?;
    assert!(
        shown.contains("limit unknown") && shown.contains("no context content"),
        "{shown}"
    );
    let mut context = context_fixture()?;
    context.limit.context = 0;
    context.estimated = false;
    load_context(&mut state, context);
    let shown = body(&state, theme())?;
    assert!(shown.contains("4,000 tokens · limit unknown"), "{shown}");
    assert!(
        shown.contains("snapshot · category sizes estimated · excludes hooks")
            && !shown.contains("Next request preview"),
        "{shown}"
    );
    let mut context = context_fixture()?;
    context.limit.context = 2_000;
    load_context(&mut state, context);
    let view = rendered(&state, 80, theme())?;
    assert!(
        view.lines
            .iter()
            .any(|line| line_text(line).contains("200% used"))
    );
    assert!(
        view.lines
            .iter()
            .any(|line| line_text(line).contains("2,000 over limit"))
    );
    let bar = view.lines.get(3).ok_or("capacity bar")?;
    assert_eq!(measure(&line_text(bar)), 80);
    assert_eq!(measure(&bar.spans[0].content), 80);
    let mut context = context_fixture()?;
    context.categories.clear();
    load_context(&mut state, context);
    assert!(body(&state, theme())?.contains("category breakdown not available"));
    Ok(())
}

#[test]
fn context_short_views_reserve_selected_summary_and_item_details() -> R {
    let mut state = context_state();
    load_context(&mut state, context_fixture()?);
    for glyph in [GlyphTier::Ascii, GlyphTier::Blocks] {
        let theme = Theme::new(ColorTier::Mono, glyph, true);
        for rows in [6, 7, 8, 11, 12, 14, 15] {
            for width in [16, 40, 80] {
                let view = view_in(&state, 5_000.0, width, rows, theme).ok_or("inspect")?;
                assert!(view.lines.len() <= rows);
                for line in &view.lines {
                    assert!(measure(&line_text(line)) <= usize::from(width));
                }
                let shown = view
                    .lines
                    .iter()
                    .map(line_text)
                    .collect::<Vec<_>>()
                    .join("\n");
                for expected in [
                    "context",
                    "1 / 3",
                    "AGENTS",
                    "~2,000",
                    "items 1–1 of 1",
                    "snapshot",
                ] {
                    assert!(
                        shown.contains(expected),
                        "{width}x{rows} missing {expected}: {shown}"
                    );
                }
                if width == 80 {
                    assert!(shown.contains("excludes hooks"), "{shown}");
                }
            }
        }
    }
    Ok(())
}

#[test]
fn context_scrolls_items_and_keeps_the_last_partial_page() -> R {
    let mut context = context_fixture()?;
    context.categories[0].items = serde_json::from_value(json!(
        (0..30)
            .map(|index| json!({ "label": format!("Detail {index:02}"), "tokens": 10 }))
            .collect::<Vec<_>>()
    ))?;
    let mut state = context_state();
    load_context(&mut state, context.clone());
    for (delta, expected, first, last) in [
        (0, "items 1–7 of 30", "Detail 00", "Detail 06"),
        (10, "items 11–17 of 30", "Detail 10", "Detail 16"),
        (18, "items 29–30 of 30", "Detail 28", "Detail 29"),
        (100, "items 30–30 of 30", "Detail 29", "Detail 29"),
    ] {
        update(&mut state, Msg::InspectScroll { delta });
        let shown = body(&state, theme())?;
        for expected in [expected, first, last] {
            assert!(shown.contains(expected), "missing {expected}: {shown}");
        }
        if delta > 0 {
            assert!(!shown.contains("Detail 00"), "{shown}");
        }
    }
    context.categories[0].items.truncate(2);
    load_context(&mut state, context);
    let shown = body(&state, theme())?;
    assert!(
        shown.contains("items 2–2 of 2") && shown.contains("Detail 01"),
        "{shown}"
    );
    update(&mut state, Msg::InspectScroll { delta: -100 });
    let view = view_in(&state, 5_000.0, 80, 7, theme()).ok_or("inspect")?;
    let shown = view
        .lines
        .iter()
        .map(line_text)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        shown.contains("Detail 00") && shown.contains("items 1–1 of 2"),
        "{shown}"
    );
    let footer = line_text(view.footer.as_ref().ok_or("inspect footer")?);
    assert!(
        footer.contains("pgup/down items") && footer.contains("r refresh"),
        "{footer}"
    );
    Ok(())
}

#[test]
fn context_narrow_views_clip_and_keep_the_selected_category_visible() -> R {
    for glyph in [GlyphTier::Ascii, GlyphTier::Blocks] {
        let theme = Theme::new(ColorTier::TrueColor, glyph, true);
        for width in [0, 1, 8, 16, 23, 24] {
            let mut state = context_state();
            load_context(&mut state, context_fixture()?);
            update(&mut state, Msg::OverlayMove { delta: -1 });
            let view = rendered(&state, width, theme)?;
            if width >= 16 {
                let shown = view
                    .lines
                    .iter()
                    .map(line_text)
                    .collect::<Vec<_>>()
                    .join("\n");
                assert!(shown.contains("3 / 3"), "width {width}: {shown}");
                assert!(shown.contains("User mess"), "width {width}: {shown}");
                assert!(shown.contains("~500"), "width {width}: {shown}");
            }
        }
    }
    Ok(())
}
