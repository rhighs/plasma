use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use tokio::io::AsyncBufReadExt;

use crate::permission::check;
use crate::{Ctx, Error, Output, mtime};

const READ_LINES: usize = 2000;
const LINE_CHARS: usize = 2000;
const READ_BYTES: usize = 50 * 1024;

/// A file write, kept so the caller can project a diff or undo it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub path: PathBuf,
    pub before: Option<String>,
    pub after: String,
}

impl Change {
    pub fn patch(&self) -> String {
        let name = self.path.display().to_string();
        similar::TextDiff::from_lines(self.before.as_deref().unwrap_or(""), &self.after)
            .unified_diff()
            .header(&name, &name)
            .to_string()
    }
}

pub async fn restore(change: &Change) -> std::io::Result<()> {
    match &change.before {
        Some(before) => tokio::fs::write(&change.path, before).await,
        None => tokio::fs::remove_file(&change.path).await,
    }
}

#[derive(Deserialize)]
pub(crate) struct ReadArgs {
    path: String,
    offset: Option<usize>,
    limit: Option<usize>,
}

pub(crate) async fn read(args: ReadArgs, ctx: &Ctx) -> Result<Output, Error> {
    let t = resolve(ctx, &args.path);
    check(ctx, "read", &t.subject, t.outside).await?;
    let file = tokio::fs::File::open(&t.path)
        .await
        .map_err(|err| io(&t.subject, err))?;
    let seen = mtime(&t.path);
    let mut src = tokio::io::BufReader::new(file);
    if src
        .fill_buf()
        .await
        .map_err(|err| io(&t.subject, err))?
        .contains(&0)
    {
        return Err(Error::Failed(format!("{} is a binary file", t.subject)));
    }
    let start = args.offset.unwrap_or(1).max(1);
    let end = start.saturating_add(args.limit.unwrap_or(READ_LINES));
    let mut out = String::new();
    let mut buf = Vec::new();
    let mut n = 0;
    loop {
        buf.clear();
        let len = src
            .read_until(b'\n', &mut buf)
            .await
            .map_err(|err| io(&t.subject, err))?;
        if len == 0 {
            break;
        }
        n += 1;
        if n < start {
            continue;
        }
        if n >= end || out.len() >= READ_BYTES {
            out.push_str(&format!("(more lines; continue with offset {n})\n"));
            break;
        }
        let line = match buf.strip_suffix(b"\n") {
            Some(l) => l.strip_suffix(b"\r").unwrap_or(l),
            None => &buf,
        };
        let line = String::from_utf8_lossy(line);
        match line.char_indices().nth(LINE_CHARS) {
            Some((cut, _)) => out.push_str(&format!("{n}\t{}…\n", &line[..cut])),
            None => out.push_str(&format!("{n}\t{line}\n")),
        }
    }
    if out.is_empty() {
        out.push_str("(no lines in range)");
    }
    Ok(Output {
        text: out,
        file: seen.map(|m| (t.path, m)),
        ..Output::default()
    })
}

#[derive(Deserialize)]
pub(crate) struct WriteArgs {
    path: String,
    content: String,
}

pub(crate) async fn write(args: WriteArgs, ctx: &Ctx) -> Result<Output, Error> {
    let t = resolve(ctx, &args.path);
    unread(ctx, &t)?;
    check(ctx, "write", &t.subject, t.outside).await?;
    let before = tokio::fs::read_to_string(&t.path).await.ok();
    if let Some(parent) = t.path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| io(&t.subject, err))?;
    }
    tokio::fs::write(&t.path, &args.content)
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
        exit: None,
    })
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
    let t = resolve(ctx, &args.path);
    unread(ctx, &t)?;
    check(ctx, "edit", &t.subject, t.outside).await?;
    let before = tokio::fs::read_to_string(&t.path)
        .await
        .map_err(|err| io(&t.subject, err))?;
    let n = std::iter::successors(before.find(&args.old), |&i| {
        let next = i + before[i..].chars().next().map_or(1, char::len_utf8);
        before[next..].find(&args.old).map(|j| next + j)
    })
    .count();
    if n == 0 {
        return Err(Error::Failed(format!(
            "old text not found in {}",
            t.subject
        )));
    }
    if n > 1 && !args.all {
        return Err(Error::Failed(format!(
            "old text matches {n} places in {}; add surrounding context or set all",
            t.subject
        )));
    }
    let (after, n) = if args.all {
        (
            before.replace(&args.old, &args.new),
            before.matches(&args.old).count(),
        )
    } else {
        (before.replacen(&args.old, &args.new, 1), 1)
    };
    tokio::fs::write(&t.path, &after)
        .await
        .map_err(|err| io(&t.subject, err))?;
    Ok(Output {
        text: format!("edited {} ({n} replaced)", t.subject),
        file: mtime(&t.path).map(|m| (t.path.clone(), m)),
        change: Some(Change {
            path: t.path,
            before: Some(before),
            after,
        }),
        exit: None,
    })
}

/// With `ctx.read` set, an existing file must have been read first, so a
/// change is never made blind.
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

/// Resolves `p` against the cwd, following symlinks, so a link that leaves
/// the root is reported as outside. `subject` is relative to the root when
/// inside, absolute otherwise.
pub(crate) fn resolve(ctx: &Ctx, p: &str) -> Target {
    let path = real(&normalize(&ctx.cwd.join(p)));
    let root = real(&normalize(&ctx.root));
    match path.strip_prefix(&root) {
        Ok(rel) if rel.as_os_str().is_empty() => Target {
            subject: ".".into(),
            path,
            outside: false,
        },
        Ok(rel) => Target {
            subject: rel.display().to_string(),
            path,
            outside: false,
        },
        Err(_) => Target {
            subject: path.display().to_string(),
            path,
            outside: true,
        },
    }
}

fn normalize(p: &Path) -> PathBuf {
    p.components().fold(PathBuf::new(), |mut acc, c| {
        match c {
            Component::ParentDir => {
                acc.pop();
            }
            Component::CurDir => {}
            c => acc.push(c),
        }
        acc
    })
}

fn real(abs: &Path) -> PathBuf {
    follow(abs, 40)
}

/// Like `canonicalize`, but a missing tail is kept and a dangling symlink is
/// resolved to its target, so writing through it lands where the link points.
fn follow(abs: &Path, hops: u8) -> PathBuf {
    let mut base = abs.to_path_buf();
    let mut rest = Vec::new();
    loop {
        let found = match std::fs::canonicalize(&base) {
            Ok(found) => Some(found),
            Err(_) if hops > 0 => std::fs::read_link(&base).ok().map(|to| {
                let dir = base.parent().unwrap_or(Path::new("/"));
                follow(&normalize(&dir.join(to)), hops - 1)
            }),
            Err(_) => None,
        };
        if let Some(found) = found {
            return rest.iter().rev().fold(found, |acc, name| acc.join(name));
        }
        let (Some(name), Some(parent)) = (base.file_name(), base.parent()) else {
            return abs.to_path_buf();
        };
        rest.push(name.to_os_string());
        base = parent.to_path_buf();
    }
}

pub(crate) fn io(subject: &str, err: std::io::Error) -> Error {
    Error::Failed(format!("{subject}: {err}"))
}
