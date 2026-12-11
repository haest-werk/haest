//! The stand-in ids.

use super::*;

#[test]
fn random_hex_has_the_asked_length_and_alphabet() {
    let id = random_hex(8);
    assert_eq!(id.len(), 8);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
}
