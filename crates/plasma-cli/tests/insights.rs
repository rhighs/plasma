use std::path::Path;
use std::process::Command;

use plasma_store::{NewEvent, Store};
use serde_json::{Value, json};

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn plasma(home: &Path, args: &[&str]) -> R<Value> {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn turn(sid: &str, prompt: &str, steps: &[&[(&str, Value, &str)]]) -> Vec<(String, Value)> {
    let mut evs = vec![
        (
            "message.created".into(),
            json!({ "id": format!("{sid}_u"), "role": "user" }),
        ),
        part(
            &format!("{sid}_u"),
            "text",
            "text",
            json!({ "text": prompt }),
        ),
        (
            "turn.started".into(),
            json!({ "turn_id": format!("{sid}_t") }),
        ),
    ];
    for (i, calls) in steps.iter().enumerate() {
        let mid = format!("{sid}_m{i}");
        evs.push((
            "step.started".into(),
            json!({ "turn_id": format!("{sid}_t"), "step": i + 1, "message_id": mid, "model": "mock/m" }),
        ));
        for (j, (name, input, out)) in calls.iter().enumerate() {
            let id = format!("c{i}{j}");
            let data = json!({ "call_id": id, "name": name, "input": input, "status": "completed", "output": out, "exit": 0 });
            evs.push(part(&mid, &format!("tool:{id}"), "tool", data));
        }
        if calls.is_empty() {
            evs.push(part(&mid, "text", "text", json!({ "text": "all done" })));
        }
        evs.push((
            "step.finished".into(),
            json!({
                "turn_id": format!("{sid}_t"), "step": i + 1, "message_id": mid, "model": "mock/m",
                "usage": { "input": 100, "output": 10, "cache_read": 900, "cache_write": 0, "reasoning": 0 },
                "cost": 0.01, "finish": if calls.is_empty() { "stop" } else { "tool_use" },
                "first_token_ms": 250,
            }),
        ));
    }
    evs.push((
        "turn.finished".into(),
        json!({ "turn_id": format!("{sid}_t"), "reason": "stop" }),
    ));
    evs
}

fn part(mid: &str, id: &str, kind: &str, data: Value) -> (String, Value) {
    (
        "message.part.updated".into(),
        json!({ "message_id": mid, "id": id, "kind": kind, "data": data }),
    )
}

fn append(s: &mut Store, sid: &str, evs: Vec<(String, Value)>) -> R {
    let evs = evs
        .into_iter()
        .enumerate()
        .map(|(i, (kind, data))| NewEvent {
            id: format!("{sid}_e{i}"),
            aggregate_id: sid.into(),
            kind,
            version: 1,
            data,
        })
        .collect();
    s.append(evs)?;
    Ok(())
}

#[test]
fn sessions_trace_and_insights_read_a_held_store() -> R {
    let home = tempfile::tempdir()?;
    let mut s = Store::open(&home.path().join(".local/share/plasma"))?;
    let read = || ("read", json!({ "path": "src/lib.rs" }), "x".repeat(4_000));
    let (r1, r2) = (read(), read());
    let mut evs = vec![(
        "session.created".into(),
        json!({ "title": "fix the bug", "directory": "/work/app" }),
    )];
    evs.extend(turn(
        "ses_a",
        "fix the bug",
        &[
            &[(r1.0, r1.1, r1.2.as_str())],
            &[(r2.0, r2.1, r2.2.as_str())],
            &[],
        ],
    ));
    append(&mut s, "ses_a", evs)?;
    let mut evs = vec![(
        "session.created".into(),
        json!({ "parent_id": "ses_a", "title": "helper", "directory": "/work/app", "agent": "explore" }),
    )];
    evs.extend(turn("ses_b", "look around", &[&[]]));
    append(&mut s, "ses_b", evs)?;

    let list = plasma(home.path(), &["sessions", "--json"])?;
    let a = list
        .as_array()
        .and_then(|l| l.iter().find(|x| x["id"] == "ses_a"))
        .ok_or("ses_a missing")?;
    assert_eq!(list.as_array().map(Vec::len), Some(2));
    assert_eq!(a["steps"], 3);
    assert_eq!(a["tool_calls"], 2);
    assert_eq!(a["usage"]["cache_read"], 2700);
    assert_eq!(a["outcome"], "stop");

    let t = plasma(home.path(), &["trace", "ses_a", "--json"])?;
    assert_eq!(t["turns"][0]["prompt"], "fix the bug");
    let call = &t["turns"][0]["steps"][0]["calls"][0];
    assert_eq!(call["name"], "read");
    assert_eq!(call["out_bytes"], 4_000);
    assert_eq!(t["turns"][0]["steps"][0]["first_token_ms"], 250);
    assert_eq!(t["turns"][0]["steps"][2]["text"], "all done");
    assert_eq!(t["children"][0]["session"]["id"], "ses_b");

    let ins = plasma(home.path(), &["insights", "--json"])?;
    let rep = &ins["repeated"][0];
    assert_eq!(rep["tool"], "read");
    assert_eq!(rep["count"], 2);
    assert_eq!(rep["tokens_wasted"], 1_000);
    assert_eq!(ins["steps"], 4);
    assert_eq!(ins["cache_hit"], 0.9);
    Ok(())
}

#[test]
fn trace_resolves_uuid_ids_and_old_ses_ids_by_exact_id_or_prefix() -> R {
    let home = tempfile::tempdir()?;
    let mut s = Store::open(&home.path().join(".local/share/plasma"))?;
    let uid = "3f2b8c1e-5d4a-4b6c-9e7f-0a1b2c3d4e5f";
    for (sid, title) in [("ses_old", "old"), (uid, "new")] {
        let mut evs = vec![(
            "session.created".into(),
            json!({ "title": title, "directory": "/work/app" }),
        )];
        evs.extend(turn(sid, title, &[&[]]));
        append(&mut s, sid, evs)?;
    }
    for want in [uid, "3f2b8c1e", "3f2b8c1e-5d4a"] {
        let t = plasma(home.path(), &["trace", want, "--json"])?;
        assert_eq!(t["session"]["id"], uid, "{want}");
    }
    for want in ["ses_old", "ses_"] {
        let t = plasma(home.path(), &["trace", want, "--json"])?;
        assert_eq!(t["session"]["id"], "ses_old", "{want}");
    }
    let ids: Vec<String> = plasma(home.path(), &["sessions", "--json"])?
        .as_array()
        .ok_or("not a list")?
        .iter()
        .filter_map(|x| x["id"].as_str().map(str::to_owned))
        .collect();
    assert!(ids.contains(&uid.to_string()) && ids.contains(&"ses_old".to_string()));
    Ok(())
}

fn text(home: &Path, args: &[&str]) -> R<String> {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("XDG_DATA_HOME")
        .env_remove("NO_COLOR")
        .env("PLASMA_COLOR", "truecolor")
        .env("TERM", "xterm-256color")
        .output()?;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
fn piped_output_has_no_escape_bytes() -> R {
    let home = tempfile::tempdir()?;
    let mut s = Store::open(&home.path().join(".local/share/plasma"))?;
    let mut evs = vec![(
        "session.created".into(),
        json!({ "title": "t", "directory": "/work/app" }),
    )];
    evs.extend(turn("ses_x", "go", &[&[]]));
    append(&mut s, "ses_x", evs)?;
    for args in [
        &["sessions"][..],
        &["trace", "ses_x"],
        &["insights"],
        &["aclp", "list"],
    ] {
        let out = text(home.path(), args)?;
        assert!(!out.contains('\x1b'), "{args:?}: {out:?}");
    }
    assert!(text(home.path(), &["sessions"])?.contains("ses_x"));
    Ok(())
}
