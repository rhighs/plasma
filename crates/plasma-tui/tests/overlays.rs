//! Overlay surfaces, the request zone and the switch page.

mod common;

use common as fixture;
use plasma_protocol::PermissionReply;
use plasma_tui::keys::{Action, KeyMap, KeyState};
use plasma_tui::layout;
use plasma_tui::overlays::{OVERLAY_ROWS, request_zone, view};
use plasma_tui::runtime::{emission, key_context};
use plasma_tui::theme::{ColorTier, GlyphTier, Theme};
use plasma_tui::transcript::Renderer;
use plasma_tui_core::{CatalogPart, Msg, Overlay, update};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::text::Line;
use std::error::Error;

type Test = Result<(), Box<dyn Error>>;

fn theme() -> Theme {
    Theme::new(ColorTier::TrueColor, GlyphTier::Blocks)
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

fn press(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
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
    let check = |state: &plasma_tui_core::AppState, expected: &str| -> Test {
        let shown = view(state, 5_000.0, 80, theme()).ok_or("models is open")?;
        assert_eq!(shown.lines.len(), usize::from(OVERLAY_ROWS));
        assert!(text(&shown.lines).contains(expected), "{expected}");
        Ok(())
    };
    check(&state, "loading")?;
    update(
        &mut state,
        Msg::CatalogFailed {
            part: CatalogPart::Models,
            error: "offline".to_string(),
        },
    );
    check(&state, "error: offline")?;
    update(&mut state, Msg::ModelsLoaded(Vec::new()));
    check(&state, "no models")?;
    update(&mut state, Msg::ModelsLoaded(vec![fixture::model("m1")]));
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: "zzz".to_string(),
        },
    );
    check(&state, "no matching models")?;
    update(
        &mut state,
        Msg::OverlayFilter {
            filter: String::new(),
        },
    );
    check(&state, "p/m1")
}

#[test]
fn the_session_switcher_shows_the_directory_scope_and_missing_rows() -> Test {
    let mut state = fixture::ready();
    let mut here = fixture::session("ses_here", None, 3_000.0);
    here.location.directory = "/tmp/app".to_string();
    let mut far = fixture::session("ses_far", None, 2_000.0);
    far.location.directory =
        "/very/long/path/that/keeps/going/and/going/until/it/must/be/cut/in/the/middle".to_string();
    let mut gone = fixture::session("ses_gone", None, 1_000.0);
    gone.location.directory = "/tmp/gone".to_string();
    gone.missing = true;
    update(&mut state, Msg::SessionsLoaded(vec![here, far, gone]));
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Sessions,
        },
    );
    let overlay = view(&state, 121_000.0, 80, theme()).ok_or("sessions is open")?;
    let rendered = text(&overlay.lines);
    assert!(rendered.contains("/tmp/app"), "{rendered}");
    assert!(rendered.contains("/tmp/gone (missing)"), "{rendered}");
    assert!(!rendered.contains("keeps/going/and/going"), "{rendered}");
    assert!(overlay.title.contains("all directories"));
    update(&mut state, Msg::SessionsScope);
    let overlay = view(&state, 121_000.0, 80, theme()).ok_or("sessions is open")?;
    assert!(overlay.title.contains("this directory"));
    Ok(())
}

#[test]
fn a_long_overlay_scrolls_with_the_selection() -> Test {
    let mut state = fixture::ready();
    let commands: Vec<_> = (0..20)
        .map(|i| fixture::command(&format!("command{i}")))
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
    assert!(!rendered.contains("/command0 "), "{rendered}");
    assert_eq!(palette.lines.len(), usize::from(OVERLAY_ROWS));
    Ok(())
}

#[test]
fn the_request_zone_scrolls_and_counts_only_answerable_requests() {
    let scope = ["ses_1".to_string()];
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(fixture::form("frm_1", "Release name", "name"));
    let mut other = fixture::permission("per_other", "shell", "ls");
    other.session_id = "ses_other".to_string();
    requests.queue_permission(other);
    let rendered = text(&request_zone(&requests, &scope, 80, theme()));
    assert!(rendered.contains("Release name"), "{rendered}");
    assert!(!rendered.contains("more waiting"), "{rendered}");

    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_permission(fixture::permission("per_1", "shell", "cargo test"));
    requests.queue_permission(fixture::permission("per_2", "write", "src/lib.rs"));
    let before = request_zone(&requests, &scope, 80, theme());
    assert!(before.len() <= usize::from(layout::REQUEST_ROWS));
    let rendered = text(&before);
    assert!(rendered.contains("1 more waiting"), "{rendered}");
    assert!(!rendered.contains("write"), "{rendered}");
    requests.scroll_by(1, 10);
    assert_eq!(
        requests.permissions().first().map(|r| r.id.as_str()),
        Some("per_1")
    );
}

