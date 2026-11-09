//! Task completion lines: one row, result behind a click, every tier.

use plasma_protocol::TaskStatus;
use plasma_tui::theme::{ColorTier, GlyphTier, TextRole, Theme};
use plasma_tui::transcript::{Fold, Item, Renderer, sequence};
use plasma_tui_core::{Block, BlockId, BlockKind};
use std::sync::Arc;

const TIERS: [ColorTier; 4] = [
    ColorTier::TrueColor,
    ColorTier::Ansi256,
    ColorTier::Ansi16,
    ColorTier::Mono,
];

fn block(status: TaskStatus) -> Arc<Block> {
    Arc::new(Block {
        id: BlockId::new("msg_n", 0),
        kind: BlockKind::TaskNote {
            text: "task build finished".into(),
            status,
            body: "exit 0\nline one\nfull log: /x.log".into(),
        },
        complete: true,
        version: 1,
    })
}

fn rows(r: &mut Renderer, b: &Arc<Block>, width: u16) -> Vec<ratatui::text::Line<'static>> {
    let plan = r.plan(std::slice::from_ref(b), &[], false, 1000.0, width);
    plan.commit
        .into_iter()
        .chain(plan.tail)
        .flat_map(|x| x.lines)
        .collect()
}

fn text(line: &ratatui::text::Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

#[test]
fn a_note_is_one_row_until_its_fold_is_toggled_in_every_tier() {
    for tier in TIERS {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(tier, glyphs, true);
            let b = block(TaskStatus::Completed);
            let mut r = Renderer::new(theme);
            let lines = rows(&mut r, &b, 80);
            assert_eq!(lines.len(), 1, "{tier:?} {glyphs:?}");
            assert!(text(&lines[0]).contains("task build finished"));
            if glyphs == GlyphTier::Ascii {
                assert!(text(&lines[0]).is_ascii());
            }

            r.toggle(Fold::Item(b.id.clone()));
            let lines = rows(&mut r, &b, 80);
            let all: Vec<String> = lines.iter().map(text).collect();
            assert!(
                all.iter().any(|l| l.contains("full log: /x.log")),
                "{all:?}"
            );
            let items = sequence(std::slice::from_ref(&b), &[]);
            assert!(matches!(items[0], Item::Block(_)));
        }
    }
}

#[test]
fn the_glyph_carries_the_state_and_mono_has_no_colour() {
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true);
    let mut r = Renderer::new(theme);
    let done = rows(&mut r, &block(TaskStatus::Completed), 80);
    let mut r = Renderer::new(theme);
    let failed = rows(&mut r, &block(TaskStatus::Failed), 80);
    let mark = |l: &ratatui::text::Line<'static>| {
        l.spans
            .iter()
            .find(|s| s.content.contains(theme.check()) || s.content.contains(theme.cross()))
            .map(|s| s.style)
    };
    assert_eq!(mark(&done[0]), Some(theme.style(TextRole::Done)));
    assert_eq!(mark(&failed[0]), Some(theme.style(TextRole::Failed)));

    let mono = Theme::new(ColorTier::Mono, GlyphTier::Blocks, true);
    let mut r = Renderer::new(mono);
    for line in rows(&mut r, &block(TaskStatus::Failed), 80) {
        for span in &line.spans {
            assert_eq!(span.style.fg, None);
        }
    }
}
