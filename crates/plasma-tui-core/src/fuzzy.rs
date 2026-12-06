const EXACT: f64 = -1_000.0;
const SWAP_PENALTY: f64 = 5.0;
const LENGTH_WEIGHT: f64 = 0.3;
const NOTE_TIER: u8 = 3;

pub fn score(query: &str, text: &str) -> Option<f64> {
    let query: Vec<char> = query.to_lowercase().chars().collect();
    let text: Vec<char> = text.to_lowercase().chars().collect();
    if let Some(direct) = align(&query, &text) {
        return Some(direct);
    }
    let swapped = swap(&query)?;
    align(&swapped, &text).map(|score| score + SWAP_PENALTY)
}

pub fn rank(query: &str, text: &str) -> Option<f64> {
    query
        .split(|value: char| value.is_whitespace() || value == '/')
        .filter(|token| !token.is_empty())
        .try_fold(0.0, |total, token| {
            score(token, text).map(|score| total + score)
        })
}

pub fn candidates_query(query: &str) -> String {
    query
        .split(|value: char| value.is_whitespace() || value == '/')
        .filter(|token| !token.is_empty())
        .flat_map(|token| {
            let lower: Vec<char> = token.to_lowercase().chars().collect();
            match swap(&lower) {
                Some(_) => {
                    let split = lower
                        .iter()
                        .zip(lower.iter().skip(1))
                        .position(|(left, right)| left.is_ascii_digit() != right.is_ascii_digit())
                        .map_or(lower.len(), |index| index + 1);
                    vec![
                        lower[..split].iter().collect::<String>(),
                        lower[split..].iter().collect(),
                    ]
                }
                None => vec![lower.into_iter().collect()],
            }
        })
        .collect::<Vec<String>>()
        .join(" ")
}

pub fn filter<T>(items: Vec<T>, query: &str, key: impl Fn(&T) -> &str) -> Vec<T> {
    filter_with(items, query, key, |_, _| false)
}

pub fn filter_with<T>(
    items: Vec<T>,
    query: &str,
    name: impl Fn(&T) -> &str,
    note: impl Fn(&T, &str) -> bool,
) -> Vec<T> {
    let query = query.trim();
    if query.is_empty() {
        return items;
    }
    let needle = query.to_lowercase();
    let lower: Vec<char> = needle.chars().collect();
    let single = !query.contains(|value: char| value.is_whitespace() || value == '/');
    let mut scored: Vec<(u8, f64, T)> = items
        .into_iter()
        .filter_map(|item| match grade(query, &lower, single, name(&item)) {
            Some((tier, found)) => Some((tier, found, item)),
            None => note(&item, &needle).then_some((NOTE_TIER, 0.0, item)),
        })
        .collect();
    scored.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.total_cmp(&right.1)));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

fn grade(query: &str, lower: &[char], single: bool, text: &str) -> Option<(u8, f64)> {
    if let Some(found) = rank(query, text) {
        let tier = u8::from(!has_prefix(lower, text));
        return Some((tier, found + text.chars().count() as f64 * LENGTH_WEIGHT));
    }
    let edits = if single { typo(lower, text) } else { None }?;
    Some((2, edits as f64))
}

fn has_prefix(query: &[char], text: &str) -> bool {
    let mut chars = text.chars().flat_map(char::to_lowercase);
    query.iter().all(|value| chars.next() == Some(*value))
}

fn typo(query: &[char], text: &str) -> Option<usize> {
    let max = if query.len() <= 4 { 1 } else { 2 };
    if query.len() < 3 {
        return None;
    }
    let head: Vec<char> = text
        .chars()
        .flat_map(char::to_lowercase)
        .take(query.len() + max + 1)
        .collect();
    let prefix = &head[..head.len().min(query.len())];
    let whole = (head.len() <= query.len() + max).then_some(&head[..]);
    [Some(prefix), whole]
        .into_iter()
        .flatten()
        .filter_map(|other| edits(query, other, max))
        .min()
}

fn edits(a: &[char], b: &[char], max: usize) -> Option<usize> {
    if a.len().abs_diff(b.len()) > max {
        return None;
    }
    let mut older = vec![0usize; b.len() + 1];
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(older[j - 2] + 1);
            }
            cur[j] = best;
        }
        std::mem::swap(&mut older, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    Some(prev[b.len()]).filter(|found| *found <= max)
}

