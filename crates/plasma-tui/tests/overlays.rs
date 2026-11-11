//! Overlay surfaces, the request zone, the switch page and the breadcrumb.

mod common;

use common as fixture;
use plasma_protocol::PermissionReply;
use plasma_tui::layout;
use plasma_tui::overlays::{OVERLAY_ROWS, request_zone, view};
use plasma_tui::runtime::{Screen, emission, render_screen};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{CatalogPart, Msg, Overlay, update};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::text::Line;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks, true)
}

fn text(lines: &[Line<'static>]) -> String {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn every_overlay_state_keeps_the_same_height() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Models,
        },
    );
    let loading = view(&state, 5_000.0, 80, theme()).ok_or("models is open")?;
    assert_eq!(loading.lines.len(), usize::from(OVERLAY_ROWS));
    assert!(text(&loading.lines).contains("loading"));

    update(
        &mut state,
        Msg::CatalogFailed {
            part: CatalogPart::Models,
            error: "offline".to_string(),
        },
    );
    let error = view(&state, 5_000.0, 80, theme()).ok_or("models is open")?;
    assert_eq!(error.lines.len(), usize::from(OVERLAY_ROWS));
    assert!(text(&error.lines).contains("error: offline"));

    update(&mut state, Msg::ModelsLoaded(Vec::new()));
    let empty = view(&state, 5_000.0, 80, theme()).ok_or("models is open")?;
    assert_eq!(empty.lines.len(), usize::from(OVERLAY_ROWS));
    assert!(text(&empty.lines).contains("no models"));

    update(&mut state, Msg::ModelsLoaded(vec![fixture::model("m1")]));
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "zzz".to_string(),
        },
    );
    let no_match = view(&state, 5_000.0, 80, theme()).ok_or("models is open")?;
    assert_eq!(no_match.lines.len(), usize::from(OVERLAY_ROWS));
    assert!(text(&no_match.lines).contains("no matching models"));

    update(
        &mut state,
        Msg::OverlayFilter {
            filter: String::new(),
        },
    );
    let items = view(&state, 5_000.0, 80, theme()).ok_or("models is open")?;
    assert_eq!(items.lines.len(), usize::from(OVERLAY_ROWS));
    assert!(text(&items.lines).contains("p/m1"));
    Ok(())
}

#[test]
fn the_session_switcher_shows_state_cost_and_last_activity() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::SessionsLoaded(vec![fixture::session("ses_b", Some("ses_1"), 1_000.0)]),
    );
    fixture::load_child(
        &mut state,
        "ses_b",
        vec![fixture::user("msg_b", "child work", 1_000.0)],
    );
    update(
        &mut state,
        Msg::Event(Box::new(fixture::event(
            "evt_b_running",
            "session.execution.started",
            1_100.0,
            serde_json::json!({ "sessionID": "ses_b" }),
        ))),
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Sessions,
        },
    );
    let overlay = view(&state, 121_000.0, 96, theme()).ok_or("sessions is open")?;
    let rendered = text(&overlay.lines);
    assert!(rendered.contains("child ses_b"), "{rendered}");
    assert!(rendered.contains("running"), "{rendered}");
    assert!(rendered.contains("$0.12"), "{rendered}");
    assert!(rendered.contains("ago"), "{rendered}");
    assert_eq!(overlay.lines.len(), usize::from(OVERLAY_ROWS));
    Ok(())
}

#[test]
fn the_session_switcher_shows_the_directory_scope_and_missing_rows() -> Test {
    let mut state = fixture::ready();
    let mut here = fixture::session("ses_here", None, 3_000.0);
    here.title = Some("here".to_string());
    here.location.directory = "/tmp/app".to_string();
    let mut far = fixture::session("ses_far", None, 2_000.0);
    far.title = Some("far".to_string());
    far.location.directory =
        "/very/long/path/that/keeps/going/and/going/until/it/must/be/cut/in/the/middle".to_string();
    let mut gone = fixture::session("ses_gone", None, 1_000.0);
    gone.title = Some("gone".to_string());
    gone.location.directory = "/tmp/gone".to_string();
    gone.missing = true;
    update(&mut state, Msg::SessionsLoaded(vec![here, far, gone]));
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Sessions,
        },
    );
    for (color, glyph) in [
        (ColorTier::TrueColor, GlyphTier::Blocks),
        (ColorTier::Ansi256, GlyphTier::Blocks),
        (ColorTier::Ansi16, GlyphTier::Blocks),
        (ColorTier::Mono, GlyphTier::Blocks),
        (ColorTier::TrueColor, GlyphTier::Ascii),
    ] {
        let theme = Theme::new(color, glyph, true);
        let overlay = view(&state, 121_000.0, 80, theme).ok_or("sessions is open")?;
        let rendered = text(&overlay.lines);
        assert!(rendered.contains("/tmp/app"), "{rendered}");
        assert!(rendered.contains("/tmp/gone (missing)"), "{rendered}");
        assert!(!rendered.contains("keeps/going/and/going"), "{rendered}");
        assert!(rendered.contains(theme.ellipsis()), "{rendered}");
        assert!(
            overlay.title.contains("all directories"),
            "{}",
            overlay.title
        );
        assert_eq!(overlay.lines.len(), usize::from(OVERLAY_ROWS));
    }
    update(&mut state, Msg::SessionsScope);
    let overlay = view(&state, 121_000.0, 80, theme()).ok_or("sessions is open")?;
    assert!(
        overlay.title.contains("this directory"),
        "{}",
        overlay.title
    );
    let hint: String = overlay
        .footer
        .ok_or("a footer")?
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect();
    assert!(hint.contains("tab all or this directory"), "{hint}");
    Ok(())
}

