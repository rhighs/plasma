use crate::layout::{self, COMPOSER_INSET};
use crate::link;
use crate::runtime::Screen;
use crate::screen::{popup_area, prompt_window_start};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::Line;

const TAIL: u8 = 1;
const PROMPT: u8 = 2;
const DRAFT_FROM: u16 = COMPOSER_INSET;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Prompt {
    #[default]
    Chrome,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cells {
    region: u8,
    from: u16,
    to: u16,
    used: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Map {
    rows: Vec<Option<Cells>>,
}

impl Map {
    fn set(&mut self, row: u16, cells: Cells) {
        let at = usize::from(row);
        if self.rows.len() <= at {
            self.rows.resize(at + 1, None);
        }
        self.rows[at] = Some(cells);
    }

    fn clear(&mut self, row: u16) {
        if let Some(slot) = self.rows.get_mut(usize::from(row)) {
            *slot = None;
        }
    }

    fn cells(&self, row: u16) -> Option<Cells> {
        self.rows.get(usize::from(row)).copied().flatten()
    }

    fn extent(&self, region: u8) -> Option<(u16, u16)> {
        let mut rows = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, cells)| cells.is_some_and(|cells| cells.region == region))
            .map(|(row, _)| u16::try_from(row).unwrap_or(u16::MAX));
        let first = rows.next()?;
        Some((first, rows.next_back().unwrap_or(first)))
    }
}

fn lead(line: &Line<'_>) -> u16 {
    let mut cols = 0usize;
    let mut marked = false;
    for (index, span) in line.spans.iter().enumerate() {
        let text = span.content.as_ref();
        if text.chars().all(char::is_whitespace) {
            cols += layout::measure(text);
            continue;
        }
        let more = line.spans[index + 1..]
            .iter()
            .any(|next| !next.content.trim().is_empty());
        if !marked && more && layout::measure(text) <= 2 && !text.chars().any(char::is_alphanumeric)
        {
            cols += layout::measure(text);
            marked = true;
            continue;
        }
        break;
    }
    u16::try_from(cols).unwrap_or(u16::MAX)
}

pub fn selectable(screen: &Screen, prompt: Prompt, area: Rect) -> Map {
    let view = layout::viewport_with_pending(
        area,
        u16::try_from(screen.prompt.len()).unwrap_or(1),
        u16::try_from(screen.request.len()).unwrap_or(0),
        screen.live.is_some(),
        u16::try_from(screen.agents.len()).unwrap_or(0),
        u16::try_from(screen.pending.len()).unwrap_or(0),
    );
    let mut map = Map::default();
    let breadcrumb_height = u16::from(screen.breadcrumb.is_some()).min(view.tail.height);
    let top = (view.tail.y - area.y) + breadcrumb_height;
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
            let limit = usize::from(tail_h);
            let rows = if screen.tail_from_top {
                &screen.tail[..screen.tail.len().min(limit)]
            } else {
                &screen.tail[screen.tail.len().saturating_sub(limit)..]
            };
            for (index, line) in rows.iter().enumerate() {
                let row = top + u16::try_from(index).unwrap_or(u16::MAX);
                let from = lead(line).min(area.width);
                let cells = Cells {
                    region: TAIL,
                    from,
                    to: area.width,
                    used: u16::try_from(line.width())
                        .unwrap_or(u16::MAX)
                        .min(area.width),
                };
                map.set(row, cells);
            }
        }
    }
    if prompt == Prompt::Text && view.prompt.height > 0 {
        let first = prompt_window_start(
            screen.prompt.len(),
            screen.prompt_cursor,
            view.prompt.height,
        );
        let shown = screen
            .prompt
            .len()
            .saturating_sub(first)
            .min(usize::from(view.prompt.height));
        let inner_end = area.width.saturating_sub(COMPOSER_INSET / 2);
        let from = DRAFT_FROM.min(inner_end);
        for index in 0..shown {
            let row = (view.prompt.y - area.y) + u16::try_from(index).unwrap_or(u16::MAX);
            let used = (COMPOSER_INSET / 2)
                .saturating_add(
                    u16::try_from(screen.prompt[first + index].width()).unwrap_or(u16::MAX),
                )
                .min(inner_end);
            let cells = Cells {
                region: PROMPT,
                from,
                to: inner_end,
                used,
            };
            map.set(row, cells);
        }
    }
    if let Some(rect) = popup_area(area, view.rule.y, screen.popup.len()) {
        let start = rect.y.saturating_sub(area.y);
        for row in start..start.saturating_add(rect.height) {
            map.clear(row);
        }
    }
    map
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    region: u8,
    pub anchor: (u16, u16),
    pub head: (u16, u16),
}

