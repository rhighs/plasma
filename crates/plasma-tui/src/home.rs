//! The home drawn above the composer while no session is open: a header, the
//! Now panel beside Recent, and one line of key hints.
//!
//! Two columns from [`TWO_COLUMNS`] cells, one stack below it, by priority:
//! Now, then Recent. A short view trims panel rows first, lowest priority
//! first, and says `+N more`; the header and the hint stay.

use crate::layout::{clip_line, grapheme_width, measure, measured};
use crate::overlays::sessions::short_dir;
use crate::overlays::{key_hints, state_label};
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::home::{Home, Item, Kind, Panel, PanelId, Selected};
use plasma_tui_core::{AppState, chord_label};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

/// Width from which the panels sit in two columns.
pub const TWO_COLUMNS: u16 = 100;
const MARGIN: u16 = 1;
const GAP: u16 = 4;
const MARKER: usize = 2;
const LABEL_MAX: usize = 12;
/// Name cells below which the `when` column goes, then the state.
const NAME_MIN: usize = 14;

struct Block<'a> {
    id: PanelId,
    title: &'static str,
    empty: &'static str,
    panel: &'a Panel,
}

/// True when the Plasma orb header should be shown (unless `/home` or an
/// overlay owns the screen). The header stays at the top of the session once
/// messages arrive rather than disappearing on the first prompt.
pub fn welcome_visible(state: &AppState) -> bool {
    !state.home_visible() && state.overlays.is_empty()
}

/// Grounded empty-transcript welcome intro with a morphing plasma orb beside
/// the wordmark, active model, directory/branch, and prompt shortcuts.
pub fn welcome_lines(
    state: &AppState,
    version: &str,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    welcome_lines_in(state, version, now, width, u16::MAX, theme)
}