#[test]
fn the_agents_help_and_palette_overlays_render() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::SessionsLoaded(vec![fixture::session("ses_child", Some("ses_1"), 1_000.0)]),
    );
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Agents,
        },
    );
    let agents = view(&state, 5_000.0, 80, theme()).ok_or("agents is open")?;
    assert!(text(&agents.lines).contains("child ses_child"));

    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Help,
        },
    );
    let help = view(&state, 5_000.0, 80, theme()).ok_or("help is open")?;
    let rendered = text(&help.lines);
    assert!(rendered.contains("/help"), "{rendered}");
    assert!(rendered.contains("ctrl+g"), "{rendered}");
    assert_eq!(help.lines.len(), usize::from(OVERLAY_ROWS));
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "palette".to_string(),
        },
    );
    let help = view(&state, 5_000.0, 80, theme()).ok_or("help is open")?;
    assert!(text(&help.lines).contains("ctrl+p"));
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: String::new(),
        },
    );
    update(&mut state, Msg::PopOverlay);

    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Palette,
        },
    );
    update(
        &mut state,
        Msg::CommandsLoaded(vec![fixture::command("deploy")]),
    );
    let palette = view(&state, 5_000.0, 80, theme()).ok_or("palette is open")?;
    let rendered = text(&palette.lines);
    assert!(rendered.contains("/deploy"), "{rendered}");
    assert!(rendered.contains("/help"), "the client's commands follow");
    Ok(())
}

#[test]
fn a_long_overlay_scrolls_with_the_selection() -> Test {
    let mut state = fixture::ready();
    let commands: Vec<_> = (0..20)
        .map(|index| fixture::command(&format!("command{index}")))
        .collect();
    update(&mut state, Msg::CommandsLoaded(commands));
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Palette,
        },
    );
    for _ in 0..19 {
        update(&mut state, Msg::OverlayMove { delta: 1 });
    }
    let palette = view(&state, 5_000.0, 80, theme()).ok_or("palette is open")?;
    let rendered = text(&palette.lines);
    assert!(rendered.contains("/command19"), "{rendered}");
    assert!(
        !rendered.contains("/command0 "),
        "the window follows the selection"
    );
    assert_eq!(palette.lines.len(), usize::from(OVERLAY_ROWS));
    Ok(())
}

#[test]
fn the_request_zone_is_six_rows_and_scrolls() -> Test {
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_permission(fixture::permission("per_1", "shell", "cargo test"));
    requests.queue_permission(fixture::permission("per_2", "write", "src/lib.rs"));
    requests.queue_form(fixture::form("frm_1", "Release name", "name"));

    let zone = request_zone(&requests, &["ses_1".to_string()], 80, theme());
    assert!(zone.len() <= usize::from(layout::REQUEST_ROWS));
    let rendered = text(&zone);
    assert!(rendered.contains("! shell"), "{rendered}");
    assert!(rendered.contains("more waiting"), "{rendered}");
    assert!(
        !rendered.contains("write"),
        "the second request waits its turn"
    );

    let before = request_zone(&requests, &["ses_1".to_string()], 80, theme());
    requests.scroll_by(1, 10);
    let after = request_zone(&requests, &["ses_1".to_string()], 80, theme());
    assert_ne!(text(&before), text(&after), "the zone scrolls");
    assert_eq!(
        requests
            .permission_head()
            .map(|request| request.id.as_str()),
        Some("per_1"),
        "scrolling never changes who owns the answer"
    );
    Ok(())
}

