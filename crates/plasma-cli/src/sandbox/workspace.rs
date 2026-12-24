use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use plasma_tools::docker::Runner;
use plasma_tools::private as secure;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
use unix::{CreatedDirs, Dir, command, move_new, open_dir, parent, read_blob, set_mode};
#[cfg(windows)]
use windows::{CreatedDirs, Dir, command, move_new, open_dir, parent, read_blob, set_mode};

const MAX: usize = 64 << 20;
const COUNT: usize = 8192;
const BASE: &str = "baseline.v1";
const HEADER: &[u8] = b"Plasma workspace preimages v1: ";
type Result<T> = std::result::Result<T, String>;
type Tree = BTreeMap<String, Blob>;

#[derive(Debug, PartialEq, Eq)]
struct Blob {
    exec: bool,
    data: Vec<u8>,
}

pub struct Manifest {
    root: Option<PathBuf>,
    selected: BTreeSet<String>,
    tree: Tree,
}

impl Manifest {
    pub fn len(&self) -> usize {
        self.tree.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tree.is_empty()
    }
}

pub fn strip_header(bytes: &[u8]) -> &[u8] {
    if let Some(rest) = bytes.strip_prefix(HEADER)
        && let Some(end) = rest.iter().position(|&b| b == b'\n')
    {
        return &rest[end + 1..];
    }
    bytes
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn git(dir: &Path) -> Command {
    let mut c = command();
    c.env("LC_ALL", "C")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap_or(dir))
        .current_dir(dir)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.untrackedCache=false",
        ]);
    c
}

fn project_git(dir: &Path) -> Result<Command> {
    let root = dir
        .ancestors()
        .find(|p| p.join(".git").exists())
        .ok_or("Git worktree not found")?;
    let mut cmd = git(dir);
    cmd.env("GIT_CEILING_DIRECTORIES", root.parent().unwrap_or(root));
    Ok(cmd)
}

fn output(c: &mut Command) -> Result<Vec<u8>> {
    let o = c.output().map_err(err)?;
    if !o.status.success() {
        let stderr = String::from_utf8_lossy(&o.stderr);
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("Git failed ({})", o.status)
        } else {
            format!("Git failed: {detail}")
        });
    }
    Ok(o.stdout)
}

fn safe_path(name: &str) -> Result<()> {
    if name.len() > 4096
        || name.split('/').count() > 64
        || name.split('/').any(|p| {
            let l = p.to_ascii_lowercase();
            p.is_empty()
                || p.len() > 255
                || l == ".git"
                || l.starts_with("git~")
                || l.starts_with(".plasma-apply-")
                || p.ends_with(['.', ' '])
                || !p
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-+@ $()[],#!=".contains(&c))
        })
    {
        return Err(format!("unsafe or unsupported workspace path: {name:?}"));
    }
    Ok(())
}

fn layout<'a>(paths: impl Iterator<Item = &'a String>) -> Result<()> {
    let mut seen = BTreeMap::new();
    for path in paths {
        safe_path(path)?;
        let mut prefix = String::new();
        for part in path.split('/') {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(part);
            let shape = (prefix.clone(), prefix == *path);
            if seen
                .insert(prefix.to_ascii_lowercase(), shape.clone())
                .is_some_and(|old| old != shape)
            {
                return Err(format!(
                    "case collision or file/directory replacement: {prefix:?}"
                ));
            }
        }
    }
    Ok(())
}

fn project(root: &Path) -> Result<PathBuf> {
    let root = root.canonicalize().map_err(err)?;
    if output(project_git(&root)?.args(["rev-parse", "--is-inside-work-tree"]))? != b"true\n" {
        return Err("workspace source is not in a Git worktree".into());
    }
    Ok(root)
}

fn ignored(root: &Path, path: &str) -> Result<bool> {
    let mut c = project_git(root)?;
    c.env_remove("GIT_CONFIG_GLOBAL")
        .env_remove("GIT_CONFIG_NOSYSTEM");
    for key in [
        "HOME",
        "XDG_CONFIG_HOME",
        "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM",
        "GIT_CONFIG_SYSTEM",
    ] {
        if let Some(value) = std::env::var_os(key) {
            c.env(key, value);
        }
    }
    let o = c
        .args([
            "check-ignore",
            "--no-index",
            "-q",
            "--",
            &format!("./{path}"),
        ])
        .output()
        .map_err(err)?;
    match o.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(format!("cannot determine ignore status of {path:?}")),
    }
}