/// Welcome intro adapted to both `width` and `max_height` so short mobile
/// viewports step down to the compact orb or inline header instead of slicing
/// the sphere in half.
pub fn welcome_lines_in(
    state: &AppState,
    version: &str,
    now: f64,
    width: u16,
    max_height: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    if width < 10 || max_height == 0 {
        return Vec::new();
    }
    let inner = width.saturating_sub(2 * MARGIN).max(1);
    let indent = |line: Line<'static>| {
        let mut spans = vec![Span::raw(" ".repeat(usize::from(MARGIN)))];
        spans.extend(line.spans);
        clip_line(Line::from(spans), width, theme)
    };

    let mut title_spans = crate::orb::wordmark(now, theme);
    title_spans.push(Span::styled(
        format!(" {}", clean_line(version)),
        theme.style(TextRole::Faint),
    ));

    let footer = state.footer();
    let meta_line = |room: u16| {
        let room = usize::from(room);
        let mut meta = Vec::new();
        let mut used = 0usize;
        let model_part = if let Some(model) = &footer.model {
            let model = model.split_once('/').map_or(model.as_str(), |(_, m)| m);
            Some((clean_line(model), TextRole::Dim))
        } else if footer.no_model {
            Some(("no model selected".to_string(), TextRole::Warning))
        } else {
            None
        };
        if let Some((model_text, model_role)) = model_part {
            used = measure(&model_text);
            meta.push(Span::styled(model_text, theme.style(model_role)));
        }
        if let Some(dir) = state.location.directory() {
            let sep_w = if meta.is_empty() { 0 } else { 2 };
            if let Some(avail) = room.checked_sub(used + sep_w) {
                let clean_dir = clean_line(dir);
                let full = short_dir(&clean_dir, usize::MAX, theme.overflow());
                let cap = (room / 2).max(14).min(avail);
                let dir = if measure(&full) <= avail {
                    Some(full)
                } else if avail >= 10 {
                    Some(short_dir(&clean_dir, cap, theme.overflow()))
                } else {
                    None
                };
                if let Some(dir) = dir
                    && measure(&dir) <= avail
                {
                    if sep_w > 0 {
                        meta.push(Span::raw("  "));
                    }
                    used += sep_w + measure(&dir);
                    meta.push(Span::styled(dir, theme.style(TextRole::Faint)));
                }
            }
        }
        if let Some(branch) = state.location.branch.as_deref() {
            let branch = clean_line(branch);
            let sep_w = if meta.is_empty() { 0 } else { 2 };
            if !branch.is_empty() && used + sep_w + measure(&branch) <= room {
                if sep_w > 0 {
                    meta.push(Span::raw("  "));
                }
                meta.push(Span::styled(branch, theme.style(TextRole::Info)));
            }
        }
        Line::from(meta)
    };

    let fit_shortcuts = |items: Vec<String>, room: u16| {
        let mut shortcuts = items;
        while shortcuts.len() > 1 && measure(&shortcuts.join("   ")) > usize::from(room) {
            shortcuts.pop();
        }
        Line::from(Span::styled(
            shortcuts.join("   "),
            theme.style(TextRole::Faint),
        ))
    };

    let primary_shortcuts = vec![
        "/ commands".to_owned(),
        "@ files".to_owned(),
        "! shell".to_owned(),
    ];
    let mut secondary_shortcuts = Vec::new();
    if let Some(chord) = chord_label(state, "session.list", "ctrl+s") {
        secondary_shortcuts.push(format!("{chord} sessions"));
    }
    if let Some(chord) = chord_label(state, "command.palette.show", "ctrl+p") {
        secondary_shortcuts.push(format!("{chord} palette"));
    }
    if let Some(chord) = chord_label(state, "help.show", "ctrl+g") {
        secondary_shortcuts.push(format!("{chord} help"));
    }

    // Wide terminal: full 14x7 morphing plasma orb beside structured intro copy.
    if inner >= 50 && usize::from(max_height) >= crate::orb::ORB_HEIGHT {
        let orb = crate::orb::orb_lines(now, theme);
        let gap = 3usize;
        let info_room = inner.saturating_sub((crate::orb::ORB_WIDTH + gap) as u16);
        let right: [Option<Line<'static>>; crate::orb::ORB_HEIGHT] = [
            None,
            Some(Line::from(title_spans)),
            Some(meta_line(info_room)),
            None,
            Some(fit_shortcuts(primary_shortcuts, info_room)),
            (!secondary_shortcuts.is_empty())
                .then(|| fit_shortcuts(secondary_shortcuts, info_room)),
            None,
        ];
        return orb
            .into_iter()
            .zip(right)
            .map(|(art, info)| {
                let mut spans = art.spans;
                if let Some(info) = info {
                    spans.push(Span::raw(" ".repeat(gap)));
                    spans.extend(info.spans);
                }
                indent(Line::from(spans))
            })
            .collect();
    }

    // Medium terminal: compact 8x4 morphing plasma orb beside intro copy.
    if inner >= 32 && max_height >= 4 {
        let orb = crate::orb::mini_orb_lines(now, theme);
        let gap = 2usize;
        let info_room = inner.saturating_sub((8 + gap) as u16);
        let right = [
            Some(Line::from(title_spans)),
            Some(meta_line(info_room)),
            Some(fit_shortcuts(primary_shortcuts, info_room)),
            (!secondary_shortcuts.is_empty())
                .then(|| fit_shortcuts(secondary_shortcuts, info_room)),
        ];
        return orb
            .into_iter()
            .zip(right)
            .map(|(art, info)| {
                let mut spans = art.spans;
                if let Some(info) = info {
                    spans.push(Span::raw(" ".repeat(gap)));
                    spans.extend(info.spans);
                }
                indent(Line::from(spans))
            })
            .collect();
    }

    // Ultra-narrow or short terminal: animated inline plasma glyph + compact lines.
    let mut head = vec![crate::orb::inline_mark(now, theme), Span::raw(" ")];
    head.extend(title_spans);
    let mut rows = vec![
        indent(Line::from(head)),
        indent(meta_line(inner)),
        indent(fit_shortcuts(primary_shortcuts, inner)),
    ];
    rows.truncate(usize::from(max_height));
    rows
}

