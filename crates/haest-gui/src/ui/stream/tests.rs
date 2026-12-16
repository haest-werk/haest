use super::*;

/// One frame lost reads in the singular (T69), more in the plural, and
/// an unknown count says "Some frames".
#[test]
fn one_lost_frame_reads_in_the_singular() {
    assert!(lost_text(Some(1), false).starts_with("1 frame lost."));
    assert!(lost_text(Some(3), true).starts_with("3 frames lost:"));
    assert!(lost_text(None, false).starts_with("Some frames lost."));
}
