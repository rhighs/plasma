//! Hyperlinks carried through the cell buffer as invisible tag characters.
//!
//! A linked grapheme gets `MARK` and its URL as Unicode tag characters
//! (U+E0020–U+E007E map to printable ASCII). They are zero-width extenders, so
//! wrapping, measuring and the buffer diff see only the visible grapheme; the
//! frame backend strips them and writes an OSC 8 hyperlink around the cell.
//! `sanitise` removes every tag character from untrusted text, so only the
//! renderer can create a link.

use unicode_segmentation::UnicodeSegmentation;

const MARK: char = '\u{e007f}';
const TAG: u32 = 0xe0000;

/// Whether a URL may become a terminal hyperlink: http(s), printable ASCII,
/// short enough to carry per cell.
pub fn clickable(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 2048
        && url.bytes().all(|byte| byte.is_ascii_graphic())
}

/// Attach `url` to every visible grapheme of `text`. Whitespace stays plain so
/// a long link text still wraps at its spaces.
pub fn mark(text: &str, url: &str) -> String {
    let tag: String = std::iter::once(MARK)
        .chain(
            url.chars()
                .filter_map(|ch| char::from_u32(TAG + u32::from(ch))),
        )
        .collect();
    text.graphemes(true)
        .map(|grapheme| {
            if grapheme.chars().all(char::is_whitespace) {
                return grapheme.to_string();
            }
            format!("{grapheme}{tag}")
        })
        .collect()
}

pub fn marked(text: &str) -> bool {
    text.contains(MARK)
}

/// Split a cell symbol into its visible text and the URL it links to.
pub fn split(symbol: &str) -> (&str, Option<String>) {
    let Some(at) = symbol.find(MARK) else {
        return (symbol, None);
    };
    let url: String = symbol[at + MARK.len_utf8()..]
        .chars()
        .filter_map(|ch| char::from_u32(u32::from(ch).wrapping_sub(TAG)))
        .filter(char::is_ascii_graphic)
        .collect();
    let url = clickable(&url).then_some(url);
    (&symbol[..at], url)
}

/// The host a link points at, shown beside clickable text so a link never
/// hides where it goes.
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}
