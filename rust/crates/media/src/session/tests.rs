use super::*;
use crate::control::{CallKind, MediaFlags, PutOutBecause, Rights};

const SERVER: u64 = 1_000_000;

/// As the server makes them: nobody can read an account out of it.
fn identity(user: &str, generation: Generation) -> SeatIdentity {
    SeatIdentity(format!("r{}{generation}", user.len()))
}

fn row(user: &str, generation: Generation, client: Option<&str>) -> Participant {
    Participant {
        user: user.into(),
        generation,
        identity: identity(user, generation),
        client: client.map(Into::into),
        guest: None,
        joined_at: SERVER,
        media: MediaFlags::default(),
        silenced: false,
        rights: None,
        share: None,
    }
}

fn call(version: u64, participants: Vec<Participant>) -> CallSnapshot {
    CallSnapshot {
        id: "c1".into(),
        channel: Some("general".into()),
        kind: CallKind::Voice,
        status: CallStatus::Active,
        version,
        room_generation: 1,
        started_at: SERVER,
        ringing: vec![],
        participants,
        sharer: None,
        alone_deadline: None,
        alone_timeout_seconds: None,
        ended_because: None,
        transcript: None,
        put_out: None,
        codecs: vec![],
        report: false,
        server_now: SERVER,
    }
}

fn grant(generation: Generation) -> Grant {
    Grant {
        url: "ws://sfu".into(),
        token: "t".into(),
        generation,
        room_generation: 1,
        expires_at: SERVER + 600_000,
        rights: Rights::ALL,
        relays: vec![],
    }
}

fn joined(seat: Generation) -> Joined {
    Joined {
        call: call(1, vec![row("me", seat, Some("here")), row("ana", 1, None)]),
        generation: seat,
    }
}

fn session() -> Session {
    Session::new("me".into(), "here".into())
}

fn target() -> JoinTarget {
    JoinTarget::Call("c1".into())
}

fn epoch(effects: &[Effect]) -> Epoch {
    match effects {
        [Effect::Claim { epoch, .. }] => *epoch,
        other => panic!("expected one claim, got {other:?}"),
    }
}

/// In a call, connected, with seat 3.
fn live() -> (Session, Epoch) {
    let mut session = session();
    let at = epoch(&session.join(target()));
    let effects = session.claimed(at, Ok(joined(3)), 0);
    assert_eq!(effects, [Effect::StartMedia, fetch(at)]);
    assert_eq!(
        session.granted(at, Ok(grant(3)), Some(SERVER), 0),
        [Effect::Connect {
            epoch: at,
            grant: grant(3)
        }]
    );
    assert_eq!(session.link(), Some(Link::Connecting));
    assert!(session.link_event(at, LinkEvent::Connected, 0).is_empty());
    assert_eq!(session.link(), Some(Link::Connected));
    (session, at)
}

fn fetch(at: Epoch) -> Effect {
    Effect::FetchGrant {
        epoch: at,
        call: "c1".into(),
        seat: 3,
    }
}

#[test]
fn joining_the_call_we_are_in_changes_nothing() {
    let (mut session, _) = live();
    assert!(session.join(target()).is_empty());
    let same = JoinTarget::Channel {
        channel: "general".into(),
        kind: CallKind::Voice,
        ring: None,
    };
    assert!(session.join(same).is_empty());
}

#[test]
fn a_second_click_does_not_claim_twice() {
    let mut session = session();
    epoch(&session.join(target()));
    assert!(session.join(target()).is_empty());
}

#[test]
fn leaving_names_the_seat() {
    let (mut session, _) = live();
    assert_eq!(
        session.leave(),
        [
            Effect::Disconnect,
            Effect::StopMedia,
            Effect::Leave {
                call: "c1".into(),
                seat: 3
            }
        ]
    );
    assert_eq!(session.notice(), None);
    assert!(session.leave().is_empty());
}

#[test]
fn a_seat_granted_after_leaving_is_given_back() {
    let mut session = session();
    let at = epoch(&session.join(target()));
    session.leave();
    assert_eq!(
        session.claimed(at, Ok(joined(3)), 0),
        [Effect::Leave {
            call: "c1".into(),
            seat: 3
        }]
    );
    assert!(session.call().is_none());
}

#[test]
fn a_refused_switch_keeps_the_call_we_are_in() {
    let (mut session, _) = live();
    let at = epoch(&session.join(JoinTarget::Call("c2".into())));
    assert!(session.claimed(at, Err(Refusal::Full), 0).is_empty());
    assert_eq!(session.refusal(), Some(&Refusal::Full));
    assert_eq!(session.link(), Some(Link::Connected));
}

