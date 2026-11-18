use plasma_tui::layout;
use plasma_tui::runtime::Screen;
use plasma_tui::runtime::render_screen;
use plasma_tui::select::Prompt;
use plasma_tui::select::{Selection, selectable};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{AppState, Msg, Overlay, update};
use ratatui::{Terminal, backend::TestBackend, layout::Rect, text::Line};

#[test]
fn latest_rule_and_hit_area_fit_tiny_layouts_in_every_tier() {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph, false);
            for width in 0..=100 {
                for height in 0..=10 {
                    let area = Rect::new(7, 11, width, height);
                    let view = layout::viewport_layout(area, 1, 0, false, 0);
                    for below in [1, 37, usize::MAX] {
                        let line = layout::latest_rule(below, width, theme);
                        assert!(line.width() <= usize::from(width));
                        let hit = layout::latest_area(view.rule, below, theme);
                        assert_eq!(hit.is_some(), width >= 6 && view.rule.height > 0);
                        if let Some(hit) = hit {
                            assert_eq!(hit.intersection(view.rule), hit);
                            assert_eq!(hit.x, area.x + 2);
                        }
                    }
                    assert!(layout::latest_area(view.rule, 0, theme).is_none());
                }
            }
            let text = layout::latest_rule(37, 100, theme).to_string();
            assert!(text.contains("37 rows below"));
            assert!(text.contains("latest (end)"));
        }
    }
}

#[test]
fn palette_latest_preserves_draft_selection_and_does_not_reemit_inline_history()
-> Result<(), Box<dyn std::error::Error>> {
    use plasma_tui_core::transcript::{MessageKind, TranscriptMessage};
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii, false);
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "s1".into(),
        },
    );
    state.transcript.replace_messages(
        "s1",
        vec![TranscriptMessage {
            id: "m1".into(),
            created: 1.0,
            local: false,
            revision: 0,
            kind: MessageKind::User {
                text: "retained output".into(),
            },
        }],
        None,
        0,
    );
    let mut renderer = Renderer::new(theme);
    let blocks = state.blocks();
    renderer.mark_committed(
        &blocks
            .iter()
            .map(|block| block.id.clone())
            .collect::<Vec<_>>(),
    );
    state.composer.set_draft("unfinished draft");
    let prompt = Prompt::Chrome;
    let screen = Screen {
        prompt: vec![Line::from("unfinished draft")],
        tail: vec![Line::from("retained output")],
        ..Screen::default()
    };
    let area = Rect::new(0, 0, 80, 8);
    let map = selectable(&screen, &prompt, area);
    let view = layout::viewport_layout(area, 1, 0, false, 0);
    let mut selection = Selection::start(&map, 0, view.tail.y).ok_or("selection")?;
    selection.drag(&map, 7, view.tail.y);
    let mut terminal = Terminal::new(TestBackend::new(80, 8))?;
    terminal.draw(|frame| render_screen(frame, &screen, theme))?;
    let before = selection.text(&map, terminal.backend().buffer());
    assert_eq!(before, "retained");

    for overlay in [Overlay::Palette, Overlay::Help] {
        state.scroll.measure(100, 8);
        state.scroll.scroll(-20);
        state.catalog.commands.loaded = true;
        update(&mut state, Msg::PushOverlay { overlay });
        update(
            &mut state,
            Msg::OverlayFilter {
                filter: "latest".into(),
            },
        );
        let surface = state.overlays.top_surface().ok_or("surface")?;
        let index = plasma_tui_core::surface_rows(&state, surface)
            .items()
            .iter()
            .position(|row| row.id == "latest")
            .ok_or("latest")?;
        update(
            &mut state,
            Msg::OverlayMove {
                delta: index as isize,
            },
        );
        assert!(update(&mut state, Msg::OverlayAccept).is_empty());
        assert!(state.scroll.following(), "{overlay:?}");
        assert_eq!(state.composer.draft(), "unfinished draft");
        assert!(state.overlays.is_empty());
        let plan = renderer.plan(&state.blocks(), &[], false, 1.0, 80);
        assert!(plan.commit.is_empty());
        assert!(plan.tail.is_empty());
        assert_eq!(selection.text(&map, terminal.backend().buffer()), before);
    }
    Ok(())
}
