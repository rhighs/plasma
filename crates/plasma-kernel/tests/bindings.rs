use std::path::PathBuf;

use plasma_kernel::Delivery;
use plasma_kernel::bindings::{self, Entry, find_layers};

type Test = Result<(), Box<dyn std::error::Error>>;

const FIXTURE: &str = r#"# my settings
model = "a/b"

# keep this note
[[rule]]
tool = "shell"
pattern = "ls*"
action = "allow"

[[aclp]]
name = "style"
url = "http://127.0.0.1:8787/aclp"
events = ["input.submitted"]
delivery = "request"

[[aclp]]
# audit everything finished
name = "audit"
url = "http://127.0.0.1:8788/aclp"
event = "tool.finished"
delivery = "notification"
enabled = false
"#;

fn entry(name: &str, events: &[&str], d: Delivery) -> Entry {
    let ev: Vec<String> = events.iter().map(|e| (*e).to_owned()).collect();
    Entry::new(name, "http://127.0.0.1:9/aclp", &ev, d)
}

#[test]
fn edits_keep_comments_and_unrelated_tables() -> Test {
    let dir = tempfile::tempdir()?;
    let f = dir.path().join("config.toml");
    std::fs::write(&f, FIXTURE)?;

    assert!(bindings::set_enabled(&f, "audit", true)?);
    let t = std::fs::read_to_string(&f)?;
    assert!(t.contains("# keep this note"));
    assert!(t.contains("# audit everything finished"));
    assert!(t.contains("enabled = true"));
    assert!(!t.contains("enabled = false"));

    assert!(bindings::set_enabled(&f, "style", false)?);
    let t = std::fs::read_to_string(&f)?;
    assert!(t.contains("name = \"style\"\nurl"), "{t}");
    assert_eq!(t.matches("enabled").count(), 2);

    let mut e = entry(
        "extra",
        &["tool.requested", "permission.requested"],
        Delivery::Request,
    );
    e.token_env = Some("EXTRA_TOKEN".into());
    bindings::append(&f, &e)?;
    let t = std::fs::read_to_string(&f)?;
    assert!(t.ends_with("token_env = \"EXTRA_TOKEN\"\n"));
    assert!(t.contains("events = [\"tool.requested\", \"permission.requested\"]"));

    assert!(bindings::remove(&f, "style")?);
    assert!(!bindings::remove(&f, "style")?);
    let t = std::fs::read_to_string(&f)?;
    assert!(!t.contains("name = \"style\""));
    assert!(t.contains("# my settings"));
    assert!(t.contains("[[rule]]"));
    assert!(t.contains("name = \"audit\""));
    assert!(t.contains("name = \"extra\""));
    Ok(())
}

#[test]
fn a_request_binding_needs_a_blocking_event_and_names_must_be_plain() {
    let f = PathBuf::from("/nonexistent/config.toml");
    let bad = entry("x", &["tool.finished"], Delivery::Request);
    assert!(bindings::append(&f, &bad).is_err_and(|e| e.contains("blocking boundary")));
    let bad = entry("a b", &["input.submitted"], Delivery::Request);
    assert!(bindings::append(&f, &bad).is_err_and(|e| e.contains("may only use")));
    let bad = entry("x", &["no.such.event"], Delivery::Notification);
    assert!(bindings::append(&f, &bad).is_err_and(|e| e.contains("does not emit")));
}

#[test]
fn layers_override_by_name_and_untrusted_projects_do_not_apply() -> Test {
    let root = tempfile::tempdir()?;
    let global = root.path().join("home");
    let project = root.path().join("proj");
    std::fs::create_dir_all(&global)?;
    std::fs::create_dir_all(project.join(".plasma"))?;
    std::fs::write(
        global.join("config.toml"),
        "[[aclp]]\nname = \"a\"\nurl = \"http://127.0.0.1:1/x\"\nevents = [\"input.submitted\"]\n\n[[aclp]]\nname = \"b\"\nurl = \"http://127.0.0.1:2/x\"\nevents = [\"model.requested\"]\n",
    )?;
    std::fs::write(
        project.join(".plasma/config.toml"),
        "[[aclp]]\nname = \"a\"\nurl = \"http://127.0.0.1:3/x\"\nevents = [\"input.submitted\"]\nenabled = false\n\n[[aclp]]\nname = \"c\"\nurl = \"http://127.0.0.1:4/x\"\nevents = [\"tool.requested\"]\ntoken_env = \"C_TOKEN\"\n",
    )?;
    let layers = [global.clone(), project.join(".plasma")];

    let found = find_layers(&layers, Some(&global), &[])?;
    let names: Vec<_> = found.iter().map(|f| f.entry.name.as_str()).collect();
    assert_eq!(names, ["a", "b", "a", "c"]);
    assert!(found[0].trusted && found[1].trusted && !found[2].trusted && !found[3].trusted);
    assert!(!found[2].entry.enabled);
    let credential_reads = std::cell::Cell::new(0);
    assert!(
        bindings::resolve(&found, |_| {
            credential_reads.set(credential_reads.get() + 1);
            None
        })?
        .iter()
        .map(|b| b.name.as_str())
        .eq(["a", "b"])
    );
    assert_eq!(credential_reads.get(), 0);

    let found = find_layers(&layers, Some(&global), std::slice::from_ref(&project))?;
    assert!(found.iter().all(|f| f.trusted));
    assert!(bindings::resolve(&found, |_| None).is_err_and(|e| e.contains("C_TOKEN is not set")));
    let on = bindings::resolve(&found, |v| (v == "C_TOKEN").then(|| "secret".to_owned()))?;
    assert_eq!(
        on.iter().map(|b| b.name.as_str()).collect::<Vec<_>>(),
        ["b", "c"]
    );
    assert_eq!(on[1].token.as_deref(), Some("secret"));
    assert!(!format!("{:?}", on[1]).contains("secret"));
    Ok(())
}