#[test]
fn switching_calls_closes_the_old_one_first() {
    let (mut session, _) = live();
    let at = epoch(&session.join(JoinTarget::Call("c2".into())));
    let mut next = joined(1);
    next.call.id = "c2".into();
    let effects = session.claimed(at, Ok(next), 0);
    assert_eq!(effects[..2], [Effect::Disconnect, Effect::StopMedia]);
    assert_eq!(session.seat(), Some(("c2".into(), 1)));
}

#[test]
fn another_device_is_only_replaced_after_asking() {
    let mut session = session();
    session.server(
        ServerEvent::Call(call(1, vec![row("me", 3, Some("laptop"))])),
        0,
    );
    assert!(session.join(target()).is_empty(), "the roster is enough");
    assert_eq!(session.elsewhere().unwrap().call, "c1".into());
    let effects = session.take_over();
    assert!(matches!(
        effects[..],
        [Effect::Claim { takeover: true, .. }]
    ));
    assert!(session.elsewhere().is_none());
}

#[test]
fn a_stale_roster_is_corrected_by_the_servers_refusal() {
    let mut session = session();
    let at = epoch(&session.join(target()));
    let refusal = Refusal::Elsewhere {
        call: "c1".into(),
        channel: None,
    };
    assert!(session.claimed(at, Err(refusal), 0).is_empty());
    assert!(session.elsewhere().is_some());
    session.dismiss();
    assert!(session.take_over().is_empty());
}

#[test]
fn losing_the_seat_stops_media_and_says_why() {
    let (mut session, _) = live();
    let effects = session.server(
        ServerEvent::Call(call(2, vec![row("me", 4, Some("phone"))])),
        0,
    );
    assert_eq!(effects, [Effect::Disconnect, Effect::StopMedia]);
    assert_eq!(session.notice(), Some(Notice::Displaced));
    assert_eq!(session.on_another_device().unwrap().id, "c1".into());
}

#[test]
fn an_old_snapshot_cannot_end_a_newer_seat() {
    let (mut session, _) = live();
    // From before we joined: we aren't in it, or hold an older seat.
    for late in [call(0, vec![]), call(1, vec![row("me", 2, Some("phone"))])] {
        assert!(session.server(ServerEvent::Call(late), 0).is_empty());
    }
    assert_eq!(session.link(), Some(Link::Connected));
}

#[test]
fn a_snapshot_that_overtakes_the_join_answer_counts() {
    let mut session = session();
    let at = epoch(&session.join(target()));
    session.server(
        ServerEvent::Call(call(5, vec![row("me", 4, Some("phone"))])),
        0,
    );
    let effects = session.claimed(at, Ok(joined(3)), 0);
    assert_eq!(
        effects[effects.len() - 2..],
        [Effect::Disconnect, Effect::StopMedia]
    );
    assert_eq!(session.notice(), Some(Notice::Displaced));
}

#[test]
fn removal_ends_the_call_by_roster_transport_or_refusal() {
    let (mut by_roster, _) = live();
    by_roster.server(ServerEvent::Call(call(2, vec![row("ana", 1, None)])), 0);
    let (mut by_transport, at) = live();
    by_transport.link_event(at, LinkEvent::Removed, 0);
    let (mut by_refusal, at) = live();
    by_refusal.link_event(at, LinkEvent::Lost, 0);
    by_refusal.granted(at, Err(Refusal::Forbidden), None, 0);
    for session in [by_roster, by_transport, by_refusal] {
        assert_eq!(session.notice(), Some(Notice::Removed));
        assert!(session.call().is_none());
    }
}

#[test]
fn a_lost_connection_asks_for_a_new_grant_and_backs_off() {
    let (mut session, at) = live();
    assert_eq!(session.link_event(at, LinkEvent::Lost, 0), [fetch(at)]);
    assert_eq!(session.link(), Some(Link::Restarting));
    let mut now = 0;
    for wait in [1_000, 2_000, 4_000, 8_000, 8_000] {
        assert!(
            session
                .granted(at, Err(Refusal::Unreachable), None, now)
                .is_empty()
        );
        assert!(!session.tick(now + wait - 1).contains(&fetch(at)));
        now += wait;
        assert!(session.tick(now).contains(&fetch(at)));
    }
    // Success forgets the history.
    let connect = session.granted(at, Ok(grant(3)), Some(SERVER), now);
    assert!(matches!(connect[..], [Effect::Connect { .. }]));
    session.link_event(at, LinkEvent::Connected, now);
    assert_eq!(session.link_event(at, LinkEvent::Lost, now), [fetch(at)]);
}

