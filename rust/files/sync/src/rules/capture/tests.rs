use super::*;

fn listed(id: &str, keep_forever: bool) -> RevisionMeta {
    RevisionMeta {
        id: id.into(),
        modified_time: String::new(),
        md5: String::new(),
        size: 0,
        keep_forever,
        last_user: None,
    }
}

#[test]
fn a_pin_that_the_listing_misses_still_counts_once() {
    let listing = [listed("a", true), listed("b", false), listed("c", false)];
    assert_eq!(pinned(&listing, &[]), 1);
    let known = ["a", "b", "z"].map(String::from);
    assert_eq!(pinned(&listing, &known), 3);
}

#[test]
fn the_last_slot_is_the_hundred_and_eightieth() {
    assert!(has_headroom(179, true));
    assert!(!has_headroom(180, true));
}

#[test]
fn the_last_sixty_are_for_what_aulora_may_have_displaced() {
    assert!(has_headroom(119, false));
    assert!(!has_headroom(120, false) && has_headroom(120, true));
}

#[test]
fn a_time_only_ever_speaks_for_a_revision() {
    let at = |minute: u32| format!("2026-12-28T10:{minute:02}:00.000Z");
    let ten = millis(&at(10)).unwrap();
    let known = [Written {
        from: ten,
        to: Some(ten + 60_000),
    }];
    for (minute, near) in [(7, false), (8, true), (10, true), (13, true), (14, false)] {
        assert_eq!(near_a_write(Some(&at(minute)), &known), near, "{minute}");
    }
    // Nobody knows when it landed, so anything since then may have been under it.
    let unknown = [Written {
        from: ten,
        to: None,
    }];
    assert!(near_a_write(Some(&at(59)), &unknown) && !near_a_write(Some(&at(1)), &unknown));
    assert!(near_a_write(None, &[]) && near_a_write(Some("yesterday"), &[]));
}

#[test]
fn a_refusal_is_the_limit_only_when_the_count_says_so() {
    assert_eq!(refused(200).0, Loss::Headroom);
    assert_eq!(refused(199).0, Loss::Pin);
}

#[test]
fn attempts_are_bounded() {
    assert_eq!(again_after(1), Some(60_000));
    assert_eq!(again_after(2), Some(600_000));
    assert_eq!(again_after(3), None);
}

#[test]
fn only_three_misses_over_eleven_minutes_are_a_loss() {
    assert!(is_gone(3, Some(0), 660_000));
    assert!(!is_gone(2, Some(0), 660_000), "the third failed otherwise");
    assert!(!is_gone(3, Some(0), 659_999), "too soon");
    assert!(!is_gone(3, None, 660_000) && !is_gone(0, None, 0));
}

#[test]
fn no_answer_and_an_error_are_told_apart() {
    assert_eq!(Answer::of(DriveError::Timeout), Answer::Lost);
    assert_eq!(Answer::of(DriveError::Server), Answer::Error);
    assert_eq!(unattributed(None), "lost-ack");
    assert_eq!(unattributed(Some("lost")), "lost-ack");
    assert_eq!(unattributed(Some("error")), "error-then-true");
}

#[test]
fn withholding_any_condition_keeps_the_pin() {
    let all = Pinned {
        owned: true,
        journalled: true,
        stored: true,
        resolved: true,
        displaced: true,
        authorized: true,
    };
    assert_eq!(deletable(&all), Ok(()));
    let without: [fn(&mut Pinned); 6] = [
        |p| p.owned = false,
        |p| p.journalled = false,
        |p| p.stored = false,
        |p| p.resolved = false,
        |p| p.displaced = false,
        |p| p.authorized = false,
    ];
    for withhold in without {
        let mut pin = all;
        withhold(&mut pin);
        assert!(deletable(&pin).is_err());
    }
}
