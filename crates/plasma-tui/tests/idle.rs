mod common;

use plasma_tui::runtime::{draw_wait, orb_time, tick_period_for, tick_redraws, welcome_tick_for};
use plasma_tui_core::{Msg, update};
use std::time::Duration;

#[test]
fn a_stream_message_draws_at_once_and_a_burst_draws_once_per_gap() {
    assert_eq!(draw_wait(Duration::from_secs(1)), Duration::ZERO);
    assert!(draw_wait(Duration::ZERO) <= Duration::from_millis(16));
    let mut drawn = Duration::ZERO;
    let mut frames = 0;
    for ms in 1..=1000u64 {
        let now = Duration::from_millis(ms);
        if draw_wait(now - drawn).is_zero() {
            drawn = now;
            frames += 1;
        }
    }
    assert!(
        (60..=63).contains(&frames),
        "{frames} frames for 1000 deltas in 1 s"
    );
}

#[test]
fn an_idle_connected_client_schedules_no_render() -> Result<(), serde_json::Error> {
    let mut state = common::ready();
    let status = |kind: &str| -> Result<Msg, serde_json::Error> {
        Ok(Msg::Event(Box::new(serde_json::from_value(
            serde_json::json!({
                "id": format!("evt_{kind}"),
                "type": format!("session.{kind}"),
                "created": 2_100.0,
                "data": { "sessionID": "ses_1", "status": { "type": "busy" } }
            }),
        )?)))
    };
    update(&mut state, Msg::Tick { now: 2_000.0 });
    assert!(!tick_redraws(&state), "an idle session must not repaint");
    assert!(tick_period_for(false, false) >= Duration::from_millis(250));

    update(&mut state, status("status")?);
    assert!(tick_redraws(&state), "a running turn repaints its clock");
    assert_eq!(tick_period_for(true, false), Duration::from_millis(33));

    update(&mut state, status("idle")?);
    update(&mut state, Msg::Tick { now: 2_300.0 });
    assert!(!tick_redraws(&state), "idle again after session.idle");
    Ok(())
}

#[test]
fn the_orb_steps_while_awake_then_holds_its_frame_until_the_next_wake() {
    let ms = Duration::from_millis;
    for remote in [false, true] {
        let step = welcome_tick_for(remote);
        let at = |played, awake| orb_time(played, awake, remote);
        assert_eq!(at(Duration::ZERO, step - ms(1)), 0.0);
        assert_eq!(at(Duration::ZERO, step), step.as_millis() as f64);
        assert_eq!(
            at(Duration::ZERO, step * 2 - ms(1)),
            at(Duration::ZERO, step)
        );

        let held = at(Duration::ZERO, Duration::from_secs(10));
        assert!(held > at(Duration::ZERO, Duration::from_secs(9)));
        for secs in [15, 60] {
            assert_eq!(at(Duration::ZERO, Duration::from_secs(secs)), held);
        }
        let played = Duration::from_secs(10);
        assert_eq!(at(played, Duration::ZERO), held);
        assert!(at(played, step * 2) > held);
    }
}

#[test]
fn with_motion_off_a_running_turn_changes_only_its_clock() -> Result<(), &'static str> {
    use plasma_tui::agents;
    use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
    use plasma_tui::transcript::{Item, Renderer};
    use plasma_tui_core::SessionStatus;

    let mut state = common::ready();
    common::load(
        &mut state,
        vec![common::assistant(
            "a1",
            1_000.0,
            0.0,
            vec![common::tool_running(
                "c1",
                "shell",
                serde_json::json!({ "command": "cargo test" }),
                1_000.0,
            )],
        )],
    );
    state.sessions.set_status("ses_1", SessionStatus::Running);
    let task = common::task(
        "task_1",
        "ses_1",
        "ses_child",
        "inspect tests",
        plasma_protocol::TaskStatus::Running,
        1_000.0,
        1_500.0,
    );
    update(
        &mut state,
        Msg::TasksLoaded {
            session_id: "ses_1".into(),
            tasks: vec![task],
        },
    );
    let panel = agents::panel(&state);
    let blocks = state.blocks();
    let block = blocks.last().ok_or("tool block")?;

    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for (glyphs, mark) in [(GlyphTier::Blocks, "◉"), (GlyphTier::Ascii, "O")] {
            let rows = |motion: bool, now: f64| {
                let theme = Theme::new(color, glyphs).with_motion(motion);
                [
                    agents::working(&state, now, "esc", 96, theme)
                        .into_iter()
                        .collect(),
                    Renderer::new(theme).render_item(Item::Block(block), now, 96),
                    common::panel_lines(&panel, None, None, 10, now, 96, theme),
                ]
            };
            let still = rows(false, 21_000.0);
            assert_eq!(still, rows(false, 21_400.0), "{color:?}/{glyphs:?}");
            for part in &still {
                let text: String = part.iter().map(ToString::to_string).collect();
                assert!(text.contains(mark), "{color:?}/{glyphs:?}: {text:?}");
            }
            for (a, b) in rows(true, 21_000.0).iter().zip(rows(true, 21_400.0)) {
                assert_ne!(a, &b, "{color:?}/{glyphs:?}");
            }
        }
    }
    Ok(())
}

