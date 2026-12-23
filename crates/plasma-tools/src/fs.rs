use std::borrow::Cow;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncBufReadExt;

use crate::{Ctx, Error, Output, mtime};

const READ_LINES: usize = 2000;
const LINE_CHARS: usize = 2000;
const LINE_CAP: usize = LINE_CHARS * 4 + 2;
const READ_BYTES: usize = 50 * 1024;
const PAST_END: usize = 20;
const NEAR_LINES: usize = 6;
const DIFF_WAIT: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<Vec<u8>>,
    pub after: String,
}

impl Change {
    pub fn patch(&self) -> String {
        let name = self.path.display().to_string();
        let before = self
            .before
            .as_deref()
            .map(String::from_utf8_lossy)
            .unwrap_or_default();
        similar::TextDiff::configure()
            .timeout(DIFF_WAIT)
            .diff_lines(before.as_ref(), &self.after)
            .unified_diff()
            .header(&name, &name)
            .to_string()
    }
}

pub async fn restore(change: &Change) -> std::io::Result<()> {
    match &change.before {
        Some(before) => atomic_write(&change.path, before).await,
        None => tokio::fs::remove_file(&change.path).await,
    }
}

#[derive(Deserialize)]
pub(crate) struct ReadArgs {
    path: String,
    offset: Option<i64>,
    limit: Option<usize>,
}

pub(crate) async fn read(args: ReadArgs, ctx: &Ctx) -> Result<Output, Error> {
    let t = resolve(ctx, &args.path)?;
    regular(&t)?;
    let seen = mtime(&t.path);
    if args.limit == Some(0) {
        return Err(Error::Args("limit must be at least 1".into()));
    }
    let limit = args.limit.unwrap_or(READ_LINES);
    let start = match args.offset.unwrap_or(1) {
        o if o < 0 => {
            let total = window(&t, ctx, usize::MAX, usize::MAX)
                .await?
                .1
                .unwrap_or(0);
            let back = usize::try_from(o.unsigned_abs()).unwrap_or(usize::MAX);
            (total + 1).saturating_sub(back).max(1)
        }
        o => usize::try_from(o).unwrap_or(1).max(1),
    };
    let (mut out, total, mut truncated) =
        window(&t, ctx, start, start.saturating_add(limit)).await?;
    if let (true, Some(n)) = (out.is_empty() && start > 1, total) {
        if n == 0 {
            out = format!("(offset {start} is past the end; the file is empty)");
        } else {
            let tail = n.saturating_sub(PAST_END - 1).max(1);
            let window = window(&t, ctx, tail, tail + PAST_END).await?;
            out = window.0;
            truncated = window.2;
            out.insert_str(
                0,
                &format!(
                    "(offset {start} is past the end; the file has {n} lines; showing {tail}-{n})\n"
                ),
            );
        }
    }
    if out.is_empty() {
        out.push_str("(no lines in range)");
    }
    Ok(Output {
        text: out,
        metadata: json!({ "truncated": truncated }),
        file: seen.map(|m| (t.path, m)),
        ..Output::default()
    })
}

async fn window(
    t: &Target,
    ctx: &Ctx,
    start: usize,
    end: usize,
) -> Result<(String, Option<usize>, bool), Error> {
    let file = tokio::fs::File::open(&t.path)
        .await
        .map_err(|err| missing(t, ctx, err))?;
    let mut src = tokio::io::BufReader::new(file);
    if src
        .fill_buf()
        .await
        .map_err(|err| io(&t.subject, err))?
        .contains(&0)
    {
        return Err(Error::Failed(format!("{} is a binary file", t.subject)));
    }
    let mut out = String::new();
    let mut buf = Vec::new();
    let mut n = 0;
    let mut truncated = false;
    loop {
        if n + 1 >= start && (n + 1 >= end || out.len() >= READ_BYTES) {
            if src
                .fill_buf()
                .await
                .map_err(|err| io(&t.subject, err))?
                .is_empty()
            {
                return Ok((out, Some(n), truncated));
            }
            out.push_str(&format!("(more lines; continue with offset {})\n", n + 1));
            return Ok((out, None, true));
        }
        let cap = if n + 1 < start { 0 } else { LINE_CAP };
        if !read_line_bounded(&mut src, &mut buf, cap)
            .await
            .map_err(|err| io(&t.subject, err))?
        {
            return Ok((out, Some(n), truncated));
        }
        n += 1;
        if n < start {
            continue;
        }
        let line = String::from_utf8_lossy(chomp(&buf));
        match line.char_indices().nth(LINE_CHARS) {
            Some((cut, _)) => {
                truncated = true;
                out.push_str(&format!("{n}\t{}…\n", &line[..cut]));
            }
            None => out.push_str(&format!("{n}\t{line}\n")),
        }
    }
}