fn tracked(root: &Path, path: &str) -> Result<bool> {
    let out =
        output(project_git(root)?.args(["--literal-pathspecs", "ls-files", "-z", "--", path]))?;
    Ok(out.strip_suffix(&[0]) == Some(path.as_bytes()))
}

pub fn plan(root: &Path, includes: &[String]) -> Result<Manifest> {
    let root = project(root)?;
    let mut paths = BTreeSet::new();
    for entry in output(project_git(&root)?.args(["ls-files", "--stage", "-t", "-z"]))?
        .split(|&b| b == 0)
        .filter(|s| !s.is_empty())
    {
        let (stage, path) = std::str::from_utf8(entry)
            .map_err(err)?
            .split_once('\t')
            .ok_or("invalid Git index entry")?;
        if !(stage.starts_with("H 100644 ") || stage.starts_with("H 100755 "))
            || !stage.ends_with(" 0")
        {
            return Err(format!(
                "unsupported sparse, unmerged, link or submodule entry: {path:?}"
            ));
        }
        paths.insert(path.to_owned());
    }
    for path in includes {
        safe_path(path)?;
        if ignored(&root, path)? {
            return Err(format!("explicit include is ignored: {path:?}"));
        }
        paths.insert(path.clone());
    }
    if paths.len() > COUNT {
        return Err("workspace exceeds 8192 files".into());
    }
    layout(paths.iter())?;
    let dir = open_dir(&root).map_err(err)?;
    let mut tree = Tree::new();
    let mut remaining = MAX;
    for path in &paths {
        if let Some((b, _)) = read_blob(&dir, path, remaining)? {
            remaining -= b.data.len();
            tree.insert(path.clone(), b);
        } else if includes.contains(path) {
            return Err(format!("missing explicit include: {path:?}"));
        }
    }
    Ok(Manifest {
        root: Some(root),
        selected: paths,
        tree,
    })
}

fn encode(w: &mut impl Write, tree: &Tree) -> Result<()> {
    for (p, b) in tree {
        for s in [
            &(p.len() as u32).to_be_bytes()[..],
            p.as_bytes(),
            &[u8::from(b.exec)],
            &(b.data.len() as u64).to_be_bytes(),
            &b.data,
        ] {
            w.write_all(s).map_err(err)?;
        }
    }
    w.write_all(&[0; 4]).map_err(err)
}

fn fixed<const N: usize>(r: &mut impl Read) -> Result<[u8; N]> {
    let mut a = [0; N];
    r.read_exact(&mut a).map_err(err)?;
    Ok(a)
}

fn decode(r: &mut impl Read) -> Result<Tree> {
    let mut tree = Tree::new();
    let mut remaining = MAX;
    loop {
        let n = u32::from_be_bytes(fixed(r)?) as usize;
        if n == 0 {
            break;
        }
        if n > 4096 || tree.len() >= COUNT {
            return Err("oversized workspace manifest".into());
        }
        let mut path = vec![0; n];
        r.read_exact(&mut path).map_err(err)?;
        let p = String::from_utf8(path).map_err(err)?;
        safe_path(&p)?;
        let exec = match fixed::<1>(r)? {
            [0] => false,
            [1] => true,
            _ => return Err("invalid file mode".into()),
        };
        let n = u64::from_be_bytes(fixed(r)?);
        if n > remaining as u64 {
            return Err("workspace exceeds 64 MiB snapshot limit".into());
        }
        remaining -= n as usize;
        let mut data = vec![0; n as usize];
        r.read_exact(&mut data).map_err(err)?;
        if tree.insert(p, Blob { exec, data }).is_some() {
            return Err("duplicate workspace file".into());
        }
    }
    if r.read(&mut [0]).map_err(err)? != 0 {
        return Err("trailing workspace data".into());
    }
    layout(tree.keys())?;
    Ok(tree)
}

