use std::collections::BinaryHeap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use globset::{GlobBuilder, GlobMatcher};
use regex::{Regex, RegexBuilder};
use serde::Deserialize;
use serde_json::json;
use tokio::io::{AsyncBufReadExt, BufReader};

use crate::fs::{chomp, io, read_line_bounded, regular, resolve};
use crate::scope;
use crate::{Ctx, Error, Output};

const MAX_HITS: usize = 100;
const MAX_FILE: u64 = 5 * 1024 * 1024;
const LINE_CHARS: usize = 200;
const LINE_BYTES: usize = 64 * 1024 * 1024;
const SKIPPED_NAMES: usize = 5;

const WALK_WAIT: Duration = Duration::from_secs(20);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn timed_out(out: &mut Output, at: &str) {
    out.text
        .push_str(&format!("\n(walk timed out at {at}; results are partial)"));
    if let Some(m) = out.metadata.as_object_mut() {
        m.insert("timed_out".into(), json!(true));
    }
}

#[derive(Eq, PartialEq)]
struct GlobHit {
    mtime: Option<SystemTime>,
    path: String,
}

impl Ord for GlobHit {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .mtime
            .cmp(&self.mtime)
            .then_with(|| self.path.cmp(&other.path))
    }
}

impl PartialOrd for GlobHit {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Default)]
struct GlobState {
    hits: BinaryHeap<GlobHit>,
    more: bool,
    at: String,
}

