//! The performance budget: replay a recorded delta stream into a 10k-line
//! transcript and assert frame p99, resident memory and render-queue bounds.
//!
//! The numbers this test reports are the real measurements of the machine it
//! runs on. The budgets are the plan's: p99 inside one 60 Hz frame and RSS
//! under 80 MiB with 10,000 transcript lines already committed to scrollback.

use plasma_protocol::{Event, LocationRef, SessionInfo, SessionMessage, SessionTime, TokenUsage};
use plasma_tui::runtime::{Screen, fullscreen_tail, render_screen, tick_period, tick_redraws};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{AppState, MESSAGE_WINDOW, Msg, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::error::Error;
use std::path::PathBuf;
use std::time::Instant;

/// One 60 Hz frame.
const FRAME_BUDGET_MS: f64 = 16.6;
/// The plan's RSS ceiling for a 10k-line transcript.
const RSS_BUDGET_MIB: u64 = 80;
/// Deltas recorded per simulated second.
const DELTAS_PER_SECOND: usize = 200;
/// Seconds of recorded stream to replay.
const SECONDS: usize = 2;
/// Lines the committed transcript must already hold.
const TRANSCRIPT_LINES: usize = 10_000;
const WIDTH: u16 = 120;
const HEIGHT: u16 = 40;

type Test = Result<(), Box<dyn Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("plasma-tui-core")
        .join("testdata")
        .join("events")
        .join("stream.jsonl")
}

/// The recorded `session.text.delta` payloads, in order.
fn recorded_deltas() -> Result<Vec<Event>, Box<dyn Error>> {
    let text = std::fs::read_to_string(fixture())?;
    let mut deltas = Vec::new();
    for line in text.lines() {
        let event: Event = serde_json::from_str(line)?;
        if event.event_type == "session.text.delta" {
            deltas.push(event);
        }
    }
    if deltas.is_empty() {
        return Err("the recorded stream has no text deltas".into());
    }
    Ok(deltas)
}

fn session() -> SessionInfo {
    SessionInfo {
        id: "ses_1".to_string(),
        parent_id: None,
        project_id: "proj_1".to_string(),
        agent: Some("build".to_string()),
        model: None,
        cost: 0.0,
        tokens: TokenUsage::default(),
        outcome: None,
        time: SessionTime {
            created: 0.0,
            updated: 0.0,
            idle: None,
            viewed: None,
            archived: None,
        },
        title: Some("replay".to_string()),
        subpath: None,
        metadata: None,
        permissions: None,
        location: LocationRef {
            directory: "/tmp/replay".to_string(),
        },
        missing: false,
    }
}