const IMPORT: &str = r#"
import os, sys, struct, subprocess
os.chdir('/workspace')
if os.listdir('.'): raise ValueError('workspace is not empty')
r=sys.stdin.buffer
while True:
    n,=struct.unpack('>I',r.read(4))
    if not n: break
    p=r.read(n).decode('ascii'); mode,length=struct.unpack('>BQ',r.read(9)); data=r.read(length)
    if len(data)!=length: raise EOFError()
    os.makedirs(os.path.dirname(p) or '.',exist_ok=True)
    with open(p,'xb') as f: f.write(data); os.fchmod(f.fileno(),0o755 if mode else 0o644)
git=['git','-c','core.hooksPath=/dev/null','-c','user.name=Sandbox','-c','user.email=sandbox@localhost']
for args in [['init','-q','--template='],['add','-f','--','.'],['commit','-qm','Initial workspace','--allow-empty','--no-gpg-sign']]: subprocess.run(git+args,check=True,stdout=subprocess.DEVNULL)
"#;
const EXPORT: &str = r#"
import errno, os, stat, struct, subprocess, sys, tempfile
w=sys.stdout.buffer
os.chdir('/workspace')
def refuse(why,p): sys.exit('%s: %s'%(why,ascii(os.fsdecode(p))))
def path(directory,name): return os.fsencode(os.path.relpath(os.path.join(directory,name)))
selected=set(sys.stdin.buffer.read().split(b'\0'))
# A fresh empty index honors worktree ignore files but never consults agent-controlled .git.
with tempfile.TemporaryDirectory() as repo:
    env={'PATH':'/usr/bin:/bin','GIT_CONFIG_NOSYSTEM':'1','GIT_CONFIG_GLOBAL':'/dev/null'}
    subprocess.run(['git','init','-q','--bare','--template=',repo],cwd=repo,env=env,check=True)
    files=subprocess.check_output(['git','--git-dir='+repo,'--work-tree=.','ls-files','--others','--exclude-standard','-z'],env=env)
    selected.update(files.split(b'\0'))
needed=set()
for p in selected:
    p=p.rstrip(b'/')
    while p and p not in needed: needed.add(p); p=os.path.dirname(p)
for directory,dirs,files,fd in os.fwalk('.',follow_symlinks=False,onerror=lambda e: (_ for _ in ()).throw(e)):
    for name in dirs[:]:
        p=path(directory,name)
        if name.lower()=='.git': owner,why=os.path.dirname(p) or p,'nested Git repository'
        elif not stat.S_ISDIR(os.stat(name,dir_fd=fd,follow_symlinks=False).st_mode): owner,why=p,'linked folder'
        elif not os.access(name,os.R_OK|os.X_OK,dir_fd=fd): refuse('unreadable folder',p)
        else: continue
        if owner in needed: refuse(why,p)
        dirs.remove(name)
    for name in sorted(files):
        if directory=='.' and name=='.git': continue
        p=path(directory,name)
        if p not in selected: continue
        try: h=os.open(name,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK,dir_fd=fd)
        except OSError as e: refuse('linked file' if e.errno==errno.ELOOP else e.strerror,p)
        with os.fdopen(h,'rb') as f:
            s=os.fstat(f.fileno()); n=s.st_size
            if not stat.S_ISREG(s.st_mode) or s.st_nlink!=1 or s.st_mode&0o7000: refuse('unsupported file type, hard link or mode',p)
            w.write(struct.pack('>I',len(p))+p+struct.pack('>BQ',bool(s.st_mode&0o100),n))
            while n:
                b=f.read(min(n,65536))
                if not b: refuse('file shrank during export',p)
                w.write(b); n-=len(b)
            if f.read(1): refuse('file grew during export',p)
w.write(bytes(4))
"#;

fn helper(r: &Runner, script: &str) -> Command {
    let mut c = r.cmd();
    c.args([
        "exec",
        "-i",
        "--user",
        "1000:1000",
        "--workdir",
        "/workspace",
        &r.container,
        "python3",
        "-I",
        "-S",
        "-c",
        script,
    ])
    .stderr(Stdio::null());
    c
}

pub fn empty() -> Manifest {
    Manifest {
        root: None,
        selected: BTreeSet::new(),
        tree: Tree::new(),
    }
}