pub(crate) fn chomp(line: &[u8]) -> &[u8] {
    match line.strip_suffix(b"\n") {
        Some(l) => l.strip_suffix(b"\r").unwrap_or(l),
        None => line,
    }
}

pub(crate) async fn read_line_bounded<R: AsyncBufReadExt + Unpin>(
    src: &mut R,
    buf: &mut Vec<u8>,
    cap: usize,
) -> std::io::Result<bool> {
    buf.clear();
    let mut any = false;
    loop {
        let chunk = src.fill_buf().await?;
        if chunk.is_empty() {
            return Ok(any);
        }
        any = true;
        let (take, done) = match chunk.iter().position(|&b| b == b'\n') {
            Some(i) => (i + 1, true),
            None => (chunk.len(), false),
        };
        let room = cap.saturating_sub(buf.len());
        if room > 0 {
            buf.extend_from_slice(&chunk[..take.min(room)]);
        }
        src.consume(take);
        if done {
            return Ok(true);
        }
    }
}

fn missing(t: &Target, ctx: &Ctx, err: std::io::Error) -> Error {
    if err.kind() != std::io::ErrorKind::NotFound {
        return io(&t.subject, err);
    }
    Error::Failed(format!("{}: {err}{}", t.subject, hint(&t.path, &ctx.root)))
}

fn hint(path: &Path, root: &Path) -> String {
    let real_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let show = |p: &Path| {
        let rel = p.strip_prefix(root).or_else(|_| p.strip_prefix(&real_root));
        rel.unwrap_or(p).display().to_string()
    };
    let mut out = String::new();
    let dir = path.parent().unwrap_or(Path::new("/"));
    if dir.is_dir() {
        let want = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let mut close: Vec<(usize, String)> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter_map(|n| Some((rank(want.as_deref()?, &n)?, n)))
            .collect();
        close.sort();
        close.truncate(3);
        if !close.is_empty() {
            let names: Vec<_> = close.into_iter().map(|(_, n)| n).collect();
            out.push_str(&format!("; did you mean {}", names.join(", ")));
        }
    } else if let Some(near) = dir.ancestors().find(|a| a.is_dir()) {
        out.push_str(&format!(
            "; folder {} does not exist, the nearest existing folder is {}",
            show(dir),
            show(near)
        ));
    }
    let comps: Vec<_> = path.components().collect();
    let inside = (1..comps.len()).find_map(|i| {
        let cand: PathBuf = real_root.join(comps[i..].iter().collect::<PathBuf>());
        (cand != path && cand.is_file()).then_some(cand)
    });
    if let Some(found) = inside {
        out.push_str(&format!("; the project has {}", show(&found)));
    }
    out
}

fn rank(want: &str, name: &str) -> Option<usize> {
    let (w, n) = (want.to_lowercase(), name.to_lowercase());
    if w == n {
        return Some(0);
    }
    let stem = |s: &str| {
        s.rsplit_once('.')
            .map_or(s.to_owned(), |(a, _)| a.to_owned())
    };
    if stem(&w) == stem(&n) {
        return Some(1);
    }
    let d = distance(&w, &n);
    (d <= 2 && d * 3 <= w.chars().count()).then_some(d + 1)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

#[derive(Deserialize)]
pub(crate) struct WriteArgs {
    path: String,
    content: String,
}

pub(crate) async fn write(args: WriteArgs, ctx: &Ctx) -> Result<Output, Error> {
    let t = resolve_write(ctx, &args.path)?;
    unread(ctx, &t)?;
    let before = tokio::fs::read(&t.path).await.ok();
    if let Some(parent) = t.path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| io(&t.subject, err))?;
    }
    atomic_write(&t.path, args.content.as_bytes())
        .await
        .map_err(|err| io(&t.subject, err))?;
    Ok(Output {
        text: format!(
            "wrote {} ({} lines)",
            t.subject,
            args.content.lines().count()
        ),
        file: mtime(&t.path).map(|m| (t.path.clone(), m)),
        change: Some(Change {
            path: t.path,
            before,
            after: args.content,
        }),
        ..Output::default()
    })
}

