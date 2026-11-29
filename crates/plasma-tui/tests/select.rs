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
            .map(move |glyph| Theme::new(color, glyph))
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
    frame_at(theme, draft, draft.chars().count(), tail, popup)
}

fn frame_at(
    theme: Theme,
    draft: &str,
    cursor: usize,
    tail: Vec<Line<'static>>,
    popup: Vec<Line<'static>>,
) -> Result<Frame, Box<dyn Error>> {
    let mut state = fixture::ready();
    state.composer.set_draft(draft);
    state.composer.editor_mut().set_cursor(cursor);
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
fn copying_wide_text_skips_continuations_but_keeps_real_spaces() -> Test {
    for theme in themes() {
        for text in ["你好世界", "🙂🚀", "你 好 🙂  ", "ordinary  spaces  "] {
            let f = frame(theme, text, tail_lines(&[text]), Vec::new())?;
            for (offset, row) in [(0, 0), (4, f.prompt_top)] {
                let mut selection = Selection::start(&f.map, offset, row).ok_or("text")?;
                selection.drag(&f.map, WIDTH - 1, row);
                assert_eq!(selection.text(&f.map, &f.buffer), text, "{theme:?}");
            }
        }
        let text = "你 🙂 好  ";
        let f = frame(theme, text, tail_lines(&[text]), Vec::new())?;
        for (offset, row) in [(0, 0), (4, f.prompt_top)] {
            assert_eq!(f.buffer[(offset + 1, row)].symbol(), " ");
            for (from, to, expected) in [
                (1, 4, "你 🙂"),
                (3, 6, "🙂 好"),
                (4, 7, "🙂 好"),
                (2, 5, " 🙂 "),
                (8, 9, "  "),
                (0, 2, "你 "),
            ] {
                for (start, end) in [(from, to), (to, from)] {
                    let mut selection =
                        Selection::start(&f.map, offset + start, row).ok_or("text")?;
                    selection.drag(&f.map, offset + end, row);
                    assert_eq!(selection.text(&f.map, &f.buffer), expected, "{theme:?}");
                }
            }
        }
        for text in (0..=40)
            .map(|length| format!("{} 你好 🙂  \nend  ", "x".repeat(length)))
            .chain([
                "你好 🙂  \nend  ".to_string(),
                "e\u{301} 👩‍💻  \nend  ".to_string(),
            ])
        {
            for cursor in 0..=text.chars().count() {
                let f = frame_at(theme, &text, cursor, Vec::new(), Vec::new())?;
                let mut selection = Selection::start(&f.map, 4, f.prompt_top).ok_or("text")?;
                selection.drag(&f.map, WIDTH - 1, HEIGHT - 1);
                assert_eq!(
                    selection.text(&f.map, &f.buffer),
                    text,
                    "{theme:?} {cursor}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn a_drag_over_a_wrapped_draft_copies_and_highlights_only_the_draft() -> Test {
    let draft = "first line\nsecond line is long enough to wrap over two rows\n\nfourth";
    for theme in themes() {
        let mut f = frame(theme, draft, tail_lines(&["transcript row"]), Vec::new())?;
        let top = f.prompt_top;
        let rows = u16::try_from(f.screen.prompt.len()).unwrap_or(0);
        for x in [0, 1, 2, 3, WIDTH - 2, WIDTH - 1] {
            assert!(Selection::start(&f.map, x, top).is_none(), "{theme:?} {x}");
        }
        assert!(Selection::start(&f.map, 10, top - 1).is_none());
        assert!(Selection::start(&f.map, 4, HEIGHT - 1).is_none());

        let mut selection = Selection::start(&f.map, 4, top).ok_or("chrome")?;
        selection.drag(&f.map, WIDTH - 1, top + rows - 1);
        assert_eq!(selection.text(&f.map, &f.buffer), draft, "{theme:?}");
        selection.paint(&f.map, &mut f.buffer);
        let reversed = |x: u16, y: u16| {
            f.buffer[(x, y)]
                .style()
                .add_modifier
                .contains(Modifier::REVERSED)
        };
        for y in top..top + rows {
            for x in [0, 1, 2, 3, WIDTH - 2, WIDTH - 1] {
                assert!(!reversed(x, y), "{theme:?} chrome cell {x},{y}");
            }
        }
        assert!(reversed(4, top), "{theme:?}");
        assert!(!reversed(1, 0), "{theme:?}");
    }
    Ok(())
}

#[test]
fn a_drag_stays_inside_the_region_it_started_in() -> Test {
    let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let f = frame(theme, DRAFT, tail_lines(&["first row"]), Vec::new())?;
    let last = f.prompt_top + u16::try_from(f.screen.prompt.len()).unwrap_or(1) - 1;
    let mut selection = Selection::start(&f.map, 6, last).ok_or("chrome")?;
    selection.drag(&f.map, 0, 0);
    let copied = selection.text(&f.map, &f.buffer);
    assert!(
        !copied.contains("row") && DRAFT.contains(copied.trim()),
        "{copied}"
    );

    let mut selection = Selection::start(&f.map, 0, 0).ok_or("chrome")?;
    selection.drag(&f.map, 20, HEIGHT - 1);
    assert_eq!(selection.text(&f.map, &f.buffer).trim(), "first row");
    Ok(())
}

#[test]
fn a_popup_over_the_transcript_is_not_selectable() -> Test {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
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
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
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
    assert!(Selection::start(&f.map, 0, 0).is_none());
    assert!(Selection::start(&f.map, 1, 0).is_none());
    let mut selection = Selection::start(&f.map, 3, 0).ok_or("chrome")?;
    selection.drag(&f.map, WIDTH - 1, 4);
    assert_eq!(
        selection.text(&f.map, &f.buffer),
        "question one\n\nan answer line\n1. numbered item\ncode in a block"
    );
    Ok(())
}

#[test]
fn active_todos_keep_tail_selection_aligned_and_todos_non_selectable() -> Test {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let area = Rect::new(0, 0, 80, 24);
    let mut tail = Vec::new();
    for i in 0..9 {
        if i % 2 == 0 {
            tail.push(Line::default());
        } else {
            tail.push(Line::from("  hi"));
        }
    }
    for i in 9..25 {
        tail.push(Line::from(vec![
            Span::raw("  "),
            Span::raw(format!(
                "VISIBLE_ROW_{i:02}_IMPORTANT_TRANSCRIPT_TEXT_1234567890"
            )),
        ]));
    }
    let state = fixture::ready();
    let prompt = composer_contents(&state, area.width, 8, theme);
    let screen = Screen {
        tail,
        todos: vec![
            Line::from("  • Todo item one (short)"),
            Line::from("  • Todo item two (longer todo text 12345)"),
        ],
        prompt,
        rule: Some(layout::rule_line(area.width, theme)),
        status: Line::from("status row"),
        ..Screen::default()
    };
    let map = select::selectable(&screen, &Prompt::Chrome, area);
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height))?;
    terminal.draw(|frame| render_screen(frame, &screen, theme))?;
    let buffer = terminal.backend().buffer();

    // Tail has 16 visible rows (0..16); row 16 is todo_gap, rows 17..19 are todos.
    assert!(Selection::start(&map, 2, 16).is_none(), "todo_gap");
    assert!(Selection::start(&map, 2, 17).is_none(), "todo row 0");
    assert!(Selection::start(&map, 2, 18).is_none(), "todo row 1");

    let mut row0 = Selection::start(&map, 2, 0).ok_or("row 0 selectable")?;
    row0.drag(&map, area.width - 1, 0);
    assert_eq!(
        row0.text(&map, buffer),
        "VISIBLE_ROW_09_IMPORTANT_TRANSCRIPT_TEXT_1234567890"
    );

    let mut drag_all = Selection::start(&map, 2, 0).ok_or("drag start")?;
    drag_all.drag(&map, area.width - 1, area.height - 1);
    let copied = drag_all.text(&map, buffer);
    let expected: Vec<String> = (9..25)
        .map(|i| format!("VISIBLE_ROW_{i:02}_IMPORTANT_TRANSCRIPT_TEXT_1234567890"))
        .collect();
    assert_eq!(copied, expected.join("\n"));
    assert!(!copied.contains("Todo item"));

    // Breadcrumb shifts visible tail down by 1 row and reduces tail_h from 16 to 15.
    let mut with_breadcrumb = screen;
    with_breadcrumb.breadcrumb = Some(Line::from("  breadcrumb"));
    let map = select::selectable(&with_breadcrumb, &Prompt::Chrome, area);
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height))?;
    terminal.draw(|frame| render_screen(frame, &with_breadcrumb, theme))?;
    let buffer = terminal.backend().buffer();
    assert!(Selection::start(&map, 2, 0).is_none(), "breadcrumb");
    assert!(Selection::start(&map, 2, 16).is_none(), "todo_gap");
    assert!(Selection::start(&map, 2, 17).is_none(), "todo row 0");
    let mut row1 = Selection::start(&map, 2, 1).ok_or("row 1 selectable")?;
    row1.drag(&map, area.width - 1, 1);
    assert_eq!(
        row1.text(&map, buffer),
        "VISIBLE_ROW_10_IMPORTANT_TRANSCRIPT_TEXT_1234567890"
    );
    Ok(())
}

#[test]
fn tail_from_top_selects_head_rows_not_tail_rows() -> Test {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);
    let area = Rect::new(0, 0, 80, 24);
    let mut tail: Vec<Line<'static>> = (0..19)
        .map(|i| Line::from(format!("  LONG HEAD ROW {i:02} ABCDEFGHIJKLMNOPQRSTUVWXYZ")))
        .collect();
    for i in 19..30 {
        tail.push(Line::from(format!("  SHORT {i:02}")));
    }
    let state = fixture::ready();
    let prompt = composer_contents(&state, area.width, 8, theme);
    let screen = Screen {
        tail,
        tail_from_top: true,
        prompt,
        rule: Some(layout::rule_line(area.width, theme)),
        status: Line::from("status row"),
        ..Screen::default()
    };
    let map = select::selectable(&screen, &Prompt::Chrome, area);
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height))?;
    terminal.draw(|frame| render_screen(frame, &screen, theme))?;
    let buffer = terminal.backend().buffer();

    let mut row0 = Selection::start(&map, 2, 0).ok_or("row 0 selectable")?;
    row0.drag(&map, area.width - 1, 0);
    assert_eq!(
        row0.text(&map, buffer),
        "LONG HEAD ROW 00 ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    );

    let mut row18 = Selection::start(&map, 2, 18).ok_or("row 18 selectable")?;
    row18.drag(&map, area.width - 1, 18);
    assert_eq!(
        row18.text(&map, buffer),
        "LONG HEAD ROW 18 ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    );
    assert!(Selection::start(&map, 2, 19).is_none(), "tail gap");
    Ok(())
}