pub fn import(manifest: &Manifest, runner: &Runner, state_dir: &Path) -> Result<()> {
    let state = state_dir.canonicalize().map_err(err)?;
    if let Some(root) = &manifest.root
        && (root.canonicalize().map_err(err)? != *root
            || state.starts_with(root)
            || root.starts_with(&state))
    {
        return Err("invalid private workspace state directory or source root".into());
    }
    if !secure::check_dir(&state, true) {
        return Err("invalid private workspace state directory or source root".into());
    }
    runner.validate()?;
    let mut selected = tempfile::NamedTempFile::new_in(&state).map_err(err)?;
    for p in &manifest.selected {
        selected
            .write_all(p.as_bytes())
            .and_then(|_| selected.write_all(&[0]))
            .map_err(err)?;
    }
    selected
        .persist_noclobber(state.join("selected.v1"))
        .map_err(err)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&state).map_err(err)?;
    encode(tmp.as_file_mut(), &manifest.tree)?;
    let base = state.join(BASE);
    tmp.persist_noclobber(&base).map_err(err)?;
    let s = helper(runner, IMPORT)
        .stdin(File::open(base).map_err(err)?)
        .stdout(Stdio::null())
        .status()
        .map_err(err)?;
    if !s.success() {
        return Err(format!(
            "sandbox snapshot import failed ({s}); requires an empty writable /workspace"
        ));
    }
    Ok(())
}

fn export(r: &Runner, names: File) -> Result<Tree> {
    r.validate()?;
    receive(helper(r, EXPORT).stdin(names))
}

fn receive(cmd: &mut Command) -> Result<Tree> {
    let mut log = tempfile::tempfile().map_err(err)?;
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(log.try_clone().map_err(err)?)
        .spawn()
        .map_err(err)?;
    let mut out = child.stdout.take().ok_or("missing snapshot pipe")?;
    let result = decode(&mut out);
    if result.is_err() {
        let _ = child.kill();
    }
    let s = child.wait().map_err(err)?;
    if s.success() {
        return result;
    }
    let mut text = Vec::new();
    std::io::Seek::rewind(&mut log)
        .and_then(|_| log.read_to_end(&mut text))
        .map_err(err)?;
    let detail = s
        .code()
        .and_then(|_| last_line(&text))
        .or(result.err())
        .unwrap_or_else(|| "interrupted transfer".into());
    Err(format!("sandbox export failed ({s}): {detail}"))
}

fn last_line(text: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(text);
    let line = text.lines().map(str::trim).rfind(|l| !l.is_empty())?;
    Some(line.replace(char::is_control, "?"))
}