impl GlobState {
    fn record(&mut self, hit: GlobHit) {
        if self.hits.len() < MAX_HITS {
            self.hits.push(hit);
        } else {
            self.more = true;
            if let Some(mut worst) = self.hits.peek_mut()
                && hit < *worst
            {
                *worst = hit;
            }
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct GlobArgs {
    pattern: String,
    path: Option<String>,
}

pub(crate) async fn glob(args: GlobArgs, ctx: &Ctx) -> Result<Output, Error> {
    glob_within(args, ctx, WALK_WAIT, scope::home()).await
}

async fn glob_within(
    args: GlobArgs,
    ctx: &Ctx,
    wait: Duration,
    home: Option<PathBuf>,
) -> Result<Output, Error> {
    let t = resolve(ctx, args.path.as_deref().unwrap_or("."))?;
    if !t.path.exists() {
        return Err(Error::Failed(format!("{} does not exist", t.subject)));
    }
    let matcher = matcher(&args.pattern, true)?;
    let cancel = ctx.cancel.clone();
    let (dir, subject) = (t.path, t.subject);
    log::debug!("glob walk root {}", dir.display());
    let found = Arc::new(Mutex::new(GlobState::default()));
    let stuck = bounded(&ctx.cancel, wait, Arc::clone(&found), move |found, stop| {
        for entry in walk(&dir, home.as_deref()) {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let Ok(entry) = entry else { continue };
            let rel = entry.path().strip_prefix(&dir).unwrap_or(entry.path());
            let shown = show(&subject, rel);
            lock(found).at.clone_from(&shown);
            if !entry.file_type().is_some_and(|f| f.is_file()) {
                continue;
            }
            let candidate = if rel.as_os_str().is_empty() {
                Path::new(entry.file_name())
            } else {
                rel
            };
            if matcher.is_match(candidate) {
                let mtime = entry.metadata().ok().and_then(|m| m.modified().ok());
                lock(found).record(GlobHit { mtime, path: shown });
            }
        }
        Ok(())
    })
    .await?;
    let state = std::mem::take(&mut *lock(&found));
    let lines: Vec<String> = state
        .hits
        .into_sorted_vec()
        .into_iter()
        .map(|h| h.path)
        .collect();
    let mut out = listing(lines, state.more, "no files match");
    if stuck {
        timed_out(&mut out, &state.at);
    }
    Ok(out)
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
    grep_within(args, ctx, WALK_WAIT, scope::home()).await
}

async fn grep_within(
    args: GrepArgs,
    ctx: &Ctx,
    wait: Duration,
    home: Option<PathBuf>,
) -> Result<Output, Error> {
    let t = resolve(ctx, args.path.as_deref().unwrap_or("."))?;
    if !t.path.exists() {
        return Err(Error::Failed(format!("{} does not exist", t.subject)));
    }
    regular(&t)?;
    let named = t.path.is_file();
    let re = RegexBuilder::new(&args.pattern)
        .case_insensitive(args.i)
        .build()
        .map_err(|err| Error::Args(err.to_string()))?;
    let filter = args
        .glob
        .as_deref()
        .map(|g| matcher(g, false))
        .transpose()?;
    let cancel = ctx.cancel.clone();
    let (dir, subject) = (t.path, t.subject);
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    log::debug!("grep walk root {}", dir.display());
    let at = Arc::new(Mutex::new(String::new()));
    let walker_at = Arc::clone(&at);
    spawn(move || {
        for entry in walk(&dir, home.as_deref()) {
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
            lock(&walker_at).clone_from(&shown);
            if filter
                .as_ref()
                .is_some_and(|f| !f.is_match(rel) && !f.is_match(name))
            {
                continue;
            }
            let big = entry.metadata().is_ok_and(|m| m.len() > MAX_FILE);
            if tx.blocking_send((entry.into_path(), shown, big)).is_err() {
                return;
            }
        }
    })?;
    let mut found = Found::default();
    let mut skipped = Vec::new();
    let mut stuck = false;
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let next = tokio::select! {
            () = ctx.cancel.cancelled() => return Err(Error::Cancelled),
            next = tokio::time::timeout_at(deadline, rx.recv()) => next,
        };
        let Ok(next) = next else {
            stuck = true;
            break;
        };
        let Some((path, shown, big)) = next else {
            break;
        };
        if ctx.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        if big && !named {
            skipped.push(shown);
            continue;
        }
        let scanned = async {
            if big {
                let file = tokio::fs::File::open(path).await?;
                let mut src = BufReader::with_capacity(64 * 1024, file);
                scan(&mut src, &shown, &re, &mut found).await
            } else {
                let bytes = tokio::fs::read(path).await?;
                scan(&mut bytes.as_slice(), &shown, &re, &mut found).await
            }
        };
        let scanned = tokio::select! {
            () = ctx.cancel.cancelled() => return Err(Error::Cancelled),
            scanned = tokio::time::timeout_at(deadline, scanned) => scanned,
        };
        let Ok(scanned) = scanned else {
            stuck = true;
            break;
        };
        match scanned {
            Err(err) if named => return Err(io(&shown, err)),
            Ok(false) if named => {
                return Err(Error::Failed(format!("{shown} is a binary file")));
            }
            _ => {}
        }
        if found.capped {
            break;
        }
    }
    if ctx.cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let mut output = listing(found.lines, found.capped, "no matches");
    if found.cut {
        output
            .text
            .push_str("\n(lines over 64 MB were searched only up to that size)");
    }
    if !skipped.is_empty() {
        let n = skipped.len();
        output.text.push_str(&format!(
            "\n(skipped {n} file{} over 5 MB: {}{}; set path to one to search it)",
            if n == 1 { "" } else { "s" },
            skipped[..n.min(SKIPPED_NAMES)].join(", "),
            if n > SKIPPED_NAMES { ", ..." } else { "" },
        ));
    }
    if stuck {
        timed_out(&mut output, &lock(&at));
    }
    if found.clipped {
        output
            .metadata
            .as_object_mut()
            .map(|metadata| metadata.insert("truncated".into(), json!(true)));
    }
    Ok(output)
}

#[derive(Default)]
struct Found {
    lines: Vec<String>,
    hits: usize,
    capped: bool,
    clipped: bool,
    cut: bool,
}

async fn scan<R: AsyncBufReadExt + Unpin>(
    src: &mut R,
    shown: &str,
    re: &Regex,
    found: &mut Found,
) -> std::io::Result<bool> {
    let head = src.fill_buf().await?;
    if head[..head.len().min(8192)].contains(&0) {
        return Ok(false);
    }
    let mut buf = Vec::new();
    let mut n = 0;
    let mut titled = false;
    while read_line_bounded(src, &mut buf, LINE_BYTES + 1).await? {
        n += 1;
        let line = chomp(&buf);
        found.cut |= line.len() > LINE_BYTES;
        let line = String::from_utf8_lossy(line);
        let Some(matched) = re.find(&line) else {
            continue;
        };
        if found.hits == MAX_HITS {
            found.capped = true;
            return Ok(true);
        }
        found.hits += 1;
        if !titled {
            found.lines.push(shown.to_string());
            titled = true;
        }
        if line.chars().nth(LINE_CHARS).is_none() {
            found.lines.push(format!("{n}:{line}"));
            continue;
        }
        found.clipped = true;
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
        found.lines.push(format!(
            "{n}:{}{}{}",
            if start > 0 { "…" } else { "" },
            &line[start..end],
            if end < line.len() { "…" } else { "" },
        ));
    }
    Ok(true)
}

fn matcher(pattern: &str, literal_separator: bool) -> Result<GlobMatcher, Error> {
    Ok(GlobBuilder::new(pattern)
        .literal_separator(literal_separator)
        .build()
        .map_err(|err| Error::Args(err.to_string()))?
        .compile_matcher())
}

fn walk(dir: &Path, home: Option<&Path>) -> ignore::Walk {
    let allows = scope::walk_allows(dir, home);
    ignore::WalkBuilder::new(dir)
        .require_git(false)
        .hidden(false)
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(move |e| e.file_name() != ".git" && allows(e.path()))
        .build()
}

fn show(subject: &str, rel: &Path) -> String {
    normalize_slashes(
        match (subject, rel.as_os_str().is_empty()) {
            (_, true) => subject.to_string(),
            (".", false) => rel.display().to_string(),
            _ => PathBuf::from(subject).join(rel).display().to_string(),
        },
        cfg!(windows),
    )
}

fn normalize_slashes(s: String, windows: bool) -> String {
    if windows { s.replace('\\', "/") } else { s }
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

fn spawn(f: impl FnOnce() + Send + 'static) -> Result<(), Error> {
    std::thread::Builder::new()
        .name("walk".into())
        .spawn(f)
        .map(drop)
        .map_err(|err| Error::Failed(err.to_string()))
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

async fn bounded<S: Send + 'static>(
    cancel: &tokio_util::sync::CancellationToken,
    wait: Duration,
    state: Arc<Mutex<S>>,
    work: impl FnOnce(&Mutex<S>, &AtomicBool) -> Result<(), Error> + Send + 'static,
) -> Result<bool, Error> {
    let stop = Arc::new(AtomicBool::new(false));
    let _guard = StopOnDrop(Arc::clone(&stop));
    let (tx, rx) = tokio::sync::oneshot::channel();
    spawn(move || {
        let _ = tx.send(work(&state, &stop));
    })?;
    tokio::select! {
        () = cancel.cancelled() => Err(Error::Cancelled),
        res = tokio::time::timeout(wait, rx) => match res {
            Ok(Ok(res)) => res.map(|()| false),
            Ok(Err(err)) => Err(Error::Failed(err.to_string())),
            Err(_) => Ok(true),
        },
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::Reply;

    type R = Result<(), Box<dyn std::error::Error>>;

    #[tokio::test]
    async fn glob_and_grep_return_partial_results_when_the_walk_blocks() -> R {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("a.txt"), "marker\n")?;
        std::fs::create_dir(dir.path().join("z"))?;
        let pipe = dir.path().join("z/.gitignore");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&pipe)
                .status()?
                .success()
        );
        let ctx = Ctx {
            root: dir.path().to_path_buf(),
            cwd: dir.path().to_path_buf(),
            cancel: tokio_util::sync::CancellationToken::new(),
            ask: Arc::new(|_| Box::pin(async { Reply::Deny(None) })),
            out: None,
            read: None,
            confine_writes: false,
            web: Arc::default(),
        };
        let wait = Duration::from_millis(500);
        let limit = Duration::from_secs(10);
        let start = Instant::now();
        let globbed = tokio::time::timeout(
            limit,
            glob_within(
                serde_json::from_value(json!({ "pattern": "*.txt" }))?,
                &ctx,
                wait,
                None,
            ),
        )
        .await;
        let grepped = tokio::time::timeout(
            limit,
            grep_within(
                serde_json::from_value(json!({ "pattern": "marker" }))?,
                &ctx,
                wait,
                None,
            ),
        )
        .await;
        let took = start.elapsed();
        drop(
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&pipe)?,
        );
        for (tool, res) in [("glob", globbed), ("grep", grepped)] {
            let output = res.map_err(|_| format!("{tool} never returned"))??;
            assert!(output.text.contains("a.txt"), "{}", output.text);
            assert!(output.text.contains("walk timed out at"), "{}", output.text);
            assert_eq!(output.metadata["timed_out"], true);
        }
        assert!(took < Duration::from_secs(5), "took {took:?}");
        Ok(())
    }