impl Selection {
    pub fn start(map: &Map, column: u16, row: u16) -> Option<Self> {
        let cells = map.cells(row)?;
        (cells.from..cells.to).contains(&column).then_some(Self {
            region: cells.region,
            anchor: (column, row),
            head: (column, row),
        })
    }

    pub fn drag(&mut self, map: &Map, column: u16, row: u16) {
        let Some((first, last)) = map.extent(self.region) else {
            return;
        };
        let clamp = |cells: Cells, column: u16| {
            column.clamp(cells.from, cells.to.saturating_sub(1).max(cells.from))
        };
        let own = |row: u16| map.cells(row).filter(|cells| cells.region == self.region);
        if row < first {
            self.head = (own(first).map_or(0, |cells| cells.from), first);
        } else if row > last {
            self.head = (
                own(last).map_or(0, |cells| cells.to.saturating_sub(1)),
                last,
            );
        } else if let Some(cells) = own(row) {
            self.head = (clamp(cells, column), row);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    fn ends(&self) -> ((u16, u16), (u16, u16)) {
        let key = |(column, row): (u16, u16)| (row, column);
        if key(self.anchor) <= key(self.head) {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    fn span(&self, map: &Map, row: u16) -> Option<(u16, u16)> {
        let ((start_column, start_row), (end_column, end_row)) = self.ends();
        if row < start_row || row > end_row {
            return None;
        }
        let cells = map.cells(row).filter(|cells| cells.region == self.region)?;
        let last = cells.used.checked_sub(1)?;
        let from = if row == start_row {
            start_column.max(cells.from)
        } else {
            cells.from
        };
        let to = if row == end_row {
            end_column.min(last)
        } else {
            last
        };
        (from <= to).then_some((from, to))
    }

    pub fn paint(&self, map: &Map, buffer: &mut Buffer) {
        let area = buffer.area;
        for row in area.top()..area.bottom() {
            let Some((from, to)) = self.span(map, row - area.y) else {
                continue;
            };
            for column in from..=to {
                let cell = &mut buffer[(area.x + column, row)];
                cell.set_style(cell.style().add_modifier(Modifier::REVERSED));
            }
        }
    }

    pub fn text(&self, map: &Map, buffer: &Buffer) -> String {
        let area = buffer.area;
        let ((_, first), (_, last)) = self.ends();
        let mut out = String::new();
        for row in first..=last {
            if map
                .cells(row)
                .is_none_or(|cells| cells.region != self.region)
            {
                continue;
            }
            if !out.is_empty() || row > first {
                out.push('\n');
            }
            let Some((from, to)) = self.span(map, row) else {
                continue;
            };
            let Some(cells) = map.cells(row) else {
                continue;
            };
            let mut column = cells.from;
            while column <= to {
                let (visible, _) = link::split(buffer[(area.x + column, area.y + row)].symbol());
                let width = u16::try_from(layout::measure(visible))
                    .unwrap_or(u16::MAX)
                    .max(1);
                let next = column.saturating_add(width);
                if next > from {
                    out.push_str(visible);
                }
                column = next;
            }
        }
        out
    }
}