async fn atomic_write(path: &Path, content: &[u8]) -> std::io::Result<()> {
    let path = path.to_owned();
    let content = content.to_owned();
    tokio::task::spawn_blocking(move || stage_write(&path, |file| file.write_all(&content)))
        .await
        .map_err(std::io::Error::other)?
}

fn stage_write(
    path: &Path,
    write: impl FnOnce(&mut tempfile::NamedTempFile) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let permissions = match std::fs::File::options().write(true).open(path) {
        Ok(file) => Some(file.metadata()?.permissions()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let mut builder = tempfile::Builder::new();
    builder.prefix(".plasma-");
    #[cfg(unix)]
    if permissions.is_none() {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut file = builder.tempfile_in(path.parent().unwrap_or_else(|| Path::new(".")))?;
    let existing = permissions.is_some();
    if let Some(permissions) = permissions {
        copy_metadata(path, file.as_file(), file.path(), permissions)?;
    }
    write(&mut file)?;
    if existing {
        file.persist(path).map_err(|error| error.error)?;
    } else {
        match file.persist_noclobber(path) {
            Ok(_) => {}
            Err(err)
                if matches!(
                    err.error.kind(),
                    std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
                ) && !path.exists() =>
            {
                err.file.persist(path).map_err(|error| error.error)?;
            }
            Err(err) => return Err(err.error),
        }
    }
    Ok(())
}

fn copy_metadata(
    source: &Path,
    destination_file: &std::fs::File,
    destination: &Path,
    permissions: std::fs::Permissions,
) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let _ = permissions;
        let output = std::process::Command::new("/bin/cp")
            .args(["-p", "--"])
            .arg(source)
            .arg(destination)
            .output()?;
        if !output.status.success() {
            return Err(std::io::Error::other(format!(
                "cannot preserve file metadata: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        destination_file.set_len(0)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (source, destination_file);
        std::fs::set_permissions(destination, permissions)
    }
}

#[derive(Deserialize)]
pub(crate) struct EditArgs {
    path: String,
    old: String,
    new: String,
    #[serde(default)]
    all: bool,
}

pub(crate) async fn edit(args: EditArgs, ctx: &Ctx) -> Result<Output, Error> {
    if args.old.is_empty() {
        return Err(Error::Args("old must not be empty".into()));
    }
    if args.old == args.new {
        return Err(Error::Args("old and new are identical".into()));
    }
    let t = resolve_write(ctx, &args.path)?;
    unread(ctx, &t)?;
    let before = tokio::fs::read_to_string(&t.path)
        .await
        .map_err(|err| io(&t.subject, err))?;
    let has_crlf = before.contains("\r\n");
    let pure_crlf = has_crlf && !before.split("\r\n").any(|s| s.contains('\n'));
    let rewrite_old = has_crlf
        && !args.old.contains("\r\n")
        && args.old.contains('\n')
        && !before.contains(&args.old);
    let old: Cow<'_, str> = if rewrite_old {
        Cow::Owned(args.old.replace('\n', "\r\n"))
    } else {
        Cow::Borrowed(&args.old)
    };
    let n = std::iter::successors(before.find(&*old), |&i| {
        let next = i + before[i..].chars().next().map_or(1, char::len_utf8);
        before[next..].find(&*old).map(|j| next + j)
    })
    .count();
    if n == 0 {
        return Err(Error::Failed(format!(
            "old text not found in {}{}",
            t.subject,
            near(&before, &old, &args.new)
        )));
    }
    if n > 1 && !args.all {
        return Err(Error::Failed(format!(
            "old text matches {n} places in {}; add surrounding context or set all",
            t.subject
        )));
    }
    let crlf_new = if has_crlf && args.new.contains('\n') {
        Cow::Owned(args.new.replace("\r\n", "\n").replace('\n', "\r\n"))
    } else {
        Cow::Borrowed(args.new.as_str())
    };
    let mut after = String::with_capacity(before.len());
    let mut end = 0;
    let mut replaced = 0;
    for (start, matched) in before.match_indices(&*old) {
        let split_crlf = matched.starts_with('\n') && before[end..start].ends_with('\r');
        after.push_str(&before[end..start - usize::from(split_crlf)]);
        after.push_str(if split_crlf || pure_crlf || rewrite_old {
            &crlf_new
        } else {
            &args.new
        });
        end = start + matched.len();
        replaced += 1;
    }
    after.push_str(&before[end..]);
    atomic_write(&t.path, after.as_bytes())
        .await
        .map_err(|err| io(&t.subject, err))?;
    Ok(Output {
        text: format!("edited {} ({replaced} replaced)", t.subject),
        file: mtime(&t.path).map(|m| (t.path.clone(), m)),
        change: Some(Change {
            path: t.path,
            before: Some(before.into_bytes()),
            after,
        }),
        ..Output::default()
    })
}

fn near(file: &str, old: &str, new: &str) -> String {
    if !new.trim().is_empty() && file.contains(new) {
        return "; the file already contains the new text, so the change may already be applied"
            .into();
    }
    let lines: Vec<&str> = file.lines().collect();
    let olds: Vec<&str> = old.lines().collect();
    let cut = |l: &str| l.chars().take(200).collect::<String>();
    let Some((k, anchor)) = olds
        .iter()
        .enumerate()
        .max_by_key(|(_, l)| l.trim().chars().count())
        .filter(|(_, l)| !l.trim().is_empty())
    else {
        return String::new();
    };
    let anchor = cut(anchor.trim());
    let best = lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let r = similar::TextDiff::from_chars(anchor.as_str(), cut(l.trim()).as_str()).ratio();
            (i, r)
        })
        .fold(None, |b: Option<(usize, f32)>, c| match b {
            Some(b) if b.1 >= c.1 => Some(b),
            _ => Some(c),
        })
        .filter(|(_, r)| *r >= 0.5);
    let Some((i, _)) = best else {
        return String::new();
    };
    let from = i.saturating_sub(k);
    let to = (from + olds.len().min(NEAR_LINES)).min(lines.len());
    let shown: Vec<String> = (from..to)
        .map(|j| format!("{}\t{}", j + 1, cut(lines[j])))
        .collect();
    format!("; closest lines:\n{}", shown.join("\n"))
}

fn resolve_write(ctx: &Ctx, path: &str) -> Result<Target, Error> {
    let t = resolve(ctx, path)?;
    if ctx.confine_writes {
        let unresolved = t
            .path
            .components()
            .any(|c| matches!(c, Component::ParentDir))
            || std::fs::symlink_metadata(&t.path).is_ok_and(|m| m.is_symlink());
        if t.outside || unresolved {
            let root = follow_path(&ctx.root)?;
            return Err(Error::Failed(format!(
                "write outside worktree {} is not allowed; edit files inside your worktree",
                subject(&root)
            )));
        }
    }
    regular(&t)?;
    Ok(t)
}

pub(crate) fn regular(t: &Target) -> Result<(), Error> {
    match std::fs::metadata(&t.path) {
        Ok(m) if !m.is_file() && !m.is_dir() => {
            Err(Error::Failed(format!("{}: not a regular file", t.subject)))
        }
        _ => Ok(()),
    }
}

fn unread(ctx: &Ctx, t: &Target) -> Result<(), Error> {
    match &ctx.read {
        Some(r) if !r.contains(&t.path) && t.path.exists() => Err(Error::Failed(format!(
            "{} has not been read in this session; read it first, then retry",
            t.subject
        ))),
        _ => Ok(()),
    }
}

pub(crate) struct Target {
    pub path: PathBuf,
    pub subject: String,
    pub outside: bool,
}

pub(crate) fn resolve(ctx: &Ctx, p: &str) -> Result<Target, Error> {
    let path = follow_path(&ctx.cwd.join(p))?;
    let root = follow_path(&ctx.root)?;
    Ok(match path.strip_prefix(&root) {
        Ok(rel) if rel.as_os_str().is_empty() => Target {
            subject: ".".into(),
            path,
            outside: false,
        },
        Ok(rel) => Target {
            subject: subject(rel),
            path,
            outside: false,
        },
        Err(_) => Target {
            subject: subject(&path),
            path,
            outside: true,
        },
    })
}

pub fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    if cfg!(windows)
        && let Some(s) = path.to_str()
    {
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(plain) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(plain);
        }
    }
    path
}

