use super::*;

const PUSH: Span = Span {
    checked: Some(40),
    completed: Some(43),
};

#[test]
fn only_a_head_between_both_ends_is_a_member() {
    assert_eq!(place(&[41], PUSH, false), Place::Member);
    assert_eq!(place(&[41], PUSH, true), Place::Member);
    // P was head at 40, so 40 is not after it.
    assert_eq!(place(&[40], PUSH, false), Place::Omission);
}

#[test]
fn a_listing_under_u_proves_one_end_only() {
    assert_eq!(place(&[], PUSH, true), Place::Omission);
    assert_eq!(place(&[], PUSH, false), Place::Ambiguous);
}

#[test]
fn a_head_after_the_completion_is_later_whatever_else_was_seen() {
    assert_eq!(place(&[44], PUSH, true), Place::Later);
    // U was deleted and an older head came back: a pull's business.
    assert_eq!(place(&[41, 44], PUSH, true), Place::Later);
    // One version with two heads decides nothing.
    assert_eq!(place(&[43], PUSH, false), Place::Ambiguous);
}

#[test]
fn an_unknown_end_proves_nothing() {
    let unknown = Span {
        completed: None,
        ..PUSH
    };
    assert_eq!(place(&[41], unknown, true), Place::Ambiguous);
    let unchecked = Span {
        checked: None,
        ..PUSH
    };
    assert_eq!(place(&[41], unchecked, false), Place::Omission);
}

#[test]
fn order_needs_a_version_of_both_and_no_return() {
    assert!(precedes(&[41], &[42]));
    assert!(!precedes(&[42], &[41]));
    assert!(!precedes(&[], &[42]) && !precedes(&[41], &[]));
    // B1, B2, B2 deleted, B1 again.
    assert!(!precedes(&[41, 43], &[42]) && !precedes(&[42], &[41, 43]));
}
