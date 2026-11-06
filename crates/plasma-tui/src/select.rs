//! Mouse selection in fullscreen mode, where the client captures the mouse
//! for the wheel and the terminal's own selection is unavailable: a drag
//! highlights cells in reading order and the release copies their text.

use crate::link;
use ratatui::buffer::Buffer;
use ratatui::style::Modifier;

/// A drag from `anchor` to `head`, as (column, row) cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: (u16, u16),
    pub head: (u16, u16),
}

impl Selection {
    pub fn at(column: u16, row: u16) -> Self {
        Self {
            anchor: (column, row),
            head: (column, row),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The first and last cell in reading order.
    fn ends(&self) -> ((u16, u16), (u16, u16)) {
        let key = |(column, row): (u16, u16)| (row, column);
        if key(self.anchor) <= key(self.head) {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    /// The selected columns of `row`, end inclusive, or `None` off the range.
    fn span(&self, row: u16, width: u16) -> Option<(u16, u16)> {
        let ((start_column, start_row), (end_column, end_row)) = self.ends();
        if row < start_row || row > end_row || width == 0 {
            return None;
        }
        let from = if row == start_row { start_column } else { 0 };
        let to = if row == end_row {
            end_column
        } else {
            width - 1
        };
        Some((from.min(width - 1), to.min(width - 1)))
    }

    /// Reverse the selected cells of a drawn frame.
    pub fn paint(&self, buffer: &mut Buffer) {
        let area = buffer.area;
        for row in area.top()..area.bottom() {
            let Some((from, to)) = self.span(row - area.y, area.width) else {
                continue;
            };
            for column in from..=to {
                let cell = &mut buffer[(area.x + column, row)];
                cell.set_style(cell.style().add_modifier(Modifier::REVERSED));
            }
        }
    }

    /// The selected text of a drawn frame: rows joined by newlines, trailing
    /// blanks trimmed, link marks removed.
    pub fn text(&self, buffer: &Buffer) -> String {
        let area = buffer.area;
        (area.top()..area.bottom())
            .filter_map(|row| {
                let (from, to) = self.span(row - area.y, area.width)?;
                let line: String = (from..=to)
                    .map(|column| link::split(buffer[(area.x + column, row)].symbol()).0)
                    .collect();
                Some(line.trim_end().to_string())
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
