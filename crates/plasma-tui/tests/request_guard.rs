mod common;

use common as fixture;
use plasma_tui::keys::{Action, KeyContext, KeyMap, KeyState};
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

fn with(mods: KeyModifiers, code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, mods)
}

fn edit(state: &mut AppState, action: Option<Action>) {
    match action {
        Some(Action::Insert(c)) => state.composer.editor_mut().insert_char(c),
        Some(Action::DeleteBackward) => state.composer.editor_mut().delete_backward(),
        _ => {}
    }
}

fn ask(state: &mut AppState, ids: &[&str]) {
    let generation = state.requests.generation();
    update(
        state,
        Msg::FormsLoaded {
            generation,
            session_id: "ses_1".to_string(),
            forms: ids
                .iter()
                .map(|id| fixture::form(id, "Release name", "name"))
                .collect(),
        },
    );
}

fn ask_form(state: &mut AppState) {
    ask(state, &["frm_1"]);
}

fn dispatch(
    state: &AppState,
    guard: &mut RequestGuard,
    at: Instant,
    key: KeyEvent,
) -> Option<Action> {
    let ctx = KeyContext {
        guard: guard.key_guard(key, at)?,
        ..key_context(state, false)
    };
    KeyState::default().dispatch(key, &KeyMap::default(), &ctx)
}

#[test]
fn answer_letters_typed_just_after_a_request_appears_go_to_the_draft() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["frm_1"]);
    guard.watch(request_head(&state));
    guard.drawn(t0);
    for key in ['a', '1', 's', '2', 'd', '3'] {
        assert_eq!(
            dispatch(&state, &mut guard, t0 + ms(50), press(key)),
            Some(Action::Insert(key)),
            "{key}"
        );
    }
}

#[test]
fn enter_and_navigation_do_nothing_during_the_guard() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["frm_1"]);
    guard.watch(request_head(&state));
    guard.drawn(t0);
    let held = |state: &AppState, guard: &mut RequestGuard, key: KeyEvent| {
        dispatch(state, guard, t0 + ms(50), key)
    };
    assert_eq!(held(&state, &mut guard, code(KeyCode::Enter)), None);
    state.composer.set_draft("so also");
    assert_eq!(held(&state, &mut guard, code(KeyCode::Enter)), None);
    for key in [
        code(KeyCode::Up),
        code(KeyCode::Down),
        code(KeyCode::PageUp),
        with(KeyModifiers::CONTROL, KeyCode::Char('g')),
        with(KeyModifiers::CONTROL, KeyCode::Char('s')),
        with(KeyModifiers::CONTROL, KeyCode::Char('u')),
        with(KeyModifiers::ALT, KeyCode::Up),
    ] {
        assert_eq!(held(&state, &mut guard, key), None, "{key:?}");
    }
}

#[test]
fn editing_keys_reach_the_draft_during_the_guard() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["frm_1"]);
    guard.watch(request_head(&state));
    guard.drawn(t0);
    let cases = [
        (code(KeyCode::Backspace), Action::DeleteBackward),
        (code(KeyCode::Delete), Action::DeleteForward),
        (code(KeyCode::Left), Action::Left),
        (code(KeyCode::Right), Action::Right),
        (code(KeyCode::Home), Action::Home),
        (code(KeyCode::End), Action::End),
        (with(KeyModifiers::SHIFT, KeyCode::Left), Action::SelectLeft),
        (with(KeyModifiers::ALT, KeyCode::Enter), Action::Newline),
        (
            with(KeyModifiers::CONTROL, KeyCode::Char('j')),
            Action::Newline,
        ),
        (press('!'), Action::ToggleShell),
        (press('?'), Action::Insert('?')),
        (
            with(KeyModifiers::SHIFT, KeyCode::Char('?')),
            Action::Insert('?'),
        ),
        (
            with(KeyModifiers::SHIFT, KeyCode::Char('S')),
            Action::Insert('S'),
        ),
    ];
    for (key, action) in cases {
        assert_eq!(
            dispatch(&state, &mut guard, t0 + ms(50), key),
            Some(action),
            "{key:?}"
        );
    }
}

#[test]
fn the_same_key_answers_once_the_guard_has_passed() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["frm_1"]);
    guard.watch(request_head(&state));
    guard.drawn(t0);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(100), code(KeyCode::Enter)),
        None
    );
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(700), code(KeyCode::Enter)),
        Some(Action::FormSubmit)
    );
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(710), code(KeyCode::Tab)),
        Some(Action::FormNext)
    );
}

#[test]
fn escape_and_ctrl_c_still_cancel_during_the_guard() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["frm_1"]);
    guard.watch(request_head(&state));
    guard.drawn(t0);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(10), code(KeyCode::Esc)),
        Some(Action::FormCancel)
    );
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(20), ctrl_c()),
        Some(Action::FormCancel)
    );
}

