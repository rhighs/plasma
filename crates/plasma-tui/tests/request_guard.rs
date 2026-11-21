//! Keys typed ahead of a request never answer it.

mod common;

use common as fixture;
use plasma_tui::keys::{Action, KeyContext, KeyMap, KeyState, WorkflowInput};
use plasma_tui::runtime::{RequestGuard, key_context, request_head};
use plasma_tui_core::{AppState, Msg, Overlay, update};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::{Duration, Instant};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn press(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
}

fn code(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl_c() -> KeyEvent {
    KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)
}

fn ask(state: &mut AppState, ids: &[&str]) {
    let generation = state.requests.generation();
    update(
        state,
        Msg::PermissionsLoaded {
            generation,
            session_id: "ses_1".to_string(),
            requests: ids
                .iter()
                .map(|id| fixture::permission(id, "shell", "ls"))
                .collect(),
        },
    );
}

fn ask_form(state: &mut AppState) {
    let generation = state.requests.generation();
    update(
        state,
        Msg::FormsLoaded {
            generation,
            session_id: "ses_1".to_string(),
            forms: vec![fixture::form("frm_1", "Release name", "name")],
        },
    );
}

fn context(state: &AppState, guard: &mut RequestGuard, at: Instant) -> KeyContext {
    KeyContext {
        guard: guard.holds(at),
        ..key_context(state, false, WorkflowInput::None)
    }
}

fn dispatch(
    state: &AppState,
    guard: &mut RequestGuard,
    at: Instant,
    key: KeyEvent,
) -> Option<Action> {
    let ctx = context(state, guard, at);
    KeyState::default().dispatch(key, &KeyMap::default(), &ctx)
}

#[test]
fn allow_always_typed_just_after_a_permission_appears_is_held_back() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["per_1"]);
    guard.watch(request_head(&state), t0);
    for key in ['a', '1', 's', '2', 'd', '3'] {
        assert_eq!(
            dispatch(&state, &mut guard, t0 + ms(50), press(key)),
            None,
            "{key}"
        );
    }
}

#[test]
fn the_same_key_answers_once_the_guard_has_passed() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["per_1"]);
    guard.watch(request_head(&state), t0);
    assert_eq!(dispatch(&state, &mut guard, t0 + ms(100), press('s')), None);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(700), press('s')),
        Some(Action::RequestAllowAlways)
    );
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(710), press('a')),
        Some(Action::RequestAllowOnce)
    );
}

#[test]
fn escape_and_ctrl_c_still_reject_during_the_guard() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["per_1"]);
    guard.watch(request_head(&state), t0);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(10), code(KeyCode::Esc)),
        Some(Action::RequestReject)
    );
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(20), ctrl_c()),
        Some(Action::RequestReject)
    );
}

#[test]
fn typing_that_continues_keeps_the_guard_until_a_pause() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["per_1"]);
    guard.watch(request_head(&state), t0);
    for at in [100, 450, 900, 1_350, 1_800] {
        assert_eq!(
            dispatch(&state, &mut guard, t0 + ms(at), press('s')),
            None,
            "{at}ms"
        );
    }
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(2_400), press('s')),
        Some(Action::RequestAllowAlways)
    );
}

#[test]
fn a_form_is_not_submitted_or_typed_into_during_the_guard() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask_form(&mut state);
    guard.watch(request_head(&state), t0);
    for key in [code(KeyCode::Enter), press('x'), press('1'), press(' ')] {
        assert_eq!(
            dispatch(&state, &mut guard, t0 + ms(80), key),
            None,
            "{key:?}"
        );
    }
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(90), code(KeyCode::Esc)),
        Some(Action::FormCancel)
    );
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(800), code(KeyCode::Enter)),
        Some(Action::FormSubmit)
    );
}

#[test]
fn a_request_from_a_subagent_is_guarded_too_and_the_draft_is_kept() {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session(
            "ses_child",
            Some("ses_1"),
            100.0,
        ))),
    );
    state.composer.set_draft("so also");
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    guard.watch(request_head(&state), t0);
    assert!(!guard.holds(t0 + ms(10)));

    let mut request = fixture::permission("per_child", "shell", "ls");
    request.session_id = "ses_child".to_string();
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::PermissionsLoaded {
            generation,
            session_id: "ses_child".to_string(),
            requests: vec![request],
        },
    );
    assert_eq!(request_head(&state).as_deref(), Some("per_child"));
    guard.watch(request_head(&state), t0 + ms(1_000));
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(1_100), press('s')),
        None
    );
    assert_eq!(state.composer.draft(), "so also");
}

#[test]
fn the_next_request_is_guarded_after_the_head_is_answered() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["per_1", "per_2"]);
    guard.watch(request_head(&state), t0);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(900), press('a')),
        Some(Action::RequestAllowOnce)
    );
    update(
        &mut state,
        Msg::ReplyPermission {
            request_id: "per_1".to_string(),
            decision: plasma_protocol::PermissionReply::Once,
        },
    );
    guard.watch(request_head(&state), t0 + ms(905));
    assert_eq!(request_head(&state).as_deref(), Some("per_2"));
    assert_eq!(dispatch(&state, &mut guard, t0 + ms(950), press('a')), None);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(1_600), press('a')),
        Some(Action::RequestAllowOnce)
    );
}

#[test]
fn a_request_under_an_overlay_is_guarded_again_when_it_comes_back() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["per_1"]);
    guard.watch(request_head(&state), t0);
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Models,
        },
    );
    assert_eq!(request_head(&state), None);
    guard.watch(request_head(&state), t0 + ms(2_000));
    update(&mut state, Msg::PopOverlay);
    guard.watch(request_head(&state), t0 + ms(3_000));
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(3_100), press('s')),
        None
    );
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(3_700), press('s')),
        Some(Action::RequestAllowAlways)
    );
}

#[test]
fn without_a_request_the_guard_holds_nothing() {
    let state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    guard.watch(request_head(&state), t0);
    assert_eq!(request_head(&state), None);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(1), press('s')),
        Some(Action::Insert('s'))
    );
}
