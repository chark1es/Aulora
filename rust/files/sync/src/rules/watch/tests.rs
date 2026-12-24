use super::*;

fn watched(retired: bool) -> Watched {
    Watched {
        session: "s".into(),
        operation: "o".into(),
        md5: "mu".into(),
        size: 11,
        floor_seq: 10,
        retired,
    }
}

fn new(seq: i64, md5: &'static str) -> New<'static> {
    New {
        first_seq: seq,
        md5: Some(md5),
        size: Some(11),
        attributed_to: None,
    }
}

#[test]
fn r7_matches_only_new_unattributed_copies() {
    assert_eq!(matches(&new(11, "mu"), &watched(false)), Some(Match::Late));
    assert_eq!(
        matches(&new(11, "mu"), &watched(true)),
        Some(Match::Retired)
    );
    assert_eq!(
        matches(&new(10, "mu"), &watched(false)),
        None,
        "seen before"
    );
    assert_eq!(matches(&new(11, "mx"), &watched(false)), None);
    let size = New {
        size: Some(12),
        ..new(11, "mu")
    };
    assert_eq!(matches(&size, &watched(false)), None);
    let own = New {
        attributed_to: Some("o2"),
        ..new(11, "mu")
    };
    assert_eq!(matches(&own, &watched(false)), None, "a push's own U");
}

#[test]
fn r7_retires_seven_days_after_the_last_request_of_either_kind() {
    assert_eq!(retirement_due(Some(5), Some(9), 1), 9 + WATCH_MS);
    assert_eq!(retirement_due(Some(9), Some(5), 1), 9 + WATCH_MS);
    assert_eq!(retirement_due(None, None, 1), 1 + WATCH_MS);
}

#[test]
fn retirement_captures_what_was_never_imported_after_the_boundary() {
    let seen = |revision: &str, first_seq, imported, attributed| Unresolved {
        revision: revision.into(),
        first_seq,
        top_version: None,
        imported,
        attributed,
    };
    let listed = [
        seen("boundary", 5, true, false),
        seen("older", 4, false, false),
        seen("committing", 5, false, false),
        seen("b", 6, false, false),
        seen("u", 7, false, true),
        seen("c", 8, true, false),
    ];
    let bound = Bound {
        seq: 5,
        version: 40,
    };
    assert_eq!(retirement_captures("boundary", bound, &listed), ["b"]);
    let after = Unresolved {
        top_version: Some(41),
        ..seen("moved", 4, false, false)
    };
    let not = Unresolved {
        top_version: Some(40),
        ..seen("same", 4, false, false)
    };
    let got = retirement_captures("boundary", bound, &[after, not]);
    assert_eq!(got, ["moved"], "R14: newer by E2, whatever its row");
}