/// A user message whose body wraps to exactly `lines` rendered rows at `WIDTH`.
fn long_message(index: usize, lines: usize) -> Result<SessionMessage, serde_json::Error> {
    let body = (0..lines)
        .map(|line| {
            format!(
                "transcript line {index:04}-{line:02}: the quick brown fox jumps over the lazy dog"
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    serde_json::from_value(serde_json::json!({
        "id": format!("msg_{index:04}"),
        "time": { "created": (index as f64) * 10.0, "completed": (index as f64) * 10.0 },
        "text": body,
        "files": [],
        "agents": [],
        "skills": []
    }))
    .map(SessionMessage::User)
}

fn ready() -> AppState {
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    update(&mut state, Msg::SessionLoaded(Box::new(session())));
    update(
        &mut state,
        Msg::Connection {
            status: plasma_tui_core::ConnectionStatus::Connected,
            attempt: 0,
            error: None,
        },
    );
    update(&mut state, Msg::Tick { now: 1_000.0 });
    state
}

fn load_transcript(state: &mut AppState) -> Result<(), serde_json::Error> {
    let per_message = 50;
    let messages = (0..TRANSCRIPT_LINES / per_message)
        .map(|index| long_message(index, per_message))
        .collect::<Result<_, _>>()?;
    let generation = state.message_fetches.get("ses_1").copied().unwrap_or(0);
    update(
        state,
        Msg::MessagesLoaded {
            generation,
            session_id: "ses_1".to_string(),
            messages,
            cursor: None,
        },
    );
    Ok(())
}

fn screen(plan: &transcript::Plan) -> Screen {
    Screen {
        tail: transcript::tail_lines(plan),
        prompt: vec![ratatui::text::Line::from("›")],
        status: ratatui::text::Line::from("ctx 12% · /tmp/replay"),
        ..Screen::default()
    }
}

/// Resident memory of this process, where the platform exposes it.
#[cfg(target_os = "linux")]
fn resident_mib() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages = statm.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    Some(pages.saturating_mul(4096) / (1024 * 1024))
}

#[cfg(target_os = "macos")]
fn resident_mib() -> Option<u64> {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    let kilobytes = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<u64>()
        .ok()?;
    Some(kilobytes / 1024)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn resident_mib() -> Option<u64> {
    None
}

/// CPU time this thread has consumed, in milliseconds. Frame cost is measured
/// in thread CPU time so that preemption by other processes on a loaded
/// machine does not count against the client's own render work.
#[cfg(unix)]
fn thread_cpu_ms() -> f64 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
    now.tv_sec as f64 * 1_000.0 + now.tv_nsec as f64 / 1_000_000.0
}

/// Without a thread CPU clock, wall time is the stricter stand-in: it also
/// counts preemption, so a pass here still means the frame fits the budget.
#[cfg(not(unix))]
fn thread_cpu_ms() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
        * 1_000.0
}

/// p99 of a sorted list, with nearest-rank indexing.
fn percentile(values: &mut [f64], percent: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(|left, right| left.total_cmp(right));
    let rank = ((percent / 100.0) * values.len() as f64).ceil() as usize;
    values[rank.saturating_sub(1).min(values.len() - 1)]
}

/// Open one streaming block from the recorded stream's step facts.
fn open_stream(state: &mut AppState) -> Test {
    update(
        state,
        Msg::Event(Box::new(serde_json::from_value(serde_json::json!({
            "id": "evt_bench_step",
            "type": "session.step.started",
            "created": 2_000.0,
            "data": {
                "sessionID": "ses_1",
                "assistantMessageID": "msg_stream",
                "agent": "build",
                "model": { "id": "claude-sonnet-4-6", "providerID": "anthropic" },
                "started": 2_000.0
            }
        }))?)),
    );
    update(
        state,
        Msg::Event(Box::new(serde_json::from_value(serde_json::json!({
            "id": "evt_bench_text",
            "type": "session.text.started",
            "created": 2_000.0,
            "data": { "sessionID": "ses_1", "assistantMessageID": "msg_stream", "ordinal": 0 }
        }))?)),
    );
    Ok(())
}

/// The recorded delta for one replay index, retargeted at the open block.
fn delta(deltas: &[Event], index: usize) -> Event {
    let mut event = deltas[index % deltas.len()].clone();
    event.id = format!("evt_delta_{index:04}");
    event.created = 3_000.0 + index as f64 * 5.0;
    if let Some(data) = event.data.as_object_mut() {
        data.insert(
            "sessionID".to_string(),
            serde_json::Value::String("ses_1".to_string()),
        );
        data.insert(
            "assistantMessageID".to_string(),
            serde_json::Value::String("msg_stream".to_string()),
        );
        data.insert(
            "delta".to_string(),
            serde_json::Value::String(format!(" chunk {index} of the recorded stream")),
        );
    }
    event
}

/// Replay `frames` deltas through the fullscreen view and return the frame
/// CPU times and the items wrapped from source. `cached: false` forgets every
/// wrapped row before each frame, which is what the view costs without the
/// per-item cache.
fn replay_fullscreen(frames: usize, cached: bool) -> Result<(Vec<f64>, u64), Box<dyn Error>> {
    let mut state = ready();
    load_transcript(&mut state)?;
    open_stream(&mut state)?;
    let mut renderer = Renderer::new(theme());
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT))?;
    let rows = usize::from(HEIGHT) - 4;
    fullscreen_tail(&mut renderer, &mut state, 2_000.0, WIDTH, rows, theme());
    let before = renderer.wraps();
    let deltas = recorded_deltas()?;
    let mut times = Vec::with_capacity(frames);
    for index in 0..frames {
        update(&mut state, Msg::Event(Box::new(delta(&deltas, index))));
        if !cached {
            renderer.reset();
        }
        let cpu = thread_cpu_ms();
        let now = state.connection.now();
        let view = Screen {
            tail: fullscreen_tail(&mut renderer, &mut state, now, WIDTH, rows, theme()).lines,
            prompt: vec![ratatui::text::Line::from("›")],
            status: ratatui::text::Line::from("ctx 12.0%/200k · /tmp/replay"),
            ..Screen::default()
        };
        terminal.draw(|frame| render_screen(frame, &view, theme()))?;
        times.push(thread_cpu_ms() - cpu);
    }
    Ok((times, renderer.wraps() - before))
}

