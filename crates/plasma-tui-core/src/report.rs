//! One-off server reads shown as transcript notices: `/context`, `/diff` and
//! `/status`.

use plasma_protocol::{ContextBreakdown, FileDiff, McpServer, ServerInfo};

/// `/context`: the next request's size against the model's window, then each
/// category's share, largest first.
pub fn context(breakdown: &ContextBreakdown) -> String {
    let estimated = if breakdown.estimated { "about " } else { "" };
    let mut head = format!("context {estimated}{}", tokens(breakdown.total));
    if breakdown.limit.context > 0 {
        #[allow(clippy::cast_precision_loss)]
        let share = breakdown.total as f64 / breakdown.limit.context as f64 * 100.0;
        let filled = (share / 10.0).round().clamp(0.0, 10.0) as usize;
        head.push_str(&format!(
            " {}/{} ({share:.0}%) {}{}",
            tokens(breakdown.total),
            tokens(breakdown.limit.context),
            "█".repeat(filled),
            "░".repeat(10 - filled),
        ));
    }
    let mut categories: Vec<_> = breakdown
        .categories
        .iter()
        .filter(|category| category.tokens > 0)
        .collect();
    categories.sort_by(|left, right| right.tokens.cmp(&left.tokens));
    let mut lines = vec![head];
    lines.extend(categories.iter().map(|category| {
        format!(
            "  {} {}",
            category.category.replace('_', " "),
            tokens(category.tokens)
        )
    }));
    lines.join("\n")
}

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

/// `/status`: the server's version and process, then each MCP server, or why
/// the MCP state could not be read.
pub fn status(info: &ServerInfo, servers: Result<&[McpServer], &str>) -> String {
    let mut lines = vec![format!(
        "server {} · pid {} · {}",
        info.version,
        info.pid,
        info.urls.first().map_or("no url", String::as_str)
    )];
    let servers = match servers {
        Ok(servers) => servers,
        Err(error) => {
            lines.push(format!("  mcp state unavailable: {error}"));
            return lines.join("\n");
        }
    };
    if servers.is_empty() {
        lines.push("  no mcp servers configured".to_string());
    }
    lines.extend(servers.iter().map(|server| {
        let error = server
            .status
            .error
            .as_deref()
            .map(|error| format!(": {error}"))
            .unwrap_or_default();
        format!(
            "  mcp {} {}{error}",
            server.name,
            server.status.status.replace('_', " ")
        )
    }));
    lines.join("\n")
}

fn tokens(count: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let value = count as f64;
    if count >= 1_000 {
        return format!("{:.1}k", value / 1_000.0);
    }
    count.to_string()
}
