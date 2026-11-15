use plasma_tui_core::{AppState, Msg, SystemStats, update};

fn stats() -> SystemStats {
    SystemStats {
        cpu_percent: Some(18),
        memory_percent: Some(59),
        disk_available: Some(31 * 1024 * 1024 * 1024),
    }
}

fn state() -> AppState {
    let mut state = AppState::default();
    state.location.info = Some(plasma_protocol::LocationInfo {
        directory: "/work/plasma".to_string(),
        project: plasma_protocol::ProjectInfo {
            id: "prj_stats".to_string(),
            directory: "/work/plasma".to_string(),
            canonical: "/work/plasma".to_string(),
        },
    });
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_stats".to_string(),
        },
    );
    state
}

fn sample(state: &mut AppState, directory: &str, stats: SystemStats, sampled_at: f64) {
    let transcript = format!("{:?}", state.transcript);
    let effects = update(
        state,
        Msg::SystemStatsLoaded {
            directory: directory.to_string(),
            stats,
            sampled_at,
        },
    );
    assert!(
        effects.is_empty(),
        "sampling must not start work: {effects:?}"
    );
    assert_eq!(format!("{:?}", state.transcript), transcript);
}

#[test]
fn matching_sample_is_stored_and_projected_without_transcript_entries() {
    let mut state = state();
    assert!(state.system_stats.is_none());
    assert!(state.footer().system_stats.is_none());
    sample(&mut state, "/work/plasma", stats(), 1000.0);
    assert_eq!(
        state.system_stats,
        Some(("/work/plasma".to_string(), stats(), 1000.0))
    );
    assert_eq!(state.footer().system_stats, Some(stats()));
    assert!(state.transcript.messages("ses_stats").is_empty());
}

#[test]
fn other_directories_cannot_replace_the_current_sample() {
    let mut state = state();
    sample(&mut state, "/work/other", stats(), 1000.0);
    assert!(state.system_stats.is_none());
    sample(&mut state, "/work/plasma", stats(), 1000.0);
    sample(&mut state, "/work/other", SystemStats::default(), 2000.0);
    assert_eq!(state.footer().system_stats, Some(stats()));
    assert_eq!(
        state.system_stats.as_ref().map(|sample| sample.2),
        Some(1000.0)
    );
    state.location.info = None;
    sample(&mut state, "/work/plasma", SystemStats::default(), 3000.0);
    assert_eq!(
        state.system_stats.as_ref().map(|sample| sample.2),
        Some(1000.0)
    );
}

#[test]
fn samples_must_be_finite_and_not_older_than_the_previous_sample() {
    let mut state = state();
    for sampled_at in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        sample(&mut state, "/work/plasma", stats(), sampled_at);
        assert!(state.system_stats.is_none());
    }
    sample(&mut state, "/work/plasma", stats(), 1000.0);
    for sampled_at in [999.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        sample(
            &mut state,
            "/work/plasma",
            SystemStats::default(),
            sampled_at,
        );
        assert_eq!(state.footer().system_stats, Some(stats()));
        assert_eq!(
            state.system_stats.as_ref().map(|sample| sample.2),
            Some(1000.0)
        );
    }
    sample(&mut state, "/work/plasma", SystemStats::default(), 1000.0);
    assert_eq!(state.footer().system_stats, Some(SystemStats::default()));
    sample(&mut state, "/work/plasma", stats(), 1001.0);
    assert_eq!(
        state.system_stats.as_ref().map(|sample| sample.2),
        Some(1001.0)
    );
}

#[test]
fn unknown_metrics_are_not_zero_metrics() {
    let mut state = state();
    sample(&mut state, "/work/plasma", SystemStats::default(), 1000.0);
    assert_eq!(state.footer().system_stats, Some(SystemStats::default()));
    let zero = SystemStats {
        cpu_percent: Some(0),
        memory_percent: Some(0),
        disk_available: Some(0),
    };
    sample(&mut state, "/work/plasma", zero, 1001.0);
    assert_eq!(state.footer().system_stats, Some(zero));
    assert_ne!(zero, SystemStats::default());
}

#[test]
fn tick_expires_only_samples_older_than_fifteen_seconds() {
    let mut state = state();
    sample(&mut state, "/work/plasma", stats(), 1000.0);
    let transcript = format!("{:?}", state.transcript);
    assert!(update(&mut state, Msg::Tick { now: 16_000.0 }).is_empty());
    assert_eq!(state.footer().system_stats, Some(stats()));
    assert!(update(&mut state, Msg::Tick { now: 16_000.1 }).is_empty());
    assert!(state.system_stats.is_none());
    assert!(state.footer().system_stats.is_none());
    assert_eq!(format!("{:?}", state.transcript), transcript);
}

#[test]
fn directory_change_hides_the_projection_before_tick_clears_the_sample() {
    let mut state = state();
    sample(&mut state, "/work/plasma", stats(), 1000.0);
    if let Some(info) = state.location.info.as_mut() {
        info.directory = "/work/other".to_string();
    }
    let cached = state.system_stats.clone();
    let transcript = format!("{:?}", state.transcript);
    assert!(state.footer().system_stats.is_none());
    assert_eq!(state.system_stats, cached, "projection must be pure");
    assert!(update(&mut state, Msg::Tick { now: 1001.0 }).is_empty());
    assert!(state.system_stats.is_none());
    assert_eq!(format!("{:?}", state.transcript), transcript);
    sample(&mut state, "/work/other", stats(), 1002.0);
    assert_eq!(state.footer().system_stats, Some(stats()));
}

#[test]
fn missing_directory_hides_and_expires_the_sample() {
    let mut state = state();
    sample(&mut state, "/work/plasma", stats(), 1000.0);
    state.location.info = None;
    assert!(state.footer().system_stats.is_none());
    assert!(state.system_stats.is_some());
    assert!(update(&mut state, Msg::Tick { now: 1001.0 }).is_empty());
    assert!(state.system_stats.is_none());
    assert!(state.transcript.messages("ses_stats").is_empty());
}
