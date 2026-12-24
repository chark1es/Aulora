use super::*;

const QUEUED: Queued<'static> = Queued {
    target: "file",
    md5: "mu",
    size: 11,
};

fn body(revision: &str) -> CompletedFile {
    CompletedFile {
        id: "file".into(),
        revision: revision.into(),
        md5: "mu".into(),
        size: 11,
        version: 42,
    }
}

fn seen(seq: i64, revision: &str, md5: &str) -> Sighting {
    Sighting {
        seq,
        revision: revision.into(),
        md5: Some(md5.into()),
        size: Some(11),
        version: None,
    }
}

fn head_at(seq: i64, revision: &str, version: i64) -> Sighting {
    Sighting {
        version: Some(version),
        ..seen(seq, revision, "mb")
    }
}

const AT: Bound = Bound {
    seq: 2,
    version: 40,
};

fn listed(ids: &[(&str, &str)]) -> Vec<RevisionMeta> {
    ids.iter()
        .map(|(id, md5)| RevisionMeta {
            id: (*id).into(),
            modified_time: String::new(),
            md5: (*md5).into(),
            size: 11,
            keep_forever: false,
            last_user: None,
        })
        .collect()
}

#[test]
fn r1_and_r3_judge_the_completion_body() {
    let ledger = [seen(1, "p", "mp")];
    let proven = Completion::Proven {
        head: "u".into(),
        version: 42,
    };
    assert_eq!(completion(Some(&body("u")), &QUEUED, 1, &ledger), proven);
    // K13: a sighting after the pre-check is allowed if it matches.
    let later = [seen(1, "p", "mp"), seen(2, "u", "mu")];
    assert_eq!(completion(Some(&body("u")), &QUEUED, 1, &later), proven);
    let unidentified = |b: Option<&CompletedFile>, ledger: &[Sighting]| {
        matches!(
            completion(b, &QUEUED, 1, ledger),
            Completion::Unidentified(_)
        )
    };
    assert!(unidentified(None, &ledger), "K4");
    assert!(
        unidentified(Some(&body("p")), &ledger),
        "known at the pre-check"
    );
    let other = CompletedFile {
        id: "another".into(),
        ..body("u")
    };
    assert!(unidentified(Some(&other), &ledger));
    let bytes = CompletedFile {
        md5: "mx".into(),
        ..body("u")
    };
    assert!(unidentified(Some(&bytes), &ledger));
    let size = CompletedFile {
        size: 12,
        ..body("u")
    };
    assert!(unidentified(Some(&size), &ledger));
    let contradicted = [seen(1, "p", "mp"), seen(2, "u", "mx")];
    assert!(unidentified(Some(&body("u")), &contradicted));
}

#[test]
fn r2_needs_every_complete_traversal_and_no_second_match() {
    let ledger = [seen(1, "p", "mp"), seen(2, "u", "mu")];
    let good = listed(&[("p", "mp"), ("u", "mu")]);
    let without = listed(&[("p", "mp")]);
    let at = Bound { seq: 1, ..AT };
    let judge = |t: &[Vec<RevisionMeta>], l: &[Sighting]| identity("u", &QUEUED, at, t, l);
    assert_eq!(
        judge(std::slice::from_ref(&good), &ledger),
        Identity::Accepted
    );
    let ambiguous =
        |t: &[Vec<RevisionMeta>], l: &[Sighting]| matches!(judge(t, l), Identity::Ambiguous(_));
    assert!(ambiguous(&[], &ledger), "no traversal (K12)");
    assert!(ambiguous(std::slice::from_ref(&without), &ledger), "K9");
    assert!(ambiguous(&[good.clone(), without], &ledger), "K12");
    // K10/K11: one other unseen sighting from any source is enough (R18).
    let copy = [ledger[0].clone(), ledger[1].clone(), seen(3, "c", "mu")];
    assert!(ambiguous(std::slice::from_ref(&good), &copy));
    // A revision the pre-check already knew may hold the same bytes.
    let old = [seen(1, "o", "mu"), ledger[1].clone()];
    assert_eq!(judge(std::slice::from_ref(&good), &old), Identity::Accepted);
    let listed_other = listed(&[("u", "mx")]);
    assert!(ambiguous(&[listed_other], &ledger));
}

#[test]
fn r12_and_r14_keep_every_unexplained_revision() {
    let ledger = [
        seen(1, "old", "mo"),
        seen(2, "p", "mp"),
        // After the pre-check row (2): a competitor, U and a later head.
        seen(3, "b", "mb"),
        seen(4, "u", "mu"),
        seen(5, "c", "mc"),
        seen(6, "old", "mo"),
    ];
    let later = [head_at(7, "c", 43)];
    let with = [&ledger[..], &later].concat();
    // `old` reappears after being known (I10); C is later by E2 (I7).
    assert_eq!(candidates("p", "u", 42, AT, &with), ["b"]);
    assert_eq!(candidates("p", "u", 42, AT, &ledger), ["b", "c"]);
    let below = [&ledger[..], &[head_at(7, "c", 41)]].concat();
    assert_eq!(candidates("p", "u", 42, AT, &below), ["b", "c"]);
}

#[test]
fn r14_a_head_above_the_pre_check_is_after_p_whatever_its_row() {
    // Recorded before the pre-check row by another worker, yet E2 puts it
    // after P: it was head at a later version.
    let ledger = [seen(1, "p", "mp"), head_at(2, "b", 41), seen(3, "u", "mu")];
    assert_eq!(candidates("p", "u", 42, AT, &ledger), ["b"]);
    // At the pre-check's own version or below, the row order stands.
    let same = [seen(1, "p", "mp"), head_at(2, "b", 40)];
    assert!(candidates("p", "u", 42, AT, &same).is_empty());
    // And such a revision holding the queued bytes makes U ambiguous.
    let copy = Sighting {
        md5: Some("mu".into()),
        ..head_at(2, "b", 41)
    };
    let listing = [listed(&[("u", "mu")])];
    let got = identity("u", &QUEUED, AT, &listing, &[copy, seen(3, "u", "mu")]);
    assert!(matches!(got, Identity::Ambiguous(_)));
}
