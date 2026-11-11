//! Exact deepObject encoding for the only query parameter the client sends.

use plasma_protocol::location::LocationQuery;

#[test]
fn reserved_characters_and_unicode_are_percent_encoded() {
    assert_eq!(LocationQuery::new().encode(), None);
    assert_eq!(
        LocationQuery::directory("/tmp/a b#c?d=e&f[g]-_.~").encode(),
        Some("location[directory]=%2Ftmp%2Fa%20b%23c%3Fd%3De%26f%5Bg%5D-_.~".to_string())
    );
    assert_eq!(
        LocationQuery::directory("/tmp/ünïcode").encode(),
        Some("location[directory]=%2Ftmp%2F%C3%BCn%C3%AFcode".to_string())
    );
}