#[test]
fn scrolling_a_short_permission_keeps_the_whole_prompt_visible() {
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_permission(fixture::permission("per_1", "shell", "cargo test"));
    let scope = ["ses_1".to_string()];
    let before = text(&request_zone(&requests, &scope, 80, theme()));
    for _ in 0..10 {
        requests.scroll_by(1, 10);
    }
    let after = text(&request_zone(&requests, &scope, 80, theme()));
    assert_eq!(before, after);
    assert!(after.contains("Allow once"), "{after}");
    assert!(after.contains("Reject"), "{after}");
}

#[test]
fn the_waiting_count_excludes_only_the_requests_shown() -> Test {
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(fixture::form("frm_1", "Release name", "name"));
    let mut other = fixture::permission("per_other", "shell", "ls");
    other.session_id = "ses_other".to_string();
    requests.queue_permission(other);
    let rendered = text(&request_zone(
        &requests,
        &["ses_1".to_string()],
        80,
        theme(),
    ));
    assert!(rendered.contains("Release name"), "{rendered}");
    assert!(
        !rendered.contains("more waiting"),
        "another session's request cannot be answered here: {rendered}"
    );
    requests.queue_permission(fixture::permission("per_mine", "shell", "ls"));
    requests.queue_permission(fixture::permission("per_next", "shell", "pwd"));
    let rendered = text(&request_zone(
        &requests,
        &["ses_1".to_string()],
        80,
        theme(),
    ));
    assert!(rendered.contains("1 more waiting"), "{rendered}");
    Ok(())
}

fn three_questions() -> Result<plasma_protocol::FormInfo, Box<dyn Error>> {
    let question = |key: &str| {
        serde_json::json!({
            "type": "string",
            "key": key,
            "title": format!("Question {key}"),
            "custom": true,
            "options": [
                { "value": "one", "label": "one" },
                { "value": "two", "label": "two" },
                { "value": "three", "label": "three" }
            ]
        })
    };
    Ok(serde_json::from_value(serde_json::json!({
        "id": "frm_tall",
        "sessionID": "ses_1",
        "title": "Questions",
        "fields": [question("q0"), question("q1"), question("q2")]
    }))?)
}

#[test]
fn a_tall_form_keeps_the_focused_field_and_the_hints_in_view() -> Test {
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(three_questions()?);
    let scope = ["ses_1".to_string()];
    let zone = request_zone(&requests, &scope, 80, theme());
    let rendered = text(&zone);
    assert!(
        zone.len() <= usize::from(layout::REQUEST_ROWS),
        "{rendered}"
    );
    assert!(rendered.contains("Question q0"), "{rendered}");
    assert!(rendered.contains("enter next"), "{rendered}");

    requests.focus_form("frm_tall", 2);
    let zone = request_zone(&requests, &scope, 80, theme());
    let rendered = text(&zone);
    assert!(
        zone.len() <= usize::from(layout::REQUEST_ROWS),
        "{rendered}"
    );
    assert!(rendered.contains("Question q2"), "{rendered}");
    assert!(rendered.contains("3. three"), "{rendered}");
    assert!(rendered.contains("enter submit"), "{rendered}");
    Ok(())
}

#[test]
fn a_request_takes_the_keys_from_an_open_completion_popup() {
    let mut state = fixture::ready();
    let idle =
        plasma_tui::runtime::key_context(&state, true, plasma_tui::keys::WorkflowInput::None);
    assert!(idle.popup);
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".to_string(),
            requests: vec![fixture::permission("per_1", "shell", "ls")],
        },
    );
    let context =
        plasma_tui::runtime::key_context(&state, true, plasma_tui::keys::WorkflowInput::None);
    assert!(!context.popup);
    assert!(context.permission);
    let mut keys = plasma_tui::keys::KeyState::default();
    let action = keys.dispatch(
        ratatui::crossterm::event::KeyEvent::new(
            ratatui::crossterm::event::KeyCode::Char('a'),
            ratatui::crossterm::event::KeyModifiers::NONE,
        ),
        &plasma_tui::keys::KeyMap::default(),
        &context,
    );
    assert_eq!(action, Some(plasma_tui::keys::Action::RequestAllowOnce));
}