#[test]
fn a_tall_form_keeps_the_focused_field_in_view() -> Test {
    let question = |key: &str| {
        serde_json::json!({
            "type": "string", "key": key, "title": format!("Question {key}"), "custom": true,
            "options": [{ "value": "one", "label": "one" }, { "value": "two", "label": "two" }, { "value": "three", "label": "three" }]
        })
    };
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(serde_json::from_value(serde_json::json!({
        "id": "frm_tall", "sessionID": "ses_1", "title": "Questions",
        "fields": [question("q0"), question("q1"), question("q2")]
    }))?);
    let scope = ["ses_1".to_string()];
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
fn a_multi_question_form_names_each_question_once() -> Test {
    let question = |key: &str, title: &str| serde_json::json!({ "type": "string", "key": key, "title": title, "custom": true });
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(serde_json::from_value(serde_json::json!({
        "id": "frm_two", "sessionID": "ses_1", "title": "Question",
        "fields": [question("q0", "Which color?"), question("q1", "What label?")]
    }))?);
    let scope = ["ses_1".to_string()];
    let rendered = text(&request_zone(&requests, &scope, 80, theme()));
    assert_eq!(rendered.matches("Which color?").count(), 1, "{rendered}");
    Ok(())
}

fn question_form(titles: &[&str]) -> Result<plasma_tui_core::Requests, Box<dyn Error>> {
    let fields: Vec<_> = titles
        .iter()
        .enumerate()
        .map(|(i, t)| serde_json::json!({ "type": "string", "key": format!("q{i}"), "title": t, "custom": true }))
        .collect();
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(serde_json::from_value(serde_json::json!({
        "id": "frm_q", "sessionID": "ses_1", "title": "Question",
        "metadata": { "kind": "question" }, "fields": fields
    }))?);
    Ok(requests)
}

#[test]
fn a_single_question_shows_its_text_once() -> Test {
    let q = "Which database should the migration target, and should it keep the legacy schema?";
    let requests = question_form(&[q])?;
    let scope = ["ses_1".to_string()];
    let rendered = text(&request_zone(&requests, &scope, 40, theme()));
    let flat = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(flat.matches(q).count(), 1, "{rendered}");
    assert!(!rendered.contains('…'), "{rendered}");
    Ok(())
}

#[test]
fn several_questions_show_the_focused_text_once() -> Test {
    let q0 = "Which color should the header use for the new release banner?";
    let requests = question_form(&[q0, "What label?"])?;
    let scope = ["ses_1".to_string()];
    let rendered = text(&request_zone(&requests, &scope, 40, theme()));
    let flat = rendered.split_whitespace().collect::<Vec<_>>().join(" ");
    assert_eq!(flat.matches(q0).count(), 1, "{rendered}");
    assert_eq!(rendered.matches("What label?").count(), 0, "{rendered}");
    Ok(())
}

#[test]
fn a_request_takes_the_keys_from_a_popup_but_not_from_an_open_overlay() {
    let map = KeyMap::default();
    let mut keys = KeyState::default();
    let mut state = fixture::ready();
    assert!(key_context(&state, true).popup);
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            generation,
            session_id: "ses_1".to_string(),
            requests: vec![fixture::permission("per_1", "shell", "ls")],
        },
    );
    let ctx = key_context(&state, true);
    assert!(!ctx.popup && ctx.permission);
    assert_eq!(
        keys.dispatch(press('a'), &map, &ctx),
        Some(Action::RequestAllowOnce)
    );

    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Models,
        },
    );
    let ctx = key_context(&state, false);
    assert!(!ctx.permission && !ctx.form, "{ctx:?}");
    assert_eq!(
        keys.dispatch(press('s'), &map, &ctx),
        Some(Action::Insert('s'))
    );
    assert_eq!(
        keys.dispatch(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &map, &ctx),
        Some(Action::Back)
    );
    update(&mut state, Msg::PopOverlay);
    let ctx = key_context(&state, false);
    assert_eq!(
        keys.dispatch(press('s'), &map, &ctx),
        Some(Action::RequestAllowAlways)
    );
}