fn align(query: &[char], text: &[char]) -> Option<f64> {
    if query.is_empty() {
        return Some(0.0);
    }
    if query.len() > text.len() {
        return None;
    }
    if query == text {
        return Some(EXACT);
    }
    let greedy = greedy(query, text).map(|positions| positions_score(&positions, text))?;
    let contiguous = (0..=text.len() - query.len())
        .filter(|start| text[*start..*start + query.len()] == *query)
        .map(|start| {
            let positions: Vec<usize> = (start..start + query.len()).collect();
            positions_score(&positions, text)
        })
        .min_by(f64::total_cmp);
    Some(contiguous.map_or(greedy, |contiguous| contiguous.min(greedy)))
}

fn greedy(query: &[char], text: &[char]) -> Option<Vec<usize>> {
    let mut positions = Vec::with_capacity(query.len());
    let mut next = 0usize;
    for (index, value) in text.iter().enumerate() {
        if next == query.len() {
            break;
        }
        if *value == query[next] {
            positions.push(index);
            next += 1;
        }
    }
    (next == query.len()).then_some(positions)
}

fn positions_score(positions: &[usize], text: &[char]) -> f64 {
    let mut score = 0.0;
    let mut last: Option<usize> = None;
    let mut run = 0u32;
    for &index in positions {
        match last {
            Some(last) if last + 1 == index => {
                run += 1;
                score -= f64::from(run) * 5.0;
            }
            Some(last) => {
                run = 0;
                score += (index - last - 1) as f64 * 2.0;
            }
            None => run = 0,
        }
        let boundary = index == 0
            || matches!(text[index - 1], '-' | '_' | '.' | '/' | ':')
            || text[index - 1].is_whitespace();
        if boundary {
            score -= 10.0;
        }
        score += index as f64 * 0.1;
        last = Some(index);
    }
    score
}

fn swap(query: &[char]) -> Option<Vec<char>> {
    let split = query.iter().position(|value| !value.is_ascii_lowercase())?;
    let (head, tail) = query.split_at(split);
    let letters_first = !head.is_empty() && tail.iter().all(char::is_ascii_digit);
    if letters_first {
        return Some([tail, head].concat());
    }
    let split = query.iter().position(|value| !value.is_ascii_digit())?;
    let (head, tail) = query.split_at(split);
    let digits_first = !head.is_empty() && tail.iter().all(char::is_ascii_lowercase);
    digits_first.then(|| [tail, head].concat())
}

#[cfg(test)]
mod tests {
    use super::{filter, filter_with, rank, score};

