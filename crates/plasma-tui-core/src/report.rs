//! One-off server reads shown as transcript notices: `/diff`.

use plasma_protocol::FileDiff;

/// `/diff`: one row per changed file with its line counts.
pub fn diff(files: &[FileDiff]) -> String {
    if files.is_empty() {
        return "the session changed no files".to_string();
    }
    let (added, removed) = files.iter().fold((0, 0), |(added, removed), file| {
        (added + file.additions, removed + file.deletions)
    });
    let mut lines = vec![format!(
        "{} {} changed, +{added} -{removed}",
        files.len(),
        if files.len() == 1 { "file" } else { "files" }
    )];
    lines.extend(files.iter().map(|file| {
        let mark = match file.status.as_str() {
            "added" => "A",
            "deleted" => "D",
            _ => "M",
        };
        format!(
            "  {mark} {} +{} -{}",
            file.file, file.additions, file.deletions
        )
    }));
    lines.join("\n")
}