    fn home_ctx(home: &Path) -> Ctx {
        Ctx {
            root: home.to_path_buf(),
            cwd: home.to_path_buf(),
            cancel: tokio_util::sync::CancellationToken::new(),
            ask: Arc::new(|_| Box::pin(async { Reply::Cancel })),
            out: None,
            read: None,
            confine_writes: false,
            web: Arc::default(),
        }
    }

    fn fake_home() -> Result<tempfile::TempDir, Box<dyn std::error::Error>> {
        let home = tempfile::tempdir()?;
        std::fs::create_dir_all(home.path().join("Library/Containers/x"))?;
        std::fs::write(home.path().join("Library/Containers/x/file"), "marker\n")?;
        std::fs::write(home.path().join("normal"), "marker\n")?;
        Ok(home)
    }

    #[tokio::test]
    async fn glob_and_grep_skip_library_from_home_but_not_inside_it() -> R {
        let home = fake_home()?;
        let ctx = home_ctx(home.path());
        let wait = Duration::from_secs(10);
        let h = Some(home.path().to_path_buf());
        let globbed = glob_within(
            serde_json::from_value(json!({ "pattern": "**/*" }))?,
            &ctx,
            wait,
            h.clone(),
        )
        .await?;
        assert!(globbed.text.contains("normal"), "{}", globbed.text);
        assert!(!globbed.text.contains("Library"), "{}", globbed.text);
        let grepped = grep_within(
            serde_json::from_value(json!({ "pattern": "marker" }))?,
            &ctx,
            wait,
            h.clone(),
        )
        .await?;
        assert!(grepped.text.contains("normal"), "{}", grepped.text);
        assert!(!grepped.text.contains("Library"), "{}", grepped.text);
        let lib = home.path().join("Library").display().to_string();
        let globbed = glob_within(
            serde_json::from_value(json!({ "pattern": "**/*", "path": lib }))?,
            &ctx,
            wait,
            h.clone(),
        )
        .await?;
        assert!(globbed.text.contains("file"), "{}", globbed.text);
        let grepped = grep_within(
            serde_json::from_value(json!({ "pattern": "marker", "path": lib }))?,
            &ctx,
            wait,
            h,
        )
        .await?;
        assert!(grepped.text.contains("file"), "{}", grepped.text);
        Ok(())
    }