#[test]
fn typing_that_continues_keeps_the_guard_until_a_pause() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["frm_1"]);
    guard.watch(request_head(&state));
    guard.drawn(t0);
    for at in [100, 450, 900, 1_350, 1_800] {
        assert_eq!(
            dispatch(&state, &mut guard, t0 + ms(at), press('s')),
            Some(Action::Insert('s')),
            "{at}ms"
        );
    }
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(2_400), code(KeyCode::Enter)),
        Some(Action::FormSubmit)
    );
}

#[test]
fn a_form_is_not_submitted_or_typed_into_and_the_draft_takes_the_keys_during_the_guard() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask_form(&mut state);
    guard.watch(request_head(&state));
    guard.drawn(t0);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(80), code(KeyCode::Enter)),
        None
    );
    for key in ['x', '1', ' '] {
        assert_eq!(
            dispatch(&state, &mut guard, t0 + ms(80), press(key)),
            Some(Action::Insert(key)),
            "{key:?}"
        );
    }
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(80), code(KeyCode::Backspace)),
        Some(Action::DeleteBackward)
    );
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
fn a_subagent_request_is_guarded_and_the_draft_keeps_what_was_typed_through_it() {
    let mut state = fixture::ready();
    update(
        &mut state,
        Msg::SessionLoaded(Box::new(fixture::session(
            "ses_child",
            Some("ses_1"),
            100.0,
        ))),
    );
    state.composer.set_draft("so");
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    guard.watch(request_head(&state));
    guard.drawn(t0);
    assert!(!guard.holds(t0 + ms(10)));

    let mut request = fixture::form("frm_child", "Release name", "name");
    request.session_id = "ses_child".to_string();
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::FormsLoaded {
            generation,
            session_id: "ses_child".to_string(),
            forms: vec![request],
        },
    );
    assert_eq!(request_head(&state).as_deref(), Some("frm_child"));
    guard.watch(request_head(&state));
    guard.drawn(t0 + ms(1_000));
    for (idx, key) in " alsox".chars().enumerate() {
        let at = t0 + ms(1_050 + 60 * idx as u64);
        let action = dispatch(&state, &mut guard, at, press(key));
        assert_eq!(action, Some(Action::Insert(key)));
        edit(&mut state, action);
    }
    let action = dispatch(&state, &mut guard, t0 + ms(1_500), code(KeyCode::Backspace));
    edit(&mut state, action);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(1_520), code(KeyCode::Enter)),
        None
    );
    assert_eq!(request_head(&state).as_deref(), Some("frm_child"));

    update(
        &mut state,
        Msg::CancelForm {
            form_id: "frm_child".to_string(),
        },
    );
    update(
        &mut state,
        Msg::FormSettled {
            form_id: "frm_child".into(),
            cancelled: true,
        },
    );
    assert_eq!(request_head(&state), None);
    assert_eq!(state.composer.draft(), "so also");
}

#[test]
fn the_next_request_is_guarded_after_the_head_is_answered() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["frm_1", "frm_2"]);
    guard.watch(request_head(&state));
    guard.drawn(t0);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(900), code(KeyCode::Enter)),
        Some(Action::FormSubmit)
    );
    update(
        &mut state,
        Msg::CancelForm {
            form_id: "frm_1".to_string(),
        },
    );
    update(
        &mut state,
        Msg::FormSettled {
            form_id: "frm_1".into(),
            cancelled: true,
        },
    );
    guard.watch(request_head(&state));
    for key in [
        code(KeyCode::Enter),
        code(KeyCode::Esc),
        press('1'),
        ctrl_c(),
    ] {
        assert_eq!(dispatch(&state, &mut guard, t0 + ms(3_000), key), None);
    }
    guard.drawn(t0 + ms(3_000));
    assert_eq!(request_head(&state).as_deref(), Some("frm_2"));
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(3_050), code(KeyCode::Enter)),
        None
    );
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(3_600), code(KeyCode::Enter)),
        Some(Action::FormSubmit)
    );
}

#[test]
fn a_request_under_an_overlay_is_guarded_again_when_it_comes_back() {
    let mut state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    ask(&mut state, &["frm_1"]);
    guard.watch(request_head(&state));
    guard.drawn(t0);
    update(
        &mut state,
        Msg::PushOverlay {
            overlay: Overlay::Models,
        },
    );
    assert_eq!(request_head(&state), None);
    guard.watch(request_head(&state));
    guard.drawn(t0 + ms(2_000));
    update(&mut state, Msg::PopOverlay);
    guard.watch(request_head(&state));
    guard.drawn(t0 + ms(3_000));
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(3_100), code(KeyCode::Enter)),
        None
    );
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(3_700), code(KeyCode::Enter)),
        Some(Action::FormSubmit)
    );
}

#[test]
fn without_a_request_the_guard_holds_nothing() {
    let state = fixture::ready();
    let t0 = Instant::now();
    let mut guard = RequestGuard::default();
    guard.watch(request_head(&state));
    guard.drawn(t0);
    assert_eq!(request_head(&state), None);
    assert_eq!(
        dispatch(&state, &mut guard, t0 + ms(1), press('s')),
        Some(Action::Insert('s'))
    );
}
