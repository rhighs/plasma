use plasma_tools::docker::{ContainerLimits, Runner};
use std::process::Command;

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

#[test]
fn refuses_invalid_routing_and_host_network() {
    for (context, image, network) in [
        ("", "test", "none"),
        ("--help", "test", "none"),
        ("default", "--help", "none"),
        ("default", "test", "host"),
        ("default", "test", "bridge"),
    ] {
        assert!(Runner::create(Some(context), Some(image), network).is_err());
    }
}

fn text(c: &mut Command) -> Result<String> {
    let o = c.output()?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr).to_string().into());
    }
    Ok(String::from_utf8(o.stdout)?.trim().to_owned())
}

#[test]
#[ignore = "requires a private HOME with an explicitly named local Unix-socket context"]
fn local_lifecycle_and_record_binding() -> Result {
    let context = std::env::var("PLASMA_TEST_DOCKER_CONTEXT")?;
    let image = std::env::var("PLASMA_TEST_SANDBOX_IMAGE").ok();
    let dummy = Runner {
        context: context.clone(),
        daemon: String::new(),
        container: String::new(),
        image: String::new(),
        image_id: String::new(),
        network: String::new(),
    };
    let endpoint = text(dummy.cmd().args([
        "context",
        "inspect",
        "--format",
        "{{.Endpoints.docker.Host}}",
        "--",
        &context,
    ]))?;
    assert!(endpoint.starts_with("unix:///"));
    for network in ["none", "default"] {
        let r = Runner::create_for_with_options(
            Some(&context),
            image.as_deref(),
            network,
            "lifecycle-test",
            |_| ContainerLimits::default(),
            |_| {},
        )?;
        let verify = || -> Result {
            r.validate_for("lifecycle-test")?;
            assert!(r.validate_for("other-record").is_err());
            assert!(r.running()?);
            let mut other = r.clone();
            other.daemon.push('0');
            assert!(other.remove().is_err());
            other = r.clone();
            other.image.push('0');
            assert!(other.stop().is_err());
            assert_eq!(
                text(r.cmd().args([
                    "exec",
                    "--",
                    &r.container,
                    "sh",
                    "-ec",
                    "echo sample > file; id -u; stat -c %a /workspace"
                ]))?,
                "1000\n700"
            );
            r.stop()?;
            assert!(!r.running()?);
            r.start()?;
            assert_eq!(
                text(r.cmd().args(["exec", "--", &r.container, "cat", "file"]))?,
                "sample"
            );
            Ok(())
        }();
        r.remove()?;
        verify?;
        assert!(r.validate().is_err());
        assert!(r.remove_recorded("lifecycle-test")?);
    }
    Ok(())
}