#[test]
fn a_permission_prompt_strips_bidi_overrides() {
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_permission(fixture::permission(
        "per_1",
        "bash rm -rf ~/\u{202e}txt.gpj\u{2066}x\u{2069}\u{200f}",
        "/tmp/\u{202d}a\u{061c}",
    ));
    let rendered = text(&request_zone(
        &requests,
        &["ses_1".to_string()],
        120,
        theme(),
    ));
    for bidi in [
        '\u{202e}', '\u{2066}', '\u{2069}', '\u{200f}', '\u{202d}', '\u{061c}',
    ] {
        assert!(!rendered.contains(bidi), "{bidi:?} survived: {rendered:?}");
    }
    assert!(rendered.contains("bash rm -rf ~/txt.gpjx"), "{rendered}");
}

#[test]
fn a_pending_form_shows_its_validation_error() {
    let mut state = fixture::ready();
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::FormsLoaded {
            generation,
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
    let rendered = text(&request_zone(
        &state.requests,
        &["ses_1".to_string()],
        80,
        theme(),
    ));
    assert!(rendered.contains("Release name"), "{rendered}");
    assert!(rendered.contains("name is required"), "{rendered}");
    let zone = plasma_tui::overlays::request_zone_in(
        &state.requests,
        &["ses_1".to_string()],
        80,
        4,
        theme(),
    );
    let rendered = text(&zone);
    assert_eq!(zone.len(), 4);
    assert!(rendered.contains("Release name"), "{rendered}");
    assert!(rendered.contains("name is required"), "{rendered}");
    assert!(rendered.contains("enter submit"), "{rendered}");
}

#[test]
fn a_subagent_choice_names_its_session_and_stays_out_of_scope_elsewhere() -> Test {
    let mut state = fixture::ready();
    let pending = serde_json::from_value(serde_json::json!({
        "id": "frm_child", "sessionID": "ses_child", "title": "Pick a plan",
        "fields": [{
            "type": "string", "key": "q0", "title": "Plan", "custom": true,
            "options": [{ "value": "Small", "label": "Small" }, { "value": "Large", "label": "Large" }]
        }]
    }))?;
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::FormsLoaded {
            generation,
            session_id: "ses_child".to_string(),
            forms: vec![pending],
        },
    );
    state.requests.move_form_option("frm_child", 1);
    let scope = ["ses_1".to_string(), "ses_child".to_string()];
    let rendered = text(&request_zone(&state.requests, &scope, 120, theme()));
    assert!(rendered.contains("ses_child"), "{rendered}");
    assert!(rendered.contains("› 2. Large"), "{rendered}");
    assert!(rendered.contains("3. other"), "{rendered}");
    assert!(request_zone(&state.requests, &scope[..1], 120, theme()).is_empty());
    Ok(())
}

#[test]
fn questions_show_one_at_a_time_and_every_choice_survives_a_tight_zone() -> Test {
    let options: Vec<serde_json::Value> = (1..=6)
        .map(|n| serde_json::json!({ "value": format!("o{n}"), "label": format!("Option {n}"), "description": format!("why option {n}") }))
        .collect();
    let form: plasma_protocol::FormInfo = serde_json::from_value(serde_json::json!({
        "id": "frm_q", "sessionID": "ses_1", "title": "Questions",
        "fields": [
            { "type": "string", "key": "q0", "title": "Pick", "description": "Which one?", "custom": true, "options": options },
            { "type": "string", "key": "q1", "title": "Name", "description": "What should we call it?" }
        ]
    }))?;
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(form);
    let scope = ["ses_1".to_string()];
    let zone = |requests: &plasma_tui_core::Requests, rows: usize| {
        text(&plasma_tui::overlays::request_zone_in(
            requests,
            &scope,
            80,
            rows,
            theme(),
        ))
    };
    let roomy = zone(&requests, 30);
    assert!(
        (1..=6).all(|n| roomy.contains(&format!("why option {n}"))),
        "{roomy}"
    );
    assert!(!roomy.contains("What should we call it?"), "{roomy}");
    let tight = zone(&requests, 14);
    assert!(
        (1..=6).all(|n| tight.contains(&format!("{n}. Option {n}"))),
        "{tight}"
    );
    assert!(
        tight.contains("Which one?") && !tight.contains("why option 2"),
        "{tight}"
    );

    requests.pick_form_option("frm_q");
    assert!(!requests.form_at_last("frm_q"));
    requests.focus_form("frm_q", 1);
    assert!(requests.form_at_last("frm_q"));
    let rendered = zone(&requests, 30);
    assert!(rendered.contains("What should we call it?"), "{rendered}");
    assert!(rendered.contains("enter submit"), "{rendered}");
    Ok(())
}

