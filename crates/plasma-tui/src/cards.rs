use crate::layout::{clip_line, measure, wrap_spans};
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use serde::Deserialize;

const LINE_BYTES: usize = 16 * 1024;
const BLOCK_BYTES: usize = 64 * 1024;
const CARDS: usize = 16;
const RENDER_ROWS: usize = 240;

#[derive(Deserialize)]
#[serde(untagged)]
enum Cell {
    Text(String),
    Number(serde_json::Number),
    Bool(bool),
    Empty,
}

impl Cell {
    fn text(&self) -> String {
        match self {
            Self::Text(text) => one_line(text).replace('\t', " "),
            Self::Number(number) => number.to_string(),
            Self::Bool(value) => value.to_string(),
            Self::Empty => String::new(),
        }
    }

    fn valid(&self) -> bool {
        !matches!(self, Self::Text(text) if !fits(text, 200))
    }
}

#[derive(Deserialize)]
struct Fact {
    key: String,
    value: Cell,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
enum Card {
    KeyValue {
        title: Option<String>,
        items: Vec<Fact>,
    },
    Table {
        caption: Option<String>,
        columns: Vec<String>,
        rows: Vec<Vec<Cell>>,
    },
}

fn fits(text: &str, chars: usize) -> bool {
    text.encode_utf16().take(chars + 1).count() <= chars
}

impl Card {
    fn valid(&self) -> bool {
        match self {
            Self::KeyValue { title, items } => {
                title.as_ref().is_none_or(|s| fits(s, 120))
                    && (1..=16).contains(&items.len())
                    && items
                        .iter()
                        .all(|item| fits(&item.key, 60) && item.value.valid())
            }
            Self::Table {
                caption,
                columns,
                rows,
            } => {
                caption.as_ref().is_none_or(|s| fits(s, 120))
                    && (1..=8).contains(&columns.len())
                    && columns.iter().all(|s| fits(s, 40))
                    && rows.len() <= 40
                    && rows
                        .iter()
                        .all(|row| row.len() <= columns.len() && row.iter().all(Cell::valid))
            }
        }
    }
}

pub(crate) fn fence(source: &str, width: u16, theme: Theme) -> Option<Vec<Line<'static>>> {
    if source.len() > BLOCK_BYTES || width < 8 {
        return None;
    }
    let mut lines = Vec::new();
    for (index, line) in source
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        if index >= CARDS || line.len() > LINE_BYTES {
            return None;
        }
        let card = serde_json::from_str::<Card>(line)
            .ok()
            .filter(Card::valid)?;
        if index > 0 {
            lines.push(Line::default());
        }
        let room = RENDER_ROWS.saturating_sub(lines.len());
        let mut panel = Panel::new(width, theme);
        match card {
            Card::KeyValue { title, items } => {
                at_most(&mut panel, items, title.as_deref().unwrap_or("Facts"), room)?;
            }
            Card::Table {
                caption,
                columns,
                rows,
            } => {
                panel.heading(caption.as_deref().unwrap_or("Table"));
                let columns: Vec<_> = columns
                    .iter()
                    .map(|s| one_line(s).replace('\t', " "))
                    .collect();
                let mut widths: Vec<_> = columns.iter().map(|s| measure(s)).collect();
                for row in &rows {
                    for (width, cell) in widths.iter_mut().zip(row) {
                        *width = (*width).max(measure(&cell.text()));
                    }
                }
                if widths.iter().sum::<usize>() + 2 * (widths.len() - 1) <= usize::from(panel.width)
                {
                    panel.row(columns, &widths, true);
                    for row in rows {
                        panel.row(row.iter().map(Cell::text), &widths, false);
                    }
                } else {
                    if rows.is_empty() {
                        panel.heading(&columns.join(", "));
                    }
                    let total = rows.len();
                    let mut notice = Panel::new(width, theme);
                    notice.heading(&format!("{total} rows omitted"));
                    for (index, row) in rows.iter().enumerate() {
                        let start = panel.lines.len();
                        panel.heading(&format!("Row {}", index + 1));
                        for (column, key) in columns.iter().enumerate() {
                            panel.fact(key, row.get(column).unwrap_or(&Cell::Empty));
                        }
                        let reserve = if index + 1 < total {
                            notice.lines.len()
                        } else {
                            0
                        };
                        if panel.lines.len() + reserve > room {
                            panel.lines.truncate(start);
                            panel.heading(&format!("{} rows omitted", total - index));
                            break;
                        }
                    }
                }
            }
        }
        lines.extend(panel.lines);
        if lines.len() > RENDER_ROWS {
            return None;
        }
    }
    (!lines.is_empty()).then_some(lines)
}

