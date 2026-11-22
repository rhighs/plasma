//! The checked v1 surface manifest.
//!
//! `docs/v1-surface.md` is the parity contract for the Rust rewrite: every
//! operation the protocol client exports, every command the TUI manifest
//! carries, and every event the reducer handles must appear exactly once across
//! the kept and deferred tables. The compiler is the second guard: removing a
//! kept operation without removing its call sites fails the build.

use std::collections::BTreeSet;

const MANIFEST: &str = include_str!("../../../docs/v1-surface.md");
const UPDATE: &str = include_str!("../src/update.rs");

#[track_caller]
fn section<'a>(heading: &str) -> Vec<&'a str> {
    let mut lines = MANIFEST.lines().skip_while(|line| line.trim() != heading);
    assert!(
        lines.next().is_some(),
        "manifest is missing the section {heading}"
    );
    lines
        .take_while(|line| !line.starts_with("## "))
        .filter_map(|line| {
            let line = line.trim();
            let rest = line.strip_prefix("| `")?;
            let end = rest.find('`')?;
            Some(&rest[..end])
        })
        .collect()
}

fn queries(source: &str) -> BTreeSet<String> {
    source
        .split('"')
        .enumerate()
        .filter(|(index, _)| index % 2 == 1)
        .map(|(_, value)| value)
        .filter(|value| is_event(value))
        .map(str::to_string)
        .collect()
}

fn is_event(value: &str) -> bool {
    let mut parts = value.split('.');
    let root = parts.next().unwrap_or_default();
    if !matches!(
        root,
        "config"
            | "form"
            | "location"
            | "model"
            | "permission"
            | "server"
            | "session"
            | "skill"
            | "task"
            | "workflow"
    ) {
        return false;
    }
    value.contains('.')
        && parts.all(|part| {
            !part.is_empty()
                && part.chars().all(|character| {
                    character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
                })
        })
}

#[test]
fn every_operation_is_classified() {
    let kept = section("## Kept HTTP operations");
    let deferred = section("## Deferred HTTP operations");
    let classified: BTreeSet<&str> = kept.iter().chain(deferred.iter()).copied().collect();
    assert_eq!(
        classified.len(),
        kept.len() + deferred.len(),
        "an operation appears in both the kept and deferred tables"
    );

    let exported: BTreeSet<&str> = plasma_protocol::client::OPERATIONS
        .iter()
        .map(|operation| operation.id)
        .collect();
    assert_eq!(
        classified, exported,
        "the manifest and the protocol operation table disagree"
    );
}

#[test]
fn every_command_is_classified() {
    let kept = section("## Kept TUI commands");
    let deferred = section("## Deferred TUI commands");
    let classified: BTreeSet<&str> = kept
        .iter()
        .chain(deferred.iter())
        .filter_map(|command| command.split_whitespace().next())
        .collect();
    assert_eq!(
        classified.len(),
        kept.len() + deferred.len(),
        "a command appears in both the kept and deferred tables"
    );

    let compiled: BTreeSet<&str> = plasma_tui_core::COMMANDS
        .iter()
        .map(|command| command.name)
        .collect();
    assert_eq!(
        classified, compiled,
        "the manifest and the command manifest disagree"
    );
}

#[test]
fn the_docs_name_only_screen_commands_that_exist() {
    let docs = [
        include_str!("../../../docs/settings.md"),
        include_str!("../../../docs/tui-interfaces.md"),
    ];
    for doc in docs {
        for name in ["inline", "fullscreen"] {
            assert!(
                !doc.contains(&format!("`/{name}`"))
                    || plasma_tui_core::commands::find(name).is_some(),
                "the docs name /{name}, which is not a command; /mode takes it as an argument"
            );
        }
    }
}

/// The prose line closing each table restates its size. A row added without
/// updating that line is drift.
#[track_caller]
fn stated_count(heading: &str) -> usize {
    let mut lines = MANIFEST.lines().skip_while(|line| line.trim() != heading);
    assert!(
        lines.next().is_some(),
        "manifest is missing the section {heading}"
    );
    lines
        .take_while(|line| !line.starts_with("## "))
        .filter_map(|line| {
            let rest = line
                .trim()
                .strip_prefix("Kept: ")
                .or_else(|| line.trim().strip_prefix("Deferred: "))?;
            rest.split_whitespace()
                .next()?
                .parse::<usize>()
                .ok()
        })
        .next()
        .unwrap_or_else(|| panic!("the {heading} table states no count"))
}

#[test]
fn the_stated_counts_match_the_tables() {
    for heading in [
        "## Kept HTTP operations",
        "## Deferred HTTP operations",
        "## Kept events",
        "## Kept TUI commands",
        "## Deferred TUI commands",
    ] {
        assert_eq!(
            stated_count(heading),
            section(heading).len(),
            "the count stated after the {heading} table is stale"
        );
    }
}

#[test]
fn every_reducer_event_is_kept() {
    let kept: BTreeSet<&str> = section("## Kept events").into_iter().collect();
    let deferred = section("## Deferred events");
    assert!(
        deferred.is_empty(),
        "deferred events must have no emitters: {deferred:?}"
    );

    let handled = queries(UPDATE);
    assert_eq!(
        kept,
        handled.iter().map(String::as_str).collect(),
        "the manifest and the reducer's event set disagree"
    );
}