#[test]
fn tiny_forms_keep_the_question_answer_and_hints_before_chrome() -> Test {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let theme = Theme::new(color, glyph);
            for child in [false, true] {
                for multiple in [false, true] {
                    let mut fields = vec![serde_json::json!({
                        "type": "string", "key": "plan", "title": "Plan",
                        "description": "Which plan should we use?", "custom": true,
                        "options": [
                            { "value": "small", "label": "Small", "description": "A smaller change" },
                            { "value": "large", "label": "Large", "description": "A larger change" }
                        ]
                    })];
                    if multiple {
                        fields.insert(
                            0,
                            serde_json::json!({
                                "type": "string", "key": "earlier", "title": "Unfocused"
                            }),
                        );
                    }
                    let mut requests = plasma_tui_core::Requests::default();
                    requests.queue_form(serde_json::from_value(serde_json::json!({
                        "id": "frm_tiny", "sessionID": if child { "ses_child" } else { "ses_1" },
                        "title": "Questions", "fields": fields
                    }))?);
                    requests.queue_form(fixture::form("frm_waiting", "Waiting", "name"));
                    requests.focus_form("frm_tiny", isize::from(multiple));
                    let scope = ["ses_1".to_string(), "ses_child".to_string()];
                    for answer in [
                        "1. Small".to_string(),
                        "2. Large".to_string(),
                        format!("3. {}other", theme.cursor()),
                    ] {
                        for rows in 0..=6 {
                            let zone = plasma_tui::overlays::request_zone_in(
                                &requests, &scope, 80, rows, theme,
                            );
                            let rendered = text(&zone);
                            assert!(zone.len() <= rows, "{rows}: {rendered}");
                            if rows >= 1 {
                                assert!(
                                    rendered.contains("Which plan should we use?"),
                                    "{rows}: {rendered}"
                                );
                            }
                            if rows >= 2 {
                                assert!(
                                    rendered.contains(&format!("{} {answer}", theme.arrow())),
                                    "{rows}: {rendered}"
                                );
                            }
                            if rows >= 3 {
                                assert!(rendered.contains("enter submit"), "{rows}: {rendered}");
                                assert!(rendered.contains("esc dismiss"), "{rows}: {rendered}");
                            }
                            if child && rows >= 5 {
                                assert!(
                                    rendered.contains(&format!("{} ses_child", theme.check())),
                                    "{rows}: {rendered}"
                                );
                            }
                        }
                        requests.move_form_option("frm_tiny", 1);
                    }
                    if multiple {
                        requests.focus_form("frm_tiny", -1);
                        let rendered = text(&plasma_tui::overlays::request_zone_in(
                            &requests, &scope, 80, 3, theme,
                        ));
                        assert!(rendered.contains("Unfocused"), "{rendered}");
                        assert!(rendered.contains("enter next"), "{rendered}");
                        assert!(!rendered.contains("Which plan"), "{rendered}");
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn a_wrapped_question_uses_spare_rows_before_tabs_and_descriptions() -> Test {
    let mut requests = plasma_tui_core::Requests::default();
    requests.queue_form(serde_json::from_value(serde_json::json!({
        "id": "frm_wrap", "sessionID": "ses_1", "title": "Questions",
        "fields": [
            { "type": "string", "key": "earlier", "title": "Unfocused" },
            {
                "type": "string", "key": "plan", "title": "Plan",
                "description": "Which deployment should we use when the release is ready for production?",
                "options": [{ "value": "safe", "label": "Safe", "description": "Keep the existing deployment" }]
            }
        ]
    }))?);
    requests.focus_form("frm_wrap", 1);
    let scope = ["ses_1".to_string()];
    for rows in 1..=6 {
        let zone = plasma_tui::overlays::request_zone_in(&requests, &scope, 32, rows, theme());
        let rendered = text(&zone);
        assert!(zone.len() <= rows, "{rows}: {rendered}");
        assert!(zone.iter().all(|line| layout::measured(line) <= 32));
        assert!(
            rendered.starts_with(&format!("{} Which deployment", theme().check())),
            "{rows}: {rendered}"
        );
        if rows >= 2 {
            assert!(rendered.contains("1. Safe"), "{rows}: {rendered}");
        }
        if rows >= 3 {
            assert!(rendered.contains("enter submit"), "{rows}: {rendered}");
            assert!(rendered.contains("esc dismiss"), "{rows}: {rendered}");
        }
        if rows >= 5 {
            assert!(rendered.contains("production?"), "{rows}: {rendered}");
        }
        assert!(!rendered.contains("Unfocused"), "{rows}: {rendered}");
    }
    Ok(())
}

#[test]
fn a_switch_emits_the_recent_page_and_a_reemit_keeps_the_whole_window() -> Test {
    let reply = |i: u32, prefix: &str, base: f64| {
        fixture::assistant(
            &format!("msg_{prefix}{i}"),
            base + f64::from(i),
            base + 100.0 + f64::from(i),
            vec![fixture::text(&format!("{prefix} reply {i}"))],
        )
    };
    let mut state = fixture::ready();
    let mut messages: Vec<_> = (0..20).map(|i| reply(i, "old", 200.0)).collect();
    messages.push(fixture::user("msg_turn", "the last turn", 400.0));
    messages.extend((0..39).map(|i| reply(i, "new", 500.0)));
    fixture::load(&mut state, messages);

    let page = emission(&mut Renderer::new(theme()), &state, 5_000.0, 80).ok_or("no page")?;
    assert!(page.omitted.is_some());
    let rendered = text(&page.rows);
    assert!(rendered.contains("new reply 38"), "{rendered}");
    assert!(rendered.contains("the last turn"), "{rendered}");
    assert!(!rendered.contains("old reply 7"), "{rendered}");
    assert_eq!(page.ids.len(), 50);

    let page = plasma_tui::runtime::reemit(&mut Renderer::new(theme()), &state, 5_000.0, 80)
        .ok_or("no page")?;
    assert!(page.omitted.is_none());
    assert_eq!(page.ids.len(), 60);
    assert!(text(&page.rows).contains("old reply 0"));
    Ok(())
}

#[test]
fn rejected_prompts_and_permission_answers_commit_their_records() {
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
    let plan = Renderer::new(theme()).plan(&state.blocks(), &[], false, 5_000.0, 80);
    let rendered = format!(
        "{}\n{}",
        text(&plasma_tui::transcript::commit_lines(&plan)),
        text(&plasma_tui::transcript::tail_lines(&plan))
    );
    assert!(rendered.contains("please deploy"), "{rendered}");
    assert!(rendered.contains("server offline"), "{rendered}");
    assert!(!rendered.contains("retry"), "{rendered}");

    let mut state = fixture::ready();
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            generation,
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
    let plan = Renderer::new(theme()).plan(&state.blocks(), &[], false, 5_000.0, 80);
    assert_eq!(plan.commit.len(), 1);
    assert!(
        text(&plasma_tui::transcript::commit_lines(&plan))
            .contains("allowed once shell cargo test")
    );
}

#[test]
fn opening_a_child_and_pressing_escape_returns_to_the_parent_page() -> Test {
    use plasma_tui::runtime::Trail;
    let page = |state: &plasma_tui_core::AppState| -> Result<String, Box<dyn Error>> {
        Ok(text(
            &emission(&mut Renderer::new(theme()), state, 5_000.0, 80)
                .ok_or("no page")?
                .rows,
        ))
    };
    let mut state = fixture::ready();
    fixture::load(
        &mut state,
        vec![
            fixture::user("msg_u1", "split the work", 100.0),
            fixture::assistant("msg_a1", 110.0, 200.0, vec![fixture::text("parent reply")]),
        ],
    );
    let before = page(&state)?;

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
    let child = page(&state)?;
    assert!(child.contains("child reply") && !child.contains("parent reply"));

    let parent = trail.back().ok_or("escape has a parent to return to")?;
    update(&mut state, Msg::SelectSession { session_id: parent });
    assert!(trail.is_empty());
    assert_eq!(page(&state)?, before);
    Ok(())
}

#[test]
fn a_pending_permission_replaces_the_draft_inside_the_composer_box() {
    let mut state = fixture::ready();
    state.composer.set_draft("half typed");
    state
        .requests
        .queue_permission(fixture::permission("per_1", "shell", "cargo test"));
    let rows = plasma_tui::runtime::composer_contents(&state, 60, 20, theme());
    let rendered = text(&rows);
    assert!(!rendered.contains("half typed"), "{rendered}");
    assert!(rendered.contains("allow once"), "{rendered}");
    assert!(
        rows.iter()
            .all(|line| layout::measured(line) <= usize::from(60 - layout::COMPOSER_INSET))
    );
}

#[test]
fn goal_details_wrap_the_text_and_pause_reason_at_every_tier() -> Test {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyph in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let mut state = fixture::ready();
            state.sessions.set_metadata("ses_1", serde_json::json!({
                "goal": {
                    "text": "finish the release and verify every changed component before publishing",
                    "status": "paused",
                    "reason": "continuation budget reached",
                    "used": 25
                }
            }));
            state.composer.set_draft("/goal");
            update(&mut state, Msg::SubmitPrompt);
            let details =
                view(&state, 5_000.0, 40, Theme::new(color, glyph)).ok_or("goal details")?;
            let rendered = text(&details.lines);
            assert!(rendered.contains("publishing"), "{rendered}");
            assert!(rendered.contains("budget reached"), "{rendered}");
            assert!(
                details
                    .lines
                    .iter()
                    .all(|line| layout::measured(line) <= 40)
            );
        }
    }
    Ok(())
}

#[test]
fn the_settings_cursor_skips_titles() -> Test {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Settings,
        },
    );
    let ascii = Theme::new(ColorTier::Mono, GlyphTier::Ascii);
    let plain = view(&state, 5_000.0, 100, ascii).ok_or("settings is open")?;
    assert!(text(&plain.lines).is_ascii());
    for _ in 0..6 {
        update(&mut state, Msg::OverlayMove { delta: 1 });
    }
    let moved = text(&view(&state, 5_000.0, 100, theme()).ok_or("settings")?.lines);
    assert!(moved.contains("› goal"), "{moved}");
    for _ in 0..4 {
        update(&mut state, Msg::OverlayMove { delta: -1 });
    }
    assert!(!update(&mut state, Msg::OverlaySideways { delta: -1 }).is_empty());
    assert_eq!(state.settings.theme_name(), "mono");
    Ok(())
}