#[test]
fn tick_redraws_ignores_stale_in_progress_todos_and_detects_live_tools()
-> Result<(), serde_json::Error> {
    use plasma_tui_core::{TodoItem, TodoStatus};

    let mut state = common::ready();
    update(&mut state, Msg::Tick { now: 2_000.0 });
    assert!(!tick_redraws(&state));

    state.todos.insert(
        "ses_1".into(),
        vec![TodoItem {
            id: "t1".into(),
            title: "Animate spinner".into(),
            status: TodoStatus::InProgress,
            owner: None,
        }],
    );
    assert!(
        !tick_redraws(&state),
        "an in-progress step with nothing running shows a still marker, not a spinner"
    );

    if let Some(items) = state.todos.get_mut("ses_1") {
        items[0].status = TodoStatus::Done;
    }
    assert!(
        !tick_redraws(&state),
        "settled todos stop scheduling ticks while idle"
    );

    let send = |state: &mut _,
                id: &str,
                event_type: &str,
                created: f64,
                data|
     -> Result<(), serde_json::Error> {
        update(
            state,
            Msg::Event(Box::new(serde_json::from_value(serde_json::json!({
                "id": id,
                "type": event_type,
                "created": created,
                "data": data,
            }))?)),
        );
        Ok(())
    };

    send(
        &mut state,
        "e_step",
        "session.step.started",
        2_050.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "model": { "id": "m", "providerID": "p" },
            "started": 2_050.0
        }),
    )?;
    send(
        &mut state,
        "e_stream",
        "session.tool.input.started",
        2_060.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_1",
            "name": "read"
        }),
    )?;
    assert!(
        tick_redraws(&state),
        "streaming tool call requires spinner ticks"
    );

    send(
        &mut state,
        "e_call1",
        "session.tool.called",
        2_070.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_1",
            "input": { "path": "src/lib.rs" },
            "executed": true
        }),
    )?;
    assert!(
        tick_redraws(&state),
        "running tool call requires spinner ticks"
    );

    send(
        &mut state,
        "e_done",
        "session.tool.success",
        2_100.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_1",
            "content": [{ "type": "text", "text": "ok" }],
            "executed": true
        }),
    )?;
    assert!(
        !tick_redraws(&state),
        "settled tool call stops scheduling ticks while idle"
    );

    send(
        &mut state,
        "e_stream2",
        "session.tool.input.started",
        2_110.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_2",
            "name": "shell"
        }),
    )?;
    send(
        &mut state,
        "e_call2",
        "session.tool.called",
        2_120.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_2",
            "input": { "command": "ls" },
            "executed": true
        }),
    )?;
    assert!(
        tick_redraws(&state),
        "running tool call requires spinner ticks"
    );

    send(
        &mut state,
        "e_fail2",
        "session.tool.failed",
        2_130.0,
        serde_json::json!({
            "sessionID": "ses_1",
            "assistantMessageID": "msg_a",
            "id": "call_2",
            "error": { "type": "tool", "message": "failed" },
            "executed": true
        }),
    )?;
    assert!(
        !tick_redraws(&state),
        "failed tool call stops scheduling ticks while idle"
    );
    Ok(())
}

