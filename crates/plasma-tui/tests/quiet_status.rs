use plasma_tui::layout::{self, SegmentKind, StatusInput};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui_core::ConnectionStatus;

fn input(quiet: Option<usize>) -> StatusInput<'static> {
    StatusInput {
        model: Some("anthropic/claude"),
        quiet,
        waiting: 1,
        subagents: 2,
        connection: Some(ConnectionStatus::Reconnecting),
        focused: true,
        ..StatusInput::default()
    }
}

#[test]
fn quiet_names_its_hidden_count_beside_waiting_and_the_connection() {
    let kinds: Vec<_> = layout::status_segments(&input(Some(3)))
        .iter()
        .map(|segment| (segment.kind, segment.text()))
        .collect();
    assert!(kinds.contains(&(SegmentKind::Quiet, "quiet (3 hidden)".to_string())));
    assert!(kinds.contains(&(SegmentKind::Waiting, "1 waiting".to_string())));
    assert!(kinds.contains(&(SegmentKind::Connection, "reconnecting".to_string())));
    let plain: Vec<_> = layout::status_segments(&input(Some(0)))
        .iter()
        .map(|segment| segment.text())
        .collect();
    assert!(plain.contains(&"quiet".to_string()));
    assert!(
        layout::status_segments(&input(None))
            .iter()
            .all(|segment| segment.kind != SegmentKind::Quiet)
    );
}

#[test]
fn quiet_survives_a_narrow_line_in_every_tier() {
    let narrow = StatusInput {
        quiet: Some(2),
        waiting: 1,
        focused: true,
        ..StatusInput::default()
    };
    for colors in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(colors, glyphs, false);
            for width in [30u16, 60, 100] {
                let line = layout::status_line(&narrow, width, theme).to_string();
                assert!(line.contains("quiet"), "{colors:?} {width}: {line}");
                assert!(line.contains("waiting"), "{colors:?} {width}: {line}");
            }
            let line = layout::status_line(&input(Some(2)), 100, theme).to_string();
            assert!(
                line.contains("quiet") && line.contains("reconnecting"),
                "{line}"
            );
        }
    }
}

#[test]
fn a_missing_server_is_named_instead_of_reconnecting_in_every_tier() {
    let gone = StatusInput {
        server_gone: true,
        ..input(None)
    };
    for colors in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let line =
                layout::status_line(&gone, 100, Theme::new(colors, glyphs, false)).to_string();
            assert!(line.contains("server not running"), "{line}");
            assert!(!line.contains("reconnecting"), "{line}");
        }
    }
}
