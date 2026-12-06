use super::{marker, state_label};
use crate::layout::{clip_line, grapheme_width, measure, measured};
use crate::sanitise::one_line;
use crate::theme::{TextRole, Theme};
use plasma_tui_core::RowState;
use plasma_tui_core::overlay::{Row, format_age};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use unicode_segmentation::UnicodeSegmentation;

pub fn lines(
    rows: &[Row],
    selected: usize,
    now: f64,
    width: u16,
    theme: Theme,
) -> Vec<Line<'static>> {
    let directory_width = if width >= 68 { (width / 3).min(32) } else { 0 };
    let usage_width = if width >= 92 {
        19
    } else if width >= 51 {
        10
    } else {
        0
    };
    let status_width = 10;
    let title_width = width.saturating_sub(directory_width + usage_width + status_width + 6);
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let selected = i == selected;
            let (label, status_role) = state_label(row.state);
            let role = if row.state == RowState::Running && row.subagent {
                TextRole::ResumedRunning
            } else {
                status_role
            };
            let mut line = Line::from(Span::styled(
                marker(selected, theme),
                theme.style(TextRole::Primary),
            ));
            let depth = row.branches.len();
            let max_depth = usize::from(title_width.saturating_sub(6) / 3);
            let mut tree: String = row
                .branches
                .iter()
                .enumerate()
                .skip(depth.saturating_sub(max_depth))
                .map(|(i, &more)| theme.tree_branch(more, i + 1 == depth))
                .collect();
            if row.resumed {
                tree.push_str("resumed ");
            } else if row.subagent && depth == 0 {
                tree.push_str("agent ");
            }
            let title_role = if selected {
                TextRole::Primary
            } else if row.missing {
                TextRole::Faint
            } else {
                TextRole::Dim
            };
            let title = Span::styled(
                one_line(&row.title),
                theme.style(title_role).add_modifier(if selected {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
            );
            if title_width < 12 {
                let status_w = measure(label) + 1;
                let room = usize::from(width).saturating_sub(2 + status_w);
                if room >= 4 {
                    let fitted =
                        crate::layout::fit_end(&one_line(&row.title), room, theme.overflow());
                    line.spans.push(Span::styled(
                        fitted,
                        theme.style(title_role).add_modifier(if selected {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                    ));
                } else {
                    line.spans.push(title);
                }
                line.spans
                    .push(Span::styled(format!(" {label}"), theme.style(role)));
                return clip_line(line, width, theme);
            }
            let title = Line::from(vec![
                Span::styled(tree, theme.style(TextRole::Faint)),
                title,
            ]);
            column(&mut line, title, title_width, theme);
            let icon = if row.state == RowState::Running {
                theme.spinner(now)
            } else {
                theme.dotted()
            };
            column(
                &mut line,
                Line::styled(format!("{icon} {label}"), theme.style(role)),
                status_width,
                theme,
            );
            if directory_width > 0 {
                let dir = row.detail.as_deref().map(one_line).unwrap_or_default();
                column(
                    &mut line,
                    Line::styled(
                        short_dir(&dir, usize::from(directory_width), theme.overflow()),
                        theme.style(TextRole::Faint),
                    ),
                    directory_width,
                    theme,
                );
            }
            if usage_width > 0 {
                let age = row
                    .updated
                    .map(|updated| format_age(now, updated))
                    .unwrap_or_default();
                let usage = match row.cost {
                    Some(cost) if cost > 0.0 && usage_width > 10 => format!("${cost:.2}  {age}"),
                    _ => age,
                };
                line.spans
                    .push(Span::styled(usage, theme.style(TextRole::Faint)));
            }
            clip_line(line, width, theme)
        })
        .collect()
}

fn column(line: &mut Line<'static>, value: Line<'static>, width: u16, theme: Theme) {
    let value = clip_line(value, width, theme);
    let pad = usize::from(width).saturating_sub(measured(&value)) + 1;
    line.spans.extend(value.spans);
    line.spans.push(Span::raw(" ".repeat(pad)));
}

fn cached_home() -> Option<&'static str> {
    static HOME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        std::env::var("HOME")
            .ok()
            .filter(|home| !home.is_empty())
            .or_else(|| {
                std::env::var("USERPROFILE")
                    .ok()
                    .filter(|home| !home.is_empty() && cfg!(windows))
            })
    })
    .as_deref()
}