#[tokio::test]
async fn interrupted_and_failed_streaming_tool_calls_settle_tick_redraws_after_idle()
-> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use plasma_kernel::local::{Local, Opts};
    use plasma_kernel::{Config, Kernel};
    use plasma_protocol::{PromptRequest, SessionCreateRequest};
    use plasma_provider::{Auth, Model, Provider, Reasoning, Wire};
    use plasma_tui_core::{AppState, BlockKind, ToolStatus};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

    enum Behavior {
        HangAfterStart { id: &'static str },
        FailAfterStart { id: &'static str },
    }

    async fn serve_sse(behaviors: Vec<Behavior>) -> R<std::net::SocketAddr> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let mut queue = std::collections::VecDeque::from(behaviors);
        tokio::spawn(async move {
            while let Some(behavior) = queue.pop_front() {
                let Ok((mut sock, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                loop {
                    let Ok(n) = sock.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    let head = String::from_utf8_lossy(&buf);
                    if let Some(end) = head.find("\r\n\r\n") {
                        let len = head[..end]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|v| v.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if buf.len() >= end + 4 + len {
                            break;
                        }
                    }
                }
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
                if sock.write_all(head.as_bytes()).await.is_err() {
                    return;
                }
                let (id, hang, extra_chunk) = match behavior {
                    Behavior::HangAfterStart { id } => (id, true, None),
                    Behavior::FailAfterStart { id } => (
                        id,
                        false,
                        Some(serde_json::json!({
                            "error": {
                                "message": "bad",
                                "type": "invalid_request_error",
                                "code": "400"
                            }
                        })),
                    ),
                };
                let start = serde_json::json!({
                    "choices": [{
                        "index": 0,
                        "delta": {
                            "tool_calls": [{
                                "index": 0,
                                "id": id,
                                "type": "function",
                                "function": { "name": "read", "arguments": "{\"path\":" }
                            }]
                        }
                    }]
                });
                if sock
                    .write_all(format!("data: {start}\n\n").as_bytes())
                    .await
                    .is_err()
                {
                    return;
                }
                if let Some(err) = extra_chunk
                    && sock
                        .write_all(format!("data: {err}\n\n").as_bytes())
                        .await
                        .is_err()
                {
                    return;
                }
                let _ = sock.flush().await;
                if hang {
                    tokio::spawn(async move {
                        let _sock = sock;
                        tokio::time::sleep(Duration::from_secs(60)).await;
                    });
                } else {
                    let _ = sock.shutdown().await;
                }
            }
        });
        Ok(addr)
    }

    async fn run_case(behavior: Behavior, interrupt_on_start: bool, call_id: &str) -> R {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let data = root.join("data");
        let addr = serve_sse(vec![behavior]).await?;
        let mut cfg = Config::new(
            vec![Provider {
                name: "local".into(),
                wire: Wire::OpenaiChat,
                base_url: format!("http://{addr}"),
                auth: Auth::None,
                headers: Vec::new(),
                models: vec![Model {
                    id: "m1".into(),
                    ..Model::default()
                }],
                reasoning: Reasoning::default(),
            }],
            data.join("cred"),
        );
        cfg.model = Some("local/m1".into());
        cfg.skill_load = |work| plasma_kernel::skills::scan(&work.join("home"), work);
        let kernel = Kernel::open(&data, cfg.clone())?;
        let local = Local::new(
            kernel.clone(),
            Opts {
                dir: root.display().to_string(),
                model: cfg.model.clone(),
                config: None,
            },
        );
        let client = local.client();
        let mut events = local.events();
        events.subscribe().await?;

        let session = client
            .create_session(&SessionCreateRequest::default())
            .await?;

        let mut state = AppState::default();
        common::connect(&mut state);
        update(
            &mut state,
            Msg::SelectSession {
                session_id: session.id.clone(),
            },
        );
        update(&mut state, Msg::Tick { now: 2_000.0 });

        client
            .prompt(
                &session.id,
                &PromptRequest {
                    text: "read file".into(),
                    files: Vec::new(),
                    id: None,
                    delivery: None,
                },
            )
            .await?;

        let mut saw_started = false;
        let mut interrupted = false;
        let mut saw_idle = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline {
            let ev = tokio::time::timeout(Duration::from_secs(5), events.next()).await??;
            let ty = ev.event_type.clone();
            update(&mut state, Msg::Event(Box::new(ev)));
            if ty == "session.tool.input.started" {
                saw_started = true;
                assert!(tick_redraws(&state), "streaming tool must schedule redraws");
                if interrupt_on_start && !interrupted {
                    interrupted = true;
                    assert!(kernel.interrupt(&session.id));
                }
            }
            if saw_started && ty == "session.idle" {
                saw_idle = true;
                break;
            }
        }
        assert!(saw_started, "expected session.tool.input.started");
        assert!(saw_idle, "expected session.idle");

        let blocks = state.blocks();
        let statuses: Vec<(&str, ToolStatus)> = blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::ToolRun(run) => Some(&run.calls),
                _ => None,
            })
            .flatten()
            .map(|c| (c.id.as_str(), c.status))
            .collect();
        assert_eq!(statuses, vec![(call_id, ToolStatus::Error)]);
        assert!(
            !tick_redraws(&state),
            "tick_redraws must settle to false after session.idle"
        );

        drop(events);
        drop(client);
        drop(local);
        kernel.shutdown().await;
        Ok(())
    }

    run_case(Behavior::HangAfterStart { id: "c_int" }, true, "c_int").await?;
    run_case(Behavior::FailAfterStart { id: "c_err" }, false, "c_err").await?;
    Ok(())
}