/// The home in `height` rows: never more, so the composer keeps its place.
pub fn lines(
    state: &AppState,
    version: &str,
    width: u16,
    height: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    if width == 0 || height == 0 || !state.home_visible() {
        return Vec::new();
    }
    let all = plasma_tui_core::home::home(state);
    let sel = state.home_selected();
    let navigates = !all.selectable().is_empty();
    let gap = u16::from(height >= 8);
    let budget = usize::from(height.saturating_sub(2 + gap));
    let inner = width.saturating_sub(2 * MARGIN).max(1);
    let two = width >= TWO_COLUMNS;
    let col = if two { (inner - GAP) / 2 } else { inner };

    let mut body = if two {
        let left = stack(&[now_block(&all)], budget, col, sel, &all, theme);
        let right = stack(&[recent_block(&all)], budget, col, sel, &all, theme);
        side_by_side(left, right, col, theme)
    } else {
        stack(
            &[now_block(&all), recent_block(&all)],
            budget,
            col,
            sel,
            &all,
            theme,
        )
    };
    body.truncate(budget);

    let indent = |line: Line<'static>| {
        let mut spans = vec![Span::raw(" ".repeat(usize::from(MARGIN)))];
        spans.extend(line.spans);
        clip_line(Line::from(spans), width, theme)
    };
    let mut out = vec![indent(header(state, version, inner, theme))];
    if gap > 0 {
        out.push(Line::default());
    }
    out.extend(body.into_iter().map(indent));
    let hint = indent(hint(state, sel.is_some(), navigates, inner, theme));
    let room = usize::from(height).saturating_sub(1);
    out.truncate(room);
    while out.len() < room {
        out.push(Line::default());
    }
    out.push(hint);
    out
}

fn now_block(all: &Home) -> Block<'_> {
    Block {
        id: PanelId::Now,
        title: "now",
        empty: "nothing running",
        panel: &all.now,
    }
}

fn recent_block(all: &Home) -> Block<'_> {
    Block {
        id: PanelId::Recent,
        title: "recent",
        empty: "no sessions yet",
        panel: &all.recent,
    }
}

fn header(state: &AppState, version: &str, inner: u16, theme: Theme) -> Line<'static> {
    let footer = state.footer();
    let span = |text: String, role: TextRole| vec![Span::styled(text, theme.style(role))];
    let mut parts: Vec<(Vec<Span<'static>>, u8)> = vec![(
        vec![
            Span::styled(
                "plasma",
                theme.style(TextRole::Primary).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(" {}", clean_line(version)),
                theme.style(TextRole::Faint),
            ),
        ],
        0,
    )];
    if let Some(model) = &footer.model {
        let model = model.split_once('/').map_or(model.as_str(), |(_, m)| m);
        parts.push((span(clean_line(model), TextRole::Dim), 0));
    }
    if let Some(dir) = state.location.directory() {
        let dir = short_dir(
            &clean_line(dir),
            usize::from(inner / 3).max(16),
            theme.overflow(),
        );
        parts.push((span(dir, TextRole::Faint), 3));
    }
    let sep = "   ";
    let join = |parts: &[(Vec<Span<'static>>, u8)]| {
        let mut spans = Vec::new();
        for (i, (part, _)) in parts.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled(sep, theme.style(TextRole::Faint)));
            }
            spans.extend(part.iter().cloned());
        }
        Line::from(spans)
    };
    while measured(&join(&parts)) > usize::from(inner)
        && let Some((i, _)) = parts
            .iter()
            .enumerate()
            .filter(|(_, (_, rank))| *rank > 0)
            .max_by_key(|(_, (_, rank))| *rank)
    {
        parts.remove(i);
    }
    clip_line(join(&parts), inner, theme)
}