pub fn short_dir(dir: &str, max: usize, ellipsis: &str) -> String {
    let dir = match cached_home().and_then(|home| dir.strip_prefix(home)) {
        Some("") => "~".to_string(),
        Some(rest) if rest.starts_with(['/', '\\']) => format!("~{rest}"),
        _ => dir.to_string(),
    };
    if measure(&dir) <= max {
        return dir;
    }
    if max == 0 {
        return String::new();
    }
    let ell_w = measure(ellipsis);
    if max <= ell_w {
        return if ell_w <= max {
            ellipsis.to_string()
        } else {
            String::new()
        };
    }
    let budget = max - ell_w;
    let head_budget = budget.div_ceil(2);
    let tail_budget = budget - head_budget;
    let graphemes: Vec<&str> = dir.graphemes(true).collect();
    let mut head = String::new();
    let mut head_w = 0usize;
    let mut head_count = 0usize;
    for &g in &graphemes {
        let gw = grapheme_width(g);
        if head_w + gw > head_budget {
            break;
        }
        head.push_str(g);
        head_w += gw;
        head_count += 1;
    }
    let mut tail_w = 0usize;
    let mut tail_start = graphemes.len();
    for (idx, &g) in graphemes.iter().enumerate().skip(head_count).rev() {
        let gw = grapheme_width(g);
        if tail_w + gw > tail_budget {
            break;
        }
        tail_w += gw;
        tail_start = idx;
    }
    let tail: String = graphemes[tail_start..].concat();
    format!("{head}{ellipsis}{tail}")
}

#[cfg(test)]
mod tests {
    use super::short_dir;
    use crate::layout::measure;
    use unicode_segmentation::UnicodeSegmentation;

    #[test]
    fn short_dir_respects_display_width_for_cjk_and_small_bounds() {
        let cjk = "/tmp/日本語ディレクトリ名テストテスト";
        for max in [0usize, 1, 2, 3, 4, 6, 10, 16, 24] {
            let out = short_dir(cjk, max, "…");
            assert!(
                measure(&out) <= max,
                "max={max}: measure({out:?})={} > {max}",
                measure(&out)
            );
        }
        assert_eq!(short_dir("/tmp/abc", 0, "…"), "");
        assert_eq!(short_dir("/tmp/abc", 1, "…"), "…");
        assert_eq!(short_dir("/tmp/abc", 2, "..."), "");
        assert_eq!(short_dir(cjk, 10, "…"), "/tmp/…スト");
    }

    #[test]
    fn short_dir_preserves_zwj_emoji_and_combining_diacritics() {
        let emoji_dir = "/tmp/👨‍👩‍👧‍👦👨‍👩‍👧‍👦👨‍👩‍👧‍👦";
        for max in 0usize..=12 {
            let out = short_dir(emoji_dir, max, "…");
            assert!(
                measure(&out) <= max,
                "max={max}: measure({out:?})={} > {max}",
                measure(&out)
            );
            for g in out.graphemes(true) {
                if g.contains('\u{200d}') {
                    assert_eq!(g, "👨‍👩‍👧‍👦", "max={max}: orphaned ZWJ cluster {g:?} in {out:?}");
                }
            }
        }
        assert_eq!(short_dir(emoji_dir, 6, "…"), "/tm…👨‍👩‍👧‍👦");

        let combining = "/tmp/e\u{0301}e\u{0301}e\u{0301}e\u{0301}";
        for max in 0usize..=10 {
            let out = short_dir(combining, max, "…");
            assert!(measure(&out) <= max, "max={max}: {out:?}");
            for g in out.graphemes(true) {
                assert!(
                    !g.starts_with('\u{0301}'),
                    "max={max}: split combining mark {g:?} in {out:?}"
                );
            }
        }
    }
}
