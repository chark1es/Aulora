use super::*;

fn content(text: &str) -> Content {
    Content {
        sha: text.as_bytes().to_vec(),
        md5: text.into(),
        size: 11,
    }
}

fn pair() -> Pair {
    Pair {
        revision: 1,
        drive_revision: "p".into(),
        content: content("p"),
    }
}

#[test]
fn a_stable_head_is_classified_against_the_pair() {
    use Action::*;
    let table = [
        (1, "p", "p", "p", Unchanged),
        (1, "p", "p", "x", Contradiction),
        (1, "p", "q", "p", SameAsPair),
        (1, "p", "q", "b", Import),
        (2, "l", "q", "l", Converged),
        (2, "l", "q", "b", Diverged),
    ];
    for (head, local, drive, remote, action) in table {
        let got = classify(&pair(), head, &content(local), drive, &content(remote));
        assert_eq!(got, action, "{head} {local} {drive} {remote}");
    }
}

#[test]
fn equal_md5_alone_is_not_equal_content() {
    let forged = Content {
        sha: b"other".to_vec(),
        ..content("p")
    };
    let got = classify(&pair(), 1, &content("p"), "q", &forged);
    assert_eq!(got, Action::Import);
}

fn seen(version: i64, revision: &str) -> Seen {
    Seen {
        version,
        revision: revision.into(),
        md5: revision.into(),
    }
}

#[test]
fn heads_are_ordered_by_version() {
    let newest = seen(71, "r1503");
    assert_eq!(order(None, &newest), Order::Current);
    assert_eq!(order(Some(&newest), &seen(72, "r1504")), Order::Current);
    assert_eq!(order(Some(&newest), &seen(70, "r1502")), Order::Stale, "C2");
    assert_eq!(order(Some(&newest), &seen(71, "r1503")), Order::Current);
    assert_eq!(
        order(Some(&newest), &seen(71, "r1599")),
        Order::Contradiction,
        "C3"
    );
}

#[test]
fn r23_the_pre_check_reads_p_no_older_than_anything_seen() {
    let newest = seen(71, "p");
    let check = |read| precheck("p", "p", Some(&newest), &read);
    assert_eq!(check(seen(71, "p")), Precheck::Pass);
    assert_eq!(check(seen(75, "p")), Precheck::Pass, "a metadata change");
    assert_eq!(check(seen(70, "p")), Precheck::Reread, "C5");
    assert_eq!(check(seen(72, "b")), Precheck::Changed);
    assert_eq!(check(seen(71, "b")), Precheck::Reread);
}
