//! Fullscreen mouse selection copies content only: the draft and transcript
//! text, never the composer's border, marker or cursor, the gutter, the
//! status row or a popup.

mod common;

use common as fixture;
use plasma_tui::layout;
use plasma_tui::runtime::{Screen, composer_contents, render_screen};
use plasma_tui::select::{self, Map, Prompt, Selection};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

const WIDTH: u16 = 40;
const HEIGHT: u16 = 14;
const DRAFT: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa";

fn themes() -> Vec<Theme> {
    [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ]
    .into_iter()
    .flat_map(|color| {
        [GlyphTier::Blocks, GlyphTier::Ascii]
            .into_iter()
            .map(move |glyph| Theme::new(color, glyph, true))
    })
    .collect()
}

struct Frame {
    screen: Screen,
    map: Map,
    buffer: Buffer,
    prompt_top: u16,
}

fn frame(
    theme: Theme,
    draft: &str,
    tail: Vec<Line<'static>>,
    popup: Vec<Line<'static>>,
) -> Result<Frame, Box<dyn Error>> {
    let mut state = fixture::ready();
    state.composer.set_draft(draft);
    let prompt = composer_contents(&state, WIDTH, 8, theme);
    let kind = Prompt::Draft(plasma_tui::composer::copy_rows(
        &state,
        WIDTH - layout::COMPOSER_INSET,
        theme,
    ));
    let screen = Screen {
        tail,
        popup,
        prompt,
        rule: Some(layout::rule_line(WIDTH, theme)),
        status: Line::from("status row"),
        ..Screen::default()
    };
    let area = Rect::new(0, 0, WIDTH, HEIGHT);
    let map = select::selectable(&screen, &kind, area);
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT))?;
    terminal.draw(|frame| render_screen(frame, &screen, theme))?;
    let buffer = terminal.backend().buffer().clone();
    let prompt_top = layout::viewport_layout(
        area,
        u16::try_from(screen.prompt.len()).unwrap_or(1),
        0,
        false,
        0,
    )
    .prompt
    .y;
    Ok(Frame {
        screen,
        map,
        buffer,
        prompt_top,
    })
}

fn tail_lines(rows: &[&str]) -> Vec<Line<'static>> {
    rows.iter()
        .map(|row| Line::from(Span::raw((*row).to_string())))
        .collect()
}

#[test]
fn a_drag_over_a_wrapped_draft_copies_the_draft_and_nothing_else() -> Test {
    for theme in themes() {
        let f = frame(theme, DRAFT, tail_lines(&["transcript row"]), Vec::new())?;
        let rows = u16::try_from(f.screen.prompt.len()).unwrap_or(0);
        assert!(rows >= 2, "the draft wraps over rows");
        let mut selection = Selection::start(&f.map, 4, f.prompt_top).ok_or("chrome")?;
        selection.drag(&f.map, WIDTH - 1, f.prompt_top + rows - 1);
        let copied = selection.text(&f.map, &f.buffer);
        assert_eq!(copied, DRAFT, "{theme:?}");
        for glyph in ['│', '›', '>', '▊', '╭', '╰'] {
            assert!(!copied.contains(glyph), "{theme:?} {glyph}");
        }
    }
    Ok(())
}

#[test]
fn chrome_starts_no_selection() -> Test {
    for theme in themes() {
        let f = frame(theme, DRAFT, tail_lines(&["transcript row"]), Vec::new())?;
        let top = f.prompt_top;
        for column in [0, 1, 2, 3, WIDTH - 2, WIDTH - 1] {
            assert!(
                Selection::start(&f.map, column, top).is_none(),
                "{theme:?} border, padding or marker at column {column}"
            );
        }
        assert!(
            Selection::start(&f.map, 10, top - 1).is_none(),
            "the top border"
        );
        assert!(
            Selection::start(&f.map, 4, HEIGHT - 1).is_none(),
            "the status row"
        );
    }
    Ok(())
}