    #[test]
    fn windows_show_normalizes_backslashes() {
        assert_eq!(
            normalize_slashes(r"keys\secret.txt".into(), true),
            "keys/secret.txt"
        );
        assert_eq!(
            normalize_slashes(r"keys\secret.txt".into(), false),
            r"keys\secret.txt"
        );
    }

    #[tokio::test]
    async fn bounded_sets_stop_flag_on_timeout_and_drop() -> R {
        let cancel = tokio_util::sync::CancellationToken::new();
        let state = Arc::new(Mutex::new(0usize));
        let stopped = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&stopped);
        let timed_out = bounded(&cancel, Duration::from_millis(50), state, move |_, stop| {
            while !stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            seen.store(true, Ordering::Release);
            Ok(())
        })
        .await?;
        assert!(timed_out);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !stopped.load(Ordering::Acquire) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            stopped.load(Ordering::Acquire),
            "worker did not stop after timeout"
        );

        let dropped_flag = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&dropped_flag);
        let state = Arc::new(Mutex::new(0usize));
        let _ = tokio::time::timeout(
            Duration::from_millis(30),
            bounded(&cancel, Duration::from_secs(10), state, move |_, stop| {
                while !stop.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                seen.store(true, Ordering::Release);
                Ok(())
            }),
        )
        .await;
        let deadline = Instant::now() + Duration::from_secs(2);
        while !dropped_flag.load(Ordering::Acquire) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            dropped_flag.load(Ordering::Acquire),
            "worker did not stop after drop"
        );
        Ok(())
    }

    #[tokio::test]
    async fn glob_keeps_only_top_max_hits_bounded_in_memory() -> R {
        let mut state = GlobState::default();
        let base = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);
        for i in 0..250u64 {
            state.record(GlobHit {
                mtime: Some(base + Duration::from_secs(i)),
                path: format!("f{i:03}.txt"),
            });
            assert!(state.hits.len() <= MAX_HITS);
        }
        assert!(state.more);
        let sorted: Vec<String> = state
            .hits
            .into_sorted_vec()
            .into_iter()
            .map(|h| h.path)
            .collect();
        assert_eq!(sorted.len(), MAX_HITS);
        assert_eq!(sorted.first().map(String::as_str), Some("f249.txt"));
        assert_eq!(sorted.last().map(String::as_str), Some("f150.txt"));

        let dir = tempfile::tempdir()?;
        for i in 0..(MAX_HITS + 25) {
            std::fs::write(dir.path().join(format!("file_{i:03}.txt")), "x")?;
        }
        let ctx = home_ctx(dir.path());
        let out = glob_within(
            serde_json::from_value(json!({ "pattern": "*.txt" }))?,
            &ctx,
            Duration::from_secs(10),
            None,
        )
        .await?;
        assert_eq!(out.metadata["truncated"], true);
        assert!(out.text.contains(&format!("(stopped at {MAX_HITS};")));
        assert_eq!(out.text.lines().count(), MAX_HITS + 1);
        Ok(())
    }
}