#[test]
fn an_open_overlay_keeps_its_filter_keys_when_a_request_arrives() {
    use plasma_tui::keys::{Action, KeyMap, KeyState, WorkflowInput};
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: plasma_tui_core::Overlay::Models,
        },
    );
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".to_string(),
            requests: vec![fixture::permission("per_1", "shell", "ls")],
        },
    );
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".to_string(),
            forms: vec![fixture::form("frm_1", "Pick", "name")],
        },
    );
    let map = KeyMap::default();
    let mut keys = KeyState::default();
    let press = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let context = plasma_tui::runtime::key_context(&state, false, WorkflowInput::None);
    assert!(!context.permission && !context.form, "{context:?}");
    for (value, digit) in [('s', '1'), ('a', '2'), ('d', '3')] {
        assert_eq!(
            keys.dispatch(press(KeyCode::Char(value)), &map, &context),
            Some(Action::Insert(value)),
            "{value} filters the overlay"
        );
        assert_eq!(
            keys.dispatch(press(KeyCode::Char(digit)), &map, &context),
            Some(Action::Insert(digit))
        );
    }
    assert_eq!(
        keys.dispatch(press(KeyCode::Esc), &map, &context),
        Some(Action::Back),
        "esc closes the overlay instead of rejecting the request"
    );
    update(&mut state, Msg::PopOverlay);

    let closed = plasma_tui::runtime::key_context(&state, false, WorkflowInput::None);
    assert!(
        closed.permission,
        "the request owns the keys once the overlay closes"
    );
    assert_eq!(
        keys.dispatch(press(KeyCode::Char('s')), &map, &closed),
        Some(Action::RequestAllowAlways)
    );
}

#[test]
fn a_permission_prompt_strips_bidi_overrides() -> Test {
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_permission(fixture::permission(
        "per_1",
        "bash rm -rf ~/\u{202e}txt.gpj\u{2066}x\u{2069}\u{200f}",
        "/tmp/\u{202d}a\u{061c}",
    ));
    let zone = request_zone(&requests, &["ses_1".to_string()], 120, theme());
    let rendered = text(&zone);
    for bidi in [
        '\u{202e}', '\u{2066}', '\u{2069}', '\u{200f}', '\u{202d}', '\u{061c}',
    ] {
        assert!(!rendered.contains(bidi), "{bidi:?} survived: {rendered:?}");
    }
    assert!(rendered.contains("bash rm -rf ~/txt.gpjx"), "{rendered}");
    Ok(())
}

