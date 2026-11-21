use std::path::{Path, PathBuf};
use std::time::SystemTime;

use globset::{GlobBuilder, GlobMatcher};
use regex::RegexBuilder;
use serde::Deserialize;
use serde_json::json;

use crate::fs::resolve;
use crate::permission::check;
use crate::{Action, Ctx, Error, Output, Rules};

const MAX_HITS: usize = 100;
const MAX_FILE: u64 = 5 * 1024 * 1024;
const LINE_CHARS: usize = 200;

#[derive(Deserialize)]
pub(crate) struct GlobArgs {
    pattern: String,
    path: Option<String>,
}

pub(crate) async fn glob(args: GlobArgs, ctx: &Ctx) -> Result<Output, Error> {
    let t = resolve(ctx, args.path.as_deref().unwrap_or("."));
    check(ctx, "glob", &t.subject, t.outside).await?;
    let matcher = matcher(&args.pattern, true)?;
    let (cancel, rules) = (ctx.cancel.clone(), ctx.rules.clone());
    let (dir, subject) = (t.path, t.subject);
    let mut hits = blocking(move || {
        let mut hits: Vec<(Option<SystemTime>, String)> = Vec::new();
        for entry in walk(&dir) {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_some_and(|f| f.is_file()) {
                continue;
            }
            let rel = entry.path().strip_prefix(&dir).unwrap_or(entry.path());
            let shown = show(&subject, rel);
            if matcher.is_match(rel) && !denied(&rules, &shown) {
                let mtime = entry.metadata().ok().and_then(|m| m.modified().ok());
                hits.push((mtime, shown));
            }
        }
        Ok(hits)
    })
    .await?;
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let lines: Vec<String> = hits.iter().take(MAX_HITS).map(|h| h.1.clone()).collect();
    Ok(listing(lines, hits.len() > MAX_HITS, "no files match"))
}

#[derive(Deserialize)]
pub(crate) struct GrepArgs {
    pattern: String,
    path: Option<String>,
    glob: Option<String>,
    #[serde(default)]
    i: bool,
}

pub(crate) async fn grep(args: GrepArgs, ctx: &Ctx) -> Result<Output, Error> {
    let t = resolve(ctx, args.path.as_deref().unwrap_or("."));
    check(ctx, "grep", &t.subject, t.outside).await?;
    let re = RegexBuilder::new(&args.pattern)
        .case_insensitive(args.i)
        .build()
        .map_err(|err| Error::Args(err.to_string()))?;
    let filter = args
        .glob
        .as_deref()
        .map(|g| matcher(g, false))
        .transpose()?;
    let (cancel, rules) = (ctx.cancel.clone(), ctx.rules.clone());
    let outside = t.outside;
    let (dir, subject) = (t.path, t.subject);
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let walker = tokio::task::spawn_blocking(move || {
        for entry in walk(&dir) {
            if tx.is_closed() || cancel.is_cancelled() {
                return;
            }
            let Ok(entry) = entry else { continue };
            if !entry.file_type().is_some_and(|f| f.is_file()) {
                continue;
            }
            let rel = entry.path().strip_prefix(&dir).unwrap_or(entry.path());
            let name = Path::new(entry.file_name());
            let shown = show(&subject, rel);
            if filter
                .as_ref()
                .is_some_and(|f| !f.is_match(rel) && !f.is_match(name))
                || denied(&rules, &shown)
            {
                continue;
            }
            if entry.metadata().is_ok_and(|m| m.len() > MAX_FILE) {
                continue;
            }
            if tx.blocking_send((entry.into_path(), shown)).is_err() {
                return;
            }
        }
    });
    let mut lines = Vec::new();
    let mut hits = 0;
    let mut clipped = false;
    let mut capped = false;
    'files: while let Some((path, shown)) = rx.recv().await {
        if ctx.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if ctx.rules.evaluate("read", &shown) == Some(Action::Ask) {
            check(ctx, "read", &shown, outside).await?;
        }
        let Ok(bytes) = tokio::fs::read(path).await else {
            continue;
        };
        if bytes[..bytes.len().min(8192)].contains(&0) {
            continue;
        }
        let mut head = false;
        for (idx, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
            let Some(matched) = re.find(line) else {
                continue;
            };
            if hits == MAX_HITS {
                capped = true;
                break 'files;
            }
            hits += 1;
            if !head {
                lines.push(shown.clone());
                head = true;
            }
            let line = if line.chars().nth(LINE_CHARS).is_none() {
                line.to_string()
            } else {
                clipped = true;
                let matched_chars = matched.as_str().chars().take(LINE_CHARS).count();
                let context = (LINE_CHARS - matched_chars).min(50);
                let start = line[..matched.start()]
                    .char_indices()
                    .rev()
                    .take(context)
                    .last()
                    .map_or(matched.start(), |(i, _)| i);
                let end = line[start..]
                    .char_indices()
                    .nth(LINE_CHARS)
                    .map_or(line.len(), |(i, _)| start + i);
                format!(
                    "{}{}{}",
                    if start > 0 { "…" } else { "" },
                    &line[start..end],
                    if end < line.len() { "…" } else { "" },
                )
            };
            lines.push(format!("{}:{line}", idx + 1));
        }
    }
    if ctx.cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    if !capped {
        walker.await.map_err(|err| Error::Failed(err.to_string()))?;
    }
    let mut output = listing(lines, capped, "no matches");
    if clipped {
        output
            .metadata
            .as_object_mut()
            .map(|metadata| metadata.insert("truncated".into(), json!(true)));
    }
    Ok(output)
}

fn matcher(pattern: &str, literal_separator: bool) -> Result<GlobMatcher, Error> {
    Ok(GlobBuilder::new(pattern)
        .literal_separator(literal_separator)
        .build()
        .map_err(|err| Error::Args(err.to_string()))?
        .compile_matcher())
}

fn walk(dir: &Path) -> ignore::Walk {
    ignore::WalkBuilder::new(dir)
        .require_git(false)
        .hidden(false)
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(|e| e.file_name() != ".git")
        .build()
}

/// A search lists only what `read` could show: `subject` is the path a read
/// of the file would check.
fn denied(rules: &Rules, subject: &str) -> bool {
    rules.evaluate("read", subject) == Some(Action::Deny)
}

fn show(subject: &str, rel: &Path) -> String {
    match (subject, rel.as_os_str().is_empty()) {
        (_, true) => subject.to_string(),
        (".", false) => rel.display().to_string(),
        _ => PathBuf::from(subject).join(rel).display().to_string(),
    }
}

fn listing(mut lines: Vec<String>, more: bool, empty: &str) -> Output {
    let metadata = json!({ "no_matches": lines.is_empty(), "truncated": more });
    if lines.is_empty() {
        return Output {
            text: empty.to_string(),
            metadata,
            ..Output::default()
        };
    }
    if more {
        lines.push(format!("(stopped at {MAX_HITS}; narrow the search)"));
    }
    Output {
        text: lines.join("\n"),
        metadata,
        ..Output::default()
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|err| Error::Failed(err.to_string()))?
}