#[test]
fn form_free_text_external_and_narrow_descriptions_normalize_tabs_and_bound_width() -> Test {
    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let t = Theme::new(ColorTier::TrueColor, glyphs);
        let mut requests = plasma_tui_core::Requests::default();
        requests.queue_form(fixture::form("frm_text", "Release name", "name"));
        for ch in "hello\tworld\nmore\r\nend ".chars() {
            requests.insert_form("frm_text", ch);
        }
        let scope = ["ses_1".to_string()];
        let wide = plasma_tui::overlays::request_zone_in(&requests, &scope, 80, 12, t);
        let wide_text = text(&wide);
        assert!(
            wide_text.contains(&format!("hello world more end {}", t.cursor())),
            "{glyphs:?}: {wide_text:?}"
        );
        for line in &wide {
            let s = text(std::slice::from_ref(line));
            assert!(!s.contains('\t'), "raw tab leaked: {s:?}");
            assert!(!s.contains('\n'), "raw newline leaked: {s:?}");
        }

        for width in [1u16, 4, 10, 20, 40] {
            let narrow = plasma_tui::overlays::request_zone_in(&requests, &scope, width, 12, t);
            for line in &narrow {
                let s = text(std::slice::from_ref(line));
                assert!(!s.contains('\t'), "w={width} raw tab leaked: {s:?}");
                assert!(!s.contains('\n'), "w={width} raw newline leaked: {s:?}");
                assert!(
                    layout::measured(line) <= usize::from(width),
                    "w={width} form text overflow ({}): {s:?}",
                    layout::measured(line)
                );
            }
        }

        let mut ext_requests = plasma_tui_core::Requests::default();
        ext_requests.queue_form(serde_json::from_value(serde_json::json!({
            "id": "frm_ext",
            "sessionID": "ses_1",
            "title": "Auth",
            "fields": [{
                "type": "external",
                "key": "login",
                "title": "Authorize",
                "url": "https://example.com/oauth/authorize\tclient=1\nscope=all_long_url_exceeding_width"
            }]
        }))?);
        for width in [1u16, 6, 20, 40] {
            let zone = plasma_tui::overlays::request_zone_in(&ext_requests, &scope, width, 12, t);
            for line in &zone {
                let s = text(std::slice::from_ref(line));
                assert!(!s.contains('\t'), "w={width} ext tab leaked: {s:?}");
                assert!(!s.contains('\n'), "w={width} ext newline leaked: {s:?}");
                assert!(
                    layout::measured(line) <= usize::from(width),
                    "w={width} ext overflow ({}): {s:?}",
                    layout::measured(line)
                );
            }
        }

        let mut desc_requests = plasma_tui_core::Requests::default();
        desc_requests.queue_form(serde_json::from_value(serde_json::json!({
            "id": "frm_desc",
            "sessionID": "ses_1",
            "title": "Options",
            "fields": [{
                "type": "string",
                "key": "mode",
                "title": "Pick mode",
                "options": [{
                    "value": "a",
                    "label": "Alpha\tOption",
                    "description": "日本語説明\tline\nnext_detail_text"
                }]
            }]
        }))?);
        for width in 1u16..=12 {
            let zone = plasma_tui::overlays::request_zone_in(&desc_requests, &scope, width, 12, t);
            for line in &zone {
                let s = text(std::slice::from_ref(line));
                assert!(!s.contains('\t'), "w={width} desc tab leaked: {s:?}");
                assert!(!s.contains('\n'), "w={width} desc newline leaked: {s:?}");
                assert!(
                    layout::measured(line) <= usize::from(width),
                    "w={width} desc overflow ({}): {s:?}",
                    layout::measured(line)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn single_line_overlays_and_permission_preserve_word_separation_on_newlines_and_tabs() -> Test {
    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let t = Theme::new(ColorTier::TrueColor, glyphs);

        // Questions inbox: row.title and detail with \n / \t preserve space separation.
        let mut q_state = fixture::ready();
        let q: plasma_protocol::FormInfo = serde_json::from_value(serde_json::json!({
            "id": "q_nl",
            "sessionID": "ses_1",
            "title": "Question",
            "metadata": {
                "kind": "question", "blocking": true, "asked": 1_000.0, "status": "open",
                "sessionTitle": "Refactor\nauth", "agent": "explore\t1"
            },
            "fields": [{
                "type": "string", "key": "q0",
                "title": "first_line\nsecond_line\tcol",
                "required": true, "custom": true,
                "options": [{ "value": "pg", "label": "pg" }]
            }]
        }))?;
        update(&mut q_state, Msg::QuestionsLoaded(vec![q]));
        update(
            &mut q_state,
            Msg::PushOverlay {
                overlay: Overlay::Questions,
            },
        );
        let q_view = view(&q_state, 600_000.0, 100, t).ok_or("questions is open")?;
        let q_rendered = text(&q_view.lines);
        assert!(
            q_rendered.contains("first_line second_line col"),
            "{glyphs:?}: {q_rendered:?}"
        );
        assert!(
            q_rendered.contains("explore 1 in Refactor auth"),
            "{glyphs:?}: {q_rendered:?}"
        );
        for line in &q_view.lines {
            let s = text(std::slice::from_ref(line));
            assert!(!s.contains('\t') && !s.contains('\n'), "{s:?}");
        }

        // Row-based overlays (Models -> row_line, Palette -> palette_lines).
        let mut m_state = fixture::ready();
        let mut m = fixture::model("model\nname\tv2");
        m.name = "first_word\nsecond_word\tthird".to_string();
        update(&mut m_state, Msg::ModelsLoaded(vec![m]));
        update(
            &mut m_state,
            Msg::PushOverlay {
                overlay: Overlay::Models,
            },
        );
        let m_view = view(&m_state, 5_000.0, 100, t).ok_or("models is open")?;
        let m_rendered = text(&m_view.lines);
        assert!(
            m_rendered.contains("first_word second_word third"),
            "{glyphs:?}: {m_rendered:?}"
        );

        let mut cmd = fixture::command("cmd\none\ttwo");
        cmd.description = Some("desc\nline\tinfo".to_string());
        update(&mut m_state, Msg::CommandsLoaded(vec![cmd]));
        update(
            &mut m_state,
            Msg::PushOverlay {
                overlay: Overlay::Palette,
            },
        );
        let p_view = view(&m_state, 5_000.0, 100, t).ok_or("palette is open")?;
        let p_rendered = text(&p_view.lines);
        assert!(
            p_rendered.contains("/cmd one two"),
            "{glyphs:?}: {p_rendered:?}"
        );
        assert!(
            p_rendered.contains("desc line info"),
            "{glyphs:?}: {p_rendered:?}"
        );

        // Permission prompt: action, message, and resources normalize \t and \n to spaces.
        let mut requests = plasma_tui_core::Requests::default();
        let mut perm = fixture::permission("per_nl", "bash\trm\n-rf", "src/\nlib.rs\tmod.rs");
        perm.message = Some("run\tcarefully\nnow".to_string());
        requests.queue_permission(perm);
        let p_zone = request_zone(&requests, &["ses_1".to_string()], 100, t);
        let perm_rendered = text(&p_zone);
        assert!(
            perm_rendered.contains("bash rm -rf"),
            "{glyphs:?}: {perm_rendered:?}"
        );
        assert!(
            perm_rendered.contains("run carefully now"),
            "{glyphs:?}: {perm_rendered:?}"
        );
        assert!(
            perm_rendered.contains("src/ lib.rs mod.rs"),
            "{glyphs:?}: {perm_rendered:?}"
        );
        for line in &p_zone {
            let s = text(std::slice::from_ref(line));
            assert!(!s.contains('\t') && !s.contains('\n'), "{s:?}");
        }
    }
    Ok(())
}

#[test]
fn permission_dialog_and_manage_form_render_across_every_tier() -> Test {
    for color in [
        ColorTier::TrueColor,
        ColorTier::Ansi256,
        ColorTier::Ansi16,
        ColorTier::Mono,
    ] {
        for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
            let t = Theme::new(color, glyphs);
            let mut requests = plasma_tui_core::Requests::default();
            requests.queue_permission(fixture::permission("per_sh", "shell", "echo hi"));
            let zone = request_zone(&requests, &["ses_1".to_string()], 80, t);
            let rendered = text(&zone);
            for expected in [
                "shell",
                "$ echo hi",
                "1 allow once",
                "2 allow always",
                "3 reject",
            ] {
                assert!(
                    rendered.contains(expected),
                    "{color:?} {glyphs:?}: missing {expected:?} in:\n{rendered}"
                );
            }
            if glyphs == GlyphTier::Ascii {
                assert!(rendered.is_ascii(), "{color:?}: {rendered:?}");
            }

            let mut state = fixture::ready();
            state.composer.set_draft("/connect custom");
            update(&mut state, Msg::SubmitPrompt);
            let form_view = view(&state, 5_000.0, 80, t).ok_or("custom form is open")?;
            let form_text = text(&form_view.lines);
            assert!(
                form_text.contains("openai-chat  openai-responses  anthropic"),
                "{color:?} {glyphs:?}: {form_text}"
            );
            assert!(!form_text.contains("space changes"), "{form_text}");
            if glyphs == GlyphTier::Ascii {
                assert!(form_text.is_ascii(), "{color:?}: {form_text:?}");
            }
        }
    }
    Ok(())
}

#[test]
fn choice_lines_and_one_line_collapse_tabs_and_newlines() {
    use plasma_tui::overlays::models::choice_lines;
    use plasma_tui::sanitise::one_line;
    use plasma_tui_core::{Row, RowState};

    assert_eq!(one_line("a\tb\nc\r\nd"), "a b c d");

    let rows = vec![Row {
        id: "opt_1".into(),
        title: "alpha\tbeta\ngamma".into(),
        detail: Some("detail\tcol\nmore".into()),
        state: RowState::Running,
        cost: None,
        updated: None,
        kind: plasma_tui_core::RowKind::Item,
        missing: false,
        branches: Vec::new(),
        resumed: false,
        subagent: false,
    }];
    for glyphs in [GlyphTier::Blocks, GlyphTier::Ascii] {
        let t = Theme::new(ColorTier::TrueColor, glyphs);
        for width in [20u16, 80u16] {
            let lines = choice_lines(&rows, 0, width, t);
            assert_eq!(lines.len(), 1);
            let s = text(&lines);
            assert!(!s.contains('\t') && !s.contains('\n'), "w={width}: {s:?}");
            assert!(layout::measured(&lines[0]) <= usize::from(width));
        }
    }
}