#[test]
fn a_pending_form_shows_its_field_and_validation_error() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_1".to_string(),
            forms: vec![fixture::form("frm_1", "Release name", "name")],
        },
    );
    update(
        &mut state,
        Msg::ReplyForm {
            form_id: "frm_1".to_string(),
        },
    );
    let zone = request_zone(&state.requests, &["ses_1".to_string()], 80, theme());
    let rendered = text(&zone);
    assert!(rendered.contains("Release name"), "{rendered}");
    assert!(
        rendered.contains("› ▊"),
        "a free-text field shows its cursor: {rendered}"
    );
    assert!(rendered.contains("name is required"), "{rendered}");
    assert!(
        rendered.contains("enter submit · esc dismiss"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn a_choice_lists_its_options_and_a_subagent_form_names_its_session() -> Test {
    let mut state = fixture::ready();
    let pending = serde_json::from_value(serde_json::json!({
        "id": "frm_child",
        "sessionID": "ses_child",
        "title": "Pick a plan",
        "fields": [{
            "type": "string", "key": "q0", "title": "Plan", "custom": true,
            "options": [{ "value": "Small", "label": "Small" }, { "value": "Large", "label": "Large" }]
        }]
    }))?;
    update(
        &mut state,
        Msg::FormsLoaded {
            session_id: "ses_child".to_string(),
            forms: vec![pending],
        },
    );
    state.requests.move_form_option("frm_child", 1);
    let scope = ["ses_1".to_string(), "ses_child".to_string()];
    let rendered = text(&request_zone(&state.requests, &scope, 120, theme()));
    assert!(rendered.contains("from subagent ses_child"), "{rendered}");
    assert!(rendered.contains("\n  1. Small\n"), "{rendered}");
    assert!(rendered.contains("\n› 2. Large\n"), "{rendered}");
    assert!(rendered.contains("\n  3. Type something"), "{rendered}");
    state.requests.move_form_option("frm_child", 1);
    state.requests.toggle_form("frm_child");
    let rendered = text(&request_zone(&state.requests, &scope, 120, theme()));
    assert!(
        rendered.contains("\n› 3.  ▊"),
        "a typed space shows before the cursor: {rendered}"
    );
    assert!(
        rendered.ends_with("↑↓ choose · enter submit · esc dismiss"),
        "{rendered}"
    );
    assert!(
        request_zone(&state.requests, &scope[..1], 120, theme()).is_empty(),
        "outside the scope the form stays hidden"
    );
    Ok(())
}

#[test]
fn a_switch_emits_the_recent_page_with_an_omission_line() -> Test {
    let mut state = fixture::ready();
    let mut messages = Vec::new();
    for index in 0..20 {
        messages.push(fixture::assistant(
            &format!("msg_old{index}"),
            200.0 + f64::from(index),
            300.0 + f64::from(index),
            vec![fixture::text(&format!("old reply {index}"))],
        ));
    }
    messages.push(fixture::user("msg_turn", "the last turn", 400.0));
    for index in 0..39 {
        messages.push(fixture::assistant(
            &format!("msg_a{index}"),
            500.0 + f64::from(index),
            600.0 + f64::from(index),
            vec![fixture::text(&format!("reply {index}"))],
        ));
    }
    fixture::load(&mut state, messages);

    let mut renderer = Renderer::new(theme());
    let page = emission(&mut renderer, &state, 5_000.0, 80).ok_or("a session is active")?;
    assert!(
        page.omitted.is_some(),
        "older messages produce the explicit omission line"
    );
    let rendered = text(&page.rows);
    assert!(rendered.contains("reply 38"), "{rendered}");
    assert!(rendered.contains("the last turn"), "{rendered}");
    assert!(
        !rendered.contains("old reply 7"),
        "the page starts at the retained window, not the whole history"
    );
    assert!(
        !rendered.contains("old reply 0"),
        "the omitted range is not emitted"
    );
    assert_eq!(page.ids.len(), 50);
    Ok(())
}

#[test]
fn a_deliberate_reemit_keeps_the_whole_retained_window() -> Test {
    let mut state = fixture::ready();
    let mut messages = Vec::new();
    for index in 0..60 {
        messages.push(fixture::assistant(
            &format!("msg_a{index}"),
            100.0 + f64::from(index),
            200.0 + f64::from(index),
            vec![fixture::text(&format!("reply {index}"))],
        ));
    }
    fixture::load(&mut state, messages);
    let mut renderer = Renderer::new(theme());
    let page = plasma_tui::runtime::reemit(&mut renderer, &state, 5_000.0, 80)
        .ok_or("a session is active")?;
    assert!(page.omitted.is_none(), "a re-emit writes no omission line");
    assert_eq!(page.ids.len(), 60);
    let rendered = text(&page.rows);
    assert!(rendered.contains("reply 0"), "the whole window is kept");
    assert!(rendered.contains("reply 59"));
    Ok(())
}

#[test]
fn a_child_session_renders_behind_a_breadcrumb() -> Test {
    let backend = TestBackend::new(60, 16);
    let mut terminal = Terminal::new(backend)?;
    let screen = Screen {
        breadcrumb: Some(Line::from("parent session › child session")),
        tail: vec![Line::from("child tail")],
        request: Vec::new(),
        popup: Vec::new(),
        live: None,
        agents: Vec::new(),
        rule: Some(layout::rule_line(60, theme())),
        prompt: vec![Line::from("› ")],
        status: Line::from("status"),
    };
    terminal.draw(|frame| render_screen(frame, &screen, theme()))?;
    let buffer = terminal.backend().buffer();
    let row = |y: u16| {
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    };
    assert!(row(0).contains("parent session › child session"));
    assert!(row(1).contains("child tail"));
    Ok(())
}

#[test]
fn a_rejected_prompt_renders_its_text_reason_and_retry() -> Test {
    let mut state = fixture::ready();
    state.composer.set_draft("please deploy");
    update(&mut state, Msg::SubmitPrompt);
    update(
        &mut state,
        Msg::PromptRejected {
            client_id: "local-1".to_string(),
            reason: "server offline".to_string(),
        },
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let rendered = format!(
        "{}\n{}",
        text(&plasma_tui::transcript::commit_lines(&plan)),
        text(&plasma_tui::transcript::tail_lines(&plan))
    );
    assert!(rendered.contains("please deploy"), "{rendered}");
    assert!(rendered.contains("server offline"), "{rendered}");
    assert!(rendered.contains("retry"), "{rendered}");
    Ok(())
}

#[test]
fn a_permission_answer_commits_one_record_line() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            session_id: "ses_1".to_string(),
            requests: vec![fixture::permission("per_1", "shell", "cargo test")],
        },
    );
    update(
        &mut state,
        Msg::ReplyPermission {
            request_id: "per_1".to_string(),
            decision: PermissionReply::Once,
        },
    );
    let mut renderer = Renderer::new(theme());
    let plan = renderer.plan(&state.blocks(), &[], false, 5_000.0, 80);
    let rendered = text(&plasma_tui::transcript::commit_lines(&plan));
    assert!(rendered.contains("allowed once shell cargo test"));
    assert_eq!(plan.commit.len(), 1);
    Ok(())
}