#[test]
fn it_gives_up_after_a_minute_and_frees_the_seat() {
    let (mut session, at) = live();
    session.link_event(at, LinkEvent::Lost, 0);
    let effects = session.granted(at, Err(Refusal::Unreachable), None, GIVE_UP_MS);
    assert!(effects.contains(&Effect::Leave {
        call: "c1".into(),
        seat: 3
    }));
    assert_eq!(session.notice(), Some(Notice::Lost));
}

#[test]
fn a_refused_token_is_replaced_once() {
    let (mut session, at) = live();
    session.link_event(at, LinkEvent::Lost, 0);
    session.granted(at, Ok(grant(3)), Some(SERVER), 0);
    session.link_event(at, LinkEvent::Unauthorized, 0);
    assert!(session.tick(1_000).contains(&fetch(at)));
    session.granted(at, Ok(grant(3)), Some(SERVER), 1_000);
    session.link_event(at, LinkEvent::Unauthorized, 1_000);
    assert_eq!(session.notice(), Some(Notice::Removed));
}

#[test]
fn a_grant_that_is_about_to_expire_is_not_used() {
    let (mut session, at) = live();
    session.link_event(at, LinkEvent::Lost, 0);
    let effects = session.granted(at, Ok(grant(3)), Some(SERVER + 596_000), 0);
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(session.tick(1_000), [fetch(at)]);
}

#[test]
fn a_grant_for_another_seat_is_a_takeover() {
    let (mut session, at) = live();
    session.link_event(at, LinkEvent::Lost, 0);
    session.granted(at, Ok(grant(4)), Some(SERVER), 0);
    assert_eq!(session.notice(), Some(Notice::Displaced));
}

#[test]
fn answers_for_an_earlier_call_are_ignored() {
    let (mut session, old) = live();
    session.leave();
    let at = epoch(&session.join(target()));
    session.claimed(at, Ok(joined(4)), 0);
    for event in [LinkEvent::Lost, LinkEvent::Removed, LinkEvent::Replaced] {
        assert!(session.link_event(old, event, 0).is_empty());
    }
    assert!(
        session
            .granted(old, Err(Refusal::Forbidden), None, 0)
            .is_empty()
    );
    assert!(session.reported(old, Err(Refusal::SeatTaken), 0).is_empty());
    assert_eq!(session.seat(), Some(("c1".into(), 4)));
}

#[test]
fn a_new_room_generation_moves_the_connection() {
    let (mut session, at) = live();
    let mut moved = call(2, vec![row("me", 3, Some("here"))]);
    moved.room_generation = 2;
    assert_eq!(
        session.server(ServerEvent::Call(moved), 0),
        [Effect::Disconnect, fetch(at)],
        "whoever was shut out can still be in the old room"
    );
    assert_eq!(session.link(), Some(Link::Restarting));

    // This one was made before the call moved, and leads to the old room again.
    assert_eq!(
        session.granted(at, Ok(grant(3)), Some(SERVER), 0),
        [fetch(at)]
    );
    assert_eq!(session.granted(at, Ok(grant(3)), Some(SERVER), 0), []);
    assert_eq!(session.tick(1_000), [fetch(at)], "after a second");
    let new = Grant {
        room_generation: 2,
        ..grant(3)
    };
    let connect = Effect::Connect {
        epoch: at,
        grant: new.clone(),
    };
    let answer = session.granted(at, Ok(new.clone()), Some(SERVER), 1_100);
    assert_eq!(answer, [connect]);
    assert!(
        session
            .link_event(at, LinkEvent::Connected, 1_200)
            .is_empty()
    );
    // The answer to one of the other questions doesn't replace what works.
    for late in [Ok(new), Ok(grant(3)), Err(Refusal::Unreachable)] {
        assert_eq!(session.granted(at, late, Some(SERVER), 1_300), []);
    }
    assert_eq!(session.link(), Some(Link::Connected));

    // It can be the first to say that the call has moved again. The roster is no news then.
    let newer = Grant {
        room_generation: 3,
        ..grant(3)
    };
    let answer = session.granted(at, Ok(newer), Some(SERVER), 1_400);
    assert_eq!(answer, [Effect::Disconnect, fetch(at)]);
    let mut moved = call(3, vec![row("me", 3, Some("here"))]);
    moved.room_generation = 3;
    assert_eq!(session.server(ServerEvent::Call(moved), 1_500), []);
}

