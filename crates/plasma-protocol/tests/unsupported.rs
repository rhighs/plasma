//! The client's unsupported-operation list against plasma-server's, read
//! from its source so the protocol crate gains no server dependency.

use plasma_protocol::client::{OPERATIONS, UNSUPPORTED};
use std::collections::BTreeSet;
use std::error::Error;
use std::path::PathBuf;

#[test]
fn the_unsupported_list_matches_the_server() -> Result<(), Box<dyn Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../plasma-server/src/lib.rs");
    let src = std::fs::read_to_string(path)?;
    let (_, rest) = src
        .split_once("const UNSUPPORTED: &[&str] = &[")
        .ok_or("plasma-server has no UNSUPPORTED list")?;
    let (list, _) = rest
        .split_once("];")
        .ok_or("unterminated UNSUPPORTED list")?;
    let server: BTreeSet<&str> = list
        .split(',')
        .map(|item| item.trim().trim_matches('"'))
        .filter(|item| !item.is_empty())
        .collect();
    let client: BTreeSet<&str> = UNSUPPORTED.iter().copied().collect();
    assert_eq!(client, server);
    let unknown: Vec<&str> = UNSUPPORTED
        .iter()
        .copied()
        .filter(|id| !OPERATIONS.iter().any(|op| op.id == *id))
        .collect();
    assert!(unknown.is_empty(), "not protocol operations: {unknown:?}");
    Ok(())
}