pub(crate) fn simplify_path(p: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = p.to_str() {
            if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{unc}"));
            }
            if let Some(plain) = s.strip_prefix(r"\\?\")
                && plain.len() < 248
            {
                return PathBuf::from(plain);
            }
        }
    }
    p.to_path_buf()
}

fn subject(p: &Path) -> String {
    let s = strip_windows_verbatim(p.to_path_buf())
        .display()
        .to_string();
    if cfg!(windows) {
        return s.replace('\\', "/");
    }
    s
}

pub fn follow_path(path: &Path) -> Result<PathBuf, Error> {
    follow(path, 40)
}

fn follow(abs: &Path, hops: u8) -> Result<PathBuf, Error> {
    let mut path = PathBuf::new();
    let mut parts = abs.components();
    while let Some(part) = parts.next() {
        if part == Component::ParentDir && path.metadata().is_ok_and(|m| !m.is_dir()) {
            path.push(part);
            path.extend(parts);
            return Ok(path);
        }
        path.push(part);
        match std::fs::canonicalize(&path) {
            Ok(found) => path = found,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if let Ok(to) = std::fs::read_link(&path) {
                    if hops == 0 {
                        return Err(Error::Denied("path symlink loop".into()));
                    }
                    let dir = path.parent().unwrap_or(Path::new("/"));
                    path = follow(&dir.join(to), hops - 1)?;
                } else if part == Component::ParentDir {
                    path.pop();
                    path.pop();
                }
            }
            Err(_) => {
                path.extend(parts);
                break;
            }
        }
    }
    Ok(path)
}