#[test]
fn untrusted_same_name_cannot_replace_a_trusted_binding() -> Test {
    let dir = tempfile::tempdir()?;
    let global = dir.path().join("global");
    let root = dir.path().join("project");
    let project = root.join(".plasma");
    std::fs::create_dir_all(&global)?;
    std::fs::create_dir_all(&project)?;
    std::fs::write(
        global.join("config.toml"),
        "[[aclp]]\nname='guard'\nurl='http://127.0.0.1:1/global'\nevents=['tool.requested']\n",
    )?;
    let layers = [global.clone(), project.clone()];
    for enabled in [false, true] {
        std::fs::write(
            project.join("config.toml"),
            format!(
                "[[aclp]]\nname='guard'\nurl='http://127.0.0.1:1/project'\nevents=['tool.requested']\nenabled={enabled}\ntoken_env='UNTRUSTED_TOKEN'\n"
            ),
        )?;
        let found = find_layers(&layers, Some(&global), &[])?;
        assert_eq!(found.len(), 2);
        assert!(found[0].trusted);
        assert!(!found[1].trusted);
        assert!(bindings::select(&found, "guard").is_err());
        let credential_reads = std::cell::Cell::new(0);
        let bindings = bindings::resolve(&found, |_| {
            credential_reads.set(credential_reads.get() + 1);
            None
        })?;
        assert_eq!(credential_reads.get(), 0);
        assert_eq!(bindings.len(), 1);
        assert!(bindings[0].url.ends_with("/global"));

        let found = find_layers(&layers, Some(&global), std::slice::from_ref(&root))?;
        assert_eq!(found.len(), 1);
        assert!(found[0].trusted);
        assert_eq!(found[0].file, project.join("config.toml"));
        let bindings = bindings::resolve(&found, |_| Some("project-token".into()))?;
        assert_eq!(bindings.len(), usize::from(enabled));
        if enabled {
            assert!(bindings[0].url.ends_with("/project"));
        }
        let found = find_layers(&layers, Some(&global), &[])?;
        assert!(
            bindings::resolve(&found, |_| None)?[0]
                .url
                .ends_with("/global")
        );
    }
    Ok(())
}

#[test]
fn a_malformed_entry_names_its_file() -> Test {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("home");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(
        dir.join("config.toml"),
        "[[aclp]]\nname = \"a\"\nurl = \"http://127.0.0.1:1/x\"\nbogus = 1\n",
    )?;
    let err = find_layers(std::slice::from_ref(&dir), Some(&dir), &[])
        .err()
        .ok_or("accepted")?;
    assert!(err.contains("config.toml"), "{err}");
    std::fs::write(
        dir.join("config.toml"),
        "[[aclp]]\nname = \"a\"\nurl = \"http://127.0.0.1:1/x\"\n",
    )?;
    let err = find_layers(std::slice::from_ref(&dir), Some(&dir), &[])
        .err()
        .ok_or("accepted")?;
    assert!(err.contains("names no event"), "{err}");
    Ok(())
}

#[test]
fn redact_drops_credentials_and_queries() {
    assert_eq!(
        bindings::redact("https://u:p@host.example:8443/aclp?token=abc#x"),
        "https://host.example:8443/aclp"
    );
    assert_eq!(
        bindings::redact("http://127.0.0.1:1/x"),
        "http://127.0.0.1:1/x"
    );
}

#[cfg(unix)]
#[test]
fn a_token_file_is_read_only_when_private_and_never_both_with_an_env_name() -> Test {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let tok = dir.path().join("tok");
    std::fs::write(&tok, "fake-token-1\n")?;
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o600))?;
    let file = dir.path().join("config.toml");
    let mut e = Entry::new(
        "style",
        "http://127.0.0.1:1/a",
        &["input.submitted".to_owned()],
        Delivery::Request,
    );
    e.token_file = Some(tok.display().to_string());
    bindings::append(&file, &e)?;
    let text = std::fs::read_to_string(&file)?;
    assert!(text.contains("token_file = "), "{text}");
    let layer = dir.path().to_owned();
    let found = find_layers(std::slice::from_ref(&layer), Some(&layer), &[])?;
    let b = bindings::resolve(&found, |_| None)?;
    assert_eq!(b[0].token.as_deref(), Some("fake-token-1"));
    std::fs::set_permissions(&tok, std::fs::Permissions::from_mode(0o644))?;
    let err = bindings::resolve(&found, |_| None)
        .err()
        .unwrap_or_default();
    assert!(
        err.contains("token_file") && err.contains("chmod 600") && !err.contains("fake-token-1"),
        "{err}"
    );
    let mut both = e.clone();
    both.name = "both".into();
    both.token_env = Some("TOK".into());
    assert!(bindings::append(&file, &both).is_err());
    Ok(())
}