#[test]
fn late_tool_called_after_settle_or_fail_keeps_error_and_stops_tick_redraws()
-> Result<(), serde_json::Error> {
    use plasma_tui_core::{BlockKind, ToolStatus};

    for (label, end_type, end_data) in [
        (
            "interrupted",
            "session.execution.interrupted",
            serde_json::json!({ "sessionID": "ses_1" }),
        ),
        (
            "step_failed",
            "session.step.failed",
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_1",
                "error": { "type": "provider", "message": "boom" },
                "finish": "error",
                "cost": 0.0
            }),
        ),
        (
            "tool_failed",
            "session.tool.failed",
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_1",
                "id": "call_1",
                "error": { "type": "tool", "message": "failed" },
                "executed": true
            }),
        ),
    ] {
        let mut state = common::ready();
        let send = |state: &mut _,
                    id: &str,
                    ty: &str,
                    created: f64,
                    data|
         -> Result<(), serde_json::Error> {
            update(
                state,
                Msg::Event(Box::new(serde_json::from_value(serde_json::json!({
                    "id": id,
                    "type": ty,
                    "created": created,
                    "data": data,
                }))?)),
            );
            Ok(())
        };
        send(
            &mut state,
            "e_step",
            "session.step.started",
            2_000.0,
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_1",
                "model": { "id": "m", "providerID": "p" },
                "started": 2_000.0
            }),
        )?;
        send(
            &mut state,
            "e_tool",
            "session.tool.input.started",
            2_001.0,
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_1",
                "id": "call_1",
                "name": "bash"
            }),
        )?;
        assert!(
            tick_redraws(&state),
            "{label}: streaming tool schedules redraws"
        );
        send(&mut state, "e_end", end_type, 2_002.0, end_data)?;
        assert!(
            !tick_redraws(&state),
            "{label}: open tool must settle and stop redraw ticks"
        );
        send(
            &mut state,
            "e_late_called",
            "session.tool.called",
            2_003.0,
            serde_json::json!({
                "sessionID": "ses_1",
                "assistantMessageID": "msg_1",
                "id": "call_1",
                "input": { "command": "echo hi" },
                "executed": true
            }),
        )?;
        let blocks = state.blocks();
        let statuses: Vec<_> = blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::ToolRun(run) => Some(&run.calls),
                _ => None,
            })
            .flatten()
            .map(|c| (c.id.as_str(), c.status))
            .collect();
        assert_eq!(
            statuses,
            vec![("call_1", ToolStatus::Error)],
            "{label}: tool must stay ToolStatus::Error"
        );
        assert!(
            !tick_redraws(&state),
            "{label}: late session.tool.called must not re-enable tick_redraws"
        );
    }
    Ok(())
}
