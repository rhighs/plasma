use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use unicode_segmentation::UnicodeSegmentation;

const MARK: char = '\u{e007f}';
const TAG: u32 = 0xe0000;

#[derive(Default)]
struct Urls {
    ids: HashMap<String, usize>,
    list: Vec<String>,
}

fn urls() -> std::sync::MutexGuard<'static, Urls> {
    static URLS: OnceLock<Mutex<Urls>> = OnceLock::new();
    URLS.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn intern(url: &str) -> usize {
    let mut urls = urls();
    if let Some(&id) = urls.ids.get(url) {
        return id;
    }
    let id = urls.list.len();
    urls.list.push(url.to_string());
    urls.ids.insert(url.to_string(), id);
    id
}

pub fn clickable(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 2048
        && url.bytes().all(|byte| byte.is_ascii_graphic())
}

pub fn mark(text: &str, url: &str) -> String {
    let tag: String = std::iter::once(MARK)
        .chain(
            format!("{:x}", intern(url))
                .chars()
                .filter_map(|ch| char::from_u32(TAG + u32::from(ch))),
        )
        .collect();
    text.graphemes(true)
        .map(|grapheme| {
            let visible = grapheme.split(MARK).next().unwrap_or(grapheme);
            if visible.chars().all(char::is_whitespace) {
                return visible.to_string();
            }
            format!("{visible}{tag}")
        })
        .collect()
}

pub fn marked(text: &str) -> bool {
    text.contains(MARK)
}

pub fn split(symbol: &str) -> (&str, Option<String>) {
    let Some(at) = symbol.find(MARK) else {
        return (symbol, None);
    };
    let id: String = symbol[at + MARK.len_utf8()..]
        .chars()
        .filter_map(|ch| char::from_u32(u32::from(ch).wrapping_sub(TAG)))
        .collect();
    let url = usize::from_str_radix(&id, 16)
        .ok()
        .and_then(|id| urls().list.get(id).cloned())
        .filter(|url| clickable(url));
    (&symbol[..at], url)
}

pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

#[cfg(test)]
mod tests {
    use super::{mark, split};
    use unicode_segmentation::UnicodeSegmentation;

    #[test]
    fn mark_grows_linearly_with_url_length_and_round_trips_per_grapheme() {
        let url = format!("https://example.com/{}", "a".repeat(2000));
        let out = mark(&url, &url);
        assert!(out.len() < 32 * url.len(), "{} bytes", out.len());
        let mut shown = String::new();
        for g in out.graphemes(true) {
            let (vis, got) = split(g);
            assert_eq!(got.as_deref(), Some(url.as_str()));
            shown.push_str(vis);
        }
        assert_eq!(shown, url);
    }

    #[test]
    fn nested_mark_replaces_inner_url_instead_of_concatenating() {
        let inner = mark("badge", "https://img.example/a.png");
        let outer = mark(&inner, "https://doc.example/b");
        for g in unicode_segmentation::UnicodeSegmentation::graphemes(outer.as_str(), true) {
            let (vis, url) = split(g);
            assert_eq!(vis.len(), 1);
            assert_eq!(url.as_deref(), Some("https://doc.example/b"));
        }
    }
}
