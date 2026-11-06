//! Exact deepObject encoding for the only query parameter the client sends.

use plasma_protocol::location::{DIRECTORY_KEY, LocationQuery, PARAMETER, PROPERTIES};

#[test]
fn a_directory_encodes_as_a_deep_object() {
    assert_eq!(
        LocationQuery::directory("/tmp/app").encode(),
        Some("location[directory]=%2Ftmp%2Fapp".to_string())
    );
    assert_eq!(DIRECTORY_KEY, format!("{}[{}]", PARAMETER, PROPERTIES[0]));
}

#[test]
fn no_location_emits_no_query() {
    assert_eq!(LocationQuery::new().encode(), None);
    assert_eq!(LocationQuery::default().encode(), None);
}

#[test]
fn reserved_characters_and_unicode_are_percent_encoded() {
    assert_eq!(
        LocationQuery::directory("/tmp/a b#c?d=e&f[g]").encode(),
        Some("location[directory]=%2Ftmp%2Fa%20b%23c%3Fd%3De%26f%5Bg%5D".to_string())
    );
    assert_eq!(
        LocationQuery::directory("/tmp/ünïcode").encode(),
        Some("location[directory]=%2Ftmp%2F%C3%BCn%C3%AFcode".to_string())
    );
    assert_eq!(
        LocationQuery::directory("C:\\Users\\me").encode(),
        Some("location[directory]=C%3A%5CUsers%5Cme".to_string())
    );
}

#[test]
fn unreserved_characters_are_not_escaped() {
    assert_eq!(
        LocationQuery::directory("/tmp/a-b_c.d~e").encode(),
        Some("location[directory]=%2Ftmp%2Fa-b_c.d~e".to_string())
    );
}
