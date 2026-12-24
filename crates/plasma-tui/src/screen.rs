use crate::composer;
use crate::layout;
use crate::overlays::{self, OverlayView};
use crate::theme::{TextRole, Theme};
use crate::transcript::{self, Renderer};
use plasma_tui_core::AppState;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph};

#[derive(Debug, Clone, Default)]
pub struct Screen {
    pub breadcrumb: Option<Line<'static>>,
    pub tail: Vec<Line<'static>>,
    pub tail_from_top: bool,
    pub todos: Vec<Line<'static>>,
    pub request: Vec<Line<'static>>,
    pub popup: Vec<Line<'static>>,
    pub live: Option<Line<'static>>,
    pub pending: Vec<Line<'static>>,
    pub agents: Vec<Line<'static>>,
    pub rule: Option<Line<'static>>,
    pub retry: Option<Line<'static>>,
    pub notice: Option<Line<'static>>,
    pub prompt: Vec<Line<'static>>,
    pub prompt_cursor: Option<usize>,
    pub status: Line<'static>,
}

pub fn dialog_contents(
    view: &OverlayView,
    filter: Option<&str>,
    rows: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    let (head_rows, tail_rows) = dialog_chrome(rows, filter.is_some(), view.footer.is_some());
    let mut head = Vec::new();
    if let Some(filter) = filter.filter(|_| head_rows > 0) {
        head.push(Line::from(vec![
            Span::styled(
                format!("{} ", theme.arrow()),
                theme.style(TextRole::ComposerMarker),
            ),
            Span::styled(
                crate::sanitise::one_line(filter),
                theme.style(TextRole::ComposerText),
            ),
            Span::styled(
                theme.cursor().to_string(),
                theme.style(TextRole::ComposerText),
            ),
        ]));
        head.resize(head_rows, Line::default());
    }
    let mut tail = Vec::new();
    if let Some(footer) = view.footer.as_ref().filter(|_| tail_rows > 0) {
        tail.resize(tail_rows - 1, Line::default());
        tail.push(footer.clone());
    }
    let body = rows.saturating_sub(head_rows + tail_rows);
    head.into_iter()
        .chain(view.lines.iter().take(body).cloned())
        .chain(tail)
        .collect()
}

pub(crate) fn dialog_chrome(rows: usize, filter: bool, footer: bool) -> (usize, usize) {
    let head = usize::from(filter && rows > 1);
    let tail = usize::from(footer && rows > head + 1);
    let gap = usize::from(rows > head + tail + 2);
    (head * (1 + gap), tail * (1 + gap))
}

pub fn dialog_rows(height: u16) -> usize {
    usize::from(height.saturating_sub(5)).max(4)
}

pub(crate) fn dialog_height(
    width: u16,
    height: u16,
    live: bool,
    agents: usize,
    pending_rows: u16,
) -> usize {
    usize::from(
        layout::viewport_with_pending(
            Rect::new(0, 0, width, height),
            u16::try_from(dialog_rows(height)).unwrap_or(u16::MAX),
            0,
            live,
            u16::try_from(agents).unwrap_or(u16::MAX),
            pending_rows,
        )
        .prompt
        .height,
    )
}

pub(crate) fn closing_row_fits(
    width: u16,
    height: u16,
    prompt_rows: u16,
    agents: u16,
    pending_rows: u16,
) -> bool {
    let rows = |live| {
        let view = layout::viewport_with_pending(
            Rect::new(0, 0, width, height),
            prompt_rows,
            0,
            live,
            agents,
            pending_rows,
        );
        (view.prompt.height, view.pending.height, view.agents.height)
    };
    rows(true) == rows(false)
}

pub fn composer_contents(
    state: &AppState,
    width: u16,
    rows: usize,
    theme: Theme,
) -> Vec<Line<'static>> {
    composer_contents_focused(state, width, rows, theme, true, true)
}

pub(crate) fn composer_contents_focused(
    state: &AppState,
    width: u16,
    rows: usize,
    theme: Theme,
    focused: bool,
    caret: bool,
) -> Vec<Line<'static>> {
    composer_contents_with_cursor(state, width, rows, theme, focused, caret).0
}

pub(crate) fn composer_contents_with_cursor(
    state: &AppState,
    width: u16,
    rows: usize,
    theme: Theme,
    focused: bool,
    caret: bool,
) -> (Vec<Line<'static>>, Option<usize>) {
    let inner = width.saturating_sub(layout::COMPOSER_INSET);
    let request = overlays::request_zone_for_state(state, inner, rows, theme);
    if request.is_empty() {
        return composer::prompt_lines_with_cursor(state, inner, theme, focused, caret);
    }
    (request, None)
}