#[test]
fn opening_a_child_and_pressing_escape_returns_to_the_parent_page() -> Test {
    use plasma_tui::runtime::Trail;
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u1", "split the work", 100.0),
            fixture::assistant("msg_a1", 110.0, 200.0, vec![fixture::text("parent reply")]),
        ],
    );
    let mut renderer = Renderer::new(theme());
    let before = text(
        &emission(&mut renderer, &state, 5_000.0, 80)
            .ok_or("no page")?
            .rows,
    );

    let mut trail = Trail::default();
    trail.enter(state.active_session(), "ses_a");
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_a".to_string(),
        },
    );
    fixture::load_child(
        &mut state,
        "ses_a",
        vec![fixture::assistant(
            "msg_c1",
            120.0,
            150.0,
            vec![fixture::text("child reply")],
        )],
    );
    let child = text(
        &emission(&mut Renderer::new(theme()), &state, 5_000.0, 80)
            .ok_or("no page")?
            .rows,
    );
    assert!(child.contains("child reply") && !child.contains("parent reply"));
    assert_eq!(trail.parents(), ["ses_1".to_string()]);

    let parent = trail.back().ok_or("escape has a parent to return to")?;
    update(&mut state, Msg::SelectSession { session_id: parent });
    assert_eq!(state.active_session(), Some("ses_1"));
    assert!(trail.is_empty());
    let after = text(
        &emission(&mut Renderer::new(theme()), &state, 5_000.0, 80)
            .ok_or("no page")?
            .rows,
    );
    assert_eq!(after, before, "the parent comes back with the same page");
    Ok(())
}

#[test]
fn a_pending_permission_replaces_the_draft_inside_the_composer_box() -> Test {
    let mut state = fixture::ready();
    state.composer.set_draft("half typed");
    let draft = text(&plasma_tui::runtime::composer_contents(
        &state,
        60,
        20,
        theme(),
    ));
    assert!(draft.contains("half typed"), "{draft}");

    state
        .requests
        .queue_permission(fixture::permission("per_1", "shell", "cargo test"));
    let rows = plasma_tui::runtime::composer_contents(&state, 60, 20, theme());
    let rendered = text(&rows);
    assert!(
        !rendered.contains("half typed"),
        "the request takes the box: {rendered}"
    );
    assert_eq!(
        rendered,
        "! shell\n  cargo test\n    1. Allow once\n    2. Allow always\n    3. Reject\n  1/a allow · 2/s always · 3/d/esc reject"
    );
    assert!(
        rows.iter()
            .all(|line| layout::measured(line) <= usize::from(60 - layout::COMPOSER_INSET)),
        "every row fits inside the box"
    );

    let screen = Screen {
        prompt: rows,
        status: Line::from("status"),
        ..Screen::default()
    };
    let mut terminal = Terminal::new(TestBackend::new(60, 16))?;
    terminal.draw(|frame| render_screen(frame, &screen, theme()))?;
    let buffer = terminal.backend().buffer();
    let row = |y: u16| {
        (0..60)
            .map(|x| buffer[(x, y)].symbol().to_string())
            .collect::<String>()
    };
    assert!(row(7).starts_with('╭'), "{}", row(7));
    assert!(row(8).starts_with("│ ! shell"), "{}", row(8));
    assert!(row(13).starts_with("│   1/a allow ·"), "{}", row(13));
    assert!(row(14).starts_with('╰'), "{}", row(14));
    Ok(())
}

#[test]
fn the_help_sheet_renders_groups_and_scrolls_to_the_keys() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Help,
        },
    );
    let help = view(&state, 5_000.0, 100, theme()).ok_or("help is open")?;
    let rendered = text(&help.lines);
    let first = rendered.lines().next().unwrap_or_default();
    assert_eq!(first, "app", "a section title starts the sheet");
    assert!(rendered.contains("/exit"), "{rendered}");
    assert!(rendered.contains("(also /quit, /q)"), "{rendered}");
    let rows = plasma_tui_core::help_rows(&state).len();
    update(
        &mut state,
        Msg::OverlayMove {
            delta: rows as isize - 1,
        },
    );
    let help = view(&state, 5_000.0, 100, theme()).ok_or("help is open")?;
    let rendered = text(&help.lines);
    assert!(
        rendered.contains("cycle the agent status filter"),
        "{rendered}"
    );
    assert!(rendered.contains("dismiss the popup"), "{rendered}");
    assert_eq!(help.lines.len(), usize::from(OVERLAY_ROWS));
    Ok(())
}

