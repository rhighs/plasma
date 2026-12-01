use std::ffi::OsStr;
use std::path::{Path, PathBuf};

pub(crate) enum Resolved {
    Exe(PathBuf),
    Shim(PathBuf),
}

fn is_shim(p: &Path) -> bool {
    p.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

fn classify(p: PathBuf) -> Resolved {
    if is_shim(&p) {
        Resolved::Shim(p)
    } else {
        Resolved::Exe(p)
    }
}

pub(crate) fn resolve(prog: &str, path: &OsStr, pathext: &str) -> Option<Resolved> {
    let exts: Vec<&str> = pathext.split(';').filter(|e| !e.is_empty()).collect();
    let try_in = |dir: &Path| -> Option<PathBuf> {
        let base = dir.join(prog);
        let has_ext = Path::new(prog)
            .extension()
            .and_then(OsStr::to_str)
            .is_some_and(|e| {
                exts.iter()
                    .any(|x| x.trim_start_matches('.').eq_ignore_ascii_case(e))
            });
        if has_ext && base.is_file() {
            return Some(base);
        }
        exts.iter().find_map(|x| {
            let mut s = base.clone().into_os_string();
            s.push(x);
            let p = PathBuf::from(s);
            p.is_file().then_some(p)
        })
    };
    if prog.contains(['/', '\\']) {
        return try_in(Path::new("")).map(classify);
    }
    std::env::split_paths(path)
        .find_map(|d| try_in(&d))
        .map(classify)
}

#[cfg(windows)]
fn resolve_in(
    prog: &str,
    path: &std::ffi::OsStr,
    pathext: &str,
    cwd: &Path,
) -> Option<Resolved> {
    if prog.contains(['/', '\\']) && !Path::new(prog).is_absolute() {
        let joined = cwd.join(prog);
        if let Some(found) = resolve(&joined.to_string_lossy(), path, pathext) {
            return Some(found);
        }
    }
    resolve(prog, path, pathext)
}

pub(crate) fn cmd_line(shim: &Path, args: &[String]) -> Result<String, String> {
    let mut line = String::from("\"");
    let parts = std::iter::once(shim.to_string_lossy().into_owned()).chain(args.iter().cloned());
    for (i, a) in parts.enumerate() {
        if a.contains(['"', '%', '\r', '\n', '\0']) {
            return Err(format!("argument {a:?} cannot be passed through cmd"));
        }
        if i > 0 {
            line.push(' ');
        }
        line.push('"');
        line.push_str(&a);
        let trailing_slashes = a.bytes().rev().take_while(|&b| b == b'\\').count();
        for _ in 0..trailing_slashes {
            line.push('\\');
        }
        line.push('"');
    }
    line.push('"');
    Ok(line)
}

#[cfg(windows)]
pub(crate) fn command(
    prog: &str,
    args: &[String],
    env: &[(String, String)],
    cwd: &Path,
) -> Result<tokio::process::Command, String> {
    let path = env
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
        .map(|(_, v)| std::ffi::OsString::from(v))
        .or_else(|| std::env::var_os("PATH"))
        .unwrap_or_default();
    let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    match resolve_in(prog, &path, &pathext, cwd) {
        Some(Resolved::Shim(p)) => {
            let mut c = tokio::process::Command::new("cmd");
            c.args(["/D", "/S", "/C"]).raw_arg(cmd_line(&p, args)?);
            Ok(c)
        }
        Some(Resolved::Exe(p)) => {
            let mut c = tokio::process::Command::new(p);
            c.args(args);
            Ok(c)
        }
        None => {
            let mut c = tokio::process::Command::new(prog);
            c.args(args);
            Ok(c)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(d: &Path, n: &str) {
        std::fs::write(d.join(n), "").unwrap_or_default();
    }

    #[test]
    fn resolves_shims_by_pathext_in_path_order() -> Result<(), std::io::Error> {
        let (a, b) = (tempfile::tempdir()?, tempfile::tempdir()?);
        touch(a.path(), "tool.bat");
        touch(b.path(), "npx.cmd");
        touch(b.path(), "tool.exe");
        touch(b.path(), "node.exe");
        let path = std::env::join_paths([a.path(), b.path()]).unwrap_or_default();
        let ext = ".com;.exe;.bat;.cmd";
        assert!(
            matches!(resolve("npx", &path, ext), Some(Resolved::Shim(p)) if p == b.path().join("npx.cmd"))
        );
        assert!(matches!(
            resolve("npx.cmd", &path, ext),
            Some(Resolved::Shim(_))
        ));
        assert!(
            matches!(resolve("node", &path, ext), Some(Resolved::Exe(p)) if p == b.path().join("node.exe"))
        );
        assert!(
            matches!(resolve("tool", &path, ext), Some(Resolved::Shim(p)) if p == a.path().join("tool.bat"))
        );
        assert!(resolve("missing", &path, ext).is_none());
        Ok(())
    }

    #[test]
    fn cmd_line_quotes_args_doubles_trailing_backslashes_and_rejects_unsafe_chars() {
        let l = cmd_line(
            Path::new("C:\\a b\\npx.cmd"),
            &["-y".into(), "C:\\dir\\".into(), "two\\\\".into()],
        );
        assert_eq!(
            l.as_deref(),
            Ok("\"\"C:\\a b\\npx.cmd\" \"-y\" \"C:\\dir\\\\\" \"two\\\\\\\\\"\"")
        );
        for bad in ["say \"hi\"", "\"&calc&\"", "%PATH%", "a\nb", "a\rb", "a\0b"] {
            assert!(
                cmd_line(Path::new("x.cmd"), &[bad.into()]).is_err(),
                "{bad:?} should be rejected"
            );
        }
        assert!(cmd_line(Path::new("C:\\bad\"path\\x.cmd"), &[]).is_err());
    }
}