pub fn render_screen(frame: &mut Frame<'_>, screen: &Screen, theme: Theme) {
    let area = frame.area();
    if let Some(background) = theme.background() {
        frame
            .buffer_mut()
            .set_style(area, ratatui::style::Style::default().bg(background));
    }
    let view = layout::viewport_with_pending(
        area,
        u16::try_from(screen.prompt.len()).unwrap_or(1),
        u16::try_from(screen.request.len()).unwrap_or(0),
        screen.live.is_some(),
        u16::try_from(screen.agents.len()).unwrap_or(0),
        u16::try_from(screen.pending.len()).unwrap_or(0),
    );
    let breadcrumb_height = u16::from(screen.breadcrumb.is_some()).min(view.tail.height);
    if let Some(breadcrumb) = &screen.breadcrumb
        && breadcrumb_height > 0
    {
        frame.render_widget(
            Paragraph::new(breadcrumb.clone()),
            Rect::new(view.tail.x, view.tail.y, view.tail.width, 1),
        );
    }
    if view.tail.height > breadcrumb_height {
        let avail = view.tail.height - breadcrumb_height;
        let todo_rows = if screen.todos.is_empty() || avail <= 2 {
            0
        } else {
            u16::try_from(screen.todos.len())
                .unwrap_or(u16::MAX)
                .min(avail.saturating_sub(1))
        };
        let todo_gap = u16::from(todo_rows > 0 && avail > todo_rows + 1);
        let tail_h = avail - todo_rows - todo_gap;
        if tail_h > 0 {
            let tail = Rect::new(
                view.tail.x,
                view.tail.y + breadcrumb_height,
                view.tail.width,
                tail_h,
            );
            let rows = if screen.tail_from_top {
                head_rows(&screen.tail, tail.height)
            } else {
                tail_rows(&screen.tail, tail.height)
            };
            frame.render_widget(Paragraph::new(rows), tail);
        }
        if todo_rows > 0 {
            let todos = Rect::new(
                view.tail.x,
                view.tail.y + breadcrumb_height + tail_h + todo_gap,
                view.tail.width,
                todo_rows,
            );
            frame.render_widget(Paragraph::new(head_rows(&screen.todos, todo_rows)), todos);
        }
    }
    if view.request.height > 0 {
        frame.render_widget(
            Paragraph::new(tail_rows(&screen.request, view.request.height)),
            view.request,
        );
    }
    if view.live.height > 0
        && let Some(live) = &screen.live
    {
        frame.render_widget(Paragraph::new(live.clone()), view.live);
    }
    if view.pending.height > 0 {
        frame.render_widget(
            Paragraph::new(head_rows(&screen.pending, view.pending.height)),
            view.pending,
        );
    }
    if view.agents.height > 0 {
        frame.render_widget(
            Paragraph::new(head_rows(&screen.agents, view.agents.height)),
            view.agents,
        );
    }
    if view.rule.height > 0 {
        let rule = screen
            .rule
            .clone()
            .unwrap_or_else(|| layout::rule_line(area.width, theme));
        let [_, corner, _, _] = theme.corners();
        render_border(frame, rule, screen.retry.as_ref(), corner, view.rule, theme);
    }
    if view.prompt.height > 0 {
        let visible = match screen.prompt_cursor {
            Some(cursor_row) => window_rows(&screen.prompt, cursor_row, view.prompt.height),
            None => tail_rows(&screen.prompt, view.prompt.height),
        };
        let rows: Vec<Line<'static>> = visible
            .iter()
            .map(|line| layout::composer_row(line, area.width, theme))
            .collect();
        frame.render_widget(Paragraph::new(rows), view.prompt);
    }
    if view.bottom.height > 0 && view.bottom.y > view.rule.y {
        let [_, _, _, corner] = theme.corners();
        render_border(
            frame,
            layout::composer_bottom(area.width, theme),
            screen.notice.as_ref(),
            corner,
            view.bottom,
            theme,
        );
    }
    frame.render_widget(Paragraph::new(screen.status.clone()), view.status);

    if let Some(rect) = popup_area(area, view.rule.y, screen.popup.len()) {
        frame.render_widget(Clear, rect);
        if let Some(background) = theme.background() {
            frame
                .buffer_mut()
                .set_style(rect, ratatui::style::Style::default().bg(background));
        }
        frame.render_widget(Paragraph::new(screen.popup.clone()), rect);
    }
}

fn render_border(
    frame: &mut Frame<'_>,
    border: Line<'static>,
    notice: Option<&Line<'static>>,
    corner: &'static str,
    area: Rect,
    theme: Theme,
) {
    let Some(notice) = notice else {
        frame.render_widget(Paragraph::new(border), area);
        return;
    };
    let mut notice = notice.clone();
    notice
        .spans
        .push(Span::styled(corner, theme.composer_border()));
    let width = layout::measured(&notice) as u16;
    let x = area.right().saturating_sub(width).max(area.x);
    frame.render_widget(
        Paragraph::new(border),
        Rect::new(area.x, area.y, x - area.x, 1),
    );
    frame.render_widget(
        Paragraph::new(notice),
        Rect::new(x, area.y, area.right() - x, 1),
    );
}