#[test]
fn calls_that_ended_long_ago_are_forgotten() {
    let mut session = session();
    let ended = |id: String| CallSnapshot {
        id: id.as_str().into(),
        status: CallStatus::Ended,
        ..call(2, vec![])
    };
    for at in 0..50 {
        session.server(ServerEvent::Call(ended(format!("old{at}"))), 0);
    }
    session.server(ServerEvent::Call(call(1, vec![row("ana", 1, None)])), 0);
    session.tick(0);
    session.tick(ENDED_MS - 1);
    assert_eq!(
        session.calls.len(),
        51,
        "older news can still be on its way"
    );
    session.tick(ENDED_MS);
    assert_eq!(session.calls.len(), 1, "the one that goes on");
    assert!(session.ended.is_empty());
}

#[test]
fn a_call_that_moves_while_we_come_in_is_followed() {
    let mut session = session();
    let at = epoch(&session.join(target()));
    session.claimed(at, Ok(joined(3)), 0);
    session.granted(at, Ok(grant(3)), Some(SERVER), 0);
    let mut moved = call(2, vec![row("me", 3, Some("here"))]);
    moved.room_generation = 2;
    // The connection that is on its way leads to the old room.
    let effects = session.server(ServerEvent::Call(moved), 0);
    assert_eq!(effects, [Effect::Disconnect, fetch(at)]);
    assert_eq!(session.link(), Some(Link::Connecting));
}

#[test]
fn it_reports_only_while_the_server_asks_and_the_connection_works() {
    let (mut session, at) = live();
    let report = Effect::Report {
        epoch: at,
        call: "c1".into(),
        seat: 3,
    };
    assert!(session.tick(0).is_empty(), "nobody asked");
    let mut asking = call(2, vec![row("me", 3, Some("here"))]);
    asking.report = true;
    session.server(ServerEvent::Call(asking.clone()), 0);
    assert_eq!(session.tick(100), std::slice::from_ref(&report), "now");
    assert!(session.tick(REPORT_MS).is_empty());
    assert_eq!(session.tick(REPORT_MS + 100), std::slice::from_ref(&report));

    session.link_event(at, LinkEvent::Resuming, REPORT_MS + 200);
    assert_eq!(session.link(), Some(Link::Resuming));
    assert!(session.tick(3 * REPORT_MS).is_empty(), "it doesn't work");
    session.link_event(at, LinkEvent::Resumed, 3 * REPORT_MS);
    assert_eq!(session.tick(3 * REPORT_MS), [report]);

    session.reported(at, Err(Refusal::Unreachable), 0);
    assert!(session.call().is_some(), "one lost report is no reason");
    asking.version = 3;
    asking.report = false;
    session.server(ServerEvent::Call(asking), 0);
    assert!(session.tick(9 * REPORT_MS).is_empty());
    session.reported(at, Err(Refusal::SeatTaken), 0);
    assert_eq!(session.notice(), Some(Notice::Displaced));
}

#[test]
fn a_call_that_may_no_longer_be_seen_is_over() {
    let (mut session, _) = live();
    assert!(session.server(ServerEvent::Gone("c2".into()), 0).is_empty());
    let effects = session.server(ServerEvent::Gone("c1".into()), 0);
    assert_eq!(effects, [Effect::Disconnect, Effect::StopMedia]);
    assert_eq!(session.notice(), Some(Notice::Removed));
}

#[test]
fn each_ending_has_its_own_notice() {
    for (reason, notice) in [
        (EndedBecause::Finished, Notice::Closed),
        (EndedBecause::Unanswered, Notice::Unanswered),
        (EndedBecause::Lost, Notice::Lost),
    ] {
        let (mut session, _) = live();
        let mut over = call(2, vec![]);
        over.status = CallStatus::Ended;
        over.ended_because = Some(reason);
        session.server(ServerEvent::Call(over), 0);
        assert_eq!(session.notice(), Some(notice));
    }
}

