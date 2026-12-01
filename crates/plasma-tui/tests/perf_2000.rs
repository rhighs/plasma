//! Performance benchmark and regression suite for a 2,000-message session (END-3838).
//!
//! Run with `--nocapture` to inspect per-frame timings across:
//! (a) typing in the prompt (unchanged transcript),
//! (b) scrolling (page up / page down),
//! (c) streaming a delta into the last message,
//! (d) initial open / cold measure.

mod common;

use common as fixture;
use plasma_tui::runtime::fullscreen_tail;
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::{self, Renderer};
use plasma_tui_core::{AppState, Msg, ScreenMode, update};
use serde_json::json;
use std::error::Error;
use std::time::{Duration, Instant};

type Test = Result<(), Box<dyn Error>>;

const MESSAGE_COUNT: usize = 2_000;
const WIDTH: u16 = 100;
const HEIGHT: usize = 40;

fn build_2000_message_session() -> AppState {
    let mut state = fixture::ready();
    state.screen = ScreenMode::Fullscreen;
    state.settings.tools = Some("full".to_string());
    update(
        &mut state,
        Msg::HoldTranscript {
            session_id: "ses_1".to_string(),
        },
    );

    let mut messages = Vec::with_capacity(MESSAGE_COUNT);
    for i in 0..MESSAGE_COUNT {
        let t = 1_000.0 + (i as f64) * 100.0;
        let id = format!("msg_{i:04}");
        let msg = match i % 4 {
            0 => fixture::user(
                &id,
                &format!(
                    "Investigate step {i}: check `crates/plasma-tui/src/transcript.rs` and report findings."
                ),
                t,
            ),
            1 => fixture::assistant(
                &id,
                t,
                t + 50.0,
                vec![
                    fixture::tool_completed(
                        &format!("call_{i}_r"),
                        "read",
                        json!({ "path": format!("crates/plasma-tui/src/file_{}.rs", i % 20) }),
                        "1\tfn example() {}\n2\tlet x = 42;\n",
                        t,
                        t + 15.0,
                    ),
                    fixture::tool_completed(
                        &format!("call_{i}_s"),
                        "shell",
                        json!({ "command": format!("cargo test -p plasma-tui -- test_{i}") }),
                        "running 1 test\ntest result: ok. 1 passed\nExit code: 0",
                        t + 15.0,
                        t + 40.0,
                    ),
                ],
            ),
            2 => fixture::assistant(
                &id,
                t,
                t + 60.0,
                vec![fixture::text(&format!(
                    "### Step {i} summary\n\nChecked module `{i}` and confirmed cache invalidation.\n\n```rust\nfn step_{i}(n: usize) -> usize {{\n    n.saturating_add({i})\n}}\n```\n\n- Verified wrapping at narrow widths\n- Verified cache stability across frames"
                ))],
            ),
            _ => {
                // Keep the very last message open/streaming so we can stream deltas into it.
                let mut m = fixture::assistant(
                    &id,
                    t,
                    t + 40.0,
                    vec![fixture::text(&format!(
                        "Completed pass {i} with **all** assertions green across tiers.\n\nReady for the next step."
                    ))],
                );
                if i + 1 == MESSAGE_COUNT
                    && let plasma_protocol::SessionMessage::Assistant(ref mut a) = m
                {
                    a.time.completed = None;
                    a.finish = None;
                }
                m
            }
        };
        messages.push(msg);
    }

    fixture::load(&mut state, messages);
    assert_eq!(state.transcript.len("ses_1"), MESSAGE_COUNT);
    state
}

fn avg_us(elapsed: Duration, iters: usize) -> f64 {
    elapsed.as_secs_f64() * 1_000_000.0 / (iters as f64)
}

