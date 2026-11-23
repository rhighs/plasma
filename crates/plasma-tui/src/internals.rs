const ID_PREFIXES: [&str; 6] = ["task_", "ses_", "wf_", "wfr_", "call_", "msg_"];
const READERS: [&str; 5] = ["cat", "tail", "head", "less", "more"];

fn data_path(word: &str) -> bool {
    word.contains("/plasma/tasks/")
        || word.contains(".local/share/plasma")
        || word.contains("Application Support/plasma")
}

fn id_like(word: &str) -> bool {
    ID_PREFIXES.iter().any(|p| {
        word.strip_prefix(p)
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_alphanumeric()))
    })
}

fn split_tail(word: &str) -> (&str, &str) {
    let end = word.trim_end_matches([';', '|', '&', ')', '"', '\'', '\u{2026}', '.', ',']);
    (end, &word[end.len()..])
}

pub fn scrub(text: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let (core, tail) = split_tail(word);
        let bare = core.trim_start_matches(['"', '\'', '(']);
        if data_path(bare) {
            let reader = out
                .last()
                .is_some_and(|w| READERS.contains(&w.trim_start_matches(['(', ';', '&', '|'])));
            if reader {
                out.pop();
                out.push(format!("reads task output{tail}"));
            } else {
                out.push(format!("task output{tail}"));
            }
        } else if id_like(bare) {
            if !tail.is_empty()
                && let Some(last) = out.last_mut()
            {
                last.push_str(tail);
            }
        } else {
            out.push(word.to_string());
        }
    }
    out.join(" ")
}

#[cfg(test)]
mod tests {
    use super::scrub;

    #[test]
    fn data_paths_and_ids_disappear() {
        assert_eq!(
            scrub("sleep 20; cat /Users/a/.local/share/plasma/tasks/task_1abc.log"),
            "sleep 20; reads task output"
        );
        assert_eq!(scrub("make check task_9z done"), "make check done");
        assert_eq!(scrub("du -sh ~/Library/Caches"), "du -sh ~/Library/Caches");
    }
}