pub(crate) fn io(subject: &str, err: std::io::Error) -> Error {
    Error::Failed(format!("{subject}: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_staging_preserves_targets_and_cleans_up() -> std::io::Result<()> {
        for existing in [false, true] {
            for commit_failure in [false, true] {
                let dir = tempfile::tempdir()?;
                let path = dir.path().join("target");
                if existing {
                    std::fs::write(&path, "original")?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o751))?;
                    }
                }
                let result = stage_write(&path, |file| {
                    assert_eq!(file.path().parent(), path.parent());
                    file.write_all(b"partial")?;
                    if commit_failure {
                        std::fs::remove_file(file.path())
                    } else {
                        Err(std::io::Error::other("injected partial write failure"))
                    }
                });
                assert!(result.is_err());
                if existing {
                    assert_eq!(std::fs::read(&path)?, b"original");
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        assert_eq!(
                            std::fs::metadata(&path)?.permissions().mode() & 0o777,
                            0o751
                        );
                    }
                } else {
                    assert!(!path.exists());
                }
                assert_eq!(
                    std::fs::read_dir(dir.path())?.count(),
                    usize::from(existing)
                );
            }
        }
        Ok(())
    }

    #[test]
    fn new_file_does_not_clobber_a_destination_created_during_staging() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("target");
        let result = stage_write(&path, |file| {
            file.write_all(b"replacement")?;
            std::fs::write(&path, "created meanwhile")
        });
        assert!(matches!(result, Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists));
        assert_eq!(std::fs::read(&path)?, b"created meanwhile");
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn bounded_line_read_caps_buffer_and_discards_remainder() -> std::io::Result<()> {
        let mut raw = vec![b'a'; 256 * 1024];
        raw.extend_from_slice(b"\nsecond line\r\n");
        let mut reader = tokio::io::BufReader::new(raw.as_slice());
        let mut buf = Vec::new();
        assert!(read_line_bounded(&mut reader, &mut buf, LINE_CAP).await?);
        assert_eq!(buf.len(), LINE_CAP);
        assert!(
            buf.capacity() <= LINE_CAP * 2,
            "buffer grew past cap: {}",
            buf.capacity()
        );
        assert!(read_line_bounded(&mut reader, &mut buf, LINE_CAP).await?);
        assert_eq!(buf, b"second line\r\n");
        assert!(!read_line_bounded(&mut reader, &mut buf, LINE_CAP).await?);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn follow_path_rejects_dangling_symlink_loops() -> std::io::Result<()> {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        symlink("missing/../loop", root.join("loop"))?;
        symlink("missing_target", root.join("dangling"))?;
        assert!(matches!(
            follow_path(&root.join("loop")),
            Err(Error::Denied(_))
        ));
        assert_eq!(
            follow_path(&root.join("dangling")).ok(),
            Some(root.join("missing_target"))
        );
        Ok(())
    }
}