pub(crate) fn prompt_window_start(len: usize, cursor: Option<usize>, height: u16) -> usize {
    let height = usize::from(height);
    if len <= height || height == 0 {
        return 0;
    }
    match cursor {
        Some(cursor) => {
            let cursor = cursor.min(len - 1);
            let end = (cursor + 1).max(height).min(len);
            end.saturating_sub(height)
        }
        None => len.saturating_sub(height),
    }
}

fn window_rows(lines: &[Line<'static>], cursor: usize, height: u16) -> Vec<Line<'static>> {
    let start = prompt_window_start(lines.len(), Some(cursor), height);
    let end = start.saturating_add(usize::from(height)).min(lines.len());
    lines[start..end].to_vec()
}

fn tail_rows(lines: &[Line<'static>], height: u16) -> Vec<Line<'static>> {
    let height = usize::from(height);
    let start = lines.len().saturating_sub(height);
    lines[start..].to_vec()
}

fn head_rows(lines: &[Line<'static>], height: u16) -> Vec<Line<'static>> {
    lines.iter().take(usize::from(height)).cloned().collect()
}

pub(crate) fn popup_area(area: Rect, rule_y: u16, rows: usize) -> Option<Rect> {
    if rows == 0 {
        return None;
    }
    let height = u16::try_from(rows)
        .unwrap_or(1)
        .min(area.height.saturating_sub(2).max(1));
    let y = rule_y.saturating_sub(height).max(area.y);
    Some(Rect::new(area.x, y, area.width, height))
}

#[derive(Debug, Clone, Default)]
pub struct FullscreenTail {
    pub lines: Vec<Line<'static>>,
    pub rows: usize,
}

pub fn fullscreen_tail(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
) -> FullscreenTail {
    fullscreen_tail_with_banner(renderer, state, now, width, height, Vec::new()).0
}

pub(crate) fn fullscreen_tail_with_banner(
    renderer: &mut Renderer,
    state: &mut AppState,
    now: f64,
    width: u16,
    height: usize,
    banner: Vec<Line<'static>>,
) -> (FullscreenTail, bool) {
    let banner_rows = banner.len();
    let mut head = banner;
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.tasks, state.active_session());
    let items = transcript::sequence(&blocks, &subagents);
    let held = state.scroll.held();
    let first = (!state.scroll.following()).then(|| state.scroll.first_row());
    let anchor = renderer.reflow_anchor(first, state.scroll.total_rows());
    let body_rows = renderer.measure(&items, now, width);
    if !head.is_empty() && body_rows > 0 {
        head.push(Line::default());
    }
    let total = head.len() + body_rows;
    if std::mem::take(&mut state.history_prepended) {
        state.scroll.measure_prepend(total, height);
    } else {
        state.scroll.measure(total, height);
    }
    if let Some(row) = anchor.and_then(|anchor| renderer.anchor_row(anchor, head.len())) {
        if held {
            state.scroll.hold(row);
        } else {
            state.scroll.jump_to(row);
        }
    }
    let (start, end) = if body_rows == 0 {
        (0, total.min(height))
    } else {
        let end = total - state.scroll.offset();
        (end.saturating_sub(height), end)
    };
    let banner_visible = banner_rows > 0 && start < banner_rows;
    let shown = start.min(head.len())..end.min(head.len());
    let mut lines: Vec<Line<'static>> = head
        .get(shown)
        .map(<[Line<'static>]>::to_vec)
        .unwrap_or_default();
    let rows = start.saturating_sub(head.len())..end.saturating_sub(head.len());
    renderer.append_view(&items, rows, now, width, &mut lines);
    (FullscreenTail { lines, rows: total }, banner_visible)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ColorTier, GlyphTier};
    use plasma_tui_core::{Msg, Overlay, surface_rows, update};
    use ratatui::backend::TestBackend;
    use ratatui::{Terminal, TerminalOptions, Viewport};

    #[test]
    fn running_inline_pickers_keep_the_filter_and_third_or_last_selection()
    -> Result<(), Box<dyn std::error::Error>> {
        let mut state = AppState::default();
        update(
            &mut state,
            Msg::PushOverlay {
                overlay: Overlay::Palette,
            },
        );
        update(&mut state, Msg::CommandsLoaded(Vec::new()));
        update(&mut state, Msg::OverlayFilter { filter: "s".into() });
        let items = surface_rows(&state, state.overlays.top_surface().ok_or("palette")?)
            .items()
            .to_vec();
        assert!(items.len() > 3);
        for selected in [2, items.len() - 1] {
            let surface = state.overlays.top_surface_mut().ok_or("palette")?;
            let delta = selected as isize - surface.selected() as isize;
            surface.move_selection(delta, items.len());
            for color in [
                ColorTier::TrueColor,
                ColorTier::Ansi256,
                ColorTier::Ansi16,
                ColorTier::Mono,
            ] {
                for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
                    let theme = Theme::new(color, glyph);
                    for height in [6, 7, layout::inline_height(24), 9, 10, 24] {
                        for live in [false, true] {
                            for agents in [0, 2] {
                                let rows = dialog_height(80, height, live, agents, 0);
                                if height == 8 && live && agents == 0 {
                                    assert_eq!(rows, 2);
                                }
                                let (head, tail) = dialog_chrome(rows, true, true);
                                let view = overlays::view_in(
                                    &state,
                                    0.0,
                                    78,
                                    rows.saturating_sub(head + tail),
                                    theme,
                                )
                                .ok_or("picker")?;
                                let screen = Screen {
                                    tail: vec![Line::from("transcript")],
                                    live: live.then(|| Line::from("thinking")),
                                    agents: vec![Line::from("agent"); agents],
                                    rule: Some(layout::titled_rule(&view.title, 80, theme)),
                                    prompt: dialog_contents(&view, Some("s"), rows, theme),
                                    ..Screen::default()
                                };
                                assert!(screen.prompt.len() <= rows);
                                let mut terminal = Terminal::with_options(
                                    TestBackend::new(80, 24),
                                    TerminalOptions {
                                        viewport: Viewport::Inline(height),
                                    },
                                )?;
                                terminal.draw(|frame| render_screen(frame, &screen, theme))?;
                                let buffer = terminal.backend().buffer();
                                let rendered = (0..24)
                                    .map(|y| {
                                        (0..80).map(|x| buffer[(x, y)].symbol()).collect::<String>()
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                let selection =
                                    format!("{} {}", theme.arrow(), items[selected].title);
                                assert!(rendered.contains(&selection), "{height} rows: {rendered}");
                                if head > 0 {
                                    assert!(
                                        rendered.contains(&format!("{} s", theme.arrow())),
                                        "{rendered}"
                                    );
                                }
                                if tail > 0 {
                                    assert!(rendered.contains("esc"), "{rendered}");
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    #[test]
    fn the_closing_row_never_takes_rows_from_the_draft_or_the_agents() {
        let inline = layout::inline_height(24);
        assert!(closing_row_fits(80, inline, 1, 0, 0));
        assert!(!closing_row_fits(80, inline, 4, 0, 0));
        assert!(!closing_row_fits(80, inline, 1, 2, 0));
        assert!(closing_row_fits(80, 24, 4, 2, 0));
        assert_eq!(dialog_height(80, inline, false, 0, 0), 4);
        for height in 1..layout::MIN_VIEWPORT {
            let view =
                |live| layout::viewport_with_pending(Rect::new(0, 0, 80, height), 1, 0, live, 0, 0);
            assert_eq!(view(true), view(false));
        }
    }

    #[test]
    fn picker_chrome_fits_even_without_room_for_gaps_or_hints() {
        let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
        let view = OverlayView {
            title: "picker".into(),
            lines: (0..12).map(|i| Line::from(format!("item {i}"))).collect(),
            footer: Some(Line::from("enter select / esc back")),
        };
        for rows in 0..20 {
            for filter in [None, Some("filter")] {
                let lines = dialog_contents(&view, filter, rows, theme);
                assert!(lines.len() <= rows, "{rows}: {lines:?}");
                if rows > 0 {
                    assert!(lines.iter().any(|line| line.to_string() == "item 0"));
                }
                if rows > 1 && filter.is_some() {
                    assert!(lines[0].to_string().contains("filter"));
                }
            }
        }
        let lines = dialog_contents(&view, Some("filter"), 16, theme);
        assert_eq!(lines.len(), 16);
        assert_eq!(lines[1], Line::default());
        assert_eq!(lines[14], Line::default());
        assert!(lines[15].to_string().contains("esc"));
    }

    #[test]
    fn fullscreen_tail_with_banner_anchors_top_when_body_is_empty() {
        let mut state = AppState::default();
        let theme = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
        let mut renderer = Renderer::new(theme);
        let banner: Vec<Line<'static>> =
            (0..7).map(|i| Line::from(format!("orb row {i}"))).collect();
        let (view, _) =
            fullscreen_tail_with_banner(&mut renderer, &mut state, 100.0, 80, 4, banner);
        assert_eq!(view.lines.len(), 4);
        assert_eq!(view.lines[0].to_string(), "orb row 0");
        assert_eq!(view.lines[3].to_string(), "orb row 3");
    }
}