#[test]
fn the_fullscreen_view_replays_inside_the_frame_and_memory_budget() -> Test {
    let total = DELTAS_PER_SECOND * SECONDS;
    let (mut cached, wraps) = replay_fullscreen(total, true)?;
    // Only the streaming block changes, so each frame wraps one item.
    assert!(
        wraps <= total as u64,
        "{wraps} items wrapped over {total} frames"
    );
    let p99 = percentile(&mut cached, 99.0);
    let rss = resident_mib();
    let uncached_frames = 40;
    let (mut uncached, uncached_wraps) = replay_fullscreen(uncached_frames, false)?;
    eprintln!(
        "fullscreen bench: frames={total} cached_p50={:.2}ms cached_p99={p99:.2}ms wraps={wraps} uncached_p50={:.2}ms uncached_p99={:.2}ms uncached_wraps_per_frame={} rss={}",
        percentile(&mut cached, 50.0),
        percentile(&mut uncached, 50.0),
        percentile(&mut uncached, 99.0),
        uncached_wraps / uncached_frames as u64,
        rss.map_or_else(|| "unavailable".to_string(), |mib| format!("{mib}MiB"))
    );
    assert!(
        p99 <= FRAME_BUDGET_MS,
        "fullscreen frame CPU p99 {p99:.2}ms exceeds the {FRAME_BUDGET_MS}ms budget"
    );
    if let Some(rss) = rss {
        assert!(
            rss <= RSS_BUDGET_MIB,
            "RSS {rss}MiB exceeds the {RSS_BUDGET_MIB}MiB budget"
        );
    }
    Ok(())
}

