use super::*;

const STATES: [State; 4] = [
    State::Active,
    State::Outstanding,
    State::Inert,
    State::Reconciled,
];

#[test]
fn r0_table_of_requests() {
    use Request::{Payload, Status};
    let table = [
        (State::Active, false, true, true),
        (State::Outstanding, false, false, true),
        // Completion known: no further queries.
        (State::Outstanding, true, false, false),
        (State::Inert, false, false, false),
        (State::Reconciled, false, false, false),
    ];
    for (state, known, payload, status) in table {
        assert_eq!(allows(state, known, Payload), payload, "{state:?} {known}");
        assert_eq!(allows(state, known, Status), status, "{state:?} {known}");
    }
}

#[test]
fn r0_transitions_and_no_others() {
    use Event as E;
    let listed = [
        (State::Active, E::ProvenByFinalReply, State::Reconciled),
        (State::Active, E::ReplyLost, State::Outstanding),
        (State::Active, E::FreshCheckFailed, State::Outstanding),
        (State::Active, E::FullBytes, State::Outstanding),
        (State::Active, E::DeadlinePassed, State::Outstanding),
        (State::Active, E::Takeover, State::Outstanding),
        (State::Active, E::Abandoned, State::Outstanding),
        (State::Active, E::Unattributed, State::Outstanding),
        (State::Outstanding, E::Unattributed, State::Outstanding),
        (State::Outstanding, E::Resume, State::Active),
        (State::Outstanding, E::ProvenByStatus, State::Reconciled),
        (State::Outstanding, E::Gone, State::Reconciled),
        (State::Outstanding, E::Reviewed, State::Reconciled),
        (State::Outstanding, E::FoundInert, State::Inert),
    ];
    for (from, event, to) in listed {
        assert_eq!(next(from, event), Some(to), "{from:?} {event:?}");
    }
    let events = [
        E::ProvenByFinalReply,
        E::Resume,
        E::ProvenByStatus,
        E::Gone,
        E::FoundInert,
        E::ReplyLost,
    ];
    // Nothing leaves inert or reconciled: Aulora never resumes an inert session.
    for from in [State::Inert, State::Reconciled] {
        for event in events {
            assert_eq!(next(from, event), None, "{from:?} {event:?}");
        }
    }
    assert_eq!(next(State::Outstanding, E::ProvenByFinalReply), None);
    assert_eq!(next(State::Active, E::Resume), None);
    assert_eq!(next(State::Active, E::FoundInert), None);
}

#[test]
fn states_keep_their_names() {
    for state in STATES {
        assert_eq!(State::parse(state.as_str()), Some(state));
    }
}

fn open() -> Fence {
    Fence {
        my_generation: 3,
        current_generation: 3,
        lease_until: 100_000,
        now: 0,
        timeout_ms: 30_000,
        state: State::Active,
        completion_known: false,
    }
}

#[test]
fn the_fence_needs_generation_lease_and_state() {
    assert_eq!(fence(&open(), Request::Payload), Verdict::Send);
    let stale = Fence {
        current_generation: 4,
        ..open()
    };
    assert_eq!(fence(&stale, Request::Payload), Verdict::Stale);
    let short = Fence {
        lease_until: 30_000 + MARGIN_MS - 1,
        ..open()
    };
    assert_eq!(fence(&short, Request::Payload), Verdict::Renew);
    let inert = Fence {
        state: State::Inert,
        ..open()
    };
    assert_eq!(fence(&inert, Request::Status), Verdict::Forbidden);
}

fn sent_then_range(range_at: i64) -> Sends {
    Sends {
        payload_until: Some(10_000),
        prior_lease_until: 0,
        range: Some((5, range_at)),
        sent_since_range: false,
    }
}

#[test]
fn r6_a_404_needs_a_qualifying_308() {
    // Ex5e: 45 s after the last payload request's deadline.
    assert!(gone_without_commit(&sent_then_range(55_000), 11));
    // Ex5e': while the send could still be in flight.
    assert!(!gone_without_commit(&sent_then_range(39_999), 11));
    assert!(gone_without_commit(&sent_then_range(40_000), 11));
    // A full range can still commit.
    assert!(!gone_without_commit(&sent_then_range(55_000), 5));
    let resent = Sends {
        sent_since_range: true,
        ..sent_then_range(55_000)
    };
    assert!(!gone_without_commit(&resent, 11));
    let leased = Sends {
        prior_lease_until: 60_000,
        ..sent_then_range(55_000)
    };
    assert!(!gone_without_commit(&leased, 11));
    let none = Sends {
        range: None,
        ..sent_then_range(0)
    };
    assert!(!gone_without_commit(&none, 11));
}

#[test]
fn r7_a_308_is_full_waiting_or_inert() {
    let sends = sent_then_range(0);
    assert_eq!(probe(&sends, 11, 11, 0), Probe::FullBytes);
    assert_eq!(probe(&sends, 5, 11, 39_999), Probe::Wait);
    assert_eq!(probe(&sends, 5, 11, 40_000), Probe::Inert);
    let leased = Sends {
        prior_lease_until: 70_000,
        ..sends
    };
    assert_eq!(probe(&leased, 5, 11, 40_000), Probe::Wait);
}

#[test]
fn r8_a_lease_outlives_the_longest_request_and_its_margin() {
    use crate::rules::{LEASE_MS, MAX_CHUNK, send_timeout};
    assert_eq!(send_timeout(MAX_CHUNK), 94_000);
    assert_eq!(send_timeout(0), 30_000);
    assert!(LEASE_MS >= send_timeout(MAX_CHUNK) + MARGIN_MS);
}