fn hint(
    state: &AppState,
    selected: bool,
    navigates: bool,
    inner: u16,
    theme: Theme,
) -> Line<'static> {
    let mut parts: Vec<String> = Vec::new();
    if selected {
        parts.push("enter open".to_string());
        parts.push(format!("tab or {}{} move", theme.up(), theme.down()));
        parts.push("esc back".to_string());
    } else {
        parts.push("enter new".to_string());
        if navigates {
            parts.push(format!("tab or {}{} select", theme.up(), theme.down()));
        }
        for (id, default, what) in [
            ("session.list", "ctrl+s", "sessions"),
            ("help.show", "ctrl+g", "help"),
        ] {
            if let Some(chord) = chord_label(state, id, default) {
                parts.push(format!("{chord} {what}"));
            }
        }
    }
    while parts.len() > 1 && measure(&key_hints(&parts, theme)) > usize::from(inner) {
        parts.pop();
    }
    Line::from(Span::styled(
        key_hints(&parts, theme),
        theme.style(TextRole::Faint),
    ))
}

fn body_rows(panel: &Panel, shown: usize) -> usize {
    if panel.rows.is_empty() {
        return 1;
    }
    shown + usize::from(panel.total > shown)
}

fn stack_height(blocks: &[Block<'_>], shown: &[usize]) -> usize {
    let rows: usize = blocks
        .iter()
        .zip(shown)
        .map(|(b, n)| 1 + body_rows(b.panel, *n))
        .sum();
    rows + blocks.len().saturating_sub(1)
}

/// Draw panels one above the other in `budget` rows, trimming the lowest
/// priority first.
fn stack(
    blocks: &[Block<'_>],
    budget: usize,
    col: u16,
    sel: Option<&Selected>,
    all: &Home,
    theme: Theme,
) -> Vec<Line<'static>> {
    let mut shown: Vec<usize> = blocks.iter().map(|b| b.panel.rows.len()).collect();
    let mut keep = blocks.len();
    while stack_height(&blocks[..keep], &shown[..keep]) > budget {
        if let Some(i) = (0..keep).rev().find(|i| shown[*i] > 1) {
            shown[i] -= 1;
        } else if keep > 1 {
            keep -= 1;
        } else {
            break;
        }
    }
    let mut out = Vec::new();
    for (i, block) in blocks[..keep].iter().enumerate() {
        if i > 0 {
            out.push(Line::default());
        }
        out.extend(render(block, shown[i], col, sel, all, theme));
    }
    out
}

fn render(
    block: &Block<'_>,
    shown: usize,
    col: u16,
    sel: Option<&Selected>,
    all: &Home,
    theme: Theme,
) -> Vec<Line<'static>> {
    let panel = block.panel;
    let mut title = vec![
        Span::raw(" ".repeat(MARKER)),
        Span::styled(block.title, theme.style(TextRole::Dim)),
    ];
    if panel.total > 0 && block.id == PanelId::Now {
        title.push(Span::styled(
            format!("  {}", panel.total),
            theme.style(TextRole::Faint),
        ));
    }
    let mut out = vec![Line::from(title)];
    if panel.rows.is_empty() {
        out.push(Line::from(vec![
            Span::raw(" ".repeat(MARKER)),
            Span::styled(block.empty, theme.style(TextRole::Faint)),
        ]));
        return out;
    }
    let at = panel
        .rows
        .iter()
        .position(|item| all.is_selected(block.id, item, sel));
    let start = at.map_or(0, |i| (i + 1).saturating_sub(shown));
    let rows = &panel.rows[start..(start + shown).min(panel.rows.len())];
    let sep = "  ";
    let tag = |item: &Item| match item.kind {
        Kind::Task if block.id == PanelId::Now => "task ",
        _ => "",
    };
    let whens: Vec<String> = rows.iter().map(|i| clean_line(&i.when.join(sep))).collect();
    let has_when = whens.iter().any(|w| !w.is_empty());
    let label_w = LABEL_MAX;
    let when_w = if has_when { 14 } else { 0 };
    let room = usize::from(col).saturating_sub(MARKER);
    let sep_w = measure(sep);
    let mut with_when = has_when;
    let mut with_label = true;
    let name_room = |with_label: bool, with_when: bool| {
        room.saturating_sub(
            usize::from(with_label) * (sep_w + label_w) + usize::from(with_when) * (sep_w + when_w),
        )
    };
    if name_room(true, with_when) < NAME_MIN {
        with_when = false;
    }
    if name_room(true, false) < NAME_MIN {
        with_label = false;
    }
    let name_w = name_room(with_label, with_when);
    for (item, when) in rows.iter().zip(&whens) {
        let picked = all.is_selected(block.id, item, sel);
        let marker = if picked {
            format!("{} ", theme.arrow())
        } else {
            " ".repeat(MARKER)
        };
        let name_role = if picked {
            TextRole::Selected
        } else {
            TextRole::Primary
        };
        let tag = tag(item);
        let name = fit(
            &clean_line(&item.name),
            name_w.saturating_sub(tag.len()),
            theme,
        );
        let mut spans = vec![
            Span::styled(
                marker,
                theme.style(if picked {
                    TextRole::Selected
                } else {
                    TextRole::Primary
                }),
            ),
            Span::styled(tag, theme.style(TextRole::Faint)),
            Span::styled(
                pad(&name, name_w.saturating_sub(tag.len())),
                theme.style(name_role).add_modifier(if picked {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
            ),
        ];
        if with_label {
            let (_, role) = state_label(item.state);
            let role = if item.warn {
                TextRole::FeedbackWarning
            } else {
                role
            };
            spans.push(Span::styled(sep, theme.style(TextRole::Faint)));
            spans.push(Span::styled(
                pad(&fit(&clean_line(&item.label), label_w, theme), label_w),
                theme.style(role),
            ));
        }
        if with_when && !when.is_empty() {
            spans.push(Span::styled(sep, theme.style(TextRole::Faint)));
            spans.push(Span::styled(
                fit(when, when_w, theme),
                theme.style(TextRole::Faint),
            ));
        }
        out.push(clip_line(Line::from(spans), col, theme));
    }
    if panel.total > shown {
        out.push(Line::from(vec![
            Span::raw(" ".repeat(MARKER)),
            Span::styled(
                format!("+{} more", panel.total - shown),
                theme.style(TextRole::Faint),
            ),
        ]));
    }
    out
}

fn side_by_side(
    left: Vec<Line<'static>>,
    right: Vec<Line<'static>>,
    col: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let rows = left.len().max(right.len());
    (0..rows)
        .map(|i| {
            let mut spans = left.get(i).cloned().unwrap_or_default().spans;
            let used: usize = spans.iter().map(|s| measure(&s.content)).sum();
            let pad = usize::from(col).saturating_sub(used) + usize::from(GAP);
            if let Some(line) = right.get(i)
                && !line.spans.is_empty()
            {
                spans.push(Span::styled(
                    " ".repeat(pad),
                    theme.style(TextRole::Primary),
                ));
                spans.extend(line.spans.iter().cloned());
            }
            Line::from(spans)
        })
        .collect()
}

/// `text` cut to `width` cells with the theme's overflow mark.
fn fit(text: &str, width: usize, theme: Theme) -> String {
    if measure(text) <= width {
        return text.to_string();
    }
    let mark = theme.overflow();
    let keep = width.saturating_sub(grapheme_width(mark));
    let mut out = String::new();
    let mut used = 0;
    for g in text.graphemes(true) {
        let w = grapheme_width(g);
        if used + w > keep {
            break;
        }
        out.push_str(g);
        used += w;
    }
    if width > 0 {
        out.push_str(mark);
    }
    out
}

fn clean_line(input: &str) -> String {
    one_line(input).replace('\t', " ")
}

fn pad(text: &str, width: usize) -> String {
    let used = measure(text);
    format!("{text}{}", " ".repeat(width.saturating_sub(used)))
}