#[test]
fn the_btw_answer_wraps_and_the_settings_list_their_values() -> Test {
    let mut state = fixture::ready();
    state.unsupported = plasma_tui_core::Unsupported(&[]);
    state.composer.set_draft("/btw why?");
    update(&mut state, Msg::SubmitPrompt);
    let asking = view(&state, 5_000.0, 40, theme()).ok_or("btw is open")?;
    assert!(text(&asking.lines).contains("loading"));
    update(
        &mut state,
        Msg::BtwAnswered {
            question: "why?".to_string(),
            answer: Ok(
                "because the cache is cold and the first build compiles every crate".to_string(),
            ),
        },
    );
    let answer = view(&state, 5_000.0, 40, theme()).ok_or("btw is open")?;
    let rendered = text(&answer.lines);
    assert!(rendered.starts_with("btw: why?"), "{rendered}");
    assert!(
        rendered.contains("every crate"),
        "the answer wraps: {rendered}"
    );

    update(&mut state, Msg::PopOverlay);
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Settings,
        },
    );
    let settings = view(&state, 5_000.0, 100, theme()).ok_or("settings is open")?;
    let rendered = text(&settings.lines);
    assert_eq!(settings.title, "settings");
    for expected in [
        "› screen              fullscreen  inline",
        "  reasoning           shown  hidden",
        "  theme               auto  truecolor  256  16  mono",
        "this session",
        "  fast                off",
        "  reasoning here      shown",
        "server",
        "  connection          connected",
    ] {
        assert!(rendered.contains(expected), "{expected}: {rendered}");
    }
    let hint: String = settings
        .footer
        .ok_or("a footer")?
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(hint.starts_with("enter or ←→ change"), "{hint}");
    let ascii = plasma_tui::theme::Theme::new(
        plasma_tui::theme::ColorTier::Mono,
        plasma_tui::theme::GlyphTier::Ascii,
        true,
    );
    let plain = view(&state, 5_000.0, 100, ascii).ok_or("settings is open")?;
    assert!(text(&plain.lines).is_ascii());
    let plain_hint: String = plain
        .footer
        .ok_or("a footer")?
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(plain_hint.starts_with("enter or <> change"), "{plain_hint}");

    for _ in 0..4 {
        update(&mut state, Msg::OverlayMove { delta: 1 });
    }
    let moved = text(
        &view(&state, 5_000.0, 100, theme())
            .ok_or("settings is open")?
            .lines,
    );
    assert!(
        moved.contains("› fast"),
        "the cursor skips the section title: {moved}"
    );
    update(&mut state, Msg::OverlayMove { delta: -1 });
    let back = text(
        &view(&state, 5_000.0, 100, theme())
            .ok_or("settings is open")?
            .lines,
    );
    assert!(
        back.contains("› tool calls          compact  full"),
        "{back}"
    );
    update(&mut state, Msg::OverlayMove { delta: -1 });
    let fx = update(&mut state, Msg::OverlaySideways { delta: -1 });
    assert!(!fx.is_empty());
    assert_eq!(
        state.settings.theme_name(),
        "mono",
        "← steps back and wraps"
    );
    Ok(())
}

#[test]
fn list_overlays_pin_a_key_hint_naming_what_enter_does() -> Test {
    let line = |footer: Option<Line<'static>>| -> Result<String, String> {
        let footer = footer.ok_or("a footer")?;
        Ok(footer
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect())
    };
    for (overlay, accept) in [
        (Overlay::Models, "enter switch model"),
        (Overlay::Sessions, "enter switch"),
        (Overlay::Skills, "enter mention"),
        (Overlay::Help, "enter use"),
    ] {
        let mut state = fixture::ready();
        update(&mut state, Msg::PushOverlay { overlay });
        let shown = view(&state, 5_000.0, 80, theme()).ok_or("the overlay is drawn")?;
        let hint = line(shown.footer)?;
        assert!(hint.starts_with(accept), "{overlay:?}: {hint}");
        assert!(
            hint.contains("type to filter") && hint.ends_with("esc close"),
            "{overlay:?}: {hint}"
        );
    }
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Approvals,
        },
    );
    let shown = view(&state, 5_000.0, 80, theme()).ok_or("the approvals are drawn")?;
    let hint = line(shown.footer)?;
    assert!(
        hint.contains("x revoke") && !hint.contains("filter"),
        "{hint}"
    );
    Ok(())
}