#[test]
fn a_drag_stays_inside_the_region_it_started_in() -> Test {
    for theme in themes() {
        let f = frame(
            theme,
            DRAFT,
            tail_lines(&["first row", "second row"]),
            Vec::new(),
        )?;
        let last = f.prompt_top + u16::try_from(f.screen.prompt.len()).unwrap_or(1) - 1;
        let mut selection = Selection::start(&f.map, 6, last).ok_or("chrome")?;
        selection.drag(&f.map, 0, 0);
        let copied = selection.text(&f.map, &f.buffer);
        assert!(!copied.contains("row"), "{theme:?} {copied}");
        assert!(DRAFT.contains(copied.trim()), "{theme:?} {copied}");

        let mut selection = Selection::start(&f.map, 0, 0).ok_or("chrome")?;
        selection.drag(&f.map, 20, HEIGHT - 1);
        let copied = selection.text(&f.map, &f.buffer);
        assert!(copied.contains("first row"), "{theme:?} {copied}");
        assert!(!copied.contains("alpha"), "{theme:?} {copied}");
        assert!(!copied.contains("status"), "{theme:?} {copied}");
    }
    Ok(())
}

#[test]
fn the_highlight_covers_only_the_copied_cells() -> Test {
    for theme in themes() {
        let mut f = frame(theme, DRAFT, tail_lines(&["transcript row"]), Vec::new())?;
        let rows = u16::try_from(f.screen.prompt.len()).unwrap_or(0);
        let mut selection = Selection::start(&f.map, 4, f.prompt_top).ok_or("chrome")?;
        selection.drag(&f.map, WIDTH - 1, f.prompt_top + rows - 1);
        selection.paint(&f.map, &mut f.buffer);
        let reversed = |x: u16, y: u16| {
            f.buffer[(x, y)]
                .style()
                .add_modifier
                .contains(Modifier::REVERSED)
        };
        for y in f.prompt_top..f.prompt_top + rows {
            for x in [0, 1, 2, 3, WIDTH - 2, WIDTH - 1] {
                assert!(!reversed(x, y), "{theme:?} chrome cell {x},{y}");
            }
        }
        assert!(reversed(4, f.prompt_top), "{theme:?} the first letter");
        assert!(!reversed(1, 0), "{theme:?} transcript untouched");
    }
    Ok(())
}

#[test]
fn a_popup_over_the_transcript_is_not_selectable() -> Test {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let f = frame(
        theme,
        "/",
        tail_lines(&["a", "b", "c", "d", "e", "f", "g", "h"]),
        tail_lines(&["/help", "/exit"]),
    )?;
    let rule = f.prompt_top - 1;
    assert!(Selection::start(&f.map, 1, rule - 1).is_none());
    assert!(Selection::start(&f.map, 1, rule - 2).is_none());
    assert!(Selection::start(&f.map, 1, rule - 3).is_some());
    Ok(())
}

#[test]
fn transcript_copy_skips_the_gutter_and_marks_but_keeps_text_and_blank_lines() -> Test {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let tail = vec![
        Line::from(vec![
            Span::raw(" "),
            Span::raw("› "),
            Span::raw("question one"),
        ]),
        Line::default(),
        Line::from(vec![Span::raw("   "), Span::raw("an answer line")]),
        Line::from(vec![Span::raw(" "), Span::raw("1. numbered item")]),
        Line::from(vec![
            Span::raw(" "),
            Span::raw("│ "),
            Span::raw("code in a block"),
        ]),
    ];
    let f = frame(theme, "", tail, Vec::new())?;
    assert!(
        Selection::start(&f.map, 0, 0).is_none(),
        "the gutter cell starts nothing"
    );
    assert!(
        Selection::start(&f.map, 1, 0).is_none(),
        "the mark cell starts nothing"
    );
    let mut selection = Selection::start(&f.map, 3, 0).ok_or("chrome")?;
    selection.drag(&f.map, WIDTH - 1, 4);
    assert_eq!(
        selection.text(&f.map, &f.buffer),
        "question one\n\nan answer line\n1. numbered item\ncode in a block"
    );
    Ok(())
}

#[test]
fn real_newlines_stay_and_wrapped_rows_rejoin() -> Test {
    let draft = "first line\nsecond line is long enough to wrap over two rows\n\nfourth";
    for theme in themes() {
        let f = frame(theme, draft, tail_lines(&["t"]), Vec::new())?;
        let rows = u16::try_from(f.screen.prompt.len()).unwrap_or(0);
        let mut selection = Selection::start(&f.map, 4, f.prompt_top).ok_or("chrome")?;
        selection.drag(&f.map, WIDTH - 1, f.prompt_top + rows - 1);
        assert_eq!(selection.text(&f.map, &f.buffer), draft, "{theme:?}");
    }
    Ok(())
}