#[test]
fn a_solo_call_warns_late_stays_on_request_and_explains_its_end() {
    let (mut session, _) = live();
    assert!(session.stay().is_empty(), "nothing to extend");
    let mut alone = call(2, vec![row("me", 3, Some("here"))]);
    alone.alone_deadline = Some(SERVER + 300_000);
    alone.alone_timeout_seconds = Some(300);
    session.server(ServerEvent::Call(alone.clone()), 1_000);
    assert_eq!(session.alone_remaining(1_000), None);
    assert_eq!(session.alone_remaining(241_000), Some(60_000));
    assert_eq!(session.alone_remaining(301_000), None);
    assert_eq!(
        session.stay(),
        [Effect::Stay {
            call: "c1".into(),
            seat: 3
        }]
    );
    alone.version = 3;
    alone.status = CallStatus::Ended;
    alone.ended_because = Some(EndedBecause::Alone);
    session.server(ServerEvent::Call(alone), 301_000);
    assert_eq!(
        session.notice(),
        Some(Notice::Alone {
            timeout_seconds: Some(300)
        })
    );
}

#[test]
fn ringing_shows_until_answered_and_can_be_declined() {
    let mut session = session();
    let mut ringing = call(1, vec![row("ana", 1, None)]);
    ringing.status = CallStatus::Ringing;
    ringing.ringing = vec!["me".into()];
    session.server(ServerEvent::Call(ringing.clone()), 0);
    assert_eq!(session.incoming().count(), 1);
    assert_eq!(
        session.decline(&"c1".into()),
        [Effect::Decline("c1".into())]
    );
    ringing.version = 2;
    ringing.ringing.clear();
    session.server(ServerEvent::Call(ringing), 0);
    assert_eq!(session.incoming().count(), 0);
    assert!(session.decline(&"c1".into()).is_empty());
}

#[test]
fn only_seats_in_the_roster_are_admitted() {
    let (mut session, _) = live();
    assert_eq!(session.admitted(), [identity("ana", 1)]);
    session.server(
        ServerEvent::Call(call(
            2,
            vec![row("me", 3, Some("here")), row("ana", 2, None)],
        )),
        0,
    );
    assert_eq!(session.admitted(), [identity("ana", 2)]);
}

/// The call with seat 3 in it, and with this transcript.
fn transcribed(version: u64, transcript: Option<&str>) -> CallSnapshot {
    let mut call = call(version, vec![row("me", 3, Some("here"))]);
    call.transcript = transcript.map(Into::into);
    call
}

/// Joins a call that is already transcribed, and connects.
fn enter(session: &mut Session, transcript: &str) -> Epoch {
    let at = epoch(&session.join(target()));
    let answer = Joined {
        call: transcribed(1, Some(transcript)),
        generation: 3,
    };
    session.claimed(at, Ok(answer), 0);
    session.granted(at, Ok(grant(3)), Some(SERVER), 0);
    session.link_event(at, LinkEvent::Connected, 0);
    at
}

fn notice(session: &Session) -> TranscriptNotice {
    session.transcription().unwrap().notice
}

#[test]
fn sound_waits_until_the_notice_has_stood() {
    let mut session = session();
    enter(&mut session, "t1");
    session.notice_shown(&"another".into(), true, 0);
    session.tick(24 * 3_600_000);
    assert!(session.holds_sound(), "nobody was told");
    assert_eq!(notice(&session), TranscriptNotice::Missing);

    let shown = 90_000_000;
    session.notice_shown(&"t1".into(), true, shown);
    // Drawing it again doesn't start the time again.
    session.notice_shown(&"t1".into(), true, shown + 2_000);
    session.tick(shown + NOTICE_MS);
    assert!(session.holds_sound());
    assert_eq!(notice(&session), TranscriptNotice::Showing);
    session.tick(shown + NOTICE_MS + 1);
    assert!(!session.holds_sound());
    assert_eq!(notice(&session), TranscriptNotice::Stood);

    // They have read it. Closing the window doesn't silence them.
    session.notice_shown(&"t1".into(), false, shown + 4_000);
    assert_eq!(notice(&session), TranscriptNotice::Stood);
}

#[test]
fn a_notice_that_is_taken_away_too_early_starts_over() {
    let mut session = session();
    enter(&mut session, "t1");
    session.notice_shown(&"t1".into(), true, 0);
    session.notice_shown(&"t1".into(), false, 2_000);
    session.tick(10_000);
    assert!(session.holds_sound());
    session.notice_shown(&"t1".into(), true, 10_000);
    session.tick(12_000);
    assert!(session.holds_sound());
    session.tick(13_001);
    assert!(!session.holds_sound());
}

