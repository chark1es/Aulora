use super::*;

const T1: &str = "2026-12-24T10:00:00.000Z";
const T2: &str = "2026-12-24T10:00:01.000Z";

fn seen(id: &str, versions: &[i64], modified: Option<&str>) -> Unheld {
    Unheld {
        id: id.into(),
        versions: versions.into(),
        modified: modified.map(Into::into),
        ..Unheld::default()
    }
}

fn base(modified: Option<&str>) -> Base {
    Base {
        version: 40,
        modified: modified.map(Into::into),
    }
}

#[test]
fn r12_only_a_head_below_the_pair_is_older() {
    let judge = |versions: &[i64], windows: &[Window]| {
        older(&seen("x", versions, Some(T1)), &base(Some(T2)), windows)
    };
    assert!(judge(&[38], &[]));
    assert!(judge(&[36, 38], &[]));
    assert!(!judge(&[], &[]), "a listing never proves it, nor does time");
    assert!(!judge(&[40], &[]), "one version with two heads");
    assert!(!judge(&[38, 42], &[]), "head again above the pair");
}

#[test]
fn r12_a_head_inside_one_of_our_pushes_is_not_excused() {
    let judge = |version, window| older(&seen("x", &[version], None), &base(None), &[window]);
    let closed = Window {
        from: 30,
        to: Some(36),
    };
    assert!(!judge(34, closed), "our own write displaced it");
    assert!(judge(36, closed), "the write's own version");
    assert!(judge(30, closed));
    assert!(judge(38, closed), "displaced by someone in Drive since");
    let open = Window { from: 30, to: None };
    assert!(!judge(38, open), "that push may have landed at any version");
    assert!(judge(29, open));
}

#[test]
fn a_revision_left_behind_is_doubted_unless_something_newer_is_known() {
    let doubt = |x: &Unheld, modified, newest| doubtful(x, &base(modified), newest);
    let listed = seen("x", &[], Some(T2));
    assert!(doubt(&listed, Some(T1), Some((40, "p"))));
    assert!(doubt(&listed, Some(T2), Some((40, "p"))), "a tie");
    assert!(doubt(&listed, None, Some((40, "p"))), "no time to compare");
    let stale = "a read at a higher version may be stale all the same";
    assert!(doubt(&listed, Some(T1), Some((90, "p"))), "{stale}");
    let earlier = seen("x", &[], Some(T1));
    assert!(!doubt(&earlier, Some(T2), Some((40, "p"))));
    // What was head has a version to compare.
    let head = seen("x", &[44], None);
    assert!(doubt(&head, None, Some((42, "p"))));
    assert!(!doubt(&head, None, Some((46, "y"))));
    assert!(doubt(&head, None, Some((46, "x"))), "it is head again");
}

#[test]
fn times_are_compared_as_instants() {
    let less = |a: &str, b: &str| before(Some(a), Some(b));
    assert!(less(T1, T2));
    assert!(!less(T2, T1));
    assert!(!less(T1, T1));
    assert!(less("2026-12-24T10:00:00Z", "2026-12-24T10:00:00.5Z"));
    assert!(!less("2026-12-24T10:00:00.50Z", "2026-12-24T10:00:00.5Z"));
    // 09:30 UTC, though the text sorts later.
    assert!(less("2026-12-24T11:30:00+02:00", T1));
    assert!(less("2026-02-28T23:59:59Z", "2026-03-01T00:00:00Z"));
    assert!(less("2024-02-29T00:00:00Z", "2024-03-01T00:00:00Z"));
    assert_eq!(instant("1970-01-01T00:00:00Z"), Some((0, 0)));
    assert_eq!(instant("2001-09-09T01:46:40Z"), Some((1_000_000_000, 0)));
    for unreadable in [
        "",
        "yesterday",
        "2026-13-01T00:00:00Z",
        "2026-12-24",
        "2026-12-24T10:00:00",
    ] {
        assert!(
            !less(unreadable, T2) && !less(T1, unreadable),
            "{unreadable}"
        );
    }
    assert!(!before(None, Some(T2)));
}

#[test]
fn a_gap_closes_what_cannot_be_newer_and_what_is_gone() {
    assert_eq!(standing(false, None, true), Standing::Owed);
    assert_eq!(standing(false, Some("G2"), true), Standing::Closed);
    assert_eq!(standing(false, Some("G5"), false), Standing::Closed);
    for reason in ["G3", "G4", "G5", "G6"] {
        assert_eq!(standing(false, Some(reason), true), Standing::Doubted);
    }
    assert_eq!(standing(true, Some("G3"), true), Standing::Closed);
}

#[test]
fn a_time_written_and_read_is_the_same() {
    for at in [0, 951_782_400_123, 1_800_000_000_000, 4_102_444_799_999] {
        assert_eq!(millis(&rfc3339(at)), Some(at));
    }
    assert_eq!(rfc3339(951_782_400_123), "2000-02-29T00:00:00.123Z");
    assert!(same_time(
        "2027-01-15T09:00:00+01:00",
        "2027-01-15T08:00:00.000Z"
    ));
}