#[test]
fn bench_and_verify_2000_message_session_frames() -> Test {
    let mut state = build_2000_message_session();
    let theme = Theme::new(ColorTier::TrueColor, GlyphTier::Blocks);

    // (d) Initial open / cold measure
    let t_open = Instant::now();
    let mut renderer = Renderer::new(theme);
    let initial = fullscreen_tail(&mut renderer, &mut state, 500_000.0, WIDTH, HEIGHT, theme);
    let open_elapsed = t_open.elapsed();
    let initial_wraps = renderer.wraps();
    assert!(initial.rows > MESSAGE_COUNT);
    assert!(initial_wraps > 0);

    // Breakdown of one warm frame (state.blocks + sequence + measure + append_view)
    let blocks = state.blocks();
    let subagents = transcript::subagents(&state.tasks, state.active_session());
    let items = transcript::sequence(&blocks, &subagents);

    let warm_iters = 50;
    let t_blocks = Instant::now();
    for _ in 0..warm_iters {
        let _ = std::hint::black_box(state.blocks());
    }
    let blocks_us = avg_us(t_blocks.elapsed(), warm_iters);

    let t_seq = Instant::now();
    for _ in 0..warm_iters {
        let _ = std::hint::black_box(transcript::sequence(&blocks, &subagents));
    }
    let seq_us = avg_us(t_seq.elapsed(), warm_iters);

    let t_measure = Instant::now();
    for _ in 0..warm_iters {
        let _ = std::hint::black_box(renderer.measure(&items, 500_000.0, WIDTH));
    }
    let measure_us = avg_us(t_measure.elapsed(), warm_iters);

    // (a) Typing in prompt (unchanged transcript)
    let wraps_before_typing = renderer.wraps();
    let type_iters = 50;
    let t_typing = Instant::now();
    for i in 0..type_iters {
        let ch = char::from(b'a' + (i % 26) as u8);
        state.composer.editor_mut().insert_char(ch);
        let view = fullscreen_tail(&mut renderer, &mut state, 500_000.0, WIDTH, HEIGHT, theme);
        std::hint::black_box(view.rows);
    }
    let typing_us = avg_us(t_typing.elapsed(), type_iters);
    let typing_wraps = renderer.wraps() - wraps_before_typing;

    // (b) Scrolling (page up / page down)
    let wraps_before_scroll = renderer.wraps();
    let scroll_iters = 40;
    let t_scroll = Instant::now();
    for i in 0..scroll_iters {
        if i % 2 == 0 {
            state.scroll.scroll(HEIGHT as isize);
        } else {
            state.scroll.scroll(-((HEIGHT / 2) as isize));
        }
        let view = fullscreen_tail(&mut renderer, &mut state, 500_000.0, WIDTH, HEIGHT, theme);
        std::hint::black_box(view.rows);
    }
    state.scroll.follow();
    let scroll_us = avg_us(t_scroll.elapsed(), scroll_iters);
    let scroll_wraps = renderer.wraps() - wraps_before_scroll;

    // (c) Streaming a delta into the last message (with per-stage breakdown)
    let wraps_before_stream = renderer.wraps();
    let stream_iters = 40;
    let last_id = format!("msg_{:04}", MESSAGE_COUNT - 1);
    let mut stream_update_dur = Duration::ZERO;
    let mut stream_blocks_dur = Duration::ZERO;
    let mut stream_seq_dur = Duration::ZERO;
    let mut stream_measure_dur = Duration::ZERO;
    let mut stream_view_dur = Duration::ZERO;
    let t_stream = Instant::now();
    for i in 0..stream_iters {
        let now = 500_100.0 + (i as f64) * 16.0;
        let evt = fixture::event(
            &format!("evt_delta_{i}"),
            "session.text.delta",
            now,
            json!({
                "sessionID": "ses_1",
                "assistantMessageID": last_id,
                "ordinal": 0,
                "delta": format!(" token_{i}"),
            }),
        );
        let t0 = Instant::now();
        update(&mut state, Msg::Event(Box::new(evt)));
        let t1 = Instant::now();
        let b = state.blocks();
        let t2 = Instant::now();
        let subs = transcript::subagents(&state.tasks, state.active_session());
        let it = transcript::sequence(&b, &subs);
        let t3 = Instant::now();
        let total = renderer.measure(&it, now, WIDTH);
        let t4 = Instant::now();
        let start = total.saturating_sub(HEIGHT);
        let mut lines = Vec::with_capacity(HEIGHT);
        let mut targets = Vec::with_capacity(HEIGHT);
        renderer.append_view(&it, start..total, now, WIDTH, &mut lines, &mut targets);
        let t5 = Instant::now();

        stream_update_dur += t1 - t0;
        stream_blocks_dur += t2 - t1;
        stream_seq_dur += t3 - t2;
        stream_measure_dur += t4 - t3;
        stream_view_dur += t5 - t4;
        if i + 1 == stream_iters {
            let tail_text: String = lines
                .iter()
                .map(|l| {
                    l.spans
                        .iter()
                        .map(|s| s.content.as_ref())
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                tail_text.contains(&format!("token_{i}")),
                "streamed tail delta must appear in viewport: {tail_text:?}"
            );
        }
        std::hint::black_box(lines.len());
    }
    let stream_us = avg_us(t_stream.elapsed(), stream_iters);
    let stream_wraps = renderer.wraps() - wraps_before_stream;

    // Also verify compact fullscreen mode on 2,000 messages keeps zero unchanged re-wraps
    // when typing, scrolling, or streaming into the tail message.
    state.settings.tools = Some("compact".to_string());
    renderer.set_compact(true);
    let compact_open = fullscreen_tail(&mut renderer, &mut state, 501_000.0, WIDTH, HEIGHT, theme);
    assert!(compact_open.rows > MESSAGE_COUNT / 2);
    let wraps_before_compact_type = renderer.wraps();
    state.composer.editor_mut().insert_char('z');
    let _ = fullscreen_tail(&mut renderer, &mut state, 501_000.0, WIDTH, HEIGHT, theme);
    assert_eq!(
        renderer.wraps() - wraps_before_compact_type,
        0,
        "compact mode typing must not re-wrap unchanged items"
    );
    let wraps_before_compact_stream = renderer.wraps();
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "evt_compact_delta",
            "session.text.delta",
            501_100.0,
            json!({
                "sessionID": "ses_1",
                "assistantMessageID": last_id,
                "ordinal": 0,
                "delta": " compact_tail_ok",
            }),
        ))),
    );
    let compact_tail = fullscreen_tail(&mut renderer, &mut state, 501_100.0, WIDTH, HEIGHT, theme);
    assert_eq!(
        renderer.wraps() - wraps_before_compact_stream,
        1,
        "compact mode streaming delta must re-wrap only the 1 tail item"
    );
    let compact_tail_text: String = compact_tail
        .lines
        .iter()
        .map(|l| {
            l.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(compact_tail_text.contains("compact_tail_ok"));

    eprintln!(
        "\n=== perf_2000 ({MESSAGE_COUNT} msgs, {} blocks, {} rows) ===\n\
         (d) initial open/measure : {:.2} ms (wraps={initial_wraps})\n\
             breakdown warm       : blocks={blocks_us:.1} µs | sequence={seq_us:.1} µs | measure={measure_us:.1} µs\n\
         (a) typing frame         : {typing_us:.1} µs/frame (wraps={typing_wraps})\n\
         (b) scroll frame         : {scroll_us:.1} µs/frame (wraps={scroll_wraps})\n\
         (c) streaming delta frame: {stream_us:.1} µs/frame (wraps={stream_wraps} for {stream_iters} deltas)\n\
             breakdown stream     : update={:.1} µs | blocks={:.1} µs | seq={:.1} µs | measure={:.1} µs | view={:.1} µs\n",
        blocks.len(),
        initial.rows,
        open_elapsed.as_secs_f64() * 1_000.0,
        avg_us(stream_update_dur, stream_iters),
        avg_us(stream_blocks_dur, stream_iters),
        avg_us(stream_seq_dur, stream_iters),
        avg_us(stream_measure_dur, stream_iters),
        avg_us(stream_view_dur, stream_iters),
    );

    assert_eq!(typing_wraps, 0, "typing must never re-wrap unchanged items");
    assert_eq!(
        scroll_wraps, 0,
        "scrolling must never re-wrap unchanged items"
    );
    assert_eq!(
        stream_wraps, stream_iters as u64,
        "streaming {stream_iters} deltas should re-wrap only the 1 tail item per delta"
    );
    // Generous regression ceilings so debug/CI builds never flake while still
    // catching O(N) per-frame regressions.
    assert!(
        typing_us < 5_000.0,
        "typing frame too slow on 2,000 messages: {typing_us:.1} µs"
    );
    assert!(
        scroll_us < 5_000.0,
        "scroll frame too slow on 2,000 messages: {scroll_us:.1} µs"
    );
    assert!(
        stream_us < 5_000.0,
        "streaming delta frame too slow on 2,000 messages: {stream_us:.1} µs"
    );

    Ok(())
}