    fn order<'a>(items: &[&'a str], query: &str) -> Vec<&'a str> {
        filter(items.to_vec(), query, |item| item)
    }

    fn every_word_is_a_subsequence(query: &str, text: &str) -> bool {
        let text = text.to_lowercase();
        query
            .split(' ')
            .filter(|word| !word.is_empty())
            .all(|word| {
                let mut rest = text.chars();
                word.chars().all(|value| rest.any(|other| other == value))
            })
    }

    #[test]
    fn the_candidates_query_sends_every_token_and_splits_a_swappable_one() {
        assert_eq!(super::candidates_query(""), "");
        assert_eq!(super::candidates_query("/src/Main"), "src main");
        assert_eq!(super::candidates_query("tui/runtime"), "tui runtime");
        assert_eq!(super::candidates_query("api2"), "api 2");
        assert_eq!(super::candidates_query("12abc"), "12 abc");
        assert_eq!(super::candidates_query("a1b2"), "a1b2");
        let paths = [
            "src/main.rs",
            "packages/2api/index.ts",
            "packages/api2/index.ts",
            "crates/plasma-tui/src/runtime.rs",
            "m_a_i_n/main.rs",
        ];
        for query in [
            "src/main",
            "api2",
            "2api",
            "tui/runtime",
            "main rs",
            "rs/main",
        ] {
            let sent = super::candidates_query(query);
            for path in paths {
                if rank(query, path).is_some() {
                    assert!(
                        every_word_is_a_subsequence(&sent, path),
                        "{query} -> {sent} would drop {path}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_subsequence_matches_and_an_out_of_order_query_does_not() {
        assert!(score("mdl", "models").is_some());
        assert!(score("MoD", "models").is_some());
        assert!(score("ldm", "models").is_none());
        assert!(score("modelsx", "models").is_none());
    }

    #[test]
    fn an_exact_match_ranks_first() {
        assert_eq!(
            order(&["show-help", "helpers", "help"], "help"),
            vec!["help", "helpers", "show-help"]
        );
    }

    #[test]
    fn consecutive_characters_beat_scattered_ones() {
        assert_eq!(order(&["c-o-m-p-a-c-t", "compact"], "comp")[0], "compact");
        assert!(score("abc", "abcxx").unwrap_or(0.0) < score("abc", "axbxc").unwrap_or(0.0));
    }

    #[test]
    fn a_word_boundary_beats_a_mid_word_match() {
        assert_eq!(order(&["xfoobar", "x-foo-bar"], "fb")[0], "x-foo-bar");
        assert_eq!(order(&["sessionxyz", "new:session"], "s")[0], "sessionxyz");
    }

    #[test]
    fn the_best_contiguous_alignment_wins_over_the_greedy_one() {
        let greedy_only = score("main", "m_a_i_n").unwrap_or(0.0);
        let both = score("main", "m_a_i_n/main.rs").unwrap_or(0.0);
        assert!(both < greedy_only);
        assert_eq!(
            order(&["m_a_i_n.rs", "m_a_i_n/main.rs"], "main")[0],
            "m_a_i_n/main.rs"
        );
    }

    #[test]
    fn a_letter_digit_query_retries_swapped() {
        assert!(score("abc12", "12abc").is_some());
        assert!(score("12abc", "abc12").is_some());
        assert!(score("gpt5", "5-gpt").is_some());
        assert_eq!(order(&["12abc", "abc12"], "abc12"), vec!["abc12", "12abc"]);
        assert!(score("a1b2", "b2a1").is_none());
    }

    #[test]
    fn typos_match_after_in_order_matches() {
        let names = [
            "sessions",
            "models",
            "settings",
            "theme",
            "mcp",
            "xylophone",
        ];
        assert_eq!(order(&names, "sesions"), vec!["sessions"]);
        assert_eq!(order(&names, "modles"), vec!["models"]);
        assert_eq!(order(&names, "sttings"), vec!["settings"]);
        assert_eq!(order(&names, "thmee"), vec!["theme"]);
        assert!(order(&names, "xq").is_empty());
        assert!(order(&names, "qzv").is_empty());
        assert_eq!(
            order(&["rename", "reanme-it", "remain"], "rename"),
            vec!["rename", "reanme-it"]
        );
    }

    #[test]
    fn a_prefix_beats_letters_in_order_beats_a_typo() {
        assert_eq!(
            order(&["sesions", "x-s-e-s-s", "sessions"], "sess"),
            vec!["sessions", "x-s-e-s-s", "sesions"]
        );
        assert_eq!(
            order(&["setings", "settx", "settings"], "settin"),
            vec!["settings", "setings", "settx"]
        );
    }

    #[test]
    fn every_token_must_match() {
        assert!(rank("main rs", "src/main.rs").is_some());
        assert!(rank("rs main", "src/main.rs").is_some());
        assert!(rank("main py", "src/main.rs").is_none());
        assert!(rank("src/main", "crates/src/lib/main.rs").is_some());
        assert!(rank("src/test", "crates/src/main.rs").is_none());
        assert_eq!(
            order(
                &["docs/readme.md", "src/main.rs", "src/model.rs"],
                "src mod"
            ),
            vec!["src/model.rs"]
        );
    }

    #[test]
    fn shorter_names_rank_first_among_equal_matches() {
        assert_eq!(
            order(&["varco/provider/sonnet", "varco/sonnet"], "sonnet"),
            vec!["varco/sonnet", "varco/provider/sonnet"]
        );
        assert_eq!(
            order(
                &[
                    "varco/provider/sonnet",
                    "other/sonnet-long-name",
                    "varco/sonnet"
                ],
                "varco/sonnet"
            )[0],
            "varco/sonnet"
        );
        assert_eq!(
            order(&["x-sonnet-latest-preview", "x-sonnet"], "son"),
            vec!["x-sonnet", "x-sonnet-latest-preview"]
        );
        assert_eq!(
            order(&["sonnet-4-5-20250929", "claude-sonnet"], "sonnet")[0],
            "sonnet-4-5-20250929"
        );
    }

    #[test]
    fn length_never_outranks_an_exact_match() {
        assert_eq!(
            order(&["a-sonnet", "sonnet"], "sonnet"),
            vec!["sonnet", "a-sonnet"]
        );
        assert_eq!(
            order(&["ab", "abcdefghijklmnop"], "abcdefghijklmnop")[0],
            "abcdefghijklmnop"
        );
    }

    #[test]
    fn notes_match_by_substring_and_rank_after_every_name_match() {
        let rows = [
            ("zzz", "sonnet in detail"),
            ("sonnet", ""),
            ("qqq", "other"),
        ];
        let found = filter_with(
            rows.to_vec(),
            "sonnet",
            |row| row.0,
            |row, needle| row.1.to_lowercase().contains(needle),
        );
        assert_eq!(found, vec![("sonnet", ""), ("zzz", "sonnet in detail")]);
        let none = filter_with(
            rows.to_vec(),
            "snt",
            |row| row.0,
            |row, needle| row.1.to_lowercase().contains(needle),
        );
        assert_eq!(none, vec![("sonnet", "")]);
    }
}