#[test]
fn a_recorded_stream_replays_inside_the_frame_and_memory_budget() -> Test {
    let mut state = ready();
    load_transcript(&mut state)?;
    let mut renderer = Renderer::new(theme());
    let mut terminal = Terminal::new(TestBackend::new(WIDTH, HEIGHT))?;

    // Commit the 10k-line history once, exactly like a started session.
    let plan = renderer.plan(&state.blocks(), &[], false, state.connection.now(), WIDTH);
    let committed: usize = plan.commit.iter().map(|block| block.lines.len()).sum();
    renderer.mark_committed(&plan.commit_ids());
    assert!(
        committed >= TRANSCRIPT_LINES,
        "the fixture holds {committed} lines, expected {TRANSCRIPT_LINES}"
    );

    open_stream(&mut state)?;

    let deltas = recorded_deltas()?;
    let total = DELTAS_PER_SECOND * SECONDS;
    let mut frames = Vec::with_capacity(total);
    let mut walls = Vec::with_capacity(total);
    let mut peak_tail_blocks = 0usize;
    let mut peak_tail_rows = 0usize;
    let mut peak_blocks = state.blocks().len();

    for index in 0..total {
        update(&mut state, Msg::Event(Box::new(delta(&deltas, index))));

        let started = Instant::now();
        let cpu = thread_cpu_ms();
        let plan = renderer.plan(&state.blocks(), &[], false, state.connection.now(), WIDTH);
        if !plan.commit.is_empty() {
            renderer.mark_committed(&plan.commit_ids());
        }
        peak_tail_blocks = peak_tail_blocks.max(plan.tail.len());
        peak_tail_rows = peak_tail_rows.max(plan.tail.iter().map(|block| block.lines.len()).sum());
        peak_blocks = peak_blocks.max(state.blocks().len());
        let view = screen(&plan);
        terminal.draw(|frame| render_screen(frame, &view, theme()))?;
        frames.push(thread_cpu_ms() - cpu);
        walls.push(started.elapsed().as_secs_f64() * 1_000.0);
    }

    let p99 = percentile(&mut frames, 99.0);
    let rss = resident_mib();
    let blocks = state.blocks().len();
    // The live block never leaves the viewport and the window keeps history bounded.
    assert_eq!(
        peak_tail_blocks, 1,
        "only the open turn may stay uncommitted, saw {peak_tail_blocks} blocks"
    );
    assert!(
        peak_tail_rows > HEIGHT as usize,
        "the recorded stream stayed too short to exercise the viewport"
    );
    assert!(
        peak_blocks <= MESSAGE_WINDOW + 4,
        "uncommitted block queue grew to {peak_blocks}"
    );
    assert_eq!(blocks, peak_blocks);
    eprintln!(
        "replay bench: profile={} deltas={total} frame_cpu_p50={:.2}ms frame_cpu_p99={p99:.2}ms wall_p50={:.2}ms wall_p99={:.2}ms rss={} tail_blocks={peak_tail_blocks} tail_rows={peak_tail_rows} blocks={blocks}",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        percentile(&mut frames, 50.0),
        percentile(&mut walls, 50.0),
        percentile(&mut walls, 99.0),
        rss.map_or_else(|| "unavailable".to_string(), |mib| format!("{mib}MiB"))
    );
    assert!(
        p99 <= FRAME_BUDGET_MS,
        "frame CPU p99 {p99:.2}ms exceeds the {FRAME_BUDGET_MS}ms budget"
    );
    if let Some(rss) = rss {
        assert!(rss > 0, "resident memory read as zero");
        assert!(
            rss <= RSS_BUDGET_MIB,
            "RSS {rss}MiB exceeds the {RSS_BUDGET_MIB}MiB budget"
        );
    }
    Ok(())
}

#[test]
fn an_idle_connected_client_schedules_no_render() -> Test {
    let mut state = ready();
    load_transcript(&mut state)?;
    update(&mut state, Msg::Tick { now: 2_000.0 });
    assert!(
        !tick_redraws(&state),
        "an idle session must not repaint on a timer tick"
    );
    assert!(
        tick_period(tick_redraws(&state)) >= std::time::Duration::from_millis(250),
        "an idle client wakes at most four times a second"
    );

    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(serde_json::json!({
            "id": "evt_idle_busy",
            "type": "session.status",
            "created": 2_100.0,
            "data": { "sessionID": "ses_1", "status": { "type": "busy" } }
        }))?)),
    );
    assert!(tick_redraws(&state), "a running turn repaints its clock");
    assert_eq!(
        tick_period(tick_redraws(&state)),
        std::time::Duration::from_millis(33)
    );

    update(
        &mut state,
        Msg::Event(Box::new(serde_json::from_value(serde_json::json!({
            "id": "evt_idle_done",
            "type": "session.idle",
            "created": 2_200.0,
            "data": { "sessionID": "ses_1" }
        }))?)),
    );
    for now in [2_300.0, 2_333.0, 2_366.0] {
        update(&mut state, Msg::Tick { now });
        assert!(!tick_redraws(&state), "idle again after session.idle");
    }
    Ok(())
}