#[test]
fn a_transcript_in_the_middle_of_a_call_needs_a_notice_but_no_silence() {
    let (mut session, at) = live();
    session.server(ServerEvent::Call(transcribed(2, Some("t1"))), 0);
    assert_eq!(notice(&session), TranscriptNotice::Missing);
    assert!(!session.holds_sound());
    session.notice_shown(&"t1".into(), true, 0);
    session.tick(3_001);
    assert_eq!(notice(&session), TranscriptNotice::Stood);
    // A repaired connection is still the same call.
    session.link_event(at, LinkEvent::Lost, 4_000);
    session.link_event(at, LinkEvent::Connected, 5_000);
    assert_eq!(notice(&session), TranscriptNotice::Stood);

    session.server(ServerEvent::Call(transcribed(3, Some("t2"))), 6_000);
    assert_eq!(notice(&session), TranscriptNotice::Missing, "a new one");
    session.server(ServerEvent::Call(transcribed(4, None)), 7_000);
    assert_eq!(session.transcription(), None);
}

#[test]
fn a_new_transcript_before_the_first_word_waits_too() {
    let mut session = session();
    enter(&mut session, "t1");
    session.notice_shown(&"t1".into(), true, 0);
    session.server(ServerEvent::Call(transcribed(2, Some("t2"))), 1_000);
    session.tick(9_000);
    assert!(session.holds_sound(), "the notice was about another one");
    session.server(ServerEvent::Call(transcribed(3, None)), 9_000);
    assert!(!session.holds_sound(), "nothing is written down any more");
}

#[test]
fn a_transcript_that_starts_while_connecting_counts_as_there_before() {
    let mut session = session();
    let at = epoch(&session.join(target()));
    session.claimed(at, Ok(joined(3)), 0);
    assert!(!session.holds_sound());
    session.server(ServerEvent::Call(transcribed(2, Some("t1"))), 0);
    assert!(session.holds_sound());
}

#[test]
fn each_time_in_the_call_needs_the_notice_again() {
    let mut session = session();
    enter(&mut session, "t1");
    session.notice_shown(&"t1".into(), true, 0);
    session.tick(3_001);
    assert!(!session.holds_sound());
    session.leave();
    assert_eq!(session.transcription(), None);
    enter(&mut session, "t1");
    session.tick(9_000);
    assert!(session.holds_sound());
    assert_eq!(notice(&session), TranscriptNotice::Missing);
}

/// The call as someone sees it who was put out of it.
fn put_out(version: u64, because: PutOutBecause, ask: &[&str]) -> CallSnapshot {
    let mut call = call(version, vec![row("ana", 1, None)]);
    call.put_out = Some(PutOut {
        because,
        ask: ask.iter().map(|user| (*user).into()).collect(),
    });
    call
}

#[test]
fn being_put_out_says_why_whichever_news_comes_first() {
    let news = || ServerEvent::Call(put_out(2, PutOutBecause::Removed, &["ana"]));
    let (mut by_roster, _) = live();
    by_roster.server(news(), 0);
    let (mut by_transport, at) = live();
    by_transport.link_event(at, LinkEvent::Removed, 0);
    assert_eq!(by_transport.put_out(), None, "not known yet");
    by_transport.server(news(), 0);
    for mut session in [by_roster, by_transport] {
        assert_eq!(session.notice(), Some(Notice::Removed));
        let reason = session.put_out().unwrap();
        assert_eq!(reason.because, PutOutBecause::Removed);
        assert_eq!(reason.ask, [UserId::from("ana")]);
        // The server takes it back when they may come in again.
        session.server(ServerEvent::Call(call(3, vec![row("ana", 1, None)])), 0);
        assert_eq!(session.put_out(), None);
    }
}

#[test]
fn a_meeting_that_keeps_someone_out_says_so_when_they_try() {
    let mut session = session();
    session.server(
        ServerEvent::Call(put_out(1, PutOutBecause::Meeting, &[])),
        0,
    );
    assert_eq!(session.put_out(), None, "nobody asked");
    let at = epoch(&session.join(target()));
    session.claimed(at, Err(Refusal::Forbidden), 0);
    let reason = session.put_out().unwrap();
    assert_eq!(reason.because, PutOutBecause::Meeting);
    assert!(reason.ask.is_empty(), "then it is up to moderators");

    let at = epoch(&session.join(target()));
    assert_eq!(session.put_out(), None, "a new attempt");
    session.claimed(at, Ok(joined(3)), 0);
    assert_eq!(session.put_out(), None);
}