fn materialize(dir: &Path, path: &str, b: &Blob) -> Result<()> {
    let p = dir.join(path);
    fs::create_dir_all(p.parent().ok_or("missing parent")?).map_err(err)?;
    let mut f = File::create_new(p).map_err(err)?;
    f.write_all(&b.data).map_err(err)?;
    set_mode(&f, if b.exec { 0o755 } else { 0o644 }).map_err(err)
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Stamp {
    executable: bool,
    sha256: String,
}
fn stamp(b: &Blob) -> Stamp {
    Stamp {
        executable: b.exec,
        sha256: crate::hex_lower(&Sha256::digest(&b.data)),
    }
}
type Changes = BTreeMap<String, (Option<Stamp>, Option<Stamp>)>;

fn diff(a: &Tree, b: &Tree) -> Result<Vec<u8>> {
    let names: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    layout(names.iter().copied())?;
    let tmp = secure::tempdir("plasma-").map_err(err)?;
    let left = tmp.path().join("a");
    let right = tmp.path().join("b");
    fs::create_dir(&left)
        .and_then(|_| fs::create_dir(&right))
        .map_err(err)?;
    let mut changes = Changes::new();
    for p in names {
        let x = a.get(p);
        let y = b.get(p);
        if x == y {
            continue;
        }
        if let Some(v) = x {
            materialize(&left, p, v)?
        }
        if let Some(v) = y {
            materialize(&right, p, v)?
        }
        changes.insert(p.clone(), (x.map(stamp), y.map(stamp)));
    }
    if changes.is_empty() {
        return Ok(vec![]);
    }
    let o = git(tmp.path())
        .args([
            "diff",
            "--no-index",
            "--no-prefix",
            "--binary",
            "--full-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--",
            "a",
            "b",
        ])
        .output()
        .map_err(err)?;
    if o.status.code() != Some(1) || o.stdout.is_empty() {
        return Err("cannot generate workspace diff".into());
    }
    let mut out = HEADER.to_vec();
    serde_json::to_writer(&mut out, &changes).map_err(err)?;
    out.push(b'\n');
    out.extend_from_slice(&o.stdout);
    Ok(out)
}

pub fn patch(runner: &Runner, state_dir: &Path) -> Result<Vec<u8>> {
    let before = decode(&mut File::open(state_dir.join(BASE)).map_err(err)?)?;
    diff(
        &before,
        &export(
            runner,
            File::open(state_dir.join("selected.v1")).map_err(err)?,
        )?,
    )
}

pub fn apply(root: &Path, bytes: &[u8]) -> Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let root = project(root)?;
    let dir = open_dir(&root).map_err(err)?;
    let bytes = bytes
        .strip_prefix(HEADER)
        .ok_or("missing workspace conflict checks")?;
    let end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .ok_or("missing workspace patch")?;
    let changes: Changes = serde_json::from_slice(&bytes[..end]).map_err(err)?;
    if changes.is_empty() || changes.len() > COUNT * 2 {
        return Err("invalid workspace change count".into());
    }
    layout(changes.keys())?;
    let tmp = secure::tempdir("plasma-").map_err(err)?;
    let mut remaining = MAX;
    let mut permissions = BTreeMap::new();
    for (p, (old, new)) in &changes {
        let current = read_blob(&dir, p, remaining)?;
        if old.as_ref() != current.as_ref().map(|(b, _)| stamp(b)).as_ref() {
            return Err(format!(
                "workspace conflict: host {p:?} differs from the imported snapshot"
            ));
        }
        if let Some((b, mode)) = current {
            remaining -= b.data.len();
            materialize(tmp.path(), p, &b)?;
            permissions.insert(p.as_str(), mode);
        } else if new.is_none() || (ignored(&root, p)? && !tracked(&root, p)?) {
            return Err(format!("refusing missing or ignored destination: {p:?}"));
        }
    }
    let mut input = tempfile::tempfile().map_err(err)?;
    input.write_all(&bytes[end + 1..]).map_err(err)?;
    std::io::Seek::rewind(&mut input).map_err(err)?;
    output(
        git(tmp.path())
            .args(["apply", "--whitespace=nowarn", "--binary", "-"])
            .stdin(input),
    )?;
    let scratch = open_dir(tmp.path()).map_err(err)?;
    let mut writes = Tree::new();
    remaining = MAX;
    for (p, (_, new)) in &changes {
        let result = read_blob(&scratch, p, remaining)?;
        if new.as_ref() != result.as_ref().map(|(b, _)| stamp(b)).as_ref() {
            return Err(format!("patch result does not match review for {p:?}"));
        }
        if let Some((b, _)) = result {
            remaining -= b.data.len();
            writes.insert(p.clone(), b);
        }
    }
    install(&root, &dir, &changes, &writes, &permissions, |_| Ok(()))
}

struct Entry<'a> {
    path: &'a str,
    dir: Dir,
    name: String,
    old: String,
    new: String,
    saved: bool,
    installed: bool,
}