#[test]
fn questions_show_one_at_a_time_with_tabs_descriptions_and_ticks() -> Test {
    let form: plasma_protocol::FormInfo = serde_json::from_value(serde_json::json!({
        "id": "frm_q",
        "sessionID": "ses_1",
        "title": "Questions",
        "fields": [
            {
                "type": "string", "key": "q0", "title": "Auth",
                "description": "Which auth method should we use?", "custom": true,
                "options": [
                    { "value": "OAuth", "label": "OAuth", "description": "Use the provider's login flow" },
                    { "value": "API key", "label": "API key", "description": "Simple, works offline" }
                ]
            },
            { "type": "string", "key": "q1", "title": "Name", "description": "What should we call it?" }
        ]
    }))?;
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(form);
    let scope = ["ses_1".to_string()];
    let rendered = text(&request_zone(&requests, &scope, 80, theme()));
    assert!(rendered.starts_with("Auth   Name\n"), "{rendered}");
    assert!(
        rendered.contains("Which auth method should we use?"),
        "{rendered}"
    );
    assert!(
        rendered.contains("› 1. OAuth\n     Use the provider's login flow"),
        "{rendered}"
    );
    assert!(
        !rendered.contains("What should we call it?"),
        "one question at a time: {rendered}"
    );
    assert!(
        rendered.ends_with("←→ question · enter next · esc dismiss"),
        "{rendered}"
    );

    requests.pick_form_option("frm_q");
    assert!(!requests.form_at_last("frm_q"));
    requests.focus_form("frm_q", 1);
    assert!(requests.form_at_last("frm_q"));
    let rendered = text(&request_zone(&requests, &scope, 80, theme()));
    assert!(rendered.starts_with("✓ Auth   Name\n"), "{rendered}");
    assert!(rendered.contains("What should we call it?"), "{rendered}");
    assert!(
        rendered.ends_with("←→ question · enter submit · esc dismiss"),
        "{rendered}"
    );
    Ok(())
}

#[test]
fn every_choice_stays_listed_when_descriptions_do_not_fit() -> Test {
    let options: Vec<serde_json::Value> = (1..=6)
        .map(|n| serde_json::json!({ "value": format!("o{n}"), "label": format!("Option {n}"), "description": format!("why option {n}") }))
        .collect();
    let form: plasma_protocol::FormInfo = serde_json::from_value(serde_json::json!({
        "id": "frm_many", "sessionID": "ses_1", "title": "Questions",
        "fields": [{ "type": "string", "key": "q0", "title": "Pick", "description": "Which one?", "custom": true, "options": options }]
    }))?;
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(form);
    let scope = ["ses_1".to_string()];
    let roomy = text(&plasma_tui::overlays::request_zone_in(
        &requests,
        &scope,
        80,
        30,
        theme(),
    ));
    assert!(
        (1..=6).all(|n| roomy.contains(&format!("why option {n}"))),
        "{roomy}"
    );
    let tight = text(&plasma_tui::overlays::request_zone_in(
        &requests,
        &scope,
        80,
        12,
        theme(),
    ));
    assert!(
        (1..=6).all(|n| tight.contains(&format!("{n}. Option {n}"))),
        "{tight}"
    );
    assert!(
        tight.contains("why option 1") && !tight.contains("why option 2"),
        "{tight}"
    );
    assert!(
        tight.contains("Which one?") && tight.ends_with("esc dismiss"),
        "{tight}"
    );
    Ok(())
}

#[test]
fn pick_one_lists_check_the_current_choice_without_state_words() -> Test {
    let mut state = fixture::ready();
    for tier in [
        plasma_tui::theme::GlyphTier::Blocks,
        plasma_tui::theme::GlyphTier::Ascii,
    ] {
        let theme =
            plasma_tui::theme::Theme::new(plasma_tui::theme::ColorTier::TrueColor, tier, true);
        update(
            &mut state,
            Msg::PushOverlay {
                overlay: Overlay::Themes,
            },
        );
        let shown = text(
            &view(&state, 5_000.0, 100, theme)
                .ok_or("themes is open")?
                .lines,
        );
        assert!(
            !shown.contains("ready") && !shown.contains("running"),
            "{shown}"
        );
        assert!(
            shown.contains(&format!("auto {}", theme.check())),
            "{shown}"
        );
        update(&mut state, Msg::PopOverlay);
    }
    Ok(())
}