fn at_most(panel: &mut Panel, facts: Vec<Fact>, title: &str, room: usize) -> Option<()> {
    panel.heading(title);
    for fact in facts {
        panel.fact(&fact.key, &fact.value);
        if panel.lines.len() > room {
            return None;
        }
    }
    Some(())
}

struct Panel {
    theme: Theme,
    width: u16,
    lines: Vec<Line<'static>>,
}

impl Panel {
    fn new(width: u16, theme: Theme) -> Self {
        Self {
            theme,
            width: width.saturating_sub(2),
            lines: Vec::new(),
        }
    }

    fn push(&mut self, spans: Vec<Span<'static>>) {
        for line in wrap_spans(&spans, self.width) {
            let mut spans = vec![Span::styled(
                format!("{} ", self.theme.vertical()),
                self.theme.style(TextRole::Faint),
            )];
            spans.extend(line.spans);
            self.lines
                .push(clip_line(Line::from(spans), self.width + 2, self.theme));
        }
    }

    fn heading(&mut self, text: &str) {
        let style = self
            .theme
            .style(TextRole::Primary)
            .add_modifier(Modifier::BOLD);
        self.push(vec![Span::styled(one_line(text).replace('\t', " "), style)]);
    }

    fn fact(&mut self, key: &str, value: &Cell) {
        self.push(vec![
            Span::styled(
                format!("{}: ", one_line(key).replace('\t', " ")),
                self.theme.style(TextRole::Dim),
            ),
            Span::styled(value.text(), self.theme.style(TextRole::Primary)),
        ]);
    }

    fn row(&mut self, cells: impl IntoIterator<Item = String>, widths: &[usize], header: bool) {
        let style = self.theme.style(TextRole::Primary);
        let style = if header {
            style.add_modifier(Modifier::BOLD)
        } else {
            style
        };
        let mut spans = Vec::new();
        for (index, (text, width)) in cells.into_iter().zip(widths).enumerate() {
            let pad = width.saturating_sub(measure(&text));
            spans.push(Span::styled(text, style));
            if index + 1 < widths.len() {
                spans.push(Span::raw(" ".repeat(pad + 2)));
            }
        }
        self.push(spans);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TicketResult {
    key: String,
    ticket: Ticket,
    open_blockers: Option<u64>,
    work: Option<Work>,
}

#[derive(Deserialize)]
struct Ticket {
    title: String,
    status: String,
}

#[derive(Deserialize)]
struct Work {
    resume: Option<String>,
}

pub(crate) fn ticket(
    metadata: Option<&serde_json::Value>,
    output: Option<&str>,
    width: u16,
    theme: Theme,
) -> Option<Vec<Line<'static>>> {
    if width < 12 {
        return None;
    }
    let result: TicketResult = if let Some(metadata) = metadata {
        TicketResult::deserialize(metadata).ok()?
    } else {
        let output = output.filter(|text| text.len() <= BLOCK_BYTES)?;
        serde_json::from_str(output).ok()?
    };
    let (team, number) = result.key.rsplit_once('-')?;
    if team.is_empty()
        || !team
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        || number.is_empty()
        || !number.bytes().all(|c| c.is_ascii_digit())
        || !fits(&result.key, 32)
        || !fits(&result.ticket.title, 160)
        || result.ticket.title.trim().is_empty()
        || result.ticket.status.is_empty()
        || !fits(&result.ticket.status, 32)
    {
        return None;
    }
    let mut panel = Panel::new(width, theme);
    panel.heading(&format!("Endurance {}", result.key));
    panel.heading(&result.ticket.title);
    panel.fact("Status", &Cell::Text(result.ticket.status));
    if let Some(blockers) = result.open_blockers {
        panel.fact("Open blockers", &Cell::Number(blockers.into()));
    }
    if let Some(resume) = result
        .work
        .and_then(|work| work.resume)
        .filter(|s| fits(s, 200) && !s.trim().is_empty())
    {
        panel.fact("Next step", &Cell::Text(resume));
    }
    Some(panel.lines)
}