fn install(
    root: &Path,
    dir: &Dir,
    changes: &Changes,
    writes: &Tree,
    modes: &BTreeMap<&str, u32>,
    mut before: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    let txn = secure::tempdir_in(root, ".plasma-apply-").map_err(err)?;
    let store = open_dir(txn.path()).map_err(err)?;
    fs::write(
        txn.path().join("changes.json"),
        serde_json::to_vec_pretty(changes).map_err(err)?,
    )
    .map_err(err)?;
    let mut created = CreatedDirs::default();
    let mut entries = Vec::new();
    for (i, (p, (old, _))) in changes.iter().enumerate() {
        let (dest, name) = parent(dir, p, writes.contains_key(p).then_some(&mut created))?
            .ok_or("destination parent disappeared")?;
        let e = Entry {
            path: p,
            dir: dest,
            name,
            old: format!("{i}.original"),
            new: format!("{i}.replacement"),
            saved: false,
            installed: false,
        };
        if let Some(b) = writes.get(p) {
            let perms = modes.get(p.as_str()).copied().unwrap_or(0o644);
            let perms = if old.as_ref().is_some_and(|s| s.executable == b.exec) {
                perms
            } else if b.exec {
                perms | 0o100 | ((perms & 0o044) >> 2)
            } else {
                perms & !0o111
            };
            let mut f = File::create_new(txn.path().join(&e.new)).map_err(err)?;
            f.write_all(&b.data)
                .and_then(|_| set_mode(&f, perms))
                .map_err(err)?;
        }
        entries.push(e);
    }
    let result = (|| {
        for (i, e) in entries.iter_mut().enumerate() {
            before(i)?;
            let (old, new) = &changes[e.path];
            if let Some(expected) = old {
                move_new(&e.dir, &e.name, &store, &e.old)?;
                e.saved = true;
                let (actual, mode) = read_blob(&store, &e.old, MAX)?.ok_or("original vanished")?;
                if &stamp(&actual) != expected || modes.get(e.path) != Some(&mode) {
                    return Err(format!("workspace conflict during apply: {:?}", e.path));
                }
            }
            if new.is_some() {
                move_new(&store, &e.new, &e.dir, &e.name)?;
                e.installed = true;
            }
        }
        Ok(())
    })();
    if let Err(failure) = result {
        let mut recovery = Vec::new();
        for e in entries.iter_mut().rev() {
            if e.installed {
                let rollback: Result<()> = (|| {
                    move_new(&e.dir, &e.name, &store, &e.new)?;
                    if read_blob(&store, &e.new, MAX)?
                        .as_ref()
                        .map(|(b, _)| stamp(b))
                        != changes[e.path].1
                    {
                        move_new(&store, &e.new, &e.dir, &e.name)?;
                        return Err("destination changed after install".into());
                    }
                    Ok(())
                })();
                if let Err(reason) = rollback {
                    recovery.push(format!("{:?}: {reason}", e.path));
                    continue;
                }
            }
            if e.saved
                && let Err(reason) = move_new(&store, &e.old, &e.dir, &e.name)
            {
                recovery.push(format!("{:?}: {reason}", e.path));
            }
        }
        if !recovery.is_empty() {
            return Err(format!(
                "{failure}; incomplete rollback: {}; originals retained at {} (numbered by sorted path in changes.json)",
                recovery.join("; "),
                txn.keep().display()
            ));
        }
        return Err(failure);
    }
    created.keep();
    Ok(())
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, symlink};

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        output(git(d.path()).args(["init", "-q", "--template="])).unwrap();
        d
    }
    fn add(dir: &Path) {
        output(git(dir).args(["add", "-A"])).unwrap();
    }
    fn blob(data: &[u8], exec: bool) -> Blob {
        Blob {
            exec,
            data: data.into(),
        }
    }

    #[test]
    fn nested_workspace_uses_only_files_below_the_launch_directory() {
        let repo = repo();
        let dir = repo.path().join("nested");
        fs::create_dir(&dir).unwrap();
        fs::write(repo.path().join("outside"), "unchanged").unwrap();
        fs::write(dir.join("note"), "before").unwrap();
        add(repo.path());
        let snapshot = plan(&dir, &[]).unwrap();
        assert_eq!(snapshot.tree.keys().collect::<Vec<_>>(), ["note"]);
        let after = Tree::from([("note".into(), blob(b"after", false))]);
        apply(&dir, &diff(&snapshot.tree, &after).unwrap()).unwrap();
        assert_eq!(fs::read(dir.join("note")).unwrap(), b"after");
        assert_eq!(fs::read(repo.path().join("outside")).unwrap(), b"unchanged");
    }

    #[test]
    fn dirty_snapshot_and_checked_apply_preserve_binary_modes_deletes_and_index() {
        let d = repo();
        let root = d.path();
        let path = |p: &str| root.join(p);
        fs::write(path("dirty"), "staged").unwrap();
        fs::write(path("gone"), "removed").unwrap();
        fs::write(path("deleted-before-import"), "removed").unwrap();
        fs::write(path("mode only"), "x").unwrap();
        add(root);
        fs::remove_file(path("deleted-before-import")).unwrap();
        fs::write(path("dirty"), "unstaged").unwrap();
        fs::write(path("private"), "secret").unwrap();
        fs::write(path("chosen"), [0, 128, 255]).unwrap();
        let original_index = fs::read(path(".git/index")).unwrap();
        let before = plan(root, &["chosen".into()]).unwrap();
        assert_eq!(
            before.tree.keys().collect::<Vec<_>>(),
            ["chosen", "dirty", "gone", "mode only"]
        );
        assert_eq!(before.tree["dirty"].data, b"unstaged");
        let after = Tree::from([
            ("chosen".into(), blob(&[0, 255, 1], false)),
            ("dirty".into(), blob(b"updated\n", false)),
            ("mode only".into(), blob(b"x", true)),
            ("dir/new".into(), blob(b"", false)),
        ]);
        let bytes = diff(&before.tree, &after).unwrap();
        assert!(String::from_utf8_lossy(&bytes).contains("GIT binary patch"));
        fs::write(path("gone"), "concurrent edit").unwrap();
        assert!(apply(root, &bytes).is_err());
        assert_eq!(fs::read(path("dirty")).unwrap(), b"unstaged");
        fs::write(path("gone"), "removed").unwrap();
        apply(root, &bytes).unwrap();
        assert!(!path("gone").exists());
        assert_eq!(fs::read(path("chosen")).unwrap(), [0, 255, 1]);
        assert_eq!(fs::read(path("private")).unwrap(), b"secret");
        assert_ne!(path("mode only").metadata().unwrap().mode() & 0o100, 0);
        assert!(path("dir/new").is_file());
        assert_eq!(fs::read(path(".git/index")).unwrap(), original_index);
    }

    #[test]
    fn refuses_ignored_escaping_linked_special_and_nested_paths() {
        let d = repo();
        let root = d.path();
        let other = repo();
        fs::write(root.join(".gitignore"), "secret\n").unwrap();
        fs::write(root.join("secret"), "private").unwrap();
        symlink(other.path(), root.join("link")).unwrap();
        fs::hard_link(root.join("secret"), root.join("alias")).unwrap();
        for p in [
            "secret",
            "alias",
            "link",
            "link/out",
            "../escape",
            "/abs",
            ".GiT/config",
            "a//b",
            "missing",
        ] {
            assert!(plan(root, &[p.into()]).is_err(), "{p}");
        }
        fs::create_dir(root.join("nested")).unwrap();
        fs::write(root.join("nested/.git"), "gitdir: somewhere").unwrap();
        fs::write(root.join("nested/file"), "x").unwrap();
        assert!(plan(root, &["nested/file".into()]).is_err());
        let added = Tree::from([("link/out".into(), blob(b"x", false))]);
        assert!(apply(root, &diff(&Tree::new(), &added).unwrap()).is_err());
        assert!(!other.path().join("out").exists());
    }

    #[test]
    fn actual_second_file_change_rolls_back_first_file() {
        let d = repo();
        let root = d.path();
        let dir = File::open(root).unwrap();
        let old = blob(b"old", false);
        let new = blob(b"new", false);
        let changes: Changes = ["a", "b"]
            .into_iter()
            .map(|p| (p.into(), (Some(stamp(&old)), Some(stamp(&new)))))
            .collect();
        let mut writes = Tree::new();
        let mut perms = BTreeMap::new();
        for p in changes.keys() {
            materialize(root, p, &old).unwrap();
            writes.insert(p.clone(), blob(b"new", false));
            perms.insert(p.as_str(), 0o644);
        }
        let result = install(root, &dir, &changes, &writes, &perms, |i| {
            if i == 1 {
                assert_eq!(fs::read(root.join("a")).unwrap(), b"new");
                fs::write(root.join("b"), "outside edit").unwrap()
            }
            Ok(())
        });
        assert!(result.unwrap_err().contains("conflict"));
        assert_eq!(fs::read(root.join("a")).unwrap(), b"old");
        assert_eq!(fs::read(root.join("b")).unwrap(), b"outside edit");
    }

    fn export_from(root: &Path, selected: &[&str]) -> Result<Tree> {
        let mut names = tempfile::tempfile().unwrap();
        for p in selected {
            names.write_all(p.as_bytes()).unwrap();
            names.write_all(&[0]).unwrap();
        }
        std::io::Seek::rewind(&mut names).unwrap();
        let script = EXPORT.replace("/workspace", root.to_str().unwrap());
        receive(
            Command::new("python3")
                .args(["-I", "-S", "-c", &script])
                .stdin(names),
        )
    }

    #[test]
    fn export_skips_ignored_links_and_nested_repositories() {
        let d = repo();
        let root = d.path();
        fs::write(root.join(".gitignore"), ".venv/\nnode_modules/\nvendor/\n").unwrap();
        fs::write(root.join("note"), "after").unwrap();
        for dir in [".venv/lib", "node_modules/.pnpm/a", "node_modules/.bin"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("node_modules/.pnpm/a/cli"), "x").unwrap();
        symlink("lib", root.join(".venv/lib64")).unwrap();
        symlink(".pnpm/a", root.join("node_modules/a")).unwrap();
        symlink("../a/cli", root.join("node_modules/.bin/a")).unwrap();
        fs::create_dir_all(root.join("vendor/dep")).unwrap();
        output(git(&root.join("vendor/dep")).args(["init", "-q", "--template="])).unwrap();
        let tree = export_from(root, &[".gitignore", "note"]).unwrap();
        assert_eq!(tree.keys().collect::<Vec<_>>(), [".gitignore", "note"]);
        assert_eq!(tree["note"], blob(b"after", false));
    }

    #[test]
    fn export_refuses_selected_links_and_nested_repositories_by_path() {
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("file"), "private").unwrap();
        for (link, target, selected, named) in [
            ("src/link", "", "note", r"linked folder: 'src/link'"),
            ("src/dir", "", "src/dir/file", r"linked folder: 'src/dir'"),
            (
                "node_modules/pkg",
                "",
                "node_modules/pkg/file",
                r"linked folder: 'node_modules/pkg'",
            ),
            (
                "src/a\u{1b}é",
                "file",
                "note",
                r"linked file: 'src/a\x1b\xe9'",
            ),
            (
                "src/dep/.git",
                "",
                "note",
                r"nested Git repository: 'src/dep/.git'",
            ),
        ] {
            let d = repo();
            let root = d.path();
            fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
            fs::write(root.join("note"), "x").unwrap();
            let link = root.join(link);
            fs::create_dir_all(link.parent().unwrap()).unwrap();
            if link.ends_with(".git") {
                output(git(link.parent().unwrap()).args(["init", "-q", "--template="])).unwrap();
            } else {
                symlink(other.path().join(target), &link).unwrap();
            }
            let failure = export_from(root, &[selected]).unwrap_err();
            assert_eq!(
                failure,
                format!("sandbox export failed (exit status: 1): {named}")
            );
        }
    }

    #[test]
    fn export_failure_reports_last_clean_stderr_line_or_decode_error() {
        for (script, detail) in [
            (
                r"printf 'first\nlast \033[31mline\n\n' >&2; exit 3",
                "(exit status: 3): last ?[31mline",
            ),
            (
                r"echo warning >&2; printf '\377\377\377\377'; exec sleep 60",
                "): oversized workspace manifest",
            ),
        ] {
            let failure = receive(Command::new("sh").args(["-c", script])).unwrap_err();
            assert!(failure.starts_with("sandbox export failed ("), "{failure}");
            assert!(failure.ends_with(detail), "{failure}");
        }
    }

    #[test]
    fn stream_requires_safe_names_complete_sentinel_and_unique_paths() {
        let data = Tree::from([("d/f".into(), blob(&[0, 1, 255], true))]);
        let mut bytes = Vec::new();
        encode(&mut bytes, &data).unwrap();
        assert_eq!(decode(&mut &bytes[..]).unwrap(), data);
        let mut twice = bytes[..bytes.len() - 4].to_vec();
        twice.extend(&bytes);
        assert!(decode(&mut &twice[..]).is_err());
        for end in [0, 5, bytes.len() - 1] {
            assert!(decode(&mut &bytes[..end]).is_err());
        }
        bytes[4..7].copy_from_slice(b"../");
        assert!(decode(&mut &bytes[..]).is_err());
    }
}
